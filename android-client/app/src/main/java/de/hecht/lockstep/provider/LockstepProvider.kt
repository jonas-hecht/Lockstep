package de.hecht.lockstep.provider

import android.database.Cursor
import android.database.MatrixCursor
import android.os.CancellationSignal
import android.os.Handler
import android.os.HandlerThread
import android.os.ParcelFileDescriptor
import android.provider.DocumentsContract.Document
import android.provider.DocumentsContract.Root
import android.provider.DocumentsProvider
import android.util.Log
import android.webkit.MimeTypeMap
import de.hecht.lockstep.LockstepApp
import de.hecht.lockstep.R
import de.hecht.lockstep.data.LocalStore
import de.hecht.lockstep.data.Names
import de.hecht.lockstep.sync.Notifier
import de.hecht.lockstep.sync.SyncEngine
import de.hecht.lockstep.sync.SyncWorker
import java.io.File
import java.io.FileNotFoundException
import java.util.UUID

/**
 * Exposes the synced files in the system file picker ("Lockstep"), so KeePassDX can open and save
 * the database directly. Writes go to a temp file and are only committed after the writer closed it
 * successfully and the content passed validation.
 */
class LockstepProvider : DocumentsProvider() {
    private val engine: SyncEngine get() = (context!!.applicationContext as LockstepApp).engine
    private val store: LocalStore get() = engine.store
    private val closeHandler by lazy { Handler(HandlerThread("lockstep-provider").apply { start() }.looper) }

    override fun onCreate() = true

    override fun queryRoots(projection: Array<out String>?): Cursor {
        val c = MatrixCursor(projection ?: ROOT_COLUMNS)
        c.newRow().apply {
            add(Root.COLUMN_ROOT_ID, "lockstep")
            add(Root.COLUMN_DOCUMENT_ID, ROOT_DOC)
            add(Root.COLUMN_TITLE, context!!.getString(R.string.app_name))
            add(Root.COLUMN_SUMMARY, engine.settings.serverUrl.removePrefix("https://").removePrefix("http://").ifEmpty { "Not connected" })
            add(Root.COLUMN_FLAGS, Root.FLAG_SUPPORTS_CREATE or Root.FLAG_SUPPORTS_IS_CHILD)
            add(Root.COLUMN_ICON, R.mipmap.ic_launcher)
            add(Root.COLUMN_MIME_TYPES, "*/*")
        }
        return c
    }

    override fun queryDocument(documentId: String, projection: Array<out String>?): Cursor {
        val c = MatrixCursor(projection ?: DOC_COLUMNS)
        if (documentId == ROOT_DOC) {
            c.newRow().apply {
                add(Document.COLUMN_DOCUMENT_ID, ROOT_DOC)
                add(Document.COLUMN_DISPLAY_NAME, context!!.getString(R.string.app_name))
                add(Document.COLUMN_MIME_TYPE, Document.MIME_TYPE_DIR)
                add(Document.COLUMN_FLAGS, Document.FLAG_DIR_SUPPORTS_CREATE)
                add(Document.COLUMN_SIZE, null)
                add(Document.COLUMN_LAST_MODIFIED, null)
            }
        } else {
            addFileRow(c, nameOf(documentId))
        }
        return c
    }

    override fun queryChildDocuments(parentDocumentId: String, projection: Array<out String>?, sortOrder: String?): Cursor {
        val c = MatrixCursor(projection ?: DOC_COLUMNS)
        if (parentDocumentId == ROOT_DOC) store.list().forEach { addFileRow(c, it.name) }
        c.setNotificationUri(context!!.contentResolver, android.provider.DocumentsContract.buildChildDocumentsUri(AUTHORITY, ROOT_DOC))
        return c
    }

    private fun addFileRow(c: MatrixCursor, name: String) {
        val f = store.file(name)
        if (!f.isFile) throw FileNotFoundException(name)
        c.newRow().apply {
            add(Document.COLUMN_DOCUMENT_ID, docId(name))
            add(Document.COLUMN_DISPLAY_NAME, name)
            add(Document.COLUMN_MIME_TYPE, mimeOf(name))
            add(Document.COLUMN_FLAGS, Document.FLAG_SUPPORTS_WRITE or Document.FLAG_SUPPORTS_DELETE)
            add(Document.COLUMN_SIZE, f.length())
            add(Document.COLUMN_LAST_MODIFIED, f.lastModified())
        }
    }

    override fun isChildDocument(parentDocumentId: String, documentId: String) =
        parentDocumentId == ROOT_DOC && documentId.startsWith(PREFIX)

    override fun openDocument(documentId: String, mode: String, signal: CancellationSignal?): ParcelFileDescriptor {
        val name = nameOf(documentId)
        val write = mode.contains('w')
        if (!write) {
            // Make sure the reader gets the newest version (short timeout: works offline too).
            engine.syncWithTimeout(4000)
            val f = store.file(name)
            if (!f.isFile) throw FileNotFoundException(name)
            store.hash(name)?.let { store.markRead(name, it) }
            return ParcelFileDescriptor.open(f, ParcelFileDescriptor.MODE_READ_ONLY)
        }
        val target = store.file(name)
        if (!target.exists()) throw FileNotFoundException(name)
        val tmp = File(store.tmpDir, "edit-" + UUID.randomUUID())
        // Only read-write ("rw") and append modes continue from the existing content. A write-only
        // writer produces the whole file, so it starts empty even for plain "w" (which does not
        // truncate on every Android version and would otherwise leave stale bytes at the end).
        val keepExisting = (mode.contains('r') && !mode.contains('t')) || mode.contains('a')
        val openedHash = synchronized(store.lock) {
            if (keepExisting) target.copyTo(tmp, overwrite = true) else tmp.createNewFile()
            store.hash(name)
        }
        var pfdMode = ParcelFileDescriptor.parseMode(mode)
        if (!keepExisting) pfdMode = pfdMode or ParcelFileDescriptor.MODE_TRUNCATE
        return ParcelFileDescriptor.open(tmp, pfdMode, closeHandler) { error ->
            if (error != null) {
                Log.w(TAG, "writer for $name failed, discarding its data", error)
                tmp.delete()
                Notifier.show(context!!, "Save of $name failed", "The app writing $name reported an error. The previous version was kept.")
                return@open
            }
            onWriteClosed(name, tmp, openedHash)
        }
    }

    private fun onWriteClosed(name: String, tmp: File, openedHash: String?) {
        val ctx = context!!
        when (val r = store.commitWrite(name, tmp, engine.settings.deviceName, openedHash)) {
            LocalStore.WriteResult.Unchanged -> return
            LocalStore.WriteResult.Committed -> Log.i(TAG, "committed write of $name")
            is LocalStore.WriteResult.Rejected -> {
                Log.w(TAG, "rejected damaged write of $name: ${r.reason}")
                Notifier.show(ctx, "Damaged save of $name blocked", "The saved data failed validation (${r.reason}). The previous version was kept and nothing was synced.")
                return
            }
            is LocalStore.WriteResult.StaleConflict -> Log.w(TAG, "stale write of $name saved as ${r.copyName}").also { Notifier.show(
                ctx, "Conflict: $name",
                "$name was updated from another device while it was open. Your changes were saved as \"${r.copyName}\". " +
                    "Open $name and merge the copy (Database → Merge), then delete the copy.",
            ) }
        }
        engine.onFilesChanged()
        engine.syncInBackground()
        SyncWorker.syncSoon(ctx)
    }

    override fun createDocument(parentDocumentId: String, mimeType: String, displayName: String): String {
        if (parentDocumentId != ROOT_DOC || mimeType == Document.MIME_TYPE_DIR) throw UnsupportedOperationException("Folders are not supported")
        var name = Names.sanitize(displayName)
        if (mimeType == "application/x-keepass2" && !name.lowercase().endsWith(".kdbx")) name += ".kdbx"
        var candidate = name
        var i = 1
        // 0-byte placeholder; it is synced once an app writes real content.
        while (!store.add(candidate, ByteArray(0))) {
            val dot = name.lastIndexOf('.')
            candidate = if (dot > 0) "${name.substring(0, dot)} (${i++})${name.substring(dot)}" else "$name (${i++})"
        }
        engine.onFilesChanged()
        return docId(candidate)
    }

    override fun deleteDocument(documentId: String) {
        store.remove(nameOf(documentId))
        engine.onFilesChanged()
        engine.syncInBackground()
        SyncWorker.syncSoon(context!!)
    }

    override fun getDocumentType(documentId: String): String =
        if (documentId == ROOT_DOC) Document.MIME_TYPE_DIR else mimeOf(nameOf(documentId))

    companion object {
        const val AUTHORITY = "de.hecht.lockstep.documents"
        const val ROOT_DOC = "root"
        private const val PREFIX = "file:"
        private const val TAG = "LockstepProvider"
        private val ROOT_COLUMNS = arrayOf(
            Root.COLUMN_ROOT_ID, Root.COLUMN_DOCUMENT_ID, Root.COLUMN_TITLE, Root.COLUMN_SUMMARY,
            Root.COLUMN_FLAGS, Root.COLUMN_ICON, Root.COLUMN_MIME_TYPES,
        )
        private val DOC_COLUMNS = arrayOf(
            Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME, Document.COLUMN_MIME_TYPE,
            Document.COLUMN_FLAGS, Document.COLUMN_SIZE, Document.COLUMN_LAST_MODIFIED,
        )

        fun docId(name: String) = PREFIX + name

        fun nameOf(documentId: String): String {
            if (!documentId.startsWith(PREFIX)) throw FileNotFoundException(documentId)
            val name = documentId.removePrefix(PREFIX)
            if (!Names.isValid(name)) throw FileNotFoundException(documentId)
            return name
        }

        fun mimeOf(name: String): String {
            val ext = name.substringAfterLast('.', "").lowercase()
            if (ext == "kdbx") return "application/x-keepass2"
            return MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext) ?: "application/octet-stream"
        }
    }
}
