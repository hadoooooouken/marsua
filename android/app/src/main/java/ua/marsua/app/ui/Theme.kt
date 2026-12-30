package ua.marsua.app.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

object MarsuaColors {
    val BgBase = Color(0xFF0D111A)
    val BgCard = Color(0xFF141B28)
    val BgCardAlt = Color(0xFF1C2638)
    val BgInput = Color(0xFF0D121C)
    val BorderSubtle = Color(0xFF2C3950)
    val TextPrimary = Color(0xFFEBF1F8)
    val TextMuted = Color(0xFF9CADC6)
    val AccentEmerald = Color(0xFF10B981)
    val AccentCyan = Color(0xFF38BDF8)
    val AccentAmber = Color(0xFFF59E0B)
    val AccentRed = Color(0xFFEF4444)
    val AccentViolet = Color(0xFFA78BFA)
    val DarkOnAccent = Color(0xFF0A1216)
}

private val DarkScheme = darkColorScheme(
    primary = MarsuaColors.AccentEmerald,
    onPrimary = MarsuaColors.DarkOnAccent,
    secondary = MarsuaColors.AccentCyan,
    onSecondary = MarsuaColors.DarkOnAccent,
    tertiary = MarsuaColors.AccentViolet,
    background = MarsuaColors.BgBase,
    onBackground = MarsuaColors.TextPrimary,
    surface = MarsuaColors.BgCard,
    onSurface = MarsuaColors.TextPrimary,
    surfaceVariant = MarsuaColors.BgCardAlt,
    onSurfaceVariant = MarsuaColors.TextMuted,
    outline = MarsuaColors.BorderSubtle,
    error = MarsuaColors.AccentRed,
)

@Composable
fun MarsuaTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = DarkScheme,
        content = content,
    )
}

@Composable
fun MarsuaCard(
    modifier: Modifier = Modifier,
    content: @Composable ColumnScope.() -> Unit,
) {
    Surface(
        modifier = modifier.fillMaxWidth(),
        color = MarsuaColors.BgCard,
        shape = RoundedCornerShape(14.dp),
        border = BorderStroke(1.dp, MarsuaColors.BorderSubtle),
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            content = content,
        )
    }
}

@Composable
fun AccentPill(
    label: String,
    color: Color,
    modifier: Modifier = Modifier,
    onClick: (() -> Unit)? = null,
) {
    val shape = RoundedCornerShape(10.dp)
    val mod = modifier
        .clip(shape)
        .background(color.copy(alpha = 0.14f))
        .border(1.dp, color.copy(alpha = 0.40f), shape)
        .let { if (onClick != null) it.clickable(onClick = onClick) else it }
        .padding(horizontal = 9.dp, vertical = 3.dp)
    Box(modifier = mod, contentAlignment = Alignment.Center) {
        Text(
            text = label,
            color = color,
            fontSize = 11.5.sp,
            fontWeight = FontWeight.SemiBold,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
fun FilterChipPill(
    label: String,
    active: Boolean,
    onClick: () -> Unit,
    accent: Color = MarsuaColors.AccentCyan,
) {
    val shape = RoundedCornerShape(8.dp)
    val bg = if (active) accent.copy(alpha = 0.16f) else Color.Transparent
    val border = if (active) accent.copy(alpha = 0.50f) else MarsuaColors.BorderSubtle
    val fg = if (active) accent else MarsuaColors.TextMuted
    Box(
        modifier = Modifier
            .clip(shape)
            .background(bg)
            .border(1.dp, border, shape)
            .clickable(onClick = onClick)
            .padding(horizontal = 10.dp, vertical = 5.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = label,
            color = fg,
            fontSize = 12.sp,
            fontWeight = if (active) FontWeight.SemiBold else FontWeight.Normal,
            maxLines = 1,
        )
    }
}

@Composable
fun KvRow(
    key: String,
    value: String,
    valueColor: Color = MarsuaColors.TextPrimary,
    onClick: (() -> Unit)? = null,
) {
    val mod = Modifier
        .fillMaxWidth()
        .let { if (onClick != null) it.clip(RoundedCornerShape(6.dp)).clickable(onClick = onClick) else it }
        .padding(vertical = 3.dp)
    Row(
        modifier = mod,
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = key,
            color = MarsuaColors.TextMuted,
            fontSize = 13.sp,
            modifier = Modifier.weight(1f, fill = false),
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Text(
            text = value,
            color = valueColor,
            fontSize = 13.sp,
            fontWeight = FontWeight.SemiBold,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.padding(start = 12.dp),
        )
    }
}
