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

0.17.0 is a cohesive UI redesign based on an audit by three multimodal models:
consistent Aurora/Clay tokens and AA-contrast secondary text, a calmer Simple Home
without duplicate metrics, compact strategies and tabbed services, auto-select
presets, collapsible technical details, a 780×520 layout and a compact 372×396 tray.
Bypass logic, components, profiles and the data format are unchanged.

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
| 🛡 **MankaHubd service** | Keeps the engine, Telegram proxy and local DNS resolvers alive without an open window; the GUI controls them without UAC. |
| 🧠 **AI Smart DNS & Meta Horizon DNS** | Verified providers for ChatGPT, Gemini, Claude and others, plus clean DoH for Meta Horizon Link. One shared loopback `dnsproxy`; each feature owns its own NRPT rule, snapshot and switch. Adapter DNS, hosts and IPv6 are not changed. |
| 🖥 **Apps and profiles** | Local scan of installed programs, known network profiles (Discord, Steam, Chrome, Meta Horizon Link, Telegram) and targeted selection for an app. App-triggered bypass automation now lives in the same tab. |
| 🎛 **Compact tray** | Power, quick strategy selection, a real site availability check, Telegram and WARP switches, monitor/settings shortcuts and Quit — no copy of the main window. |
| 🌍 **Three UI languages** | Русский, English, українська. |

## What's new in 0.17.0

- **One Aurora/Clay design system.** Actions use the theme accent while success uses a separate mint/emerald family. Clay secondary text now passes WCAG AA (4.93–5.56:1); radii and buttons were aligned, and status colors in Diagnostics and Components were fixed.
- **Simple Home and 780×520.** Duplicate strategy/score blocks were removed from the Zapret card, active state uses mint, and the metric is labeled “Bypass health”. At 780×520 component actions and the theme switch stay available, the dock gets a safe area, and Settings tabs scroll horizontally.
- **Selection, strategies and services.** Auto-select gained Fast / Balanced / Full presets. Strategies are compact rows with human-readable catalog names, a green active row and delete behind “⋯” with confirmation. Services became a full-width list with Common / Separate profiles tabs.
- **Less technical noise.** Telegram's “New” secret action is explicit and expert fields collapse; three AI banners merged into one checklist; long WARP notes collapse; Diagnostics prioritizes “Check again” and turns counters into filters; Monitor gained axes, units, grid and process search.
- **Tray, wizard and logs.** The tray is compact (372×396) with full strategy names and the shared accent; the wizard antivirus warning collapses into Details with path copy; log lines can be copied individually and component updates show the last check time.

## What's new in 0.16.0

- **Settings can no longer be lost silently.** A corrupt `settings.json` stays
  in place, is copied for inspection, and the UI shows a recovery banner until
  the user explicitly restores or resets. Every changed save keeps the previous
  valid file as `settings.json.bak`. Startup only rewrites files when content
  actually changed.
- **Simpler, safer DNS.** The old system DNS/DoH, hosts editor and IPv6 stack are
  gone. Existing `dns_backup` / IPv6 changes are restored on upgrade, service
  start and uninstall. AI Smart DNS and Meta Horizon DNS now share one verified
  `dnsproxy` on `127.61.0.1:53`, while NRPT rules, snapshots and toggles remain
  independent so disabling one never breaks the other.
- **Less duplication and wasted work.** NRPT planning has one implementation,
  `ai.rs` is split by task, the named-pipe service caps request size, logs rotate
  to `.old` instead of being erased, and unchanged lists/settings are not
  rewritten. Dead commands were removed and dependency versions aligned.
- **A practical tray.** The Telegram switch no longer gets a second knob from
  the global `.switch` style. The tray now offers the active engine's strategy
  selector and a real Check button that runs the watchdog and shows its result.

## What's new in 0.15.0

- **Apps tab.** Manka scans installed programs and honestly reports known network
  profiles and unknown apps without a fake status. Known apps can run targeted
  auto-selection and save their own profile.
- **Per-app automation.** Bypass-while-running rules moved next to the apps and
  keep working as before.
- **Faster and stable.** Scheduled checks refresh only the needed DNS profiles;
  saved strategies, custom services, AI and Meta DNS survive upgrades.

## Screenshots

Captured from the live 0.17.0 app at 1180×800.

| Simple · Aurora | Simple · Clay |
|:---:|:---:|
| ![Simple Aurora](docs/screenshots/home.png) | ![Simple Clay](docs/screenshots/home-light.png) |

| Advanced · Home | Auto-select presets |
|:---:|:---:|
| ![Advanced Home](docs/screenshots/advanced.png) | ![Auto-select](docs/screenshots/auto.png) |

| Strategies: compact rows | Services: common / separate profiles |
|:---:|:---:|
| ![Strategies](docs/screenshots/strategies.png) | ![Services](docs/screenshots/services.png) |

| Telegram proxy | Settings · Clay |
|:---:|:---:|
| ![Telegram](docs/screenshots/telegram.png) | ![Settings](docs/screenshots/settings.png) |

| Diagnostics | Components |
|:---:|:---:|
| ![Diagnostics](docs/screenshots/doctor.png) | ![Components](docs/screenshots/components.png) |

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
- The `MankaHubd` SYSTEM service owns the engines, Telegram proxy and local DNS
  resolvers; the GUI starts without UAC when the service is installed. Custom
  strategies, store kits and system-changing actions still need administrator rights.
- Manka does not change adapter DNS, the hosts file or IPv6 policy: AI and Meta DNS
  use loopback listeners and Manka-owned NRPT rules. Legacy `dns_backup` / IPv6
  changes are restored on upgrade, service start and uninstall.
- Per-process packet filtering/TUN and Xray are not managed; use WARP split tunnel for
  destination-based routing and ByeDPI SOCKS5 for local apps.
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
