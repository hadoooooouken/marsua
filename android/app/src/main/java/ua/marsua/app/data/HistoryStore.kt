package ua.marsua.app.data

import org.json.JSONObject
import java.io.BufferedWriter
import java.io.File
import java.io.FileOutputStream
import java.io.OutputStreamWriter
import java.io.RandomAccessFile
import java.time.Instant
import java.time.OffsetDateTime
import java.time.ZoneId
import java.util.concurrent.Executor
import kotlin.math.roundToLong

const val MAX_HISTORY_POINTS: Int = 12_000
private const val HISTORY_RETENTION_MILLIS: Long = 48L * 3600L * 1000L
private const val COMPACT_EVERY: Int = 200

data class HistorySample(
    val tsMillis: Long,
    val soc: Double? = null,
    val capacityWh: Double? = null,
    val tempC: Double? = null,
    val offgridW: Double? = null,
    val ongridW: Double? = null,
    val pvW: Double? = null,
    val mode: String? = null,
    val soh: Double? = null,
    val backupOutputEnergy: Double? = null,
    val batTotalOutputEnergy: Double? = null,
    val bypass: Boolean? = null,
) {
    fun toJsonLine(): String {
        val obj = JSONObject()
        val odt = OffsetDateTime.ofInstant(Instant.ofEpochMilli(tsMillis), ZoneId.systemDefault())
        obj.put("ts", odt.toString())
        soc?.let { obj.put("soc", it) } ?: obj.put("soc", JSONObject.NULL)
        capacityWh?.let { obj.put("capacity_wh", it) } ?: obj.put("capacity_wh", JSONObject.NULL)
        tempC?.let { obj.put("temp_c", it) } ?: obj.put("temp_c", JSONObject.NULL)
        offgridW?.let { obj.put("offgrid_w", it) } ?: obj.put("offgrid_w", JSONObject.NULL)
        ongridW?.let { obj.put("ongrid_w", it) } ?: obj.put("ongrid_w", JSONObject.NULL)
        pvW?.let { obj.put("pv_w", it) } ?: obj.put("pv_w", JSONObject.NULL)
        mode?.let { obj.put("mode", it) } ?: obj.put("mode", JSONObject.NULL)
        soh?.let { obj.put("soh", it) } ?: obj.put("soh", JSONObject.NULL)
        backupOutputEnergy?.let { obj.put("backup_output_energy", it) }
        batTotalOutputEnergy?.let { obj.put("bat_total_output_energy", it) }
        bypass?.let { obj.put("bypass", it) }
        return obj.toString()
    }

    companion object {
        fun fromJsonLine(line: String): HistorySample? = runCatching {
            val obj = JSONObject(line)
            val tsStr = obj.optString("ts", "")
            if (tsStr.isEmpty()) return null
            val tsMillis = OffsetDateTime.parse(tsStr).toInstant().toEpochMilli()
            HistorySample(
                tsMillis = tsMillis,
                soc = obj.optDoubleOrNull("soc"),
                capacityWh = obj.optDoubleOrNull("capacity_wh"),
                tempC = obj.optDoubleOrNull("temp_c"),
                offgridW = obj.optDoubleOrNull("offgrid_w"),
                ongridW = obj.optDoubleOrNull("ongrid_w"),
                pvW = obj.optDoubleOrNull("pv_w"),
                mode = obj.optStringOrNull("mode"),
                soh = obj.optDoubleOrNull("soh"),
                backupOutputEnergy = obj.optDoubleOrNull("backup_output_energy"),
                batTotalOutputEnergy = obj.optDoubleOrNull("bat_total_output_energy"),
                bypass = obj.optBooleanOrNull("bypass"),
            )
        }.getOrNull()
    }
}

data class MergeResult(
    val added: List<HistorySample>,
    val appendedOnly: Boolean,
)

class HistoryStore(
    private val filesDir: File,
    private var persist: Boolean,
    loadImmediately: Boolean = true,
    private val diskExecutor: Executor? = null,
) {
    private val samples = ArrayList<HistorySample>()
    private var droppedSinceCompact: Int = 0
    private var loaded: Boolean = false

    init {
        if (loadImmediately) {
            loadIfNeeded()
        }
    }

    private fun cacheFile(): File = File(filesDir, "history.jsonl")

    private fun runDiskTask(task: () -> Unit) {
        val exec = diskExecutor
        if (exec != null) exec.execute(task) else task()
    }

    @Synchronized
    fun loadIfNeeded(): List<HistorySample> {
        if (!loaded) {
            loaded = true
            if (persist) {
                samples.addAll(loadCachedHistory())
            }
        }
        return samples.toList()
    }

    @Synchronized
    fun snapshot(): List<HistorySample> = samples.toList()

    @Synchronized
    fun setPersist(persist: Boolean) {
        val wasPersist = this.persist
        this.persist = persist
        if (persist && !wasPersist) {
            if (!loaded) {
                loadIfNeeded()
            } else {
                val copy = samples.toList()
                droppedSinceCompact = 0
                runDiskTask { rewriteCachedHistory(copy) }
            }
        }
    }

    @Synchronized
    fun push(sample: HistorySample, nowMillis: Long = System.currentTimeMillis()) {
        if (!loaded) {
            loadIfNeeded()
        }
        val outOfOrder = samples.isNotEmpty() && sample.tsMillis < samples.last().tsMillis
        if (outOfOrder) {
            var idx = samples.binarySearchBy(sample.tsMillis) { it.tsMillis }
            if (idx < 0) idx = -(idx + 1)
            samples.add(idx, sample)
            droppedSinceCompact += COMPACT_EVERY // force clean rewrite to keep file sorted
        } else {
            samples.add(sample)
        }
        val cutoff = nowMillis - HISTORY_RETENTION_MILLIS
        var expired = 0
        while (expired < samples.size && samples[expired].tsMillis < cutoff) {
            expired++
        }
        if (expired > 0) {
            samples.subList(0, expired).clear()
            droppedSinceCompact += expired
        }
        if (samples.size > MAX_HISTORY_POINTS) {
            val dropN = samples.size - MAX_HISTORY_POINTS
            samples.subList(0, dropN).clear()
            droppedSinceCompact += dropN
        }
        if (persist) {
            if (droppedSinceCompact >= COMPACT_EVERY) {
                val copy = samples.toList()
                droppedSinceCompact = 0
                runDiskTask { rewriteCachedHistory(copy) }
            } else {
                runDiskTask { appendCachedSample(sample) }
            }
        }
    }

    @Synchronized
    fun latestTsMillis(): Long? = samples.lastOrNull()?.tsMillis

    /**
     * Merges samples fetched from the desktop bridge, deduplicating by exact `tsMillis`.
     * Uses fast batch-append when all new samples are strictly newer than the previous tail.
     */
    @Synchronized
    fun mergeSamples(
        incoming: List<HistorySample>,
        nowMillis: Long = System.currentTimeMillis(),
    ): MergeResult {
        if (!loaded) {
            loadIfNeeded()
        }
        if (incoming.isEmpty()) return MergeResult(emptyList(), appendedOnly = true)
        val prevLastTs = samples.lastOrNull()?.tsMillis
        val existingTs = HashSet<Long>(samples.size + incoming.size)
        for (s in samples) existingTs.add(s.tsMillis)
        val cutoff = nowMillis - HISTORY_RETENTION_MILLIS
        val added = ArrayList<HistorySample>()
        for (s in incoming) {
            if (s.tsMillis < cutoff) continue
            if (existingTs.add(s.tsMillis)) {
                added.add(s)
            }
        }
        if (added.isEmpty()) return MergeResult(emptyList(), appendedOnly = true)
        added.sortBy { it.tsMillis }

        val strictlyNewer = prevLastTs != null && added.first().tsMillis > prevLastTs
        samples.addAll(added)
        if (!strictlyNewer) {
            samples.sortBy { it.tsMillis }
        }
        var expired = 0
        while (expired < samples.size && samples[expired].tsMillis < cutoff) {
            expired++
        }
        if (expired > 0) {
            samples.subList(0, expired).clear()
            droppedSinceCompact += expired
        }
        if (samples.size > MAX_HISTORY_POINTS) {
            val dropN = samples.size - MAX_HISTORY_POINTS
            samples.subList(0, dropN).clear()
            droppedSinceCompact += dropN
        }

        val canAppendOnly = strictlyNewer && droppedSinceCompact < COMPACT_EVERY
        if (persist) {
            if (canAppendOnly) {
                val batch = added.toList()
                runDiskTask { appendCachedSamples(batch) }
            } else {
                val copy = samples.toList()
                droppedSinceCompact = 0
                runDiskTask { rewriteCachedHistory(copy) }
            }
        }
        return MergeResult(added = added, appendedOnly = strictlyNewer)
    }

    @Synchronized
    fun clear() {
        samples.clear()
        droppedSinceCompact = 0
        loaded = true
        runDiskTask { runCatching { cacheFile().delete() } }
    }

    private fun endsWithNewline(file: File): Boolean {
        val len = file.length()
        if (len == 0L) return true
        return runCatching {
            RandomAccessFile(file, "r").use { raf ->
                raf.seek(len - 1L)
                raf.readByte() == '\n'.code.toByte()
            }
        }.getOrDefault(false)
    }

    private fun loadCachedHistory(): List<HistorySample> {
        val file = cacheFile()
        if (!file.exists()) return emptyList()
        val cutoff = System.currentTimeMillis() - HISTORY_RETENTION_MILLIS
        val out = ArrayList<HistorySample>()
        var dropped = !endsWithNewline(file)
        var needsSort = false
        var prevTs = Long.MIN_VALUE
        runCatching {
            file.useLines(Charsets.UTF_8) { lines ->
                for (line in lines) {
                    if (line.isBlank()) continue
                    val parsed = HistorySample.fromJsonLine(line)
                    if (parsed != null && parsed.tsMillis >= cutoff) {
                        if (parsed.tsMillis < prevTs) needsSort = true
                        prevTs = parsed.tsMillis
                        out.add(parsed)
                    } else {
                        dropped = true
                    }
                }
            }
        }
        if (needsSort) {
            out.sortBy { it.tsMillis }
            dropped = true
        }
        if (out.size > MAX_HISTORY_POINTS) {
            val dropN = out.size - MAX_HISTORY_POINTS
            out.subList(0, dropN).clear()
            dropped = true
        }
        if (dropped) {
            rewriteCachedHistory(out)
        }
        return out
    }

    private fun rewriteCachedHistory(list: List<HistorySample>): Boolean {
        val path = cacheFile()
        if (!filesDir.exists()) filesDir.mkdirs()
        val tmp = File(filesDir, "history.jsonl.tmp")
        val ok = runCatching {
            FileOutputStream(tmp, false).use { fos ->
                BufferedWriter(OutputStreamWriter(fos, Charsets.UTF_8)).use { w ->
                    for (s in list) {
                        w.write(s.toJsonLine())
                        w.newLine()
                    }
                    w.flush()
                    fos.fd.sync()
                }
            }
        }.isSuccess
        return if (ok) {
            if (tmp.renameTo(path)) {
                true
            } else {
                runCatching { tmp.copyTo(path, overwrite = true); tmp.delete() }.isSuccess
            }
        } else {
            tmp.delete()
            false
        }
    }

    private fun appendCachedSample(sample: HistorySample) {
        appendCachedSamples(listOf(sample))
    }

    private fun appendCachedSamples(batch: List<HistorySample>) {
        if (batch.isEmpty()) return
        if (!filesDir.exists()) filesDir.mkdirs()
        runCatching {
            FileOutputStream(cacheFile(), true).use { fos ->
                BufferedWriter(OutputStreamWriter(fos, Charsets.UTF_8)).use { w ->
                    for (sample in batch) {
                        w.write(sample.toJsonLine())
                        w.newLine()
                    }
                    w.flush()
                }
            }
        }
    }
}

private const val GRID_EXCESS_WH = BYPASS_ENTER_DELTA_WH
private const val MAX_INTERP_GAP_SECS = 3600L
private const val MAX_INTERP_GAP_MILLIS = MAX_INTERP_GAP_SECS * 1000L
private const val EST_INVERTER_EFF = 0.88
private const val COUNTER_RESET_EPS = 1e-6

data class GridHistoryInfo(
    val lastGridTs: Long? = null,
    val oldestGridTs: Long? = null,
    val approx: Boolean = false,
    val gap: Pair<Long, Long>? = null,
)

private data class EnergyPoint(
    val tsMillis: Long,
    val backupWh: Double,
    val capWh: Double,
    val isFull: Boolean,
)

fun scanGridHistory(samples: List<HistorySample>): GridHistoryInfo {
    var oldest: Long? = null
    var lastGridTs: Long? = null
    var approx = false
    var approxGap: Pair<Long, Long>? = null
    var prevValid: EnergyPoint? = null
    var plateauStart: EnergyPoint? = null

    for (s in samples) {
        if (oldest == null && s.ongridW != null) {
            oldest = s.tsMillis
        }

        val isFull = s.soc != null && s.soc >= BYPASS_SOC_THRESHOLD
        val energy = if (s.backupOutputEnergy != null && s.capacityWh != null) {
            EnergyPoint(
                tsMillis = s.tsMillis,
                backupWh = s.backupOutputEnergy,
                capWh = s.capacityWh,
                isFull = isFull,
            )
        } else {
            null
        }

        // 1. Direct grid confirmation (always reset anchor, even when energy is null).
        val directGrid = s.bypass == true || (s.ongridW != null && s.ongridW < GRID_IMPORT_THRESHOLD_W)
        if (directGrid) {
            lastGridTs = s.tsMillis
            approx = false
            approxGap = null
            prevValid = energy
            plateauStart = energy?.takeIf { it.isFull }
            continue
        }

        // 2. Skip incomplete energy samples.
        val curr = energy ?: continue

        // 3. Valid energy sample without direct grid flag.
        val prev = prevValid
        if (prev != null) {
            val dtMs = curr.tsMillis - prev.tsMillis
            val counterReset = curr.backupWh + COUNTER_RESET_EPS < prev.backupWh
            if (dtMs < 0L || counterReset || (dtMs > BYPASS_MAX_GAP_MILLIS && curr.capWh >= prev.capWh)) {
                plateauStart = curr.takeIf { it.isFull }
                prevValid = curr
                continue
            }

            if (curr.capWh < prev.capWh) {
                val anchor = plateauStart
                if (prev.isFull && anchor != null) {
                    val dBackupTotal = curr.backupWh - anchor.backupWh
                    val dCapTotal = (anchor.capWh - curr.capWh).coerceAtLeast(0.0)
                    if (dBackupTotal - dCapTotal >= GRID_EXCESS_WH) {
                        val dBackupStep = curr.backupWh - prev.backupWh
                        val dCapStep = (prev.capWh - curr.capWh).coerceAtLeast(0.0)
                        val estTs = if (dBackupStep > dCapStep && dtMs > 0L && dtMs <= MAX_INTERP_GAP_MILLIS) {
                            val batAcWh = (dCapStep * EST_INVERTER_EFF).coerceAtMost(dBackupStep)
                            val gridFrac = ((dBackupStep - batAcWh) / dBackupStep).coerceIn(0.0, 1.0)
                            val dtSecs = dtMs.toDouble() / 1000.0
                            val offsetSecs = (dtSecs * gridFrac).roundToLong()
                            prev.tsMillis + offsetSecs * 1000L
                        } else {
                            prev.tsMillis
                        }
                        if (lastGridTs == null || estTs > lastGridTs) {
                            lastGridTs = estTs
                            approx = true
                            approxGap = if (dtMs > BYPASS_MAX_GAP_MILLIS) prev.tsMillis to curr.tsMillis else null
                        }
                    }
                }
                plateauStart = null
            } else if (!curr.isFull) {
                plateauStart = null
            } else if (plateauStart == null) {
                plateauStart = curr
            }
        } else {
            plateauStart = curr.takeIf { it.isFull }
        }
        prevValid = curr
    }

    // 4. Post-check poll gaps after lastGridTs.
    val lg = lastGridTs
    if (lg != null && approxGap == null) {
        var prevTs: Long? = null
        for (s in samples) {
            if (s.tsMillis < lg) continue
            if (prevTs != null && (s.tsMillis - prevTs) > BYPASS_MAX_GAP_MILLIS) {
                approx = true
                approxGap = prevTs to s.tsMillis
                break
            }
            prevTs = s.tsMillis
        }
    }

    return GridHistoryInfo(
        lastGridTs = lastGridTs,
        oldestGridTs = oldest,
        approx = approx,
        gap = approxGap,
    )
}

internal fun JSONObject.optDoubleOrNull(key: String): Double? {
    if (!has(key) || isNull(key)) return null
    val raw = opt(key)
    return when (raw) {
        is Number -> raw.toDouble().takeIf { it.isFinite() }
        is String -> raw.toDoubleOrNull()?.takeIf { it.isFinite() }
        else -> null
    }
}

internal fun JSONObject.optLongOrNull(key: String): Long? {
    if (!has(key) || isNull(key)) return null
    val raw = opt(key)
    return when (raw) {
        is Number -> raw.toLong()
        is String -> raw.toLongOrNull()
        else -> null
    }
}

internal fun JSONObject.optStringOrNull(key: String): String? {
    if (!has(key) || isNull(key)) return null
    val s = optString(key)
    return s.ifEmpty { null }
}

internal fun JSONObject.optBooleanOrNull(key: String): Boolean? {
    if (!has(key) || isNull(key)) return null
    val raw = opt(key)
    return when (raw) {
        is Boolean -> raw
        is Number -> raw.toInt() != 0
        else -> null
    }
}
