package ua.marsua.app.data

import kotlin.math.abs

internal const val BYPASS_SOC_THRESHOLD = 99.0
internal const val BYPASS_ENTER_DELTA_WH = 15.0
private const val BYPASS_CAP_DROP_RESET_WH = 5.0
internal const val BYPASS_MAX_GAP_SECS = 15L * 60L
internal const val BYPASS_MAX_GAP_MILLIS = BYPASS_MAX_GAP_SECS * 1000L
private const val COUNTER_RESET_EPS = 1e-6

data class BypassInput(
    val tsMillis: Long,
    val online: Boolean,
    val ongridW: Double?,
    val soc: Double?,
    val batCapacity: Double?,
    val batTotalOutputEnergy: Double?,
    val backupOutputEnergy: Double?,
    val recordedBypass: Boolean? = null,
)

private data class BypassBaseline(
    var backupOutputEnergy: Double?,
    var batCapacity: Double?,
    var batTotalOutputEnergy: Double?,
)

/**
 * Stateful detector that infers grid bypass when `ongrid_power` stays ~0 W at >=99% SoC.
 * Direct port of Rust `BypassTracker`.
 */
class BypassTracker {
    private var baseline: BypassBaseline? = null
    private var active: Boolean = false
    private var wasCharging: Boolean = false
    private var lastValidTsMillis: Long? = null
    private var lastValidSoc: Double? = null

    fun isActive(): Boolean = active

    fun reset() {
        baseline = null
        active = false
        wasCharging = false
        lastValidTsMillis = null
        lastValidSoc = null
    }

    fun update(input: BypassInput): Boolean? {
        if (!input.online) return false

        val hasEnergy = input.batCapacity != null && input.backupOutputEnergy != null

        val prevTs = lastValidTsMillis
        if (prevTs != null) {
            val gap = input.tsMillis - prevTs
            if (gap < 0L) {
                baseline = null
                active = false
                wasCharging = false
                if (!hasEnergy) {
                    lastValidTsMillis = null
                    lastValidSoc = null
                }
            } else if (gap > BYPASS_MAX_GAP_MILLIS) {
                val base = baseline
                val prevSocFull = lastValidSoc != null && lastValidSoc!! >= BYPASS_SOC_THRESHOLD
                val curSocFull = input.soc != null && input.soc >= BYPASS_SOC_THRESHOLD
                val curIdle = input.ongridW != null && abs(input.ongridW) <= GRID_IDLE_ABS_THRESHOLD_W
                val crossGapBypass = hasEnergy &&
                    input.recordedBypass != false &&
                    prevSocFull &&
                    curSocFull &&
                    curIdle &&
                    base != null &&
                    base.batCapacity != null &&
                    base.backupOutputEnergy != null &&
                    base.batTotalOutputEnergy != null &&
                    input.batTotalOutputEnergy != null &&
                    (input.batCapacity!! - base.batCapacity!!) > -BYPASS_CAP_DROP_RESET_WH &&
                    (input.backupOutputEnergy!! - base.backupOutputEnergy!!) >= BYPASS_ENTER_DELTA_WH &&
                    abs(input.batTotalOutputEnergy - base.batTotalOutputEnergy!!) <= COUNTER_RESET_EPS

                if (crossGapBypass) {
                    active = true
                    wasCharging = false
                    baseline = BypassBaseline(
                        backupOutputEnergy = input.backupOutputEnergy,
                        batCapacity = input.batCapacity,
                        batTotalOutputEnergy = input.batTotalOutputEnergy,
                    )
                    lastValidTsMillis = input.tsMillis
                    lastValidSoc = input.soc
                    return true
                }

                if (!hasEnergy) {
                    val isCharging = input.ongridW != null && input.ongridW < GRID_IMPORT_THRESHOLD_W
                    val isExporting = input.ongridW != null && input.ongridW > GRID_IDLE_ABS_THRESHOLD_W
                    val isLowSoc = input.soc != null && input.soc < BYPASS_SOC_THRESHOLD
                    if (input.recordedBypass != false && !isCharging && !isExporting && !isLowSoc) {
                        active = false
                        wasCharging = false
                        return null
                    }
                }

                baseline = null
                active = false
                wasCharging = false
                if (!hasEnergy) {
                    lastValidTsMillis = null
                    lastValidSoc = null
                }
            }
        }

        if (input.ongridW != null && input.ongridW < GRID_IMPORT_THRESHOLD_W) {
            if (hasEnergy) {
                lastValidTsMillis = input.tsMillis
                lastValidSoc = input.soc
            }
            wasCharging = true
            active = false
            val prev = baseline
            val batCap = input.batCapacity ?: prev?.batCapacity
            val batOut = input.batTotalOutputEnergy ?: prev?.batTotalOutputEnergy
            baseline = if (batCap != null || batOut != null) {
                BypassBaseline(
                    backupOutputEnergy = null,
                    batCapacity = batCap,
                    batTotalOutputEnergy = batOut,
                )
            } else {
                null
            }
            return false
        }

        if (input.ongridW != null && input.ongridW > GRID_IDLE_ABS_THRESHOLD_W) {
            if (hasEnergy) {
                lastValidTsMillis = input.tsMillis
                lastValidSoc = input.soc
            }
            wasCharging = false
            active = false
            baseline = null
            return false
        }

        if (input.soc != null && input.soc < BYPASS_SOC_THRESHOLD) {
            if (hasEnergy) {
                lastValidTsMillis = input.tsMillis
                lastValidSoc = input.soc
            }
            wasCharging = false
            active = false
            baseline = null
            return false
        }

        // Ignore incomplete polls (missing capacity_wh or backup_output_energy)
        // so we neither break baseline/active nor persist a false `bypass: false`.
        val curCap = input.batCapacity
        val curBackup = input.backupOutputEnergy
        if (curCap == null || curBackup == null) {
            return null
        }

        lastValidTsMillis = input.tsMillis
        lastValidSoc = input.soc

        val currentBase = baseline
        if (currentBase != null) {
            val capDropped = currentBase.batCapacity != null &&
                (curCap - currentBase.batCapacity!!) <= -BYPASS_CAP_DROP_RESET_WH
            val batOutGrew = currentBase.batTotalOutputEnergy != null &&
                input.batTotalOutputEnergy != null &&
                input.batTotalOutputEnergy > currentBase.batTotalOutputEnergy!! + 0.001
            if (capDropped || batOutGrew) {
                wasCharging = false
                active = false
                baseline = null
                return false
            }

            val backupReset = currentBase.backupOutputEnergy != null &&
                curBackup + COUNTER_RESET_EPS < currentBase.backupOutputEnergy!!
            val batOutReset = currentBase.batTotalOutputEnergy != null &&
                input.batTotalOutputEnergy != null &&
                input.batTotalOutputEnergy + COUNTER_RESET_EPS < currentBase.batTotalOutputEnergy!!
            if (backupReset || batOutReset) {
                wasCharging = false
                active = false
                baseline = BypassBaseline(
                    backupOutputEnergy = curBackup,
                    batCapacity = curCap,
                    batTotalOutputEnergy = input.batTotalOutputEnergy,
                )
                return false
            }
        }

        if (input.recordedBypass == false) {
            if (active) baseline = null
            active = false
            wasCharging = false
        }

        val isIdle = input.ongridW != null && abs(input.ongridW) <= GRID_IDLE_ABS_THRESHOLD_W
        val isFull = input.soc != null && input.soc >= BYPASS_SOC_THRESHOLD

        if (!isIdle || !isFull) {
            return active
        }

        if (wasCharging) {
            active = true
            wasCharging = false
        }

        if (input.recordedBypass == true) {
            active = true
        }

        val base = baseline
        if (base == null) {
            baseline = BypassBaseline(
                backupOutputEnergy = curBackup,
                batCapacity = curCap,
                batTotalOutputEnergy = input.batTotalOutputEnergy,
            )
        } else {
            if (base.batCapacity == null || curCap > base.batCapacity!!) {
                base.batCapacity = curCap
            }
            if (base.backupOutputEnergy == null) {
                base.backupOutputEnergy = curBackup
            }
            if (base.batTotalOutputEnergy == null && input.batTotalOutputEnergy != null) {
                base.batTotalOutputEnergy = input.batTotalOutputEnergy
            }
            if (!active && input.recordedBypass != false) {
                val bBackup = base.backupOutputEnergy
                if (bBackup != null && (curBackup - bBackup) >= BYPASS_ENTER_DELTA_WH) {
                    active = true
                }
            }
        }

        return active
    }

    companion object {
        fun fromHistory(samples: List<HistorySample>): BypassTracker {
            val tracker = BypassTracker()
            for (s in samples) {
                tracker.update(
                    BypassInput(
                        tsMillis = s.tsMillis,
                        online = true,
                        ongridW = s.ongridW,
                        soc = s.soc,
                        batCapacity = s.capacityWh,
                        batTotalOutputEnergy = s.batTotalOutputEnergy,
                        backupOutputEnergy = s.backupOutputEnergy,
                        recordedBypass = s.bypass,
                    ),
                )
            }
            return tracker
        }
    }
}
