use crate::db::Database;
use crate::drive::{DriveClient, TransferControl};
use crate::error::{NovaError, NovaResult};
use crate::models::{
    AppSettings, ArchiveRecommendation, ArchiveRecord, AuditLogEntry, DriveStatus, FileRecord,
    JobRecord, ReArchiveCandidate, StorageOverview, UserProfile,
};
use crate::pipeline::{archive_with_control, evaluate_rearchive_candidates, restore_with_control};
use crate::scanner::indexed_recommendations;
use crate::scanner::{get_storage_overview as compute_overview, scan_with_control, ScanControl};
use chrono::Utc;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{Emitter, Manager, State};

pub struct ProfileContext {
    pub profile_id: String,
    pub profile_dir: PathBuf,
    pub db: Database,
    pub drive: DriveClient,
}

pub struct AppState {
    pub root_data_dir: PathBuf,
    pub ctx: Mutex<ProfileContext>,
    pub pending_restore_id: Mutex<Option<String>>,
    pub file_operation: tokio::sync::Mutex<()>,
    pub scan_control: Mutex<Option<ScanControl>>,
    pub transfer_control: Mutex<Option<TransferControl>>,
    pub scan_schedule_changed: tokio::sync::Notify,
}

pub fn open_profile_context(root_data_dir: &Path, profile_id: &str) -> NovaResult<ProfileContext> {
    if profile_id.is_empty()
        || profile_id.len() > 64
        || !profile_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err(NovaError::InvalidInput(
            "Use 1–64 letters, digits, hyphens, or underscores for a profile ID".into(),
        ));
    }
    let id = profile_id.to_ascii_lowercase();
    crate::security::sanitize_filename(&id)?;
    let profile_dir = root_data_dir.join("profiles").join(&id);
    std::fs::create_dir_all(&profile_dir)?;
    let _guard = lock_profile_operations(&profile_dir)?;
    let db = Database::open(&profile_dir.join("cloudora.db"))?;
    let drive = DriveClient::new(&profile_dir);
    Ok(ProfileContext {
        profile_id: id,
        profile_dir,
        db,
        drive,
    })
}

fn lock_profile_operations(directory: &Path) -> NovaResult<std::fs::File> {
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join("operations.lock"))?;
    lock.try_lock().map_err(|error| match error {
        std::fs::TryLockError::WouldBlock => {
            NovaError::Conflict("This profile is busy in another Cloudora process".into())
        }
        std::fs::TryLockError::Error(error) => NovaError::Io(error),
    })?;
    Ok(lock)
}

fn busy() -> NovaError {
    NovaError::Conflict("A file operation is already running for this Cloudora window".into())
}

#[tauri::command]
pub fn get_pending_restore_id(state: State<'_, AppState>) -> Option<String> {
    state
        .pending_restore_id
        .lock()
        .ok()
        .and_then(|mut g| g.take())
}

#[tauri::command]
pub fn list_profiles(state: State<'_, AppState>) -> NovaResult<Vec<UserProfile>> {
    let profiles_dir = state.root_data_dir.join("profiles");
    std::fs::create_dir_all(&profiles_dir)?;
    let mut out = Vec::new();
    for entry in std::fs::read_dir(&profiles_dir)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            let id = entry.file_name().to_string_lossy().to_string();
            out.push(UserProfile {
                display_name: id.clone(),
                id,
                created_at: Utc::now().timestamp(),
            });
        }
    }
    if out.is_empty() {
        out.push(UserProfile {
            id: "default".to_string(),
            display_name: "Default User".to_string(),
            created_at: Utc::now().timestamp(),
        });
    }
    Ok(out)
}

#[tauri::command]
pub fn switch_profile(state: State<'_, AppState>, profile_id: String) -> NovaResult<String> {
    let _operation = state.file_operation.try_lock().map_err(|_| busy())?;
    let mut guard = state
        .ctx
        .lock()
        .map_err(|_| NovaError::InvalidInput("Profile mutex poisoned".to_string()))?;
    if profile_id.eq_ignore_ascii_case(&guard.profile_id) {
        return Ok(guard.profile_id.clone());
    }
    guard.drive.cancel_connection();
    let next = open_profile_context(&state.root_data_dir, &profile_id)?;
    let active_id = next.profile_id.clone();
    *guard = next;
    state.scan_schedule_changed.notify_one();
    Ok(active_id)
}

#[tauri::command]
pub fn get_default_folders() -> Vec<String> {
    let mut folders = Vec::new();
    for opt in [
        dirs::desktop_dir(),
        dirs::document_dir(),
        dirs::picture_dir(),
        dirs::video_dir(),
        dirs::audio_dir(),
        dirs::download_dir(),
    ] {
        if let Some(p) = opt {
            if p.exists() {
                folders.push(p.to_string_lossy().to_string());
            }
        }
    }
    folders
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> NovaResult<AppSettings> {
    let guard = state
        .ctx
        .lock()
        .map_err(|_| NovaError::InvalidInput("Profile mutex poisoned".to_string()))?;
    let mut s = guard.db.get_settings()?;
    s.profile_id = guard.profile_id.clone();
    s.google_client_secret.clear();
    Ok(s)
}

#[tauri::command]
pub fn save_settings(state: State<'_, AppState>, mut settings: AppSettings) -> NovaResult<()> {
    let guard = state
        .ctx
        .lock()
        .map_err(|_| NovaError::InvalidInput("Profile mutex poisoned".to_string()))?;
    let previous = guard.db.get_settings()?;
    if settings.google_client_secret.is_empty()
        && settings.google_client_id.trim() == previous.google_client_id.trim()
    {
        settings.google_client_secret = previous.google_client_secret;
    }
    settings.auto_delete_approved = false;
    settings.automation.auto_delete_local = false;
    for folder in &settings.watched_folders {
        if !Path::new(folder).is_absolute() {
            return Err(NovaError::InvalidInput(
                "Watched folders must be absolute paths".into(),
            ));
        }
        crate::security::validate_safe_path(Path::new(folder))?;
    }
    guard.db.save_settings(&settings)?;
    state.scan_schedule_changed.notify_one();
    if let Some(control) = state.scan_control.lock().expect("scan control").as_ref() {
        if settings.automation.emergency_stop {
            control.command("cancel")?;
        } else if settings.automation.pause_all != previous.automation.pause_all {
            control.command(if settings.automation.pause_all {
                "pause"
            } else {
                "resume"
            })?;
        }
    }
    if let Some(control) = state
        .transfer_control
        .lock()
        .expect("transfer control")
        .as_ref()
    {
        if settings.automation.emergency_stop {
            control.command("cancel")?;
        } else if settings.automation.pause_all != previous.automation.pause_all {
            control.command(if settings.automation.pause_all {
                "pause"
            } else {
                "resume"
            })?;
        }
    }
    guard.db.append_audit_log(
        "user",
        "SETTINGS_UPDATED",
        None,
        "success",
        &format!(
            "profile={}, dry_run={}, auto_delete={}, emergency_stop={}",
            guard.profile_id,
            settings.dry_run_mode,
            settings.auto_delete_approved,
            settings.automation.emergency_stop
        ),
    )?;
    Ok(())
}

#[tauri::command]
pub async fn start_scan(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    folders: Option<Vec<String>>,
) -> NovaResult<crate::models::ScanProgress> {
    run_scan(&app, &state, folders, false).await
}

async fn run_scan(
    app: &tauri::AppHandle,
    state: &AppState,
    folders: Option<Vec<String>>,
    scheduled: bool,
) -> NovaResult<crate::models::ScanProgress> {
    let _operation = state.file_operation.try_lock().map_err(|_| busy())?;
    let (db, settings, directory) = {
        let guard = state.ctx.lock().expect("profile context");
        (
            guard.db.clone(),
            guard.db.get_settings()?,
            guard.profile_dir.clone(),
        )
    };
    let _profile_lock = lock_profile_operations(&directory)?;
    if scheduled && !can_auto_scan(&settings) {
        return Err(NovaError::Cancelled);
    }

    let targets = match folders {
        Some(roots) if !roots.is_empty() => roots,
        _ if !settings.watched_folders.is_empty() => settings.watched_folders.clone(),
        _ => get_default_folders(),
    };
    if scheduled {
        let delay = schedule_delay(&db, &settings)?;
        if !delay.is_zero() {
            return Err(NovaError::Cancelled);
        }
        db.append_audit_log(
            "scheduler",
            "AUTO_SCAN_STARTED",
            None,
            "running",
            "Scheduled scan started",
        )?;
    }
    let control = ScanControl::default();
    *state.scan_control.lock().expect("scan control") = Some(control.clone());
    let app = app.clone();
    let result = tokio::task::spawn_blocking(move || {
        scan_with_control(&db, &targets, &settings, &control, |progress| {
            let _ = app.emit("scan-progress", progress);
        })
    })
    .await;
    *state.scan_control.lock().expect("scan control") = None;
    if !scheduled {
        state.scan_schedule_changed.notify_one();
    }
    result.map_err(|error| NovaError::InvalidInput(error.to_string()))?
}

#[tauri::command]
pub fn control_scan(state: State<'_, AppState>, action: String) -> NovaResult<()> {
    let guard = state.scan_control.lock().expect("scan control");
    if let Some(control) = guard.as_ref() {
        control.command(&action)?;
    }
    Ok(())
}

fn can_auto_scan(settings: &AppSettings) -> bool {
    settings.automation.auto_scan
        && !settings.watched_folders.is_empty()
        && !settings.automation.pause_all
        && !settings.automation.emergency_stop
}

fn schedule_delay(db: &Database, settings: &AppSettings) -> NovaResult<std::time::Duration> {
    let interval = i64::from(settings.automation.scan_frequency_hours.clamp(1, 720)) * 3600;
    let last_scan = db.last_scan_timestamp()?;
    let remaining = last_scan
        .saturating_add(interval)
        .saturating_sub(Utc::now().timestamp());
    Ok(std::time::Duration::from_secs(
        remaining.clamp(0, interval) as u64
    ))
}

pub async fn scan_scheduler(app: tauri::AppHandle) {
    let state = app.state::<AppState>();
    loop {
        let delay = {
            let context = state.ctx.lock().expect("profile context");
            context.db.get_settings().and_then(|settings| {
                if can_auto_scan(&settings) {
                    schedule_delay(&context.db, &settings).map(Some)
                } else {
                    Ok(None)
                }
            })
        };
        match delay {
            Ok(Some(delay)) if delay.is_zero() => {
                if let Err(error) = run_scan(&app, &state, None, true).await {
                    if matches!(error, NovaError::Conflict(_) | NovaError::Cancelled) {
                        tokio::select! {
                            _ = state.scan_schedule_changed.notified() => {},
                            _ = tokio::time::sleep(std::time::Duration::from_secs(60)) => {},
                        }
                    } else {
                        let context = state.ctx.lock().expect("profile context");
                        let _ = context.db.append_audit_log(
                            "scheduler",
                            "AUTO_SCAN_FAILED",
                            None,
                            "failed",
                            "Scheduled scan failed. Check watched folders and scan manually.",
                        );
                    }
                }
            }
            Ok(Some(delay)) => {
                tokio::select! {
                    _ = state.scan_schedule_changed.notified() => {},
                    _ = tokio::time::sleep(delay) => {},
                }
            }
            Ok(None) => state.scan_schedule_changed.notified().await,
            Err(_) => {
                // Invalid settings require an explicit change before the next attempt.
                state.scan_schedule_changed.notified().await;
            }
        }
    }
}

#[tauri::command]
pub async fn get_storage_overview(state: State<'_, AppState>) -> NovaResult<StorageOverview> {
    let db = state.ctx.lock().expect("profile context").db.clone();
    tokio::task::spawn_blocking(move || {
        let settings = db.get_settings()?;
        compute_overview(&db, &settings)
    })
    .await
    .map_err(|error| NovaError::InvalidInput(error.to_string()))?
}

#[tauri::command]
pub fn list_files(
    state: State<'_, AppState>,
    limit: Option<usize>,
    category: Option<String>,
    offset: Option<usize>,
    search: Option<String>,
) -> NovaResult<Vec<FileRecord>> {
    let guard = state
        .ctx
        .lock()
        .map_err(|_| NovaError::InvalidInput("Profile mutex poisoned".to_string()))?;
    guard.db.list_file_page(
        limit.unwrap_or(100).clamp(1, 501),
        offset.unwrap_or_default().min(i64::MAX as usize),
        category.as_deref(),
        search.as_deref().map(str::trim),
    )
}

#[tauri::command]
pub fn set_file_pinned(
    state: State<'_, AppState>,
    file_id: String,
    pinned: bool,
) -> NovaResult<()> {
    let guard = state
        .ctx
        .lock()
        .map_err(|_| NovaError::InvalidInput("Profile mutex poisoned".to_string()))?;
    guard.db.set_file_pinned(&file_id, pinned)?;
    guard.db.append_audit_log(
        "user",
        if pinned {
            "FILE_PINNED"
        } else {
            "FILE_UNPINNED"
        },
        Some(&file_id),
        "success",
        "Updated Storage Guardian pin state",
    )?;
    Ok(())
}

#[tauri::command]
pub async fn get_recommendations(
    state: State<'_, AppState>,
) -> NovaResult<Vec<ArchiveRecommendation>> {
    let db = state.ctx.lock().expect("profile context").db.clone();
    tokio::task::spawn_blocking(move || {
        let settings = db.get_settings()?;
        let mut recommendations = indexed_recommendations(&db, &settings)?;
        recommendations.truncate(100);
        Ok(recommendations)
    })
    .await
    .map_err(|error| NovaError::InvalidInput(error.to_string()))?
}

#[tauri::command]
pub async fn connect_google_drive(state: State<'_, AppState>) -> NovaResult<DriveStatus> {
    let (db, drive, settings) = {
        let guard = state
            .ctx
            .lock()
            .map_err(|_| NovaError::InvalidInput("Profile mutex poisoned".to_string()))?;
        (
            guard.db.clone(),
            guard.drive.clone(),
            guard.db.get_settings()?,
        )
    };
    let status = drive
        .connect(&settings.google_client_id, &settings.google_client_secret)
        .await?;
    db.append_audit_log(
        "user",
        "GOOGLE_DRIVE_CONNECTED",
        None,
        "success",
        "OAuth 2.0 PKCE authentication completed and encrypted via DPAPI",
    )?;
    Ok(status)
}

#[tauri::command]
pub fn cancel_google_drive_connection(state: State<'_, AppState>) -> NovaResult<()> {
    let guard = state
        .ctx
        .lock()
        .map_err(|_| NovaError::InvalidInput("Profile mutex poisoned".into()))?;
    guard.drive.cancel_connection();
    Ok(())
}

#[tauri::command]
pub async fn disconnect_google_drive(state: State<'_, AppState>) -> NovaResult<()> {
    let (db, drive) = {
        let guard = state
            .ctx
            .lock()
            .map_err(|_| NovaError::InvalidInput("Profile mutex poisoned".to_string()))?;
        (guard.db.clone(), guard.drive.clone())
    };
    drive.revoke_and_disconnect().await?;
    db.append_audit_log(
        "user",
        "GOOGLE_DRIVE_DISCONNECTED",
        None,
        "success",
        "OAuth tokens revoked and DPAPI vault cleared",
    )?;
    Ok(())
}

#[tauri::command]
pub fn get_google_drive_setup(
    state: State<'_, AppState>,
) -> NovaResult<crate::models::GoogleDriveSetup> {
    let guard = state
        .ctx
        .lock()
        .map_err(|_| NovaError::InvalidInput("Profile mutex poisoned".into()))?;
    let settings = guard.db.get_settings()?;
    Ok(crate::drive::google_drive_setup(
        &settings.google_client_id,
        &settings.google_client_secret,
    ))
}

#[tauri::command]
pub async fn get_drive_status(state: State<'_, AppState>) -> NovaResult<DriveStatus> {
    let (drive, settings) = {
        let guard = state
            .ctx
            .lock()
            .map_err(|_| NovaError::InvalidInput("Profile mutex poisoned".to_string()))?;
        (guard.drive.clone(), guard.db.get_settings()?)
    };
    drive
        .get_status(&settings.google_client_id, &settings.google_client_secret)
        .await
}

struct ActiveTransfer<'a> {
    control: TransferControl,
    slot: &'a Mutex<Option<TransferControl>>,
}

impl<'a> ActiveTransfer<'a> {
    fn start(slot: &'a Mutex<Option<TransferControl>>) -> Self {
        let control = TransferControl::default();
        *slot.lock().expect("transfer control") = Some(control.clone());
        Self { control, slot }
    }
}

impl Drop for ActiveTransfer<'_> {
    fn drop(&mut self) {
        *self.slot.lock().expect("transfer control") = None;
    }
}

#[tauri::command]
pub fn control_transfer(state: State<'_, AppState>, action: String) -> NovaResult<()> {
    let guard = state.transfer_control.lock().expect("transfer control");
    if let Some(control) = guard.as_ref() {
        control.command(&action)?;
    }
    Ok(())
}

#[tauri::command]
pub async fn archive_files(
    state: State<'_, AppState>,
    file_ids: Vec<String>,
    retry_job_id: Option<String>,
    dry_run: Option<bool>,
) -> NovaResult<Vec<ArchiveRecord>> {
    let _operation = state.file_operation.try_lock().map_err(|_| busy())?;
    let (db, drive, profile_dir, mut settings) = {
        let guard = state
            .ctx
            .lock()
            .map_err(|_| NovaError::InvalidInput("Profile mutex poisoned".to_string()))?;
        (
            guard.db.clone(),
            guard.drive.clone(),
            guard.profile_dir.clone(),
            guard.db.get_settings()?,
        )
    };
    let _profile_lock = lock_profile_operations(&profile_dir)?;
    if let Some(dry_run) = dry_run {
        // An explicit confirmation applies to just this selection.
        settings.dry_run_mode = dry_run;
    }
    let retry_checksum = match retry_job_id {
        Some(id) if file_ids.len() == 1 && !settings.dry_run_mode => {
            Some(db.retry_upload_checksum(&id, &file_ids[0])?)
        }
        Some(_) => {
            return Err(NovaError::InvalidInput(
                "Retry one live upload at a time".into(),
            ))
        }
        None => None,
    };
    let transfer = ActiveTransfer::start(&state.transfer_control);
    let mut results = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for fid in file_ids {
        if seen.insert(fid.clone()) {
            let latest = db.get_settings()?;
            if latest.automation.emergency_stop || latest.automation.pause_all {
                return Err(NovaError::Cancelled);
            }
            let rec = archive_with_control(
                &db,
                &drive,
                &profile_dir,
                &settings,
                &fid,
                &transfer.control,
                retry_checksum.as_deref(),
            )
            .await?;
            results.push(rec);
        }
    }
    Ok(results)
}

#[tauri::command]
pub fn list_archives(state: State<'_, AppState>) -> NovaResult<Vec<ArchiveRecord>> {
    let guard = state
        .ctx
        .lock()
        .map_err(|_| NovaError::InvalidInput("Profile mutex poisoned".to_string()))?;
    guard.db.list_archive_records()
}

#[tauri::command]
pub async fn restore_file(
    state: State<'_, AppState>,
    archive_id: String,
    custom_dest_dir: Option<String>,
    overwrite_approved: Option<bool>,
) -> NovaResult<String> {
    let _operation = state.file_operation.try_lock().map_err(|_| busy())?;
    let (db, drive, profile_dir, settings) = {
        let guard = state
            .ctx
            .lock()
            .map_err(|_| NovaError::InvalidInput("Profile mutex poisoned".to_string()))?;
        (
            guard.db.clone(),
            guard.drive.clone(),
            guard.profile_dir.clone(),
            guard.db.get_settings()?,
        )
    };
    let _profile_lock = lock_profile_operations(&profile_dir)?;
    let transfer = ActiveTransfer::start(&state.transfer_control);
    restore_with_control(
        &db,
        &drive,
        &settings,
        &archive_id,
        custom_dest_dir.as_deref(),
        overwrite_approved.unwrap_or(false),
        &transfer.control,
    )
    .await
}

#[tauri::command]
pub async fn get_rearchive_candidates(
    state: State<'_, AppState>,
) -> NovaResult<Vec<ReArchiveCandidate>> {
    let db = state.ctx.lock().expect("profile context").db.clone();
    tokio::task::spawn_blocking(move || {
        let settings = db.get_settings()?;
        evaluate_rearchive_candidates(&db, &settings)
    })
    .await
    .map_err(|error| NovaError::InvalidInput(error.to_string()))?
}

#[tauri::command]
pub fn list_jobs(state: State<'_, AppState>) -> NovaResult<Vec<JobRecord>> {
    let guard = state
        .ctx
        .lock()
        .map_err(|_| NovaError::InvalidInput("Profile mutex poisoned".to_string()))?;
    guard.db.list_jobs()
}

#[tauri::command]
pub fn list_audit_logs(
    state: State<'_, AppState>,
    limit: Option<usize>,
) -> NovaResult<Vec<AuditLogEntry>> {
    let guard = state
        .ctx
        .lock()
        .map_err(|_| NovaError::InvalidInput("Profile mutex poisoned".to_string()))?;
    guard.db.list_audit_logs(limit.unwrap_or(200))
}

#[tauri::command]
pub async fn backup_database(state: State<'_, AppState>) -> NovaResult<String> {
    let (db, profile_dir) = {
        let context = state.ctx.lock().expect("profile context");
        (context.db.clone(), context.profile_dir.clone())
    };
    tokio::task::spawn_blocking(move || {
        let timestamp = Utc::now().format("%Y%m%d_%H%M%S_%3f");
        let dest = profile_dir
            .join("backups")
            .join(format!("cloudora_backup_{timestamp}.db"));
        db.backup_to(&dest)?;
        db.append_audit_log(
            "user",
            "DATABASE_BACKUP",
            None,
            "success",
            "SQLite backup created via VACUUM INTO",
        )?;
        Ok(dest.to_string_lossy().to_string())
    })
    .await
    .map_err(|error| NovaError::InvalidInput(error.to_string()))?
}

#[tauri::command]
pub async fn check_database_integrity(state: State<'_, AppState>) -> NovaResult<bool> {
    let db = state.ctx.lock().expect("profile context").db.clone();
    tokio::task::spawn_blocking(move || db.integrity_check())
        .await
        .map_err(|error| NovaError::InvalidInput(error.to_string()))?
}
