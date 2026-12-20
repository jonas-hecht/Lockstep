package de.hecht.lockstep.data

import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.MessageDigest

/** Content validation, see docs/protocol.md "Validation". Checks KeePass files without the master password. */
object Validate {
    data class Invalid(val error: String, val message: String)

    private const val SIG1 = 0x9AA2D903.toInt()
    private const val SIG2 = 0xB54BFB67.toInt()
    private val CIPHER_AES = hex("31c1f2e6bf714350be5805216afc5aff")
    private val CIPHER_TWOFISH = hex("ad68f29f576f4bb9a36ad47af965346c")

    private fun hex(s: String) = ByteArray(s.length / 2) { s.substring(it * 2, it * 2 + 2).toInt(16).toByte() }

    /** Returns null if the content is acceptable. */
    fun validate(name: String, data: ByteArray): Invalid? {
        if (data.isEmpty()) return Invalid("empty_file", "File is empty")
        if (name.lowercase().endsWith(".kdbx")) return kdbx(data)
        return null
    }

    fun kdbx(d: ByteArray): Invalid? {
        val b = ByteBuffer.wrap(d).order(ByteOrder.LITTLE_ENDIAN)
        if (d.size < 8 || b.getInt(0) != SIG1 || b.getInt(4) != SIG2) {
            if (d.size in 4..7 && b.getInt(0) == SIG1) return Invalid("truncated", "File ends inside the KeePass signature")
            return Invalid("not_kdbx", "Not a KeePass 2.x database (wrong signature)")
        }
        if (d.size < 12) return Invalid("truncated", "File ends before the version field")
        val major = b.getShort(10).toInt() and 0xffff
        if (major != 3 && major != 4) return Invalid("unsupported_version", "Unsupported KDBX major version $major")

        val sizeLen = if (major == 4) 4 else 2
        var pos = 12L
        var cipher: ByteArray? = null
        while (true) {
            if (pos + 1 + sizeLen > d.size) return Invalid("truncated", "File ends inside the header")
            val id = d[pos.toInt()].toInt()
            val size = if (sizeLen == 4) b.getInt(pos.toInt() + 1).toLong() and 0xffffffffL
            else (b.getShort(pos.toInt() + 1).toLong() and 0xffffL)
            val start = pos + 1 + sizeLen
            if (start + size > d.size) return Invalid("truncated", "File ends inside a header field")
            if (id == 2 && size == 16L) cipher = d.copyOfRange(start.toInt(), start.toInt() + 16)
            pos = start + size
            if (id == 0) break
        }
        val headerEnd = pos.toInt()

        if (major == 3) {
            val payload = d.size - headerEnd
            if (payload <= 0) return Invalid("truncated", "Database has no encrypted payload")
            val blockCipher = cipher != null && (cipher.contentEquals(CIPHER_AES) || cipher.contentEquals(CIPHER_TWOFISH))
            if (blockCipher && payload % 16 != 0) return Invalid("truncated", "Encrypted payload is not a whole number of cipher blocks")
            return null
        }

        if (headerEnd + 64 > d.size) return Invalid("truncated", "File ends inside the header checksum")
        val actual = MessageDigest.getInstance("SHA-256").apply { update(d, 0, headerEnd) }.digest()
        if (!actual.contentEquals(d.copyOfRange(headerEnd, headerEnd + 32))) return Invalid("header_corrupt", "Header checksum does not match")
        var p = headerEnd.toLong() + 64
        while (true) {
            if (p + 36 > d.size) return Invalid("truncated", "File ends before the final block")
            val len = b.getInt(p.toInt() + 32)
            if (len < 0) return Invalid("invalid_block", "Negative block length")
            p += 36
            if (len == 0) break
            if (p + len > d.size) return Invalid("truncated", "File ends inside a data block")
            p += len
        }
        if (p != d.size.toLong()) return Invalid("trailing_data", "Unexpected data after the final block")
        return null
    }
}
