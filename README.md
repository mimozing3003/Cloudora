# Cloudora

Cloudora is a Windows desktop app that helps you see what is taking up space, find duplicate files, and keep verified copies of selected files in your Google Drive.

![Cloudora dashboard showing disk usage, recommendations, and the Google Drive connection](docs/screenshots/dashboard.png)

## Tech stack

| Layer | Technology |
| --- | --- |
| Desktop shell | Tauri 2 and Microsoft Edge WebView2 on Windows |
| Interface | React 19, TypeScript, Vite, and Tailwind CSS |
| Local processing | Rust and Tokio for scanning, file hashing, and transfer jobs |
| Storage | SQLite for the file index, archive records, and job history |
| Cloud and security | Google Drive API, Desktop OAuth with PKCE, Windows DPAPI, and signed app updates |

## App flow

```mermaid
flowchart TD
    A["Choose folders"] --> B["Scan files and index metadata in SQLite"]
    B --> C["Browse files and review duplicate suggestions"]
    C --> D["Select files and review the archive confirmation"]
    D --> E{"Choose an action"}
    E -->|Check locally| F["Validate the selected files without uploading"]
    E -->|Upload and verify| G["Sign in to Google Drive if needed"]
    G --> H["Upload a copy and verify its size and SHA-256"]
    H --> I["Record the verified archive and keep the original file"]
    I --> J["Select an archive and restore destination"]
    J --> K["Download to a staging file and verify SHA-256"]
    K --> L["Place the verified file at the destination"]
```

The [system design](docs/system-design.md) covers the service boundaries, authorization sequence, transfer recovery, and update trust model.

## What you can do

| Feature | How it works |
| --- | --- |
| Scan folders | Cloudora indexes the folders you select in a local SQLite database. Scans support pause, resume, and cancellation. |
| Find files and duplicates | Search and filter the index. Cloudora uses file signatures, metadata, and SHA-256 to classify files and explain archive suggestions. |
| Connect Google Drive | Sign in through your default browser. Cloudora uses Google’s per-file Drive permission and Windows DPAPI to protect your session. |
| Archive and restore | Select files to upload. Cloudora verifies the Drive copy and keeps the original. Restores verify SHA-256 before writing the destination file and ask before replacing an existing file. |
| Update the app | Check for updates in Settings. Builds provisioned with a signed release channel can install a verified update while Cloudora is idle if you enable automatic installation. |

<details>
<summary>Storage and Settings screenshots</summary>

![Cloudora file browser showing a disposable sample index](docs/screenshots/storage.png)

![Cloudora settings with app updates and local profile controls](docs/screenshots/settings.png)

</details>

Screenshots were captured from the Windows app using synthetic files and a disposable profile.

## Build on Windows

Install Node.js and npm, Rust with the MSVC toolchain, Visual Studio Build Tools with **Desktop development with C++**, and Microsoft Edge WebView2. Then run:

```powershell
npm ci
npm run tauri -- dev
```

For an optimized installer, run `npm run tauri -- build --bundles nsis`. Find the installer in `src-tauri/target/release/bundle/nsis/`.

For local checks, run:

```powershell
npm test
cargo test --locked --manifest-path src-tauri/Cargo.toml
```

Run the optional Windows smoke test with `node scripts/cloudora-desktop-smoke.mjs` after building the release executable. It uses a disposable profile and verifies real IPC, scanning, local archive checks, and database backup.

## Architecture and configuration

- [System design](docs/system-design.md) covers the desktop architecture, storage model, OAuth, archive transactions, recovery, and update trust boundary.
- [Google Drive setup](OAUTH_SETUP.md) explains how the app owner provisions a Desktop OAuth client. A normal build can scan and run local archive checks before Drive is configured.
- [Signed updates](CLOUDORA_UPDATES.md) describes how to build a signed installer and publish an HTTPS release manifest.

Cloudora’s React interface calls a Rust backend through Tauri IPC. The index, policies, transfer jobs, and audit history are stored locally. The app uploads the files you choose to your Google Drive and keeps their original copies on your computer.
