<div align="center">

<img src="docs/images/logo.png" width="92" height="92" alt="DebridRelay Logo" />

<h1>DebridRelay</h1>

<p>
  <a href="https://github.com/AbdullahAlsubhi/DebridRelay/releases/latest">
    <img src="https://img.shields.io/github/v/release/AbdullahAlsubhi/DebridRelay?style=for-the-badge&label=RELEASES&color=151518&labelColor=151518&logo=github&logoColor=E78A4E" alt="Releases" />
  </a>
  <a href="https://x.com/DebridRelay">
    <img src="https://img.shields.io/badge/TWITTER_%2F_X-%40DebridRelay-151518?style=for-the-badge&logo=x&logoColor=EAE0CC&labelColor=151518" alt="Follow @DebridRelay on X" />
  </a>
  <a href="#quick-install">
    <img src="https://img.shields.io/badge/INSTALL-1--LINE-151518?style=for-the-badge&logo=windowsterminal&logoColor=E78A4E&labelColor=151518" alt="Quick Install" />
  </a>
  <a href="#screenshots">
    <img src="https://img.shields.io/badge/SCREENSHOTS-PREVIEW-151518?style=for-the-badge&logo=windows&logoColor=D4BE98&labelColor=151518" alt="Screenshots" />
  </a>
  <a href="LICENSE">
    <img src="https://img.shields.io/badge/LICENSE-MIT-151518?style=for-the-badge&logo=opensourceinitiative&logoColor=D4BE98&labelColor=151518" alt="MIT License" />
  </a>
</p>

<p>
  <strong>3 apps in 1 — Search, Debrid Cloud, and a 32-connection Rust download manager.</strong><br />
  Native, lightweight, and open-source — built with <strong>Rust + Tauri v2</strong> for <strong>Windows, Linux, and Android</strong>.
</p>

<br />

<img src="docs/images/banner.png" width="100%" alt="DebridRelay — 3 Apps in 1: Search, Debrid Cloud, and 32x Rust Downloader" />

</div>

<br />

DebridRelay replaces the clunky three-step workflow of browsing torrent sites, pasting magnets into a Debrid web dashboard, and copying links into an external download manager. Search across your indexers with live **Instant Cached** indicators, manage your Debrid cloud, pull down files at full line speed over up to 32 parallel connections, and auto-sync subtitles — all inside one fast native app.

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
    <td><img src="docs/images/screen-search.png" alt="Instant-Cache Search with 4K, Dolby Vision, HDR10+ and Search Plugins button" /></td>
    <td><img src="docs/images/screen-plugins.png" alt="Search Plugins modal supporting qBittorrent .py plugins, Check for updates, and Torznab" /></td>
  </tr>
  <tr>
    <th align="center">Multi-Connection Rust Downloads &amp; Subtitles</th>
    <th align="center">Debrid Cloud Manager</th>
  </tr>
  <tr>
    <td><img src="docs/images/screen-downloads.png" alt="16-connection parallel Rust downloader with live segment bar and auto-synced subtitles" /></td>
    <td><img src="docs/images/screen-cloud.png" alt="Debrid Cloud manager with Play, Download, and file inspection" /></td>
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

| Traditional 3-App Workflow | DebridRelay (All-in-One) |
|---|---|
| Open browser tabs across multiple torrent sites | **Unified Search** with instant deduplication, quality/language filters & live **Cached** badges |
| Copy magnet links into your Debrid web dashboard | **1-Click Send & Download** supporting TorBox, Real-Debrid, AllDebrid & Premiumize |
| Paste unrestricted links into a separate download manager | **Built-in 1–32 Connection Rust Downloader** with byte-exact pause/resume & auto link refresh |
| Manually hunt for & re-time subtitles | **Automatic Subtitle Fetch & Audio-VAD AutoSync** directly inside the app |

---

## Key Features

- **Multi-Debrid Cloud Manager**
  - Unified `DebridProvider` backend supporting **TorBox**, **Real-Debrid**, **AllDebrid**, and **Premiumize**.
  - Switch between multiple accounts in one click, inspect individual files inside torrents or remote `.zip` archives over HTTP byte-range, copy direct links, or stream straight to **MPV / VLC** (and Android video players).
- **qBittorrent Search Plugins + Torznab (Jackett / Prowlarr)**
  - Ships clean out of the box with **LinuxTracker** (open-source Linux/BSD ISO tracker).
  - Click **Search plugins...** right inside the Search view on **Windows, Linux, and Android** to:
    - Click **Check for updates** to sync plugins from qBittorrent's official plugin registry (Android bundles Python 3.13 natively — no PC or Jackett required; desktop requires system Python 3).
    - **Import from qBittorrent** (`nova3/engines`) in one click on desktop.
    - Install any `.py` search plugin by **URL** (GitHub / `plugins.qbittorrent.org` links supported) or **local `.py` file**.
    - Connect **Jackett / Prowlarr (Torznab)** with automatic local server detection.
- **High-Speed Multi-Connection Rust Downloader**
  - Segmented parallel HTTP `206 Partial Content` engine (1–32 connections, dynamic work-stealing, NTFS sparse allocation on Windows, 64-byte resume overlap verification).
  - Byte-exact Pause & Resume persisted across restarts, automatic Debrid signed-link refresh on expiry, queue concurrency limits, global speed cap, SHA-256/MD5 verification, optional HatchZip archive extraction, and post-download Sleep/Shutdown actions.
- **Subtitles & Audio AutoSync**
  - Automatic multi-language subtitle search, backup/restore, manual timing shift, and optional audio-VAD timing sync when system **FFmpeg** is installed.
- **12 Built-In Dark Themes & Seamless In-App Updates**
  - Ships with **Matte Graphite** as the default theme plus **11 additional dark presets** (True OLED Black, Catppuccin, Dracula, Everforest, Gruvbox Material, Monokai, Nord, One Dark Pro, Tokyo Night, Solarized Dark, and Vesper).
  - Automatic update checks with **1-click in-place upgrades** (Windows silent `/S /UPDATE`, Linux AppImage atomic swap, and persistent-signed Android APK updates — no manual uninstall needed) plus direct API key setup links for every Debrid provider.
- **8 Built-In Languages**
  - English, **العربية** (full RTL layout), Español, Русский, Français, Deutsch, Português, and Türkçe.
- **Cross-Platform & Responsive**
  - **Windows** (`x64` NSIS / MSI), **Linux** (`AppImage` / `.deb` / `.rpm` with native `mpv`/`vlc`, Wayland/X11 clipboard, `systemctl`, XDG handlers), and **Android** (`arm64-v8a` APK with foreground download service and adaptive icons).
  - Scales smoothly from compact windows and mobile screens up to 1080p / 1440p / 4K fullscreen displays.

---

## Optional System Dependencies

- **Python 3** *(optional, Desktop only — for running qBittorrent `.py` search plugins)*: Install from [python.org](https://www.python.org/downloads/) or via `winget install Python.Python.3.13` / `sudo apt install python3`. Not needed if you use **Torznab (Jackett / Prowlarr)**.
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

## Legal & Disclaimer

DebridRelay is a general-purpose download manager, Debrid cloud client, and extensible search interface. It does **not** host, store, index, or distribute copyrighted content and ships only with open-source distribution indexing (LinuxTracker) plus support for user-configured Torznab endpoints and user-installed qBittorrent-compatible search plugins. Users are solely responsible for complying with applicable copyright laws and the terms of service of any third-party providers or plugins they choose to use.

---

## Community & License

- Follow updates on X (Twitter): **[@DebridRelay](https://x.com/DebridRelay)**
- Report issues & feature requests: [GitHub Issues](https://github.com/AbdullahAlsubhi/DebridRelay/issues)
- Licensed under the [MIT License](LICENSE).
