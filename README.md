# DebridBox

A fast, native, cross-platform **Debrid manager, Torznab search client, and multi-connection download manager** built with **Rust + Tauri v2 + React 19**.

## Download

Grab the latest prebuilt installers for **Windows** (`.exe` / `.msi`), **Linux** (`.AppImage` / `.deb` / `.rpm`), and **Android** (`arm64-v8a` `.apk`) from the [GitHub Releases](https://github.com/AbdullahAlsubhi/DebridBox/releases/latest) page.

## Features

- **Multi-Debrid Cloud Manager**
  - Unified `DebridProvider` backend supporting **TorBox**, **Real-Debrid**, **AllDebrid**, and **Premiumize**.
  - Manage multiple accounts, switch active providers in one click, inspect files inside torrents, inspect remote ZIPs over HTTP byte-range, copy direct links, or stream straight to **MPV / VLC** (and Android video players).
- **qBittorrent Search Plugins + Torznab (Jackett / Prowlarr)**
  - Ships clean with **LinuxTracker** (open-source Linux/BSD ISO tracker) built in.
  - Click **Search plugins...** right in the Search view to install any **qBittorrent `.py` search plugin** (by URL, local `.py` file, **1-click Import from qBittorrent**, or **Check for updates** via qBittorrent's official plugin registry), or connect **Jackett / Prowlarr (Torznab)** with automatic local server detection (works natively on Windows, Linux & Android).
  - Automatic info-hash deduplication, instant category/language/quality filters, and live Debrid cache indicators.
- **High-Speed Multi-Connection Download Engine (Rust)**
  - Segmented parallel HTTP `206 Partial Content` downloads (1–32 connections, dynamic work-stealing, NTFS sparse allocation on Windows, 64-byte resume overlap verification).
  - Byte-exact Pause & Resume persisted across restarts, automatic Debrid signed-link refresh on expiry, concurrency queue, global speed limiter, archive extraction (optional HatchZip), SHA-256/MD5 checksum verification, and post-download power actions.
- **Subtitles & AutoSync**
  - Automatic subtitle lookup, backup/restore, manual timing shift, and optional audio-VAD timing sync when system **FFmpeg** is installed.
- **8 Built-In Languages**
  - English, العربية (full RTL layout), Español, Русский, Français, Deutsch, Português, and Türkçe.
- **Cross-Platform**
  - **Windows** (`.exe` NSIS / `.msi`)
  - **Linux** (`.AppImage`, `.deb`, `.rpm` — native `mpv`/`vlc` detection, Wayland/X11 clipboard, `systemctl` power actions, XDG `magnet:` & `.torrent` associations)
  - **Android** (`aarch64` APK with foreground download service, adaptive icons, and Android 12+ splash screen)

## Optional System Dependencies

- **FFmpeg** (optional, for audio-based subtitle timing sync): Install via your OS package manager (`winget install Gyan.FFmpeg`, `sudo apt install ffmpeg`, `sudo pacman -S ffmpeg`, etc.) and DebridBox detects it automatically from `PATH`.
- **HatchZip** (optional, for low-disk-space in-place archive extraction): Available at [hatchzip.dev](https://hatchzip.dev).

## Building from Source

### Prerequisites
- [Rust](https://rustup.rs/) (stable)
- [Node.js](https://nodejs.org/) 20+
- **Linux additional packages (Debian/Ubuntu):**
  ```bash
  sudo apt-get update
  sudo apt-get install -y libwebkit2gtk-4.1-dev libgtk-3-dev libappindicator3-dev libayatana-appindicator3-dev librsvg2-dev libssl-dev patchelf rpm
  ```

### Development & Production Builds

```bash
git clone https://github.com/AbdullahAlsubhi/DebridBox.git
cd DebridBox

# Install frontend dependencies
npm ci

# Run in development mode
npm run tauri dev

# Run Rust core unit tests
cargo test -p debrid-core --lib -- --skip test_live_

# Build desktop packages (Windows: NSIS/MSI | Linux: AppImage/deb/rpm)
npm run tauri build

# Build Android APK (requires Android SDK + NDK + aarch64-linux-android target)
npx tauri android build --apk --target aarch64
```

## Legal & Disclaimer

DebridBox is a general-purpose download manager, cloud client, and Torznab search interface. It does **not** host, store, index, or distribute copyrighted content and ships only with open-source distribution indexing (LinuxTracker) and user-configured Torznab endpoints (such as self-hosted Jackett or Prowlarr). Users are solely responsible for complying with applicable laws and the terms of service of any third-party Debrid providers or indexers they configure.

## License

Licensed under the [MIT License](LICENSE).
