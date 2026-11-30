package com.handos.bmw

import android.content.Intent
import android.net.Uri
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
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.net.InetSocketAddress
import java.net.Socket

private const val BAVARIAN_SSH_URL = "https://ssh.bavarian-aa.uk/"
private const val BAVARIAN_SSH_APK_URL = "https://ssh.bavarian-aa.uk/downloads/bavarian-ssh-client-android.apk"
private const val IDRVEDECK_REPO_URL = "https://github.com/inotbarnacle/iDriveDeck"
private const val IDRVEDECK_RELEASE_URL = "https://github.com/inotbarnacle/iDriveDeck/releases/tag/installer-v0.7.19"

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
    backupDir: String,
    onStatusMessage: (String) -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()

    var headUnitIp by remember { mutableStateOf("169.254.199.99") }
    var firmwareText by remember { mutableStateOf("NBTevo_N18032I") }
    var targetMode by remember { mutableStateOf("nbt_evo_fullscreen") }
    var resolution by remember { mutableStateOf("1280x480") }
    var splitNodeOmap by remember { mutableStateOf(true) }

    var sshStatus by remember { mutableStateOf<NbtSshStatusUi?>(null) }
    var sessionBackups by remember { mutableStateOf<List<NbtSessionBackupUi>>(emptyList()) }
    var currentSessionBackup by remember { mutableStateOf<NbtSessionBackupUi?>(null) }
    var stagedCommands by remember { mutableStateOf<List<String>>(emptyList()) }
    var postInstallSteps by remember { mutableStateOf<List<String>>(emptyList()) }
    var busy by remember { mutableStateOf(false) }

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
        } else {
            val dir = File(backupDir, "nbt_sessions/$activeVin")
            if (dir.exists()) {
                sessionBackups = dir.listFiles { f -> f.extension == "json" }
                    ?.sortedByDescending { it.name }
                    ?.mapNotNull { file ->
                        runCatching {
                            val o = JSONObject(file.readText())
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
                        }.getOrNull()
                    } ?: emptyList()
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
                        notes = listOf(
                            if (open) "Port 22 reachable on $addr." else "Port 22 closed. Run Bavarian SSH Client first.",
                        ),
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

    fun runInstallOrUninstall(install: Boolean) {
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
                val csv = combined.joinToString(",")
                if (HandosBridge.isNativeLoaded) {
                    val raw = if (install) {
                        HandosBridge.nativePrepareNbtAppInstall(
                            activeVin,
                            headUnitIp,
                            targetMode,
                            resolution,
                            firmwareText,
                            csv,
                            splitNodeOmap,
                            backupDir,
                        )
                    } else {
                        HandosBridge.nativePrepareNbtAppUninstall(
                            activeVin,
                            headUnitIp,
                            targetMode,
                            resolution,
                            firmwareText,
                            csv,
                            splitNodeOmap,
                            backupDir,
                        )
                    }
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
                        val cmdsArr = d.optJSONArray("staged_commands") ?: JSONArray()
                        stagedCommands = (0 until cmdsArr.length()).map { cmdsArr.getString(it) }
                        val stepsArr = d.optJSONArray("post_install_steps") ?: JSONArray()
                        postInstallSteps = (0 until stepsArr.length()).map { stepsArr.getString(it) }
                        onStatusMessage("NBT ${if (install) "install" else "uninstall"} plan & backup ready.")
                    } else {
                        onStatusMessage("Failed: ${resp.optString("error")}")
                    }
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
            ElevatedCard(
                shape = RoundedCornerShape(18.dp),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(
                    modifier = Modifier.padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            "NBT Session & Mandatory Backup",
                            style = MaterialTheme.typography.titleMedium,
                            fontWeight = FontWeight.SemiBold,
                        )
                        FilledTonalButton(enabled = !busy, onClick = { startPreSessionBackup() }) {
                            Icon(Icons.Rounded.Backup, contentDescription = null, modifier = Modifier.size(18.dp))
                            Spacer(Modifier.width(6.dp))
                            Text("Save Backup")
                        }
                    }
                    Text(
                        "A pre-session NBT backup is automatically created and saved before every session, install, or uninstall.",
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
                }
            }
        }

        item {
            ElevatedCard(
                shape = RoundedCornerShape(18.dp),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(
                    modifier = Modifier.padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Text(
                        "Step 1: SSH Enablement (ssh.bavarian-aa.uk)",
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.SemiBold,
                    )
                    Text(
                        "Connect via wired ENET with iDrive awake. Temporary SSH stays open until the head unit reboots.",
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
                            onClick = { openUrl(BAVARIAN_SSH_APK_URL) },
                            modifier = Modifier.weight(1f),
                        ) {
                            Icon(Icons.Rounded.Key, contentDescription = null, modifier = Modifier.size(18.dp))
                            Spacer(Modifier.width(6.dp))
                            Text("Enable SSH (Bavarian APK)")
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
                    TextButton(onClick = { openUrl(BAVARIAN_SSH_URL) }) {
                        Text("Open ssh.bavarian-aa.uk instructions")
                    }
                    sshStatus?.let { st ->
                        Surface(
                            shape = RoundedCornerShape(12.dp),
                            color = if (st.portOpen) MaterialTheme.colorScheme.primaryContainer else MaterialTheme.colorScheme.errorContainer,
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Column(modifier = Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                Text(
                                    "SSH ${st.address}: ${if (st.portOpen) "OPEN (${st.stateLabel})" else "LOCKED"}",
                                    style = MaterialTheme.typography.labelLarge,
                                    fontWeight = FontWeight.SemiBold,
                                )
                                st.banner?.let { Text("Banner: $it", style = MaterialTheme.typography.bodySmall) }
                                st.notes.forEach { n -> Text("- $n", style = MaterialTheme.typography.bodySmall) }
                            }
                        }
                    }
                }
            }
        }

        item {
            ElevatedCard(
                shape = RoundedCornerShape(18.dp),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(
                    modifier = Modifier.padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            "Step 2: iDriveDeck Installer",
                            style = MaterialTheme.typography.titleMedium,
                            fontWeight = FontWeight.SemiBold,
                        )
                        TextButton(onClick = { openUrl(IDRVEDECK_RELEASE_URL) }) {
                            Text("v0.7.19 Releases")
                        }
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
                            FilterChip(
                                selected = targetMode == id,
                                onClick = { targetMode = id },
                                label = { Text(label) },
                            )
                        }
                    }
                    Text("Display Resolution", style = MaterialTheme.typography.labelLarge)
                    LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        val resolutions = listOf("800x480", "960x480", "1280x480", "1440x540", "1920x720")
                        items(resolutions) { res ->
                            FilterChip(
                                selected = resolution == res,
                                onClick = { resolution = res },
                                label = { Text(res) },
                            )
                        }
                    }

                    Text("Tuning Suite (Choose at most one)", style = MaterialTheme.typography.labelLarge)
                    LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        val suites = listOf("" to "None") + catalog.filter { it.category == "tuning_suite" }.map { it.id to it.name }
                        items(suites) { (id, label) ->
                            FilterChip(
                                selected = selectedTuningSuite == id,
                                onClick = { selectedTuningSuite = id },
                                label = { Text(label) },
                            )
                        }
                    }

                    Text("Apps & Modules", style = MaterialTheme.typography.labelLarge)
                    catalog.filter { it.category != "tuning_suite" }.forEach { app ->
                        val checked = selectedAppIds.contains(app.id)
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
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
                        Button(
                            enabled = !busy,
                            onClick = { runInstallOrUninstall(install = true) },
                            modifier = Modifier.weight(1f),
                        ) {
                            Icon(Icons.Rounded.InstallMobile, contentDescription = null, modifier = Modifier.size(18.dp))
                            Spacer(Modifier.width(6.dp))
                            Text("Backup & Install")
                        }
                        OutlinedButton(
                            enabled = !busy,
                            onClick = { runInstallOrUninstall(install = false) },
                            modifier = Modifier.weight(1f),
                        ) {
                            Icon(Icons.Rounded.DeleteOutline, contentDescription = null, modifier = Modifier.size(18.dp))
                            Spacer(Modifier.width(6.dp))
                            Text("Backup & Uninstall")
                        }
                    }
                    TextButton(onClick = { openUrl(IDRVEDECK_REPO_URL) }) {
                        Text("View inotbarnacle/iDriveDeck on GitHub")
                    }
                }
            }
        }

        if (stagedCommands.isNotEmpty() || postInstallSteps.isNotEmpty()) {
            item {
                ElevatedCard(shape = RoundedCornerShape(18.dp), modifier = Modifier.fillMaxWidth()) {
                    Column(modifier = Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text("Staged Deployment Plan", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                        stagedCommands.forEach { cmd ->
                            Text(cmd, style = MaterialTheme.typography.bodySmall)
                        }
                        HorizontalDivider()
                        postInstallSteps.forEach { step ->
                            Text("- $step", style = MaterialTheme.typography.bodySmall)
                        }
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
