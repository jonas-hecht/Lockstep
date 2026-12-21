package de.hecht.lockstep.sync

import android.content.Context
import android.util.Log
import de.hecht.lockstep.data.Action
import de.hecht.lockstep.data.Api
import de.hecht.lockstep.data.ApiException
import de.hecht.lockstep.data.LocalChangedException
import de.hecht.lockstep.data.LocalStore
import de.hecht.lockstep.data.Names
import de.hecht.lockstep.data.Settings
import de.hecht.lockstep.data.Validate
import de.hecht.lockstep.data.decide
import de.hecht.lockstep.data.sha256Hex
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import java.time.LocalDateTime
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.locks.ReentrantLock

enum class Phase { NOT_CONFIGURED, IDLE, SYNCING, OFFLINE, ERROR }

enum class FileSyncState { SYNCED, PENDING, ERROR }

data class FileRow(
    val name: String,
    val size: Long,
    val createdAt: Long?,
    val modifiedAt: Long?,
    val modifiedBy: String?,
    val versionCount: Long,
    val sha256: String?,
    val state: FileSyncState,
    val error: String?,
)

data class SyncStatus(
    val phase: Phase = Phase.NOT_CONFIGURED,
    val message: String = "",
    val lastSync: Long? = null,
    val files: List<FileRow> = emptyList(),
)

/** Runs sync passes (docs/protocol.md "Sync algorithm"). Thread-safe; passes never overlap. */
class SyncEngine(private val context: Context, val store: LocalStore, val settings: Settings) {
    private val _status = MutableStateFlow(SyncStatus())
    val status: StateFlow<SyncStatus> = _status.asStateFlow()
    private val passLock = ReentrantLock()
    private val fileErrors = mutableMapOf<String, String>()
    private val notified = mutableSetOf<String>()
    private val executor = Executors.newCachedThreadPool()

    /** Called after files change locally, e.g. from the documents provider. */
    var onFilesChanged: () -> Unit = {}

    init {
        publishFiles()
    }

    fun api(): Api? = settings.token?.let { Api(settings.serverUrl, it) }

    /** Runs a full sync. Returns true on success (incl. per-file errors), false on network/auth problems. */
    fun sync(): Boolean {
        passLock.lock()
        try {
            return syncLocked()
        } finally {
            passLock.unlock()
        }
    }

    /** Sync, but give up waiting after [timeoutMs] (used before handing a file to another app). */
    fun syncWithTimeout(timeoutMs: Long): Boolean = runCatching {
        executor.submit<Boolean> { sync() }.get(timeoutMs, TimeUnit.MILLISECONDS)
    }.getOrDefault(false)

    fun syncInBackground() {
        executor.execute { sync() }
    }

    private fun syncLocked(): Boolean {
        val api = api()
        if (!settings.isConfigured || api == null) {
            _status.value = SyncStatus(Phase.NOT_CONFIGURED, "Not connected")
            return false
        }
        store.bindServer(settings.serverUrl)
        _status.value = _status.value.copy(phase = Phase.SYNCING, message = "Syncing…")
        try {
            var attempt = 0
            while (pass(api) && attempt++ < 3) Log.i(TAG, "retrying pass after a concurrent change")
            val errors = fileErrors.entries.joinToString("\n") { "${it.key}: ${it.value}" }
            _status.value = _status.value.copy(
                phase = if (errors.isEmpty()) Phase.IDLE else Phase.ERROR,
                message = if (errors.isEmpty()) "All files are up to date" else errors,
                lastSync = System.currentTimeMillis(),
            )
            publishFiles()
            return true
        } catch (e: ApiException.Unauthorized) {
            _status.value = _status.value.copy(phase = Phase.ERROR, message = "Login expired or revoked. Please log in again in Settings.")
        } catch (e: ApiException) {
            _status.value = _status.value.copy(phase = Phase.OFFLINE, message = e.message ?: "Server not reachable")
        } catch (e: Exception) {
            Log.e(TAG, "sync failed", e)
            _status.value = _status.value.copy(phase = Phase.ERROR, message = e.message ?: e.javaClass.simpleName)
        }
        publishFiles()
        return false
    }

    /** One pass over all files. Returns true if something changed concurrently and the pass should be retried. */
    private fun pass(api: Api): Boolean {
        val remote = api.list().associateBy { it.name }
        store.setRemote(remote)
        val local = store.list()
        // 0-byte files are placeholders of documents still being created: leave them alone.
        val placeholders = local.filter { it.size == 0L }.map { it.name }.toSet()
        val localHashes = local.filter { it.size > 0 }.associate { it.name to it.hash }
        val names = (localHashes.keys + remote.keys + store.baseNames()).toSortedSet() - placeholders
        fileErrors.keys.retainAll(names)
        var retry = false
        var changedLocally = false
        for (name in names) {
            if (!Names.isValid(name)) continue
            val l = localHashes[name]
            val r = remote[name]?.takeIf { !it.deleted }?.sha256
            val b = store.base(name)
            val action = decide(b, l, r)
            if (action != Action.IN_SYNC) Log.i(TAG, "$name: $action")
            try {
                when (action) {
                    Action.IN_SYNC -> store.setBase(name, l)
                    Action.DOWNLOAD -> {
                        val data = api.download(name, r)
                        Validate.validate(name, data)?.let { throw IllegalStateException("server copy failed validation (${it.message}), not applied") }
                        store.replace(name, data, l)
                        store.setBase(name, r)
                        changedLocally = true
                    }
                    Action.DELETE_LOCAL -> {
                        store.delete(name, l!!)
                        store.setBase(name, null)
                        changedLocally = true
                    }
                    Action.UPLOAD, Action.CREATE -> {
                        val data = store.read(name) ?: run { retry = true; null }
                        if (data != null) {
                            if (sha256Hex(data) != l) {
                                retry = true
                            } else {
                                Validate.validate(name, data)?.let { throw IllegalStateException("not uploaded, the local file looks damaged: ${it.message}") }
                                try {
                                    val uploaded = api.upload(name, data, if (action == Action.UPLOAD) b else null)
                                    store.setBase(name, l)
                                    store.setRemote(store.remote() + (name to uploaded))
                                } catch (e: ApiException.Conflict) {
                                    retry = true
                                }
                            }
                        }
                    }
                    Action.DELETE_REMOTE -> try {
                        api.delete(name, b!!)
                        store.setBase(name, null)
                        store.setRemote(store.remote() - name)
                    } catch (e: ApiException.NotFound) {
                        store.setBase(name, null)
                    } catch (e: ApiException.Conflict) {
                        retry = true
                    }
                    Action.CONFLICT -> {
                        resolveConflict(api, name, l!!, r!!)
                        changedLocally = true
                    }
                }
                fileErrors.remove(name)
            } catch (e: ApiException.Rejected) {
                fileError(name, e.message ?: "rejected")
            } catch (e: ApiException.NotFound) {
                retry = true
            } catch (e: LocalChangedException) {
                retry = true
            } catch (e: IllegalStateException) {
                fileError(name, e.message ?: "error")
            }
        }
        if (changedLocally) onFilesChanged()
        return retry
    }

    private fun resolveConflict(api: Api, name: String, local: String, remote: String) {
        val data = store.read(name) ?: throw LocalChangedException(name)
        if (sha256Hex(data) != local) throw LocalChangedException(name)
        if (Validate.validate(name, data) == null) {
            val copy = Names.conflictName(name, settings.deviceName, LocalDateTime.now())
            try {
                val uploaded = api.upload(copy, data, null)
                store.setRemote(store.remote() + (copy to uploaded))
            } catch (_: ApiException.Conflict) {
            }
            store.replace(copy, data, null)
            store.setBase(copy, local)
            Notifier.show(
                context, "Conflict: $name",
                "$name was changed here and on another device. Your version was kept as \"$copy\". " +
                    "Merge it in KeePassDX (Database → Merge), then delete the copy.",
            )
        } else {
            Notifier.show(context, "Damaged file replaced", "The local $name failed validation. It was backed up and replaced by the server's version.")
        }
        val fresh = api.download(name, remote)
        Validate.validate(name, fresh)?.let { throw IllegalStateException("server copy failed validation (${it.message}), not applied") }
        store.replace(name, fresh, local)
        store.setBase(name, remote)
    }

    private fun fileError(name: String, msg: String) {
        Log.w(TAG, "$name: $msg")
        fileErrors[name] = msg
        if (notified.add("$name\u0000$msg")) Notifier.show(context, "Not synced: $name", msg)
    }

    fun publishFiles() {
        val local = store.list().associateBy { it.name }
        val remote = store.remote()
        val names = (local.keys + remote.filterValues { !it.deleted }.keys).toSortedSet(String.CASE_INSENSITIVE_ORDER)
        val rows = names.map { name ->
            val r = remote[name]?.takeIf { !it.deleted }
            val l = local[name]
            FileRow(
                name = name,
                size = r?.size ?: l?.size ?: 0,
                createdAt = r?.createdAt,
                modifiedAt = r?.modifiedAt ?: l?.modified,
                modifiedBy = r?.modifiedBy,
                versionCount = r?.versionCount ?: 0,
                sha256 = l?.hash ?: r?.sha256,
                state = when {
                    fileErrors.containsKey(name) -> FileSyncState.ERROR
                    l != null && l.hash == r?.sha256 -> FileSyncState.SYNCED
                    else -> FileSyncState.PENDING
                },
                error = fileErrors[name],
            )
        }
        _status.value = _status.value.copy(files = rows)
    }

    fun resetStatus() {
        store.setRemote(emptyMap())
        fileErrors.clear()
        _status.value = SyncStatus()
        publishFiles()
    }

    companion object {
        private const val TAG = "LockstepSync"
    }
}
