package ua.marsua.app.data

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.os.SystemClock
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import org.json.JSONObject
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale
import java.util.TreeMap
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong
import kotlin.math.roundToLong

private const val BRIDGE_HISTORY_PUSH_MAX_RETRIES = 3
private const val BRIDGE_HISTORY_PUSH_BACKOFF_BASE_MS = 30_000L
internal const val BRIDGE_REFRESH_INITIAL_DELAY_MS = 1800L
internal const val BRIDGE_REFRESH_POLL_INTERVAL_MS = 900L
internal const val BRIDGE_REFRESH_TIMEOUT_MS = 6000L

internal sealed class BridgeRefreshWaitResult {
    data class Fresh(val state: BridgeStateResponse) : BridgeRefreshWaitResult()
    data class TimedOut(val lastState: BridgeStateResponse?) : BridgeRefreshWaitResult()
    data class Failed(val reason: String) : BridgeRefreshWaitResult()
    data class Interrupted(val cmd: WorkerCommand) : BridgeRefreshWaitResult()
    data object Stopped : BridgeRefreshWaitResult()
}

internal fun awaitBridgeRefreshSnapshot(
    baselineTsMillis: Long?,
    isStopped: () -> Boolean,
    monotonicMs: () -> Long,
    waitForCmd: (Long) -> WorkerCommand?,
    fetchState: () -> Result<BridgeStateResponse>,
    initialDelayMs: Long = BRIDGE_REFRESH_INITIAL_DELAY_MS,
    pollIntervalMs: Long = BRIDGE_REFRESH_POLL_INTERVAL_MS,
    timeoutMs: Long = BRIDGE_REFRESH_TIMEOUT_MS,
): BridgeRefreshWaitResult {
    val deadlineMono = monotonicMs() + timeoutMs.coerceAtLeast(0L)
    var lastFresh: BridgeStateResponse? = null
    var firstWait = true

    while (true) {
        if (isStopped()) return BridgeRefreshWaitResult.Stopped

        val remainingBeforeWait = deadlineMono - monotonicMs()
        if (remainingBeforeWait <= 0L) {
            return BridgeRefreshWaitResult.TimedOut(lastFresh)
        }

        val delayMs = if (firstWait) {
            firstWait = false
            minOf(initialDelayMs.coerceAtLeast(0L), remainingBeforeWait)
        } else {
            minOf(pollIntervalMs.coerceAtLeast(0L), remainingBeforeWait)
        }

        if (delayMs > 0L) {
            val cmd = waitForCmd(delayMs)
            if (isStopped()) return BridgeRefreshWaitResult.Stopped
            if (cmd != null) return BridgeRefreshWaitResult.Interrupted(cmd)
        }

        val res = fetchState()
        if (isStopped()) return BridgeRefreshWaitResult.Stopped

        val state = res.getOrNull()
        if (state == null || !state.isFresh()) {
            val reason = res.exceptionOrNull()?.message ?: "stale snapshot from PC bridge"
            return BridgeRefreshWaitResult.Failed(reason)
        }

        lastFresh = state
        val snapTs = state.snapshot.tsMillis
        if (snapTs != null && snapTs != baselineTsMillis) {
            return BridgeRefreshWaitResult.Fresh(state)
        }

        if (monotonicMs() >= deadlineMono) {
            return BridgeRefreshWaitResult.TimedOut(lastFresh)
        }
    }
}

data class LogEntry(val seq: Long, val text: String)

enum class DataSource {
    DIRECT_UDP,
    BRIDGE_PC,
}

sealed class WorkerCommand {
    data object RefreshNow : WorkerCommand()
    data object NetworkChanged : WorkerCommand()
    data class UpdateConfig(val config: AppConfig) : WorkerCommand()
    data object ClearHistory : WorkerCommand()
    data class SetMode(
        val mode: String,
        val passivePower: Long? = null,
        val passiveCdTime: Long? = null,
        val endpointGen: Long,
    ) : WorkerCommand()
}

data class MarsuaUiState(
    val config: AppConfig = AppConfig(),
    val snapshot: Snapshot = Snapshot(),
    val history: List<HistorySample> = emptyList(),
    val gridInfo: GridHistoryInfo = GridHistoryInfo(),
    val logs: List<LogEntry> = emptyList(),
    val modeFeedback: ModeFeedback? = null,
    val modeFeedbackSeq: Long = 0L,
    val modeFeedbackAtMonoMs: Long = 0L,
    val pendingMode: String? = null,
    val endpointGen: Long = 0L,
    val isPolling: Boolean = false,
    val isRefreshing: Boolean = false,
    val dataSource: DataSource = DataSource.DIRECT_UDP,
)

private class PollerCache {
    var device: DeviceInfo? = null
    var lastDevicePollMonoMs: Long = 0L
    var lastOkTsMillis: Long? = null
    var mode: ModeStatus? = null
    var modeMisses: Int = 0
    var bat: BatStatus? = null
    var batMisses: Int = 0
    var es: EsStatus? = null
    var esMisses: Int = 0
    val rawMap: TreeMap<String, String> = TreeMap()
    val bypass: BypassTracker = BypassTracker()

    fun clearTelemetry() {
        mode = null; modeMisses = 0
        bat = null; batMisses = 0
        es = null; esMisses = 0
    }

    fun clearAll() {
        device = null
        lastDevicePollMonoMs = 0L
        lastOkTsMillis = null
        clearTelemetry()
        bypass.reset()
        rawMap.clear()
    }
}

private class WorkerSession(val active: AtomicBoolean = AtomicBoolean(true)) {
    val client = MarstekClient(monotonicMs = { SystemClock.elapsedRealtime() })
    val cmdQueue = LinkedBlockingQueue<WorkerCommand>()

    @Volatile
    var thread: Thread? = null

    fun stop() {
        active.set(false)
        client.close() // Immediately unblocks DatagramSocket.receive()
        thread?.interrupt()
    }
}

class MarsuaRepository(context: Context) {
    private val appContext = context.applicationContext
    val filesDir = appContext.filesDir
    private val initialConfig = AppConfig.load(filesDir)
    private val ioExecutor = Executors.newSingleThreadExecutor { r ->
        Thread(r, "marsua-io").apply { isDaemon = true }
    }

    private val historyStore = HistoryStore(
        filesDir = filesDir,
        persist = initialConfig.persistHistory,
        loadImmediately = false,
        diskExecutor = ioExecutor,
    )

    private val _state = MutableStateFlow(MarsuaUiState(config = initialConfig))
    val state: StateFlow<MarsuaUiState> = _state.asStateFlow()

    private val stateLock = Any()
    private val cache = PollerCache()
    private var endpointGen: Long = 0L
    private var pendingMode: String? = null
    private var pendingModeChecks: Int = 0
    private val warmupLatch = CountDownLatch(1)
    private val logSeq = AtomicLong(1L)
    private var latestRefreshSeq: Long = 0L
    private var handledRefreshSeq: Long = 0L
    private var lastNetwork: Network? = null

    private var workerSession: WorkerSession? = null
    private var uiForeground: Boolean = false
    private var serviceRunning: Boolean = false

    private val timeFmt = DateTimeFormatter.ofPattern("HH:mm:ss", Locale.US)

    private val networkCallback = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) {
            val changed: Boolean
            val session: WorkerSession?
            synchronized(stateLock) {
                val prev = lastNetwork
                lastNetwork = network
                changed = prev != null && prev != network
                session = if (changed) workerSession else null
            }
            if (changed) {
                closeActiveSocket()
                session?.cmdQueue?.offer(WorkerCommand.NetworkChanged)
            }
        }

        override fun onLost(network: Network) {
            val lostCurrent = synchronized(stateLock) {
                if (lastNetwork == network) {
                    lastNetwork = null
                    true
                } else {
                    false
                }
            }
            if (lostCurrent) closeActiveSocket()
        }
    }

    init {
        registerNetworkCallback()
        // Warm up history off the main thread; worker awaits warmupLatch before its first poll.
        ioExecutor.execute {
            try {
                historyStore.loadIfNeeded()
                synchronized(stateLock) {
                    val snap = historyStore.snapshot()
                    cache.bypass.reset()
                    snap.forEach { s ->
                        cache.bypass.update(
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
                    val scan = scanGridHistory(snap)
                    _state.update { it.copy(history = snap, gridInfo = scan) }
                }
            } finally {
                warmupLatch.countDown()
            }
        }
    }

    private fun registerNetworkCallback() {
        runCatching {
            val cm = appContext.getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager
            cm.registerDefaultNetworkCallback(networkCallback)
        }
    }

    private fun closeActiveSocket() {
        synchronized(stateLock) {
            workerSession?.client?.close()
        }
    }

    private fun nowTimeStr(): String =
        Instant.now().atZone(ZoneId.systemDefault()).format(timeFmt)

    private fun pushLog(msg: String) {
        val entry = LogEntry(seq = logSeq.getAndIncrement(), text = "[${nowTimeStr()}] $msg")
        _state.update { s ->
            val next = ArrayList<LogEntry>(minOf(s.logs.size + 1, MAX_LOGS))
            next.add(entry)
            val takeCount = minOf(s.logs.size, MAX_LOGS - 1)
            for (i in 0 until takeCount) next.add(s.logs[i])
            s.copy(logs = next)
        }
    }

    private fun persistConfigAsync(cfg: AppConfig) {
        ioExecutor.execute {
            cfg.save(filesDir)
        }
    }

    fun setUiForeground(foreground: Boolean) {
        synchronized(stateLock) {
            uiForeground = foreground
            syncWorkerStateLocked()
        }
    }

    fun setServiceRunning(running: Boolean) {
        synchronized(stateLock) {
            serviceRunning = running
            syncWorkerStateLocked()
        }
    }

    private fun syncWorkerStateLocked() {
        val shouldRun = uiForeground || serviceRunning
        if (shouldRun && workerSession == null) {
            handledRefreshSeq = latestRefreshSeq
            val session = WorkerSession()
            workerSession = session
            _state.update { it.copy(isPolling = true, isRefreshing = false) }
            session.thread = Thread({ runWorkerLoop(session) }, "marsua-poller").apply {
                isDaemon = true
                start()
            }
        } else if (!shouldRun && workerSession != null) {
            workerSession?.stop()
            workerSession = null
            handledRefreshSeq = latestRefreshSeq
            _state.update { it.copy(isPolling = false, isRefreshing = false) }
        }
    }

    fun refreshNow() {
        synchronized(stateLock) {
            val session = workerSession ?: return
            if (session.cmdQueue.offer(WorkerCommand.RefreshNow)) {
                latestRefreshSeq += 1L
                _state.update { it.copy(isRefreshing = true) }
            }
        }
    }

    private fun finishManualRefresh(seq: Long) {
        if (seq <= 0L) return
        synchronized(stateLock) {
            if (seq > handledRefreshSeq) {
                handledRefreshSeq = seq
            }
            if (handledRefreshSeq >= latestRefreshSeq) {
                _state.update { if (it.isRefreshing) it.copy(isRefreshing = false) else it }
            }
        }
    }

    fun clearLogs() {
        _state.update { it.copy(logs = emptyList()) }
    }

    fun clearHistory() {
        val session: WorkerSession?
        synchronized(stateLock) {
            cache.bypass.reset()
            historyStore.clear()
            _state.update {
                it.copy(
                    history = emptyList(),
                    gridInfo = GridHistoryInfo(),
                )
            }
            session = workerSession
        }
        session?.cmdQueue?.offer(WorkerCommand.ClearHistory)
    }

    fun clearModeFeedback(expectedSeq: Long? = null) {
        synchronized(stateLock) {
            _state.update { s ->
                if (s.modeFeedback == null) return@update s
                if (expectedSeq != null && s.modeFeedbackSeq != expectedSeq) return@update s
                s.copy(
                    modeFeedback = null,
                    modeFeedbackSeq = s.modeFeedbackSeq + 1,
                    modeFeedbackAtMonoMs = 0L,
                )
            }
        }
    }

    fun beginModeChange(
        mode: String,
        passivePower: Long? = null,
        passiveCdTime: Long? = null,
    ) {
        synchronized(stateLock) {
            pendingMode = null
            pendingModeChecks = 0
            val gen = endpointGen
            _state.update { s ->
                s.copy(
                    pendingMode = null,
                    modeFeedback = null,
                    modeFeedbackSeq = s.modeFeedbackSeq + 1,
                    modeFeedbackAtMonoMs = 0L,
                )
            }
            workerSession?.cmdQueue?.offer(WorkerCommand.SetMode(mode, passivePower, passiveCdTime, gen))
        }
    }

    fun setLanguage(lang: Language) {
        val updated: AppConfig
        synchronized(stateLock) {
            val cur = _state.value.config
            if (cur.language == lang) return
            updated = cur.copy(language = lang)
            _state.update { it.copy(config = updated) }
        }
        persistConfigAsync(updated)
    }

    fun updateConfig(
        newConfig: AppConfig,
        persistSync: Boolean = false,
        onPersistResult: ((Result<Unit>) -> Unit)? = null,
    ): Result<Unit> {
        val sanitized = newConfig.copy(
            ip = newConfig.ip.trim().ifEmpty { "192.168.1.100" },
            port = newConfig.port.coerceIn(1, 65535),
            pollIntervalSecs = newConfig.pollIntervalSecs.coerceIn(5L, 120L),
            timeoutMs = newConfig.timeoutMs.coerceIn(500L, 10000L),
            dodMinPct = sanitizeDodMin(newConfig.dodMinPct),
            bridgeHost = normalizeBridgeHost(newConfig.bridgeHost),
            bridgePort = newConfig.bridgePort.coerceIn(1024, 65535),
            bridgeToken = newConfig.bridgeToken.trim(),
        )
        val notifyWorker: Boolean
        synchronized(stateLock) {
            val old = _state.value.config
            val endpointChanged = sanitized.ip != old.ip || sanitized.port != old.port
            notifyWorker = sanitized.requiresWorkerRestartOrRepoll(old)
            if (endpointChanged) {
                endpointGen += 1L
                pendingMode = null
                pendingModeChecks = 0
                cache.clearAll()
                workerSession?.client?.close()
                _state.update { s ->
                    s.copy(
                        config = sanitized,
                        endpointGen = endpointGen,
                        snapshot = Snapshot(),
                        pendingMode = null,
                        modeFeedback = null,
                        modeFeedbackSeq = s.modeFeedbackSeq + 1,
                        modeFeedbackAtMonoMs = 0L,
                    )
                }
            } else {
                _state.update { it.copy(config = sanitized) }
            }
            if (sanitized.persistHistory != old.persistHistory) {
                ioExecutor.execute {
                    historyStore.setPersist(sanitized.persistHistory)
                }
            }
            if (notifyWorker) {
                workerSession?.cmdQueue?.offer(WorkerCommand.UpdateConfig(sanitized))
            }
        }
        return if (persistSync) {
            val res = sanitized.save(filesDir)
            onPersistResult?.invoke(res)
            res
        } else {
            ioExecutor.execute {
                val res = sanitized.save(filesDir)
                onPersistResult?.invoke(res)
            }
            Result.success(Unit)
        }
    }

    private fun runWorkerLoop(session: WorkerSession) {
        val isStopped = { !session.active.get() }
        try {
            warmupLatch.await()
        } catch (_: InterruptedException) {
            return
        }
        if (isStopped()) return

        var cfg = _state.value.config
        val client = session.client
        val bridgeClient = BridgeClient()
        val cmdQueue = session.cmdQueue
        var lastPollMonoMs = 0L
        var bridgeBackoffUntilMonoMs = 0L
        var bridgeActive = false
        var bridgeLastSnapTsMillis: Long? = null
        var bridgePollIntervalMs = 10_000L
        var bridgeHistorySynced = false
        var bridgeHistoryPushPending = false
        var bridgeHistoryPushDisabled = false
        var bridgeHistoryPushRetries = 0
        var bridgeHistoryPushNextRetryMonoMs = 0L
        var bridgeLastSyncedTs: Long? = null
        var lastBridgeHistoryError: String? = null
        var lastBridgeFeedback: ModeFeedback? = null
        var activeRefreshSeq = 0L
        val pendingCmds = ArrayDeque<WorkerCommand>()

        pushLog(
            "Polling ${cfg.ip}:${cfg.port} (interval ${cfg.pollIntervalSecs}s, shared UDP socket, ${INTER_CALL_DELAY_MS}ms spacing)",
        )

        fun waitForCmd(delayMs: Long): WorkerCommand? {
            if (isStopped()) return null
            return try {
                cmdQueue.poll(delayMs.coerceAtLeast(0L), TimeUnit.MILLISECONDS)
            } catch (_: InterruptedException) {
                null
            }
        }

        fun paceOrCheckCmd(startedMono: Long, callOk: Boolean): WorkerCommand? {
            if (isStopped()) return null
            if (callOk) return waitForCmd(INTER_CALL_DELAY_MS)
            val elapsed = SystemClock.elapsedRealtime() - startedMono
            val rem = INTER_CALL_DELAY_MS - elapsed
            return if (rem > 0L) waitForCmd(rem) else cmdQueue.poll()
        }

        try {
            while (!isStopped()) {
                var forcePoll = false
                var forceDevice = false
                var prefetchedBridgeState: BridgeStateResponse? = null
                var bridgeFallbackFromRefresh = false
                val intervalMs = cfg.pollIntervalSecs.coerceAtLeast(5L) * 1000L
                val nowMono = SystemClock.elapsedRealtime()
                val waitMs = if (lastPollMonoMs == 0L || activeRefreshSeq > 0L) {
                    0L
                } else {
                    (intervalMs - (nowMono - lastPollMonoMs)).coerceIn(0L, 250L)
                }

                val cmd = if (pendingCmds.isNotEmpty()) {
                    pendingCmds.removeFirst()
                } else if (waitMs > 0L) {
                    waitForCmd(waitMs)
                } else {
                    cmdQueue.poll()
                }

                if (isStopped()) break

                when (cmd) {
                    is WorkerCommand.NetworkChanged -> {
                        bridgeBackoffUntilMonoMs = 0L
                    }

                    is WorkerCommand.RefreshNow -> {
                        val reqSeq = synchronized(stateLock) { latestRefreshSeq }
                        activeRefreshSeq = maxOf(activeRefreshSeq, reqSeq)
                        bridgeBackoffUntilMonoMs = 0L
                        forcePoll = true
                        forceDevice = true
                        if (cfg.bridgeEnabled && cfg.bridgeHost.isNotBlank() && bridgeActive) {
                            val baselineTs = bridgeLastSnapTsMillis ?: _state.value.snapshot.tsMillis
                            val r = bridgeClient.postRefresh(cfg.bridgeHost, cfg.bridgePort, cfg.bridgeToken)
                            if (r.isSuccess) {
                                val waitResult = awaitBridgeRefreshSnapshot(
                                    baselineTsMillis = baselineTs,
                                    isStopped = isStopped,
                                    monotonicMs = { SystemClock.elapsedRealtime() },
                                    waitForCmd = ::waitForCmd,
                                    fetchState = { bridgeClient.fetchState(cfg.bridgeHost, cfg.bridgePort, cfg.bridgeToken) },
                                )
                                when (waitResult) {
                                    is BridgeRefreshWaitResult.Fresh -> {
                                        prefetchedBridgeState = waitResult.state
                                    }
                                    is BridgeRefreshWaitResult.TimedOut -> {
                                        if (waitResult.lastState != null) {
                                            prefetchedBridgeState = waitResult.lastState
                                            pushLog("Bridge /refresh timed out waiting for a new snapshot — keeping latest bridge state")
                                        }
                                    }
                                    is BridgeRefreshWaitResult.Failed -> {
                                        bridgeActive = false
                                        bridgeHistorySynced = false
                                        bridgeHistoryPushPending = false
                                        bridgeHistoryPushDisabled = false
                                        bridgeHistoryPushRetries = 0
                                        bridgeHistoryPushNextRetryMonoMs = 0L
                                        bridgeLastSyncedTs = null
                                        lastBridgeHistoryError = null
                                        lastBridgeFeedback = null
                                        bridgeBackoffUntilMonoMs = SystemClock.elapsedRealtime() + 60_000L
                                        bridgeFallbackFromRefresh = true
                                        pushLog("Bridge unavailable during /refresh wait (${waitResult.reason}) — falling back to direct UDP (retry in 60s)")
                                    }
                                    is BridgeRefreshWaitResult.Interrupted -> {
                                        pendingCmds.addLast(waitResult.cmd)
                                        continue
                                    }
                                    is BridgeRefreshWaitResult.Stopped -> {
                                        break
                                    }
                                }
                            } else {
                                bridgeActive = false
                                bridgeHistorySynced = false
                                bridgeHistoryPushPending = false
                                bridgeHistoryPushDisabled = false
                                bridgeHistoryPushRetries = 0
                                bridgeHistoryPushNextRetryMonoMs = 0L
                                bridgeLastSyncedTs = null
                                lastBridgeHistoryError = null
                                lastBridgeFeedback = null
                                bridgeBackoffUntilMonoMs = SystemClock.elapsedRealtime() + 60_000L
                                bridgeFallbackFromRefresh = true
                                pushLog("Bridge /refresh failed (${r.exceptionOrNull()?.message}) — falling back to UDP")
                            }
                        }
                    }

                    is WorkerCommand.ClearHistory -> {
                        synchronized(stateLock) {
                            cache.bypass.reset()
                        }
                        bridgeHistorySynced = false
                        bridgeHistoryPushPending = false
                        bridgeHistoryPushRetries = 0
                        bridgeHistoryPushNextRetryMonoMs = 0L
                        bridgeLastSyncedTs = null
                        lastBridgeHistoryError = null
                    }

                    is WorkerCommand.UpdateConfig -> {
                        val endpointChanged = cmd.config.ip != cfg.ip || cmd.config.port != cfg.port
                        if (endpointChanged) {
                            client.close()
                        }
                        if (!cmd.config.pollEmMeter) {
                            synchronized(stateLock) {
                                cache.rawMap.remove("EM.GetStatus")
                            }
                        }
                        cfg = cmd.config
                        bridgeBackoffUntilMonoMs = 0L
                        bridgeActive = false
                        bridgeLastSnapTsMillis = null
                        bridgeHistorySynced = false
                        bridgeHistoryPushPending = false
                        bridgeHistoryPushDisabled = false
                        bridgeHistoryPushRetries = 0
                        bridgeHistoryPushNextRetryMonoMs = 0L
                        bridgeLastSyncedTs = null
                        lastBridgeHistoryError = null
                        lastBridgeFeedback = null
                        pushLog(
                            "Settings updated: ${cfg.ip}:${cfg.port} · interval ${cfg.pollIntervalSecs}s · CT=${if (cfg.pollEmMeter) "on" else "off"} · bridge=${if (cfg.bridgeEnabled && cfg.bridgeHost.isNotBlank()) "${cfg.bridgeHost}:${cfg.bridgePort}" else "off"}",
                        )
                        forcePoll = true
                        forceDevice = true
                    }

                    is WorkerCommand.SetMode -> {
                        val setGen = cmd.endpointGen
                        val genValid = synchronized(stateLock) { endpointGen == setGen }
                        if (!genValid) continue

                        var handledByBridge = false
                        if (cfg.bridgeEnabled && cfg.bridgeHost.isNotBlank() && SystemClock.elapsedRealtime() >= bridgeBackoffUntilMonoMs) {
                            pushLog("Sending mode via PC bridge → ${cmd.mode}")
                            val bridgeRes = bridgeClient.postMode(
                                cfg.bridgeHost,
                                cfg.bridgePort,
                                cfg.bridgeToken,
                                cmd.mode,
                                cmd.passivePower,
                                cmd.passiveCdTime,
                            )
                            if (bridgeRes.isSuccess) {
                                handledByBridge = true
                                bridgeActive = true
                                lastBridgeFeedback = null
                                synchronized(stateLock) {
                                    if (endpointGen != setGen) return@synchronized
                                    _state.update { s ->
                                        s.copy(
                                            modeFeedback = ModeFeedback.Accepted(cmd.mode),
                                            modeFeedbackSeq = s.modeFeedbackSeq + 1,
                                            modeFeedbackAtMonoMs = SystemClock.elapsedRealtime(),
                                        )
                                    }
                                }
                                pushLog("Bridge /mode accepted (${cmd.mode})")
                                val interrupted = waitForCmd(1400L)
                                if (interrupted != null) {
                                    pendingCmds.addLast(interrupted)
                                    continue
                                }
                                forcePoll = true
                            } else {
                                bridgeActive = false
                                bridgeHistorySynced = false
                                bridgeHistoryPushPending = false
                                bridgeHistoryPushDisabled = false
                                bridgeHistoryPushRetries = 0
                                bridgeHistoryPushNextRetryMonoMs = 0L
                                bridgeLastSyncedTs = null
                                lastBridgeHistoryError = null
                                lastBridgeFeedback = null
                                bridgeBackoffUntilMonoMs = SystemClock.elapsedRealtime() + 60_000L
                                pushLog("Bridge /mode failed (${bridgeRes.exceptionOrNull()?.message}) — falling back to direct UDP")
                            }
                        }

                        if (!handledByBridge) {
                        val params = buildSetModeParams(cmd.mode, cmd.passivePower, cmd.passiveCdTime)
                        pushLog("Sending ES.SetMode → ${cmd.mode}")
                        val res = client.call(cfg.ip, cfg.port, cfg.timeoutMs, "ES.SetMode", params, isStopped)
                        if (isStopped()) break

                        res.fold(
                            onSuccess = { resp ->
                                val valObj = resp.json
                                val accepted = isSetModeAccepted(valObj)
                                val applied = synchronized(stateLock) {
                                    if (endpointGen != setGen) return@synchronized false
                                    if (accepted) {
                                        pendingMode = cmd.mode
                                        pendingModeChecks = MODE_CONFIRM_CHECKS
                                        _state.update { s ->
                                            s.copy(
                                                pendingMode = cmd.mode,
                                                modeFeedback = ModeFeedback.Accepted(cmd.mode),
                                                modeFeedbackSeq = s.modeFeedbackSeq + 1,
                                                modeFeedbackAtMonoMs = SystemClock.elapsedRealtime(),
                                            )
                                        }
                                    } else {
                                        val hasError = valObj.has("error") && !valObj.isNull("error")
                                        val errText = if (hasError) valObj.opt("error")?.toString() ?: "null" else valObj.toString()
                                        pendingMode = null
                                        pendingModeChecks = 0
                                        _state.update { s ->
                                            s.copy(
                                                pendingMode = null,
                                                modeFeedback = ModeFeedback.Rejected(cmd.mode, errText),
                                                modeFeedbackSeq = s.modeFeedbackSeq + 1,
                                                modeFeedbackAtMonoMs = SystemClock.elapsedRealtime(),
                                            )
                                        }
                                    }
                                    true
                                }
                                if (!applied) continue

                                if (accepted) {
                                    pushLog("ES.SetMode accepted (${cmd.mode})")
                                    val interrupted = waitForCmd(1400L)
                                    if (interrupted != null) {
                                        pendingCmds.addLast(interrupted)
                                        continue
                                    }
                                    forcePoll = true
                                } else {
                                    val hasError = valObj.has("error") && !valObj.isNull("error")
                                    val errText = if (hasError) valObj.opt("error")?.toString() ?: "null" else valObj.toString()
                                    pushLog("ES.SetMode rejected: $errText")
                                    val interrupted = waitForCmd(INTER_CALL_DELAY_MS)
                                    if (interrupted != null) {
                                        pendingCmds.addLast(interrupted)
                                        continue
                                    }
                                }
                            },
                            onFailure = { err ->
                                if (isStopped() || err is InterruptedException) continue
                                val msg = err.message ?: err.javaClass.simpleName
                                synchronized(stateLock) {
                                    if (endpointGen != setGen) return@synchronized
                                    pendingMode = null
                                    pendingModeChecks = 0
                                    _state.update { s ->
                                        s.copy(
                                            pendingMode = null,
                                            modeFeedback = ModeFeedback.SendFailed(msg),
                                            modeFeedbackSeq = s.modeFeedbackSeq + 1,
                                            modeFeedbackAtMonoMs = SystemClock.elapsedRealtime(),
                                        )
                                    }
                                }
                                pushLog("ES.SetMode error: $msg")
                            },
                        )
                        }
                    }

                    null -> Unit
                }

                if (isStopped()) break

                val effectiveIntervalMs = if (bridgeActive) {
                    minOf(bridgePollIntervalMs.coerceAtLeast(5_000L), 10_000L)
                } else {
                    intervalMs
                }
                val due = lastPollMonoMs == 0L || (SystemClock.elapsedRealtime() - lastPollMonoMs) >= effectiveIntervalMs
                if (!forcePoll && activeRefreshSeq == 0L && !due) continue

                val pollGen: Long = synchronized(stateLock) { endpointGen }

                // 0. Try PC HTTP bridge first when enabled & not in backoff.
                val tryBridge = !bridgeFallbackFromRefresh &&
                    cfg.bridgeEnabled &&
                    cfg.bridgeHost.isNotBlank() &&
                    SystemClock.elapsedRealtime() >= bridgeBackoffUntilMonoMs
                if (tryBridge) {
                    val stateRes = prefetchedBridgeState?.let { Result.success(it) }
                        ?: bridgeClient.fetchState(cfg.bridgeHost, cfg.bridgePort, cfg.bridgeToken)
                    if (isStopped()) break
                    val bridgeState = stateRes.getOrNull()
                    if (bridgeState != null && bridgeState.isFresh()) {
                        val wasActive = bridgeActive
                        bridgeActive = true
                        bridgePollIntervalMs = (bridgeState.pollIntervalSecs * 1000L).coerceAtLeast(5_000L)
                        val snapTsChanged = bridgeState.snapshot.tsMillis != bridgeLastSnapTsMillis
                        bridgeLastSnapTsMillis = bridgeState.snapshot.tsMillis

                        // Pull full 48h history on first bridge connect (or backed-off push retry), then incremental deltas.
                        val nowMonoForSync = SystemClock.elapsedRealtime()
                        val retryPushDue = bridgeHistoryPushPending &&
                            !bridgeHistoryPushDisabled &&
                            nowMonoForSync >= bridgeHistoryPushNextRetryMonoMs
                        val needFullSync = !bridgeHistorySynced || retryPushDue
                        val sinceArg = if (needFullSync) null else bridgeLastSyncedTs
                        val deltaRes = if (needFullSync || snapTsChanged) {
                            bridgeClient.fetchHistory(cfg.bridgeHost, cfg.bridgePort, cfg.bridgeToken, sinceArg)
                        } else {
                            null
                        }
                        if (deltaRes != null && deltaRes.isFailure) {
                            val errMsg = deltaRes.exceptionOrNull()?.message ?: "unknown error"
                            val scope = if (sinceArg != null) "?since=$sinceArg" else "(full)"
                            if (errMsg != lastBridgeHistoryError) {
                                lastBridgeHistoryError = errMsg
                                pushLog("Bridge /history $scope failed: $errMsg")
                            }
                        } else if (deltaRes != null && deltaRes.isSuccess) {
                            lastBridgeHistoryError = null
                        }
                        val delta = deltaRes?.getOrNull()
                        var pushedAdded = 0
                        if (delta != null) {
                            if (needFullSync && !bridgeHistoryPushDisabled) {
                                val pcTsSet = HashSet<Long>(delta.size)
                                for (s in delta) pcTsSet.add(s.tsMillis)
                                val serverNow = bridgeState.serverTsMillis
                                val cutoffMs = serverNow - 48L * 3600L * 1000L
                                val maxTsMs = serverNow + 5L * 60L * 1000L
                                val missingOnPc = historyStore.snapshot().filter {
                                    it.tsMillis >= cutoffMs && it.tsMillis <= maxTsMs && !pcTsSet.contains(it.tsMillis)
                                }
                                if (missingOnPc.isNotEmpty()) {
                                    var pushError: Throwable? = null
                                    for (chunk in missingOnPc.chunked(BRIDGE_HISTORY_UPLOAD_BATCH)) {
                                        val pushRes = bridgeClient.postHistory(
                                            cfg.bridgeHost,
                                            cfg.bridgePort,
                                            cfg.bridgeToken,
                                            chunk,
                                        )
                                        if (pushRes.isSuccess) {
                                            pushedAdded += pushRes.getOrDefault(0)
                                        } else {
                                            pushError = pushRes.exceptionOrNull()
                                            break
                                        }
                                    }
                                    if (pushError == null) {
                                        bridgeHistoryPushPending = false
                                        bridgeHistoryPushRetries = 0
                                        bridgeHistoryPushNextRetryMonoMs = 0L
                                    } else if (pushError is BridgeHttpException && pushError.code in setOf(404, 405)) {
                                        bridgeHistoryPushDisabled = true
                                        bridgeHistoryPushPending = false
                                        pushLog("PC bridge does not support POST /history (HTTP ${pushError.code}) — one-way sync only")
                                    } else if (pushError is BridgeHttpException && pushError.code in setOf(400, 413)) {
                                        bridgeHistoryPushDisabled = true
                                        bridgeHistoryPushPending = false
                                        pushLog("Bridge /history upload rejected (HTTP ${pushError.code}) — disabling push for this session")
                                    } else {
                                        bridgeHistoryPushRetries += 1
                                        if (bridgeHistoryPushRetries >= BRIDGE_HISTORY_PUSH_MAX_RETRIES) {
                                            bridgeHistoryPushPending = false
                                            bridgeHistoryPushDisabled = true
                                            pushLog("Bridge /history upload failed $bridgeHistoryPushRetries times (${pushError.message}) — disabling push for this session")
                                        } else {
                                            val delayMs = BRIDGE_HISTORY_PUSH_BACKOFF_BASE_MS * (1L shl (bridgeHistoryPushRetries - 1))
                                            bridgeHistoryPushPending = true
                                            bridgeHistoryPushNextRetryMonoMs = SystemClock.elapsedRealtime() + delayMs
                                            pushLog("Bridge /history upload failed (${pushError.message}) — retry $bridgeHistoryPushRetries/$BRIDGE_HISTORY_PUSH_MAX_RETRIES in ${delayMs / 1000L}s")
                                        }
                                    }
                                } else {
                                    bridgeHistoryPushPending = false
                                    bridgeHistoryPushRetries = 0
                                    bridgeHistoryPushNextRetryMonoMs = 0L
                                }
                            }
                            if (needFullSync) {
                                bridgeHistorySynced = true
                            }
                            val maxTs = delta.maxOfOrNull { it.tsMillis }
                            if (maxTs != null && (bridgeLastSyncedTs == null || maxTs > bridgeLastSyncedTs!!)) {
                                bridgeLastSyncedTs = maxTs
                            } else if (bridgeLastSyncedTs == null) {
                                bridgeLastSyncedTs = bridgeState.snapshot.tsMillis
                            }
                        }

                        val snapMono = SystemClock.elapsedRealtime()
                        lastPollMonoMs = snapMono
                        val bSnap = bridgeState.snapshot
                        val fbChangedFromBridge = bridgeState.modeFeedback != lastBridgeFeedback
                        if (!wasActive) {
                            lastBridgeFeedback = null
                        }
                        var pulledAdded = 0
                        var endpointChangedDuringPoll = false
                        synchronized(stateLock) {
                            if (endpointGen != pollGen) {
                                endpointChangedDuringPoll = true
                                return@synchronized
                            }
                            if (delta != null && delta.isNotEmpty()) {
                                val merge = historyStore.mergeSamples(delta)
                                pulledAdded = merge.added.size
                                if (merge.added.isNotEmpty()) {
                                    if (merge.appendedOnly) {
                                        merge.added.forEach { hs ->
                                            cache.bypass.update(
                                                BypassInput(
                                                    tsMillis = hs.tsMillis,
                                                    online = true,
                                                    ongridW = hs.ongridW,
                                                    soc = hs.soc,
                                                    batCapacity = hs.capacityWh,
                                                    batTotalOutputEnergy = hs.batTotalOutputEnergy,
                                                    backupOutputEnergy = hs.backupOutputEnergy,
                                                    recordedBypass = hs.bypass,
                                                ),
                                            )
                                        }
                                    } else {
                                        val fullHist = historyStore.snapshot()
                                        cache.bypass.reset()
                                        fullHist.forEach { hs ->
                                            cache.bypass.update(
                                                BypassInput(
                                                    tsMillis = hs.tsMillis,
                                                    online = true,
                                                    ongridW = hs.ongridW,
                                                    soc = hs.soc,
                                                    batCapacity = hs.capacityWh,
                                                    batTotalOutputEnergy = hs.batTotalOutputEnergy,
                                                    backupOutputEnergy = hs.backupOutputEnergy,
                                                    recordedBypass = hs.bypass,
                                                ),
                                            )
                                        }
                                    }
                                }
                            }
                            if (bSnap.device != null) cache.device = bSnap.device
                            if (bSnap.lastOkTsMillis != null) cache.lastOkTsMillis = bSnap.lastOkTsMillis
                            if (bSnap.rawJson.isNotEmpty()) cache.rawMap.putAll(bSnap.rawJson)
                            if (bSnap.online) {
                                cache.mode = bSnap.mode
                                cache.bat = bSnap.bat
                                cache.es = bSnap.es
                                cache.modeMisses = 0
                                cache.batMisses = 0
                                cache.esMisses = 0
                            }
                            val histSnap = historyStore.snapshot()
                            val gScan = scanGridHistory(histSnap)
                            val updateFb = !wasActive || fbChangedFromBridge
                            _state.update { s ->
                                if (s.endpointGen != pollGen) return@update s
                                val nextFb = if (updateFb) bridgeState.modeFeedback else s.modeFeedback
                                val fbSeqInc = updateFb && nextFb != s.modeFeedback
                                s.copy(
                                    snapshot = bSnap,
                                    history = histSnap,
                                    gridInfo = gScan,
                                    pendingMode = bridgeState.pendingMode,
                                    modeFeedback = nextFb,
                                    modeFeedbackSeq = if (fbSeqInc) s.modeFeedbackSeq + 1 else s.modeFeedbackSeq,
                                    modeFeedbackAtMonoMs = if (fbSeqInc && nextFb != null) snapMono else s.modeFeedbackAtMonoMs,
                                    dataSource = DataSource.BRIDGE_PC,
                                )
                            }
                            if (updateFb) {
                                lastBridgeFeedback = bridgeState.modeFeedback
                            }
                        }
                        if (endpointChangedDuringPoll) {
                            if (activeRefreshSeq > 0L) {
                                finishManualRefresh(activeRefreshSeq)
                                activeRefreshSeq = 0L
                            }
                            continue
                        }
                        if (!wasActive) {
                            pushLog("Connected to PC bridge ${cfg.bridgeHost}:${cfg.bridgePort} (zero UDP load)")
                        }
                        if (needFullSync && (pulledAdded > 0 || pushedAdded > 0)) {
                            pushLog("Synced history with PC bridge: pulled +$pulledAdded, pushed +$pushedAdded sample(s)")
                        }
                        if (activeRefreshSeq > 0L) {
                            finishManualRefresh(activeRefreshSeq)
                            activeRefreshSeq = 0L
                        }
                        // Stay on bridge even if bSnap.online == false (PC is alive and polling the station).
                        continue
                    } else {
                        val reason = stateRes.exceptionOrNull()?.message ?: "stale snapshot from PC bridge"
                        bridgeActive = false
                        bridgeHistorySynced = false
                        bridgeHistoryPushPending = false
                        bridgeHistoryPushDisabled = false
                        bridgeHistoryPushRetries = 0
                        bridgeHistoryPushNextRetryMonoMs = 0L
                        bridgeLastSyncedTs = null
                        lastBridgeHistoryError = null
                        lastBridgeFeedback = null
                        bridgeBackoffUntilMonoMs = SystemClock.elapsedRealtime() + 60_000L
                        pushLog("PC bridge unavailable ($reason) — falling back to direct UDP (retry in 60s)")
                    }
                }

                val needDevice: Boolean
                synchronized(stateLock) {
                    val elapsedSinceDev = SystemClock.elapsedRealtime() - cache.lastDevicePollMonoMs
                    needDevice = forceDevice || cache.device == null || cache.lastDevicePollMonoMs == 0L || elapsedSinceDev >= 300_000L
                }

                var freshDevice: DeviceInfo? = null
                var freshMode: ModeStatus? = null
                var freshBat: BatStatus? = null
                var freshEs: EsStatus? = null
                val freshRaw = TreeMap<String, String>()
                var anyOk = false
                var consecutiveFails = 0
                var totalMs = 0L
                var okCalls = 0L
                val errors = ArrayList<String>()
                var interruptedCmd: WorkerCommand? = null

                // 1. Marstek.GetDevice
                if (needDevice) {
                    val callStart = SystemClock.elapsedRealtime()
                    var callOk = false
                    client.call(cfg.ip, cfg.port, cfg.timeoutMs, "Marstek.GetDevice", JSONObject().put("ble_mac", "0"), isStopped)
                        .fold(
                            onSuccess = { resp ->
                                callOk = true
                                freshRaw["Marstek.GetDevice"] = resp.json.toString(2)
                                if (resp.json.has("error") && !resp.json.isNull("error")) {
                                    consecutiveFails++
                                    errors.add("GetDevice RPC error: ${resp.json.opt("error")}")
                                } else {
                                    val r = resp.json.optJSONObject("result")
                                    if (r != null) {
                                        totalMs += resp.latencyMs
                                        okCalls++
                                        anyOk = true
                                        consecutiveFails = 0
                                        freshDevice = parseDevice(r)
                                    } else {
                                        consecutiveFails++
                                        errors.add("GetDevice: missing result")
                                    }
                                }
                            },
                            onFailure = { e ->
                                if (!isStopped() && e !is InterruptedException) {
                                    consecutiveFails++
                                    errors.add("GetDevice: ${e.message}")
                                }
                            },
                        )
                    if (!isStopped()) {
                        val ic = paceOrCheckCmd(callStart, callOk)
                        if (ic != null) interruptedCmd = ic
                    }
                }

                // 2. ES.GetMode
                if (interruptedCmd == null && !isStopped()) {
                    val callStart = SystemClock.elapsedRealtime()
                    var callOk = false
                    client.call(cfg.ip, cfg.port, cfg.timeoutMs, "ES.GetMode", JSONObject().put("id", 0), isStopped)
                        .fold(
                            onSuccess = { resp ->
                                callOk = true
                                freshRaw["ES.GetMode"] = resp.json.toString(2)
                                if (resp.json.has("error") && !resp.json.isNull("error")) {
                                    consecutiveFails++
                                    errors.add("ES.GetMode RPC error: ${resp.json.opt("error")}")
                                } else {
                                    val r = resp.json.optJSONObject("result")
                                    if (r != null) {
                                        totalMs += resp.latencyMs
                                        okCalls++
                                        anyOk = true
                                        consecutiveFails = 0
                                        freshMode = parseMode(r)
                                    } else {
                                        consecutiveFails++
                                        errors.add("ES.GetMode: missing result")
                                    }
                                }
                            },
                            onFailure = { e ->
                                if (!isStopped() && e !is InterruptedException) {
                                    consecutiveFails++
                                    errors.add("ES.GetMode: ${e.message}")
                                }
                            },
                        )
                    if (!isStopped() && (anyOk || consecutiveFails < 2)) {
                        val ic = paceOrCheckCmd(callStart, callOk)
                        if (ic != null) interruptedCmd = ic
                    }
                }

                // 3. Bat.GetStatus
                if (interruptedCmd == null && !isStopped() && (anyOk || consecutiveFails < 2)) {
                    val callStart = SystemClock.elapsedRealtime()
                    var callOk = false
                    client.call(cfg.ip, cfg.port, cfg.timeoutMs, "Bat.GetStatus", JSONObject().put("id", 0), isStopped)
                        .fold(
                            onSuccess = { resp ->
                                callOk = true
                                freshRaw["Bat.GetStatus"] = resp.json.toString(2)
                                if (resp.json.has("error") && !resp.json.isNull("error")) {
                                    consecutiveFails++
                                    errors.add("Bat.GetStatus RPC error: ${resp.json.opt("error")}")
                                } else {
                                    val r = resp.json.optJSONObject("result")
                                    if (r != null) {
                                        totalMs += resp.latencyMs
                                        okCalls++
                                        anyOk = true
                                        consecutiveFails = 0
                                        freshBat = parseBat(r)
                                    } else {
                                        consecutiveFails++
                                        errors.add("Bat.GetStatus: missing result")
                                    }
                                }
                            },
                            onFailure = { e ->
                                if (!isStopped() && e !is InterruptedException) {
                                    consecutiveFails++
                                    errors.add("Bat.GetStatus: ${e.message}")
                                }
                            },
                        )
                    if (!isStopped() && (anyOk || consecutiveFails < 2)) {
                        val ic = paceOrCheckCmd(callStart, callOk)
                        if (ic != null) interruptedCmd = ic
                    }
                }

                // 4. ES.GetStatus
                if (interruptedCmd == null && !isStopped() && (anyOk || consecutiveFails < 2)) {
                    val callStart = SystemClock.elapsedRealtime()
                    var callOk = false
                    client.call(cfg.ip, cfg.port, cfg.timeoutMs, "ES.GetStatus", JSONObject().put("id", 0), isStopped)
                        .fold(
                            onSuccess = { resp ->
                                callOk = true
                                freshRaw["ES.GetStatus"] = resp.json.toString(2)
                                if (resp.json.has("error") && !resp.json.isNull("error")) {
                                    errors.add("ES.GetStatus RPC error: ${resp.json.opt("error")}")
                                } else {
                                    val r = resp.json.optJSONObject("result")
                                    if (r != null) {
                                        totalMs += resp.latencyMs
                                        okCalls++
                                        anyOk = true
                                        freshEs = parseEs(r)
                                    } else {
                                        errors.add("ES.GetStatus: missing result")
                                    }
                                }
                            },
                            onFailure = { e ->
                                if (!isStopped() && e !is InterruptedException) {
                                    errors.add("ES.GetStatus: ${e.message}")
                                }
                            },
                        )

                    // 5. Optional EM.GetStatus
                    if (cfg.pollEmMeter && !isStopped()) {
                        val ic = paceOrCheckCmd(callStart, callOk)
                        if (ic != null) {
                            interruptedCmd = ic
                        } else if (!isStopped()) {
                            client.call(cfg.ip, cfg.port, cfg.timeoutMs, "EM.GetStatus", JSONObject().put("id", 0), isStopped)
                                .fold(
                                    onSuccess = { resp ->
                                        freshRaw["EM.GetStatus"] = resp.json.toString(2)
                                        if (resp.json.has("error") && !resp.json.isNull("error")) {
                                            errors.add("EM.GetStatus RPC error: ${resp.json.opt("error")}")
                                        }
                                    },
                                    onFailure = { e ->
                                        if (!isStopped() && e !is InterruptedException) {
                                            errors.add("EM.GetStatus: ${e.message}")
                                            freshRaw["EM.GetStatus"] = "No response: ${e.message}"
                                        }
                                    },
                                )
                        }
                    }
                }

                if (interruptedCmd != null) {
                    pendingCmds.addLast(interruptedCmd)
                    continue
                }
                if (isStopped()) break

                while (true) {
                    val extra = cmdQueue.poll() ?: break
                    pendingCmds.addLast(extra)
                }
                val staleByCmd = pendingCmds.any {
                    it is WorkerCommand.UpdateConfig && (it.config.ip != cfg.ip || it.config.port != cfg.port)
                }
                if (staleByCmd) continue

                val snapTs = System.currentTimeMillis()
                val snapMono = SystemClock.elapsedRealtime()
                lastPollMonoMs = snapMono

                val freshSnap = Snapshot(
                    tsMillis = snapTs,
                    online = anyOk,
                    mode = freshMode,
                    bat = freshBat,
                    es = freshEs,
                )

                var committedSnap: Snapshot? = null
                synchronized(stateLock) {
                    if (endpointGen != pollGen) return@synchronized

                    val bypassOpt = cache.bypass.update(
                        BypassInput(
                            tsMillis = snapTs,
                            online = anyOk,
                            ongridW = freshSnap.ongridW(),
                            soc = freshSnap.soc(),
                            batCapacity = freshSnap.bat?.batCapacity,
                            batTotalOutputEnergy = freshSnap.bat?.batTotalOutputEnergy,
                            backupOutputEnergy = freshSnap.bat?.backupOutputEnergy,
                        ),
                    )
                    val isBypass = bypassOpt ?: cache.bypass.isActive()
                    val finalFresh = freshSnap.copy(isLikelyBypass = isBypass)

                    if (freshDevice != null) {
                        cache.device = freshDevice
                        cache.lastDevicePollMonoMs = snapMono
                    }
                    cache.rawMap.putAll(freshRaw)

                    if (anyOk) {
                        cache.lastOkTsMillis = snapTs
                        if (freshMode != null) { cache.mode = freshMode; cache.modeMisses = 0 }
                        else { cache.modeMisses++; if (cache.modeMisses >= MAX_ENDPOINT_MISSES) cache.mode = null }
                        if (freshBat != null) { cache.bat = freshBat; cache.batMisses = 0 }
                        else { cache.batMisses++; if (cache.batMisses >= MAX_ENDPOINT_MISSES) cache.bat = null }
                        if (freshEs != null) { cache.es = freshEs; cache.esMisses = 0 }
                        else { cache.esMisses++; if (cache.esMisses >= MAX_ENDPOINT_MISSES) cache.es = null }
                    } else {
                        cache.clearTelemetry()
                    }

                    val snap = Snapshot(
                        tsMillis = snapTs,
                        lastOkTsMillis = cache.lastOkTsMillis,
                        latencyMs = if (okCalls > 0) totalMs / okCalls else null,
                        online = anyOk,
                        isLikelyBypass = isBypass,
                        lastError = errors.takeIf { it.isNotEmpty() }?.joinToString("; "),
                        device = cache.device,
                        mode = if (anyOk) cache.mode else null,
                        bat = if (anyOk) cache.bat else null,
                        es = if (anyOk) cache.es else null,
                        rawJson = TreeMap(cache.rawMap),
                    )

                    if (finalFresh.online && finalFresh.hasTelemetry()) {
                        historyStore.push(
                            HistorySample(
                                tsMillis = snapTs,
                                soc = finalFresh.soc(),
                                capacityWh = finalFresh.bat?.batCapacity,
                                tempC = finalFresh.bat?.batTemp,
                                offgridW = finalFresh.offgridW(),
                                ongridW = finalFresh.ongridW(),
                                pvW = finalFresh.pvW(),
                                mode = finalFresh.modeName(),
                                soh = finalFresh.bat?.batSoh,
                                backupOutputEnergy = finalFresh.bat?.backupOutputEnergy,
                                batTotalOutputEnergy = finalFresh.bat?.batTotalOutputEnergy,
                                bypass = bypassOpt,
                            ),
                            nowMillis = snapTs,
                        )
                    }

                    val histSnap = historyStore.snapshot()
                    val gScan = scanGridHistory(histSnap)

                    val pMode = pendingMode
                    var resolvedFb: ModeFeedback? = null
                    if (pMode != null) {
                        val confirmed = confirmPendingMode(pMode, finalFresh)
                        if (confirmed != null) {
                            resolvedFb = ModeFeedback.Confirmed(confirmed)
                            pendingMode = null
                            pendingModeChecks = 0
                        } else if (pendingModeChecks > 0) {
                            pendingModeChecks--
                            if (pendingModeChecks == 0) {
                                // Use only fresh telemetry (not stale cachedMode) for Unconfirmed.
                                val got = if (snap.online) finalFresh.modeDisplayLabel(Language.EN) else null
                                resolvedFb = ModeFeedback.Unconfirmed(got, snap.online)
                                pendingMode = null
                            }
                        }
                    }

                    _state.update { s ->
                        if (s.endpointGen != pollGen) return@update s
                        val stale = pMode == null && isConfirmedFeedbackStale(s.modeFeedback, finalFresh)
                        val nextFb = when {
                            resolvedFb != null -> resolvedFb
                            stale -> null
                            else -> s.modeFeedback
                        }
                        val fbChanged = nextFb !== s.modeFeedback
                        s.copy(
                            snapshot = snap,
                            history = histSnap,
                            gridInfo = gScan,
                            pendingMode = pendingMode,
                            modeFeedback = nextFb,
                            modeFeedbackSeq = if (fbChanged) s.modeFeedbackSeq + 1 else s.modeFeedbackSeq,
                            modeFeedbackAtMonoMs = when {
                                resolvedFb != null -> snapMono
                                stale -> 0L
                                else -> s.modeFeedbackAtMonoMs
                            },
                            dataSource = DataSource.DIRECT_UDP,
                        )
                    }
                    committedSnap = snap
                }

                if (activeRefreshSeq > 0L) {
                    finishManualRefresh(activeRefreshSeq)
                    activeRefreshSeq = 0L
                }

                val snap = committedSnap ?: continue
                if (snap.online) {
                    val bypassTag = if (snap.isLikelyBypass) " [bypass]" else ""
                    val modeStr = snap.modeName() ?: "—"
                    val socStr = snap.soc()?.let { "${it.roundToLong()}" } ?: "—"
                    val offStr = snap.offgridW()?.let { "${normalizeZero(it).roundToLong()}" } ?: "—"
                    val onStr = snap.ongridW()?.let { "${normalizeZero(it).roundToLong()}" } ?: "—"
                    val tempStr = snap.bat?.batTemp?.let { "%.1f".format(Locale.US, normalizeZeroTenths(it)) } ?: "—"
                    pushLog("OK (${snap.latencyMs ?: 0} ms): mode=$modeStr, SoC=$socStr%, offgrid=$offStr W, ongrid=$onStr W, T=$tempStr°C$bypassTag")
                    if (errors.isNotEmpty()) {
                        pushLog("Partial poll errors: ${errors.joinToString("; ")}")
                    }
                } else if (!snap.lastError.isNullOrEmpty()) {
                    pushLog("Offline: ${snap.lastError}")
                }
            }
        } finally {
            if (activeRefreshSeq > 0L) {
                finishManualRefresh(activeRefreshSeq)
            }
            client.close()
        }
    }
}
