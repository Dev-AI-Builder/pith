package org.pith.android

import org.json.JSONArray
import org.json.JSONObject
import java.io.BufferedOutputStream
import java.io.BufferedReader
import java.io.InputStreamReader
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.UUID
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger

/**
 * Embedded LAN-only OpenAI-compatible HTTP/SSE server for Pith Android.
 * Enforces strict loopback / RFC1918 / ULA binding, peer IP validation,
 * forwarding-header rejection, mandatory pith_live_ API keys on LAN, and RPM limits.
 */
object PithLocalServer {
    private val running = AtomicBoolean(false)
    private val executor = Executors.newCachedThreadPool()
    private val activeConnections = AtomicInteger(0)

    @Volatile private var serverSocket: ServerSocket? = null
    @Volatile var boundHost: String = PithPolicy.DEFAULT_HOST
        private set
    @Volatile var boundPort: Int = PithPolicy.DEFAULT_PORT
        private set
    @Volatile var lanMode: Boolean = false
        private set
    @Volatile var startedAtMs: Long = 0L
        private set
    @Volatile var lastError: String? = null
        private set

    fun isRunning(): Boolean = running.get()
    fun activeConns(): Int = activeConnections.get()
    fun baseUrl(): String = "http://$boundHost:$boundPort/v1"

    fun start(host: String, port: Int, allowLan: Boolean): Result<Unit> {
        val valid = PithPolicy.validateBind(host, port, allowLan)
        if (valid.isFailure) {
            val msg = valid.exceptionOrNull()?.message ?: "Invalid bind configuration"
            lastError = msg
            PithStore.addLog("ERROR", "Server bind blocked: $msg")
            return valid
        }
        stop()

        return runCatching {
            val inet = InetAddress.getByName(host)
            val ss = ServerSocket(port, 32, inet)
            serverSocket = ss
            boundHost = host
            boundPort = port
            lanMode = allowLan
            startedAtMs = System.currentTimeMillis()
            lastError = null
            running.set(true)
            PithStore.addLog("INFO", "API server listening on http://$host:$port/v1 (lan=$allowLan, lan_only=true)")

            executor.execute {
                while (running.get()) {
                    try {
                        val sock = ss.accept()
                        executor.execute { handleSocket(sock) }
                    } catch (_: Exception) {
                        if (running.get()) PithStore.addLog("WARN", "Server socket accept interrupted")
                    }
                }
            }
        }.onFailure { err ->
            lastError = err.message
            PithStore.addLog("ERROR", "Server start failed: ${err.message}")
        }
    }

    fun stop() {
        running.set(false)
        runCatching { serverSocket?.close() }
        serverSocket = null
        startedAtMs = 0L
    }

    private fun handleSocket(socket: Socket) {
        activeConnections.incrementAndGet()
        val started = System.currentTimeMillis()
        try {
            socket.soTimeout = 120_000
            if (!PithPolicy.isAllowedPeer(socket.inetAddress, lanMode)) {
                PithStore.addLog("WARN", "Blocked non-LAN peer: ${socket.inetAddress.hostAddress}")
                writeJson(socket, 403, errorJson("public_network_forbidden", "Non-LAN peer blocked by LAN-only policy", "permission_error"))
                return
            }

            val reader = BufferedReader(InputStreamReader(socket.getInputStream(), Charsets.UTF_8))
            val requestLine = reader.readLine() ?: return
            val parts = requestLine.split(' ')
            if (parts.size < 2) return
            val method = parts[0].uppercase()
            val path = parts[1].substringBefore('?')

            val headers = mutableMapOf<String, String>()
            var contentLength = 0
            while (true) {
                val line = reader.readLine() ?: break
                if (line.isEmpty()) break
                val colon = line.indexOf(':')
                if (colon > 0) {
                    val k = line.substring(0, colon).trim().lowercase()
                    val v = line.substring(colon + 1).trim()
                    headers[k] = v
                    if (k == "content-length") contentLength = v.toIntOrNull() ?: 0
                }
            }

            // Anti-reverse-proxy exposure guard
            for (h in listOf("x-forwarded-for", "x-real-ip", "cf-connecting-ip", "forwarded")) {
                val hv = headers[h]
                if (hv != null && !PithPolicy.validateForwardedHeader(hv, lanMode)) {
                    PithStore.addLog("WARN", "Blocked request with public forwarding header '$h'")
                    writeJson(socket, 403, errorJson("public_network_forbidden", "Proxied non-LAN IP blocked", "permission_error"))
                    return
                }
            }

            if (contentLength > 4 * 1024 * 1024) {
                writeJson(socket, 413, errorJson("invalid_request", "Payload exceeds 4 MiB limit", "invalid_request_error"))
                return
            }

            val bodyBuf = CharArray(contentLength)
            var readTotal = 0
            while (readTotal < contentLength) {
                val n = reader.read(bodyBuf, readTotal, contentLength - readTotal)
                if (n <= 0) break
                readTotal += n
            }
            val body = String(bodyBuf, 0, readTotal)

            if (method == "GET" && path == "/health") {
                writeJson(socket, 200, JSONObject().put("status", "ok").toString())
                return
            }

            val requiredScope = if (path == "/v1/models") "models:read" else "inference"
            val isLoopback = socket.inetAddress.isLoopbackAddress
            val authHeader = headers["authorization"]
            val bearer = authHeader?.let {
                if (it.startsWith("Bearer ", ignoreCase = true)) it.substring(7).trim() else null
            }

            if (bearer != null) {
                val authRes = PithStore.verifyBearer(bearer, requiredScope)
                if (authRes.isFailure) {
                    val ex = authRes.exceptionOrNull()
                    val status = if (ex is IllegalStateException) 429 else 401
                    val code = if (status == 429) "rate_limited" else "unauthorized"
                    writeJson(socket, status, errorJson(code, ex?.message ?: "Unauthorized", "authentication_error"))
                    return
                }
            } else if (lanMode && !isLoopback) {
                writeJson(socket, 401, errorJson("unauthorized", "Bearer pith_live_ API key required on LAN", "authentication_error"))
                return
            }

            when {
                method == "GET" && path == "/v1/models" -> {
                    val arr = JSONArray()
                    PithStore.models.forEach { m ->
                        arr.put(JSONObject().apply {
                            put("id", m.name)
                            put("object", "model")
                            put("created", 0)
                            put("owned_by", "local")
                        })
                    }
                    writeJson(socket, 200, JSONObject().put("object", "list").put("data", arr).toString())
                }
                method == "POST" && (path == "/v1/chat/completions" || path == "/v1/completions") -> {
                    handleCompletion(socket, body, path == "/v1/completions", started)
                }
                else -> {
                    writeJson(socket, 404, errorJson("not_found", "Endpoint not implemented: $method $path", "invalid_request_error"))
                }
            }
        } catch (e: Exception) {
            PithStore.addLog("ERROR", "HTTP handler error: ${e.message}")
        } finally {
            runCatching { socket.close() }
            activeConnections.decrementAndGet()
        }
    }

    private fun handleCompletion(socket: Socket, body: String, isLegacyText: Boolean, started: Long) {
        PithStore.totalRequests++
        val req = runCatching { JSONObject(body) }.getOrElse {
            PithStore.failedRequests++
            writeJson(socket, 400, errorJson("invalid_request", "Invalid JSON payload", "invalid_request_error"))
            return
        }

        if (!LlamaNativeBridge.isAvailable() || LlamaNativeBridge.loadedModelId == null) {
            PithStore.failedRequests++
            writeJson(socket, 404, errorJson("model_not_found", LlamaNativeBridge.getLastError(), "not_found_error"))
            return
        }

        val modelName = req.optString("model", LlamaNativeBridge.loadedModelName ?: "local")
        val stream = req.optBoolean("stream", false)
        val maxTokens = req.optInt("max_tokens", PithStore.settings.maxTokens).coerceIn(1, 4096)
        val temperature = req.optDouble("temperature", PithStore.settings.temperature.toDouble()).toFloat()
        val topP = req.optDouble("top_p", 0.9).toFloat()

        val renderedPrompt = if (isLegacyText) {
            req.optString("prompt", "")
        } else {
            val msgs = req.optJSONArray("messages") ?: JSONArray()
            renderChatMl(msgs)
        }

        val cid = "chatcmpl-${UUID.randomUUID()}"
        val created = System.currentTimeMillis() / 1000L

        if (stream) {
            val out = BufferedOutputStream(socket.getOutputStream())
            val hdr = "HTTP/1.1 200 OK\r\n" +
                "Content-Type: text/event-stream\r\n" +
                "Cache-Control: no-cache\r\n" +
                "X-Pith-Lan-Only: true\r\n" +
                "X-Content-Type-Options: nosniff\r\n" +
                "Connection: close\r\n\r\n"
            out.write(hdr.toByteArray(Charsets.UTF_8))
            out.flush()

            var firstTok = false
            var count = 0
            val resCount = LlamaNativeBridge.generateStream(renderedPrompt, maxTokens, temperature, topP) { piece ->
                if (!firstTok) {
                    firstTok = true
                    PithStore.lastTtftMs = System.currentTimeMillis() - started
                }
                count++
                val chunk = JSONObject().apply {
                    put("id", cid); put("object", "chat.completion.chunk")
                    put("created", created); put("model", modelName)
                    put("choices", JSONArray().put(JSONObject().apply {
                        put("index", 0)
                        put("delta", JSONObject().put("content", piece))
                        put("finish_reason", JSONObject.NULL)
                    }))
                }
                runCatching {
                    out.write("data: $chunk\n\n".toByteArray(Charsets.UTF_8))
                    out.flush()
                    true
                }.getOrDefault(false)
            }
            if (resCount < 0) {
                PithStore.failedRequests++
                val err = errorJson("inference_failed", LlamaNativeBridge.getLastError(), "server_error")
                runCatching { out.write("data: $err\n\n".toByteArray(Charsets.UTF_8)) }
            }
            runCatching {
                out.write("data: [DONE]\n\n".toByteArray(Charsets.UTF_8))
                out.flush()
            }
            val elapsedSec = ((System.currentTimeMillis() - started) / 1000.0).coerceAtLeast(0.05)
            PithStore.lastTps = (count / elapsedSec).toFloat()
            PithStore.totalTokens += count
            PithStore.addLog("INFO", "SSE /v1/chat/completions completed ($count tokens)")
        } else {
            val sb = StringBuilder()
            var firstTok = false
            var count = 0
            val resCount = LlamaNativeBridge.generateStream(renderedPrompt, maxTokens, temperature, topP) { piece ->
                if (!firstTok) {
                    firstTok = true
                    PithStore.lastTtftMs = System.currentTimeMillis() - started
                }
                count++
                sb.append(piece)
                true
            }
            if (resCount < 0) {
                PithStore.failedRequests++
                writeJson(socket, 500, errorJson("inference_failed", LlamaNativeBridge.getLastError(), "server_error"))
                return
            }
            val elapsedSec = ((System.currentTimeMillis() - started) / 1000.0).coerceAtLeast(0.05)
            PithStore.lastTps = (count / elapsedSec).toFloat()
            PithStore.totalTokens += count

            val resp = JSONObject().apply {
                put("id", cid); put("object", "chat.completion")
                put("created", created); put("model", modelName)
                put("choices", JSONArray().put(JSONObject().apply {
                    put("index", 0)
                    put("message", JSONObject().put("role", "assistant").put("content", sb.toString()))
                    put("finish_reason", "stop")
                }))
                put("usage", JSONObject().apply {
                    put("prompt_tokens", (renderedPrompt.length / 4).coerceAtLeast(1))
                    put("completion_tokens", count)
                    put("total_tokens", (renderedPrompt.length / 4).coerceAtLeast(1) + count)
                })
            }
            writeJson(socket, 200, resp.toString())
        }
    }

    fun renderChatMl(messages: JSONArray): String {
        val sb = StringBuilder()
        for (i in 0 until messages.length()) {
            val m = messages.optJSONObject(i) ?: continue
            sb.append("<|im_start|>").append(m.optString("role", "user")).append('\n')
            sb.append(m.optString("content", "")).append("\n<|im_end|>\n")
        }
        sb.append("<|im_start|>assistant\n")
        return sb.toString()
    }

    private fun errorJson(code: String, message: String, type: String): String =
        JSONObject().put("error", JSONObject().apply {
            put("message", PithPolicy.scrubSecrets(message))
            put("type", type)
            put("code", code)
        }).toString()

    private fun writeJson(socket: Socket, status: Int, json: String) {
        val reason = when (status) {
            200 -> "OK"; 400 -> "Bad Request"; 401 -> "Unauthorized"
            403 -> "Forbidden"; 404 -> "Not Found"; 413 -> "Payload Too Large"
            429 -> "Too Many Requests"; else -> "Error"
        }
        val bytes = json.toByteArray(Charsets.UTF_8)
        val out = BufferedOutputStream(socket.getOutputStream())
        val hdr = "HTTP/1.1 $status $reason\r\n" +
            "Content-Type: application/json\r\n" +
            "Content-Length: ${bytes.size}\r\n" +
            "X-Pith-Lan-Only: true\r\n" +
            "X-Content-Type-Options: nosniff\r\n" +
            "Connection: close\r\n\r\n"
        out.write(hdr.toByteArray(Charsets.UTF_8))
        out.write(bytes)
        out.flush()
    }
}
