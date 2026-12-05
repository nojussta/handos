use handos_core::{
    builtin_presets, BackupManager, HandosSession, MhdWifiTransport, DEFAULT_MHD_WIFI_HOST,
    DEFAULT_MHD_WIFI_PORT, TransportMode,
};
use std::env;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::process;
use std::time::Duration;

fn main() {
    let args: Vec<String> = env::args().collect();
    let mut host = format!("{DEFAULT_MHD_WIFI_HOST}:{DEFAULT_MHD_WIFI_PORT}");
    let mut backup_dir = "backups".to_string();
    let mut positional = Vec::new();

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--host" if i + 1 < args.len() => {
                host = args[i + 1].clone();
                i += 2;
            }
            "--backups" if i + 1 < args.len() => {
                backup_dir = args[i + 1].clone();
                i += 2;
            }
            other => {
                positional.push(other.to_string());
                i += 1;
            }
        }
    }

    if positional.is_empty() {
        print_usage();
        return;
    }

    if positional[0] == "presets" {
        for p in builtin_presets() {
            println!(
                "{} [{} -> {}]: {}",
                p.id,
                p.platform_families.join(","),
                p.target_ecu,
                p.title
            );
        }
        return;
    }

    if positional[0] == "probe" {
        probe(&host);
        return;
    }

    let transport = MhdWifiTransport::connect(&host, Duration::from_secs(5)).unwrap_or_else(|e| {
        eprintln!("Connection error: {e}");
        process::exit(1);
    });
    let backups = BackupManager::new(&backup_dir).unwrap_or_else(|e| {
        eprintln!("Backup dir error: {e}");
        process::exit(1);
    });
    let mode = if handos_core::endpoint_uses_hsfz(&host) {
        TransportMode::LiveEnet
    } else {
        TransportMode::Simulator
    };
    let mut session = HandosSession::with_mode(transport, backups, mode);

    match positional[0].as_str() {
        "scan" => {
            let info = session.scan_vehicle().unwrap_or_else(fail);
            println!(
                "VIN: {} | Chassis: {} | Battery: {:.2}V",
                info.vin, info.chassis, info.battery_voltage
            );
            for ecu in &info.ecus {
                println!(
                    "  [0x{:02X}] {:<6} ({}) - {}",
                    ecu.address, ecu.name, ecu.coding_index, ecu.description
                );
            }
        }
        "apply-preset" => {
            let id = positional.get(1).unwrap_or_else(|| {
                eprintln!("Missing preset id. Run `handos-cli presets` to list.");
                process::exit(1);
            });
            let preset = builtin_presets()
                .into_iter()
                .find(|p| &p.id == id)
                .unwrap_or_else(|| {
                    eprintln!("Unknown preset '{id}'");
                    process::exit(1);
                });
            let report = session.apply_preset_safely(&preset).unwrap_or_else(fail);
            println!(
                "Coded {} (verified={}) | Backup saved: {}",
                report.ecu, report.verified, report.backup_path
            );
            for diff in &report.applied_diffs {
                println!(
                    "  {}: {} -> {}",
                    diff.parameter, diff.old_value, diff.new_value
                );
            }
        }
        "dtc-read" => {
            let info = session.scan_vehicle().unwrap_or_else(fail);
            for ecu in &info.ecus {
                let dtcs = session.read_dtcs(ecu).unwrap_or_else(fail);
                if dtcs.is_empty() {
                    println!("{}: No fault codes", ecu.name);
                } else {
                    for d in dtcs {
                        println!(
                            "{} [{}] (active={}): {}",
                            d.ecu, d.code, d.active, d.description
                        );
                    }
                }
            }
        }
        "dtc-clear" => {
            let info = session.scan_vehicle().unwrap_or_else(fail);
            for ecu in &info.ecus {
                session.clear_dtcs(ecu).unwrap_or_else(fail);
                println!("Cleared fault memory on {}", ecu.name);
            }
        }
        _ => print_usage(),
    }
}

fn fail<T, E: std::fmt::Display>(err: E) -> T {
    eprintln!("Error: {err}");
    process::exit(1);
}

fn print_usage() {
    println!(
        "handos-cli [--host 192.168.4.1:6801] [--backups backups] <command>
Commands:
  presets              List built-in coding presets
  scan                 Connect, read VIN, voltage, and reachable ECUs
  apply-preset <id>    Backup, apply preset, and verify ECU coding
  dtc-read             Read fault codes from all ECUs
  dtc-clear            Clear fault codes on all ECUs"
    );
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(" ")
}

/// Raw HSFZ probe: sends UDS/KWP requests to common BMW ECU addresses and prints every byte
/// the adapter returns, so the real wire behaviour can be inspected without the app.
fn probe(host: &str) {
    let addr = host.parse().unwrap_or_else(|e| {
        eprintln!("bad --host {host}: {e}");
        process::exit(1);
    });
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).unwrap_or_else(|e| {
        eprintln!("connect {host} failed: {e}");
        process::exit(1);
    });
    s.set_read_timeout(Some(Duration::from_millis(1500))).ok();
    println!("connected to {host}");

    // Anything unsolicited (banner / alive check)?
    let mut buf = [0u8; 512];
    if let Ok(n) = s.read(&mut buf) {
        if n > 0 {
            println!("unsolicited RX: {}", hex(&buf[..n]));
        }
    }

    let targets: [(u8, &str); 8] = [
        (0x12, "DME"),
        (0x10, "ZGW"),
        (0x40, "FEM"),
        (0x60, "KOMBI"),
        (0x63, "HU"),
        (0x78, "IHKA"),
        (0x18, "EGS"),
        (0x29, "DSC"),
    ];
    let requests: [(&str, &[u8]); 3] = [
        ("TesterPresent 3E 00", &[0x3E, 0x00]),
        ("ReadDID VIN 22 F1 90", &[0x22, 0xF1, 0x90]),
        ("KWP ReadEcuId 1A 80", &[0x1A, 0x80]),
    ];
    for (addr, name) in targets {
        for (label, data) in requests {
            let mut frame = Vec::new();
            frame.extend_from_slice(&((2 + data.len()) as u32).to_be_bytes());
            frame.extend_from_slice(&[0x00, 0x01, 0xF4, addr]);
            frame.extend_from_slice(data);
            println!("\n>> {name}@0x{addr:02X} {label}\n   TX {}", hex(&frame));
            if s.write_all(&frame).is_err() {
                println!("   write failed (connection closed?)");
                return;
            }
            let mut got = Vec::new();
            loop {
                match s.read(&mut buf) {
                    Ok(0) => {
                        println!("   connection closed by adapter");
                        return;
                    }
                    Ok(n) => {
                        got.extend_from_slice(&buf[..n]);
                        s.set_read_timeout(Some(Duration::from_millis(400))).ok();
                    }
                    Err(_) => break,
                }
            }
            s.set_read_timeout(Some(Duration::from_millis(1500))).ok();
            if got.is_empty() {
                println!("   RX (nothing within timeout)");
            } else {
                println!("   RX {}", hex(&got));
            }
        }
    }
}
