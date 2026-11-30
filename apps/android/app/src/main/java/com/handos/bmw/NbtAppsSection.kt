package com.handos.bmw

import android.content.Intent
import android.net.Uri
import android.provider.OpenableColumns
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.core.content.FileProvider
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.net.InetSocketAddress
import java.net.Socket
import java.security.MessageDigest

private const val BAVARIAN_SSH_PACKAGE = "uk.bavarian_aa.sshclient"
private const val BAVARIAN_SSH_ASSET = "bavarian-ssh-client-android.apk"
private const val BAVARIAN_SSH_EXPECTED_SHA256 =
    "b621bc40bce572adb7354973964cdc6596bed48f949d274650780dcfd7bf2c47"
private const val IDRVEDECK_REPO_URL = "https://github.com/inotbarnacle/iDriveDeck"
private const val IDRVEDECK_RELEASE_URL =
    "https://github.com/inotbarnacle/iDriveDeck/releases/tag/installer-v0.7.19"

data class IdriveDeckAppUi(
    val id: String,
    val name: String,
    val pluginFolder: String,
    val packageZip: String,
    val category: String,
    val description: String,
    val safetyNotes: String? = null,
)

data class NbtSessionBackupUi(
    val sessionId: String,
    val vin: String,
    val timestamp: String,
    val target: String,
    val operation: String,
    val remoteBackupDir: String,
    val localSnapshotPath: String,
    val ecuBackupPath: String?,
)

data class NbtSshStatusUi(
    val address: String,
    val portOpen: Boolean,
    val banner: String?,
    val stateLabel: String,
    val notes: List<String>,
)

data class HeadUnitInspectionUi(
    val uname: String,
    val splitNodeOmap: Boolean,
    val firmware: String?,
    val fingerprint: String,
    val installedPlugins: List<String>,
)

private fun defaultIdriveDeckCatalog(): List<IdriveDeckAppUi> = listOf(
    IdriveDeckAppUi("boostdeck", "BoostDeck", "BoostDeck", "dashboard.zip", "dashboard", "9 configurable gauges (boost, temps, ethanol, DCT temp) with alerts."),
    IdriveDeckAppUi("shiftdeck", "ShiftDeck", "ShiftDeck", "dashboard.zip", "dashboard", "Live speed, RPM bar, and adjustable shift lights (6,000-8,000 RPM)."),
    IdriveDeckAppUi("warmdeck", "WarmDeck", "WarmDeck", "warmdeck.zip", "dashboard", "Oil (85 C), coolant (75 C), and transmission (40 C) warm-up tracker."),
    IdriveDeckAppUi("launchdeck", "LaunchDeck", "LaunchDeck", "launchdeck.zip", "dashboard", "0-60 / 60-130 mph and 0-100 / 100-200 km/h performance timer."),
    IdriveDeckAppUi("engine_codes", "Engine Fault Codes", "EngineCodes", "dashboard.zip", "diagnostics", "Read, describe, and clear DME engine fault codes from iDrive.", "Park with ignition on and engine off before clearing."),
    IdriveDeckAppUi("road_jet", "Road Jet", "RoadJet", "road-jet.zip", "utility", "Interactive mini-game controlled by throttle and steering (<= 8 km/h)."),
    IdriveDeckAppUi("beamer", "BEAMer", "BEAMer", "beamer.zip", "utility", "Front, Rear, Both, and Insane exterior lighting patterns."),
    IdriveDeckAppUi("mhd_suite", "MHD+ Suite", "MhdMaps", "dashboard.zip", "tuning_suite", "4 MHD map slots, Exhaust Flap control, and Max Cooling."),
    IdriveDeckAppUi("bootmod3_suite", "Bootmod3 Suite", "Bootmod3Suite", "bootmod3.zip", "tuning_suite", "CustomROM map slots, Exhaust Flap, Active Sound, and burble presets."),
    IdriveDeckAppUi("mg_flasher", "MG Flasher", "MgFlasher", "mgflasher.zip", "tuning_suite", "MG Flasher map slots, burble slots, and Max Cooling."),
    IdriveDeckAppUi("hybriddeck", "HybridDeck", "HybridDeck", "hybriddeck.zip", "optional_module", "Plug-in hybrid battery charge, health, power, voltage, and temps."),
    IdriveDeckAppUi("xdrive_control", "xDrive Control (Experimental)", "XDriveControl", "xdrive.zip", "optional_module", "Temporarily select RWD mode on supported DSC units.", "Requires Park & zero speed. F-series DSC_25 requires engine running; G-series engine off."),
)

@Composable
fun NbtAppsSection(
    activeVin: String,
    activeHost: String,
    batteryVoltage: Double?,
    backupDir: String,
    onStatusMessage: (String) -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()

    var headUnitIp by remember { mutableStateOf("169.254.199.99") }
    var sshPassword by remember { mutableStateOf("") }
    var expectedFingerprint by remember { mutableStateOf("") }
    var firmwareText by remember { mutableStateOf("NBTevo_N18032I") }
    var targetMode by remember { mutableStateOf("nbt_evo_fullscreen") }
    var resolution by remember { mutableStateOf("1280x480") }
    var splitNodeOmap by remember { mutableStateOf(true) }

    var sshStatus by remember { mutableStateOf<NbtSshStatusUi?>(null) }
    var inspection by remember { mutableStateOf<HeadUnitInspectionUi?>(null) }
    var sessionBackups by remember { mutableStateOf<List<NbtSessionBackupUi>>(emptyList()) }
    var currentSessionBackup by remember { mutableStateOf<NbtSessionBackupUi?>(null) }
    var deployOutputLines by remember { mutableStateOf<List<String>>(emptyList()) }
    var postInstallSteps by remember { mutableStateOf<List<String>>(emptyList()) }
    var busy by remember { mutableStateOf(false) }

    var customPluginFolder by remember { mutableStateOf("MyCustomApp") }
    var customZipLocalPath by remember { mutableStateOf<String?>(null) }
    var customZipDisplayName by remember { mutableStateOf<String?>(null) }
    var parkedSafetyConfirmed by remember { mutableStateOf(false) }

    val lowVoltageBlocked = batteryVoltage != null && batteryVoltage < 12.0

    val nbtCacheDir = remember { File(context.filesDir, "nbt_packages").apply { mkdirs() }.absolutePath }
    val customStagingDir = remember { File(context.filesDir, "nbt_custom_staging").apply { mkdirs() }.absolutePath }

    val customZipPicker = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.OpenDocument(),
    ) { uri: Uri? ->
        if (uri == null) return@rememberLauncherForActivityResult
        scope.launch {
            val copied = withContext(Dispatchers.IO) {
                runCatching {
                    val fileName = context.contentResolver.query(uri, null, null, null, null)?.use { c ->
                        val idx = c.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                        if (c.moveToFirst() && idx >= 0) c.getString(idx) else null
                    } ?: "custom_app.zip"
                    val dest = File(customStagingDir, fileName)
                    context.contentResolver.openInputStream(uri)?.use { input ->
                        dest.outputStream().use { output -> input.copyTo(output) }
                    } ?: error("Cannot open selected ZIP")
                    fileName to dest.absolutePath
                }
            }
            copied.onSuccess { (name, path) ->
                customZipDisplayName = name
                customZipLocalPath = path
                val stem = name.removeSuffix(".zip").replace(Regex("[^A-Za-z0-9_-]"), "_")
                if (stem.isNotBlank() && customPluginFolder == "MyCustomApp") {
                    customPluginFolder = stem
                }
                onStatusMessage("Loaded custom app bundle: $name")
            }.onFailure { err ->
                onStatusMessage("Failed to load custom ZIP: ${err.message}")
            }
        }
    }

    val catalog = remember {
        if (HandosBridge.isNativeLoaded) {
            runCatching {
                val resp = JSONObject(HandosBridge.nativeListIdriveDeckApps())
                if (resp.optBoolean("ok")) {
                    val arr = resp.optJSONArray("data") ?: JSONArray()
                    (0 until arr.length()).map { idx ->
                        val o = arr.getJSONObject(idx)
                        IdriveDeckAppUi(
                            id = o.getString("id"),
                            name = o.getString("name"),
                            pluginFolder = o.getString("plugin_folder"),
                            packageZip = o.getString("package_zip"),
                            category = o.getString("category"),
                            description = o.getString("description"),
                            safetyNotes = o.optString("safety_notes").takeIf { it.isNotBlank() && it != "null" },
                        )
                    }
                } else {
                    defaultIdriveDeckCatalog()
                }
            }.getOrElse { defaultIdriveDeckCatalog() }
        } else {
            defaultIdriveDeckCatalog()
        }
    }

    var selectedAppIds by remember { mutableStateOf(setOf("boostdeck", "shiftdeck", "warmdeck", "engine_codes")) }
    var selectedTuningSuite by remember { mutableStateOf("mhd_suite") }

    fun refreshSessionBackups() {
        if (HandosBridge.isNativeLoaded) {
            runCatching {
                val resp = JSONObject(HandosBridge.nativeListNbtSessionBackups(activeVin, backupDir))
                if (resp.optBoolean("ok")) {
                    val arr = resp.optJSONArray("data") ?: JSONArray()
                    sessionBackups = (0 until arr.length()).map { idx ->
                        val o = arr.getJSONObject(idx)
                        NbtSessionBackupUi(
                            sessionId = o.getString("session_id"),
                            vin = o.getString("vin"),
                            timestamp = o.getString("timestamp"),
                            target = o.getString("target"),
                            operation = o.getString("operation"),
                            remoteBackupDir = o.getString("remote_plugin_backup_dir"),
                            localSnapshotPath = o.getString("local_snapshot_path"),
                            ecuBackupPath = o.optString("ecu_backup_path").takeIf { it.isNotBlank() && it != "null" },
                        )
                    }
                }
            }
        }
    }

    fun startPreSessionBackup() {
        scope.launch {
            busy = true
            val created = withContext(Dispatchers.IO) {
                if (HandosBridge.isNativeLoaded) {
                    val resp = JSONObject(
                        HandosBridge.nativeStartNbtSessionBackup(
                            activeHost,
                            activeVin,
                            headUnitIp,
                            targetMode,
                            firmwareText,
                            backupDir,
                        ),
                    )
                    if (resp.optBoolean("ok")) {
                        val o = resp.getJSONObject("data")
                        Result.success(
                            NbtSessionBackupUi(
                                sessionId = o.getString("session_id"),
                                vin = o.getString("vin"),
                                timestamp = o.getString("timestamp"),
                                target = o.getString("target"),
                                operation = o.getString("operation"),
                                remoteBackupDir = o.getString("remote_plugin_backup_dir"),
                                localSnapshotPath = o.getString("local_snapshot_path"),
                                ecuBackupPath = o.optString("ecu_backup_path").takeIf { it.isNotBlank() && it != "null" },
                            ),
                        )
                    } else {
                        Result.failure(IllegalStateException(resp.optString("error", "NBT backup failed")))
                    }
                } else {
                    val ts = System.currentTimeMillis().toString()
                    val dir = File(backupDir, "nbt_sessions/$activeVin").apply { mkdirs() }
                    val file = File(dir, "nbt_session_$ts.json")
                    val payload = JSONObject().apply {
                        put("session_id", "nbt_$ts")
                        put("vin", activeVin)
                        put("timestamp", ts)
                        put("target", targetMode)
                        put("operation", "session_start")
                        put("remote_plugin_backup_dir", "/var/opt/hmi/data/ID5/PluginBackups/$ts")
                        put("local_snapshot_path", file.absolutePath)
                    }
                    file.writeText(payload.toString(2))
                    Result.success(
                        NbtSessionBackupUi(
                            sessionId = "nbt_$ts",
                            vin = activeVin,
                            timestamp = ts,
                            target = targetMode,
                            operation = "session_start",
                            remoteBackupDir = "/var/opt/hmi/data/ID5/PluginBackups/$ts",
                            localSnapshotPath = file.absolutePath,
                            ecuBackupPath = null,
                        ),
                    )
                }
            }
            created.onSuccess { rec ->
                currentSessionBackup = rec
                refreshSessionBackups()
                onStatusMessage("Pre-session NBT backup saved: ${rec.sessionId}")
            }.onFailure { err ->
                onStatusMessage("NBT backup error: ${err.message}")
            }
            busy = false
        }
    }

    LaunchedEffect(activeVin) {
        refreshSessionBackups()
        if (currentSessionBackup == null) {
            startPreSessionBackup()
        }
    }

    fun launchOrInstallBundledBavarianSsh() {
        val launchIntent = context.packageManager.getLaunchIntentForPackage(BAVARIAN_SSH_PACKAGE)
        if (launchIntent != null) {
            context.startActivity(launchIntent)
            onStatusMessage("Launched installed Bavarian SSH Client.")
            return
        }

        scope.launch {
            busy = true
            val installRes = withContext(Dispatchers.IO) {
                runCatching {
                    val apkDir = File(context.filesDir, "apks").apply { mkdirs() }
                    val apkFile = File(apkDir, BAVARIAN_SSH_ASSET)
                    context.assets.open(BAVARIAN_SSH_ASSET).use { input ->
                        apkFile.outputStream().use { output -> input.copyTo(output) }
                    }
                    val digest = MessageDigest.getInstance("SHA-256")
                    apkFile.inputStream().use { stream ->
                        val buf = ByteArray(8192)
                        while (true) {
                            val read = stream.read(buf)
                            if (read <= 0) break
                            digest.update(buf, 0, read)
                        }
                    }
                    val actualSha = digest.digest().joinToString("") { "%02x".format(it) }
                    if (actualSha != BAVARIAN_SSH_EXPECTED_SHA256) {
                        error("Bundled Bavarian SSH APK SHA-256 mismatch: $actualSha")
                    }
                    apkFile
                }
            }
            installRes.onSuccess { apkFile ->
                val uri = FileProvider.getUriForFile(
                    context,
                    "${context.packageName}.fileprovider",
                    apkFile,
                )
                val intent = Intent(Intent.ACTION_VIEW).apply {
                    setDataAndType(uri, "application/vnd.android.package-archive")
                    addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
                }
                context.startActivity(intent)
                onStatusMessage("Installing bundled Bavarian SSH Client (SHA-256 verified).")
            }.onFailure { err ->
                onStatusMessage("Failed to extract bundled Bavarian SSH APK: ${err.message}")
            }
            busy = false
        }
    }

    fun checkSsh() {
        scope.launch {
            busy = true
            val result = withContext(Dispatchers.IO) {
                if (HandosBridge.isNativeLoaded) {
                    val resp = JSONObject(HandosBridge.nativeCheckNbtSsh(headUnitIp))
                    if (resp.optBoolean("ok")) {
                        val o = resp.getJSONObject("data")
                        val notesArr = o.optJSONArray("notes") ?: JSONArray()
                        val notes = (0 until notesArr.length()).map { notesArr.getString(it) }
                        NbtSshStatusUi(
                            address = o.getString("address"),
                            portOpen = o.getBoolean("port_open"),
                            banner = o.optString("ssh_banner").takeIf { it.isNotBlank() && it != "null" },
                            stateLabel = o.getString("state"),
                            notes = notes,
                        )
                    } else {
                        NbtSshStatusUi(headUnitIp, false, null, "locked", listOf(resp.optString("error")))
                    }
                } else {
                    val addr = if (headUnitIp.contains(':')) headUnitIp else "$headUnitIp:22"
                    val host = addr.substringBefore(':')
                    val port = addr.substringAfter(':', "22").toIntOrNull() ?: 22
                    val open = runCatching {
                        Socket().use { s ->
                            s.connect(InetSocketAddress(host, port), 1500)
                            true
                        }
                    }.getOrDefault(false)
                    NbtSshStatusUi(
                        address = addr,
                        portOpen = open,
                        banner = null,
                        stateLabel = if (open) "open_unverified" else "locked",
                        notes = listOf(if (open) "Port 22 reachable on $addr." else "Port 22 closed."),
                    )
                }
            }
            sshStatus = result
            onStatusMessage(
                if (result.portOpen) "NBT SSH open on ${result.address}" else "NBT SSH locked on ${result.address}",
            )
            busy = false
        }
    }

    fun inspectHeadUnitLive() {
        scope.launch {
            busy = true
            withContext(Dispatchers.IO) {
                if (HandosBridge.isNativeLoaded) {
                    val resp = JSONObject(
                        HandosBridge.nativeInspectNbtHeadUnit(headUnitIp, sshPassword, expectedFingerprint),
                    )
                    if (resp.optBoolean("ok")) {
                        val d = resp.getJSONObject("data")
                        val pluginsArr = d.optJSONArray("installed_plugins") ?: JSONArray()
                        val plugins = (0 until pluginsArr.length()).map { pluginsArr.getString(it) }
                        val fp = d.getString("ssh_fingerprint_sha256")
                        if (expectedFingerprint.isBlank()) {
                            expectedFingerprint = fp
                        }
                        val fw = d.optString("firmware").takeIf { it.isNotBlank() && it != "null" }
                        if (fw != null) {
                            firmwareText = fw
                        }
                        splitNodeOmap = d.getBoolean("split_node_omap")
                        inspection = HeadUnitInspectionUi(
                            uname = d.getString("uname"),
                            splitNodeOmap = d.getBoolean("split_node_omap"),
                            firmware = fw,
                            fingerprint = fp,
                            installedPlugins = plugins,
                        )
                        onStatusMessage("Head unit inspected (${plugins.size} plugins found).")
                    } else {
                        onStatusMessage("Inspection failed: ${resp.optString("error")}")
                    }
                }
            }
            busy = false
        }
    }

    fun parseLiveDeployResult(raw: String, actionLabel: String) {
        val resp = JSONObject(raw)
        if (resp.optBoolean("ok")) {
            val d = resp.getJSONObject("data")
            val b = d.getJSONObject("session_backup")
            currentSessionBackup = NbtSessionBackupUi(
                sessionId = b.getString("session_id"),
                vin = b.getString("vin"),
                timestamp = b.getString("timestamp"),
                target = b.getString("target"),
                operation = b.getString("operation"),
                remoteBackupDir = b.getString("remote_plugin_backup_dir"),
                localSnapshotPath = b.getString("local_snapshot_path"),
                ecuBackupPath = b.optString("ecu_backup_path").takeIf { it.isNotBlank() && it != "null" },
            )
            val uploaded = d.optJSONArray("uploaded_files") ?: JSONArray()
            val removed = d.optJSONArray("removed_plugins") ?: JSONArray()
            val backedUp = d.optJSONArray("backed_up_plugins") ?: JSONArray()
            val lines = mutableListOf<String>()
            for (i in 0 until backedUp.length()) lines.add("Backed up: ${backedUp.getString(i)}")
            for (i in 0 until uploaded.length()) lines.add("Uploaded + verified: ${uploaded.getString(i)}")
            for (i in 0 until removed.length()) lines.add("Removed: ${removed.getString(i)}")
            deployOutputLines = lines
            val stepsArr = d.optJSONArray("post_install_steps") ?: JSONArray()
            postInstallSteps = (0 until stepsArr.length()).map { stepsArr.getString(it) }
            onStatusMessage("$actionLabel completed with pre-session backup & SHA-256 verification.")
        } else {
            onStatusMessage("$actionLabel failed: ${resp.optString("error")}")
        }
    }

    fun runIdriveDeckLive(install: Boolean) {
        if (lowVoltageBlocked) {
            onStatusMessage("Blocked: battery voltage (${String.format("%.2f", batteryVoltage)}V) is below 12.0V safe threshold.")
            return
        }
        if (!parkedSafetyConfirmed) {
            onStatusMessage("Confirm the parked & ENET safety check before modifying head-unit plugins.")
            return
        }
        val combined = buildList {
            addAll(selectedAppIds)
            if (selectedTuningSuite.isNotBlank()) add(selectedTuningSuite)
        }.distinct()
        if (combined.isEmpty()) {
            onStatusMessage("Select at least one iDriveDeck app first.")
            return
        }

        scope.launch {
            busy = true
            withContext(Dispatchers.IO) {
                if (HandosBridge.isNativeLoaded) {
                    if (install) {
                        val raw = HandosBridge.nativeDeployIdriveDeckLive(
                            activeVin,
                            headUnitIp,
                            sshPassword,
                            expectedFingerprint,
                            targetMode,
                            firmwareText,
                            combined.joinToString(","),
                            splitNodeOmap,
                            backupDir,
                            nbtCacheDir,
                        )
                        parseLiveDeployResult(raw, "iDriveDeck install")
                    } else {
                        val folders = combined.mapNotNull { id ->
                            catalog.find { it.id == id }?.pluginFolder
                        }
                        val raw = HandosBridge.nativeUninstallNbtAppsLive(
                            activeVin,
                            headUnitIp,
                            sshPassword,
                            expectedFingerprint,
                            targetMode,
                            firmwareText,
                            folders.joinToString(","),
                            splitNodeOmap,
                            backupDir,
                        )
                        parseLiveDeployResult(raw, "iDriveDeck uninstall")
                    }
                }
            }
            refreshSessionBackups()
            busy = false
        }
    }

    fun deployCustomAppLive() {
        if (lowVoltageBlocked) {
            onStatusMessage("Blocked: battery voltage (${String.format("%.2f", batteryVoltage)}V) is below 12.0V safe threshold.")
            return
        }
        if (!parkedSafetyConfirmed) {
            onStatusMessage("Confirm the parked & ENET safety check before modifying head-unit plugins.")
            return
        }
        val zipPath = customZipLocalPath
        if (zipPath.isNullOrBlank()) {
            onStatusMessage("Choose a custom app .zip bundle first.")
            return
        }
        scope.launch {
            busy = true
            withContext(Dispatchers.IO) {
                if (HandosBridge.isNativeLoaded) {
                    val raw = HandosBridge.nativeDeployCustomNbtAppLive(
                        activeVin,
                        headUnitIp,
                        sshPassword,
                        expectedFingerprint,
                        customPluginFolder,
                        zipPath,
                        firmwareText,
                        splitNodeOmap,
                        backupDir,
                        customStagingDir,
                    )
                    parseLiveDeployResult(raw, "Custom app '${customPluginFolder}' deploy")
                }
            }
            refreshSessionBackups()
            busy = false
        }
    }

    fun openUrl(url: String) {
        runCatching {
            context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
        }
    }

    LazyColumn(
        verticalArrangement = Arrangement.spacedBy(12.dp),
        contentPadding = PaddingValues(bottom = 16.dp),
    ) {
        item {
            ElevatedCard(shape = RoundedCornerShape(18.dp), modifier = Modifier.fillMaxWidth()) {
                Column(modifier = Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text("NBT Session & Mandatory Backup", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                        FilledTonalButton(enabled = !busy, onClick = { startPreSessionBackup() }) {
                            Icon(Icons.Rounded.Backup, contentDescription = null, modifier = Modifier.size(18.dp))
                            Spacer(Modifier.width(6.dp))
                            Text("Save Backup")
                        }
                    }
                    Text(
                        "A pre-session NBT backup is automatically saved before every session, install, custom app deploy, or uninstall.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    currentSessionBackup?.let { b ->
                        Surface(
                            shape = RoundedCornerShape(12.dp),
                            color = MaterialTheme.colorScheme.secondaryContainer,
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Column(modifier = Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                Text("Active Session Backup: ${b.sessionId}", style = MaterialTheme.typography.labelLarge, fontWeight = FontWeight.SemiBold)
                                Text("Remote archive: ${b.remoteBackupDir}", style = MaterialTheme.typography.bodySmall)
                                Text("Local file: ${b.localSnapshotPath}", style = MaterialTheme.typography.bodySmall)
                                b.ecuBackupPath?.let { ecuPath ->
                                    Text("HU_NBT Coding Backup: $ecuPath", style = MaterialTheme.typography.bodySmall)
                                }
                            }
                        }
                    }
                    if (lowVoltageBlocked) {
                        Surface(
                            shape = RoundedCornerShape(12.dp),
                            color = MaterialTheme.colorScheme.errorContainer,
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Text(
                                "Battery voltage ${String.format("%.2f", batteryVoltage)}V is below 12.0V. Connect a charger before writing to the head unit.",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onErrorContainer,
                                modifier = Modifier.padding(12.dp),
                            )
                        }
                    }
                    Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.fillMaxWidth()) {
                        Checkbox(checked = parkedSafetyConfirmed, onCheckedChange = { parkedSafetyConfirmed = it })
                        Text(
                            "Car is parked, iDrive is awake, and wired ENET is connected (required before install/uninstall).",
                            style = MaterialTheme.typography.bodySmall,
                        )
                    }
                }
            }
        }

        item {
            ElevatedCard(shape = RoundedCornerShape(18.dp), modifier = Modifier.fillMaxWidth()) {
                Column(modifier = Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Text("Step 1: SSH Enablement (Offline Vendored Bavarian APK)", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                    Text(
                        "Bundled inside Handos (SHA-256 verified) so it continues working even if ssh.bavarian-aa.uk goes offline.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    OutlinedTextField(
                        value = headUnitIp,
                        onValueChange = { headUnitIp = it },
                        label = { Text("Head Unit ENET IP") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = sshPassword,
                        onValueChange = { sshPassword = it },
                        label = { Text("SSH Password (blank = NBT Evo default)") },
                        visualTransformation = PasswordVisualTransformation(),
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text("Split-node NBT Evo (hu-jacinto -> hu-omap)", style = MaterialTheme.typography.bodySmall)
                        Switch(checked = splitNodeOmap, onCheckedChange = { splitNodeOmap = it })
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxWidth()) {
                        Button(
                            enabled = !busy,
                            onClick = { launchOrInstallBundledBavarianSsh() },
                            modifier = Modifier.weight(1f),
                        ) {
                            Icon(Icons.Rounded.Key, contentDescription = null, modifier = Modifier.size(18.dp))
                            Spacer(Modifier.width(6.dp))
                            Text("Launch / Install SSH")
                        }
                        FilledTonalButton(
                            enabled = !busy,
                            onClick = { checkSsh() },
                            modifier = Modifier.weight(1f),
                        ) {
                            Icon(Icons.Rounded.NetworkCheck, contentDescription = null, modifier = Modifier.size(18.dp))
                            Spacer(Modifier.width(6.dp))
                            Text("Verify Port 22")
                        }
                    }
                    FilledTonalButton(
                        enabled = !busy,
                        onClick = { inspectHeadUnitLive() },
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Icon(Icons.Rounded.VerifiedUser, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(6.dp))
                        Text("Inspect Head Unit & Lock SSH Fingerprint")
                    }
                    sshStatus?.let { st ->
                        Surface(
                            shape = RoundedCornerShape(12.dp),
                            color = if (st.portOpen) MaterialTheme.colorScheme.primaryContainer else MaterialTheme.colorScheme.errorContainer,
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Column(modifier = Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                Text("SSH ${st.address}: ${if (st.portOpen) "OPEN (${st.stateLabel})" else "LOCKED"}", style = MaterialTheme.typography.labelLarge, fontWeight = FontWeight.SemiBold)
                                st.banner?.let { Text("Banner: $it", style = MaterialTheme.typography.bodySmall) }
                                st.notes.forEach { n -> Text("- $n", style = MaterialTheme.typography.bodySmall) }
                            }
                        }
                    }
                    inspection?.let { info ->
                        Surface(
                            shape = RoundedCornerShape(12.dp),
                            color = MaterialTheme.colorScheme.surfaceVariant,
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Column(modifier = Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                Text("Connected: ${info.uname}", style = MaterialTheme.typography.labelLarge)
                                Text("Firmware: ${info.firmware ?: "Unknown"}", style = MaterialTheme.typography.bodySmall)
                                Text("SSH Fingerprint: ${info.fingerprint}", style = MaterialTheme.typography.bodySmall)
                                Text("Installed Plugins: ${info.installedPlugins.joinToString(", ").ifEmpty { "None" }}", style = MaterialTheme.typography.bodySmall)
                            }
                        }
                    }
                }
            }
        }

        item {
            ElevatedCard(shape = RoundedCornerShape(18.dp), modifier = Modifier.fillMaxWidth()) {
                Column(modifier = Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text("Step 2: iDriveDeck Installer", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                        TextButton(onClick = { openUrl(IDRVEDECK_RELEASE_URL) }) { Text("v0.7.19") }
                    }
                    OutlinedTextField(
                        value = firmwareText,
                        onValueChange = { firmwareText = it },
                        label = { Text("Head Unit Firmware (e.g. NBTevo_N18032I)") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    Text("Head Unit Target", style = MaterialTheme.typography.labelLarge)
                    LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        val targets = listOf(
                            "nbt_evo_fullscreen" to "NBT Evo Fullscreen",
                            "nbt_evo_standard" to "NBT Evo Standard",
                            "entrynav2_beta" to "EntryNav2 Beta",
                        )
                        items(targets) { (id, label) ->
                            FilterChip(selected = targetMode == id, onClick = { targetMode = id }, label = { Text(label) })
                        }
                    }
                    Text("Display Resolution", style = MaterialTheme.typography.labelLarge)
                    LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        items(listOf("800x480", "960x480", "1280x480", "1440x540", "1920x720")) { res ->
                            FilterChip(selected = resolution == res, onClick = { resolution = res }, label = { Text(res) })
                        }
                    }
                    Text("Tuning Suite (Choose at most one)", style = MaterialTheme.typography.labelLarge)
                    LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        val suites = listOf("" to "None") + catalog.filter { it.category == "tuning_suite" }.map { it.id to it.name }
                        items(suites) { (id, label) ->
                            FilterChip(selected = selectedTuningSuite == id, onClick = { selectedTuningSuite = id }, label = { Text(label) })
                        }
                    }
                    Text("Apps & Modules", style = MaterialTheme.typography.labelLarge)
                    catalog.filter { it.category != "tuning_suite" }.forEach { app ->
                        val checked = selectedAppIds.contains(app.id)
                        Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                            Checkbox(
                                checked = checked,
                                onCheckedChange = { isChecked ->
                                    selectedAppIds = if (isChecked) selectedAppIds + app.id else selectedAppIds - app.id
                                },
                            )
                            Column(modifier = Modifier.weight(1f)) {
                                Text(app.name, style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.Medium)
                                Text(app.description, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                app.safetyNotes?.let { note ->
                                    Text(note, style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.error)
                                }
                            }
                        }
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxWidth()) {
                        Button(enabled = !busy, onClick = { runIdriveDeckLive(install = true) }, modifier = Modifier.weight(1f)) {
                            Icon(Icons.Rounded.InstallMobile, contentDescription = null, modifier = Modifier.size(18.dp))
                            Spacer(Modifier.width(6.dp))
                            Text("Backup & Install")
                        }
                        OutlinedButton(enabled = !busy, onClick = { runIdriveDeckLive(install = false) }, modifier = Modifier.weight(1f)) {
                            Icon(Icons.Rounded.DeleteOutline, contentDescription = null, modifier = Modifier.size(18.dp))
                            Spacer(Modifier.width(6.dp))
                            Text("Backup & Uninstall")
                        }
                    }
                    TextButton(onClick = { openUrl(IDRVEDECK_REPO_URL) }) { Text("View inotbarnacle/iDriveDeck on GitHub") }
                }
            }
        }

        item {
            ElevatedCard(shape = RoundedCornerShape(18.dp), modifier = Modifier.fillMaxWidth()) {
                Column(modifier = Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Text("Step 3: Custom / Developer App Install", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                    Text(
                        "Package your own QNX/ID5 plugin as a .zip and deploy it directly to /var/opt/hmi/data/ID5/Plugins/<Folder> with automatic backup and SHA-256 readback verification.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    OutlinedTextField(
                        value = customPluginFolder,
                        onValueChange = { customPluginFolder = it },
                        label = { Text("Plugin Folder Name (e.g. MyCustomApp)") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxWidth()) {
                        FilledTonalButton(
                            enabled = !busy,
                            onClick = { customZipPicker.launch(arrayOf("application/zip", "application/octet-stream")) },
                            modifier = Modifier.weight(1f),
                        ) {
                            Icon(Icons.Rounded.FolderOpen, contentDescription = null, modifier = Modifier.size(18.dp))
                            Spacer(Modifier.width(6.dp))
                            Text(customZipDisplayName ?: "Select .zip")
                        }
                        Button(
                            enabled = !busy && customZipLocalPath != null,
                            onClick = { deployCustomAppLive() },
                            modifier = Modifier.weight(1f),
                        ) {
                            Icon(Icons.Rounded.Upload, contentDescription = null, modifier = Modifier.size(18.dp))
                            Spacer(Modifier.width(6.dp))
                            Text("Backup & Deploy")
                        }
                    }
                }
            }
        }

        if (deployOutputLines.isNotEmpty() || postInstallSteps.isNotEmpty()) {
            item {
                ElevatedCard(shape = RoundedCornerShape(18.dp), modifier = Modifier.fillMaxWidth()) {
                    Column(modifier = Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text("Deployment Result", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                        deployOutputLines.forEach { line -> Text(line, style = MaterialTheme.typography.bodySmall) }
                        HorizontalDivider()
                        postInstallSteps.forEach { step -> Text("- $step", style = MaterialTheme.typography.bodySmall) }
                    }
                }
            }
        }

        if (sessionBackups.isNotEmpty()) {
            item {
                ElevatedCard(shape = RoundedCornerShape(18.dp), modifier = Modifier.fillMaxWidth()) {
                    Column(modifier = Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text("Saved NBT Session Backups (${sessionBackups.size})", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                        sessionBackups.take(5).forEach { b ->
                            Surface(
                                shape = RoundedCornerShape(10.dp),
                                color = MaterialTheme.colorScheme.surfaceVariant,
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Column(modifier = Modifier.padding(10.dp)) {
                                    Text("${b.sessionId} (${b.operation})", style = MaterialTheme.typography.labelLarge)
                                    Text("VIN: ${b.vin} | Target: ${b.target}", style = MaterialTheme.typography.bodySmall)
                                    Text("Remote: ${b.remoteBackupDir}", style = MaterialTheme.typography.bodySmall)
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
