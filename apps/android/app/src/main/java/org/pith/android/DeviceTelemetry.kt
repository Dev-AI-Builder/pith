package org.pith.android

import android.app.ActivityManager
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.BatteryManager
import android.os.PowerManager
import java.net.Inet4Address
import java.net.NetworkInterface

data class TelemetrySnapshot(
    val cpuCores: Int,
    val totalRamBytes: Long?,
    val availRamBytes: Long?,
    val usedRamBytes: Long?,
    val thermalStatus: String,
    val batteryPercent: Int?,
    val batteryTempC: Float?,
    val lanIpv4: String?
)

/**
 * Real Android device telemetry reader. Never invents GPU/VRAM or unavailable metrics.
 */
object DeviceTelemetry {
    fun snapshot(ctx: Context): TelemetrySnapshot {
        val am = ctx.getSystemService(Context.ACTIVITY_SERVICE) as? ActivityManager
        val mi = ActivityManager.MemoryInfo()
        val hasMem = if (am != null) {
            am.getMemoryInfo(mi)
            mi.totalMem > 0
        } else false

        val pm = ctx.getSystemService(Context.POWER_SERVICE) as? PowerManager
        val thermal = when (pm?.currentThermalStatus) {
            PowerManager.THERMAL_STATUS_NONE -> "Normal"
            PowerManager.THERMAL_STATUS_LIGHT -> "Light"
            PowerManager.THERMAL_STATUS_MODERATE -> "Moderate"
            PowerManager.THERMAL_STATUS_SEVERE -> "Severe"
            PowerManager.THERMAL_STATUS_CRITICAL -> "Critical"
            PowerManager.THERMAL_STATUS_EMERGENCY -> "Emergency"
            PowerManager.THERMAL_STATUS_SHUTDOWN -> "Shutdown"
            else -> "Unavailable"
        }

        val battIntent = ctx.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
        val level = battIntent?.getIntExtra(BatteryManager.EXTRA_LEVEL, -1) ?: -1
        val scale = battIntent?.getIntExtra(BatteryManager.EXTRA_SCALE, -1) ?: -1
        val pct = if (level >= 0 && scale > 0) (level * 100) / scale else null
        val tempTenths = battIntent?.getIntExtra(BatteryManager.EXTRA_TEMPERATURE, Int.MIN_VALUE) ?: Int.MIN_VALUE
        val tempC = if (tempTenths != Int.MIN_VALUE) tempTenths / 10f else null

        return TelemetrySnapshot(
            cpuCores = Runtime.getRuntime().availableProcessors(),
            totalRamBytes = if (hasMem) mi.totalMem else null,
            availRamBytes = if (hasMem) mi.availMem else null,
            usedRamBytes = if (hasMem) (mi.totalMem - mi.availMem).coerceAtLeast(0L) else null,
            thermalStatus = thermal,
            batteryPercent = pct,
            batteryTempC = tempC,
            lanIpv4 = detectPrivateLanIpv4()
        )
    }

    fun detectPrivateLanIpv4(): String? {
        return runCatching {
            val ifaces = NetworkInterface.getNetworkInterfaces() ?: return null
            while (ifaces.hasMoreElements()) {
                val iface = ifaces.nextElement()
                if (!iface.isUp || iface.isLoopback) continue
                val addrs = iface.inetAddresses
                while (addrs.hasMoreElements()) {
                    val addr = addrs.nextElement()
                    if (addr is Inet4Address && !addr.isLoopbackAddress) {
                        val ip = addr.hostAddress ?: continue
                        if (PithPolicy.isPrivateLanIp(ip)) return ip
                    }
                }
            }
            null
        }.getOrNull()
    }

    fun formatBytes(bytes: Long?): String {
        if (bytes == null || bytes < 0) return "Unavailable"
        val mb = bytes / (1024.0 * 1024.0)
        return if (mb >= 1024.0) "%.2f GiB".format(mb / 1024.0) else "%.0f MiB".format(mb)
    }
}
