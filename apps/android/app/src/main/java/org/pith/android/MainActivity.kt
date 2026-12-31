package org.pith.android

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp

private val PithDarkColors = darkColorScheme(
    primary = Color(0xFF6366F1),
    background = Color(0xFF0B1020),
    surface = Color(0xFF12182B),
    onBackground = Color(0xFFE2E8F0),
    onSurface = Color(0xFFE2E8F0),
)

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContent {
            MaterialTheme(colorScheme = PithDarkColors) {
                PithApp(
                    onStartService = {
                        startForegroundService(Intent(this, PithForegroundService::class.java))
                    },
                    onStopService = {
                        startService(
                            Intent(this, PithForegroundService::class.java).apply {
                                action = PithForegroundService.ACTION_STOP
                            }
                        )
                    }
                )
            }
        }
    }
}

@Composable
private fun PithApp(onStartService: () -> Unit, onStopService: () -> Unit) {
    val tabs = listOf("Dashboard", "Models", "Server", "Keys", "Playground", "Perf", "Logs", "Settings")
    var selected by remember { mutableIntStateOf(0) }
    var pickedModelUri by remember { mutableStateOf<Uri?>(null) }

    val safPicker = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.OpenDocument()
    ) { uri -> pickedModelUri = uri }

    Scaffold(
        containerColor = MaterialTheme.colorScheme.background,
        bottomBar = {
            ScrollableTabRow(selectedTabIndex = selected, edgePadding = 8.dp) {
                tabs.forEachIndexed { idx, label ->
                    Tab(
                        selected = selected == idx,
                        onClick = { selected = idx },
                        text = { Text(label) }
                    )
                }
            }
        }
    ) { pad ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(pad)
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp)
        ) {
            Text("Pith — ${tabs[selected]}", style = MaterialTheme.typography.headlineSmall)
            Text(
                "LAN-only enforcement active · No root required · Unavailable hardware stats shown honestly.",
                style = MaterialTheme.typography.bodySmall
            )
            when (selected) {
                0 -> {
                    Text("Bind URL: http://127.0.0.1:1234/v1")
                    Text("GPU / VRAM: Unavailable")
                    Text("Native Rust UniFFI bridge: pending NDK build")
                }
                1 -> {
                    Button(onClick = { safPicker.launch(arrayOf("*/*")) }) {
                        Text("Import GGUF via SAF")
                    }
                    Text("Selected URI: ${pickedModelUri ?: "None"}")
                }
                2 -> {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Button(onClick = onStartService) { Text("Start Service") }
                        OutlinedButton(onClick = onStopService) { Text("Stop") }
                    }
                    Text("Wildcard binds (0.0.0.0/::) and public IPs are blocked.")
                }
                else -> {
                    Text("Connects to shared pith-core once UniFFI ARM64 library is built with Android NDK.")
                }
            }
        }
    }
}
