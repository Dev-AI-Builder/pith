package org.pith.android

import java.net.Inet4Address
import java.net.Inet6Address
import java.net.InetAddress

/**
 * Hard LAN-only enforcement mirrored from Pith's Rust `crates/common/src/network.rs`.
 * Blocks wildcard binds (0.0.0.0, ::), public IPs, CGNAT (100.64.0.0/10), and hostnames.
 */
object PithPolicy {
    const val API_KEY_PREFIX = "pith_live_"
    const val DEFAULT_HOST = "127.0.0.1"
    const val DEFAULT_PORT = 1234

    fun isWildcardIp(host: String): Boolean {
        val h = host.trim().removePrefix("[").removeSuffix("]")
        return h == "0.0.0.0" || h == "::" || h == "0:0:0:0:0:0:0:0"
    }

    fun isLoopbackIp(host: String): Boolean {
        val h = host.trim().removePrefix("[").removeSuffix("]")
        if (h.equals("localhost", ignoreCase = true) || h == "::1") return true
        val octets = parseIpv4(h) ?: return false
        return octets[0] == 127
    }

    fun isPrivateLanIp(host: String): Boolean {
        val h = normalizeMapped(host.trim().removePrefix("[").removeSuffix("]"))
        val v4 = parseIpv4(h)
        if (v4 != null) {
            return v4[0] == 10 ||
                (v4[0] == 172 && v4[1] in 16..31) ||
                (v4[0] == 192 && v4[1] == 168)
        }
        // IPv6 Unique Local Address (fc00::/7)
        if (h.contains(':')) {
            val firstGroup = h.substringBefore(':').toIntOrNull(16) ?: return false
            return (firstGroup and 0xFE00) == 0xFC00
        }
        return false
    }

    fun isAllowedPeer(addr: InetAddress, allowLan: Boolean): Boolean {
        val raw = normalizeMapped(addr.hostAddress?.substringBefore('%') ?: return false)
        if (addr.isLoopbackAddress || isLoopbackIp(raw)) return true
        if (isPrivateLanIp(raw)) return allowLan
        return false
    }

    fun validateBind(host: String, port: Int, allowLan: Boolean): Result<Unit> {
        if (port !in 1..65535) {
            return Result.failure(IllegalArgumentException("Port must be between 1 and 65535"))
        }
        val trimmed = host.trim()
        if (trimmed.isEmpty()) {
            return Result.failure(IllegalArgumentException("Bind host cannot be empty"))
        }
        if (isWildcardIp(trimmed)) {
            return Result.failure(
                IllegalArgumentException("Wildcard bind '$trimmed' is blocked to prevent internet exposure")
            )
        }
        if (isLoopbackIp(trimmed)) return Result.success(Unit)
        if (isPrivateLanIp(trimmed)) {
            return if (allowLan) Result.success(Unit)
            else Result.failure(
                IllegalArgumentException("Enable LAN mode explicitly to bind to '$trimmed'")
            )
        }
        return Result.failure(
            IllegalArgumentException("Non-LAN/public IP '$trimmed' is blocked by LAN-only policy")
        )
    }

    fun validateForwardedHeader(value: String, allowLan: Boolean): Boolean {
        return value.split(',').all { entry ->
            var token = entry.trim()
            if (token.lowercase().contains("for=")) {
                token = token.split(';').firstOrNull { it.trim().lowercase().startsWith("for=") }
                    ?.substringAfter('=')?.trim() ?: ""
            }
            val cleaned = token.removeSurrounding("\"").let {
                if (it.startsWith("[")) it.substringAfter("[").substringBefore("]")
                else if (it.count { ch -> ch == ':' } == 1) it.substringBefore(":")
                else it
            }
            if (cleaned.isEmpty()) true
            else isLoopbackIp(cleaned) || (allowLan && isPrivateLanIp(cleaned))
        }
    }

    fun scrubSecrets(input: String): String {
        var out = input.replace(Regex("pith_live_[A-Za-z0-9_-]+"), "pith_live_[REDACTED]")
        out = out.replace(Regex("(?i)(bearer\\s+)[^\\s\"',;]+"), "$1[REDACTED]")
        return out
    }

    private fun normalizeMapped(host: String): String {
        return if (host.lowercase().startsWith("::ffff:")) host.substring(7) else host
    }

    private fun parseIpv4(host: String): IntArray? {
        val parts = host.split('.')
        if (parts.size != 4) return null
        val out = IntArray(4)
        for (i in 0..3) {
            val n = parts[i].toIntOrNull() ?: return null
            if (n !in 0..255) return null
            out[i] = n
        }
        return out
    }
}
