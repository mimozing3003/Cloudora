use crate::db::Database;
use crate::drive::{DriveClient, TransferControl, UploadSource};
use crate::error::{NovaError, NovaResult};
use crate::models::{
    AppSettings, ArchiveRecord, ArchiveState, FileCategory, JobRecord, ReArchiveCandidate,
};
use crate::placeholder::{remove_placeholder, write_recovery_manifest};
use crate::scanner::compute_sha256;
use crate::security::{is_file_locked, sanitize_filename, validate_safe_path, ExcludedPaths};
use chrono::Utc;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Executes the 10-step Transactional Archive Pipeline for a single file.
/// If any step fails, the original local file is preserved intact.
pub async fn archive_file_transactional(
    db: &Database,
    drive: &DriveClient,
    app_data_dir: &Path,
    settings: &AppSettings,
    file_id: &str,
) -> NovaResult<ArchiveRecord> {
    archive_with_control(
        db,
        drive,
        app_data_dir,
        settings,
        file_id,
        &TransferControl::default(),
        None,
    )
    .await
}

pub async fn archive_with_control(
    db: &Database,
    drive: &DriveClient,
    app_data_dir: &Path,
    settings: &AppSettings,
    file_id: &str,
    control: &TransferControl,
    retry_checksum: Option<&str>,
) -> NovaResult<ArchiveRecord> {
    control.checkpoint(|_| Ok(())).await?;
    if settings.automation.emergency_stop {
        return Err(NovaError::SecurityViolation(
            "Emergency Stop is active: all archiving and local deletion operations are halted"
                .to_string(),
        ));
    }
    if settings.automation.pause_all {
        return Err(NovaError::Cancelled);
    }

    // STEP 1: Identify candidate file
    let file_rec = db
        .get_file_by_id(file_id)?
        .ok_or_else(|| NovaError::InvalidInput(format!("File not found in index: {}", file_id)))?;
    let local_path = PathBuf::from(&file_rec.path);
    if !local_path.exists() {
        return Err(NovaError::InvalidInput(format!(
            "Local file no longer exists: {}",
            file_rec.path
        )));
    }

    // STEP 2: Check location against protected directories & symlinks/junctions
    validate_safe_path(&local_path)?;

    // STEP 3: Check whether the file is locked or actively being used
    if is_file_locked(&local_path) {
        db.append_audit_log(
            "pipeline",
            "ARCHIVE_ABORTED_LOCKED",
            Some(&file_rec.path),
            "blocked",
            "File is currently locked by another process",
        )?;
        return Err(NovaError::FileLocked(file_rec.path.clone()));
    }

    // STEP 4: Check user policy & Storage Guardian exclusions
    if settings.storage_guardian_mode && file_rec.is_pinned {
        return Err(NovaError::SecurityViolation(
            "File is pinned by Storage Guardian".to_string(),
        ));
    }
    if ExcludedPaths::new(&settings.excluded_paths).contains(&local_path) {
        return Err(NovaError::SecurityViolation(
            "File is in an excluded path".into(),
        ));
    }
    if settings.excluded_extensions.iter().any(|ext| {
        ext.trim()
            .trim_start_matches('.')
            .eq_ignore_ascii_case(&file_rec.extension)
    }) {
        return Err(NovaError::SecurityViolation(
            "File extension is excluded by policy".to_string(),
        ));
    }

    let source = local_path.clone();
    let (sha256, size, modified) = tokio::task::spawn_blocking(move || {
        let before = std::fs::metadata(&source)?;
        if !before.is_file() {
            return Err(NovaError::InvalidInput(
                "Archive source must be a file".into(),
            ));
        }
        let modified = before.modified()?;
        let checksum = compute_sha256(&source)?;
        let after = std::fs::metadata(&source)?;
        if before.len() != after.len() || modified != after.modified()? {
            return Err(NovaError::Conflict(
                "Source changed while calculating SHA-256".into(),
            ));
        }
        Ok((checksum, before.len(), modified))
    })
    .await
    .map_err(|error| NovaError::InvalidInput(error.to_string()))??;

    if retry_checksum.is_some_and(|checksum| checksum != sha256) {
        return Err(NovaError::Conflict(
            "The source changed. Select it again to approve archiving the new version.".into(),
        ));
    }
    let now = Utc::now().timestamp();
    let subfolder = category_to_drive_folder(&file_rec.category);
    let id = uuid::Uuid::new_v4().to_string();
    let mut record = ArchiveRecord {
        id: id.clone(),
        file_id: file_rec.id.clone(),
        original_path: file_rec.path.clone(),
        original_filename: file_rec.filename.clone(),
        placeholder_path: String::new(),
        drive_file_id: String::new(),
        drive_folder_id: String::new(),
        drive_folder_name: subfolder.to_string(),
        size_bytes: size,
        mime_type: file_rec.detected_mime.clone(),
        sha256,
        md5_checksum: None,
        original_modified_at: modified
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs() as i64)
            .unwrap_or(file_rec.modified_at),
        archived_at: now,
        archive_status: ArchiveState::Archived.as_str().to_string(),
        restoration_status: "local_retained".into(),
        dry_run: settings.dry_run_mode,
    };

    if record.dry_run {
        record.drive_file_id = format!("dry-run-{id}");
        record.archive_status = "dry_run_verified".into();
        record.restoration_status = "not_needed".into();
        db.insert_archive_record(&record)?;
        db.append_audit_log(
            "pipeline",
            "ARCHIVE_DRY_RUN",
            None,
            "success",
            "Local SHA-256 calculated",
        )?;
        return Ok(record);
    }

    let key = format!("archive-v2:{}:{}", file_rec.id, record.sha256);
    let (job_id, reserved_id) = db.claim_upload_job(
        &JobRecord {
            id,
            job_type: "upload".into(),
            target_id: file_rec.id.clone(),
            file_path: file_rec.path.clone(),
            status: "in_progress".into(),
            priority: 5,
            progress_pct: 0.0,
            bytes_transferred: 0,
            total_bytes: size,
            retry_count: 0,
            error_message: None,
            created_at: now,
            updated_at: now,
        },
        &key,
    )?;
    record.id.clone_from(&job_id);
    let mut transferred = 0;
    let result: NovaResult<ArchiveRecord> = async {
        // An interrupted job may have committed the archive before recording completion.
        if let Some(committed) = db.get_archive_record(&job_id)? {
            return Ok(committed);
        }
        let token = drive
            .get_valid_access_token(&settings.google_client_id, &settings.google_client_secret)
            .await?;
        let owner = drive.account_id(&token).await?;
        db.bind_upload_account(&job_id, &owner)?;
        let folder = drive
            .ensure_folder_hierarchy(&token, &settings.drive_root_folder, subfolder)
            .await?;
        let remote_id = match reserved_id {
            Some(id) => id,
            None => {
                let id = drive.generate_file_id(&token).await?;
                db.reserve_upload_file(&job_id, &id)?;
                id
            }
        };
        let mut last_update = std::time::Instant::now();
        let mut was_paused = false;
        let session = db.load_upload_session(&job_id)?;
        let uploaded = drive
            .resumable_upload_and_verify(
                &token,
                UploadSource {
                    file_id: &remote_id,
                    path: &local_path,
                    filename: &file_rec.filename,
                    mime_type: &file_rec.detected_mime,
                    folder_id: &folder,
                    sha256: &record.sha256,
                    size,
                    session: session.as_deref(),
                },
                control,
                |url| db.save_upload_session(&job_id, Some(url)),
                |bytes, paused| {
                    transferred = bytes;
                    if paused != was_paused
                        || bytes == size
                        || last_update.elapsed().as_millis() >= 250
                    {
                        let pct = if size > 0 {
                            (bytes as f64 / size as f64 * 100.0).min(99.0)
                        } else {
                            0.0
                        };
                        let status = if paused { "paused" } else { "in_progress" };
                        db.update_upload_job_status(&job_id, status, pct, bytes, None)?;
                        last_update = std::time::Instant::now();
                        was_paused = paused;
                    }
                    Ok(())
                },
            )
            .await?;
        record.drive_file_id = uploaded.drive_file_id;
        record.drive_folder_id = uploaded.drive_folder_id;
        record.md5_checksum = uploaded.md5_checksum;
        write_recovery_manifest(app_data_dir, &record)?;
        db.insert_archive_record(&record)?;
        Ok(record)
    }
    .await;
    match result {
        Ok(record) => {
            db.update_upload_job_status(&job_id, "completed", 100.0, size, None)?;
            db.save_upload_session(&job_id, None)?;
            db.append_audit_log(
                "pipeline",
                "ARCHIVE_COMPLETED",
                None,
                "success",
                "Remote SHA-256 verified and recovery record committed. Local source retained.",
            )?;
            Ok(record)
        }
        Err(error) => {
            let status = if matches!(error, NovaError::Cancelled) {
                "cancelled"
            } else {
                "failed"
            };
            db.update_upload_job_status(
                &job_id,
                status,
                0.0,
                transferred,
                Some(&error.to_string()),
            )?;
            Err(error)
        }
    }
}

/// Restores a verified Drive copy using a temporary file on the destination volume.
pub async fn restore_archive_file(
    db: &Database,
    drive: &DriveClient,
    _app_data_dir: &Path,
    settings: &AppSettings,
    archive_id: &str,
    custom_dest_dir: Option<&str>,
    overwrite_approved: bool,
) -> NovaResult<String> {
    restore_with_control(
        db,
        drive,
        settings,
        archive_id,
        custom_dest_dir,
        overwrite_approved,
        &TransferControl::default(),
    )
    .await
}

pub async fn restore_with_control(
    db: &Database,
    drive: &DriveClient,
    settings: &AppSettings,
    archive_id: &str,
    custom_dest_dir: Option<&str>,
    overwrite_approved: bool,
    control: &TransferControl,
) -> NovaResult<String> {
    control.checkpoint(|_| Ok(())).await?;
    let rec = db
        .get_archive_record(archive_id)?
        .ok_or_else(|| NovaError::InvalidInput("Archive record not found".into()))?;
    if rec.dry_run {
        return Err(NovaError::InvalidInput(
            "Dry-run records have no Google Drive copy".into(),
        ));
    }

    let dest_path = match custom_dest_dir.filter(|dir| !dir.trim().is_empty()) {
        Some(dir) => PathBuf::from(dir).join(sanitize_filename(&rec.original_filename)?),
        None => PathBuf::from(&rec.original_path),
    };
    validate_safe_path(&dest_path)?;
    if !dest_path.is_absolute() {
        return Err(NovaError::InvalidInput(
            "Restore destination must be an absolute path".into(),
        ));
    }
    if dest_path.exists() && !overwrite_approved {
        return Err(destination_conflict(&dest_path));
    }

    let job_id = format!("restore:{archive_id}");
    let dest_str = dest_path.to_string_lossy().into_owned();
    db.claim_download_job(&job_id, archive_id, &dest_str, rec.size_bytes)?;
    let mut transferred = 0;
    let result: NovaResult<()> = async {
        let token = drive
            .get_valid_access_token(&settings.google_client_id, &settings.google_client_secret)
            .await?;
        let parent = dest_path
            .parent()
            .ok_or_else(|| NovaError::InvalidInput("Select a restore folder".into()))?;
        tokio::fs::create_dir_all(parent).await?;
        validate_safe_path(&dest_path)?;
        let temp = tempfile::Builder::new()
            .prefix(".cloudora-restore-")
            .tempfile_in(parent)?;
        let mut last_update = std::time::Instant::now();
        let mut was_paused = false;
        drive
            .download_and_verify(
                &token,
                &rec.drive_file_id,
                temp.path(),
                &rec.sha256,
                control,
                |bytes, paused| {
                    transferred = bytes;
                    if paused != was_paused || last_update.elapsed().as_millis() >= 250 {
                        db.update_download_job(
                            &job_id,
                            if paused { "paused" } else { "in_progress" },
                            bytes,
                            None,
                        )?;
                        last_update = std::time::Instant::now();
                        was_paused = paused;
                    }
                    Ok(())
                },
            )
            .await?;
        control
            .checkpoint(|paused| {
                db.update_download_job(
                    &job_id,
                    if paused { "paused" } else { "in_progress" },
                    transferred,
                    None,
                )
            })
            .await?;
        validate_safe_path(&dest_path)?;
        place_restored_file(temp, &dest_path, overwrite_approved)?;
        let mtime = std::fs::metadata(&dest_path)?
            .modified()?
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs() as i64)
            .unwrap_or_else(|_| Utc::now().timestamp());
        db.mark_restored(archive_id, &dest_str, mtime)?;
        if !rec.placeholder_path.is_empty() {
            let path = Path::new(&rec.placeholder_path);
            validate_safe_path(path)?;
            remove_placeholder(path)?;
        }
        db.append_audit_log(
            "restore",
            "RESTORE_COMPLETED",
            None,
            "success",
            "Restored after SHA-256 verification",
        )?;
        Ok(())
    }
    .await;
    match result {
        Ok(()) => {
            db.update_download_job(&job_id, "completed", transferred, None)?;
            Ok(dest_str)
        }
        Err(error) => {
            let status = if matches!(error, NovaError::Cancelled) {
                "cancelled"
            } else {
                "failed"
            };
            db.update_download_job(&job_id, status, transferred, Some(&error.to_string()))?;
            Err(error)
        }
    }
}

fn destination_conflict(path: &Path) -> NovaError {
    NovaError::Conflict(format!(
        "Destination file already exists: {}",
        path.display()
    ))
}

fn place_restored_file(
    temp: tempfile::NamedTempFile,
    path: &Path,
    overwrite: bool,
) -> NovaResult<()> {
    let result = if overwrite {
        temp.persist(path)
    } else {
        temp.persist_noclobber(path)
    };
    result.map_err(|error| {
        if error.error.kind() == std::io::ErrorKind::AlreadyExists {
            destination_conflict(path)
        } else {
            NovaError::Io(error.error)
        }
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn restore_commit_respects_late_destination_collision() {
        let directory = tempfile::tempdir().unwrap();
        let dest = directory.path().join("document.txt");
        let mut temp = tempfile::NamedTempFile::new_in(directory.path()).unwrap();
        temp.write_all(b"verified").unwrap();
        std::fs::write(&dest, b"existing").unwrap();
        assert!(matches!(
            place_restored_file(temp, &dest, false),
            Err(NovaError::Conflict(_))
        ));
        assert_eq!(std::fs::read(&dest).unwrap(), b"existing");
        let mut temp = tempfile::NamedTempFile::new_in(directory.path()).unwrap();
        temp.write_all(b"verified").unwrap();
        place_restored_file(temp, &dest, true).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"verified");
    }
}

/// Evaluates restored files for intelligent re-archiving eligibility.
pub fn evaluate_rearchive_candidates(
    db: &Database,
    settings: &AppSettings,
) -> NovaResult<Vec<ReArchiveCandidate>> {
    let now = Utc::now().timestamp();
    let restored = db.list_restored_history()?;
    let mut out = Vec::new();

    for (rec, restored_at, restored_to, mtime_at_restore) in restored {
        let path = Path::new(&restored_to);
        if !path.exists() {
            continue;
        }
        let days_since = ((now - restored_at).max(0)) / 86_400;
        let current_mtime = std::fs::metadata(path)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(mtime_at_restore);

        let modified = current_mtime != mtime_at_restore;
        let is_pinned = db
            .get_file_by_id(&rec.file_id)?
            .map(|f| f.is_pinned)
            .unwrap_or(false);
        let locked = is_file_locked(path);

        let (eligible, reason) = if is_pinned {
            (false, "Pinned by user / Storage Guardian".to_string())
        } else if locked {
            (false, "Currently in use by another application".to_string())
        } else if days_since < settings.min_restored_days {
            (
                false,
                format!(
                    "Within minimum restored grace period ({}/{} days)",
                    days_since, settings.min_restored_days
                ),
            )
        } else if modified {
            (
                true,
                "Modified since restoration — will upload & verify new version before archiving"
                    .to_string(),
            )
        } else {
            (
                true,
                format!(
                    "Inactive for {} days (policy: {} days) — ready to re-archive",
                    days_since, settings.min_restored_days
                ),
            )
        };

        out.push(ReArchiveCandidate {
            archive_id: rec.id,
            file_id: rec.file_id,
            local_path: restored_to,
            filename: rec.original_filename,
            size_bytes: rec.size_bytes,
            restored_at,
            days_since_restore: days_since,
            modified_since_restore: modified,
            is_pinned,
            eligible,
            reason,
        });
    }

    Ok(out)
}

fn category_to_drive_folder(cat: &str) -> &'static str {
    if cat == FileCategory::Academic.as_str() {
        "Academic"
    } else if cat == FileCategory::Professional.as_str() {
        "Professional"
    } else if cat == FileCategory::Financial.as_str() {
        "Financial"
    } else if cat == FileCategory::Personal.as_str()
        || cat == FileCategory::PotentiallySensitive.as_str()
    {
        "Documents"
    } else if cat == FileCategory::PersonalPhotos.as_str() {
        "Images"
    } else if cat == FileCategory::Media.as_str() {
        "Videos"
    } else if cat == FileCategory::Archives.as_str()
        || cat == FileCategory::Downloads.as_str()
        || cat == FileCategory::Duplicate.as_str()
        || cat == FileCategory::LargeFile.as_str()
        || cat == FileCategory::TemporaryUser.as_str()
    {
        "Archives"
    } else {
        "Other"
    }
}
