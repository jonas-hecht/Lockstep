package de.hecht.lockstep.data

import java.time.LocalDateTime
import java.time.format.DateTimeFormatter

/** File name rules, see docs/protocol.md. */
object Names {
    fun isValid(name: String): Boolean {
        if (name.isEmpty() || name.toByteArray(Charsets.UTF_8).size > 200) return false
        if (name == "." || name == ".." || name.startsWith(".")) return false
        if (name.endsWith("~") || name.endsWith(" ") || name.endsWith(".")) return false
        return name.none { it == '/' || it == '\\' || it.code < 0x20 || it.code == 0x7f }
    }

    /** `<stem> (conflict <device> <YYYY-MM-DD HHMMSS>)<ext>` */
    fun conflictName(name: String, device: String, time: LocalDateTime): String {
        val dev = device.map { if (it.isLetterOrDigit() || it == '-' || it == '_') it else '-' }.joinToString("")
        val stamp = time.format(DateTimeFormatter.ofPattern("yyyy-MM-dd HHmmss"))
        val dot = name.lastIndexOf('.')
        val (stem, ext) = if (dot > 0) name.substring(0, dot) to name.substring(dot) else name to ""
        return "$stem (conflict $dev $stamp)$ext"
    }

    /** Turns an arbitrary display name (e.g. from the file picker) into a valid file name. */
    fun sanitize(name: String): String {
        var n = name.map { if (it == '/' || it == '\\' || it.code < 0x20 || it.code == 0x7f) '_' else it }.joinToString("")
        n = n.trimStart('.').trimEnd('~', ' ', '.')
        while (n.toByteArray(Charsets.UTF_8).size > 200) n = n.dropLast(1)
        return n.ifEmpty { "file" }
    }
}
