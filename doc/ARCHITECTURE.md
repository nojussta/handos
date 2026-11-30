# Handos Architecture & Protocol Design

## 1. Tech Stack

| Layer | Technology | Role |
|-------|-----------|------|
| **Core Engine** | **Rust (`handos-core`, `libs/core/`)** | Memory-safe shared engine compiled to native Android (`libhandos_core.so` via JNI/NDK) and static/dynamic libraries for desktop CLI and future iOS (`UniFFI`). |
| **Android UI** | **Kotlin + Jetpack Compose + Material 3 (`apps/android/`)** | Native Android app with Wi-Fi network binding (`MhdWifiBinder.kt`), adapter auto-discovery (`AdapterDiscovery.kt`), USB-OTG K+DCAN support (`KdcanUsbManager.kt`), and NBT EVO app deployment UI (`NbtAppsSection.kt`). |
| **CLI & Simulator** | **Rust (`apps/cli/`, `tools/sim/`)** | Terminal client (`handos-cli`) and local MHD WiFi / BMW ECU simulator (`handos-sim`) supporting `e46`, `e87`, `e90`, and `f30`. |
| **iOS UI (Future)** | **SwiftUI + UniFFI (`apps/ios/`)** | Planned iOS client sharing `handos-core`. |
| **Presets & Schemas** | **JSON + `.TRC`/`.MAN` + SP-Daten + XML (`config/presets/`)** | Curated presets (`builtin_presets.json`), ECU parameter schemas (`ecu_schemas.json`), SP-Daten definitions (`sp_daten_sample.txt`), plus parsers for `FSW_PSW.TRC` / `FSW_PSW.MAN`, NETTODAT, and NCS Dummy XML. |

## 2. Core Modules (`libs/core/src/`)

- **Transport & Framing**: `transport.rs`, `protocol.rs`, `kwp_ds2.rs`
- **Coding & Schemas**: `session.rs`, `backup.rs`, `fsw_psw.rs`, `nettodat.rs`, `schema_registry.rs`, `presets.rs`
- **Diagnostics & Service**: `dtc_catalog.rs`, `live_data.rs`, `service.rs`
- **NBT EVO SSH & Apps**: `nbt_evo_aa.rs`, `nbt_apps.rs`, `nbt_deploy.rs`
- **FFI Bridge**: `ffi.rs` (JNI entry points consumed by `apps/android/.../HandosBridge.kt`)

## 3. Adapter Communication & Transport Layer

Handos abstracts physical and simulated links behind the `Transport` trait in [`libs/core/src/transport.rs`](../libs/core/src/transport.rs):

1. **MHD Universal WiFi (`MhdWifiTransport`)**:
   - Connects over TCP to the MHD WiFi AP bridge (default `192.168.4.1:6801`, defined by `DEFAULT_MHD_WIFI_HOST` / `DEFAULT_MHD_WIFI_PORT` in [`libs/core/src/protocol.rs`](../libs/core/src/protocol.rs)).
   - `discover_mhd_endpoints` probes candidate endpoints in parallel to locate active adapters or local `handos-sim` instances.
   - Exchanges `DiagnosticFrame` packets (BMW ENET-style framing: `[4-byte BE length][2-byte payload type][source][target][payload]`).
2. **K+DCAN USB-OTG (`KdcanSerialTransport`)**:
   - Supports FTDI USB-to-serial cables on Android via `KdcanUsbManager.kt` passing an open USB file descriptor (`kdcan-fd://<fd>?baud=...`) to `ffi.rs`.
   - `KdcanProtocolMode` supports K-Line at `10400` baud (`Kline10400`) and D-CAN at `115200` baud (`Dcan115200`).
   - [`libs/core/src/kwp_ds2.rs`](../libs/core/src/kwp_ds2.rs) provides `Ds2Packet`, `KwpPacket`, `IsoTpCodec`, and `KlineInit` framing.
3. **ENET / SSH (NBT EVO Head-Unit Deployment)**:
   - Used for F-Series `HU_NBT` / `HU_NBT2` head-unit file inspection and QNX plugin deployment over TCP port 22 (`russh`). See [NBT_EVO_ANDROID_AUTO.md](NBT_EVO_ANDROID_AUTO.md).

### Android Wi-Fi Network Binding

When an Android phone connects to an adapter Wi-Fi AP (which has no internet access), Android may route TCP traffic over cellular data instead of Wi-Fi unless the socket is bound to the Wi-Fi `Network`. `MhdWifiBinder.kt` handles binding to the adapter network before `HandosBridge` opens the TCP connection.

## 4. Safe Coding State Machine (`HandosSession`)

Every coding operation in [`libs/core/src/session.rs`](../libs/core/src/session.rs) enforces this sequence:

1. **Connect & Health Check**: Verify adapter link and check battery voltage (`MIN_SAFE_CODING_VOLTAGE = 11.5` V blocks unsafe writes; head-unit workflows in `nbt_evo_aa.rs` require `NBT_EVO_MIN_VOLTAGE = 12.0` V).
2. **Identify Vehicle**: Read VIN, chassis code (e.g., `E46`, `E87`, `E90`, `F30`), battery voltage, and reachable ECUs (`scan_vehicle`).
3. **Read ECU (`CODIERDATEN_LESEN`)**: Fetch current ECU coding trace (`FSW_PSW.TRC` representation via `read_ecu_coding`).
4. **Automatic Backup**: `BackupManager` ([`libs/core/src/backup.rs`](../libs/core/src/backup.rs)) persists `<backup_dir>/<VIN>/<ECU>_<YYYYMMDD_HHMMSS>.trc` before any modification.
5. **Compute Diff**: Apply preset or manual edits in memory to produce `Vec<CodingDiff>` (`parameter`, `old_value`, `new_value`).
6. **Write ECU (`CODIERDATEN_SCHREIBEN`)**: Send updated `FSW_PSW.MAN` data to the ECU.
7. **Verify**: Re-read the ECU and confirm every modified parameter matches the target value.
8. **Fault Codes & Service**: Optionally read/clear DTCs (`read_dtcs`, `clear_dtcs` with `dtc_catalog.rs`), read telemetry (`live_data.rs`), or execute service jobs (`service.rs`).
