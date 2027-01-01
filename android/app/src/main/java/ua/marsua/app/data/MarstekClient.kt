package ua.marsua.app.data

import org.json.JSONObject
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetAddress
import java.net.SocketTimeoutException
import java.util.concurrent.atomic.AtomicLong

/**
 * Shared ephemeral UDP socket JSON-RPC client for Marstek Venus E GEN 3.0.
 * Never binds port 30000 and enforces 750 ms inter-call spacing.
 * Thread-safe close(): closing the socket immediately unblocks any pending receive().
 */
class MarstekClient(
    private val monotonicMs: () -> Long = { System.nanoTime() / 1_000_000L },
) {
    @Volatile
    private var socket: DatagramSocket? = null
    private val reqId = AtomicLong(1L)
    @Volatile
    private var lastRpcAtMonoMs: Long = 0L
    @Volatile
    private var consecutiveTimeouts: Int = 0
    private val socketLock = Any()

    data class RpcResponse(val json: JSONObject, val latencyMs: Long)

    private fun ensureSocket(): DatagramSocket {
        synchronized(socketLock) {
            val existing = socket
            if (existing != null && !existing.isClosed) return existing
            val created = DatagramSocket(0)
            socket = created
            return created
        }
    }

    fun close() {
        synchronized(socketLock) {
            val s = socket
            socket = null
            lastRpcAtMonoMs = 0L
            consecutiveTimeouts = 0
            runCatching { s?.close() }
        }
    }

    private fun drainStale(s: DatagramSocket) {
        runCatching {
            val prevTimeout = s.soTimeout
            s.soTimeout = 1
            val buf = ByteArray(4096)
            val pkt = DatagramPacket(buf, buf.size)
            for (i in 0 until 64) {
                try {
                    s.receive(pkt)
                } catch (_: SocketTimeoutException) {
                    break
                } catch (_: Exception) {
                    break
                }
            }
            s.soTimeout = prevTimeout
        }
    }

    fun call(
        ip: String,
        port: Int,
        timeoutMs: Long,
        method: String,
        params: JSONObject,
        isStopped: () -> Boolean = { false },
    ): Result<RpcResponse> {
        if (isStopped()) return Result.failure(InterruptedException("stopped"))

        val id = reqId.getAndIncrement()
        val payload = JSONObject()
            .put("id", id)
            .put("method", method)
            .put("params", params)
        val bytes = payload.toString().toByteArray(Charsets.UTF_8)
        val effectiveTimeout = timeoutMs.coerceAtLeast(500L)

        val sinceLast = monotonicMs() - lastRpcAtMonoMs
        if (lastRpcAtMonoMs > 0L && sinceLast in 0 until INTER_CALL_DELAY_MS) {
            try {
                Thread.sleep(INTER_CALL_DELAY_MS - sinceLast)
            } catch (_: InterruptedException) {
                Thread.currentThread().interrupt()
                return Result.failure(InterruptedException("interrupted"))
            }
        }
        if (isStopped()) return Result.failure(InterruptedException("stopped"))

        val s = try {
            ensureSocket()
        } catch (e: Exception) {
            return Result.failure(Exception("UDP bind: ${e.message ?: e.javaClass.simpleName}"))
        }

        drainStale(s)

        val host = ip.trim()
        val startedMono = monotonicMs()
        val deadlineMono = startedMono + effectiveTimeout

        val targetAddr = try {
            val addr = InetAddress.getByName(host)
            val sendPkt = DatagramPacket(bytes, bytes.size, addr, port)
            s.send(sendPkt)
            addr
        } catch (e: Exception) {
            close()
            if (isStopped()) return Result.failure(InterruptedException("stopped"))
            return Result.failure(Exception("send $host:$port: ${e.message ?: e.javaClass.simpleName}"))
        }

        try {
            val buf = ByteArray(8192)
            while (true) {
                if (isStopped()) return Result.failure(InterruptedException("stopped"))
                val rem = deadlineMono - monotonicMs()
                if (rem <= 0L) {
                    onTimeout()
                    return Result.failure(Exception("recv ($method): response timeout"))
                }
                val recvPkt = DatagramPacket(buf, buf.size)
                try {
                    s.soTimeout = rem.coerceIn(1L, Int.MAX_VALUE.toLong()).toInt()
                    s.receive(recvPkt)
                } catch (_: SocketTimeoutException) {
                    onTimeout()
                    return Result.failure(Exception("recv ($method): response timeout"))
                } catch (e: Exception) {
                    close()
                    if (isStopped()) return Result.failure(InterruptedException("stopped"))
                    return Result.failure(Exception("recv ($method): ${e.message ?: e.javaClass.simpleName}"))
                }

                // Ignore packets from unexpected hosts (unless sending to wildcard/broadcast).
                if (!targetAddr.isAnyLocalAddress &&
                    recvPkt.address != null &&
                    recvPkt.address != targetAddr &&
                    !(targetAddr.isSiteLocalAddress && targetAddr.hostAddress?.endsWith(".255") == true)
                ) {
                    continue
                }

                val text = String(recvPkt.data, recvPkt.offset, recvPkt.length, Charsets.UTF_8)
                val obj = runCatching { JSONObject(text) }.getOrNull() ?: continue
                if (obj.has("id") && !obj.isNull("id")) {
                    val respId = obj.optLong("id", -1L)
                    if (respId != id) continue
                }
                consecutiveTimeouts = 0
                val ms = (monotonicMs() - startedMono).coerceAtLeast(0L)
                return Result.success(RpcResponse(obj, ms))
            }
        } finally {
            lastRpcAtMonoMs = monotonicMs()
        }
    }

    private fun onTimeout() {
        synchronized(socketLock) {
            consecutiveTimeouts += 1
            if (consecutiveTimeouts >= 2) {
                // Recreate socket after repeated timeouts (e.g., Wi-Fi roam or router reboot).
                close()
            }
        }
    }
}
