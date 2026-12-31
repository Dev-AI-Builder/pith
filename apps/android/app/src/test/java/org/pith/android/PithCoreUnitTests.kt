package org.pith.android

import org.junit.Assert.*
import org.junit.Test
import java.io.ByteArrayInputStream
import java.net.InetAddress
import java.nio.ByteBuffer
import java.nio.ByteOrder

class PithCoreUnitTests {
    @Test
    fun lanOnlyPolicyBlocksWildcardAndPublicIps() {
        assertTrue(PithPolicy.validateBind("127.0.0.1", 1234, false).isSuccess)
        assertTrue(PithPolicy.validateBind("192.168.1.40", 1234, true).isSuccess)
        assertTrue(PithPolicy.validateBind("10.0.0.5", 1234, true).isSuccess)
        assertTrue(PithPolicy.validateBind("172.16.0.1", 1234, true).isSuccess)

        assertTrue(PithPolicy.validateBind("0.0.0.0", 1234, true).isFailure)
        assertTrue(PithPolicy.validateBind("::", 1234, true).isFailure)
        assertTrue(PithPolicy.validateBind("8.8.8.8", 1234, true).isFailure)
        assertTrue(PithPolicy.validateBind("100.64.0.1", 1234, true).isFailure)
        assertTrue(PithPolicy.validateBind("192.168.1.40", 1234, false).isFailure)
        assertTrue(PithPolicy.validateBind("127.0.0.1", 0, false).isFailure)

        assertFalse(PithPolicy.isAllowedPeer(InetAddress.getByName("8.8.8.8"), true))
        assertTrue(PithPolicy.isAllowedPeer(InetAddress.getByName("192.168.1.9"), true))
        assertFalse(PithPolicy.isAllowedPeer(InetAddress.getByName("192.168.1.9"), false))

        assertTrue(PithPolicy.validateForwardedHeader("192.168.1.10", true))
        assertFalse(PithPolicy.validateForwardedHeader("192.168.1.10, 203.0.113.5", true))
    }

    @Test
    fun secretScrubberRedactsKeysAndBearerTokens() {
        val raw = "auth failed for pith_live_1234567890abcdef and Bearer secret_xyz"
        val cleaned = PithPolicy.scrubSecrets(raw)
        assertFalse(cleaned.contains("1234567890abcdef"))
        assertFalse(cleaned.contains("secret_xyz"))
        assertTrue(cleaned.contains("pith_live_[REDACTED]"))
        assertTrue(cleaned.contains("Bearer [REDACTED]"))
    }

    @Test
    fun ggufParserReadsMetadataAndRejectsInvalidMagic() {
        val buf = ByteBuffer.allocate(512).order(ByteOrder.LITTLE_ENDIAN)
        fun putStr(s: String) {
            val bytes = s.toByteArray(Charsets.UTF_8)
            buf.putLong(bytes.size.toLong())
            buf.put(bytes)
        }
        buf.put("GGUF".toByteArray())
        buf.putInt(3)
        buf.putLong(0)
        buf.putLong(4)

        putStr("general.architecture"); buf.putInt(8); putStr("llama")
        putStr("general.name"); buf.putInt(8); putStr("TestModel")
        putStr("general.file_type"); buf.putInt(4); buf.putInt(15)
        putStr("llama.context_length"); buf.putInt(4); buf.putInt(4096)

        val bytes = buf.array().copyOf(buf.position())
        val parsed = GgufParser.parse(ByteArrayInputStream(bytes), bytes.size.toLong()).getOrThrow()
        assertEquals(3, parsed.version)
        assertEquals("llama", parsed.architecture)
        assertEquals("TestModel", parsed.modelName)
        assertEquals("Q4_K_M", parsed.quantization)
        assertEquals(4096, parsed.contextLength)

        val bad = GgufParser.parse(ByteArrayInputStream("NOTG1234".toByteArray()), 8)
        assertTrue(bad.isFailure)
    }

    @Test
    fun keyCryptoGeneratesHashedConstantTimeKeys() {
        val (full, prefix, hash) = KeyCrypto.generateKey()
        assertTrue(full.startsWith("pith_live_"))
        assertTrue(prefix.startsWith("pith_live_"))
        assertEquals(64, hash.length)
        assertNotEquals(full, hash)
        assertTrue(KeyCrypto.constantTimeEquals(hash, KeyCrypto.sha256(full)))
        assertFalse(KeyCrypto.constantTimeEquals(hash, KeyCrypto.sha256("wrong")))
    }
}
