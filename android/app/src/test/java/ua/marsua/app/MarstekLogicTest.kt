package ua.marsua.app

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import ua.marsua.app.data.AppConfig
import ua.marsua.app.data.BypassInput
import ua.marsua.app.data.BypassTracker
import ua.marsua.app.data.HistorySample
import ua.marsua.app.data.HistoryStore
import ua.marsua.app.data.Language
import ua.marsua.app.data.MAX_HISTORY_POINTS
import ua.marsua.app.data.MarstekClient
import ua.marsua.app.data.ModeFeedback
import ua.marsua.app.data.Snapshot
import ua.marsua.app.data.buildSetModeParams
import ua.marsua.app.data.confirmPendingMode
import ua.marsua.app.data.isConfirmedFeedbackStale
import ua.marsua.app.data.isSetModeAccepted
import ua.marsua.app.data.normalizeZero
import ua.marsua.app.data.normalizeZeroTenths
import ua.marsua.app.data.parseMode
import ua.marsua.app.data.sanitizeDodMin
import ua.marsua.app.data.scanGridHistory
import ua.marsua.app.data.usableSocPct
import ua.marsua.app.i18n.Strings
import ua.marsua.app.ui.ChartPoint
import ua.marsua.app.ui.decimatePoints
import ua.marsua.app.ui.findNearestPoint
import java.io.File
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetAddress
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference
import kotlin.math.abs

class MarstekLogicTest {
    @get:Rule
    val tempDir = TemporaryFolder()

    private val min = 60_000L

    private fun bpInput(
        ts: Long,
        ongridW: Double?,
        soc: Double?,
        batCap: Double?,
        batOut: Double?,
        backupOut: Double?,
        online: Boolean = true,
    ) = BypassInput(
        tsMillis = ts,
        online = online,
        ongridW = ongridW,
        soc = soc,
        batCapacity = batCap,
        batTotalOutputEnergy = batOut,
        backupOutputEnergy = backupOut,
    )

    @Test
    fun parsesMobileAppUpsManualProfile() {
        val raw = JSONObject(
            """
            {
                "id": 0, "mode": "Manual", "ongrid_power": 0, "offgrid_power": 0,
                "bat_soc": 80, "time_num": 9, "enable": 1, "week_set": 127,
                "start_time": "00:00", "end_time": "23:59", "power": -1500
            }
            """.trimIndent(),
        )
        val status = parseMode(raw)
        assertEquals(1500L, status.upsChargePowerW())
        assertEquals("UPS · 1500 W", status.displayLabel())
    }

    @Test
    fun parsesNegativeTimeNumAndIgnoresNonUpsManualSchedule() {
        val negSlot = parseMode(
            JSONObject("""{"mode":"Manual","time_num":-1,"enable":1,"week_set":127,"start_time":"00:00","end_time":"23:59","power":-1500}"""),
        )
        assertEquals(-1L, negSlot.timeNum)
        assertNull(negSlot.upsChargePowerW())
        assertEquals("Manual", negSlot.displayLabel())

        val slot1 = parseMode(
            JSONObject("""{"mode":"Manual","time_num":1,"enable":1,"week_set":127,"start_time":"00:00","end_time":"23:59","power":-1500}"""),
        )
        assertNull(slot1.upsChargePowerW())

        val discharge = parseMode(
            JSONObject("""{"mode":"Manual","time_num":9,"enable":true,"week_set":127,"start_time":"00:00","end_time":"23:59","power":800.4}"""),
        )
        assertEquals(800L, discharge.power)
        assertNull(discharge.upsChargePowerW())

        val strPower = parseMode(JSONObject("""{"mode":"Manual","enable":0,"power":"-1200.6"}"""))
        assertEquals(false, strPower.enable)
        assertEquals(-1201L, strPower.power)
    }

    @Test
    fun setModeAcceptedHandlesAllResponseShapes() {
        assertFalse(isSetModeAccepted(JSONObject("""{"id":1,"result":false}""")))
        assertFalse(isSetModeAccepted(JSONObject("""{"id":1,"result":{"set_result":false}}""")))
        assertFalse(isSetModeAccepted(JSONObject("""{"id":1,"result":{"set_result":0}}""")))
        assertFalse(isSetModeAccepted(JSONObject("""{"id":1,"error":{"code":-32602,"message":"bad"}}""")))
        assertFalse(isSetModeAccepted(JSONObject("""{"id":1,"result":null}""")))
        assertTrue(isSetModeAccepted(JSONObject("""{"id":1,"result":true}""")))
        assertTrue(isSetModeAccepted(JSONObject("""{"id":1,"result":{"set_result":true}}""")))
        assertTrue(isSetModeAccepted(JSONObject("""{"id":1,"result":{"set_result":1}}""")))
        assertTrue(isSetModeAccepted(JSONObject("""{"id":1,"error":null,"result":{}}""")))
    }

    @Test
    fun buildsNativeUpsParams() {
        val p = buildSetModeParams("UPS")
        assertEquals(0, p.getInt("id"))
        val cfg = p.getJSONObject("config")
        assertEquals("UPS", cfg.getString("mode"))
        assertEquals(1, cfg.getJSONObject("ups_cfg").getInt("enable"))
    }

    @Test
    fun confirmsUpsNativeAndManualSlot9() {
        val nativeSnap = Snapshot(online = true, mode = parseMode(JSONObject("""{"mode":"UPS"}""")))
        assertEquals("UPS", confirmPendingMode("UPS", nativeSnap))

        val manualUps = Snapshot(
            online = true,
            mode = parseMode(
                JSONObject("""{"mode":"Manual","time_num":9,"enable":1,"week_set":127,"start_time":"00:00","end_time":"23:59","power":-1500}"""),
            ),
        )
        assertEquals("UPS · 1500 W", confirmPendingMode("UPS", manualUps))
        assertNull(confirmPendingMode("Auto", nativeSnap))
        assertNull(confirmPendingMode("UPS", manualUps.copy(online = false)))
    }

    @Test
    fun clearsStaleConfirmedFeedbackOnlyOnActualModeChange() {
        val confirmedPassive = ModeFeedback.Confirmed("Passive")
        assertFalse(isConfirmedFeedbackStale(confirmedPassive, Snapshot(online = true, mode = parseMode(JSONObject("""{"mode":"Passive"}""")))))
        assertFalse(isConfirmedFeedbackStale(confirmedPassive, Snapshot(online = true, mode = null)))
        assertFalse(isConfirmedFeedbackStale(confirmedPassive, Snapshot(online = false, mode = parseMode(JSONObject("""{"mode":"UPS"}""")))))
        assertTrue(isConfirmedFeedbackStale(confirmedPassive, Snapshot(online = true, mode = parseMode(JSONObject("""{"mode":"UPS"}""")))))

        val confirmedUps1500 = ModeFeedback.Confirmed("UPS · 1500 W")
        val ups800 = Snapshot(
            online = true,
            mode = parseMode(
                JSONObject("""{"mode":"Manual","time_num":9,"enable":1,"week_set":127,"start_time":"00:00","end_time":"23:59","power":-800}"""),
            ),
        )
        assertTrue(isConfirmedFeedbackStale(confirmedUps1500, ups800))
        assertFalse(isConfirmedFeedbackStale(ModeFeedback.Accepted("Passive"), ups800))
    }

    @Test
    fun normalizesNegativeZero() {
        assertEquals(0.0, normalizeZero(-0.2), 0.0)
        assertEquals(-1.0, normalizeZero(-1.0), 0.0)
        assertEquals(0.0, normalizeZeroTenths(-0.04), 0.0)
    }

    @Test
    fun dodReserveMath() {
        assertEquals(12, sanitizeDodMin(12))
        assertEquals(99, sanitizeDodMin(150))
        assertTrue(abs(usableSocPct(100.0, 12) - 100.0) < 1e-6)
        assertTrue(abs(usableSocPct(12.0, 12) - 0.0) < 1e-6)
        assertTrue(abs(usableSocPct(76.0, 12) - (64.0 / 88.0 * 100.0)) < 1e-6)
    }

    @Test
    fun scansLastGridImportIncludingBypass() {
        val t0 = 1_700_000_000_000L
        val samples = listOf(
            HistorySample(tsMillis = t0, ongridW = 0.0, bypass = false),
            HistorySample(tsMillis = t0 + 1 * min, ongridW = -400.0, bypass = false),
            HistorySample(tsMillis = t0 + 5 * min, ongridW = 0.0, bypass = true),
            HistorySample(tsMillis = t0 + 6 * min, ongridW = 0.0, bypass = false),
        )
        val scan = scanGridHistory(samples)
        assertEquals(t0, scan.oldestGridTs)
        assertEquals(t0 + 5 * min, scan.lastGridTs)
        assertFalse(scan.approx)
        assertNull(scan.gap)
    }

    @Test
    fun scansGridHistoryReal20261230Case() {
        fun ts(h: Int, m: Int, s: Int): Long =
            java.time.OffsetDateTime.parse("2026-12-30T%02d:%02d:%02d+02:00".format(h, m, s))
                .toInstant()
                .toEpochMilli()

        val samples = listOf(
            HistorySample(tsMillis = ts(12, 36, 31), soc = 100.0, ongridW = 0.0, capacityWh = 5120.0, backupOutputEnergy = 6552.0, bypass = true),
            HistorySample(tsMillis = ts(14, 44, 12), soc = 100.0, ongridW = 0.0, capacityWh = 5120.0, backupOutputEnergy = 6787.0, bypass = false),
            HistorySample(tsMillis = ts(14, 48, 32), soc = 100.0, ongridW = 0.0, capacityWh = 5120.0, backupOutputEnergy = 6797.0, bypass = false),
            HistorySample(tsMillis = ts(14, 49, 34), soc = 100.0, ongridW = 0.0, capacityWh = null, backupOutputEnergy = null, bypass = null),
            HistorySample(tsMillis = ts(15, 9, 2), soc = 99.0, ongridW = 0.0, capacityWh = 5089.0, backupOutputEnergy = 6850.0, bypass = false),
        )
        val info = scanGridHistory(samples)
        assertTrue(info.approx)
        assertEquals(ts(14, 48, 32) to ts(15, 9, 2), info.gap)
        val est = info.lastGridTs!!
        assertTrue("Expected ~14:58:29, got $est", est in ts(14, 57, 0)..ts(14, 59, 0))
        assertEquals(ts(14, 58, 29), est)
    }

    @Test
    fun scansGridHistoryLongGapFollowedByImmediateDischarge() {
        fun ts(h: Int, m: Int, s: Int): Long =
            java.time.OffsetDateTime.parse("2026-12-30T%02d:%02d:%02d+02:00".format(h, m, s))
                .toInstant()
                .toEpochMilli()

        val samples = listOf(
            HistorySample(tsMillis = ts(12, 36, 31), soc = 100.0, ongridW = 0.0, capacityWh = 5120.0, backupOutputEnergy = 6552.0, bypass = true),
            HistorySample(tsMillis = ts(14, 44, 12), soc = 100.0, ongridW = 0.0, capacityWh = 5120.0, backupOutputEnergy = 6787.0, bypass = false),
            HistorySample(tsMillis = ts(14, 50, 0), soc = 99.0, ongridW = 0.0, capacityWh = 5090.0, backupOutputEnergy = 6813.0, bypass = false),
        )
        val info = scanGridHistory(samples)
        assertEquals(ts(12, 36, 31), info.lastGridTs)
        assertTrue(info.approx)
        assertEquals(ts(12, 36, 31) to ts(14, 44, 12), info.gap)
    }

    @Test
    fun scansGridHistoryIgnoresStalledCapacityDuringBlackout() {
        fun ts(h: Int, m: Int, s: Int): Long =
            java.time.OffsetDateTime.parse("2026-12-30T%02d:%02d:%02d+02:00".format(h, m, s))
                .toInstant()
                .toEpochMilli()

        val samples = listOf(
            HistorySample(tsMillis = ts(12, 0, 0), soc = 100.0, ongridW = 0.0, capacityWh = 5120.0, backupOutputEnergy = 6000.0, bypass = true),
            HistorySample(tsMillis = ts(14, 0, 0), soc = 60.0, ongridW = 0.0, capacityWh = 3070.0, backupOutputEnergy = 8000.0, bypass = false),
            HistorySample(tsMillis = ts(14, 10, 0), soc = 60.0, ongridW = 0.0, capacityWh = 3070.0, backupOutputEnergy = 8025.0, bypass = false),
            HistorySample(tsMillis = ts(14, 12, 0), soc = 59.0, ongridW = 0.0, capacityWh = 3065.0, backupOutputEnergy = 8030.0, bypass = false),
        )
        val info = scanGridHistory(samples)
        assertEquals(ts(12, 0, 0), info.lastGridTs)
    }

    @Test
    fun scansGridHistoryResetsAnchorOnDirectGridWithNullEnergy() {
        fun ts(h: Int, m: Int, s: Int): Long =
            java.time.OffsetDateTime.parse("2026-12-30T%02d:%02d:%02d+02:00".format(h, m, s))
                .toInstant()
                .toEpochMilli()

        val samples = listOf(
            HistorySample(tsMillis = ts(12, 0, 0), soc = 100.0, ongridW = 0.0, capacityWh = 5120.0, backupOutputEnergy = 6000.0, bypass = false),
            HistorySample(tsMillis = ts(12, 4, 0), soc = 100.0, ongridW = 0.0, capacityWh = 5120.0, backupOutputEnergy = 6010.0, bypass = false),
            HistorySample(tsMillis = ts(12, 5, 0), soc = 100.0, ongridW = -500.0, capacityWh = null, backupOutputEnergy = null, bypass = false),
            HistorySample(tsMillis = ts(12, 8, 0), soc = 100.0, ongridW = 0.0, capacityWh = 5120.0, backupOutputEnergy = 6030.0, bypass = false),
            HistorySample(tsMillis = ts(12, 9, 0), soc = 99.0, ongridW = 0.0, capacityWh = 5115.0, backupOutputEnergy = 6035.0, bypass = false),
        )
        val info = scanGridHistory(samples)
        assertEquals(ts(12, 5, 0), info.lastGridTs)
        assertFalse(info.approx)
        assertNull(info.gap)
    }

    @Test
    fun formatsElapsedDurationsCompactly() {
        assertEquals("< 1m", Strings.formatElapsed(Language.EN, -5_000L))
        assertEquals("< 1m", Strings.formatElapsed(Language.EN, 30_000L))
        assertEquals("4h 05m", Strings.formatElapsed(Language.EN, (4 * 60 + 5) * min))
        assertEquals("1d 03h", Strings.formatElapsed(Language.EN, (27 * 60) * min))
        assertEquals("< 1 хв", Strings.formatElapsed(Language.UA, 30_000L))
        assertEquals("4 год 05 хв", Strings.formatElapsed(Language.UA, (4 * 60 + 5) * min))
        assertEquals("1 д 03 год", Strings.formatElapsed(Language.UA, (27 * 60) * min))
    }

    @Test
    fun bypassTrackerSmallLoadDischargeAndCounterExit() {
        val t0 = 1_700_000_000_000L
        val t = BypassTracker()
        assertEquals(false, t.update(bpInput(t0, 0.0, 100.0, 5120.0, 85.0, 5570.0)))
        assertEquals(false, t.update(bpInput(t0 + 10 * min, 0.0, 100.0, 5120.0, 85.0, 5580.0)))
        assertNull(t.update(bpInput(t0 + 12 * min, 0.0, 100.0, null, null, null)))
        assertEquals(true, t.update(bpInput(t0 + 20 * min, 0.0, 100.0, 5120.0, 85.0, 5585.0)))
        assertNull(t.update(bpInput(t0 + 21 * min, 0.0, 100.0, null, null, null)))
        assertTrue(t.isActive())
        assertEquals(false, t.update(bpInput(t0 + 22 * min, 0.0, 100.0, 5115.0, 85.0, 5586.0)))

        // Exit on bat_total_output_energy growth
        assertEquals(false, t.update(bpInput(t0 + 23 * min, 0.0, 100.0, 5120.0, 85.0, 5600.0)))
        assertEquals(true, t.update(bpInput(t0 + 26 * min, 0.0, 100.0, 5120.0, 85.0, 5616.0)))
        assertEquals(false, t.update(bpInput(t0 + 27 * min, 0.0, 100.0, 5120.0, 86.0, 5617.0)))
    }

    @Test
    fun bypassTrackerInheritGapRolloverOfflineAndThresholds() {
        val t0 = 1_700_000_000_000L
        val t = BypassTracker()
        assertEquals(false, t.update(bpInput(t0, -400.0, 99.0, 5100.0, 85.0, 5500.0)))
        assertEquals(true, t.update(bpInput(t0 + 1 * min, 0.0, 100.0, 5120.0, 85.0, 5502.0)))
        // Offline gap does not advance lastValidTs
        assertEquals(false, t.update(bpInput(t0 + 2 * min, null, null, null, null, null, online = false)))
        assertEquals(true, t.update(bpInput(t0 + 3 * min, 0.0, 100.0, 5120.0, 85.0, 5503.0)))
        // Counter rollover resets
        assertEquals(false, t.update(bpInput(t0 + 4 * min, 0.0, 100.0, 5120.0, 85.0, 0.0)))
        assertEquals(true, t.update(bpInput(t0 + 7 * min, 0.0, 100.0, 5120.0, 85.0, 15.0)))
        // >15 min gap with unchanged batTotalOutputEnergy, full SoC before/after, and +85 Wh backup energy stays in bypass
        assertEquals(true, t.update(bpInput(t0 + 25 * min, 0.0, 100.0, 5120.0, 85.0, 100.0)))
        // Verify baseline was re-anchored to t0 + 25m (backup=100.0): a rollback to 90.0 (> old 15.0) resets latch
        assertEquals(false, t.update(bpInput(t0 + 26 * min, 0.0, 100.0, 5120.0, 85.0, 90.0)))

        // Reject inherit if battery dropped right after charging stops
        val t2 = BypassTracker()
        assertEquals(false, t2.update(bpInput(t0, -400.0, 100.0, 5120.0, 85.0, 5500.0)))
        assertEquals(false, t2.update(bpInput(t0 + 1 * min, 0.0, 100.0, 5115.0, 85.0, 5502.0)))

        // Exact thresholds -5.0 and +5.0 treated as idle
        val t3 = BypassTracker()
        assertEquals(false, t3.update(bpInput(t0, -5.0, 100.0, 5120.0, 85.0, 5500.0)))
        assertEquals(true, t3.update(bpInput(t0 + 3 * min, 5.0, 100.0, 5120.0, 85.0, 5515.0)))
    }

    @Test
    fun bypassTrackerHonorsHistoryExplicitFalse() {
        val t0 = 1_700_000_000_000L
        val samples = listOf(
            HistorySample(tsMillis = t0, soc = 100.0, capacityWh = 5120.0, ongridW = 0.0, backupOutputEnergy = 5570.0, batTotalOutputEnergy = 85.0, bypass = true),
            HistorySample(tsMillis = t0 + 2 * min, soc = 100.0, capacityWh = 5120.0, ongridW = 0.0, backupOutputEnergy = 5590.0, batTotalOutputEnergy = 85.0, bypass = false),
        )
        val t = BypassTracker.fromHistory(samples)
        assertEquals(false, t.update(bpInput(t0 + 3 * min, 0.0, 100.0, 5120.0, 85.0, 5595.0)))
    }

    @Test
    fun bypassTrackerPreservesBaselineAcrossNullPollAndHistoryWarmup() {
        val t0 = 1_700_000_000_000L
        val t = BypassTracker()
        assertEquals(false, t.update(bpInput(t0, 0.0, 100.0, 5120.0, 85.0, 6787.0)))
        // +10 Wh
        assertEquals(false, t.update(bpInput(t0 + 4 * min, 0.0, 100.0, 5120.0, 85.0, 6797.0)))
        // Null poll returns null without resetting baseline
        assertNull(t.update(bpInput(t0 + 5 * min, 0.0, 100.0, null, null, null)))
        // +6 Wh more (total +16 Wh) within 15 min -> immediately enters bypass
        assertEquals(true, t.update(bpInput(t0 + 6 * min, 0.0, 100.0, 5120.0, 85.0, 6803.0)))

        // History warmup ignores legacy null record with explicit bypass = false
        val samples = listOf(
            HistorySample(tsMillis = t0, soc = 100.0, capacityWh = 5120.0, ongridW = 0.0, backupOutputEnergy = 6787.0, batTotalOutputEnergy = 113.0, bypass = false),
            HistorySample(tsMillis = t0 + 4 * min, soc = 100.0, capacityWh = 5120.0, ongridW = 0.0, backupOutputEnergy = 6797.0, batTotalOutputEnergy = 113.0, bypass = false),
            HistorySample(tsMillis = t0 + 5 * min, soc = 100.0, capacityWh = null, ongridW = 0.0, backupOutputEnergy = null, batTotalOutputEnergy = null, bypass = false),
        )
        val fromHist = BypassTracker.fromHistory(samples)
        assertEquals(true, fromHist.update(bpInput(t0 + 6 * min, 0.0, 100.0, 5120.0, 113.0, 6803.0)))
    }

    @Test
    fun bypassTrackerResetsBaselineOnBackupCounterRollback() {
        val t0 = 1_700_000_000_000L
        val t = BypassTracker()
        assertEquals(false, t.update(bpInput(t0, 0.0, 100.0, 5120.0, 85.0, 500.0)))
        assertEquals(false, t.update(bpInput(t0 + 1 * min, 0.0, 100.0, 5120.0, 85.0, 499.9)))
        assertEquals(false, t.update(bpInput(t0 + 2 * min, 0.0, 100.0, 5120.0, 85.0, 513.9)))
        assertEquals(true, t.update(bpInput(t0 + 3 * min, 0.0, 100.0, 5120.0, 85.0, 514.9)))
    }

    @Test
    fun historyStoreHandlesCorruptTruncatedAndOutOfOrderSamples() {
        val dir = tempDir.newFolder("hist")
        val now = System.currentTimeMillis()
        val good1 = HistorySample(tsMillis = now - 5 * min, soc = 80.0, offgridW = 200.0)
        val good2 = HistorySample(tsMillis = now - 2 * min, soc = 85.0, offgridW = 250.0)
        val histFile = File(dir, "history.jsonl")
        // Write valid lines, a corrupt line, and a truncated line with no trailing newline.
        histFile.writeText(
            good1.toJsonLine() + "\n" +
                "{corrupt\n" +
                good2.toJsonLine() + "\n" +
                "{\"ts\":\"partial",
            Charsets.UTF_8,
        )

        val store = HistoryStore(dir, persist = true, loadImmediately = true)
        assertEquals(2, store.snapshot().size)
        assertTrue(histFile.readText(Charsets.UTF_8).endsWith("\n"))

        // Out-of-order push keeps samples sorted
        val middle = HistorySample(tsMillis = now - 3 * min, soc = 82.0, offgridW = 220.0)
        store.push(middle, nowMillis = now)
        val snap = store.snapshot()
        assertEquals(3, snap.size)
        assertEquals(80.0, snap[0].soc!!, 0.0)
        assertEquals(82.0, snap[1].soc!!, 0.0)
        assertEquals(85.0, snap[2].soc!!, 0.0)
    }

    @Test
    fun appConfigHandlesCorruptJsonAndClampsValues() {
        val dir = tempDir.newFolder("cfg")
        File(dir, "config.json").writeText("{not valid json", Charsets.UTF_8)
        assertEquals(AppConfig(), AppConfig.load(dir))

        File(dir, "config.json").writeText(
            """{"ip":"","port":99999,"poll_interval_secs":1,"timeout_ms":10,"dod_min_pct":200}""",
            Charsets.UTF_8,
        )
        val loaded = AppConfig.load(dir)
        assertEquals("192.168.1.100", loaded.ip)
        assertEquals(65535, loaded.port)
        assertEquals(5L, loaded.pollIntervalSecs)
        assertEquals(500L, loaded.timeoutMs)
        assertEquals(99, loaded.dodMinPct)

        assertFalse(loaded.requiresWorkerRestartOrRepoll(loaded.copy(language = Language.UA, showUsableSoc = true)))
        assertTrue(loaded.requiresWorkerRestartOrRepoll(loaded.copy(pollIntervalSecs = 30L)))
    }

    @Test
    fun chartsDecimationAndNearestPointEdgeCases() {
        assertTrue(decimatePoints(emptyList(), 0L, 100L, 10).isEmpty())
        val single = listOf(ChartPoint(10L, 42.0))
        assertEquals(1, decimatePoints(single, 10L, 10L, 10).size)
        val pair = listOf(ChartPoint(10L, 1.0), ChartPoint(20L, 2.0))
        assertEquals(2, decimatePoints(pair, 10L, 20L, 10).size)

        // Large series preserves peak (999.0) and endpoints
        val many = (0..100).map { i ->
            ChartPoint(i * 1000L, if (i == 53) 999.0 else 10.0)
        }
        val dec = decimatePoints(many, 0L, 100_000L, 10)
        assertTrue(dec.any { it.value == 999.0 })
        assertEquals(0L, dec.first().tsMillis)
        assertEquals(100_000L, dec.last().tsMillis)

        // Nearest point with maxDeltaMs
        assertNull(findNearestPoint(emptyList(), 50L))
        val valid = listOf(ChartPoint(1000L, 10.0), ChartPoint(10_000L, 20.0))
        assertNotNull(findNearestPoint(valid, 1500L, maxDeltaMs = 2_000L))
        assertNull(findNearestPoint(valid, 5_000L, maxDeltaMs = 2_000L))
        assertEquals(1000L, findNearestPoint(valid, 0L)?.tsMillis)
        assertEquals(10_000L, findNearestPoint(valid, 99_999L)?.tsMillis)
    }

    @Test
    fun bypassTrackerHandlesNegativeGapAndSocDrop() {
        val t0 = 1_700_000_000_000L
        val t = BypassTracker()
        assertEquals(false, t.update(bpInput(t0, 0.0, 100.0, 5120.0, 85.0, 5500.0)))
        assertEquals(true, t.update(bpInput(t0 + 3 * min, 0.0, 100.0, 5120.0, 85.0, 5516.0)))
        // Exit on SoC < 99%
        assertEquals(false, t.update(bpInput(t0 + 4 * min, 0.0, 98.0, 5120.0, 85.0, 5517.0)))

        // Re-enter and verify negative clock jump clears latch/baseline
        assertEquals(false, t.update(bpInput(t0 + 5 * min, 0.0, 100.0, 5120.0, 85.0, 5520.0)))
        assertEquals(true, t.update(bpInput(t0 + 8 * min, 0.0, 100.0, 5120.0, 85.0, 5536.0)))
        assertEquals(false, t.update(bpInput(t0 + 7 * min, 0.0, 100.0, 5120.0, 85.0, 5537.0)))
    }

    @Test
    fun bypassTrackerCrossGapValidationAndColdStart() {
        val t0 = 1_700_000_000_000L
        val gapMs = 191L * min // matches 23:58:33 -> 03:09:40

        // 1. Cold start from history + live poll after >15m gap confirms bypass immediately
        val hist = listOf(
            HistorySample(
                tsMillis = t0,
                soc = 100.0,
                capacityWh = 5120.0,
                ongridW = 0.0,
                backupOutputEnergy = 15213.0,
                batTotalOutputEnergy = 156.0,
                bypass = true,
            ),
        )
        val cold = BypassTracker.fromHistory(hist)
        assertEquals(true, cold.update(bpInput(t0 + gapMs, 0.0, 100.0, 5120.0, 156.0, 16103.0)))
        // Re-anchored baseline: rollback below 16103 resets even though 16000 > old 15213
        assertEquals(false, cold.update(bpInput(t0 + gapMs + min, 0.0, 100.0, 5120.0, 156.0, 16000.0)))

        // 2. Reject when batTotalOutputEnergy grew during gap
        val grew = BypassTracker.fromHistory(hist)
        assertEquals(false, grew.update(bpInput(t0 + gapMs, 0.0, 100.0, 5120.0, 157.0, 16103.0)))

        // 3. Reject when batTotalOutputEnergy decreased / reset to 0 after station reboot
        val reset = BypassTracker.fromHistory(hist)
        assertEquals(false, reset.update(bpInput(t0 + gapMs, 0.0, 100.0, 5120.0, 0.0, 16103.0)))

        // 4. Reject when either batTotalOutputEnergy is null
        val curNull = BypassTracker.fromHistory(hist)
        assertEquals(false, curNull.update(bpInput(t0 + gapMs, 0.0, 100.0, 5120.0, null, 16103.0)))
        val prevNull = BypassTracker.fromHistory(
            listOf(hist.first().copy(batTotalOutputEnergy = null)),
        )
        assertEquals(false, prevNull.update(bpInput(t0 + gapMs, 0.0, 100.0, 5120.0, 156.0, 16103.0)))

        // 5. Reject when prev SoC < 99% or cur SoC < 99%
        val prevLowSoc = BypassTracker.fromHistory(
            listOf(hist.first().copy(soc = 98.0, capacityWh = 5027.0, bypass = false)),
        )
        assertEquals(false, prevLowSoc.update(bpInput(t0 + gapMs, 0.0, 100.0, 5120.0, 156.0, 16103.0)))
        val curLowSoc = BypassTracker.fromHistory(hist)
        assertEquals(false, curLowSoc.update(bpInput(t0 + gapMs, 0.0, 98.0, 5120.0, 156.0, 16103.0)))

        // 6. Reject when capacity dropped >= 5 Wh or backup delta < 15 Wh
        val capDrop = BypassTracker.fromHistory(hist)
        assertEquals(false, capDrop.update(bpInput(t0 + gapMs, 0.0, 100.0, 5115.0, 156.0, 16103.0)))
        val smallDelta = BypassTracker.fromHistory(hist)
        assertEquals(false, smallDelta.update(bpInput(t0 + gapMs, 0.0, 100.0, 5120.0, 156.0, 15227.0)))

        // 7. Reject when recordedBypass is explicitly false in history replay
        val explicitFalse = BypassTracker.fromHistory(hist)
        assertEquals(
            false,
            explicitFalse.update(
                BypassInput(
                    tsMillis = t0 + gapMs,
                    online = true,
                    ongridW = 0.0,
                    soc = 100.0,
                    batCapacity = 5120.0,
                    batTotalOutputEnergy = 156.0,
                    backupOutputEnergy = 16103.0,
                    recordedBypass = false,
                ),
            ),
        )
    }

    @Test
    fun bypassTrackerPartialPollAfterGapPreservesCrossGapBaseline() {
        val t0 = 1_700_000_000_000L
        val t1 = t0 + 30L * min
        val hist = listOf(
            HistorySample(
                tsMillis = t0,
                soc = 100.0,
                capacityWh = 5120.0,
                ongridW = 0.0,
                backupOutputEnergy = 15213.0,
                batTotalOutputEnergy = 156.0,
                bypass = true,
            ),
        )

        // Partial idle poll after >15m gap returns null without clearing baseline/lastValid*.
        val t = BypassTracker.fromHistory(hist)
        assertNull(t.update(bpInput(t1, 0.0, 100.0, null, null, null)))
        assertFalse(t.isActive())
        assertEquals(true, t.update(bpInput(t1 + min, 0.0, 100.0, 5120.0, 156.0, 15240.0)))

        // Partial poll showing export/low SoC/explicit false still resets baseline.
        val badPartials = listOf(
            bpInput(t1, 200.0, 100.0, null, null, null),
            bpInput(t1, 0.0, 98.0, null, null, null),
            BypassInput(
                tsMillis = t1,
                online = true,
                ongridW = 0.0,
                soc = 100.0,
                batCapacity = null,
                batTotalOutputEnergy = null,
                backupOutputEnergy = null,
                recordedBypass = false,
            ),
        )
        for (bad in badPartials) {
            val tr = BypassTracker.fromHistory(hist)
            tr.update(bad)
            assertEquals(false, tr.update(bpInput(t1 + min, 0.0, 100.0, 5120.0, 156.0, 15240.0)))
        }

        // Partial poll showing charging must not return null (exits via normal reset + charging path).
        val charging = BypassTracker.fromHistory(hist)
        assertEquals(false, charging.update(bpInput(t1, -400.0, 100.0, null, null, null)))
    }

    @Test
    fun historyStoreRetentionMaxPointsPersistToggleAndClear() {
        val dir = tempDir.newFolder("hist_extra")
        val now = System.currentTimeMillis()
        val store = HistoryStore(dir, persist = false, loadImmediately = false)

        // 48h pruning
        store.push(HistorySample(tsMillis = now - 49L * 3600L * 1000L, soc = 50.0), nowMillis = now)
        store.push(HistorySample(tsMillis = now - 1L * 3600L * 1000L, soc = 90.0), nowMillis = now)
        assertEquals(1, store.snapshot().size)
        assertEquals(90.0, store.snapshot().first().soc!!, 0.0)

        // Toggle persist false -> true writes file
        val file = File(dir, "history.jsonl")
        assertFalse(file.exists())
        store.setPersist(true)
        assertTrue(file.exists())
        assertEquals(1, file.readLines(Charsets.UTF_8).count { it.isNotBlank() })

        // Clear removes both memory and file
        store.clear()
        assertTrue(store.snapshot().isEmpty())
        assertFalse(file.exists())

        // MAX_HISTORY_POINTS cap
        val capped = HistoryStore(tempDir.newFolder("hist_cap"), persist = false, loadImmediately = false)
        val base = now - 10_000L
        for (i in 0 until (MAX_HISTORY_POINTS + 5)) {
            capped.push(HistorySample(tsMillis = base + i, soc = 80.0), nowMillis = base + MAX_HISTORY_POINTS + 10L)
        }
        assertEquals(MAX_HISTORY_POINTS, capped.snapshot().size)
        assertEquals(base + 5L, capped.snapshot().first().tsMillis)
    }

    @Test
    fun marstekClientIgnoresGarbageAndMismatchedIdAndUnblocksOnClose() {
        val loopback = InetAddress.getByName("127.0.0.1")
        // 1. Ignore malformed JSON & wrong id until matching id arrives
        DatagramSocket(0, loopback).use { server ->
            val serverThread = Thread {
                val buf = ByteArray(4096)
                val req = DatagramPacket(buf, buf.size)
                server.receive(req)
                val reqJson = JSONObject(String(req.data, 0, req.length, Charsets.UTF_8))
                val id = reqJson.getLong("id")
                listOf(
                    "{not json",
                    """{"id":${id + 999},"result":{"wrong":true}}""",
                    """{"id":$id,"result":{"ok":true}}""",
                ).forEach { msg ->
                    val b = msg.toByteArray(Charsets.UTF_8)
                    server.send(DatagramPacket(b, b.size, req.address, req.port))
                }
            }.apply { isDaemon = true; start() }

            val client = MarstekClient()
            val res = client.call("127.0.0.1", server.localPort, 2000L, "Test.Echo", JSONObject())
            serverThread.join(1500)
            client.close()
            assertTrue(res.isSuccess)
            assertTrue(res.getOrThrow().json.getJSONObject("result").getBoolean("ok"))
        }

        // 2. close() unblocks pending receive() promptly (well before 5s timeout)
        DatagramSocket(0, loopback).use { blackhole ->
            val client = MarstekClient()
            val started = CountDownLatch(1)
            val resultRef = AtomicReference<Result<MarstekClient.RpcResponse>>()
            val t0 = System.nanoTime()
            val caller = Thread {
                started.countDown()
                resultRef.set(client.call("127.0.0.1", blackhole.localPort, 5000L, "Test.Block", JSONObject()))
            }.apply { isDaemon = true; start() }
            assertTrue(started.await(1, TimeUnit.SECONDS))
            Thread.sleep(150)
            client.close()
            caller.join(1500)
            val elapsedMs = (System.nanoTime() - t0) / 1_000_000L
            assertFalse(caller.isAlive)
            assertTrue(resultRef.get().isFailure)
            assertTrue("Expected fast unblock, took ${elapsedMs}ms", elapsedMs < 2000L)
        }
    }
}
