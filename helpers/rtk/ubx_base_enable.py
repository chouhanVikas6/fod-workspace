import io
import struct
import time
import serial
from pyubx2 import UBXReader, NMEA_PROTOCOL, UBX_PROTOCOL, RTCM3_PROTOCOL


PORT = "COM5"
BAUD = 115200
PROT_FILTER = NMEA_PROTOCOL | UBX_PROTOCOL | RTCM3_PROTOCOL

# Fixed Base Coordinates (decimal degrees and ellipsoidal height in meters)
LAT_DEG = 28.50975833
LON_DEG = 77.37401944
HEIGHT_M = 229.05


def split_deg_hp(deg: float) -> tuple[int, int]:
    """Split decimal degrees into u-blox LAT/LON (1e-7 deg, I4) and LAT_HP/LON_HP (1e-9 deg, I1)."""
    main = int(deg * 1e7)
    hp = int(round((deg - main * 1e-7) * 1e9))
    hp = max(-99, min(99, hp))
    return main, hp


def split_height_hp(alt_m: float) -> tuple[int, int]:
    """Split meters into u-blox HEIGHT (cm, I4) and HEIGHT_HP (0.1 mm, I1)."""
    main = int(alt_m * 100.0)
    hp = int(round((alt_m - main * 0.01) * 10000.0))
    hp = max(-99, min(99, hp))
    return main, hp


def ubx_frame(msg_cls: int, msg_id: int, payload: bytes = b"") -> bytes:
    header = struct.pack("<BBBBH", 0xB5, 0x62, msg_cls, msg_id, len(payload))
    body = header[2:] + payload
    ck_a = 0
    ck_b = 0
    for b in body:
        ck_a = (ck_a + b) & 0xFF
        ck_b = (ck_b + ck_a) & 0xFF
    return header + payload + bytes([ck_a, ck_b])


def read_packets(ser: serial.Serial, duration: float):
    end_time = time.monotonic() + duration
    buf = bytearray()
    while time.monotonic() < end_time:
        waiting = ser.in_waiting
        if waiting > 0:
            chunk = ser.read(waiting)
            if chunk:
                buf.extend(chunk)
        else:
            time.sleep(0.03)

    s = io.BytesIO(bytes(buf))
    ubr = UBXReader(s, protfilter=PROT_FILTER, quitonerror=0)
    ubx_counts = {}
    rtcm_counts = {}
    rtcm_bytes = 0
    samples = {}

    while s.tell() < len(buf):
        pos = s.tell()
        try:
            raw, m = ubr.read()
            if m is not None:
                ident = getattr(m, "identity", str(type(m)))
                if raw and raw[0] == 0xD3:
                    rtcm_counts[ident] = rtcm_counts.get(ident, 0) + 1
                    rtcm_bytes += len(raw)
                else:
                    ubx_counts[ident] = ubx_counts.get(ident, 0) + 1
                    if ident in ("NAV-PVT", "NAV-SVIN", "ACK-ACK", "ACK-NAK", "CFG-VALGET"):
                        samples[ident] = m
        except Exception:
            pass
        if s.tell() <= pos:
            s.read(1)

    return len(buf), ubx_counts, rtcm_counts, rtcm_bytes, samples


def main():
    with serial.Serial(PORT, BAUD, timeout=0.2, write_timeout=1.0) as ser:
        # 1) Configure Fixed Base (LLH from user's u-center 2 screenshot) + RTCM3 on UART1 (RAM+BBR)
        # version=0, layers=0x03 (RAM=1 | BBR=2), reserved=0x0000
        lat_i4, lat_hp = split_deg_hp(LAT_DEG)
        lon_i4, lon_hp = split_deg_hp(LON_DEG)
        h_cm, h_hp = split_height_hp(HEIGHT_M)

        pl = bytearray([0x00, 0x03, 0x00, 0x00])
        items = [
            (0x20030001, struct.pack("<B", 2)),          # CFG-TMODE-MODE = 2 (FIXED)
            (0x20030002, struct.pack("<B", 1)),          # CFG-TMODE-POS_TYPE = 1 (LLH)
            (0x40030009, struct.pack("<i", lat_i4)),     # CFG-TMODE-LAT (1e-7 deg)
            (0x4003000a, struct.pack("<i", lon_i4)),     # CFG-TMODE-LON (1e-7 deg)
            (0x4003000b, struct.pack("<i", h_cm)),       # CFG-TMODE-HEIGHT (cm)
            (0x2003000c, struct.pack("<b", lat_hp)),     # CFG-TMODE-LAT_HP (1e-9 deg)
            (0x2003000d, struct.pack("<b", lon_hp)),     # CFG-TMODE-LON_HP (1e-9 deg)
            (0x2003000e, struct.pack("<b", h_hp)),       # CFG-TMODE-HEIGHT_HP (0.1 mm)
            (0x4003000f, struct.pack("<I", 50000)),      # CFG-TMODE-FIXED_POS_ACC = 5.0 m (0.1 mm)
            (0x10740004, struct.pack("<B", 1)),          # CFG-UART1OUTPROT-RTCM3X = 1
            (0x209102be, struct.pack("<B", 5)),          # RTCM-1005-UART1 = every 5 epochs
            (0x2091035f, struct.pack("<B", 1)),          # RTCM-1074-UART1 = 1
            (0x20910369, struct.pack("<B", 1)),          # RTCM-1094-UART1 = 1
            (0x2091036e, struct.pack("<B", 1)),          # RTCM-1124-UART1 = 1
        ]
        for kid, val in items:
            pl.extend(struct.pack("<I", kid))
            pl.extend(val)

        ser.reset_input_buffer()
        ser.write(ubx_frame(0x06, 0x8A, bytes(pl)))
        ser.flush()

        _, ubx_ack, _, _, ack_samples = read_packets(ser, 1.5)
        print("CFG-VALSET ACK-ACK:", ubx_ack.get("ACK-ACK", 0), "ACK-NAK:", ubx_ack.get("ACK-NAK", 0))
        if "ACK-NAK" in ack_samples:
            print("NAK details:", ack_samples["ACK-NAK"])

        # 2) Listen for 6.0 seconds to verify live RTCM3 output + NAV-PVT
        ser.reset_input_buffer()
        ser.write(ubx_frame(0x01, 0x07, b""))  # poll NAV-PVT
        ser.flush()
        raw_n, ubx_c, rtcm_c, rtcm_b, samples = read_packets(ser, 6.0)
        print(f"6s capture: raw_bytes={raw_n}, rtcm_bytes={rtcm_b} (~{rtcm_b/6.0:.1f} B/s)")
        print("UBX counts:", ubx_c)
        print("RTCM3 counts:", rtcm_c)
        if "NAV-PVT" in samples:
            m = samples["NAV-PVT"]
            print(
                "NAV-PVT:",
                f"fixType={getattr(m, 'fixType', None)}",
                f"gnssFixOk={getattr(m, 'gnssFixOk', None)}",
                f"numSV={getattr(m, 'numSV', None)}",
                f"hAcc={getattr(m, 'hAcc', None)}",
            )


if __name__ == "__main__":
    main()
