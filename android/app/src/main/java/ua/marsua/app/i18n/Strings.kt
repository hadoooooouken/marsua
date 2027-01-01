package ua.marsua.app.i18n

import ua.marsua.app.data.Language
import ua.marsua.app.data.ModeFeedback
import java.util.Locale

data class Strings(
    // Navigation & Header
    val tabOverview: String,
    val tabLogs: String,
    val tabSettings: String,
    val refresh: String,
    val statusOnline: String,
    val statusPc: String,
    val statusConnecting: String,
    val statusOffline: String,
    val partialPollError: String,
    val lastPollError: String,

    // Units
    val unitW: String,
    val unitWh: String,
    val unitSSuffix: String,
    val unitMsSuffix: String,

    // Battery card
    val battery: String,
    val waitingForData: String,
    val soh: String,
    val temperature: String,
    val chargeAllowed: String,
    val dischargeAllowed: String,
    val yes: String,
    val no: String,
    val estRuntime: String,
    val sinceLastGrid: String,
    val onGrid: String,
    val onGridBypass: String,
    val importingNow: String,
    val bypassActiveTip: String,
    val wifiNetwork: String,

    // Mode card
    val mode: String,
    val modeUps: String,
    val modeAuto: String,
    val modeAi: String,
    val modeManual: String,
    val modePassive: String,
    val modeUnknown: String,
    val upsChargeNote: String,
    val powerWLabel: String,
    val durationSLabel: String,
    val manualFallback: String,
    val applyMode: String,
    val passiveCharge: String,
    val passiveDischarge: String,
    val bmsInfo: String,

    // KPI cards
    val backupOutletTitle: String,
    val backupLiveLoad: String,
    val backupNoLoad: String,
    val gridPortTitle: String,
    val gridExporting: String,
    val gridImporting: String,
    val gridBypassEst: String,
    val gridIdle: String,
    val noData: String,

    // Charts
    val powerHistory: String,
    val seriesBackup: String,
    val seriesGrid: String,
    val chart15m: String,
    val chart1h: String,
    val chart6h: String,
    val chartAll: String,
    val chartWaiting: String,
    val socHistory: String,

    // Logs tab
    val pollingLog: String,
    val copyAll: String,
    val copy: String,
    val clear: String,
    val noLogEntries: String,
    val rawJsonResponse: String,
    val noDataYet: String,
    val jsonCopied: String,

    // Settings tab
    val settingsTitle: String,
    val languageLabel: String,
    val ipAddress: String,
    val udpPort: String,
    val pollInterval: String,
    val udpTimeout: String,
    val dodLimitsLabel: String,
    val dodLimitsTip: String,
    val showUsableSoc: String,
    val pollEmMeter: String,
    val backgroundMonitor: String,
    val persistHistory: String,
    val bridgeEnabled: String,
    val bridgeHost: String,
    val bridgePort: String,
    val bridgeToken: String,
    val bridgeTokenHint: String,
    val saveAndApply: String,
    val clearHistory: String,
    val settingsSaved: String,
    val historyCleared: String,
    val settingsNote: String,

    // Android notification
    val notifChannelName: String,
    val notifChannelDesc: String,
    val notifRefresh: String,
    val notifConnecting: String,
    val notifPermissionDenied: String,

    // Misc
    val ok: String,
    val errorDetailsTitle: String,
    val infoTitle: String,
) {
    companion object {
        private val EN = Strings(
            tabOverview = "Overview",
            tabLogs = "Logs / JSON",
            tabSettings = "Settings",
            refresh = "Refresh",
            statusOnline = "Online",
            statusPc = "PC",
            statusConnecting = "Connecting...",
            statusOffline = "Offline",
            partialPollError = "Partial poll error",
            lastPollError = "Last poll error",

            unitW = "W",
            unitWh = "Wh",
            unitSSuffix = " s",
            unitMsSuffix = " ms",

            battery = "Battery",
            waitingForData = "Waiting for data",
            soh = "State of Health (SOH)",
            temperature = "Temperature",
            chargeAllowed = "Charge allowed",
            dischargeAllowed = "Discharge allowed",
            yes = "Yes",
            no = "No",
            estRuntime = "Est. runtime",
            sinceLastGrid = "Since last grid",
            onGrid = "On grid",
            onGridBypass = "On grid (bypass)",
            importingNow = "Importing from grid now",
            bypassActiveTip = "Likely grid bypass: SoC ≥ 99% and battery capacity is not dropping while backup load draws energy",
            wifiNetwork = "Wi-Fi network",

            mode = "Mode",
            modeUps = "UPS — Backup power",
            modeAuto = "Auto — Automatic",
            modeAi = "AI — Smart optimization",
            modeManual = "Manual — Manual schedule",
            modePassive = "Passive — Set power",
            modeUnknown = "Unknown",
            upsChargeNote = "Charge Power for UPS can only be set safely in the Marstek mobile app. Apply sends native UPS (ups_cfg.enable = 1).",
            powerWLabel = "Power (W):",
            durationSLabel = "Duration (s):",
            manualFallback = "manual",
            applyMode = "Apply mode",
            passiveCharge = "Charge",
            passiveDischarge = "Discharge",
            bmsInfo = "BMS info",

            backupOutletTitle = "Backup outlet (offgrid)",
            backupLiveLoad = "Live backup outlet load",
            backupNoLoad = "No load on backup outlet",
            gridPortTitle = "Grid port (ongrid)",
            gridExporting = "Exporting to grid",
            gridImporting = "Importing from grid",
            gridBypassEst = "Bypass (est.)",
            gridIdle = "Idle",
            noData = "No data",

            powerHistory = "Power history (W)",
            seriesBackup = "Backup",
            seriesGrid = "Grid",
            chart15m = "15m",
            chart1h = "1h",
            chart6h = "6h",
            chartAll = "All",
            chartWaiting = "Waiting for data points...",
            socHistory = "Battery charge (SoC, %)",

            pollingLog = "Polling log",
            copyAll = "Copy all",
            copy = "Copy",
            clear = "Clear",
            noLogEntries = "No log entries yet.",
            rawJsonResponse = "Raw JSON response",
            noDataYet = "No data yet.",
            jsonCopied = "JSON copied",

            settingsTitle = "Connection & polling",
            languageLabel = "Interface language",
            ipAddress = "Station IP address",
            udpPort = "UDP port",
            pollInterval = "Poll interval (sec)",
            udpTimeout = "UDP timeout (ms)",
            dodLimitsLabel = "Reserve %",
            dodLimitsTip = "Local lower reserve limit used to calculate usable Wh and Est. runtime (upper limit is 100%, DoD = 100% − reserve). Does not change station settings.",
            showUsableSoc = "Show usable % (scale SoC to DoD reserve)",
            pollEmMeter = "Poll CT meter (EM.GetStatus) — enable only if a meter is connected",
            backgroundMonitor = "Background monitoring notification (keep polling in background)",
            persistHistory = "Persist history between restarts (last 48h)",
            bridgeEnabled = "Use PC HTTP bridge (auto-fallback to direct UDP)",
            bridgeHost = "PC IP / hostname",
            bridgePort = "Bridge port",
            bridgeToken = "Bridge token (optional)",
            bridgeTokenHint = "Must match desktop bridge token if set",
            saveAndApply = "Save & apply",
            clearHistory = "Clear history",
            settingsSaved = "Settings saved and applied",
            historyCleared = "History cleared",
            settingsNote = "Note: marsua reuses a single ephemeral UDP socket (never binds port 30000), avoiding conflicts with other apps. Recommended poll interval: 15–30s.",

            notifChannelName = "Station monitoring",
            notifChannelDesc = "Live status of Marstek Venus E GEN 3.0",
            notifRefresh = "Refresh",
            notifConnecting = "Connecting...",
            notifPermissionDenied = "Notification permission is required for background monitoring",

            ok = "OK",
            errorDetailsTitle = "Poll error",
            infoTitle = "Details",
        )

        private val UA = Strings(
            tabOverview = "Огляд",
            tabLogs = "Логи / JSON",
            tabSettings = "Налаштування",
            refresh = "Оновити",
            statusOnline = "Онлайн",
            statusPc = "ПК",
            statusConnecting = "Підключення...",
            statusOffline = "Офлайн",
            partialPollError = "Помилка часткового опитування",
            lastPollError = "Остання помилка опитування",

            unitW = "Вт",
            unitWh = "Вт·год",
            unitSSuffix = " с",
            unitMsSuffix = " мс",

            battery = "Батарея",
            waitingForData = "Очікування даних",
            soh = "Здоров'я батареї (SOH)",
            temperature = "Температура",
            chargeAllowed = "Заряд дозволено",
            dischargeAllowed = "Розряд дозволено",
            yes = "Так",
            no = "Ні",
            estRuntime = "Орієнт. час роботи",
            sinceLastGrid = "З останньої мережі",
            onGrid = "Від мережі",
            onGridBypass = "Від мережі (байпас)",
            importingNow = "Зараз йде імпорт із мережі",
            bypassActiveTip = "Ймовірно байпас: SoC ≥ 99% і ємність батареї не падає попри навантаження на резервній розетці",
            wifiNetwork = "Мережа Wi-Fi",

            mode = "Режим",
            modeUps = "UPS — Резервне живлення",
            modeAuto = "Auto — Автоматичний",
            modeAi = "AI — Розумна оптимізація",
            modeManual = "Manual — Ручний розклад",
            modePassive = "Passive — Задана потужність",
            modeUnknown = "Невідомо",
            upsChargeNote = "Потужність заряду для UPS безпечно змінювати лише в мобільному застосунку Marstek. «Застосувати» надсилає нативний UPS (ups_cfg.enable = 1).",
            powerWLabel = "Потужність (Вт):",
            durationSLabel = "Тривалість (с):",
            manualFallback = "ручний",
            applyMode = "Застосувати режим",
            passiveCharge = "Заряд",
            passiveDischarge = "Розряд",
            bmsInfo = "Деталі BMS",

            backupOutletTitle = "Резервна розетка (offgrid)",
            backupLiveLoad = "Поточне навантаження резервної розетки",
            backupNoLoad = "Немає навантаження на резервній розетці",
            gridPortTitle = "Порт мережі (ongrid)",
            gridExporting = "Експорт у мережу",
            gridImporting = "Імпорт із мережі",
            gridBypassEst = "Байпас (оцінка)",
            gridIdle = "Очікування",
            noData = "Немає даних",

            powerHistory = "Історія потужності (Вт)",
            seriesBackup = "Резерв",
            seriesGrid = "Мережа",
            chart15m = "15 хв",
            chart1h = "1 год",
            chart6h = "6 год",
            chartAll = "Усе",
            chartWaiting = "Очікування точок даних...",
            socHistory = "Заряд батареї (SoC, %)",

            pollingLog = "Журнал опитування",
            copyAll = "Копіювати все",
            copy = "Копіювати",
            clear = "Очистити",
            noLogEntries = "Записів журналу ще немає.",
            rawJsonResponse = "Сира JSON-відповідь",
            noDataYet = "Даних ще немає.",
            jsonCopied = "JSON скопійовано",

            settingsTitle = "Підключення та опитування",
            languageLabel = "Мова інтерфейсу",
            ipAddress = "IP-адреса станції",
            udpPort = "Порт UDP",
            pollInterval = "Інтервал опитування (с)",
            udpTimeout = "Таймаут UDP (мс)",
            dodLimitsLabel = "Резерв %",
            dodLimitsTip = "Локальна нижня межа резерву для розрахунку корисної ємності та орієнтовного часу роботи (верхня межа 100%, DoD = 100% − резерв). Налаштування станції не змінює.",
            showUsableSoc = "Показувати корисний % (масштабувати SoC до резерву DoD)",
            pollEmMeter = "Опитувати лічильник CT (EM.GetStatus) — вмикайте лише за наявності лічильника",
            backgroundMonitor = "Фоновий моніторинг зі сповіщенням (опитувати у фоні)",
            persistHistory = "Зберігати історію між запусками (останні 48 год)",
            bridgeEnabled = "Міст через ПК (автоперехід на прямий UDP)",
            bridgeHost = "IP / хост ПК",
            bridgePort = "Порт моста",
            bridgeToken = "Токен моста (необов'язково)",
            bridgeTokenHint = "Має збігатися з токеном на ПК, якщо задано",
            saveAndApply = "Зберегти й застосувати",
            clearHistory = "Очистити історію",
            settingsSaved = "Налаштування збережено й застосовано",
            historyCleared = "Історію очищено",
            settingsNote = "Примітка: marsua повторно використовує один ефемерний UDP-сокет (не займає порт 30000), щоб уникати конфліктів з іншими застосунками. Рекомендований інтервал опитування: 15–30 с.",

            notifChannelName = "Моніторинг станції",
            notifChannelDesc = "Поточний стан Marstek Venus E GEN 3.0",
            notifRefresh = "Оновити",
            notifConnecting = "Підключення...",
            notifPermissionDenied = "Для фонового моніторингу потрібен дозвіл на сповіщення",

            ok = "OK",
            errorDetailsTitle = "Помилка опитування",
            infoTitle = "Деталі",
        )

        fun tr(lang: Language): Strings = when (lang) {
            Language.EN -> EN
            Language.UA -> UA
        }

        fun updatedAt(lang: Language, timeStr: String): String = when (lang) {
            Language.EN -> "Updated $timeStr"
            Language.UA -> "Оновлено $timeStr"
        }

        fun lastSeenAt(lang: Language, timeStr: String): String = when (lang) {
            Language.EN -> "Last seen $timeStr"
            Language.UA -> "Востаннє онлайн $timeStr"
        }

        fun lastAttemptAt(lang: Language, timeStr: String): String = when (lang) {
            Language.EN -> "Last attempt $timeStr"
            Language.UA -> "Остання спроба $timeStr"
        }

        fun lastGridImport(lang: Language, timeStr: String): String = when (lang) {
            Language.EN -> "Last on grid: $timeStr"
            Language.UA -> "Востаннє від мережі: $timeStr"
        }

        fun lastGridImportTip(
            lang: Language,
            timeStr: String,
            approx: Boolean,
            gapStr: String?,
        ): String {
            val base = if (approx) {
                when (lang) {
                    Language.EN -> "Last on grid: ~$timeStr (estimated)"
                    Language.UA -> "Востаннє від мережі: ~$timeStr (оцінка)"
                }
            } else {
                lastGridImport(lang, timeStr)
            }
            return if (gapStr != null) {
                when (lang) {
                    Language.EN -> "$base\nPoll gap: $gapStr"
                    Language.UA -> "$base\nПропуск опитування: $gapStr"
                }
            } else {
                base
            }
        }

        fun noGridImportSince(lang: Language, timeStr: String): String = when (lang) {
            Language.EN -> "Not on grid in history since $timeStr"
            Language.UA -> "В історії не було живлення від мережі від $timeStr"
        }

        fun estRuntimeValue(lang: Language, h: Long, m: Long): String = when (lang) {
            Language.EN -> "~${h}h ${m.toString().padStart(2, '0')}m"
            Language.UA -> "~$h год ${m.toString().padStart(2, '0')} хв"
        }

        fun dodCapLineTip(
            lang: Language,
            capWh: Double,
            ratedWh: Double,
            minPct: Int,
            minWh: Double,
        ): String {
            val dod = (100 - minPct).coerceAtLeast(0)
            return when (lang) {
                Language.EN -> "Effective for DoD $dod% (reserve $minPct%)\nRaw BMS: ${"%.0f".format(Locale.US, capWh)} / ${"%.0f".format(Locale.US, ratedWh)} Wh\nReserve floor: ${"%.0f".format(Locale.US, minWh)} Wh"
                Language.UA -> "З урахуванням DoD $dod% (резерв $minPct%)\nСирі дані BMS: ${"%.0f".format(Locale.US, capWh)} / ${"%.0f".format(Locale.US, ratedWh)} Вт·год\nНижній резерв: ${"%.0f".format(Locale.US, minWh)} Вт·год"
            }
        }

        fun estRuntimeDodTip(
            lang: Language,
            usableNowWh: Double,
            minPct: Int,
            rawWh: Double,
            rawRuntime: String,
        ): String = when (lang) {
            Language.EN -> "${"%.0f".format(Locale.US, usableNowWh)} Wh usable down to $minPct% reserve\nRaw to 0%: ${"%.0f".format(Locale.US, rawWh)} Wh ($rawRuntime)"
            Language.UA -> "${"%.0f".format(Locale.US, usableNowWh)} Вт·год до резерву $minPct%\nБез резерву (до 0%): ${"%.0f".format(Locale.US, rawWh)} Вт·год ($rawRuntime)"
        }

        fun estRuntimeBelowReserveTip(
            lang: Language,
            capWh: Double,
            minPct: Int,
            minWh: Double,
        ): String = when (lang) {
            Language.EN -> "At or below reserve floor ($minPct% / ${"%.0f".format(Locale.US, minWh)} Wh)\nCurrent raw capacity: ${"%.0f".format(Locale.US, capWh)} Wh"
            Language.UA -> "На рівні або нижче резерву ($minPct% / ${"%.0f".format(Locale.US, minWh)} Вт·год)\nПоточний сирий заряд: ${"%.0f".format(Locale.US, capWh)} Вт·год"
        }

        fun bmsSocTip(lang: Language, rawSoc: Double, dodMin: Int): String = when (lang) {
            Language.EN -> "BMS: ${"%.0f".format(Locale.US, rawSoc)}%\nScaled to $dodMin–100% usable range (0% = reserve floor)"
            Language.UA -> "BMS: ${"%.0f".format(Locale.US, rawSoc)}%\nМасштабовано до $dodMin–100% (0% = резерв)"
        }

        fun upsChargePower(lang: Language, w: Long): String = when (lang) {
            Language.EN -> "Charge Power: $w W (read-only from station)"
            Language.UA -> "Потужність заряду: $w Вт (лише читання зі станції)"
        }

        fun manualRawLine(
            lang: Language,
            slot: Long?,
            st: String,
            et: String,
            pw: Long,
        ): String {
            val s = tr(lang)
            val slotStr = when {
                lang == Language.EN && slot != null -> "slot #$slot"
                lang == Language.UA && slot != null -> "слот #$slot"
                else -> s.manualFallback
            }
            val action = when {
                lang == Language.EN && pw < 0 -> "charge ${-pw} W"
                lang == Language.EN -> "discharge $pw W"
                pw < 0 -> "заряд ${-pw} Вт"
                else -> "розряд $pw Вт"
            }
            return when (lang) {
                Language.EN -> "Raw: Manual · $slotStr · $st–$et · $action"
                Language.UA -> "Сирий режим: Manual · $slotStr · $st–$et · $action"
            }
        }

        fun logsCopied(lang: Language, count: Int): String = when (lang) {
            Language.EN -> "Copied $count log lines"
            Language.UA -> "Скопійовано рядків журналу: $count"
        }

        fun samplesCount(lang: Language, count: Int): String = when (lang) {
            Language.EN -> "Samples: $count"
            Language.UA -> "Точок: $count"
        }

        fun saveError(lang: Language, err: String): String = when (lang) {
            Language.EN -> "Save error: $err"
            Language.UA -> "Помилка збереження: $err"
        }

        fun configFileLabel(lang: Language, path: String): String = when (lang) {
            Language.EN -> "Config file: $path"
            Language.UA -> "Файл конфігурації: $path"
        }

        fun modeDisplay(lang: Language, mode: String): String {
            val s = tr(lang)
            return when (mode) {
                "UPS" -> s.modeUps
                "Auto" -> s.modeAuto
                "AI" -> s.modeAi
                "Manual" -> s.modeManual
                "Passive" -> s.modePassive
                else -> s.modeUnknown
            }
        }

        private fun localizeModeLabel(lang: Language, label: String): String {
            if (lang == Language.UA && label.endsWith(" W")) {
                return label.removeSuffix(" W") + " Вт"
            }
            return label
        }

        fun modeFeedbackText(lang: Language, fb: ModeFeedback): String = when (lang) {
            Language.EN -> when (fb) {
                is ModeFeedback.Accepted -> "Command \"${fb.mode}\" accepted. Re-checking status..."
                is ModeFeedback.Rejected -> "Station rejected mode \"${fb.mode}\": ${fb.err}"
                is ModeFeedback.SendFailed -> "Failed to send command: ${fb.err}"
                is ModeFeedback.Confirmed -> "Current mode confirmed: ${fb.mode}"
                is ModeFeedback.Unconfirmed -> {
                    val label = if (fb.online) fb.got ?: "unknown" else "offline"
                    "Mode not confirmed (station reports: $label)"
                }
            }

            Language.UA -> when (fb) {
                is ModeFeedback.Accepted -> "Команду «${fb.mode}» прийнято. Перевірка стану..."
                is ModeFeedback.Rejected -> "Станція відхилила режим «${fb.mode}»: ${fb.err}"
                is ModeFeedback.SendFailed -> "Не вдалося надіслати команду: ${fb.err}"
                is ModeFeedback.Confirmed -> "Поточний режим підтверджено: ${localizeModeLabel(lang, fb.mode)}"
                is ModeFeedback.Unconfirmed -> {
                    val label = if (fb.online) {
                        fb.got?.let { localizeModeLabel(lang, it) } ?: "невідомо"
                    } else {
                        "офлайн"
                    }
                    "Режим не підтверджено (станція повідомляє: $label)"
                }
            }
        }

        fun formatElapsed(lang: Language, millis: Long): String {
            val totalM = (millis / 60_000L).coerceAtLeast(0L)
            return when (lang) {
                Language.EN -> when {
                    totalM < 1L -> "< 1m"
                    totalM < 60L -> "${totalM}m"
                    totalM < 24L * 60L -> "${totalM / 60L}h ${(totalM % 60L).toString().padStart(2, '0')}m"
                    else -> {
                        val days = totalM / (24L * 60L)
                        val hours = (totalM % (24L * 60L)) / 60L
                        "${days}d ${hours.toString().padStart(2, '0')}h"
                    }
                }

                Language.UA -> when {
                    totalM < 1L -> "< 1 хв"
                    totalM < 60L -> "$totalM хв"
                    totalM < 24L * 60L -> "${totalM / 60L} год ${(totalM % 60L).toString().padStart(2, '0')} хв"
                    else -> {
                        val days = totalM / (24L * 60L)
                        val hours = (totalM % (24L * 60L)) / 60L
                        "$days д ${hours.toString().padStart(2, '0')} год"
                    }
                }
            }
        }

        fun notifTitleOnline(lang: Language, soc: String, mode: String): String =
            when (lang) {
                Language.EN -> "$soc% · $mode"
                Language.UA -> "$soc% · $mode"
            }

        fun notifBodyOnline(lang: Language, backupW: String, temp: String): String =
            when (lang) {
                Language.EN -> "Backup $backupW W · $temp °C"
                Language.UA -> "Резерв $backupW Вт · $temp °C"
            }

        fun notifOffline(lang: Language, ip: String, port: Int): String =
            when (lang) {
                Language.EN -> "Offline ($ip:$port)"
                Language.UA -> "Офлайн ($ip:$port)"
            }
    }
}
