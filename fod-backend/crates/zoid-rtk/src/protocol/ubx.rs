/// Standard u-blox Gen 9 / 10 / 20 (HPG) CFG-VALSET key IDs
pub const KEY_UART1_BAUDRATE: u32 = 0x40520001;
pub const KEY_UART1INPROT_UBX: u32 = 0x10730001;
pub const KEY_UART1INPROT_NMEA: u32 = 0x10730002;
pub const KEY_UART1INPROT_RTCM3X: u32 = 0x10730004;
pub const KEY_UART1OUTPROT_UBX: u32 = 0x10740001;
pub const KEY_UART1OUTPROT_NMEA: u32 = 0x10740002;
pub const KEY_UART1OUTPROT_RTCM3X: u32 = 0x10740004;

pub const KEY_RATE_MEAS: u32 = 0x30210001;
pub const KEY_RATE_NAV: u32 = 0x30210002;

pub const KEY_MSGOUT_NAV_PVT_UART1: u32 = 0x20910007;
pub const KEY_MSGOUT_NAV_SVIN_UART1: u32 = 0x20910089;
pub const KEY_MSGOUT_RTCM_1005_UART1: u32 = 0x209102BE;
pub const KEY_MSGOUT_RTCM_1074_UART1: u32 = 0x2091035F;
pub const KEY_MSGOUT_RTCM_1094_UART1: u32 = 0x20910369;
pub const KEY_MSGOUT_RTCM_1124_UART1: u32 = 0x2091036E;

pub const KEY_TMODE_MODE: u32 = 0x20030001;
pub const KEY_TMODE_POS_TYPE: u32 = 0x20030002;
pub const KEY_TMODE_LAT: u32 = 0x40030009;
pub const KEY_TMODE_LON: u32 = 0x4003000A;
pub const KEY_TMODE_HEIGHT: u32 = 0x4003000B;
pub const KEY_TMODE_LAT_HP: u32 = 0x2003000C;
pub const KEY_TMODE_LON_HP: u32 = 0x2003000D;
pub const KEY_TMODE_HEIGHT_HP: u32 = 0x2003000E;
pub const KEY_TMODE_FIXED_POS_ACC: u32 = 0x4003000F;
pub const KEY_TMODE_SVIN_MIN_DUR: u32 = 0x40030010;
pub const KEY_TMODE_SVIN_ACC_LIMIT: u32 = 0x40030011;

pub const LAYER_RAM: u8 = 0x01;
pub const LAYER_BBR: u8 = 0x02;
pub const LAYER_FLASH: u8 = 0x04;

#[derive(Debug, Clone, Copy)]
pub enum ValValue {
    Bool(bool),
    U1(u8),
    I1(i8),
    U2(u16),
    U4(u32),
    I4(i32),
}

impl ValValue {
    fn write_to(&self, out: &mut Vec<u8>) {
        match *self {
            ValValue::Bool(b) => out.push(u8::from(b)),
            ValValue::U1(v) => out.push(v),
            ValValue::I1(v) => out.push(v as u8),
            ValValue::U2(v) => out.extend_from_slice(&v.to_le_bytes()),
            ValValue::U4(v) => out.extend_from_slice(&v.to_le_bytes()),
            ValValue::I4(v) => out.extend_from_slice(&v.to_le_bytes()),
        }
    }
}

/// Build a framed UBX binary message with Fletcher-8 checksum.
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

pub fn fletcher8(data: &[u8]) -> (u8, u8) {
    let mut ck_a: u8 = 0;
    let mut ck_b: u8 = 0;
    for &b in data {
        ck_a = ck_a.wrapping_add(b);
        ck_b = ck_b.wrapping_add(ck_a);
    }
    (ck_a, ck_b)
}

/// Build a `UBX-CFG-VALSET` (0x06 0x8A) message.
pub fn ubx_cfg_valset(layers: u8, entries: &[(u32, ValValue)]) -> Vec<u8> {
    let mut payload = Vec::with_capacity(4 + entries.len() * 8);
    payload.push(0x00); // version
    payload.push(layers);
    payload.push(0x00); // reserved0
    payload.push(0x00); // reserved1
    for (key, val) in entries {
        payload.extend_from_slice(&key.to_le_bytes());
        val.write_to(&mut payload);
    }
    ubx_frame(0x06, 0x8A, &payload)
}

/// Split degrees into u-blox `1e-7` deg main value and `1e-9` deg high-precision remainder.
pub fn split_deg_hp(deg: f64) -> (i32, i8) {
    let scaled_1e7 = (deg * 1e7).trunc();
    let main = scaled_1e7 as i32;
    let rem_deg = deg - (main as f64) * 1e-7;
    let hp = (rem_deg * 1e9).round().clamp(-99.0, 99.0) as i8;
    (main, hp)
}

/// Split height in meters into u-blox cm main value and `0.1 mm` high-precision remainder.
pub fn split_height_hp(alt_m: f64) -> (i32, i8) {
    let cm = (alt_m * 100.0).trunc();
    let main = cm as i32;
    let rem_m = alt_m - (main as f64) * 0.01;
    let hp = (rem_m * 10_000.0).round().clamp(-99.0, 99.0) as i8;
    (main, hp)
}

#[derive(Debug, Clone)]
pub struct MonVerInfo {
    pub sw_version: String,
    pub hw_version: String,
    pub extensions: Vec<String>,
}

impl MonVerInfo {
    pub fn parse(payload: &[u8]) -> Option<Self> {
        if payload.len() < 40 {
            return None;
        }
        let sw_version = cstr_slice(&payload[0..30]);
        let hw_version = cstr_slice(&payload[30..40]);
        let mut extensions = Vec::new();
        let mut pos = 40;
        while pos + 30 <= payload.len() {
            let ext = cstr_slice(&payload[pos..pos + 30]);
            if !ext.is_empty() {
                extensions.push(ext);
            }
            pos += 30;
        }
        Some(Self {
            sw_version,
            hw_version,
            extensions,
        })
    }

    pub fn model_name(&self) -> Option<String> {
        self.extensions
            .iter()
            .find_map(|e| e.strip_prefix("MOD=").map(|s| s.to_string()))
    }

    pub fn fw_version(&self) -> Option<String> {
        self.extensions
            .iter()
            .find_map(|e| e.strip_prefix("FWVER=").map(|s| s.to_string()))
    }
}

fn cstr_slice(slice: &[u8]) -> String {
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    String::from_utf8_lossy(&slice[..end]).trim().to_string()
}

/// Parsed `UBX-NAV-PVT` (0x01 0x07) navigation solution.
#[derive(Debug, Clone, Copy)]
pub struct NavPvtInfo {
    pub fix_type: u8,
    pub gnss_fix_ok: bool,
    /// Carrier phase range solution status from `flags` bits 7..6:
    /// `0` = no carrier phase, `1` = RTK Float, `2` = RTK Fixed.
    pub carr_soln: u8,
    pub num_sv: u8,
    pub lon_deg: f64,
    pub lat_deg: f64,
    pub height_m: f64,
    pub h_acc_m: f64,
    /// Ground speed (2-D) in meters/second (`gSpeed`).
    pub ground_speed_mps: f64,
    /// Heading of motion (2-D) in degrees (`headMot`).
    pub heading_deg: f64,
}

impl NavPvtInfo {
    pub fn parse(payload: &[u8]) -> Option<Self> {
        if payload.len() < 92 {
            return None;
        }
        let fix_type = payload[20];
        let flags = payload[21];
        let gnss_fix_ok = (flags & 0x01) != 0;
        let carr_soln = (flags >> 6) & 0x03;
        let num_sv = payload[23];
        let lon = i32::from_le_bytes(payload[24..28].try_into().ok()?);
        let lat = i32::from_le_bytes(payload[28..32].try_into().ok()?);
        let height_mm = i32::from_le_bytes(payload[32..36].try_into().ok()?);
        let h_acc_mm = u32::from_le_bytes(payload[40..44].try_into().ok()?);
        let g_speed_mms = i32::from_le_bytes(payload[60..64].try_into().ok()?);
        let head_mot_1e5 = i32::from_le_bytes(payload[64..68].try_into().ok()?);

        Some(Self {
            fix_type,
            gnss_fix_ok,
            carr_soln,
            num_sv,
            lon_deg: (lon as f64) * 1e-7,
            lat_deg: (lat as f64) * 1e-7,
            height_m: (height_mm as f64) * 1e-3,
            h_acc_m: (h_acc_mm as f64) * 1e-3,
            ground_speed_mps: (g_speed_mms.max(0) as f64) * 1e-3,
            heading_deg: (head_mot_1e5 as f64) * 1e-5,
        })
    }
}

/// Parsed `UBX-NAV-SVIN` (0x01 0x3B) Survey-In status.
#[derive(Debug, Clone, Copy)]
pub struct NavSvinInfo {
    pub dur_s: u32,
    pub mean_acc_m: f64,
    pub obs: u32,
    pub valid: bool,
    pub active: bool,
}

impl NavSvinInfo {
    pub fn parse(payload: &[u8]) -> Option<Self> {
        if payload.len() < 40 {
            return None;
        }
        let dur_s = u32::from_le_bytes(payload[8..12].try_into().ok()?);
        let mean_acc_01mm = u32::from_le_bytes(payload[28..32].try_into().ok()?);
        let obs = u32::from_le_bytes(payload[32..36].try_into().ok()?);
        let valid = payload[36] != 0;
        let active = payload[37] != 0;
        Some(Self {
            dur_s,
            mean_acc_m: (mean_acc_01mm as f64) * 1e-4,
            obs,
            valid,
            active,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ubx_mon_ver_poll_checksum() {
        let frame = ubx_frame(0x0A, 0x04, &[]);
        assert_eq!(frame, vec![0xB5, 0x62, 0x0A, 0x04, 0x00, 0x00, 0x0E, 0x34]);
    }

    #[test]
    fn cfg_valset_encoding() {
        let pkt = ubx_cfg_valset(
            LAYER_RAM,
            &[
                (KEY_UART1INPROT_UBX, ValValue::Bool(true)),
                (KEY_UART1_BAUDRATE, ValValue::U4(115200)),
            ],
        );
        // Header (6) + valset hdr (4) + (4+1) + (4+4) + checksum (2) = 25 bytes
        assert_eq!(pkt.len(), 25);
        assert_eq!(&pkt[0..4], &[0xB5, 0x62, 0x06, 0x8A]);
    }

    #[test]
    fn nav_pvt_parses_rtk_speed_and_heading() {
        let mut payload = [0u8; 92];
        payload[20] = 3; // 3D fix
        payload[21] = 0x01 | (2 << 6); // gnssFixOK + RTK Fixed (carrSoln = 2)
        payload[23] = 24; // numSV
        payload[24..28].copy_from_slice(&(762_700_290i32).to_le_bytes()); // 76.2700290 deg
        payload[28..32].copy_from_slice(&(99_541_050i32).to_le_bytes()); // 9.9541050 deg
        payload[32..36].copy_from_slice(&(12_500i32).to_le_bytes()); // 12.5 m
        payload[40..44].copy_from_slice(&(14u32).to_le_bytes()); // 0.014 m
        payload[60..64].copy_from_slice(&(5_500i32).to_le_bytes()); // 5.5 m/s
        payload[64..68].copy_from_slice(&(16_850_000i32).to_le_bytes()); // 168.5 deg

        let pvt = NavPvtInfo::parse(&payload).expect("valid NAV-PVT");
        assert_eq!(pvt.fix_type, 3);
        assert!(pvt.gnss_fix_ok);
        assert_eq!(pvt.carr_soln, 2);
        assert_eq!(pvt.num_sv, 24);
        assert!((pvt.lon_deg - 76.270029).abs() < 1e-7);
        assert!((pvt.lat_deg - 9.954105).abs() < 1e-7);
        assert!((pvt.height_m - 12.5).abs() < 1e-6);
        assert!((pvt.h_acc_m - 0.014).abs() < 1e-6);
        assert!((pvt.ground_speed_mps - 5.5).abs() < 1e-6);
        assert!((pvt.heading_deg - 168.5).abs() < 1e-5);
    }
}
