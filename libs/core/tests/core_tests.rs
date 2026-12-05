use handos_core::fsw_psw::{parse_sp_daten_defs, FswPswFile};
use handos_core::{
    builtin_ecu_schemas, builtin_presets, parse_ncsdummy_xml, resolve_dtc_description,
    run_nbt_evo_preflight, BackupManager, Chassis, DataLogger, DiagnosticFrame, Ds2Packet, EcuInfo,
    HeadUnitSshClient, KdcanProtocolMode, KdcanSerialTransport, KwpPacket, NettodatImage,
    PresetChange, SchemaRegistry, TelemetrySample, Transport, VehicleInfo,
};
use tempfile::TempDir;

#[test]
fn parses_and_roundtrips_fsw_psw_trc() {
    let raw = "\
// BMW FSW_PSW.TRC
SIDEMARKER_US
\tnicht_aktiv
BLINKIMPULS_WARNBLK
\twert_01
";
    let mut parsed = FswPswFile::parse(raw).unwrap();
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed.get_single("SIDEMARKER_US"), Some("nicht_aktiv"));
    assert_eq!(parsed.get_single("BLINKIMPULS_WARNBLK"), Some("wert_01"));

    let diffs = parsed
        .apply_preset_changes(&[PresetChange {
            parameter: "SIDEMARKER_US".to_string(),
            value: "aktiv".to_string(),
            off_value: "nicht_aktiv".to_string(),
            aliases: vec![],
        }])
        .unwrap();
    assert_eq!(diffs.len(), 1);
    assert_eq!(diffs[0].old_value, "nicht_aktiv");
    assert_eq!(diffs[0].new_value, "aktiv");

    let serialized = parsed.to_trc_string();
    let reparsed = FswPswFile::parse(&serialized).unwrap();
    assert_eq!(reparsed.get_single("SIDEMARKER_US"), Some("aktiv"));
}

#[test]
fn resolves_parameter_aliases_across_coding_indices() {
    let mut parsed = FswPswFile::parse("DOPPELBLINKIMPULS_WARNBLK\n\tnicht_aktiv\n").unwrap();
    let diffs = parsed
        .apply_preset_changes(&[PresetChange {
            parameter: "BLINKIMPULS_WARNBLK".to_string(),
            value: "aktiv".to_string(),
            off_value: "nicht_aktiv".to_string(),
            aliases: vec!["DOPPELBLINKIMPULS_WARNBLK".to_string()],
        }])
        .unwrap();
    assert_eq!(diffs.len(), 1);
    assert_eq!(diffs[0].parameter, "DOPPELBLINKIMPULS_WARNBLK");
    assert_eq!(
        parsed.get_single("DOPPELBLINKIMPULS_WARNBLK"),
        Some("aktiv")
    );
}

#[test]
fn saves_lists_and_loads_backups() {
    let dir = TempDir::new().unwrap();
    let mgr = BackupManager::new(dir.path()).unwrap();
    let trc = FswPswFile::parse("MSA_MEMORY\n\tnicht_aktiv\n").unwrap();

    let saved = mgr.save_backup("WBAVA31080NL54321", "IHKA", &trc).unwrap();
    let list = mgr.list_backups("WBAVA31080NL54321").unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].ecu, "IHKA");

    let loaded = mgr.load_backup(&saved.path).unwrap();
    assert_eq!(loaded, trc);
}

#[test]
fn builtin_presets_support_e46_e87_e90_and_f_series() {
    let presets = builtin_presets();
    let e46 = presets.iter().find(|p| p.id == "e46_usdm_corners").unwrap();
    let e8x_e9x = presets
        .iter()
        .find(|p| p.id == "e8x_e9x_usdm_corners")
        .unwrap();
    let fxx = presets
        .iter()
        .find(|p| p.id == "fxx_start_stop_memory")
        .unwrap();

    assert!(e46.supports_chassis(&Chassis::E46));
    assert!(!e46.supports_chassis(&Chassis::E87));

    assert!(e8x_e9x.supports_chassis(&Chassis::E87));
    assert!(e8x_e9x.supports_chassis(&Chassis::E90));
    assert!(e8x_e9x.supports_chassis(&Chassis::E84));

    assert!(fxx.supports_chassis(&Chassis::F10));
    assert!(fxx.supports_chassis(&Chassis::F20));
    assert!(fxx.supports_chassis(&Chassis::F30));
    assert!(!fxx.supports_chassis(&Chassis::E90));
}

#[test]
fn parses_sp_daten_definitions() {
    let sample = include_str!("../../../config/presets/sp_daten_sample.txt");
    let defs = parse_sp_daten_defs(sample);
    assert!(defs.len() >= 5);
    assert_eq!(defs[0].name, "SIDEMARKER_US");
    assert_eq!(defs[0].possible_values, vec!["nicht_aktiv", "aktiv"]);
}

#[test]
fn nettodat_bitmask_codec_preserves_unrelated_bits() {
    let schemas = builtin_ecu_schemas();
    let frm_schema = schemas.iter().find(|s| s.ecu_name == "FRM").unwrap();

    // Byte 0 has unrelated upper bits (0xF0), byte 1 has wert_01 (0x01) + upper 0xA0, byte 2 has 0x00
    let mut image = NettodatImage::from_single_block(0x3000, vec![0xF0, 0xA1, 0x00]);
    let mut fsw = frm_schema.decode(&image).unwrap();
    assert_eq!(fsw.get_single("SIDEMARKER_US"), Some("nicht_aktiv"));
    assert_eq!(fsw.get_single("PWM_SL_V_BEI_AKTIVEN_AL"), Some("wert_01"));

    fsw.set("SIDEMARKER_US", "aktiv");
    fsw.set("PWM_SL_V_BEI_AKTIVEN_AL", "wert_04");
    let diffs = frm_schema.encode_onto(&mut image, &fsw).unwrap();
    assert_eq!(diffs.len(), 2);

    // Verify unrelated upper bits 0xF0 and 0xA0 were preserved untouched
    assert_eq!(image.blocks[&0x3000], vec![0xF1, 0xA4, 0x00]);

    let trc_dump = image.to_nettodat_trc();
    let reparsed = NettodatImage::parse_nettodat_trc(&trc_dump).unwrap();
    assert_eq!(reparsed, image);
}

#[test]
fn kwp2000_and_ds2_packets_encode_decode_with_checksum() {
    let kwp = KwpPacket::new(0x72, vec![0x1A, 0x90]);
    let raw_kwp = kwp.encode().unwrap();
    let decoded_kwp = KwpPacket::decode(&raw_kwp).unwrap();
    assert_eq!(decoded_kwp, kwp);

    let ds2 = Ds2Packet::new(0xD0, vec![0x00, 0x01]);
    let raw_ds2 = ds2.encode().unwrap();
    let decoded_ds2 = Ds2Packet::decode(&raw_ds2).unwrap();
    assert_eq!(decoded_ds2, ds2);
}

#[test]
fn schema_registry_dynamically_imports_xml_and_resolves_by_coding_index() {
    let dir = TempDir::new().unwrap();
    let xml = r#"
<module ecu="FRM" coding_index="FRM3_E89.C32">
  <function name="SIDEMARKER_US" block="0x3000" offset="0" mask="0x01">
    <param name="nicht_aktiv" value="0x00"/>
    <param name="aktiv" value="0x01"/>
  </function>
</module>
"#;
    std::fs::write(dir.path().join("frm3.xml"), xml).unwrap();
    let registry = SchemaRegistry::load(dir.path()).unwrap();

    let ecu = EcuInfo {
        address: 0x72,
        name: "FRM".to_string(),
        description: "Footwell Module 3".to_string(),
        coding_index: "FRM3_E89.C32".to_string(),
    };
    let resolved = registry.resolve_for_ecu(&ecu).unwrap();
    assert_eq!(resolved.coding_index_prefix, "FRM3_E89.C32");

    let parsed = parse_ncsdummy_xml(xml).unwrap();
    assert_eq!(parsed.params.len(), 1);
    assert_eq!(parsed.params[0].parameter, "SIDEMARKER_US");
}

struct MockSsh {
    open: bool,
}

impl HeadUnitSshClient for MockSsh {
    fn is_port_open(&self, _address: &str) -> bool {
        self.open
    }
    fn backup_remote_file(
        &mut self,
        _remote_path: &str,
        _local_backup_dir: &std::path::Path,
    ) -> handos_core::Result<()> {
        Ok(())
    }
    fn upload_file(
        &mut self,
        _local_path: &std::path::Path,
        _remote_path: &str,
    ) -> handos_core::Result<()> {
        Ok(())
    }
}

#[test]
fn nbt_evo_preflight_blocks_unsafe_or_incomplete_targets() {
    let dir = TempDir::new().unwrap();
    let vehicle = VehicleInfo {
        vin: "WBA3B1C50DF123456".to_string(),
        chassis: Chassis::E90,
        battery_voltage: 11.4,
        ecus: vec![EcuInfo {
            address: 0x63,
            name: "HU_NBT".to_string(),
            description: "NBT".to_string(),
            coding_index: "HU_NBT.C01".to_string(),
        }],
    };
    let report = run_nbt_evo_preflight(
        &vehicle,
        &MockSsh { open: false },
        "169.254.199.99:22",
        Some(dir.path()),
    );
    assert!(!report.is_ready());
    assert_eq!(report.blocking_reasons.len(), 5);
}

#[test]
fn nbt_evo_preflight_passes_when_all_requirements_met() {
    let dir = TempDir::new().unwrap();
    std::fs::write(dir.path().join("manifest.json"), "[]").unwrap();
    let vehicle = VehicleInfo {
        vin: "WBA3B1C50DF123456".to_string(),
        chassis: Chassis::F30,
        battery_voltage: 12.6,
        ecus: vec![EcuInfo {
            address: 0x63,
            name: "HU_NBT".to_string(),
            description: "NBT EVO ID6".to_string(),
            coding_index: "HU_NBT2_EVO_ID6".to_string(),
        }],
    };
    let report = run_nbt_evo_preflight(
        &vehicle,
        &MockSsh { open: true },
        "169.254.199.99:22",
        Some(dir.path()),
    );
    assert!(report.is_ready());
}

struct LoopbackSerial(std::collections::VecDeque<u8>);

impl std::io::Read for LoopbackSerial {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.0.read(buf)
    }
}

impl std::io::Write for LoopbackSerial {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.extend(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn kdcan_serial_transport_exchanges_frames() {
    let mut transport = KdcanSerialTransport::new(
        LoopbackSerial(std::collections::VecDeque::new()),
        KdcanProtocolMode::Dcan115200,
        "usb://ftdi",
    );
    assert_eq!(transport.mode().baud_rate(), 115_200);
    let req = DiagnosticFrame::diagnostic(0x72, vec![0x21, 0x01]);
    let resp = transport.exchange(&req).unwrap();
    assert_eq!(resp, req);
}

#[test]
fn dtc_catalog_resolves_offline_bmw_codes() {
    let desc = resolve_dtc_description("30FF", "");
    assert!(desc.contains("underboost"));
    let fallback = resolve_dtc_description("FFFF", "Custom message");
    assert_eq!(fallback, "Custom message");
}

#[test]
fn data_logger_exports_csv_file() {
    let dir = TempDir::new().unwrap();
    let mut logger = DataLogger::new();
    logger.push(TelemetrySample {
        timestamp_ms: 1000,
        battery_voltage: 12.8,
        rpm: 2500,
        coolant_temp_c: 92.0,
        oil_temp_c: 101.0,
        boost_kpa: 165.0,
        intake_temp_c: 34.0,
        vehicle_speed_kmh: 60.0,
    });
    let csv_path = logger.save_csv(dir.path()).unwrap();
    let content = std::fs::read_to_string(csv_path).unwrap();
    assert!(content.contains("boost_kpa"));
    assert!(content.contains("165.0"));

    // Append a second sample to a single session file without duplicating headers
    let session_csv = dir.path().join("session.csv");
    let next_idx = logger.append_csv(&session_csv, 0).unwrap();
    assert_eq!(next_idx, 1);
    logger.push(TelemetrySample {
        timestamp_ms: 2000,
        battery_voltage: 12.7,
        rpm: 3100,
        coolant_temp_c: 93.0,
        oil_temp_c: 102.0,
        boost_kpa: 190.0,
        intake_temp_c: 35.0,
        vehicle_speed_kmh: 80.0,
    });
    let next_idx2 = logger.append_csv(&session_csv, next_idx).unwrap();
    assert_eq!(next_idx2, 2);
    let appended = std::fs::read_to_string(&session_csv).unwrap();
    assert_eq!(appended.lines().count(), 3);
}

#[test]
fn refuses_unknown_parameter_and_empty_backup() {
    let mut trc = FswPswFile::parse("SIDEMARKER_US\n\tnicht_aktiv\n").unwrap();
    let err = trc
        .apply_preset_changes(&[PresetChange {
            parameter: "NON_EXISTENT_PARAM".to_string(),
            value: "aktiv".to_string(),
            off_value: "nicht_aktiv".to_string(),
            aliases: vec![],
        }])
        .unwrap_err();
    assert!(matches!(
        err,
        handos_core::HandosError::UnknownParameter { .. }
    ));

    let dir = TempDir::new().unwrap();
    let mgr = BackupManager::new(dir.path()).unwrap();
    let empty_trc = FswPswFile::new();
    assert!(mgr
        .save_backup("WBAVA31080NL54321", "FRM", &empty_trc)
        .is_err());
}

#[test]
fn discovers_reachable_mhd_endpoints_in_parallel() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let active_addr = listener.local_addr().unwrap().to_string();
    let dead_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let dead_addr = dead_listener.local_addr().unwrap().to_string();
    drop(dead_listener);

    let candidates = vec![dead_addr.clone(), active_addr.clone(), active_addr.clone()];
    let found =
        handos_core::discover_mhd_endpoints(std::time::Duration::from_millis(300), &candidates);
    assert!(found.contains(&active_addr));
    assert!(!found.contains(&dead_addr));
    assert_eq!(found.iter().filter(|a| *a == &active_addr).count(), 1);

    let json =
        handos_core::ffi::discover_mhd_endpoints_json(&format!("{dead_addr},{active_addr}"), 300);
    assert!(json.contains("\"ok\":true"));
    assert!(json.contains(&active_addr));
}

#[test]
fn kdcan_fd_endpoint_rejects_invalid_descriptors() {
    let dir = TempDir::new().unwrap();
    let dir_str = dir.path().to_str().unwrap();

    let bad = handos_core::ffi::scan_vehicle_json("kdcan-fd://notanint", dir_str);
    assert!(bad.contains("\"ok\":false"));
    assert!(bad.contains("invalid USB file descriptor"));

    let neg = handos_core::ffi::scan_vehicle_json("kdcan-fd://-1?baud=115200", dir_str);
    assert!(neg.contains("\"ok\":false"));
    assert!(neg.contains("negative USB file descriptor"));
}

#[test]
fn ffi_session_pool_reuses_connection_and_disconnects() {
    use handos_core::{DiagnosticFrame, PayloadType};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let accept_count = Arc::new(AtomicUsize::new(0));
    let accept_count_bg = Arc::clone(&accept_count);

    let handle = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            accept_count_bg.fetch_add(1, Ordering::SeqCst);
            for _ in 0..2 {
                let Ok(_req) = DiagnosticFrame::read_from(&mut stream) else {
                    break;
                };
                let sample = serde_json::json!({
                    "timestamp_ms": 1234,
                    "battery_voltage": 12.6,
                    "rpm": 0,
                    "coolant_temp_c": 45.0,
                    "oil_temp_c": 42.0,
                    "boost_kpa": 100.0,
                    "intake_temp_c": 22.0,
                    "vehicle_speed_kmh": 0.0
                });
                let mut payload = vec![0x62];
                payload.extend_from_slice(&serde_json::to_vec(&sample).unwrap());
                let resp = DiagnosticFrame {
                    payload_type: PayloadType::Diagnostic,
                    source: 0xF4,
                    target: 0xF1,
                    payload,
                };
                resp.write_to(&mut stream).unwrap();
            }
        }
    });

    let dir = TempDir::new().unwrap();
    let dir_str = dir.path().to_str().unwrap();

    let r1 = handos_core::ffi::read_telemetry_json(&addr, dir_str);
    let r2 = handos_core::ffi::read_telemetry_json(&addr, dir_str);
    assert!(r1.contains("\"ok\":true"), "r1={r1}");
    assert!(r2.contains("\"ok\":true"), "r2={r2}");
    assert_eq!(accept_count.load(Ordering::SeqCst), 1);

    let disc = handos_core::ffi::disconnect_session_json();
    assert!(disc.contains("\"data\":true"));
    let disc2 = handos_core::ffi::disconnect_session_json();
    assert!(disc2.contains("\"data\":false"));

    handle.join().unwrap();
}

#[test]
fn isotp_single_and_multi_frame_roundtrip() {
    use handos_core::{FlowStatus, IsoTpCodec};

    let short = b"PING";
    let sf = IsoTpCodec::segment(short).unwrap();
    assert_eq!(sf.len(), 1);
    assert_eq!(IsoTpCodec::reassemble(&sf).unwrap(), short);

    // 140 bytes requires FF + >16 CFs, exercising sequence number wraparound (15 -> 0)
    let long: Vec<u8> = (0..140u8).collect();
    let frames = IsoTpCodec::segment(&long).unwrap();
    assert!(frames.len() > 17);
    assert_eq!(IsoTpCodec::reassemble(&frames).unwrap(), long);

    let fc = IsoTpCodec::flow_control(FlowStatus::ContinueToSend, 8, 10);
    assert_eq!(&fc[..3], &[0x30, 8, 10]);

    let mut bad_frames = frames.clone();
    bad_frames[2][0] = 0x2F;
    assert!(IsoTpCodec::reassemble(&bad_frames).is_err());
}

#[test]
fn kline_fast_init_and_five_baud_handshake() {
    use handos_core::{KlineInit, KwpPacket};

    let req = KlineInit::fast_init_request(0x12).unwrap();
    let decoded_req = KwpPacket::decode(&req).unwrap();
    assert_eq!(decoded_req.target, 0x12);
    assert_eq!(decoded_req.payload, vec![0x81]);

    let resp = KwpPacket::new(0xF4, vec![0xC1, 0xEA, 0x8F])
        .encode()
        .unwrap();
    let (kb1, kb2) = KlineInit::validate_fast_init_response(&resp).unwrap();
    assert_eq!((kb1, kb2), (0xEA, 0x8F));
    assert_eq!(KlineInit::five_baud_ack_byte(0x8F), 0x70);
}

#[test]
fn blocks_coding_when_engine_running_or_cross_ecu_restore() {
    use handos_core::{
        DiagnosticFrame, EcuInfo, HandosError, HandosSession, PayloadType, PresetChange, Transport,
        VehicleInfo,
    };
    use std::collections::VecDeque;

    struct MockTransport {
        responses: VecDeque<DiagnosticFrame>,
    }

    impl Transport for MockTransport {
        fn exchange(&mut self, _request: &DiagnosticFrame) -> handos_core::Result<DiagnosticFrame> {
            self.responses
                .pop_front()
                .ok_or_else(|| HandosError::Protocol("no mock response".to_string()))
        }
        fn endpoint(&self) -> &str {
            "mock://ecu"
        }
    }

    let vehicle = VehicleInfo {
        vin: "WBAVA31080NL54321".to_string(),
        chassis: handos_core::Chassis::E90,
        battery_voltage: 13.8,
        ecus: vec![EcuInfo {
            address: 0x72,
            name: "FRM".to_string(),
            description: "Footwell Module".to_string(),
            coding_index: "FRM2_E89".to_string(),
        }],
    };
    let mut scan_payload = vec![0x41];
    scan_payload.extend_from_slice(&serde_json::to_vec(&vehicle).unwrap());

    let running_sample = serde_json::json!({
        "timestamp_ms": 1,
        "battery_voltage": 13.8,
        "rpm": 850,
        "coolant_temp_c": 85.0,
        "oil_temp_c": 90.0,
        "boost_kpa": 100.0,
        "intake_temp_c": 25.0,
        "vehicle_speed_kmh": 0.0
    });
    let mut telem_payload = vec![0x62];
    telem_payload.extend_from_slice(&serde_json::to_vec(&running_sample).unwrap());

    let transport = MockTransport {
        responses: VecDeque::from([
            DiagnosticFrame::new(PayloadType::AdapterControl, 0xF4, 0xF1, scan_payload),
            DiagnosticFrame::new(PayloadType::Diagnostic, 0xF4, 0xF1, telem_payload),
        ]),
    };
    let dir = TempDir::new().unwrap();
    let backups = BackupManager::new(dir.path()).unwrap();
    let mut session = HandosSession::new(transport, backups);

    let err = session
        .apply_changes_safely(
            &vehicle.vin,
            &vehicle.ecus[0],
            &[PresetChange {
                parameter: "SIDEMARKER_US".to_string(),
                value: "aktiv".to_string(),
                off_value: "nicht_aktiv".to_string(),
                aliases: vec![],
            }],
        )
        .unwrap_err();
    assert!(matches!(err, HandosError::UnsafeVehicleState { .. }));
}

#[test]
fn idrive_deck_catalog_and_selection_validation() {
    use handos_core::{idrive_deck_catalog, validate_app_selection};

    let catalog = idrive_deck_catalog();
    assert!(catalog.len() >= 12);
    assert!(catalog.iter().any(|a| a.id == "boostdeck"));
    assert!(catalog.iter().any(|a| a.id == "mhd_suite"));
    assert!(catalog.iter().any(|a| a.id == "bootmod3_suite"));
    assert!(catalog.iter().any(|a| a.id == "mg_flasher"));
    assert!(catalog
        .iter()
        .any(|a| a.id == "launchdeck" && a.connector_id == Some(120)));

    // Empty selection rejected
    assert!(validate_app_selection(&[]).is_err());

    // Multiple tuning suites rejected
    let multi_tune = vec![
        "boostdeck".to_string(),
        "mhd_suite".to_string(),
        "bootmod3_suite".to_string(),
    ];
    assert!(validate_app_selection(&multi_tune).is_err());

    // Valid selection with one tuning suite passes
    let valid = vec![
        "boostdeck".to_string(),
        "shiftdeck".to_string(),
        "mhd_suite".to_string(),
    ];
    let selected = validate_app_selection(&valid).unwrap();
    assert_eq!(selected.len(), 3);
}

#[test]
fn nbt_ssh_probe_detects_banner_and_closed_port() {
    use handos_core::{check_nbt_ssh_status, SshEnablementState};
    use std::io::Write;
    use std::net::TcpListener;
    use std::time::Duration;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let _ = stream.write_all(b"SSH-2.0-OpenSSH_7.9\r\n");
        }
    });

    let status = check_nbt_ssh_status(&addr.to_string(), Duration::from_secs(2));
    handle.join().unwrap();
    assert!(status.port_open);
    assert_eq!(status.state, SshEnablementState::OpenVerified);
    assert_eq!(status.ssh_banner.as_deref(), Some("SSH-2.0-OpenSSH_7.9"));

    let closed = check_nbt_ssh_status("127.0.0.1:1", Duration::from_millis(300));
    assert!(!closed.port_open);
    assert_eq!(closed.state, SshEnablementState::Locked);
}

#[test]
fn nbt_apps_always_create_pre_session_backup_and_stage_commands() {
    use handos_core::{
        list_nbt_session_backups, load_nbt_session_backup, prepare_nbt_app_install,
        prepare_nbt_app_uninstall, DisplayResolution, HeadUnitTarget,
    };

    let dir = TempDir::new().unwrap();
    let apps = vec!["boostdeck".to_string(), "mhd_suite".to_string()];

    let install_report = prepare_nbt_app_install(
        dir.path(),
        "WBA3A5C50DF123456",
        "169.254.199.99",
        HeadUnitTarget::NbtEvoFullscreen,
        DisplayResolution::R1280x480,
        Some("NBTevo_N18032I"),
        &apps,
        true,
        Some(&MockSsh { open: true }),
    )
    .unwrap();

    assert!(install_report.ready_for_remote_deploy);
    assert_eq!(install_report.operation, "install");
    assert!(std::path::Path::new(&install_report.session_backup.local_snapshot_path).exists());
    assert!(install_report
        .staged_commands
        .iter()
        .any(|c| c.contains("on -f hu-omap")));

    let uninstall_report = prepare_nbt_app_uninstall(
        dir.path(),
        "WBA3A5C50DF123456",
        "169.254.199.99",
        HeadUnitTarget::NbtEvoFullscreen,
        DisplayResolution::R1280x480,
        Some("NBTevo_N18032I"),
        &["boostdeck".to_string()],
        false,
        Some(&MockSsh { open: true }),
    )
    .unwrap();
    assert_eq!(uninstall_report.operation, "uninstall");

    let saved = list_nbt_session_backups(dir.path(), "WBA3A5C50DF123456").unwrap();
    assert_eq!(saved.len(), 2);
    let loaded = load_nbt_session_backup(&saved[0].local_snapshot_path).unwrap();
    assert_eq!(loaded.vin, "WBA3A5C50DF123456");
}

#[test]
fn nbt_apps_ffi_json_endpoints_work() {
    use handos_core::ffi::{
        list_idrive_deck_apps_json, list_nbt_session_backups_json, prepare_nbt_app_install_json,
        start_nbt_session_backup_json,
    };

    let dir = TempDir::new().unwrap();
    let dir_str = dir.path().to_string_lossy().to_string();

    let catalog_raw = list_idrive_deck_apps_json();
    let catalog_val: serde_json::Value = serde_json::from_str(&catalog_raw).unwrap();
    assert_eq!(catalog_val["ok"], true);
    assert!(catalog_val["data"].as_array().unwrap().len() >= 12);

    let session_raw = start_nbt_session_backup_json(
        "",
        "WBA8E9C50GK000001",
        "169.254.199.99",
        "nbt_evo_fullscreen",
        "NBTevo_Y21432J",
        &dir_str,
    );
    let session_val: serde_json::Value = serde_json::from_str(&session_raw).unwrap();
    assert_eq!(session_val["ok"], true);

    let install_raw = prepare_nbt_app_install_json(
        "WBA8E9C50GK000001",
        "169.254.199.99",
        "nbt_evo_fullscreen",
        "1280x480",
        "NBTevo_Y21432J",
        "boostdeck,shiftdeck",
        true,
        &dir_str,
    );
    let install_val: serde_json::Value = serde_json::from_str(&install_raw).unwrap();
    assert_eq!(install_val["ok"], true);

    let list_raw = list_nbt_session_backups_json("WBA8E9C50GK000001", &dir_str);
    let list_val: serde_json::Value = serde_json::from_str(&list_raw).unwrap();
    assert_eq!(list_val["ok"], true);
    assert_eq!(list_val["data"].as_array().unwrap().len(), 2);
}

struct MockQnxSsh {
    files: std::collections::HashMap<String, Vec<u8>>,
    existing_plugins: std::collections::HashSet<String>,
    commands: Vec<String>,
    corrupt_readback: bool,
}

impl MockQnxSsh {
    fn new() -> Self {
        Self {
            files: std::collections::HashMap::new(),
            existing_plugins: std::collections::HashSet::new(),
            commands: Vec::new(),
            corrupt_readback: false,
        }
    }
}

impl handos_core::QnxDeployTransport for MockQnxSsh {
    fn fingerprint_sha256(&self) -> &str {
        "SHA256:mockfingerprint1234"
    }

    fn exec_command(
        &mut self,
        command: &str,
        stdin: Option<&[u8]>,
    ) -> handos_core::Result<(i32, Vec<u8>, Vec<u8>)> {
        let normalized = command.replace("'\\''", "'");
        let command = normalized.as_str();
        self.commands.push(command.to_string());
        if command == "uname -a" {
            return Ok((0, b"QNX hu-jacinto 6.5.0 armle\n".to_vec(), Vec::new()));
        }
        if command == "cat /etc/nbt_version.txt" {
            return Ok((0, b"NBTevo_N18032I\n".to_vec(), Vec::new()));
        }
        if command.contains("ls -1") {
            let out = self
                .existing_plugins
                .iter()
                .cloned()
                .collect::<Vec<_>>()
                .join("\n");
            return Ok((0, out.into_bytes(), Vec::new()));
        }
        if command.contains("cat > ") {
            let path = command
                .split("cat > '")
                .nth(1)
                .and_then(|s| s.split('\'').next())
                .unwrap_or("");
            self.files
                .insert(path.to_string(), stdin.unwrap_or(&[]).to_vec());
            return Ok((0, Vec::new(), Vec::new()));
        }
        if command.contains("cat '") {
            let path = command
                .split("cat '")
                .nth(1)
                .and_then(|s| s.split('\'').next())
                .unwrap_or("");
            let mut data = self.files.get(path).cloned().unwrap_or_default();
            if self.corrupt_readback && !data.is_empty() {
                data[0] ^= 0xFF;
            }
            return Ok((0, data, Vec::new()));
        }
        if command.contains("if [ -d '/var/opt/hmi/data/ID5/Plugins/") {
            let folder = command
                .split("/var/opt/hmi/data/ID5/Plugins/")
                .nth(1)
                .and_then(|s| s.split('\'').next())
                .unwrap_or("");
            if self.existing_plugins.remove(folder) {
                return Ok((0, b"MOVED\n".to_vec(), Vec::new()));
            }
            return Ok((0, Vec::new(), Vec::new()));
        }
        Ok((0, Vec::new(), Vec::new()))
    }
}

fn create_test_zip(path: &std::path::Path, entries: &[(&str, &[u8])]) {
    use std::io::Write;
    let file = std::fs::File::create(path).unwrap();
    let mut writer = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default();
    for (name, content) in entries {
        writer.start_file(*name, options).unwrap();
        writer.write_all(content).unwrap();
    }
    writer.finish().unwrap();
}

#[test]
fn live_nbt_deploy_custom_app_and_uninstall_work_with_backup_and_sha256() {
    use handos_core::{
        deploy_custom_nbt_app_live, deploy_idrive_deck_apps_live, inspect_head_unit,
        uninstall_nbt_apps_live, upload_and_verify, HeadUnitTarget,
    };

    let dir = TempDir::new().unwrap();
    let cache_dir = dir.path().join("cache");
    std::fs::create_dir_all(&cache_dir).unwrap();

    // Seed cached warmdeck.zip with an ELF binary and config
    let elf_bytes = b"\x7fELF\x01\x01\x01\x00mock_arm_binary";
    create_test_zip(
        &cache_dir.join("warmdeck.zip"),
        &[
            ("WarmDeck/warmdeck", elf_bytes),
            ("WarmDeck/manifest.json", b"{\"name\":\"WarmDeck\"}"),
        ],
    );

    let mut ssh = MockQnxSsh::new();
    ssh.existing_plugins.insert("WarmDeck".to_string());
    ssh.existing_plugins.insert("MyCustomApp".to_string());

    let inspection = inspect_head_unit(&mut ssh).unwrap();
    assert!(inspection.split_node_omap);
    assert_eq!(inspection.firmware.as_deref(), Some("NBTevo_N18032I"));

    // Deploy iDriveDeck WarmDeck
    let report = deploy_idrive_deck_apps_live(
        &mut ssh,
        dir.path(),
        &cache_dir,
        "WBA3A5C50DF123456",
        "169.254.199.99",
        HeadUnitTarget::NbtEvoFullscreen,
        Some("NBTevo_N18032I"),
        &["warmdeck".to_string()],
        true,
    )
    .unwrap();
    assert_eq!(report.backed_up_plugins, vec!["WarmDeck".to_string()]);
    assert_eq!(report.uploaded_files.len(), 2);
    assert!(ssh.commands.iter().any(|c| c.contains("chmod +x")));
    assert!(std::path::Path::new(&report.session_backup.local_snapshot_path).exists());

    // Deploy user's custom developer app ZIP
    let custom_zip = dir.path().join("my_custom_app.zip");
    create_test_zip(
        &custom_zip,
        &[
            ("app_entry.sh", b"#!/bin/sh\necho hello\n"),
            ("ui.json", b"{\"title\":\"MyApp\"}"),
        ],
    );
    let custom_report = deploy_custom_nbt_app_live(
        &mut ssh,
        dir.path(),
        &cache_dir,
        "WBA3A5C50DF123456",
        "169.254.199.99",
        "MyCustomApp",
        &custom_zip,
        Some("NBTevo_N18032I"),
        true,
    )
    .unwrap();
    assert_eq!(custom_report.operation, "custom_app_install");
    assert_eq!(
        custom_report.backed_up_plugins,
        vec!["MyCustomApp".to_string()]
    );
    assert!(custom_report
        .uploaded_files
        .contains(&"/var/opt/hmi/data/ID5/Plugins/MyCustomApp/app_entry.sh".to_string()));

    // Uninstall MyCustomApp
    ssh.existing_plugins.insert("MyCustomApp".to_string());
    let uninstall_report = uninstall_nbt_apps_live(
        &mut ssh,
        dir.path(),
        "WBA3A5C50DF123456",
        "169.254.199.99",
        HeadUnitTarget::NbtEvoFullscreen,
        Some("NBTevo_N18032I"),
        &["MyCustomApp".to_string()],
        true,
    )
    .unwrap();
    assert_eq!(
        uninstall_report.removed_plugins,
        vec!["MyCustomApp".to_string()]
    );

    // SHA-256 readback mismatch must fail
    ssh.corrupt_readback = true;
    let err = upload_and_verify(
        &mut ssh,
        true,
        b"payload",
        "/var/opt/hmi/data/ID5/Plugins/Test/bin",
        false,
    )
    .unwrap_err();
    assert!(err.to_string().contains("SHA-256 readback mismatch"));

    // Path outside /var/opt/hmi/data/ID5/ or with '..' must be rejected
    let path_err =
        upload_and_verify(&mut ssh, true, b"x", "/opt/hmi/ID5/lib/evil.so", false).unwrap_err();
    assert!(path_err
        .to_string()
        .contains("refusing remote write outside"));

    let trav_err = upload_and_verify(
        &mut ssh,
        true,
        b"x",
        "/var/opt/hmi/data/ID5/Plugins/../../etc/passwd",
        false,
    )
    .unwrap_err();
    assert!(trav_err
        .to_string()
        .contains("refusing remote write outside"));
}

#[test]
fn kdcan_serial_transport_kwp_and_ds2_with_kline_echo_stripping() {
    use handos_core::{
        DiagnosticFrame, Ds2Packet, KdcanFraming, KdcanProtocolMode, KdcanSerialTransport,
        KwpPacket, Transport,
    };
    use std::io::{Read, Write};

    struct MockWire {
        buf: std::collections::VecDeque<u8>,
        kline_echo: bool,
        respond_ds2: bool,
    }

    impl Read for MockWire {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            let n = out.len().min(self.buf.len());
            for slot in out.iter_mut().take(n) {
                *slot = self.buf.pop_front().unwrap();
            }
            Ok(n)
        }
    }

    impl Write for MockWire {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            if self.kline_echo {
                self.buf.extend(data);
            }
            if self.respond_ds2 {
                let req = Ds2Packet::decode(data).unwrap();
                let resp = Ds2Packet::new(req.address, vec![0xA0, 0x01, 0x02])
                    .encode()
                    .unwrap();
                self.buf.extend(resp);
            } else {
                let req = KwpPacket::decode(data).unwrap();
                let resp = KwpPacket {
                    target: req.source,
                    source: req.target,
                    payload: vec![req.payload[0] + 0x40, 0x99],
                }
                .encode()
                .unwrap();
                self.buf.extend(resp);
            }
            Ok(data.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    // 1. D-CAN KWP2000 (no half-duplex echo)
    let mut dcan = KdcanSerialTransport::with_framing(
        MockWire {
            buf: std::collections::VecDeque::new(),
            kline_echo: false,
            respond_ds2: false,
        },
        KdcanProtocolMode::Dcan115200,
        KdcanFraming::Kwp2000,
        "usb://dcan",
    );
    let resp = dcan
        .exchange(&DiagnosticFrame::diagnostic(0x72, vec![0x21, 0x01]))
        .unwrap();
    assert_eq!(resp.source, 0x72);
    assert_eq!(resp.payload, vec![0x61, 0x99]);

    // 2. K-Line DS2 (with half-duplex TX echo stripped automatically)
    let mut kline = KdcanSerialTransport::with_framing(
        MockWire {
            buf: std::collections::VecDeque::new(),
            kline_echo: true,
            respond_ds2: true,
        },
        KdcanProtocolMode::Kline10400,
        KdcanFraming::Ds2,
        "usb://kline",
    );
    let ds2_resp = kline
        .exchange(&DiagnosticFrame::diagnostic(0x00, vec![0x00]))
        .unwrap();
    assert_eq!(ds2_resp.source, 0x00);
    assert_eq!(ds2_resp.payload, vec![0xA0, 0x01, 0x02]);
}

#[test]
fn live_transport_mode_scans_codes_nettodat_and_parses_kwp_dtcs() {
    use handos_core::{
        BackupManager, CodingParamSchema, DiagnosticFrame, EcuCodingSchema, HandosSession,
        PresetChange, Transport, TransportMode,
    };
    use std::collections::BTreeMap;

    struct MockLiveEcuBus {
        nettodat: Vec<u8>,
    }

    impl Transport for MockLiveEcuBus {
        fn exchange(&mut self, request: &DiagnosticFrame) -> handos_core::Result<DiagnosticFrame> {
            let sid = request.payload[0];
            if request.target == 0x72 && sid == 0x1A {
                return Ok(DiagnosticFrame::diagnostic(
                    0xF4,
                    [vec![0x5A], b"FRM2_E89.C08".to_vec()].concat(),
                ));
            }
            if request.target == 0x72 && sid == 0x22 && request.payload == vec![0x22, 0xF1, 0x90] {
                return Ok(DiagnosticFrame::diagnostic(
                    0xF4,
                    [vec![0x62, 0xF1, 0x90], b"WBAVA91070VA99999".to_vec()].concat(),
                ));
            }
            if request.target == 0x72 && sid == 0x22 && request.payload == vec![0x22, 0x10, 0x0A] {
                return Ok(DiagnosticFrame::diagnostic(
                    0xF4,
                    vec![0x62, 0x10, 0x0A, 127],
                ));
            }
            if request.target == 0x72 && sid == 0x21 {
                return Ok(DiagnosticFrame::diagnostic(
                    0xF4,
                    [vec![0x61], self.nettodat.clone()].concat(),
                ));
            }
            if request.target == 0x72 && sid == 0x3B {
                self.nettodat = request.payload[2..].to_vec();
                return Ok(DiagnosticFrame::diagnostic(0xF4, vec![0x7B, 0x01]));
            }
            if request.target == 0x72 && sid == 0x18 {
                return Ok(DiagnosticFrame::diagnostic(
                    0xF4,
                    vec![0x58, 0x01, 0x9C, 0xBC, 0x20],
                ));
            }
            Ok(DiagnosticFrame::diagnostic(0xF4, vec![0x7F, sid, 0x11]))
        }

        fn endpoint(&self) -> &str {
            "mock-live-bus"
        }
    }

    let dir = TempDir::new().unwrap();
    let backups = BackupManager::new(dir.path()).unwrap();
    let bus = MockLiveEcuBus {
        nettodat: vec![0xAA, 0x00],
    };
    let mut session = HandosSession::with_mode(bus, backups, TransportMode::LiveKwpDcan);

    let mut vals = BTreeMap::new();
    vals.insert("nicht_aktiv".to_string(), 0u8);
    vals.insert("aktiv".to_string(), 1u8);
    session.schema_registry_mut().add_schema(EcuCodingSchema {
        ecu_name: "FRM".to_string(),
        coding_index_prefix: "FRM2_E89".to_string(),
        params: vec![CodingParamSchema {
            parameter: "SIDEMARKER_US_MIT_FRA_V".to_string(),
            block_id: 0x0000,
            byte_offset: 1,
            bitmask: 0x01,
            values: vals,
        }],
    });

    let info = session.scan_vehicle().unwrap();
    assert_eq!(info.vin, "WBAVA91070VA99999");
    assert!((info.battery_voltage - 12.7).abs() < 0.01);
    let frm = info.ecus.iter().find(|e| e.name == "FRM").unwrap().clone();

    let report = session
        .apply_changes_safely(
            &info.vin,
            &frm,
            &[PresetChange {
                parameter: "SIDEMARKER_US_MIT_FRA_V".to_string(),
                value: "aktiv".to_string(),
                off_value: "nicht_aktiv".to_string(),
                aliases: vec![],
            }],
        )
        .unwrap();
    assert!(report.verified);
    assert_eq!(report.applied_diffs[0].new_value, "aktiv");

    let dtcs = session.read_dtcs(&frm).unwrap();
    assert_eq!(dtcs.len(), 1);
    assert_eq!(dtcs[0].code, "9CBC");
    assert!(dtcs[0].active);
}

#[test]
fn qnx_head_unit_ssh_client_backs_up_and_uploads_verified_file() {
    use handos_core::{HeadUnitSshClient, QnxDeployTransport, QnxHeadUnitSshClient};
    use std::collections::HashMap;

    struct MockQnxSsh {
        files: HashMap<String, Vec<u8>>,
    }

    impl QnxDeployTransport for MockQnxSsh {
        fn fingerprint_sha256(&self) -> &str {
            "SHA256:mock"
        }

        fn exec_command(
            &mut self,
            command: &str,
            stdin: Option<&[u8]>,
        ) -> handos_core::Result<(i32, Vec<u8>, Vec<u8>)> {
            if command.contains("cat -- '/var/opt/sys/persistence/aa_config.json'") {
                let data = self
                    .files
                    .get("/var/opt/sys/persistence/aa_config.json")
                    .cloned()
                    .unwrap_or_default();
                return Ok((0, data, vec![]));
            }
            if let Some(bytes) = stdin {
                if let Some(target) = command
                    .split("cat > '")
                    .nth(1)
                    .and_then(|s| s.split('\'').next())
                {
                    self.files.insert(target.to_string(), bytes.to_vec());
                }
                return Ok((0, vec![], vec![]));
            }
            if command.contains("cat ") {
                if let Some(target) = command.split('\'').find(|s| s.starts_with("/var/opt/")) {
                    if let Some(bytes) = self.files.get(target) {
                        return Ok((0, bytes.clone(), vec![]));
                    }
                }
            }
            if command.contains("sha256") || command.contains("openssl dgst") {
                if let Some(target) = command
                    .split('\'')
                    .find(|s| s.starts_with("/var/opt/hmi/data/ID5/"))
                {
                    if let Some(bytes) = self.files.get(target) {
                        use sha2::{Digest, Sha256};
                        let hex = format!("{:x}", Sha256::digest(bytes));
                        return Ok((0, format!("{hex}  {target}\n").into_bytes(), vec![]));
                    }
                }
            }
            Ok((0, vec![], vec![]))
        }
    }

    let dir = TempDir::new().unwrap();
    let local_bin = dir.path().join("aa_daemon");
    std::fs::write(&local_bin, b"qnx-binary-payload").unwrap();

    let mut files = HashMap::new();
    files.insert(
        "/var/opt/sys/persistence/aa_config.json".to_string(),
        br#"{"enabled":true}"#.to_vec(),
    );
    let mut client = QnxHeadUnitSshClient::new(MockQnxSsh { files });

    let backup_dir = dir.path().join("remote_bak");
    client
        .backup_remote_file("/var/opt/sys/persistence/aa_config.json", &backup_dir)
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(backup_dir.join("aa_config.json")).unwrap(),
        r#"{"enabled":true}"#
    );

    client
        .upload_file(&local_bin, "/var/opt/hmi/data/ID5/Plugins/AA/aa_daemon")
        .unwrap();
}

#[test]
fn live_enet_reads_uds_dtcs_and_rejects_simulator_only_features() {
    use handos_core::{
        BackupManager, DiagnosticFrame, EcuInfo, HandosSession, Transport, TransportMode,
    };

    struct UdsBus;
    impl Transport for UdsBus {
        fn exchange(&mut self, req: &DiagnosticFrame) -> handos_core::Result<DiagnosticFrame> {
            if req.payload == vec![0x10, 0x03] {
                return Ok(DiagnosticFrame::diagnostic(0xF4, vec![0x50, 0x03]));
            }
            if req.payload == vec![0x14, 0xFF, 0xFF, 0xFF] {
                return Ok(DiagnosticFrame::diagnostic(0xF4, vec![0x54]));
            }
            assert_eq!(req.payload, vec![0x19, 0x02, 0x0D]);
            // 59 02 <mask> + one DTC (930601, status 0x09)
            Ok(DiagnosticFrame::diagnostic(
                0xF4,
                vec![0x59, 0x02, 0xFF, 0x93, 0x06, 0x01, 0x09],
            ))
        }
        fn endpoint(&self) -> &str {
            "mock-uds"
        }
    }

    let dir = TempDir::new().unwrap();
    let backups = BackupManager::new(dir.path()).unwrap();
    let mut s = HandosSession::with_mode(UdsBus, backups, TransportMode::LiveEnet);
    let ecu = EcuInfo {
        address: 0x12,
        name: "DME".to_string(),
        description: String::new(),
        coding_index: String::new(),
    };
    let dtcs = s.read_dtcs(&ecu).unwrap();
    assert_eq!(dtcs.len(), 1);
    assert_eq!(dtcs[0].code, "930601");
    assert!(dtcs[0].active);
    s.clear_dtcs(&ecu).unwrap();
    assert!(s.read_live_telemetry().is_err());
}

#[test]
fn live_enet_reads_svk_cafd_safely_and_refuses_kwp_coding() {
    use handos_core::{
        BackupManager, DiagnosticFrame, EcuInfo, HandosSession, Transport, TransportMode,
    };

    struct SvkBus;
    impl Transport for SvkBus {
        fn exchange(&mut self, req: &DiagnosticFrame) -> handos_core::Result<DiagnosticFrame> {
            // Never allow KWP 0x21 / 0x3B on LiveEnet
            assert_ne!(req.payload[0], 0x21);
            assert_ne!(req.payload[0], 0x3B);
            assert_ne!(req.payload[0], 0x2E);
            // UDS 0x22 0xF1 0x01 (SVK) with a CAFD entry: 05 00 00 07 94 011 046 002
            if req.payload == vec![0x22, 0xF1, 0x01] {
                return Ok(DiagnosticFrame::diagnostic(
                    0xF4,
                    vec![
                        0x62, 0xF1, 0x01, 0x01, 0x05, 0x00, 0x00, 0x07, 0x94, 0x11, 0x46, 0x02,
                    ],
                ));
            }
            Ok(DiagnosticFrame::diagnostic(0xF4, vec![0x7F, req.payload[0], 0x31]))
        }
        fn endpoint(&self) -> &str {
            "mock-svk"
        }
    }

    let dir = TempDir::new().unwrap();
    let backups = BackupManager::new(dir.path()).unwrap();
    let mut s = HandosSession::with_mode(SvkBus, backups, TransportMode::LiveEnet);
    let ecu = EcuInfo {
        address: 0x40,
        name: "FEM_BODY".to_string(),
        description: String::new(),
        coding_index: "FEM_BODY_LIVE".to_string(),
    };
    let fw = s.read_ecu_firmware(&ecu).unwrap();
    assert!(fw.contains("CAFD_00000794_017_070_002"), "fw={fw}");

    let err = s.read_ecu_coding(&ecu).unwrap_err().to_string();
    assert!(err.contains("CAFD_00000794_017_070_002"), "err={err}");
}

#[test]
fn scan_vehicle_returns_connection_error_when_socket_breaks() {
    use handos_core::{BackupManager, DiagnosticFrame, HandosError, HandosSession, Transport, TransportMode};

    struct DeadBus;
    impl Transport for DeadBus {
        fn exchange(&mut self, _req: &DiagnosticFrame) -> handos_core::Result<DiagnosticFrame> {
            Err(HandosError::Io(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "Broken pipe",
            )))
        }
        fn endpoint(&self) -> &str {
            "192.168.4.1:6801"
        }
    }

    let dir = TempDir::new().unwrap();
    let backups = BackupManager::new(dir.path()).unwrap();
    let mut s = HandosSession::with_mode(DeadBus, backups, TransportMode::LiveEnet);
    assert!(matches!(s.scan_vehicle(), Err(HandosError::Connection { .. })));
}
