# Cloudora system design

## Architecture

```mermaid
flowchart LR
  subgraph Windows["Windows desktop"]
    UI["React and TypeScript UI"]
    IPC["Tauri command boundary"]
    Core["Rust application services"]
    Scan["Scanner and SHA-256"]
    Jobs["Archive, restore, and job recovery"]
    Updates["Signed updater"]
    Index[("Profile SQLite index")]
    Local[("Selected local folders")]
    Vault[("Windows DPAPI vault")]
    UI --> IPC --> Core
    Core --> Scan
    Core --> Jobs
    Core --> Updates
    Scan --> Local
    Scan --> Index
    Jobs --> Local
    Jobs --> Index
    Core --> Vault
  end
  Browser["Default system browser"]
  Google["Google OAuth and Drive API"]
  Feed["Signed HTTPS release channel"]
  Core --> Browser --> Google
  Jobs --> Google
  Updates --> Feed
```

| Layer | Responsibility |
| --- | --- |
| React + Tauri WebView | Dashboard, indexed file search, archive confirmation, restore destination, integrity tools, and update settings. The frontend uses Tauri commands for privileged operations. |
| Rust services | Validate paths and profiles, coordinate file operations, run scans away from the UI thread, call Google, and persist job and audit state. |
| Local profile | A WAL-enabled SQLite database tracks files, checksums, cloud references, archive records, jobs, and settings. Windows DPAPI protects login tokens and resumable upload URLs. |
| Google Drive | Stores binary archive copies in Cloudora folders belonging to the connected account. Google exposes the uploaded file size and SHA-256 checksum for verification. |
| Release channel | Delivers an HTTPS manifest and signed Windows installer. Builds without a configured channel show that status in the app. |

## Sign-in and data access

```mermaid
sequenceDiagram
  participant U as User
  participant D as Cloudora
  participant B as System browser
  participant G as Google OAuth and Drive
  participant V as Windows DPAPI vault
  U->>D: Sign in with Google
  D->>B: Open authorization URL with PKCE
  B->>G: Sign in and approve drive.file
  G-->>D: Redirect to a temporary 127.0.0.1 callback
  D->>D: Validate callback and state
  D->>G: Exchange authorization code
  D->>G: Verify account via Drive about.get
  D->>V: Commit protected tokens
  D-->>U: Show verified account and available Drive quota
```

The callback binds only to IPv4 loopback, rejects invalid state, and expires. Cloudora requests Google’s `drive.file` scope. The app verifies account identity before showing a successful connection. Refresh tokens remain protected by Windows DPAPI and are outside the frontend IPC response.

## Scan and indexing

The scanner walks the selected directories, skips protected paths and links, and writes SQLite rows in batches. On Windows, it can reuse an existing digest when file identity and change metadata are consistent. Duplicate grouping uses SHA-256. Classification combines file signatures, path and metadata heuristics, and bounded local text previews for supported formats.

The UI receives progress events and pages through the local index. One file operation per profile is enforced by the desktop process plus a local file lock. Scheduled scans require an enabled schedule and explicitly saved folders. Recovered transfer jobs can be retried from Activity History.

## Archive and restore

```mermaid
flowchart TD
  A["User confirms upload"] --> B["Apply policy and validate readable source"]
  B --> C["Hash source and claim durable job"]
  C --> D["Reserve Drive ID and stream resumable chunks"]
  D --> E["Verify Drive size and SHA-256"]
  E --> F["Commit recovery manifest and SQLite archive record"]
  F --> G["Keep original local file"]
  F --> H["User selects archive and restore destination"]
  H --> I["Download into a temporary file on the destination volume"]
  I --> J["Verify SHA-256"]
  J --> K["Commit without clobbering existing files by default"]
```

Archive jobs retain their reserved Drive object ID and acknowledged upload session. Retrying a job checks that the source checksum and Drive account still match. Upload progress uses confirmed bytes. A failure can leave a resumable job for later retry while the original remains intact.

A restore writes into a temporary file on the destination volume and verifies the expected digest before placement. Normal placement refuses an existing destination. Replacing a destination requires explicit approval. Recovery manifests retain the original path, Drive object identifier, and expected digest.

## Update trust boundary

In-app updates use an app-configured HTTPS release feed and a Tauri public signing key. Rust checks for a newer version, verifies the downloaded installer, and defers automatic installation while Cloudora is active or performing file operations. Update installation is opt-in. The update signing private key stays with the release owner.

## Local data and distribution

- A profile is an organizational boundary. Windows user accounts provide the host access boundary.
- Local databases and recovery manifests can contain filenames, paths, checksums, and audit information. Treat profile backups as private.
- Bundled Google OAuth configuration is release provisioning for an installed Desktop client. Repository source, screenshots, and generated build output are separate; provisioned executables and their credential inputs should stay out of this repository.
- The app is designed for Windows and depends on WebView2, DPAPI, and native Windows file identity. Live Google operation requires an authorized Desktop OAuth client and Drive consent.
