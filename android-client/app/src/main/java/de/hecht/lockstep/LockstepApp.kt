package de.hecht.lockstep

import android.Manifest
import android.app.Application
import android.content.pm.PackageManager
import android.os.Build
import android.provider.DocumentsContract
import de.hecht.lockstep.data.LocalStore
import de.hecht.lockstep.data.Settings
import de.hecht.lockstep.data.localNetworkBlocked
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
        if (Build.VERSION.SDK_INT >= 37) {
            localNetworkBlocked = {
                checkSelfPermission(Manifest.permission.ACCESS_LOCAL_NETWORK) != PackageManager.PERMISSION_GRANTED
            }
        }
        engine = SyncEngine(this, LocalStore(File(filesDir, "lockstep")), Settings(this))
        engine.onFilesChanged = {
            contentResolver.notifyChange(DocumentsContract.buildChildDocumentsUri(LockstepProvider.AUTHORITY, LockstepProvider.ROOT_DOC), null)
            engine.publishFiles()
        }
        if (engine.settings.isConfigured) SyncWorker.schedulePeriodic(this)
    }
}
