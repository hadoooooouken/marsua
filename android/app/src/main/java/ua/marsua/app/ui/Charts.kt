package ua.marsua.app.ui

import android.graphics.Paint
import android.os.SystemClock
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import ua.marsua.app.data.normalizeZero
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.floor
import kotlin.math.max

data class ChartPoint(val tsMillis: Long, val value: Double?)

data class ChartSeries(
    val name: String,
    val color: Color,
    val fill: Boolean,
    val points: List<ChartPoint>,
)

/**
 * Time-bucket min/max decimation preserving peaks, valleys, and endpoints (skipping nulls, matching Rust).
 */
fun decimatePoints(
    points: List<ChartPoint>,
    minTs: Long,
    maxTs: Long,
    maxBuckets: Int,
): List<ChartPoint> {
    val validAll = points.filter { it.value != null }
    if (validAll.size <= maxBuckets * 2 || maxBuckets <= 2 || maxTs <= minTs) return validAll
    val span = (maxTs - minTs).toDouble()
    val out = ArrayList<ChartPoint>(maxBuckets * 2 + 4)

    var curBucket = -1
    val bucketPts = ArrayList<ChartPoint>()

    fun flushBucket() {
        if (bucketPts.isEmpty()) return
        val first = bucketPts.first()
        val last = bucketPts.last()
        var minPt = first
        var maxPt = first
        for (p in bucketPts) {
            val v = p.value ?: continue
            if (v < (minPt.value ?: v)) minPt = p
            if (v > (maxPt.value ?: v)) maxPt = p
        }
        val chosen = LinkedHashSet<ChartPoint>(4)
        chosen.add(first)
        if (minPt.tsMillis <= maxPt.tsMillis) {
            chosen.add(minPt)
            chosen.add(maxPt)
        } else {
            chosen.add(maxPt)
            chosen.add(minPt)
        }
        chosen.add(last)
        out.addAll(chosen.sortedBy { it.tsMillis })
        bucketPts.clear()
    }

    for (p in validAll) {
        val frac = ((p.tsMillis - minTs).toDouble() / span).coerceIn(0.0, 1.0)
        val b = (frac * (maxBuckets - 1)).toInt()
        if (b != curBucket) {
            flushBucket()
            curBucket = b
        }
        bucketPts.add(p)
    }
    flushBucket()
    return out
}

fun findNearestPoint(
    validPoints: List<ChartPoint>,
    targetTs: Long,
    maxDeltaMs: Long? = null,
): ChartPoint? {
    if (validPoints.isEmpty()) return null
    var lo = 0
    var hi = validPoints.size - 1
    while (lo < hi) {
        val mid = (lo + hi) ushr 1
        if (validPoints[mid].tsMillis < targetTs) lo = mid + 1 else hi = mid
    }
    val best = if (lo == 0) {
        validPoints[0]
    } else {
        val prev = validPoints[lo - 1]
        val cur = validPoints[lo]
        if (abs(targetTs - prev.tsMillis) <= abs(cur.tsMillis - targetTs)) prev else cur
    }
    if (maxDeltaMs != null && abs(best.tsMillis - targetTs) > maxDeltaMs) return null
    return best
}

private const val CHART_BUCKET_PX = 2f
private const val TOOLTIP_SYNC_MAX_DELTA_MS = 2_000L

@Composable
fun TimeSeriesChart(
    series: List<ChartSeries>,
    height: Dp,
    unit: String,
    emptyText: String,
    forcedMin: Double? = null,
    forcedMax: Double? = null,
    modifier: Modifier = Modifier,
) {
    val density = LocalDensity.current
    var touchTs by remember { mutableStateOf<Long?>(null) }
    var canvasWidthPx by remember { mutableIntStateOf(0) }

    val timeFmt = remember { DateTimeFormatter.ofPattern("HH:mm", Locale.US) }
    val dateTimeShortFmt = remember { DateTimeFormatter.ofPattern("dd.MM HH:mm", Locale.US) }
    val detailTimeFmt = remember { DateTimeFormatter.ofPattern("HH:mm:ss", Locale.US) }
    val detailDateTimeFmt = remember { DateTimeFormatter.ofPattern("dd.MM HH:mm:ss", Locale.US) }

    val prepared = remember(series, canvasWidthPx, forcedMin, forcedMax) {
        var minT = Long.MAX_VALUE
        var maxT = Long.MIN_VALUE
        var minV = Double.POSITIVE_INFINITY
        var maxV = Double.NEGATIVE_INFINITY
        var totalValid = 0
        val validPerSeries = ArrayList<List<ChartPoint>>(series.size)

        for (s in series) {
            val valid = ArrayList<ChartPoint>(s.points.size)
            for (p in s.points) {
                val v = p.value ?: continue
                valid.add(p)
                totalValid++
                if (p.tsMillis < minT) minT = p.tsMillis
                if (p.tsMillis > maxT) maxT = p.tsMillis
                if (v < minV) minV = v
                if (v > maxV) maxV = v
            }
            validPerSeries.add(valid)
        }

        if (totalValid == 0 || minT == Long.MAX_VALUE) {
            null
        } else {
            val yMinRaw = forcedMin ?: run {
                if (minV >= 0.0) 0.0 else floor((minV * 1.12) / 50.0) * 50.0
            }
            val yMaxRaw = forcedMax ?: run {
                val top = max(maxV, 10.0)
                ceil((top * 1.12) / 50.0) * 50.0
            }
            val yMin = yMinRaw
            val yMax = if (yMaxRaw <= yMin) yMin + 10.0 else yMaxRaw
            val tSpan = max(1L, maxT - minT)
            val estPlotW = (canvasWidthPx - with(density) { 64.dp.toPx() }).coerceAtLeast(120f)
            val maxBuckets = (estPlotW / CHART_BUCKET_PX).toInt().coerceIn(40, 480)
            val decimated = series.map { decimatePoints(it.points, minT, maxT, maxBuckets) }
            val zone = ZoneId.systemDefault()
            val showDate = Instant.ofEpochMilli(minT).atZone(zone).toLocalDate() !=
                Instant.ofEpochMilli(maxT).atZone(zone).toLocalDate()
            PreparedChart(minT, maxT, tSpan, yMin, yMax, showDate, validPerSeries, decimated)
        }
    }

    if (prepared == null) {
        Box(
            modifier = modifier
                .fillMaxWidth()
                .height(height)
                .clip(RoundedCornerShape(10.dp))
                .background(Color(0xFF0F141F)),
            contentAlignment = Alignment.Center,
        ) {
            Text(text = emptyText, color = MarsuaColors.TextMuted, fontSize = 12.5.sp)
        }
        return
    }

    val labelPaint = remember(density) {
        Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = android.graphics.Color.rgb(156, 173, 198)
            textSize = with(density) { 10.sp.toPx() }
        }
    }

    val yLabelTexts = remember(prepared.yMin, prepared.yMax) {
        (0..4).map { i ->
            val frac = i / 4.0
            val v = prepared.yMin + (prepared.yMax - prepared.yMin) * (1.0 - frac)
            "%.0f".format(Locale.US, normalizeZero(v))
        }
    }
    val maxYLabelW = remember(yLabelTexts, density) {
        yLabelTexts.maxOfOrNull { labelPaint.measureText(it) } ?: with(density) { 28.dp.toPx() }
    }
    val padLeftPx = maxYLabelW + with(density) { 12.dp.toPx() }
    val padRightPx = with(density) { 12.dp.toPx() }
    val padTopPx = with(density) { 12.dp.toPx() }
    val padBottomPx = with(density) { 22.dp.toPx() }

    val curMinT by rememberUpdatedState(prepared.minT)
    val curSpan by rememberUpdatedState(prepared.tSpan)
    val curPadLeft by rememberUpdatedState(padLeftPx)
    val curPadRight by rememberUpdatedState(padRightPx)

    val zone = ZoneId.systemDefault()
    val axisFmt = if (prepared.showDate) dateTimeShortFmt else timeFmt
    val tipFmt = if (prepared.showDate) detailDateTimeFmt else detailTimeFmt

    val activeTs = touchTs
    val anchorTs = remember(activeTs, prepared) {
        if (activeTs == null) return@remember null
        var bestTs: Long? = null
        var bestDist = Long.MAX_VALUE
        for (valid in prepared.validPerSeries) {
            val pt = findNearestPoint(valid, activeTs) ?: continue
            val d = abs(pt.tsMillis - activeTs)
            if (d < bestDist) {
                bestDist = d
                bestTs = pt.tsMillis
            }
        }
        bestTs ?: activeTs
    }

    Column(modifier = modifier.fillMaxWidth()) {
        // Reserve constant height so Canvas never jumps when scrubbing starts/ends.
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(18.dp),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (anchorTs != null) {
                Text(
                    text = Instant.ofEpochMilli(anchorTs).atZone(zone).format(tipFmt),
                    color = MarsuaColors.TextMuted,
                    fontSize = 11.sp,
                )
                series.forEachIndexed { idx, s ->
                    val nearest = findNearestPoint(prepared.validPerSeries[idx], anchorTs, TOOLTIP_SYNC_MAX_DELTA_MS)
                    val valStr = nearest?.value?.let {
                        val shown = if (unit == "%") it else normalizeZero(it)
                        val num = "%.0f".format(Locale.US, shown)
                        if (unit == "%") "$num%" else "$num $unit"
                    } ?: "—"
                    Text(
                        text = "${s.name}: $valStr",
                        color = s.color,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.SemiBold,
                    )
                }
            }
        }

        Canvas(
            modifier = Modifier
                .fillMaxWidth()
                .height(height)
                .clip(RoundedCornerShape(10.dp))
                .background(Color(0xFF0F141F))
                .onSizeChanged { sz ->
                    if (abs(sz.width - canvasWidthPx) > 16) canvasWidthPx = sz.width
                }
                .pointerInput(Unit) {
                    awaitEachGesture {
                        try {
                            val down = awaitFirstDown(requireUnconsumed = false)
                            val touchSlop = viewConfiguration.touchSlop
                            val longPressMs = viewConfiguration.longPressTimeoutMillis
                            val downTimeMs = SystemClock.elapsedRealtime()
                            var lockedScrub = false
                            fun updateX(x: Float) {
                                val plotW = (size.width - curPadLeft - curPadRight).coerceAtLeast(1f)
                                val frac = ((x - curPadLeft) / plotW).coerceIn(0f, 1f)
                                touchTs = curMinT + (frac * curSpan).toLong()
                            }
                            while (true) {
                                val event = if (!lockedScrub) {
                                    val rem = (longPressMs - (SystemClock.elapsedRealtime() - downTimeMs)).coerceAtLeast(1L)
                                    val timed = withTimeoutOrNull(rem) { awaitPointerEvent() }
                                    if (timed != null) {
                                        timed
                                    } else {
                                        lockedScrub = true
                                        updateX(down.position.x)
                                        awaitPointerEvent()
                                    }
                                } else {
                                    awaitPointerEvent()
                                }
                                val change = event.changes.firstOrNull { it.id == down.id } ?: break
                                if (!change.pressed || change.isConsumed) break
                                val dx = abs(change.position.x - down.position.x)
                                val dy = abs(change.position.y - down.position.y)
                                if (!lockedScrub) {
                                    if (dy > touchSlop && dy > dx) break // yield vertical scroll to parent
                                    if (dx > touchSlop && dx >= dy) lockedScrub = true
                                }
                                if (lockedScrub) {
                                    change.consume()
                                    updateX(change.position.x)
                                }
                            }
                        } finally {
                            touchTs = null
                        }
                    }
                },
        ) {
            val plotLeft = padLeftPx
            val plotRight = (size.width - padRightPx).coerceAtLeast(plotLeft + 1f)
            val plotTop = padTopPx
            val plotBottom = (size.height - padBottomPx).coerceAtLeast(plotTop + 1f)
            val plotW = plotRight - plotLeft
            val plotH = plotBottom - plotTop

            fun mapX(ts: Long): Float = plotLeft + ((ts - prepared.minT).toFloat() / prepared.tSpan.toFloat()) * plotW
            fun mapY(v: Double): Float {
                val frac = ((v - prepared.yMin) / (prepared.yMax - prepared.yMin)).coerceIn(0.0, 1.0).toFloat()
                return plotBottom - frac * plotH
            }

            // Grid lines + Y labels
            val dash = PathEffect.dashPathEffect(floatArrayOf(6f, 6f), 0f)
            for (i in 0..4) {
                val frac = i / 4f
                val y = plotTop + plotH * frac
                drawLine(
                    color = MarsuaColors.BorderSubtle.copy(alpha = 0.55f),
                    start = Offset(plotLeft, y),
                    end = Offset(plotRight, y),
                    strokeWidth = 1f,
                    pathEffect = dash,
                )
                labelPaint.textAlign = Paint.Align.RIGHT
                drawContext.canvas.nativeCanvas.drawText(
                    yLabelTexts[i],
                    plotLeft - 6.dp.toPx(),
                    y + 3.5.dp.toPx(),
                    labelPaint,
                )
            }

            // Zero baseline if range spans negative and positive
            if (prepared.yMin < 0.0 && prepared.yMax > 0.0) {
                val y0 = mapY(0.0)
                drawLine(
                    color = MarsuaColors.TextMuted.copy(alpha = 0.45f),
                    start = Offset(plotLeft, y0),
                    end = Offset(plotRight, y0),
                    strokeWidth = 1.5f,
                )
            }

            // X labels (start, mid, end)
            val xLabelY = size.height - 6.dp.toPx()
            labelPaint.textAlign = Paint.Align.LEFT
            drawContext.canvas.nativeCanvas.drawText(
                Instant.ofEpochMilli(prepared.minT).atZone(zone).format(axisFmt),
                plotLeft,
                xLabelY,
                labelPaint,
            )
            if (prepared.maxT > prepared.minT + 60_000L) {
                labelPaint.textAlign = Paint.Align.CENTER
                drawContext.canvas.nativeCanvas.drawText(
                    Instant.ofEpochMilli(prepared.minT + prepared.tSpan / 2L).atZone(zone).format(axisFmt),
                    plotLeft + plotW / 2f,
                    xLabelY,
                    labelPaint,
                )
            }
            labelPaint.textAlign = Paint.Align.RIGHT
            drawContext.canvas.nativeCanvas.drawText(
                Instant.ofEpochMilli(prepared.maxT).atZone(zone).format(axisFmt),
                plotRight,
                xLabelY,
                labelPaint,
            )

            // Series lines, fills, and single-point dots
            val baselineY = mapY(if (prepared.yMin < 0.0 && prepared.yMax > 0.0) 0.0 else prepared.yMin)
            val strokeStyle = Stroke(
                width = 2.dp.toPx(),
                cap = StrokeCap.Round,
                join = StrokeJoin.Round,
            )
            series.forEachIndexed { idx, s ->
                val pts = prepared.decimated[idx]
                val linePath = Path()
                val fillPath = Path()
                var segCount = 0
                var lastPtOffset = Offset.Zero
                var firstX = 0f
                var lastX = 0f

                fun flushSegment() {
                    if (segCount == 1) {
                        drawCircle(color = s.color, radius = 3.dp.toPx(), center = lastPtOffset)
                    } else if (segCount > 1) {
                        if (s.fill) {
                            fillPath.lineTo(lastX, baselineY)
                            fillPath.lineTo(firstX, baselineY)
                            fillPath.close()
                            drawPath(
                                path = fillPath,
                                brush = Brush.verticalGradient(
                                    colors = listOf(
                                        s.color.copy(alpha = 0.24f),
                                        s.color.copy(alpha = 0.02f),
                                    ),
                                    startY = plotTop,
                                    endY = plotBottom,
                                ),
                            )
                        }
                        drawPath(path = linePath, color = s.color, style = strokeStyle)
                    }
                    linePath.reset()
                    fillPath.reset()
                    segCount = 0
                }

                for (p in pts) {
                    val v = p.value ?: continue
                    val x = mapX(p.tsMillis)
                    val y = mapY(v)
                    if (segCount == 0) {
                        linePath.moveTo(x, y)
                        fillPath.moveTo(x, baselineY)
                        fillPath.lineTo(x, y)
                        firstX = x
                    } else {
                        linePath.lineTo(x, y)
                        fillPath.lineTo(x, y)
                    }
                    lastX = x
                    lastPtOffset = Offset(x, y)
                    segCount++
                }
                flushSegment()
            }

            // Touch crosshair & dots
            if (anchorTs != null) {
                val cx = mapX(anchorTs.coerceIn(prepared.minT, prepared.maxT))
                drawLine(
                    color = MarsuaColors.TextPrimary.copy(alpha = 0.45f),
                    start = Offset(cx, plotTop),
                    end = Offset(cx, plotBottom),
                    strokeWidth = 1.dp.toPx(),
                    pathEffect = dash,
                )
                series.forEachIndexed { idx, s ->
                    val pt = findNearestPoint(prepared.validPerSeries[idx], anchorTs, TOOLTIP_SYNC_MAX_DELTA_MS)
                        ?: return@forEachIndexed
                    val v = pt.value ?: return@forEachIndexed
                    val px = mapX(pt.tsMillis)
                    val py = mapY(v)
                    drawCircle(color = Color(0xFF0F141F), radius = 5.dp.toPx(), center = Offset(px, py))
                    drawCircle(color = s.color, radius = 3.5.dp.toPx(), center = Offset(px, py))
                }
            }
        }
    }
}

private class PreparedChart(
    val minT: Long,
    val maxT: Long,
    val tSpan: Long,
    val yMin: Double,
    val yMax: Double,
    val showDate: Boolean,
    val validPerSeries: List<List<ChartPoint>>,
    val decimated: List<List<ChartPoint>>,
)
