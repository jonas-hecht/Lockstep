package de.hecht.lockstep.ui

import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.repeatOnLifecycle
import de.hecht.lockstep.LockstepApp
import de.hecht.lockstep.sync.SyncEngine
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

sealed interface Screen {
    data object Files : Screen
    data object Settings : Screen
    data class Details(val name: String) : Screen
}

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val permissions = buildList {
            if (Build.VERSION.SDK_INT >= 33) add(Manifest.permission.POST_NOTIFICATIONS)
            // Android 17+: without it, connections to a server in the LAN silently time out.
            if (Build.VERSION.SDK_INT >= 37) add(Manifest.permission.ACCESS_LOCAL_NETWORK)
        }.filter { checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED }
        if (permissions.isNotEmpty()) {
            registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {}.launch(permissions.toTypedArray())
        }
        val engine = (application as LockstepApp).engine
        setContent {
            LockstepTheme {
                App(engine)
            }
        }
    }
}

@Composable
fun App(engine: SyncEngine) {
    var configured by remember { mutableStateOf(engine.settings.isConfigured) }
    var screen by remember { mutableStateOf<Screen>(Screen.Files) }
    val status by engine.status.collectAsStateWithLifecycle()

    // While the app is visible: sync now and every 30 s.
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(configured) {
        if (!configured) return@LaunchedEffect
        lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            while (true) {
                withContext(Dispatchers.IO) { engine.sync() }
                delay(30_000)
            }
        }
    }

    if (!configured) {
        SetupScreen(engine, onConnected = { configured = true; screen = Screen.Files })
        return
    }
    BackHandler(enabled = screen != Screen.Files) { screen = Screen.Files }
    when (val s = screen) {
        Screen.Files -> FilesScreen(engine, status, onOpen = { screen = Screen.Details(it) }, onSettings = { screen = Screen.Settings })
        Screen.Settings -> SettingsScreen(engine, onBack = { screen = Screen.Files }, onLoggedOut = { configured = false })
        is Screen.Details -> DetailsScreen(engine, status, s.name, onBack = { screen = Screen.Files })
    }
}
