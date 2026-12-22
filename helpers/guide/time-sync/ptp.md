Tier 1: Main PC → All Vision PCs (Inter-PC Sync)

Sync every Vision PC's CLOCK_REALTIME to the Main PC over the wired inter-PC Ethernet switch:

Option A — PTP (linuxptp, Recommended: < 50 µs accuracy):
If your inter-PC NICs support hardware timestamping (ethtool -T <lan_iface>):

Main PC:
phc2sys -s CLOCK_REALTIME -c <lan_iface> -O 0 -m (pushes Main PC clock to LAN NIC)
ptp4l -i <lan_iface> -m -H --masterOnly=1 (serves PTP Master on inter-PC LAN)
Each Vision PC:
ptp4l -i <lan_iface> -m -H -s (PTP Slave on inter-PC LAN)
phc2sys -s <lan_iface> -c CLOCK_REALTIME -O 0 -m (syncs Vision PC system clock from LAN NIC)

Option B — Chrony NTP (Simpler: ~0.5–2 ms accuracy):
Use your existing ntp.md setup, with tighter polling on the Vision PCs:

text
server <MAIN_PC_IP> iburst minpoll 2 maxpoll 4
makestep 1.0 3   # only steps at boot; slews smoothly during mission
Tier 2: Each Vision PC → Its 10 LUCID Cameras (Hardware PTP)

Each Vision PC acts as PTP Master for its own camera-facing NIC(s):

Sync CLOCK_REALTIME → each camera NIC PHC (with -O 0 so there is no 37s TAI-UTC offset):
bash
sudo phc2sys -s CLOCK_REALTIME -c <cam_nic> -O 0 -m
Run ptp4l as Master on each camera NIC:
bash
sudo ptp4l -i <cam_nic> -m -H --masterOnly=1
(If a PC has multiple camera NICs, run one phc2sys + ptp4l pair per camera NIC; if cameras connect through a switch, use a PTP-aware switch for < 1 µs jitter.)
In camera_ingestor.cpp (Arena SDK):
Set PtpEnable = true and PtpSlaveOnly = true on all 10 cameras.
Block acquisition start until PtpStatus == "Slave" and |PtpOffsetFromMaster| < 50,000 ns.
Read pImage->GetTimestampNs() — every frame from all 30 cameras now has a hardware-latched UTC nanosecond timestamp on the same clock as the Main PC.
Tier 3: Software Pose Interpolation (Crucial for 60 FPS Localization)

Even with 0 µs clock error, RTK fixes arrive at 10–20 Hz (every 50–100 ms) while cameras run at 60 Hz (every 16.7 ms). Using "latest RTK pose" introduces up to 50–100 ms (~0.8–1.6 m) of lag error.

Keep a short time-ordered ring buffer of recent RTK poses (e.g., last 2 seconds of (timestamp_ms, lat, lon, heading, velocity)).
When localizing a detection with captured_at_ms, linearly interpolate (lat, lon, heading) between the two surrounding RTK poses at t_prev <= captured_at_ms <= t_next before projecting to WGS84.