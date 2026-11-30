use crate::error::{HandosError, Result};
use crate::nbt_apps::{
    create_pre_session_nbt_backup, validate_app_selection, HeadUnitTarget, NbtSessionBackup,
    ID5_PLUGINS_PATH, IDRVEDECK_PACKAGES_BASE_URL,
};
use crate::nbt_evo_aa::{HeadUnitSshClient, DEFAULT_NBT_EVO_HOST};
use async_trait::async_trait;
use russh::client;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zip::ZipArchive;

/// Default root SSH password on BMW NBT Evo head units.
pub const DEFAULT_NBT_EVO_SSH_PASSWORD: &str = "ts&SK412";

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct HeadUnitInspection {
    pub uname: String,
    pub split_node_omap: bool,
    pub firmware: Option<String>,
    pub ssh_fingerprint_sha256: String,
    pub installed_plugins: Vec<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LiveDeployReport {
    pub operation: String,
    pub session_backup: NbtSessionBackup,
    pub ssh_fingerprint_sha256: String,
    pub split_node_omap: bool,
    pub backed_up_plugins: Vec<String>,
    pub uploaded_files: Vec<String>,
    pub removed_plugins: Vec<String>,
    pub post_install_steps: Vec<String>,
}

/// Abstract QNX SSH transport for live deployment and deterministic unit testing.
pub trait QnxDeployTransport {
    fn fingerprint_sha256(&self) -> &str;
    fn exec_command(
        &mut self,
        command: &str,
        stdin: Option<&[u8]>,
    ) -> Result<(i32, Vec<u8>, Vec<u8>)>;
}

struct SshClientHandler {
    expected_fingerprint: Option<String>,
    observed_fingerprint: Arc<Mutex<Option<String>>>,
}

#[async_trait]
impl client::Handler for SshClientHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &russh_keys::key::PublicKey,
    ) -> std::result::Result<bool, Self::Error> {
        let mut hasher = Sha256::new();
        let mut key_bytes = Vec::new();
        let _ = russh_keys::PublicKeyBase64::public_key_bytes(server_public_key);
        key_bytes.extend_from_slice(
            russh_keys::PublicKeyBase64::public_key_base64(server_public_key).as_bytes(),
        );
        hasher.update(&key_bytes);
        let fp = format!("SHA256:{:x}", hasher.finalize());

        if let Ok(mut guard) = self.observed_fingerprint.lock() {
            *guard = Some(fp.clone());
        }

        if let Some(expected) = &self.expected_fingerprint {
            if !expected.trim().is_empty() && expected.trim() != fp {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// Synchronous `russh` client for QNX NBT Evo / EntryNav2 head units.
pub struct QnxSshSession {
    rt: tokio::runtime::Runtime,
    handle: client::Handle<SshClientHandler>,
    fingerprint: String,
}

impl QnxSshSession {
    pub fn connect(
        address: &str,
        password: &str,
        expected_fingerprint: Option<&str>,
    ) -> Result<Self> {
        let target_addr = if address.trim().is_empty() {
            DEFAULT_NBT_EVO_HOST.to_string()
        } else if address.contains(':') {
            address.trim().to_string()
        } else {
            format!("{}:22", address.trim())
        };

        let pass = if password.is_empty() {
            DEFAULT_NBT_EVO_SSH_PASSWORD.to_string()
        } else {
            password.to_string()
        };

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| HandosError::Protocol(format!("failed to init async SSH runtime: {e}")))?;

        let observed_fp = Arc::new(Mutex::new(None));
        let handler = SshClientHandler {
            expected_fingerprint: expected_fingerprint.map(|s| s.to_string()),
            observed_fingerprint: Arc::clone(&observed_fp),
        };

        let mut config = client::Config {
            inactivity_timeout: Some(Duration::from_secs(30)),
            ..Default::default()
        };
        config.preferred.kex = std::borrow::Cow::Borrowed(&[
            russh::kex::CURVE25519,
            russh::kex::DH_G14_SHA256,
            russh::kex::DH_G14_SHA1,
            russh::kex::DH_G1_SHA1,
        ]);

        let handle = rt.block_on(async {
            let mut session = tokio::time::timeout(
                Duration::from_secs(8),
                client::connect(Arc::new(config), &target_addr, handler),
            )
            .await
            .map_err(|_| HandosError::Connection {
                address: target_addr.clone(),
                reason: "SSH connection timed out".to_string(),
            })?
            .map_err(|e| HandosError::Connection {
                address: target_addr.clone(),
                reason: format!("SSH handshake failed: {e}"),
            })?;

            let authed = session
                .authenticate_password("root", &pass)
                .await
                .map_err(|e| HandosError::Connection {
                    address: target_addr.clone(),
                    reason: format!("SSH password authentication failed: {e}"),
                })?;

            if !authed {
                return Err(HandosError::Connection {
                    address: target_addr.clone(),
                    reason: "SSH rejected root credentials".to_string(),
                });
            }

            Ok::<_, HandosError>(session)
        })?;

        let fingerprint = observed_fp
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .unwrap_or_else(|| "unknown".to_string());

        Ok(Self {
            rt,
            handle,
            fingerprint,
        })
    }
}

impl QnxDeployTransport for QnxSshSession {
    fn fingerprint_sha256(&self) -> &str {
        &self.fingerprint
    }

    fn exec_command(
        &mut self,
        command: &str,
        stdin: Option<&[u8]>,
    ) -> Result<(i32, Vec<u8>, Vec<u8>)> {
        let cmd = command.to_string();
        let stdin_owned = stdin.map(|b| b.to_vec());

        self.rt.block_on(async {
            let mut channel = self
                .handle
                .channel_open_session()
                .await
                .map_err(|e| HandosError::Protocol(format!("SSH open channel failed: {e}")))?;

            channel
                .exec(true, cmd.as_bytes())
                .await
                .map_err(|e| HandosError::Protocol(format!("SSH exec failed: {e}")))?;

            if let Some(data) = stdin_owned {
                for chunk in data.chunks(32 * 1024) {
                    channel.data(chunk).await.map_err(|e| {
                        HandosError::Protocol(format!("SSH write stdin failed: {e}"))
                    })?;
                }
            }
            channel
                .eof()
                .await
                .map_err(|e| HandosError::Protocol(format!("SSH eof failed: {e}")))?;

            let mut stdout = Vec::new();
            let mut stderr = Vec::new();
            let mut exit_code = 0i32;

            while let Some(msg) = channel.wait().await {
                match msg {
                    russh::ChannelMsg::Data { data } => stdout.extend_from_slice(&data),
                    russh::ChannelMsg::ExtendedData { data, ext } => {
                        if ext == 1 {
                            stderr.extend_from_slice(&data);
                        }
                    }
                    russh::ChannelMsg::ExitStatus { exit_status } => {
                        exit_code = exit_status as i32;
                    }
                    _ => {}
                }
            }

            Ok((exit_code, stdout, stderr))
        })
    }
}

impl HeadUnitSshClient for QnxSshSession {
    fn is_port_open(&self, _address: &str) -> bool {
        true
    }

    fn backup_remote_file(&mut self, remote_path: &str, local_backup_dir: &Path) -> Result<()> {
        let escaped = shell_quote(remote_path);
        let (code, stdout, stderr) = self.exec_command(&format!("cat {escaped}"), None)?;
        if code != 0 {
            return Err(HandosError::Backup(format!(
                "failed to read remote file '{}': {}",
                remote_path,
                String::from_utf8_lossy(&stderr).trim()
            )));
        }
        fs::create_dir_all(local_backup_dir)?;
        let file_name = Path::new(remote_path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("remote_backup.bin");
        fs::write(local_backup_dir.join(file_name), &stdout)?;
        Ok(())
    }

    fn upload_file(&mut self, local_path: &Path, remote_path: &str) -> Result<()> {
        let bytes = fs::read(local_path)?;
        upload_and_verify(self, false, &bytes, remote_path, false)
    }
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn run_hmi_cmd(
    ssh: &mut dyn QnxDeployTransport,
    split_node_omap: bool,
    cmd: &str,
    stdin: Option<&[u8]>,
) -> Result<(i32, Vec<u8>, Vec<u8>)> {
    if split_node_omap {
        let wrapped = format!("on -f hu-omap /bin/sh -c {}", shell_quote(cmd));
        ssh.exec_command(&wrapped, stdin)
    } else {
        ssh.exec_command(cmd, stdin)
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn is_executable_payload(path: &str, bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x7fELF") || path.ends_with(".sh")
}

/// Uploads `bytes` to `remote_path`, verifies readback SHA-256, and marks ELF/scripts executable.
pub fn upload_and_verify(
    ssh: &mut dyn QnxDeployTransport,
    split_node_omap: bool,
    bytes: &[u8],
    remote_path: &str,
    force_executable: bool,
) -> Result<()> {
    let parent = Path::new(remote_path)
        .parent()
        .and_then(|p| p.to_str())
        .unwrap_or(ID5_PLUGINS_PATH);
    let mkdir_cmd = format!("mkdir -p {}", shell_quote(parent));
    let (code, _, stderr) = run_hmi_cmd(ssh, split_node_omap, &mkdir_cmd, None)?;
    if code != 0 {
        return Err(HandosError::Protocol(format!(
            "mkdir failed for '{}': {}",
            parent,
            String::from_utf8_lossy(&stderr).trim()
        )));
    }

    let write_cmd = format!("cat > {}", shell_quote(remote_path));
    let (code, _, stderr) = run_hmi_cmd(ssh, split_node_omap, &write_cmd, Some(bytes))?;
    if code != 0 {
        return Err(HandosError::Protocol(format!(
            "upload failed for '{}': {}",
            remote_path,
            String::from_utf8_lossy(&stderr).trim()
        )));
    }

    let read_cmd = format!("cat {}", shell_quote(remote_path));
    let (code, readback, stderr) = run_hmi_cmd(ssh, split_node_omap, &read_cmd, None)?;
    if code != 0 {
        return Err(HandosError::Protocol(format!(
            "readback failed for '{}': {}",
            remote_path,
            String::from_utf8_lossy(&stderr).trim()
        )));
    }

    if sha256_hex(bytes) != sha256_hex(&readback) {
        return Err(HandosError::Protocol(format!(
            "SHA-256 readback mismatch for '{}' (expected {} bytes, got {} bytes)",
            remote_path,
            bytes.len(),
            readback.len()
        )));
    }

    if force_executable || is_executable_payload(remote_path, bytes) {
        let chmod_cmd = format!("chmod +x {}", shell_quote(remote_path));
        let _ = run_hmi_cmd(ssh, split_node_omap, &chmod_cmd, None)?;
    }

    Ok(())
}

/// Inspects a live QNX head unit over SSH (uname, split-node status, firmware, Plugins list).
pub fn inspect_head_unit(ssh: &mut dyn QnxDeployTransport) -> Result<HeadUnitInspection> {
    let (_, uname_bytes, _) = ssh.exec_command("uname -a", None)?;
    let uname = String::from_utf8_lossy(&uname_bytes).trim().to_string();
    let split_node_omap = uname.contains("jacinto");

    let fw_cmd = if split_node_omap {
        "cat /etc/nbt_version.txt"
    } else {
        "cat /opt/sys/etc/nbt_version.txt"
    };
    let firmware = ssh.exec_command(fw_cmd, None).ok().and_then(|(c, out, _)| {
        if c == 0 {
            let s = String::from_utf8_lossy(&out).trim().to_string();
            if s.is_empty() {
                None
            } else {
                Some(s)
            }
        } else {
            None
        }
    });

    let (_, ls_out, _) = run_hmi_cmd(
        ssh,
        split_node_omap,
        &format!("ls -1 {}", shell_quote(ID5_PLUGINS_PATH)),
        None,
    )?;
    let installed_plugins = String::from_utf8_lossy(&ls_out)
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();

    Ok(HeadUnitInspection {
        uname,
        split_node_omap,
        firmware,
        ssh_fingerprint_sha256: ssh.fingerprint_sha256().to_string(),
        installed_plugins,
    })
}

/// Downloads an `iDriveDeck` package ZIP from GitHub (or uses the local cached copy).
pub fn download_idrive_deck_package(package_zip: &str, cache_dir: &Path) -> Result<PathBuf> {
    fs::create_dir_all(cache_dir)?;
    let safe_name = Path::new(package_zip)
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| HandosError::Protocol("invalid package filename".to_string()))?;
    let dest = cache_dir.join(safe_name);
    if dest.exists() && fs::metadata(&dest)?.len() > 64 {
        return Ok(dest);
    }

    let url = format!("{IDRVEDECK_PACKAGES_BASE_URL}/{safe_name}");
    let resp = ureq::get(&url)
        .timeout(Duration::from_secs(30))
        .call()
        .map_err(|e| HandosError::Connection {
            address: url.clone(),
            reason: format!("failed to download iDriveDeck package: {e}"),
        })?;

    let mut bytes = Vec::new();
    resp.into_reader()
        .take(64 * 1024 * 1024)
        .read_to_end(&mut bytes)?;

    if bytes.len() < 4 || &bytes[..2] != b"PK" {
        return Err(HandosError::Protocol(format!(
            "downloaded file '{safe_name}' is not a valid ZIP archive"
        )));
    }

    fs::write(&dest, &bytes)?;
    Ok(dest)
}

/// Safely extracts a ZIP archive into `staging_dir` with path-traversal protection.
pub fn extract_zip_to_staging(zip_path: &Path, staging_dir: &Path) -> Result<Vec<PathBuf>> {
    let file = fs::File::open(zip_path)?;
    let mut archive = ZipArchive::new(file)
        .map_err(|e| HandosError::Protocol(format!("invalid ZIP '{}': {e}", zip_path.display())))?;

    fs::create_dir_all(staging_dir)?;
    let mut extracted = Vec::new();

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| HandosError::Protocol(format!("ZIP entry error: {e}")))?;
        let Some(rel_path) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };
        let out_path = staging_dir.join(&rel_path);
        if entry.is_dir() {
            fs::create_dir_all(&out_path)?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out_file = fs::File::create(&out_path)?;
            std::io::copy(&mut entry, &mut out_file)?;
            extracted.push(out_path);
        }
    }

    Ok(extracted)
}

fn collect_files_recursive(
    root: &Path,
    current: &Path,
    out: &mut Vec<(String, PathBuf)>,
) -> Result<()> {
    for entry in fs::read_dir(current)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_files_recursive(root, &path, out)?;
        } else if path.is_file() {
            let rel = path
                .strip_prefix(root)
                .map_err(|e| HandosError::Protocol(e.to_string()))?
                .to_string_lossy()
                .replace('\\', "/");
            out.push((rel, path));
        }
    }
    Ok(())
}

fn backup_remote_plugin_if_present(
    ssh: &mut dyn QnxDeployTransport,
    split_node_omap: bool,
    plugin_folder: &str,
    remote_backup_dir: &str,
) -> Result<bool> {
    let src = format!("{ID5_PLUGINS_PATH}/{plugin_folder}");
    let dst = format!("{remote_backup_dir}/{plugin_folder}");
    let cmd = format!(
        "if [ -d {} ]; then mkdir -p {} && mv {} {} && echo MOVED; fi",
        shell_quote(&src),
        shell_quote(remote_backup_dir),
        shell_quote(&src),
        shell_quote(&dst)
    );
    let (code, stdout, stderr) = run_hmi_cmd(ssh, split_node_omap, &cmd, None)?;
    if code != 0 {
        return Err(HandosError::Backup(format!(
            "failed to back up remote plugin '{}': {}",
            plugin_folder,
            String::from_utf8_lossy(&stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&stdout).contains("MOVED"))
}

/// Deploys selected `iDriveDeck` apps over SSH with mandatory pre-session backup & SHA-256 readback.
#[allow(clippy::too_many_arguments)]
pub fn deploy_idrive_deck_apps_live(
    ssh: &mut dyn QnxDeployTransport,
    backup_root: &Path,
    package_cache_dir: &Path,
    vin: &str,
    head_unit_ip: &str,
    target: HeadUnitTarget,
    firmware: Option<&str>,
    app_ids: &[String],
    split_node_omap: bool,
) -> Result<LiveDeployReport> {
    let selected = validate_app_selection(app_ids)?;
    let folders: Vec<String> = selected.iter().map(|a| a.plugin_folder.clone()).collect();

    // 1. Mandatory pre-session NBT backup saved before any remote changes.
    let session_backup = create_pre_session_nbt_backup(
        backup_root,
        vin,
        head_unit_ip,
        target,
        firmware,
        None,
        folders.clone(),
        "live_install",
        app_ids.to_vec(),
    )?;

    let mut backed_up_plugins = Vec::new();
    let mut uploaded_files = Vec::new();

    for app in &selected {
        let zip_path = download_idrive_deck_package(&app.package_zip, package_cache_dir)?;
        let stage_dir = package_cache_dir.join("staging").join(&app.id);
        if stage_dir.exists() {
            let _ = fs::remove_dir_all(&stage_dir);
        }
        extract_zip_to_staging(&zip_path, &stage_dir)?;

        // Back up existing remote plugin folder before replacing.
        if backup_remote_plugin_if_present(
            ssh,
            split_node_omap,
            &app.plugin_folder,
            &session_backup.remote_plugin_backup_dir,
        )? {
            backed_up_plugins.push(app.plugin_folder.clone());
        }

        // Locate the plugin folder inside extracted staging (either <stage>/<PluginFolder> or <stage> root).
        let candidate = stage_dir.join(&app.plugin_folder);
        let upload_root = if candidate.is_dir() {
            candidate
        } else {
            stage_dir.clone()
        };

        let mut files = Vec::new();
        collect_files_recursive(&upload_root, &upload_root, &mut files)?;
        if files.is_empty() {
            return Err(HandosError::Protocol(format!(
                "no files found in package '{}' for '{}'",
                app.package_zip, app.name
            )));
        }

        for (rel, local_file) in files {
            let remote_path = format!("{ID5_PLUGINS_PATH}/{}/{}", app.plugin_folder, rel);
            let bytes = fs::read(&local_file)?;
            upload_and_verify(ssh, split_node_omap, &bytes, &remote_path, false)?;
            uploaded_files.push(remote_path);
        }
    }

    Ok(LiveDeployReport {
        operation: "live_install".to_string(),
        session_backup: session_backup.clone(),
        ssh_fingerprint_sha256: ssh.fingerprint_sha256().to_string(),
        split_node_omap,
        backed_up_plugins,
        uploaded_files,
        removed_plugins: Vec::new(),
        post_install_steps: vec![
            format!("Pre-session backup saved at {}.", session_backup.local_snapshot_path),
            format!("Previous plugin folders archived to {}.", session_backup.remote_plugin_backup_dir),
            "Hold the iDrive volume knob until the screen goes dark to restart iDrive while parked.".to_string(),
        ],
    })
}

/// Deploys a user-developed custom NBT application `.zip` over SSH with pre-session backup & SHA-256 readback.
#[allow(clippy::too_many_arguments)]
pub fn deploy_custom_nbt_app_live(
    ssh: &mut dyn QnxDeployTransport,
    backup_root: &Path,
    staging_root: &Path,
    vin: &str,
    head_unit_ip: &str,
    plugin_folder: &str,
    custom_zip_path: &Path,
    firmware: Option<&str>,
    split_node_omap: bool,
) -> Result<LiveDeployReport> {
    let clean_folder = plugin_folder.trim();
    if clean_folder.is_empty()
        || !clean_folder
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(HandosError::Protocol(
            "custom plugin folder name must be non-empty alphanumeric, '_', or '-'".to_string(),
        ));
    }
    if !custom_zip_path.exists() {
        return Err(HandosError::Protocol(format!(
            "custom app archive '{}' does not exist",
            custom_zip_path.display()
        )));
    }

    // Mandatory pre-session NBT backup before deploying custom developer build.
    let session_backup = create_pre_session_nbt_backup(
        backup_root,
        vin,
        head_unit_ip,
        HeadUnitTarget::NbtEvoFullscreen,
        firmware,
        None,
        vec![clean_folder.to_string()],
        "custom_app_install",
        vec![format!("custom:{clean_folder}")],
    )?;

    let stage_dir = staging_root.join(format!("custom_{clean_folder}"));
    if stage_dir.exists() {
        let _ = fs::remove_dir_all(&stage_dir);
    }
    extract_zip_to_staging(custom_zip_path, &stage_dir)?;

    let candidate = stage_dir.join(clean_folder);
    let upload_root = if candidate.is_dir() {
        candidate
    } else {
        stage_dir.clone()
    };

    let mut files = Vec::new();
    collect_files_recursive(&upload_root, &upload_root, &mut files)?;
    if files.is_empty() {
        return Err(HandosError::Protocol(
            "custom app ZIP contains no files".to_string(),
        ));
    }

    let mut backed_up_plugins = Vec::new();
    if backup_remote_plugin_if_present(
        ssh,
        split_node_omap,
        clean_folder,
        &session_backup.remote_plugin_backup_dir,
    )? {
        backed_up_plugins.push(clean_folder.to_string());
    }

    let mut uploaded_files = Vec::new();
    for (rel, local_file) in files {
        let remote_path = format!("{ID5_PLUGINS_PATH}/{clean_folder}/{rel}");
        let bytes = fs::read(&local_file)?;
        upload_and_verify(ssh, split_node_omap, &bytes, &remote_path, false)?;
        uploaded_files.push(remote_path);
    }

    Ok(LiveDeployReport {
        operation: "custom_app_install".to_string(),
        session_backup: session_backup.clone(),
        ssh_fingerprint_sha256: ssh.fingerprint_sha256().to_string(),
        split_node_omap,
        backed_up_plugins,
        uploaded_files,
        removed_plugins: Vec::new(),
        post_install_steps: vec![
            format!("Pre-session backup saved at {}.", session_backup.local_snapshot_path),
            format!("Deployed custom plugin '{clean_folder}' to {ID5_PLUGINS_PATH}/{clean_folder}."),
            "Hold the iDrive volume knob until the screen goes dark to restart iDrive while parked.".to_string(),
        ],
    })
}

/// Uninstalls selected plugin folders over SSH by moving them into the timestamped backup directory.
#[allow(clippy::too_many_arguments)]
pub fn uninstall_nbt_apps_live(
    ssh: &mut dyn QnxDeployTransport,
    backup_root: &Path,
    vin: &str,
    head_unit_ip: &str,
    target: HeadUnitTarget,
    firmware: Option<&str>,
    plugin_folders: &[String],
    split_node_omap: bool,
) -> Result<LiveDeployReport> {
    if plugin_folders.is_empty() {
        return Err(HandosError::Protocol(
            "select at least one plugin folder to uninstall".to_string(),
        ));
    }

    let session_backup = create_pre_session_nbt_backup(
        backup_root,
        vin,
        head_unit_ip,
        target,
        firmware,
        None,
        plugin_folders.to_vec(),
        "live_uninstall",
        plugin_folders.to_vec(),
    )?;

    let mut removed_plugins = Vec::new();
    for folder in plugin_folders {
        if backup_remote_plugin_if_present(
            ssh,
            split_node_omap,
            folder,
            &session_backup.remote_plugin_backup_dir,
        )? {
            removed_plugins.push(folder.clone());
        }
    }

    Ok(LiveDeployReport {
        operation: "live_uninstall".to_string(),
        session_backup: session_backup.clone(),
        ssh_fingerprint_sha256: ssh.fingerprint_sha256().to_string(),
        split_node_omap,
        backed_up_plugins: removed_plugins.clone(),
        uploaded_files: Vec::new(),
        removed_plugins,
        post_install_steps: vec![
            format!("Pre-uninstall backup saved at {}.", session_backup.local_snapshot_path),
            format!("Removed plugins archived at {}.", session_backup.remote_plugin_backup_dir),
            "Hold the iDrive volume knob until the screen goes dark to restart iDrive while parked.".to_string(),
        ],
    })
}
