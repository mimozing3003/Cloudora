use crate::error::{NovaError, NovaResult};
use crate::models::ArchiveRecord;
use std::path::{Path, PathBuf};

/// Persists a durable JSON recovery manifest in %LOCALAPPDATA%\Cloudora\profiles\<id>\manifests\
/// so archived files remain recoverable even if the primary SQLite DB is damaged.
pub fn write_recovery_manifest(app_data_dir: &Path, rec: &ArchiveRecord) -> NovaResult<PathBuf> {
    let dir = app_data_dir.join("manifests");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{}.json", rec.id));
    let json =
        serde_json::to_string_pretty(rec).map_err(|e| NovaError::InvalidInput(e.to_string()))?;
    let mut temporary = tempfile::NamedTempFile::new_in(&dir)?;
    std::io::Write::write_all(&mut temporary, json.as_bytes())?;
    temporary.as_file().sync_all()?;
    temporary.persist(&path).map_err(|error| error.error)?;
    Ok(path)
}

/// Creates a safe local placeholder at the original directory location.
/// Supports:
/// - "lnk": Windows Shell Link `<original_filename>.lnk` invoking `nova-storage-ai.exe --restore-id <id>`
/// - "nova": Portable JSON `.nova` stub `<original_filename>.nova`
pub fn create_placeholder(
    original_path: &Path,
    rec: &ArchiveRecord,
    format: &str,
    exe_path: Option<&Path>,
) -> NovaResult<PathBuf> {
    let parent = original_path.parent().ok_or_else(|| {
        NovaError::InvalidInput("Original path has no parent directory".to_string())
    })?;
    let file_name = original_path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| NovaError::InvalidInput("Invalid original filename".to_string()))?;

    if format == "nova" || cfg!(not(windows)) {
        let stub_path = parent.join(format!("{}.nova", file_name));
        let payload = serde_json::json!({
            "cloudora_placeholder": true,
            "archive_id": rec.id,
            "original_filename": rec.original_filename,
            "original_path": rec.original_path,
            "drive_file_id": rec.drive_file_id,
            "sha256": rec.sha256,
            "size_bytes": rec.size_bytes,
            "archived_at": rec.archived_at,
            "status": "Archived in Google Drive by Cloudora"
        });
        std::fs::write(
            &stub_path,
            serde_json::to_string_pretty(&payload).unwrap_or_default(),
        )?;
        return Ok(stub_path);
    }

    // Windows .lnk creation via WScript.Shell COM automation
    let lnk_path = parent.join(format!("{}.lnk", file_name));
    let target_exe = exe_path
        .map(|p| p.to_string_lossy().to_string())
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .map(|p| p.to_string_lossy().to_string())
        })
        .unwrap_or_else(|| "cloudora.exe".to_string());

    let lnk_escaped = lnk_path.to_string_lossy().replace('\'', "''");
    let exe_escaped = target_exe.replace('\'', "''");
    let id_escaped = rec.id.replace('\'', "''");
    let desc = format!(
        "Cloudora Cloud Archive ({} bytes) — Double-click to restore {}",
        rec.size_bytes,
        rec.original_filename.replace('\'', "''")
    );

    let script = format!(
        "$ws = New-Object -ComObject WScript.Shell; \
         $s = $ws.CreateShortcut('{}'); \
         $s.TargetPath = '{}'; \
         $s.Arguments = '--restore-id {}'; \
         $s.Description = '{}'; \
         $s.Save()",
        lnk_escaped, exe_escaped, id_escaped, desc
    );

    let output = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()?;

    if !output.status.success() {
        // Fallback to .nova stub if WScript.Shell is unavailable in restricted environment
        let stub_path = parent.join(format!("{}.nova", file_name));
        let payload = serde_json::json!({
            "cloudora_placeholder": true,
            "archive_id": rec.id,
            "original_filename": rec.original_filename,
            "drive_file_id": rec.drive_file_id,
            "sha256": rec.sha256,
            "size_bytes": rec.size_bytes
        });
        std::fs::write(
            &stub_path,
            serde_json::to_string_pretty(&payload).unwrap_or_default(),
        )?;
        return Ok(stub_path);
    }

    Ok(lnk_path)
}

pub fn remove_placeholder(placeholder_path: &Path) -> NovaResult<()> {
    if placeholder_path.exists() {
        std::fs::remove_file(placeholder_path)?;
    }
    Ok(())
}
