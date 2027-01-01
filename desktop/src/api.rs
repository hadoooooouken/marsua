use crate::config::{AppConfig, Language};
use crate::history::{HistorySample, HistoryStore};
use chrono::{DateTime, Duration as ChronoDuration, Local};
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::net::UdpSocket;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Default)]
pub struct DeviceInfo {
    pub device: Option<String>,
    pub ver: Option<u64>,
    #[allow(dead_code)]
    pub ble_mac: Option<String>,
    #[allow(dead_code)]
    pub wifi_mac: Option<String>,
    pub wifi_name: Option<String>,
    #[allow(dead_code)]
    pub ip: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ModeStatus {
    pub mode: Option<String>,
    pub ongrid_power: Option<f64>,
    pub offgrid_power: Option<f64>,
    pub bat_soc: Option<f64>,
    pub time_num: Option<i64>,
    pub enable: Option<bool>,
    pub week_set: Option<u64>,
    pub start_time: Option<String>,
    pub end_time: Option<String>,
    pub power: Option<i64>,
}

impl ModeStatus {
    /// The Marstek mobile app stores "UPS + Charge Power" as a 24/7
    /// Manual charge schedule in slot #9 (00:00–23:59, week_set=127, power<0).
    pub fn ups_charge_power_w(&self) -> Option<i64> {
        if self.mode.as_deref() != Some("Manual") {
            return None;
        }
        if self.time_num != Some(9) || self.enable != Some(true) || self.week_set != Some(127) {
            return None;
        }
        if self.start_time.as_deref() != Some("00:00") || self.end_time.as_deref() != Some("23:59") {
            return None;
        }
        let p = self.power?;
        if p < 0 { Some(-p) } else { None }
    }

    pub fn display_label(&self) -> Option<String> {
        self.display_label_lang(Language::En)
    }

    pub fn display_label_lang(&self, lang: Language) -> Option<String> {
        if let Some(w) = self.ups_charge_power_w() {
            let unit = crate::i18n::tr(lang).unit_w;
            return Some(format!("UPS · {w} {unit}"));
        }
        self.mode.clone()
    }
}

#[derive(Debug, Clone, Default)]
pub struct BatStatus {
    pub soc: Option<f64>,
    pub charg_flag: Option<bool>,
    pub dischrg_flag: Option<bool>,
    pub bat_temp: Option<f64>,
    pub bat_capacity: Option<f64>,
    pub rated_capacity: Option<f64>,
    pub bat_soh: Option<f64>,
    #[allow(dead_code)]
    pub bat_total_input_energy: Option<f64>,
    pub bat_total_output_energy: Option<f64>,
    #[allow(dead_code)]
    pub backup_input_energy: Option<f64>,
    pub backup_output_energy: Option<f64>,
}

#[derive(Debug, Clone, Default)]
pub struct EsStatus {
    pub bat_soc: Option<f64>,
    pub bat_cap: Option<f64>,
    pub pv_power: Option<f64>,
    pub ongrid_power: Option<f64>,
    pub offgrid_power: Option<f64>,
    #[allow(dead_code)]
    pub total_pv_energy: Option<f64>,
    #[allow(dead_code)]
    pub total_grid_output_energy: Option<f64>,
    #[allow(dead_code)]
    pub total_grid_input_energy: Option<f64>,
    #[allow(dead_code)]
    pub total_load_energy: Option<f64>,
}

#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub ts: Option<DateTime<Local>>,
    pub last_ok_ts: Option<DateTime<Local>>,
    pub latency_ms: Option<u128>,
    pub online: bool,
    pub is_likely_bypass: bool,
    pub last_error: Option<String>,
    pub device: Option<DeviceInfo>,
    pub mode: Option<ModeStatus>,
    pub bat: Option<BatStatus>,
    pub es: Option<EsStatus>,
    pub raw_json: BTreeMap<String, String>,
}

pub const GRID_IMPORT_THRESHOLD_W: f64 = -5.0;
pub const GRID_IDLE_ABS_THRESHOLD_W: f64 = 5.0;
pub const BYPASS_SOC_THRESHOLD: f64 = 99.0;
pub const BYPASS_ENTER_DELTA_WH: f64 = 15.0;
const BYPASS_CAP_DROP_RESET_WH: f64 = 5.0;
pub const BYPASS_MAX_GAP_SECS: i64 = 15 * 60;
const COUNTER_RESET_EPS: f64 = 1e-6;

#[derive(Debug, Clone, Copy)]
struct BypassBaseline {
    backup_output_energy: Option<f64>,
    bat_capacity: Option<f64>,
    bat_total_output_energy: Option<f64>,
}

#[derive(Debug, Clone, Copy)]
pub struct BypassInput {
    pub ts: DateTime<Local>,
    pub online: bool,
    pub ongrid_w: Option<f64>,
    pub soc: Option<f64>,
    pub bat_capacity: Option<f64>,
    pub bat_total_output_energy: Option<f64>,
    pub backup_output_energy: Option<f64>,
    pub recorded_bypass: Option<bool>,
}

/// Stateful detector that infers grid bypass when `ongrid_power` stays 0 W at >=99% SoC.
#[derive(Debug, Clone, Default)]
pub struct BypassTracker {
    baseline: Option<BypassBaseline>,
    active: bool,
    was_charging: bool,
    last_valid_ts: Option<DateTime<Local>>,
    last_valid_soc: Option<f64>,
}

impl BypassTracker {
    pub fn from_history(samples: &[HistorySample]) -> Self {
        let mut tracker = Self::default();
        for s in samples {
            tracker.update(BypassInput {
                ts: s.ts,
                online: true,
                ongrid_w: s.ongrid_w,
                soc: s.soc,
                bat_capacity: s.capacity_wh,
                bat_total_output_energy: s.bat_total_output_energy,
                backup_output_energy: s.backup_output_energy,
                recorded_bypass: s.bypass,
            });
        }
        tracker
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn update(&mut self, input: BypassInput) -> Option<bool> {
        if !input.online {
            return Some(false);
        }

        let has_energy = input.bat_capacity.is_some() && input.backup_output_energy.is_some();

        if let Some(prev_ts) = self.last_valid_ts {
            let gap = input.ts - prev_ts;
            if gap < ChronoDuration::zero() {
                self.baseline = None;
                self.active = false;
                self.was_charging = false;
                if !has_energy {
                    self.last_valid_ts = None;
                    self.last_valid_soc = None;
                }
            } else if gap > ChronoDuration::seconds(BYPASS_MAX_GAP_SECS) {
                let prev_soc_full = self.last_valid_soc.is_some_and(|s| s >= BYPASS_SOC_THRESHOLD);
                let cur_soc_full = input.soc.is_some_and(|s| s >= BYPASS_SOC_THRESHOLD);
                let cur_idle = input
                    .ongrid_w
                    .is_some_and(|w| w.abs() <= GRID_IDLE_ABS_THRESHOLD_W);
                let cross_gap_bypass = has_energy
                    && input.recorded_bypass != Some(false)
                    && prev_soc_full
                    && cur_soc_full
                    && cur_idle
                    && self.baseline.is_some_and(|base| {
                        let (
                            Some(prev_cap),
                            Some(cur_cap),
                            Some(prev_backup),
                            Some(cur_backup),
                            Some(prev_bat_out),
                            Some(cur_bat_out),
                        ) = (
                            base.bat_capacity,
                            input.bat_capacity,
                            base.backup_output_energy,
                            input.backup_output_energy,
                            base.bat_total_output_energy,
                            input.bat_total_output_energy,
                        )
                        else {
                            return false;
                        };
                        (cur_cap - prev_cap) > -BYPASS_CAP_DROP_RESET_WH
                            && (cur_backup - prev_backup) >= BYPASS_ENTER_DELTA_WH
                            && (cur_bat_out - prev_bat_out).abs() <= COUNTER_RESET_EPS
                    });

                if cross_gap_bypass {
                    self.active = true;
                    self.was_charging = false;
                    self.baseline = Some(BypassBaseline {
                        backup_output_energy: input.backup_output_energy,
                        bat_capacity: input.bat_capacity,
                        bat_total_output_energy: input.bat_total_output_energy,
                    });
                    self.last_valid_ts = Some(input.ts);
                    self.last_valid_soc = input.soc;
                    return Some(true);
                }

                if !has_energy {
                    let is_charging = input
                        .ongrid_w
                        .is_some_and(|w| w < GRID_IMPORT_THRESHOLD_W);
                    let is_exporting = input
                        .ongrid_w
                        .is_some_and(|w| w > GRID_IDLE_ABS_THRESHOLD_W);
                    let is_low_soc = input.soc.is_some_and(|s| s < BYPASS_SOC_THRESHOLD);
                    if input.recorded_bypass != Some(false)
                        && !is_charging
                        && !is_exporting
                        && !is_low_soc
                    {
                        self.active = false;
                        self.was_charging = false;
                        return None;
                    }
                }

                self.baseline = None;
                self.active = false;
                self.was_charging = false;
                if !has_energy {
                    self.last_valid_ts = None;
                    self.last_valid_soc = None;
                }
            }
        }

        // Active grid import (charging): remember it so idle transition at >=99% SoC stays on-grid,
        // and keep the last battery readings to catch a discharge step right after grid loss.
        if input
            .ongrid_w
            .is_some_and(|w| w < GRID_IMPORT_THRESHOLD_W)
        {
            if has_energy {
                self.last_valid_ts = Some(input.ts);
                self.last_valid_soc = input.soc;
            }
            self.was_charging = true;
            self.active = false;
            let prev = self.baseline;
            let bat_capacity = input
                .bat_capacity
                .or_else(|| prev.and_then(|b| b.bat_capacity));
            let bat_total_output_energy = input
                .bat_total_output_energy
                .or_else(|| prev.and_then(|b| b.bat_total_output_energy));
            self.baseline = if bat_capacity.is_some() || bat_total_output_energy.is_some() {
                Some(BypassBaseline {
                    backup_output_energy: None,
                    bat_capacity,
                    bat_total_output_energy,
                })
            } else {
                None
            };
            return Some(false);
        }

        // Active grid export.
        if input
            .ongrid_w
            .is_some_and(|w| w > GRID_IDLE_ABS_THRESHOLD_W)
        {
            if has_energy {
                self.last_valid_ts = Some(input.ts);
                self.last_valid_soc = input.soc;
            }
            self.was_charging = false;
            self.active = false;
            self.baseline = None;
            return Some(false);
        }

        // Immediate exit if SoC drops below threshold.
        if input.soc.is_some_and(|s| s < BYPASS_SOC_THRESHOLD) {
            if has_energy {
                self.last_valid_ts = Some(input.ts);
                self.last_valid_soc = input.soc;
            }
            self.was_charging = false;
            self.active = false;
            self.baseline = None;
            return Some(false);
        }

        // Ignore incomplete polls (missing capacity_wh or backup_output_energy)
        // so we neither break baseline/active nor persist a false `bypass: false`.
        if !has_energy {
            return None;
        }

        self.last_valid_ts = Some(input.ts);
        self.last_valid_soc = input.soc;

        // Check battery discharge / counter reset against baseline.
        if let Some(base) = self.baseline {
            let cap_dropped = match (base.bat_capacity, input.bat_capacity) {
                (Some(b), Some(cur)) => cur - b <= -BYPASS_CAP_DROP_RESET_WH,
                _ => false,
            };
            let bat_out_grew = match (base.bat_total_output_energy, input.bat_total_output_energy) {
                (Some(b), Some(cur)) => cur > b + 0.001,
                _ => false,
            };
            if cap_dropped || bat_out_grew {
                self.was_charging = false;
                self.active = false;
                self.baseline = None;
                return Some(false);
            }

            let backup_reset = match (base.backup_output_energy, input.backup_output_energy) {
                (Some(b), Some(cur)) => cur + COUNTER_RESET_EPS < b,
                _ => false,
            };
            let bat_out_reset = match (base.bat_total_output_energy, input.bat_total_output_energy)
            {
                (Some(b), Some(cur)) => cur + COUNTER_RESET_EPS < b,
                _ => false,
            };
            if backup_reset || bat_out_reset {
                self.was_charging = false;
                self.active = false;
                self.baseline = input.bat_capacity.map(|cap| BypassBaseline {
                    backup_output_energy: input.backup_output_energy,
                    bat_capacity: Some(cap),
                    bat_total_output_energy: input.bat_total_output_energy,
                });
                return Some(false);
            }
        }

        // Honor explicit false from history without affecting legacy `None` records.
        if input.recorded_bypass == Some(false) {
            if self.active {
                self.baseline = None;
            }
            self.active = false;
            self.was_charging = false;
        }

        let is_idle = input
            .ongrid_w
            .is_some_and(|w| w.abs() <= GRID_IDLE_ABS_THRESHOLD_W);
        let is_full = input.soc.is_some_and(|s| s >= BYPASS_SOC_THRESHOLD);

        // Preserve latched/charging state on partial poll misses (ongrid_w or soc missing).
        if !is_idle || !is_full {
            return Some(self.active);
        }

        // Transition charging -> idle at >=99% SoC inherits on-grid/bypass until battery drops.
        if self.was_charging {
            self.active = true;
            self.was_charging = false;
        }

        // Restore persisted bypass latch when warming up from history.
        if input.recorded_bypass == Some(true) {
            self.active = true;
        }

        match self.baseline.as_mut() {
            None => {
                if let Some(cap) = input.bat_capacity {
                    self.baseline = Some(BypassBaseline {
                        backup_output_energy: input.backup_output_energy,
                        bat_capacity: Some(cap),
                        bat_total_output_energy: input.bat_total_output_energy,
                    });
                }
            }
            Some(base) => {
                if let Some(cap) = input.bat_capacity {
                    // Track high-water mark so trickle top-off doesn't mask a subsequent drop.
                    if base.bat_capacity.is_none_or(|b| cap > b) {
                        base.bat_capacity = Some(cap);
                    }
                }
                if base.backup_output_energy.is_none() && input.backup_output_energy.is_some() {
                    base.backup_output_energy = input.backup_output_energy;
                }
                if base.bat_total_output_energy.is_none()
                    && input.bat_total_output_energy.is_some()
                {
                    base.bat_total_output_energy = input.bat_total_output_energy;
                }

                if !self.active
                    && input.recorded_bypass != Some(false)
                    && let (Some(b_backup), Some(cur_backup)) =
                        (base.backup_output_energy, input.backup_output_energy)
                    && cur_backup - b_backup >= BYPASS_ENTER_DELTA_WH
                {
                    self.active = true;
                }
            }
        }

        Some(self.active)
    }
}

pub fn normalize_zero(v: f64) -> f64 {
    if v.abs() <= 0.5 { 0.0 } else { v }
}

pub fn normalize_zero_tenths(v: f64) -> f64 {
    if v.abs() <= 0.05 { 0.0 } else { v }
}

impl Snapshot {
    pub fn soc(&self) -> Option<f64> {
        self.bat
            .as_ref()
            .and_then(|b| b.soc)
            .or_else(|| self.es.as_ref().and_then(|e| e.bat_soc))
            .or_else(|| self.mode.as_ref().and_then(|m| m.bat_soc))
    }

    pub fn offgrid_w(&self) -> Option<f64> {
        self.es
            .as_ref()
            .and_then(|e| e.offgrid_power)
            .or_else(|| self.mode.as_ref().and_then(|m| m.offgrid_power))
    }

    pub fn ongrid_w(&self) -> Option<f64> {
        self.es
            .as_ref()
            .and_then(|e| e.ongrid_power)
            .or_else(|| self.mode.as_ref().and_then(|m| m.ongrid_power))
    }

    pub fn pv_w(&self) -> Option<f64> {
        self.es.as_ref().and_then(|e| e.pv_power)
    }

    pub fn mode_name(&self) -> Option<String> {
        self.mode.as_ref().and_then(|m| m.mode.clone())
    }

    pub fn ups_charge_power_w(&self) -> Option<i64> {
        self.mode.as_ref().and_then(|m| m.ups_charge_power_w())
    }

    pub fn mode_display_label(&self) -> Option<String> {
        self.mode.as_ref().and_then(|m| m.display_label())
    }

    pub fn mode_display_label_lang(&self, lang: Language) -> Option<String> {
        self.mode.as_ref().and_then(|m| m.display_label_lang(lang))
    }

    pub fn has_telemetry(&self) -> bool {
        self.soc().is_some()
            || self.offgrid_w().is_some()
            || self.ongrid_w().is_some()
            || self.mode_name().is_some()
    }
}

#[derive(Debug, Clone)]
pub enum WorkerCommand {
    RefreshNow,
    ClearHistory,
    RebuildBypass,
    UpdateConfig(AppConfig),
    SetMode {
        mode: String,
        passive_power: Option<i64>,
        passive_cd_time: Option<u64>,
    },
    Shutdown,
}

pub const MAX_LOGS: usize = 300;
const MODE_CONFIRM_CHECKS: u8 = 2;

#[derive(Debug, Clone)]
pub enum ModeFeedback {
    Accepted { mode: String },
    Rejected { mode: String, err: String },
    SendFailed { err: String },
    Confirmed { mode: String },
    Unconfirmed { got: Option<String>, online: bool },
}

impl ModeFeedback {
    pub fn is_ok(&self) -> bool {
        matches!(self, ModeFeedback::Accepted { .. } | ModeFeedback::Confirmed { .. })
    }
}

pub fn is_confirmed_feedback_stale(feedback: &Option<ModeFeedback>, snap: &Snapshot) -> bool {
    let Some(ModeFeedback::Confirmed { mode }) = feedback else {
        return false;
    };
    if !snap.online {
        return false;
    }
    snap.mode_display_label()
        .is_some_and(|actual| actual != *mode)
}

pub struct SharedState {
    pub snapshot: Snapshot,
    pub history: HistoryStore,
    pub logs: VecDeque<String>,
    pub mode_feedback: Option<ModeFeedback>,
    pub pending_mode: Option<String>,
    pending_mode_checks: u8,
    pub snapshot_seq: u64,
    pub feedback_seq: u64,
    pub endpoint_gen: u64,
    pub active_ip: String,
    pub active_port: u16,
    pub active_poll_interval_secs: u64,
}

impl SharedState {
    pub fn new(history: HistoryStore) -> Self {
        Self {
            snapshot: Snapshot::default(),
            history,
            logs: VecDeque::with_capacity(MAX_LOGS),
            mode_feedback: None,
            pending_mode: None,
            pending_mode_checks: 0,
            snapshot_seq: 0,
            feedback_seq: 0,
            endpoint_gen: 0,
            active_ip: String::new(),
            active_port: 30000,
            active_poll_interval_secs: 15,
        }
    }

    pub fn push_log(&mut self, line: String) {
        self.logs.push_front(line);
        if self.logs.len() > MAX_LOGS {
            self.logs.pop_back();
        }
    }

    pub fn begin_mode_change(&mut self) {
        self.clear_pending_mode();
        self.mode_feedback = None;
        self.feedback_seq = self.feedback_seq.wrapping_add(1);
    }

    pub fn reset_for_endpoint_change(&mut self) {
        self.endpoint_gen = self.endpoint_gen.wrapping_add(1);
        self.snapshot = Snapshot::default();
        self.snapshot_seq = self.snapshot_seq.wrapping_add(1);
        self.clear_pending_mode();
        self.mode_feedback = None;
        self.feedback_seq = self.feedback_seq.wrapping_add(1);
    }

    pub fn clear_mode_feedback(&mut self) {
        if self.mode_feedback.take().is_some() {
            self.feedback_seq = self.feedback_seq.wrapping_add(1);
        }
    }

    pub fn clear_stale_confirmed_feedback(&mut self, fresh_snap: &Snapshot) {
        if is_confirmed_feedback_stale(&self.mode_feedback, fresh_snap) {
            self.clear_mode_feedback();
        }
    }

    fn clear_pending_mode(&mut self) {
        self.pending_mode = None;
        self.pending_mode_checks = 0;
    }

    fn set_mode_feedback(&mut self, feedback: ModeFeedback) {
        self.mode_feedback = Some(feedback);
        self.feedback_seq = self.feedback_seq.wrapping_add(1);
    }
}

pub struct PollerHandle {
    pub cmd_tx: Sender<WorkerCommand>,
    pub shared: Arc<Mutex<SharedState>>,
}

const INTER_CALL_DELAY: Duration = Duration::from_millis(750);
const MAX_ENDPOINT_MISSES: u8 = 3;

#[derive(Default)]
struct PollerCache {
    device: Option<DeviceInfo>,
    last_device_poll: Option<Instant>,
    last_ok_ts: Option<DateTime<Local>>,
    mode: Option<ModeStatus>,
    mode_misses: u8,
    bat: Option<BatStatus>,
    bat_misses: u8,
    es: Option<EsStatus>,
    es_misses: u8,
    bypass: BypassTracker,
    raw: BTreeMap<String, String>,
}

impl PollerCache {
    fn update_slot<T: Clone>(slot: &mut Option<T>, misses: &mut u8, fresh: Option<&T>) {
        if let Some(value) = fresh {
            *slot = Some(value.clone());
            *misses = 0;
        } else {
            *misses = misses.saturating_add(1);
            if *misses >= MAX_ENDPOINT_MISSES {
                *slot = None;
            }
        }
    }

    fn clear_telemetry(&mut self) {
        self.mode = None;
        self.mode_misses = 0;
        self.bat = None;
        self.bat_misses = 0;
        self.es = None;
        self.es_misses = 0;
    }

    fn clear_all(&mut self) {
        self.device = None;
        self.last_device_poll = None;
        self.last_ok_ts = None;
        self.clear_telemetry();
        self.bypass.reset();
        self.raw.clear();
    }
}

pub fn spawn_poller(
    initial_cfg: AppConfig,
    history: HistoryStore,
    ctx: eframe::egui::Context,
) -> PollerHandle {
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let initial_bypass = BypassTracker::from_history(&history.samples);
    let mut initial_shared = SharedState::new(history);
    initial_shared.active_ip = initial_cfg.ip.clone();
    initial_shared.active_port = initial_cfg.port;
    initial_shared.active_poll_interval_secs = initial_cfg.poll_interval_secs;
    let shared = Arc::new(Mutex::new(initial_shared));
    let shared_worker = Arc::clone(&shared);

    thread::spawn(move || {
        let mut cfg = initial_cfg;
        let mut req_id: u64 = 1;
        let mut cache = PollerCache {
            bypass: initial_bypass,
            ..Default::default()
        };
        let mut last_poll: Option<Instant> = None;
        let mut last_rpc_at: Option<Instant> = None;
        let mut socket: Option<UdpSocket> = None;
        let mut pending_cmds: VecDeque<WorkerCommand> = VecDeque::new();

        let emit_log = |msg: String| {
            let line = format!("[{}] {}", Local::now().format("%H:%M:%S"), msg);
            if let Ok(mut s) = shared_worker.lock() {
                s.push_log(line);
            }
            ctx.request_repaint();
        };

        emit_log(format!(
            "Polling {}:{} (interval {}s, shared UDP socket, {}ms spacing)",
            cfg.ip,
            cfg.port,
            cfg.poll_interval_secs,
            INTER_CALL_DELAY.as_millis()
        ));

        loop {
            let mut force_poll = false;
            let mut force_device = false;
            let interval = Duration::from_secs(cfg.poll_interval_secs.max(5));
            let wait_timeout = match last_poll {
                None => Duration::from_millis(0),
                Some(t) => {
                    let elapsed = t.elapsed();
                    if elapsed >= interval {
                        Duration::from_millis(0)
                    } else {
                        (interval - elapsed).min(Duration::from_millis(250))
                    }
                }
            };

            let recv_result = match pending_cmds.pop_front() {
                Some(cmd) => Ok(cmd),
                None => cmd_rx.recv_timeout(wait_timeout),
            };

            match recv_result {
                Ok(WorkerCommand::RefreshNow) => {
                    force_poll = true;
                    force_device = true;
                }
                Ok(WorkerCommand::ClearHistory) => {
                    cache.bypass.reset();
                }
                Ok(WorkerCommand::RebuildBypass) => {
                    if let Ok(s) = shared_worker.lock() {
                        cache.bypass = BypassTracker::from_history(&s.history.samples);
                    }
                }
                Ok(WorkerCommand::UpdateConfig(new_cfg)) => {
                    let endpoint_changed = new_cfg.ip != cfg.ip || new_cfg.port != cfg.port;
                    if let Ok(mut s) = shared_worker.lock() {
                        s.history.set_persist(new_cfg.persist_history);
                        s.active_ip = new_cfg.ip.clone();
                        s.active_port = new_cfg.port;
                        s.active_poll_interval_secs = new_cfg.poll_interval_secs;
                        if endpoint_changed {
                            s.reset_for_endpoint_change();
                        }
                    }
                    emit_log(format!(
                        "Settings updated: {}:{} · interval {}s · CT={}",
                        new_cfg.ip,
                        new_cfg.port,
                        new_cfg.poll_interval_secs,
                        if new_cfg.poll_em_meter { "on" } else { "off" }
                    ));
                    if endpoint_changed {
                        cache.clear_all();
                        socket = None;
                        last_rpc_at = None;
                    }
                    if !new_cfg.poll_em_meter {
                        cache.raw.remove("EM.GetStatus");
                    }
                    cfg = new_cfg;
                    force_poll = true;
                    force_device = true;
                }
                Ok(WorkerCommand::SetMode {
                    mode,
                    passive_power,
                    passive_cd_time,
                }) => {
                    let params = build_set_mode_params(&mode, passive_power, passive_cd_time);
                    emit_log(format!("Sending ES.SetMode → {mode}"));
                    match rpc_call(
                        &mut socket,
                        &cfg,
                        &mut req_id,
                        &mut last_rpc_at,
                        "ES.SetMode",
                        params,
                    ) {
                        Ok((val, _ms)) => {
                            let accepted = is_set_mode_accepted(&val);
                            if accepted {
                                if let Ok(mut s) = shared_worker.lock() {
                                    s.pending_mode = Some(mode.clone());
                                    s.pending_mode_checks = MODE_CONFIRM_CHECKS;
                                    s.set_mode_feedback(ModeFeedback::Accepted {
                                        mode: mode.clone(),
                                    });
                                }
                                emit_log(format!("ES.SetMode accepted ({mode})"));
                                if let Some(cmd) =
                                    wait_for_cmd(&cmd_rx, Duration::from_millis(1400))
                                {
                                    pending_cmds.push_back(cmd);
                                    continue;
                                }
                                force_poll = true;
                            } else {
                                let err_text = val
                                    .get("error")
                                    .map(|e| e.to_string())
                                    .unwrap_or_else(|| val.to_string());
                                if let Ok(mut s) = shared_worker.lock() {
                                    s.clear_pending_mode();
                                    s.set_mode_feedback(ModeFeedback::Rejected {
                                        mode: mode.clone(),
                                        err: err_text.clone(),
                                    });
                                }
                                emit_log(format!("ES.SetMode rejected: {err_text}"));
                                ctx.request_repaint();
                                if let Some(cmd) = wait_for_cmd(&cmd_rx, INTER_CALL_DELAY) {
                                    pending_cmds.push_back(cmd);
                                    continue;
                                }
                            }
                        }
                        Err(e) => {
                            if let Ok(mut s) = shared_worker.lock() {
                                s.clear_pending_mode();
                                s.set_mode_feedback(ModeFeedback::SendFailed {
                                    err: e.clone(),
                                });
                            }
                            emit_log(format!("ES.SetMode error: {e}"));
                        }
                    }
                    ctx.request_repaint();
                }
                Ok(WorkerCommand::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                    break;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }

            let due = last_poll.is_none_or(|t| t.elapsed() >= interval);
            if force_poll || due {
                let poll_endpoint_gen = shared_worker
                    .lock()
                    .map(|s| s.endpoint_gen)
                    .unwrap_or(0);
                let need_device = force_device
                    || cache.device.is_none()
                    || cache
                        .last_device_poll
                        .is_none_or(|t| t.elapsed() >= Duration::from_secs(300));
                let (snap, fresh_snap, bypass_sample, errors) = match poll_once(
                    &mut socket,
                    &cfg,
                    &mut req_id,
                    &mut last_rpc_at,
                    &mut cache,
                    need_device,
                    &cmd_rx,
                ) {
                    PollOutcome::Finished {
                        snap,
                        fresh_snap,
                        bypass_sample,
                        errors,
                    } => (snap, fresh_snap, bypass_sample, errors),
                    PollOutcome::Interrupted(cmd) => {
                        pending_cmds.push_back(cmd);
                        continue;
                    }
                };
                while let Ok(cmd) = cmd_rx.try_recv() {
                    pending_cmds.push_back(cmd);
                }
                let stale_by_cmd = pending_cmds.iter().any(|c| {
                    matches!(c, WorkerCommand::Shutdown)
                        || matches!(
                            c,
                            WorkerCommand::UpdateConfig(new_cfg)
                                if new_cfg.ip != cfg.ip || new_cfg.port != cfg.port
                        )
                });
                if stale_by_cmd {
                    continue;
                }
                last_poll = Some(Instant::now());
                let log_msg = if snap.online {
                    let bypass_tag = if snap.is_likely_bypass {
                        " [bypass]"
                    } else {
                        ""
                    };
                    format!(
                        "OK ({} ms): mode={}, SoC={}%, offgrid={} W, ongrid={} W, T={}°C{bypass_tag}",
                        snap.latency_ms.unwrap_or(0),
                        snap.mode_name().unwrap_or_else(|| "—".into()),
                        snap.soc()
                            .map(|v| format!("{v:.0}"))
                            .unwrap_or_else(|| "—".into()),
                        snap.offgrid_w()
                            .map(|v| format!("{:.0}", normalize_zero(v)))
                            .unwrap_or_else(|| "—".into()),
                        snap.ongrid_w()
                            .map(|v| format!("{:.0}", normalize_zero(v)))
                            .unwrap_or_else(|| "—".into()),
                        snap.bat
                            .as_ref()
                            .and_then(|b| b.bat_temp)
                            .map(|v| format!("{:.1}", normalize_zero_tenths(v)))
                            .unwrap_or_else(|| "—".into()),
                    )
                } else {
                    snap.last_error
                        .as_ref()
                        .map(|err| format!("Offline: {err}"))
                        .unwrap_or_default()
                };

                if let Ok(mut s) = shared_worker.lock() {
                    if s.endpoint_gen != poll_endpoint_gen {
                        continue;
                    }
                    if fresh_snap.online && fresh_snap.has_telemetry() {
                        let sample = HistorySample {
                            ts: fresh_snap.ts.unwrap_or_else(Local::now),
                            soc: fresh_snap.soc(),
                            capacity_wh: fresh_snap.bat.as_ref().and_then(|b| b.bat_capacity),
                            temp_c: fresh_snap.bat.as_ref().and_then(|b| b.bat_temp),
                            offgrid_w: fresh_snap.offgrid_w(),
                            ongrid_w: fresh_snap.ongrid_w(),
                            pv_w: fresh_snap.pv_w(),
                            mode: fresh_snap.mode_name(),
                            soh: fresh_snap.bat.as_ref().and_then(|b| b.bat_soh),
                            backup_output_energy: fresh_snap
                                .bat
                                .as_ref()
                                .and_then(|b| b.backup_output_energy),
                            bat_total_output_energy: fresh_snap
                                .bat
                                .as_ref()
                                .and_then(|b| b.bat_total_output_energy),
                            bypass: bypass_sample,
                        };
                        s.history.push(sample);
                    }
                    if s.pending_mode.is_some() {
                        let confirmed = s
                            .pending_mode
                            .as_deref()
                            .and_then(|pending| confirm_pending_mode(pending, &fresh_snap));
                        if let Some(m) = confirmed {
                            s.set_mode_feedback(ModeFeedback::Confirmed { mode: m });
                            s.clear_pending_mode();
                        } else if s.pending_mode_checks > 0 {
                            s.pending_mode_checks -= 1;
                            if s.pending_mode_checks == 0 {
                                let got = if snap.online {
                                    fresh_snap
                                        .mode_display_label()
                                        .or_else(|| snap.mode_display_label())
                                } else {
                                    None
                                };
                                s.set_mode_feedback(ModeFeedback::Unconfirmed {
                                    got,
                                    online: snap.online,
                                });
                                s.clear_pending_mode();
                            }
                        }
                    } else {
                        s.clear_stale_confirmed_feedback(&fresh_snap);
                    }
                    let online = snap.online;
                    s.snapshot = snap;
                    s.snapshot_seq = s.snapshot_seq.wrapping_add(1);
                    let now_str = Local::now().format("%H:%M:%S");
                    if !log_msg.is_empty() {
                        s.push_log(format!("[{now_str}] {log_msg}"));
                    }
                    if online && !errors.is_empty() {
                        s.push_log(format!(
                            "[{now_str}] Partial poll errors: {}",
                            errors.join("; ")
                        ));
                    }
                }
                ctx.request_repaint();
            }
        }
    });

    PollerHandle { cmd_tx, shared }
}

fn is_set_mode_accepted(val: &Value) -> bool {
    let has_error = val.get("error").is_some_and(|e| !e.is_null());
    if has_error {
        return false;
    }
    match val.get("result").and_then(|r| r.get("set_result")) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        Some(_) => false,
        None => matches!(val.get("result"), Some(v) if !v.is_null() && v != &Value::Bool(false)),
    }
}

fn build_set_mode_params(
    mode: &str,
    passive_power: Option<i64>,
    passive_cd_time: Option<u64>,
) -> Value {
    match mode {
        "UPS" => json!({
            "id": 0,
            "config": {
                "mode": "UPS",
                "ups_cfg": { "enable": 1 }
            }
        }),
        "Passive" => json!({
            "id": 0,
            "config": {
                "mode": "Passive",
                "passive_cfg": {
                    "power": passive_power.unwrap_or(0),
                    "cd_time": passive_cd_time.unwrap_or(300)
                }
            }
        }),
        "Auto" => json!({
            "id": 0,
            "config": {
                "mode": "Auto",
                "auto_cfg": { "enable": 1 }
            }
        }),
        "AI" => json!({
            "id": 0,
            "config": {
                "mode": "AI",
                "ai_cfg": { "enable": 1 }
            }
        }),
        _ => json!({
            "id": 0,
            "config": {
                "mode": mode
            }
        }),
    }
}

enum PollOutcome {
    Finished {
        snap: Snapshot,
        fresh_snap: Snapshot,
        bypass_sample: Option<bool>,
        errors: Vec<String>,
    },
    Interrupted(WorkerCommand),
}

fn wait_for_cmd(cmd_rx: &Receiver<WorkerCommand>, delay: Duration) -> Option<WorkerCommand> {
    match cmd_rx.recv_timeout(delay) {
        Ok(cmd) => Some(cmd),
        Err(mpsc::RecvTimeoutError::Disconnected) => Some(WorkerCommand::Shutdown),
        Err(mpsc::RecvTimeoutError::Timeout) => None,
    }
}

fn pace_or_check_cmd(
    cmd_rx: &Receiver<WorkerCommand>,
    started: Instant,
    call_ok: bool,
) -> Option<WorkerCommand> {
    if call_ok {
        return wait_for_cmd(cmd_rx, INTER_CALL_DELAY);
    }
    if let Some(remaining) = INTER_CALL_DELAY.checked_sub(started.elapsed())
        && !remaining.is_zero()
    {
        wait_for_cmd(cmd_rx, remaining)
    } else {
        match cmd_rx.try_recv() {
            Ok(cmd) => Some(cmd),
            Err(mpsc::TryRecvError::Disconnected) => Some(WorkerCommand::Shutdown),
            Err(mpsc::TryRecvError::Empty) => None,
        }
    }
}

fn confirm_pending_mode(pending: &str, fresh_snap: &Snapshot) -> Option<String> {
    if !fresh_snap.online {
        return None;
    }
    if pending == "UPS" {
        if fresh_snap.mode_name().as_deref() == Some("UPS") {
            return Some("UPS".to_string());
        }
        if fresh_snap.ups_charge_power_w().is_some() {
            return fresh_snap.mode_display_label();
        }
        return None;
    }
    fresh_snap.mode_name().filter(|m| m == pending)
}

fn poll_once(
    socket: &mut Option<UdpSocket>,
    cfg: &AppConfig,
    req_id: &mut u64,
    last_rpc_at: &mut Option<Instant>,
    cache: &mut PollerCache,
    poll_device: bool,
    cmd_rx: &Receiver<WorkerCommand>,
) -> PollOutcome {
    let mut snap = Snapshot {
        ts: Some(Local::now()),
        last_ok_ts: cache.last_ok_ts,
        device: cache.device.clone(),
        ..Default::default()
    };
    let mut fresh_mode: Option<ModeStatus> = None;
    let mut fresh_bat: Option<BatStatus> = None;
    let mut fresh_es: Option<EsStatus> = None;
    let mut any_ok = false;
    let mut consecutive_fails = 0usize;
    let mut total_ms: u128 = 0;
    let mut ok_calls: u128 = 0;
    let mut errors: Vec<String> = Vec::new();

    'poll: {
        // 1. Marstek.GetDevice (only on first connect, manual refresh, or every 5 min)
        if poll_device {
            let call_started = Instant::now();
            let mut call_ok = false;
            match rpc_call(
                socket,
                cfg,
                req_id,
                last_rpc_at,
                "Marstek.GetDevice",
                json!({ "ble_mac": "0" }),
            ) {
                Ok((val, ms)) => {
                    call_ok = true;
                    let pretty = serde_json::to_string_pretty(&val).unwrap_or_default();
                    cache.raw.insert("Marstek.GetDevice".into(), pretty);
                    if let Some(err) = val.get("error") {
                        consecutive_fails += 1;
                        errors.push(format!("GetDevice RPC error: {err}"));
                    } else if let Some(res) = val.get("result") {
                        total_ms += ms;
                        ok_calls += 1;
                        any_ok = true;
                        consecutive_fails = 0;
                        let info = parse_device(res);
                        cache.device = Some(info.clone());
                        cache.last_device_poll = Some(Instant::now());
                        snap.device = Some(info);
                    } else {
                        consecutive_fails += 1;
                        errors.push("GetDevice: missing result".into());
                    }
                }
                Err(e) => {
                    consecutive_fails += 1;
                    errors.push(format!("GetDevice: {e}"));
                }
            }
            if let Some(cmd) = pace_or_check_cmd(cmd_rx, call_started, call_ok) {
                return PollOutcome::Interrupted(cmd);
            }
        }

        // 2. ES.GetMode
        let call_started = Instant::now();
        let mut call_ok = false;
        match rpc_call(socket, cfg, req_id, last_rpc_at, "ES.GetMode", json!({ "id": 0 })) {
            Ok((val, ms)) => {
                call_ok = true;
                let pretty = serde_json::to_string_pretty(&val).unwrap_or_default();
                cache.raw.insert("ES.GetMode".into(), pretty);
                if let Some(err) = val.get("error") {
                    consecutive_fails += 1;
                    errors.push(format!("ES.GetMode RPC error: {err}"));
                } else if let Some(res) = val.get("result") {
                    total_ms += ms;
                    ok_calls += 1;
                    any_ok = true;
                    consecutive_fails = 0;
                    fresh_mode = Some(parse_mode(res));
                } else {
                    consecutive_fails += 1;
                    errors.push("ES.GetMode: missing result".into());
                }
            }
            Err(e) => {
                consecutive_fails += 1;
                errors.push(format!("ES.GetMode: {e}"));
            }
        }
        if !any_ok && consecutive_fails >= 2 {
            break 'poll;
        }
        if let Some(cmd) = pace_or_check_cmd(cmd_rx, call_started, call_ok) {
            return PollOutcome::Interrupted(cmd);
        }

        // 3. Bat.GetStatus
        let call_started = Instant::now();
        let mut call_ok = false;
        match rpc_call(socket, cfg, req_id, last_rpc_at, "Bat.GetStatus", json!({ "id": 0 })) {
            Ok((val, ms)) => {
                call_ok = true;
                let pretty = serde_json::to_string_pretty(&val).unwrap_or_default();
                cache.raw.insert("Bat.GetStatus".into(), pretty);
                if let Some(err) = val.get("error") {
                    consecutive_fails += 1;
                    errors.push(format!("Bat.GetStatus RPC error: {err}"));
                } else if let Some(res) = val.get("result") {
                    total_ms += ms;
                    ok_calls += 1;
                    any_ok = true;
                    consecutive_fails = 0;
                    fresh_bat = Some(parse_bat(res));
                } else {
                    consecutive_fails += 1;
                    errors.push("Bat.GetStatus: missing result".into());
                }
            }
            Err(e) => {
                consecutive_fails += 1;
                errors.push(format!("Bat.GetStatus: {e}"));
            }
        }
        if !any_ok && consecutive_fails >= 2 {
            break 'poll;
        }
        if let Some(cmd) = pace_or_check_cmd(cmd_rx, call_started, call_ok) {
            return PollOutcome::Interrupted(cmd);
        }

        // 4. ES.GetStatus
        let call_started = Instant::now();
        let mut call_ok = false;
        match rpc_call(socket, cfg, req_id, last_rpc_at, "ES.GetStatus", json!({ "id": 0 })) {
            Ok((val, ms)) => {
                call_ok = true;
                let pretty = serde_json::to_string_pretty(&val).unwrap_or_default();
                cache.raw.insert("ES.GetStatus".into(), pretty);
                if let Some(err) = val.get("error") {
                    errors.push(format!("ES.GetStatus RPC error: {err}"));
                } else if let Some(res) = val.get("result") {
                    total_ms += ms;
                    ok_calls += 1;
                    any_ok = true;
                    fresh_es = Some(parse_es(res));
                } else {
                    errors.push("ES.GetStatus: missing result".into());
                }
            }
            Err(e) => {
                errors.push(format!("ES.GetStatus: {e}"));
            }
        }

        // 5. Optional EM.GetStatus (only if user has a CT meter attached)
        if cfg.poll_em_meter {
            if let Some(cmd) = pace_or_check_cmd(cmd_rx, call_started, call_ok) {
                return PollOutcome::Interrupted(cmd);
            }
            match rpc_call(socket, cfg, req_id, last_rpc_at, "EM.GetStatus", json!({ "id": 0 })) {
                Ok((val, _ms)) => {
                    let pretty = serde_json::to_string_pretty(&val).unwrap_or_default();
                    cache.raw.insert("EM.GetStatus".into(), pretty);
                    if let Some(err) = val.get("error") {
                        errors.push(format!("EM.GetStatus RPC error: {err}"));
                    }
                }
                Err(e) => {
                    errors.push(format!("EM.GetStatus: {e}"));
                    cache
                        .raw
                        .insert("EM.GetStatus".into(), format!("No response: {e}"));
                }
            }
        }
    }

    let mut fresh_snap = Snapshot {
        ts: snap.ts,
        online: any_ok,
        mode: fresh_mode,
        bat: fresh_bat,
        es: fresh_es,
        ..Default::default()
    };

    let bypass_sample = cache.bypass.update(BypassInput {
        ts: fresh_snap.ts.unwrap_or_else(Local::now),
        online: any_ok,
        ongrid_w: fresh_snap.ongrid_w(),
        soc: fresh_snap.soc(),
        bat_capacity: fresh_snap.bat.as_ref().and_then(|b| b.bat_capacity),
        bat_total_output_energy: fresh_snap
            .bat
            .as_ref()
            .and_then(|b| b.bat_total_output_energy),
        backup_output_energy: fresh_snap
            .bat
            .as_ref()
            .and_then(|b| b.backup_output_energy),
        recorded_bypass: None,
    });
    let is_likely_bypass = bypass_sample.unwrap_or_else(|| cache.bypass.is_active());
    fresh_snap.is_likely_bypass = is_likely_bypass;
    snap.is_likely_bypass = is_likely_bypass;

    if any_ok {
        cache.last_ok_ts = snap.ts;
        snap.last_ok_ts = snap.ts;
        PollerCache::update_slot(
            &mut cache.mode,
            &mut cache.mode_misses,
            fresh_snap.mode.as_ref(),
        );
        PollerCache::update_slot(
            &mut cache.bat,
            &mut cache.bat_misses,
            fresh_snap.bat.as_ref(),
        );
        PollerCache::update_slot(
            &mut cache.es,
            &mut cache.es_misses,
            fresh_snap.es.as_ref(),
        );
        snap.mode = cache.mode.clone();
        snap.bat = cache.bat.clone();
        snap.es = cache.es.clone();
    } else {
        cache.clear_telemetry();
    }

    snap.raw_json = cache.raw.clone();
    snap.online = any_ok;
    if ok_calls > 0 {
        snap.latency_ms = Some(total_ms / ok_calls);
    }
    snap.last_error = if errors.is_empty() {
        None
    } else {
        Some(errors.join("; "))
    };
    PollOutcome::Finished {
        snap,
        fresh_snap,
        bypass_sample,
        errors,
    }
}

fn ensure_socket<'a>(socket: &'a mut Option<UdpSocket>, timeout: Duration) -> Result<&'a UdpSocket, String> {
    if socket.is_none() {
        // Ephemeral local port so we never collide with other apps on port 30000
        let s = UdpSocket::bind("0.0.0.0:0").map_err(|e| format!("UDP bind: {e}"))?;
        *socket = Some(s);
    }
    let s = socket.as_ref().unwrap();
    s.set_read_timeout(Some(timeout))
        .map_err(|e| format!("timeout: {e}"))?;
    s.set_write_timeout(Some(timeout))
        .map_err(|e| format!("write timeout: {e}"))?;
    Ok(s)
}

fn drain_stale(socket: &UdpSocket) {
    if socket.set_nonblocking(true).is_ok() {
        let mut junk = [0u8; 4096];
        for _ in 0..64 {
            match socket.recv_from(&mut junk) {
                Ok(_) => continue,
                // On Windows, ICMP Port Unreachable surfaces as WSAECONNRESET (10054) on UDP.
                Err(e) if e.raw_os_error() == Some(10054) => continue,
                Err(_) => break,
            }
        }
        let _ = socket.set_nonblocking(false);
    }
}

fn rpc_call(
    socket_slot: &mut Option<UdpSocket>,
    cfg: &AppConfig,
    req_id: &mut u64,
    last_rpc_at: &mut Option<Instant>,
    method: &str,
    params: Value,
) -> Result<(Value, u128), String> {
    let id = *req_id;
    *req_id = req_id.wrapping_add(1);

    let payload = json!({
        "id": id,
        "method": method,
        "params": params,
    });
    let bytes = serde_json::to_vec(&payload).map_err(|e| e.to_string())?;
    let timeout = Duration::from_millis(cfg.timeout_ms.max(500));

    let socket = ensure_socket(socket_slot, timeout)?;

    if let Some(prev) = *last_rpc_at
        && let Some(rem) = INTER_CALL_DELAY.checked_sub(prev.elapsed())
        && !rem.is_zero()
    {
        thread::sleep(rem);
    }

    drain_stale(socket);

    let target = format!("{}:{}", cfg.ip.trim(), cfg.port);
    let started = Instant::now();
    let deadline = started + timeout;
    if let Err(e) = socket.send_to(&bytes, &target) {
        *socket_slot = None;
        return Err(format!("send {target}: {e}"));
    }

    struct LastRpcGuard<'a>(&'a mut Option<Instant>);
    impl Drop for LastRpcGuard<'_> {
        fn drop(&mut self) {
            *self.0 = Some(Instant::now());
        }
    }
    let _guard = LastRpcGuard(last_rpc_at);

    let mut buf = [0u8; 8192];
    loop {
        let Some(rem) = deadline.checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
        else {
            return Err(format!("recv ({method}): response timeout"));
        };
        if let Err(e) = socket.set_read_timeout(Some(rem)) {
            *socket_slot = None;
            return Err(format!("timeout: {e}"));
        }
        let (len, _) = match socket.recv_from(&mut buf) {
            Ok(r) => r,
            Err(e) => {
                let is_timeout = matches!(
                    e.kind(),
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                );
                if !is_timeout {
                    *socket_slot = None;
                }
                return Err(format!("recv ({method}): {e}"));
            }
        };
        let text = std::str::from_utf8(&buf[..len]).map_err(|e| format!("UTF-8: {e}"))?;
        let val: Value = serde_json::from_str(text).map_err(|e| format!("JSON: {e}"))?;
        // Match response id if present
        if let Some(resp_id) = val.get("id").and_then(Value::as_u64)
            && resp_id != id
        {
            continue;
        }
        return Ok((val, started.elapsed().as_millis()));
    }
}

fn parse_device(v: &Value) -> DeviceInfo {
    DeviceInfo {
        device: v.get("device").and_then(Value::as_str).map(str::to_string),
        ver: v.get("ver").and_then(Value::as_u64),
        ble_mac: v.get("ble_mac").and_then(Value::as_str).map(str::to_string),
        wifi_mac: v.get("wifi_mac").and_then(Value::as_str).map(str::to_string),
        wifi_name: v
            .get("wifi_name")
            .and_then(Value::as_str)
            .map(str::to_string),
        ip: v.get("ip").and_then(Value::as_str).map(str::to_string),
    }
}

fn parse_mode(v: &Value) -> ModeStatus {
    let enable = v.get("enable").and_then(|e| match e {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => Some(n.as_i64().unwrap_or(0) != 0),
        _ => None,
    });
    let power = v
        .get("power")
        .and_then(|p| p.as_i64().or_else(|| p.as_f64().map(|x| x.round() as i64)));
    ModeStatus {
        mode: v.get("mode").and_then(Value::as_str).map(str::to_string),
        ongrid_power: v.get("ongrid_power").and_then(Value::as_f64),
        offgrid_power: v.get("offgrid_power").and_then(Value::as_f64),
        bat_soc: v.get("bat_soc").and_then(Value::as_f64),
        time_num: v.get("time_num").and_then(Value::as_i64),
        enable,
        week_set: v.get("week_set").and_then(Value::as_u64),
        start_time: v
            .get("start_time")
            .and_then(Value::as_str)
            .map(str::to_string),
        end_time: v
            .get("end_time")
            .and_then(Value::as_str)
            .map(str::to_string),
        power,
    }
}

fn parse_bat(v: &Value) -> BatStatus {
    BatStatus {
        soc: v.get("soc").and_then(Value::as_f64),
        charg_flag: v.get("charg_flag").and_then(Value::as_bool),
        dischrg_flag: v.get("dischrg_flag").and_then(Value::as_bool),
        bat_temp: v.get("bat_temp").and_then(Value::as_f64),
        bat_capacity: v.get("bat_capacity").and_then(Value::as_f64),
        rated_capacity: v.get("rated_capacity").and_then(Value::as_f64),
        bat_soh: v.get("bat_soh").and_then(Value::as_f64),
        bat_total_input_energy: v.get("bat_total_input_energy").and_then(Value::as_f64),
        bat_total_output_energy: v.get("bat_total_output_energy").and_then(Value::as_f64),
        backup_input_energy: v.get("backup_input_energy").and_then(Value::as_f64),
        backup_output_energy: v.get("backup_output_energy").and_then(Value::as_f64),
    }
}

fn parse_es(v: &Value) -> EsStatus {
    EsStatus {
        bat_soc: v.get("bat_soc").and_then(Value::as_f64),
        bat_cap: v.get("bat_cap").and_then(Value::as_f64),
        pv_power: v.get("pv_power").and_then(Value::as_f64),
        ongrid_power: v.get("ongrid_power").and_then(Value::as_f64),
        offgrid_power: v.get("offgrid_power").and_then(Value::as_f64),
        total_pv_energy: v.get("total_pv_energy").and_then(Value::as_f64),
        total_grid_output_energy: v.get("total_grid_output_energy").and_then(Value::as_f64),
        total_grid_input_energy: v.get("total_grid_input_energy").and_then(Value::as_f64),
        total_load_energy: v.get("total_load_energy").and_then(Value::as_f64),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mobile_app_ups_manual_profile() {
        let raw = json!({
            "id": 0,
            "mode": "Manual",
            "ongrid_power": 0,
            "offgrid_power": 0,
            "bat_soc": 80,
            "time_num": 9,
            "enable": 1,
            "week_set": 127,
            "start_time": "00:00",
            "end_time": "23:59",
            "power": -1500
        });
        let status = parse_mode(&raw);
        assert_eq!(status.ups_charge_power_w(), Some(1500));
        assert_eq!(status.display_label().as_deref(), Some("UPS · 1500 W"));
    }

    #[test]
    fn parses_negative_time_num_and_ignores_non_ups_manual_schedule() {
        let neg_slot = json!({
            "mode": "Manual",
            "time_num": -1,
            "enable": 1,
            "week_set": 127,
            "start_time": "00:00",
            "end_time": "23:59",
            "power": -1500
        });
        let s_neg = parse_mode(&neg_slot);
        assert_eq!(s_neg.time_num, Some(-1));
        assert_eq!(s_neg.ups_charge_power_w(), None);
        assert_eq!(s_neg.display_label().as_deref(), Some("Manual"));

        let raw = json!({
            "mode": "Manual",
            "time_num": 1,
            "enable": 1,
            "week_set": 127,
            "start_time": "00:00",
            "end_time": "23:59",
            "power": -1500
        });
        let status = parse_mode(&raw);
        assert_eq!(status.ups_charge_power_w(), None);
        assert_eq!(status.display_label().as_deref(), Some("Manual"));

        let discharge = json!({
            "mode": "Manual",
            "time_num": 9,
            "enable": 1,
            "week_set": 127,
            "start_time": "00:00",
            "end_time": "23:59",
            "power": 800
        });
        let status2 = parse_mode(&discharge);
        assert_eq!(status2.ups_charge_power_w(), None);
    }

    #[test]
    fn set_mode_accepted_rejects_false_and_null_results() {
        assert!(!is_set_mode_accepted(&json!({ "id": 1, "result": false })));
        assert!(!is_set_mode_accepted(&json!({ "id": 1, "result": null })));
        assert!(!is_set_mode_accepted(&json!({ "id": 1, "result": { "set_result": false } })));
        assert!(!is_set_mode_accepted(&json!({ "id": 1, "result": { "set_result": 0 } })));
        assert!(!is_set_mode_accepted(&json!({ "id": 1, "error": { "code": -1 } })));
        assert!(is_set_mode_accepted(&json!({ "id": 1, "error": null, "result": {} })));
        assert!(is_set_mode_accepted(&json!({ "id": 1, "result": true })));
        assert!(is_set_mode_accepted(&json!({ "id": 1, "result": { "set_result": true } })));
        assert!(is_set_mode_accepted(&json!({ "id": 1, "result": { "set_result": 1 } })));
    }

    #[test]
    fn builds_native_ups_params_with_ups_cfg() {
        let native = build_set_mode_params("UPS", None, None);
        assert_eq!(
            native,
            json!({
                "id": 0,
                "config": {
                    "mode": "UPS",
                    "ups_cfg": { "enable": 1 }
                }
            })
        );
    }

    #[test]
    fn confirms_ups_for_native_and_manual_slot_9_profiles() {
        let native_snap = Snapshot {
            online: true,
            mode: Some(parse_mode(&json!({ "mode": "UPS" }))),
            ..Default::default()
        };
        assert_eq!(
            confirm_pending_mode("UPS", &native_snap).as_deref(),
            Some("UPS")
        );

        let manual_ups_snap = Snapshot {
            online: true,
            mode: Some(parse_mode(&json!({
                "mode": "Manual",
                "time_num": 9,
                "enable": 1,
                "week_set": 127,
                "start_time": "00:00",
                "end_time": "23:59",
                "power": -1500
            }))),
            ..Default::default()
        };
        assert_eq!(
            confirm_pending_mode("UPS", &manual_ups_snap).as_deref(),
            Some("UPS · 1500 W")
        );

        let plain_manual_snap = Snapshot {
            online: true,
            mode: Some(parse_mode(&json!({
                "mode": "Manual",
                "time_num": 1,
                "enable": 1,
                "week_set": 127,
                "start_time": "00:00",
                "end_time": "23:59",
                "power": -1500
            }))),
            ..Default::default()
        };
        assert_eq!(confirm_pending_mode("UPS", &plain_manual_snap), None);

        let offline_snap = Snapshot {
            online: false,
            mode: manual_ups_snap.mode.clone(),
            ..Default::default()
        };
        assert_eq!(confirm_pending_mode("UPS", &offline_snap), None);
        assert_eq!(confirm_pending_mode("Auto", &native_snap), None);
    }

    #[test]
    fn clears_stale_confirmed_feedback_only_on_actual_mode_change() {
        let mut st = SharedState::new(HistoryStore::new(false));
        st.pending_mode = Some("Passive".into());
        st.set_mode_feedback(ModeFeedback::Confirmed {
            mode: "Passive".into(),
        });
        let seq_confirmed = st.feedback_seq;

        let same_mode = Snapshot {
            online: true,
            mode: Some(parse_mode(&json!({ "mode": "Passive" }))),
            ..Default::default()
        };
        st.clear_stale_confirmed_feedback(&same_mode);
        assert!(matches!(
            st.mode_feedback,
            Some(ModeFeedback::Confirmed { ref mode }) if mode == "Passive"
        ));
        assert_eq!(st.feedback_seq, seq_confirmed);

        let partial_poll = Snapshot {
            online: true,
            mode: None,
            ..Default::default()
        };
        st.clear_stale_confirmed_feedback(&partial_poll);
        assert!(st.mode_feedback.is_some());
        assert_eq!(st.feedback_seq, seq_confirmed);

        let offline_other = Snapshot {
            online: false,
            mode: Some(parse_mode(&json!({ "mode": "UPS" }))),
            ..Default::default()
        };
        st.clear_stale_confirmed_feedback(&offline_other);
        assert!(st.mode_feedback.is_some());
        assert_eq!(st.feedback_seq, seq_confirmed);

        let ups_1500 = Snapshot {
            online: true,
            mode: Some(parse_mode(&json!({
                "mode": "Manual",
                "time_num": 9,
                "enable": 1,
                "week_set": 127,
                "start_time": "00:00",
                "end_time": "23:59",
                "power": -1500
            }))),
            ..Default::default()
        };
        st.clear_stale_confirmed_feedback(&ups_1500);
        assert!(st.mode_feedback.is_none());
        assert_eq!(st.feedback_seq, seq_confirmed + 1);
        assert_eq!(st.pending_mode.as_deref(), Some("Passive"));

        // Changing UPS Charge Power should also invalidate Confirmed "UPS · 1500 W".
        st.set_mode_feedback(ModeFeedback::Confirmed {
            mode: "UPS · 1500 W".into(),
        });
        st.clear_stale_confirmed_feedback(&ups_1500);
        assert!(st.mode_feedback.is_some());
        let ups_800 = Snapshot {
            online: true,
            mode: Some(parse_mode(&json!({
                "mode": "Manual",
                "time_num": 9,
                "enable": 1,
                "week_set": 127,
                "start_time": "00:00",
                "end_time": "23:59",
                "power": -800
            }))),
            ..Default::default()
        };
        st.clear_stale_confirmed_feedback(&ups_800);
        assert!(st.mode_feedback.is_none());

        // Non-Confirmed feedback variants are not cleared by snapshot mode mismatch.
        st.set_mode_feedback(ModeFeedback::Accepted {
            mode: "Passive".into(),
        });
        st.clear_stale_confirmed_feedback(&ups_800);
        assert!(matches!(st.mode_feedback, Some(ModeFeedback::Accepted { .. })));

        st.set_mode_feedback(ModeFeedback::Unconfirmed {
            got: Some("UPS".into()),
            online: true,
        });
        st.clear_stale_confirmed_feedback(&ups_800);
        assert!(matches!(
            st.mode_feedback,
            Some(ModeFeedback::Unconfirmed { .. })
        ));
    }

    #[test]
    fn normalizes_negative_zero_for_display() {
        assert_eq!(format!("{:.0} W", normalize_zero(-0.2)), "0 W");
        assert_eq!(format!("{:.0} W", normalize_zero(0.49)), "0 W");
        assert_eq!(format!("{:.0} W", normalize_zero(-0.5)), "0 W");
        assert!(normalize_zero(-0.2).is_sign_positive());
        assert_eq!(format!("{:.0} W", normalize_zero(-1.0)), "-1 W");
        assert!(normalize_zero_tenths(-0.04).is_sign_positive());
        assert_eq!(format!("{:.1} W", normalize_zero_tenths(-0.04)), "0.0 W");
        assert_eq!(format!("{:.1} W", normalize_zero_tenths(-0.05)), "0.0 W");
    }

    fn bp_input(
        ts: DateTime<Local>,
        ongrid_w: Option<f64>,
        soc: Option<f64>,
        bat_capacity: Option<f64>,
        bat_total_output_energy: Option<f64>,
        backup_output_energy: Option<f64>,
    ) -> BypassInput {
        BypassInput {
            ts,
            online: true,
            ongrid_w,
            soc,
            bat_capacity,
            bat_total_output_energy,
            backup_output_energy,
            recorded_bypass: None,
        }
    }

    #[test]
    fn bypass_detector_tracks_small_load_and_exits_immediately_on_discharge() {
        let t0 = Local::now();
        let mut t = BypassTracker::default();

        // Low load (~30 W): takes 30 minutes to reach 15 Wh, still enters bypass.
        assert_eq!(t.update(bp_input(t0, Some(0.0), Some(100.0), Some(5120.0), Some(85.0), Some(5570.0))), Some(false));
        assert_eq!(t.update(bp_input(
            t0 + ChronoDuration::minutes(10),
            Some(0.0),
            Some(100.0),
            Some(5120.0),
            Some(85.0),
            Some(5575.0)
        )), Some(false));
        assert_eq!(t.update(bp_input(
            t0 + ChronoDuration::minutes(20),
            Some(0.0),
            Some(100.0),
            Some(5120.0),
            Some(85.0),
            Some(5580.0)
        )), Some(false));
        // Partial poll miss (Bat.GetStatus timed out) returns None and must not break baseline.
        assert_eq!(t.update(bp_input(
            t0 + ChronoDuration::minutes(22),
            Some(0.0),
            Some(100.0),
            None,
            None,
            None
        )), None);
        // Delta reaches 15 Wh with unchanged capacity -> enter bypass.
        assert_eq!(t.update(bp_input(
            t0 + ChronoDuration::minutes(30),
            Some(0.0),
            Some(100.0),
            Some(5120.0),
            Some(85.0),
            Some(5585.0)
        )), Some(true));
        // Latch holds even if load drops to 0 (counter unchanged) or a single Bat poll is missing.
        assert_eq!(t.update(bp_input(
            t0 + ChronoDuration::minutes(31),
            Some(0.0),
            Some(100.0),
            Some(5120.0),
            Some(85.0),
            Some(5585.0)
        )), Some(true));
        assert_eq!(t.update(bp_input(
            t0 + ChronoDuration::minutes(32),
            Some(0.0),
            Some(100.0),
            None,
            None,
            None
        )), None);
        assert!(t.is_active());
        // Instant exit on 5 Wh capacity drop.
        assert_eq!(t.update(bp_input(
            t0 + ChronoDuration::minutes(33),
            Some(0.0),
            Some(100.0),
            Some(5115.0),
            Some(85.0),
            Some(5586.0)
        )), Some(false));
    }

    #[test]
    fn bypass_detector_exits_on_bat_total_output_energy_or_soc_drop() {
        let t0 = Local::now();
        let mut t = BypassTracker::default();
        t.update(bp_input(t0, Some(0.0), Some(100.0), Some(5120.0), Some(85.0), Some(5500.0)));
        assert_eq!(t.update(bp_input(
            t0 + ChronoDuration::minutes(3),
            Some(0.0),
            Some(100.0),
            Some(5120.0),
            Some(85.0),
            Some(5516.0)
        )), Some(true));
        // Counter grows -> immediate exit.
        assert_eq!(t.update(bp_input(
            t0 + ChronoDuration::minutes(4),
            Some(0.0),
            Some(100.0),
            Some(5120.0),
            Some(86.0),
            Some(5517.0)
        )), Some(false));

        // Re-enter and exit on SoC < 99.
        t.update(bp_input(
            t0 + ChronoDuration::minutes(5),
            Some(0.0),
            Some(100.0),
            Some(5120.0),
            Some(86.0),
            Some(5520.0)
        ));
        assert_eq!(t.update(bp_input(
            t0 + ChronoDuration::minutes(8),
            Some(0.0),
            Some(100.0),
            Some(5120.0),
            Some(86.0),
            Some(5536.0)
        )), Some(true));
        assert_eq!(t.update(bp_input(
            t0 + ChronoDuration::minutes(9),
            Some(0.0),
            Some(98.0),
            Some(5120.0),
            Some(86.0),
            Some(5537.0)
        )), Some(false));
    }

    #[test]
    fn bypass_detector_inherits_from_charging_and_resets_on_gap_or_counter_rollover() {
        let t0 = Local::now();
        let mut t = BypassTracker::default();
        // Charging at -400 W.
        assert_eq!(t.update(bp_input(t0, Some(-400.0), Some(99.0), Some(5100.0), Some(85.0), Some(5500.0))), Some(false));
        // Transitions to idle at 100% SoC -> inherits bypass immediately.
        assert_eq!(t.update(bp_input(
            t0 + ChronoDuration::minutes(1),
            Some(0.0),
            Some(100.0),
            Some(5120.0),
            Some(85.0),
            Some(5502.0)
        )), Some(true));
        // Counter rollover (station reboot) resets latch and baseline.
        assert_eq!(t.update(bp_input(
            t0 + ChronoDuration::minutes(2),
            Some(0.0),
            Some(100.0),
            Some(5120.0),
            Some(85.0),
            Some(0.0)
        )), Some(false));
        // Re-enters from new baseline after +15 Wh.
        assert_eq!(t.update(bp_input(
            t0 + ChronoDuration::minutes(5),
            Some(0.0),
            Some(100.0),
            Some(5120.0),
            Some(85.0),
            Some(15.0)
        )), Some(true));
        // Long gap (>15 min) with full SoC before/after, unchanged bat_total_output_energy,
        // and +85 Wh backup energy confirms bypass immediately and re-anchors baseline.
        assert_eq!(t.update(bp_input(
            t0 + ChronoDuration::minutes(25),
            Some(0.0),
            Some(100.0),
            Some(5120.0),
            Some(85.0),
            Some(100.0)
        )), Some(true));
        // Rollback below re-anchored 100.0 (even though 90.0 > old 15.0) resets latch.
        assert_eq!(t.update(bp_input(
            t0 + ChronoDuration::minutes(26),
            Some(0.0),
            Some(100.0),
            Some(5120.0),
            Some(85.0),
            Some(90.0)
        )), Some(false));
        // Outage right after charging (SoC < 99) does NOT inherit bypass.
        assert_eq!(t.update(bp_input(
            t0 + ChronoDuration::minutes(27),
            Some(-397.0),
            Some(85.0),
            Some(4350.0),
            Some(85.0),
            Some(125.0)
        )), Some(false));
        assert_eq!(t.update(bp_input(
            t0 + ChronoDuration::minutes(28),
            Some(0.0),
            Some(85.0),
            Some(4350.0),
            Some(85.0),
            Some(126.0)
        )), Some(false));
    }

    #[test]
    fn bypass_detector_cross_gap_validation_and_cold_start() {
        let t0 = Local::now();
        let t1 = t0 + ChronoDuration::minutes(191); // matches 23:58:33 -> 03:09:40
        let sample = |ts, soc, cap, bat_out, backup, bypass| HistorySample {
            ts,
            soc,
            capacity_wh: cap,
            temp_c: Some(26.0),
            offgrid_w: Some(120.0),
            ongrid_w: Some(0.0),
            pv_w: Some(0.0),
            mode: Some("Manual".into()),
            soh: Some(99.0),
            backup_output_energy: backup,
            bat_total_output_energy: bat_out,
            bypass,
        };
        let hist = vec![sample(t0, Some(100.0), Some(5120.0), Some(156.0), Some(15213.0), Some(true))];

        // 1. Cold start from history + live poll after >15m gap confirms bypass immediately.
        let mut cold = BypassTracker::from_history(&hist);
        assert_eq!(
            cold.update(bp_input(t1, Some(0.0), Some(100.0), Some(5120.0), Some(156.0), Some(16103.0))),
            Some(true)
        );
        // Re-anchored baseline: rollback below 16103 resets even though 16000 > old 15213.
        assert_eq!(
            cold.update(bp_input(
                t1 + ChronoDuration::minutes(1),
                Some(0.0),
                Some(100.0),
                Some(5120.0),
                Some(156.0),
                Some(16000.0)
            )),
            Some(false)
        );

        // 2. Reject when bat_total_output_energy grew during gap.
        let mut grew = BypassTracker::from_history(&hist);
        assert_eq!(
            grew.update(bp_input(t1, Some(0.0), Some(100.0), Some(5120.0), Some(157.0), Some(16103.0))),
            Some(false)
        );

        // 3. Reject when bat_total_output_energy decreased / reset to 0 after station reboot.
        let mut reset = BypassTracker::from_history(&hist);
        assert_eq!(
            reset.update(bp_input(t1, Some(0.0), Some(100.0), Some(5120.0), Some(0.0), Some(16103.0))),
            Some(false)
        );

        // 4. Reject when either bat_total_output_energy is None.
        let mut cur_none = BypassTracker::from_history(&hist);
        assert_eq!(
            cur_none.update(bp_input(t1, Some(0.0), Some(100.0), Some(5120.0), None, Some(16103.0))),
            Some(false)
        );
        let mut prev_none = BypassTracker::from_history(&[sample(
            t0,
            Some(100.0),
            Some(5120.0),
            None,
            Some(15213.0),
            Some(true),
        )]);
        assert_eq!(
            prev_none.update(bp_input(t1, Some(0.0), Some(100.0), Some(5120.0), Some(156.0), Some(16103.0))),
            Some(false)
        );

        // 5. Reject when prev or cur SoC < 99%.
        let mut prev_low_soc = BypassTracker::from_history(&[sample(
            t0,
            Some(98.0),
            Some(5027.0),
            Some(156.0),
            Some(15213.0),
            Some(false),
        )]);
        assert_eq!(
            prev_low_soc.update(bp_input(t1, Some(0.0), Some(100.0), Some(5120.0), Some(156.0), Some(16103.0))),
            Some(false)
        );
        let mut cur_low_soc = BypassTracker::from_history(&hist);
        assert_eq!(
            cur_low_soc.update(bp_input(t1, Some(0.0), Some(98.0), Some(5120.0), Some(156.0), Some(16103.0))),
            Some(false)
        );

        // 6. Reject when capacity dropped >= 5 Wh or backup delta < 15 Wh.
        let mut cap_drop = BypassTracker::from_history(&hist);
        assert_eq!(
            cap_drop.update(bp_input(t1, Some(0.0), Some(100.0), Some(5115.0), Some(156.0), Some(16103.0))),
            Some(false)
        );
        let mut small_delta = BypassTracker::from_history(&hist);
        assert_eq!(
            small_delta.update(bp_input(t1, Some(0.0), Some(100.0), Some(5120.0), Some(156.0), Some(15227.0))),
            Some(false)
        );

        // 7. Reject when recorded_bypass is explicitly false in history replay.
        let mut explicit_false = BypassTracker::from_history(&hist);
        assert_eq!(
            explicit_false.update(BypassInput {
                ts: t1,
                online: true,
                ongrid_w: Some(0.0),
                soc: Some(100.0),
                bat_capacity: Some(5120.0),
                bat_total_output_energy: Some(156.0),
                backup_output_energy: Some(16103.0),
                recorded_bypass: Some(false),
            }),
            Some(false)
        );
    }

    #[test]
    fn bypass_detector_partial_poll_after_gap_preserves_cross_gap_baseline() {
        let t0 = Local::now();
        let t1 = t0 + ChronoDuration::minutes(30);
        let hist = vec![HistorySample {
            ts: t0,
            soc: Some(100.0),
            capacity_wh: Some(5120.0),
            temp_c: Some(26.0),
            offgrid_w: Some(120.0),
            ongrid_w: Some(0.0),
            pv_w: Some(0.0),
            mode: Some("Manual".into()),
            soh: Some(99.0),
            backup_output_energy: Some(15213.0),
            bat_total_output_energy: Some(156.0),
            bypass: Some(true),
        }];

        // Partial idle poll after >15m gap returns None without clearing baseline/last_valid_*.
        let mut t = BypassTracker::from_history(&hist);
        assert_eq!(
            t.update(bp_input(t1, Some(0.0), Some(100.0), None, None, None)),
            None
        );
        assert!(!t.is_active());
        assert_eq!(
            t.update(bp_input(
                t1 + ChronoDuration::minutes(1),
                Some(0.0),
                Some(100.0),
                Some(5120.0),
                Some(156.0),
                Some(15240.0),
            )),
            Some(true)
        );

        // Partial poll showing export/low SoC/explicit false still resets baseline.
        for bad_partial in [
            bp_input(t1, Some(200.0), Some(100.0), None, None, None),
            bp_input(t1, Some(0.0), Some(98.0), None, None, None),
            BypassInput {
                ts: t1,
                online: true,
                ongrid_w: Some(0.0),
                soc: Some(100.0),
                bat_capacity: None,
                bat_total_output_energy: None,
                backup_output_energy: None,
                recorded_bypass: Some(false),
            },
        ] {
            let mut tr = BypassTracker::from_history(&hist);
            tr.update(bad_partial);
            assert_eq!(
                tr.update(bp_input(
                    t1 + ChronoDuration::minutes(1),
                    Some(0.0),
                    Some(100.0),
                    Some(5120.0),
                    Some(156.0),
                    Some(15240.0),
                )),
                Some(false)
            );
        }

        // Partial poll showing charging must not return None (exits via normal reset + charging path).
        let mut charging = BypassTracker::from_history(&hist);
        assert_eq!(
            charging.update(bp_input(t1, Some(-400.0), Some(100.0), None, None, None)),
            Some(false)
        );
    }

    #[test]
    fn bypass_detector_warms_up_from_history_and_backward_compat_deserializes() {
        let legacy: HistorySample = serde_json::from_str(
            r#"{"ts":"2026-12-25T19:11:00+02:00","soc":100.0,"capacity_wh":5120.0,"temp_c":27.0,"offgrid_w":318.0,"ongrid_w":0.0,"pv_w":0.0,"mode":"Manual","soh":99.0}"#,
        )
        .unwrap();
        assert_eq!(legacy.backup_output_energy, None);
        assert_eq!(legacy.bypass, None);

        let t0 = Local::now();
        let samples = vec![
            HistorySample {
                ts: t0,
                soc: Some(100.0),
                capacity_wh: Some(5120.0),
                temp_c: Some(27.0),
                offgrid_w: Some(300.0),
                ongrid_w: Some(0.0),
                pv_w: Some(0.0),
                mode: Some("Manual".into()),
                soh: Some(99.0),
                backup_output_energy: Some(5570.0),
                bat_total_output_energy: Some(85.0),
                bypass: Some(true),
            },
        ];
        let mut t = BypassTracker::from_history(&samples);
        assert_eq!(t.update(bp_input(
            t0 + ChronoDuration::minutes(1),
            Some(0.0),
            Some(100.0),
            Some(5120.0),
            Some(85.0),
            Some(5575.0)
        )), Some(true));
        assert_eq!(t.update(bp_input(
            t0 + ChronoDuration::minutes(2),
            Some(0.0),
            Some(100.0),
            Some(5115.0),
            Some(85.0),
            Some(5576.0)
        )), Some(false));
    }

    #[test]
    fn bypass_history_honors_explicit_false() {
        let t0 = Local::now();
        let make_sample = |ts, ongrid_w, backup, bypass| HistorySample {
            ts,
            soc: Some(100.0),
            capacity_wh: Some(5120.0),
            temp_c: Some(27.0),
            offgrid_w: Some(300.0),
            ongrid_w: Some(ongrid_w),
            pv_w: Some(0.0),
            mode: Some("Manual".into()),
            soh: Some(99.0),
            backup_output_energy: Some(backup),
            bat_total_output_energy: Some(85.0),
            bypass,
        };

        // After brief offline gap not persisted to history, `Some(false)` must clear `active`.
        let samples = vec![
            make_sample(t0, 0.0, 5570.0, Some(true)),
            make_sample(t0 + ChronoDuration::minutes(2), 0.0, 5590.0, Some(false)),
        ];
        let mut t = BypassTracker::from_history(&samples);
        assert_eq!(t.update(bp_input(
            t0 + ChronoDuration::minutes(3),
            Some(0.0),
            Some(100.0),
            Some(5120.0),
            Some(85.0),
            Some(5595.0)
        )), Some(false));

        // Ramp-up records with `Some(false)` still preserve baseline for a subsequent live poll.
        let ramp = vec![
            make_sample(t0, 0.0, 5570.0, Some(false)),
            make_sample(t0 + ChronoDuration::minutes(2), 0.0, 5580.0, Some(false)),
        ];
        let mut t_ramp = BypassTracker::from_history(&ramp);
        assert_eq!(t_ramp.update(bp_input(
            t0 + ChronoDuration::minutes(3),
            Some(0.0),
            Some(100.0),
            Some(5120.0),
            Some(85.0),
            Some(5585.0)
        )), Some(true));

        // Charging -> idle with explicit `Some(false)` does not inherit bypass.
        let chg = vec![
            make_sample(t0, -400.0, 5570.0, Some(false)),
            make_sample(t0 + ChronoDuration::minutes(1), 0.0, 5572.0, Some(false)),
        ];
        let mut t_chg = BypassTracker::from_history(&chg);
        assert_eq!(t_chg.update(bp_input(
            t0 + ChronoDuration::minutes(2),
            Some(0.0),
            Some(100.0),
            Some(5120.0),
            Some(85.0),
            Some(5575.0)
        )), Some(false));
    }

    #[test]
    fn bypass_detector_survives_brief_offline_without_updating_last_ts() {
        let t0 = Local::now();
        let mut t = BypassTracker::default();
        t.update(bp_input(t0, Some(0.0), Some(100.0), Some(5120.0), Some(85.0), Some(5500.0)));
        assert_eq!(t.update(bp_input(
            t0 + ChronoDuration::minutes(3),
            Some(0.0),
            Some(100.0),
            Some(5120.0),
            Some(85.0),
            Some(5515.0)
        )), Some(true));

        // Single offline poll returns Some(false) but preserves latch and baseline.
        let mut offline = bp_input(
            t0 + ChronoDuration::minutes(4),
            None,
            None,
            None,
            None,
            None,
        );
        offline.online = false;
        assert_eq!(t.update(offline), Some(false));

        // Coming back online within 15 min immediately resumes bypass.
        assert_eq!(t.update(bp_input(
            t0 + ChronoDuration::minutes(5),
            Some(0.0),
            Some(100.0),
            Some(5120.0),
            Some(85.0),
            Some(5516.0)
        )), Some(true));

        // Repeated offline polls must not advance `last_valid_ts`, so >15 min offline triggers the
        // cross-gap check (which rejects `bat_total_output_energy = None` and resets bypass,
        // whereas within 15 min an active latch with `None` would have stayed `Some(true)`).
        for min in [10, 15, 20] {
            let mut off = bp_input(
                t0 + ChronoDuration::minutes(min),
                None,
                None,
                None,
                None,
                None,
            );
            off.online = false;
            assert_eq!(t.update(off), Some(false));
        }
        assert_eq!(t.update(bp_input(
            t0 + ChronoDuration::minutes(21),
            Some(0.0),
            Some(100.0),
            Some(5120.0),
            None,
            Some(5540.0)
        )), Some(false));
    }

    #[test]
    fn bypass_detector_rejects_inherit_if_discharge_happens_on_charge_exit() {
        let t0 = Local::now();

        // Capacity drops by 5 Wh right after charging stops -> must NOT inherit bypass.
        let mut t1 = BypassTracker::default();
        assert_eq!(t1.update(bp_input(t0, Some(-400.0), Some(100.0), Some(5120.0), Some(85.0), Some(5500.0))), Some(false));
        // Partial poll while charging keeps last known capacity.
        assert_eq!(t1.update(bp_input(
            t0 + ChronoDuration::seconds(30),
            Some(-350.0),
            Some(100.0),
            None,
            None,
            None
        )), Some(false));
        assert_eq!(t1.update(bp_input(
            t0 + ChronoDuration::minutes(1),
            Some(0.0),
            Some(100.0),
            Some(5115.0),
            Some(85.0),
            Some(5502.0)
        )), Some(false));

        // `bat_total_output_energy` increments right after charging stops -> must NOT inherit bypass.
        let mut t2 = BypassTracker::default();
        assert_eq!(t2.update(bp_input(t0, Some(-400.0), Some(100.0), Some(5120.0), Some(85.0), Some(5500.0))), Some(false));
        assert_eq!(t2.update(bp_input(
            t0 + ChronoDuration::minutes(1),
            Some(0.0),
            Some(100.0),
            Some(5120.0),
            Some(86.0),
            Some(5502.0)
        )), Some(false));
    }

    #[test]
    fn bypass_detector_treats_exact_threshold_as_idle() {
        let t0 = Local::now();
        let mut t = BypassTracker::default();
        assert_eq!(t.update(bp_input(t0, Some(-5.0), Some(100.0), Some(5120.0), Some(85.0), Some(5500.0))), Some(false));
        assert_eq!(t.update(bp_input(
            t0 + ChronoDuration::minutes(3),
            Some(5.0),
            Some(100.0),
            Some(5120.0),
            Some(85.0),
            Some(5515.0)
        )), Some(true));
    }

    #[test]
    fn bypass_detector_preserves_baseline_across_null_poll_and_history_warmup() {
        let t0 = Local::now();
        let mut t = BypassTracker::default();
        assert_eq!(
            t.update(bp_input(t0, Some(0.0), Some(100.0), Some(5120.0), Some(85.0), Some(6787.0))),
            Some(false)
        );
        // +10 Wh (below 15 Wh threshold)
        assert_eq!(
            t.update(bp_input(
                t0 + ChronoDuration::minutes(4),
                Some(0.0),
                Some(100.0),
                Some(5120.0),
                Some(85.0),
                Some(6797.0)
            )),
            Some(false)
        );
        // Incomplete poll (null energy fields) returns None and keeps baseline & last_valid_ts.
        assert_eq!(
            t.update(bp_input(
                t0 + ChronoDuration::minutes(5),
                Some(0.0),
                Some(100.0),
                None,
                None,
                None
            )),
            None
        );
        // +6 Wh more (total +16 Wh) within 15 min -> immediately enters bypass.
        assert_eq!(
            t.update(bp_input(
                t0 + ChronoDuration::minutes(6),
                Some(0.0),
                Some(100.0),
                Some(5120.0),
                Some(85.0),
                Some(6803.0)
            )),
            Some(true)
        );

        // History warmup ignores legacy null record with explicit `bypass: false`.
        let samples = vec![
            HistorySample {
                ts: t0,
                soc: Some(100.0),
                capacity_wh: Some(5120.0),
                temp_c: Some(25.0),
                offgrid_w: Some(130.0),
                ongrid_w: Some(0.0),
                pv_w: Some(0.0),
                mode: Some("Manual".into()),
                soh: Some(99.0),
                backup_output_energy: Some(6787.0),
                bat_total_output_energy: Some(113.0),
                bypass: Some(false),
            },
            HistorySample {
                ts: t0 + ChronoDuration::minutes(4),
                soc: Some(100.0),
                capacity_wh: Some(5120.0),
                temp_c: Some(25.0),
                offgrid_w: Some(135.0),
                ongrid_w: Some(0.0),
                pv_w: Some(0.0),
                mode: Some("Manual".into()),
                soh: Some(99.0),
                backup_output_energy: Some(6797.0),
                bat_total_output_energy: Some(113.0),
                bypass: Some(false),
            },
            HistorySample {
                ts: t0 + ChronoDuration::minutes(5),
                soc: Some(100.0),
                capacity_wh: None,
                temp_c: None,
                offgrid_w: Some(140.0),
                ongrid_w: Some(0.0),
                pv_w: Some(0.0),
                mode: Some("Manual".into()),
                soh: None,
                backup_output_energy: None,
                bat_total_output_energy: None,
                bypass: Some(false),
            },
        ];
        let mut from_hist = BypassTracker::from_history(&samples);
        assert_eq!(
            from_hist.update(bp_input(
                t0 + ChronoDuration::minutes(6),
                Some(0.0),
                Some(100.0),
                Some(5120.0),
                Some(113.0),
                Some(6803.0)
            )),
            Some(true)
        );
    }

    #[test]
    fn bypass_detector_resets_baseline_on_backup_counter_rollback() {
        let t0 = Local::now();
        let mut t = BypassTracker::default();
        assert_eq!(
            t.update(bp_input(t0, Some(0.0), Some(100.0), Some(5120.0), Some(85.0), Some(500.0))),
            Some(false)
        );
        // Tiny rollback (< 0 -> below baseline by > 1e-6) resets baseline without false bypass.
        assert_eq!(
            t.update(bp_input(
                t0 + ChronoDuration::minutes(1),
                Some(0.0),
                Some(100.0),
                Some(5120.0),
                Some(85.0),
                Some(499.9)
            )),
            Some(false)
        );
        // +14 Wh from new baseline (499.9 -> 513.9) stays false.
        assert_eq!(
            t.update(bp_input(
                t0 + ChronoDuration::minutes(2),
                Some(0.0),
                Some(100.0),
                Some(5120.0),
                Some(85.0),
                Some(513.9)
            )),
            Some(false)
        );
        // +15 Wh from new baseline (499.9 -> 514.9) enters bypass.
        assert_eq!(
            t.update(bp_input(
                t0 + ChronoDuration::minutes(3),
                Some(0.0),
                Some(100.0),
                Some(5120.0),
                Some(85.0),
                Some(514.9)
            )),
            Some(true)
        );
    }
}
