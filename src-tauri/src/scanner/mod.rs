use crate::db::Database;
use crate::error::{NovaError, NovaResult};
use crate::intelligence::{classify_from_prefix, detect_mime, supports_keyword_preview};
use crate::models::{AppSettings, FileRecord, ScanProgress, StorageOverview};
use crate::security::{is_protected_path, validate_safe_path, ExcludedPaths};
use chrono::Utc;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs::{File, Metadata};
use std::io::Read;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};
use sysinfo::{Disks, System};
use walkdir::WalkDir;

#[derive(Clone, Default)]
pub struct ScanControl(Arc<ScanSignal>);

#[derive(Default)]
struct ScanSignal {
    action: Mutex<ScanAction>,
    changed: Condvar,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum ScanAction {
    #[default]
    Running,
    Paused,
    Cancelled,
}

impl ScanControl {
    pub fn command(&self, action: &str) -> NovaResult<()> {
        let mut current = self.0.action.lock().expect("scan control");
        if *current == ScanAction::Cancelled {
            return Ok(());
        }
        *current = match action {
            "pause" => ScanAction::Paused,
            "resume" => ScanAction::Running,
            "cancel" => ScanAction::Cancelled,
            _ => return Err(NovaError::InvalidInput("Unknown scan action".into())),
        };
        self.0.changed.notify_all();
        Ok(())
    }

    fn checkpoint(&self) -> NovaResult<()> {
        let current = self.0.action.lock().expect("scan control");
        let current = self
            .0
            .changed
            .wait_while(current, |state| *state == ScanAction::Paused)
            .expect("scan control");
        if *current == ScanAction::Cancelled {
            Err(NovaError::Cancelled)
        } else {
            Ok(())
        }
    }
}

pub fn compute_sha256(path: &Path) -> NovaResult<String> {
    hash_reader(&mut File::open(path)?, &[], || Ok(()))
}

fn hash_reader(
    file: &mut File,
    prefix: &[u8],
    mut checkpoint: impl FnMut() -> NovaResult<()>,
) -> NovaResult<String> {
    let mut hasher = Sha256::new();
    hasher.update(prefix);
    let mut buf = [0u8; 65_536];
    loop {
        checkpoint()?;
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn is_reparse(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x0400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

#[cfg(windows)]
fn fingerprint(file: &File) -> Option<String> {
    use std::{
        mem::{size_of, zeroed},
        os::windows::io::AsRawHandle,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FileBasicInfo, FileIdInfo, GetFileInformationByHandleEx, FILE_BASIC_INFO, FILE_ID_INFO,
    };
    let mut id: FILE_ID_INFO = unsafe { zeroed() };
    let mut time: FILE_BASIC_INFO = unsafe { zeroed() };
    // Both APIs write into fixed-size structs allocated above. The open handle stays live.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            (&mut id as *mut FILE_ID_INFO).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        ) != 0
            && GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileBasicInfo,
                (&mut time as *mut FILE_BASIC_INFO).cast(),
                size_of::<FILE_BASIC_INFO>() as u32,
            ) != 0
    };
    if !ok || time.ChangeTime <= 0 || id.FileId.Identifier.iter().all(|&byte| byte == 0) {
        return None;
    }
    Some(format!(
        "{}:{}:{}:{}:{}",
        id.VolumeSerialNumber,
        hex::encode(id.FileId.Identifier),
        time.CreationTime,
        time.LastWriteTime,
        time.ChangeTime
    ))
}

#[cfg(not(windows))]
fn fingerprint(_file: &File) -> Option<String> {
    None
}

fn system_time_to_epoch(t: std::io::Result<std::time::SystemTime>) -> i64 {
    t.ok()
        .and_then(|st| st.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or_else(|| Utc::now().timestamp())
}

pub fn scan_folders(
    db: &Database,
    folders: &[String],
    settings: &AppSettings,
    on_progress: impl FnMut(&ScanProgress),
) -> NovaResult<ScanProgress> {
    scan_with_control(db, folders, settings, &ScanControl::default(), on_progress)
}

pub fn scan_with_control(
    db: &Database,
    folders: &[String],
    settings: &AppSettings,
    control: &ScanControl,
    mut on_progress: impl FnMut(&ScanProgress),
) -> NovaResult<ScanProgress> {
    let mut progress = ScanProgress {
        scan_id: uuid::Uuid::new_v4().to_string(),
        status: "running".into(),
        files_scanned: 0,
        bytes_scanned: 0,
        current_path: String::new(),
        skipped_protected: 0,
        skipped_symlinks: 0,
        skipped_errors: 0,
    };
    if settings.automation.pause_all || settings.automation.emergency_stop {
        progress.status = "paused".into();
        return Ok(progress);
    }
    on_progress(&progress);

    let mut system = System::new();
    system.refresh_cpu_usage();
    let large_threshold = settings.large_file_threshold_mb.saturating_mul(1024 * 1024);
    let max_file_bytes = settings.max_file_size_mb.saturating_mul(1024 * 1024);
    let exclusions = ExcludedPaths::new(&settings.excluded_paths);
    let extensions: HashSet<_> = settings
        .excluded_extensions
        .iter()
        .map(|value| value.trim().trim_start_matches('.').to_ascii_lowercase())
        .collect();
    let mut batch = Vec::with_capacity(128);
    let mut seen = HashSet::new();
    let mut complete = Vec::new();
    let mut last_progress = Instant::now();
    let mut cancelled = false;

    'roots: for folder in folders {
        let root = Path::new(folder);
        if !root.is_absolute() || validate_safe_path(root).is_err() || exclusions.contains(root) {
            progress.skipped_protected += 1;
            continue;
        }
        if !root.is_dir() {
            progress.skipped_errors += 1;
            continue;
        }

        let mut traversed = true;
        let mut walker = WalkDir::new(root)
            .follow_links(false)
            .follow_root_links(false)
            .into_iter();
        while let Some(result) = walker.next() {
            if control.checkpoint().is_err() {
                cancelled = true;
                break 'roots;
            }
            let Ok(entry) = result else {
                progress.skipped_errors += 1;
                traversed = false;
                continue;
            };
            let path = entry.path();
            if is_protected_path(path) || exclusions.contains(path) {
                if entry.file_type().is_dir() {
                    walker.skip_current_dir();
                }
                progress.skipped_protected += 1;
                continue;
            }
            let Ok(metadata) = entry.metadata() else {
                if entry.file_type().is_dir() {
                    walker.skip_current_dir();
                }
                progress.skipped_errors += 1;
                traversed = false;
                continue;
            };
            if is_reparse(&metadata) || entry.file_type().is_symlink() {
                if entry.file_type().is_dir() {
                    walker.skip_current_dir();
                }
                progress.skipped_symlinks += 1;
                continue;
            }
            if !entry.file_type().is_file() {
                continue;
            }
            if max_file_bytes > 0 && metadata.len() > max_file_bytes {
                continue;
            }
            let extension = path
                .extension()
                .and_then(|part| part.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            if extensions.contains(&extension) {
                continue;
            }
            let Some(path_str) = path.to_str() else {
                progress.skipped_errors += 1;
                continue;
            };
            if !seen.insert(path_str.to_owned()) {
                continue;
            }

            let previous = db.scan_file_by_path(path_str)?;
            let analysis = index_file(
                path,
                path_str,
                extension,
                previous,
                settings,
                large_threshold,
                control,
            );
            match analysis {
                Ok(row) => {
                    progress.files_scanned += 1;
                    progress.bytes_scanned += row.0.size_bytes;
                    progress.current_path = path_str.into();
                    batch.push(row);
                }
                Err(NovaError::Cancelled) => {
                    cancelled = true;
                    break 'roots;
                }
                Err(_) => {
                    progress.skipped_errors += 1;
                    db.invalidate_scan_path(path_str)?;
                    traversed = false;
                }
            }
            if batch.len() == 128 {
                db.write_scan_batch(&batch)?;
                batch.clear();
            }
            if last_progress.elapsed() >= Duration::from_millis(250) {
                on_progress(&progress);
                system.refresh_cpu_usage();
                if system.global_cpu_usage() > settings.max_cpu_percent {
                    std::thread::sleep(Duration::from_millis(40));
                }
                last_progress = Instant::now();
            }
        }
        if traversed {
            complete.push(root.to_path_buf());
        }
    }
    db.write_scan_batch(&batch)?;
    if !cancelled && !complete.is_empty() {
        db.reconcile_scan(&complete, &seen)?;
    }
    db.mark_duplicates()?;
    progress.status = if cancelled {
        "cancelled"
    } else if progress.skipped_errors > 0 {
        "completed_with_warnings"
    } else {
        "completed"
    }
    .into();
    progress.current_path.clear();
    on_progress(&progress);
    db.append_audit_log(
        "scanner",
        "STORAGE_SCAN",
        None,
        &progress.status,
        &format!(
        "Indexed {} files and {} bytes; skipped {} protected or excluded, {} links, {} read errors",
        progress.files_scanned, progress.bytes_scanned, progress.skipped_protected,
        progress.skipped_symlinks, progress.skipped_errors
    ),
    )?;
    Ok(progress)
}

fn index_file(
    path: &Path,
    path_str: &str,
    extension: String,
    previous: Option<(FileRecord, Option<String>)>,
    settings: &AppSettings,
    large_threshold: u64,
    control: &ScanControl,
) -> NovaResult<(FileRecord, Option<String>, bool)> {
    #[cfg(windows)]
    let mut file = {
        use std::os::windows::fs::OpenOptionsExt;
        // Open the entry itself so a replaced leaf symlink cannot be followed.
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(0x00200000)
            .open(path)?
    };
    #[cfg(not(windows))]
    let mut file = File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || is_reparse(&metadata) {
        return Err(NovaError::SecurityViolation(
            "Scan entry changed type".into(),
        ));
    }

    let mut identity = fingerprint(&file);
    let size_bytes = metadata.len();
    let modified_at = system_time_to_epoch(metadata.modified());
    let created_at = system_time_to_epoch(metadata.created());
    let accessed_at = system_time_to_epoch(metadata.accessed());
    let cached = previous.as_ref().filter(|(file, old_identity)| {
        identity.is_some()
            && identity == *old_identity
            && size_bytes == file.size_bytes
            && file.sha256.is_some()
    });
    let preview = supports_keyword_preview(&extension);
    let mut prefix = [0; 4096];
    let prefix_size = if preview {
        file.read(&mut prefix)?
    } else if cached.is_none() {
        file.read(&mut prefix[..32])?
    } else {
        0
    };
    let (hash, mime) = match cached {
        Some((file, _)) => (file.sha256.clone(), file.detected_mime.clone()),
        None => {
            let mime = detect_mime(&prefix[..prefix_size.min(32)], &extension);
            let hash = hash_reader(&mut file, &prefix[..prefix_size], || control.checkpoint())?;
            let after = file.metadata()?;
            let after_identity = fingerprint(&file);
            if after.len() != size_bytes
                || after.modified()? != metadata.modified()?
                || (identity.is_some() && after_identity.is_some() && identity != after_identity)
            {
                return Err(NovaError::Conflict(
                    "Scan entry changed while computing its hash".into(),
                ));
            }
            identity = after_identity;
            (Some(hash), mime)
        }
    };

    let (id, pinned, archived, duplicate) = previous
        .as_ref()
        .map(|(file, _)| {
            (
                file.id.clone(),
                file.is_pinned,
                file.is_archived,
                cached.is_some() && file.is_duplicate,
            )
        })
        .unwrap_or_else(|| (uuid::Uuid::new_v4().to_string(), false, false, false));
    let keywords = if preview { &prefix[..prefix_size] } else { &[] };
    let (category, labels, score) = classify_from_prefix(
        path,
        &extension,
        &mime,
        size_bytes,
        modified_at,
        accessed_at,
        false,
        pinned,
        large_threshold,
        settings.inactivity_archive_days,
        keywords,
    );

    Ok((
        FileRecord {
            id,
            path: path_str.into(),
            filename: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            extension,
            detected_mime: mime,
            size_bytes,
            sha256: hash,
            created_at,
            modified_at,
            accessed_at,
            category: category.as_str().into(),
            labels,
            importance_score: score,
            is_duplicate: duplicate,
            is_pinned: pinned,
            is_archived: archived,
            last_scanned_at: Utc::now().timestamp(),
        },
        identity,
        cached.is_none(),
    ))
}

pub fn indexed_recommendations(
    db: &Database,
    settings: &AppSettings,
) -> NovaResult<Vec<crate::models::ArchiveRecommendation>> {
    let large = settings.large_file_threshold_mb.saturating_mul(1024 * 1024);
    let older_than = Utc::now()
        .timestamp()
        .saturating_sub(i64::from(settings.inactivity_archive_days).saturating_mul(86_400));
    let mut files = db.recommendation_files(older_than, large)?;
    let exclusions = ExcludedPaths::new(&settings.excluded_paths);
    files.retain(|file| {
        !exclusions.contains(Path::new(&file.path))
            && !is_protected_path(Path::new(&file.path))
            && !settings.excluded_extensions.iter().any(|ext| {
                ext.trim()
                    .trim_start_matches('.')
                    .eq_ignore_ascii_case(&file.extension)
            })
    });
    Ok(crate::intelligence::generate_recommendations(
        &files,
        large,
        settings.inactivity_archive_days,
        &settings.scoring_weights,
        settings.automation.auto_upload,
    ))
}

pub fn get_storage_overview(db: &Database, settings: &AppSettings) -> NovaResult<StorageOverview> {
    let disks = Disks::new_with_refreshed_list();
    let mut total_bytes: u64 = 0;
    let mut available_bytes: u64 = 0;

    for d in disks.list() {
        total_bytes = total_bytes.saturating_add(d.total_space());
        available_bytes = available_bytes.saturating_add(d.available_space());
    }
    let used_bytes = total_bytes.saturating_sub(available_bytes);
    let free_percent = if total_bytes > 0 {
        (available_bytes as f64 / total_bytes as f64) * 100.0
    } else {
        100.0
    };
    let warning_triggered = free_percent <= settings.automation.storage_warning_pct;

    let (
        scanned_files_count,
        scanned_bytes,
        archived_files_count,
        archived_bytes,
        pending_uploads,
        failed_uploads,
    ) = db.get_scan_aggregates()?;

    let (duplicate_count, duplicate_wasted_bytes) = db.duplicate_totals()?;
    let category_breakdown = db.get_category_stats()?;

    let recs = indexed_recommendations(db, settings)?;
    let recoverable_bytes: u64 = recs.iter().map(|r| r.estimated_savings_bytes).sum();

    Ok(StorageOverview {
        total_bytes,
        used_bytes,
        available_bytes,
        free_percent,
        warning_triggered,
        scanned_files_count,
        scanned_bytes,
        archived_files_count,
        archived_bytes,
        recoverable_bytes,
        pending_uploads,
        failed_uploads,
        duplicate_count,
        duplicate_wasted_bytes,
        category_breakdown,
    })
}
