mod callback;

use crate::error::{NovaError, NovaResult};
use crate::models::DriveStatus;
use crate::security::dpapi;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chrono::Utc;
use rand::RngCore;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{watch, Mutex};

const DRIVE_FILE_SCOPE: &str = "https://www.googleapis.com/auth/drive.file";
const FILE_FIELDS: &str = "id,size,md5Checksum,sha256Checksum,parents,trashed";
const UPLOAD_CHUNK_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Clone, Serialize, Deserialize)]
pub struct StoredTokens {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at: i64,
    pub scope: String,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: i64,
    scope: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UploadedDriveFile {
    pub drive_file_id: String,
    pub drive_folder_id: String,
    pub size_bytes: u64,
    pub md5_checksum: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DriveFileMeta {
    id: String,
    size: Option<String>,
    #[serde(rename = "md5Checksum")]
    md5_checksum: Option<String>,
    #[serde(rename = "sha256Checksum")]
    sha256_checksum: Option<String>,
    #[serde(default)]
    parents: Vec<String>,
    #[serde(default)]
    trashed: bool,
}

#[derive(Debug, Deserialize)]
struct DriveListResp {
    files: Vec<DriveFileIdName>,
    #[serde(rename = "nextPageToken")]
    next_page_token: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DriveFileIdName {
    id: String,
    #[allow(dead_code)]
    name: String,
}

#[derive(Debug, Deserialize)]
struct AboutResp {
    user: Option<AboutUser>,
    #[serde(rename = "storageQuota")]
    storage_quota: Option<AboutQuota>,
}

#[derive(Debug, Deserialize)]
struct AboutUser {
    #[serde(rename = "permissionId")]
    permission_id: Option<String>,
    #[serde(rename = "emailAddress")]
    email_address: Option<String>,
    #[serde(rename = "displayName")]
    display_name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AboutQuota {
    limit: Option<String>,
    usage: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TransferAction {
    Running,
    Paused,
    Cancelled,
}

#[derive(Clone)]
pub struct TransferControl(watch::Sender<TransferAction>);

impl Default for TransferControl {
    fn default() -> Self {
        Self(watch::channel(TransferAction::Running).0)
    }
}

impl TransferControl {
    pub fn command(&self, action: &str) -> NovaResult<()> {
        let next = match action {
            "pause" => TransferAction::Paused,
            "resume" => TransferAction::Running,
            "cancel" => TransferAction::Cancelled,
            _ => return Err(NovaError::InvalidInput("Unknown transfer action".into())),
        };
        self.0.send_modify(|state| {
            if *state != TransferAction::Cancelled {
                *state = next;
            }
        });
        Ok(())
    }

    pub async fn checkpoint(
        &self,
        mut report_pause: impl FnMut(bool) -> NovaResult<()>,
    ) -> NovaResult<()> {
        let mut receiver = self.0.subscribe();
        let action = *receiver.borrow_and_update();
        let action = if action == TransferAction::Paused {
            report_pause(true)?;
            let state = *receiver
                .wait_for(|state| *state != TransferAction::Paused)
                .await
                .map_err(|_| NovaError::Cancelled)?;
            report_pause(false)?;
            state
        } else {
            action
        };
        if action == TransferAction::Cancelled {
            Err(NovaError::Cancelled)
        } else {
            Ok(())
        }
    }
}

pub struct UploadSource<'a> {
    pub file_id: &'a str,
    pub path: &'a Path,
    pub filename: &'a str,
    pub mime_type: &'a str,
    pub folder_id: &'a str,
    pub sha256: &'a str,
    pub size: u64,
    pub session: Option<&'a str>,
}

#[derive(Clone)]
pub struct DriveClient {
    http: Client,
    vault_path: PathBuf,
    session_lock: Arc<Mutex<()>>,
    authorization_lock: Arc<Mutex<()>>,
    cancel_authorization: watch::Sender<bool>,
}

impl DriveClient {
    pub fn new(app_data_dir: &Path) -> Self {
        let vault_path = app_data_dir.join("vault").join("tokens.dpapi");
        Self {
            http: Client::builder()
                .connect_timeout(Duration::from_secs(10))
                .read_timeout(Duration::from_secs(30))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .unwrap_or_else(|_| Client::new()),
            vault_path,
            session_lock: Arc::default(),
            authorization_lock: Arc::default(),
            cancel_authorization: watch::channel(false).0,
        }
    }

    pub fn save_tokens(&self, tokens: &StoredTokens) -> NovaResult<()> {
        if let Some(parent) = self.vault_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json =
            serde_json::to_vec(tokens).map_err(|e| NovaError::SecurityViolation(e.to_string()))?;
        let encrypted = dpapi::protect_bytes(&json)?;
        let directory = self.vault_path.parent().expect("vault directory");
        let mut staged = tempfile::NamedTempFile::new_in(directory)?;
        std::io::Write::write_all(&mut staged, &encrypted)?;
        staged.as_file().sync_all()?;
        staged
            .persist(&self.vault_path)
            .map_err(|error| error.error)?;
        Ok(())
    }

    pub fn load_tokens(&self) -> NovaResult<Option<StoredTokens>> {
        if !self.vault_path.exists() {
            return Ok(None);
        }
        let encrypted = std::fs::read(&self.vault_path)?;
        let decrypted = dpapi::unprotect_bytes(&encrypted)?;
        let tokens: StoredTokens = serde_json::from_slice(&decrypted)
            .map_err(|e| NovaError::SecurityViolation(format!("Corrupt token vault: {}", e)))?;
        Ok(Some(tokens))
    }

    pub fn clear_tokens(&self) -> NovaResult<()> {
        if self.vault_path.exists() {
            std::fs::remove_file(&self.vault_path)?;
        }
        Ok(())
    }

    /// Generates a PKCE (verifier, S256 challenge) pair.
    pub fn generate_pkce() -> (String, String) {
        let mut bytes = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut bytes);
        let verifier = URL_SAFE_NO_PAD.encode(bytes);
        let digest = Sha256::digest(verifier.as_bytes());
        let challenge = URL_SAFE_NO_PAD.encode(digest);
        (verifier, challenge)
    }

    pub(crate) fn try_update_guard(
        &self,
    ) -> Result<tokio::sync::MutexGuard<'_, ()>, tokio::sync::TryLockError> {
        self.authorization_lock.try_lock()
    }

    pub fn cancel_connection(&self) {
        self.cancel_authorization.send_replace(true);
    }

    pub async fn connect(&self, client_id: &str, client_secret: &str) -> NovaResult<DriveStatus> {
        let _attempt = self.authorization_lock.try_lock().map_err(|_| {
            NovaError::InvalidInput("A Google Drive connection is already in progress".into())
        })?;
        self.cancel_authorization.send_replace(false);
        let cancel = self.cancel_authorization.subscribe();
        let authorize = async {
            let tokens = self.authenticate_pkce(client_id, client_secret).await?;
            let status = self.verify_account(&tokens.access_token).await?;
            let _session = self.session_lock.lock().await;
            // Commit only after an authenticated Drive response.
            if *cancel.borrow() {
                return Err(NovaError::Cancelled);
            }
            self.save_tokens(&tokens)?;
            Ok(status)
        };
        let mut signal = self.cancel_authorization.subscribe();
        tokio::select! {
            biased;
            _ = signal.wait_for(|cancelled| *cancelled) => Err(NovaError::Cancelled),
            result = tokio::time::timeout(Duration::from_secs(180), authorize) => result
                .map_err(|_| NovaError::AuthRequired(
                    "Google sign-in timed out. Return to Settings and try again.".into()
                ))?,
        }
    }

    async fn authenticate_pkce(
        &self,
        client_id: &str,
        client_secret: &str,
    ) -> NovaResult<StoredTokens> {
        let (client_id, client_secret) = credentials(client_id, client_secret);
        let (client_id, client_secret) = (client_id.trim(), client_secret.trim());
        if !valid_desktop_credentials(client_id, client_secret) {
            return Err(NovaError::InvalidInput(
                "This Cloudora installation needs the app owner's Google Drive setup before sign-in".into(),
            ));
        }

        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        let redirect_uri = format!("http://127.0.0.1:{}/callback", port);
        let (verifier, challenge) = Self::generate_pkce();

        let mut state_bytes = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut state_bytes);
        let expected_state = URL_SAFE_NO_PAD.encode(state_bytes);

        let mut auth_url = url::Url::parse("https://accounts.google.com/o/oauth2/v2/auth")
            .expect("Google authorization URL");
        auth_url
            .query_pairs_mut()
            .append_pair("client_id", client_id)
            .append_pair("redirect_uri", &redirect_uri)
            .append_pair("response_type", "code")
            .append_pair("scope", DRIVE_FILE_SCOPE)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("access_type", "offline")
            .append_pair("prompt", "consent")
            .append_pair("state", &expected_state);

        open_browser(&auth_url)?;
        let code = callback::receive(listener, &expected_state).await?;

        let mut form = vec![
            ("client_id", client_id.to_string()),
            ("code", code),
            ("code_verifier", verifier),
            ("grant_type", "authorization_code".to_string()),
            ("redirect_uri", redirect_uri),
        ];
        if !client_secret.trim().is_empty() {
            form.push(("client_secret", client_secret.trim().to_string()));
        }

        let token_res = self
            .http
            .post("https://oauth2.googleapis.com/token")
            .form(&form)
            .send()
            .await
            .map_err(network_error)?;

        check_token_status(token_res.status(), "authorization code exchange")?;

        let tr: TokenResponse = token_res.json().await.map_err(network_error)?;

        let scope = tr.scope.unwrap_or_else(|| DRIVE_FILE_SCOPE.to_owned());
        require_upload_scope(&scope)?;
        let stored = StoredTokens {
            access_token: tr.access_token,
            refresh_token: tr.refresh_token,
            expires_at: Utc::now().timestamp() + tr.expires_in - 60,
            scope,
        };
        if stored.refresh_token.is_none() {
            return Err(NovaError::AuthRequired(
                "Google did not return an offline refresh token. Try consent again.".into(),
            ));
        }
        Ok(stored)
    }

    pub async fn get_valid_access_token(
        &self,
        client_id: &str,
        client_secret: &str,
    ) -> NovaResult<String> {
        self.access_token(client_id, client_secret, None).await
    }

    async fn access_token(
        &self,
        client_id: &str,
        client_secret: &str,
        rejected_token: Option<&str>,
    ) -> NovaResult<String> {
        let _session = self.session_lock.lock().await;
        let mut tokens = self
            .load_tokens()?
            .ok_or_else(|| NovaError::AuthRequired("Google Drive not connected".to_string()))?;

        if !tokens.scope.is_empty() {
            require_upload_scope(&tokens.scope)?;
        }
        if Utc::now().timestamp() < tokens.expires_at
            && rejected_token != Some(tokens.access_token.as_str())
        {
            return Ok(tokens.access_token);
        }

        let refresh = tokens.refresh_token.clone().ok_or_else(|| {
            NovaError::AuthRequired(
                "OAuth token expired and no refresh token is available".to_string(),
            )
        })?;

        let (client_id, client_secret) = credentials(client_id, client_secret);
        let mut form = vec![
            ("client_id", client_id.trim().to_string()),
            ("grant_type", "refresh_token".to_string()),
            ("refresh_token", refresh),
        ];
        if !client_secret.trim().is_empty() {
            form.push(("client_secret", client_secret.trim().to_string()));
        }

        let res = self
            .http
            .post("https://oauth2.googleapis.com/token")
            .form(&form)
            .send()
            .await
            .map_err(network_error)?;

        check_token_status(res.status(), "token refresh")?;

        let tr: TokenResponse = res.json().await.map_err(network_error)?;

        tokens.access_token = tr.access_token;
        if let Some(refresh) = tr.refresh_token {
            tokens.refresh_token = Some(refresh);
        }
        if let Some(scope) = tr.scope {
            require_upload_scope(&scope)?;
            tokens.scope = scope;
        }
        tokens.expires_at = Utc::now().timestamp() + tr.expires_in - 60;
        self.save_tokens(&tokens)?;
        Ok(tokens.access_token)
    }

    pub async fn revoke_and_disconnect(&self) -> NovaResult<()> {
        let _attempt = self.authorization_lock.try_lock().map_err(|_| {
            NovaError::InvalidInput("Cancel the current sign-in before disconnecting".into())
        })?;
        let _session = self.session_lock.lock().await;
        let result = self.load_tokens();
        self.clear_tokens()?;
        if let Some(tokens) = result? {
            let response = self
                .http
                .post("https://oauth2.googleapis.com/revoke")
                .timeout(Duration::from_secs(10))
                .form(&[("token", tokens.refresh_token.unwrap_or(tokens.access_token))])
                .send()
                .await
                .map_err(|_| NovaError::DriveApi("Signed out locally. Google revocation could not be confirmed; manage access in your Google Account.".into()))?;
            if !response.status().is_success() {
                return Err(NovaError::DriveApi(format!(
                    "Signed out locally. Google did not confirm revocation (HTTP {}).",
                    response.status().as_u16()
                )));
            }
        }
        Ok(())
    }

    pub async fn get_status(
        &self,
        client_id: &str,
        client_secret: &str,
    ) -> NovaResult<DriveStatus> {
        if self.load_tokens()?.is_none() {
            return Ok(DriveStatus::default());
        }
        let token = self
            .get_valid_access_token(client_id, client_secret)
            .await?;
        match self.verify_account(&token).await {
            Err(NovaError::AuthRequired(_)) => {
                let fresh = self
                    .access_token(client_id, client_secret, Some(&token))
                    .await?;
                self.verify_account(&fresh).await
            }
            result => result,
        }
    }

    pub async fn account_id(&self, token: &str) -> NovaResult<String> {
        let response: AboutResp = send_read(
            self.http
                .get("https://www.googleapis.com/drive/v3/about?fields=user(permissionId)")
                .bearer_auth(token),
            "identify archive account",
        )
        .await?
        .json()
        .await
        .map_err(network_error)?;
        response
            .user
            .and_then(|user| user.permission_id)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| {
                NovaError::DriveApi("Google did not return the archive account ID".into())
            })
    }

    async fn verify_account(&self, token: &str) -> NovaResult<DriveStatus> {
        let res = send_read(self.http
            .get("https://www.googleapis.com/drive/v3/about?fields=user(displayName,emailAddress),storageQuota(limit,usage)")
            .bearer_auth(token), "account verification").await?;
        let about: AboutResp = res.json().await.map_err(network_error)?;
        if about.user.is_none() {
            return Err(NovaError::DriveApi(
                "Google did not return an account identity".into(),
            ));
        }
        Ok(DriveStatus {
            connected: true,
            user_email: about.user.as_ref().and_then(|u| u.email_address.clone()),
            user_name: about.user.as_ref().and_then(|u| u.display_name.clone()),
            total_quota_bytes: about
                .storage_quota
                .as_ref()
                .and_then(|quota| quota.limit.as_deref())
                .and_then(|value| value.parse().ok()),
            used_quota_bytes: about
                .storage_quota
                .as_ref()
                .and_then(|quota| quota.usage.as_deref())
                .and_then(|value| value.parse().ok()),
            root_folder_id: None,
            verified_at: Some(Utc::now().timestamp()),
        })
    }

    async fn find_folder(
        &self,
        token: &str,
        name: &str,
        parent_id: Option<&str>,
    ) -> NovaResult<Option<String>> {
        let escaped = name.replace('\\', "\\\\").replace('\'', "\\'");
        let q = match parent_id {
            Some(pid) => format!(
                "name = '{}' and mimeType = 'application/vnd.google-apps.folder' and '{}' in parents and trashed = false",
                escaped, pid
            ),
            None => format!(
                "name = '{}' and mimeType = 'application/vnd.google-apps.folder' and 'root' in parents and trashed = false",
                escaped
            ),
        };
        let mut page = String::new();
        loop {
            let request = self
                .http
                .get("https://www.googleapis.com/drive/v3/files")
                .bearer_auth(token)
                .query(&[
                    ("q", q.as_str()),
                    ("fields", "nextPageToken,files(id,name)"),
                ]);
            let request = if page.is_empty() {
                request
            } else {
                request.query(&[("pageToken", &page)])
            };
            let list: DriveListResp = send_read(request, "archive folder lookup")
                .await?
                .json()
                .await
                .map_err(network_error)?;
            if let Some(folder) = list.files.into_iter().next() {
                return Ok(Some(folder.id));
            }
            match list.next_page_token {
                Some(next) if next != page => page = next,
                _ => return Ok(None),
            }
        }
    }

    async fn create_folder(
        &self,
        token: &str,
        name: &str,
        parent_id: Option<&str>,
    ) -> NovaResult<String> {
        let mut body = serde_json::json!({
            "name": name,
            "mimeType": "application/vnd.google-apps.folder"
        });
        if let Some(pid) = parent_id {
            body["parents"] = serde_json::json!([pid]);
        }

        let res = self
            .http
            .post("https://www.googleapis.com/drive/v3/files?fields=id")
            .bearer_auth(token)
            .json(&body)
            .send()
            .await
            .map_err(network_error)?;

        if !res.status().is_success() {
            return Err(drive_status_error(res.status(), "archive folder creation"));
        }
        let created: serde_json::Value = res.json().await.map_err(network_error)?;
        created["id"]
            .as_str()
            .map(|s| s.to_string())
            .ok_or_else(|| NovaError::DriveApi("Missing id in Drive folder response".to_string()))
    }

    pub async fn ensure_folder_hierarchy(
        &self,
        token: &str,
        root_name: &str,
        target_subfolder: &str,
    ) -> NovaResult<String> {
        let root_id = match self.find_folder(token, root_name, None).await? {
            Some(id) => id,
            None => self.create_folder(token, root_name, None).await?,
        };

        match self
            .find_folder(token, target_subfolder, Some(&root_id))
            .await?
        {
            Some(id) => Ok(id),
            None => {
                self.create_folder(token, target_subfolder, Some(&root_id))
                    .await
            }
        }
    }

    pub async fn generate_file_id(&self, token: &str) -> NovaResult<String> {
        let response: serde_json::Value = send_read(
            self.http
                .get("https://www.googleapis.com/drive/v3/files/generateIds?count=1&space=drive")
                .bearer_auth(token),
            "reserve archive file ID",
        )
        .await?
        .json()
        .await
        .map_err(network_error)?;
        response["ids"][0]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| NovaError::DriveApi("Google did not return a reserved file ID".into()))
    }

    pub async fn resumable_upload_and_verify(
        &self,
        token: &str,
        source: UploadSource<'_>,
        control: &TransferControl,
        mut save_session: impl FnMut(&str) -> NovaResult<()>,
        mut progress: impl FnMut(u64, bool) -> NovaResult<()>,
    ) -> NovaResult<UploadedDriveFile> {
        let UploadSource {
            file_id,
            path,
            filename,
            mime_type,
            folder_id,
            sha256: expected_sha256,
            size: expected_size,
            session,
        } = source;
        let object_url = drive_file_url(file_id)?;
        let metadata_request = self
            .http
            .get(object_url)
            .bearer_auth(token)
            .query(&[("fields", FILE_FIELDS)]);
        let existing = metadata_request
            .try_clone()
            .expect("metadata request can be replayed")
            .send()
            .await
            .map_err(network_error)?;

        if existing.status() == reqwest::StatusCode::NOT_FOUND {
            let mut file = tokio::fs::File::open(path).await?;
            if file.metadata().await?.len() != expected_size {
                return Err(NovaError::Conflict(
                    "Source file size changed before upload".into(),
                ));
            }
            let resumed = if let Some(session) = session {
                let session = validate_session_url(session)?;
                match self
                    .transfer_chunks(
                        session,
                        &mut file,
                        mime_type,
                        expected_size,
                        true,
                        control,
                        &mut progress,
                    )
                    .await
                {
                    Ok(()) => true,
                    Err(NovaError::UploadSessionExpired) => false,
                    Err(error) => return Err(error),
                }
            } else {
                false
            };
            if !resumed {
                let metadata = serde_json::json!({
                    "id": file_id,
                    "name": filename,
                    "mimeType": mime_type,
                    "parents": [folder_id],
                });
                let init = self
                    .http
                    .post("https://www.googleapis.com/upload/drive/v3/files?uploadType=resumable")
                    .bearer_auth(token)
                    .header("X-Upload-Content-Type", mime_type)
                    .header("X-Upload-Content-Length", expected_size)
                    .json(&metadata)
                    .send()
                    .await
                    .map_err(network_error)?;
                if init.status().is_success() {
                    let session = upload_session_url(&init)?;
                    save_session(session.as_str())?;
                    self.transfer_chunks(
                        session,
                        &mut file,
                        mime_type,
                        expected_size,
                        false,
                        control,
                        &mut progress,
                    )
                    .await?;
                } else if init.status() != reqwest::StatusCode::CONFLICT {
                    return Err(drive_status_error(init.status(), "start resumable upload"));
                }
            }
        } else if !existing.status().is_success() {
            return Err(drive_status_error(
                existing.status(),
                "check reserved archive file",
            ));
        }

        let verified: DriveFileMeta = send_read(metadata_request, "verify uploaded file")
            .await?
            .json()
            .await
            .map_err(network_error)?;
        if verified.id != file_id
            || verified.trashed
            || verified.parents.len() != 1
            || verified.parents[0] != folder_id
        {
            return Err(NovaError::DriveApi(
                "Drive returned an unexpected archive object".into(),
            ));
        }
        let remote_size = verified
            .size
            .as_deref()
            .and_then(|size| size.parse::<u64>().ok());
        if remote_size != Some(expected_size) {
            return Err(NovaError::ChecksumMismatch {
                expected: format!("size={expected_size}"),
                actual: format!("size={}", verified.size.as_deref().unwrap_or("missing")),
            });
        }
        let remote_sha = verified.sha256_checksum.as_deref().unwrap_or("missing");
        if !remote_sha.eq_ignore_ascii_case(expected_sha256) {
            return Err(NovaError::ChecksumMismatch {
                expected: expected_sha256.into(),
                actual: remote_sha.into(),
            });
        }
        Ok(UploadedDriveFile {
            drive_file_id: verified.id,
            drive_folder_id: folder_id.into(),
            size_bytes: expected_size,
            md5_checksum: verified.md5_checksum,
        })
    }

    async fn transfer_chunks(
        &self,
        session: url::Url,
        file: &mut tokio::fs::File,
        mime_type: &str,
        total: u64,
        mut probe: bool,
        control: &TransferControl,
        progress: &mut impl FnMut(u64, bool) -> NovaResult<()>,
    ) -> NovaResult<()> {
        let mut offset = 0;
        let mut retries = 0;
        loop {
            control
                .checkpoint(|paused| progress(offset, paused))
                .await?;
            let mut request = self.http.put(session.clone());
            if probe {
                request = request
                    .header("Content-Length", 0)
                    .header("Content-Range", format!("bytes */{total}"));
            } else {
                let length = (total - offset).min(UPLOAD_CHUNK_BYTES);
                let mut bytes = vec![0; length as usize];
                file.seek(std::io::SeekFrom::Start(offset)).await?;
                file.read_exact(&mut bytes).await?;
                request = request
                    .header("Content-Type", mime_type)
                    .header("Content-Length", length);
                if length > 0 {
                    request = request.header(
                        "Content-Range",
                        format!("bytes {offset}-{}/{total}", offset + length - 1),
                    );
                }
                request = request.body(bytes);
            }
            match request.send().await {
                Ok(response) if response.status().is_success() => {
                    progress(total, false)?;
                    return Ok(());
                }
                Ok(response) if response.status().as_u16() == 308 => {
                    let next = confirmed_offset(&response, total)?;
                    if next > offset {
                        offset = next;
                        progress(offset, false)?;
                        retries = 0;
                        probe = false;
                        continue;
                    }
                    // A status probe can confirm that the failed chunk must be resent.
                    if probe && next == offset && retries < 4 {
                        probe = false;
                        continue;
                    }
                }
                Ok(response) if response.status() == reqwest::StatusCode::NOT_FOUND => {
                    return Err(NovaError::UploadSessionExpired);
                }
                Ok(response) if !retryable(response.status()) => {
                    return Err(drive_status_error(
                        response.status(),
                        "transfer archive data",
                    ));
                }
                Err(error) if !(error.is_timeout() || error.is_connect() || error.is_request()) => {
                    return Err(network_error(error));
                }
                _ => {}
            }
            if retries >= 3 {
                return Err(NovaError::DriveApi(
                    "Upload stalled after bounded retries".into(),
                ));
            }
            backoff(retries).await;
            retries += 1;
            probe = true;
        }
    }

    pub async fn download_and_verify(
        &self,
        token: &str,
        drive_file_id: &str,
        temp_dest: &Path,
        expected_sha256: &str,
        control: &TransferControl,
        mut progress: impl FnMut(u64, bool) -> NovaResult<()>,
    ) -> NovaResult<()> {
        let response = send_read(
            self.http
                .get(drive_file_url(drive_file_id)?)
                .query(&[("alt", "media")])
                .bearer_auth(token),
            "download archive",
        )
        .await?;
        Self::write_verified_download(response, temp_dest, expected_sha256, control, &mut progress)
            .await
    }

    async fn write_verified_download(
        mut res: reqwest::Response,
        temp_dest: &Path,
        expected_sha256: &str,
        control: &TransferControl,
        progress: &mut impl FnMut(u64, bool) -> NovaResult<()>,
    ) -> NovaResult<()> {
        let mut file = tokio::fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(temp_dest)
            .await?;
        let mut hasher = Sha256::new();
        let mut bytes = 0;

        loop {
            control.checkpoint(|paused| progress(bytes, paused)).await?;
            let Some(chunk) = res.chunk().await.map_err(network_error)? else {
                break;
            };
            hasher.update(&chunk);
            file.write_all(&chunk).await?;
            bytes += chunk.len() as u64;
            progress(bytes, false)?;
        }
        file.flush().await?;
        file.sync_all().await?;

        let actual_sha = hex::encode(hasher.finalize());
        if actual_sha != expected_sha256 {
            return Err(NovaError::ChecksumMismatch {
                expected: expected_sha256.to_string(),
                actual: actual_sha,
            });
        }
        Ok(())
    }
}

fn open_browser(url: &url::Url) -> NovaResult<()> {
    #[cfg(windows)]
    {
        use std::ptr::null;
        use std::ptr::null_mut;
        use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
        let target: Vec<u16> = url
            .as_str()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        // The authorization URL is a fixed HTTPS endpoint with encoded query values.
        let result = unsafe {
            ShellExecuteW(
                null_mut(),
                null(),
                target.as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            )
        } as isize;
        if result <= 32 {
            return Err(NovaError::AuthRequired(format!(
                "Windows could not open the default browser (shell error {result}). Check Default Apps."
            )));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = url;
        Err(NovaError::InvalidInput(
            "Google Drive sign-in requires Windows".into(),
        ))
    }
}

fn network_error(error: reqwest::Error) -> NovaError {
    let message = if error.is_timeout() {
        "Google request timed out"
    } else if error.is_connect() {
        "Could not reach Google. Check your connection, DNS, and TLS settings"
    } else if error.is_decode() {
        "Google returned an unreadable response"
    } else {
        "Google request failed"
    };
    NovaError::DriveApi(message.into())
}

fn check_token_status(status: reqwest::StatusCode, step: &str) -> NovaResult<()> {
    if status.is_success() {
        return Ok(());
    }
    match status.as_u16() {
        400 | 401 | 403 => Err(NovaError::AuthRequired(format!(
            "Google rejected {step} (HTTP {}). Verify the Desktop client and consent settings, then reconnect.",
            status.as_u16()
        ))),
        _ => Err(drive_status_error(status, step)),
    }
}

fn drive_status_error(status: reqwest::StatusCode, step: &str) -> NovaError {
    let guidance = match status.as_u16() {
        401 => return NovaError::AuthRequired("Google rejected the session. Reconnect in Settings.".into()),
        403 => "Check that the Drive API is enabled and that the account granted Cloudora Drive access.",
        404 => "The file or folder was not found for this account.",
        408 | 429 | 500 | 502 | 503 | 504 => "Google may be temporarily unavailable. Try again later.",
        _ => "Check the account and retry the operation.",
    };
    NovaError::DriveApi(format!(
        "{step} failed (HTTP {}). {guidance}",
        status.as_u16()
    ))
}

fn retryable(status: reqwest::StatusCode) -> bool {
    matches!(status.as_u16(), 408 | 429 | 500 | 502 | 503 | 504)
}

async fn backoff(attempt: u32) {
    let jitter = rand::random::<u64>() % 150;
    tokio::time::sleep(Duration::from_millis((250 << attempt) + jitter)).await;
}

async fn send_read(request: reqwest::RequestBuilder, step: &str) -> NovaResult<reqwest::Response> {
    for attempt in 0.. {
        let result = request
            .try_clone()
            .expect("read request is replayable")
            .send()
            .await;
        match result {
            Ok(response) if response.status().is_success() => return Ok(response),
            Ok(response) if attempt >= 3 || !retryable(response.status()) => {
                return Err(drive_status_error(response.status(), step));
            }
            Err(error) if attempt >= 3 || !(error.is_connect() || error.is_timeout()) => {
                return Err(network_error(error));
            }
            _ => backoff(attempt).await,
        }
    }
    unreachable!()
}

fn require_upload_scope(granted: &str) -> NovaResult<()> {
    if granted.split_ascii_whitespace().any(|scope| {
        matches!(
            scope,
            DRIVE_FILE_SCOPE | "https://www.googleapis.com/auth/drive"
        )
    }) {
        return Ok(());
    }
    Err(NovaError::AuthRequired(
        "Google Drive upload permission is required. Sign in again and approve Drive access."
            .into(),
    ))
}

fn packaged_credentials() -> Option<(&'static str, &'static str)> {
    let id = option_env!("CLOUDORA_RELEASE_GOOGLE_CLIENT_ID")?.trim();
    let secret = option_env!("CLOUDORA_RELEASE_GOOGLE_CLIENT_SECRET")?.trim();
    valid_desktop_credentials(id, secret).then_some((id, secret))
}

fn valid_desktop_credentials(id: &str, secret: &str) -> bool {
    id.trim().ends_with(".apps.googleusercontent.com") && !secret.trim().is_empty()
}

pub fn google_drive_setup(client_id: &str, client_secret: &str) -> crate::models::GoogleDriveSetup {
    let (id, secret) = credentials(client_id, client_secret);
    crate::models::GoogleDriveSetup {
        packaged: packaged_credentials().is_some(),
        configured: valid_desktop_credentials(&id, &secret),
    }
}

fn credentials(client_id: &str, client_secret: &str) -> (String, String) {
    // Keep existing profile clients for sessions and files authorized under those clients.
    if valid_desktop_credentials(client_id, client_secret) {
        return (client_id.to_owned(), client_secret.to_owned());
    }
    if let Some((id, secret)) = packaged_credentials() {
        return (id.to_owned(), secret.to_owned());
    }
    (
        std::env::var("CLOUDORA_GOOGLE_CLIENT_ID").unwrap_or_default(),
        std::env::var("CLOUDORA_GOOGLE_CLIENT_SECRET").unwrap_or_default(),
    )
}

fn drive_file_url(id: &str) -> NovaResult<url::Url> {
    if id.is_empty()
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err(NovaError::InvalidInput(
            "Invalid Google Drive file ID".into(),
        ));
    }
    Ok(
        url::Url::parse(&format!("https://www.googleapis.com/drive/v3/files/{id}"))
            .expect("Drive file URL"),
    )
}

fn upload_session_url(response: &reqwest::Response) -> NovaResult<url::Url> {
    let session = response
        .headers()
        .get("location")
        .and_then(|header| header.to_str().ok())
        .ok_or_else(|| NovaError::DriveApi("Google did not supply an upload session".into()))?;
    validate_session_url(session)
}

fn validate_session_url(session: &str) -> NovaResult<url::Url> {
    url::Url::parse(session)
        .ok()
        .filter(|url| {
            url.scheme() == "https"
                && url.host_str() == Some("www.googleapis.com")
                && url.port_or_known_default() == Some(443)
                && url.username().is_empty()
                && url.password().is_none()
                && url.path() == "/upload/drive/v3/files"
        })
        .ok_or_else(|| {
            NovaError::DriveApi("Google returned an invalid resumable upload location".into())
        })
}

fn confirmed_offset(response: &reqwest::Response, total: u64) -> NovaResult<u64> {
    let Some(range) = response.headers().get("range") else {
        return Ok(0);
    };
    range
        .to_str()
        .ok()
        .and_then(|value| value.strip_prefix("bytes=0-"))
        .and_then(|value| value.parse::<u64>().ok())
        .and_then(|end| end.checked_add(1))
        .filter(|&offset| offset < total)
        .ok_or_else(|| NovaError::DriveApi("Google returned an invalid upload range".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncBufReadExt;

    async fn fixture(
        responses: &'static [&'static str],
    ) -> (url::Url, tokio::task::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = url::Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for response in responses {
                let (stream, _) = listener.accept().await.unwrap();
                let mut stream = tokio::io::BufReader::new(stream);
                let mut headers = String::new();
                loop {
                    let mut line = String::new();
                    let size = stream.read_line(&mut line).await.unwrap();
                    if size == 0 || line == "\r\n" {
                        break;
                    }
                    headers.push_str(&line.to_ascii_lowercase());
                }
                let length = headers
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length: "))
                    .map(|value| value.parse().unwrap())
                    .unwrap_or(0);
                let mut body = vec![0; length];
                stream.read_exact(&mut body).await.unwrap();
                headers.push_str(&String::from_utf8_lossy(&body));
                requests.push(headers);
                stream.write_all(response.as_bytes()).await.unwrap();
            }
            requests
        });
        (url, server)
    }

    #[test]
    fn upload_scope_requires_drive_write_access() {
        assert!(require_upload_scope(DRIVE_FILE_SCOPE).is_ok());
        assert!(require_upload_scope("https://www.googleapis.com/auth/drive").is_ok());
        assert!(require_upload_scope("https://www.googleapis.com/auth/drive.readonly").is_err());
    }

    #[tokio::test]
    async fn resumes_from_google_acknowledged_offset_after_transient_failure() {
        let (url, fixture) = fixture(&[
            "HTTP/1.1 503 Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            "HTTP/1.1 308 Resume Incomplete\r\nRange: bytes=0-0\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        ]).await;
        let folder = tempfile::tempdir().unwrap();
        let source = folder.path().join("source");
        tokio::fs::write(&source, b"abc").await.unwrap();
        let mut file = tokio::fs::File::open(source).await.unwrap();
        let mut acknowledged = Vec::new();
        DriveClient::new(folder.path())
            .transfer_chunks(
                url,
                &mut file,
                "application/octet-stream",
                3,
                false,
                &TransferControl::default(),
                &mut |bytes, _| {
                    acknowledged.push(bytes);
                    Ok(())
                },
            )
            .await
            .unwrap();
        let requests = fixture.await.unwrap();
        assert!(requests[0].contains("content-range: bytes 0-2/3"));
        assert!(requests[1].contains("content-range: bytes */3"));
        assert!(requests[2].contains("content-range: bytes 1-2/3"));
        assert!(requests[2].ends_with("bc"));
        assert_eq!(acknowledged, [1, 3]);
    }

    #[tokio::test]
    async fn rate_limited_read_retries_and_download_verifies_written_bytes() {
        let (url, server) = fixture(&[
            "HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            "HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc",
        ])
        .await;
        let response = send_read(Client::new().get(url), "test download")
            .await
            .unwrap();
        let temp = tempfile::NamedTempFile::new().unwrap();
        let expected = hex::encode(Sha256::digest(b"abc"));
        DriveClient::write_verified_download(
            response,
            temp.path(),
            &expected,
            &TransferControl::default(),
            &mut |_, _| Ok(()),
        )
        .await
        .unwrap();
        assert_eq!(tokio::fs::read(temp.path()).await.unwrap(), b"abc");
        assert_eq!(server.await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn checksum_mismatch_and_invalid_auth_are_rejected() {
        let (url, server) = fixture(&[
            "HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc",
            "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        ])
        .await;
        let client = Client::new();
        let response = send_read(client.get(url.clone()), "test download")
            .await
            .unwrap();
        let temp = tempfile::NamedTempFile::new().unwrap();
        assert!(matches!(
            DriveClient::write_verified_download(
                response,
                temp.path(),
                "invalid",
                &TransferControl::default(),
                &mut |_, _| Ok(())
            )
            .await,
            Err(NovaError::ChecksumMismatch { .. }),
        ));
        assert!(matches!(
            send_read(client.get(url), "test invalid token").await,
            Err(NovaError::AuthRequired(_)),
        ));
        assert_eq!(server.await.unwrap().len(), 2);
        assert!(matches!(
            check_token_status(reqwest::StatusCode::BAD_REQUEST, "token refresh"),
            Err(NovaError::AuthRequired(_)),
        ));
    }
}
