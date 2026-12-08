# NTP Time Synchronization with Chrony (3 Ubuntu PCs)

Use **Chrony** (`chrony` daemon) across all three Ubuntu PCs: configure **PC 1** as the local LAN NTP time server (syncing upstream if internet is available, or using local/hardware clock fallback if isolated), and configure **PC 2** and **PC 3** to sync directly from **PC 1** over your local network. This keeps all three machines tightly aligned even on an offline or air-gapped LAN, avoids big clock jumps via gradual slewing, and works across Ubuntu versions.

---

## 1. Choose Your Network Setup

- **LAN has internet access:** PC 1 pulls from reliable NTP pools (or local/GNSS/PTP sources) and serves time to PC 2 and PC 3.
- **Offline / isolated LAN:** PC 1 acts as the primary local reference (using local stratum or an internal/GPS/PTP source) and serves PC 2 and PC 3 so all three stay mutually synchronized.

---

## 2. Configure PC 1 (Local Time Server)

1. **Install `chrony` and check its service status:**

   ```bash
   sudo apt update
   sudo apt install -y chrony
   sudo systemctl enable --now chrony
   ```

   **Verification:** Run `systemctl is-active chrony` and confirm it outputs `active`.

2. **Find PC 1's local IPv4 address on the LAN interface:**

   ```bash
   ip -4 addr show scope global
   ```

   **Verification:** Note the IPv4 address (for example, `192.168.1.10`) and ensure PC 2 and PC 3 can reach it over UDP port `123`.

3. **Edit `/etc/chrony/chrony.conf` to allow clients on your subnet** (adjust `192.168.1.0/24` to match your LAN):

   ```text
   # Upstream NTP servers (comment out if completely offline)
   pool pool.ntp.org iburst maxsources 4

   # Allow PC 2 and PC 3 on the local subnet to query time
   allow 192.168.1.0/24

   # Optional: if completely offline with no external/hardware source,
   # allow PC 1 to serve its own clock at stratum 10:
   # local stratum 10

   # Gradual slewing rather than sudden jumps for small offsets
   makestep 1.0 3
   ```

4. **Restart `chrony` and open UDP port `123` if `ufw` is enabled:**

   ```bash
   sudo systemctl restart chrony
   sudo ufw allow 123/udp
   ```

   **Verification:** Run `chronyc tracking` and confirm `chrony` is running and reporting stratum and offset values.

---

## 3. Configure PC 2 and PC 3 (Clients Syncing to PC 1)

Repeat these steps on both **PC 2** and **PC 3** (replacing `192.168.1.10` with PC 1's actual IP):

1. **Install and start `chrony`:**

   ```bash
   sudo apt update
   sudo apt install -y chrony
   sudo systemctl enable --now chrony
   ```

   **Verification:** Run `systemctl is-active chrony` and confirm it outputs `active`.

2. **Point PC 2 and PC 3 to PC 1 in `/etc/chrony/chrony.conf`** (add a `server` line for PC 1; comment out external `pool` lines if you want strict LAN-only sync):

   ```text
   server 192.168.1.10 iburst minpoll 4 maxpoll 6
   makestep 1.0 3
   ```

3. **Restart `chrony` and verify synchronization:**

   ```bash
   sudo systemctl restart chrony
   chronyc sources -v
   chronyc tracking
   ```

   **Verification:** In `chronyc sources -v`, look for `^*` (or `^+`) next to PC 1's IP address, and check `chronyc tracking` to confirm `System time` offset is small and stabilizing.

---

## 4. Check System Clock & Time Zone

- Ensure all three PCs use the same time zone (`timedatectl`) so local timestamps match across logs and UIs, while internal system clocks run in UTC.
- If hardware clocks (RTC) drift badly between reboots, `chrony` can maintain drift compensation automatically in `/var/lib/chrony/chrony.drift`.
- If millisecond or sub-millisecond synchronization is needed rather than typical NTP accuracy, consider PTP (`linuxptp` / `ptp4l`) over wired Ethernet with hardware timestamping support.
