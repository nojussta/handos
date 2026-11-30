# Handos - Handy BMW Coding Tools

**Handos** replaces the legacy Windows laptop stack (**INPA + NCS Expert + NCS Dummy**) with a lightweight, safety-first mobile application for **Android** (and future **iOS**) supporting **MHD Universal WiFi** and **K+DCAN USB-OTG** adapters (plus **ENET** over SSH for F-Series NBT EVO head-unit workflows).

## Why Handos?

Instead of:
> Connect NCS Expert -> Read VIN -> Select ECU -> Read ECU -> Export `FSW_PSW.TRC` -> Open NCS Dummy -> Pick ECU -> Tick checkboxes -> Export `FSW_PSW.MAN` -> Switch job -> Code ECU

Handos gives you **one-tap, safety-verified coding presets** (plus an expert `FSW_PSW` / SP-Daten / NETTODAT editor, live telemetry, service jobs, and DTC reader/clearer) with:
- **Automatic Pre-Coding Backups**: Every ECU read is automatically archived by VIN and timestamp before any write is allowed.
- **Diff Preview & Post-Write Verification**: See exact `old -> new` parameter changes before coding, and automatically re-read the ECU afterwards to verify.
- **One-Tap Presets across E46, E8x/E9x, and F-Series**:
  - **E46**: USDM Corner Lights (`e46_usdm_corners`), Double Hazard Lights (`e46_double_hazard`), Comfort Windows (`e46_comfort_windows`)
  - **E8x / E9x**: USDM Corner Lights (`e8x_e9x_usdm_corners`), Double Hazard Lights (`e8x_e9x_double_hazard`), Auto Start/Stop Memory (`e8x_e9x_start_stop_memory`), Digital Speedometer (`e8x_e9x_digital_speedo`)
  - **F-Series (Fxx)**: Start/Stop Memory (`fxx_start_stop_memory`), Digital Speedometer (`fxx_digital_speedo`), Folding Mirrors on Lock (`fxx_mirrors_fold_lock`), Video in Motion (`fxx_video_in_motion`), NBT EVO CarPlay Fullscreen (`fxx_nbt_evo_carplay_fullscreen`), NBT EVO Android Auto Prep (`fxx_nbt_evo_aa_prep`), and more
- **Fault Codes & Service**: Read and clear error memory (`FS_LESEN` / `FS_LOESCHEN`) with DTC descriptions, read live telemetry, and run service jobs.
- **SP-Daten, NETTODAT & Custom Presets**: Built-in curated presets plus parsers for `FSW_PSW.TRC` / `FSW_PSW.MAN`, SP-Daten definitions, NETTODAT images, and NCS Dummy XML schemas.
- **NBT EVO Head-Unit Apps**: Preflight checks, pre-session backups, and SSH/SFTP deployment for iDriveDeck and Android Auto daemons on ID5/ID6 head units.

## Repository Structure

- [`libs/core/`](libs/core/) (`handos-core`, Rust): Shared engine compiled to native Android (JNI via `libhandos_core.so` and UniFFI) and iOS (staticlib/UniFFI). Contains MHD WiFi TCP transport, K+DCAN USB serial transport, BMW KWP2000/DS2/ENET framing, `FSW_PSW` / NETTODAT / SP-Daten / NCS Dummy XML parsers, preset engine, automatic backup manager, safe coding state machine, live telemetry, service jobs, and NBT EVO SSH deployment.
- [`tools/sim/`](tools/sim/) (`handos-sim`, Rust): Local MHD WiFi + BMW ECU simulator (`e46`, `e87`, `e90`, `f30`) for testing coding, backup, restore, and fault-clearing flows without a physical car.
- [`apps/cli/`](apps/cli/) (`handos-cli`, Rust): Terminal client for testing `handos-core` directly against `handos-sim` or a real MHD WiFi adapter.
- [`config/presets/`](config/presets/): Curated JSON coding presets (`builtin_presets.json`), ECU parameter schemas (`ecu_schemas.json`), and sample SP-Daten definitions (`sp_daten_sample.txt`).
- [`apps/android/`](apps/android/): Native Android app (Kotlin + Jetpack Compose + Material 3) wired to `handos-core` with MHD WiFi network binding, adapter discovery, K+DCAN USB-OTG support, and NBT EVO app installer UI.
- [`apps/ios/`](apps/ios/): iOS SwiftUI integration notes & UniFFI binding setup sharing `handos-core`.
- [`doc/`](doc/): Architecture, protocol design, and NBT EVO Android Auto documentation.

## Quick Start (Simulator + CLI)

```bash
# Run all core & simulator integration tests
cargo test

# Terminal 1: Start the MHD WiFi car simulator (supported: e46, e87, e90, f30)
cargo run -p handos-sim -- --chassis e90

# Terminal 2: Run the CLI against the simulator
cargo run -p handos-cli -- presets
cargo run -p handos-cli -- --host 127.0.0.1:6801 scan
cargo run -p handos-cli -- --host 127.0.0.1:6801 apply-preset e8x_e9x_usdm_corners
cargo run -p handos-cli -- --host 127.0.0.1:6801 dtc-read
cargo run -p handos-cli -- --host 127.0.0.1:6801 dtc-clear
```

See [doc/ARCHITECTURE.md](doc/ARCHITECTURE.md) for architecture, protocol framing, and Android/iOS build notes, and [doc/NBT_EVO_ANDROID_AUTO.md](doc/NBT_EVO_ANDROID_AUTO.md) for F-Series NBT EVO Android Auto and iDriveDeck details.
