package de.hecht.lockstep

import de.hecht.lockstep.data.LocalChangedException
import de.hecht.lockstep.data.LocalStore
import de.hecht.lockstep.data.LocalStore.WriteResult
import de.hecht.lockstep.data.RemoteFile
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.nio.file.Files

class LocalStoreTest {
    private val vectors: File = generateSequence(File("").absoluteFile) { it.parentFile }
        .map { File(it, "test-vectors/kdbx") }.first { it.isDirectory }
    private val v3 = File(vectors, "valid-kdbx3.kdbx").readBytes()
    private val v4 = File(vectors, "valid-kdbx4.kdbx").readBytes()
    private val store = LocalStore(Files.createTempDirectory("lockstep").toFile())

    private fun tmp(data: ByteArray) = File(store.tmpDir, "w-${System.nanoTime()}").apply { writeBytes(data) }

    @Test
    fun damagedWritesNeverReplaceTheFile() {
        store.add("db.kdbx", v4)
        val h = store.hash("db.kdbx")
        val r = store.commitWrite("db.kdbx", tmp(File(vectors, "kdbx4-truncated-half.kdbx").readBytes()), "phone", h)
        assertTrue(r is WriteResult.Rejected)
        assertArrayEquals(v4, store.read("db.kdbx"))
    }

    @Test
    fun goodWritesAreCommitted() {
        store.add("db.kdbx", v4)
        val h = store.hash("db.kdbx")!!
        store.markRead("db.kdbx", h)
        assertEquals(WriteResult.Committed, store.commitWrite("db.kdbx", tmp(v3), "phone", h))
        assertArrayEquals(v3, store.read("db.kdbx"))
        // a second save without re-reading is fine: the writer's own content is what it last saw
        assertEquals(WriteResult.Unchanged, store.commitWrite("db.kdbx", tmp(v3), "phone", store.hash("db.kdbx")))
    }

    @Test
    fun staleWritesBecomeConflictCopies() {
        store.add("db.kdbx", v4)
        val opened = store.hash("db.kdbx")!!
        store.markRead("db.kdbx", opened)              // KeePassDX opens the database
        store.replace("db.kdbx", v3, opened)          // sync downloads a newer version meanwhile
        val r = store.commitWrite("db.kdbx", tmp(v4 + byteArrayOf()), "phone", store.hash("db.kdbx"))
        // v4 content is identical to the original -> but differs from current (v3) and was based on a stale read
        assertTrue(r.toString(), r is WriteResult.StaleConflict)
        assertArrayEquals(v3, store.read("db.kdbx"))
        assertArrayEquals(v4, store.read((r as WriteResult.StaleConflict).copyName))
    }

    @Test
    fun serverFileListSurvivesARestartUntilTheServerChanges() {
        val root = Files.createTempDirectory("lockstep").toFile()
        val files = listOf(
            RemoteFile("db.kdbx", "abc", 10, false, 1, 2, "laptop", 3, 4),
            RemoteFile("gone.txt", null, 0, true, 1, 2, "laptop", 5, 2),
        ).associateBy { it.name }
        LocalStore(root).apply {
            bindServer("https://one")
            setBase("db.kdbx", "abc")
            setRemote(files)
        }
        val restarted = LocalStore(root)
        assertEquals(files, restarted.remote())
        assertEquals("abc", restarted.base("db.kdbx"))
        restarted.bindServer("https://one")
        assertEquals(files, restarted.remote())
        restarted.bindServer("https://two")
        assertTrue(LocalStore(root).remote().isEmpty())
    }

    @Test(expected = LocalChangedException::class)
    fun replaceChecksExpectedContent() {
        store.add("a.txt", "one".toByteArray())
        store.replace("a.txt", "two".toByteArray(), "wrong-hash")
    }
}
