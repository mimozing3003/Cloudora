# Cloudora app updates

Open **Settings → App updates** to check for an update and install it. If you enable automatic installation, Cloudora checks while the app is open and installs a signed update when its window is unfocused and file operations are idle. Windows applies the update and restarts the app.

## Configure a release channel

1. Choose an HTTPS location for a static `latest.json` and its Windows x64 installer, such as an authorized release host. Give the bootstrap build the stable manifest URL for future releases.
2. Generate and securely back up a Tauri signing key pair using `npm run tauri -- signer generate -w <private-key-path>`. Keep the private key outside the repository and release assets. Use the matching public key file for all builds on that channel.
3. Set `TAURI_SIGNING_PRIVATE_KEY` in the build environment. Set `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` if the private key is password-protected.
4. From the workspace root run `./scripts/build-cloudora-release.ps1 -ManifestUrl <https-url-ending-in-latest.json> -PublicKeyFile <public-key-path>`. To provision Google Drive in the same private installer, add `-DesktopClientJson <local-desktop-client-json>`. Omit that option for public releases. For GitHub Releases, use the stable `/releases/latest/download/latest.json` manifest URL and pass the versioned `/releases/download/v<version>/` URL as `-InstallerBaseUrl`.
5. Publish the generated installer and then the generated `latest.json` from `src-tauri/target/release/bundle/nsis`. Without `-InstallerBaseUrl`, the installer and manifest use the same URL directory. Install the configured bootstrap on Windows once, then publish higher versions to the same channel.

Tauri checks the release version and verifies every downloaded installer with the embedded public key before Cloudora starts it. The desktop checker and downloads use HTTPS. [Tauri updater guide](https://v2.tauri.app/plugin/updater/)
