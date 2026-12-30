package ua.marsua.app.data

import org.json.JSONObject
import java.io.File
import java.io.FileOutputStream

enum class Language(val code: String, val jsonName: String) {
    EN("EN", "en"),
    UA("UA", "ua");

    companion object {
        fun fromJson(value: String?): Language = when (value?.lowercase()) {
            "ua" -> UA
            else -> EN
        }
    }
}

const val DEFAULT_DOD_MIN_PCT: Int = 12
const val MAX_DOD_MIN_PCT: Int = 99

fun sanitizeDodMin(minPct: Int): Int = minPct.coerceIn(0, MAX_DOD_MIN_PCT)

fun normalizeBridgeHost(raw: String): String =
    raw.trim()
        .replaceFirst(Regex("^https?://", RegexOption.IGNORE_CASE), "")
        .trimEnd('/')

fun usableSocPct(rawSoc: Double, dodMinPct: Int): Double {
    val min = sanitizeDodMin(dodMinPct).toDouble()
    return if (min <= 0.0) {
        rawSoc.coerceIn(0.0, 100.0)
    } else {
        (((rawSoc - min) / (100.0 - min)) * 100.0).coerceIn(0.0, 100.0)
    }
}

data class AppConfig(
    val ip: String = "192.168.1.100",
    val port: Int = 30000,
    val pollIntervalSecs: Long = 15L,
    val timeoutMs: Long = 5000L,
    val pollEmMeter: Boolean = false,
    val persistHistory: Boolean = true,
    val language: Language = Language.EN,
    val dodMinPct: Int = DEFAULT_DOD_MIN_PCT,
    val showUsableSoc: Boolean = false,
    val backgroundMonitor: Boolean = false,
    val bridgeEnabled: Boolean = false,
    val bridgeHost: String = "",
    val bridgePort: Int = 30080,
    val bridgeToken: String = "",
) {
    fun requiresWorkerRestartOrRepoll(other: AppConfig): Boolean =
        ip != other.ip ||
            port != other.port ||
            pollIntervalSecs != other.pollIntervalSecs ||
            timeoutMs != other.timeoutMs ||
            pollEmMeter != other.pollEmMeter ||
            bridgeEnabled != other.bridgeEnabled ||
            bridgeHost != other.bridgeHost ||
            bridgePort != other.bridgePort ||
            bridgeToken != other.bridgeToken

    companion object {
        fun configFile(filesDir: File): File = File(filesDir, "config.json")

        fun load(filesDir: File): AppConfig {
            val file = configFile(filesDir)
            if (!file.exists()) return AppConfig()
            return runCatching {
                val obj = JSONObject(file.readText(Charsets.UTF_8))
                AppConfig(
                    ip = obj.optString("ip", "192.168.1.100").trim().ifEmpty { "192.168.1.100" },
                    port = obj.optInt("port", 30000).coerceIn(1, 65535),
                    pollIntervalSecs = obj.optLong("poll_interval_secs", 15L).coerceIn(5L, 120L),
                    timeoutMs = obj.optLong("timeout_ms", 5000L).coerceIn(500L, 10000L),
                    pollEmMeter = obj.optBoolean("poll_em_meter", false),
                    persistHistory = obj.optBoolean("persist_history", true),
                    language = Language.fromJson(obj.optString("language", "en")),
                    dodMinPct = sanitizeDodMin(obj.optInt("dod_min_pct", DEFAULT_DOD_MIN_PCT)),
                    showUsableSoc = obj.optBoolean("show_usable_soc", false),
                    backgroundMonitor = obj.optBoolean("background_monitor", false),
                    bridgeEnabled = obj.optBoolean("bridge_enabled", false),
                    bridgeHost = normalizeBridgeHost(obj.optString("bridge_host", "")),
                    bridgePort = obj.optInt("bridge_port", 30080).coerceIn(1024, 65535),
                    bridgeToken = obj.optString("bridge_token", "").trim(),
                )
            }.getOrDefault(AppConfig())
        }
    }

    fun save(filesDir: File): Result<Unit> = runCatching {
        if (!filesDir.exists()) filesDir.mkdirs()
        val obj = JSONObject().apply {
            put("ip", ip.trim())
            put("port", port.coerceIn(1, 65535))
            put("poll_interval_secs", pollIntervalSecs.coerceIn(5L, 120L))
            put("timeout_ms", timeoutMs.coerceIn(500L, 10000L))
            put("poll_em_meter", pollEmMeter)
            put("persist_history", persistHistory)
            put("language", language.jsonName)
            put("dod_min_pct", sanitizeDodMin(dodMinPct))
            put("show_usable_soc", showUsableSoc)
            put("background_monitor", backgroundMonitor)
            put("bridge_enabled", bridgeEnabled)
            put("bridge_host", normalizeBridgeHost(bridgeHost))
            put("bridge_port", bridgePort.coerceIn(1024, 65535))
            put("bridge_token", bridgeToken.trim())
        }
        val file = configFile(filesDir)
        val tmp = File(filesDir, "config.json.tmp")
        val bytes = obj.toString(2).toByteArray(Charsets.UTF_8)
        FileOutputStream(tmp, false).use { fos ->
            fos.write(bytes)
            fos.flush()
            fos.fd.sync()
        }
        if (!tmp.renameTo(file)) {
            FileOutputStream(file, false).use { fos ->
                fos.write(bytes)
                fos.flush()
                fos.fd.sync()
            }
            tmp.delete()
        }
    }
}
