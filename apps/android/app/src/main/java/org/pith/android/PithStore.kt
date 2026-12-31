package org.pith.android

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject
import java.security.MessageDigest
import java.security.SecureRandom
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.TimeZone
import java.util.UUID
import java.util.concurrent.CopyOnWriteArrayList

data class StoredModel(
    val id: String,
    val name: String,
    val filePath: String,
    val sizeBytes: Long,
    val architecture: String?,
    val quantization: String?,
    val contextLength: Int?,
    val sha256: String?
)

data class StoredApiKey(
    val id: String,
    val name: String,
    val prefix: String,
    val keyHash: String,
    val scopes: List<String>,
    val rpmLimit: Int?,
    val revoked: Boolean,
    val totalRequests: Long,
    val totalTokens: Long,
    val createdAt: String
)

data class LogEntry(
    val timestamp: String,
    val level: String,
    val message: String
)

data class AppSettings(
    val darkTheme: Boolean = true,
    val remoteMode: Boolean = false,
    val remoteBaseUrl: String = "http://192.168.1.20:1234",
    val remoteApiKey: String = "",
    val bindHost: String = PithPolicy.DEFAULT_HOST,
    val port: Int = PithPolicy.DEFAULT_PORT,
    val lanEnabled: Boolean = false,
    val contextSize: Int = 2048,
    val threads: Int = 4,
    val maxTokens: Int = 512,
    val temperature: Float = 0.2f
)

/**
 * Pure crypto/auth helper usable in JVM unit tests without Android Context.
 */
object KeyCrypto {
    private val rng = SecureRandom()

    fun generateKey(): Triple<String, String, String> {
        val bytes = ByteArray(32)
        rng.nextBytes(bytes)
        val hex = bytes.joinToString("") { "%02x".format(it) }
        val full = "${PithPolicy.API_KEY_PREFIX}$hex"
        val prefix = "${PithPolicy.API_KEY_PREFIX}${hex.take(8)}"
        val hash = sha256(full)
        return Triple(full, prefix, hash)
    }

    fun sha256(input: String): String {
        val digest = MessageDigest.getInstance("SHA-256").digest(input.toByteArray(Charsets.UTF_8))
        return digest.joinToString("") { "%02x".format(it) }
    }

    fun constantTimeEquals(a: String, b: String): Boolean {
        if (a.length != b.length) return false
        var diff = 0
        for (i in a.indices) diff = diff or (a[i].code xor b[i].code)
        return diff == 0
    }

    fun nowIso(): String {
        val fmt = SimpleDateFormat("yyyy-MM-dd'T'HH:mm:ss'Z'", Locale.US)
        fmt.timeZone = TimeZone.getTimeZone("UTC")
        return fmt.format(Date())
    }
}

/**
 * Persistent local storage for Pith Android (SharedPreferences + JSON).
 * Never stores plaintext API keys or full prompt/response bodies.
 */
object PithStore {
    private const val PREFS = "pith_store_v1"
    private var initialized = false
    private lateinit var appCtx: Context

    val models = CopyOnWriteArrayList<StoredModel>()
    val apiKeys = CopyOnWriteArrayList<StoredApiKey>()
    val logs = CopyOnWriteArrayList<LogEntry>()

    @Volatile var settings = AppSettings()
    @Volatile var totalRequests: Long = 0
    @Volatile var failedRequests: Long = 0
    @Volatile var totalTokens: Long = 0
    @Volatile var lastTtftMs: Long? = null
    @Volatile var lastTps: Float? = null

    private val rpmBuckets = mutableMapOf<String, ArrayDeque<Long>>()

    fun init(ctx: Context) {
        if (initialized) return
        appCtx = ctx.applicationContext
        load()
        initialized = true
        addLog("INFO", "Pith Android initialized (LAN-only lock active)")
    }

    fun addLog(level: String, message: String) {
        val safe = PithPolicy.scrubSecrets(message)
        logs.add(0, LogEntry(KeyCrypto.nowIso(), level, safe))
        while (logs.size > 300) logs.removeAt(logs.lastIndex)
    }

    fun clearLogs() = logs.clear()

    fun clearHistory() {
        totalRequests = 0
        failedRequests = 0
        totalTokens = 0
        lastTtftMs = null
        lastTps = null
        save()
        addLog("INFO", "Local request history cleared")
    }

    fun createApiKey(name: String, scopes: List<String>, rpmLimit: Int?): Pair<StoredApiKey, String> {
        val (full, prefix, hash) = KeyCrypto.generateKey()
        val rec = StoredApiKey(
            id = UUID.randomUUID().toString(),
            name = name.trim().ifEmpty { "client" },
            prefix = prefix,
            keyHash = hash,
            scopes = scopes.ifEmpty { listOf("inference") },
            rpmLimit = rpmLimit?.takeIf { it > 0 },
            revoked = false,
            totalRequests = 0,
            totalTokens = 0,
            createdAt = KeyCrypto.nowIso()
        )
        apiKeys.add(0, rec)
        save()
        addLog("INFO", "Created API key '${rec.name}' ($prefix)")
        return rec to full
    }

    fun revokeApiKey(id: String) {
        val idx = apiKeys.indexOfFirst { it.id == id }
        if (idx >= 0) {
            apiKeys[idx] = apiKeys[idx].copy(revoked = true)
            save()
            addLog("WARN", "Revoked API key ${apiKeys[idx].prefix}")
        }
    }

    fun verifyBearer(rawKey: String, requiredScope: String): Result<StoredApiKey> {
        if (!rawKey.startsWith(PithPolicy.API_KEY_PREFIX)) {
            return Result.failure(SecurityException("Invalid API key format"))
        }
        val hash = KeyCrypto.sha256(rawKey)
        val key = apiKeys.firstOrNull { KeyCrypto.constantTimeEquals(it.keyHash, hash) }
            ?: return Result.failure(SecurityException("Invalid API key"))
        if (key.revoked) return Result.failure(SecurityException("API key revoked"))
        if (!key.scopes.contains("admin") && !key.scopes.contains(requiredScope)) {
            return Result.failure(SecurityException("Missing required scope '$requiredScope'"))
        }
        key.rpmLimit?.let { limit ->
            synchronized(rpmBuckets) {
                val now = System.currentTimeMillis()
                val q = rpmBuckets.getOrPut(key.id) { ArrayDeque() }
                while (q.isNotEmpty() && now - q.first() > 60_000L) q.removeFirst()
                if (q.size >= limit) {
                    return Result.failure(IllegalStateException("Rate limit exceeded ($limit RPM)"))
                }
                q.addLast(now)
            }
        }
        return Result.success(key)
    }

    fun addModel(model: StoredModel) {
        models.removeAll { it.filePath == model.filePath }
        models.add(0, model)
        save()
        addLog("INFO", "Imported GGUF model '${model.name}' (${model.quantization ?: "unknown"})")
    }

    fun removeModel(id: String) {
        val removed = models.firstOrNull { it.id == id }
        models.removeAll { it.id == id }
        save()
        if (removed != null) addLog("INFO", "Removed model '${removed.name}' from catalog")
    }

    fun saveSettings(newSettings: AppSettings) {
        settings = newSettings
        save()
    }

    private fun save() {
        if (!initialized) return
        val prefs = appCtx.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val mArr = JSONArray()
        models.forEach { m ->
            mArr.put(JSONObject().apply {
                put("id", m.id); put("name", m.name); put("filePath", m.filePath)
                put("sizeBytes", m.sizeBytes); put("architecture", m.architecture ?: "")
                put("quantization", m.quantization ?: ""); put("contextLength", m.contextLength ?: 0)
                put("sha256", m.sha256 ?: "")
            })
        }
        val kArr = JSONArray()
        apiKeys.forEach { k ->
            kArr.put(JSONObject().apply {
                put("id", k.id); put("name", k.name); put("prefix", k.prefix)
                put("keyHash", k.keyHash); put("scopes", JSONArray(k.scopes))
                put("rpmLimit", k.rpmLimit ?: 0); put("revoked", k.revoked)
                put("totalRequests", k.totalRequests); put("totalTokens", k.totalTokens)
                put("createdAt", k.createdAt)
            })
        }
        val sObj = JSONObject().apply {
            put("darkTheme", settings.darkTheme)
            put("remoteMode", settings.remoteMode)
            put("remoteBaseUrl", settings.remoteBaseUrl)
            put("bindHost", settings.bindHost)
            put("port", settings.port)
            put("lanEnabled", settings.lanEnabled)
            put("contextSize", settings.contextSize)
            put("threads", settings.threads)
            put("maxTokens", settings.maxTokens)
            put("temperature", settings.temperature.toDouble())
        }
        prefs.edit()
            .putString("models", mArr.toString())
            .putString("keys", kArr.toString())
            .putString("settings", sObj.toString())
            .putLong("totalRequests", totalRequests)
            .putLong("failedRequests", failedRequests)
            .putLong("totalTokens", totalTokens)
            .apply()
    }

    private fun load() {
        val prefs = appCtx.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        totalRequests = prefs.getLong("totalRequests", 0)
        failedRequests = prefs.getLong("failedRequests", 0)
        totalTokens = prefs.getLong("totalTokens", 0)

        prefs.getString("models", null)?.let { raw ->
            runCatching {
                val arr = JSONArray(raw)
                for (i in 0 until arr.length()) {
                    val o = arr.getJSONObject(i)
                    models.add(StoredModel(
                        id = o.getString("id"),
                        name = o.getString("name"),
                        filePath = o.getString("filePath"),
                        sizeBytes = o.getLong("sizeBytes"),
                        architecture = o.optString("architecture").ifEmpty { null },
                        quantization = o.optString("quantization").ifEmpty { null },
                        contextLength = o.optInt("contextLength").takeIf { it > 0 },
                        sha256 = o.optString("sha256").ifEmpty { null }
                    ))
                }
            }
        }
        prefs.getString("keys", null)?.let { raw ->
            runCatching {
                val arr = JSONArray(raw)
                for (i in 0 until arr.length()) {
                    val o = arr.getJSONObject(i)
                    val scArr = o.getJSONArray("scopes")
                    val scopes = (0 until scArr.length()).map { scArr.getString(it) }
                    apiKeys.add(StoredApiKey(
                        id = o.getString("id"),
                        name = o.getString("name"),
                        prefix = o.getString("prefix"),
                        keyHash = o.getString("keyHash"),
                        scopes = scopes,
                        rpmLimit = o.optInt("rpmLimit").takeIf { it > 0 },
                        revoked = o.optBoolean("revoked"),
                        totalRequests = o.optLong("totalRequests"),
                        totalTokens = o.optLong("totalTokens"),
                        createdAt = o.optString("createdAt")
                    ))
                }
            }
        }
        prefs.getString("settings", null)?.let { raw ->
            runCatching {
                val o = JSONObject(raw)
                settings = AppSettings(
                    darkTheme = o.optBoolean("darkTheme", true),
                    remoteMode = o.optBoolean("remoteMode", false),
                    remoteBaseUrl = o.optString("remoteBaseUrl", "http://192.168.1.20:1234"),
                    bindHost = o.optString("bindHost", PithPolicy.DEFAULT_HOST),
                    port = o.optInt("port", PithPolicy.DEFAULT_PORT),
                    lanEnabled = o.optBoolean("lanEnabled", false),
                    contextSize = o.optInt("contextSize", 2048),
                    threads = o.optInt("threads", 4),
                    maxTokens = o.optInt("maxTokens", 512),
                    temperature = o.optDouble("temperature", 0.2).toFloat()
                )
            }
        }
    }
}
