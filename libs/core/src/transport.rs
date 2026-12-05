use crate::error::{HandosError, Result};
use crate::kwp_ds2::{Ds2Packet, KwpPacket};
use crate::protocol::{
    DiagnosticFrame, PayloadType, DEFAULT_MHD_WIFI_HOST, DEFAULT_MHD_WIFI_PORT, TESTER_ADDRESS,
};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

/// Supported BMW OBD adapter types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AdapterType {
    MhdWifi,
    KdcanUsb,
}

/// Transport protocol mode for `HandosSession`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransportMode {
    Simulator,
    LiveKwpDcan,
    LiveEnet,
}

/// Probes candidate MHD Universal WiFi adapter endpoints in parallel and returns all reachable ones.
pub fn discover_mhd_endpoints(timeout: Duration, extra_candidates: &[String]) -> Vec<String> {
    let mut candidates = Vec::new();
    for c in extra_candidates {
        let trimmed = c.trim();
        if !trimmed.is_empty() && !candidates.iter().any(|existing| existing == trimmed) {
            candidates.push(trimmed.to_string());
        }
    }
    for default_addr in [
        format!("{DEFAULT_MHD_WIFI_HOST}:{DEFAULT_MHD_WIFI_PORT}"),
        format!("192.168.1.1:{DEFAULT_MHD_WIFI_PORT}"),
    ] {
        if !candidates.iter().any(|existing| existing == &default_addr) {
            candidates.push(default_addr);
        }
    }

    std::thread::scope(|s| {
        let handles: Vec<_> = candidates
            .into_iter()
            .map(|candidate| {
                s.spawn(move || {
                    if MhdWifiTransport::connect(&candidate, timeout).is_ok() {
                        Some(candidate)
                    } else {
                        None
                    }
                })
            })
            .collect();

        handles
            .into_iter()
            .filter_map(|h| h.join().ok().flatten())
            .collect()
    })
}

/// Probes common MHD Universal WiFi adapter endpoints and returns the first reachable one.
pub fn discover_mhd_endpoint(timeout: Duration) -> Option<String> {
    discover_mhd_endpoints(timeout, &[]).into_iter().next()
}

/// Serial baud/bus mode for standard FTDI K+DCAN USB cables.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KdcanProtocolMode {
    /// D-CAN (500 kbps CAN via 115200 baud FTDI) for 2007+ E8x/E9x/E60/E70.
    Dcan115200,
    /// K-Line (10400 baud) for E46 / early E39 / early E90 modules.
    Kline10400,
}

impl KdcanProtocolMode {
    pub fn baud_rate(self) -> u32 {
        match self {
            Self::Dcan115200 => 115_200,
            Self::Kline10400 => 10_400,
        }
    }
}

/// Abstraction over the physical/network link to the BMW vehicle (MHD WiFi, K+DCAN USB, simulator).
pub trait Transport: Send {
    fn exchange(&mut self, request: &DiagnosticFrame) -> Result<DiagnosticFrame>;
    fn endpoint(&self) -> &str;
}

impl Transport for Box<dyn Transport> {
    fn exchange(&mut self, request: &DiagnosticFrame) -> Result<DiagnosticFrame> {
        (**self).exchange(request)
    }

    fn endpoint(&self) -> &str {
        (**self).endpoint()
    }
}

/// Non-owning stream wrapper around a Unix file descriptor (e.g. Android `UsbDeviceConnection.getFileDescriptor()`).
/// Dropping this wrapper does NOT close the underlying descriptor, since Android's `UsbDeviceConnection` owns it.
#[cfg(unix)]
pub struct BorrowedFdStream {
    file: std::mem::ManuallyDrop<std::fs::File>,
}

#[cfg(unix)]
impl BorrowedFdStream {
    /// # Safety
    /// `fd` must be a valid, open file descriptor that outlives this `BorrowedFdStream`.
    pub unsafe fn from_raw_fd(fd: std::os::unix::io::RawFd) -> Self {
        use std::os::unix::io::FromRawFd;
        Self {
            file: std::mem::ManuallyDrop::new(std::fs::File::from_raw_fd(fd)),
        }
    }
}

#[cfg(unix)]
impl Read for BorrowedFdStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        (&*self.file).read(buf)
    }
}

#[cfg(unix)]
impl Write for BorrowedFdStream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        (&*self.file).write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        (&*self.file).flush()
    }
}

/// TCP socket transport for the MHD Universal WiFi adapter (default `192.168.4.1:6801`).
pub struct MhdWifiTransport {
    stream: TcpStream,
    endpoint: String,
    /// `true` = real BMW HSFZ framing (physical adapter); `false` = Handos bridge framing
    /// (simulator / loopback test servers).
    hsfz: bool,
}

/// Loopback endpoints are the Handos simulator / test servers (bridge framing);
/// anything else is a physical adapter speaking HSFZ.
pub fn endpoint_uses_hsfz(address: &str) -> bool {
    address
        .parse::<SocketAddr>()
        .map(|a| !a.ip().is_loopback())
        .unwrap_or_else(|_| !address.starts_with("localhost"))
}

impl MhdWifiTransport {
    pub fn connect_default() -> Result<Self> {
        let addr = format!("{DEFAULT_MHD_WIFI_HOST}:{DEFAULT_MHD_WIFI_PORT}");
        Self::connect(&addr, Duration::from_secs(5))
    }

    pub fn connect(address: &str, timeout: Duration) -> Result<Self> {
        let sock_addr: SocketAddr = address
            .to_socket_addrs()
            .map_err(|e| HandosError::Connection {
                address: address.to_string(),
                reason: e.to_string(),
            })?
            .next()
            .ok_or_else(|| HandosError::Connection {
                address: address.to_string(),
                reason: "could not resolve address".to_string(),
            })?;

        let stream = TcpStream::connect_timeout(&sock_addr, timeout).map_err(|e| {
            HandosError::Connection {
                address: address.to_string(),
                reason: e.to_string(),
            }
        })?;
        stream.set_read_timeout(Some(timeout))?;
        stream.set_write_timeout(Some(timeout))?;
        stream.set_nodelay(true)?;

        Ok(Self {
            stream,
            endpoint: address.to_string(),
            hsfz: endpoint_uses_hsfz(address),
        })
    }
}

impl Transport for MhdWifiTransport {
    fn exchange(&mut self, request: &DiagnosticFrame) -> Result<DiagnosticFrame> {
        let tx = if self.hsfz {
            request.encode_hsfz()
        } else {
            request.encode()
        };
        self.stream.write_all(&tx)?;
        self.stream.flush()?;
        let rx = if self.hsfz {
            DiagnosticFrame::read_hsfz(&mut self.stream)
        } else {
            DiagnosticFrame::read_from(&mut self.stream)
        };
        rx.map_err(|e| match e {
            HandosError::Protocol(msg) => {
                // Capture whatever else the adapter sent so the real wire format can be identified.
                let mut extra = Vec::new();
                let _ = self
                    .stream
                    .set_read_timeout(Some(Duration::from_millis(800)));
                let mut buf = [0u8; 256];
                while extra.len() < 256 {
                    match self.stream.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => extra.extend_from_slice(&buf[..n]),
                    }
                }
                HandosError::Protocol(format!(
                    "{msg}; endpoint={}; sent: {}; trailing {} bytes: {}",
                    self.endpoint,
                    crate::protocol::hex_dump(&tx),
                    extra.len(),
                    crate::protocol::hex_dump(&extra)
                ))
            }
            other => other,
        })
    }

    fn endpoint(&self) -> &str {
        &self.endpoint
    }
}

/// Wire framing used on `KdcanSerialTransport`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KdcanFraming {
    /// Handos length-prefixed `DiagnosticFrame` (used by `handos-sim` and bridge testing).
    Bridge,
    /// Raw ISO 14230 KWP2000 packets with XOR checksum (D-CAN & K-Line).
    Kwp2000,
    /// Raw BMW DS2 packets with XOR checksum (E46/E39 legacy K-Line modules).
    Ds2,
}

/// Transport for a standard FTDI K+DCAN USB cable (via USB-C OTG on Android or serial port).
pub struct KdcanSerialTransport<S: Read + Write + Send> {
    stream: S,
    mode: KdcanProtocolMode,
    framing: KdcanFraming,
    label: String,
}

impl<S: Read + Write + Send> KdcanSerialTransport<S> {
    pub fn new(stream: S, mode: KdcanProtocolMode, label: impl Into<String>) -> Self {
        Self::with_framing(stream, mode, KdcanFraming::Bridge, label)
    }

    pub fn with_framing(
        stream: S,
        mode: KdcanProtocolMode,
        framing: KdcanFraming,
        label: impl Into<String>,
    ) -> Self {
        Self {
            stream,
            mode,
            framing,
            label: label.into(),
        }
    }

    pub fn mode(&self) -> KdcanProtocolMode {
        self.mode
    }

    pub fn framing(&self) -> KdcanFraming {
        self.framing
    }

    fn strip_kline_echo(&mut self, tx_len: usize) -> Result<()> {
        if self.mode == KdcanProtocolMode::Kline10400 && tx_len > 0 {
            let mut echo = vec![0u8; tx_len];
            self.stream.read_exact(&mut echo)?;
        }
        Ok(())
    }

    fn exchange_kwp2000(&mut self, request: &DiagnosticFrame) -> Result<DiagnosticFrame> {
        let encoded = KwpPacket::new(request.target, request.payload.clone()).encode()?;
        self.stream.write_all(&encoded)?;
        self.stream.flush()?;
        self.strip_kline_echo(encoded.len())?;

        let mut hdr = [0u8; 3];
        self.stream.read_exact(&mut hdr)?;
        let inline_len = (hdr[0] & 0x3F) as usize;
        let mut raw = hdr.to_vec();
        let payload_len = if inline_len > 0 {
            inline_len
        } else {
            let mut len_byte = [0u8; 1];
            self.stream.read_exact(&mut len_byte)?;
            raw.push(len_byte[0]);
            len_byte[0] as usize
        };
        let mut rest = vec![0u8; payload_len + 1];
        self.stream.read_exact(&mut rest)?;
        raw.extend_from_slice(&rest);

        let pkt = KwpPacket::decode(&raw)?;
        Ok(DiagnosticFrame {
            payload_type: PayloadType::Diagnostic,
            source: pkt.source,
            target: pkt.target,
            payload: pkt.payload,
        })
    }

    fn exchange_ds2(&mut self, request: &DiagnosticFrame) -> Result<DiagnosticFrame> {
        let encoded = Ds2Packet::new(request.target, request.payload.clone()).encode()?;
        self.stream.write_all(&encoded)?;
        self.stream.flush()?;
        self.strip_kline_echo(encoded.len())?;

        let mut hdr = [0u8; 2];
        self.stream.read_exact(&mut hdr)?;
        let total_len = hdr[1] as usize;
        if total_len < 3 {
            return Err(HandosError::Protocol(format!(
                "invalid DS2 total_len from serial bus: {total_len}"
            )));
        }
        let mut raw = hdr.to_vec();
        let mut rest = vec![0u8; total_len - 2];
        self.stream.read_exact(&mut rest)?;
        raw.extend_from_slice(&rest);

        let pkt = Ds2Packet::decode(&raw)?;
        Ok(DiagnosticFrame {
            payload_type: PayloadType::Diagnostic,
            source: pkt.address,
            target: TESTER_ADDRESS,
            payload: pkt.payload,
        })
    }
}

impl<S: Read + Write + Send> Transport for KdcanSerialTransport<S> {
    fn exchange(&mut self, request: &DiagnosticFrame) -> Result<DiagnosticFrame> {
        match self.framing {
            KdcanFraming::Bridge => {
                request.write_to(&mut self.stream)?;
                DiagnosticFrame::read_from(&mut self.stream)
            }
            KdcanFraming::Kwp2000 => self.exchange_kwp2000(request),
            KdcanFraming::Ds2 => self.exchange_ds2(request),
        }
    }

    fn endpoint(&self) -> &str {
        &self.label
    }
}
