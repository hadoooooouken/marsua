package ua.marsua.app.ui

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CheckboxDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import ua.marsua.app.BuildConfig
import ua.marsua.app.data.AppConfig
import ua.marsua.app.data.Language
import ua.marsua.app.data.MAX_DOD_MIN_PCT
import ua.marsua.app.data.normalizeBridgeHost
import ua.marsua.app.data.sanitizeDodMin
import ua.marsua.app.i18n.Strings
import kotlin.math.roundToInt
import kotlin.math.roundToLong

data class SettingsDraft(
    val ip: String,
    val portText: String,
    val intervalSec: Float,
    val timeoutMs: Float,
    val dodMinText: String,
    val showUsableSoc: Boolean,
    val pollEmMeter: Boolean,
    val backgroundMonitor: Boolean,
    val persistHistory: Boolean,
    val bridgeEnabled: Boolean,
    val bridgeHost: String,
    val bridgePortText: String,
    val bridgeToken: String,
) {
    fun toConfig(base: AppConfig): AppConfig = base.copy(
        ip = ip.trim().ifEmpty { "192.168.1.100" },
        port = (portText.toIntOrNull() ?: base.port).coerceIn(1, 65535),
        pollIntervalSecs = intervalSec.roundToLong().coerceIn(5L, 120L),
        timeoutMs = ((timeoutMs / 100f).roundToLong() * 100L).coerceIn(500L, 10000L),
        dodMinPct = sanitizeDodMin((dodMinText.toIntOrNull() ?: base.dodMinPct).coerceIn(0, MAX_DOD_MIN_PCT)),
        showUsableSoc = showUsableSoc,
        pollEmMeter = pollEmMeter,
        backgroundMonitor = backgroundMonitor,
        persistHistory = persistHistory,
        bridgeEnabled = bridgeEnabled,
        bridgeHost = normalizeBridgeHost(bridgeHost),
        bridgePort = (bridgePortText.toIntOrNull() ?: base.bridgePort).coerceIn(1024, 65535),
        bridgeToken = bridgeToken.trim(),
    )

    fun isDirty(base: AppConfig): Boolean = toConfig(base) != base

    companion object {
        fun fromConfig(config: AppConfig): SettingsDraft = SettingsDraft(
            ip = config.ip,
            portText = config.port.toString(),
            intervalSec = config.pollIntervalSecs.toFloat(),
            timeoutMs = config.timeoutMs.toFloat(),
            dodMinText = config.dodMinPct.toString(),
            showUsableSoc = config.showUsableSoc,
            pollEmMeter = config.pollEmMeter,
            backgroundMonitor = config.backgroundMonitor,
            persistHistory = config.persistHistory,
            bridgeEnabled = config.bridgeEnabled,
            bridgeHost = config.bridgeHost,
            bridgePortText = config.bridgePort.toString(),
            bridgeToken = config.bridgeToken,
        )
    }
}

@Composable
fun SettingsScreen(
    config: AppConfig,
    draft: SettingsDraft,
    onDraftChange: (SettingsDraft) -> Unit,
    configPath: String,
    onLanguageChange: (Language) -> Unit,
    onSave: (AppConfig) -> Unit,
    onClearHistory: () -> Unit,
    scrollableHeader: (@Composable () -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    val lang = config.language
    val s = Strings.tr(lang)
    val isDirty = draft.isDirty(config)
    val bottomPadding by animateDpAsState(
        targetValue = if (isDirty) 88.dp else if (scrollableHeader != null) 8.dp else 12.dp,
        label = "settingsBottomPadding",
    )

    val fieldColors = OutlinedTextFieldDefaults.colors(
        focusedBorderColor = MarsuaColors.AccentCyan,
        unfocusedBorderColor = MarsuaColors.BorderSubtle,
        focusedContainerColor = MarsuaColors.BgInput,
        unfocusedContainerColor = MarsuaColors.BgInput,
        focusedTextColor = MarsuaColors.TextPrimary,
        unfocusedTextColor = MarsuaColors.TextPrimary,
        focusedLabelColor = MarsuaColors.AccentCyan,
        unfocusedLabelColor = MarsuaColors.TextMuted,
    )

    Box(modifier = modifier) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .verticalScroll(rememberScrollState())
                .padding(
                    start = 14.dp,
                    end = 14.dp,
                    top = if (scrollableHeader != null) 8.dp else 12.dp,
                    bottom = bottomPadding,
                ),
            verticalArrangement = Arrangement.spacedBy(if (scrollableHeader != null) 10.dp else 12.dp),
        ) {
            scrollableHeader?.invoke()
            MarsuaCard {
            Text(s.settingsTitle, color = MarsuaColors.TextPrimary, fontSize = 16.sp, fontWeight = FontWeight.Bold)
            Spacer(Modifier.height(12.dp))

            // Language
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(s.languageLabel, color = MarsuaColors.TextMuted, fontSize = 13.5.sp)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    for (opt in Language.entries) {
                        FilterChipPill(
                            label = opt.code,
                            active = config.language == opt,
                            onClick = { onLanguageChange(opt) },
                        )
                    }
                }
            }

            Spacer(Modifier.height(12.dp))

            OutlinedTextField(
                value = draft.ip,
                onValueChange = { onDraftChange(draft.copy(ip = it)) },
                label = { Text(s.ipAddress) },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
                colors = fieldColors,
            )
            Spacer(Modifier.height(10.dp))

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
                verticalAlignment = Alignment.Bottom,
            ) {
                OutlinedTextField(
                    value = draft.portText,
                    onValueChange = { onDraftChange(draft.copy(portText = it.filter { ch -> ch.isDigit() })) },
                    label = { Text(s.udpPort) },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                    modifier = Modifier.weight(1f),
                    colors = fieldColors,
                )
                val parsedDod = sanitizeDodMin(draft.dodMinText.toIntOrNull() ?: config.dodMinPct)
                OutlinedTextField(
                    value = draft.dodMinText,
                    onValueChange = { onDraftChange(draft.copy(dodMinText = it.filter { ch -> ch.isDigit() })) },
                    label = { Text("${s.dodLimitsLabel} (DoD ${100 - parsedDod}%)") },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                    modifier = Modifier.weight(1.3f),
                    colors = fieldColors,
                )
            }
            Text(
                s.dodLimitsTip,
                color = MarsuaColors.TextMuted,
                fontSize = 11.sp,
                modifier = Modifier.padding(top = 4.dp),
            )

            Spacer(Modifier.height(12.dp))

            Text(
                "${s.pollInterval}: ${draft.intervalSec.roundToLong()}${s.unitSSuffix}",
                color = MarsuaColors.TextPrimary,
                fontSize = 13.sp,
            )
            Slider(
                value = draft.intervalSec,
                onValueChange = { onDraftChange(draft.copy(intervalSec = it)) },
                valueRange = 5f..120f,
                colors = SliderDefaults.colors(
                    thumbColor = MarsuaColors.AccentEmerald,
                    activeTrackColor = MarsuaColors.AccentEmerald,
                    inactiveTrackColor = MarsuaColors.BgCardAlt,
                ),
            )

            Text(
                "${s.udpTimeout}: ${((draft.timeoutMs / 100f).roundToInt() * 100)}${s.unitMsSuffix}",
                color = MarsuaColors.TextPrimary,
                fontSize = 13.sp,
            )
            Slider(
                value = draft.timeoutMs,
                onValueChange = { onDraftChange(draft.copy(timeoutMs = it)) },
                valueRange = 500f..10000f,
                colors = SliderDefaults.colors(
                    thumbColor = MarsuaColors.AccentCyan,
                    activeTrackColor = MarsuaColors.AccentCyan,
                    inactiveTrackColor = MarsuaColors.BgCardAlt,
                ),
            )

            Spacer(Modifier.height(4.dp))
            SettingsCheckboxRow(s.showUsableSoc, draft.showUsableSoc) {
                onDraftChange(draft.copy(showUsableSoc = it))
            }
            SettingsCheckboxRow(s.pollEmMeter, draft.pollEmMeter) {
                onDraftChange(draft.copy(pollEmMeter = it))
            }
            SettingsCheckboxRow(s.backgroundMonitor, draft.backgroundMonitor) {
                onDraftChange(draft.copy(backgroundMonitor = it))
            }
            SettingsCheckboxRow(s.persistHistory, draft.persistHistory) {
                onDraftChange(draft.copy(persistHistory = it))
            }

            Spacer(Modifier.height(8.dp))
            HorizontalDivider(color = MarsuaColors.BorderSubtle)
            Spacer(Modifier.height(6.dp))
            SettingsCheckboxRow(s.bridgeEnabled, draft.bridgeEnabled) {
                onDraftChange(draft.copy(bridgeEnabled = it))
            }
            if (draft.bridgeEnabled) {
                Spacer(Modifier.height(6.dp))
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                    verticalAlignment = Alignment.Bottom,
                ) {
                    OutlinedTextField(
                        value = draft.bridgeHost,
                        onValueChange = { onDraftChange(draft.copy(bridgeHost = it)) },
                        label = { Text(s.bridgeHost) },
                        singleLine = true,
                        modifier = Modifier.weight(1.6f),
                        colors = fieldColors,
                    )
                    OutlinedTextField(
                        value = draft.bridgePortText,
                        onValueChange = { onDraftChange(draft.copy(bridgePortText = it.filter { ch -> ch.isDigit() })) },
                        label = { Text(s.bridgePort) },
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                        modifier = Modifier.weight(1f),
                        colors = fieldColors,
                    )
                }
                Spacer(Modifier.height(8.dp))
                OutlinedTextField(
                    value = draft.bridgeToken,
                    onValueChange = { onDraftChange(draft.copy(bridgeToken = it)) },
                    label = { Text(s.bridgeToken) },
                    placeholder = { Text(s.bridgeTokenHint, fontSize = 11.5.sp) },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                    colors = fieldColors,
                )
            }

            Spacer(Modifier.height(14.dp))
            OutlinedButton(
                onClick = onClearHistory,
                modifier = Modifier
                    .fillMaxWidth()
                    .height(44.dp),
                shape = RoundedCornerShape(10.dp),
            ) {
                Text(s.clearHistory, color = MarsuaColors.TextPrimary)
            }

            Spacer(Modifier.height(14.dp))
            HorizontalDivider(color = MarsuaColors.BorderSubtle)
            Spacer(Modifier.height(8.dp))
            Text(Strings.configFileLabel(lang, configPath), color = MarsuaColors.TextMuted, fontSize = 11.5.sp)
            Spacer(Modifier.height(4.dp))
            Text(s.settingsNote, color = MarsuaColors.TextMuted, fontSize = 11.5.sp)
            Spacer(Modifier.height(4.dp))
            Text(
                "marsua v${BuildConfig.VERSION_NAME}",
                color = MarsuaColors.TextMuted,
                fontSize = 11.sp,
            )
        }
        }

        AnimatedVisibility(
            visible = isDirty,
            enter = slideInVertically(initialOffsetY = { it }) + fadeIn(),
            exit = slideOutVertically(targetOffsetY = { it }) + fadeOut(),
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .fillMaxWidth()
                .padding(horizontal = 14.dp, vertical = 12.dp),
        ) {
            Surface(
                shape = RoundedCornerShape(14.dp),
                color = MarsuaColors.BgCardAlt,
                border = BorderStroke(1.dp, MarsuaColors.BorderSubtle),
                shadowElevation = 8.dp,
            ) {
                Button(
                    onClick = {
                        val updated = draft.toConfig(config)
                        // Sync draft fields immediately with sanitized values (avoids stale 99999 / blank IP).
                        onDraftChange(SettingsDraft.fromConfig(updated))
                        onSave(updated)
                    },
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(10.dp)
                        .height(46.dp),
                    shape = RoundedCornerShape(10.dp),
                    colors = ButtonDefaults.buttonColors(
                        containerColor = MarsuaColors.AccentEmerald,
                        contentColor = MarsuaColors.DarkOnAccent,
                    ),
                ) {
                    Text(s.saveAndApply, fontWeight = FontWeight.Bold)
                }
            }
        }
    }
}

@Composable
private fun SettingsCheckboxRow(
    label: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable { onCheckedChange(!checked) }
            .padding(vertical = 2.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Checkbox(
            checked = checked,
            onCheckedChange = onCheckedChange,
            colors = CheckboxDefaults.colors(
                checkedColor = MarsuaColors.AccentEmerald,
                uncheckedColor = MarsuaColors.TextMuted,
                checkmarkColor = MarsuaColors.DarkOnAccent,
            ),
        )
        Text(
            text = label,
            color = MarsuaColors.TextPrimary,
            fontSize = 13.sp,
            modifier = Modifier.padding(start = 4.dp),
        )
    }
}
