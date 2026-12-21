package de.hecht.lockstep.data

import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.FileOutputStream
import java.text.SimpleDateFormat
import java.time.LocalDateTime
import java.util.Date
import java.util.Locale
import java.util.UUID

data class LocalFile(val name: String, val size: Long, val modified: Long, val hash: String)

class LocalChangedException(name: String) : Exception("$name changed locally during sync")

/**
 * The app-private copies of all synced files plus sync state.
 * All mutations go through [lock] so the documents provider and the sync engine never interleave.
 */
class LocalStore(root: File) {
    val filesDir = File(root, "files").apply { mkdirs() }
    private val backupsDir = File(root, "backups").apply { mkdirs() }
    val tmpDir = File(root, "tmp").apply { mkdirs() }
    private val stateFile = File(root, "state.json")
    val lock = Any()

    /** Base hashes: what client and server agreed on at the last sync. */
    private val bases = mutableMapOf<String, String>()
    /** Hash of the content most recently handed out to a reader (e.g. KeePassDX opening the database). */
    private val lastRead = mutableMapOf<String, String>()
    /** The server's files as last seen, so that they can be shown correctly while offline. */
    private var remote: Map<String, RemoteFile> = emptyMap()
    private var stateServer = ""
    private val hashCache = mutableMapOf<String, Triple<Long, Long, String>>()

    init {
        loadState()
    }

    // ---------------- state ----------------

    private fun loadState() {
        runCatching {
            val o = JSONObject(stateFile.readText())
            stateServer = o.optString("server")
            o.optJSONObject("bases")?.let { b -> b.keys().forEach { bases[it] = b.getString(it) } }
            o.optJSONObject("lastRead")?.let { b -> b.keys().forEach { lastRead[it] = b.getString(it) } }
            o.optJSONArray("remote")?.let { a -> remote = List(a.length()) { RemoteFile.from(a.getJSONObject(it)) }.associateBy { it.name } }
        }
    }

    private fun saveState() {
        val o = JSONObject()
            .put("server", stateServer)
            .put("bases", JSONObject(bases as Map<*, *>))
            .put("lastRead", JSONObject(lastRead as Map<*, *>))
            .put("remote", JSONArray(remote.values.map { it.toJson() }))
        writeAtomic(stateFile, o.toString(2).toByteArray())
    }

    /** Forgets all bases and the server's file list when the server changes (files then get merged like a first sync). */
    fun bindServer(serverUrl: String) = synchronized(lock) {
        if (stateServer != serverUrl) {
            stateServer = serverUrl
            bases.clear()
            remote = emptyMap()
            saveState()
        }
    }

    fun base(name: String): String? = synchronized(lock) { bases[name] }
    fun baseNames(): Set<String> = synchronized(lock) { bases.keys.toSet() }

    fun setBase(name: String, hash: String?) = synchronized(lock) {
        val old = bases[name]
        if (hash == null) bases.remove(name) else bases[name] = hash
        if (old != hash) saveState()
    }

    fun remote(): Map<String, RemoteFile> = synchronized(lock) { remote }

    fun setRemote(files: Map<String, RemoteFile>) = synchronized(lock) {
        if (remote != files) {
            remote = files
            saveState()
        }
    }

    fun markRead(name: String, hash: String) = synchronized(lock) {
        if (lastRead[name] != hash) {
            lastRead[name] = hash
            saveState()
        }
    }

    // ---------------- files ----------------

    fun file(name: String) = File(filesDir, name)

    fun list(): List<LocalFile> = synchronized(lock) {
        filesDir.listFiles().orEmpty()
            .filter { it.isFile && Names.isValid(it.name) }
            .map { LocalFile(it.name, it.length(), it.lastModified(), hashOf(it)) }
            .sortedBy { it.name.lowercase() }
    }

    fun get(name: String): LocalFile? = synchronized(lock) {
        val f = file(name)
        if (f.isFile) LocalFile(name, f.length(), f.lastModified(), hashOf(f)) else null
    }

    private fun hashOf(f: File): String {
        val key = Triple(f.length(), f.lastModified(), "")
        hashCache[f.name]?.let { if (it.first == key.first && it.second == key.second) return it.third }
        val h = sha256Hex(f.readBytes())
        hashCache[f.name] = Triple(key.first, key.second, h)
        return h
    }

    fun hash(name: String): String? = synchronized(lock) { file(name).takeIf { it.isFile }?.let { hashOf(it) } }

    fun read(name: String): ByteArray? = synchronized(lock) { file(name).takeIf { it.isFile }?.readBytes() }

    /** Atomically replaces [name] with [data] if its content still hashes to [expected] (null = must not exist). */
    fun replace(name: String, data: ByteArray, expected: String?) = synchronized(lock) {
        if (hash(name) != expected) throw LocalChangedException(name)
        if (expected != null) backup(name)
        val tmp = File(tmpDir, UUID.randomUUID().toString())
        writeFully(tmp, data)
        if (!tmp.renameTo(file(name))) {
            tmp.delete()
            throw java.io.IOException("Cannot write $name")
        }
        hashCache.remove(name)
    }

    fun delete(name: String, expected: String) = synchronized(lock) {
        if (hash(name) != expected) throw LocalChangedException(name)
        backup(name)
        file(name).delete()
        hashCache.remove(name)
    }

    sealed interface WriteResult {
        data object Unchanged : WriteResult
        data object Committed : WriteResult
        data class Rejected(val reason: String) : WriteResult
        data class StaleConflict(val copyName: String) : WriteResult
    }

    /**
     * Commits content an app wrote through the documents provider. Damaged content never replaces
     * the file. If the file changed (by sync) since the writer last read it, the written content is
     * saved as a conflict copy instead of overwriting the newer version.
     */
    fun commitWrite(name: String, tmp: File, deviceName: String, openedHash: String?): WriteResult = synchronized(lock) {
        try {
            val data = tmp.readBytes()
            val newHash = sha256Hex(data)
            val current = hash(name)
            if (newHash == current) return WriteResult.Unchanged
            Validate.validate(name, data)?.let {
                val dir = File(backupsDir, name).apply { mkdirs() }
                writeFully(File(dir, "rejected-${stamp()}-${newHash.take(12)}"), data)
                return WriteResult.Rejected(it.message)
            }
            val read = lastRead[name]
            val stale = (read != null && current != read) || current != openedHash
            if (current != null && stale) {
                val copy = Names.conflictName(name, deviceName, LocalDateTime.now())
                writeFully(file(copy), data)
                return WriteResult.StaleConflict(copy)
            }
            if (current != null) backup(name)
            if (!tmp.renameTo(file(name))) throw java.io.IOException("Cannot write $name")
            hashCache.remove(name)
            lastRead[name] = newHash
            saveState()
            WriteResult.Committed
        } finally {
            tmp.delete()
        }
    }

    /** Adds a file (e.g. imported via the picker). Returns false if the name is taken. */
    fun add(name: String, data: ByteArray): Boolean = synchronized(lock) {
        if (file(name).exists()) return false
        val tmp = File(tmpDir, UUID.randomUUID().toString())
        writeFully(tmp, data)
        tmp.renameTo(file(name))
    }

    /** Deletion requested by the user / a documents client (kept in backups). */
    fun remove(name: String) = synchronized(lock) {
        if (file(name).exists()) {
            backup(name)
            file(name).delete()
            hashCache.remove(name)
        }
    }

    private fun backup(name: String) {
        val src = file(name)
        if (!src.isFile) return
        val dir = File(backupsDir, name).apply { mkdirs() }
        writeFully(File(dir, "${stamp()}-${hashOf(src).take(12)}"), src.readBytes())
        dir.listFiles().orEmpty().filter { !it.name.startsWith("rejected-") }.sortedBy { it.name }.dropLast(KEEP_BACKUPS).forEach { it.delete() }
    }

    private fun stamp() = SimpleDateFormat("yyyyMMdd-HHmmss-SSS", Locale.US).format(Date())

    companion object {
        const val KEEP_BACKUPS = 20

        fun writeFully(f: File, data: ByteArray) {
            FileOutputStream(f).use {
                it.write(data)
                it.fd.sync()
            }
        }

        fun writeAtomic(f: File, data: ByteArray) {
            val tmp = File(f.parentFile, ".${f.name}.tmp")
            writeFully(tmp, data)
            if (!tmp.renameTo(f)) throw java.io.IOException("Cannot write ${f.name}")
        }
    }
}
