use bytes::Bytes;

// Standard u-blox Gen 9 / 10 / 20 (HPG) CFG-VALSET key IDs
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

/// Standard RTCM3 CRC-24Q (polynomial `0x1864CFB`, init `0`).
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

#[derive(Debug, Clone)]
pub enum StreamFrame {
    Ubx {
        cls: u8,
        id: u8,
        payload: Vec<u8>,
    },
    Rtcm3 {
        msg_type: u16,
        raw: Bytes,
    },
}

/// Incremental demultiplexer for mixed UBX + RTCM3 + NMEA/noise serial streams.
pub struct StreamDemux {
    buf: Vec<u8>,
}

impl StreamDemux {
    pub fn new() -> Self {
        Self {
            buf: Vec::with_capacity(8192),
        }
    }

    pub fn push(&mut self, chunk: &[u8]) -> Vec<StreamFrame> {
        self.buf.extend_from_slice(chunk);
        // Guard against unbounded buffer growth on pure garbage streams
        if self.buf.len() > 65536 {
            let keep = self.buf.len().saturating_sub(8192);
            self.buf.drain(..keep);
        }

        let mut frames = Vec::new();
        let mut idx = 0usize;

        while idx < self.buf.len() {
            let b = self.buf[idx];

            // Candidate UBX frame: 0xB5 0x62
            if b == 0xB5 {
                if idx + 1 >= self.buf.len() {
                    break; // need more bytes
                }
                if self.buf[idx + 1] == 0x62 {
                    if idx + 6 > self.buf.len() {
                        break; // wait for header
                    }
                    let cls = self.buf[idx + 2];
                    let id = self.buf[idx + 3];
                    let payload_len =
                        u16::from_le_bytes([self.buf[idx + 4], self.buf[idx + 5]]) as usize;

                    // Sanity cap for UBX frame length
                    if payload_len > 8192 {
                        idx += 1;
                        continue;
                    }

                    let total_len = 6 + payload_len + 2;
                    if idx + total_len > self.buf.len() {
                        break; // wait for complete frame
                    }

                    let (ck_a, ck_b) = fletcher8(&self.buf[idx + 2..idx + 6 + payload_len]);
                    if ck_a == self.buf[idx + 6 + payload_len]
                        && ck_b == self.buf[idx + 7 + payload_len]
                    {
                        let payload = self.buf[idx + 6..idx + 6 + payload_len].to_vec();
                        frames.push(StreamFrame::Ubx { cls, id, payload });
                        idx += total_len;
                        continue;
                    } else {
                        // Bad checksum, resync
                        idx += 1;
                        continue;
                    }
                }
            }

            // Candidate RTCM3 frame: 0xD3, followed by 6 zero bits + 10-bit length
            if b == 0xD3 {
                if idx + 3 > self.buf.len() {
                    break; // wait for header
                }
                if (self.buf[idx + 1] & 0xFC) == 0 {
                    let payload_len = (((self.buf[idx + 1] & 0x03) as usize) << 8)
                        | (self.buf[idx + 2] as usize);
                    let total_len = 3 + payload_len + 3;
                    if payload_len >= 2 && payload_len <= 1023 {
                        if idx + total_len > self.buf.len() {
                            break; // wait for complete frame
                        }
                        let expected_crc = rtcm3_crc24q(&self.buf[idx..idx + 3 + payload_len]);
                        let actual_crc = ((self.buf[idx + 3 + payload_len] as u32) << 16)
                            | ((self.buf[idx + 4 + payload_len] as u32) << 8)
                            | (self.buf[idx + 5 + payload_len] as u32);
                        if expected_crc == actual_crc {
                            let msg_type = (((self.buf[idx + 3] as u16) << 4)
                                | ((self.buf[idx + 4] as u16) >> 4))
                                & 0x0FFF;
                            let raw = Bytes::copy_from_slice(&self.buf[idx..idx + total_len]);
                            frames.push(StreamFrame::Rtcm3 { msg_type, raw });
                            idx += total_len;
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
        frames
    }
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

#[derive(Debug, Clone, Copy)]
pub struct NavPvtInfo {
    pub fix_type: u8,
    pub gnss_fix_ok: bool,
    pub num_sv: u8,
    pub lon_deg: f64,
    pub lat_deg: f64,
    pub height_m: f64,
    pub h_acc_m: f64,
}

impl NavPvtInfo {
    pub fn parse(payload: &[u8]) -> Option<Self> {
        if payload.len() < 92 {
            return None;
        }
        let fix_type = payload[20];
        let gnss_fix_ok = (payload[21] & 0x01) != 0;
        let num_sv = payload[23];
        let lon = i32::from_le_bytes(payload[24..28].try_into().ok()?);
        let lat = i32::from_le_bytes(payload[28..32].try_into().ok()?);
        let height_mm = i32::from_le_bytes(payload[32..36].try_into().ok()?);
        let h_acc_mm = u32::from_le_bytes(payload[40..44].try_into().ok()?);

        Some(Self {
            fix_type,
            gnss_fix_ok,
            num_sv,
            lon_deg: (lon as f64) * 1e-7,
            lat_deg: (lat as f64) * 1e-7,
            height_m: (height_mm as f64) * 1e-3,
            h_acc_m: (h_acc_mm as f64) * 1e-3,
        })
    }
}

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
    fn rtcm3_crc_and_demux_roundtrip() {
        // Construct a valid RTCM3 1005-type frame (msg_type = 1005 = 0x3ED)
        // First 12 bits of payload: 0x3ED -> byte0 = 0x3E, byte1 high nibble = 0xD0
        let payload = vec![0x3E, 0xD0, 0x01, 0x02, 0x03, 0x04];
        let mut rtcm = vec![0xD3, 0x00, payload.len() as u8];
        rtcm.extend_from_slice(&payload);
        let crc = rtcm3_crc24q(&rtcm);
        rtcm.push(((crc >> 16) & 0xFF) as u8);
        rtcm.push(((crc >> 8) & 0xFF) as u8);
        rtcm.push((crc & 0xFF) as u8);

        let ubx = ubx_frame(0x0A, 0x04, &[]);

        // Mix garbage + UBX + corrupted RTCM + valid RTCM across split chunks
        let mut corrupt_rtcm = rtcm.clone();
        corrupt_rtcm[4] ^= 0xFF;

        let mut stream = Vec::new();
        stream.extend_from_slice(b"GARBAGE$GPGGA,123\r\n");
        stream.extend_from_slice(&ubx);
        stream.extend_from_slice(&corrupt_rtcm);
        stream.extend_from_slice(&rtcm);

        let mut demux = StreamDemux::new();
        let mut out = Vec::new();
        for chunk in stream.chunks(5) {
            out.extend(demux.push(chunk));
        }

        assert_eq!(out.len(), 2);
        match &out[0] {
            StreamFrame::Ubx { cls, id, payload } => {
                assert_eq!((*cls, *id, payload.len()), (0x0A, 0x04, 0));
            }
            _ => panic!("expected UBX frame first"),
        }
        match &out[1] {
            StreamFrame::Rtcm3 { msg_type, raw } => {
                assert_eq!(*msg_type, 1005);
                assert_eq!(raw.as_ref(), rtcm.as_slice());
            }
            _ => panic!("expected RTCM3 frame second"),
        }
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
}
