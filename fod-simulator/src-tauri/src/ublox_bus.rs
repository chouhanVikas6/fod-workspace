use chrono::Utc;
use rand::Rng;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{watch, RwLock};

#[cfg(unix)]
pub const VIRTUAL_BASE_PORT: &str = "/tmp/zoid-rtk-base";
#[cfg(unix)]
pub const VIRTUAL_ROVER_PORT: &str = "/tmp/zoid-rtk-rover";
#[cfg(unix)]
pub const VIRTUAL_TABLET_PORT: &str = "/tmp/zoid-rtk-tablet";

#[cfg(not(unix))]
pub const VIRTUAL_BASE_PORT: &str = "COM14";
#[cfg(not(unix))]
pub const VIRTUAL_ROVER_PORT: &str = "COM10";
#[cfg(not(unix))]
pub const VIRTUAL_TABLET_PORT: &str = "COM12";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpsBusRole {
    /// Emulates a u-blox ZED-X20P RTK Base Station on `/tmp/zoid-rtk-base` (for ATC).
    Base,
    /// Emulates u-blox ZED-X20P RTK Rovers on `/tmp/zoid-rtk-rover` (Car) and `/tmp/zoid-rtk-tablet` (Desktop/Collector).
    Rover,
    /// Runs Base, Car Rover, and Tablet Rover virtual buses simultaneously (single-machine full-stack testing).
    Both,
}

impl Default for GpsBusRole {
    fn default() -> Self {
        match std::env::var("ZOID_SIM_GPS_ROLE")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "base" | "atc" => GpsBusRole::Base,
            "both" | "all" => GpsBusRole::Both,
            _ => GpsBusRole::Rover,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpsScenario {
    /// `$GNGGA` quality 0, `$GNRMC` mode V (Void), HDOP 99.9, invalid / stale position.
    NoFix,
    /// `$GNGGA` quality 1 (or 2 DGPS), `$GNRMC` mode A/D, HDOP 1.8–3.5, ~1.5 m – 5.0 m error.
    Gnss2d3d,
    /// `$GNGGA` quality 5, `$GNRMC` mode F/D, HDOP 0.9–1.4, ~0.2 m – 0.8 m error.
    RtkFloat,
    /// `$GNGGA` quality 4, `$GNRMC` mode R/D, HDOP 0.5–0.7, ~0.01 m – 0.03 m error.
    RtkFixed,
}

impl Default for GpsScenario {
    fn default() -> Self {
        GpsScenario::RtkFixed
    }
}

impl GpsScenario {
    /// Returns `(gga_quality, rmc_status, rmc_mode, hdop_range, error_m_range, ubx_fix_type, gnss_fix_ok, carr_soln)`.
    pub fn profile(self, dgps_mode: bool) -> (u8, char, char, (f64, f64), (f64, f64), u8, bool, u8) {
        match self {
            GpsScenario::NoFix => (0, 'V', 'N', (99.9, 99.9), (0.0, 0.0), 0, false, 0),
            GpsScenario::Gnss2d3d => {
                if dgps_mode {
                    (2, 'A', 'D', (1.8, 3.5), (1.5, 5.0), 3, true, 0)
                } else {
                    (1, 'A', 'A', (1.8, 3.5), (1.5, 5.0), 3, true, 0)
                }
            }
            GpsScenario::RtkFloat => (5, 'A', 'F', (0.9, 1.4), (0.2, 0.8), 3, true, 1),
            GpsScenario::RtkFixed => (4, 'A', 'R', (0.5, 0.7), (0.01, 0.03), 3, true, 2),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GpsBusConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub role: GpsBusRole,
    #[serde(default)]
    pub scenario: GpsScenario,
    /// In `Gnss2d3d` scenario, emit DGPS (`quality=2`, mode `D`) instead of autonomous (`1`/`A`).
    #[serde(default)]
    pub dgps_mode: bool,
    /// In Rover mode, automatically converge GNSS -> RTK Float -> RTK Fixed when RTCM3 arrives.
    #[serde(default)]
    pub auto_rtcm_upgrade: bool,
    /// Output rate in Hz (1..=10).
    #[serde(default = "default_rate_hz")]
    pub rate_hz: f64,
    #[serde(default = "default_true")]
    pub emit_nmea: bool,
    #[serde(default = "default_true")]
    pub emit_ubx: bool,
    #[serde(default)]
    pub use_custom_hdop: bool,
    #[serde(default = "default_custom_hdop")]
    pub custom_hdop: f64,
    #[serde(default)]
    pub use_custom_error_m: bool,
    #[serde(default = "default_custom_error_m")]
    pub custom_error_m: f64,
    #[serde(default = "default_satellites")]
    pub satellites: u8,
    /// When true, Rover follows the simulator's live route position; when false, uses static coords.
    #[serde(default = "default_true")]
    pub follow_sim_route: bool,
    #[serde(default = "default_lat")]
    pub static_lat: f64,
    #[serde(default = "default_lon")]
    pub static_lon: f64,
    #[serde(default = "default_alt")]
    pub static_alt_m: f64,
    #[serde(default)]
    pub static_heading_deg: f64,
    #[serde(default)]
    pub static_speed_kmh: f64,
    /// Base station coordinates & RTCM broadcast rate.
    #[serde(default = "default_lat")]
    pub base_lat: f64,
    #[serde(default = "default_lon")]
    pub base_lon: f64,
    #[serde(default = "default_alt")]
    pub base_alt_m: f64,
    #[serde(default)]
    pub base_survey_in: bool,
    #[serde(default = "default_base_rtcm_hz")]
    pub base_rtcm_rate_hz: u8,
}

fn default_true() -> bool {
    true
}
fn default_rate_hz() -> f64 {
    5.0
}
fn default_custom_hdop() -> f64 {
    0.6
}
fn default_custom_error_m() -> f64 {
    0.02
}
fn default_satellites() -> u8 {
    18
}
fn default_lat() -> f64 {
    9.954105
}
fn default_lon() -> f64 {
    76.270029
}
fn default_alt() -> f64 {
    12.5
}
fn default_base_rtcm_hz() -> u8 {
    1
}

impl Default for GpsBusConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            role: GpsBusRole::default(),
            scenario: GpsScenario::RtkFixed,
            dgps_mode: false,
            auto_rtcm_upgrade: false,
            rate_hz: default_rate_hz(),
            emit_nmea: true,
            emit_ubx: true,
            use_custom_hdop: false,
            custom_hdop: default_custom_hdop(),
            use_custom_error_m: false,
            custom_error_m: default_custom_error_m(),
            satellites: default_satellites(),
            follow_sim_route: true,
            static_lat: default_lat(),
            static_lon: default_lon(),
            static_alt_m: default_alt(),
            static_heading_deg: 168.0,
            static_speed_kmh: 0.0,
            base_lat: default_lat(),
            base_lon: default_lon(),
            base_alt_m: default_alt(),
            base_survey_in: false,
            base_rtcm_rate_hz: default_base_rtcm_hz(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GpsBusStatus {
    pub running: bool,
    pub role: GpsBusRole,
    pub base_port_path: Option<String>,
    pub rover_port_path: Option<String>,
    pub tablet_port_path: Option<String>,
    pub base_pty_target: Option<String>,
    pub rover_pty_target: Option<String>,
    pub tablet_pty_target: Option<String>,
    pub effective_scenario: GpsScenario,
    pub current_lat: f64,
    pub current_lon: f64,
    pub current_alt_m: f64,
    pub current_hdop: f64,
    pub current_error_m: f64,
    pub satellites: u8,
    pub last_gga: String,
    pub last_rmc: String,
    pub ubx_frames_sent: u64,
    pub nmea_sentences_sent: u64,
    pub rtcm_frames_sent: u64,
    pub rtcm_frames_received: u64,
    pub mon_ver_replies: u64,
    pub cfg_acks_sent: u64,
    pub error: Option<String>,
}

impl Default for GpsBusStatus {
    fn default() -> Self {
        Self {
            running: false,
            role: GpsBusRole::default(),
            base_port_path: None,
            rover_port_path: None,
            tablet_port_path: None,
            base_pty_target: None,
            rover_pty_target: None,
            tablet_pty_target: None,
            effective_scenario: GpsScenario::RtkFixed,
            current_lat: default_lat(),
            current_lon: default_lon(),
            current_alt_m: default_alt(),
            current_hdop: 0.6,
            current_error_m: 0.02,
            satellites: 18,
            last_gga: String::new(),
            last_rmc: String::new(),
            ubx_frames_sent: 0,
            nmea_sentences_sent: 0,
            rtcm_frames_sent: 0,
            rtcm_frames_received: 0,
            mon_ver_replies: 0,
            cfg_acks_sent: 0,
            error: None,
        }
    }
}

/// Live vehicle kinematics snapshot passed from `SimulatorEngine` into the virtual u-blox bus.
#[derive(Debug, Clone, Copy)]
pub struct LiveVehicleFix {
    pub lat: f64,
    pub lon: f64,
    pub alt_m: f64,
    pub heading_deg: f64,
    pub speed_kmh: f64,
}

impl Default for LiveVehicleFix {
    fn default() -> Self {
        Self {
            lat: default_lat(),
            lon: default_lon(),
            alt_m: default_alt(),
            heading_deg: 0.0,
            speed_kmh: 0.0,
        }
    }
}

// ---------------------------------------------------------------------------
// POSIX Raw PTY Virtual Serial Port (Linux / Unix)
// ---------------------------------------------------------------------------

#[cfg(unix)]
struct VirtualSerialPort {
    master_fd: libc::c_int,
    slave_keepalive_fd: libc::c_int,
    symlink_path: String,
    slave_target: String,
}

#[cfg(unix)]
impl VirtualSerialPort {
    fn create(symlink_path: &str) -> Result<Self, String> {
        unsafe {
            let master_fd = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY | libc::O_NONBLOCK);
            if master_fd < 0 {
                return Err(format!(
                    "posix_openpt failed: {}",
                    std::io::Error::last_os_error()
                ));
            }

            if libc::grantpt(master_fd) != 0 {
                let err = std::io::Error::last_os_error();
                libc::close(master_fd);
                return Err(format!("grantpt failed: {err}"));
            }

            if libc::unlockpt(master_fd) != 0 {
                let err = std::io::Error::last_os_error();
                libc::close(master_fd);
                return Err(format!("unlockpt failed: {err}"));
            }

            let pts_ptr = libc::ptsname(master_fd);
            if pts_ptr.is_null() {
                let err = std::io::Error::last_os_error();
                libc::close(master_fd);
                return Err(format!("ptsname failed: {err}"));
            }
            let slave_target = std::ffi::CStr::from_ptr(pts_ptr)
                .to_string_lossy()
                .into_owned();

            // Put master into raw mode
            set_raw_termios(master_fd);

            // Open slave keepalive FD and put slave into raw mode so binary UBX/RTCM bytes
            // are never mangled by TTY line discipline (ONLCR/ECHO/ICANON) and so consumer
            // probe -> close -> reopen cycles never tear down the PTY.
            let c_slave = std::ffi::CString::new(slave_target.as_str())
                .map_err(|e| format!("invalid slave path: {e}"))?;
            let slave_keepalive_fd =
                libc::open(c_slave.as_ptr(), libc::O_RDWR | libc::O_NOCTTY | libc::O_NONBLOCK);
            if slave_keepalive_fd < 0 {
                let err = std::io::Error::last_os_error();
                libc::close(master_fd);
                return Err(format!("open slave {slave_target} failed: {err}"));
            }
            set_raw_termios(slave_keepalive_fd);

            // Replace any stale symlink at `symlink_path`
            let _ = std::fs::remove_file(symlink_path);
            std::os::unix::fs::symlink(&slave_target, symlink_path).map_err(|e| {
                libc::close(slave_keepalive_fd);
                libc::close(master_fd);
                format!("symlink {symlink_path} -> {slave_target} failed: {e}")
            })?;

            Ok(Self {
                master_fd,
                slave_keepalive_fd,
                symlink_path: symlink_path.to_string(),
                slave_target,
            })
        }
    }

    fn write_nonblocking(&self, data: &[u8]) {
        let mut offset = 0;
        while offset < data.len() {
            let n = unsafe {
                libc::write(
                    self.master_fd,
                    data[offset..].as_ptr() as *const libc::c_void,
                    data.len() - offset,
                )
            };
            if n > 0 {
                offset += n as usize;
            } else {
                // No reader draining fast enough or EAGAIN — drop stale frame instead of blocking simulator.
                break;
            }
        }
    }

    fn read_nonblocking(&self, buf: &mut [u8]) -> usize {
        let n = unsafe {
            libc::read(
                self.master_fd,
                buf.as_mut_ptr() as *mut libc::c_void,
                buf.len(),
            )
        };
        if n > 0 {
            n as usize
        } else {
            0
        }
    }
}

#[cfg(unix)]
impl Drop for VirtualSerialPort {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.symlink_path);
        unsafe {
            libc::close(self.slave_keepalive_fd);
            libc::close(self.master_fd);
        }
    }
}

#[cfg(unix)]
unsafe fn set_raw_termios(fd: libc::c_int) {
    let mut tio: libc::termios = std::mem::zeroed();
    if libc::tcgetattr(fd, &mut tio) == 0 {
        libc::cfmakeraw(&mut tio);
        let _ = libc::tcsetattr(fd, libc::TCSANOW, &tio);
    }
}

// ---------------------------------------------------------------------------
// Windows com0com Virtual Serial Port
// ---------------------------------------------------------------------------

#[cfg(windows)]
struct VirtualSerialPort {
    port: std::sync::Mutex<Box<dyn serialport::SerialPort>>,
    symlink_path: String,
    slave_target: String,
}

#[cfg(windows)]
impl VirtualSerialPort {
    fn resolve_port_name(default_name: &str) -> String {
        let env_key = match default_name {
            "COM14" => "ZOID_SIM_BASE_PORT",
            "COM10" => "ZOID_SIM_ROVER_PORT",
            "COM12" => "ZOID_SIM_TABLET_PORT",
            _ => "",
        };
        if !env_key.is_empty() {
            if let Ok(val) = std::env::var(env_key) {
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    return trimmed.to_string();
                }
            }
        }
        default_name.to_string()
    }

    fn create(default_port_name: &str) -> Result<Self, String> {
        let port_name = Self::resolve_port_name(default_port_name);
        let port = serialport::new(&port_name, 115_200)
            .timeout(Duration::from_millis(1))
            .open()
            .map_err(|e| {
                format!(
                    "Failed to open Windows COM port '{port_name}' (ensure com0com pair exists): {e}"
                )
            })?;
        Ok(Self {
            port: std::sync::Mutex::new(port),
            symlink_path: port_name.clone(),
            slave_target: format!("com0com:{port_name}"),
        })
    }

    fn write_nonblocking(&self, data: &[u8]) {
        if let Ok(mut guard) = self.port.lock() {
            let _ = std::io::Write::write_all(&mut **guard, data);
        }
    }

    fn read_nonblocking(&self, buf: &mut [u8]) -> usize {
        if let Ok(mut guard) = self.port.lock() {
            match std::io::Read::read(&mut **guard, buf) {
                Ok(n) => n,
                Err(_) => 0,
            }
        } else {
            0
        }
    }
}

// ---------------------------------------------------------------------------
// UBX, RTCM3, and NMEA-0183 Protocol Encoders
// ---------------------------------------------------------------------------

pub fn fletcher8(data: &[u8]) -> (u8, u8) {
    let mut ck_a: u8 = 0;
    let mut ck_b: u8 = 0;
    for &b in data {
        ck_a = ck_a.wrapping_add(b);
        ck_b = ck_b.wrapping_add(ck_a);
    }
    (ck_a, ck_b)
}

pub fn ubx_frame(cls: u8, id: u8, payload: &[u8]) -> Vec<u8> {
    let len = payload.len() as u16;
    let mut out = Vec::with_capacity(8 + payload.len());
    out.push(0xB5);
    out.push(0x62);
    out.push(cls);
    out.push(id);
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(payload);
    let (ck_a, ck_b) = fletcher8(&out[2..]);
    out.push(ck_a);
    out.push(ck_b);
    out
}

/// Emulated `UBX-MON-VER` (0x0A 0x04) identifying this virtual bus as a u-blox ZED-X20P.
pub fn build_ubx_mon_ver_zed_x20p() -> Vec<u8> {
    let mut payload = vec![0u8; 40 + 30 * 3];
    write_cstr(&mut payload[0..30], "EXT CORE 5.00 (SIM)");
    write_cstr(&mut payload[30..40], "000B0000");
    write_cstr(&mut payload[40..70], "MOD=ZED-X20P");
    write_cstr(&mut payload[70..100], "FWVER=HPG 2.00 (SIM)");
    write_cstr(&mut payload[100..130], "PROTVER=50.00");
    ubx_frame(0x0A, 0x04, &payload)
}

pub fn build_ubx_ack_ack(cls: u8, id: u8) -> Vec<u8> {
    ubx_frame(0x05, 0x01, &[cls, id])
}

fn write_cstr(dst: &mut [u8], s: &str) {
    let bytes = s.as_bytes();
    let n = bytes.len().min(dst.len().saturating_sub(1));
    dst[..n].copy_from_slice(&bytes[..n]);
}

/// Build a 92-byte `UBX-NAV-PVT` (0x01 0x07) message compatible with `zoid-rtk` and `ublox`.
#[allow(clippy::too_many_arguments)]
pub fn build_ubx_nav_pvt(
    lat_deg: f64,
    lon_deg: f64,
    alt_m: f64,
    h_acc_m: f64,
    speed_mps: f64,
    heading_deg: f64,
    fix_type: u8,
    gnss_fix_ok: bool,
    carr_soln: u8,
    num_sv: u8,
    hdop: f64,
) -> Vec<u8> {
    let now = Utc::now();
    let mut p = [0u8; 92];

    let i_tow = ((now.timestamp_millis() % 604_800_000) as u32).to_le_bytes();
    p[0..4].copy_from_slice(&i_tow);
    p[4..6].copy_from_slice(&(now.format("%Y").to_string().parse::<u16>().unwrap_or(2026)).to_le_bytes());
    p[6] = now.format("%m").to_string().parse::<u8>().unwrap_or(1);
    p[7] = now.format("%d").to_string().parse::<u8>().unwrap_or(1);
    p[8] = now.format("%H").to_string().parse::<u8>().unwrap_or(0);
    p[9] = now.format("%M").to_string().parse::<u8>().unwrap_or(0);
    p[10] = now.format("%S").to_string().parse::<u8>().unwrap_or(0);
    p[11] = 0x07; // validDate | validTime | fullyResolved

    p[20] = fix_type;
    let mut flags: u8 = 0;
    if gnss_fix_ok {
        flags |= 0x01;
    }
    if carr_soln > 0 {
        flags |= 0x02; // diffSoln
    }
    flags |= (carr_soln & 0x03) << 6;
    p[21] = flags;
    p[22] = 0xE0; // confirmedAvai | confirmedDate | confirmedTime
    p[23] = num_sv;

    let lon_i4 = (lon_deg * 1e7).round() as i32;
    let lat_i4 = (lat_deg * 1e7).round() as i32;
    let h_mm = (alt_m * 1e3).round() as i32;
    let h_acc_mm = (h_acc_m.max(0.0) * 1e3).round() as u32;
    let v_acc_mm = h_acc_mm.saturating_mul(2);
    let g_speed_mms = (speed_mps.max(0.0) * 1e3).round() as i32;
    let head_mot_1e5 = (heading_deg.rem_euclid(360.0) * 1e5).round() as i32;
    let pdop_001 = ((hdop * 1.2).clamp(0.0, 99.99) * 100.0).round() as u16;

    p[24..28].copy_from_slice(&lon_i4.to_le_bytes());
    p[28..32].copy_from_slice(&lat_i4.to_le_bytes());
    p[32..36].copy_from_slice(&h_mm.to_le_bytes());
    p[36..40].copy_from_slice(&h_mm.to_le_bytes()); // hMSL
    p[40..44].copy_from_slice(&h_acc_mm.to_le_bytes());
    p[44..48].copy_from_slice(&v_acc_mm.to_le_bytes());
    p[60..64].copy_from_slice(&g_speed_mms.to_le_bytes());
    p[64..68].copy_from_slice(&head_mot_1e5.to_le_bytes());
    p[76..78].copy_from_slice(&pdop_001.to_le_bytes());

    ubx_frame(0x01, 0x07, &p)
}

/// Build a 40-byte `UBX-NAV-SVIN` (0x01 0x3B) message for Base station simulation.
pub fn build_ubx_nav_svin(dur_s: u32, mean_acc_m: f64, obs: u32, valid: bool, active: bool) -> Vec<u8> {
    let mut p = [0u8; 40];
    p[8..12].copy_from_slice(&dur_s.to_le_bytes());
    let mean_acc_01mm = (mean_acc_m.max(0.0) * 10_000.0).round() as u32;
    p[28..32].copy_from_slice(&mean_acc_01mm.to_le_bytes());
    p[32..36].copy_from_slice(&obs.to_le_bytes());
    p[36] = u8::from(valid);
    p[37] = u8::from(active);
    ubx_frame(0x01, 0x3B, &p)
}

pub fn rtcm3_crc24q(data: &[u8]) -> u32 {
    let mut crc: u32 = 0;
    for &byte in data {
        crc ^= (byte as u32) << 16;
        for _ in 0..8 {
            crc <<= 1;
            if (crc & 0x0100_0000) != 0 {
                crc ^= 0x0186_4CFB;
            }
        }
    }
    crc & 0x00FF_FFFF
}

/// Build a CRC-24Q validated RTCM3 frame for the given 12-bit message type (e.g. `1005`, `1074`, `1094`, `1124`).
pub fn build_rtcm3_frame(msg_type: u16, extra_payload: &[u8]) -> Vec<u8> {
    let mut payload = Vec::with_capacity(2 + extra_payload.len());
    payload.push(((msg_type >> 4) & 0xFF) as u8);
    payload.push((((msg_type & 0x0F) << 4) as u8) | 0x00);
    payload.extend_from_slice(extra_payload);

    let len = payload.len().min(1023);
    let mut out = Vec::with_capacity(3 + len + 3);
    out.push(0xD3);
    out.push(((len >> 8) & 0x03) as u8);
    out.push((len & 0xFF) as u8);
    out.extend_from_slice(&payload[..len]);

    let crc = rtcm3_crc24q(&out);
    out.push(((crc >> 16) & 0xFF) as u8);
    out.push(((crc >> 8) & 0xFF) as u8);
    out.push((crc & 0xFF) as u8);
    out
}

fn nmea_with_checksum(body: &str) -> String {
    let cksum = body.bytes().fold(0u8, |acc, b| acc ^ b);
    format!("${body}*{cksum:02X}\r\n")
}

fn format_nmea_lat(lat: f64) -> (String, char) {
    let hemi = if lat >= 0.0 { 'N' } else { 'S' };
    let abs = lat.abs();
    let deg = abs.floor() as u32;
    let min = (abs - deg as f64) * 60.0;
    (format!("{deg:02}{min:09.6}"), hemi)
}

fn format_nmea_lon(lon: f64) -> (String, char) {
    let hemi = if lon >= 0.0 { 'E' } else { 'W' };
    let abs = lon.abs();
    let deg = abs.floor() as u32;
    let min = (abs - deg as f64) * 60.0;
    (format!("{deg:03}{min:09.6}"), hemi)
}

/// Build a checksummed `$GNGGA` sentence matching the requested fix quality, HDOP, and coordinates.
pub fn build_nmea_gga(
    lat: f64,
    lon: f64,
    alt_m: f64,
    quality: u8,
    satellites: u8,
    hdop: f64,
) -> String {
    let time_str = Utc::now().format("%H%M%S.00");
    if quality == 0 {
        let body = format!("GNGGA,{time_str},,,,,0,00,99.9,,M,,M,,");
        return nmea_with_checksum(&body);
    }
    let (lat_s, lat_h) = format_nmea_lat(lat);
    let (lon_s, lon_h) = format_nmea_lon(lon);
    let body = format!(
        "GNGGA,{time_str},{lat_s},{lat_h},{lon_s},{lon_h},{quality},{satellites:02},{hdop:.2},{alt_m:.2},M,-91.2,M,,"
    );
    nmea_with_checksum(&body)
}

/// Build a checksummed `$GNRMC` sentence matching status (`A`/`V`) and mode indicator (`N`/`A`/`D`/`F`/`R`).
pub fn build_nmea_rmc(
    lat: f64,
    lon: f64,
    speed_kmh: f64,
    heading_deg: f64,
    status: char,
    mode: char,
) -> String {
    let now = Utc::now();
    let time_str = now.format("%H%M%S.00");
    let date_str = now.format("%d%m%y");
    if status == 'V' {
        let body = format!("GNRMC,{time_str},V,,,,,,,{date_str},,,{mode}");
        return nmea_with_checksum(&body);
    }
    let (lat_s, lat_h) = format_nmea_lat(lat);
    let (lon_s, lon_h) = format_nmea_lon(lon);
    let knots = speed_kmh / 1.852;
    let cog = heading_deg.rem_euclid(360.0);
    let body = format!(
        "GNRMC,{time_str},A,{lat_s},{lat_h},{lon_s},{lon_h},{knots:.2},{cog:.1},{date_str},,,{mode}"
    );
    nmea_with_checksum(&body)
}

/// Apply random horizontal position noise (in meters) around `(lat, lon)`.
fn apply_position_jitter(lat: f64, lon: f64, error_m: f64) -> (f64, f64) {
    if error_m <= 1e-6 {
        return (lat, lon);
    }
    let mut rng = rand::thread_rng();
    let angle: f64 = rng.gen_range(0.0..std::f64::consts::TAU);
    let radius: f64 = rng.gen_range(0.0..error_m);
    let d_north = radius * angle.cos();
    let d_east = radius * angle.sin();
    let d_lat = d_north / 111_139.0;
    let cos_lat = lat.to_radians().cos().abs().max(0.01);
    let d_lon = d_east / (111_139.0 * cos_lat);
    (lat + d_lat, lon + d_lon)
}

/// Scan incoming bytes from a consumer (e.g. `zoid-rtk` or `rtk_reader`) for UBX polls/configs and RTCM3 frames.
struct InboundScanner {
    buf: Vec<u8>,
}

struct InboundEvents {
    mon_ver_polls: u64,
    cfg_valsets: u64,
    rtcm3_frames: u64,
}

impl InboundScanner {
    fn new() -> Self {
        Self {
            buf: Vec::with_capacity(2048),
        }
    }

    fn push(&mut self, data: &[u8]) -> InboundEvents {
        self.buf.extend_from_slice(data);
        if self.buf.len() > 16384 {
            let drain = self.buf.len() - 4096;
            self.buf.drain(..drain);
        }

        let mut ev = InboundEvents {
            mon_ver_polls: 0,
            cfg_valsets: 0,
            rtcm3_frames: 0,
        };
        let mut idx = 0usize;

        while idx < self.buf.len() {
            let b = self.buf[idx];
            if b == 0xB5 && idx + 1 < self.buf.len() && self.buf[idx + 1] == 0x62 {
                if idx + 6 > self.buf.len() {
                    break;
                }
                let cls = self.buf[idx + 2];
                let id = self.buf[idx + 3];
                let payload_len =
                    u16::from_le_bytes([self.buf[idx + 4], self.buf[idx + 5]]) as usize;
                let total = 6 + payload_len + 2;
                if payload_len <= 4096 {
                    if idx + total > self.buf.len() {
                        break;
                    }
                    let (ck_a, ck_b) = fletcher8(&self.buf[idx + 2..idx + 6 + payload_len]);
                    if ck_a == self.buf[idx + 6 + payload_len]
                        && ck_b == self.buf[idx + 7 + payload_len]
                    {
                        match (cls, id) {
                            (0x0A, 0x04) => ev.mon_ver_polls += 1,
                            (0x06, 0x8A) => ev.cfg_valsets += 1,
                            _ => {}
                        }
                        idx += total;
                        continue;
                    }
                }
            }

            if b == 0xD3 {
                if idx + 3 > self.buf.len() {
                    break;
                }
                if (self.buf[idx + 1] & 0xFC) == 0 {
                    let payload_len = (((self.buf[idx + 1] & 0x03) as usize) << 8)
                        | (self.buf[idx + 2] as usize);
                    let total = 3 + payload_len + 3;
                    if (2..=1023).contains(&payload_len) {
                        if idx + total > self.buf.len() {
                            break;
                        }
                        let expected = rtcm3_crc24q(&self.buf[idx..idx + 3 + payload_len]);
                        let actual = ((self.buf[idx + 3 + payload_len] as u32) << 16)
                            | ((self.buf[idx + 4 + payload_len] as u32) << 8)
                            | (self.buf[idx + 5 + payload_len] as u32);
                        if expected == actual {
                            ev.rtcm3_frames += 1;
                            idx += total;
                            continue;
                        }
                    }
                }
            }

            idx += 1;
        }

        if idx > 0 {
            self.buf.drain(..idx);
        }
        ev
    }
}

// ---------------------------------------------------------------------------
// Virtual u-blox Bus Manager
// ---------------------------------------------------------------------------

pub struct UbloxBusManager {
    pub config: Arc<RwLock<GpsBusConfig>>,
    pub status: Arc<RwLock<GpsBusStatus>>,
    live_fix_rx: watch::Receiver<LiveVehicleFix>,
    live_fix_tx: watch::Sender<LiveVehicleFix>,
    shutdown_tx: watch::Sender<bool>,
}

impl UbloxBusManager {
    pub fn new() -> Self {
        let cfg = GpsBusConfig::default();
        let initial_status = GpsBusStatus {
            role: cfg.role,
            effective_scenario: cfg.scenario,
            ..Default::default()
        };
        let (live_fix_tx, live_fix_rx) = watch::channel(LiveVehicleFix::default());
        let (shutdown_tx, _) = watch::channel(false);
        Self {
            config: Arc::new(RwLock::new(cfg)),
            status: Arc::new(RwLock::new(initial_status)),
            live_fix_rx,
            live_fix_tx,
            shutdown_tx,
        }
    }

    pub fn update_live_vehicle(&self, fix: LiveVehicleFix) {
        let _ = self.live_fix_tx.send(fix);
    }

    pub fn shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
    }

    pub fn spawn(self: &Arc<Self>) {
        let cfg_arc = self.config.clone();
        let status_arc = self.status.clone();
        let live_fix_rx = self.live_fix_rx.clone();
        let shutdown_rx = self.shutdown_tx.subscribe();

        tauri::async_runtime::spawn(async move {
            #[cfg(any(unix, windows))]
            run_bus_loop(cfg_arc, status_arc, live_fix_rx, shutdown_rx).await;

            #[cfg(not(any(unix, windows)))]
            {
                let _ = (cfg_arc, live_fix_rx, shutdown_rx);
                let mut st = status_arc.write().await;
                st.running = false;
                st.error = Some(
                    "Virtual serial bus is supported on Linux/Unix (PTY) and Windows (com0com)"
                        .to_string(),
                );
            }
        });
    }
}

#[cfg(any(unix, windows))]
async fn run_bus_loop(
    cfg_arc: Arc<RwLock<GpsBusConfig>>,
    status_arc: Arc<RwLock<GpsBusStatus>>,
    live_fix_rx: watch::Receiver<LiveVehicleFix>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let mut base_pty: Option<VirtualSerialPort> = None;
    let mut rover_pty: Option<VirtualSerialPort> = None;
    let mut tablet_pty: Option<VirtualSerialPort> = None;
    let mut base_scanner = InboundScanner::new();
    let mut rover_scanner = InboundScanner::new();
    let mut tablet_scanner = InboundScanner::new();

    let mut last_rover_emit = Instant::now() - Duration::from_secs(10);
    let mut last_base_emit = Instant::now() - Duration::from_secs(10);
    let mut last_arp_emit = Instant::now() - Duration::from_secs(10);
    let mut last_rtcm_rx: Option<Instant> = None;
    let mut rtcm_rx_started: Option<Instant> = None;
    let mut svin_started = Instant::now();
    let mut stale_pos: Option<(f64, f64, f64)> = None;
    let mut read_buf = [0u8; 2048];

    loop {
        if *shutdown_rx.borrow() {
            break;
        }

        let cfg = cfg_arc.read().await.clone();

        // 1. Reconcile active virtual PTY ports against config.enabled + config.role
        let want_base = cfg.enabled && matches!(cfg.role, GpsBusRole::Base | GpsBusRole::Both);
        let want_rover = cfg.enabled && matches!(cfg.role, GpsBusRole::Rover | GpsBusRole::Both);

        let mut port_error: Option<String> = None;

        if want_base && base_pty.is_none() {
            match VirtualSerialPort::create(VIRTUAL_BASE_PORT) {
                Ok(p) => {
                    svin_started = Instant::now();
                    base_pty = Some(p);
                }
                Err(e) => port_error = Some(e),
            }
        } else if !want_base && base_pty.is_some() {
            base_pty = None;
        }

        if want_rover && rover_pty.is_none() {
            match VirtualSerialPort::create(VIRTUAL_ROVER_PORT) {
                Ok(p) => rover_pty = Some(p),
                Err(e) => port_error = Some(e),
            }
        } else if !want_rover && rover_pty.is_some() {
            rover_pty = None;
        }

        if want_rover && tablet_pty.is_none() {
            match VirtualSerialPort::create(VIRTUAL_TABLET_PORT) {
                Ok(p) => tablet_pty = Some(p),
                Err(e) => port_error = Some(e),
            }
        } else if !want_rover && tablet_pty.is_some() {
            tablet_pty = None;
        }

        // 2. Poll inbound traffic on Base PTY (UBX-MON-VER / UBX-CFG-VALSET)
        let mut mon_ver_inc = 0u64;
        let mut cfg_ack_inc = 0u64;
        let mut rtcm_rx_inc = 0u64;

        if let Some(ref pty) = base_pty {
            let n = pty.read_nonblocking(&mut read_buf);
            if n > 0 {
                let ev = base_scanner.push(&read_buf[..n]);
                for _ in 0..ev.mon_ver_polls {
                    pty.write_nonblocking(&build_ubx_mon_ver_zed_x20p());
                    mon_ver_inc += 1;
                }
                for _ in 0..ev.cfg_valsets {
                    pty.write_nonblocking(&build_ubx_ack_ack(0x06, 0x8A));
                    cfg_ack_inc += 1;
                }
            }
        }

        // 3. Poll inbound traffic on Car Rover and Tablet Rover PTYs (UBX-MON-VER / UBX-CFG-VALSET / RTCM3)
        for (pty_opt, scanner) in [
            (&rover_pty, &mut rover_scanner),
            (&tablet_pty, &mut tablet_scanner),
        ] {
            if let Some(ref pty) = pty_opt {
                let n = pty.read_nonblocking(&mut read_buf);
                if n > 0 {
                    let ev = scanner.push(&read_buf[..n]);
                    for _ in 0..ev.mon_ver_polls {
                        pty.write_nonblocking(&build_ubx_mon_ver_zed_x20p());
                        mon_ver_inc += 1;
                    }
                    for _ in 0..ev.cfg_valsets {
                        pty.write_nonblocking(&build_ubx_ack_ack(0x06, 0x8A));
                        cfg_ack_inc += 1;
                    }
                    if ev.rtcm3_frames > 0 {
                        rtcm_rx_inc += ev.rtcm3_frames;
                        let now = Instant::now();
                        if rtcm_rx_started.is_none()
                            || last_rtcm_rx.is_some_and(|t| t.elapsed() > Duration::from_secs(5))
                        {
                            rtcm_rx_started = Some(now);
                        }
                        last_rtcm_rx = Some(now);
                    }
                }
            }
        }

        let mut ubx_inc = 0u64;
        let mut nmea_inc = 0u64;
        let mut rtcm_tx_inc = 0u64;
        let mut new_gga: Option<String> = None;
        let mut new_rmc: Option<String> = None;
        let mut out_lat = None;
        let mut out_lon = None;
        let mut out_alt = None;
        let mut out_hdop = None;
        let mut out_err = None;
        let mut out_sats = None;

        // 4. Emit Base Station stream (UBX-NAV-PVT + UBX-NAV-SVIN + RTCM3 1005/1074/1094/1124)
        let base_period = Duration::from_millis((1000 / u64::from(cfg.base_rtcm_rate_hz.clamp(1, 5))).max(100));
        if let Some(ref pty) = base_pty {
            if last_base_emit.elapsed() >= base_period {
                last_base_emit = Instant::now();
                let dur_s = svin_started.elapsed().as_secs() as u32;
                let svin_active = cfg.base_survey_in && dur_s < 60;
                let svin_valid = !svin_active;
                let svin_acc = if svin_active {
                    (2.5 - (dur_s as f64 / 60.0) * 2.0).max(0.2)
                } else {
                    0.015
                };

                let pvt = build_ubx_nav_pvt(
                    cfg.base_lat,
                    cfg.base_lon,
                    cfg.base_alt_m,
                    0.015,
                    0.0,
                    0.0,
                    5, // Time-only / Fixed base fixType
                    true,
                    0,
                    cfg.satellites.max(12),
                    0.6,
                );
                let svin = build_ubx_nav_svin(dur_s, svin_acc, dur_s.max(1), svin_valid, svin_active);
                pty.write_nonblocking(&pvt);
                pty.write_nonblocking(&svin);
                ubx_inc += 2;

                if last_arp_emit.elapsed() >= Duration::from_secs(5) {
                    last_arp_emit = Instant::now();
                    let rtcm_1005 = build_rtcm3_frame(1005, &[0x00, 0x01, 0x02, 0x03, 0x04, 0x05]);
                    pty.write_nonblocking(&rtcm_1005);
                    rtcm_tx_inc += 1;
                }
                for msg_type in [1074u16, 1094, 1124] {
                    let frame = build_rtcm3_frame(msg_type, &[0x11, 0x22, 0x33, 0x44, 0x55, 0x66]);
                    pty.write_nonblocking(&frame);
                    rtcm_tx_inc += 1;
                }
            }
        }

        // 5. Determine effective Rover scenario (manual or RTCM-driven auto-upgrade)
        let effective_scenario = if cfg.auto_rtcm_upgrade && cfg.scenario != GpsScenario::NoFix {
            match (last_rtcm_rx, rtcm_rx_started) {
                (Some(last), Some(started)) if last.elapsed() <= Duration::from_secs(5) => {
                    if started.elapsed() >= Duration::from_secs(4) {
                        GpsScenario::RtkFixed
                    } else {
                        GpsScenario::RtkFloat
                    }
                }
                _ => GpsScenario::Gnss2d3d,
            }
        } else {
            cfg.scenario
        };

        // 6. Emit Rover stream (UBX-NAV-PVT + $GNGGA + $GNRMC) to both Car Rover & Tablet Rover PTYs
        let rover_period = Duration::from_millis((1000.0 / cfg.rate_hz.clamp(1.0, 10.0)).round() as u64);
        if rover_pty.is_some() || tablet_pty.is_some() {
            if last_rover_emit.elapsed() >= rover_period {
                last_rover_emit = Instant::now();

                let live = *live_fix_rx.borrow();
                let (base_lat, base_lon, base_alt, heading, speed_kmh) = if cfg.follow_sim_route {
                    (live.lat, live.lon, live.alt_m, live.heading_deg, live.speed_kmh)
                } else {
                    (
                        cfg.static_lat,
                        cfg.static_lon,
                        cfg.static_alt_m,
                        cfg.static_heading_deg,
                        cfg.static_speed_kmh,
                    )
                };

                let (gga_q, rmc_status, rmc_mode, hdop_rng, err_rng, fix_type, fix_ok, carr_soln) =
                    effective_scenario.profile(cfg.dgps_mode);

                let mut rng = rand::thread_rng();
                let hdop = if cfg.use_custom_hdop {
                    cfg.custom_hdop
                } else if (hdop_rng.1 - hdop_rng.0).abs() < 1e-6 {
                    hdop_rng.0
                } else {
                    rng.gen_range(hdop_rng.0..=hdop_rng.1)
                };

                let err_m = if cfg.use_custom_error_m {
                    cfg.custom_error_m
                } else if (err_rng.1 - err_rng.0).abs() < 1e-6 {
                    err_rng.0
                } else {
                    rng.gen_range(err_rng.0..=err_rng.1)
                };

                let (sim_lat, sim_lon, sim_alt, sats) = if effective_scenario == GpsScenario::NoFix {
                    let (slat, slon, salt) = stale_pos.unwrap_or((base_lat, base_lon, base_alt));
                    (slat, slon, salt, 0u8)
                } else {
                    let (jlat, jlon) = apply_position_jitter(base_lat, base_lon, err_m);
                    stale_pos = Some((jlat, jlon, base_alt));
                    (jlat, jlon, base_alt, cfg.satellites)
                };

                if cfg.emit_ubx {
                    let pvt = build_ubx_nav_pvt(
                        sim_lat,
                        sim_lon,
                        sim_alt,
                        if effective_scenario == GpsScenario::NoFix {
                            99.9
                        } else {
                            err_m
                        },
                        speed_kmh / 3.6,
                        heading,
                        fix_type,
                        fix_ok,
                        carr_soln,
                        sats,
                        hdop,
                    );
                    if let Some(ref pty) = rover_pty {
                        pty.write_nonblocking(&pvt);
                    }
                    if let Some(ref pty) = tablet_pty {
                        pty.write_nonblocking(&pvt);
                    }
                    ubx_inc += 1;
                }

                if cfg.emit_nmea {
                    let gga = build_nmea_gga(sim_lat, sim_lon, sim_alt, gga_q, sats, hdop);
                    let rmc = build_nmea_rmc(sim_lat, sim_lon, speed_kmh, heading, rmc_status, rmc_mode);
                    if let Some(ref pty) = rover_pty {
                        pty.write_nonblocking(gga.as_bytes());
                        pty.write_nonblocking(rmc.as_bytes());
                    }
                    if let Some(ref pty) = tablet_pty {
                        pty.write_nonblocking(gga.as_bytes());
                        pty.write_nonblocking(rmc.as_bytes());
                    }
                    nmea_inc += 2;
                    new_gga = Some(gga.trim().to_string());
                    new_rmc = Some(rmc.trim().to_string());
                }

                out_lat = Some(sim_lat);
                out_lon = Some(sim_lon);
                out_alt = Some(sim_alt);
                out_hdop = Some(hdop);
                out_err = Some(err_m);
                out_sats = Some(sats);
            }
        }

        // 7. Update shared status snapshot
        {
            let mut st = status_arc.write().await;
            st.running = base_pty.is_some() || rover_pty.is_some() || tablet_pty.is_some();
            st.role = cfg.role;
            st.base_port_path = base_pty.as_ref().map(|p| p.symlink_path.clone());
            st.rover_port_path = rover_pty.as_ref().map(|p| p.symlink_path.clone());
            st.tablet_port_path = tablet_pty.as_ref().map(|p| p.symlink_path.clone());
            st.base_pty_target = base_pty.as_ref().map(|p| p.slave_target.clone());
            st.rover_pty_target = rover_pty.as_ref().map(|p| p.slave_target.clone());
            st.tablet_pty_target = tablet_pty.as_ref().map(|p| p.slave_target.clone());
            st.effective_scenario = effective_scenario;
            st.ubx_frames_sent = st.ubx_frames_sent.saturating_add(ubx_inc);
            st.nmea_sentences_sent = st.nmea_sentences_sent.saturating_add(nmea_inc);
            st.rtcm_frames_sent = st.rtcm_frames_sent.saturating_add(rtcm_tx_inc);
            st.rtcm_frames_received = st.rtcm_frames_received.saturating_add(rtcm_rx_inc);
            st.mon_ver_replies = st.mon_ver_replies.saturating_add(mon_ver_inc);
            st.cfg_acks_sent = st.cfg_acks_sent.saturating_add(cfg_ack_inc);
            if let Some(lat) = out_lat {
                st.current_lat = lat;
            }
            if let Some(lon) = out_lon {
                st.current_lon = lon;
            }
            if let Some(alt) = out_alt {
                st.current_alt_m = alt;
            }
            if let Some(hdop) = out_hdop {
                st.current_hdop = hdop;
            }
            if let Some(err) = out_err {
                st.current_error_m = err;
            }
            if let Some(sats) = out_sats {
                st.satellites = sats;
            }
            if let Some(gga) = new_gga {
                st.last_gga = gga;
            }
            if let Some(rmc) = new_rmc {
                st.last_rmc = rmc;
            }
            st.error = port_error;
        }

        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(25)) => {}
        }
    }

    // Explicit drop cleans up /tmp/zoid-rtk-base, /tmp/zoid-rtk-rover, and /tmp/zoid-rtk-tablet symlinks immediately.
    drop(base_pty);
    drop(rover_pty);
    drop(tablet_pty);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nmea_gga_and_rmc_match_scenario_table() {
        let gga_nofix = build_nmea_gga(9.954, 76.27, 12.5, 0, 0, 99.9);
        assert!(gga_nofix.starts_with("$GNGGA,"));
        assert!(gga_nofix.contains(",0,00,99.9,"));

        let rmc_nofix = build_nmea_rmc(9.954, 76.27, 0.0, 0.0, 'V', 'N');
        assert!(rmc_nofix.starts_with("$GNRMC,"));
        assert!(rmc_nofix.contains(",V,"));

        let gga_fixed = build_nmea_gga(9.954105, 76.270029, 12.5, 4, 20, 0.6);
        assert!(gga_fixed.contains(",4,20,0.60,"));

        let rmc_fixed = build_nmea_rmc(9.954105, 76.270029, 18.0, 168.0, 'A', 'R');
        assert!(rmc_fixed.contains(",A,"));
        assert!(rmc_fixed.contains(",R*"));
    }

    #[test]
    fn mon_ver_and_rtcm3_frames_are_valid() {
        let mon = build_ubx_mon_ver_zed_x20p();
        assert_eq!(&mon[0..4], &[0xB5, 0x62, 0x0A, 0x04]);
        let payload_str = String::from_utf8_lossy(&mon[6..mon.len() - 2]);
        assert!(payload_str.contains("MOD=ZED-X20P"));

        let rtcm = build_rtcm3_frame(1074, &[1, 2, 3, 4]);
        assert_eq!(rtcm[0], 0xD3);
        let mut scanner = InboundScanner::new();
        let ev = scanner.push(&rtcm);
        assert_eq!(ev.rtcm3_frames, 1);
    }

    #[test]
    fn inbound_scanner_detects_mon_ver_poll() {
        let poll = ubx_frame(0x0A, 0x04, &[]);
        let mut scanner = InboundScanner::new();
        let ev = scanner.push(&poll);
        assert_eq!(ev.mon_ver_polls, 1);
    }
}
