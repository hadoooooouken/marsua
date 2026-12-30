package ua.marsua.app.data

import org.json.JSONObject
import ua.marsua.app.i18n.Strings
import kotlin.math.abs
import kotlin.math.roundToLong

const val GRID_IMPORT_THRESHOLD_W: Double = -5.0
const val GRID_IDLE_ABS_THRESHOLD_W: Double = 5.0
const val MAX_LOGS: Int = 300
const val MODE_CONFIRM_CHECKS: Int = 2
const val INTER_CALL_DELAY_MS: Long = 750L
const val MAX_ENDPOINT_MISSES: Int = 3

fun normalizeZero(v: Double): Double = if (abs(v) <= 0.5) 0.0 else v

fun normalizeZeroTenths(v: Double): Double = if (abs(v) <= 0.05) 0.0 else v

data class DeviceInfo(
    val device: String? = null,
    val ver: Long? = null,
    val bleMac: String? = null,
    val wifiMac: String? = null,
    val wifiName: String? = null,
    val ip: String? = null,
)

data class ModeStatus(
    val mode: String? = null,
    val ongridPower: Double? = null,
    val offgridPower: Double? = null,
    val batSoc: Double? = null,
    val timeNum: Long? = null,
    val enable: Boolean? = null,
    val weekSet: Long? = null,
    val startTime: String? = null,
    val endTime: String? = null,
    val power: Long? = null,
) {
    /**
     * The Marstek mobile app stores "UPS + Charge Power" as a 24/7
     * Manual charge schedule in slot #9 (00:00–23:59, week_set=127, power<0).
     */
    fun upsChargePowerW(): Long? {
        if (mode != "Manual") return null
        if (timeNum != 9L || enable != true || weekSet != 127L) return null
        if (startTime != "00:00" || endTime != "23:59") return null
        val p = power ?: return null
        return if (p < 0L) -p else null
    }

    fun displayLabel(lang: Language = Language.EN): String? {
        val w = upsChargePowerW()
        if (w != null) {
            val unit = Strings.tr(lang).unitW
            return "UPS · $w $unit"
        }
        return mode
    }
}

data class BatStatus(
    val soc: Double? = null,
    val chargFlag: Boolean? = null,
    val dischrgFlag: Boolean? = null,
    val batTemp: Double? = null,
    val batCapacity: Double? = null,
    val ratedCapacity: Double? = null,
    val batSoh: Double? = null,
    val batTotalInputEnergy: Double? = null,
    val batTotalOutputEnergy: Double? = null,
    val backupInputEnergy: Double? = null,
    val backupOutputEnergy: Double? = null,
)

data class EsStatus(
    val batSoc: Double? = null,
    val batCap: Double? = null,
    val pvPower: Double? = null,
    val ongridPower: Double? = null,
    val offgridPower: Double? = null,
    val totalPvEnergy: Double? = null,
    val totalGridOutputEnergy: Double? = null,
    val totalGridInputEnergy: Double? = null,
    val totalLoadEnergy: Double? = null,
)

data class Snapshot(
    val tsMillis: Long? = null,
    val lastOkTsMillis: Long? = null,
    val latencyMs: Long? = null,
    val online: Boolean = false,
    val isLikelyBypass: Boolean = false,
    val lastError: String? = null,
    val device: DeviceInfo? = null,
    val mode: ModeStatus? = null,
    val bat: BatStatus? = null,
    val es: EsStatus? = null,
    val rawJson: Map<String, String> = emptyMap(),
) {
    fun soc(): Double? = bat?.soc ?: es?.batSoc ?: mode?.batSoc

    fun offgridW(): Double? = es?.offgridPower ?: mode?.offgridPower

    fun ongridW(): Double? = es?.ongridPower ?: mode?.ongridPower

    fun pvW(): Double? = es?.pvPower

    fun modeName(): String? = mode?.mode

    fun upsChargePowerW(): Long? = mode?.upsChargePowerW()

    fun modeDisplayLabel(lang: Language = Language.EN): String? = mode?.displayLabel(lang)

    fun hasTelemetry(): Boolean =
        soc() != null || offgridW() != null || ongridW() != null || modeName() != null
}

sealed class ModeFeedback {
    val isOk: Boolean
        get() = this is Accepted || this is Confirmed

    data class Accepted(val mode: String) : ModeFeedback()
    data class Rejected(val mode: String, val err: String) : ModeFeedback()
    data class SendFailed(val err: String) : ModeFeedback()
    data class Confirmed(val mode: String) : ModeFeedback()
    data class Unconfirmed(val got: String?, val online: Boolean) : ModeFeedback()
}

fun isConfirmedFeedbackStale(feedback: ModeFeedback?, snap: Snapshot): Boolean {
    if (feedback !is ModeFeedback.Confirmed) return false
    if (!snap.online) return false
    val actual = snap.modeDisplayLabel(Language.EN) ?: return false
    return actual != feedback.mode
}

fun confirmPendingMode(pending: String, freshSnap: Snapshot): String? {
    if (!freshSnap.online) return null
    if (pending == "UPS") {
        if (freshSnap.modeName() == "UPS") return "UPS"
        if (freshSnap.upsChargePowerW() != null) return freshSnap.modeDisplayLabel(Language.EN)
        return null
    }
    return freshSnap.modeName()?.takeIf { it == pending }
}

fun buildSetModeParams(
    mode: String,
    passivePower: Long? = null,
    passiveCdTime: Long? = null,
): JSONObject {
    val cfg = JSONObject().put("mode", mode)
    when (mode) {
        "UPS" -> cfg.put("ups_cfg", JSONObject().put("enable", 1))
        "Auto" -> cfg.put("auto_cfg", JSONObject().put("enable", 1))
        "AI" -> cfg.put("ai_cfg", JSONObject().put("enable", 1))
        "Passive" -> cfg.put(
            "passive_cfg",
            JSONObject()
                .put("power", passivePower ?: 0L)
                .put("cd_time", passiveCdTime ?: 300L),
        )
    }
    return JSONObject()
        .put("id", 0)
        .put("config", cfg)
}

fun isSetModeAccepted(valObj: JSONObject): Boolean {
    if (valObj.has("error") && !valObj.isNull("error")) return false
    if (!valObj.has("result") || valObj.isNull("result")) return false
    return when (val result = valObj.opt("result")) {
        is Boolean -> result
        is Number -> result.toInt() != 0
        is JSONObject -> {
            if (result.has("set_result")) {
                when (val sr = result.opt("set_result")) {
                    is Boolean -> sr
                    is Number -> sr.toInt() != 0
                    else -> false
                }
            } else {
                true
            }
        }
        else -> false
    }
}

fun parseDevice(v: JSONObject): DeviceInfo = DeviceInfo(
    device = v.optStringOrNull("device"),
    ver = v.optLongOrNull("ver"),
    bleMac = v.optStringOrNull("ble_mac"),
    wifiMac = v.optStringOrNull("wifi_mac"),
    wifiName = v.optStringOrNull("wifi_name"),
    ip = v.optStringOrNull("ip"),
)

fun parseMode(v: JSONObject): ModeStatus {
    val power = if (v.has("power") && !v.isNull("power")) {
        val raw = v.opt("power")
        when (raw) {
            is Number -> raw.toDouble().roundToLong()
            is String -> raw.toDoubleOrNull()?.roundToLong()
            else -> null
        }
    } else {
        null
    }
    return ModeStatus(
        mode = v.optStringOrNull("mode"),
        ongridPower = v.optDoubleOrNull("ongrid_power"),
        offgridPower = v.optDoubleOrNull("offgrid_power"),
        batSoc = v.optDoubleOrNull("bat_soc"),
        timeNum = v.optLongOrNull("time_num"),
        enable = v.optBooleanOrNull("enable"),
        weekSet = v.optLongOrNull("week_set"),
        startTime = v.optStringOrNull("start_time"),
        endTime = v.optStringOrNull("end_time"),
        power = power,
    )
}

fun parseBat(v: JSONObject): BatStatus = BatStatus(
    soc = v.optDoubleOrNull("soc"),
    chargFlag = v.optBooleanOrNull("charg_flag"),
    dischrgFlag = v.optBooleanOrNull("dischrg_flag"),
    batTemp = v.optDoubleOrNull("bat_temp"),
    batCapacity = v.optDoubleOrNull("bat_capacity"),
    ratedCapacity = v.optDoubleOrNull("rated_capacity"),
    batSoh = v.optDoubleOrNull("bat_soh"),
    batTotalInputEnergy = v.optDoubleOrNull("bat_total_input_energy"),
    batTotalOutputEnergy = v.optDoubleOrNull("bat_total_output_energy"),
    backupInputEnergy = v.optDoubleOrNull("backup_input_energy"),
    backupOutputEnergy = v.optDoubleOrNull("backup_output_energy"),
)

fun parseEs(v: JSONObject): EsStatus = EsStatus(
    batSoc = v.optDoubleOrNull("bat_soc"),
    batCap = v.optDoubleOrNull("bat_cap"),
    pvPower = v.optDoubleOrNull("pv_power"),
    ongridPower = v.optDoubleOrNull("ongrid_power"),
    offgridPower = v.optDoubleOrNull("offgrid_power"),
    totalPvEnergy = v.optDoubleOrNull("total_pv_energy"),
    totalGridOutputEnergy = v.optDoubleOrNull("total_grid_output_energy"),
    totalGridInputEnergy = v.optDoubleOrNull("total_grid_input_energy"),
    totalLoadEnergy = v.optDoubleOrNull("total_load_energy"),
)
