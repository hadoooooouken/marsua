use crate::api::WorkerCommand;
use crate::config::Language;
use crate::i18n;
use eframe::egui::{self, ViewportCommand};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

pub struct TrayManager {
    tray: TrayIcon,
    show_item: MenuItem,
    refresh_item: MenuItem,
    quit_item: MenuItem,
    last_icon_key: Option<(bool, u8, usize)>,
}

impl TrayManager {
    pub fn new(
        ctx: egui::Context,
        cmd_tx: Sender<WorkerCommand>,
        allow_quit: Arc<AtomicBool>,
        lang: Language,
    ) -> Result<Self, String> {
        let s = i18n::tr(lang);
        let menu = Menu::new();
        let show_item = MenuItem::new(s.tray_open, true, None);
        let refresh_item = MenuItem::new(s.tray_refresh, true, None);
        let sep = PredefinedMenuItem::separator();
        let quit_item = MenuItem::new(s.tray_exit, true, None);

        let show_id = show_item.id().clone();
        let refresh_id = refresh_item.id().clone();
        let quit_id = quit_item.id().clone();

        menu.append(&show_item).map_err(|e| e.to_string())?;
        menu.append(&refresh_item).map_err(|e| e.to_string())?;
        menu.append(&sep).map_err(|e| e.to_string())?;
        menu.append(&quit_item).map_err(|e| e.to_string())?;

        let icon = build_battery_icon(None, false)?;
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_tooltip(s.tray_connecting)
            .with_icon(icon)
            .build()
            .map_err(|e| e.to_string())?;

        // Global handlers run directly from the Windows message loop even when the main
        // window is hidden, so tray clicks and menu items always wake winit.
        let ctx_menu = ctx.clone();
        let cmd_tx_menu = cmd_tx;
        let allow_quit_menu = allow_quit;
        MenuEvent::set_event_handler(Some(Arc::new(move |ev: MenuEvent| {
            if ev.id == show_id {
                show_main_window(&ctx_menu);
            } else if ev.id == refresh_id {
                let _ = cmd_tx_menu.send(WorkerCommand::RefreshNow);
            } else if ev.id == quit_id {
                allow_quit_menu.store(true, Ordering::SeqCst);
                let _ = cmd_tx_menu.send(WorkerCommand::Shutdown);
                ctx_menu.send_viewport_cmd(ViewportCommand::Close);
                ctx_menu.request_repaint();
            }
        })));

        let ctx_tray = ctx;
        TrayIconEvent::set_event_handler(Some(move |ev: TrayIconEvent| {
            if matches!(
                ev,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                show_main_window(&ctx_tray);
            }
        }));

        Ok(Self {
            tray,
            show_item,
            refresh_item,
            quit_item,
            last_icon_key: None,
        })
    }

    pub fn set_language(&self, lang: Language) {
        let s = i18n::tr(lang);
        self.show_item.set_text(s.tray_open);
        self.refresh_item.set_text(s.tray_refresh);
        self.quit_item.set_text(s.tray_exit);
    }

    pub fn update_status(&mut self, soc: Option<f64>, online: bool, tooltip: &str) {
        let _ = self.tray.set_tooltip(Some(tooltip));
        let key = if !online {
            (false, 0, 0)
        } else {
            let v = soc.unwrap_or(0.0).clamp(0.0, 100.0);
            let band = if v >= 50.0 {
                2
            } else if v >= 20.0 {
                1
            } else {
                0
            };
            let fill_h = ((v / 100.0) * 15.0).round() as usize;
            (true, band, fill_h)
        };
        if self.last_icon_key != Some(key) {
            if let Ok(icon) = build_battery_icon(soc, online) {
                let _ = self.tray.set_icon(Some(icon));
            }
            self.last_icon_key = Some(key);
        }
    }
}

pub fn clear_event_handlers() {
    MenuEvent::set_event_handler(None);
    TrayIconEvent::set_event_handler::<fn(TrayIconEvent)>(None);
}

pub fn show_main_window(ctx: &egui::Context) {
    ctx.send_viewport_cmd(ViewportCommand::Visible(true));
    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(ViewportCommand::Focus);
    ctx.request_repaint();
}

/// Generate a crisp 32x32 RGBA battery icon directly in memory.
pub fn build_battery_icon(soc: Option<f64>, online: bool) -> Result<Icon, String> {
    let size: usize = 32;
    let mut rgba = vec![0u8; size * size * 4];

    let set_px = |buf: &mut [u8], x: usize, y: usize, color: [u8; 4]| {
        if x < size && y < size {
            let i = (y * size + x) * 4;
            buf[i..i + 4].copy_from_slice(&color);
        }
    };

    let bg = [18, 24, 38, 255];
    let border = if online {
        [148, 163, 184, 255]
    } else {
        [100, 116, 139, 255]
    };
    let fill = if !online {
        [100, 116, 139, 255]
    } else {
        match soc.unwrap_or(0.0) {
            v if v >= 50.0 => [16, 185, 129, 255],  // emerald
            v if v >= 20.0 => [245, 158, 11, 255],  // amber
            _ => [239, 68, 68, 255],                // red
        }
    };

    // Rounded-ish background badge
    for y in 1..31 {
        for x in 1..31 {
            let corner = (x == 1 || x == 30) && (y == 1 || y == 30);
            if !corner {
                set_px(&mut rgba, x, y, bg);
            }
        }
    }

    // Battery cap (top)
    for y in 4..7 {
        for x in 12..20 {
            set_px(&mut rgba, x, y, border);
        }
    }

    // Battery outline
    for y in 7..28 {
        for x in 7..25 {
            let on_edge = x == 7 || x == 8 || x == 23 || x == 24 || y == 7 || y == 8 || y == 26 || y == 27;
            if on_edge {
                set_px(&mut rgba, x, y, border);
            }
        }
    }

    // Fill level inside battery (y: 10..25 => 15 pixels height)
    let ratio = if online {
        (soc.unwrap_or(0.0) / 100.0).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let fill_h = (ratio * 15.0).round() as usize;
    let y_start = 25 - fill_h;
    for y in y_start..25 {
        for x in 10..22 {
            set_px(&mut rgba, x, y, fill);
        }
    }

    Icon::from_rgba(rgba, size as u32, size as u32).map_err(|e| e.to_string())
}
