package ua.marsua.app.data

import org.json.JSONObject
import java.io.BufferedInputStream
import java.io.OutputStreamWriter
import java.net.HttpURLConnection
import java.net.URL
import java.util.TreeMap

data class BridgeStateResponse(
    val serverTsMillis: Long,
    val pollIntervalSecs: Long,
    val endpointIp: String,
    val endpointPort: Int,
    val pendingMode: String?,
    val modeFeedback: ModeFeedback?,
    val snapshot: Snapshot,
) {
    fun isFresh(): Boolean {
        val snapTs = snapshot.tsMillis ?: return true // PC just started and hasn't finished its first poll yet.
        val maxAgeMs = maxOf(2L * pollIntervalSecs.coerceAtLeast(5L) * 1000L + 15_000L, 45_000L)
        val ageMs = serverTsMillis - snapTs
        return ageMs <= maxAgeMs
    }
}

class BridgeHttpException(val code: Int, message: String) : Exception(message)

class BridgeClient(
    private val connectTimeoutMs: Int = 1000,
    private val readTimeoutMs: Int = 1500,
    private val fullHistoryReadTimeoutMs: Int = 5000,
) {
    private fun baseUrl(host: String, port: Int): String =
        "http://${normalizeBridgeHost(host)}:${port.coerceIn(1, 65535)}"

    private fun openConnection(
        url: String,
        method: String,
        token: String,
        overrideReadTimeoutMs: Int = readTimeoutMs,
    ): HttpURLConnection {
        val conn = (URL(url).openConnection() as HttpURLConnection).apply {
            requestMethod = method
            connectTimeout = connectTimeoutMs
            readTimeout = overrideReadTimeoutMs
            useCaches = false
            setRequestProperty("Accept", "application/json")
            val trimmed = token.trim()
            if (trimmed.isNotEmpty()) {
                setRequestProperty("X-Marsua-Token", trimmed)
            }
        }
        return conn
    }

    private fun readBody(conn: HttpURLConnection): String {
        val stream = if (conn.responseCode in 200..299) conn.inputStream else conn.errorStream
        return stream?.use { BufferedInputStream(it).readBytes().toString(Charsets.UTF_8) } ?: ""
    }

    fun fetchState(host: String, port: Int, token: String): Result<BridgeStateResponse> = runCatching {
        val conn = openConnection("${baseUrl(host, port)}/state", "GET", token)
        try {
            val code = conn.responseCode
            val text = readBody(conn)
            if (code != 200) {
                throw BridgeHttpException(code, "Bridge /state HTTP $code")
            }
            parseBridgeState(JSONObject(text))
        } finally {
            conn.disconnect()
        }
    }

    fun fetchHistory(
        host: String,
        port: Int,
        token: String,
        sinceTsMillis: Long?,
    ): Result<List<HistorySample>> = runCatching {
        val suffix = if (sinceTsMillis != null) "?since=$sinceTsMillis" else ""
        val timeout = if (sinceTsMillis == null) fullHistoryReadTimeoutMs else readTimeoutMs
        val conn = openConnection("${baseUrl(host, port)}/history$suffix", "GET", token, timeout)
        try {
            val code = conn.responseCode
            val text = readBody(conn)
            if (code != 200) {
                throw BridgeHttpException(code, "Bridge /history HTTP $code")
            }
            parseBridgeHistory(JSONObject(text))
        } finally {
            conn.disconnect()
        }
    }

    fun postRefresh(host: String, port: Int, token: String): Result<Unit> = runCatching {
        val conn = openConnection("${baseUrl(host, port)}/refresh", "POST", token).apply {
            doOutput = true
            setFixedLengthStreamingMode(0)
        }
        try {
            conn.outputStream.use { /* empty body */ }
            val code = conn.responseCode
            readBody(conn)
            if (code !in 200..299) {
                throw BridgeHttpException(code, "Bridge /refresh HTTP $code")
            }
        } finally {
            conn.disconnect()
        }
    }

    fun postMode(
        host: String,
        port: Int,
        token: String,
        mode: String,
        passivePower: Long?,
        passiveCdTime: Long?,
    ): Result<Unit> = runCatching {
        val payload = JSONObject().put("mode", mode).apply {
            passivePower?.let { put("passive_power", it) }
            passiveCdTime?.let { put("passive_cd_time", it) }
        }
        val bytes = payload.toString().toByteArray(Charsets.UTF_8)
        val conn = openConnection("${baseUrl(host, port)}/mode", "POST", token).apply {
            doOutput = true
            setRequestProperty("Content-Type", "application/json; charset=utf-8")
            setFixedLengthStreamingMode(bytes.size)
        }
        try {
            OutputStreamWriter(conn.outputStream, Charsets.UTF_8).use { it.write(payload.toString()) }
            val code = conn.responseCode
            val text = readBody(conn)
            if (code !in 200..299) {
                throw BridgeHttpException(code, "Bridge /mode HTTP $code: $text")
            }
        } finally {
            conn.disconnect()
        }
    }
}

internal fun parseBridgeState(obj: JSONObject): BridgeStateResponse {
    val serverTsMillis = obj.optLong("server_ts_millis", System.currentTimeMillis())
    val pollIntervalSecs = obj.optLong("poll_interval_secs", 15L).coerceAtLeast(5L)
    val endpointIp = obj.optString("endpoint_ip", "")
    val endpointPort = obj.optInt("endpoint_port", 30000)
    val pendingMode = obj.optStringOrNull("pending_mode")
    val fbObj = obj.optJSONObject("mode_feedback")
    val modeFeedback = fbObj?.let { parseBridgeFeedback(it) }

    val snapObj = obj.optJSONObject("snapshot") ?: JSONObject()
    val rawMap = TreeMap<String, String>()
    val rawObj = snapObj.optJSONObject("raw_json")
    if (rawObj != null) {
        val keys = rawObj.keys()
        while (keys.hasNext()) {
            val k = keys.next()
            val v = rawObj.optString(k, "")
            rawMap[k] = v
        }
    }
    val snap = Snapshot(
        tsMillis = snapObj.optLongOrNull("ts_millis"),
        lastOkTsMillis = snapObj.optLongOrNull("last_ok_ts_millis"),
        latencyMs = snapObj.optLongOrNull("latency_ms"),
        online = snapObj.optBoolean("online", false),
        isLikelyBypass = snapObj.optBoolean("is_likely_bypass", false),
        lastError = snapObj.optStringOrNull("last_error"),
        device = snapObj.optJSONObject("device")?.let { parseDevice(it) },
        mode = snapObj.optJSONObject("mode")?.let { parseMode(it) },
        bat = snapObj.optJSONObject("bat")?.let { parseBat(it) },
        es = snapObj.optJSONObject("es")?.let { parseEs(it) },
        rawJson = rawMap,
    )
    return BridgeStateResponse(
        serverTsMillis = serverTsMillis,
        pollIntervalSecs = pollIntervalSecs,
        endpointIp = endpointIp,
        endpointPort = endpointPort,
        pendingMode = pendingMode,
        modeFeedback = modeFeedback,
        snapshot = snap,
    )
}

internal fun parseBridgeFeedback(obj: JSONObject): ModeFeedback? = when (obj.optString("kind", "")) {
    "accepted" -> ModeFeedback.Accepted(obj.optString("mode", ""))
    "rejected" -> ModeFeedback.Rejected(obj.optString("mode", ""), obj.optString("err", ""))
    "send_failed" -> ModeFeedback.SendFailed(obj.optString("err", ""))
    "confirmed" -> ModeFeedback.Confirmed(obj.optString("mode", ""))
    "unconfirmed" -> ModeFeedback.Unconfirmed(
        got = obj.optStringOrNull("got"),
        online = obj.optBoolean("online", false),
    )
    else -> null
}

internal fun parseBridgeHistory(obj: JSONObject): List<HistorySample> {
    val arr = obj.optJSONArray("samples") ?: return emptyList()
    val out = ArrayList<HistorySample>(arr.length())
    for (i in 0 until arr.length()) {
        val item = arr.optJSONObject(i) ?: continue
        val tsMillis = item.optLongOrNull("ts_millis") ?: continue
        out.add(
            HistorySample(
                tsMillis = tsMillis,
                soc = item.optDoubleOrNull("soc"),
                capacityWh = item.optDoubleOrNull("capacity_wh"),
                tempC = item.optDoubleOrNull("temp_c"),
                offgridW = item.optDoubleOrNull("offgrid_w"),
                ongridW = item.optDoubleOrNull("ongrid_w"),
                pvW = item.optDoubleOrNull("pv_w"),
                mode = item.optStringOrNull("mode"),
                soh = item.optDoubleOrNull("soh"),
                backupOutputEnergy = item.optDoubleOrNull("backup_output_energy"),
                batTotalOutputEnergy = item.optDoubleOrNull("bat_total_output_energy"),
                bypass = item.optBooleanOrNull("bypass"),
            ),
        )
    }
    return out
}
