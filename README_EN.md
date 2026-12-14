<p align="center">
  <img src="src-tauri/icons/icon.png" width="88" height="88" alt="Manka">
</p>

<h1 align="center">Manka for Windows</h1>

<p align="center">
  <b>DPI bypass, Telegram proxy and strategy auto-selection in one window.</b><br>
  Zapret 2 · Zapret legacy · TG WS Proxy · WinDivert
</p>

<p align="center">
  <a href="https://github.com/ivalushin0/Manka-UI/releases/latest">
    <img src="https://img.shields.io/badge/Download-Windows%20x64-2ea44f?style=for-the-badge&logo=windows11&logoColor=white" alt="Download for Windows">
  </a>
  <a href="README.md">
    <img src="https://img.shields.io/badge/%D0%A0%D1%83%D1%81%D1%81%D0%BA%D0%B8%D0%B9-README-5b6577?style=for-the-badge" alt="Русский README">
  </a>
</p>

<p align="center">
  <a href="https://github.com/ivalushin0/Manka-UI/releases"><img src="https://img.shields.io/github/v/release/ivalushin0/Manka-UI?label=release&color=2ea44f" alt="Release"></a>
  <a href="https://github.com/ivalushin0/Manka-UI/actions/workflows/ci.yml"><img src="https://github.com/ivalushin0/Manka-UI/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/ivalushin0/Manka-UI/releases"><img src="https://img.shields.io/github/downloads/ivalushin0/Manka-UI/total?label=downloads" alt="Downloads"></a>
  <a href="https://github.com/ivalushin0/Manka-UI/stargazers"><img src="https://img.shields.io/github/stars/ivalushin0/Manka-UI?label=%E2%98%85" alt="Stars"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-5b6577" alt="MIT"></a>
</p>

<p align="center">
  <img src="docs/screenshots/home.png" width="880" alt="Manka main window">
</p>

> **Download only from GitHub.** There are no mirrors, file-sharing copies or "repacks".
> If Manka is offered anywhere else, it is not us.

Manka is the desktop sibling of [Manka for Android](https://github.com/ivalushin0/manka).
The app implements no network trickery itself: it orchestrates the official engines
(`winws2.exe`, `winws.exe`, `ciadpi.exe`) and the `tg-ws-proxy-rs` proxy.

0.7.0 brings the unified **Pick & fix** screen: one auto-selection run chooses a
global strategy and automatically moves services such as Discord and X/LinkedIn
into dedicated profiles. Components and logs now live in Settings.
0.7.1 adds a full domain-list health check in **Settings → Bypass**.

## Features

| | |
|---|---|
| 🚀 **DPI bypass** | Runs `winws2`/`winws` as administrator with status, uptime and logs. |
| 🧭 **Strategy watchdog** | Health-checks the active strategy every 15 minutes. When your ISP tightens DPI, it re-runs auto-selection and applies the best result automatically. |
| 🩺 **Diagnostics** | One click: privileges, conflicts with GoodbyeDPI and other tools, the WinDivert driver, binary integrity, busy ports, autostart. Exports a redacted archive for issues. |
| 🧩 **Components as plugins** | The official [zapret-win-bundle](https://github.com/bol-van/zapret-win-bundle), [tg-ws-proxy-rs](https://github.com/valnesfjord/tg-ws-proxy-rs) and [ByeDPI](https://github.com/hufrea/byedpi) are installed from source with **Ed25519-signed manifests**, **SHA256 verification** and rollback; updates run through the LocalSystem service without UAC. |
| 🎯 **Auto-selection** | One run probes every built-in service and splits the result: a common strategy plus dedicated profiles for services that need another one. Discord is checked via its WebSocket gateway (`101`), YouTube via real `rr*.googlevideo.com` edges, Instagram via CDN WebP files. |
| 🎨 **Themes** | Aurora (dark) and Clay (light): the same interface with a switch in the header and Settings. |
| 🧱 **Bypass scopes** | "List only" keeps banks, games and government sites direct; "all traffic" helps with rare sites. |
| 📚 **Domain lists** | Built-in list + scheduled updates of external lists with mirrors. `manka-exclude.txt` keeps banks, AI services and remote-access tools untouched. |
| ✈️ **Telegram proxy** | Local MTProto proxy on `127.0.0.1:1443`, `tg://` link, Cloudflare route check. Independent of the bypass. |
| 🗂 **Tray and autostart** | Close to tray, grey icon when the bypass is down, Task Scheduler autostart without a UAC prompt. |
| 🌍 **Three UI languages** | Русский, English, українська. |

## What's new in 0.7.1

- **Full domain-list check.** Settings → Bypass → Domain lists shows how many
  domains are bypassed and how many stay direct. Quick checks 500 domains; full
  walks the whole `effective-hostlist` (about 81,000 entries) with progress and
  a Stop button.
- **Clear errors.** Domains without DNS are separated from network/TLS failures
  and hidden by default — they are usually dead sites. Real failures can be
  added to Services and get a targeted strategy with one click.
- **Nothing is rebuilt.** Existing strategies, profiles and lists stay as they
  are; the check only reads the list and reports.

## What's new in 0.7.0

- **One auto-selection run, no manual per-service loops.** It probes every
  built-in service and decides what stays on the common strategy and what gets a
  dedicated profile. Discord is verified with a real WebSocket handshake to
  `gateway.discord.gg` (expects `101`), not an HTTP response.
- **Services tab.** The left list is on the common strategy; the right list holds
  dedicated profiles with their strategy and percentage. Every link shows
  `1/1`, HTTP status and latency; opening “Links” runs the check.
- **One-click “Apply the split”.** Builds one `winws2` template: the common
  strategy plus narrow TLS profiles for Discord, general sites and custom sites.
  The rest of the traffic is untouched.
- **Components and logs moved to Settings.** The sidebar is now Home,
  Pick & fix, Telegram, WARP, Monitor, Diagnostics, Settings.
- **No list intersections.** Instagram and Facebook were removed from General,
  `fbcdn.net` is owned by Facebook, `discordapp.io` was added. Tests enforce that
  hostlist and exclude never overlap and target groups never share a URL.
- **Media checks preserved.** YouTube uses real video edges, Instagram uses WebP
  files, and the PAC still leaves media CDNs direct.

## Screenshots

Captured at 1180×800.

| Simple · Aurora | Simple · Clay |
|:---:|:---:|
| ![Simple Aurora](docs/screenshots/home.png) | ![Simple Clay](docs/screenshots/home-light.png) |

| Auto-select with the service split | Services: common and dedicated |
|:---:|:---:|
| ![Auto-select](docs/screenshots/advanced.png) | ![Services](docs/screenshots/services.png) |

| Settings |
|:---:|
| ![Settings](docs/screenshots/settings.png) |

## Quick start

1. **Download** the installer from the [releases page](https://github.com/ivalushin0/Manka-UI/releases/latest).
2. **Install** and launch Manka. Accept the UAC prompt — WinDivert cannot load otherwise.
3. Press the **power button** on the home screen. If the strategy does not fit your network,
   open **Auto-selection** and press "Start".

The installer puts everything into the folder chosen during installation (default
`C:\Program Files\Manka`): the app itself and a `data` folder next to it with components,
lists, settings and logs. Nothing is scattered across the user profile.

## How it works

```text
  browser / apps
          │
          ▼
   WinDivert (driver)  ◄── Zapret 2 / Zapret rules
          │
          ▼
   ISP without DPI blocks
```

Only one DPI engine is active at a time. The Telegram proxy runs separately and can be enabled
together with the bypass. Domain lists decide which sites get desynchronisation, and
`manka-exclude.txt` decides which sites are never touched.

<details>
<summary><b>Security</b></summary>

- TG WS Proxy and strategy kits are verified against the **SHA256 digests GitHub publishes**
  for every release asset; a mismatch aborts the install and deletes the file.
- The Zapret bundle is downloaded by an **immutable commit URL**, never a moving branch.
- The Doctor re-hashes installed executables to detect post-install tampering.
- Strict Content-Security-Policy in the WebView; all IPC commands validate their input.
- App updates are minisign-signed (`tauri-plugin-updater`).
- Settings are written atomically (`MoveFileEx` + `WRITE_THROUGH`); a corrupt file is backed up.

**Antivirus flags?** WinDivert and `winws.exe` are historically flagged as "HackTool/Riskware"
by some vendors — GoodbyeDPI and zapret GUIs get the same. Manka downloads them only from the
official repositories and verifies checksums; you can also build from source and compare.

**Kaspersky deletes files?** `winws2.exe` is publicly detected by Kaspersky as
`Riskware`/`VHO:Win32.Sdum` because of the WinDivert driver, and the unsigned installer gets a
zero reputation. Fix once: Kaspersky → Settings → Threats and Exclusions → trusted zone → add
`C:\Program Files\Manka` (the app and all its data live there — one folder is enough); restore
quarantined files and reinstall components. You can also report the false positive via
[Kaspersky VirusDesk](https://virusdesk.kaspersky.com).

</details>

<details>
<summary><b>Data location</b></summary>

`<install folder>\data` (default `C:\Program Files\Manka\data`; override with
`MANKA_DATA_DIR`): settings, presets, components, kits, lists, logs, auto-selection history,
store snapshot. Data from the old `%LOCALAPPDATA%\MankaData` is migrated automatically on the
first launch. Copy the whole folder to move to another PC. See
[docs/DATA.md](docs/DATA.md) for file formats.

</details>

<details>
<summary><b>Build from source</b></summary>

Requires: Windows 10/11 x64, Rust (MSVC), Node.js 20+, WebView2, Visual Studio Build Tools + Windows SDK.

```powershell
npm install
cd app; npm install; cd ..

# install components and activate a built-in strategy
cargo run -p manka-core --example setup

# run the app
.\node_modules\.bin\tauri.cmd dev
```

Build the installer:

```powershell
$env:CARGO_TARGET_DIR="$env:LOCALAPPDATA\manka-target"   # if the repo lives in cloud sync
.\node_modules\.bin\tauri.cmd build
# target\release\bundle\nsis\Manka_<version>_x64-setup.exe
```

</details>

<details>
<summary><b>Limitations</b></summary>

- **YouTube video** may need `ALT12` or WARP on some ISPs: the
  `rr*.googlevideo.com` CDN can be blocked by IP even when the page opens.
- **X/Twitter** stayed black without WARP on the test ISP; it opens through WARP.
  Instagram works through the normal bypass.
- The SYSTEM service `MankaHubd` owns the engines, Telegram proxy and local DNS; the GUI
  starts without UAC when the service is installed. Custom strategies, store kits and
  system DNS changes still require administrator rights.
- Per-app routing/TUN and Xray are not managed; use WARP split tunnel for destination-based
  routing and ByeDPI SOCKS5 for local apps.
- Code is Windows-first; cross-platform builds are untested.

</details>

## Documentation

| Document | Contents |
|---|---|
| [docs/DESKTOP.md](docs/DESKTOP.md) | desktop app architecture |
| [docs/DATA.md](docs/DATA.md) | data and file formats |
| [docs/LISTS.md](docs/LISTS.md) | bypass and exclusion lists |
| [docs/ARCHITECTURE-PROPOSAL.md](docs/ARCHITECTURE-PROPOSAL.md) | original design doc |

## License

Manka code - MIT. Components are distributed separately: zapret/zapret2 (MIT),
tg-ws-proxy-rs (MIT), ByeDPI (MIT), zapretgui presets (their authors' licenses),
CDPIUI-Store and kits - under their authors' licenses.
