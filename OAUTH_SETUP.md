# Cloudora Google Drive setup

## Sign in and upload

In a release provisioned with a Google Desktop client, choose **Sign in with Google** on the dashboard and approve access in your default browser. When Cloudora shows your verified account, select your files and choose **Upload & Verify** in the archive confirmation. **Check locally** is available from the same confirmation. Cloudora verifies the uploaded copy and keeps the original files.

## One-time release setup for the app owner

1. Enable the Google Drive API in the Cloudora Google Cloud project.
2. Configure Google Auth Platform branding and audience. Add testers for an External app in Testing. Use a production audience appropriate to your distribution and finish any verification Google requires. Testing grants can expire after seven days.
3. Under **Clients**, create a **Desktop app** OAuth client. Download its credential JSON and keep the file outside the source tree. Cloudora uses an ephemeral IPv4 loopback redirect and PKCE.
4. From a PowerShell terminal, run `./scripts/build-cloudora-with-google.ps1 -DesktopClientJson <local-path>`. Install the resulting NSIS package. The script passes only the Desktop client configuration to the native build. The React app receives only configuration availability, and each account's refresh and access tokens stay in its Windows DPAPI vault.

For CI, use `CLOUDORA_RELEASE_GOOGLE_CLIENT_ID` and `CLOUDORA_RELEASE_GOOGLE_CLIENT_SECRET` in the build process environment. Use only the public Desktop app client type for these values. A Windows desktop binary can expose its embedded OAuth client credential to someone with the binary. Google treats desktop clients as public clients. Keep private server credentials and user tokens out of release artifacts.

An unprovisioned developer build supports **Settings → App owner setup**, or the runtime `CLOUDORA_GOOGLE_CLIENT_ID` and `CLOUDORA_GOOGLE_CLIENT_SECRET` environment variables. Existing profiles with a saved client continue using it so their Drive grants and archives remain accessible. A development launch can use an isolated data directory through an absolute `CLOUDORA_DATA_DIR`.

Cloudora requests `https://www.googleapis.com/auth/drive.file`. It can work with the Drive files and folders it creates or is granted through that scope. [Google Desktop OAuth](https://developers.google.com/identity/protocols/oauth2/native-app) · [Drive API scopes](https://developers.google.com/workspace/drive/api/guides/api-specific-auth)
