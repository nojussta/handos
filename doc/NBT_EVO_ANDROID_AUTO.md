# BMW F-Series NBT EVO (ID5/ID6) Android Auto & iDriveDeck Integration

BMW's factory NBT EVO (ID5/ID6) head unit does not include a built-in Android Auto receiver; it ships with Apple CarPlay and Baidu CarLife.

Community projects such as `iDriveDeck` (and QNX Android Auto daemons like `Supra-iDrive6-Android-Auto` / `nbt-aa-tile`) work in two stages, both of which are supported by `handos-core` and the Android UI (`NbtAppsSection.kt`):

## 1. OBD / FDL Coding (`HandosSession`)

Handos includes built-in presets in [`config/presets/builtin_presets.json`](../config/presets/builtin_presets.json) for NBT EVO head units:
- `fxx_nbt_evo_aa_prep`: Enables `CARLIFE` and `WLAN_STATUS` on `HU_NBT` / `HU_NBT2`.
- `fxx_nbt_evo_carplay_fullscreen`: Enables `CARPLAY_FULLSCREEN` on `HU_NBT2`.

## 2. Head-Unit QNX Deployment over ENET / SSH

Because standard OBD coding (`FSW_PSW` / FDL) cannot push executable binaries onto the QNX filesystem, deploying Android Auto or iDriveDeck plugins requires an active SSH session on the head unit over wired ENET (default `169.254.199.99:22`, gateway `169.254.21.3`).

Handos implements safety checks and live SSH deployment in:
- [`libs/core/src/nbt_evo_aa.rs`](../libs/core/src/nbt_evo_aa.rs):
  - `run_nbt_evo_preflight` / `scan_nbt_evo_preflight` verifies F-Series chassis (`Fxx`), minimum battery voltage (`NBT_EVO_MIN_VOLTAGE = 12.0` V), `HU_NBT` / `HU_NBT2` presence, ID5/ID6 firmware (`NbtEvoFirmware`), SSH reachability, and bundle presence before `install_nbt_evo_android_auto` runs.
- [`libs/core/src/nbt_apps.rs`](../libs/core/src/nbt_apps.rs):
  - `check_nbt_ssh_status` probes TCP port 22 and checks the SSH banner (`SshEnablementState`: `Locked`, `OpenUnverified`, `OpenVerified`).
  - `create_pre_session_nbt_backup` and `list_nbt_session_backups` manage pre-session backups before modifying head-unit files.
  - `idrive_deck_catalog`, `prepare_nbt_app_install`, and `prepare_nbt_app_uninstall` validate target head unit (`NbtEvoStandard`, `NbtEvoFullscreen`, `EntryNav2Beta`), display resolution, and app selection.
- [`libs/core/src/nbt_deploy.rs`](../libs/core/src/nbt_deploy.rs):
  - `QnxSshSession` (via `russh`) handles live inspection (`inspect_head_unit`), storage headroom checks (`check_remote_storage_headroom`), plugin backups to `/var/opt/hmi/data/ID5/PluginBackups`, and live install/uninstall under `/var/opt/hmi/data/ID5/Plugins` (`deploy_idrive_deck_apps_live`, `deploy_custom_nbt_app_live`, `uninstall_nbt_apps_live`).
