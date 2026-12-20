package de.hecht.lockstep.ui

import android.net.Uri
import android.provider.OpenableColumns
import android.text.format.DateUtils
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import de.hecht.lockstep.R
import de.hecht.lockstep.data.Api
import de.hecht.lockstep.data.Names
import de.hecht.lockstep.data.Validate
import de.hecht.lockstep.data.Version
import de.hecht.lockstep.sync.FileRow
import de.hecht.lockstep.sync.FileSyncState
import de.hecht.lockstep.sync.Phase
import de.hecht.lockstep.sync.SyncEngine
import de.hecht.lockstep.sync.SyncStatus
import de.hecht.lockstep.sync.SyncWorker
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.text.DateFormat
import java.util.Date

// ---------------------------------------------------------------- helpers

fun formatSize(n: Long): String = when {
    n < 1024 -> "$n B"
    n < 1024 * 1024 -> "%.0f KB".format(n / 1024.0)
    else -> "%.1f MB".format(n / 1024.0 / 1024.0)
}

fun formatDateTime(ms: Long): String = DateFormat.getDateTimeInstance(DateFormat.MEDIUM, DateFormat.SHORT).format(Date(ms))

fun formatAgo(ms: Long): String {
    val secs = (System.currentTimeMillis() - ms) / 1000
    return when {
        secs < 60 -> "just now"
        secs < 3600 -> "${secs / 60} min ago"
        DateUtils.isToday(ms) -> "today " + DateFormat.getTimeInstance(DateFormat.SHORT).format(Date(ms))
        else -> DateFormat.getDateInstance(DateFormat.MEDIUM).format(Date(ms))
    }
}

@Composable
private fun Header(title: String, subtitle: String?, onBack: (() -> Unit)? = null, actions: @Composable () -> Unit = {}) {
    Box(
        Modifier
            .fillMaxWidth()
            .background(Brush.linearGradient(listOf(TealLight, TealDark)))
            .statusBarsPadding(),
    ) {
        Row(Modifier.padding(horizontal = 12.dp, vertical = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            if (onBack != null) {
                IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back", tint = Color.White) }
            } else {
                Image(painterResource(R.drawable.ic_logo), null, Modifier.size(40.dp))
                Spacer(Modifier.width(12.dp))
            }
            Column(Modifier.weight(1f)) {
                Text(title, color = Color.White, style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.Bold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                if (subtitle != null) Text(subtitle, color = Color.White.copy(alpha = 0.9f), style = MaterialTheme.typography.bodySmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            actions()
        }
    }
}

private fun statusLine(s: SyncStatus): String = when (s.phase) {
    Phase.NOT_CONFIGURED -> "Not connected"
    Phase.SYNCING -> "Syncing…"
    Phase.IDLE -> "Up to date" + (s.lastSync?.let { " · synced ${DateFormat.getTimeInstance(DateFormat.SHORT).format(Date(it))}" } ?: "")
    Phase.OFFLINE -> "Server not reachable"
    Phase.ERROR -> "Needs attention"
}

// ---------------------------------------------------------------- setup

@Composable
fun SetupScreen(engine: SyncEngine, onConnected: () -> Unit) {
    var url by remember { mutableStateOf(engine.settings.serverUrl.ifEmpty { "https://" }) }
    var device by remember { mutableStateOf(engine.settings.deviceName) }
    var password by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    val context = LocalContext.current

    fun connect() {
        val u = url.trim().trimEnd('/')
        if (!u.startsWith("https://") && !u.startsWith("http://")) { error = "The URL must start with https://"; return }
        if (device.isBlank()) { error = "Please enter a device name"; return }
        busy = true
        error = null
        scope.launch {
            val result = withContext(Dispatchers.IO) {
                runCatching {
                    val token = Api(u, null).login(password, device.trim())
                    engine.settings.save(u, device.trim(), token)
                }
            }
            busy = false
            result.onSuccess {
                password = ""
                SyncWorker.schedulePeriodic(context)
                engine.syncInBackground()
                onConnected()
            }.onFailure { error = it.message ?: it.javaClass.simpleName }
        }
    }

    Scaffold { pad ->
        Column(
            Modifier.padding(pad).fillMaxSize().imePadding().verticalScroll(rememberScrollState()).padding(24.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Spacer(Modifier.height(24.dp))
            Image(painterResource(R.drawable.ic_logo), null, Modifier.size(96.dp))
            Text("Lockstep", style = MaterialTheme.typography.headlineMedium, fontWeight = FontWeight.Bold)
            Text("Connect to your Lockstep server.", style = MaterialTheme.typography.bodyMedium)
            OutlinedTextField(url, { url = it }, label = { Text("Server URL") }, singleLine = true, modifier = Modifier.fillMaxWidth(),
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
                supportingText = if (url.startsWith("http://")) ({ Text("Unencrypted connection: only use this for testing") }) else null)
            OutlinedTextField(password, { password = it }, label = { Text("Password") }, singleLine = true, modifier = Modifier.fillMaxWidth(),
                visualTransformation = PasswordVisualTransformation(), keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password))
            OutlinedTextField(device, { device = it }, label = { Text("Device name") }, singleLine = true, modifier = Modifier.fillMaxWidth())
            error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            Button(onClick = ::connect, enabled = !busy && password.isNotEmpty(), modifier = Modifier.fillMaxWidth()) {
                if (busy) CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp, color = MaterialTheme.colorScheme.onPrimary)
                else Text("Connect")
            }
        }
    }
}

// ---------------------------------------------------------------- files

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun FilesScreen(engine: SyncEngine, status: SyncStatus, onOpen: (String) -> Unit, onSettings: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var importError by remember { mutableStateOf<String?>(null) }
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri: Uri? ->
        if (uri == null) return@rememberLauncherForActivityResult
        scope.launch {
            importError = withContext(Dispatchers.IO) {
                runCatching {
                    val display = context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
                        if (it.moveToFirst()) it.getString(0) else null
                    } ?: "file"
                    val name = Names.sanitize(display)
                    val data = context.contentResolver.openInputStream(uri)!!.use { it.readBytes() }
                    Validate.validate(name, data)?.let { return@runCatching "Not added: ${it.message}" }
                    if (!engine.store.add(name, data)) return@runCatching "A file named \"$name\" already exists"
                    engine.onFilesChanged()
                    engine.sync()
                    null
                }.getOrElse { it.message }
            }
        }
    }

    Scaffold(
        topBar = {
            Header("Lockstep", statusLine(status)) {
                IconButton(onClick = { engine.syncInBackground() }) { Icon(Icons.Default.Refresh, "Sync now", tint = Color.White) }
                IconButton(onClick = onSettings) { Icon(Icons.Default.Settings, "Settings", tint = Color.White) }
            }
        },
        floatingActionButton = {
            ExtendedFloatingActionButton(onClick = { picker.launch(arrayOf("*/*")) }, icon = { Icon(Icons.Default.Add, null) }, text = { Text("Add file") })
        },
    ) { pad ->
        PullToRefreshBox(
            isRefreshing = status.phase == Phase.SYNCING,
            onRefresh = { engine.syncInBackground() },
            modifier = Modifier.padding(pad).fillMaxSize(),
        ) {
            LazyColumn(contentPadding = PaddingValues(12.dp, 12.dp, 12.dp, 96.dp), verticalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxSize()) {
                val banner = when {
                    importError != null -> importError
                    status.phase == Phase.ERROR || status.phase == Phase.OFFLINE -> status.message
                    else -> null
                }
                if (banner != null) item { Banner(banner, error = status.phase == Phase.ERROR || importError != null) }
                if (status.files.isEmpty()) item {
                    Column(Modifier.fillMaxWidth().padding(top = 48.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                        Text("No files yet", style = MaterialTheme.typography.titleMedium)
                        Text("Add a file here or on another device.", style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                }
                items(status.files, key = { it.name }) { FileCard(it) { onOpen(it.name) } }
                if (status.files.isNotEmpty()) item {
                    Text(
                        "Open these files in KeePassDX via \"Open existing database\" → Lockstep.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(8.dp),
                    )
                }
            }
        }
    }
}

@Composable
private fun Banner(text: String, error: Boolean) {
    Card(colors = CardDefaults.cardColors(containerColor = if (error) ErrorRed.copy(alpha = 0.12f) else MaterialTheme.colorScheme.surfaceVariant)) {
        Text(text, Modifier.padding(12.dp), color = if (error) ErrorRed else MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodyMedium)
    }
}

@Composable
private fun StateIcon(state: FileSyncState) {
    val (bg, icon) = when (state) {
        FileSyncState.SYNCED -> OkGreen to Icons.Default.Check
        FileSyncState.PENDING -> Teal to Icons.Default.Refresh
        FileSyncState.ERROR -> ErrorRed to Icons.Default.Warning
    }
    Box(Modifier.size(24.dp).clip(CircleShape).background(bg), contentAlignment = Alignment.Center) {
        Icon(icon, state.name, tint = Color.White, modifier = Modifier.size(16.dp))
    }
}

@Composable
private fun FileCard(f: FileRow, onClick: () -> Unit) {
    Card(Modifier.fillMaxWidth().clickable(onClick = onClick)) {
        Row(Modifier.padding(14.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(
                Modifier.size(40.dp).clip(RoundedCornerShape(10.dp)).background(MaterialTheme.colorScheme.primaryContainer),
                contentAlignment = Alignment.Center,
            ) {
                Text(f.name.substringAfterLast('.', "").take(4).uppercase().ifEmpty { "FILE" }, style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onPrimaryContainer, fontWeight = FontWeight.Bold)
            }
            Spacer(Modifier.width(12.dp))
            Column(Modifier.weight(1f)) {
                Text(f.name, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                val modified = f.modifiedAt?.let { "changed ${formatAgo(it)}" + (f.modifiedBy?.let { by -> " by $by" } ?: "") }
                Text(listOfNotNull(formatSize(f.size), modified).joinToString(" · "), style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
                if (f.error != null) {
                    Text(f.error, style = MaterialTheme.typography.bodySmall, color = ErrorRed, maxLines = 2, overflow = TextOverflow.Ellipsis)
                } else {
                    val created = f.createdAt?.let { "created ${DateFormat.getDateInstance(DateFormat.MEDIUM).format(Date(it))}" }
                    val versions = if (f.versionCount > 0) "${f.versionCount} version${if (f.versionCount == 1L) "" else "s"}" else "not uploaded yet"
                    Text(listOfNotNull(created, versions).joinToString(" · "), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
            Spacer(Modifier.width(8.dp))
            StateIcon(f.state)
        }
    }
}

// ---------------------------------------------------------------- details

@Composable
fun DetailsScreen(engine: SyncEngine, status: SyncStatus, name: String, onBack: () -> Unit) {
    val file = status.files.find { it.name == name }
    val scope = rememberCoroutineScope()
    var versions by remember { mutableStateOf<List<Version>?>(null) }
    var versionsError by remember { mutableStateOf<String?>(null) }
    var confirmRestore by remember { mutableStateOf<Version?>(null) }
    var confirmDelete by remember { mutableStateOf(false) }
    var reload by remember { mutableStateOf(0) }

    LaunchedEffect(name, reload, file?.versionCount) {
        withContext(Dispatchers.IO) {
            runCatching { engine.api()!!.versions(name) }
                .onSuccess { versions = it; versionsError = null }
                .onFailure { versionsError = it.message }
        }
    }

    Scaffold(topBar = { Header(name, file?.let { statusText(it.state) }, onBack = onBack) }) { pad ->
        LazyColumn(Modifier.padding(pad).fillMaxSize(), contentPadding = PaddingValues(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            if (file == null) {
                item { Banner("This file no longer exists.", error = false) }
                return@LazyColumn
            }
            item {
                Card(Modifier.fillMaxWidth()) {
                    Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        InfoRow("Size", formatSize(file.size))
                        file.createdAt?.let { InfoRow("Created", formatDateTime(it)) }
                        file.modifiedAt?.let { InfoRow("Modified", formatDateTime(it)) }
                        file.modifiedBy?.let { InfoRow("Modified by", it) }
                        InfoRow("Versions on server", file.versionCount.toString())
                        InfoRow("Status", statusText(file.state))
                        file.error?.let { Text(it, color = ErrorRed, style = MaterialTheme.typography.bodySmall) }
                        file.sha256?.let { InfoRow("SHA-256", it.take(16) + "…", mono = true) }
                    }
                }
            }
            item {
                Text("Version history", style = MaterialTheme.typography.titleMedium, modifier = Modifier.padding(top = 8.dp, start = 4.dp))
                Text("Restoring makes an old version the newest one on all devices. Nothing is deleted.",
                    style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(start = 4.dp))
            }
            versionsError?.let { item { Banner("Cannot load versions: $it", error = true) } }
            val list = versions.orEmpty()
            items(list.size) { i ->
                val v = list[i]
                Card(Modifier.fillMaxWidth()) {
                    Row(Modifier.padding(horizontal = 16.dp, vertical = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Text(formatDateTime(v.createdAt), style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.SemiBold)
                            Text(
                                if (v.deleted) "deleted by ${v.deviceName}" else "${v.deviceName} · ${formatSize(v.size)}" + if (i == 0) " · current" else "",
                                style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        if (i > 0 && !v.deleted) OutlinedButton(onClick = { confirmRestore = v }) { Text("Restore") }
                    }
                }
            }
            item {
                HorizontalDivider(Modifier.padding(vertical = 8.dp))
                TextButton(onClick = { confirmDelete = true }) { Text("Delete file from all devices", color = ErrorRed) }
            }
        }
    }

    confirmRestore?.let { v ->
        AlertDialog(
            onDismissRequest = { confirmRestore = null },
            title = { Text("Restore version?") },
            text = { Text("The version from ${formatDateTime(v.createdAt)} becomes the current $name on all devices. The current version stays in the history.") },
            confirmButton = {
                TextButton(onClick = {
                    confirmRestore = null
                    scope.launch(Dispatchers.IO) {
                        runCatching { engine.api()!!.restore(name, v.id) }.onFailure { versionsError = it.message }
                        engine.sync()
                        reload++
                    }
                }) { Text("Restore") }
            },
            dismissButton = { TextButton(onClick = { confirmRestore = null }) { Text("Cancel") } },
        )
    }
    if (confirmDelete) {
        AlertDialog(
            onDismissRequest = { confirmDelete = false },
            title = { Text("Delete $name?") },
            text = { Text("The file is removed from all devices. The server keeps its history for 30 days, so it can still be restored.") },
            confirmButton = {
                TextButton(onClick = {
                    confirmDelete = false
                    scope.launch(Dispatchers.IO) {
                        engine.store.remove(name)
                        engine.onFilesChanged()
                        engine.sync()
                    }
                    onBack()
                }) { Text("Delete", color = ErrorRed) }
            },
            dismissButton = { TextButton(onClick = { confirmDelete = false }) { Text("Cancel") } },
        )
    }
}

private fun statusText(s: FileSyncState) = when (s) {
    FileSyncState.SYNCED -> "Synced"
    FileSyncState.PENDING -> "Waiting to sync"
    FileSyncState.ERROR -> "Not synced"
}

@Composable
private fun InfoRow(label: String, value: String, mono: Boolean = false) {
    Row {
        Text(label, Modifier.width(140.dp), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Text(value, style = MaterialTheme.typography.bodyMedium, fontFamily = if (mono) FontFamily.Monospace else null)
    }
}

// ---------------------------------------------------------------- settings

@Composable
fun SettingsScreen(engine: SyncEngine, onBack: () -> Unit, onLoggedOut: () -> Unit) {
    val scope = rememberCoroutineScope()
    var confirmLogout by remember { mutableStateOf(false) }
    val context = LocalContext.current
    val version = remember { context.packageManager.getPackageInfo(context.packageName, 0).versionName }
    Scaffold(topBar = { Header("Settings", null, onBack = onBack) }) { pad ->
        Column(Modifier.padding(pad).padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Card(Modifier.fillMaxWidth()) {
                Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    InfoRow("Server", engine.settings.serverUrl)
                    InfoRow("Device name", engine.settings.deviceName)
                    InfoRow("App version", version ?: "?")
                }
            }
            Text(
                "Files sync automatically: right after you save in KeePassDX, before a file is opened, " +
                    "every 30 seconds while this app is open and every 15 minutes in the background. " +
                    "Before a file is replaced, the previous copy is kept as a local backup.",
                style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            OutlinedButton(onClick = { confirmLogout = true }, modifier = Modifier.fillMaxWidth()) { Text("Log out") }
        }
    }
    if (confirmLogout) {
        AlertDialog(
            onDismissRequest = { confirmLogout = false },
            title = { Text("Log out?") },
            text = { Text("Sync stops until you log in again. Files stay on this phone.") },
            confirmButton = {
                TextButton(onClick = {
                    confirmLogout = false
                    scope.launch {
                        withContext(Dispatchers.IO) {
                            runCatching { engine.api()?.logout() }
                            engine.settings.clearToken()
                            engine.resetStatus()
                        }
                        onLoggedOut()
                    }
                }) { Text("Log out") }
            },
            dismissButton = { TextButton(onClick = { confirmLogout = false }) { Text("Cancel") } },
        )
    }
}

