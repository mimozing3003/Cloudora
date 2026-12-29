# Cloudora

Cloudora is a Windows desktop app that helps you see what is taking up space, find duplicate files, and keep verified copies of selected files in your Google Drive.

Created by [Saumojit Roy](https://github.com/mimozing3003) and released under the [MIT License](LICENSE).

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
    subgraph Local["1 · Organize locally"]
        folders["Choose folders"] --> scan["Scan and index files in SQLite"]
        scan --> select["Review duplicates and select files"]
        select --> action{"Check locally or upload?"}
        action -->|Check locally| dryRun["Validate selected files locally"]
    end

    subgraph Drive["2 · Archive to Google Drive"]
        signIn{"Google Drive connected?"}
        signIn -->|No| oauth["Sign in and approve Drive access"]
        signIn -->|Yes| upload["Upload a copy"]
        oauth --> upload
        upload --> verified{"Drive size and SHA-256 match?"}
        verified -->|Yes| record["Save archive record · Keep original"]
        verified -->|No| retry["Report failure · Keep original"]
    end

    subgraph Restore["3 · Restore a verified copy"]
        choose["Choose an archive and destination"] --> download["Download to a temporary file"]
        download --> valid{"SHA-256 matches?"}
        valid -->|Yes| place["Restore the file"]
        valid -->|No| reject["Report failure · Keep destination intact"]
    end

    action -->|Upload and verify| signIn
    record --> choose
```

See the [system design](docs/system-design.md) for the OAuth callback, storage boundaries, transfer recovery, and update trust model.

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

## Install on Windows

Download the Windows x64 installer from [GitHub Releases](https://github.com/mimozing3003/Cloudora/releases/latest). Open **Settings → App updates** to check for signed releases or enable automatic installation while Cloudora is idle.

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
