package ua.marsua.app.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExposedDropdownMenuAnchorType
import androidx.compose.material3.ExposedDropdownMenuBox
import androidx.compose.material3.ExposedDropdownMenuDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import ua.marsua.app.data.GRID_IDLE_ABS_THRESHOLD_W
import ua.marsua.app.data.GRID_IMPORT_THRESHOLD_W
import ua.marsua.app.data.Language
import ua.marsua.app.data.MarsuaUiState
import ua.marsua.app.data.normalizeZero
import ua.marsua.app.data.normalizeZeroTenths
import ua.marsua.app.data.sanitizeDodMin
import ua.marsua.app.data.usableSocPct
import ua.marsua.app.i18n.Strings
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale
import kotlin.math.abs
import kotlin.math.roundToLong

enum class ChartWindow(val millis: Long?) {
    MIN_15(15L * 60L * 1000L),
    HOUR_1(60L * 60L * 1000L),
    HOUR_6(6L * 60L * 60L * 1000L),
    ALL(null);

    fun label(lang: Language): String {
        val s = Strings.tr(lang)
        return when (this) {
            MIN_15 -> s.chart15m
            HOUR_1 -> s.chart1h
            HOUR_6 -> s.chart6h
            ALL -> s.chartAll
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun OverviewScreen(
    state: MarsuaUiState,
    onApplyMode: (mode: String, passivePower: Long?, passiveCdTime: Long?) -> Unit,
    onClearModeFeedback: () -> Unit,
    onShowInfo: (title: String, body: String) -> Unit,
    scrollableHeader: (@Composable () -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    val cfg = state.config
    val lang = cfg.language
    val s = Strings.tr(lang)
    val snap = state.snapshot

    var chartWindowName by rememberSaveable { mutableStateOf(ChartWindow.HOUR_1.name) }
    val chartWindow = remember(chartWindowName) {
        runCatching { ChartWindow.valueOf(chartWindowName) }.getOrDefault(ChartWindow.HOUR_1)
    }
    var showOffgrid by rememberSaveable { mutableStateOf(true) }
    var showOngrid by rememberSaveable { mutableStateOf(true) }

    var selectedMode by rememberSaveable { mutableStateOf("UPS") }
    var modeInitialized by rememberSaveable(state.endpointGen) { mutableStateOf(false) }
    var modeMenuOpen by remember { mutableStateOf(false) }
    var passiveIsCharge by rememberSaveable { mutableStateOf(false) }
    var passivePowerText by rememberSaveable { mutableStateOf("0") }
    var passiveCdText by rememberSaveable { mutableStateOf("300") }

    LaunchedEffect(snap.online, snap.mode, state.endpointGen) {
        if (!modeInitialized && snap.online) {
            if (snap.upsChargePowerW() != null) {
                selectedMode = "UPS"
                modeInitialized = true
            } else {
                val m = snap.modeName()
                if (m != null) {
                    if (m in setOf("UPS", "Auto", "AI", "Passive")) {
                        selectedMode = m
                    }
                    modeInitialized = true
                }
            }
        }
    }

    val zone = ZoneId.systemDefault()
    val timeFmt = remember { DateTimeFormatter.ofPattern("HH:mm:ss", Locale.US) }
    val shortTimeFmt = remember { DateTimeFormatter.ofPattern("HH:mm", Locale.US) }
    val dateTimeFmt = remember { DateTimeFormatter.ofPattern("dd.MM HH:mm:ss", Locale.US) }
    val fullDateTimeFmt = remember { DateTimeFormatter.ofPattern("dd.MM.yyyy HH:mm:ss", Locale.US) }

    val bat = snap.bat
    val rawSoc = snap.soc()
    val capWh = bat?.batCapacity
    val ratedWh = bat?.ratedCapacity ?: snap.es?.batCap
    val soh = bat?.batSoh
    val temp = bat?.batTemp
    val chargeOk = bat?.chargFlag
    val dischOk = bat?.dischrgFlag
    val dodMin = sanitizeDodMin(cfg.dodMinPct)
    val scaleSoc = cfg.showUsableSoc && dodMin > 0
    val soc = if (scaleSoc && rawSoc != null) usableSocPct(rawSoc, dodMin) else rawSoc
    val minWh = ratedWh?.let { it * (dodMin / 100.0) }
    val usableWindowWh = ratedWh?.let { it * ((100 - dodMin) / 100.0) }
    val usableNowWh = if (capWh != null && minWh != null) (capWh - minWh).coerceAtLeast(0.0) else null

    val socColor = when {
        soc == null -> MarsuaColors.TextMuted
        soc >= 50.0 -> MarsuaColors.AccentEmerald
        soc >= 20.0 -> MarsuaColors.AccentAmber
        else -> MarsuaColors.AccentRed
    }

    val updatedText = when {
        snap.online -> {
            val ts = snap.lastOkTsMillis ?: snap.tsMillis
            if (ts != null) Strings.updatedAt(lang, Instant.ofEpochMilli(ts).atZone(zone).format(timeFmt)) else s.waitingForData
        }
        snap.lastOkTsMillis != null -> {
            val zdt = Instant.ofEpochMilli(snap.lastOkTsMillis).atZone(zone)
            val sameDay = zdt.toLocalDate() == Instant.now().atZone(zone).toLocalDate()
            val fmt = if (sameDay) timeFmt else dateTimeFmt
            Strings.lastSeenAt(lang, zdt.format(fmt))
        }
        snap.tsMillis != null -> Strings.lastAttemptAt(lang, Instant.ofEpochMilli(snap.tsMillis).atZone(zone).format(timeFmt))
        else -> s.waitingForData
    }

    val capLine = if (dodMin > 0) {
        when {
            usableNowWh != null && usableWindowWh != null ->
                "${"%.0f".format(Locale.US, usableNowWh)} / ${"%.0f".format(Locale.US, usableWindowWh)} ${s.unitWh}"
            usableWindowWh != null -> "— / ${"%.0f".format(Locale.US, usableWindowWh)} ${s.unitWh}"
            else -> "— ${s.unitWh}"
        }
    } else {
        when {
            capWh != null && ratedWh != null -> "${"%.0f".format(Locale.US, capWh)} / ${"%.0f".format(Locale.US, ratedWh)} ${s.unitWh}"
            capWh != null -> "${"%.0f".format(Locale.US, capWh)} ${s.unitWh}"
            else -> "— ${s.unitWh}"
        }
    }

    val dodTip = if (dodMin > 0 && capWh != null && ratedWh != null && minWh != null) {
        Strings.dodCapLineTip(lang, capWh, ratedWh, dodMin, minWh)
    } else null

    val socTip = if (scaleSoc && rawSoc != null) {
        Strings.bmsSocTip(lang, rawSoc, dodMin)
    } else null

    val offgrid = snap.offgridW()
    val ongrid = snap.ongridW()
    val isImporting = snap.online && ongrid != null && ongrid < GRID_IMPORT_THRESHOLD_W
    val isBypass = snap.online && !isImporting && snap.isLikelyBypass

    val filteredCharts = remember(
        state.history,
        state.snapshot.tsMillis,
        chartWindow,
        showOffgrid,
        showOngrid,
        cfg.showUsableSoc,
        dodMin,
    ) {
        val cutoff = chartWindow.millis?.let { System.currentTimeMillis() - it }
        val offPts = ArrayList<ChartPoint>()
        val onPts = ArrayList<ChartPoint>()
        val socPts = ArrayList<ChartPoint>()
        var socCount = 0
        for (p in state.history) {
            if (cutoff != null && p.tsMillis < cutoff) continue
            if (showOffgrid) offPts.add(ChartPoint(p.tsMillis, p.offgridW))
            if (showOngrid) onPts.add(ChartPoint(p.tsMillis, p.ongridW?.let { normalizeZero(-it) }))
            val sv = if (cfg.showUsableSoc && dodMin > 0 && p.soc != null) usableSocPct(p.soc, dodMin) else p.soc
            if (sv != null) socCount++
            socPts.add(ChartPoint(p.tsMillis, sv))
        }
        Triple(offPts, onPts, Pair(socPts, socCount))
    }

    val parsedPassiveMag = passivePowerText.trim().toLongOrNull()?.takeIf { it in 0L..2500L }
    val parsedPassiveCd = passiveCdText.trim().toLongOrNull()?.takeIf { it in 30L..3600L }
    val passiveValid = selectedMode != "Passive" || (parsedPassiveMag != null && parsedPassiveCd != null)

    Column(
        modifier = modifier
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 14.dp, vertical = if (scrollableHeader != null) 8.dp else 12.dp),
        verticalArrangement = Arrangement.spacedBy(if (scrollableHeader != null) 10.dp else 12.dp),
    ) {
        scrollableHeader?.invoke()

        // 1. KPI Row
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            val (offSub, offCol) = when {
                offgrid == null -> s.noData to MarsuaColors.TextMuted
                offgrid >= 5.0 -> s.backupLiveLoad to MarsuaColors.AccentCyan
                else -> s.backupNoLoad to MarsuaColors.AccentCyan
            }
            KpiCard(
                modifier = Modifier.weight(1f),
                title = s.backupOutletTitle,
                value = offgrid?.let { "${"%.0f".format(Locale.US, normalizeZero(it))} ${s.unitW}" } ?: "—",
                subtitle = offSub,
                accent = offCol,
            )

            val (gridSub, gridCol) = when {
                ongrid == null -> s.noData to MarsuaColors.TextMuted
                ongrid > GRID_IDLE_ABS_THRESHOLD_W -> s.gridExporting to MarsuaColors.AccentEmerald
                ongrid < GRID_IMPORT_THRESHOLD_W -> s.gridImporting to MarsuaColors.AccentAmber
                snap.online && snap.isLikelyBypass -> s.gridBypassEst to MarsuaColors.AccentEmerald
                else -> s.gridIdle to MarsuaColors.AccentEmerald
            }
            KpiCard(
                modifier = Modifier.weight(1f),
                title = s.gridPortTitle,
                value = ongrid?.let { "${"%.0f".format(Locale.US, normalizeZero(-it))} ${s.unitW}" } ?: "—",
                subtitle = gridSub,
                accent = gridCol,
            )
        }

        // 2. Battery Card
        MarsuaCard {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(s.battery, color = MarsuaColors.TextPrimary, fontSize = 15.sp, fontWeight = FontWeight.Bold)
                AccentPill(
                    label = snap.modeDisplayLabel(lang) ?: "—",
                    color = MarsuaColors.AccentViolet,
                )
            }
            Spacer(Modifier.height(8.dp))

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = soc?.let { "${"%.0f".format(Locale.US, it)}%" } ?: "—%",
                    color = socColor,
                    fontSize = 42.sp,
                    fontWeight = FontWeight.Bold,
                )
                Column(horizontalAlignment = Alignment.End) {
                    Text(
                        text = capLine,
                        color = MarsuaColors.TextPrimary,
                        fontSize = 14.5.sp,
                        fontWeight = FontWeight.SemiBold,
                    )
                    if (dodMin > 0) {
                        Text(
                            text = "DoD ${100 - dodMin}%",
                            color = MarsuaColors.TextMuted,
                            fontSize = 12.sp,
                        )
                    }
                    if (socTip != null || dodTip != null) {
                        val combined = listOfNotNull(socTip, dodTip).joinToString("\n\n")
                        AccentPill(
                            label = s.bmsInfo,
                            color = MarsuaColors.AccentCyan,
                            modifier = Modifier.padding(top = 4.dp),
                            onClick = { onShowInfo(s.infoTitle, combined) },
                        )
                    }
                }
            }

            Spacer(Modifier.height(4.dp))
            Text(updatedText, color = MarsuaColors.TextMuted, fontSize = 12.sp)
            Spacer(Modifier.height(8.dp))

            val frac = ((soc ?: 0.0) / 100.0).coerceIn(0.0, 1.0).toFloat()
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(10.dp)
                    .clip(RoundedCornerShape(5.dp))
                    .background(MarsuaColors.BgCardAlt),
            ) {
                if (frac > 0f) {
                    Box(
                        modifier = Modifier
                            .fillMaxWidth(frac)
                            .fillMaxHeight()
                            .clip(RoundedCornerShape(5.dp))
                            .background(socColor),
                    )
                }
            }

            Spacer(Modifier.height(10.dp))
            HorizontalDivider(color = MarsuaColors.BorderSubtle)
            Spacer(Modifier.height(8.dp))

            KvRow(s.soh, soh?.let { "${"%.0f".format(Locale.US, it)}%" } ?: "—", MarsuaColors.AccentEmerald)
            KvRow(
                s.temperature,
                temp?.let { "${"%.1f".format(Locale.US, normalizeZeroTenths(it))} °C" } ?: "—",
                MarsuaColors.TextPrimary,
            )
            KvRow(s.chargeAllowed, flagText(s, chargeOk), flagColor(chargeOk))
            KvRow(s.dischargeAllowed, flagText(s, dischOk), flagColor(dischOk))

            // Est. runtime
            when {
                isBypass -> KvRow(
                    s.estRuntime,
                    "—",
                    MarsuaColors.TextMuted,
                    onClick = { onShowInfo(s.estRuntime, s.bypassActiveTip) },
                )
                capWh != null && offgrid != null && offgrid >= 5.0 && abs(ongrid ?: 0.0) <= GRID_IDLE_ABS_THRESHOLD_W -> {
                    val effCap = usableNowWh ?: capWh
                    val totalM = ((effCap / offgrid) * 60.0).roundToLong().coerceAtLeast(0L)
                    if (dodMin > 0 && minWh != null) {
                        if (effCap <= 0.0) {
                            val tip = Strings.estRuntimeBelowReserveTip(lang, capWh, dodMin, minWh)
                            KvRow(
                                s.estRuntime,
                                Strings.estRuntimeValue(lang, 0, 0),
                                MarsuaColors.AccentAmber,
                                onClick = { onShowInfo(s.estRuntime, tip) },
                            )
                        } else {
                            val rawM = ((capWh / offgrid) * 60.0).roundToLong()
                            val rawStr = Strings.estRuntimeValue(lang, rawM / 60L, rawM % 60L)
                            val tip = Strings.estRuntimeDodTip(lang, effCap, dodMin, capWh, rawStr)
                            KvRow(
                                s.estRuntime,
                                Strings.estRuntimeValue(lang, totalM / 60L, totalM % 60L),
                                MarsuaColors.AccentCyan,
                                onClick = { onShowInfo(s.estRuntime, tip) },
                            )
                        }
                    } else {
                        KvRow(s.estRuntime, Strings.estRuntimeValue(lang, totalM / 60L, totalM % 60L), MarsuaColors.AccentCyan)
                    }
                }
                else -> KvRow(s.estRuntime, "—", MarsuaColors.TextMuted)
            }

            // Since last grid
            val gridInfo = state.gridInfo
            val lastImport = gridInfo.lastGridTs
            val oldestGrid = gridInfo.oldestGridTs
            when {
                isImporting -> KvRow(
                    s.sinceLastGrid,
                    s.onGrid,
                    MarsuaColors.AccentEmerald,
                    onClick = { onShowInfo(s.sinceLastGrid, s.importingNow) },
                )
                isBypass -> KvRow(
                    s.sinceLastGrid,
                    s.onGridBypass,
                    MarsuaColors.AccentEmerald,
                    onClick = { onShowInfo(s.sinceLastGrid, s.bypassActiveTip) },
                )
                lastImport != null -> {
                    val elapsed = (System.currentTimeMillis() - lastImport).coerceAtLeast(0L)
                    val elapsedStr = Strings.formatElapsed(lang, elapsed)
                    val value = if (gridInfo.approx) "~$elapsedStr" else elapsedStr
                    val gapStr = gridInfo.gap?.let { (gStart, gEnd) ->
                        "${Instant.ofEpochMilli(gStart).atZone(zone).format(shortTimeFmt)}–${Instant.ofEpochMilli(gEnd).atZone(zone).format(shortTimeFmt)}"
                    }
                    val tip = Strings.lastGridImportTip(
                        lang = lang,
                        timeStr = Instant.ofEpochMilli(lastImport).atZone(zone).format(fullDateTimeFmt),
                        approx = gridInfo.approx,
                        gapStr = gapStr,
                    )
                    KvRow(
                        s.sinceLastGrid,
                        value,
                        MarsuaColors.AccentAmber,
                        onClick = { onShowInfo(s.sinceLastGrid, tip) },
                    )
                }
                oldestGrid != null -> {
                    val elapsed = (System.currentTimeMillis() - oldestGrid).coerceAtLeast(0L)
                    val formatted = Strings.formatElapsed(lang, elapsed)
                    val display = if (formatted.startsWith("<")) formatted else "> $formatted"
                    val tip = Strings.noGridImportSince(lang, Instant.ofEpochMilli(oldestGrid).atZone(zone).format(fullDateTimeFmt))
                    KvRow(
                        s.sinceLastGrid,
                        display,
                        MarsuaColors.AccentAmber,
                        onClick = { onShowInfo(s.sinceLastGrid, tip) },
                    )
                }
                else -> KvRow(s.sinceLastGrid, "—", MarsuaColors.TextMuted)
            }

            Spacer(Modifier.height(6.dp))
            HorizontalDivider(color = MarsuaColors.BorderSubtle)
            Spacer(Modifier.height(6.dp))
            KvRow(s.wifiNetwork, snap.device?.wifiName ?: "—", MarsuaColors.TextMuted)
        }

        // 3. Power History Chart
        MarsuaCard {
            Text(s.powerHistory, color = MarsuaColors.TextPrimary, fontSize = 15.sp, fontWeight = FontWeight.Bold)
            Spacer(Modifier.height(8.dp))
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    FilterChipPill(
                        label = s.seriesBackup,
                        active = showOffgrid,
                        onClick = { showOffgrid = !showOffgrid },
                        accent = MarsuaColors.AccentCyan,
                    )
                    FilterChipPill(
                        label = s.seriesGrid,
                        active = showOngrid,
                        onClick = { showOngrid = !showOngrid },
                        accent = MarsuaColors.AccentEmerald,
                    )
                }
                Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    ChartWindow.entries.forEach { w ->
                        FilterChipPill(
                            label = w.label(lang),
                            active = chartWindow == w,
                            onClick = { chartWindowName = w.name },
                        )
                    }
                }
            }
            Spacer(Modifier.height(6.dp))
            val series = buildList {
                if (showOffgrid) add(ChartSeries(s.seriesBackup, MarsuaColors.AccentCyan, true, filteredCharts.first))
                if (showOngrid) add(ChartSeries(s.seriesGrid, MarsuaColors.AccentEmerald, false, filteredCharts.second))
            }
            TimeSeriesChart(
                series = series,
                height = 190.dp,
                unit = s.unitW,
                emptyText = s.chartWaiting,
            )
        }

        // 4. SoC History Chart
        MarsuaCard {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(s.socHistory, color = MarsuaColors.TextPrimary, fontSize = 15.sp, fontWeight = FontWeight.Bold)
                Text(
                    Strings.samplesCount(lang, filteredCharts.third.second),
                    color = MarsuaColors.TextMuted,
                    fontSize = 12.sp,
                )
            }
            Spacer(Modifier.height(6.dp))
            TimeSeriesChart(
                series = listOf(ChartSeries("SoC", MarsuaColors.AccentEmerald, true, filteredCharts.third.first)),
                height = 140.dp,
                unit = "%",
                emptyText = s.chartWaiting,
                forcedMin = 0.0,
                forcedMax = 100.0,
            )
        }

        // 5. Mode Control Card
        MarsuaCard {
            Text(s.mode, color = MarsuaColors.TextPrimary, fontSize = 15.sp, fontWeight = FontWeight.Bold)
            Spacer(Modifier.height(8.dp))

            ExposedDropdownMenuBox(
                expanded = modeMenuOpen,
                onExpandedChange = { modeMenuOpen = !modeMenuOpen },
            ) {
                OutlinedTextField(
                    value = Strings.modeDisplay(lang, selectedMode),
                    onValueChange = {},
                    readOnly = true,
                    trailingIcon = { ExposedDropdownMenuDefaults.TrailingIcon(expanded = modeMenuOpen) },
                    modifier = Modifier
                        .fillMaxWidth()
                        .menuAnchor(ExposedDropdownMenuAnchorType.PrimaryNotEditable),
                    colors = OutlinedTextFieldDefaults.colors(
                        focusedBorderColor = MarsuaColors.AccentCyan,
                        unfocusedBorderColor = MarsuaColors.BorderSubtle,
                        focusedContainerColor = MarsuaColors.BgInput,
                        unfocusedContainerColor = MarsuaColors.BgInput,
                        focusedTextColor = MarsuaColors.TextPrimary,
                        unfocusedTextColor = MarsuaColors.TextPrimary,
                    ),
                )
                ExposedDropdownMenu(
                    expanded = modeMenuOpen,
                    onDismissRequest = { modeMenuOpen = false },
                    modifier = Modifier.background(MarsuaColors.BgCardAlt),
                ) {
                    listOf("UPS", "Auto", "AI", "Passive").forEach { m ->
                        DropdownMenuItem(
                            text = { Text(Strings.modeDisplay(lang, m), color = MarsuaColors.TextPrimary) },
                            onClick = {
                                if (selectedMode != m) onClearModeFeedback()
                                selectedMode = m
                                modeMenuOpen = false
                            },
                        )
                    }
                }
            }

            if (selectedMode == "UPS") {
                Spacer(Modifier.height(6.dp))
                val upsW = snap.upsChargePowerW()
                if (upsW != null) {
                    Text(
                        Strings.upsChargePower(lang, upsW),
                        color = MarsuaColors.AccentEmerald,
                        fontSize = 12.5.sp,
                        fontWeight = FontWeight.Medium,
                    )
                    Spacer(Modifier.height(2.dp))
                }
                Text(s.upsChargeNote, color = MarsuaColors.TextMuted, fontSize = 11.5.sp)
            } else if (selectedMode == "Passive") {
                Spacer(Modifier.height(8.dp))
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    FilterChipPill(
                        label = s.passiveCharge,
                        active = passiveIsCharge,
                        onClick = { passiveIsCharge = true },
                        accent = MarsuaColors.AccentAmber,
                    )
                    FilterChipPill(
                        label = s.passiveDischarge,
                        active = !passiveIsCharge,
                        onClick = { passiveIsCharge = false },
                        accent = MarsuaColors.AccentEmerald,
                    )
                }
                Spacer(Modifier.height(8.dp))
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    OutlinedTextField(
                        value = passivePowerText,
                        onValueChange = { passivePowerText = it.filter { ch -> ch.isDigit() } },
                        label = { Text(s.powerWLabel, fontSize = 12.sp) },
                        isError = parsedPassiveMag == null,
                        supportingText = if (parsedPassiveMag == null) {
                            { Text("0–2500", color = MarsuaColors.AccentRed, fontSize = 10.5.sp) }
                        } else null,
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                        modifier = Modifier.weight(1f),
                        colors = OutlinedTextFieldDefaults.colors(
                            focusedBorderColor = MarsuaColors.AccentCyan,
                            unfocusedBorderColor = MarsuaColors.BorderSubtle,
                            errorBorderColor = MarsuaColors.AccentRed,
                            focusedContainerColor = MarsuaColors.BgInput,
                            unfocusedContainerColor = MarsuaColors.BgInput,
                            focusedTextColor = MarsuaColors.TextPrimary,
                            unfocusedTextColor = MarsuaColors.TextPrimary,
                        ),
                    )
                    OutlinedTextField(
                        value = passiveCdText,
                        onValueChange = { passiveCdText = it.filter { ch -> ch.isDigit() } },
                        label = { Text(s.durationSLabel, fontSize = 12.sp) },
                        isError = parsedPassiveCd == null,
                        supportingText = if (parsedPassiveCd == null) {
                            { Text("30–3600", color = MarsuaColors.AccentRed, fontSize = 10.5.sp) }
                        } else null,
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                        modifier = Modifier.weight(1f),
                        colors = OutlinedTextFieldDefaults.colors(
                            focusedBorderColor = MarsuaColors.AccentCyan,
                            unfocusedBorderColor = MarsuaColors.BorderSubtle,
                            errorBorderColor = MarsuaColors.AccentRed,
                            focusedContainerColor = MarsuaColors.BgInput,
                            unfocusedContainerColor = MarsuaColors.BgInput,
                            focusedTextColor = MarsuaColors.TextPrimary,
                            unfocusedTextColor = MarsuaColors.TextPrimary,
                        ),
                    )
                }
            }

            val m = snap.mode
            if (m != null && m.mode == "Manual" && m.startTime != null && m.endTime != null && m.power != null) {
                Spacer(Modifier.height(6.dp))
                Text(
                    Strings.manualRawLine(lang, m.timeNum, m.startTime, m.endTime, m.power),
                    color = MarsuaColors.TextMuted,
                    fontSize = 11.5.sp,
                )
            }

            Spacer(Modifier.height(10.dp))
            Button(
                enabled = passiveValid,
                onClick = {
                    val pw = if (selectedMode == "Passive") {
                        val mag = parsedPassiveMag ?: return@Button
                        if (passiveIsCharge && mag > 0L) -mag else mag
                    } else null
                    val cd = if (selectedMode == "Passive") {
                        parsedPassiveCd ?: return@Button
                    } else null
                    onApplyMode(selectedMode, pw, cd)
                },
                modifier = Modifier
                    .fillMaxWidth()
                    .height(44.dp),
                shape = RoundedCornerShape(10.dp),
                colors = ButtonDefaults.buttonColors(
                    containerColor = MarsuaColors.AccentEmerald,
                    contentColor = MarsuaColors.DarkOnAccent,
                ),
            ) {
                Text(s.applyMode, fontWeight = FontWeight.Bold, fontSize = 14.sp)
            }

            val fb = state.modeFeedback
            if (fb != null) {
                Spacer(Modifier.height(8.dp))
                Text(
                    Strings.modeFeedbackText(lang, fb),
                    color = if (fb.isOk) MarsuaColors.AccentEmerald else MarsuaColors.AccentAmber,
                    fontSize = 12.5.sp,
                )
            }
        }
    }
}

@Composable
private fun KpiCard(
    title: String,
    value: String,
    subtitle: String,
    accent: Color,
    modifier: Modifier = Modifier,
) {
    Surface(
        modifier = modifier,
        color = MarsuaColors.BgCard,
        shape = RoundedCornerShape(14.dp),
        border = androidx.compose.foundation.BorderStroke(1.dp, MarsuaColors.BorderSubtle),
    ) {
        Row(
            modifier = Modifier.padding(vertical = 12.dp, horizontal = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .width(4.dp)
                    .height(54.dp)
                    .clip(RoundedCornerShape(2.dp))
                    .background(accent),
            )
            Spacer(Modifier.width(10.dp))
            Column {
                Text(title, color = MarsuaColors.TextMuted, fontSize = 11.5.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Spacer(Modifier.height(2.dp))
                Text(value, color = accent, fontSize = 24.sp, fontWeight = FontWeight.Bold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Spacer(Modifier.height(2.dp))
                Text(subtitle, color = MarsuaColors.TextMuted, fontSize = 11.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
    }
}

private fun flagText(s: Strings, v: Boolean?): String = when (v) {
    true -> s.yes
    false -> s.no
    null -> "—"
}

private fun flagColor(v: Boolean?): Color = when (v) {
    true -> MarsuaColors.AccentEmerald
    false -> MarsuaColors.AccentRed
    null -> MarsuaColors.TextMuted
}
