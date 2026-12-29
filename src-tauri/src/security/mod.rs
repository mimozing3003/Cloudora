pub mod dpapi;

use crate::error::{NovaError, NovaResult};
use std::path::{Component, Path, PathBuf};

const PROTECTED_SEGMENTS: &[&str] = &[
    "windows",
    "program files",
    "program files (x86)",
    "programdata",
    "windowsapps",
    "system32",
    "syswow64",
    "$recycle.bin",
    "system volume information",
    "recovery",
    "boot",
    "msocache",
    "perflogs",
];

const PROTECTED_SUBPATHS: &[&str] = &[
    "appdata\\local\\microsoft",
    "appdata\\local\\packages",
    "appdata\\local\\google\\chrome\\user data",
    "appdata\\roaming\\mozilla\\firefox\\profiles",
    "appdata\\local\\cloudora",
    "appdata\\local\\novastorageai",
];

const RESERVED_WINDOWS_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Returns true if the path resides inside a Windows OS, system, boot,
/// or installed-application directory that NOVA must never modify or archive.
pub fn is_protected_path(path: &Path) -> bool {
    let normalized = path.to_string_lossy().replace('/', "\\").to_lowercase();

    // Check individual path components against protected root/system folder names
    for comp in path.components() {
        if let Component::Normal(os_str) = comp {
            let seg = os_str.to_string_lossy().to_lowercase();
            if PROTECTED_SEGMENTS.contains(&seg.as_str()) {
                return true;
            }
        }
    }

    for sub in PROTECTED_SUBPATHS {
        if normalized.contains(sub) {
            return true;
        }
    }

    // Never touch root of drive directly (e.g., C:\bootmgr, C:\pagefile.sys, C:\hiberfil.sys)
    if let Some(file_name) = path.file_name().and_then(|s| s.to_str()) {
        let lower = file_name.to_lowercase();
        if matches!(
            lower.as_str(),
            "pagefile.sys" | "hiberfil.sys" | "swapfile.sys" | "bootmgr" | "ntuser.dat"
        ) {
            return true;
        }
    }

    false
}

/// Checks whether a path is a symbolic link or Windows NTFS junction/reparse point.
pub fn is_reparse_point(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

/// Validates that a path contains no traversal (`..`), null bytes,
/// reserved Windows device names, protected locations, or symlinks/junctions.
pub fn validate_safe_path(path: &Path) -> NovaResult<PathBuf> {
    let raw = path.to_string_lossy();
    if raw.contains('\0') {
        return Err(NovaError::SecurityViolation(
            "Path contains null byte".to_string(),
        ));
    }

    for comp in path.components() {
        match comp {
            Component::ParentDir => {
                return Err(NovaError::SecurityViolation(format!(
                    "Path traversal ('..') is forbidden: {}",
                    raw
                )));
            }
            Component::Normal(s) => {
                let name = s.to_string_lossy();
                if name.contains([':', '*', '?', '<', '>', '|', '"']) || name.ends_with(['.', ' '])
                {
                    return Err(NovaError::SecurityViolation(
                        "Invalid file path component".into(),
                    ));
                }
                let stem = name.split('.').next().unwrap_or("").to_uppercase();
                if RESERVED_WINDOWS_NAMES.contains(&stem.as_str()) {
                    return Err(NovaError::SecurityViolation(format!(
                        "Reserved Windows device name in path: {}",
                        raw
                    )));
                }
            }
            #[cfg(windows)]
            Component::Prefix(prefix) => {
                use std::path::Prefix;
                if !matches!(
                    prefix.kind(),
                    Prefix::Disk(_)
                        | Prefix::VerbatimDisk(_)
                        | Prefix::UNC(_, _)
                        | Prefix::VerbatimUNC(_, _)
                ) {
                    return Err(NovaError::SecurityViolation(
                        "Windows device paths are blocked".into(),
                    ));
                }
            }
            _ => {}
        }
    }

    if is_protected_path(path) {
        return Err(NovaError::ProtectedPath(raw.to_string()));
    }

    if path.exists() && is_reparse_point(path) {
        return Err(NovaError::SecurityViolation(format!(
            "Symbolic links and NTFS junctions are blocked: {}",
            raw
        )));
    }

    // Also verify no ancestor directory is a symlink/junction
    let mut cur = path.parent();
    while let Some(p) = cur {
        if p.exists() && is_reparse_point(p) {
            return Err(NovaError::SecurityViolation(format!(
                "Ancestor directory is a symlink/junction: {}",
                p.display()
            )));
        }
        cur = p.parent();
    }

    Ok(path.to_path_buf())
}

/// Checks if a file is currently locked or open exclusively by another process.
pub fn is_file_locked(path: &Path) -> bool {
    if !path.exists() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Request read access with share_mode(0) (no sharing). If another process
        // has the file open, Windows returns ERROR_SHARING_VIOLATION.
        match std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(path)
        {
            Ok(_) => false,
            Err(e) => {
                e.raw_os_error() == Some(32) || e.kind() == std::io::ErrorKind::PermissionDenied
            }
        }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Sanitizes a single filename component for safe local restoration.
pub fn sanitize_filename(name: &str) -> NovaResult<String> {
    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name.contains(['\0', ':', '*', '?', '<', '>', '|', '"'])
        || name.ends_with(['.', ' '])
        || name == "."
        || name == ".."
    {
        return Err(NovaError::SecurityViolation(format!(
            "Unsafe filename: {}",
            name
        )));
    }
    let stem = name.split('.').next().unwrap_or("").to_uppercase();
    if RESERVED_WINDOWS_NAMES.contains(&stem.as_str()) {
        return Err(NovaError::SecurityViolation(format!(
            "Reserved filename: {}",
            name
        )));
    }
    Ok(name.to_string())
}

pub struct ExcludedPaths(Vec<PathBuf>);

impl ExcludedPaths {
    pub fn new(paths: &[String]) -> Self {
        Self(
            paths
                .iter()
                .map(|value| value.trim())
                .filter(|value| !value.is_empty())
                .map(normalize_exclusion)
                .collect(),
        )
    }

    pub fn contains(&self, path: &Path) -> bool {
        if self.0.is_empty() {
            return false;
        }
        let normalized = normalize_exclusion(&path.to_string_lossy());
        self.0.iter().any(|root| normalized.starts_with(root))
    }
}

fn normalize_exclusion(value: &str) -> PathBuf {
    #[cfg(windows)]
    {
        PathBuf::from(value.replace('/', "\\").to_lowercase())
    }
    #[cfg(not(windows))]
    {
        PathBuf::from(value)
    }
}
