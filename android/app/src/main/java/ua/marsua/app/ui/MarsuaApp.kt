package ua.marsua.app.ui

import android.Manifest
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Dashboard
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material.icons.outlined.Settings
import androidx.compose.material.icons.outlined.Terminal
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.material3.NavigationRail
import androidx.compose.material3.NavigationRailItem
import androidx.compose.material3.NavigationRailItemDefaults
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.VerticalDivider
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.material3.pulltorefresh.PullToRefreshDefaults
import androidx.compose.material3.pulltorefresh.rememberPullToRefreshState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.movableContentOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.Saver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import kotlinx.coroutines.delay
import ua.marsua.app.R
import ua.marsua.app.data.AppConfig
import ua.marsua.app.data.DataSource
import ua.marsua.app.data.MarsuaRepository
import ua.marsua.app.data.MarsuaUiState
import ua.marsua.app.data.ModeFeedback
import ua.marsua.app.i18n.Strings
import ua.marsua.app.service.MonitorService

private const val MODE_CONFIRMED_TTL_MS = 15_000L

private val SettingsDraftSaver = Saver<SettingsDraft, List<Any>>(
    save = {
        listOf(
            it.ip,
            it.portText,
            it.intervalSec,
            it.timeoutMs,
            it.dodMinText,
            it.showUsableSoc,
            it.pollEmMeter,
            it.backgroundMonitor,
            it.persistHistory,
            it.bridgeEnabled,
            it.bridgeHost,
            it.bridgePortText,
            it.bridgeToken,
        )
    },
    restore = { list ->
        SettingsDraft(
            ip = list[0] as String,
            portText = list[1] as String,
            intervalSec = list[2] as Float,
            timeoutMs = list[3] as Float,
            dodMinText = list[4] as String,
            showUsableSoc = list[5] as Boolean,
            pollEmMeter = list[6] as Boolean,
            backgroundMonitor = list[7] as Boolean,
            persistHistory = list[8] as Boolean,
            bridgeEnabled = list.getOrNull(9) as? Boolean ?: false,
            bridgeHost = list.getOrNull(10) as? String ?: "",
            bridgePortText = list.getOrNull(11) as? String ?: "30080",
            bridgeToken = list.getOrNull(12) as? String ?: "",
        )
    },
)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun MarsuaApp(repository: MarsuaRepository) {
    val context = LocalContext.current
    val configuration = LocalConfiguration.current
    val isLandscape = configuration.orientation == Configuration.ORIENTATION_LANDSCAPE
    val state by repository.state.collectAsState()
    val cfg = state.config
    val lang = cfg.language
    val s = Strings.tr(lang)

    var tab by rememberSaveable { mutableIntStateOf(0) } // 0 = overview, 1 = logs, 2 = settings
    var settingsDraft by rememberSaveable(stateSaver = SettingsDraftSaver) {
        mutableStateOf(SettingsDraft.fromConfig(cfg))
    }
    var toast by remember { mutableStateOf<Pair<Boolean, String>?>(null) }
    var dialogInfo by remember { mutableStateOf<Pair<String, String>?>(null) }

    val notifPermLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission(),
    ) { granted ->
        if (granted) {
            MonitorService.start(context)
        } else {
            val disabled = repository.state.value.config.copy(backgroundMonitor = false)
            repository.updateConfig(disabled)
            settingsDraft = settingsDraft.copy(backgroundMonitor = false)
            toast = false to Strings.tr(disabled.language).notifPermissionDenied
        }
    }

    LaunchedEffect(toast) {
        if (toast != null) {
            delay(4500L)
            toast = null
        }
    }

    LaunchedEffect(state.modeFeedbackSeq) {
        val fb = state.modeFeedback
        val expectedSeq = state.modeFeedbackSeq
        if (fb is ModeFeedback.Confirmed && state.modeFeedbackAtMonoMs > 0L) {
            val rem = MODE_CONFIRMED_TTL_MS - (SystemClock.elapsedRealtime() - state.modeFeedbackAtMonoMs)
            if (rem > 0L) delay(rem)
            repository.clearModeFeedback(expectedSeq = expectedSeq)
        }
    }

    val onStatusClick: () -> Unit = {
        val err = state.snapshot.lastError
        if (!err.isNullOrEmpty()) {
            val prefix = if (state.snapshot.online) s.partialPollError else s.lastPollError
            dialogInfo = s.errorDetailsTitle to "$prefix:\n$err"
        }
    }

    val headerContent: @Composable (compact: Boolean) -> Unit = { compact ->
        HeaderBar(
            state = state,
            compact = compact,
            onRefresh = { repository.refreshNow() },
            onStatusClick = onStatusClick,
        )
    }

    val mainHandler = remember { Handler(Looper.getMainLooper()) }

    // If POST_NOTIFICATIONS was revoked externally while Activity recreated, keep restored draft in sync.
    LaunchedEffect(Unit) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
            settingsDraft.backgroundMonitor &&
            !cfg.backgroundMonitor &&
            ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) {
            settingsDraft = settingsDraft.copy(backgroundMonitor = false)
        }
    }

    val applySavedConfig: (AppConfig) -> Unit = { updated ->
        repository.updateConfig(
            updated,
            onPersistResult = { res ->
                mainHandler.post {
                    res.fold(
                        onSuccess = { toast = true to Strings.tr(updated.language).settingsSaved },
                        onFailure = { e -> toast = false to Strings.saveError(updated.language, e.message ?: "error") },
                    )
                }
            },
        )
        if (updated.backgroundMonitor) {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
                ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
            ) {
                notifPermLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
            } else {
                MonitorService.start(context)
            }
        } else {
            MonitorService.stop(context)
        }
    }

    val screenContent = remember {
        movableContentOf<MarsuaUiState, Int, SettingsDraft, Boolean> { curState, curTab, curDraft, curLandscape ->
            // Build header directly from curState inside movableContentOf so language switches never go stale.
            val curHeader: (@Composable () -> Unit)? = if (curLandscape) {
                {
                    HeaderBar(
                        state = curState,
                        compact = true,
                        onRefresh = { repository.refreshNow() },
                        onStatusClick = {
                            val err = curState.snapshot.lastError
                            if (!err.isNullOrEmpty()) {
                                val curStrings = Strings.tr(curState.config.language)
                                val prefix = if (curState.snapshot.online) curStrings.partialPollError else curStrings.lastPollError
                                dialogInfo = curStrings.errorDetailsTitle to "$prefix:\n$err"
                            }
                        },
                    )
                }
            } else null

            if (curTab == 0 || curTab == 1) {
                val pullToRefreshState = rememberPullToRefreshState()
                PullToRefreshBox(
                    isRefreshing = curState.isRefreshing,
                    onRefresh = { repository.refreshNow() },
                    state = pullToRefreshState,
                    modifier = Modifier.fillMaxSize(),
                    indicator = {
                        PullToRefreshDefaults.Indicator(
                            state = pullToRefreshState,
                            isRefreshing = curState.isRefreshing,
                            containerColor = MarsuaColors.BgCardAlt,
                            color = MarsuaColors.AccentCyan,
                            modifier = Modifier.align(Alignment.TopCenter),
                        )
                    },
                ) {
                    if (curTab == 0) {
                        OverviewScreen(
                            state = curState,
                            onApplyMode = { mode, pw, cd -> repository.beginModeChange(mode, pw, cd) },
                            onClearModeFeedback = { repository.clearModeFeedback() },
                            onShowInfo = { title, body -> dialogInfo = title to body },
                            scrollableHeader = curHeader,
                            modifier = Modifier.fillMaxSize(),
                        )
                    } else {
                        LogsScreen(
                            state = curState,
                            onClearLogs = { repository.clearLogs() },
                            onToast = { ok, msg -> toast = ok to msg },
                            scrollableHeader = curHeader,
                            modifier = Modifier.fillMaxSize(),
                        )
                    }
                }
            } else {
                SettingsScreen(
                    config = curState.config,
                    draft = curDraft,
                    onDraftChange = { settingsDraft = it },
                    configPath = AppConfig.configFile(repository.filesDir).absolutePath,
                    onLanguageChange = { repository.setLanguage(it) },
                    onSave = applySavedConfig,
                    onClearHistory = {
                        repository.clearHistory()
                        toast = true to Strings.tr(curState.config.language).historyCleared
                    },
                    scrollableHeader = curHeader,
                    modifier = Modifier.fillMaxSize(),
                )
            }
        }
    }

    if (isLandscape) {
        Row(
            modifier = Modifier
                .fillMaxSize()
                .background(MarsuaColors.BgBase)
                .windowInsetsPadding(WindowInsets.displayCutout)
                .navigationBarsPadding()
                .statusBarsPadding(),
        ) {
            Surface(color = MarsuaColors.BgCard) {
                NavigationRail(
                    containerColor = MarsuaColors.BgCard,
                    modifier = Modifier
                        .width(64.dp)
                        .fillMaxHeight(),
                ) {
                    val railColors = NavigationRailItemDefaults.colors(
                        selectedIconColor = MarsuaColors.AccentCyan,
                        selectedTextColor = MarsuaColors.AccentCyan,
                        indicatorColor = MarsuaColors.AccentCyan.copy(alpha = 0.14f),
                        unselectedIconColor = MarsuaColors.TextMuted,
                        unselectedTextColor = MarsuaColors.TextMuted,
                    )
                    Spacer(Modifier.weight(1f))
                    NavigationRailItem(
                        selected = tab == 0,
                        onClick = { tab = 0 },
                        icon = { Icon(Icons.Outlined.Dashboard, contentDescription = s.tabOverview, modifier = Modifier.size(22.dp)) },
                        alwaysShowLabel = false,
                        colors = railColors,
                    )
                    Spacer(Modifier.height(6.dp))
                    NavigationRailItem(
                        selected = tab == 1,
                        onClick = { tab = 1 },
                        icon = { Icon(Icons.Outlined.Terminal, contentDescription = s.tabLogs, modifier = Modifier.size(22.dp)) },
                        alwaysShowLabel = false,
                        colors = railColors,
                    )
                    Spacer(Modifier.height(6.dp))
                    NavigationRailItem(
                        selected = tab == 2,
                        onClick = { tab = 2 },
                        icon = { Icon(Icons.Outlined.Settings, contentDescription = s.tabSettings, modifier = Modifier.size(22.dp)) },
                        alwaysShowLabel = false,
                        colors = railColors,
                    )
                    Spacer(Modifier.weight(1f))
                }
            }
            VerticalDivider(color = MarsuaColors.BorderSubtle)

            Column(
                modifier = Modifier
                    .weight(1f)
                    .fillMaxHeight()
                    .imePadding(),
            ) {
                val activeToast = toast
                if (activeToast != null) {
                    ToastBanner(activeToast.first, activeToast.second)
                }
                screenContent(state, tab, settingsDraft, true)
            }
        }
    } else {
        Scaffold(
            modifier = Modifier
                .fillMaxSize()
                .background(MarsuaColors.BgBase),
            containerColor = MarsuaColors.BgBase,
            topBar = {
                headerContent(false)
            },
            bottomBar = {
                Column(modifier = Modifier.background(MarsuaColors.BgCard)) {
                    HorizontalDivider(color = MarsuaColors.BorderSubtle)
                    NavigationBar(
                        containerColor = MarsuaColors.BgCard,
                        tonalElevation = 0.dp,
                    ) {
                        val itemColors = NavigationBarItemDefaults.colors(
                            selectedIconColor = MarsuaColors.AccentCyan,
                            selectedTextColor = MarsuaColors.AccentCyan,
                            indicatorColor = MarsuaColors.AccentCyan.copy(alpha = 0.14f),
                            unselectedIconColor = MarsuaColors.TextMuted,
                            unselectedTextColor = MarsuaColors.TextMuted,
                        )
                        NavigationBarItem(
                            selected = tab == 0,
                            onClick = { tab = 0 },
                            icon = { Icon(Icons.Outlined.Dashboard, contentDescription = s.tabOverview) },
                            label = { Text(s.tabOverview, fontSize = 11.5.sp) },
                            colors = itemColors,
                        )
                        NavigationBarItem(
                            selected = tab == 1,
                            onClick = { tab = 1 },
                            icon = { Icon(Icons.Outlined.Terminal, contentDescription = s.tabLogs) },
                            label = { Text(s.tabLogs, fontSize = 11.5.sp) },
                            colors = itemColors,
                        )
                        NavigationBarItem(
                            selected = tab == 2,
                            onClick = { tab = 2 },
                            icon = { Icon(Icons.Outlined.Settings, contentDescription = s.tabSettings) },
                            label = { Text(s.tabSettings, fontSize = 11.5.sp) },
                            colors = itemColors,
                        )
                    }
                }
            },
        ) { innerPadding ->
            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(innerPadding)
                    .consumeWindowInsets(innerPadding)
                    .imePadding(),
            ) {
                val activeToast = toast
                if (activeToast != null) {
                    ToastBanner(activeToast.first, activeToast.second)
                }
                screenContent(state, tab, settingsDraft, false)
            }
        }
    }

    val dlg = dialogInfo
    if (dlg != null) {
        AlertDialog(
            onDismissRequest = { dialogInfo = null },
            containerColor = MarsuaColors.BgCardAlt,
            title = { Text(dlg.first, color = MarsuaColors.TextPrimary, fontWeight = FontWeight.Bold) },
            text = { Text(dlg.second, color = MarsuaColors.TextMuted, fontSize = 13.5.sp) },
            confirmButton = {
                TextButton(onClick = { dialogInfo = null }) {
                    Text(s.ok, color = MarsuaColors.AccentCyan)
                }
            },
        )
    }
}

@Composable
private fun ToastBanner(ok: Boolean, msg: String) {
    val accent = if (ok) MarsuaColors.AccentEmerald else MarsuaColors.AccentRed
    Surface(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 14.dp, vertical = 6.dp),
        color = accent.copy(alpha = 0.14f),
        shape = RoundedCornerShape(10.dp),
        border = BorderStroke(1.dp, accent),
    ) {
        Text(
            text = msg,
            color = accent,
            fontSize = 13.sp,
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
        )
    }
}

@Composable
private fun HeaderBar(
    state: MarsuaUiState,
    compact: Boolean,
    onRefresh: () -> Unit,
    onStatusClick: () -> Unit,
) {
    val cfg = state.config
    val s = Strings.tr(cfg.language)
    val snap = state.snapshot

    val sub = if (snap.device != null) {
        val base = "${snap.device.device ?: "VenusE 3.0"} · fw ${snap.device.ver ?: "—"}"
        if (compact) "$base · ${cfg.ip}:${cfg.port}" else "$base · ${cfg.ip}"
    } else {
        "${cfg.ip}:${cfg.port}"
    }

    val (dotColor, statusText) = when {
        snap.online -> {
            val suffix = if (state.dataSource == DataSource.BRIDGE_PC) {
                " · ${s.statusPc}"
            } else {
                snap.latencyMs?.let { " · $it${s.unitMsSuffix}" } ?: ""
            }
            MarsuaColors.AccentEmerald to "${s.statusOnline}$suffix"
        }
        snap.tsMillis == null -> MarsuaColors.AccentAmber to s.statusConnecting
        else -> {
            val suffix = if (state.dataSource == DataSource.BRIDGE_PC) " · ${s.statusPc}" else ""
            MarsuaColors.AccentRed to "${s.statusOffline}$suffix"
        }
    }

    val shape = if (compact) RoundedCornerShape(12.dp) else RoundedCornerShape(0.dp)
    Surface(
        color = MarsuaColors.BgCard,
        shape = shape,
        border = if (compact) BorderStroke(1.dp, MarsuaColors.BorderSubtle) else null,
    ) {
        Column(modifier = if (compact) Modifier else Modifier.statusBarsPadding()) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 12.dp, vertical = if (compact) 6.dp else 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Image(
                    painter = painterResource(id = R.drawable.marsua_logo),
                    contentDescription = "marsua",
                    modifier = Modifier.size(if (compact) 28.dp else 32.dp),
                )
                Spacer(Modifier.width(8.dp))
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        "marsua",
                        color = MarsuaColors.TextPrimary,
                        fontSize = if (compact) 15.sp else 16.sp,
                        fontWeight = FontWeight.Bold,
                        maxLines = 1,
                    )
                    Text(
                        sub,
                        color = MarsuaColors.TextMuted,
                        fontSize = 10.5.sp,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }

                IconButton(
                    onClick = onRefresh,
                    modifier = Modifier.size(if (compact) 34.dp else 38.dp),
                ) {
                    Icon(
                        imageVector = Icons.Outlined.Refresh,
                        contentDescription = s.refresh,
                        tint = MarsuaColors.TextPrimary,
                        modifier = Modifier.size(if (compact) 20.dp else 22.dp),
                    )
                }

                Spacer(Modifier.width(4.dp))

                Row(
                    modifier = Modifier
                        .clip(RoundedCornerShape(16.dp))
                        .background(dotColor.copy(alpha = 0.14f))
                        .clickable(enabled = !snap.lastError.isNullOrEmpty(), onClick = onStatusClick)
                        .padding(horizontal = 9.dp, vertical = if (compact) 4.dp else 5.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Box(
                        modifier = Modifier
                            .size(7.dp)
                            .clip(CircleShape)
                            .background(dotColor),
                    )
                    Spacer(Modifier.width(5.dp))
                    Text(
                        statusText,
                        color = dotColor,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.SemiBold,
                        maxLines = 1,
                    )
                }
            }
            if (!compact) {
                HorizontalDivider(color = MarsuaColors.BorderSubtle)
            }
        }
    }
}
