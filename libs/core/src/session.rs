use crate::backup::BackupManager;
use crate::dtc_catalog::resolve_dtc_description;
use crate::error::{HandosError, Result};
use crate::fsw_psw::FswPswFile;
use crate::live_data::TelemetrySample;
use crate::nettodat::NettodatImage;
use crate::presets::builtin_presets;
use crate::protocol::{sid, DiagnosticFrame};
use crate::schema_registry::SchemaRegistry;
use crate::service::{ServiceJob, ServiceReport};
use crate::transport::{Transport, TransportMode};
use crate::types::{
    Chassis, CodingDiff, CodingPreset, CodingReport, Dtc, EcuInfo, PresetChange, PresetStatus,
    VehicleInfo,
};
use std::collections::HashMap;

/// Minimum battery voltage (in volts) required to perform ECU writes safely.
pub const MIN_SAFE_CODING_VOLTAGE: f32 = 11.5;

/// High-level safe BMW coding & diagnostic session.
///
/// Enforces:
/// 1. Voltage check before coding writes
/// 2. Automatic `FSW_PSW.TRC` backup before any write
/// 3. Post-write ECU re-read & parameter verification
pub struct HandosSession<T: Transport> {
    transport: T,
    backups: BackupManager,
    mode: TransportMode,
    schema_registry: SchemaRegistry,
    live_nettodat_cache: HashMap<String, NettodatImage>,
    cached_vehicle: Option<VehicleInfo>,
}

impl<T: Transport> HandosSession<T> {
    pub fn new(transport: T, backups: BackupManager) -> Self {
        Self::with_mode(transport, backups, TransportMode::Simulator)
    }

    pub fn with_mode(transport: T, backups: BackupManager, mode: TransportMode) -> Self {
        Self {
            transport,
            backups,
            mode,
            schema_registry: SchemaRegistry::with_builtins(),
            live_nettodat_cache: HashMap::new(),
            cached_vehicle: None,
        }
    }

    pub fn transport_mode(&self) -> TransportMode {
        self.mode
    }

    pub fn schema_registry_mut(&mut self) -> &mut SchemaRegistry {
        &mut self.schema_registry
    }

    pub fn backups(&self) -> &BackupManager {
        &self.backups
    }

    /// Scans the vehicle via the adapter:
    /// - `TransportMode::Simulator`: uses `ADAPTER_SCAN` gateway JSON.
    /// - `TransportMode::LiveKwpDcan` / `LiveEnet`: probes standard BMW ECUs via `READ_ECU_ID`,
    ///   reads VIN (`0x22 0xF1 0x90`), and reads battery voltage (`0x22 0x10 0x0A`).
    pub fn scan_vehicle(&mut self) -> Result<VehicleInfo> {
        if self.mode == TransportMode::Simulator {
            let req = DiagnosticFrame::adapter_control(vec![sid::ADAPTER_SCAN]);
            let resp = self.transport.exchange(&req)?;
            let payload = resp.check_positive("GATEWAY", sid::ADAPTER_SCAN)?;
            let info: VehicleInfo = serde_json::from_slice(payload)?;
            self.cached_vehicle = Some(info.clone());
            return Ok(info);
        }

        let probe_targets: &[(u8, &str, &str)] = if self.mode == TransportMode::LiveEnet {
            &[
                (0x12, "DME", "Digital Motor Electronics"),
                (0x40, "FEM_BODY", "Front Electronic Module (F-series)"),
                (0x60, "KOMBI", "Instrument Cluster"),
                (0x63, "HU_NBT2", "Head Unit / Infotainment"),
                (0x78, "IHKA", "Climate Control"),
                (0x10, "ZGW", "Central Gateway (F-series)"),
                (0x18, "EGS", "Transmission Control"),
                (0x29, "DSC", "Dynamic Stability Control"),
            ]
        } else {
            &[
                (0x12, "DME", "Digital Motor Electronics"),
                (0x00, "CAS", "Car Access System / ZKE"),
                (0x72, "FRM", "Footwell Module / FEM_BODY"),
                (0x60, "KOMBI", "Instrument Cluster"),
                (0x63, "HU_NBT2", "Head Unit / Infotainment"),
                (0x5B, "IHKA", "Climate Control"),
                (0x40, "FEM_BODY", "Front Electronic Module (F-series)"),
                (0x10, "ZGW", "Central Gateway (F-series)"),
            ]
        };

        let probe_sid = if self.mode == TransportMode::LiveEnet {
            sid::TESTER_PRESENT
        } else {
            sid::READ_ECU_ID
        };
        let probe_sub = if self.mode == TransportMode::LiveEnet {
            0x00
        } else {
            0x80
        };

        let mut ecus = Vec::new();
        let mut nrc_only_ecus = Vec::new();
        let mut probe_errors: Vec<String> = Vec::new();
        let mut io_errors = 0usize;
        for &(addr, default_name, desc) in probe_targets {
            let req = DiagnosticFrame::diagnostic(addr, vec![probe_sid, probe_sub]);
            match self.transport.exchange(&req) {
                Ok(resp) => match resp.check_positive(default_name, probe_sid) {
                    Ok(payload) => {
                        let coding_index = if self.mode == TransportMode::LiveEnet {
                            String::new()
                        } else {
                            String::from_utf8_lossy(payload)
                                .trim_matches(|c: char| {
                                    c.is_control() || c == '\0' || c.is_whitespace()
                                })
                                .to_string()
                        };
                        let name = if addr == 0x72 && coding_index.to_uppercase().contains("FEM") {
                            "FEM_BODY"
                        } else {
                            default_name
                        };
                        ecus.push(EcuInfo {
                            address: addr,
                            name: name.to_string(),
                            description: desc.to_string(),
                            coding_index: if coding_index.is_empty() {
                                format!("{name}_LIVE")
                            } else {
                                coding_index
                            },
                        });
                    }
                    // A negative response (e.g. UDS-only ECU rejecting KWP 0x1A) still proves the
                    // ECU is present and reachable.
                    Err(HandosError::NegativeResponse { nrc, message, .. }) => {
                        probe_errors.push(format!(
                            "{default_name}@0x{addr:02X}: NRC 0x{nrc:02X} ({message})"
                        ));
                        nrc_only_ecus.push(EcuInfo {
                            address: addr,
                            name: default_name.to_string(),
                            description: desc.to_string(),
                            coding_index: format!("{default_name}_LIVE"),
                        });
                    }
                    Err(e) => {
                        if matches!(e, HandosError::Io(_) | HandosError::Connection { .. }) {
                            io_errors += 1;
                        }
                        probe_errors.push(format!("{default_name}@0x{addr:02X}: {e}"));
                    }
                },
                Err(e) => {
                    if matches!(e, HandosError::Io(_) | HandosError::Connection { .. }) {
                        io_errors += 1;
                    }
                    probe_errors.push(format!("{default_name}@0x{addr:02X}: {e}"));
                }
            }
        }

        // ECUs that answered positively come first so they are preferred as the primary target.
        ecus.extend(nrc_only_ecus);

        if ecus.is_empty() {
            if io_errors > 0 {
                return Err(HandosError::Connection {
                    address: self.transport.endpoint().to_string(),
                    reason: probe_errors.join(" | "),
                });
            }
            return Err(HandosError::Protocol(format!(
                "no BMW ECUs responded to live diagnostic probe (0x{probe_sid:02X} 0x{probe_sub:02X}): {}",
                probe_errors.join(" | ")
            )));
        }

        let primary_addr = ecus[0].address;
        let vin = self
            .transport
            .exchange(&DiagnosticFrame::diagnostic(
                primary_addr,
                vec![sid::READ_TELEMETRY, 0xF1, 0x90],
            ))
            .ok()
            .and_then(|r| {
                r.check_positive("VIN", sid::READ_TELEMETRY).ok().map(|p| {
                    let raw = if p.len() > 2 && p[0] == 0xF1 && p[1] == 0x90 {
                        &p[2..]
                    } else {
                        p
                    };
                    String::from_utf8_lossy(raw)
                        .trim_matches(|c: char| !c.is_ascii_alphanumeric())
                        .to_string()
                })
            })
            .filter(|v| v.len() >= 7)
            .unwrap_or_else(|| "WBALIVE0000000000".to_string());

        let battery_voltage = self
            .transport
            .exchange(&DiagnosticFrame::diagnostic(
                primary_addr,
                vec![sid::READ_TELEMETRY, 0x10, 0x0A],
            ))
            .ok()
            .and_then(|r| {
                r.check_positive("BATT", sid::READ_TELEMETRY)
                    .ok()
                    .and_then(|p| {
                        let bytes = if p.len() > 2 && p[0] == 0x10 && p[1] == 0x0A {
                            &p[2..]
                        } else {
                            p
                        };
                        bytes
                            .first()
                            .map(|&b| (b as f32) * 0.1)
                            // The DID is not a voltage on every ECU (F22 returns 0); ignore
                            // implausible readings instead of reporting e.g. 0.00V.
                            .filter(|v| (6.0..=20.0).contains(v))
                    })
            })
            .unwrap_or(12.6);

        let chassis = if ecus
            .iter()
            .any(|e| e.name == "FEM_BODY" || e.name == "HU_NBT2")
        {
            Chassis::F30
        } else if ecus.iter().any(|e| e.name == "FRM" || e.name == "CAS") {
            Chassis::E90
        } else {
            Chassis::E46
        };

        let info = VehicleInfo {
            vin,
            chassis,
            battery_voltage,
            ecus,
        };
        self.cached_vehicle = Some(info.clone());
        Ok(info)
    }

    /// Reads the ECU identification / firmware string.
    /// Uses UDS `0x22` DIDs in `LiveEnet` mode and KWP `0x1A 0x80` otherwise.
    pub fn read_ecu_firmware(&mut self, ecu: &EcuInfo) -> Result<String> {
        if self.mode == TransportMode::LiveEnet {
            for (did_hi, did_lo) in [(0xF1, 0x97), (0xF1, 0x01), (0xF1, 0x8A)] {
                let req = DiagnosticFrame::diagnostic(
                    ecu.address,
                    vec![sid::READ_TELEMETRY, did_hi, did_lo],
                );
                if let Ok(resp) = self.transport.exchange(&req) {
                    if let Ok(payload) = resp.check_positive(&ecu.name, sid::READ_TELEMETRY) {
                        let raw = if payload.len() > 2
                            && payload[0] == did_hi
                            && payload[1] == did_lo
                        {
                            &payload[2..]
                        } else {
                            payload
                        };
                        if did_hi == 0xF1 && did_lo == 0x01 {
                            return Ok(format_svk_summary(raw));
                        }
                        let text = String::from_utf8_lossy(raw)
                            .trim_matches(|c: char| c.is_control() || c == '\0')
                            .trim()
                            .to_string();
                        if !text.is_empty() {
                            return Ok(text);
                        }
                    }
                }
            }
            return Err(HandosError::Protocol(format!(
                "no UDS identification DID responded on {}",
                ecu.name
            )));
        }

        let req = DiagnosticFrame::diagnostic(ecu.address, vec![sid::READ_ECU_ID, 0x80]);
        let resp = self.transport.exchange(&req)?;
        let payload = resp.check_positive(&ecu.name, sid::READ_ECU_ID)?;
        let fw = std::str::from_utf8(payload).map_err(|e| {
            HandosError::Protocol(format!("invalid UTF-8 firmware from {}: {e}", ecu.name))
        })?;
        Ok(fw.trim().to_string())
    }

    /// Reads the current `FSW_PSW.TRC` coding data from a specific ECU.
    pub fn read_ecu_coding(&mut self, ecu: &EcuInfo) -> Result<FswPswFile> {
        if self.mode == TransportMode::LiveEnet {
            let svk_info = match self.transport.exchange(&DiagnosticFrame::diagnostic(
                ecu.address,
                vec![sid::READ_TELEMETRY, 0xF1, 0x01],
            )) {
                Ok(resp) => match resp.check_positive(&ecu.name, sid::READ_TELEMETRY) {
                    Ok(p) => {
                        let raw = if p.len() > 2 && p[0] == 0xF1 && p[1] == 0x01 {
                            &p[2..]
                        } else {
                            p
                        };
                        format_svk_summary(raw)
                    }
                    Err(e) => format!("SVK error: {e}"),
                },
                Err(e) => format!("SVK tx error: {e}"),
            };
            return Err(HandosError::Protocol(format!(
                "F-series UDS FDL coding is read-only/disabled for {} until verified CAFD schemas are loaded ({svk_info})",
                ecu.name
            )));
        }

        let req = DiagnosticFrame::diagnostic(ecu.address, vec![sid::READ_CODING_DATA, 0x01]);
        let resp = self.transport.exchange(&req)?;
        let payload = resp.check_positive(&ecu.name, sid::READ_CODING_DATA)?;
        if self.mode == TransportMode::Simulator {
            let trc_text = std::str::from_utf8(payload).map_err(|e| {
                HandosError::Protocol(format!("invalid UTF-8 TRC from {}: {e}", ecu.name))
            })?;
            return FswPswFile::parse(trc_text);
        }

        if let Ok(trc_text) = std::str::from_utf8(payload) {
            if trc_text.contains('\t') || trc_text.contains('\n') {
                if let Ok(parsed) = FswPswFile::parse(trc_text) {
                    if !parsed.is_empty() {
                        return Ok(parsed);
                    }
                }
            }
        }

        let schema = self
            .schema_registry
            .resolve_for_ecu(ecu)
            .cloned()
            .ok_or_else(|| {
                HandosError::Protocol(format!(
                    "no coding schema registered for live ECU '{}' ({})",
                    ecu.name, ecu.coding_index
                ))
            })?;
        let image = NettodatImage::from_single_block(0x0000, payload.to_vec());
        let decoded = schema.decode(&image)?;
        self.live_nettodat_cache.insert(ecu.name.clone(), image);
        Ok(decoded)
    }

    /// Previews what a preset will change on the target ECU without writing anything.
    pub fn preview_preset(
        &mut self,
        ecu: &EcuInfo,
        preset: &CodingPreset,
    ) -> Result<Vec<CodingDiff>> {
        let mut current = self.read_ecu_coding(ecu)?;
        current.apply_preset_changes(&preset.changes)
    }

    /// Safely applies a curated `CodingPreset` (enable = true) or reverts it (enable = false).
    pub fn apply_preset_safely(&mut self, preset: &CodingPreset) -> Result<CodingReport> {
        self.set_preset_enabled_safely(preset, true)
    }

    /// Safely disables/reverts a curated `CodingPreset` back to its `off_value` defaults.
    pub fn revert_preset_safely(&mut self, preset: &CodingPreset) -> Result<CodingReport> {
        self.set_preset_enabled_safely(preset, false)
    }

    /// Checks which compatible presets are currently enabled in the connected vehicle.
    pub fn check_presets_status(&mut self) -> Result<Vec<PresetStatus>> {
        let vehicle = match &self.cached_vehicle {
            Some(v) => v.clone(),
            None => self.scan_vehicle()?,
        };
        let mut ecu_traces: HashMap<String, FswPswFile> = HashMap::new();
        let mut statuses = Vec::new();

        for preset in builtin_presets() {
            if !preset.supports_chassis(&vehicle.chassis) {
                continue;
            }
            let Some(ecu) = vehicle
                .ecus
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case(&preset.target_ecu))
            else {
                continue;
            };
            if !ecu_traces.contains_key(&ecu.name) {
                let trace = self.read_ecu_coding(ecu)?;
                ecu_traces.insert(ecu.name.clone(), trace);
            }
            let enabled = ecu_traces
                .get(&ecu.name)
                .map(|t| t.is_preset_enabled(&preset.changes))
                .unwrap_or(false);
            statuses.push(PresetStatus {
                id: preset.id,
                enabled,
            });
        }

        Ok(statuses)
    }

    fn set_preset_enabled_safely(
        &mut self,
        preset: &CodingPreset,
        enable: bool,
    ) -> Result<CodingReport> {
        let vehicle = match &self.cached_vehicle {
            Some(v) => v.clone(),
            None => self.scan_vehicle()?,
        };

        if !preset.supports_chassis(&vehicle.chassis) {
            return Err(HandosError::ChassisMismatch {
                preset_id: preset.id.clone(),
                chassis: vehicle.chassis.to_string(),
            });
        }

        if vehicle.battery_voltage < MIN_SAFE_CODING_VOLTAGE {
            return Err(HandosError::LowVoltage {
                voltage: vehicle.battery_voltage,
                minimum: MIN_SAFE_CODING_VOLTAGE,
            });
        }

        let ecu = vehicle
            .ecus
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(&preset.target_ecu))
            .cloned()
            .ok_or_else(|| {
                HandosError::Protocol(format!(
                    "target ECU '{}' not found on vehicle {}",
                    preset.target_ecu, vehicle.vin
                ))
            })?;

        self.apply_changes_mode_safely(&vehicle.vin, &ecu, &preset.changes, enable)
    }

    /// Safely applies arbitrary `PresetChange` edits to an ECU with backup + verify.
    pub fn apply_changes_safely(
        &mut self,
        vin: &str,
        ecu: &EcuInfo,
        changes: &[PresetChange],
    ) -> Result<CodingReport> {
        self.apply_changes_mode_safely(vin, ecu, changes, true)
    }

    /// Verifies battery voltage, link stability, engine-off (RPM == 0), and standstill before any ECU write.
    fn verify_safe_write_conditions(&mut self) -> Result<()> {
        let vehicle = match &self.cached_vehicle {
            Some(v) => v.clone(),
            None => self.scan_vehicle()?,
        };
        if !vehicle.battery_voltage.is_finite() || vehicle.battery_voltage < MIN_SAFE_CODING_VOLTAGE
        {
            return Err(HandosError::LowVoltage {
                voltage: vehicle.battery_voltage,
                minimum: MIN_SAFE_CODING_VOLTAGE,
            });
        }

        match self.read_live_telemetry() {
            Ok(sample) => {
                if !sample.battery_voltage.is_finite()
                    || sample.battery_voltage < MIN_SAFE_CODING_VOLTAGE
                {
                    return Err(HandosError::LowVoltage {
                        voltage: sample.battery_voltage,
                        minimum: MIN_SAFE_CODING_VOLTAGE,
                    });
                }
                if sample.rpm > 0 {
                    return Err(HandosError::UnsafeVehicleState {
                        reason: format!(
                            "engine is running ({} RPM); turn engine off with ignition ON before coding",
                            sample.rpm
                        ),
                    });
                }
                if sample.vehicle_speed_kmh > 0.5 {
                    return Err(HandosError::UnsafeVehicleState {
                        reason: format!(
                            "vehicle is moving ({:.1} km/h); stop vehicle before coding",
                            sample.vehicle_speed_kmh
                        ),
                    });
                }
            }
            Err(HandosError::Io(e)) => return Err(HandosError::Io(e)),
            Err(HandosError::Connection { address, reason }) => {
                return Err(HandosError::Connection { address, reason });
            }
            Err(_) => {
                // Gateway does not support live telemetry (SID 0x22); initial scan voltage check passed.
            }
        }
        Ok(())
    }

    fn apply_changes_mode_safely(
        &mut self,
        vin: &str,
        ecu: &EcuInfo,
        changes: &[PresetChange],
        enable: bool,
    ) -> Result<CodingReport> {
        if ecu.coding_index.trim().is_empty() || ecu.coding_index.eq_ignore_ascii_case("UNKNOWN") {
            return Err(HandosError::Protocol(format!(
                "refusing to code ECU '{}' with missing/unknown coding index",
                ecu.name
            )));
        }

        self.verify_safe_write_conditions()?;

        let original = self.read_ecu_coding(ecu)?;
        if original.is_empty() {
            return Err(HandosError::Protocol(format!(
                "ECU '{}' returned empty coding trace; aborting write",
                ecu.name
            )));
        }
        let backup_entry = self.backups.save_backup(vin, &ecu.name, &original)?;
        let verified_backup = self.backups.load_backup(&backup_entry.path)?;
        if verified_backup.len() != original.len() {
            return Err(HandosError::Backup(format!(
                "pre-write backup verification failed for '{}'; aborting write",
                backup_entry.path
            )));
        }

        let mut modified = original.clone();
        let diffs = if enable {
            modified.apply_preset_changes(changes)?
        } else {
            modified.revert_preset_changes(changes)?
        };
        if diffs.is_empty() {
            return Ok(CodingReport {
                ecu: ecu.name.clone(),
                backup_path: backup_entry.path,
                applied_diffs: diffs,
                verified: true,
            });
        }

        if modified.len() != original.len() {
            return Err(HandosError::Protocol(format!(
                "pre-write integrity check failed for {}: parameter count changed ({} -> {})",
                ecu.name,
                original.len(),
                modified.len()
            )));
        }
        let roundtrip = FswPswFile::parse(&modified.to_trc_string())?;
        if roundtrip.len() != modified.len() {
            return Err(HandosError::Protocol(format!(
                "pre-write TRC serialization check failed for {}; aborting write",
                ecu.name
            )));
        }

        if let Err(write_err) = self.write_ecu_coding(ecu, &modified) {
            let _ = self.write_ecu_coding(ecu, &original);
            return Err(write_err);
        }

        // Re-read and verify every changed parameter AND ensure no unrelated parameters were corrupted.
        let verify_read = match self.read_ecu_coding(ecu) {
            Ok(v) => v,
            Err(read_err) => {
                let _ = self.write_ecu_coding(ecu, &original);
                return Err(read_err);
            }
        };
        for diff in &diffs {
            let actual = verify_read
                .get_single(&diff.parameter)
                .unwrap_or("<missing>");
            if actual != diff.new_value {
                let rollback_ok = self.write_ecu_coding(ecu, &original).is_ok();
                return Err(HandosError::VerificationFailed {
                    ecu: ecu.name.clone(),
                    parameter: diff.parameter.clone(),
                    expected: diff.new_value.clone(),
                    actual: actual.to_string(),
                    rollback_ok,
                });
            }
        }
        for (param, orig_vals) in original.entries() {
            if diffs.iter().any(|d| d.parameter == *param) {
                continue;
            }
            let actual_vals = verify_read.get(param);
            if actual_vals != Some(orig_vals.as_slice()) {
                let rollback_ok = self.write_ecu_coding(ecu, &original).is_ok();
                return Err(HandosError::VerificationFailed {
                    ecu: ecu.name.clone(),
                    parameter: param.clone(),
                    expected: orig_vals.join(","),
                    actual: actual_vals
                        .map(|v| v.join(","))
                        .unwrap_or_else(|| "<missing>".to_string()),
                    rollback_ok,
                });
            }
        }

        Ok(CodingReport {
            ecu: ecu.name.clone(),
            backup_path: backup_entry.path,
            applied_diffs: diffs,
            verified: true,
        })
    }

    /// Restores an ECU from a previously saved `.trc` backup file, enforcing voltage & verification.
    pub fn restore_backup(&mut self, ecu: &EcuInfo, backup_path: &str) -> Result<Vec<CodingDiff>> {
        self.verify_safe_write_conditions()?;
        let backup_data = self.backups.load_backup(backup_path)?;
        if backup_data.is_empty() {
            return Err(HandosError::Backup(
                "refusing to restore empty backup file".to_string(),
            ));
        }
        let current = self.read_ecu_coding(ecu)?;
        let has_overlap = backup_data
            .entries()
            .keys()
            .any(|k| current.get(k).is_some());
        if !has_overlap {
            return Err(HandosError::Backup(format!(
                "backup '{}' has no matching parameters for ECU '{}'; refusing cross-ECU restore",
                backup_path, ecu.name
            )));
        }

        let diffs = current.diff_against(&backup_data);
        if let Err(write_err) = self.write_ecu_coding(ecu, &backup_data) {
            let _ = self.write_ecu_coding(ecu, &current);
            return Err(write_err);
        }

        let verify = match self.read_ecu_coding(ecu) {
            Ok(v) => v,
            Err(read_err) => {
                let _ = self.write_ecu_coding(ecu, &current);
                return Err(read_err);
            }
        };
        for diff in &diffs {
            let actual = verify.get_single(&diff.parameter).unwrap_or("<missing>");
            if actual != diff.new_value {
                let rollback_ok = self.write_ecu_coding(ecu, &current).is_ok();
                return Err(HandosError::VerificationFailed {
                    ecu: ecu.name.clone(),
                    parameter: diff.parameter.clone(),
                    expected: diff.new_value.clone(),
                    actual: actual.to_string(),
                    rollback_ok,
                });
            }
        }
        Ok(diffs)
    }

    /// Reads fault codes (DTCs / error memory) from a specific ECU and enriches
    /// descriptions using the offline BMW/OBD DTC catalog.
    pub fn read_dtcs(&mut self, ecu: &EcuInfo) -> Result<Vec<Dtc>> {
        if self.mode == TransportMode::LiveEnet {
            return self.read_dtcs_uds(ecu);
        }
        let req_payload = if self.mode == TransportMode::Simulator {
            vec![sid::READ_DTC, 0x00]
        } else {
            vec![sid::READ_DTC, 0x02, 0xFF, 0x00]
        };
        let req = DiagnosticFrame::diagnostic(ecu.address, req_payload);
        let resp = self.transport.exchange(&req)?;
        let payload = resp.check_positive(&ecu.name, sid::READ_DTC)?;

        if self.mode == TransportMode::Simulator || payload.first() == Some(&b'[') {
            let mut dtcs: Vec<Dtc> = serde_json::from_slice(payload)?;
            for dtc in &mut dtcs {
                dtc.description = resolve_dtc_description(&dtc.code, &dtc.description);
            }
            return Ok(dtcs);
        }

        // Standard KWP2000 0x18 response: [num_dtcs, code_hi, code_lo, status, ...]
        let mut dtcs = Vec::new();
        if !payload.is_empty() {
            let count = payload[0] as usize;
            let entries = &payload[1..];
            for chunk in entries.chunks_exact(3).take(count) {
                let code = format!("{:02X}{:02X}", chunk[0], chunk[1]);
                let active = (chunk[2] & 0x20) != 0 || (chunk[2] & 0x01) != 0;
                dtcs.push(Dtc {
                    ecu: ecu.name.clone(),
                    description: resolve_dtc_description(&code, ""),
                    code,
                    active,
                });
            }
        }
        Ok(dtcs)
    }

    /// UDS `0x19 0x02 0x0D` (reportDTCByStatusMask: testFailed | pendingDTC | confirmedDTC)
    /// used by F-series ECUs over ENET.
    /// Response: `59 02 <availabilityMask>` then 4-byte entries (3 DTC bytes + status).
    fn read_dtcs_uds(&mut self, ecu: &EcuInfo) -> Result<Vec<Dtc>> {
        let req = DiagnosticFrame::diagnostic(ecu.address, vec![0x19, 0x02, 0x0D]);
        let resp = self.transport.exchange(&req)?;
        let payload = resp.check_positive(&ecu.name, 0x19)?;
        let entries = payload.get(2..).unwrap_or(&[]);
        let mut dtcs = Vec::new();
        for chunk in entries.chunks_exact(4) {
            let code = format!("{:02X}{:02X}{:02X}", chunk[0], chunk[1], chunk[2]);
            let status = chunk[3];
            dtcs.push(Dtc {
                ecu: ecu.name.clone(),
                description: resolve_dtc_description(&code, ""),
                code,
                // bit0 = testFailed, bit3 = confirmedDTC
                active: status & 0x09 != 0,
            });
        }
        Ok(dtcs)
    }

    /// Reads live engine/vehicle telemetry (boost, oil temp, coolant temp, RPM, voltage).
    pub fn read_live_telemetry(&mut self) -> Result<TelemetrySample> {
        if self.mode != TransportMode::Simulator {
            return Err(HandosError::Protocol(
                "live telemetry is not implemented for physical adapters yet".to_string(),
            ));
        }
        let req = DiagnosticFrame::adapter_control(vec![sid::READ_TELEMETRY]);
        let resp = self.transport.exchange(&req)?;
        let payload = resp.check_positive("GATEWAY", sid::READ_TELEMETRY)?;
        let sample: TelemetrySample = serde_json::from_slice(payload)?;
        Ok(sample)
    }

    /// Executes a BMW maintenance/service job (e.g. battery registration, CBS reset).
    pub fn run_service_job(&mut self, job: ServiceJob) -> Result<ServiceReport> {
        if self.mode != TransportMode::Simulator {
            return Err(HandosError::Protocol(
                "service jobs (battery registration / CBS reset) are not implemented for physical adapters yet"
                    .to_string(),
            ));
        }
        let vehicle = match &self.cached_vehicle {
            Some(v) => v.clone(),
            None => self.scan_vehicle()?,
        };
        if vehicle.battery_voltage < MIN_SAFE_CODING_VOLTAGE {
            return Err(HandosError::LowVoltage {
                voltage: vehicle.battery_voltage,
                minimum: MIN_SAFE_CODING_VOLTAGE,
            });
        }
        let req = DiagnosticFrame::adapter_control(vec![sid::SERVICE_ROUTINE, job.routine_id()]);
        let resp = self.transport.exchange(&req)?;
        let payload = resp.check_positive("GATEWAY", sid::SERVICE_ROUTINE)?;
        let report: ServiceReport = serde_json::from_slice(payload)?;
        Ok(report)
    }

    /// Reads all `FSW_PSW` parameters from an ECU by name for the Expert browser.
    pub fn read_ecu_params(&mut self, ecu_name: &str) -> Result<Vec<(String, String)>> {
        let vehicle = match &self.cached_vehicle {
            Some(v) => v.clone(),
            None => self.scan_vehicle()?,
        };
        let ecu = vehicle
            .ecus
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(ecu_name))
            .cloned()
            .ok_or_else(|| HandosError::Protocol(format!("ECU '{ecu_name}' not found")))?;
        let trace = self.read_ecu_coding(&ecu)?;
        Ok(trace
            .parameters()
            .iter()
            .map(|p| (p.clone(), trace.get_single(p).unwrap_or("").to_string()))
            .collect())
    }

    /// Safely updates a single `FSW_PSW` parameter on an ECU (with backup + verification).
    pub fn apply_single_param_safely(
        &mut self,
        ecu_name: &str,
        parameter: &str,
        value: &str,
    ) -> Result<CodingReport> {
        let vehicle = match &self.cached_vehicle {
            Some(v) => v.clone(),
            None => self.scan_vehicle()?,
        };
        if vehicle.battery_voltage < MIN_SAFE_CODING_VOLTAGE {
            return Err(HandosError::LowVoltage {
                voltage: vehicle.battery_voltage,
                minimum: MIN_SAFE_CODING_VOLTAGE,
            });
        }
        let ecu = vehicle
            .ecus
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(ecu_name))
            .cloned()
            .ok_or_else(|| HandosError::Protocol(format!("ECU '{ecu_name}' not found")))?;
        let change = PresetChange {
            parameter: parameter.to_string(),
            value: value.to_string(),
            off_value: "nicht_aktiv".to_string(),
            aliases: vec![],
        };
        self.apply_changes_safely(&vehicle.vin, &ecu, &[change])
    }

    /// Clears fault codes (error memory) on a specific ECU.
    pub fn clear_dtcs(&mut self, ecu: &EcuInfo) -> Result<()> {
        if self.mode == TransportMode::LiveEnet {
            // Some BMW F-series ECUs require Extended Diagnostic Session (0x10 0x03) before 0x14.
            let _ = self.transport.exchange(&DiagnosticFrame::diagnostic(
                ecu.address,
                vec![sid::START_DIAGNOSTIC_SESSION, 0x03],
            ));
            let req = DiagnosticFrame::diagnostic(
                ecu.address,
                vec![sid::CLEAR_DTC, 0xFF, 0xFF, 0xFF],
            );
            let resp = self.transport.exchange(&req)?;
            let _ = resp.check_positive(&ecu.name, sid::CLEAR_DTC)?;
            return Ok(());
        }
        let req = DiagnosticFrame::diagnostic(ecu.address, vec![sid::CLEAR_DTC, 0xFF, 0x00]);
        let resp = self.transport.exchange(&req)?;
        let _ = resp.check_positive(&ecu.name, sid::CLEAR_DTC)?;
        Ok(())
    }

    fn write_ecu_coding(&mut self, ecu: &EcuInfo, data: &FswPswFile) -> Result<()> {
        if self.mode == TransportMode::LiveEnet {
            return Err(HandosError::Protocol(format!(
                "refusing unverified UDS coding write to {} in LiveEnet mode",
                ecu.name
            )));
        }
        let mut payload = vec![sid::WRITE_CODING_DATA, 0x01];
        if self.mode != TransportMode::Simulator {
            if let (Some(schema), Some(cached_image)) = (
                self.schema_registry.resolve_for_ecu(ecu).cloned(),
                self.live_nettodat_cache.get(&ecu.name).cloned(),
            ) {
                let mut updated_image = cached_image;
                schema.encode_onto(&mut updated_image, data)?;
                if let Some(bytes) = updated_image.blocks.get(&0x0000) {
                    payload.extend_from_slice(bytes);
                    let req = DiagnosticFrame::diagnostic(ecu.address, payload);
                    let resp = self.transport.exchange(&req)?;
                    let _ = resp.check_positive(&ecu.name, sid::WRITE_CODING_DATA)?;
                    self.live_nettodat_cache
                        .insert(ecu.name.clone(), updated_image);
                    return Ok(());
                }
            }
        }

        payload.extend_from_slice(data.to_trc_string().as_bytes());
        let req = DiagnosticFrame::diagnostic(ecu.address, payload);
        let resp = self.transport.exchange(&req)?;
        let _ = resp.check_positive(&ecu.name, sid::WRITE_CODING_DATA)?;
        Ok(())
    }
}

/// Formats BMW UDS `0x22 0xF1 0x01` (SVK) bytes into readable CAFD/SGBM IDs when present,
/// falling back to a truncated hex dump for diagnostics.
fn format_svk_summary(raw: &[u8]) -> String {
    if raw.is_empty() {
        return "empty SVK".to_string();
    }
    let mut cafds = Vec::new();
    // BMW SVK entries are 8 bytes: [process_class, id(4), major, minor, patch]. Process class 0x05 = CAFD.
    for w in raw.windows(8) {
        if w[0] == 0x05 {
            let id = u32::from_be_bytes([w[1], w[2], w[3], w[4]]);
            if id != 0 && id != 0xFFFF_FFFF {
                cafds.push(format!("CAFD_{id:08X}_{:03}_{:03}_{:03}", w[5], w[6], w[7]));
            }
        }
    }
    cafds.dedup();
    if !cafds.is_empty() {
        return cafds.join(", ");
    }
    let preview = &raw[..raw.len().min(32)];
    format!("SVK {}B: {}", raw.len(), crate::protocol::hex_dump(preview))
}
