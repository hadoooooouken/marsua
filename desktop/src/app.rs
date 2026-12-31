use crate::api::{
    BYPASS_ENTER_DELTA_WH, BYPASS_MAX_GAP_SECS, BYPASS_SOC_THRESHOLD, GRID_IDLE_ABS_THRESHOLD_W,
    GRID_IMPORT_THRESHOLD_W, ModeFeedback, PollerHandle, Snapshot, WorkerCommand,
    is_confirmed_feedback_stale, normalize_zero, normalize_zero_tenths, spawn_poller,
};
use crate::bridge::BridgeServer;
use crate::config::{AppConfig, Language, MAX_DOD_MIN_PCT, sanitize_dod_min, usable_soc_pct};
use crate::history::HistoryStore;
use crate::i18n;
use crate::tray::TrayManager;
use chrono::{Duration, Local};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId,
    Layout, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, Vec2, ViewportCommand,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const BG_BASE: Color32 = Color32::from_rgb(13, 17, 26);
const BG_CARD: Color32 = Color32::from_rgb(20, 27, 40);
const BG_CARD_ALT: Color32 = Color32::from_rgb(28, 38, 56);
const BG_INPUT: Color32 = Color32::from_rgb(13, 18, 28);
const BORDER_SUBTLE: Color32 = Color32::from_rgb(44, 57, 80);
const TEXT_PRIMARY: Color32 = Color32::from_rgb(235, 241, 248);
const TEXT_MUTED: Color32 = Color32::from_rgb(156, 173, 198);
const ACCENT_EMERALD: Color32 = Color32::from_rgb(16, 185, 129);
const ACCENT_CYAN: Color32 = Color32::from_rgb(56, 189, 248);
const ACCENT_AMBER: Color32 = Color32::from_rgb(245, 158, 11);
const ACCENT_RED: Color32 = Color32::from_rgb(239, 68, 68);
const ACCENT_VIOLET: Color32 = Color32::from_rgb(167, 139, 250);

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Overview,
    Logs,
    Settings,
}

#[derive(PartialEq, Clone, Copy)]
enum ChartWindow {
    Min15,
    Hour1,
    Hour6,
    All,
}

impl ChartWindow {
    fn label(self, lang: Language) -> &'static str {
        let s = i18n::tr(lang);
        match self {
            ChartWindow::Min15 => s.chart_15m,
            ChartWindow::Hour1 => s.chart_1h,
            ChartWindow::Hour6 => s.chart_6h,
            ChartWindow::All => s.chart_all,
        }
    }

    fn cutoff(self) -> Option<chrono::DateTime<Local>> {
        let now = Local::now();
        match self {
            ChartWindow::Min15 => Some(now - Duration::minutes(15)),
            ChartWindow::Hour1 => Some(now - Duration::hours(1)),
            ChartWindow::Hour6 => Some(now - Duration::hours(6)),
            ChartWindow::All => None,
        }
    }
}

const HEADER_LOGO_RGBA: &[u8] = include_bytes!("../assets/logo_128.rgba");
const MODE_CONFIRMED_TTL: std::time::Duration = std::time::Duration::from_secs(15);

fn confirmed_feedback_remaining(
    feedback: &Option<ModeFeedback>,
    shown_at: Option<std::time::Instant>,
    now: std::time::Instant,
) -> Option<std::time::Duration> {
    if !matches!(feedback, Some(ModeFeedback::Confirmed { .. })) {
        return None;
    }
    let elapsed = now.saturating_duration_since(shown_at?);
    Some(MODE_CONFIRMED_TTL.saturating_sub(elapsed))
}

#[derive(Default)]
struct ChartCache {
    key: Option<(u64, ChartWindow, bool, bool, bool, u8, usize)>,
    sample_count: usize,
    offgrid: Vec<(chrono::DateTime<Local>, Option<f64>)>,
    ongrid: Vec<(chrono::DateTime<Local>, Option<f64>)>,
    soc: Vec<(chrono::DateTime<Local>, Option<f64>)>,
}

pub struct MarsuaApp {
    cfg: AppConfig,
    draft_cfg: AppConfig,
    poller: PollerHandle,
    snapshot: Snapshot,
    last_snapshot_seq: u64,
    last_feedback_seq: u64,
    last_endpoint_gen: u64,
    tab: Tab,
    chart_window: ChartWindow,
    selected_mode: String,
    mode_initialized: bool,
    passive_power: i64,
    passive_cd_time: u64,
    mode_feedback: Option<ModeFeedback>,
    mode_feedback_at: Option<std::time::Instant>,
    toast: Option<(bool, String, std::time::Instant)>,
    tray: Option<TrayManager>,
    bridge: Option<BridgeServer>,
    logo_tex: egui::TextureHandle,
    allow_quit: Arc<AtomicBool>,
    show_offgrid: bool,
    show_ongrid: bool,
    show_raw_key: String,
    chart_cache: ChartCache,
    grid_info: GridHistoryInfo,
    top_row_left_h: f32,
    top_row_right_h: f32,
    bottom_row_left_h: f32,
    bottom_row_right_h: f32,
}

impl MarsuaApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        install_ui_fonts(&cc.egui_ctx);
        apply_dark_theme(&cc.egui_ctx);

        let logo_img = egui::ColorImage::from_rgba_unmultiplied([128, 128], HEADER_LOGO_RGBA);
        let logo_tex = cc
            .egui_ctx
            .load_texture("marsua_logo", logo_img, egui::TextureOptions::LINEAR);

        let cfg = AppConfig::load();
        let draft_cfg = cfg.clone();
        let history = HistoryStore::new(cfg.persist_history);
        let grid_info = scan_grid_history(&history.samples);
        let poller = spawn_poller(cfg.clone(), history, cc.egui_ctx.clone());
        let allow_quit = Arc::new(AtomicBool::new(false));
        let tray = TrayManager::new(
            cc.egui_ctx.clone(),
            poller.cmd_tx.clone(),
            Arc::clone(&allow_quit),
            cfg.language,
        )
        .ok();
        let mut initial_toast = None;
        let bridge = if cfg.bridge_enabled {
            match BridgeServer::start(
                cfg.bridge_port.max(1024),
                cfg.bridge_token.clone(),
                Arc::clone(&poller.shared),
                poller.cmd_tx.clone(),
                Some(cc.egui_ctx.clone()),
            ) {
                Ok(server) => {
                    if let Ok(mut s) = poller.shared.lock() {
                        s.push_log(format!(
                            "[{}] HTTP bridge listening on 0.0.0.0:{}",
                            Local::now().format("%H:%M:%S"),
                            server.port
                        ));
                    }
                    Some(server)
                }
                Err(e) => {
                    if let Ok(mut s) = poller.shared.lock() {
                        s.push_log(format!("[{}] {e}", Local::now().format("%H:%M:%S")));
                    }
                    initial_toast = Some((false, e, std::time::Instant::now()));
                    None
                }
            }
        } else {
            None
        };

        Self {
            cfg,
            draft_cfg,
            poller,
            snapshot: Snapshot::default(),
            last_snapshot_seq: 0,
            last_feedback_seq: 0,
            last_endpoint_gen: 0,
            tab: Tab::Overview,
            chart_window: ChartWindow::Hour1,
            selected_mode: "UPS".to_string(),
            mode_initialized: false,
            passive_power: 0,
            passive_cd_time: 300,
            mode_feedback: None,
            mode_feedback_at: None,
            toast: initial_toast,
            tray,
            bridge,
            logo_tex,
            allow_quit,
            show_offgrid: true,
            show_ongrid: true,
            show_raw_key: "Bat.GetStatus".to_string(),
            chart_cache: ChartCache::default(),
            grid_info,
            top_row_left_h: 0.0,
            top_row_right_h: 0.0,
            bottom_row_left_h: 0.0,
            bottom_row_right_h: 0.0,
        }
    }

    fn refresh_chart_cache(&mut self) {
        let Ok(shared) = self.poller.shared.lock() else {
            return;
        };
        let len = shared.history.samples.len();
        let key = (
            self.last_snapshot_seq,
            self.chart_window,
            self.show_offgrid,
            self.show_ongrid,
            self.cfg.show_usable_soc,
            sanitize_dod_min(self.cfg.dod_min_pct),
            len,
        );
        if self.chart_cache.key == Some(key) {
            return;
        }
        let cutoff = self.chart_window.cutoff();
        self.chart_cache.offgrid.clear();
        self.chart_cache.ongrid.clear();
        self.chart_cache.soc.clear();
        for p in &shared.history.samples {
            if cutoff.is_some_and(|c| p.ts < c) {
                continue;
            }
            if self.show_offgrid {
                self.chart_cache.offgrid.push((p.ts, p.offgrid_w));
            }
            if self.show_ongrid {
                // Flip Marstek's raw sign so importing from grid is positive and exporting is negative.
                self.chart_cache
                    .ongrid
                    .push((p.ts, p.ongrid_w.map(|v| normalize_zero(-v))));
            }
            let soc_val = match (self.cfg.show_usable_soc, p.soc) {
                (true, Some(v)) if self.cfg.dod_min_pct > 0 => {
                    Some(usable_soc_pct(v, self.cfg.dod_min_pct))
                }
                (_, v) => v,
            };
            self.chart_cache.soc.push((p.ts, soc_val));
        }
        self.chart_cache.sample_count = self
            .chart_cache
            .soc
            .iter()
            .filter(|(_, v)| v.is_some())
            .count();
        self.chart_cache.key = Some(key);
    }

    fn sync_from_shared(&mut self) {
        let mut updated_snapshot = false;
        if let Ok(shared) = self.poller.shared.lock() {
            if shared.endpoint_gen != self.last_endpoint_gen {
                self.last_endpoint_gen = shared.endpoint_gen;
                self.mode_initialized = false;
            }
            if shared.snapshot_seq != self.last_snapshot_seq {
                self.last_snapshot_seq = shared.snapshot_seq;
                self.snapshot = shared.snapshot.clone();
                self.grid_info = scan_grid_history(&shared.history.samples);
                if !self.mode_initialized && self.snapshot.online {
                    if self.snapshot.ups_charge_power_w().is_some() {
                        self.selected_mode = "UPS".to_string();
                        self.mode_initialized = true;
                    } else if let Some(m) = self.snapshot.mode_name() {
                        if matches!(m.as_str(), "UPS" | "Auto" | "AI" | "Passive") {
                            self.selected_mode = m;
                        }
                        self.mode_initialized = true;
                    }
                }
                updated_snapshot = true;
            }
            if shared.feedback_seq != self.last_feedback_seq {
                self.last_feedback_seq = shared.feedback_seq;
                self.mode_feedback = shared.mode_feedback.clone();
                self.mode_feedback_at = self
                    .mode_feedback
                    .as_ref()
                    .map(|_| std::time::Instant::now());
            }
        }
        if is_confirmed_feedback_stale(&self.mode_feedback, &self.snapshot) {
            self.mode_feedback = None;
            self.mode_feedback_at = None;
        }
        if updated_snapshot {
            self.update_tray();
        }
    }

    fn update_tray(&mut self) {
        let Some(ref mut tray) = self.tray else {
            return;
        };
        let lang = self.cfg.language;
        let dod_min = sanitize_dod_min(self.cfg.dod_min_pct);
        let soc = match (self.cfg.show_usable_soc, self.snapshot.soc()) {
            (true, Some(v)) if dod_min > 0 => Some(usable_soc_pct(v, dod_min)),
            (_, v) => v,
        };
        let tooltip = if self.snapshot.online {
            let soc_s = soc.map(|v| format!("{v:.0}")).unwrap_or_else(|| "—".into());
            let mode_s = self
                .snapshot
                .mode_display_label_lang(lang)
                .unwrap_or_else(|| "—".into());
            let bkp_s = self
                .snapshot
                .offgrid_w()
                .map(|v| format!("{:.0}", normalize_zero(v)))
                .unwrap_or_else(|| "—".into());
            let temp_s = self
                .snapshot
                .bat
                .as_ref()
                .and_then(|b| b.bat_temp)
                .map(|v| format!("{:.1}", normalize_zero_tenths(v)))
                .unwrap_or_else(|| "—".into());
            i18n::tray_tooltip_online(lang, &soc_s, &mode_s, &bkp_s, &temp_s)
        } else if self.snapshot.ts.is_none() {
            i18n::tray_tooltip_connecting(lang, &self.cfg.ip, self.cfg.port)
        } else {
            i18n::tray_tooltip_offline(lang, &self.cfg.ip, self.cfg.port)
        };
        tray.update_status(soc, self.snapshot.online, &tooltip);
    }

    fn set_language(&mut self, lang: Language) {
        if self.cfg.language == lang && self.draft_cfg.language == lang {
            return;
        }
        self.cfg.language = lang;
        self.draft_cfg.language = lang;
        if let Some(ref tray) = self.tray {
            tray.set_language(lang);
        }
        self.update_tray();
        let _ = self.cfg.save();
    }

    fn set_toast(&mut self, ok: bool, msg: String) {
        self.toast = Some((ok, msg, std::time::Instant::now()));
    }

    fn clear_mode_feedback(&mut self) {
        if self.mode_feedback.is_none() && self.mode_feedback_at.is_none() {
            return;
        }
        self.mode_feedback = None;
        self.mode_feedback_at = None;
        if let Ok(mut st) = self.poller.shared.lock() {
            st.clear_mode_feedback();
            self.last_feedback_seq = st.feedback_seq;
        }
    }
}

impl eframe::App for MarsuaApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Runs even when the window is hidden/minimized (eframe 0.38 update_logic_only),
        // keeping the tray tooltip/icon, confirmed mode feedback TTL, and close requests in sync.
        self.sync_from_shared();

        if let Some(remaining) = confirmed_feedback_remaining(
            &self.mode_feedback,
            self.mode_feedback_at,
            std::time::Instant::now(),
        ) {
            if remaining.is_zero() {
                self.clear_mode_feedback();
            } else {
                ctx.request_repaint_after(remaining);
            }
        }

        if ctx.input(|i| i.viewport().close_requested())
            && !self.allow_quit.load(Ordering::SeqCst)
            && self.cfg.minimize_to_tray
            && self.tray.is_some()
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if let Some((_, _, when)) = &self.toast {
            let elapsed = when.elapsed();
            if elapsed.as_secs() >= 5 {
                self.toast = None;
            } else {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs(5) - elapsed);
            }
        }

        egui::Panel::top("header")
            .frame(
                egui::Frame::new()
                    .fill(BG_CARD)
                    .inner_margin(egui::Margin::symmetric(20, 10))
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE)),
            )
            .show(ui, |ui| self.render_header(ui));

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(BG_BASE)
                    .inner_margin(egui::Margin::symmetric(20, 12)),
            )
            .show(ui, |ui| {
                if let Some((ok, ref msg, _)) = self.toast {
                    let bg = if ok {
                        Color32::from_rgba_unmultiplied(16, 185, 129, 32)
                    } else {
                        Color32::from_rgba_unmultiplied(239, 68, 68, 32)
                    };
                    let fg = if ok { ACCENT_EMERALD } else { ACCENT_RED };
                    egui::Frame::new()
                        .fill(bg)
                        .stroke(Stroke::new(1.0, fg))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.label(RichText::new(msg).color(fg).size(13.0));
                        });
                    ui.add_space(10.0);
                }

                if self.tab == Tab::Logs {
                    self.render_logs(ui);
                } else {
                    ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| match self.tab {
                            Tab::Overview => self.render_overview(ui),
                            Tab::Logs => unreachable!(),
                            Tab::Settings => self.render_settings(ui),
                        });
                }
            });
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(mut b) = self.bridge.take() {
            b.stop();
        }
        let _ = self.poller.cmd_tx.send(WorkerCommand::Shutdown);
        crate::tray::clear_event_handlers();
    }
}

impl MarsuaApp {
    fn render_header(&mut self, ui: &mut egui::Ui) {
        let s = i18n::tr(self.cfg.language);
        ui.horizontal(|ui| {
            // Brand logo
            ui.add(
                egui::Image::new(&self.logo_tex)
                    .fit_to_exact_size(Vec2::new(36.0, 36.0)),
            );
            ui.add_space(6.0);
            let sub = match self.snapshot.device.as_ref() {
                Some(d) => format!(
                    "{} · fw {} · {}:{}",
                    d.device.as_deref().unwrap_or("VenusE 3.0"),
                    d.ver.map(|v| v.to_string()).unwrap_or_else(|| "—".into()),
                    self.cfg.ip,
                    self.cfg.port
                ),
                None => format!("{}:{}", self.cfg.ip, self.cfg.port),
            };
            let brand_max_w = (ui.available_width() - 560.0).clamp(110.0, 280.0);
            let title_h = ui
                .painter()
                .layout_no_wrap(
                    "marsua".to_owned(),
                    FontId::proportional(17.0),
                    TEXT_PRIMARY,
                )
                .size()
                .y;
            let sub_h = ui
                .painter()
                .layout_no_wrap(sub.clone(), FontId::proportional(11.5), TEXT_MUTED)
                .size()
                .y;
            let brand_h = title_h + sub_h;
            ui.allocate_ui_with_layout(
                Vec2::new(brand_max_w, brand_h),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_max_width(brand_max_w);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.label(
                        RichText::new("marsua")
                            .size(17.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.add(
                        egui::Label::new(RichText::new(&sub).size(11.5).color(TEXT_MUTED))
                            .truncate(),
                    )
                    .on_hover_text(&sub);
                },
            );

            ui.add_space(12.0);

            for (tab, label) in [
                (Tab::Overview, s.tab_overview),
                (Tab::Logs, s.tab_logs),
                (Tab::Settings, s.tab_settings),
            ] {
                let active = self.tab == tab;
                let btn = egui::Button::new(
                    RichText::new(label)
                        .size(13.5)
                        .color(if active { ACCENT_CYAN } else { TEXT_MUTED }),
                )
                .fill(if active {
                    Color32::from_rgba_unmultiplied(56, 189, 248, 28)
                } else {
                    Color32::TRANSPARENT
                })
                .stroke(if active {
                    Stroke::new(1.0, Color32::from_rgba_unmultiplied(56, 189, 248, 90))
                } else {
                    Stroke::NONE
                })
                .corner_radius(CornerRadius::same(8))
                .min_size(Vec2::new(0.0, 32.0));
                if ui.add(btn).clicked() {
                    self.tab = tab;
                }
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                // Status pill
                let (dot_color, text) = if self.snapshot.online {
                    let ms = self
                        .snapshot
                        .latency_ms
                        .map(|m| format!(" · {m}{}", s.unit_ms_suffix))
                        .unwrap_or_default();
                    (ACCENT_EMERALD, format!("{}{ms}", s.status_online))
                } else if self.snapshot.ts.is_none() {
                    (ACCENT_AMBER, s.status_connecting.into())
                } else {
                    (ACCENT_RED, s.status_offline.into())
                };

                let pill_resp = egui::Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(
                        dot_color.r(),
                        dot_color.g(),
                        dot_color.b(),
                        24,
                    ))
                    .stroke(Stroke::new(
                        1.0,
                        Color32::from_rgba_unmultiplied(
                            dot_color.r(),
                            dot_color.g(),
                            dot_color.b(),
                            100,
                        ),
                    ))
                    .corner_radius(CornerRadius::same(16))
                    .inner_margin(egui::Margin::symmetric(11, 5))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (r, _) =
                                ui.allocate_exact_size(Vec2::new(8.0, 8.0), Sense::hover());
                            ui.painter().circle_filled(r.center(), 4.0, dot_color);
                            let galley = ui.painter().layout_no_wrap(
                                text,
                                FontId::proportional(12.5),
                                dot_color,
                            );
                            let (text_rect, _) =
                                ui.allocate_exact_size(galley.size(), Sense::hover());
                            ui.painter().galley(
                                text_rect.min - Vec2::new(0.0, 2.0),
                                galley,
                                dot_color,
                            );
                        });
                    })
                    .response;
                if let Some(ref err) = self.snapshot.last_error {
                    let prefix = if self.snapshot.online {
                        s.partial_poll_error
                    } else {
                        s.last_poll_error
                    };
                    pill_resp.on_hover_text(format!("{prefix}: {err}"));
                }

                ui.add_space(8.0);
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(s.refresh)
                                .size(12.5)
                                .color(TEXT_PRIMARY),
                        )
                        .fill(BG_CARD_ALT)
                        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                        .corner_radius(CornerRadius::same(8))
                        .min_size(Vec2::new(72.0, 30.0)),
                    )
                    .clicked()
                {
                    let _ = self.poller.cmd_tx.send(WorkerCommand::RefreshNow);
                }
            });
        });
    }

    fn render_overview(&mut self, ui: &mut egui::Ui) {
        const POWER_CHART_BASE_H: f32 = 175.0;
        const SOC_CHART_BASE_H: f32 = 120.0;

        let avail_w = ui.available_width();
        let gap = 12.0;

        let left_w = (avail_w * 0.30).clamp(300.0, 380.0);
        let right_w = (avail_w - left_w - gap).max(360.0);

        let top_nat = self.top_row_left_h.max(self.top_row_right_h);
        let bottom_nat = self.bottom_row_left_h.max(self.bottom_row_right_h);
        // Each `horizontal_top` row appends `item_spacing.y` inside the ScrollArea.
        let row_overhead = gap + ui.spacing().item_spacing.y * 2.0;
        let fill_extra = if top_nat > 0.0 && bottom_nat > 0.0 {
            (ui.available_height() - (top_nat + bottom_nat + row_overhead) - 2.0).max(0.0)
        } else {
            0.0
        };
        let top_fill = (fill_extra * 0.55).floor();
        let bottom_fill = fill_extra - top_fill;

        let top_target_h = top_nat + top_fill;
        let power_extra = (top_target_h - self.top_row_right_h).max(0.0);
        let bat_footer_extra = (top_target_h - self.top_row_left_h).max(0.0);
        let mut new_top_left = 0.0_f32;
        let mut new_top_right = 0.0_f32;

        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.allocate_ui_with_layout(
                Vec2::new(left_w, 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(left_w);
                    ui.set_max_width(left_w);
                    new_top_left = (self.render_battery_card(ui, top_target_h, bat_footer_extra)
                        - bat_footer_extra)
                        .max(0.0);
                },
            );

            ui.allocate_ui_with_layout(
                Vec2::new(right_w, 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(right_w);
                    ui.set_max_width(right_w);
                    let kpi_rect = self.render_kpi_row(ui, right_w);
                    ui.add_space(gap);
                    let (_pwr_nat, pwr_rect) =
                        self.render_power_chart_card(ui, POWER_CHART_BASE_H + power_extra);
                    new_top_right = (pwr_rect.bottom() - kpi_rect.top() - power_extra).max(0.0);
                },
            );
        });

        ui.add_space(gap);

        let bottom_target_h = bottom_nat + bottom_fill;
        let soc_extra = (bottom_target_h - self.bottom_row_right_h).max(0.0);
        let mut new_bottom_left = 0.0_f32;
        let mut new_bottom_right = 0.0_f32;

        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.allocate_ui_with_layout(
                Vec2::new(left_w, 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(left_w);
                    ui.set_max_width(left_w);
                    new_bottom_left = self.render_mode_card(ui, bottom_target_h);
                },
            );

            ui.allocate_ui_with_layout(
                Vec2::new(right_w, 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(right_w);
                    ui.set_max_width(right_w);
                    let (soc_nat, _soc_rect) =
                        self.render_soc_chart_card(ui, SOC_CHART_BASE_H + soc_extra);
                    new_bottom_right = (soc_nat - soc_extra).max(0.0);
                },
            );
        });

        let changed = (new_top_left - self.top_row_left_h).abs() > 0.5
            || (new_top_right - self.top_row_right_h).abs() > 0.5
            || (new_bottom_left - self.bottom_row_left_h).abs() > 0.5
            || (new_bottom_right - self.bottom_row_right_h).abs() > 0.5;
        self.top_row_left_h = new_top_left;
        self.top_row_right_h = new_top_right;
        self.bottom_row_left_h = new_bottom_left;
        self.bottom_row_right_h = new_bottom_right;
        if changed {
            ui.ctx().request_repaint();
        }
    }

    fn render_battery_card(&self, ui: &mut egui::Ui, min_outer_h: f32, footer_extra: f32) -> f32 {
        let lang = self.cfg.language;
        let s = i18n::tr(lang);
        let bat = self.snapshot.bat.as_ref();
        let raw_soc = self.snapshot.soc();
        let cap_wh = bat.and_then(|b| b.bat_capacity);
        let rated_wh = bat
            .and_then(|b| b.rated_capacity)
            .or_else(|| self.snapshot.es.as_ref().and_then(|e| e.bat_cap));
        let soh = bat.and_then(|b| b.bat_soh);
        let temp = bat.and_then(|b| b.bat_temp);
        let charge_ok = bat.and_then(|b| b.charg_flag);
        let disch_ok = bat.and_then(|b| b.dischrg_flag);
        let mode = self.snapshot.mode_display_label_lang(lang);
        let dod_min = sanitize_dod_min(self.cfg.dod_min_pct);
        let scale_soc = self.cfg.show_usable_soc && dod_min > 0;
        let soc = match (scale_soc, raw_soc) {
            (true, Some(v)) => Some(usable_soc_pct(v, dod_min)),
            (_, v) => v,
        };
        let min_wh = rated_wh.map(|r| r * (dod_min as f64 / 100.0));
        let usable_window_wh = rated_wh.map(|r| r * ((100 - dod_min) as f64 / 100.0));
        let usable_now_wh = match (cap_wh, min_wh) {
            (Some(c), Some(mn)) => Some((c - mn).max(0.0)),
            _ => None,
        };

        let soc_color = match soc {
            Some(v) if v >= 50.0 => ACCENT_EMERALD,
            Some(v) if v >= 20.0 => ACCENT_AMBER,
            Some(_) => ACCENT_RED,
            None => TEXT_MUTED,
        };

        card_frame_sized(ui, min_outer_h, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(s.battery)
                        .size(14.5)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let mode_label = mode.clone().unwrap_or_else(|| "—".into());
                    pill(ui, &mode_label, ACCENT_VIOLET);
                });
            });

            ui.add_space(6.0);

            let cap_line = if dod_min > 0 {
                match (usable_now_wh, usable_window_wh) {
                    (Some(now), Some(win)) => format!("{now:.0} / {win:.0} {}", s.unit_wh),
                    (None, Some(win)) => format!("— / {win:.0} {}", s.unit_wh),
                    _ => format!("— {}", s.unit_wh),
                }
            } else {
                match (cap_wh, rated_wh) {
                    (Some(c), Some(r)) => format!("{c:.0} / {r:.0} {}", s.unit_wh),
                    (Some(c), None) => format!("{c:.0} {}", s.unit_wh),
                    _ => format!("— {}", s.unit_wh),
                }
            };
            let dod_label = (dod_min > 0).then(|| format!("DoD {}%", 100u8.saturating_sub(dod_min)));
            let dod_tip = if dod_min > 0
                && let (Some(c), Some(r), Some(mn)) = (cap_wh, rated_wh, min_wh)
            {
                Some(i18n::dod_cap_line_tip(lang, c, r, dod_min, mn))
            } else {
                None
            };
            let soc_tip = if scale_soc && let Some(raw) = raw_soc {
                Some(i18n::bms_soc_tip(lang, raw, dod_min))
            } else {
                None
            };
            let updated = if self.snapshot.online {
                self.snapshot
                    .last_ok_ts
                    .or(self.snapshot.ts)
                    .map(|t| i18n::updated_at(lang, &t.format("%H:%M:%S").to_string()))
                    .unwrap_or_else(|| s.waiting_for_data.into())
            } else if let Some(ok_ts) = self.snapshot.last_ok_ts {
                let fmt = if ok_ts.date_naive() == Local::now().date_naive() {
                    "%H:%M:%S"
                } else {
                    "%d.%m %H:%M:%S"
                };
                i18n::last_seen_at(lang, &ok_ts.format(fmt).to_string())
            } else if let Some(t) = self.snapshot.ts {
                i18n::last_attempt_at(lang, &t.format("%H:%M:%S").to_string())
            } else {
                s.waiting_for_data.into()
            };
            let soc_text = soc
                .map(|v| format!("{v:.0}%"))
                .unwrap_or_else(|| "—%".into());

            render_battery_soc_header(
                ui,
                &soc_text,
                soc_color,
                soc_tip.as_deref(),
                &cap_line,
                dod_label.as_deref(),
                dod_tip.as_deref(),
                &updated,
            );

            ui.add_space(6.0);
            let bar_h = 10.0;
            let (rect, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), bar_h), Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(rect, CornerRadius::same(5), BG_CARD_ALT);
            let frac = (soc.unwrap_or(0.0) / 100.0).clamp(0.0, 1.0) as f32;
            if frac > 0.0 {
                let fill_rect =
                    Rect::from_min_size(rect.min, Vec2::new(rect.width() * frac, bar_h));
                painter.rect_filled(fill_rect, CornerRadius::same(5), soc_color);
            }

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(6.0);

            kv_row(
                ui,
                s.soh,
                soh.map(|v| format!("{v:.0}%")).unwrap_or_else(|| "—".into()),
                ACCENT_EMERALD,
            );
            kv_row(
                ui,
                s.temperature,
                temp.map(|v| format!("{:.1} °C", normalize_zero_tenths(v)))
                    .unwrap_or_else(|| "—".into()),
                TEXT_PRIMARY,
            );

            kv_row(
                ui,
                s.charge_allowed,
                flag_label(lang, charge_ok),
                flag_color(charge_ok),
            );
            kv_row(
                ui,
                s.discharge_allowed,
                flag_label(lang, disch_ok),
                flag_color(disch_ok),
            );

            let is_importing = self.snapshot.online
                && self
                    .snapshot
                    .ongrid_w()
                    .is_some_and(|w| w < GRID_IMPORT_THRESHOLD_W);
            let is_bypass =
                self.snapshot.online && !is_importing && self.snapshot.is_likely_bypass;

            if is_bypass {
                kv_row_with_hover(
                    ui,
                    s.est_runtime,
                    "—".into(),
                    TEXT_MUTED,
                    s.bypass_active_tip,
                );
            } else if let (Some(cap), Some(load)) = (cap_wh, self.snapshot.offgrid_w())
                && load >= 5.0
                && self.snapshot.ongrid_w().unwrap_or(0.0).abs() <= GRID_IDLE_ABS_THRESHOLD_W
            {
                let eff_cap = usable_now_wh.unwrap_or(cap);
                let total_m = ((eff_cap / load) * 60.0).round() as u64;
                let (h, m) = (total_m / 60, total_m % 60);
                if dod_min > 0 && let Some(mn_wh) = min_wh {
                    if eff_cap <= 0.0 {
                        let tip = i18n::est_runtime_below_reserve_tip(lang, cap, dod_min, mn_wh);
                        kv_row_with_hover(
                            ui,
                            s.est_runtime,
                            i18n::est_runtime_value(lang, 0, 0),
                            ACCENT_AMBER,
                            &tip,
                        );
                    } else {
                        let raw_m = ((cap / load) * 60.0).round() as u64;
                        let raw_str = i18n::est_runtime_value(lang, raw_m / 60, raw_m % 60);
                        let tip = i18n::est_runtime_dod_tip(lang, eff_cap, dod_min, cap, &raw_str);
                        kv_row_with_hover(
                            ui,
                            s.est_runtime,
                            i18n::est_runtime_value(lang, h, m),
                            ACCENT_CYAN,
                            &tip,
                        );
                    }
                } else {
                    kv_row(
                        ui,
                        s.est_runtime,
                        i18n::est_runtime_value(lang, h, m),
                        ACCENT_CYAN,
                    );
                }
            } else {
                kv_row(ui, s.est_runtime, "—".into(), TEXT_MUTED);
            }

            if is_importing {
                kv_row_with_hover(
                    ui,
                    s.since_last_grid,
                    s.on_grid.into(),
                    ACCENT_EMERALD,
                    s.importing_now,
                );
            } else if is_bypass {
                kv_row_with_hover(
                    ui,
                    s.since_last_grid,
                    s.on_grid_bypass.into(),
                    ACCENT_EMERALD,
                    s.bypass_active_tip,
                );
            } else if let Some(ts) = self.grid_info.last_grid_ts {
                let elapsed = (Local::now() - ts).max(Duration::zero());
                let elapsed_str = i18n::format_elapsed(lang, elapsed);
                let value = if self.grid_info.approx {
                    format!("~{elapsed_str}")
                } else {
                    elapsed_str
                };
                let gap_str = self.grid_info.gap.map(|(g_start, g_end)| {
                    format!("{}–{}", g_start.format("%H:%M"), g_end.format("%H:%M"))
                });
                let tip = i18n::last_grid_import_tip(
                    lang,
                    &ts.format("%d.%m.%Y %H:%M:%S").to_string(),
                    self.grid_info.approx,
                    gap_str.as_deref(),
                );
                kv_row_with_hover(ui, s.since_last_grid, value, ACCENT_AMBER, &tip);
            } else if let Some(oldest) = self.grid_info.oldest_grid_ts {
                let elapsed = (Local::now() - oldest).max(Duration::zero());
                let formatted = i18n::format_elapsed(lang, elapsed);
                let display = if formatted.starts_with('<') {
                    formatted
                } else {
                    format!("> {formatted}")
                };
                let tip = i18n::no_grid_import_since(
                    lang,
                    &oldest.format("%d.%m.%Y %H:%M:%S").to_string(),
                );
                kv_row_with_hover(ui, s.since_last_grid, display, ACCENT_AMBER, &tip);
            } else {
                kv_row(ui, s.since_last_grid, "—".into(), TEXT_MUTED);
            }

            ui.add_space(2.0 + footer_extra);
            ui.separator();
            ui.add_space(4.0);
            let wifi_name = self
                .snapshot
                .device
                .as_ref()
                .and_then(|d| d.wifi_name.clone())
                .unwrap_or_else(|| "—".into());
            kv_row(ui, s.wifi_network, wifi_name, TEXT_MUTED);
        })
        .0
    }

    fn render_mode_card(&mut self, ui: &mut egui::Ui, min_outer_h: f32) -> f32 {
        let lang = self.cfg.language;
        let s = i18n::tr(lang);
        card_frame_sized(ui, min_outer_h, |ui| {
            ui.label(
                RichText::new(s.mode)
                    .size(14.5)
                    .strong()
                    .color(TEXT_PRIMARY),
            );

            ui.add_space(7.0);

            let prev_mode = self.selected_mode.clone();
            egui::ComboBox::from_id_salt("mode_select")
                .width(ui.available_width())
                .selected_text(i18n::mode_display(lang, &self.selected_mode))
                .show_ui(ui, |ui| {
                    for m in ["UPS", "Auto", "AI", "Passive"] {
                        ui.selectable_value(
                            &mut self.selected_mode,
                            m.to_string(),
                            i18n::mode_display(lang, m),
                        );
                    }
                });
            if self.selected_mode != prev_mode {
                self.clear_mode_feedback();
            }

            if self.selected_mode == "UPS" {
                ui.add_space(4.0);
                if let Some(w) = self.snapshot.ups_charge_power_w() {
                    ui.label(
                        RichText::new(i18n::ups_charge_power(lang, w))
                            .size(12.0)
                            .color(ACCENT_EMERALD),
                    );
                }
                ui.label(
                    RichText::new(s.ups_charge_note)
                        .size(11.0)
                        .color(TEXT_MUTED),
                );
            } else if self.selected_mode == "Passive" {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(s.power_w_label).size(12.5).color(TEXT_MUTED));
                    ui.add(egui::DragValue::new(&mut self.passive_power).range(-2500..=2500));
                });
                ui.horizontal(|ui| {
                    ui.label(RichText::new(s.duration_s_label).size(12.5).color(TEXT_MUTED));
                    ui.add(egui::DragValue::new(&mut self.passive_cd_time).range(30..=3600));
                });
            }

            if let Some(m) = self.snapshot.mode.as_ref()
                && m.mode.as_deref() == Some("Manual")
                && let (Some(st), Some(et), Some(pw)) = (&m.start_time, &m.end_time, m.power)
            {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(i18n::manual_raw_line(lang, m.time_num, st, et, pw))
                        .size(11.0)
                        .color(TEXT_MUTED),
                );
            }

            ui.add_space(8.0);
            if ui
                .add_sized(
                    [ui.available_width(), 32.0],
                    egui::Button::new(
                        RichText::new(s.apply_mode)
                            .size(13.5)
                            .strong()
                            .color(Color32::from_rgb(10, 18, 22)),
                    )
                    .fill(ACCENT_EMERALD)
                    .corner_radius(CornerRadius::same(8)),
                )
                .clicked()
            {
                if let Ok(mut st) = self.poller.shared.lock() {
                    st.begin_mode_change();
                    self.last_feedback_seq = st.feedback_seq;
                }
                self.mode_feedback = None;
                self.mode_feedback_at = None;
                let _ = self.poller.cmd_tx.send(WorkerCommand::SetMode {
                    mode: self.selected_mode.clone(),
                    passive_power: if self.selected_mode == "Passive" {
                        Some(self.passive_power)
                    } else {
                        None
                    },
                    passive_cd_time: if self.selected_mode == "Passive" {
                        Some(self.passive_cd_time)
                    } else {
                        None
                    },
                });
            }

            if let Some(ref fb) = self.mode_feedback {
                ui.add_space(8.0);
                ui.label(
                    RichText::new(i18n::mode_feedback_text(lang, fb))
                        .size(12.0)
                        .color(if fb.is_ok() {
                            ACCENT_EMERALD
                        } else {
                            ACCENT_AMBER
                        }),
                );
            }
        })
        .0
    }

    fn render_kpi_row(&self, ui: &mut egui::Ui, width: f32) -> Rect {
        let s = i18n::tr(self.cfg.language);
        let gap = 14.0;
        let card_w = (width - gap) / 2.0;

        let offgrid = self.snapshot.offgrid_w();
        let ongrid = self.snapshot.ongrid_w();

        let (grid_sub, grid_col) = match ongrid {
            Some(v) if v > GRID_IDLE_ABS_THRESHOLD_W => (s.grid_exporting, ACCENT_EMERALD),
            Some(v) if v < GRID_IMPORT_THRESHOLD_W => (s.grid_importing, ACCENT_AMBER),
            Some(_) if self.snapshot.online && self.snapshot.is_likely_bypass => {
                (s.grid_bypass_est, ACCENT_EMERALD)
            }
            Some(_) => (s.grid_idle, ACCENT_EMERALD),
            None => (s.no_data, TEXT_MUTED),
        };

        let (offgrid_sub, offgrid_col) = match offgrid {
            Some(v) if v >= 5.0 => (s.backup_live_load, ACCENT_CYAN),
            Some(_) => (s.backup_no_load, ACCENT_CYAN),
            None => (s.no_data, TEXT_MUTED),
        };

        let mut kpi_rect = Rect::NOTHING;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;

            kpi_rect = kpi_card(
                ui,
                card_w,
                s.backup_outlet_title,
                offgrid
                    .map(|v| format!("{:.0} {}", normalize_zero(v), s.unit_w))
                    .unwrap_or_else(|| "—".into()),
                offgrid_sub,
                offgrid_col,
            );

            let r2 = kpi_card(
                ui,
                card_w,
                s.grid_port_title,
                ongrid
                    .map(|v| format!("{:.0} {}", normalize_zero(-v), s.unit_w))
                    .unwrap_or_else(|| "—".into()),
                grid_sub,
                grid_col,
            );
            kpi_rect = kpi_rect.union(r2);
        });
        kpi_rect
    }

    fn render_power_chart_card(&mut self, ui: &mut egui::Ui, chart_h: f32) -> (f32, Rect) {
        let lang = self.cfg.language;
        let s = i18n::tr(lang);
        card_frame_sized(ui, 0.0, |ui| {
            render_power_chart_header(
                ui,
                lang,
                &mut self.show_offgrid,
                &mut self.show_ongrid,
                &mut self.chart_window,
            );

            ui.add_space(8.0);
            self.refresh_chart_cache();

            let mut series = Vec::new();
            if self.show_offgrid {
                series.push(SeriesDef {
                    name: s.series_backup,
                    color: ACCENT_CYAN,
                    fill: true,
                    values: &self.chart_cache.offgrid,
                });
            }
            if self.show_ongrid {
                series.push(SeriesDef {
                    name: s.series_grid,
                    color: ACCENT_EMERALD,
                    fill: false,
                    values: &self.chart_cache.ongrid,
                });
            }

            draw_time_chart(ui, chart_h, &series, s.unit_w, s.chart_waiting, None, None);
        })
    }

    fn render_soc_chart_card(&self, ui: &mut egui::Ui, chart_h: f32) -> (f32, Rect) {
        let lang = self.cfg.language;
        let s = i18n::tr(lang);
        let sample_count = self.chart_cache.sample_count;

        card_frame_sized(ui, 0.0, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(s.soc_history)
                        .size(14.5)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(i18n::samples_count(lang, sample_count))
                            .size(11.5)
                            .color(TEXT_MUTED),
                    );
                });
            });
            ui.add_space(8.0);

            let series = [SeriesDef {
                name: "SoC",
                color: ACCENT_EMERALD,
                fill: true,
                values: &self.chart_cache.soc,
            }];
            draw_time_chart(
                ui,
                chart_h,
                &series,
                "%",
                s.chart_waiting,
                Some(0.0),
                Some(100.0),
            );
        })
    }

    fn render_logs(&mut self, ui: &mut egui::Ui) {
        let s = i18n::tr(self.cfg.language);
        let gap = 14.0;
        let w = ui.available_width();
        let h = ui.available_height().max(320.0);
        let left_w = (w * 0.48).max(300.0);
        let right_w = (w - left_w - gap).max(300.0);

        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.allocate_ui_with_layout(
                Vec2::new(left_w, h),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(left_w);
                    ui.set_max_width(left_w);
                    ui.set_height(h);
                    card_frame(ui, |ui| {
                        ui.set_min_height(ui.available_height());
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(s.polling_log)
                                    .size(14.5)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            let has_logs = self
                                .poller
                                .shared
                                .lock()
                                .map(|st| !st.logs.is_empty())
                                .unwrap_or(false);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.button(s.clear).clicked()
                                    && let Ok(mut st) = self.poller.shared.lock()
                                {
                                    st.logs.clear();
                                }
                                if ui
                                    .add_enabled(has_logs, egui::Button::new(s.copy_all))
                                    .clicked()
                                {
                                    let copied = self.poller.shared.lock().ok().map(|st| {
                                        let count = st.logs.len();
                                        let text = st
                                            .logs
                                            .iter()
                                            .map(String::as_str)
                                            .collect::<Vec<_>>()
                                            .join("\n");
                                        (count, text)
                                    });
                                    if let Some((count, text)) = copied
                                        && count > 0
                                    {
                                        ui.ctx().copy_text(text);
                                        self.set_toast(
                                            true,
                                            i18n::logs_copied(self.cfg.language, count),
                                        );
                                    }
                                }
                            });
                        });
                        ui.add_space(8.0);
                        let scroll_h = ui.available_height().max(160.0);
                        ScrollArea::vertical()
                            .id_salt("log_scroll")
                            .auto_shrink([false, false])
                            .max_height(scroll_h)
                            .show(ui, |ui| {
                                egui::Frame::new()
                                    .fill(BG_INPUT)
                                    .corner_radius(CornerRadius::same(8))
                                    .inner_margin(egui::Margin::same(10))
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.set_min_height((scroll_h - 22.0).max(120.0));
                                        if let Ok(st) = self.poller.shared.lock() {
                                            if st.logs.is_empty() {
                                                ui.label(
                                                    RichText::new(s.no_log_entries)
                                                        .font(FontId::monospace(12.0))
                                                        .color(TEXT_MUTED),
                                                );
                                            } else {
                                                for line in &st.logs {
                                                    ui.label(
                                                        RichText::new(line)
                                                            .font(FontId::monospace(12.0))
                                                            .color(TEXT_PRIMARY),
                                                    );
                                                }
                                            }
                                        }
                                    });
                            });
                    });
                },
            );

            ui.allocate_ui_with_layout(
                Vec2::new(right_w, h),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(right_w);
                    ui.set_max_width(right_w);
                    ui.set_height(h);
                    card_frame(ui, |ui| {
                        ui.set_min_height(ui.available_height());
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(s.raw_json_response)
                                    .size(14.5)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                        });
                        ui.add_space(6.0);
                        if !self.snapshot.raw_json.contains_key(&self.show_raw_key)
                            && let Some(first) = self.snapshot.raw_json.keys().next()
                        {
                            self.show_raw_key = first.clone();
                        }
                        ui.horizontal_wrapped(|ui| {
                            let keys: Vec<String> = self.snapshot.raw_json.keys().cloned().collect();
                            for key in keys {
                                let active = self.show_raw_key == key;
                                if tab_pill_button(ui, &key, active, 26.0).clicked() {
                                    self.show_raw_key = key;
                                }
                            }
                        });
                        ui.add_space(8.0);
                        let content = self
                            .snapshot
                            .raw_json
                            .get(&self.show_raw_key)
                            .map(String::as_str)
                            .unwrap_or(s.no_data_yet);
                        let scroll_h = ui.available_height().max(160.0);
                        ScrollArea::both()
                            .id_salt("raw_json_scroll")
                            .auto_shrink([false, false])
                            .max_height(scroll_h)
                            .show(ui, |ui| {
                                egui::Frame::new()
                                    .fill(BG_INPUT)
                                    .corner_radius(CornerRadius::same(8))
                                    .inner_margin(egui::Margin::same(12))
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.set_min_height((scroll_h - 26.0).max(120.0));
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(content)
                                                    .font(FontId::monospace(12.5))
                                                    .color(ACCENT_CYAN),
                                            )
                                            .wrap_mode(egui::TextWrapMode::Extend),
                                        );
                                    });
                            });
                    });
                },
            );
        });
    }

    fn render_settings(&mut self, ui: &mut egui::Ui) {
        let mut chosen_lang = None;
        let lang = self.cfg.language;
        let s = i18n::tr(lang);
        card_frame(ui, |ui| {
            ui.label(
                RichText::new(s.settings_title)
                    .size(15.5)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(12.0);

            egui::Grid::new("settings_grid")
                .num_columns(2)
                .spacing([18.0, 12.0])
                .show(ui, |ui| {
                    ui.label(s.language_label);
                    ui.horizontal(|ui| {
                        for option in [Language::En, Language::Ua] {
                            let active = self.draft_cfg.language == option;
                            if tab_pill_button(ui, option.code(), active, 26.0).clicked() {
                                chosen_lang = Some(option);
                            }
                        }
                    });
                    ui.end_row();

                    ui.label(s.ip_address);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.draft_cfg.ip).desired_width(200.0),
                    );
                    ui.end_row();

                    ui.label(s.udp_port);
                    ui.add(egui::DragValue::new(&mut self.draft_cfg.port).range(1..=65535));
                    ui.end_row();

                    ui.label(s.poll_interval);
                    ui.add(
                        egui::Slider::new(&mut self.draft_cfg.poll_interval_secs, 5..=120)
                            .suffix(s.unit_s_suffix),
                    );
                    ui.end_row();

                    ui.label(s.udp_timeout);
                    ui.add(
                        egui::Slider::new(&mut self.draft_cfg.timeout_ms, 500..=10000)
                            .suffix(s.unit_ms_suffix),
                    );
                    ui.end_row();

                    ui.label(s.dod_limits_label).on_hover_text(s.dod_limits_tip);
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::DragValue::new(&mut self.draft_cfg.dod_min_pct)
                                .range(0..=MAX_DOD_MIN_PCT)
                                .suffix("%"),
                        );
                        let dmin = sanitize_dod_min(self.draft_cfg.dod_min_pct);
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(format!("→ DoD {}%", 100u8.saturating_sub(dmin)))
                                .size(12.0)
                                .color(TEXT_MUTED),
                        );
                    })
                    .response
                    .on_hover_text(s.dod_limits_tip);
                    ui.end_row();
                });

            ui.add_space(12.0);
            ui.checkbox(&mut self.draft_cfg.show_usable_soc, s.show_usable_soc);
            ui.checkbox(&mut self.draft_cfg.poll_em_meter, s.poll_em_meter);
            ui.checkbox(&mut self.draft_cfg.minimize_to_tray, s.minimize_to_tray);
            ui.checkbox(&mut self.draft_cfg.persist_history, s.persist_history);

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(8.0);
            ui.checkbox(&mut self.draft_cfg.bridge_enabled, s.bridge_enabled);
            if self.draft_cfg.bridge_enabled {
                ui.add_space(6.0);
                egui::Grid::new("bridge_settings_grid")
                    .num_columns(2)
                    .spacing([18.0, 10.0])
                    .show(ui, |ui| {
                        ui.label(s.bridge_port);
                        ui.add(
                            egui::DragValue::new(&mut self.draft_cfg.bridge_port)
                                .range(1024..=65535),
                        );
                        ui.end_row();

                        ui.label(s.bridge_token);
                        ui.add(
                            egui::TextEdit::singleline(&mut self.draft_cfg.bridge_token)
                                .hint_text(s.bridge_token_hint)
                                .desired_width(220.0),
                        );
                        ui.end_row();
                    });
            }

            ui.add_space(16.0);
            ui.horizontal(|ui| {
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(s.save_and_apply)
                                .strong()
                                .color(Color32::from_rgb(10, 18, 22)),
                        )
                        .fill(ACCENT_EMERALD)
                        .corner_radius(CornerRadius::same(8))
                        .min_size(Vec2::new(160.0, 34.0)),
                    )
                    .clicked()
                {
                    self.draft_cfg.ip = self.draft_cfg.ip.trim().to_string();
                    self.draft_cfg.dod_min_pct = sanitize_dod_min(self.draft_cfg.dod_min_pct);
                    self.draft_cfg.bridge_port = self.draft_cfg.bridge_port.max(1024);
                    self.draft_cfg.bridge_token = self.draft_cfg.bridge_token.trim().to_string();
                    let endpoint_changed =
                        self.draft_cfg.ip != self.cfg.ip || self.draft_cfg.port != self.cfg.port;
                    let lang_changed = self.draft_cfg.language != self.cfg.language;
                    let soc_display_changed = self.draft_cfg.show_usable_soc
                        != self.cfg.show_usable_soc
                        || self.draft_cfg.dod_min_pct != self.cfg.dod_min_pct;
                    let bridge_changed = self.draft_cfg.bridge_enabled != self.cfg.bridge_enabled
                        || self.draft_cfg.bridge_port != self.cfg.bridge_port
                        || self.draft_cfg.bridge_token != self.cfg.bridge_token;
                    self.cfg = self.draft_cfg.clone();
                    let should_restart_bridge =
                        bridge_changed || (self.cfg.bridge_enabled && self.bridge.is_none());
                    if should_restart_bridge {
                        if let Some(mut old_b) = self.bridge.take() {
                            old_b.stop();
                        }
                        if self.cfg.bridge_enabled {
                            match BridgeServer::start(
                                self.cfg.bridge_port,
                                self.cfg.bridge_token.clone(),
                                Arc::clone(&self.poller.shared),
                                self.poller.cmd_tx.clone(),
                                Some(ui.ctx().clone()),
                            ) {
                                Ok(server) => {
                                    if let Ok(mut s) = self.poller.shared.lock() {
                                        s.push_log(format!(
                                            "[{}] HTTP bridge listening on 0.0.0.0:{}",
                                            Local::now().format("%H:%M:%S"),
                                            server.port
                                        ));
                                    }
                                    self.bridge = Some(server);
                                }
                                Err(err) => {
                                    if let Ok(mut s) = self.poller.shared.lock() {
                                        s.push_log(format!(
                                            "[{}] {err}",
                                            Local::now().format("%H:%M:%S")
                                        ));
                                    }
                                    self.set_toast(false, err);
                                }
                            }
                        }
                    }
                    if lang_changed && let Some(ref tray) = self.tray {
                        tray.set_language(self.cfg.language);
                    }
                    if endpoint_changed {
                        self.mode_initialized = false;
                        self.mode_feedback = None;
                        self.mode_feedback_at = None;
                        self.snapshot = Snapshot::default();
                        if let Ok(mut st) = self.poller.shared.lock() {
                            st.reset_for_endpoint_change();
                            self.last_endpoint_gen = st.endpoint_gen;
                            self.last_snapshot_seq = st.snapshot_seq;
                            self.last_feedback_seq = st.feedback_seq;
                        }
                    }
                    if endpoint_changed || lang_changed || soc_display_changed {
                        self.update_tray();
                    }
                    let _ = self
                        .poller
                        .cmd_tx
                        .send(WorkerCommand::UpdateConfig(self.cfg.clone()));
                    let toast_s = i18n::tr(self.cfg.language);
                    match self.cfg.save() {
                        Ok(()) => {
                            if !(should_restart_bridge && self.cfg.bridge_enabled && self.bridge.is_none()) {
                                self.set_toast(true, toast_s.settings_saved.into());
                            }
                        }
                        Err(e) => {
                            self.set_toast(false, i18n::save_error(self.cfg.language, &e))
                        }
                    }
                }

                ui.add_space(10.0);
                if ui.button(s.clear_history).clicked() {
                    if let Ok(mut st) = self.poller.shared.lock() {
                        st.history.clear();
                    }
                    let _ = self.poller.cmd_tx.send(WorkerCommand::ClearHistory);
                    self.grid_info = GridHistoryInfo::default();
                    self.set_toast(true, s.history_cleared.into());
                }
            });

            ui.add_space(14.0);
            ui.separator();
            ui.add_space(8.0);
            ui.label(
                RichText::new(i18n::config_file_label(
                    lang,
                    &crate::config::config_path().display().to_string(),
                ))
                .size(11.5)
                .color(TEXT_MUTED),
            );
            ui.label(
                RichText::new(s.settings_note)
                    .size(11.5)
                    .color(TEXT_MUTED),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new(format!("marsua v{}", env!("CARGO_PKG_VERSION")))
                    .size(11.0)
                    .color(TEXT_MUTED),
            );
        });

        if let Some(new_lang) = chosen_lang {
            self.set_language(new_lang);
        }
    }
}

struct SeriesDef<'a> {
    name: &'a str,
    color: Color32,
    fill: bool,
    values: &'a [(chrono::DateTime<Local>, Option<f64>)],
}

fn draw_time_chart(
    ui: &mut egui::Ui,
    height: f32,
    series: &[SeriesDef<'_>],
    unit: &str,
    empty_text: &str,
    forced_min: Option<f64>,
    forced_max: Option<f64>,
) {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let painter = ui.painter_at(rect);

    painter.rect_filled(rect, CornerRadius::same(8), Color32::from_rgb(15, 20, 31));

    let pad_l = 48.0;
    let pad_r = 14.0;
    let pad_t = 14.0;
    let pad_b = 24.0;
    let plot = Rect::from_min_max(
        Pos2::new(rect.left() + pad_l, rect.top() + pad_t),
        Pos2::new(rect.right() - pad_r, rect.bottom() - pad_b),
    );

    let mut min_t: Option<i64> = None;
    let mut max_t: Option<i64> = None;
    let mut min_v: f64 = f64::INFINITY;
    let mut max_v: f64 = f64::NEG_INFINITY;
    let mut count = 0usize;

    for s in series {
        for (ts, val) in s.values {
            if let Some(v) = val {
                let t = ts.timestamp_millis();
                min_t = Some(min_t.map_or(t, |m| m.min(t)));
                max_t = Some(max_t.map_or(t, |m| m.max(t)));
                min_v = min_v.min(*v);
                max_v = max_v.max(*v);
                count += 1;
            }
        }
    }

    if count == 0 || min_t.is_none() || max_t.is_none() {
        painter.text(
            plot.center(),
            Align2::CENTER_CENTER,
            empty_text,
            FontId::proportional(13.0),
            TEXT_MUTED,
        );
        return;
    }

    let t0 = min_t.unwrap();
    let t1 = max_t.unwrap().max(t0 + 1000);
    let raw_min = min_v.min(0.0);
    let raw_max = max_v.max(0.0);
    let pad = ((raw_max - raw_min).max(20.0) * 0.12).ceil();
    let y_min = forced_min.unwrap_or_else(|| {
        if raw_min < 0.0 {
            (raw_min - pad).floor()
        } else {
            0.0
        }
    });
    let mut y_max = forced_max.unwrap_or_else(|| {
        if raw_max > 0.0 {
            (raw_max + pad).ceil()
        } else {
            0.0
        }
    });
    if (y_max - y_min).abs() < 1e-6 {
        y_max = y_min + 10.0;
    }

    let to_xy = |t: i64, v: f64| -> Pos2 {
        let tx = ((t - t0) as f64 / (t1 - t0) as f64).clamp(0.0, 1.0) as f32;
        let ty = ((v - y_min) / (y_max - y_min)).clamp(0.0, 1.0) as f32;
        Pos2::new(plot.left() + tx * plot.width(), plot.bottom() - ty * plot.height())
    };

    let steps = 4;
    for i in 0..=steps {
        let frac = i as f32 / steps as f32;
        let y = plot.bottom() - frac * plot.height();
        let val = y_min + frac as f64 * (y_max - y_min);
        painter.line_segment(
            [Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)],
            Stroke::new(1.0, Color32::from_rgb(30, 40, 58)),
        );
        painter.text(
            Pos2::new(plot.left() - 6.0, y),
            Align2::RIGHT_CENTER,
            format!("{val:.0}"),
            FontId::proportional(10.5),
            TEXT_MUTED,
        );
    }

    let show_date = match (
        chrono::DateTime::from_timestamp_millis(t0),
        chrono::DateTime::from_timestamp_millis(t1),
    ) {
        (Some(d0), Some(d1)) => {
            d0.with_timezone(&Local).date_naive() != d1.with_timezone(&Local).date_naive()
        }
        _ => false,
    };
    let fmt_ts = |ms: i64| -> String {
        chrono::DateTime::from_timestamp_millis(ms)
            .map(|dt| {
                let fmt = if show_date { "%d.%m %H:%M" } else { "%H:%M" };
                dt.with_timezone(&Local).format(fmt).to_string()
            })
            .unwrap_or_default()
    };
    painter.text(
        Pos2::new(plot.left(), rect.bottom() - 4.0),
        Align2::LEFT_BOTTOM,
        fmt_ts(t0),
        FontId::proportional(10.5),
        TEXT_MUTED,
    );
    painter.text(
        Pos2::new(plot.center().x, rect.bottom() - 4.0),
        Align2::CENTER_BOTTOM,
        fmt_ts((t0 + t1) / 2),
        FontId::proportional(10.5),
        TEXT_MUTED,
    );
    painter.text(
        Pos2::new(plot.right(), rect.bottom() - 4.0),
        Align2::RIGHT_BOTTOM,
        fmt_ts(t1),
        FontId::proportional(10.5),
        TEXT_MUTED,
    );

    let zero_y = to_xy(t0, 0.0).y.clamp(plot.top(), plot.bottom());
    if y_min < 0.0 && y_max > 0.0 {
        painter.line_segment(
            [Pos2::new(plot.left(), zero_y), Pos2::new(plot.right(), zero_y)],
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(156, 173, 198, 120)),
        );
    }

    for s in series {
        let pts = decimate_series_points(s.values, plot.left(), plot.width(), to_xy);
        if pts.is_empty() {
            continue;
        }
        if s.fill && pts.len() >= 2 {
            let fill_col = Color32::from_rgba_unmultiplied(s.color.r(), s.color.g(), s.color.b(), 34);
            let mut mesh = egui::Mesh::default();
            mesh.vertices.reserve(pts.len() * 2);
            mesh.indices.reserve((pts.len() - 1) * 6);
            for &p in &pts {
                mesh.colored_vertex(p, fill_col);
                mesh.colored_vertex(Pos2::new(p.x, zero_y), fill_col);
            }
            for i in 0..pts.len() - 1 {
                let base = (i * 2) as u32;
                mesh.add_triangle(base, base + 2, base + 3);
                mesh.add_triangle(base, base + 3, base + 1);
            }
            painter.add(mesh);
        }
        if pts.len() >= 2 {
            painter.add(egui::Shape::line(pts, Stroke::new(2.0, s.color)));
        } else {
            painter.circle_filled(pts[0], 3.5, s.color);
        }
    }

    if let Some(pointer) = response.hover_pos()
        && plot.contains(pointer)
    {
        let hover_frac = ((pointer.x - plot.left()) / plot.width()).clamp(0.0, 1.0) as f64;
        let hover_t = t0 + ((t1 - t0) as f64 * hover_frac) as i64;
        if let Some(anchor_ts) = series
            .iter()
            .filter_map(|s| find_nearest_sample(s.values, hover_t, None))
            .min_by_key(|(ts, _)| ts.timestamp_millis().abs_diff(hover_t))
            .map(|(ts, _)| ts)
        {
            let anchor_ms = anchor_ts.timestamp_millis();
            let snap_x = to_xy(anchor_ms, 0.0).x;
            let ts_label = if show_date {
                anchor_ts.format("%d.%m %H:%M:%S").to_string()
            } else {
                anchor_ts.format("%H:%M:%S").to_string()
            };
            let mut lines = Vec::new();

            for s in series {
                if let Some((best_ts, best_val)) =
                    find_nearest_sample(s.values, anchor_ms, Some(2_000))
                {
                    let p = to_xy(best_ts.timestamp_millis(), best_val);
                    painter.circle_filled(p, 4.0, s.color);
                    painter.circle_stroke(p, 4.0, Stroke::new(1.5, BG_BASE));
                    lines.push(format!(
                        "{}: {:.1} {unit}",
                        s.name,
                        normalize_zero_tenths(best_val)
                    ));
                }
            }

            painter.line_segment(
                [Pos2::new(snap_x, plot.top()), Pos2::new(snap_x, plot.bottom())],
                Stroke::new(1.0, Color32::from_rgba_unmultiplied(235, 241, 248, 80)),
            );

            if !lines.is_empty() {
                let text = format!("{ts_label}\n{}", lines.join("\n"));
                let galley = painter.layout_no_wrap(text, FontId::proportional(11.5), TEXT_PRIMARY);
                let box_size = galley.size() + Vec2::new(14.0, 10.0);
                let mut box_pos = Pos2::new(snap_x + 10.0, plot.top() + 4.0);
                if box_pos.x + box_size.x > plot.right() {
                    box_pos.x = (snap_x - box_size.x - 10.0).max(plot.left() + 4.0);
                }
                let tip_rect = Rect::from_min_size(box_pos, box_size);
                painter.rect_filled(
                    tip_rect,
                    CornerRadius::same(6),
                    Color32::from_rgba_unmultiplied(13, 17, 26, 235),
                );
                painter.rect_stroke(
                    tip_rect,
                    CornerRadius::same(6),
                    Stroke::new(1.0, BORDER_SUBTLE),
                    StrokeKind::Inside,
                );
                painter.galley(box_pos + Vec2::new(7.0, 5.0), galley, TEXT_PRIMARY);
            }
        }
    }
}

const CHART_BUCKET_PX: f32 = 2.0;

fn decimate_series_points(
    values: &[(chrono::DateTime<Local>, Option<f64>)],
    plot_left: f32,
    plot_width: f32,
    to_xy: impl Fn(i64, f64) -> Pos2,
) -> Vec<Pos2> {
    let max_buckets = (plot_width / CHART_BUCKET_PX).ceil().max(1.0) as usize;
    let mut out = Vec::with_capacity((max_buckets * 2 + 2).min(values.len()).max(2));

    struct Bucket {
        id: usize,
        count: usize,
        first_idx: usize,
        first: Pos2,
        min_idx: usize,
        min: Pos2, // lowest y (highest value on screen)
        max_idx: usize,
        max: Pos2, // highest y (lowest value on screen)
    }

    let flush = |b: Bucket, out: &mut Vec<Pos2>| {
        if b.count == 1 || (b.min.y - b.max.y).abs() < 1e-6 {
            out.push(b.first);
        } else {
            let (earlier, later) = if b.min_idx <= b.max_idx {
                ((b.min_idx, b.min), (b.max_idx, b.max))
            } else {
                ((b.max_idx, b.max), (b.min_idx, b.min))
            };
            if out.is_empty() && b.first_idx < earlier.0 {
                out.push(b.first);
            }
            out.push(earlier.1);
            out.push(later.1);
        }
    };

    let mut cur: Option<Bucket> = None;
    let mut last_pt: Option<Pos2> = None;

    for (idx, (ts, v)) in values.iter().enumerate() {
        let Some(val) = *v else {
            continue;
        };
        let p = to_xy(ts.timestamp_millis(), val);
        last_pt = Some(p);
        let id = (((p.x - plot_left) / CHART_BUCKET_PX).floor().max(0.0) as usize)
            .min(max_buckets - 1);
        match cur.as_mut() {
            Some(b) if b.id == id => {
                b.count += 1;
                if p.y < b.min.y {
                    b.min = p;
                    b.min_idx = idx;
                }
                if p.y > b.max.y {
                    b.max = p;
                    b.max_idx = idx;
                }
            }
            _ => {
                if let Some(prev) = cur.take() {
                    flush(prev, &mut out);
                }
                cur = Some(Bucket {
                    id,
                    count: 1,
                    first_idx: idx,
                    first: p,
                    min_idx: idx,
                    min: p,
                    max_idx: idx,
                    max: p,
                });
            }
        }
    }

    if let Some(last_b) = cur {
        flush(last_b, &mut out);
    }
    if let Some(p) = last_pt
        && out.last() != Some(&p)
    {
        out.push(p);
    }

    out
}

fn find_nearest_sample(
    values: &[(chrono::DateTime<Local>, Option<f64>)],
    target_ms: i64,
    max_delta_ms: Option<i64>,
) -> Option<(chrono::DateTime<Local>, f64)> {
    let max_delta = max_delta_ms.map(|m| m.max(0) as u64);
    let idx = values.partition_point(|(ts, _)| ts.timestamp_millis() < target_ms);
    let mut best: Option<(chrono::DateTime<Local>, f64, u64)> = None;

    for (ts, v) in values[..idx].iter().rev() {
        let delta = ts.timestamp_millis().abs_diff(target_ms);
        if max_delta.is_some_and(|m| delta > m) {
            break;
        }
        if let Some(val) = *v {
            best = Some((*ts, val, delta));
            break;
        }
    }

    for (ts, v) in &values[idx..] {
        let delta = ts.timestamp_millis().abs_diff(target_ms);
        if max_delta.is_some_and(|m| delta > m) {
            break;
        }
        if best.is_some_and(|(_, _, best_delta)| delta >= best_delta) {
            break;
        }
        if let Some(val) = *v {
            best = Some((*ts, val, delta));
            break;
        }
    }

    best.map(|(ts, val, _)| (ts, val))
}

fn card_frame(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    card_frame_sized(ui, 0.0, add_contents);
}

fn card_frame_sized(
    ui: &mut egui::Ui,
    min_outer_h: f32,
    add_contents: impl FnOnce(&mut egui::Ui),
) -> (f32, Rect) {
    let margin = egui::Margin::symmetric(16, 12);
    let stroke = Stroke::new(1.0, BORDER_SUBTLE);
    let chrome_h = margin.sum().y + stroke.width * 2.0;
    let target_inner_h = (min_outer_h - chrome_h).max(0.0);
    let mut content_h = 0.0_f32;
    let frame_resp = egui::Frame::new()
        .fill(BG_CARD)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(12))
        .inner_margin(margin)
        .show(ui, |ui| {
            let inner = ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                add_contents(ui);
            });
            content_h = inner.response.rect.height();
            let extra = target_inner_h - content_h;
            if extra > 0.0 {
                // `set_min_height` after widgets in egui 0.38 expands from the cursor; add exact gap instead.
                ui.add_space((extra - ui.spacing().item_spacing.y).max(0.0));
            }
        });
    (content_h + chrome_h, frame_resp.response.rect)
}

fn kpi_card(
    ui: &mut egui::Ui,
    width: f32,
    title: &str,
    value: String,
    subtitle: &str,
    accent: Color32,
) -> Rect {
    let mut card_rect = Rect::NOTHING;
    ui.allocate_ui_with_layout(
        Vec2::new(width, 0.0),
        Layout::top_down(Align::Min),
        |ui| {
            ui.set_width(width);
            ui.set_max_width(width);
            let frame_resp = egui::Frame::new()
                .fill(BG_CARD)
                .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(egui::Margin {
                    left: 20,
                    right: 16,
                    top: 14,
                    bottom: 14,
                })
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width());
                        ui.set_min_height(72.0);
                        ui.add(
                            egui::Label::new(RichText::new(title).size(12.0).color(TEXT_MUTED))
                                .truncate(),
                        );
                        ui.add_space(4.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(value).size(28.0).strong().color(accent),
                            )
                            .truncate(),
                        );
                        ui.add_space(2.0);
                        ui.add(
                            egui::Label::new(RichText::new(subtitle).size(11.5).color(TEXT_MUTED))
                                .truncate(),
                        );
                    });
                });
            let r = frame_resp.response.rect;
            card_rect = r;
            let bar = Rect::from_min_max(
                Pos2::new(r.left() + 6.0, r.top() + 14.0),
                Pos2::new(r.left() + 9.5, r.bottom() - 14.0),
            );
            ui.painter().rect_filled(bar, CornerRadius::same(2), accent);
        },
    );
    card_rect
}

fn render_power_chart_header(
    ui: &mut egui::Ui,
    lang: Language,
    show_offgrid: &mut bool,
    show_ongrid: &mut bool,
    chart_window: &mut ChartWindow,
) -> (Rect, Rect, Rect, Rect) {
    let s = i18n::tr(lang);
    let spacing = ui.spacing();
    let title_w = ui
        .painter()
        .layout_no_wrap(
            s.power_history.to_owned(),
            FontId::proportional(14.5),
            TEXT_PRIMARY,
        )
        .size()
        .x;
    let checkbox_chrome = spacing.icon_width + spacing.icon_spacing;
    let backup_w = checkbox_chrome
        + ui.painter()
            .layout_no_wrap(
                s.series_backup.to_owned(),
                FontId::proportional(12.0),
                ACCENT_CYAN,
            )
            .size()
            .x;
    let grid_w = checkbox_chrome
        + ui.painter()
            .layout_no_wrap(
                s.series_grid.to_owned(),
                FontId::proportional(12.0),
                ACCENT_EMERALD,
            )
            .size()
            .x;
    let btn_pad = spacing.button_padding.x * 2.0 + 2.0;
    let btns_w: f32 = [
        ChartWindow::All,
        ChartWindow::Hour6,
        ChartWindow::Hour1,
        ChartWindow::Min15,
    ]
    .into_iter()
    .map(|w| {
        btn_pad
            + ui.painter()
                .layout_no_wrap(
                    w.label(lang).to_owned(),
                    FontId::proportional(12.0),
                    TEXT_MUTED,
                )
                .size()
                .x
    })
    .sum::<f32>()
        + spacing.item_spacing.x * 3.0;
    // Title + item_spacing + gap(12) + backup + item_spacing + grid + item_spacing + gap(16) + buttons
    let needed_single_row_w =
        title_w + 12.0 + backup_w + grid_w + btns_w + spacing.item_spacing.x * 4.0 + 16.0;
    let single_row = ui.available_width() >= needed_single_row_w;

    let title_text = RichText::new(s.power_history)
        .size(14.5)
        .strong()
        .color(TEXT_PRIMARY);
    let draw_checkboxes = |ui: &mut egui::Ui, show_offgrid: &mut bool, show_ongrid: &mut bool| {
        let r1 = ui.checkbox(
            show_offgrid,
            RichText::new(s.series_backup).color(ACCENT_CYAN).size(12.0),
        );
        let r2 = ui.checkbox(
            show_ongrid,
            RichText::new(s.series_grid).color(ACCENT_EMERALD).size(12.0),
        );
        (r1.rect, r2.rect)
    };
    let draw_range_buttons = |ui: &mut egui::Ui, chart_window: &mut ChartWindow| {
        let mut btns_rect = Rect::NOTHING;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            for w in [
                ChartWindow::All,
                ChartWindow::Hour6,
                ChartWindow::Hour1,
                ChartWindow::Min15,
            ] {
                let active = *chart_window == w;
                let resp = tab_pill_button(ui, w.label(lang), active, 24.0);
                btns_rect = btns_rect.union(resp.rect);
                if resp.clicked() {
                    *chart_window = w;
                }
            }
        });
        btns_rect
    };

    let (title_r, bkp_r, grid_r, btns_r);
    if single_row {
        let mut tr = Rect::NOTHING;
        let mut br = Rect::NOTHING;
        let mut gr = Rect::NOTHING;
        let mut btr = Rect::NOTHING;
        ui.horizontal(|ui| {
            tr = ui.label(title_text).rect;
            ui.add_space(12.0);
            (br, gr) = draw_checkboxes(ui, show_offgrid, show_ongrid);
            btr = draw_range_buttons(ui, chart_window);
        });
        title_r = tr;
        bkp_r = br;
        grid_r = gr;
        btns_r = btr;
    } else {
        let mut tr = Rect::NOTHING;
        let mut btr = Rect::NOTHING;
        ui.horizontal(|ui| {
            tr = ui.label(title_text).rect;
            btr = draw_range_buttons(ui, chart_window);
        });
        let mut br = Rect::NOTHING;
        let mut gr = Rect::NOTHING;
        ui.horizontal(|ui| {
            (br, gr) = draw_checkboxes(ui, show_offgrid, show_ongrid);
        });
        title_r = tr;
        bkp_r = br;
        grid_r = gr;
        btns_r = btr;
    }
    (title_r, bkp_r, grid_r, btns_r)
}

#[allow(clippy::too_many_arguments)]
fn render_battery_soc_header(
    ui: &mut egui::Ui,
    soc_text: &str,
    soc_color: Color32,
    soc_tip: Option<&str>,
    cap_line: &str,
    dod_label: Option<&str>,
    dod_tip: Option<&str>,
    updated: &str,
) -> (Rect, Rect) {
    let ink_bounds = |g: &egui::Galley| -> (f32, f32) {
        if g.mesh_bounds.is_finite() && g.mesh_bounds.height() > 0.0 {
            (g.mesh_bounds.min.y, g.mesh_bounds.max.y)
        } else {
            (0.0, g.size().y)
        }
    };
    let layout_single_line =
        |ui: &egui::Ui, text: &str, size: f32, color: Color32, max_w: f32| -> Arc<egui::Galley> {
            let mut job = egui::text::LayoutJob::simple_singleline(
                text.to_owned(),
                FontId::proportional(size),
                color,
            );
            job.wrap = egui::text::TextWrapping::truncate_at_width(max_w);
            ui.painter().layout_job(job)
        };

    let total_w = ui.available_width().max(0.0);
    let soc_galley = ui
        .painter()
        .layout_no_wrap(soc_text.to_owned(), FontId::proportional(40.0), soc_color);
    let soc_w = soc_galley.size().x;
    let (soc_ink_top, soc_ink_bot) = ink_bounds(&soc_galley);
    let soc_ink_h = (soc_ink_bot - soc_ink_top).max(1.0);

    let gap = 10.0;
    let rem_w = (total_w - soc_w - gap).max(0.0);

    let cap_galley = layout_single_line(ui, cap_line, 14.5, TEXT_PRIMARY, rem_w);
    let (cap_ink_top, cap_ink_bot) = ink_bounds(&cap_galley);
    let cap_ink_h = (cap_ink_bot - cap_ink_top).max(1.0);

    let dod_gap = 8.0;
    let dod_galley = dod_label.map(|t| layout_single_line(ui, t, 11.5, TEXT_MUTED, rem_w));
    let mut right_ink_h = cap_ink_h;
    if let Some(ref g) = dod_galley {
        let (d_top, d_bot) = ink_bounds(g);
        right_ink_h += dod_gap + (d_bot - d_top).max(1.0);
    }

    let row_h = soc_ink_h.max(right_ink_h);
    let (row_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, row_h), Sense::hover());

    // Align the painted top edges (glyph ink) of `soc_text` and `cap_line`.
    let soc_pos = Pos2::new(row_rect.left(), row_rect.top() - soc_ink_top);
    let soc_ink_rect = Rect::from_min_size(row_rect.min, Vec2::new(soc_w, soc_ink_h));
    ui.painter().galley(soc_pos, soc_galley, soc_color);
    if let Some(tip) = soc_tip {
        ui.interact(soc_ink_rect, ui.scope_id().with("soc_val_tip"), Sense::hover())
            .on_hover_text(tip);
    }

    let right_min_x = row_rect.left() + soc_w + gap;
    let right_edge = row_rect.right();
    let cap_w = cap_galley.size().x.min(rem_w);
    let cap_x = (right_edge - cap_w).max(right_min_x);
    let cap_ink_rect =
        Rect::from_min_size(Pos2::new(cap_x, row_rect.top()), Vec2::new(cap_w, cap_ink_h));
    let cap_pos = Pos2::new(cap_x, row_rect.top() - cap_ink_top);
    ui.painter().galley(cap_pos, cap_galley, TEXT_PRIMARY);
    ui.interact(cap_ink_rect, ui.scope_id().with("cap_line_tip"), Sense::hover())
        .on_hover_text(dod_tip.unwrap_or(cap_line));

    if let Some(g) = dod_galley {
        let (dod_ink_top, dod_ink_bot) = ink_bounds(&g);
        let dod_ink_h = (dod_ink_bot - dod_ink_top).max(1.0);
        let dod_w = g.size().x.min(rem_w);
        let dod_x = (right_edge - dod_w).max(right_min_x);
        let dod_top = row_rect.top() + cap_ink_h + dod_gap;
        let dod_pos = Pos2::new(dod_x, dod_top - dod_ink_top);
        let dod_rect = Rect::from_min_size(Pos2::new(dod_x, dod_top), Vec2::new(dod_w, dod_ink_h));
        ui.painter().galley(dod_pos, g, TEXT_MUTED);
        if let Some(tip) = dod_tip {
            ui.interact(dod_rect, ui.scope_id().with("dod_label_tip"), Sense::hover())
                .on_hover_text(tip);
        }
    }

    ui.add_space(4.0);
    ui.add(egui::Label::new(RichText::new(updated).size(12.0).color(TEXT_MUTED)).truncate())
        .on_hover_text(updated);

    (soc_ink_rect, cap_ink_rect)
}

fn pill(ui: &mut egui::Ui, label: &str, color: Color32) {
    egui::Frame::new()
        .fill(Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 28))
        .stroke(Stroke::new(
            1.0,
            Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 100),
        ))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(9, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(label).size(11.5).strong().color(color));
        });
}

fn kv_row(ui: &mut egui::Ui, key: &str, value: String, color: Color32) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(key).size(12.5).color(TEXT_MUTED));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(value).size(12.5).strong().color(color));
        });
    });
}

fn kv_row_with_hover(ui: &mut egui::Ui, key: &str, value: String, color: Color32, tip: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(key).size(12.5).color(TEXT_MUTED))
            .on_hover_text(tip);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(value).size(12.5).strong().color(color))
                .on_hover_text(tip);
        });
    });
}

const GRID_EXCESS_WH: f64 = BYPASS_ENTER_DELTA_WH;
const MAX_INTERP_GAP_SECS: i64 = 3600;
const EST_INVERTER_EFF: f64 = 0.88;
const COUNTER_RESET_EPS: f64 = 1e-6;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GridHistoryInfo {
    pub last_grid_ts: Option<chrono::DateTime<Local>>,
    pub oldest_grid_ts: Option<chrono::DateTime<Local>>,
    pub approx: bool,
    pub gap: Option<(chrono::DateTime<Local>, chrono::DateTime<Local>)>,
}

#[derive(Debug, Clone, Copy)]
struct EnergyPoint {
    ts: chrono::DateTime<Local>,
    backup_wh: f64,
    cap_wh: f64,
    is_full: bool,
}

fn scan_grid_history(samples: &[crate::history::HistorySample]) -> GridHistoryInfo {
    let max_gap_ms = BYPASS_MAX_GAP_SECS * 1000;
    let max_interp_ms = MAX_INTERP_GAP_SECS * 1000;

    let mut oldest_with_grid: Option<chrono::DateTime<Local>> = None;
    let mut last_grid_ts: Option<chrono::DateTime<Local>> = None;
    let mut approx = false;
    let mut approx_gap: Option<(chrono::DateTime<Local>, chrono::DateTime<Local>)> = None;
    let mut prev_valid: Option<EnergyPoint> = None;
    let mut plateau_start: Option<EnergyPoint> = None;

    for s in samples {
        if oldest_with_grid.is_none() && s.ongrid_w.is_some() {
            oldest_with_grid = Some(s.ts);
        }

        let is_full = s.soc.is_some_and(|v| v >= BYPASS_SOC_THRESHOLD);
        let energy = match (s.backup_output_energy, s.capacity_wh) {
            (Some(backup_wh), Some(cap_wh)) => Some(EnergyPoint {
                ts: s.ts,
                backup_wh,
                cap_wh,
                is_full,
            }),
            _ => None,
        };

        // 1. Direct grid confirmation (always reset anchor, even when energy is None).
        let direct_grid =
            s.ongrid_w.is_some_and(|w| w < GRID_IMPORT_THRESHOLD_W) || s.bypass == Some(true);
        if direct_grid {
            last_grid_ts = Some(s.ts);
            approx = false;
            approx_gap = None;
            prev_valid = energy;
            plateau_start = energy.filter(|e| e.is_full);
            continue;
        }

        // 2. Skip incomplete energy samples.
        let Some(curr) = energy else {
            continue;
        };

        // 3. Valid energy sample without direct grid flag.
        if let Some(prev) = prev_valid {
            let dt_ms = (curr.ts - prev.ts).num_milliseconds();
            let counter_reset = curr.backup_wh + COUNTER_RESET_EPS < prev.backup_wh;
            if dt_ms < 0 || counter_reset || (dt_ms > max_gap_ms && curr.cap_wh >= prev.cap_wh) {
                plateau_start = curr.is_full.then_some(curr);
                prev_valid = Some(curr);
                continue;
            }

            if curr.cap_wh < prev.cap_wh {
                if prev.is_full
                    && let Some(anchor) = plateau_start
                {
                    let d_backup_total = curr.backup_wh - anchor.backup_wh;
                    let d_cap_total = (anchor.cap_wh - curr.cap_wh).max(0.0);
                    if d_backup_total - d_cap_total >= GRID_EXCESS_WH {
                        let d_backup_step = curr.backup_wh - prev.backup_wh;
                        let d_cap_step = (prev.cap_wh - curr.cap_wh).max(0.0);
                        let est_ts =
                            if d_backup_step > d_cap_step && dt_ms > 0 && dt_ms <= max_interp_ms {
                                let bat_ac_wh = (d_cap_step * EST_INVERTER_EFF).min(d_backup_step);
                                let grid_frac =
                                    ((d_backup_step - bat_ac_wh) / d_backup_step).clamp(0.0, 1.0);
                                let dt_secs = dt_ms as f64 / 1000.0;
                                let offset_secs = (dt_secs * grid_frac).round() as i64;
                                prev.ts + Duration::seconds(offset_secs)
                            } else {
                                prev.ts
                            };
                        if last_grid_ts.is_none_or(|t| est_ts > t) {
                            last_grid_ts = Some(est_ts);
                            approx = true;
                            approx_gap = if dt_ms > max_gap_ms {
                                Some((prev.ts, curr.ts))
                            } else {
                                None
                            };
                        }
                    }
                }
                plateau_start = None;
            } else if !curr.is_full {
                plateau_start = None;
            } else if plateau_start.is_none() {
                plateau_start = Some(curr);
            }
        } else {
            plateau_start = curr.is_full.then_some(curr);
        }
        prev_valid = Some(curr);
    }

    // 4. Post-check poll gaps after last_grid_ts.
    if let Some(lg) = last_grid_ts
        && approx_gap.is_none()
    {
        let mut prev_ts: Option<chrono::DateTime<Local>> = None;
        for s in samples {
            if s.ts < lg {
                continue;
            }
            if let Some(pt) = prev_ts
                && (s.ts - pt).num_milliseconds() > max_gap_ms
            {
                approx = true;
                approx_gap = Some((pt, s.ts));
                break;
            }
            prev_ts = Some(s.ts);
        }
    }

    GridHistoryInfo {
        last_grid_ts,
        oldest_grid_ts: oldest_with_grid,
        approx,
        gap: approx_gap,
    }
}

fn flag_label(lang: Language, v: Option<bool>) -> String {
    let s = i18n::tr(lang);
    match v {
        Some(true) => s.yes.into(),
        Some(false) => s.no.into(),
        None => "—".into(),
    }
}

fn flag_color(v: Option<bool>) -> Color32 {
    match v {
        Some(true) => ACCENT_EMERALD,
        Some(false) => ACCENT_RED,
        None => TEXT_MUTED,
    }
}

fn install_ui_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let candidates = [
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\arial.ttf",
        r"C:\Windows\Fonts\tahoma.ttf",
    ];
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert("win_ui".to_owned(), FontData::from_owned(bytes).into());
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, "win_ui".to_owned());
            break;
        }
    }
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\consola.ttf") {
        fonts
            .font_data
            .insert("win_mono".to_owned(), FontData::from_owned(bytes).into());
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .insert(0, "win_mono".to_owned());
    }
    ctx.set_fonts(fonts);
}

fn tab_pill_button(ui: &mut egui::Ui, label: &str, active: bool, height: f32) -> egui::Response {
    ui.add(
        egui::Button::new(
            RichText::new(label)
                .size(12.0)
                .color(if active { ACCENT_CYAN } else { TEXT_MUTED }),
        )
        .fill(if active {
            Color32::from_rgba_unmultiplied(56, 189, 248, 30)
        } else {
            BG_CARD_ALT
        })
        .stroke(Stroke::new(
            1.0,
            if active {
                Color32::from_rgba_unmultiplied(56, 189, 248, 120)
            } else {
                BORDER_SUBTLE
            },
        ))
        .corner_radius(CornerRadius::same(7))
        .min_size(Vec2::new(0.0, height)),
    )
}

fn apply_dark_theme(ctx: &egui::Context) {
    // Force dark theme so Windows OS light-mode preference never leaks light widget colors.
    ctx.set_theme(egui::Theme::Dark);

    let mut visuals = egui::Visuals::dark();
    visuals.dark_mode = true;
    visuals.panel_fill = BG_BASE;
    visuals.window_fill = BG_CARD;
    visuals.faint_bg_color = BG_CARD_ALT;
    visuals.extreme_bg_color = BG_INPUT;
    visuals.override_text_color = None;
    visuals.hyperlink_color = ACCENT_CYAN;

    let subtle_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    let accent_stroke = Stroke::new(1.0, ACCENT_CYAN);
    let text_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    let radius = CornerRadius::same(6);

    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.weak_bg_fill = BG_CARD;
    visuals.widgets.noninteractive.bg_stroke = subtle_stroke;
    visuals.widgets.noninteractive.fg_stroke = text_stroke;
    visuals.widgets.noninteractive.corner_radius = radius;

    visuals.widgets.inactive.bg_fill = BG_CARD_ALT;
    visuals.widgets.inactive.weak_bg_fill = BG_CARD_ALT;
    visuals.widgets.inactive.bg_stroke = subtle_stroke;
    visuals.widgets.inactive.fg_stroke = text_stroke;
    visuals.widgets.inactive.corner_radius = radius;

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(38, 52, 76);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(38, 52, 76);
    visuals.widgets.hovered.bg_stroke = accent_stroke;
    visuals.widgets.hovered.fg_stroke = text_stroke;
    visuals.widgets.hovered.corner_radius = radius;

    visuals.widgets.active.bg_fill = Color32::from_rgb(46, 64, 94);
    visuals.widgets.active.weak_bg_fill = Color32::from_rgb(46, 64, 94);
    visuals.widgets.active.bg_stroke = accent_stroke;
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.widgets.active.corner_radius = radius;

    visuals.widgets.open.bg_fill = BG_CARD_ALT;
    visuals.widgets.open.weak_bg_fill = BG_CARD_ALT;
    visuals.widgets.open.bg_stroke = accent_stroke;
    visuals.widgets.open.fg_stroke = text_stroke;
    visuals.widgets.open.corner_radius = radius;

    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(56, 189, 248, 55);
    visuals.selection.stroke = accent_stroke;

    ctx.set_visuals_of(egui::Theme::Dark, visuals.clone());
    ctx.set_visuals_of(egui::Theme::Light, visuals);

    ctx.all_styles_mut(|style| {
        let mut scroll = egui::style::ScrollStyle::solid();
        scroll.bar_width = 7.0;
        scroll.bar_inner_margin = 6.0;
        scroll.bar_outer_margin = 2.0;
        scroll.handle_min_length = 28.0;
        style.spacing.scroll = scroll;
        style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::HistorySample;

    fn sample(ts: chrono::DateTime<Local>, ongrid_w: Option<f64>) -> HistorySample {
        HistorySample {
            ts,
            soc: None,
            capacity_wh: None,
            temp_c: None,
            offgrid_w: None,
            ongrid_w,
            pv_w: None,
            mode: None,
            soh: None,
            backup_output_energy: None,
            bat_total_output_energy: None,
            bypass: None,
        }
    }

    #[test]
    fn formats_elapsed_durations_compactly() {
        assert_eq!(i18n::format_elapsed(Language::En, Duration::seconds(-10)), "< 1m");
        assert_eq!(i18n::format_elapsed(Language::En, Duration::seconds(45)), "< 1m");
        assert_eq!(i18n::format_elapsed(Language::En, Duration::minutes(12)), "12m");
        assert_eq!(i18n::format_elapsed(Language::En, Duration::minutes(60 * 4 + 5)), "4h 05m");
        assert_eq!(
            i18n::format_elapsed(Language::En, Duration::hours(27) + Duration::minutes(40)),
            "1d 03h"
        );
        assert_eq!(i18n::format_elapsed(Language::Ua, Duration::seconds(45)), "< 1 хв");
        assert_eq!(i18n::format_elapsed(Language::Ua, Duration::minutes(12)), "12 хв");
        assert_eq!(
            i18n::format_elapsed(Language::Ua, Duration::minutes(60 * 4 + 5)),
            "4 год 05 хв"
        );
        assert_eq!(
            i18n::format_elapsed(Language::Ua, Duration::hours(27) + Duration::minutes(40)),
            "1 д 03 год"
        );
    }

    #[test]
    fn config_defaults_language_to_en_when_missing() {
        let cfg: AppConfig = serde_json::from_str(r#"{"ip":"10.0.0.1"}"#).unwrap();
        assert_eq!(cfg.language, Language::En);
        let ua: AppConfig = serde_json::from_str(r#"{"language":"ua"}"#).unwrap();
        assert_eq!(ua.language, Language::Ua);
    }

    #[test]
    fn card_frame_sized_aligns_row_heights_without_runaway() {
        let ctx = egui::Context::default();
        let mut top_left_h = 0.0_f32;
        let mut top_right_h = 0.0_f32;
        let mut last_bat = Rect::NOTHING;
        let mut last_pwr = Rect::NOTHING;
        for _ in 0..5 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1040.0, 960.0))),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let avail_w = ui.available_width();
                            let gap = 14.0;
                            let left_w = (avail_w * 0.30).clamp(300.0, 380.0);
                            let right_w = (avail_w - left_w - gap).max(360.0);
                            let top_target_h = top_left_h.max(top_right_h);
                            let power_extra = (top_left_h - top_right_h).max(0.0);
                            let mut nl = 0.0;
                            let mut nr = 0.0;
                            ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing.x = gap;
                                ui.allocate_ui_with_layout(
                                    Vec2::new(left_w, 0.0),
                                    Layout::top_down(Align::Min),
                                    |ui| {
                                        ui.set_width(left_w);
                                        ui.set_max_width(left_w);
                                        let (nat, r) = card_frame_sized(ui, top_target_h, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.label("Battery");
                                                ui.with_layout(
                                                    Layout::right_to_left(Align::Center),
                                                    |ui| {
                                                        pill(ui, "UPS · 1500 W", ACCENT_VIOLET);
                                                    },
                                                );
                                            });
                                            ui.add_space(10.0);
                                            ui.label(RichText::new("28%").size(40.0));
                                            ui.add_space(8.0);
                                            ui.allocate_exact_size(
                                                Vec2::new(ui.available_width(), 10.0),
                                                Sense::hover(),
                                            );
                                            for k in ["SOH", "Temp", "Chg", "Dis", "Run", "Grid"] {
                                                kv_row(ui, k, "Yes".into(), ACCENT_EMERALD);
                                            }
                                            ui.add_space(4.0);
                                            ui.separator();
                                            ui.add_space(6.0);
                                            kv_row(ui, "WiFi", "net".into(), TEXT_MUTED);
                                        });
                                        nl = nat;
                                        last_bat = r;
                                    },
                                );
                                ui.allocate_ui_with_layout(
                                    Vec2::new(right_w, 0.0),
                                    Layout::top_down(Align::Min),
                                    |ui| {
                                        ui.set_width(right_w);
                                        ui.set_max_width(right_w);
                                        let mut kpi_rect = Rect::NOTHING;
                                        ui.horizontal_top(|ui| {
                                            ui.spacing_mut().item_spacing.x = gap;
                                            let cw = (right_w - gap) / 2.0;
                                            kpi_rect = kpi_card(
                                                ui,
                                                cw,
                                                "Backup",
                                                "0 W".into(),
                                                "No load",
                                                ACCENT_CYAN,
                                            );
                                            kpi_rect = kpi_rect.union(kpi_card(
                                                ui,
                                                cw,
                                                "Grid",
                                                "1493 W".into(),
                                                "Import",
                                                ACCENT_AMBER,
                                            ));
                                        });
                                        ui.add_space(gap);
                                        let (_pn, pr) = card_frame_sized(ui, 0.0, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.label("Power");
                                            });
                                            ui.add_space(8.0);
                                            ui.allocate_exact_size(
                                                Vec2::new(
                                                    ui.available_width(),
                                                    185.0 + power_extra,
                                                ),
                                                Sense::hover(),
                                            );
                                        });
                                        last_pwr = pr;
                                        nr = (pr.bottom() - kpi_rect.top() - power_extra).max(0.0);
                                    },
                                );
                            });
                            top_left_h = nl;
                            top_right_h = nr;
                        });
                });
            });
            out.textures_delta.clear();
        }
        assert!(
            (last_bat.bottom() - last_pwr.bottom()).abs() < 0.5,
            "bat bottom {} != pwr bottom {}",
            last_bat.bottom(),
            last_pwr.bottom()
        );
    }

    #[test]
    fn battery_soc_header_does_not_overflow_left_column() {
        let cases = [
            (1080.0_f32, 760.0_f32, Language::Ua, "4506 / 4506 Вт·год", "Оновлено 22:15:00"),
            (1080.0_f32, 760.0_f32, Language::Ua, "4506 / 4506 Вт·год", "Востаннє онлайн 28.12 22:15:00"),
            (860.0_f32, 560.0_f32, Language::Ua, "4506 / 4506 Вт·год", "Востаннє онлайн 28.12 22:15:00"),
            (860.0_f32, 560.0_f32, Language::En, "4506 / 4506 Wh", "Last seen 28.12 22:15:00"),
        ];
        for (win_w, win_h, _lang, cap_line, updated) in cases {
            let ctx = egui::Context::default();
            install_ui_fonts(&ctx);
            let mut bat_rect = Rect::NOTHING;
            let mut pwr_rect = Rect::NOTHING;
            let mut panel_right = 0.0_f32;
            let mut left_w = 0.0_f32;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(win_w, win_h))),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                egui::CentralPanel::default()
                    .frame(
                        egui::Frame::new()
                            .fill(BG_BASE)
                            .inner_margin(egui::Margin::symmetric(20, 16)),
                    )
                    .show(ui, |ui| {
                        let avail_w = ui.available_width();
                        panel_right = ui.max_rect().right();
                        let gap = 14.0;
                        left_w = (avail_w * 0.30).clamp(300.0, 380.0);
                        let right_w = (avail_w - left_w - gap).max(360.0);
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            ui.allocate_ui_with_layout(
                                Vec2::new(left_w, 0.0),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    ui.set_width(left_w);
                                    ui.set_max_width(left_w);
                                    let (_, r) = card_frame_sized(ui, 0.0, |ui| {
                                        render_battery_soc_header(
                                            ui,
                                            "100%",
                                            ACCENT_EMERALD,
                                            None,
                                            cap_line,
                                            Some("DoD 88%"),
                                            Some("Effective for DoD 88%"),
                                            updated,
                                        );
                                    });
                                    bat_rect = r;
                                },
                            );
                            ui.allocate_ui_with_layout(
                                Vec2::new(right_w, 0.0),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    ui.set_width(right_w);
                                    ui.set_max_width(right_w);
                                    let (_, pr) = card_frame_sized(ui, 0.0, |ui| {
                                        ui.label("Power");
                                    });
                                    pwr_rect = pr;
                                },
                            );
                        });
                    });
            });
            out.textures_delta.clear();
            assert!(
                bat_rect.width() <= left_w + 0.5,
                "window {win_w}x{win_h} '{cap_line}' / '{updated}': bat_rect.width() {} > left_w {left_w}",
                bat_rect.width()
            );
            assert!(
                pwr_rect.right() <= panel_right + 0.5,
                "window {win_w}x{win_h} '{cap_line}' / '{updated}': pwr_rect.right() {} > panel_right {panel_right}",
                pwr_rect.right()
            );
        }
    }

    #[test]
    fn power_chart_header_never_overlaps_across_window_widths() {
        for lang in [Language::Ua, Language::En] {
            for win_w in (860..=1080).step_by(20) {
                let win_w = win_w as f32;
                let ctx = egui::Context::default();
                install_ui_fonts(&ctx);
                let mut rects = (Rect::NOTHING, Rect::NOTHING, Rect::NOTHING, Rect::NOTHING);
                let mut card_rect = Rect::NOTHING;
                let mut show_offgrid = true;
                let mut show_ongrid = true;
                let mut chart_window = ChartWindow::Hour1;
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(win_w, 760.0))),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    egui::CentralPanel::default()
                        .frame(
                            egui::Frame::new()
                                .fill(BG_BASE)
                                .inner_margin(egui::Margin::symmetric(20, 16)),
                        )
                        .show(ui, |ui| {
                            let avail_w = ui.available_width();
                            let gap = 14.0;
                            let left_w = (avail_w * 0.30).clamp(300.0, 380.0);
                            let right_w = (avail_w - left_w - gap).max(360.0);
                            ui.allocate_ui_with_layout(
                                Vec2::new(right_w, 0.0),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    ui.set_width(right_w);
                                    ui.set_max_width(right_w);
                                    let (_, r) = card_frame_sized(ui, 0.0, |ui| {
                                        rects = render_power_chart_header(
                                            ui,
                                            lang,
                                            &mut show_offgrid,
                                            &mut show_ongrid,
                                            &mut chart_window,
                                        );
                                    });
                                    card_rect = r;
                                },
                            );
                        });
                });
                out.textures_delta.clear();

                let (title_r, bkp_r, grid_r, btns_r) = rects;
                let items = [
                    ("title", title_r),
                    ("backup", bkp_r),
                    ("grid", grid_r),
                    ("buttons", btns_r),
                ];
                for i in 0..items.len() {
                    let (na, ra) = items[i];
                    assert!(
                        ra.right() <= card_rect.right() + 0.5,
                        "{lang:?} @ {win_w}px: {na} right {} > card right {}",
                        ra.right(),
                        card_rect.right()
                    );
                    for &(nb, rb) in &items[i + 1..] {
                        assert!(
                            !ra.intersects(rb),
                            "{lang:?} @ {win_w}px: {na} ({ra:?}) overlaps {nb} ({rb:?})"
                        );
                    }
                }
                if (win_w - 1080.0).abs() < 0.5 {
                    assert!(
                        bkp_r.top() < title_r.bottom()
                            && title_r.top() < bkp_r.bottom()
                            && btns_r.top() < title_r.bottom()
                            && title_r.top() < btns_r.bottom(),
                        "{lang:?} @ 1080px should stay single row: title={title_r:?} bkp={bkp_r:?} btns={btns_r:?}"
                    );
                }
                if lang == Language::Ua && (win_w - 860.0).abs() < 0.5 {
                    assert!(
                        bkp_r.top() >= title_r.bottom(),
                        "UA @ 860px should wrap checkboxes to second row: title={title_r:?} bkp={bkp_r:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn scans_last_grid_import_and_oldest_sample() {
        let base = Local::now();
        let t1 = base - Duration::hours(5);
        let t2 = base - Duration::hours(3);
        let t3 = base - Duration::hours(1);

        let samples = vec![
            sample(t1 - Duration::hours(1), None),
            sample(t1, Some(0.0)),
            sample(t2, Some(-800.0)),
            sample(t3, Some(-2.0)),
        ];
        let info = scan_grid_history(&samples);
        assert_eq!(info.last_grid_ts, Some(t2));
        assert_eq!(info.oldest_grid_ts, Some(t1));
        assert!(info.approx);
        assert_eq!(info.gap, Some((t2, t3)));

        let mut bypass_s = sample(t3, Some(0.0));
        bypass_s.bypass = Some(true);
        let with_bypass = vec![sample(t1, Some(0.0)), sample(t2, Some(-800.0)), bypass_s];
        let bp_info = scan_grid_history(&with_bypass);
        assert_eq!(bp_info.last_grid_ts, Some(t3));
        assert_eq!(bp_info.oldest_grid_ts, Some(t1));
        assert!(!bp_info.approx);
        assert_eq!(bp_info.gap, None);

        let no_import = vec![sample(t1, Some(0.0)), sample(t3, Some(150.0))];
        assert_eq!(
            scan_grid_history(&no_import),
            GridHistoryInfo {
                last_grid_ts: None,
                oldest_grid_ts: Some(t1),
                approx: false,
                gap: None,
            }
        );
        assert_eq!(scan_grid_history(&[]), GridHistoryInfo::default());
    }

    fn energy_sample(
        ts: chrono::DateTime<Local>,
        soc: Option<f64>,
        cap: Option<f64>,
        backup: Option<f64>,
        bypass: Option<bool>,
    ) -> crate::history::HistorySample {
        let mut s = sample(ts, Some(0.0));
        s.soc = soc;
        s.capacity_wh = cap;
        s.backup_output_energy = backup;
        s.bypass = bypass;
        s
    }

    #[test]
    fn scans_grid_history_real_2026_12_30_case() {
        let dt = |h: u32, m: u32, s: u32| -> chrono::DateTime<Local> {
            chrono::DateTime::parse_from_rfc3339(&format!("2026-12-30T{h:02}:{m:02}:{s:02}+02:00"))
                .unwrap()
                .with_timezone(&Local)
        };
        let samples = vec![
            energy_sample(dt(12, 36, 31), Some(100.0), Some(5120.0), Some(6552.0), Some(true)),
            energy_sample(dt(14, 44, 12), Some(100.0), Some(5120.0), Some(6787.0), Some(false)),
            energy_sample(dt(14, 48, 32), Some(100.0), Some(5120.0), Some(6797.0), Some(false)),
            energy_sample(dt(14, 49, 34), Some(100.0), None, None, None),
            energy_sample(dt(15, 9, 2), Some(99.0), Some(5089.0), Some(6850.0), Some(false)),
        ];
        let info = scan_grid_history(&samples);
        assert!(info.approx);
        assert_eq!(info.gap, Some((dt(14, 48, 32), dt(15, 9, 2))));
        let est = info.last_grid_ts.expect("expected estimated last_grid_ts");
        assert!(
            est >= dt(14, 57, 0) && est <= dt(14, 59, 0),
            "expected ~14:58:29, got {est}"
        );
        assert_eq!(est, dt(14, 58, 29));
    }

    #[test]
    fn scans_grid_history_long_gap_followed_by_immediate_discharge() {
        let dt = |h: u32, m: u32, s: u32| -> chrono::DateTime<Local> {
            chrono::DateTime::parse_from_rfc3339(&format!("2026-12-30T{h:02}:{m:02}:{s:02}+02:00"))
                .unwrap()
                .with_timezone(&Local)
        };
        let samples = vec![
            energy_sample(dt(12, 36, 31), Some(100.0), Some(5120.0), Some(6552.0), Some(true)),
            energy_sample(dt(14, 44, 12), Some(100.0), Some(5120.0), Some(6787.0), Some(false)),
            energy_sample(dt(14, 50, 0), Some(99.0), Some(5090.0), Some(6813.0), Some(false)),
        ];
        let info = scan_grid_history(&samples);
        assert_eq!(info.last_grid_ts, Some(dt(12, 36, 31)));
        assert!(info.approx);
        assert_eq!(info.gap, Some((dt(12, 36, 31), dt(14, 44, 12))));
    }

    #[test]
    fn scans_grid_history_ignores_stalled_capacity_during_blackout() {
        let dt = |h: u32, m: u32, s: u32| -> chrono::DateTime<Local> {
            chrono::DateTime::parse_from_rfc3339(&format!("2026-12-30T{h:02}:{m:02}:{s:02}+02:00"))
                .unwrap()
                .with_timezone(&Local)
        };
        let samples = vec![
            energy_sample(dt(12, 0, 0), Some(100.0), Some(5120.0), Some(6000.0), Some(true)),
            energy_sample(dt(14, 0, 0), Some(60.0), Some(3070.0), Some(8000.0), Some(false)),
            energy_sample(dt(14, 10, 0), Some(60.0), Some(3070.0), Some(8025.0), Some(false)),
            energy_sample(dt(14, 12, 0), Some(59.0), Some(3065.0), Some(8030.0), Some(false)),
        ];
        let info = scan_grid_history(&samples);
        assert_eq!(info.last_grid_ts, Some(dt(12, 0, 0)));
    }

    #[test]
    fn scans_grid_history_resets_anchor_on_direct_grid_with_null_energy() {
        let dt = |h: u32, m: u32, s: u32| -> chrono::DateTime<Local> {
            chrono::DateTime::parse_from_rfc3339(&format!("2026-12-30T{h:02}:{m:02}:{s:02}+02:00"))
                .unwrap()
                .with_timezone(&Local)
        };
        let mut charging_null = energy_sample(dt(12, 5, 0), Some(100.0), None, None, Some(false));
        charging_null.ongrid_w = Some(-500.0);
        let samples = vec![
            energy_sample(dt(12, 0, 0), Some(100.0), Some(5120.0), Some(6000.0), Some(false)),
            energy_sample(dt(12, 4, 0), Some(100.0), Some(5120.0), Some(6010.0), Some(false)),
            charging_null,
            energy_sample(dt(12, 8, 0), Some(100.0), Some(5120.0), Some(6030.0), Some(false)),
            energy_sample(dt(12, 9, 0), Some(99.0), Some(5115.0), Some(6035.0), Some(false)),
        ];
        let info = scan_grid_history(&samples);
        assert_eq!(info.last_grid_ts, Some(dt(12, 5, 0)));
        assert!(!info.approx);
        assert_eq!(info.gap, None);
    }

    #[test]
    fn confirmed_feedback_expires_after_ttl_only() {
        let start = std::time::Instant::now();
        let confirmed = Some(ModeFeedback::Confirmed {
            mode: "Passive".into(),
        });

        let rem_early = confirmed_feedback_remaining(
            &confirmed,
            Some(start),
            start + std::time::Duration::from_secs(5),
        );
        assert_eq!(rem_early, Some(std::time::Duration::from_secs(10)));

        let rem_exact = confirmed_feedback_remaining(&confirmed, Some(start), start + MODE_CONFIRMED_TTL);
        assert_eq!(rem_exact, Some(std::time::Duration::ZERO));

        let rem_late = confirmed_feedback_remaining(
            &confirmed,
            Some(start),
            start + MODE_CONFIRMED_TTL + std::time::Duration::from_secs(5),
        );
        assert_eq!(rem_late, Some(std::time::Duration::ZERO));

        assert_eq!(confirmed_feedback_remaining(&confirmed, None, start), None);
        assert_eq!(confirmed_feedback_remaining(&None, Some(start), start), None);
        assert_eq!(
            confirmed_feedback_remaining(
                &Some(ModeFeedback::Accepted {
                    mode: "Passive".into()
                }),
                Some(start),
                start + MODE_CONFIRMED_TTL + std::time::Duration::from_secs(5),
            ),
            None
        );
        assert_eq!(
            confirmed_feedback_remaining(
                &Some(ModeFeedback::Rejected {
                    mode: "Passive".into(),
                    err: "err".into()
                }),
                Some(start),
                start + MODE_CONFIRMED_TTL + std::time::Duration::from_secs(5),
            ),
            None
        );
        assert_eq!(
            confirmed_feedback_remaining(
                &Some(ModeFeedback::Unconfirmed {
                    got: Some("UPS".into()),
                    online: true
                }),
                Some(start),
                start + MODE_CONFIRMED_TTL + std::time::Duration::from_secs(5),
            ),
            None
        );
    }

    #[test]
    fn decimates_large_series_while_preserving_peaks_and_endpoints() {
        let n = 12_000usize;
        let base = Local::now() - Duration::seconds((n * 15) as i64);
        let values: Vec<(chrono::DateTime<Local>, Option<f64>)> = (0..n)
            .map(|i| {
                let ts = base + Duration::seconds((i * 15) as i64);
                let v = match i {
                    0 => 10.0,
                    5000 => 2500.0,
                    5005 => -1500.0,
                    11_999 => 42.0,
                    _ => 100.0,
                };
                (ts, Some(v))
            })
            .collect();
        let t0 = values.first().unwrap().0.timestamp_millis();
        let t1 = values.last().unwrap().0.timestamp_millis();
        let plot_left = 50.0_f32;
        let plot_width = 650.0_f32;
        let to_xy = |t: i64, v: f64| -> Pos2 {
            let tx = ((t - t0) as f64 / (t1 - t0) as f64).clamp(0.0, 1.0) as f32;
            let ty = ((v + 1500.0) / 4000.0).clamp(0.0, 1.0) as f32;
            Pos2::new(plot_left + tx * plot_width, 200.0 - ty * 200.0)
        };

        let pts = decimate_series_points(&values, plot_left, plot_width, to_xy);
        assert!(pts.len() <= 652, "expected <= 652 points, got {}", pts.len());
        assert!(pts.len() < 400, "flat regions should collapse tightly, got {}", pts.len());
        assert_eq!(pts.first().copied(), Some(to_xy(t0, 10.0)));
        assert_eq!(pts.last().copied(), Some(to_xy(t1, 42.0)));
        let peak_hi = to_xy(values[5000].0.timestamp_millis(), 2500.0);
        let peak_lo = to_xy(values[5005].0.timestamp_millis(), -1500.0);
        let hi_pos = pts.iter().position(|p| *p == peak_hi).expect("high peak preserved");
        let lo_pos = pts.iter().position(|p| *p == peak_lo).expect("low peak preserved");
        assert!(hi_pos < lo_pos, "peak order must stay chronological");

        assert!(decimate_series_points(&[], plot_left, plot_width, to_xy).is_empty());
        let one = vec![(base, Some(50.0))];
        assert_eq!(decimate_series_points(&one, plot_left, plot_width, to_xy).len(), 1);
    }

    #[test]
    fn finds_nearest_sample_via_binary_search() {
        let base = Local::now();
        let t = |secs: i64| base + Duration::seconds(secs);
        let values = vec![
            (t(0), Some(10.0)),
            (t(10), None),
            (t(12), Some(20.0)),
            (t(30), Some(30.0)),
        ];

        assert_eq!(find_nearest_sample(&[], t(0).timestamp_millis(), None), None);
        assert_eq!(
            find_nearest_sample(&values, t(-5).timestamp_millis(), None).map(|(_, v)| v),
            Some(10.0)
        );
        assert_eq!(
            find_nearest_sample(&values, t(10).timestamp_millis(), None).map(|(_, v)| v),
            Some(20.0)
        );
        assert_eq!(
            find_nearest_sample(&values, t(10).timestamp_millis(), Some(2_000)).map(|(_, v)| v),
            Some(20.0)
        );
        assert_eq!(
            find_nearest_sample(&values, t(20).timestamp_millis(), Some(2_000)),
            None
        );
        assert_eq!(
            find_nearest_sample(&values, t(20).timestamp_millis(), None).map(|(_, v)| v),
            Some(20.0)
        );
        assert_eq!(
            find_nearest_sample(&values, t(22).timestamp_millis(), None).map(|(_, v)| v),
            Some(30.0)
        );
        assert_eq!(
            find_nearest_sample(&values, t(100).timestamp_millis(), None).map(|(_, v)| v),
            Some(30.0)
        );
        assert_eq!(
            find_nearest_sample(&values, t(12).timestamp_millis(), Some(0)).map(|(_, v)| v),
            Some(20.0)
        );
    }

    #[test]
    fn soc_header_aligns_top_ink_and_overview_fits_1080x760() {
        for lang in [Language::En, Language::Ua] {
            let s = i18n::tr(lang);
            let ctx = egui::Context::default();
            install_ui_fonts(&ctx);
            apply_dark_theme(&ctx);

            let mut soc_ink_rect = Rect::NOTHING;
            let mut cap_ink_rect = Rect::NOTHING;
            let mut content_h = 0.0_f32;
            let mut scroll_avail_h = 0.0_f32;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1080.0, 760.0))),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                egui::Panel::top("header")
                    .frame(
                        egui::Frame::new()
                            .fill(BG_CARD)
                            .inner_margin(egui::Margin::symmetric(20, 10))
                            .stroke(Stroke::new(1.0, BORDER_SUBTLE)),
                    )
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.allocate_exact_size(Vec2::new(36.0, 36.0), Sense::hover());
                            ui.label("marsua");
                        });
                    });
                egui::CentralPanel::default()
                    .frame(
                        egui::Frame::new()
                            .fill(BG_BASE)
                            .inner_margin(egui::Margin::symmetric(20, 12)),
                    )
                    .show(ui, |ui| {
                        scroll_avail_h = ui.available_height();
                        let avail_w = ui.available_width();
                        let gap = 12.0;
                        let left_w = (avail_w * 0.30).clamp(300.0, 380.0);
                        let resp = ui.vertical(|ui| {
                            ui.allocate_ui_with_layout(
                                Vec2::new(left_w, 0.0),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    ui.set_width(left_w);
                                    ui.set_max_width(left_w);
                                    card_frame_sized(ui, 0.0, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(s.battery)
                                                    .size(14.5)
                                                    .strong()
                                                    .color(TEXT_PRIMARY),
                                            );
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| pill(ui, "UPS · 400 W", ACCENT_VIOLET),
                                            );
                                        });
                                        ui.add_space(6.0);
                                        (soc_ink_rect, cap_ink_rect) = render_battery_soc_header(
                                            ui,
                                            "100%",
                                            ACCENT_EMERALD,
                                            None,
                                            "4506 / 4506 Wh",
                                            Some("DoD 88%"),
                                            Some("Effective for DoD 88%"),
                                            "Updated 22:46:31",
                                        );
                                        ui.add_space(6.0);
                                        ui.allocate_exact_size(
                                            Vec2::new(ui.available_width(), 10.0),
                                            Sense::hover(),
                                        );
                                        ui.add_space(8.0);
                                        ui.separator();
                                        ui.add_space(6.0);
                                        for k in [
                                            s.soh,
                                            s.temperature,
                                            s.charge_allowed,
                                            s.discharge_allowed,
                                            s.est_runtime,
                                            s.since_last_grid,
                                        ] {
                                            kv_row(ui, k, "99%".into(), ACCENT_EMERALD);
                                        }
                                        ui.add_space(2.0);
                                        ui.separator();
                                        ui.add_space(4.0);
                                        kv_row(ui, s.wifi_network, "home-wifi".into(), TEXT_MUTED);
                                    });
                                    ui.add_space(gap);
                                    card_frame_sized(ui, 0.0, |ui| {
                                        ui.label(
                                            RichText::new(s.mode)
                                                .size(14.5)
                                                .strong()
                                                .color(TEXT_PRIMARY),
                                        );
                                        ui.add_space(7.0);
                                        egui::ComboBox::from_id_salt("mode_fit_test")
                                            .width(ui.available_width())
                                            .selected_text(i18n::mode_display(lang, "UPS"))
                                            .show_ui(ui, |_| {});
                                        ui.add_space(4.0);
                                        ui.label(
                                            RichText::new(i18n::ups_charge_power(lang, 400))
                                                .size(12.0)
                                                .color(ACCENT_EMERALD),
                                        );
                                        ui.label(
                                            RichText::new(s.ups_charge_note)
                                                .size(11.0)
                                                .color(TEXT_MUTED),
                                        );
                                        ui.add_space(4.0);
                                        ui.label(
                                            RichText::new(i18n::manual_raw_line(
                                                lang,
                                                Some(9),
                                                "00:00",
                                                "23:59",
                                                -400,
                                            ))
                                            .size(11.0)
                                            .color(TEXT_MUTED),
                                        );
                                        ui.add_space(8.0);
                                        ui.add_sized(
                                            [ui.available_width(), 32.0],
                                            egui::Button::new(s.apply_mode),
                                        );
                                        ui.add_space(8.0);
                                        ui.label(
                                            RichText::new(i18n::mode_feedback_text(
                                                lang,
                                                &ModeFeedback::Confirmed {
                                                    mode: "UPS · 400 W".into(),
                                                },
                                            ))
                                            .size(12.0)
                                            .color(ACCENT_EMERALD),
                                        );
                                    });
                                },
                            );
                        });
                        content_h = resp.response.rect.height();
                    });
            });
            out.textures_delta.clear();

            assert!(
                (soc_ink_rect.top() - cap_ink_rect.top()).abs() < 0.5,
                "{lang:?}: soc top {} != cap top {}",
                soc_ink_rect.top(),
                cap_ink_rect.top()
            );
            assert!(
                cap_ink_rect.left() > soc_ink_rect.right(),
                "{lang:?}: cap left {} overlaps soc right {}",
                cap_ink_rect.left(),
                soc_ink_rect.right()
            );
            assert!(
                content_h <= scroll_avail_h,
                "{lang:?}: overview content_h={content_h:.1} exceeds available={scroll_avail_h:.1} in 1080x760"
            );
        }
    }

    #[test]
    fn viewport_fill_distribution_converges_without_runaway_or_gap() {
        let gap = 12.0_f32;
        let avail_h = 677.0_f32;
        let nat_top_l = 362.0_f32;
        let nat_top_r = 342.0_f32;
        let nat_bot_l = 240.0_f32;
        let nat_bot_r = 174.0_f32;

        let mut top_l = 0.0_f32;
        let mut top_r = 0.0_f32;
        let mut bot_l = 0.0_f32;
        let mut bot_r = 0.0_f32;
        let mut rendered_total = 0.0_f32;
        for _ in 0..8 {
            let top_nat = top_l.max(top_r);
            let bot_nat = bot_l.max(bot_r);
            let fill_extra = if top_nat > 0.0 && bot_nat > 0.0 {
                (avail_h - (top_nat + gap + bot_nat) - 1.0).max(0.0)
            } else {
                0.0
            };
            let top_fill = (fill_extra * 0.55).floor();
            let bot_fill = fill_extra - top_fill;
            let top_target = top_nat + top_fill;
            let bot_target = bot_nat + bot_fill;
            let power_extra = (top_target - top_r).max(0.0);
            let bat_footer_extra = (top_target - top_l).max(0.0);
            let soc_extra = (bot_target - bot_r).max(0.0);

            top_l = ((nat_top_l + bat_footer_extra) - bat_footer_extra).max(0.0);
            top_r = ((nat_top_r + power_extra) - power_extra).max(0.0);
            bot_l = nat_bot_l;
            bot_r = ((nat_bot_r + soc_extra) - soc_extra).max(0.0);
            rendered_total = (nat_top_l + bat_footer_extra).max(nat_top_r + power_extra)
                + gap
                + nat_bot_l.max(nat_bot_r + soc_extra).max(bot_target);
        }
        assert!((top_l - nat_top_l).abs() < 0.01);
        assert!((top_r - nat_top_r).abs() < 0.01);
        assert!((bot_l - nat_bot_l).abs() < 0.01);
        assert!((bot_r - nat_bot_r).abs() < 0.01);
        assert!(rendered_total <= avail_h);
        assert!(avail_h - rendered_total <= 2.0);
    }

    #[test]
    fn overview_scroll_area_has_no_overflow_with_viewport_fill() {
        for lang in [Language::En, Language::Ua] {
            for with_feedback in [false, true] {
                let s = i18n::tr(lang);
                let ctx = egui::Context::default();
                install_ui_fonts(&ctx);
                apply_dark_theme(&ctx);

                let mut top_left_h = 0.0_f32;
                let mut top_right_h = 0.0_f32;
                let mut bottom_left_h = 0.0_f32;
                let mut bottom_right_h = 0.0_f32;
                let mut content_h = 0.0_f32;
                let mut inner_h = 0.0_f32;

                for _ in 0..5 {
                    let input = egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1080.0, 760.0))),
                        ..Default::default()
                    };
                    let mut out = ctx.run_ui(input, |ui| {
                        egui::Panel::top("header")
                            .frame(
                                egui::Frame::new()
                                    .fill(BG_CARD)
                                    .inner_margin(egui::Margin::symmetric(20, 10))
                                    .stroke(Stroke::new(1.0, BORDER_SUBTLE)),
                            )
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.allocate_exact_size(Vec2::new(36.0, 36.0), Sense::hover());
                                    ui.label("marsua");
                                });
                            });
                        egui::CentralPanel::default()
                            .frame(
                                egui::Frame::new()
                                    .fill(BG_BASE)
                                    .inner_margin(egui::Margin::symmetric(20, 12)),
                            )
                            .show(ui, |ui| {
                                let scroll_out = ScrollArea::vertical()
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        let gap = 12.0;
                                        let avail_w = ui.available_width();
                                        let left_w = (avail_w * 0.30).clamp(300.0, 380.0);
                                        let right_w = (avail_w - left_w - gap).max(360.0);
                                        let top_nat = top_left_h.max(top_right_h);
                                        let bottom_nat = bottom_left_h.max(bottom_right_h);
                                        let row_overhead = gap + ui.spacing().item_spacing.y * 2.0;
                                        let fill_extra = if top_nat > 0.0 && bottom_nat > 0.0 {
                                            (ui.available_height()
                                                - (top_nat + bottom_nat + row_overhead)
                                                - 2.0)
                                                .max(0.0)
                                        } else {
                                            0.0
                                        };
                                        let top_fill = (fill_extra * 0.55).floor();
                                        let bottom_fill = fill_extra - top_fill;
                                        let top_target_h = top_nat + top_fill;
                                        let power_extra = (top_target_h - top_right_h).max(0.0);
                                        let bat_footer_extra = (top_target_h - top_left_h).max(0.0);
                                        let mut ntl = 0.0_f32;
                                        let mut ntr = 0.0_f32;
                                        ui.horizontal_top(|ui| {
                                            ui.spacing_mut().item_spacing.x = gap;
                                            ui.allocate_ui_with_layout(
                                                Vec2::new(left_w, 0.0),
                                                Layout::top_down(Align::Min),
                                                |ui| {
                                                    ui.set_width(left_w);
                                                    ui.set_max_width(left_w);
                                                    let (nat, _) = card_frame_sized(ui, top_target_h, |ui| {
                                                        ui.horizontal(|ui| {
                                                            ui.label(RichText::new(s.battery).size(14.5).strong());
                                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                                pill(ui, "UPS · 400 W", ACCENT_VIOLET);
                                                            });
                                                        });
                                                        ui.add_space(6.0);
                                                        render_battery_soc_header(
                                                            ui,
                                                            "100%",
                                                            ACCENT_EMERALD,
                                                            None,
                                                            "4506 / 4506 Wh",
                                                            Some("DoD 88%"),
                                                            Some("tip"),
                                                            "Updated 23:06:31",
                                                        );
                                                        ui.add_space(6.0);
                                                        ui.allocate_exact_size(Vec2::new(ui.available_width(), 10.0), Sense::hover());
                                                        ui.add_space(8.0);
                                                        ui.separator();
                                                        ui.add_space(6.0);
                                                        for k in [s.soh, s.temperature, s.charge_allowed, s.discharge_allowed, s.est_runtime, s.since_last_grid] {
                                                            kv_row(ui, k, "99%".into(), ACCENT_EMERALD);
                                                        }
                                                        ui.add_space(2.0 + bat_footer_extra);
                                                        ui.separator();
                                                        ui.add_space(4.0);
                                                        kv_row(ui, s.wifi_network, "home-wifi".into(), TEXT_MUTED);
                                                    });
                                                    ntl = (nat - bat_footer_extra).max(0.0);
                                                },
                                            );
                                            ui.allocate_ui_with_layout(
                                                Vec2::new(right_w, 0.0),
                                                Layout::top_down(Align::Min),
                                                |ui| {
                                                    ui.set_width(right_w);
                                                    ui.set_max_width(right_w);
                                                    let cw = (right_w - gap) / 2.0;
                                                    let mut kr = Rect::NOTHING;
                                                    ui.horizontal_top(|ui| {
                                                        ui.spacing_mut().item_spacing.x = gap;
                                                        kr = kpi_card(ui, cw, s.backup_outlet_title, "260 W".into(), s.backup_live_load, ACCENT_CYAN);
                                                        kr = kr.union(kpi_card(ui, cw, s.grid_port_title, "0 W".into(), s.grid_bypass_est, ACCENT_EMERALD));
                                                    });
                                                    ui.add_space(gap);
                                                    let (_, pr) = card_frame_sized(ui, 0.0, |ui| {
                                                        ui.label(RichText::new(s.power_history).size(14.5).strong());
                                                        ui.add_space(8.0);
                                                        ui.allocate_exact_size(Vec2::new(ui.available_width(), 175.0 + power_extra), Sense::hover());
                                                    });
                                                    ntr = (pr.bottom() - kr.top() - power_extra).max(0.0);
                                                },
                                            );
                                        });
                                        ui.add_space(gap);
                                        let bottom_target_h = bottom_nat + bottom_fill;
                                        let soc_extra = (bottom_target_h - bottom_right_h).max(0.0);
                                        let mut nbl = 0.0_f32;
                                        let mut nbr = 0.0_f32;
                                        ui.horizontal_top(|ui| {
                                            ui.spacing_mut().item_spacing.x = gap;
                                            ui.allocate_ui_with_layout(
                                                Vec2::new(left_w, 0.0),
                                                Layout::top_down(Align::Min),
                                                |ui| {
                                                    ui.set_width(left_w);
                                                    ui.set_max_width(left_w);
                                                    let (nat, _) = card_frame_sized(ui, bottom_target_h, |ui| {
                                                        ui.label(RichText::new(s.mode).size(14.5).strong());
                                                        ui.add_space(7.0);
                                                        egui::ComboBox::from_id_salt("mode_sa_test")
                                                            .width(ui.available_width())
                                                            .selected_text(i18n::mode_display(lang, "UPS"))
                                                            .show_ui(ui, |_| {});
                                                        ui.add_space(4.0);
                                                        ui.label(RichText::new(i18n::ups_charge_power(lang, 400)).size(12.0));
                                                        ui.label(RichText::new(s.ups_charge_note).size(11.0));
                                                        ui.add_space(4.0);
                                                        ui.label(RichText::new(i18n::manual_raw_line(lang, Some(9), "00:00", "23:59", -400)).size(11.0));
                                                        ui.add_space(8.0);
                                                        ui.add_sized([ui.available_width(), 32.0], egui::Button::new(s.apply_mode));
                                                        if with_feedback {
                                                            ui.add_space(8.0);
                                                            ui.label(RichText::new(i18n::mode_feedback_text(lang, &ModeFeedback::Confirmed { mode: "UPS · 400 W".into() })).size(12.0));
                                                        }
                                                    });
                                                    nbl = nat;
                                                },
                                            );
                                            ui.allocate_ui_with_layout(
                                                Vec2::new(right_w, 0.0),
                                                Layout::top_down(Align::Min),
                                                |ui| {
                                                    ui.set_width(right_w);
                                                    ui.set_max_width(right_w);
                                                    let (nat, _) = card_frame_sized(ui, 0.0, |ui| {
                                                        ui.label(RichText::new(s.soc_history).size(14.5).strong());
                                                        ui.add_space(8.0);
                                                        ui.allocate_exact_size(Vec2::new(ui.available_width(), 120.0 + soc_extra), Sense::hover());
                                                    });
                                                    nbr = (nat - soc_extra).max(0.0);
                                                },
                                            );
                                        });
                                        top_left_h = ntl;
                                        top_right_h = ntr;
                                        bottom_left_h = nbl;
                                        bottom_right_h = nbr;
                                    });
                                content_h = scroll_out.content_size.y;
                                inner_h = scroll_out.inner_rect.height();
                            });
                    });
                    out.textures_delta.clear();
                }

                assert!(
                    content_h <= inner_h,
                    "{lang:?} fb={with_feedback}: ScrollArea overflow! content_h={content_h:.1} > inner_h={inner_h:.1}"
                );
                assert!(
                    inner_h - content_h <= 10.0,
                    "{lang:?} fb={with_feedback}: too much bottom gap! content_h={content_h:.1} inner_h={inner_h:.1}"
                );
            }
        }
    }
}
