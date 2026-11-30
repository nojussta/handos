# Handos iOS Integration (Future Coverage)

`handos-core` (`libs/core/`) is pure Rust with `staticlib` and `cdylib` targets configured in [`libs/core/Cargo.toml`](../../libs/core/Cargo.toml), so iOS can share the BMW protocol, `FSW_PSW` parser, preset engine, and backup/verification logic.

## Generating Swift Bindings

1. Expose the desired `HandosSession` / FFI entry points via UniFFI (building on [`libs/core/src/ffi.rs`](../../libs/core/src/ffi.rs)).
2. Build static libraries for iOS targets:
   ```bash
   rustup target add aarch64-apple-ios aarch64-apple-ios-sim
   cargo build --release --target aarch64-apple-ios -p handos-core
   cargo build --release --target aarch64-apple-ios-sim -p handos-core
   ```
3. Generate Swift bindings and package them as an `XCFramework` for Xcode / SwiftUI.
4. On iOS, connect to the MHD WiFi AP (`192.168.4.1:6801`) using `NEHotspotConfiguration` (or system Wi-Fi settings) and call `handos-core` from SwiftUI.
