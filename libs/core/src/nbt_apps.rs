use crate::backup::BackupManager;
use crate::error::{HandosError, Result};
use crate::nbt_evo_aa::{HeadUnitSshClient, TcpSshProbe, DEFAULT_NBT_EVO_HOST};
use crate::session::HandosSession;
use crate::transport::Transport;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Read;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const BAVARIAN_SSH_URL: &str = "https://ssh.bavarian-aa.uk/";
pub const BAVARIAN_SSH_ANDROID_APK_URL: &str =
    "https://ssh.bavarian-aa.uk/downloads/bavarian-ssh-client-android.apk";
pub const IDRVEDECK_REPO_URL: &str = "https://github.com/inotbarnacle/iDriveDeck";
pub const IDRVEDECK_RELEASE_URL: &str =
    "https://github.com/inotbarnacle/iDriveDeck/releases/tag/installer-v0.7.19";
pub const IDRVEDECK_PACKAGES_BASE_URL: &str =
    "https://raw.githubusercontent.com/inotbarnacle/iDriveDeck/main/packages";

pub const DEFAULT_NBT_GATEWAY_IP: &str = "169.254.21.3";
pub const ID5_ROOT_PATH: &str = "/var/opt/hmi/data/ID5";
pub const ID5_PLUGINS_PATH: &str = "/var/opt/hmi/data/ID5/Plugins";
pub const ID5_PLUGIN_BACKUPS_PATH: &str = "/var/opt/hmi/data/ID5/PluginBackups";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HeadUnitTarget {
    NbtEvoStandard,
    NbtEvoFullscreen,
    EntryNav2Beta,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplayResolution {
    R800x480,
    R960x480,
    R1280x480,
    R1440x540,
    R1920x720,
}

impl DisplayResolution {
    pub fn label(&self) -> &'static str {
        match self {
            Self::R800x480 => "800x480",
            Self::R960x480 => "960x480",
            Self::R1280x480 => "1280x480",
            Self::R1440x540 => "1440x540",
            Self::R1920x720 => "1920x720",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SshEnablementState {
    Locked,
    OpenUnverified,
    OpenVerified,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NbtSshStatus {
    pub address: String,
    pub port_open: bool,
    pub ssh_banner: Option<String>,
    pub state: SshEnablementState,
    pub bavarian_ssh_url: String,
    pub bavarian_ssh_apk_url: String,
    pub notes: Vec<String>,
}

/// Probes TCP port 22 on the target head unit and reads an SSH banner if available.
pub fn check_nbt_ssh_status(address: &str, timeout: Duration) -> NbtSshStatus {
    let target_addr = if address.trim().is_empty() {
        DEFAULT_NBT_EVO_HOST.to_string()
    } else if address.contains(':') {
        address.trim().to_string()
    } else {
        format!("{}:22", address.trim())
    };

    let mut notes = vec![
        "Park the car, wake iDrive, and connect via wired ENET.".to_string(),
        "Temporary SSH from bavarian-ssh-client stays open until the head unit reboots."
            .to_string(),
    ];

    let resolved: Option<SocketAddr> = target_addr
        .to_socket_addrs()
        .ok()
        .and_then(|mut iter| iter.next());

    let Some(sock) = resolved else {
        notes.push(format!("Invalid head-unit address '{target_addr}'."));
        return NbtSshStatus {
            address: target_addr,
            port_open: false,
            ssh_banner: None,
            state: SshEnablementState::Locked,
            bavarian_ssh_url: BAVARIAN_SSH_URL.to_string(),
            bavarian_ssh_apk_url: BAVARIAN_SSH_ANDROID_APK_URL.to_string(),
            notes,
        };
    };

    match TcpStream::connect_timeout(&sock, timeout) {
        Ok(mut stream) => {
            let _ = stream.set_read_timeout(Some(Duration::from_millis(800)));
            let mut buf = [0u8; 256];
            let banner = match stream.read(&mut buf) {
                Ok(n) if n > 0 => {
                    let raw = String::from_utf8_lossy(&buf[..n]).trim().to_string();
                    if raw.is_empty() {
                        None
                    } else {
                        Some(raw)
                    }
                }
                _ => None,
            };

            let state = if banner
                .as_deref()
                .map(|b| b.starts_with("SSH-"))
                .unwrap_or(false)
            {
                notes.push(
                    "SSH daemon banner verified; ready for compatibility check & install."
                        .to_string(),
                );
                SshEnablementState::OpenVerified
            } else {
                notes.push(
                    "Port 22 is open; proceed with SSH fingerprint verification.".to_string(),
                );
                SshEnablementState::OpenUnverified
            };

            NbtSshStatus {
                address: target_addr,
                port_open: true,
                ssh_banner: banner,
                state,
                bavarian_ssh_url: BAVARIAN_SSH_URL.to_string(),
                bavarian_ssh_apk_url: BAVARIAN_SSH_ANDROID_APK_URL.to_string(),
                notes,
            }
        }
        Err(_) => {
            notes.push(
                "Port 22 is closed/unreachable. Run Bavarian SSH Client to enable temporary SSH first."
                    .to_string(),
            );
            NbtSshStatus {
                address: target_addr,
                port_open: false,
                ssh_banner: None,
                state: SshEnablementState::Locked,
                bavarian_ssh_url: BAVARIAN_SSH_URL.to_string(),
                bavarian_ssh_apk_url: BAVARIAN_SSH_ANDROID_APK_URL.to_string(),
                notes,
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NbtAppCategory {
    Dashboard,
    Diagnostics,
    Utility,
    TuningSuite,
    OptionalModule,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IdriveDeckApp {
    pub id: String,
    pub name: String,
    pub plugin_folder: String,
    pub package_zip: String,
    pub category: NbtAppCategory,
    pub connector_id: Option<u16>,
    pub description: String,
    pub safety_notes: Option<String>,
}

/// Returns the curated catalog of iDriveDeck applications from inotbarnacle/iDriveDeck.
pub fn idrive_deck_catalog() -> Vec<IdriveDeckApp> {
    vec![
        IdriveDeckApp {
            id: "boostdeck".to_string(),
            name: "BoostDeck".to_string(),
            plugin_folder: "BoostDeck".to_string(),
            package_zip: "dashboard.zip".to_string(),
            category: NbtAppCategory::Dashboard,
            connector_id: None,
            description: "9 configurable gauges (boost, temps, ethanol, DCT temp) with alerts."
                .to_string(),
            safety_notes: None,
        },
        IdriveDeckApp {
            id: "shiftdeck".to_string(),
            name: "ShiftDeck".to_string(),
            plugin_folder: "ShiftDeck".to_string(),
            package_zip: "dashboard.zip".to_string(),
            category: NbtAppCategory::Dashboard,
            connector_id: None,
            description: "Live speed, RPM bar, and adjustable shift lights (6,000-8,000 RPM)."
                .to_string(),
            safety_notes: None,
        },
        IdriveDeckApp {
            id: "warmdeck".to_string(),
            name: "WarmDeck".to_string(),
            plugin_folder: "WarmDeck".to_string(),
            package_zip: "warmdeck.zip".to_string(),
            category: NbtAppCategory::Dashboard,
            connector_id: None,
            description:
                "Oil (85 C), coolant (75 C), and transmission (40 C) warm-up tracker & RPM guide."
                    .to_string(),
            safety_notes: None,
        },
        IdriveDeckApp {
            id: "launchdeck".to_string(),
            name: "LaunchDeck".to_string(),
            plugin_folder: "LaunchDeck".to_string(),
            package_zip: "launchdeck.zip".to_string(),
            category: NbtAppCategory::Dashboard,
            connector_id: Some(120),
            description: "0-60 / 60-130 mph and 0-100 / 100-200 km/h performance timer."
                .to_string(),
            safety_notes: None,
        },
        IdriveDeckApp {
            id: "engine_codes".to_string(),
            name: "Engine Fault Codes".to_string(),
            plugin_folder: "EngineCodes".to_string(),
            package_zip: "dashboard.zip".to_string(),
            category: NbtAppCategory::Diagnostics,
            connector_id: None,
            description: "Read, describe, and clear DME engine fault codes from iDrive."
                .to_string(),
            safety_notes: Some("Park with ignition on and engine off before clearing faults.".to_string()),
        },
        IdriveDeckApp {
            id: "road_jet".to_string(),
            name: "Road Jet".to_string(),
            plugin_folder: "RoadJet".to_string(),
            package_zip: "road-jet.zip".to_string(),
            category: NbtAppCategory::Utility,
            connector_id: None,
            description: "Interactive mini-game controlled by throttle and steering (<= 8 km/h)."
                .to_string(),
            safety_notes: Some("Only active at 8 km/h (5 mph) or below.".to_string()),
        },
        IdriveDeckApp {
            id: "beamer".to_string(),
            name: "BEAMer".to_string(),
            plugin_folder: "BEAMer".to_string(),
            package_zip: "beamer.zip".to_string(),
            category: NbtAppCategory::Utility,
            connector_id: None,
            description: "Front, Rear, Both, and Insane exterior lighting patterns."
                .to_string(),
            safety_notes: Some("Requires valid speed of 8 km/h (5 mph) or less.".to_string()),
        },
        IdriveDeckApp {
            id: "mhd_suite".to_string(),
            name: "MHD+ Suite".to_string(),
            plugin_folder: "MhdMaps".to_string(),
            package_zip: "dashboard.zip".to_string(),
            category: NbtAppCategory::TuningSuite,
            connector_id: None,
            description: "4 MHD map slots, Exhaust Flap control, and Max Cooling."
                .to_string(),
            safety_notes: Some("Select only one tuning suite (MHD+, Bootmod3, or MG Flasher).".to_string()),
        },
        IdriveDeckApp {
            id: "bootmod3_suite".to_string(),
            name: "Bootmod3 Suite".to_string(),
            plugin_folder: "Bootmod3Suite".to_string(),
            package_zip: "bootmod3.zip".to_string(),
            category: NbtAppCategory::TuningSuite,
            connector_id: None,
            description:
                "CustomROM map slots, Exhaust Flap, Active Sound, and burble presets."
                    .to_string(),
            safety_notes: Some("Select only one tuning suite (MHD+, Bootmod3, or MG Flasher).".to_string()),
        },
        IdriveDeckApp {
            id: "mg_flasher".to_string(),
            name: "MG Flasher".to_string(),
            plugin_folder: "MgFlasher".to_string(),
            package_zip: "mgflasher.zip".to_string(),
            category: NbtAppCategory::TuningSuite,
            connector_id: Some(116),
            description: "MG Flasher map slots, burble slots, and Max Cooling."
                .to_string(),
            safety_notes: Some("Select only one tuning suite (MHD+, Bootmod3, or MG Flasher).".to_string()),
        },
        IdriveDeckApp {
            id: "hybriddeck".to_string(),
            name: "HybridDeck".to_string(),
            plugin_folder: "HybridDeck".to_string(),
            package_zip: "hybriddeck.zip".to_string(),
            category: NbtAppCategory::OptionalModule,
            connector_id: Some(117),
            description: "Plug-in hybrid battery charge, health, power, voltage, and temps."
                .to_string(),
            safety_notes: None,
        },
        IdriveDeckApp {
            id: "xdrive_control".to_string(),
            name: "xDrive Control (Experimental)".to_string(),
            plugin_folder: "XDriveControl".to_string(),
            package_zip: "xdrive.zip".to_string(),
            category: NbtAppCategory::OptionalModule,
            connector_id: None,
            description: "Temporarily select RWD mode on supported F/G-series DSC units."
                .to_string(),
            safety_notes: Some(
                "Requires confirmed Park & zero speed. F-series DSC_25 requires engine running; G-series requires engine off."
                    .to_string(),
            ),
        },
    ]
}

/// Validates app selection rules (non-empty, known IDs, at most one tuning suite).
pub fn validate_app_selection(app_ids: &[String]) -> Result<Vec<IdriveDeckApp>> {
    if app_ids.is_empty() {
        return Err(HandosError::Protocol(
            "select at least one iDriveDeck app".to_string(),
        ));
    }

    let catalog = idrive_deck_catalog();
    let mut selected = Vec::new();
    let mut tuning_count = 0usize;

    for id in app_ids {
        let app = catalog
            .iter()
            .find(|item| item.id == *id)
            .cloned()
            .ok_or_else(|| HandosError::Protocol(format!("unknown iDriveDeck app '{id}'")))?;
        if !selected
            .iter()
            .any(|existing: &IdriveDeckApp| existing.id == app.id)
        {
            if app.category == NbtAppCategory::TuningSuite {
                tuning_count += 1;
            }
            selected.push(app);
        }
    }

    if tuning_count > 1 {
        return Err(HandosError::Protocol(
            "only one tuning suite (MHD+ Suite, Bootmod3 Suite, or MG Flasher) may be installed at once"
                .to_string(),
        ));
    }

    Ok(selected)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NbtSessionBackup {
    pub session_id: String,
    pub vin: String,
    pub timestamp: String,
    pub head_unit_ip: String,
    pub target: HeadUnitTarget,
    pub firmware: Option<String>,
    pub ecu_backup_path: Option<String>,
    pub remote_plugin_backup_dir: String,
    pub previous_plugins: Vec<String>,
    pub operation: String,
    pub selected_apps: Vec<String>,
    pub local_snapshot_path: String,
}

fn sanitize_segment(input: &str) -> String {
    let cleaned: String = input
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "UNKNOWN".to_string()
    } else {
        cleaned
    }
}

/// Creates and persists a mandatory pre-session NBT backup record before any NBT action runs.
#[allow(clippy::too_many_arguments)]
pub fn create_pre_session_nbt_backup(
    backup_root: impl AsRef<Path>,
    vin: &str,
    head_unit_ip: &str,
    target: HeadUnitTarget,
    firmware: Option<&str>,
    ecu_backup_path: Option<String>,
    previous_plugins: Vec<String>,
    operation: &str,
    selected_apps: Vec<String>,
) -> Result<NbtSessionBackup> {
    let safe_vin = sanitize_segment(vin);
    let session_dir = backup_root.as_ref().join("nbt_sessions").join(&safe_vin);
    fs::create_dir_all(&session_dir).map_err(|e| {
        HandosError::Backup(format!(
            "failed to create NBT session backup dir '{}': {e}",
            session_dir.display()
        ))
    })?;

    let base_ts = Utc::now().format("%Y%m%d_%H%M%S%.6f").to_string();
    let mut seq = 0u32;
    let (timestamp, snapshot_path) = loop {
        let ts = if seq == 0 {
            base_ts.clone()
        } else {
            format!("{base_ts}-{seq:02}")
        };
        let candidate = session_dir.join(format!("nbt_session_{ts}.json"));
        if !candidate.exists() {
            break (ts, candidate);
        }
        seq += 1;
    };

    let session_id = format!("nbt_{timestamp}");
    let remote_plugin_backup_dir = format!("{ID5_PLUGIN_BACKUPS_PATH}/{timestamp}");

    let record = NbtSessionBackup {
        session_id,
        vin: safe_vin,
        timestamp,
        head_unit_ip: head_unit_ip.to_string(),
        target,
        firmware: firmware.map(|s| s.to_string()),
        ecu_backup_path,
        remote_plugin_backup_dir,
        previous_plugins,
        operation: operation.to_string(),
        selected_apps,
        local_snapshot_path: snapshot_path.to_string_lossy().into_owned(),
    };

    let serialized = serde_json::to_string_pretty(&record)?;
    fs::write(&snapshot_path, &serialized).map_err(|e| {
        HandosError::Backup(format!(
            "failed to write NBT session backup '{}': {e}",
            snapshot_path.display()
        ))
    })?;

    // Verify backup file on disk can be read back cleanly.
    let raw_back = fs::read_to_string(&snapshot_path).map_err(|e| {
        HandosError::Backup(format!(
            "failed to verify NBT session backup '{}': {e}",
            snapshot_path.display()
        ))
    })?;
    let _: NbtSessionBackup = serde_json::from_str(&raw_back)?;

    Ok(record)
}

/// Captures a live HU_NBT / HU_NBT2 coding backup when a diagnostic session is active,
/// and always saves a pre-session NBT snapshot on disk.
#[allow(clippy::too_many_arguments)]
pub fn create_pre_session_nbt_backup_with_ecu<T: Transport>(
    session: Option<&mut HandosSession<T>>,
    backup_root: impl AsRef<Path>,
    vin: &str,
    head_unit_ip: &str,
    target: HeadUnitTarget,
    firmware: Option<&str>,
    previous_plugins: Vec<String>,
    operation: &str,
    selected_apps: Vec<String>,
) -> Result<NbtSessionBackup> {
    let mut resolved_vin = vin.to_string();
    let mut resolved_fw = firmware.map(|s| s.to_string());
    let mut ecu_backup_path = None;

    if let Some(sess) = session {
        let vehicle = sess.scan_vehicle()?;
        resolved_vin = vehicle.vin.clone();
        if let Some(hu) = vehicle
            .ecus
            .iter()
            .find(|e| {
                e.name.eq_ignore_ascii_case("HU_NBT") || e.name.eq_ignore_ascii_case("HU_NBT2")
            })
            .cloned()
        {
            if resolved_fw.is_none() {
                if let Ok(fw) = sess.read_ecu_firmware(&hu) {
                    resolved_fw = Some(fw);
                }
            }
            if let Ok(coding) = sess.read_ecu_coding(&hu) {
                let bm = BackupManager::new(backup_root.as_ref())?;
                let entry = bm.save_backup(&vehicle.vin, &hu.name, &coding)?;
                ecu_backup_path = Some(entry.path);
            }
        }
    }

    create_pre_session_nbt_backup(
        backup_root,
        &resolved_vin,
        head_unit_ip,
        target,
        resolved_fw.as_deref(),
        ecu_backup_path,
        previous_plugins,
        operation,
        selected_apps,
    )
}

/// Lists all saved NBT session backups for a VIN (or all VINs when `vin` is empty), newest first.
pub fn list_nbt_session_backups(
    backup_root: impl AsRef<Path>,
    vin: &str,
) -> Result<Vec<NbtSessionBackup>> {
    let base = backup_root.as_ref().join("nbt_sessions");
    if !base.exists() {
        return Ok(Vec::new());
    }

    let mut dirs: Vec<PathBuf> = Vec::new();
    if vin.trim().is_empty() {
        for entry in fs::read_dir(&base)? {
            let entry = entry?;
            if entry.path().is_dir() {
                dirs.push(entry.path());
            }
        }
    } else {
        let vin_dir = base.join(sanitize_segment(vin));
        if vin_dir.exists() {
            dirs.push(vin_dir);
        }
    }

    let mut backups = Vec::new();
    for dir in dirs {
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let raw = fs::read_to_string(&path)?;
            if let Ok(record) = serde_json::from_str::<NbtSessionBackup>(&raw) {
                backups.push(record);
            }
        }
    }

    backups.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
    Ok(backups)
}

/// Loads a saved NBT session backup manifest from disk.
pub fn load_nbt_session_backup(path: impl AsRef<Path>) -> Result<NbtSessionBackup> {
    let raw = fs::read_to_string(path.as_ref()).map_err(|e| {
        HandosError::Backup(format!(
            "failed to read NBT session backup '{}': {e}",
            path.as_ref().display()
        ))
    })?;
    let record: NbtSessionBackup = serde_json::from_str(&raw)?;
    Ok(record)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NbtInstallReport {
    pub operation: String,
    pub target: HeadUnitTarget,
    pub resolution: DisplayResolution,
    pub ssh_status: NbtSshStatus,
    pub session_backup: NbtSessionBackup,
    pub selected_apps: Vec<IdriveDeckApp>,
    pub staged_commands: Vec<String>,
    pub post_install_steps: Vec<String>,
    pub ready_for_remote_deploy: bool,
}

fn build_stage_commands(
    target: HeadUnitTarget,
    resolution: DisplayResolution,
    apps: &[IdriveDeckApp],
    remote_backup_dir: &str,
    split_node_omap: bool,
) -> Vec<String> {
    let wrap = |cmd: &str| -> String {
        if split_node_omap {
            format!("on -f hu-omap /bin/sh -c '{cmd}'")
        } else {
            cmd.to_string()
        }
    };

    let mut cmds = vec![
        wrap(&format!("mkdir -p {remote_backup_dir}")),
        wrap(&format!("ls -la {ID5_PLUGINS_PATH}")),
    ];

    for app in apps {
        let folder = &app.plugin_folder;
        cmds.push(wrap(&format!(
            "if [ -d {ID5_PLUGINS_PATH}/{folder} ]; then mv {ID5_PLUGINS_PATH}/{folder} {remote_backup_dir}/{folder}; fi"
        )));
    }

    let mode_tag = match target {
        HeadUnitTarget::NbtEvoStandard => "nbt-evo-standard",
        HeadUnitTarget::NbtEvoFullscreen => "nbt-evo-fullscreen",
        HeadUnitTarget::EntryNav2Beta => "entrynav2-beta",
    };

    for app in apps {
        cmds.push(format!(
            "# Stage {} ({}) for {} @ {} into {}/{}",
            app.name,
            app.package_zip,
            mode_tag,
            resolution.label(),
            ID5_PLUGINS_PATH,
            app.plugin_folder
        ));
    }

    cmds.push(wrap(&format!("ls -la {ID5_PLUGINS_PATH}")));
    cmds
}

fn build_uninstall_commands(
    apps: &[IdriveDeckApp],
    remote_backup_dir: &str,
    split_node_omap: bool,
) -> Vec<String> {
    let wrap = |cmd: &str| -> String {
        if split_node_omap {
            format!("on -f hu-omap /bin/sh -c '{cmd}'")
        } else {
            cmd.to_string()
        }
    };

    let mut cmds = vec![
        wrap(&format!("mkdir -p {remote_backup_dir}")),
        wrap(&format!("ls -la {ID5_PLUGINS_PATH}")),
    ];

    for app in apps {
        let folder = &app.plugin_folder;
        cmds.push(wrap(&format!(
            "if [ -d {ID5_PLUGINS_PATH}/{folder} ]; then mv {ID5_PLUGINS_PATH}/{folder} {remote_backup_dir}/{folder}; fi"
        )));
    }

    cmds.push(wrap(&format!("ls -la {ID5_PLUGINS_PATH}")));
    cmds
}

/// Runs pre-session NBT backup, validates selection, checks SSH status, and prepares
/// an iDriveDeck install plan (with fail-closed backup guarantee).
#[allow(clippy::too_many_arguments)]
pub fn prepare_nbt_app_install(
    backup_root: impl AsRef<Path>,
    vin: &str,
    head_unit_ip: &str,
    target: HeadUnitTarget,
    resolution: DisplayResolution,
    firmware: Option<&str>,
    app_ids: &[String],
    split_node_omap: bool,
    ssh_client: Option<&dyn HeadUnitSshClient>,
) -> Result<NbtInstallReport> {
    let selected_apps = validate_app_selection(app_ids)?;

    let ssh_addr = if head_unit_ip.trim().is_empty() {
        DEFAULT_NBT_EVO_HOST.to_string()
    } else if head_unit_ip.contains(':') {
        head_unit_ip.trim().to_string()
    } else {
        format!("{}:22", head_unit_ip.trim())
    };

    let ssh_status = if let Some(client) = ssh_client {
        let open = client.is_port_open(&ssh_addr);
        NbtSshStatus {
            address: ssh_addr.clone(),
            port_open: open,
            ssh_banner: if open {
                Some("SSH-2.0-OpenSSH_MOCK".to_string())
            } else {
                None
            },
            state: if open {
                SshEnablementState::OpenVerified
            } else {
                SshEnablementState::Locked
            },
            bavarian_ssh_url: BAVARIAN_SSH_URL.to_string(),
            bavarian_ssh_apk_url: BAVARIAN_SSH_ANDROID_APK_URL.to_string(),
            notes: Vec::new(),
        }
    } else {
        check_nbt_ssh_status(&ssh_addr, Duration::from_secs(2))
    };

    let previous_plugins: Vec<String> = selected_apps
        .iter()
        .map(|a| a.plugin_folder.clone())
        .collect();

    // Mandatory pre-session NBT backup saved before any install proceeds.
    let session_backup = create_pre_session_nbt_backup(
        backup_root,
        vin,
        &ssh_addr,
        target,
        firmware,
        None,
        previous_plugins,
        "install",
        app_ids.to_vec(),
    )?;

    let staged_commands = build_stage_commands(
        target,
        resolution,
        &selected_apps,
        &session_backup.remote_plugin_backup_dir,
        split_node_omap,
    );

    let post_install_steps = vec![
        format!(
            "Pre-session backup saved at {}.",
            session_backup.local_snapshot_path
        ),
        format!(
            "Head-unit plugin backups staged to {}.",
            session_backup.remote_plugin_backup_dir
        ),
        "Hold the iDrive volume knob until the screen goes dark to restart iDrive while parked."
            .to_string(),
        "Open My Vehicle on iDrive to verify the installed iDriveDeck menus.".to_string(),
    ];

    let ready_for_remote_deploy = ssh_status.port_open;
    let _ = TcpSshProbe::default();

    Ok(NbtInstallReport {
        operation: "install".to_string(),
        target,
        resolution,
        ssh_status,
        session_backup,
        selected_apps,
        staged_commands,
        post_install_steps,
        ready_for_remote_deploy,
    })
}

/// Runs pre-session NBT backup, validates selection, checks SSH status, and prepares
/// an iDriveDeck uninstall plan that preserves other plugins and backs up removed folders.
#[allow(clippy::too_many_arguments)]
pub fn prepare_nbt_app_uninstall(
    backup_root: impl AsRef<Path>,
    vin: &str,
    head_unit_ip: &str,
    target: HeadUnitTarget,
    resolution: DisplayResolution,
    firmware: Option<&str>,
    app_ids: &[String],
    split_node_omap: bool,
    ssh_client: Option<&dyn HeadUnitSshClient>,
) -> Result<NbtInstallReport> {
    if app_ids.is_empty() {
        return Err(HandosError::Protocol(
            "select at least one app to uninstall".to_string(),
        ));
    }

    let catalog = idrive_deck_catalog();
    let mut selected_apps = Vec::new();
    for id in app_ids {
        let app = catalog
            .iter()
            .find(|item| item.id == *id)
            .cloned()
            .ok_or_else(|| HandosError::Protocol(format!("unknown iDriveDeck app '{id}'")))?;
        selected_apps.push(app);
    }

    let ssh_addr = if head_unit_ip.trim().is_empty() {
        DEFAULT_NBT_EVO_HOST.to_string()
    } else if head_unit_ip.contains(':') {
        head_unit_ip.trim().to_string()
    } else {
        format!("{}:22", head_unit_ip.trim())
    };

    let ssh_status = if let Some(client) = ssh_client {
        let open = client.is_port_open(&ssh_addr);
        NbtSshStatus {
            address: ssh_addr.clone(),
            port_open: open,
            ssh_banner: if open {
                Some("SSH-2.0-OpenSSH_MOCK".to_string())
            } else {
                None
            },
            state: if open {
                SshEnablementState::OpenVerified
            } else {
                SshEnablementState::Locked
            },
            bavarian_ssh_url: BAVARIAN_SSH_URL.to_string(),
            bavarian_ssh_apk_url: BAVARIAN_SSH_ANDROID_APK_URL.to_string(),
            notes: Vec::new(),
        }
    } else {
        check_nbt_ssh_status(&ssh_addr, Duration::from_secs(2))
    };

    let previous_plugins: Vec<String> = selected_apps
        .iter()
        .map(|a| a.plugin_folder.clone())
        .collect();

    let session_backup = create_pre_session_nbt_backup(
        backup_root,
        vin,
        &ssh_addr,
        target,
        firmware,
        None,
        previous_plugins,
        "uninstall",
        app_ids.to_vec(),
    )?;

    let staged_commands = build_uninstall_commands(
        &selected_apps,
        &session_backup.remote_plugin_backup_dir,
        split_node_omap,
    );

    let post_install_steps = vec![
        format!(
            "Pre-uninstall backup saved at {}.",
            session_backup.local_snapshot_path
        ),
        format!(
            "Removed plugin folders archived to {} for easy restore.",
            session_backup.remote_plugin_backup_dir
        ),
        "Hold the iDrive volume knob until iDrive goes dark to restart while parked.".to_string(),
    ];

    Ok(NbtInstallReport {
        operation: "uninstall".to_string(),
        target,
        resolution,
        ssh_status: ssh_status.clone(),
        session_backup,
        selected_apps,
        staged_commands,
        post_install_steps,
        ready_for_remote_deploy: ssh_status.port_open,
    })
}
