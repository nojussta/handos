# Future Task: PSdZData CAFD Mapping & F-Series UDS Coding

## Vehicle & Adapter Baseline (Verified 2026-12-05)
- **Vehicle:** 2019 BMW M240i (F22), VIN `WBA2J5C02L7E01916`
- **Adapter:** MHD Universal WiFi (`MHD ENET A4D4`, `192.168.4.1:6801`, BMW HSFZ framing)
- **Reachable ECUs over HSFZ:**
  - `DME` (`0x12`), `FEM_BODY` (`0x40`), `KOMBI` (`0x60`), `HU_NBT2` (`0x63`), `IHKA` (`0x78`), `ZGW` (`0x10`), `EGS` (`0x18`), `DSC` (`0x29`)
- **Confirmed CAFD IDs:**
  - `FEM_BODY` (`0x40`): `CAFD_00000794_018_070_005`
  - `KOMBI` (`0x60`): *(capture via `read_ecu_firmware` / Coding tap on `KOMBI`)*
  - `HU_NBT2` (`0x63`): *(capture via `read_ecu_firmware` / Coding tap on `HU_NBT2`)*

## Already Implemented on `fix/mhd-wifi-frame-diagnostics`
- **HSFZ transport (`libs/core/src/protocol.rs`, `transport.rs`):** BMW HSFZ encode/decode, ack (`0x0002`) and `0x7F .. 0x78` (`responsePending`) skipping, real-capture unit tests, stale-socket auto-reconnect in `scan_vehicle` + `with_session`.
- **Live ENET diagnostics (`libs/core/src/session.rs`, `ffi.rs`):**
  - `LiveEnet` scan using UDS `TesterPresent` (`0x3E 0x00`) and VIN (`0x22 0xF1 0x90`).
  - UDS fault reading (`0x19 0x02 0x0D`) and clearing (`0x10 0x03` + `0x14 0xFF 0xFF 0xFF`).
  - Read-only SVK/CAFD probing (`0x22 0xF1 0x01`) with `CAFD_<id>_<ver>` formatting; unsafe KWP/unverified writes blocked.
- **Schema caching (`libs/core/src/schema_registry.rs`, `ffi.rs`):** `SchemaRegistry::fetch_and_cache` and `fetch_cafd_schema_json` ready to download, validate, and cache `<CAFD_ID>.json` into `schemas/`; `with_session` loads `schemas/` automatically.
- **Fast CI APK pipeline (`.github/workflows/debug-apk.yml`):** arm64-only debug APK published as rolling per-branch alpha prerelease.

---

## Plan for PSdZData & F-Series FDL Coding

### 1. Obtain & Export PSdZData CAFD Definitions (Offline)
- Download **PSdZData Lite** (v4.39+ / v4.45+) on desktop.
- Decrypt/export the target `.cafd` files to XML for the confirmed F22/F-series CAFD versions (starting with `CAFD_00000794_018_070_005` for `FEM_BODY`, plus `KOMBI` and `HU_NBT2`).
- **Capture `KOMBI` & `HU_NBT2` CAFD IDs** from the car using the current read-only SVK probe.

### 2. Build `tools/cafd-import` Converter
- Write a converter script/tool that parses exported CAFD XMLs and emits compact `EcuCodingSchema` JSON files (~5–20 KB per CAFD, matching `libs/core/src/nettodat.rs` and `schema_registry.rs`):
  - `ecu_name` (e.g. `FEM_BODY`)
  - `coding_index_prefix` (exact CAFD ID, e.g. `CAFD_00000794_018_070_005`)
  - `params`: `parameter`, `block_id` (UDS DID, e.g. `0x3020`), `byte_offset`, `bitmask`, `values` map.
- Validate against `config/presets/builtin_presets.json` so every Fxx preset parameter name & alias maps cleanly.

### 3. Host Schemas & Wire Auto-Preload in Android
- Host the generated `<CAFD_ID>.json` files (e.g., in a dedicated repo/release bucket).
- In `MainActivity.kt` / `ffi.rs`, after `scan_vehicle` + `read_ecu_firmware` resolves a `CAFD_...` ID:
  - Check if `SchemaRegistry` already has an exact match.
  - If missing and internet is available, call `fetch_cafd_schema_json(schemasDir, cafdId, baseUrl)` to cache it locally for offline in-car use.

### 4. Implement Safe UDS FDL Read/Write in `libs/core/src/session.rs`
- Enable `LiveEnet` coding **only** when `SchemaRegistry` has an exact `CAFD_...` match (never fall back to generic/placeholder schemas).
- **Read (`read_ecu_coding`):**
  - Collect unique `block_id`s from the matched `EcuCodingSchema`.
  - Read each block via UDS `0x22 <block_hi> <block_lo>` and populate `NettodatImage`.
- **Write (`write_ecu_coding`):**
  - Require verified local backup first (existing `BackupManager` flow).
  - Enter coding/extended session (`0x10 0x41` or `0x10 0x03`).
  - Write only modified blocks via UDS `0x2E <block_hi> <block_lo> <bytes>`.
  - Run post-write coding check routine (`0x31`) / ECU reset (`0x11 0x01`) as required by the module.
  - Re-read via `0x22` and verify every changed bit + untouched bytes, with automatic rollback on mismatch.

### 5. Separate Hardware Note: NBT Apps / SSH Unlock
- `MHD Universal WiFi` (`192.168.4.1:6801`) only proxies HSFZ diagnostics and does **not** route `169.254.199.99:22` (SSH) to `HU_NBT2`.
- Testing/using **NBT Apps** (`bavarian_client_android::enableSsh` + `QnxSshSession`) requires a direct **ENET OBD cable + USB-C to RJ45 Ethernet adapter**.
