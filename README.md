<h1><img src="desktop/assets/logo.png" alt="marsua" width="36" height="36" align="absmiddle" />&nbsp; marsua</h1>

**English** · [Українська](README.uk.md)

Local-first monitor for **Marstek Venus E GEN 3.0** with matching **Windows desktop** and **Android** apps.

> **Disclaimer:** `marsua` is **not** a full replacement for the official Marstek mobile app. It is a lightweight, more convenient local monitor for everyday telemetry, quick mode switching, charts, and outage tracking. Initial station setup, firmware updates, Wi-Fi configuration, and safety-sensitive settings (such as UPS Charge Power) should still be done in the official Marstek app.

It talks directly to the station over local UDP using a dynamic client port (never binds port `30000`), with no cloud required. An optional HTTP bridge built into the desktop app lets the Android app share live telemetry and 48-hour history with zero extra UDP load on the station — and automatically falls back to direct UDP when the PC is offline or unreachable.

## Screenshots

<table>
  <tr>
    <th align="center">Desktop (Windows)</th>
    <th align="center">Android (via PC bridge)</th>
  </tr>
  <tr>
    <td align="center" valign="middle"><img src="screenshots/desktop.png" alt="marsua desktop" width="600" /></td>
    <td align="center" valign="middle"><img src="screenshots/android.jpg" alt="marsua android" width="240" /></td>
  </tr>
</table>

## Repository Structure

```text
marsua/
├── desktop/    # Rust + eframe/egui (Windows tray app + built-in HTTP bridge)
└── android/    # Kotlin + Jetpack Compose (foreground monitoring + bridge client)
```

## Shared Features

- Live **SoC**, usable/BMS capacity, temperature, SOH, charge/discharge flags, backup (`offgrid`) and grid (`ongrid`) power
- Quick mode control: `UPS`, `Auto`, `AI`, `Passive` (with confirmation feedback; UPS charge power is shown read-only)
- **48-hour persisted history** (`history.jsonl`) with interactive power and SoC charts (`15m`, `1h`, `6h`, `All`)
- **Grid bypass estimation** and energy-balance **`Since last grid`** tracking resilient to `null` polls, counter rollovers, clock jumps, and polling gaps (`~` prefix + gap interval hint when estimated)
- Local **DoD reserve** scaling (`Est. runtime` and optional usable SoC %) — does not modify station settings
- **English / Ukrainian** (`EN` / `UA`) UI

---

## Prerequisites

1. In the official **Marstek mobile app**, open your station settings and enable **Open API / Local API** (UDP port **`30000`**).
   *(If the option is missing, update the station firmware first.)*
2. Make sure the PC / phone running `marsua` is on the **same local network (LAN)** as the station.
3. *(Recommended)* Assign a **static IP / DHCP reservation** to the station in your router so its address doesn't change.

---

## Syncing Desktop + Android (HTTP Bridge)

Using both apps together through the desktop HTTP bridge keeps **one single UDP poller** talking to the station, while both screens stay synchronized with the same live state and 48-hour history.

### 1. Desktop setup (`marsua.exe`)

1. Open **Settings** on the desktop app.
2. Make sure the station IP (`default: 192.168.1.100`) and UDP port (`30000`) are configured and polling works.
3. Enable **Enable local HTTP bridge (for Android app)**.
4. Keep the default **Bridge HTTP port** (`30080`) or choose another port (`≥ 1024`).
5. *(Recommended)* Set a **Bridge token** if your LAN is shared — leave empty only on a trusted private network.
6. Click **Save & apply**. The bridge binds to `0.0.0.0:<port>`.
7. Allow inbound TCP traffic on the chosen port (e.g., `30080`) in **Windows Defender Firewall** for your **Private** network.
8. Find your PC's local IP address (`ipconfig` → `IPv4 Address`, e.g. `192.168.1.10`) or mDNS hostname (e.g. `my-pc.local`).

### 2. Android setup (`marsua.apk`)

1. Connect the phone to the **same Wi-Fi / LAN** as the PC.
2. Open **Settings** in the Android app.
3. Enter the same station IP/port (used for automatic UDP fallback when the PC is off).
4. Enable **Use PC HTTP bridge (auto-fallback to direct UDP)**.
5. Enter:
   - **PC IP / hostname** (e.g. `192.168.1.10` — `http://` and trailing slashes are stripped automatically)
   - **Bridge port** (must match the desktop app, default `30080`)
   - **Bridge token** (must match the desktop token if set)
6. Tap **Save & apply**.

When connected, the Android status badge switches to **`PC`**, and the Logs tab shows `Connected to PC bridge ... (zero UDP load)`.

### 3. How sync & fallback work

- **Initial connect:** Android pulls the full 48-hour history from `GET /history` and merges it into its local `history.jsonl` (deduplicated by exact timestamp).
- **Steady state:** Android polls `GET /state` and requests incremental history deltas via `GET /history?since=<ts_millis>`.
- **Commands:** **Refresh** and **Apply mode** are forwarded through `POST /refresh` and `POST /mode` so the desktop poller remains the single writer to the station.
- **Same calculations:** Both apps share identical `BypassTracker` and energy-balance `Since last grid` logic (handling `null` energy fields and polling gaps the same way).
- **Auto-fallback:** If the PC sleeps, shuts down, or its snapshot becomes stale, Android automatically falls back to direct UDP polling and retries the bridge after 60 seconds (or immediately on manual **Refresh** / network change).

### Bridge HTTP endpoints

| Method & Path | Purpose |
|---|---|
| `GET /state` | Current snapshot, polling metadata, pending mode, and mode feedback |
| `GET /history` | Full 48h history (`?since=<ts_millis>` for incremental updates) |
| `POST /refresh` | Trigger an immediate station poll on the PC |
| `POST /mode` | Send a mode change command (`{ "mode": "...", ... }`) |

If a bridge token is configured, clients must pass it in the `X-Marsua-Token` header.

---

## Building from Source

### Desktop (Windows / Rust)

```powershell
cd desktop
cargo test
cargo build --release
# Output: desktop/target/release/marsua.exe
```

Runtime config and 48h history are stored locally in `%APPDATA%\marsua\` (`config.json`, `history.jsonl`).

### Android (Kotlin / Gradle)

Requirements: JDK 17+ and Android SDK (API 37).

1. Create `android/local.properties` (ignored by git):
   ```properties
   sdk.dir=C:\\path\\to\\Android\\Sdk
   ```
2. Run unit tests:
   ```powershell
   cd android
   .\gradlew.bat testDebugUnitTest
   ```
3. Build release APK:
   ```powershell
   .\gradlew.bat assembleRelease
   # Output: android/release/marsua.apk
   ```

To produce a **signed** release APK, pass your own keystore credentials via environment variables or `android/local.properties`:
`MARS_KEYSTORE_PATH`, `MARS_KEYSTORE_PASSWORD`, `MARS_KEY_ALIAS`, `MARS_KEY_PASSWORD`. Never commit keystores or `local.properties`.

## Notes on Local Data

This project is designed for private local networks. It stores no cloud credentials and sends no telemetry externally. Because `history.jsonl` and `config.json` contain your station IP and usage history, and `android/local.properties` / `*.jks` contain signing secrets, all of them are excluded via `.gitignore`.

## Maintenance

This is a personal project built specifically for **Marstek Venus E GEN 3.0**. Support for other stations is not planned, and bug fixes will only be made if I run into them myself.
