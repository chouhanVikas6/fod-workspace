use crate::protocol::ubx::fletcher8;
use bytes::Bytes;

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

impl Default for StreamDemux {
    fn default() -> Self {
        Self::new()
    }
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
                    if (2..=1023).contains(&payload_len) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::ubx::ubx_frame;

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
}
