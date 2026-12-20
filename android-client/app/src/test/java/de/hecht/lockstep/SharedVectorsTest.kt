package de.hecht.lockstep

import de.hecht.lockstep.data.Action
import de.hecht.lockstep.data.Names
import de.hecht.lockstep.data.Validate
import de.hecht.lockstep.data.decide
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.time.LocalDateTime

/** Runs the cross-component test vectors in /test-vectors. */
class SharedVectorsTest {
    private val vectors: File = generateSequence(File("").absoluteFile) { it.parentFile }
        .map { File(it, "test-vectors") }.first { it.isDirectory }

    @Test
    fun kdbxVectors() {
        val cases = JSONObject(File(vectors, "kdbx/manifest.json").readText()).getJSONArray("cases")
        assertTrue(cases.length() > 10)
        for (i in 0 until cases.length()) {
            val c = cases.getJSONObject(i)
            val file = c.getString("file")
            val result = Validate.validate(file, File(vectors, "kdbx/$file").readBytes())
            if (c.getBoolean("valid")) assertNull(file, result) else assertEquals(file, c.getString("error"), result?.error)
        }
    }

    @Test
    fun decisionVectors() {
        val cases = JSONObject(File(vectors, "sync/decisions.json").readText()).getJSONArray("cases")
        for (i in 0 until cases.length()) {
            val c = cases.getJSONObject(i)
            fun opt(k: String) = if (c.isNull(k)) null else c.getString(k)
            val expected = Action.valueOf(c.getString("action").uppercase())
            assertEquals(c.getString("name"), expected, decide(opt("base"), opt("local"), opt("remote")))
        }
    }

    @Test
    fun names() {
        assertTrue(Names.isValid("Passwords.kdbx"))
        assertFalse(Names.isValid(".hidden"))
        assertFalse(Names.isValid("a/b"))
        assertEquals(
            "Passwords (conflict Pixel-7a 2026-12-20 090507).kdbx",
            Names.conflictName("Passwords.kdbx", "Pixel 7a", LocalDateTime.of(2026, 12, 20, 9, 5, 7)),
        )
        assertEquals("evil_name", Names.sanitize("evil/name"))
        assertEquals("x.kdbx", Names.sanitize(".x.kdbx"))
    }
}
