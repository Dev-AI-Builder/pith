package org.pith.android

import android.Manifest
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.OpenableColumns
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.BufferedReader
import java.io.File
import java.io.FileOutputStream
import java.io.InputStreamReader
import java.net.HttpURLConnection
import java.net.URL
import java.security.DigestInputStream
import java.security.MessageDigest
import java.util.UUID
import java.util.concurrent.atomic.AtomicBoolean

private val PithDark = darkColorScheme(
    primary = Color(0xFF6366F1),
    secondary = Color(0xFF38BDF8),
    background = Color(0xFF0B1020),
    surface = Color(0xFF12182B),
    onBackground = Color(0xFFE2E8F0),
    onSurface = Color(0xFFE2E8F0),
    surfaceVariant = Color(0xFF1B2340),
    outline = Color(0xFF222B45)
)

private val PithLight = lightColorScheme(
    primary = Color(0xFF4F46E5),
    secondary = Color(0xFF0284C7),
    background = Color(0xFFF8FAFC),
    surface = Color(0xFFFFFFFF),
    onBackground = Color(0xFF0F172A),
    onSurface = Color(0xFF0F172A),
    surfaceVariant = Color(0xFFE2E8F0),
    outline = Color(0xFFCBD5E1)
)

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        PithStore.init(this)
        setContent {
            var darkTheme by remember { mutableStateOf(PithStore.settings.darkTheme) }
            MaterialTheme(colorScheme = if (darkTheme) PithDark else PithLight) {
                PithApp(
                    darkTheme = darkTheme,
                    onToggleTheme = { enabled ->
                        darkTheme = enabled
                        PithStore.saveSettings(PithStore.settings.copy(darkTheme = enabled))
                    }
                )
            }
        }
    }
}

private fun copyToClipboard(ctx: Context, label: String, text: String) {
    val cm = ctx.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager ?: return
    cm.setPrimaryClip(ClipData.newPlainText(label, text))
}

@Composable
private fun PithApp(darkTheme: Boolean, onToggleTheme: (Boolean) -> Unit) {
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val tabs = listOf("Dashboard", "Models", "Server", "Keys", "Playground", "Perf", "Logs", "Settings")
    var selected by remember { mutableIntStateOf(0) }
    var tick by remember { mutableIntStateOf(0) }
    var telemetry by remember { mutableStateOf(DeviceTelemetry.snapshot(ctx)) }
    var statusMsg by remember { mutableStateOf<String?>(null) }

    val notifPermLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { }

    LaunchedEffect(Unit) {
        if (Build.VERSION.SDK_INT >= 33 &&
            ContextCompat.checkSelfPermission(ctx, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) {
            notifPermLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
        while (true) {
            telemetry = DeviceTelemetry.snapshot(ctx)
            tick++
            delay(3000)
        }
    }

    Scaffold(
        containerColor = MaterialTheme.colorScheme.background,
        topBar = {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(MaterialTheme.colorScheme.surface)
                    .padding(horizontal = 16.dp, vertical = 12.dp)
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Column {
                        Text("Pith", fontWeight = FontWeight.Bold, fontSize = 20.sp)
                        Text(
                            "Your AI. Your Device. Your Rules. · LAN-Only",
                            fontSize = 11.sp,
                            color = MaterialTheme.colorScheme.secondary
                        )
                    }
                    Surface(
                        color = if (PithLocalServer.isRunning()) Color(0xFF065F46) else Color(0xFF334155),
                        shape = RoundedCornerShape(12.dp)
                    ) {
                        Text(
                            if (PithLocalServer.isRunning()) "SERVER ON" else "STOPPED",
                            modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
                            fontSize = 11.sp,
                            color = Color.White,
                            fontWeight = FontWeight.SemiBold
                        )
                    }
                }
                Spacer(Modifier.height(8.dp))
                ScrollableTabRow(
                    selectedTabIndex = selected,
                    containerColor = Color.Transparent,
                    edgePadding = 0.dp
                ) {
                    tabs.forEachIndexed { idx, label ->
                        Tab(
                            selected = selected == idx,
                            onClick = { selected = idx; statusMsg = null },
                            text = { Text(label, fontSize = 13.sp) }
                        )
                    }
                }
            }
        }
    ) { pad ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(pad)
                .verticalScroll(rememberScrollState())
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp)
        ) {
            statusMsg?.let { msg ->
                Surface(
                    color = MaterialTheme.colorScheme.surfaceVariant,
                    shape = RoundedCornerShape(8.dp),
                    modifier = Modifier.fillMaxWidth()
                ) {
                    Text(msg, modifier = Modifier.padding(10.dp), fontSize = 12.sp)
                }
            }

            // Force periodic live refresh reads
            val currentTick = tick
            when (selected) {
                0 -> DashboardTab(ctx, telemetry, currentTick) { statusMsg = it }
                1 -> ModelsTab(ctx, scope, telemetry) { statusMsg = it }
                2 -> ServerTab(ctx, telemetry) { statusMsg = it }
                3 -> KeysTab(ctx) { statusMsg = it }
                4 -> PlaygroundTab(ctx, scope) { statusMsg = it }
                5 -> PerfTab(telemetry, currentTick)
                6 -> LogsTab(ctx, currentTick) { statusMsg = it }
                7 -> SettingsTab(darkTheme, onToggleTheme) { statusMsg = it }
            }
        }
    }
}

@Composable
private fun PithCard(title: String, content: @Composable ColumnScope.() -> Unit) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(MaterialTheme.colorScheme.surface, RoundedCornerShape(12.dp))
            .border(1.dp, MaterialTheme.colorScheme.outline, RoundedCornerShape(12.dp))
            .padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp)
    ) {
        Text(title, fontWeight = FontWeight.SemiBold, fontSize = 13.sp, color = MaterialTheme.colorScheme.secondary)
        content()
    }
}

@Composable
private fun DashboardTab(
    ctx: Context,
    telemetry: TelemetrySnapshot,
    tick: Int,
    onMsg: (String) -> Unit
) {
    val _t = tick
    val url = if (PithStore.settings.remoteMode) PithStore.settings.remoteBaseUrl.trimEnd('/') + "/v1"
    else PithLocalServer.baseUrl()

    PithCard("Gateway Status (LAN-Only Locked)") {
        Text("API URL: $url", fontFamily = FontFamily.Monospace, fontSize = 12.sp)
        Text("Mode: ${if (PithStore.settings.remoteMode) "Remote LAN Companion" else "On-Device Server"}")
        Text("llama.cpp Native Engine: ${if (LlamaNativeBridge.isAvailable()) "Available (ARM64 CPU)" else "Unavailable"}")
        Text("Loaded Model: ${LlamaNativeBridge.loadedModelName ?: "None loaded"}")
        Text("LAN-Only Lock: Enforced (0.0.0.0, ::, public IPs blocked)")
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Button(onClick = { copyToClipboard(ctx, "Pith URL", url); onMsg("Copied API URL") }) {
                Text("Copy URL")
            }
        }
    }
    PithCard("Live Device Telemetry") {
        Text("RAM: ${DeviceTelemetry.formatBytes(telemetry.usedRamBytes)} / ${DeviceTelemetry.formatBytes(telemetry.totalRamBytes)}")
        Text("Available RAM: ${DeviceTelemetry.formatBytes(telemetry.availRamBytes)}")
        Text("CPU Cores: ${telemetry.cpuCores} · Thermal: ${telemetry.thermalStatus}")
        Text("Battery: ${telemetry.batteryPercent?.let { "$it%" } ?: "Unavailable"} · ${telemetry.batteryTempC?.let { "%.1f°C".format(it) } ?: "Unavailable"}")
        Text("GPU / VRAM: Unavailable (CPU baseline)")
        Text("Wi-Fi LAN IP: ${telemetry.lanIpv4 ?: "Not connected"}")
    }
    PithCard("Runtime Counters") {
        Text("Requests: ${PithStore.totalRequests} total · ${PithStore.failedRequests} failed")
        Text("Tokens Generated: ${PithStore.totalTokens}")
        Text("Last TTFT: ${PithStore.lastTtftMs?.let { "$it ms" } ?: "Unavailable"} · Last TPS: ${PithStore.lastTps?.let { "%.1f tok/s".format(it) } ?: "Unavailable"}")
    }
}

@Composable
private fun ModelsTab(
    ctx: Context,
    scope: kotlinx.coroutines.CoroutineScope,
    telemetry: TelemetrySnapshot,
    onMsg: (String) -> Unit
) {
    var importing by remember { mutableStateOf(false) }
    var loadingId by remember { mutableStateOf<String?>(null) }

    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri: Uri? ->
        if (uri == null) return@rememberLauncherForActivityResult
        importing = true
        scope.launch {
            val result = withContext(Dispatchers.IO) { importSafModel(ctx, uri) }
            importing = false
            result.onSuccess { m -> onMsg("Imported '${m.name}' (${m.quantization ?: "unknown"})") }
                .onFailure { e -> onMsg("Import failed: ${e.message}") }
        }
    }

    PithCard("Import Local GGUF Model") {
        Text("Uses Android Storage Access Framework — no root or broad storage permission required.", fontSize = 12.sp)
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Button(enabled = !importing, onClick = { picker.launch(arrayOf("*/*")) }) {
                Text(if (importing) "Importing..." else "Pick .gguf File")
            }
            if (LlamaNativeBridge.loadedModelId != null) {
                OutlinedButton(onClick = { LlamaNativeBridge.unloadModel(); onMsg("Model unloaded") }) {
                    Text("Unload")
                }
            }
        }
        if (!LlamaNativeBridge.isAvailable()) {
            Text(
                "Note: Native llama.cpp ARM64 library is not loaded in this build. You can still inspect GGUF metadata or connect to a PC over LAN.",
                fontSize = 11.sp,
                color = Color(0xFFFBBF24)
            )
        }
    }

    PithCard("Installed Library (${PithStore.models.size})") {
        if (PithStore.models.isEmpty()) {
            Text("No models imported yet.", fontSize = 12.sp)
        } else {
            PithStore.models.forEach { m ->
                val isLoaded = LlamaNativeBridge.loadedModelId == m.id
                val fits = telemetry.availRamBytes?.let { it > (m.sizeBytes + 512L * 1024L * 1024L) }
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .border(1.dp, MaterialTheme.colorScheme.outline, RoundedCornerShape(8.dp))
                        .padding(10.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    Text(m.name, fontWeight = FontWeight.SemiBold)
                    Text(
                        "${m.architecture ?: "unknown"} · ${m.quantization ?: "unknown"} · ${DeviceTelemetry.formatBytes(m.sizeBytes)} · ctx=${m.contextLength ?: "Unavailable"}",
                        fontSize = 11.sp
                    )
                    Text(
                        when (fits) {
                            true -> "Compatibility: Fits available RAM"
                            false -> "Compatibility: Tight memory (may OOM)"
                            null -> "Compatibility: Unavailable"
                        },
                        fontSize = 11.sp,
                        color = if (fits == true) Color(0xFF34D399) else Color(0xFFFBBF24)
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Button(
                            enabled = loadingId == null && !isLoaded,
                            onClick = {
                                loadingId = m.id
                                scope.launch {
                                    val ok = withContext(Dispatchers.IO) {
                                        LlamaNativeBridge.loadModel(
                                            m.id, m.name, m.filePath,
                                            PithStore.settings.contextSize,
                                            PithStore.settings.threads
                                        )
                                    }
                                    loadingId = null
                                    if (ok) onMsg("Loaded '${m.name}'")
                                    else onMsg("Load failed: ${LlamaNativeBridge.getLastError()}")
                                }
                            }
                        ) {
                            Text(if (isLoaded) "Loaded" else if (loadingId == m.id) "Loading..." else "Load")
                        }
                        OutlinedButton(onClick = {
                            if (isLoaded) LlamaNativeBridge.unloadModel()
                            File(m.filePath).delete()
                            PithStore.removeModel(m.id)
                            onMsg("Removed '${m.name}'")
                        }) {
                            Text("Delete")
                        }
                    }
                }
            }
        }
    }
}

private fun importSafModel(ctx: Context, uri: Uri): Result<StoredModel> = runCatching {
    val modelsDir = File(ctx.filesDir, "models").apply { mkdirs() }
    var displayName = "model-${System.currentTimeMillis()}.gguf"
    var sizeBytes = 0L
    ctx.contentResolver.query(uri, null, null, null, null)?.use { cursor ->
        if (cursor.moveToFirst()) {
            val nameIdx = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
            val sizeIdx = cursor.getColumnIndex(OpenableColumns.SIZE)
            if (nameIdx >= 0) displayName = cursor.getString(nameIdx) ?: displayName
            if (sizeIdx >= 0) sizeBytes = cursor.getLong(sizeIdx)
        }
    }
    val safeName = displayName.replace(Regex("[^A-Za-z0-9._-]"), "_")
    val dest = File(modelsDir, safeName)

    val digest = MessageDigest.getInstance("SHA-256")
    ctx.contentResolver.openInputStream(uri)?.use { rawIn ->
        DigestInputStream(rawIn, digest).use { dis ->
            FileOutputStream(dest).use { out -> dis.copyTo(out, 64 * 1024) }
        }
    } ?: error("Cannot open selected document")

    val actualSize = dest.length()
    val meta = dest.inputStream().use { GgufParser.parse(it, actualSize) }.getOrElse { err ->
        dest.delete()
        throw err
    }
    val shaHex = digest.digest().joinToString("") { "%02x".format(it) }
    val rec = StoredModel(
        id = UUID.randomUUID().toString(),
        name = meta.modelName ?: safeName.removeSuffix(".gguf"),
        filePath = dest.absolutePath,
        sizeBytes = if (actualSize > 0) actualSize else sizeBytes,
        architecture = meta.architecture,
        quantization = meta.quantization,
        contextLength = meta.contextLength,
        sha256 = shaHex
    )
    PithStore.addModel(rec)
    rec
}

@Composable
private fun ServerTab(ctx: Context, telemetry: TelemetrySnapshot, onMsg: (String) -> Unit) {
    var lanEnabled by remember { mutableStateOf(PithStore.settings.lanEnabled) }
    var bindHost by remember { mutableStateOf(PithStore.settings.bindHost) }
    var portStr by remember { mutableStateOf(PithStore.settings.port.toString()) }
    var qrBitmap by remember { mutableStateOf<Bitmap?>(null) }

    PithCard("LAN-Only API Server Control") {
        Text("Public internet exposure is permanently blocked (0.0.0.0, ::, public IPs, and spoofed forwarding headers are rejected).", fontSize = 12.sp)
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Switch(checked = lanEnabled, onCheckedChange = { checked ->
                lanEnabled = checked
                bindHost = if (checked && telemetry.lanIpv4 != null) telemetry.lanIpv4 else PithPolicy.DEFAULT_HOST
            })
            Text(if (lanEnabled) "LAN Mode (API key mandatory)" else "Loopback Only (127.0.0.1)")
        }
        if (lanEnabled) {
            Text(
                "Warning: Devices on your local Wi-Fi can reach this URL using a valid pith_live_ API key.",
                fontSize = 11.sp,
                color = Color(0xFFFBBF24)
            )
        }
        OutlinedTextField(
            value = bindHost,
            onValueChange = { bindHost = it },
            label = { Text("Bind IP (literal loopback or RFC1918 LAN)") },
            modifier = Modifier.fillMaxWidth()
        )
        OutlinedTextField(
            value = portStr,
            onValueChange = { portStr = it.filter { ch -> ch.isDigit() } },
            label = { Text("Port (1-65535)") },
            modifier = Modifier.fillMaxWidth()
        )
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Button(onClick = {
                val port = portStr.toIntOrNull() ?: PithPolicy.DEFAULT_PORT
                val check = PithPolicy.validateBind(bindHost, port, lanEnabled)
                if (check.isFailure) {
                    onMsg("Blocked: ${check.exceptionOrNull()?.message}")
                } else {
                    PithStore.saveSettings(PithStore.settings.copy(bindHost = bindHost, port = port, lanEnabled = lanEnabled))
                    ctx.startForegroundService(Intent(ctx, PithForegroundService::class.java))
                    onMsg("Starting server on http://$bindHost:$port/v1")
                }
            }) { Text("Start") }
            OutlinedButton(onClick = {
                ctx.startService(Intent(ctx, PithForegroundService::class.java).apply { action = PithForegroundService.ACTION_STOP })
                onMsg("Server stopped")
            }) { Text("Stop") }
        }
        val uptimeSec = if (PithLocalServer.isRunning() && PithLocalServer.startedAtMs > 0)
            (System.currentTimeMillis() - PithLocalServer.startedAtMs) / 1000L else null
        Text("Uptime: ${uptimeSec?.let { "${it}s" } ?: "Stopped"} · Active Conns: ${PithLocalServer.activeConns()}", fontSize = 12.sp)
    }

    PithCard("LAN QR Code Pairing") {
        Button(onClick = {
            val payload = JSONObject().apply {
                put("app", "pith")
                put("lan_only", true)
                put("base_url", "http://$bindHost:${portStr.ifEmpty { "1234" }}/v1")
            }.toString()
            qrBitmap = QrCodeHelper.renderQrBitmap(payload, 420)
            if (qrBitmap == null) onMsg("Failed to render QR code")
        }) { Text("Generate Pairing QR") }
        qrBitmap?.let { bmp ->
            Spacer(Modifier.height(6.dp))
            Image(bitmap = bmp.asImageBitmap(), contentDescription = "LAN pairing QR code", modifier = Modifier.size(200.dp))
        }
    }
}

@Composable
private fun KeysTab(ctx: Context, onMsg: (String) -> Unit) {
    var keyName by remember { mutableStateOf("opencode") }
    var rpmText by remember { mutableStateOf("60") }
    var scopeInference by remember { mutableStateOf(true) }
    var scopeModels by remember { mutableStateOf(true) }
    var scopeAdmin by remember { mutableStateOf(false) }
    var oneTimeSecret by remember { mutableStateOf<String?>(null) }
    var refreshKey by remember { mutableIntStateOf(0) }

    PithCard("Create Scoped API Key") {
        OutlinedTextField(value = keyName, onValueChange = { keyName = it }, label = { Text("Key Name") }, modifier = Modifier.fillMaxWidth())
        OutlinedTextField(value = rpmText, onValueChange = { rpmText = it.filter { c -> c.isDigit() } }, label = { Text("RPM Limit (blank = unlimited)") }, modifier = Modifier.fillMaxWidth())
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            FilterChip(selected = scopeInference, onClick = { scopeInference = !scopeInference }, label = { Text("inference") })
            FilterChip(selected = scopeModels, onClick = { scopeModels = !scopeModels }, label = { Text("models:read") })
            FilterChip(selected = scopeAdmin, onClick = { scopeAdmin = !scopeAdmin }, label = { Text("admin") })
        }
        Button(onClick = {
            val scopes = buildList {
                if (scopeInference) add("inference")
                if (scopeModels) add("models:read")
                if (scopeAdmin) add("admin")
            }
            val (_, secret) = PithStore.createApiKey(keyName, scopes, rpmText.toIntOrNull())
            oneTimeSecret = secret
            refreshKey++
        }) { Text("Create Key") }

        oneTimeSecret?.let { sec ->
            Surface(color = Color(0xFF064E3B), shape = RoundedCornerShape(8.dp), modifier = Modifier.fillMaxWidth()) {
                Column(modifier = Modifier.padding(10.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text("Secret (shown ONCE — only SHA-256 hash stored):", color = Color(0xFF6EE7B7), fontSize = 11.sp)
                    Text(sec, fontFamily = FontFamily.Monospace, fontSize = 11.sp, color = Color.White)
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        TextButton(onClick = { copyToClipboard(ctx, "Pith Key", sec); onMsg("Secret copied") }) { Text("Copy") }
                        TextButton(onClick = { oneTimeSecret = null }) { Text("Dismiss") }
                    }
                }
            }
        }
    }

    val _r = refreshKey
    PithCard("API Keys (${PithStore.apiKeys.size})") {
        if (PithStore.apiKeys.isEmpty()) Text("No keys yet.", fontSize = 12.sp)
        PithStore.apiKeys.forEach { k ->
            Row(
                modifier = Modifier.fillMaxWidth().padding(vertical = 4.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text("${k.name} · ${k.prefix}", fontWeight = FontWeight.Medium, fontSize = 13.sp)
                    Text("${k.scopes.joinToString(",")} · ${if (k.revoked) "Revoked" else "Active"} · ${k.totalRequests} reqs", fontSize = 11.sp)
                }
                if (!k.revoked) {
                    OutlinedButton(onClick = { PithStore.revokeApiKey(k.id); refreshKey++ }) { Text("Revoke") }
                }
            }
        }
    }
}

@Composable
private fun PlaygroundTab(ctx: Context, scope: kotlinx.coroutines.CoroutineScope, onMsg: (String) -> Unit) {
    var systemPrompt by remember { mutableStateOf("You are a helpful offline coding assistant.") }
    var prompt by remember { mutableStateOf("") }
    var tempText by remember { mutableStateOf(PithStore.settings.temperature.toString()) }
    var maxTokText by remember { mutableStateOf(PithStore.settings.maxTokens.toString()) }
    var streamMode by remember { mutableStateOf(true) }
    var output by remember { mutableStateOf("") }
    var ttftMs by remember { mutableStateOf<Long?>(null) }
    var tps by remember { mutableStateOf<Float?>(null) }
    var running by remember { mutableStateOf(false) }
    var showInspector by remember { mutableStateOf(false) }
    val cancelFlag = remember { AtomicBoolean(false) }

    val renderedPreview = remember(systemPrompt, prompt) {
        val arr = JSONArray()
            .put(JSONObject().put("role", "system").put("content", systemPrompt))
            .put(JSONObject().put("role", "user").put("content", prompt))
        PithLocalServer.renderChatMl(arr)
    }

    PithCard("Playground (${if (PithStore.settings.remoteMode) "Remote LAN PC" else "On-Device llama.cpp"})") {
        OutlinedTextField(value = systemPrompt, onValueChange = { systemPrompt = it }, label = { Text("System Prompt") }, modifier = Modifier.fillMaxWidth())
        OutlinedTextField(value = prompt, onValueChange = { prompt = it }, label = { Text("Prompt") }, modifier = Modifier.fillMaxWidth(), minLines = 3)
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedTextField(value = tempText, onValueChange = { tempText = it }, label = { Text("Temp") }, modifier = Modifier.weight(1f))
            OutlinedTextField(value = maxTokText, onValueChange = { maxTokText = it }, label = { Text("Max Tokens") }, modifier = Modifier.weight(1f))
        }
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Switch(checked = streamMode, onCheckedChange = { streamMode = it })
            Text("Streaming SSE", fontSize = 12.sp)
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Button(enabled = !running && prompt.isNotBlank(), onClick = {
                cancelFlag.set(false)
                running = true
                output = ""
                ttftMs = null
                tps = null
                val started = System.currentTimeMillis()
                val temp = tempText.toFloatOrNull() ?: 0.2f
                val maxTok = maxTokText.toIntOrNull() ?: 512

                scope.launch {
                    if (PithStore.settings.remoteMode) {
                        val res = withContext(Dispatchers.IO) {
                            runRemoteLanChat(
                                PithStore.settings.remoteBaseUrl,
                                PithStore.settings.remoteApiKey,
                                systemPrompt, prompt, temp, maxTok, streamMode, cancelFlag
                            ) { chunk, count ->
                                if (count == 1) ttftMs = System.currentTimeMillis() - started
                                output += chunk
                                val elapsed = ((System.currentTimeMillis() - started) / 1000.0).coerceAtLeast(0.05)
                                tps = (count / elapsed).toFloat()
                            }
                        }
                        if (res.isFailure) onMsg("Remote error: ${res.exceptionOrNull()?.message}")
                    } else {
                        if (!LlamaNativeBridge.isAvailable() || LlamaNativeBridge.loadedModelId == null) {
                            output = "Error: ${LlamaNativeBridge.getLastError()}. Load a GGUF model on the Models tab or switch to Remote LAN mode in Settings."
                        } else {
                            withContext(Dispatchers.IO) {
                                var count = 0
                                val rc = LlamaNativeBridge.generateStream(renderedPreview, maxTok, temp, 0.9f) { piece ->
                                    if (cancelFlag.get()) return@generateStream false
                                    count++
                                    if (count == 1) {
                                        val first = System.currentTimeMillis() - started
                                        PithStore.lastTtftMs = first
                                        ttftMs = first
                                    }
                                    output += piece
                                    val elapsed = ((System.currentTimeMillis() - started) / 1000.0).coerceAtLeast(0.05)
                                    val rate = (count / elapsed).toFloat()
                                    PithStore.lastTps = rate
                                    tps = rate
                                    true
                                }
                                if (rc < 0) output += "\n[Error: ${LlamaNativeBridge.getLastError()}]"
                                PithStore.totalRequests++
                                PithStore.totalTokens += count
                            }
                        }
                    }
                    running = false
                }
            }) { Text(if (running) "Running..." else "Send") }
            OutlinedButton(enabled = running, onClick = {
                cancelFlag.set(true)
                LlamaNativeBridge.cancelGeneration()
            }) { Text("Stop") }
            OutlinedButton(onClick = { showInspector = !showInspector }) {
                Text("Inspect")
            }
        }
        Text(
            "TTFT: ${ttftMs?.let { "$it ms" } ?: "Unavailable"} · TPS: ${tps?.let { "%.1f tok/s".format(it) } ?: "Unavailable"}",
            fontSize = 11.sp
        )
        Surface(color = MaterialTheme.colorScheme.surfaceVariant, shape = RoundedCornerShape(8.dp), modifier = Modifier.fillMaxWidth()) {
            Text(
                output.ifEmpty { "Model output will stream here." },
                modifier = Modifier.padding(10.dp),
                fontFamily = FontFamily.Monospace,
                fontSize = 12.sp
            )
        }
    }

    if (showInspector) {
        PithCard("Prompt / Token Inspector") {
            Text("Estimated tokens: ${(renderedPreview.length / 4).coerceAtLeast(1)} (~4 chars/token)", fontSize = 12.sp)
            Text(renderedPreview, fontFamily = FontFamily.Monospace, fontSize = 11.sp)
            OutlinedButton(onClick = { copyToClipboard(ctx, "Prompt", renderedPreview); onMsg("Copied rendered prompt") }) {
                Text("Copy Rendered Prompt")
            }
        }
    }
}

private fun runRemoteLanChat(
    baseUrl: String,
    apiKey: String,
    systemPrompt: String,
    userPrompt: String,
    temperature: Float,
    maxTokens: Int,
    stream: Boolean,
    cancelFlag: AtomicBoolean,
    onChunk: (String, Int) -> Unit
): Result<Unit> = runCatching {
    val cleanBase = baseUrl.trimEnd('/')
    val url = URL("$cleanBase/v1/chat/completions")
    if (!PithPolicy.isLoopbackIp(url.host) && !PithPolicy.isPrivateLanIp(url.host)) {
        error("Remote URL host '${url.host}' blocked by LAN-only policy")
    }
    val conn = (url.openConnection() as HttpURLConnection).apply {
        requestMethod = "POST"
        doOutput = true
        connectTimeout = 5000
        readTimeout = 120_000
        setRequestProperty("Content-Type", "application/json")
        if (apiKey.isNotBlank()) setRequestProperty("Authorization", "Bearer $apiKey")
    }
    val payload = JSONObject().apply {
        put("model", PithStore.models.firstOrNull()?.name ?: "default")
        put("stream", stream)
        put("temperature", temperature.toDouble())
        put("max_tokens", maxTokens)
        put("messages", JSONArray()
            .put(JSONObject().put("role", "system").put("content", systemPrompt))
            .put(JSONObject().put("role", "user").put("content", userPrompt)))
    }.toString()
    conn.outputStream.use { it.write(payload.toByteArray(Charsets.UTF_8)) }

    if (conn.responseCode !in 200..299) {
        val err = conn.errorStream?.bufferedReader()?.readText() ?: "HTTP ${conn.responseCode}"
        error(PithPolicy.scrubSecrets(err))
    }

    var count = 0
    if (stream) {
        BufferedReader(InputStreamReader(conn.inputStream, Charsets.UTF_8)).use { br ->
            while (!cancelFlag.get()) {
                val line = br.readLine() ?: break
                if (!line.startsWith("data:")) continue
                val data = line.removePrefix("data:").trim()
                if (data == "[DONE]") break
                runCatching {
                    val obj = JSONObject(data)
                    val delta = obj.optJSONArray("choices")?.optJSONObject(0)
                        ?.optJSONObject("delta")?.optString("content", "") ?: ""
                    if (delta.isNotEmpty()) {
                        count++
                        onChunk(delta, count)
                    }
                }
            }
        }
    } else {
        val body = conn.inputStream.bufferedReader().readText()
        val obj = JSONObject(body)
        val txt = obj.optJSONArray("choices")?.optJSONObject(0)
            ?.optJSONObject("message")?.optString("content", "") ?: ""
        if (txt.isNotEmpty()) onChunk(txt, 1)
    }
    conn.disconnect()
}

@Composable
private fun PerfTab(telemetry: TelemetrySnapshot, tick: Int) {
    val _t = tick
    PithCard("Hardware Monitor") {
        Text("CPU Logical Cores: ${telemetry.cpuCores}")
        Text("RAM Used: ${DeviceTelemetry.formatBytes(telemetry.usedRamBytes)}")
        Text("RAM Available: ${DeviceTelemetry.formatBytes(telemetry.availRamBytes)}")
        Text("RAM Total: ${DeviceTelemetry.formatBytes(telemetry.totalRamBytes)}")
        val usedRatio = if (telemetry.usedRamBytes != null && telemetry.totalRamBytes != null && telemetry.totalRamBytes > 0)
            (telemetry.usedRamBytes.toFloat() / telemetry.totalRamBytes.toFloat()).coerceIn(0f, 1f) else null
        usedRatio?.let { LinearProgressIndicator(progress = { it }, modifier = Modifier.fillMaxWidth()) }
        Text("Thermal Status: ${telemetry.thermalStatus}")
        Text("Battery: ${telemetry.batteryPercent?.let { "$it%" } ?: "Unavailable"} · ${telemetry.batteryTempC?.let { "%.1f °C".format(it) } ?: "Unavailable"}")
        Text("GPU / VRAM: Unavailable")
    }
    PithCard("Inference Engine") {
        Text("Runtime Stats: ${LlamaNativeBridge.getRuntimeStats()}", fontFamily = FontFamily.Monospace, fontSize = 11.sp)
        Text("Active Connections: ${PithLocalServer.activeConns()}")
        Text("Requests: ${PithStore.totalRequests} · Failed: ${PithStore.failedRequests} · Tokens: ${PithStore.totalTokens}")
        Text("Last TTFT: ${PithStore.lastTtftMs?.let { "$it ms" } ?: "Unavailable"} · Last TPS: ${PithStore.lastTps?.let { "%.1f tok/s".format(it) } ?: "Unavailable"}")
    }
}

@Composable
private fun LogsTab(ctx: Context, tick: Int, onMsg: (String) -> Unit) {
    var query by remember { mutableStateOf("") }
    var filter by remember { mutableStateOf("ALL") }
    val _t = tick

    PithCard("Redacted Event & API Logs") {
        Text("Credentials (pith_live_ / Bearer) and prompt/response bodies are always redacted.", fontSize = 11.sp)
        OutlinedTextField(value = query, onValueChange = { query = it }, label = { Text("Search logs") }, modifier = Modifier.fillMaxWidth())
        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            listOf("ALL", "INFO", "WARN", "ERROR").forEach { lvl ->
                FilterChip(selected = filter == lvl, onClick = { filter = lvl }, label = { Text(lvl, fontSize = 11.sp) })
            }
        }
        val filtered = PithStore.logs.filter { e ->
            (filter == "ALL" || e.level == filter) &&
                (query.isBlank() || e.message.contains(query, ignoreCase = true))
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedButton(onClick = {
                val txt = filtered.joinToString("\n") { "${it.timestamp} [${it.level}] ${it.message}" }
                copyToClipboard(ctx, "Pith Logs", txt)
                onMsg("Copied ${filtered.size} log line(s)")
            }) { Text("Copy Logs") }
            OutlinedButton(onClick = { PithStore.clearLogs(); onMsg("Logs cleared") }) { Text("Clear") }
        }
        filtered.take(80).forEach { e ->
            Text("${e.timestamp.takeLast(9)} [${e.level}] ${e.message}", fontFamily = FontFamily.Monospace, fontSize = 11.sp)
        }
    }
}

@Composable
private fun SettingsTab(darkTheme: Boolean, onToggleTheme: (Boolean) -> Unit, onMsg: (String) -> Unit) {
    var remoteMode by remember { mutableStateOf(PithStore.settings.remoteMode) }
    var remoteUrl by remember { mutableStateOf(PithStore.settings.remoteBaseUrl) }
    var remoteKey by remember { mutableStateOf(PithStore.settings.remoteApiKey) }
    var ctxStr by remember { mutableStateOf(PithStore.settings.contextSize.toString()) }
    var threadsStr by remember { mutableStateOf(PithStore.settings.threads.toString()) }

    PithCard("General") {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Switch(checked = darkTheme, onCheckedChange = onToggleTheme)
            Text(if (darkTheme) "Dark Theme" else "Light Theme")
        }
    }
    PithCard("Execution Mode") {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Switch(checked = remoteMode, onCheckedChange = { remoteMode = it })
            Text(if (remoteMode) "Remote LAN PC (`pith serve --lan`)" else "On-Device llama.cpp")
        }
        if (remoteMode) {
            OutlinedTextField(value = remoteUrl, onValueChange = { remoteUrl = it }, label = { Text("LAN Server URL") }, modifier = Modifier.fillMaxWidth())
            OutlinedTextField(value = remoteKey, onValueChange = { remoteKey = it }, label = { Text("Scoped pith_live_ API Key (session only)") }, modifier = Modifier.fillMaxWidth())
        }
        OutlinedTextField(value = ctxStr, onValueChange = { ctxStr = it.filter { c -> c.isDigit() } }, label = { Text("Context Size (on-device)") }, modifier = Modifier.fillMaxWidth())
        OutlinedTextField(value = threadsStr, onValueChange = { threadsStr = it.filter { c -> c.isDigit() } }, label = { Text("CPU Threads (on-device)") }, modifier = Modifier.fillMaxWidth())
        Button(onClick = {
            PithStore.saveSettings(
                PithStore.settings.copy(
                    remoteMode = remoteMode,
                    remoteBaseUrl = remoteUrl.trim(),
                    remoteApiKey = remoteKey.trim(),
                    contextSize = (ctxStr.toIntOrNull() ?: 2048).coerceIn(512, 8192),
                    threads = (threadsStr.toIntOrNull() ?: 4).coerceIn(1, 16)
                )
            )
            onMsg("Settings saved")
        }) { Text("Save Settings") }
    }
    PithCard("Privacy & Data") {
        Text("Zero telemetry, zero cloud inference, zero prompt body logging.", fontSize = 12.sp)
        OutlinedButton(onClick = { PithStore.clearHistory(); onMsg("History cleared") }) { Text("Clear Request History") }
    }
    PithCard("About Pith") {
        Text("Pith v0.2.0 (Android ARM64)", fontWeight = FontWeight.Medium)
        Text("License: Apache-2.0 · Third-party: llama.cpp (MIT), ZXing (Apache-2.0), Jetpack Compose (Apache-2.0).", fontSize = 11.sp)
        Text("Note: GGUF model weights carry their own upstream licenses.", fontSize = 11.sp)
    }
}
