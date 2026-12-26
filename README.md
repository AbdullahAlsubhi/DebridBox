<div align="center">

<img src="docs/images/logo.png" width="92" height="92" alt="DebridRelay Logo" />

<h1>DebridRelay</h1>

<p>
  <a href="https://abdullahalsubhi.github.io/DebridRelay/">
    <img src="https://img.shields.io/badge/WEBSITE-DEBRIDRELAY-151518?style=for-the-badge&logo=googlechrome&logoColor=E78A4E&labelColor=151518" alt="DebridRelay Website" />
  </a>
  <a href="https://github.com/AbdullahAlsubhi/DebridRelay/releases/latest">
    <img src="https://img.shields.io/github/v/release/AbdullahAlsubhi/DebridRelay?style=for-the-badge&label=RELEASES&color=151518&labelColor=151518&logo=github&logoColor=E78A4E" alt="Releases" />
  </a>
  <a href="https://x.com/DebridRelay">
    <img src="https://img.shields.io/badge/TWITTER_%2F_X-%40DebridRelay-151518?style=for-the-badge&logo=x&logoColor=EAE0CC&labelColor=151518" alt="Follow @DebridRelay on X" />
  </a>
  <a href="#quick-install">
    <img src="https://img.shields.io/badge/INSTALL-1--LINE-151518?style=for-the-badge&logo=windowsterminal&logoColor=E78A4E&labelColor=151518" alt="Quick Install" />
  </a>
  <a href="LICENSE">
    <img src="https://img.shields.io/badge/LICENSE-MIT-151518?style=for-the-badge&logo=opensourceinitiative&logoColor=D4BE98&labelColor=151518" alt="MIT License" />
  </a>
  <a href="https://ko-fi.com/debridrelay">
    <img src="https://img.shields.io/badge/SUPPORT-KO--FI-151518?style=for-the-badge&logo=kofi&logoColor=E78A4E&labelColor=151518" alt="Support on Ko-fi" />
  </a>
</p>

<p>
  <strong>A fast, native Rust + Tauri v2 desktop &amp; mobile client for multi-source search, Debrid cloud management, and high-speed multi-connection downloads.</strong><br />
  Lightweight and open-source — built for <strong>Windows, Linux, and Android</strong>.
</p>

<br />

<img src="docs/images/banner.png" width="100%" alt="DebridRelay — Multi-Source Search, Debrid Cloud Manager, and 32-Connection Rust Downloader" />

</div>

<br />

DebridRelay brings multi-source plugin search, Debrid cloud management, direct media playback, and a segmented Rust download manager into a single native desktop and mobile application. Query your configured search plugins or Torznab feeds with live **Instant Cached** status indicators, manage your cloud library across TorBox, Real-Debrid, AllDebrid, and Premiumize, stream directly to **VLC / mpv**, pull down files over up to **32 parallel connections** with SQLite-backed pause/resume, and auto-sync subtitles — all from one unified interface.

---

## Quick Install

### Windows (PowerShell — Recommended)

Run this one-liner in **PowerShell** to download the latest Windows release, verify its SHA-256 checksum, and install silently:

```powershell
irm https://raw.githubusercontent.com/AbdullahAlsubhi/DebridRelay/main/install.ps1 | iex
```

### Linux (AppImage)

```bash
curl -fsSL https://raw.githubusercontent.com/AbdullahAlsubhi/DebridRelay/main/install.sh | sh
```

### Direct Downloads

| Platform | Packages | Download |
|---|---|---|
| **Windows (x64)** | NSIS Installer (`*-setup.exe`) · MSI (`*.msi`) | [Latest Release](https://github.com/AbdullahAlsubhi/DebridRelay/releases/latest) |
| **Linux (x86_64)** | `*.AppImage` · `*.deb` (Debian/Ubuntu) · `*.rpm` (Fedora/RHEL/openSUSE) | [Latest Release](https://github.com/AbdullahAlsubhi/DebridRelay/releases/latest) |
| **Android (arm64-v8a)** | Signed `*_android_arm64-v8a.apk` (Android 7.0+) | [Latest Release](https://github.com/AbdullahAlsubhi/DebridRelay/releases/latest) |
| **Verification** | `SHA256SUMS.txt` | [Checksums](https://github.com/AbdullahAlsubhi/DebridRelay/releases/latest) |

---

## Screenshots

<table>
  <tr>
    <th width="50%" align="center">Instant-Cache Search</th>
    <th width="50%" align="center">qBittorrent Plugins &amp; Torznab Manager</th>
  </tr>
  <tr>
    <td><img src="docs/images/screen-search.png" alt="Instant-Cache Search displaying open-source Linux ISOs and Creative Commons 4K media with Search Plugins button" /></td>
    <td><img src="docs/images/screen-plugins.png" alt="Search Plugins modal supporting user-installed qBittorrent .py plugins and Torznab endpoints" /></td>
  </tr>
  <tr>
    <th align="center">Multi-Connection Rust Downloads, Packs &amp; Checksums</th>
    <th align="center">Debrid Cloud Manager &amp; Remote ZIP Browser</th>
  </tr>
  <tr>
    <td><img src="docs/images/screen-downloads.png" alt="16-connection parallel Rust downloader with collapsible multi-file packs, nested MD5 subfolder preservation, and Verified integrity badges" /></td>
    <td><img src="docs/images/screen-cloud.png" alt="Debrid Cloud manager with Play for videos, Browse ZIP for archives, Download, and file inspection" /></td>
  </tr>
  <tr>
    <th align="center">Unified Home Dashboard</th>
    <th align="center">Full Arabic RTL &amp; 8 Built-In Languages</th>
  </tr>
  <tr>
    <td><img src="docs/images/screen-home.png" alt="DebridRelay Home dashboard combining Search, live Downloads, and Cloud" /></td>
    <td><img src="docs/images/screen-arabic-rtl.png" alt="DebridRelay in full right-to-left Arabic interface" /></td>
  </tr>
</table>

---

## Why DebridRelay?

| Separate Tools Workflow | DebridRelay (Unified Native Client) |
|---|---|
| Switching between separate search tools and indexers | **Extensible Plugin Search** with deduplication, quality/language filters &amp; live **Instant Cached** status indicators |
| Managing multiple Debrid web dashboards in the browser | **Multi-Provider Cloud Manager** supporting TorBox, Real-Debrid, AllDebrid &amp; Premiumize with 1-click **VLC / mpv** streaming |
| Copying direct links into an external download manager | **32-Connection Segmented Rust Engine** with SQLite-persisted byte-exact pause/resume &amp; automatic link refresh |
| Manually searching for and re-timing subtitle tracks | **Built-In Subtitle Fetch &amp; Audio-VAD AutoSync** directly alongside your downloads |

---

## Key Features

- **Multi-Provider Debrid Cloud Manager**
  - Unified `DebridProvider` backend supporting **TorBox**, **Real-Debrid**, **AllDebrid**, and **Premiumize**.
  - Switch between multiple user-configured accounts in one click, inspect individual files inside cloud jobs or remote `.zip` archives over HTTP byte-range, copy direct links, or stream straight to **VLC / mpv** (and native Android video players).
- **Extensible Plugin-Based Search (qBittorrent Plugins + Torznab)**
  - Ships clean out of the box with **LinuxTracker** (open-source Linux &amp; BSD distribution ISO index).
  - Open **Search plugins...** right inside the Search view on **Windows, Linux, and Android** to:
    - Install user-selected qBittorrent-compatible `.py` search plugins by **URL**, **local file**, or plugin registry sync (Android bundles Python 3.13 natively; desktop uses system Python 3).
    - Import existing plugins from a local qBittorrent installation (`nova3/engines`) in one click on desktop.
    - Connect custom **Torznab** endpoints (**Jackett / Prowlarr**) with automatic local server detection.
- **32-Connection Segmented Rust Download Engine**
  - Parallel HTTP `206 Partial Content` downloader (1–32 connections, dynamic work-stealing, NTFS sparse allocation on Windows, 64-byte resume overlap verification, and single-flight pause/resume safety).
  - SQLite-persisted byte-exact **Pause &amp; Resume** across restarts, automatic Debrid link refresh on expiry, drag-and-drop queue ordering, **One-by-one** sequential mode, **Compact list** &amp; **Cards** view density, collapsible multi-file packs that preserve nested subfolders (`MD5/`, etc.), completion timestamps, click-filename-to-open, global GCRA speed cap, resumable multi-connection ZIP64 packing, optional HatchZip archive extraction, and post-download Sleep/Shutdown actions.
- **Built-In File Integrity &amp; Sidecar Checksum Verification**
  - Verify completed downloads against provider MD5 digests or local and on-demand cloud sidecar checksum manifests (`.md5`, `.sha256`, `.sha1`, including nested `MD5/` manifests) with single-flight hashing, per-pack sidecar caching, and an optional auto-verify setting.
- **Browser Integration &amp; HLS Stream Capture (Desktop)**
  - Local loopback (`127.0.0.1`) companion extension for Chrome, Edge, Brave, and Firefox that hands browser downloads and HLS (`.m3u8`) / direct web videos straight to DebridRelay with authenticated session cookies and referrer headers, backed by 1-click pairing inside the desktop app. See [PRIVACY.md](PRIVACY.md).
- **Subtitle Fetch &amp; Audio AutoSync**
  - Multi-language subtitle lookup, backup/restore, manual timing offset, and optional audio-VAD subtitle auto-sync when system **FFmpeg** is installed.
- **8 Built-In Languages (Full Arabic RTL) &amp; 12 Dark Themes + Custom Theme**
  - Native support for English, **العربية** (full right-to-left layout), Español, Русский, Français, Deutsch, Português, and Türkçe.
  - Ships with **Matte Graphite** as the default theme plus **11 additional dark presets** (True OLED Black, Catppuccin, Dracula, Everforest, Gruvbox Material, Monokai, Nord, One Dark Pro, Tokyo Night, Solarized Dark, and Vesper) and a **Custom Theme** color editor.
- **Cross-Platform &amp; Seamless In-App Updates**
  - **Windows** (`x64` NSIS / MSI), **Linux** (`AppImage` / `.deb` / `.rpm` with native `mpv`/`vlc`, Wayland/X11 clipboard, `systemctl`, XDG handlers), and **Android** (`arm64-v8a` APK with foreground download service and adaptive icons).
  - Built-in release checks with **1-click in-place upgrades** (Windows silent `/S /UPDATE`, Linux AppImage atomic swap, and signed Android APK updates) and responsive scaling up to 1440p / 4K fullscreen displays.

---

## Optional System Dependencies

- **Python 3** *(optional, Desktop only — for running user-installed qBittorrent-compatible `.py` search plugins)*: Install from [python.org](https://www.python.org/downloads/) or via `winget install Python.Python.3.13` / `sudo apt install python3`. Not needed if you use **Torznab (Jackett / Prowlarr)**.
- **FFmpeg** *(optional — for audio-based subtitle AutoSync)*: Install via `winget install Gyan.FFmpeg`, `sudo apt install ffmpeg`, or `sudo pacman -S ffmpeg`; DebridRelay detects it automatically from `PATH`.
- **HatchZip** *(optional — for low-disk-space in-place archive extraction)*: Available at [hatchzip.dev](https://hatchzip.dev).

---

## Building from Source

### Prerequisites
- [Rust](https://rustup.rs/) (stable)
- [Node.js](https://nodejs.org/) 20+
- **Linux packages (Debian / Ubuntu):**
  ```bash
  sudo apt-get update
  sudo apt-get install -y libwebkit2gtk-4.1-dev build-essential curl wget file libxdo-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev libssl-dev patchelf rpm libfuse2
  ```

### Build Commands

```bash
git clone https://github.com/AbdullahAlsubhi/DebridRelay.git
cd DebridRelay

# Install frontend dependencies
npm ci

# Run in development mode
npm run tauri dev

# Run Rust core unit tests
cargo test -p debrid-core --lib -- --skip test_live_

# Build desktop installers (Windows: NSIS/MSI | Linux: AppImage/deb/rpm)
npm run tauri build

# Build Android APK (requires Android SDK + NDK + aarch64-linux-android target)
npx tauri android build --apk --target aarch64
```

---

## Community, Privacy &amp; License

- Project Website: **[abdullahalsubhi.github.io/DebridRelay](https://abdullahalsubhi.github.io/DebridRelay/)**
- Follow updates on X (Twitter): **[@DebridRelay](https://x.com/DebridRelay)**
- Report issues &amp; feature requests: [GitHub Issues](https://github.com/AbdullahAlsubhi/DebridRelay/issues)
- Privacy Policy: [PRIVACY.md](PRIVACY.md) — zero telemetry, zero analytics, strictly local client.
- Release Verification &amp; Code Signing Policy: [CODE_SIGNING.md](CODE_SIGNING.md) — all GitHub release binaries are built reproducibly via GitHub Actions from this repository and published alongside `SHA256SUMS.txt`.
- Licensed under the [MIT License](LICENSE).

---

## Legal &amp; Disclaimer

DebridRelay does **not** host, store, index, or distribute any media or files. It is a local, open-source client application for user-provided API keys, user-configured Torznab endpoints, and user-installed search plugins. Users are solely responsible for complying with all applicable laws and the terms of service of any third-party services or plugins they choose to connect.

*DebridRelay is an independent open-source project and is not affiliated with, endorsed by, or sponsored by TorBox, Real-Debrid, AllDebrid, Premiumize, qBittorrent, Jackett, or Prowlarr.*

---

<div align="center">

<h2>Support</h2>

<p>
  <strong>DebridRelay is free and open-source</strong> — if it saves you time, you can chip in here:
</p>

<p>
  <a href="https://ko-fi.com/debridrelay">
    <img src="https://img.shields.io/badge/Support_me_on-Ko--fi-1B1B1E?style=for-the-badge&logo=kofi&logoColor=FF5E5B&labelColor=151518" height="38" alt="Support me on Ko-fi" />
  </a>
  &nbsp;
  <a href="https://github.com/sponsors/AbdullahAlsubhi">
    <img src="https://img.shields.io/badge/Sponsor_on-GitHub-1B1B1E?style=for-the-badge&logo=githubsponsors&logoColor=EA4AAA&labelColor=151518" height="38" alt="Sponsor on GitHub" />
  </a>
</p>

</div>
