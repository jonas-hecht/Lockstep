package de.hecht.lockstep

import android.app.Application
import android.provider.DocumentsContract
import de.hecht.lockstep.data.LocalStore
import de.hecht.lockstep.data.Settings
import de.hecht.lockstep.provider.LockstepProvider
import de.hecht.lockstep.sync.Notifier
import de.hecht.lockstep.sync.SyncEngine
import de.hecht.lockstep.sync.SyncWorker
import java.io.File

class LockstepApp : Application() {
    lateinit var engine: SyncEngine
        private set

    override fun onCreate() {
        super.onCreate()
        Notifier.createChannel(this)
        engine = SyncEngine(this, LocalStore(File(filesDir, "lockstep")), Settings(this))
        engine.onFilesChanged = {
            contentResolver.notifyChange(DocumentsContract.buildChildDocumentsUri(LockstepProvider.AUTHORITY, LockstepProvider.ROOT_DOC), null)
            engine.publishFiles()
        }
        if (engine.settings.isConfigured) SyncWorker.schedulePeriodic(this)
    }
}
