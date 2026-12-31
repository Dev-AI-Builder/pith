package org.pith.android

import java.io.DataInputStream
import java.io.EOFException
import java.io.InputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder

data class GgufMetadata(
    val version: Int,
    val tensorCount: Long,
    val architecture: String?,
    val modelName: String?,
    val quantization: String?,
    val contextLength: Int?,
    val chatTemplate: String?,
    val sizeBytes: Long
)

/**
 * Pure-Kotlin bounds-checked GGUF v2/v3 metadata reader (never loads tensor weights into RAM).
 */
object GgufParser {
    private const val MAX_STRING_BYTES = 2 * 1024 * 1024
    private const val MAX_KV_COUNT = 8192L
    private const val MAX_ARRAY_ITEMS = 512_000L

    fun parse(input: InputStream, sizeBytes: Long): Result<GgufMetadata> = runCatching {
        val data = DataInputStream(input)
        val magic = ByteArray(4)
        data.readFully(magic)
        if (!magic.contentEquals(byteArrayOf('G'.code.toByte(), 'G'.code.toByte(), 'U'.code.toByte(), 'F'.code.toByte()))) {
            error("Invalid GGUF file: missing 'GGUF' magic header")
        }
        val version = readU32(data)
        if (version != 2 && version != 3) error("Unsupported GGUF version: $version")
        val tensorCount = readU64(data)
        val kvCount = readU64(data)
        if (kvCount > MAX_KV_COUNT) error("GGUF metadata entry count exceeds limit: $kvCount")

        val strings = mutableMapOf<String, String>()
        val ints = mutableMapOf<String, Long>()

        for (i in 0 until kvCount) {
            val key = readString(data)
            val valType = readU32(data)
            when (valType) {
                8 -> {
                    val v = readString(data)
                    if (key == "general.architecture" || key == "general.name" || key == "tokenizer.chat_template") {
                        strings[key] = v
                    }
                }
                4 -> {
                    val v = readU32(data).toLong() and 0xFFFFFFFFL
                    if (isInterestingInt(key)) ints[key] = v
                }
                5 -> {
                    val v = readU32(data).toLong()
                    if (v >= 0 && isInterestingInt(key)) ints[key] = v
                }
                10 -> {
                    val v = readU64(data)
                    if (isInterestingInt(key)) ints[key] = v
                }
                else -> skipValue(data, valType)
            }
        }

        val arch = strings["general.architecture"]
        val ctx = if (arch != null) ints["$arch.context_length"]?.toInt()
        else ints.entries.firstOrNull { it.key.endsWith(".context_length") }?.value?.toInt()
        val quant = ints["general.file_type"]?.let(::fileTypeLabel)

        GgufMetadata(
            version = version,
            tensorCount = tensorCount,
            architecture = arch,
            modelName = strings["general.name"],
            quantization = quant,
            contextLength = ctx,
            chatTemplate = strings["tokenizer.chat_template"],
            sizeBytes = sizeBytes
        )
    }

    private fun isInterestingInt(key: String) =
        key == "general.file_type" || key.endsWith(".context_length")

    private fun fileTypeLabel(ft: Long): String = when (ft) {
        0L -> "F32"; 1L -> "F16"; 2L -> "Q4_0"; 3L -> "Q4_1"; 7L -> "Q8_0"
        8L -> "Q5_0"; 9L -> "Q5_1"; 10L -> "Q2_K"; 11L -> "Q3_K_S"; 12L -> "Q3_K_M"
        13L -> "Q3_K_L"; 14L -> "Q4_K_S"; 15L -> "Q4_K_M"; 16L -> "Q5_K_S"
        17L -> "Q5_K_M"; 18L -> "Q6_K"; 19L -> "IQ2_XXS"; 20L -> "IQ2_XS"
        else -> "UNKNOWN"
    }

    private fun skipValue(data: DataInputStream, valType: Int) {
        when (valType) {
            0, 1, 7 -> skipFully(data, 1)
            2, 3 -> skipFully(data, 2)
            4, 5, 6 -> skipFully(data, 4)
            8 -> { readString(data) }
            9 -> {
                val elemType = readU32(data)
                val count = readU64(data)
                if (count > MAX_ARRAY_ITEMS) error("GGUF array length exceeds safety limit")
                for (j in 0 until count) skipValue(data, elemType)
            }
            10, 11, 12 -> skipFully(data, 8)
            else -> error("Unknown GGUF value type: $valType")
        }
    }

    private fun readString(data: DataInputStream): String {
        val len = readU64(data)
        if (len < 0 || len > MAX_STRING_BYTES) error("GGUF string length out of bounds: $len")
        val buf = ByteArray(len.toInt())
        data.readFully(buf)
        return String(buf, Charsets.UTF_8)
    }

    private fun skipFully(data: DataInputStream, n: Long) {
        var remaining = n
        while (remaining > 0) {
            val skipped = data.skip(remaining)
            if (skipped <= 0) {
                if (data.read() == -1) throw EOFException("Unexpected EOF in GGUF")
                remaining -= 1
            } else {
                remaining -= skipped
            }
        }
    }

    private fun readU32(data: DataInputStream): Int {
        val b = ByteArray(4)
        data.readFully(b)
        return ByteBuffer.wrap(b).order(ByteOrder.LITTLE_ENDIAN).int
    }

    private fun readU64(data: DataInputStream): Long {
        val b = ByteArray(8)
        data.readFully(b)
        return ByteBuffer.wrap(b).order(ByteOrder.LITTLE_ENDIAN).long
    }
}
