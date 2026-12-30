use crate::api::ModeFeedback;
use crate::config::Language;
use chrono::Duration;

pub struct Strings {
    // Header
    pub tab_overview: &'static str,
    pub tab_logs: &'static str,
    pub tab_settings: &'static str,
    pub refresh: &'static str,
    pub status_online: &'static str,
    pub status_connecting: &'static str,
    pub status_offline: &'static str,
    pub partial_poll_error: &'static str,
    pub last_poll_error: &'static str,

    // Units
    pub unit_w: &'static str,
    pub unit_wh: &'static str,
    pub unit_s_suffix: &'static str,
    pub unit_ms_suffix: &'static str,

    // Battery card
    pub battery: &'static str,
    pub waiting_for_data: &'static str,
    pub soh: &'static str,
    pub temperature: &'static str,
    pub charge_allowed: &'static str,
    pub discharge_allowed: &'static str,
    pub yes: &'static str,
    pub no: &'static str,
    pub est_runtime: &'static str,
    pub since_last_grid: &'static str,
    pub on_grid: &'static str,
    pub on_grid_bypass: &'static str,
    pub importing_now: &'static str,
    pub bypass_active_tip: &'static str,
    pub wifi_network: &'static str,

    // Mode card
    pub mode: &'static str,
    pub mode_ups: &'static str,
    pub mode_auto: &'static str,
    pub mode_ai: &'static str,
    pub mode_manual: &'static str,
    pub mode_passive: &'static str,
    pub mode_unknown: &'static str,
    pub ups_charge_note: &'static str,
    pub power_w_label: &'static str,
    pub duration_s_label: &'static str,
    pub manual_fallback: &'static str,
    pub apply_mode: &'static str,

    // KPI cards
    pub backup_outlet_title: &'static str,
    pub backup_live_load: &'static str,
    pub backup_no_load: &'static str,
    pub grid_port_title: &'static str,
    pub grid_exporting: &'static str,
    pub grid_importing: &'static str,
    pub grid_bypass_est: &'static str,
    pub grid_idle: &'static str,
    pub no_data: &'static str,

    // Charts
    pub power_history: &'static str,
    pub series_backup: &'static str,
    pub series_grid: &'static str,
    pub chart_15m: &'static str,
    pub chart_1h: &'static str,
    pub chart_6h: &'static str,
    pub chart_all: &'static str,
    pub chart_waiting: &'static str,
    pub soc_history: &'static str,

    // Logs tab
    pub polling_log: &'static str,
    pub copy_all: &'static str,
    pub clear: &'static str,
    pub no_log_entries: &'static str,
    pub raw_json_response: &'static str,
    pub no_data_yet: &'static str,

    // Settings tab
    pub settings_title: &'static str,
    pub language_label: &'static str,
    pub ip_address: &'static str,
    pub udp_port: &'static str,
    pub poll_interval: &'static str,
    pub udp_timeout: &'static str,
    pub dod_limits_label: &'static str,
    pub dod_limits_tip: &'static str,
    pub show_usable_soc: &'static str,
    pub poll_em_meter: &'static str,
    pub minimize_to_tray: &'static str,
    pub persist_history: &'static str,
    pub bridge_enabled: &'static str,
    pub bridge_port: &'static str,
    pub bridge_token: &'static str,
    pub bridge_token_hint: &'static str,
    pub save_and_apply: &'static str,
    pub clear_history: &'static str,
    pub settings_saved: &'static str,
    pub history_cleared: &'static str,
    pub settings_note: &'static str,

    // Tray
    pub tray_open: &'static str,
    pub tray_refresh: &'static str,
    pub tray_exit: &'static str,
    pub tray_connecting: &'static str,
}

const EN: Strings = Strings {
    tab_overview: "Overview",
    tab_logs: "Logs / JSON",
    tab_settings: "Settings",
    refresh: "Refresh",
    status_online: "Online",
    status_connecting: "Connecting...",
    status_offline: "Offline",
    partial_poll_error: "Partial poll error",
    last_poll_error: "Last poll error",

    unit_w: "W",
    unit_wh: "Wh",
    unit_s_suffix: " s",
    unit_ms_suffix: " ms",

    battery: "Battery",
    waiting_for_data: "Waiting for data",
    soh: "State of Health (SOH)",
    temperature: "Temperature",
    charge_allowed: "Charge allowed",
    discharge_allowed: "Discharge allowed",
    yes: "Yes",
    no: "No",
    est_runtime: "Est. runtime",
    since_last_grid: "Since last grid",
    on_grid: "On grid",
    on_grid_bypass: "On grid (bypass)",
    importing_now: "Importing from grid now",
    bypass_active_tip: "Likely grid bypass: SoC ≥ 99% and battery capacity is not dropping while backup load draws energy",
    wifi_network: "Wi-Fi network",

    mode: "Mode",
    mode_ups: "UPS — Backup power",
    mode_auto: "Auto — Automatic",
    mode_ai: "AI — Smart optimization",
    mode_manual: "Manual — Manual schedule",
    mode_passive: "Passive — Set power",
    mode_unknown: "Unknown",
    ups_charge_note: "Charge Power for UPS can only be set safely in the Marstek mobile app. Apply sends native UPS (ups_cfg.enable = 1).",
    power_w_label: "Power (W):",
    duration_s_label: "Duration (s):",
    manual_fallback: "manual",
    apply_mode: "Apply mode",

    backup_outlet_title: "Backup outlet (offgrid)",
    backup_live_load: "Live backup outlet load",
    backup_no_load: "No load on backup outlet",
    grid_port_title: "Grid port (ongrid)",
    grid_exporting: "Exporting to grid",
    grid_importing: "Importing from grid",
    grid_bypass_est: "Bypass (est.)",
    grid_idle: "Idle",
    no_data: "No data",

    power_history: "Power history (W)",
    series_backup: "Backup",
    series_grid: "Grid",
    chart_15m: "15m",
    chart_1h: "1h",
    chart_6h: "6h",
    chart_all: "All",
    chart_waiting: "Waiting for data points...",
    soc_history: "Battery charge (SoC, %)",

    polling_log: "Polling log",
    copy_all: "Copy all",
    clear: "Clear",
    no_log_entries: "No log entries yet.",
    raw_json_response: "Raw JSON response",
    no_data_yet: "No data yet.",

    settings_title: "Connection & polling",
    language_label: "Interface language:",
    ip_address: "Station IP address:",
    udp_port: "UDP port:",
    poll_interval: "Poll interval (sec):",
    udp_timeout: "UDP timeout (ms):",
    dod_limits_label: "Battery reserve (min SoC):",
    dod_limits_tip: "Local lower reserve limit used to calculate usable Wh and Est. runtime (upper limit is 100%, DoD = 100% − reserve). Does not change station settings.",
    show_usable_soc: "Show usable % (scale SoC to DoD reserve)",
    poll_em_meter: "Poll CT meter (EM.GetStatus) — enable only if a meter is connected",
    minimize_to_tray: "Minimize to system tray when closing the window",
    persist_history: "Persist history between restarts (last 48h)",
    bridge_enabled: "Enable local HTTP bridge (for Android app)",
    bridge_port: "Bridge HTTP port:",
    bridge_token: "Bridge token (optional):",
    bridge_token_hint: "Leave empty to allow LAN read/write without token",
    save_and_apply: "Save & apply",
    clear_history: "Clear history",
    settings_saved: "Settings saved and applied",
    history_cleared: "History cleared",
    settings_note: "Note: marsua reuses a single ephemeral UDP socket (never binds port 30000), avoiding conflicts with other apps. Recommended poll interval: 15–30s.",

    tray_open: "Open marsua",
    tray_refresh: "Refresh now",
    tray_exit: "Exit",
    tray_connecting: "marsua — connecting...",
};

const UA: Strings = Strings {
    tab_overview: "Огляд",
    tab_logs: "Логи / JSON",
    tab_settings: "Налаштування",
    refresh: "Оновити",
    status_online: "Онлайн",
    status_connecting: "Підключення...",
    status_offline: "Офлайн",
    partial_poll_error: "Помилка часткового опитування",
    last_poll_error: "Остання помилка опитування",

    unit_w: "Вт",
    unit_wh: "Вт·год",
    unit_s_suffix: " с",
    unit_ms_suffix: " мс",

    battery: "Батарея",
    waiting_for_data: "Очікування даних",
    soh: "Здоров'я батареї (SOH)",
    temperature: "Температура",
    charge_allowed: "Заряд дозволено",
    discharge_allowed: "Розряд дозволено",
    yes: "Так",
    no: "Ні",
    est_runtime: "Орієнт. час роботи",
    since_last_grid: "З останньої мережі",
    on_grid: "Від мережі",
    on_grid_bypass: "Від мережі (байпас)",
    importing_now: "Зараз йде імпорт із мережі",
    bypass_active_tip: "Ймовірно байпас: SoC ≥ 99% і ємність батареї не падає попри навантаження на резервній розетці",
    wifi_network: "Мережа Wi-Fi",

    mode: "Режим",
    mode_ups: "UPS — Резервне живлення",
    mode_auto: "Auto — Автоматичний",
    mode_ai: "AI — Розумна оптимізація",
    mode_manual: "Manual — Ручний розклад",
    mode_passive: "Passive — Задана потужність",
    mode_unknown: "Невідомо",
    ups_charge_note: "Потужність заряду для UPS безпечно змінювати лише в мобільному застосунку Marstek. «Застосувати» надсилає нативний UPS (ups_cfg.enable = 1).",
    power_w_label: "Потужність (Вт):",
    duration_s_label: "Тривалість (с):",
    manual_fallback: "ручний",
    apply_mode: "Застосувати режим",

    backup_outlet_title: "Резервна розетка (offgrid)",
    backup_live_load: "Поточне навантаження резервної розетки",
    backup_no_load: "Немає навантаження на резервній розетці",
    grid_port_title: "Порт мережі (ongrid)",
    grid_exporting: "Експорт у мережу",
    grid_importing: "Імпорт із мережі",
    grid_bypass_est: "Байпас (оцінка)",
    grid_idle: "Очікування",
    no_data: "Немає даних",

    power_history: "Історія потужності (Вт)",
    series_backup: "Резерв",
    series_grid: "Мережа",
    chart_15m: "15 хв",
    chart_1h: "1 год",
    chart_6h: "6 год",
    chart_all: "Усе",
    chart_waiting: "Очікування точок даних...",
    soc_history: "Заряд батареї (SoC, %)",

    polling_log: "Журнал опитування",
    copy_all: "Копіювати все",
    clear: "Очистити",
    no_log_entries: "Записів журналу ще немає.",
    raw_json_response: "Сира JSON-відповідь",
    no_data_yet: "Даних ще немає.",

    settings_title: "Підключення та опитування",
    language_label: "Мова інтерфейсу:",
    ip_address: "IP-адреса станції:",
    udp_port: "Порт UDP:",
    poll_interval: "Інтервал опитування (с):",
    udp_timeout: "Таймаут UDP (мс):",
    dod_limits_label: "Резерв батареї (мін. SoC):",
    dod_limits_tip: "Локальна нижня межа резерву для розрахунку корисної ємності та орієнтовного часу роботи (верхня межа 100%, DoD = 100% − резерв). Налаштування станції не змінює.",
    show_usable_soc: "Показувати корисний % (масштабувати SoC до резерву DoD)",
    poll_em_meter: "Опитувати лічильник CT (EM.GetStatus) — вмикайте лише за наявності лічильника",
    minimize_to_tray: "Згортати в системний трей під час закриття вікна",
    persist_history: "Зберігати історію між запусками (останні 48 год)",
    bridge_enabled: "Увімкнути локальний HTTP-міст (для Android-застосунку)",
    bridge_port: "HTTP-порт моста:",
    bridge_token: "Токен моста (необов'язково):",
    bridge_token_hint: "Залиште порожнім, щоб дозволити доступ у LAN без токена",
    save_and_apply: "Зберегти й застосувати",
    clear_history: "Очистити історію",
    settings_saved: "Налаштування збережено й застосовано",
    history_cleared: "Історію очищено",
    settings_note: "Примітка: marsua повторно використовує один ефемерний UDP-сокет (не займає порт 30000), щоб уникати конфліктів з іншими застосунками. Рекомендований інтервал опитування: 15–30 с.",

    tray_open: "Відкрити marsua",
    tray_refresh: "Оновити зараз",
    tray_exit: "Вихід",
    tray_connecting: "marsua — підключення...",
};

pub fn tr(lang: Language) -> &'static Strings {
    match lang {
        Language::En => &EN,
        Language::Ua => &UA,
    }
}

pub fn updated_at(lang: Language, time_str: &str) -> String {
    match lang {
        Language::En => format!("Updated {time_str}"),
        Language::Ua => format!("Оновлено {time_str}"),
    }
}

pub fn last_seen_at(lang: Language, time_str: &str) -> String {
    match lang {
        Language::En => format!("Last seen {time_str}"),
        Language::Ua => format!("Востаннє онлайн {time_str}"),
    }
}

pub fn last_attempt_at(lang: Language, time_str: &str) -> String {
    match lang {
        Language::En => format!("Last attempt {time_str}"),
        Language::Ua => format!("Остання спроба {time_str}"),
    }
}

pub fn last_grid_import(lang: Language, time_str: &str) -> String {
    match lang {
        Language::En => format!("Last on grid: {time_str}"),
        Language::Ua => format!("Востаннє від мережі: {time_str}"),
    }
}

pub fn last_grid_import_tip(
    lang: Language,
    time_str: &str,
    approx: bool,
    gap_str: Option<&str>,
) -> String {
    let mut out = if approx {
        match lang {
            Language::En => format!("Last on grid: ~{time_str} (estimated)"),
            Language::Ua => format!("Востаннє від мережі: ~{time_str} (оцінка)"),
        }
    } else {
        last_grid_import(lang, time_str)
    };
    if let Some(gap) = gap_str {
        match lang {
            Language::En => out.push_str(&format!("\nPoll gap: {gap}")),
            Language::Ua => out.push_str(&format!("\nПропуск опитування: {gap}")),
        }
    }
    out
}

pub fn no_grid_import_since(lang: Language, time_str: &str) -> String {
    match lang {
        Language::En => format!("Not on grid in history since {time_str}"),
        Language::Ua => format!("В історії не було живлення від мережі від {time_str}"),
    }
}

pub fn est_runtime_value(lang: Language, h: u64, m: u64) -> String {
    match lang {
        Language::En => format!("~{h}h {m:02}m"),
        Language::Ua => format!("~{h} год {m:02} хв"),
    }
}

pub fn dod_cap_line_tip(
    lang: Language,
    cap_wh: f64,
    rated_wh: f64,
    min_pct: u8,
    min_wh: f64,
) -> String {
    let dod = 100u8.saturating_sub(min_pct);
    match lang {
        Language::En => format!(
            "Effective for DoD {dod}% (reserve {min_pct}%)\nRaw BMS: {cap_wh:.0} / {rated_wh:.0} Wh\nReserve floor: {min_wh:.0} Wh"
        ),
        Language::Ua => format!(
            "З урахуванням DoD {dod}% (резерв {min_pct}%)\nСирі дані BMS: {cap_wh:.0} / {rated_wh:.0} Вт·год\nНижній резерв: {min_wh:.0} Вт·год"
        ),
    }
}

pub fn est_runtime_dod_tip(
    lang: Language,
    usable_now_wh: f64,
    min_pct: u8,
    raw_wh: f64,
    raw_runtime: &str,
) -> String {
    match lang {
        Language::En => format!(
            "{usable_now_wh:.0} Wh usable down to {min_pct}% reserve\nRaw to 0%: {raw_wh:.0} Wh ({raw_runtime})"
        ),
        Language::Ua => format!(
            "{usable_now_wh:.0} Вт·год до резерву {min_pct}%\nБез резерву (до 0%): {raw_wh:.0} Вт·год ({raw_runtime})"
        ),
    }
}

pub fn est_runtime_below_reserve_tip(lang: Language, cap_wh: f64, min_pct: u8, min_wh: f64) -> String {
    match lang {
        Language::En => format!(
            "At or below reserve floor ({min_pct}% / {min_wh:.0} Wh)\nCurrent raw capacity: {cap_wh:.0} Wh"
        ),
        Language::Ua => format!(
            "На рівні або нижче резерву ({min_pct}% / {min_wh:.0} Вт·год)\nПоточний сирий заряд: {cap_wh:.0} Вт·год"
        ),
    }
}

pub fn bms_soc_tip(lang: Language, raw_soc: f64, dod_min: u8) -> String {
    match lang {
        Language::En => format!(
            "BMS: {raw_soc:.0}%\nScaled to {dod_min}–100% usable range (0% = reserve floor)"
        ),
        Language::Ua => format!(
            "BMS: {raw_soc:.0}%\nМасштабовано до {dod_min}–100% (0% = резерв)"
        ),
    }
}

pub fn ups_charge_power(lang: Language, w: i64) -> String {
    match lang {
        Language::En => format!("Charge Power: {w} W (read-only from station)"),
        Language::Ua => format!("Потужність заряду: {w} Вт (лише читання зі станції)"),
    }
}

pub fn manual_raw_line(
    lang: Language,
    slot: Option<i64>,
    st: &str,
    et: &str,
    pw: i64,
) -> String {
    let s = tr(lang);
    let slot_str = match (lang, slot) {
        (Language::En, Some(n)) => format!("slot #{n}"),
        (Language::Ua, Some(n)) => format!("слот #{n}"),
        (_, None) => s.manual_fallback.to_string(),
    };
    let action = match (lang, pw < 0) {
        (Language::En, true) => format!("charge {} W", -pw),
        (Language::En, false) => format!("discharge {pw} W"),
        (Language::Ua, true) => format!("заряд {} Вт", -pw),
        (Language::Ua, false) => format!("розряд {pw} Вт"),
    };
    match lang {
        Language::En => format!("Raw: Manual · {slot_str} · {st}–{et} · {action}"),
        Language::Ua => format!("Сирий режим: Manual · {slot_str} · {st}–{et} · {action}"),
    }
}

pub fn logs_copied(lang: Language, count: usize) -> String {
    match lang {
        Language::En => format!("Copied {count} log lines"),
        Language::Ua => format!("Скопійовано рядків журналу: {count}"),
    }
}

pub fn samples_count(lang: Language, count: usize) -> String {
    match lang {
        Language::En => format!("Samples: {count}"),
        Language::Ua => format!("Точок: {count}"),
    }
}

pub fn save_error(lang: Language, err: &str) -> String {
    match lang {
        Language::En => format!("Save error: {err}"),
        Language::Ua => format!("Помилка збереження: {err}"),
    }
}

pub fn config_file_label(lang: Language, path: &str) -> String {
    match lang {
        Language::En => format!("Config file: {path}"),
        Language::Ua => format!("Файл конфігурації: {path}"),
    }
}

pub fn mode_display(lang: Language, mode: &str) -> &'static str {
    let s = tr(lang);
    match mode {
        "UPS" => s.mode_ups,
        "Auto" => s.mode_auto,
        "AI" => s.mode_ai,
        "Manual" => s.mode_manual,
        "Passive" => s.mode_passive,
        _ => s.mode_unknown,
    }
}

fn localize_mode_label(lang: Language, label: &str) -> String {
    if lang == Language::Ua
        && let Some(prefix) = label.strip_suffix(" W")
    {
        return format!("{prefix} Вт");
    }
    label.to_string()
}

pub fn mode_feedback_text(lang: Language, fb: &ModeFeedback) -> String {
    match (lang, fb) {
        (Language::En, ModeFeedback::Accepted { mode }) => {
            format!("Command \"{mode}\" accepted. Re-checking status...")
        }
        (Language::Ua, ModeFeedback::Accepted { mode }) => {
            format!("Команду «{mode}» прийнято. Перевірка стану...")
        }
        (Language::En, ModeFeedback::Rejected { mode, err }) => {
            format!("Station rejected mode \"{mode}\": {err}")
        }
        (Language::Ua, ModeFeedback::Rejected { mode, err }) => {
            format!("Станція відхилила режим «{mode}»: {err}")
        }
        (Language::En, ModeFeedback::SendFailed { err }) => {
            format!("Failed to send command: {err}")
        }
        (Language::Ua, ModeFeedback::SendFailed { err }) => {
            format!("Не вдалося надіслати команду: {err}")
        }
        (Language::En, ModeFeedback::Confirmed { mode }) => {
            format!("Current mode confirmed: {mode}")
        }
        (Language::Ua, ModeFeedback::Confirmed { mode }) => {
            let mode = localize_mode_label(lang, mode);
            format!("Поточний режим підтверджено: {mode}")
        }
        (Language::En, ModeFeedback::Unconfirmed { got, online }) => {
            let label = if *online {
                got.as_deref().unwrap_or("unknown")
            } else {
                "offline"
            };
            format!("Mode not confirmed (station reports: {label})")
        }
        (Language::Ua, ModeFeedback::Unconfirmed { got, online }) => {
            let label = if *online {
                got.as_deref()
                    .map(|g| localize_mode_label(lang, g))
                    .unwrap_or_else(|| "невідомо".to_string())
            } else {
                "офлайн".to_string()
            };
            format!("Режим не підтверджено (станція повідомляє: {label})")
        }
    }
}

pub fn format_elapsed(lang: Language, d: Duration) -> String {
    let total_m = d.num_minutes().max(0);
    match lang {
        Language::En => {
            if total_m < 1 {
                "< 1m".to_string()
            } else if total_m < 60 {
                format!("{total_m}m")
            } else if total_m < 24 * 60 {
                format!("{}h {:02}m", total_m / 60, total_m % 60)
            } else {
                let days = total_m / (24 * 60);
                let hours = (total_m % (24 * 60)) / 60;
                format!("{days}d {hours:02}h")
            }
        }
        Language::Ua => {
            if total_m < 1 {
                "< 1 хв".to_string()
            } else if total_m < 60 {
                format!("{total_m} хв")
            } else if total_m < 24 * 60 {
                format!("{} год {:02} хв", total_m / 60, total_m % 60)
            } else {
                let days = total_m / (24 * 60);
                let hours = (total_m % (24 * 60)) / 60;
                format!("{days} д {hours:02} год")
            }
        }
    }
}

pub fn tray_tooltip_online(
    lang: Language,
    soc: &str,
    mode: &str,
    backup_w: &str,
    temp: &str,
) -> String {
    match lang {
        Language::En => format!("marsua · {soc}% · {mode} · Backup {backup_w} W · {temp} °C"),
        Language::Ua => format!("marsua · {soc}% · {mode} · Резерв {backup_w} Вт · {temp} °C"),
    }
}

pub fn tray_tooltip_connecting(lang: Language, ip: &str, port: u16) -> String {
    match lang {
        Language::En => format!("marsua · Connecting... ({ip}:{port})"),
        Language::Ua => format!("marsua · Підключення... ({ip}:{port})"),
    }
}

pub fn tray_tooltip_offline(lang: Language, ip: &str, port: u16) -> String {
    match lang {
        Language::En => format!("marsua · Offline ({ip}:{port})"),
        Language::Ua => format!("marsua · Офлайн ({ip}:{port})"),
    }
}
