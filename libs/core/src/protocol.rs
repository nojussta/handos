use crate::error::{HandosError, Result};
use std::io::{Read, Write};

/// Default MHD Universal WiFi adapter address and port.
pub const DEFAULT_MHD_WIFI_HOST: &str = "192.168.4.1";
pub const DEFAULT_MHD_WIFI_PORT: u16 = 6801;

/// Tester (Handos app) diagnostic address.
pub const TESTER_ADDRESS: u8 = 0xF4;
/// Gateway / Adapter broadcast address.
pub const GATEWAY_ADDRESS: u8 = 0x00;

/// Payload types for BMW ENET / MHD WiFi TCP framing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum PayloadType {
    Diagnostic = 0x0001,
    AdapterControl = 0x0002,
    Error = 0x00FF,
}

impl TryFrom<u16> for PayloadType {
    type Error = HandosError;

    fn try_from(value: u16) -> Result<Self> {
        match value {
            0x0001 => Ok(Self::Diagnostic),
            0x0002 => Ok(Self::AdapterControl),
            0x00FF => Ok(Self::Error),
            other => Err(HandosError::Protocol(format!(
                "unknown frame payload type: 0x{other:04X}"
            ))),
        }
    }
}

/// KWP2000 / UDS-style Service IDs used by Handos.
pub mod sid {
    pub const ADAPTER_SCAN: u8 = 0x01;
    pub const START_DIAGNOSTIC_SESSION: u8 = 0x10;
    pub const ECU_RESET: u8 = 0x11;
    pub const READ_ECU_ID: u8 = 0x1A;
    pub const READ_CODING_DATA: u8 = 0x21;
    pub const READ_TELEMETRY: u8 = 0x22;
    pub const SERVICE_ROUTINE: u8 = 0x31;
    pub const WRITE_CODING_DATA: u8 = 0x3B;
    pub const TESTER_PRESENT: u8 = 0x3E;
    pub const READ_DTC: u8 = 0x18;
    pub const CLEAR_DTC: u8 = 0x14;
    pub const NEGATIVE_RESPONSE: u8 = 0x7F;
}

/// Wire frame exchanged over the MHD WiFi TCP bridge.
///
/// Layout:
/// - `4 bytes` big-endian length (`2 + 1 + 1 + payload.len()`)
/// - `2 bytes` big-endian payload type
/// - `1 byte` source address
/// - `1 byte` target address
/// - `N bytes` payload
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticFrame {
    pub payload_type: PayloadType,
    pub source: u8,
    pub target: u8,
    pub payload: Vec<u8>,
}

impl DiagnosticFrame {
    pub fn new(payload_type: PayloadType, source: u8, target: u8, payload: Vec<u8>) -> Self {
        Self {
            payload_type,
            source,
            target,
            payload,
        }
    }

    pub fn diagnostic(target: u8, payload: Vec<u8>) -> Self {
        Self::new(PayloadType::Diagnostic, TESTER_ADDRESS, target, payload)
    }

    pub fn tester_present(target: u8) -> Self {
        Self::diagnostic(target, vec![sid::TESTER_PRESENT, 0x00])
    }

    pub fn adapter_control(payload: Vec<u8>) -> Self {
        Self::new(
            PayloadType::AdapterControl,
            TESTER_ADDRESS,
            GATEWAY_ADDRESS,
            payload,
        )
    }

    pub fn encode(&self) -> Vec<u8> {
        let body_len = (4 + self.payload.len()) as u32;
        let mut buf = Vec::with_capacity(4 + body_len as usize);
        buf.extend_from_slice(&body_len.to_be_bytes());
        buf.extend_from_slice(&(self.payload_type as u16).to_be_bytes());
        buf.push(self.source);
        buf.push(self.target);
        buf.extend_from_slice(&self.payload);
        buf
    }

    pub fn write_to<W: Write>(&self, writer: &mut W) -> Result<()> {
        let encoded = self.encode();
        writer.write_all(&encoded)?;
        writer.flush()?;
        Ok(())
    }

    pub fn read_from<R: Read>(reader: &mut R) -> Result<Self> {
        let mut len_buf = [0u8; 4];
        reader.read_exact(&mut len_buf)?;
        let body_len = u32::from_be_bytes(len_buf) as usize;
        if !(4..=4 * 1024 * 1024).contains(&body_len) {
            return Err(HandosError::Protocol(format!(
                "invalid frame body length: {body_len} (raw header bytes: {})",
                hex_dump(&len_buf)
            )));
        }

        let mut body = vec![0u8; body_len];
        reader.read_exact(&mut body)?;

        let ptype = u16::from_be_bytes([body[0], body[1]]);
        let payload_type = PayloadType::try_from(ptype)?;
        let source = body[2];
        let target = body[3];
        let payload = body[4..].to_vec();

        Ok(Self {
            payload_type,
            source,
            target,
            payload,
        })
    }

    /// Encodes as a BMW HSFZ (ENET) frame: `len(4, = src+tgt+data)`, `control(2)`, `src`, `tgt`, `data`.
    pub fn encode_hsfz(&self) -> Vec<u8> {
        let len = (2 + self.payload.len()) as u32;
        let mut buf = Vec::with_capacity(6 + len as usize);
        buf.extend_from_slice(&len.to_be_bytes());
        buf.extend_from_slice(&(self.payload_type as u16).to_be_bytes());
        buf.push(self.source);
        buf.push(self.target);
        buf.extend_from_slice(&self.payload);
        buf
    }

    /// Reads the next HSFZ diagnostic frame, skipping ack (`0x0002`) / alive-check frames and
    /// turning adapter error frames (`0x0040`..`0x00FF`) into protocol errors.
    pub fn read_hsfz<R: Read>(reader: &mut R) -> Result<Self> {
        loop {
            let mut hdr = [0u8; 6];
            reader.read_exact(&mut hdr)?;
            let len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
            let ctrl = u16::from_be_bytes([hdr[4], hdr[5]]);
            if len > 4 * 1024 * 1024 {
                return Err(HandosError::Protocol(format!(
                    "invalid HSFZ length {len} (header: {})",
                    hex_dump(&hdr)
                )));
            }
            let mut body = vec![0u8; len];
            reader.read_exact(&mut body)?;

            match ctrl {
                0x0001 => {
                    if body.len() < 2 {
                        return Err(HandosError::Protocol(format!(
                            "short HSFZ diagnostic frame: {}",
                            hex_dump(&body)
                        )));
                    }
                    // UDS/KWP "responsePending" (7F <sid> 78): the real answer follows.
                    if body.len() == 5 && body[2] == sid::NEGATIVE_RESPONSE && body[4] == 0x78 {
                        continue;
                    }
                    return Ok(Self {
                        payload_type: PayloadType::Diagnostic,
                        source: body[0],
                        target: body[1],
                        payload: body[2..].to_vec(),
                    });
                }
                // Ack of our request, alive check / status: keep waiting for the real response.
                0x0002 | 0x0011 | 0x0012 | 0x0013 => continue,
                0x0040..=0x00FF => {
                    let meaning = match ctrl {
                        0x0040 => "incorrect tester address",
                        0x0041 => "incorrect control word",
                        0x0042 => "incorrect format",
                        0x00FF => "out of memory",
                        _ => "adapter error",
                    };
                    return Err(HandosError::Protocol(format!(
                        "HSFZ error 0x{ctrl:04X} ({meaning}); data: {}",
                        hex_dump(&body)
                    )));
                }
                other => {
                    return Err(HandosError::Protocol(format!(
                        "unexpected HSFZ control word 0x{other:04X}; data: {}",
                        hex_dump(&body)
                    )));
                }
            }
        }
    }

    /// Checks whether a diagnostic response is a KWP/UDS negative response (`0x7F`).
    pub fn check_positive(&self, ecu_name: &str, expected_sid: u8) -> Result<&[u8]> {
        if self.payload.is_empty() {
            return Err(HandosError::Protocol(format!(
                "empty response from {ecu_name}"
            )));
        }
        if self.payload[0] == sid::NEGATIVE_RESPONSE {
            let nrc = self.payload.get(2).copied().unwrap_or(0x00);
            return Err(HandosError::NegativeResponse {
                ecu: ecu_name.to_string(),
                nrc,
                message: nrc_description(nrc).to_string(),
            });
        }
        let expected_positive = expected_sid.wrapping_add(0x40);
        if self.payload[0] != expected_positive {
            return Err(HandosError::Protocol(format!(
                "unexpected SID 0x{:02X} from {ecu_name} (expected 0x{expected_positive:02X})",
                self.payload[0]
            )));
        }
        Ok(&self.payload[1..])
    }
}

/// Formats bytes as space-separated hex for diagnostics/logging.
pub fn hex_dump(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Computes standard BMW KWP2000/DS2 XOR checksum over a byte slice.
pub fn xor_checksum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |acc, &b| acc ^ b)
}

pub fn nrc_description(nrc: u8) -> &'static str {
    match nrc {
        0x10 => "generalReject",
        0x11 => "serviceNotSupported",
        0x12 => "subFunctionNotSupported",
        0x13 => "incorrectMessageLengthOrInvalidFormat",
        0x22 => "conditionsNotCorrect",
        0x31 => "requestOutOfRange",
        0x33 => "securityAccessDenied",
        0x78 => "requestCorrectlyReceivedResponsePending",
        _ => "unknownNegativeResponse",
    }
}

#[cfg(test)]
mod hsfz_tests {
    use super::*;

    #[test]
    fn hsfz_encode_matches_wire_format() {
        let f = DiagnosticFrame::diagnostic(0x12, vec![0x22, 0xF1, 0x90]);
        assert_eq!(
            f.encode_hsfz(),
            vec![0, 0, 0, 5, 0, 1, 0xF4, 0x12, 0x22, 0xF1, 0x90]
        );
    }

    #[test]
    fn hsfz_read_skips_ack_and_reports_errors() {
        let mut ok: &[u8] = &[0, 0, 0, 4, 0, 2, 0xF4, 0x12, 0x22, 0xF1, 0, 0, 0, 4, 0, 1, 0x12, 0xF4, 0x62, 0x01];
        let r = DiagnosticFrame::read_hsfz(&mut ok).unwrap();
        assert_eq!((r.source, r.target, r.payload), (0x12, 0xF4, vec![0x62, 0x01]));

        let mut err: &[u8] = &[0, 0, 0, 0, 0, 0x42];
        let e = DiagnosticFrame::read_hsfz(&mut err).unwrap_err().to_string();
        assert!(e.contains("incorrect format"), "{e}");
    }

    /// Bytes captured from a real MHD ENET adapter on a 2019 M240i (F22).
    #[test]
    fn hsfz_real_capture_vin_with_ack_and_response_pending() {
        let capture: Vec<u8> = vec![
            0x00, 0x00, 0x00, 0x05, 0x00, 0x02, 0xF4, 0x12, 0x22, 0xF1, 0x90, // ack
            0x00, 0x00, 0x00, 0x05, 0x00, 0x01, 0x12, 0xF4, 0x7F, 0x22, 0x78, // pending
            0x00, 0x00, 0x00, 0x16, 0x00, 0x01, 0x12, 0xF4, 0x62, 0xF1, 0x90, // VIN
            0x57, 0x42, 0x41, 0x32, 0x4A, 0x35, 0x43, 0x30, 0x32, 0x4C, 0x37, 0x45, 0x30, 0x31,
            0x39, 0x31, 0x36,
        ];
        let mut r: &[u8] = &capture;
        let f = DiagnosticFrame::read_hsfz(&mut r).unwrap();
        assert_eq!((f.source, f.target), (0x12, 0xF4));
        assert_eq!(&f.payload[..3], &[0x62, 0xF1, 0x90]);
        assert_eq!(&f.payload[3..], b"WBA2J5C02L7E01916");
    }

    #[test]
    fn hsfz_real_capture_kwp_not_supported_is_negative_response() {
        let capture: Vec<u8> = vec![
            0x00, 0x00, 0x00, 0x04, 0x00, 0x02, 0xF4, 0x12, 0x1A, 0x80, // ack
            0x00, 0x00, 0x00, 0x05, 0x00, 0x01, 0x12, 0xF4, 0x7F, 0x1A, 0x11,
        ];
        let mut r: &[u8] = &capture;
        let f = DiagnosticFrame::read_hsfz(&mut r).unwrap();
        assert!(matches!(
            f.check_positive("DME", sid::READ_ECU_ID),
            Err(HandosError::NegativeResponse { nrc: 0x11, .. })
        ));
    }
}
