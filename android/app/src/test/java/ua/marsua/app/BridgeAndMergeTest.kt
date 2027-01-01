package ua.marsua.app

import com.sun.net.httpserver.HttpServer
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import ua.marsua.app.data.AppConfig
import ua.marsua.app.data.BRIDGE_HISTORY_UPLOAD_BATCH
import ua.marsua.app.data.BRIDGE_REFRESH_INITIAL_DELAY_MS
import ua.marsua.app.data.BRIDGE_REFRESH_POLL_INTERVAL_MS
import ua.marsua.app.data.BRIDGE_REFRESH_TIMEOUT_MS
import ua.marsua.app.data.BridgeClient
import ua.marsua.app.data.BridgeHttpException
import ua.marsua.app.data.BridgeRefreshWaitResult
import ua.marsua.app.data.BridgeStateResponse
import ua.marsua.app.data.HistorySample
import ua.marsua.app.data.HistoryStore
import ua.marsua.app.data.ModeFeedback
import ua.marsua.app.data.Snapshot
import ua.marsua.app.data.WorkerCommand
import ua.marsua.app.data.awaitBridgeRefreshSnapshot
import ua.marsua.app.data.encodeBridgeHistory
import ua.marsua.app.data.normalizeBridgeHost
import ua.marsua.app.ui.SettingsDraft
import java.net.InetSocketAddress
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference

class BridgeAndMergeTest {
    @get:Rule
    val tempDir = TemporaryFolder()

    @Test
    fun bridgeClientFetchesStateHistoryPostsCommandsAndHandlesTimeout() {
        val lastToken = AtomicReference<String?>(null)
        val lastSince = AtomicReference<String?>(null)
        val refreshCalled = AtomicBoolean(false)
        val lastModeBody = AtomicReference<String>("")
        val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0)
        val port = server.address.port
        val now = System.currentTimeMillis()

        server.createContext("/state") { ex ->
            val tok = ex.requestHeaders.getFirst("X-Marsua-Token")
            lastToken.set(tok)
            if (tok == "slow") {
                Thread.sleep(500)
                ex.sendResponseHeaders(200, -1)
                ex.close()
                return@createContext
            }
            if (tok != "secret123") {
                val b = """{"error":"unauthorized"}""".toByteArray(Charsets.UTF_8)
                ex.sendResponseHeaders(401, b.size.toLong())
                ex.responseBody.use { it.write(b) }
                return@createContext
            }
            val body = """
                {
                  "server_ts_millis": $now,
                  "poll_interval_secs": 60,
                  "endpoint_ip": "192.168.1.100",
                  "endpoint_port": 30000,
                  "pending_mode": null,
                  "mode_feedback": { "kind": "confirmed", "mode": "UPS" },
                  "snapshot": {
                    "ts_millis": ${now - 5000},
                    "last_ok_ts_millis": ${now - 5000},
                    "latency_ms": 140,
                    "online": true,
                    "is_likely_bypass": true,
                    "device": { "device": "VenusE 3.0", "ver": 401, "wifi_name": "home" },
                    "mode": { "mode": "Manual", "time_num": 9, "enable": true, "week_set": 127, "start_time": "00:00", "end_time": "23:59", "power": -400 },
                    "bat": { "soc": 100.0, "bat_capacity": 5120.0, "rated_capacity": 5120.0, "bat_soh": 99.0, "bat_temp": 24.0 },
                    "es": { "offgrid_power": 150.0, "ongrid_power": 0.0 },
                    "raw_json": { "Bat.GetStatus": "{}" }
                  }
                }
            """.trimIndent().toByteArray(Charsets.UTF_8)
            ex.sendResponseHeaders(200, body.size.toLong())
            ex.responseBody.use { it.write(body) }
        }

        server.createContext("/history") { ex ->
            if (ex.requestMethod == "POST") {
                if (ex.requestHeaders.getFirst("X-Marsua-Token") != "secret123") {
                    ex.sendResponseHeaders(401, -1)
                    ex.close()
                    return@createContext
                }
                val reqBody = ex.requestBody.readBytes().toString(Charsets.UTF_8)
                lastModeBody.set(reqBody)
                val b = """{"ok":true,"added":1}""".toByteArray(Charsets.UTF_8)
                ex.sendResponseHeaders(200, b.size.toLong())
                ex.responseBody.use { it.write(b) }
                return@createContext
            }
            lastSince.set(ex.requestURI.rawQuery)
            val body = """
                {
                  "server_ts_millis": $now,
                  "samples": [
                    { "ts_millis": ${now - 60000}, "soc": 100.0, "offgrid_w": 150.0, "ongrid_w": 0.0, "bypass": true },
                    { "ts_millis": ${now - 30000}, "soc": 100.0, "capacity_wh": null, "offgrid_w": 140.0, "ongrid_w": 0.0, "backup_output_energy": null, "bypass": null }
                  ]
                }
            """.trimIndent().toByteArray(Charsets.UTF_8)
            ex.sendResponseHeaders(200, body.size.toLong())
            ex.responseBody.use { it.write(body) }
        }

        server.createContext("/refresh") { ex ->
            if (ex.requestMethod == "POST" && ex.requestHeaders.getFirst("X-Marsua-Token") == "secret123") {
                refreshCalled.set(true)
                val b = """{"ok":true}""".toByteArray(Charsets.UTF_8)
                ex.sendResponseHeaders(202, b.size.toLong())
                ex.responseBody.use { it.write(b) }
            } else {
                ex.sendResponseHeaders(401, -1)
                ex.close()
            }
        }

        server.createContext("/mode") { ex ->
            val reqBody = ex.requestBody.readBytes().toString(Charsets.UTF_8)
            lastModeBody.set(reqBody)
            if (reqBody.contains("BadMode")) {
                val b = """{"error":"invalid mode"}""".toByteArray(Charsets.UTF_8)
                ex.sendResponseHeaders(400, b.size.toLong())
                ex.responseBody.use { it.write(b) }
            } else {
                val b = """{"ok":true}""".toByteArray(Charsets.UTF_8)
                ex.sendResponseHeaders(202, b.size.toLong())
                ex.responseBody.use { it.write(b) }
            }
        }

        server.start()
        try {
            val client = BridgeClient(connectTimeoutMs = 500, readTimeoutMs = 1000)

            // 401 when token wrong
            val unauth = client.fetchState("127.0.0.1", port, "wrong")
            assertTrue(unauth.isFailure)
            assertEquals(401, (unauth.exceptionOrNull() as BridgeHttpException).code)

            // 200 with valid token + normalized host with http:// and trailing /
            val ok = client.fetchState("http://127.0.0.1/", port, "secret123").getOrThrow()
            assertEquals("secret123", lastToken.get())
            assertTrue(ok.isFresh())
            assertTrue(ok.snapshot.online)
            assertTrue(ok.snapshot.isLikelyBypass)
            assertEquals(400L, ok.snapshot.upsChargePowerW())
            assertEquals(ModeFeedback.Confirmed("UPS"), ok.modeFeedback)

            // Delta history with since
            val hist = client.fetchHistory("127.0.0.1", port, "secret123", 123456L).getOrThrow()
            assertEquals("since=123456", lastSince.get())
            assertEquals(2, hist.size)
            assertEquals(true, hist[0].bypass)
            assertEquals(null, hist[1].bypass)
            assertEquals(null, hist[1].capacityWh)
            assertEquals(null, hist[1].backupOutputEnergy)

            // Full history (since = null)
            val fullHist = client.fetchHistory("127.0.0.1", port, "secret123", null).getOrThrow()
            assertEquals(null, lastSince.get())
            assertEquals(2, fullHist.size)

            // POST /history
            val added = client.postHistory(
                "127.0.0.1",
                port,
                "secret123",
                listOf(
                    HistorySample(
                        tsMillis = now - 15_000L,
                        soc = 98.0,
                        capacityWh = 4950.0,
                        ongridW = -250.0,
                        offgridW = 110.0,
                        backupOutputEnergy = 6700.0,
                        bypass = false,
                    ),
                ),
            ).getOrThrow()
            assertEquals(1, added)
            assertTrue(lastModeBody.get().contains("\"ts_millis\":${now - 15_000L}"))
            assertTrue(lastModeBody.get().contains("\"ongrid_w\":-250"))

            // POST /refresh
            assertTrue(client.postRefresh("127.0.0.1", port, "secret123").isSuccess)
            assertTrue(refreshCalled.get())

            // POST /mode (202 valid + 400 invalid)
            assertTrue(client.postMode("127.0.0.1", port, "secret123", "Passive", -500L, 120L).isSuccess)
            assertTrue(lastModeBody.get().contains("-500"))
            val badMode = client.postMode("127.0.0.1", port, "secret123", "BadMode", null, null)
            assertTrue(badMode.isFailure)
            assertEquals(400, (badMode.exceptionOrNull() as BridgeHttpException).code)

            // Real read timeout through BridgeClient.fetchState
            val fastClient = BridgeClient(connectTimeoutMs = 300, readTimeoutMs = 150)
            val timedOut = fastClient.fetchState("127.0.0.1", port, "slow")
            assertTrue(timedOut.isFailure)
            assertTrue(timedOut.exceptionOrNull() is java.net.SocketTimeoutException)
        } finally {
            server.stop(0)
        }
    }

    @Test
    fun normalizeBridgeHostStripsSchemeAndTrailingSlash() {
        assertEquals("192.168.1.2", normalizeBridgeHost("  http://192.168.1.2/ "))
        assertEquals("my-pc.local", normalizeBridgeHost("HTTPS://my-pc.local///"))
        assertEquals("192.168.1.2", normalizeBridgeHost("192.168.1.2"))
    }

    @Test
    fun bridgeFreshnessAndOfflinePcHandling() {
        val now = 1_700_000_000_000L
        val freshOffline = BridgeStateResponse(
            serverTsMillis = now,
            pollIntervalSecs = 60L,
            endpointIp = "192.168.1.100",
            endpointPort = 30000,
            pendingMode = null,
            modeFeedback = null,
            snapshot = Snapshot(tsMillis = now - 30_000L, online = false),
        )
        assertTrue(freshOffline.isFresh())

        val stale = freshOffline.copy(snapshot = Snapshot(tsMillis = now - 140_000L, online = true))
        assertFalse(stale.isFresh())

        val startingPc = freshOffline.copy(snapshot = Snapshot(tsMillis = null, online = false))
        assertTrue(startingPc.isFresh())
    }

    @Test
    fun historyStoreMergeReportsAppendedOnlyVsBackfillAndDeduplicates() {
        val dir = tempDir.newFolder("merge")
        val now = System.currentTimeMillis()
        val store = HistoryStore(dir, persist = true, loadImmediately = true)
        store.push(HistorySample(tsMillis = now - 10_000L, soc = 90.0, bypass = false), nowMillis = now)
        store.push(HistorySample(tsMillis = now - 5_000L, soc = 95.0, bypass = false), nowMillis = now)

        // Strictly newer points -> appendedOnly == true
        val appendRes = store.mergeSamples(
            listOf(
                HistorySample(tsMillis = now - 3_000L, soc = 97.0, bypass = true),
                HistorySample(tsMillis = now - 2_000L, soc = 100.0, bypass = true),
            ),
            nowMillis = now,
        )
        assertEquals(2, appendRes.added.size)
        assertTrue(appendRes.appendedOnly)

        // Backfill / middle insertion -> appendedOnly == false
        val backfillRes = store.mergeSamples(
            listOf(
                HistorySample(tsMillis = now - 10_000L, soc = 90.0), // duplicate
                HistorySample(tsMillis = now - 8_000L, soc = 92.0, bypass = true), // middle
            ),
            nowMillis = now,
        )
        assertEquals(1, backfillRes.added.size)
        assertFalse(backfillRes.appendedOnly)
        assertEquals(5, store.snapshot().size)
        assertEquals(92.0, store.snapshot()[1].soc!!, 0.0)

        // Exact duplicates -> empty added
        val dupRes = store.mergeSamples(
            listOf(HistorySample(tsMillis = now - 8_000L, soc = 92.0)),
            nowMillis = now,
        )
        assertTrue(dupRes.added.isEmpty())

        // Strictly newer point + expiring 1 old sample (>48h) still returns appendedOnly == true
        val expDir = tempDir.newFolder("merge_exp")
        val expStore = HistoryStore(expDir, persist = true, loadImmediately = true)
        expStore.push(HistorySample(tsMillis = now - 47L * 3600L * 1000L, soc = 50.0), nowMillis = now)
        val futureNow = now + 2L * 3600L * 1000L // pushes the 47h sample to 49h old (>48h)
        val expRes = expStore.mergeSamples(
            listOf(HistorySample(tsMillis = futureNow - 1_000L, soc = 99.0, bypass = true)),
            nowMillis = futureNow,
        )
        assertEquals(1, expRes.added.size)
        assertTrue(expRes.appendedOnly)
        assertEquals(1, expStore.snapshot().size)
        assertEquals(99.0, expStore.snapshot().first().soc!!, 0.0)
    }

    @Test
    fun appConfigBridgeFieldsAffectWorkerRestartFlag() {
        val base = AppConfig()
        assertFalse(base.requiresWorkerRestartOrRepoll(base.copy(showUsableSoc = true)))
        assertTrue(base.requiresWorkerRestartOrRepoll(base.copy(bridgeEnabled = true)))
        assertTrue(base.requiresWorkerRestartOrRepoll(base.copy(bridgeHost = "192.168.1.5")))
        assertTrue(base.requiresWorkerRestartOrRepoll(base.copy(bridgePort = 30081)))
        assertTrue(base.requiresWorkerRestartOrRepoll(base.copy(bridgeToken = "tok")))
    }

    @Test
    fun encodeBridgeHistoryFiltersNonFiniteNumbersAndFitsBatchLimit() {
        val now = 1_700_000_000_000L
        val encoded = encodeBridgeHistory(
            listOf(
                HistorySample(
                    tsMillis = now,
                    soc = Double.NaN,
                    capacityWh = Double.POSITIVE_INFINITY,
                    tempC = Double.NEGATIVE_INFINITY,
                    offgridW = 123.5,
                    ongridW = Double.NaN,
                    pvW = Double.POSITIVE_INFINITY,
                    mode = "UPS",
                    soh = Double.NEGATIVE_INFINITY,
                    backupOutputEnergy = 456.7,
                    batTotalOutputEnergy = Double.NaN,
                    bypass = true,
                ),
            ),
        )
        val item = JSONObject(encoded).getJSONArray("samples").getJSONObject(0)
        assertEquals(now, item.getLong("ts_millis"))
        assertFalse(item.has("soc"))
        assertFalse(item.has("capacity_wh"))
        assertFalse(item.has("temp_c"))
        assertEquals(123.5, item.getDouble("offgrid_w"), 0.0)
        assertFalse(item.has("ongrid_w"))
        assertFalse(item.has("pv_w"))
        assertEquals("UPS", item.getString("mode"))
        assertFalse(item.has("soh"))
        assertEquals(456.7, item.getDouble("backup_output_energy"), 0.0)
        assertFalse(item.has("bat_total_output_energy"))
        assertEquals(true, item.getBoolean("bypass"))

        // Verify a full batch of fully populated samples stays comfortably under PC's 2 MB body limit.
        val fullBatch = (0 until BRIDGE_HISTORY_UPLOAD_BATCH).map { i ->
            HistorySample(
                tsMillis = now + i * 15_000L,
                soc = 99.5,
                capacityWh = 5120.25,
                tempC = 24.5,
                offgridW = 350.75,
                ongridW = -1200.5,
                pvW = 450.25,
                mode = "Passive",
                soh = 99.0,
                backupOutputEnergy = 12345.67,
                batTotalOutputEnergy = 9876.54,
                bypass = true,
            )
        }
        val batchBytes = encodeBridgeHistory(fullBatch).toByteArray(Charsets.UTF_8).size
        assertTrue("Expected batch < 1 MB, got $batchBytes bytes", batchBytes < 1024 * 1024)
    }

    @Test
    fun postHistoryHandlesHttpErrorCodesAndMultiBatchUpload() {
        val statusToReturn = AtomicInteger(200)
        val requestCount = AtomicInteger(0)
        val receivedTotal = AtomicInteger(0)
        val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0)
        val port = server.address.port

        server.createContext("/history") { ex ->
            requestCount.incrementAndGet()
            val body = ex.requestBody.readBytes().toString(Charsets.UTF_8)
            val status = statusToReturn.get()
            if (status != 200) {
                val err = """{"error":"code $status"}""".toByteArray(Charsets.UTF_8)
                ex.sendResponseHeaders(status, err.size.toLong())
                ex.responseBody.use { it.write(err) }
                return@createContext
            }
            val count = JSONObject(body).getJSONArray("samples").length()
            receivedTotal.addAndGet(count)
            val resp = """{"ok":true,"added":$count}""".toByteArray(Charsets.UTF_8)
            ex.sendResponseHeaders(200, resp.size.toLong())
            ex.responseBody.use { it.write(resp) }
        }

        server.start()
        try {
            val client = BridgeClient(connectTimeoutMs = 500, readTimeoutMs = 1500)
            val sample = listOf(HistorySample(tsMillis = 1_700_000_000_000L, soc = 90.0))

            for (code in listOf(404, 405, 400, 413)) {
                statusToReturn.set(code)
                val res = client.postHistory("127.0.0.1", port, "", sample)
                assertTrue(res.isFailure)
                assertEquals(code, (res.exceptionOrNull() as BridgeHttpException).code)
            }

            // Multi-batch upload across two chunks when > BRIDGE_HISTORY_UPLOAD_BATCH.
            statusToReturn.set(200)
            requestCount.set(0)
            receivedTotal.set(0)
            val total = BRIDGE_HISTORY_UPLOAD_BATCH + 125
            val samples = (0 until total).map { i ->
                HistorySample(tsMillis = 1_700_000_000_000L + i * 1000L, soc = 80.0 + (i % 20))
            }
            var totalAdded = 0
            for (chunk in samples.chunked(BRIDGE_HISTORY_UPLOAD_BATCH)) {
                totalAdded += client.postHistory("127.0.0.1", port, "", chunk).getOrThrow()
            }
            assertEquals(2, requestCount.get())
            assertEquals(total, receivedTotal.get())
            assertEquals(total, totalAdded)
        } finally {
            server.stop(0)
        }
    }

    @Test
    fun settingsDraftDirtyTracksChangesAndReverts() {
        val base = AppConfig(ip = "192.168.1.100", port = 30000, pollIntervalSecs = 15L, timeoutMs = 5000L)
        val initial = SettingsDraft.fromConfig(base)
        assertFalse(initial.isDirty(base))

        // Changing a value marks the draft dirty; reverting it clears dirty.
        val changed = initial.copy(ip = "192.168.1.25")
        assertTrue(changed.isDirty(base))
        assertFalse(changed.copy(ip = "192.168.1.100").isDirty(base))

        // Leading/trailing whitespace does not trigger dirty.
        assertFalse(initial.copy(ip = " 192.168.1.100 ").isDirty(base))

        // Slider rounding to whole seconds / 100ms steps clears dirty when returned.
        assertFalse(initial.copy(intervalSec = 15.2f).isDirty(base))
        assertTrue(initial.copy(intervalSec = 16f).isDirty(base))
        assertFalse(initial.copy(timeoutMs = 5040f).isDirty(base))
        assertTrue(initial.copy(timeoutMs = 5100f).isDirty(base))

        // Toggling a checkbox and reverting it clears dirty.
        val toggled = initial.copy(bridgeEnabled = true)
        assertTrue(toggled.isDirty(base))
        assertFalse(toggled.copy(bridgeEnabled = false).isDirty(base))
    }

    private fun sampleBridgeState(now: Long, snapTs: Long?): BridgeStateResponse = BridgeStateResponse(
        serverTsMillis = now,
        pollIntervalSecs = 15L,
        endpointIp = "192.168.1.100",
        endpointPort = 30000,
        pendingMode = null,
        modeFeedback = null,
        snapshot = Snapshot(
            tsMillis = snapTs,
            lastOkTsMillis = snapTs,
            online = snapTs != null,
        ),
    )

    @Test
    fun awaitBridgeRefreshSnapshotPollsUntilNewTimestamp() {
        val now = 1_700_000_100_000L
        val baselineTs = now - 10_000L
        val updatedTs = now - 1_000L
        var mono = 0L
        val delays = mutableListOf<Long>()
        var calls = 0

        val result = awaitBridgeRefreshSnapshot(
            baselineTsMillis = baselineTs,
            isStopped = { false },
            monotonicMs = { mono },
            waitForCmd = { ms ->
                delays.add(ms)
                mono += ms
                null
            },
            fetchState = {
                calls += 1
                val ts = if (calls < 3) baselineTs else updatedTs
                Result.success(sampleBridgeState(now = now, snapTs = ts))
            },
        )

        assertTrue(result is BridgeRefreshWaitResult.Fresh)
        assertEquals(updatedTs, (result as BridgeRefreshWaitResult.Fresh).state.snapshot.tsMillis)
        assertEquals(3, calls)
        assertEquals(
            listOf(
                BRIDGE_REFRESH_INITIAL_DELAY_MS,
                BRIDGE_REFRESH_POLL_INTERVAL_MS,
                BRIDGE_REFRESH_POLL_INTERVAL_MS,
            ),
            delays,
        )
    }

    @Test
    fun awaitBridgeRefreshSnapshotTimesOutWithLastFreshState() {
        val now = 1_700_000_100_000L
        val baselineTs = now - 10_000L
        var mono = 0L
        var calls = 0

        val result = awaitBridgeRefreshSnapshot(
            baselineTsMillis = baselineTs,
            isStopped = { false },
            monotonicMs = { mono },
            waitForCmd = { ms ->
                mono += ms
                null
            },
            fetchState = {
                calls += 1
                Result.success(sampleBridgeState(now = now, snapTs = baselineTs))
            },
        )

        assertTrue(result is BridgeRefreshWaitResult.TimedOut)
        assertEquals(baselineTs, (result as BridgeRefreshWaitResult.TimedOut).lastState?.snapshot?.tsMillis)
        assertTrue("Expected timeout >= $BRIDGE_REFRESH_TIMEOUT_MS ms, got $mono ms", mono >= BRIDGE_REFRESH_TIMEOUT_MS)
        assertTrue(calls >= 2)
    }

    @Test
    fun awaitBridgeRefreshSnapshotHandlesBaselineNullUntilFirstSnapshot() {
        val now = 1_700_000_100_000L
        val firstTs = now - 500L
        var mono = 0L
        var calls = 0

        val result = awaitBridgeRefreshSnapshot(
            baselineTsMillis = null,
            isStopped = { false },
            monotonicMs = { mono },
            waitForCmd = { ms ->
                mono += ms
                null
            },
            fetchState = {
                calls += 1
                val ts = if (calls == 1) null else firstTs
                Result.success(sampleBridgeState(now = now, snapTs = ts))
            },
        )

        assertTrue(result is BridgeRefreshWaitResult.Fresh)
        assertEquals(firstTs, (result as BridgeRefreshWaitResult.Fresh).state.snapshot.tsMillis)
        assertEquals(2, calls)
    }

    @Test
    fun awaitBridgeRefreshSnapshotAbortsOnInterruptStopOrFailure() {
        val now = 1_700_000_100_000L
        val baselineTs = now - 10_000L
        var mono = 0L

        // Interrupted by new command during initial delay.
        var fetchCalled = false
        val interrupted = awaitBridgeRefreshSnapshot(
            baselineTsMillis = baselineTs,
            isStopped = { false },
            monotonicMs = { mono },
            waitForCmd = { WorkerCommand.RefreshNow },
            fetchState = {
                fetchCalled = true
                Result.success(sampleBridgeState(now = now, snapTs = baselineTs))
            },
        )
        assertTrue(interrupted is BridgeRefreshWaitResult.Interrupted)
        assertFalse(fetchCalled)

        // Bridge error aborts immediately for UDP fallback.
        mono = 0L
        val failed = awaitBridgeRefreshSnapshot(
            baselineTsMillis = baselineTs,
            isStopped = { false },
            monotonicMs = { mono },
            waitForCmd = { ms ->
                mono += ms
                null
            },
            fetchState = { Result.failure(BridgeHttpException(502, "bad gateway")) },
        )
        assertTrue(failed is BridgeRefreshWaitResult.Failed)
        assertEquals("bad gateway", (failed as BridgeRefreshWaitResult.Failed).reason)

        // Stale snapshot aborts immediately for UDP fallback.
        mono = 0L
        val stale = awaitBridgeRefreshSnapshot(
            baselineTsMillis = baselineTs,
            isStopped = { false },
            monotonicMs = { mono },
            waitForCmd = { ms ->
                mono += ms
                null
            },
            fetchState = { Result.success(sampleBridgeState(now = now, snapTs = now - 120_000L)) },
        )
        assertTrue(stale is BridgeRefreshWaitResult.Failed)

        // Worker stop aborts cleanly.
        val stopped = awaitBridgeRefreshSnapshot(
            baselineTsMillis = baselineTs,
            isStopped = { true },
            monotonicMs = { 0L },
            waitForCmd = { null },
            fetchState = { error("should not be called") },
        )
        assertTrue(stopped is BridgeRefreshWaitResult.Stopped)
    }
}
