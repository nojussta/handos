package com.handos.bmw

import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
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
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.net.Inet4Address
import java.net.InetSocketAddress
import java.net.NetworkInterface
import java.net.Socket
import uniffi.bavarian_client_android.CarNetwork
import uniffi.bavarian_client_android.Client
import uniffi.bavarian_client_android.LineKind
import uniffi.bavarian_client_android.Listener

data class NbtOpDialogState(
    val title: String,
    val inProgress: Boolean,
    val lines: List<String>,
    val error: String? = null,
)

private fun detectCarNetwork(context: Context): CarNetwork? {
    val cm = context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
    if (cm != null) {
        var fallbackNetwork: CarNetwork? = null
        for (network in cm.allNetworks) {
            val caps = cm.getNetworkCapabilities(network) ?: continue
            if (!caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) &&
                !caps.hasTransport(NetworkCapabilities.TRANSPORT_USB)
            ) {
                continue
            }
            val lp = cm.getLinkProperties(network) ?: continue
            val ifaceName = lp.interfaceName ?: "eth0"
            val handle = network.networkHandle.toULong()
            for (la in lp.linkAddresses) {
                val addr = la.address as? Inet4Address ?: continue
                if (addr.isLinkLocalAddress) {
                    return CarNetwork(
                        handle = handle,
                        interfaceName = ifaceName,
                        address = addr.hostAddress ?: continue,
                        prefix = la.prefixLength.toUByte(),
                    )
                }
                if (fallbackNetwork == null) {
                    fallbackNetwork = CarNetwork(
                        handle = handle,
                        interfaceName = ifaceName,
                        address = addr.hostAddress ?: continue,
                        prefix = la.prefixLength.toUByte(),
                    )
                }
            }
            if (fallbackNetwork == null) {
                fallbackNetwork = CarNetwork(
                    handle = handle,
                    interfaceName = ifaceName,
                    address = "0.0.0.0",
                    prefix = 16.toUByte(),
                )
            }
        }
        if (fallbackNetwork != null) return fallbackNetwork
    }

    val ifaces = runCatching { NetworkInterface.getNetworkInterfaces() }.getOrNull() ?: return null
    var fallbackIface: CarNetwork? = null
    while (ifaces.hasMoreElements()) {
        val iface = ifaces.nextElement()
        if (!iface.isUp || iface.isLoopback) continue
        val isUsbOrEth = iface.name.startsWith("eth") ||
            iface.name.startsWith("usb") ||
            iface.name.startsWith("rndis") ||
            iface.name.startsWith("en")
        for (ia in iface.interfaceAddresses) {
            val addr = ia.address as? Inet4Address ?: continue
            if (addr.isLinkLocalAddress) {
                return CarNetwork(
                    handle = null,
                    interfaceName = iface.name,
                    address = addr.hostAddress ?: continue,
                    prefix = ia.networkPrefixLength.toUShort().toUByte(),
                )
            }
            if (isUsbOrEth && fallbackIface == null) {
                fallbackIface = CarNetwork(
                    handle = null,
                    interfaceName = iface.name,
                    address = addr.hostAddress ?: continue,
                    prefix = ia.networkPrefixLength.toUShort().toUByte(),
                )
            }
        }
        if (isUsbOrEth && fallbackIface == null) {
            fallbackIface = CarNetwork(
                handle = null,
                interfaceName = iface.name,
                address = "0.0.0.0",
                prefix = 16.toUByte(),
            )
        }
    }
    return fallbackIface
}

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
    demoMode: Boolean = false,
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
    var sshUnlockLogs by remember { mutableStateOf<List<String>>(emptyList()) }
    var demoSshUnlocked by remember { mutableStateOf(false) }
    var demoInstalledPlugins by remember { mutableStateOf(listOf("BoostDeck")) }
    var inspection by remember { mutableStateOf<HeadUnitInspectionUi?>(null) }
    var sessionBackups by remember { mutableStateOf<List<NbtSessionBackupUi>>(emptyList()) }
    var currentSessionBackup by remember { mutableStateOf<NbtSessionBackupUi?>(null) }
    var backupFeedbackText by remember { mutableStateOf<String?>(null) }
    var opDialog by remember { mutableStateOf<NbtOpDialogState?>(null) }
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
        if (demoMode) return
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
                if (demoMode) {
                    val ts = System.currentTimeMillis().toString()
                    val rec = NbtSessionBackupUi(
                        sessionId = "nbt_demo_$ts",
                        vin = activeVin,
                        timestamp = ts,
                        target = targetMode,
                        operation = "demo_session_start",
                        remoteBackupDir = "/var/opt/hmi/data/ID5/PluginBackups/$ts",
                        localSnapshotPath = "$backupDir/nbt_sessions/$activeVin/nbt_demo_$ts.json",
                        ecuBackupPath = "$backupDir/$activeVin/HU_NBT_demo.trc",
                    )
                    Result.success(rec)
                } else if (HandosBridge.isNativeLoaded) {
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
                if (demoMode) {
                    sessionBackups = (listOf(rec) + sessionBackups).distinctBy { it.sessionId }
                } else {
                    refreshSessionBackups()
                }
                val msg = if (demoMode) "Demo backup saved: ${rec.sessionId}" else "Backup saved: ${rec.sessionId}"
                backupFeedbackText = msg
                onStatusMessage(msg)
            }.onFailure { err ->
                val msg = "Backup failed: ${err.message}"
                backupFeedbackText = msg
                onStatusMessage(msg)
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
                if (demoMode) {
                    val addr = if (headUnitIp.contains(':')) headUnitIp else "$headUnitIp:22"
                    if (demoSshUnlocked) {
                        NbtSshStatusUi(
                            address = addr,
                            portOpen = true,
                            banner = "SSH-2.0-OpenSSH_7.9 QNX (Demo)",
                            stateLabel = "open_verified",
                            notes = listOf("Demo mode: SSH daemon banner verified on $addr."),
                        )
                    } else {
                        NbtSshStatusUi(
                            address = addr,
                            portOpen = false,
                            banner = null,
                            stateLabel = "locked",
                            notes = listOf("Demo mode: Port 22 locked. Tap 'Unlock SSH' to simulate."),
                        )
                    }
                } else if (HandosBridge.isNativeLoaded) {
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

    fun enableSshInApp() {
        scope.launch {
            busy = true
            if (demoMode) {
                sshUnlockLogs = listOf(
                    "Demo: Probing ENET link-local interface...",
                    "Demo: Authenticating with head unit ($headUnitIp)...",
                    "Demo: Temporary SSH daemon started on port 22.",
                )
                demoSshUnlocked = true
                busy = false
                onStatusMessage("Demo: SSH enabled on $headUnitIp.")
                checkSsh()
                return@launch
            }
            sshUnlockLogs = listOf("Starting SSH unlock...")
            onStatusMessage("Enabling SSH on head unit...")
            val client = runCatching {
                withContext(Dispatchers.IO) {
                    Client(server = null, insecure = false).apply {
                        setCarNetwork(detectCarNetwork(context))
                    }
                }
            }.getOrElse { err ->
                sshUnlockLogs = sshUnlockLogs + "Error: ${err.message}"
                onStatusMessage("SSH client error: ${err.message}")
                busy = false
                return@launch
            }

            val listener = object : Listener {
                override fun line(kind: LineKind, text: String) {
                    scope.launch(Dispatchers.Main) {
                        sshUnlockLogs = (sshUnlockLogs + text).takeLast(12)
                    }
                }

                override fun pairingCode(code: String) {}

                override fun headUnitReported(ip: String) {
                    scope.launch(Dispatchers.Main) {
                        if (ip.isNotBlank()) headUnitIp = ip
                    }
                }

                override fun headUnit(ip: String) {
                    scope.launch(Dispatchers.Main) {
                        if (ip.isNotBlank()) headUnitIp = ip
                    }
                }

                override fun agentInstalled(version: String) {}
                override fun agentDiffers(installed: String?, download: String) {}

                override fun done(success: Boolean) {
                    scope.launch(Dispatchers.Main) {
                        client.destroy()
                        busy = false
                        if (success) {
                            onStatusMessage("SSH enabled on $headUnitIp. Verifying Port 22...")
                            checkSsh()
                        } else {
                            onStatusMessage("SSH enablement did not complete. Check log above.")
                        }
                    }
                }
            }

            runCatching {
                withContext(Dispatchers.IO) {
                    client.enableSsh(headUnitIp.trim().ifEmpty { null }, listener)
                }
            }.onFailure { err ->
                client.destroy()
                sshUnlockLogs = sshUnlockLogs + "Failed: ${err.message}"
                onStatusMessage("Enable SSH failed: ${err.message}")
                busy = false
            }
        }
    }

    fun inspectHeadUnitLive() {
        scope.launch {
            busy = true
            withContext(Dispatchers.IO) {
                if (demoMode) {
                    val fp = "SHA256:demo-nbt-evo-fingerprint"
                    if (expectedFingerprint.isBlank()) expectedFingerprint = fp
                    firmwareText = "NBTevo_Y21432J"
                    splitNodeOmap = true
                    inspection = HeadUnitInspectionUi(
                        uname = "QNX hu-nbt2 6.5.0 armle (Demo)",
                        splitNodeOmap = true,
                        firmware = "NBTevo_Y21432J",
                        fingerprint = fp,
                        installedPlugins = demoInstalledPlugins,
                    )
                    onStatusMessage("Demo: Head unit inspected (${demoInstalledPlugins.size} plugin(s) found).")
                } else if (HandosBridge.isNativeLoaded) {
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
            val saved = NbtSessionBackupUi(
                sessionId = b.getString("session_id"),
                vin = b.getString("vin"),
                timestamp = b.getString("timestamp"),
                target = b.getString("target"),
                operation = b.getString("operation"),
                remoteBackupDir = b.getString("remote_plugin_backup_dir"),
                localSnapshotPath = b.getString("local_snapshot_path"),
                ecuBackupPath = b.optString("ecu_backup_path").takeIf { it.isNotBlank() && it != "null" },
            )
            currentSessionBackup = saved
            backupFeedbackText = "Backup saved: ${saved.sessionId}"
            val uploaded = d.optJSONArray("uploaded_files") ?: JSONArray()
            val removed = d.optJSONArray("removed_plugins") ?: JSONArray()
            val backedUp = d.optJSONArray("backed_up_plugins") ?: JSONArray()
            val lines = mutableListOf<String>()
            lines.add("Backup saved: ${saved.sessionId}")
            for (i in 0 until backedUp.length()) lines.add("Archived previous: ${backedUp.getString(i)}")
            for (i in 0 until uploaded.length()) lines.add("Installed + verified: ${uploaded.getString(i)}")
            for (i in 0 until removed.length()) lines.add("Removed: ${removed.getString(i)}")
            deployOutputLines = lines
            val stepsArr = d.optJSONArray("post_install_steps") ?: JSONArray()
            val steps = (0 until stepsArr.length()).map { stepsArr.getString(it) }
            postInstallSteps = steps
            opDialog = NbtOpDialogState(
                title = "$actionLabel Complete",
                inProgress = false,
                lines = lines + steps,
            )
            onStatusMessage("$actionLabel completed (backup saved: ${saved.sessionId}).")
        } else {
            val err = resp.optString("error", "Unknown error")
            opDialog = NbtOpDialogState(
                title = "$actionLabel Failed",
                inProgress = false,
                lines = emptyList(),
                error = err,
            )
            onStatusMessage("$actionLabel failed: $err")
        }
    }

    fun runIdriveDeckLive(install: Boolean) {
        val actionLabel = if (install) "iDriveDeck Install" else "iDriveDeck Uninstall"
        if (lowVoltageBlocked) {
            val msg = "Battery voltage (${String.format("%.2f", batteryVoltage)}V) is below 12.0V safe threshold."
            opDialog = NbtOpDialogState(actionLabel, false, emptyList(), msg)
            onStatusMessage("Blocked: $msg")
            return
        }
        if (!parkedSafetyConfirmed) {
            val msg = "Confirm that the car is parked, iDrive is awake, and wired ENET is connected."
            opDialog = NbtOpDialogState(actionLabel, false, emptyList(), msg)
            onStatusMessage(msg)
            return
        }
        val combined = buildList {
            addAll(selectedAppIds)
            if (selectedTuningSuite.isNotBlank()) add(selectedTuningSuite)
        }.distinct()
        if (combined.isEmpty()) {
            val msg = "Select at least one app first."
            opDialog = NbtOpDialogState(actionLabel, false, emptyList(), msg)
            onStatusMessage(msg)
            return
        }

        scope.launch {
            busy = true
            opDialog = NbtOpDialogState(
                title = actionLabel,
                inProgress = true,
                lines = listOf(
                    "1. Saving pre-session NBT backup...",
                    "2. Connecting to $headUnitIp over SSH...",
                    if (install) "3. Staging & verifying SHA-256 checksums..." else "3. Archiving selected plugins...",
                ),
            )
            withContext(Dispatchers.IO) {
                if (demoMode) {
                    val folders = combined.mapNotNull { id ->
                        catalog.find { it.id == id }?.pluginFolder
                    }
                    demoInstalledPlugins = if (install) {
                        (demoInstalledPlugins + folders).distinct()
                    } else {
                        demoInstalledPlugins.filterNot { it in folders }
                    }
                    inspection = inspection?.copy(installedPlugins = demoInstalledPlugins)
                    val summaryMsg = "Demo: ${if (install) "Installed" else "Removed"} ${folders.joinToString(", ")}."
                    opDialog = NbtOpDialogState(
                        title = actionLabel,
                        inProgress = false,
                        lines = listOf(
                            "1. Pre-session NBT backup saved (demo).",
                            "2. SSH session verified on $headUnitIp.",
                            if (install) "3. Verified SHA-256 & deployed to /var/opt/hmi/data/ID5/Plugins."
                            else "3. Archived & removed plugins from /var/opt/hmi/data/ID5/Plugins.",
                        ),
                    )
                    onStatusMessage(summaryMsg)
                } else if (HandosBridge.isNativeLoaded) {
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
                        parseLiveDeployResult(raw, actionLabel)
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
                        parseLiveDeployResult(raw, actionLabel)
                    }
                } else {
                    opDialog = NbtOpDialogState(actionLabel, false, emptyList(), "Native library not loaded.")
                }
            }
            refreshSessionBackups()
            busy = false
        }
    }

    fun deployCustomAppLive() {
        val actionLabel = "Custom App Install"
        if (lowVoltageBlocked) {
            val msg = "Battery voltage (${String.format("%.2f", batteryVoltage)}V) is below 12.0V safe threshold."
            opDialog = NbtOpDialogState(actionLabel, false, emptyList(), msg)
            onStatusMessage("Blocked: $msg")
            return
        }
        if (!parkedSafetyConfirmed) {
            val msg = "Confirm that the car is parked, iDrive is awake, and wired ENET is connected."
            opDialog = NbtOpDialogState(actionLabel, false, emptyList(), msg)
            onStatusMessage(msg)
            return
        }
        val zipPath = customZipLocalPath
        if (zipPath.isNullOrBlank()) {
            val msg = "Choose a custom app .zip bundle first."
            opDialog = NbtOpDialogState(actionLabel, false, emptyList(), msg)
            onStatusMessage(msg)
            return
        }
        scope.launch {
            busy = true
            opDialog = NbtOpDialogState(
                title = "Installing $customPluginFolder",
                inProgress = true,
                lines = listOf(
                    "1. Saving pre-session NBT backup...",
                    "2. Connecting to $headUnitIp over SSH...",
                    "3. Staging & verifying SHA-256 checksums...",
                ),
            )
            withContext(Dispatchers.IO) {
                if (demoMode) {
                    val folderName = customPluginFolder.ifBlank { "CustomPlugin" }
                    demoInstalledPlugins = (demoInstalledPlugins + folderName).distinct()
                    inspection = inspection?.copy(installedPlugins = demoInstalledPlugins)
                    opDialog = NbtOpDialogState(
                        title = "Custom app '$folderName'",
                        inProgress = false,
                        lines = listOf(
                            "1. Pre-session NBT backup saved (demo).",
                            "2. SSH session verified on $headUnitIp.",
                            "3. Staged & verified custom bundle in /var/opt/hmi/data/ID5/Plugins/$folderName.",
                        ),
                    )
                    onStatusMessage("Demo: Custom app '$folderName' installed.")
                } else if (HandosBridge.isNativeLoaded) {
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
                    parseLiveDeployResult(raw, "Custom app '$customPluginFolder'")
                } else {
                    opDialog = NbtOpDialogState(actionLabel, false, emptyList(), "Native library not loaded.")
                }
            }
            refreshSessionBackups()
            busy = false
        }
    }

    opDialog?.let { dlg ->
        AlertDialog(
            onDismissRequest = { if (!dlg.inProgress) opDialog = null },
            title = { Text(dlg.title, fontWeight = FontWeight.SemiBold) },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (dlg.inProgress) {
                        LinearProgressIndicator(modifier = Modifier.fillMaxWidth())
                    }
                    dlg.error?.let { err ->
                        Surface(
                            shape = RoundedCornerShape(10.dp),
                            color = MaterialTheme.colorScheme.errorContainer,
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Text(
                                err,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onErrorContainer,
                                modifier = Modifier.padding(10.dp),
                            )
                        }
                    }
                    dlg.lines.forEach { line ->
                        Text(line, style = MaterialTheme.typography.bodySmall)
                    }
                }
            },
            confirmButton = {
                if (!dlg.inProgress) {
                    Button(onClick = { opDialog = null }) { Text("Done") }
                }
            },
        )
    }

    LazyColumn(
        verticalArrangement = Arrangement.spacedBy(12.dp),
        contentPadding = PaddingValues(bottom = 16.dp),
    ) {
        item {
            ElevatedCard(shape = RoundedCornerShape(18.dp), modifier = Modifier.fillMaxWidth()) {
                Column(modifier = Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Text(
                        "NBT Session Backup",
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.SemiBold,
                    )
                    Text(
                        "A backup is automatically saved before every session, install, or uninstall.",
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
                                Text("Active Backup: ${b.sessionId}", style = MaterialTheme.typography.labelLarge, fontWeight = FontWeight.SemiBold)
                                Text("Head unit: ${b.remoteBackupDir}", style = MaterialTheme.typography.bodySmall)
                                b.ecuBackupPath?.let { ecuPath ->
                                    Text("ECU coding: $ecuPath", style = MaterialTheme.typography.bodySmall)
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
                                "Battery voltage ${String.format("%.2f", batteryVoltage)}V is below 12.0V. Connect a charger before continuing.",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onErrorContainer,
                                modifier = Modifier.padding(12.dp),
                            )
                        }
                    }
                    Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.fillMaxWidth()) {
                        Checkbox(checked = parkedSafetyConfirmed, onCheckedChange = { parkedSafetyConfirmed = it })
                        Text(
                            "Car is parked, iDrive is awake, and wired ENET is connected",
                            style = MaterialTheme.typography.bodySmall,
                        )
                    }
                    FilledTonalButton(
                        enabled = !busy,
                        onClick = { startPreSessionBackup() },
                        shape = RoundedCornerShape(12.dp),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Icon(Icons.Rounded.Backup, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(8.dp))
                        Text("Save Backup Now", maxLines = 1)
                    }
                    backupFeedbackText?.let { fb ->
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            Icon(
                                Icons.Rounded.CheckCircle,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.primary,
                                modifier = Modifier.size(16.dp),
                            )
                            Text(
                                fb,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.primary,
                                fontWeight = FontWeight.Medium,
                            )
                        }
                    }
                }
            }
        }

        item {
            ElevatedCard(shape = RoundedCornerShape(18.dp), modifier = Modifier.fillMaxWidth()) {
                Column(modifier = Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Text("Step 1: SSH Enablement", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                    Text(
                        "Enable temporary SSH on the head unit over wired ENET before installing apps.",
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
                        label = { Text("SSH Password (optional)") },
                        visualTransformation = PasswordVisualTransformation(),
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text("Split-node NBT Evo", style = MaterialTheme.typography.bodySmall)
                        Switch(checked = splitNodeOmap, onCheckedChange = { splitNodeOmap = it })
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxWidth()) {
                        Button(
                            enabled = !busy,
                            onClick = { enableSshInApp() },
                            shape = RoundedCornerShape(12.dp),
                            modifier = Modifier.weight(1f),
                        ) {
                            Icon(Icons.Rounded.Key, contentDescription = null, modifier = Modifier.size(18.dp))
                            Spacer(Modifier.width(6.dp))
                            Text("Enable SSH", maxLines = 1)
                        }
                        FilledTonalButton(
                            enabled = !busy,
                            onClick = { checkSsh() },
                            shape = RoundedCornerShape(12.dp),
                            modifier = Modifier.weight(1f),
                        ) {
                            Icon(Icons.Rounded.NetworkCheck, contentDescription = null, modifier = Modifier.size(18.dp))
                            Spacer(Modifier.width(6.dp))
                            Text("Verify SSH", maxLines = 1)
                        }
                    }
                    if (sshUnlockLogs.isNotEmpty()) {
                        Surface(
                            shape = RoundedCornerShape(12.dp),
                            color = MaterialTheme.colorScheme.surfaceVariant,
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Column(modifier = Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                sshUnlockLogs.forEach { logLine ->
                                    Text(logLine, style = MaterialTheme.typography.bodySmall)
                                }
                            }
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
                    Text("Step 2: iDriveDeck Apps", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                    OutlinedTextField(
                        value = firmwareText,
                        onValueChange = { firmwareText = it },
                        label = { Text("Head Unit Firmware") },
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
                    Text("Tuning Suite", style = MaterialTheme.typography.labelLarge)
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
                }
            }
        }

        item {
            ElevatedCard(shape = RoundedCornerShape(18.dp), modifier = Modifier.fillMaxWidth()) {
                Column(modifier = Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Text("Step 3: Custom App Install", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                    Text(
                        "Install your own custom plugin from a .zip archive with automatic backup.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    OutlinedTextField(
                        value = customPluginFolder,
                        onValueChange = { customPluginFolder = it },
                        label = { Text("Plugin Folder Name") },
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
