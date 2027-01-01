package ua.marsua.app.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import ua.marsua.app.data.MarsuaUiState
import ua.marsua.app.i18n.Strings

@Composable
fun LogsScreen(
    state: MarsuaUiState,
    onClearLogs: () -> Unit,
    onToast: (ok: Boolean, msg: String) -> Unit,
    scrollableHeader: (@Composable () -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    val lang = state.config.language
    val s = Strings.tr(lang)
    @Suppress("DEPRECATION")
    val clipboard = LocalClipboardManager.current

    var subTab by rememberSaveable { mutableIntStateOf(0) } // 0 = logs, 1 = raw json
    var selectedKey by rememberSaveable { mutableStateOf("Bat.GetStatus") }

    val rawKeys = state.snapshot.rawJson.keys.toList()
    val effectiveKey = if (selectedKey in state.snapshot.rawJson) {
        selectedKey
    } else {
        rawKeys.firstOrNull() ?: selectedKey
    }

    Column(
        modifier = modifier
            .fillMaxSize()
            .padding(horizontal = 14.dp, vertical = if (scrollableHeader != null) 8.dp else 12.dp),
    ) {
        if (scrollableHeader != null) {
            scrollableHeader()
            Spacer(Modifier.height(8.dp))
        }

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            FilterChipPill(
                label = s.pollingLog,
                active = subTab == 0,
                onClick = { subTab = 0 },
            )
            FilterChipPill(
                label = s.rawJsonResponse,
                active = subTab == 1,
                onClick = { subTab = 1 },
            )
        }

        Spacer(Modifier.height(10.dp))

        if (subTab == 0) {
            MarsuaCard(modifier = Modifier.fillMaxSize()) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(s.pollingLog, color = MarsuaColors.TextPrimary, fontSize = 15.sp, fontWeight = FontWeight.Bold)
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        OutlinedButton(
                            onClick = {
                                val text = state.logs.joinToString("\n") { it.text }
                                clipboard.setText(AnnotatedString(text))
                                onToast(true, Strings.logsCopied(lang, state.logs.size))
                            },
                            enabled = state.logs.isNotEmpty(),
                        ) {
                            Text(s.copyAll, fontSize = 12.sp)
                        }
                        OutlinedButton(onClick = onClearLogs) {
                            Text(s.clear, fontSize = 12.sp)
                        }
                    }
                }
                Spacer(Modifier.height(8.dp))
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .clip(RoundedCornerShape(10.dp))
                        .background(MarsuaColors.BgInput)
                        .padding(10.dp),
                ) {
                    if (state.logs.isEmpty()) {
                        Box(
                            modifier = Modifier
                                .fillMaxSize()
                                .verticalScroll(rememberScrollState()),
                        ) {
                            Text(
                                s.noLogEntries,
                                color = MarsuaColors.TextMuted,
                                fontFamily = FontFamily.Monospace,
                                fontSize = 12.sp,
                            )
                        }
                    } else {
                        SelectionContainer {
                            LazyColumn(
                                modifier = Modifier.fillMaxSize(),
                                verticalArrangement = Arrangement.spacedBy(4.dp),
                            ) {
                                items(
                                    items = state.logs,
                                    key = { it.seq },
                                ) { entry ->
                                    Text(
                                        text = entry.text,
                                        color = MarsuaColors.TextPrimary,
                                        fontFamily = FontFamily.Monospace,
                                        fontSize = 11.5.sp,
                                    )
                                }
                            }
                        }
                    }
                }
            }
        } else {
            val content = state.snapshot.rawJson[effectiveKey] ?: s.noDataYet
            MarsuaCard(modifier = Modifier.fillMaxSize()) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(s.rawJsonResponse, color = MarsuaColors.TextPrimary, fontSize = 15.sp, fontWeight = FontWeight.Bold)
                    OutlinedButton(
                        onClick = {
                            clipboard.setText(AnnotatedString(content))
                            onToast(true, s.jsonCopied)
                        },
                        enabled = state.snapshot.rawJson.containsKey(effectiveKey),
                    ) {
                        Text(s.copy, fontSize = 12.sp)
                    }
                }
                if (rawKeys.isNotEmpty()) {
                    Spacer(Modifier.height(8.dp))
                    LazyRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        items(rawKeys, key = { it }) { key ->
                            FilterChipPill(
                                label = key,
                                active = effectiveKey == key,
                                onClick = { selectedKey = key },
                            )
                        }
                    }
                }
                Spacer(Modifier.height(8.dp))
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .clip(RoundedCornerShape(10.dp))
                        .background(MarsuaColors.BgInput)
                        .verticalScroll(rememberScrollState())
                        .horizontalScroll(rememberScrollState())
                        .padding(12.dp),
                ) {
                    SelectionContainer {
                        Text(
                            text = content,
                            color = MarsuaColors.AccentCyan,
                            fontFamily = FontFamily.Monospace,
                            fontSize = 12.sp,
                        )
                    }
                }
            }
        }
    }
}
