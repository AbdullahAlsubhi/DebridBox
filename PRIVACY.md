# Privacy Policy — DebridRelay & DebridRelay Browser Extension

_Last updated: December 25, 2026_

DebridRelay and the **DebridRelay Download Manager** browser extension are free, open-source software designed to run locally on your device.

## Data Collection

- **No telemetry or analytics:** DebridRelay and its browser extension do **not** collect, store, sell, or transmit any personal data, browsing history, usage statistics, crash metrics, or analytics to us or any third-party server.
- **No external servers operated by DebridRelay:** The browser extension communicates **exclusively** with the DebridRelay desktop application running locally on your own computer (`http://127.0.0.1:<port>`).

## How Extension Permissions Are Used

When you install the **DebridRelay Download Manager** extension and approve pairing inside the desktop app:

- **`downloads`:** Detects browser download events so they can be handed off to DebridRelay's local multi-connection download engine when enabled.
- **`cookies` & `<all_urls>` / `http://127.0.0.1/*`:** Reads session cookies and referrer headers **only** for a file or video you download, and sends them strictly over localhost (`127.0.0.1`) to your local DebridRelay app so authenticated downloads work. Cookies are never sent to any third party.
- **`webRequest` & `tabs`:** Inspects media response headers (such as `.m3u8` / `.mp4`) in the active tab to list downloadable web videos in the extension popup or optional on-page button. Nothing is logged or transmitted externally.
- **`contextMenus`:** Adds right-click menu shortcuts ("Download with DebridRelay" / "Send magnet to DebridRelay").
- **`storage`:** Stores your extension preferences (enabled toggle, minimum file size, skipped sites, recent capture list, and local pairing token) locally inside your browser profile (`storage.local`).

## Security of Local Communication

- The local desktop bridge binds strictly to loopback (`127.0.0.1`), never to external network interfaces.
- All web page origins (`http://` and `https://`) are rejected with HTTP `403 Forbidden`.
- Pairing requires your explicit click on **Allow** inside the DebridRelay desktop application, and all subsequent requests require a random per-install pairing token.

## Source Code & Contact

DebridRelay is open-source: [https://github.com/AbdullahAlsubhi/DebridRelay](https://github.com/AbdullahAlsubhi/DebridRelay)

For privacy questions or security reports, open an issue at:
[https://github.com/AbdullahAlsubhi/DebridRelay/issues](https://github.com/AbdullahAlsubhi/DebridRelay/issues)
