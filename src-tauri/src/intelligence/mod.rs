use crate::models::{
    ArchiveRecommendation, FileCategory, FileRecord, RecommendationLevel, ScoringWeights,
};
use chrono::Utc;
use std::fs::File;
use std::io::Read;
use std::path::Path;

/// Inspects file header magic bytes to determine real MIME type without
/// trusting file extensions alone.
pub fn detect_mime_from_header(path: &Path, ext: &str) -> String {
    File::open(path)
        .and_then(|mut file| detect_mime_from_reader(&mut file, ext))
        .unwrap_or_else(|_| "application/octet-stream".into())
}

pub(crate) fn detect_mime_from_reader(
    reader: &mut impl Read,
    ext: &str,
) -> std::io::Result<String> {
    let mut buf = [0; 32];
    let n = reader.read(&mut buf)?;
    Ok(detect_mime(&buf[..n], ext))
}

pub(crate) fn detect_mime(head: &[u8], ext: &str) -> String {
    if head.starts_with(b"%PDF-") {
        return "application/pdf".to_string();
    }
    if head.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return "image/png".to_string();
    }
    if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return "image/jpeg".to_string();
    }
    if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        return "image/gif".to_string();
    }
    if head.len() >= 12 && &head[0..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        return "image/webp".to_string();
    }
    if head.starts_with(b"BM") {
        return "image/bmp".to_string();
    }
    if head.starts_with(b"II*\0") || head.starts_with(b"MM\0*") {
        return "image/tiff".to_string();
    }
    if head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06") {
        return match ext {
            "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            "odt" => "application/vnd.oasis.opendocument.text",
            "ods" => "application/vnd.oasis.opendocument.spreadsheet",
            _ => "application/zip",
        }
        .to_string();
    }
    if head.starts_with(b"Rar!\x1A\x07") {
        return "application/x-rar-compressed".to_string();
    }
    if head.starts_with(b"7z\xBC\xAF\x27\x1C") {
        return "application/x-7z-compressed".to_string();
    }
    if head.starts_with(b"ID3") || (head.len() >= 2 && head[0] == 0xFF && (head[1] & 0xE0) == 0xE0)
    {
        return "audio/mpeg".to_string();
    }
    if head.starts_with(b"fLaC") {
        return "audio/flac".to_string();
    }
    if head.starts_with(b"OggS") {
        return "audio/ogg".to_string();
    }
    if head.len() >= 12 && &head[0..4] == b"RIFF" && &head[8..12] == b"WAVE" {
        return "audio/wav".to_string();
    }
    if head.len() >= 8 && &head[4..8] == b"ftyp" {
        return if matches!(ext, "m4a" | "aac") {
            "audio/mp4".to_string()
        } else {
            "video/mp4".to_string()
        };
    }
    if head.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        return if ext == "webm" {
            "video/webm".to_string()
        } else {
            "video/x-matroska".to_string()
        };
    }
    if head.starts_with(b"MZ") {
        return "application/x-msdownload".to_string();
    }

    match ext {
        "txt" | "md" | "log" | "rtf" => "text/plain",
        "csv" => "text/csv",
        "json" => "application/json",
        "xml" => "application/xml",
        "html" | "htm" => "text/html",
        "epub" => "application/epub+zip",
        "svg" => "image/svg+xml",
        "heic" => "image/heic",
        "doc" => "application/msword",
        "xls" => "application/vnd.ms-excel",
        "ppt" => "application/vnd.ms-powerpoint",
        "avi" => "video/x-msvideo",
        "mov" => "video/quicktime",
        "rs" | "ts" | "tsx" | "js" | "py" | "java" | "cpp" | "c" | "go" => "text/x-source-code",
        _ => "application/octet-stream",
    }
    .to_string()
}

fn inspect_local_keywords(prefix: &[u8], filename_lower: &str) -> (bool, bool, bool, bool) {
    let mut is_academic = filename_lower.contains("lecture")
        || filename_lower.contains("assignment")
        || filename_lower.contains("syllabus")
        || filename_lower.contains("thesis")
        || filename_lower.contains("exam")
        || filename_lower.contains("semester")
        || filename_lower.contains("notes");
    let mut is_prof = filename_lower.contains("report")
        || filename_lower.contains("contract")
        || filename_lower.contains("proposal")
        || filename_lower.contains("meeting")
        || filename_lower.contains("resume")
        || filename_lower.contains("cv");
    let mut is_financial = filename_lower.contains("invoice")
        || filename_lower.contains("receipt")
        || filename_lower.contains("tax")
        || filename_lower.contains("statement")
        || filename_lower.contains("salary")
        || filename_lower.contains("bank");
    let mut is_sensitive = filename_lower.contains("passport")
        || filename_lower.contains("ssn")
        || filename_lower.contains("password")
        || filename_lower.contains("secret")
        || filename_lower.contains("aadhaar")
        || filename_lower.contains("pan_card");

    if !prefix.is_empty() {
        let text = String::from_utf8_lossy(prefix).to_lowercase();
        if text.contains("university") || text.contains("homework") || text.contains("semester") {
            is_academic = true;
        }
        if text.contains("confidential") || text.contains("iban") || text.contains("routing number")
        {
            is_sensitive = true;
        }
        if text.contains("invoice") || text.contains("subtotal") || text.contains("tax") {
            is_financial = true;
        }
        if text.contains("deliverable") || text.contains("sprint") || text.contains("quarterly") {
            is_prof = true;
        }
    }

    (is_academic, is_prof, is_financial, is_sensitive)
}

/// Hybrid 14-category multi-label classification and importance estimation.
pub fn classify_and_score(
    path: &Path,
    ext: &str,
    mime: &str,
    size_bytes: u64,
    modified_at: i64,
    accessed_at: i64,
    is_duplicate: bool,
    is_pinned: bool,
    large_threshold_bytes: u64,
    inactivity_days: i64,
) -> (FileCategory, Vec<String>, f64) {
    let mut buffer = [0; 4096];
    let n = if supports_keyword_preview(ext) {
        File::open(path)
            .and_then(|mut file| file.read(&mut buffer))
            .unwrap_or(0)
    } else {
        0
    };
    classify_from_prefix(
        path,
        ext,
        mime,
        size_bytes,
        modified_at,
        accessed_at,
        is_duplicate,
        is_pinned,
        large_threshold_bytes,
        inactivity_days,
        &buffer[..n],
    )
}

pub(crate) fn supports_keyword_preview(extension: &str) -> bool {
    matches!(extension, "txt" | "md" | "csv" | "json")
}

pub(crate) fn classify_from_prefix(
    path: &Path,
    ext: &str,
    mime: &str,
    size_bytes: u64,
    modified_at: i64,
    accessed_at: i64,
    is_duplicate: bool,
    is_pinned: bool,
    large_threshold_bytes: u64,
    inactivity_days: i64,
    prefix: &[u8],
) -> (FileCategory, Vec<String>, f64) {
    let now = Utc::now().timestamp();
    let path_lower = path.to_string_lossy().to_lowercase();
    let filename_lower = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase();

    let age_days = ((now - modified_at).max(0)) / 86_400;
    let inactive_days = ((now - accessed_at).max(0)) / 86_400;

    let (is_academic_kw, is_prof_kw, is_fin_kw, is_sensitive_kw) =
        inspect_local_keywords(prefix, &filename_lower);

    let in_downloads = path_lower.contains("\\downloads\\") || path_lower.contains("/downloads/");
    let in_pictures = path_lower.contains("\\pictures\\")
        || path_lower.contains("\\photos\\")
        || path_lower.contains("\\dcim\\");
    let in_academic_folder = path_lower.contains("university")
        || path_lower.contains("college")
        || path_lower.contains("study")
        || path_lower.contains("semester");
    let in_prof_folder = path_lower.contains("work")
        || path_lower.contains("office")
        || path_lower.contains("client");

    let is_temp =
        matches!(ext, "tmp" | "bak" | "crdownload" | "part") || filename_lower.starts_with("~$");
    let is_archive_fmt = matches!(
        mime,
        "application/zip" | "application/x-rar-compressed" | "application/x-7z-compressed"
    );
    let is_dev = mime == "text/x-source-code"
        || path_lower.contains("\\projects\\")
        || path_lower.contains("\\src\\");

    let mut labels = Vec::new();
    if is_sensitive_kw {
        labels.push("Potentially Sensitive".to_string());
    }
    if is_duplicate {
        labels.push("Duplicate".to_string());
    }
    if size_bytes >= large_threshold_bytes {
        labels.push("Large File".to_string());
    }
    if is_academic_kw || in_academic_folder {
        labels.push("Academic".to_string());
    }
    if is_fin_kw {
        labels.push("Financial".to_string());
    }
    if is_prof_kw || in_prof_folder {
        labels.push("Professional".to_string());
    }
    if in_downloads {
        labels.push("Downloads".to_string());
    }
    if is_archive_fmt {
        labels.push("Archives".to_string());
    }
    if is_dev {
        labels.push("Software Development".to_string());
    }
    if is_temp {
        labels.push("Temporary User File".to_string());
    }
    if inactive_days >= inactivity_days {
        labels.push("Rarely Accessed".to_string());
    }

    let primary = if is_sensitive_kw {
        FileCategory::PotentiallySensitive
    } else if is_temp {
        FileCategory::TemporaryUser
    } else if is_duplicate {
        FileCategory::Duplicate
    } else if is_fin_kw {
        FileCategory::Financial
    } else if is_academic_kw || in_academic_folder {
        FileCategory::Academic
    } else if is_prof_kw || in_prof_folder {
        FileCategory::Professional
    } else if is_dev {
        FileCategory::SoftwareDev
    } else if mime.starts_with("image/") && (in_pictures || size_bytes > 150_000) {
        FileCategory::PersonalPhotos
    } else if mime.starts_with("video/") || mime.starts_with("audio/") {
        FileCategory::Media
    } else if is_archive_fmt {
        FileCategory::Archives
    } else if in_downloads && age_days >= 14 {
        FileCategory::Downloads
    } else if size_bytes >= large_threshold_bytes {
        FileCategory::LargeFile
    } else if matches!(
        mime,
        "application/pdf"
            | "application/msword"
            | "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            | "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
            | "application/vnd.openxmlformats-officedocument.presentationml.presentation"
            | "application/vnd.oasis.opendocument.text"
            | "application/vnd.oasis.opendocument.spreadsheet"
    ) {
        FileCategory::Personal
    } else if mime == "application/octet-stream" {
        FileCategory::Unknown
    } else {
        FileCategory::Personal
    };

    if labels.is_empty() {
        labels.push(primary.as_str().to_string());
    }

    // Importance score (0..100): higher = keep local / handle with extra care
    let mut score: f64 = match primary {
        FileCategory::PotentiallySensitive => 95.0,
        FileCategory::Financial => 90.0,
        FileCategory::Personal => 80.0,
        FileCategory::Professional => 78.0,
        FileCategory::Academic => 75.0,
        FileCategory::SoftwareDev => 74.0,
        FileCategory::PersonalPhotos => 72.0,
        FileCategory::Unknown => 50.0,
        FileCategory::Media => 48.0,
        FileCategory::Archives => 45.0,
        FileCategory::LargeFile => 38.0,
        FileCategory::Downloads => 28.0,
        FileCategory::TemporaryUser => 18.0,
        FileCategory::Duplicate => 15.0,
    };

    if is_pinned {
        score = 100.0;
    } else {
        if inactive_days > 90 {
            score -= 6.0;
        }
        if size_bytes >= large_threshold_bytes {
            score -= 8.0;
        }
        if is_duplicate {
            score -= 15.0;
        }
    }

    (primary, labels, score.clamp(0.0, 100.0))
}

/// Transparent, explainable recommendation engine (Part 5.4 & Part 7).
/// Returns 3 recommendation levels: INFORMATIONAL, REVIEW_REQUIRED, POLICY_APPROVED.
pub fn generate_recommendations(
    files: &[FileRecord],
    large_threshold_bytes: u64,
    inactivity_days: i64,
    weights: &ScoringWeights,
    auto_upload_enabled: bool,
) -> Vec<ArchiveRecommendation> {
    let now = Utc::now().timestamp();
    let mut recs = Vec::new();

    for f in files {
        if f.is_archived || f.is_pinned {
            continue;
        }
        if f.detected_mime == "application/x-msdownload" {
            continue;
        }

        let age_days = ((now - f.modified_at).max(0)) / 86_400;
        let inactive_days = ((now - f.accessed_at).max(0)) / 86_400;
        let mut factors = Vec::new();
        let mut candidate_score = 0.0;

        if age_days >= inactivity_days {
            candidate_score += weights.old_file_bonus;
            factors.push(format!(
                "Age: {} days (+{})",
                age_days, weights.old_file_bonus
            ));
        }
        if f.size_bytes >= large_threshold_bytes {
            candidate_score += weights.large_file_bonus;
            factors.push(format!(
                "Large file: {:.1} MB (+{})",
                f.size_bytes as f64 / (1024.0 * 1024.0),
                weights.large_file_bonus
            ));
        }
        if f.is_duplicate {
            candidate_score += weights.duplicate_bonus;
            factors.push(format!("Duplicate SHA-256 (+{})", weights.duplicate_bonus));
        }
        if f.path.to_lowercase().contains("\\downloads\\") {
            candidate_score += weights.downloads_bonus;
            factors.push(format!("Downloads folder (+{})", weights.downloads_bonus));
        }
        if age_days <= 7 {
            candidate_score -= weights.recent_activity_penalty;
            factors.push(format!(
                "Recently modified (-{})",
                weights.recent_activity_penalty
            ));
        }

        if candidate_score <= 0.0 && !f.is_duplicate {
            continue;
        }

        let is_sensitive = f.category == FileCategory::PotentiallySensitive.as_str()
            || f.category == FileCategory::Financial.as_str();

        let level = if is_sensitive || f.importance_score >= 75.0 {
            RecommendationLevel::ReviewRequired
        } else if auto_upload_enabled && candidate_score >= 25.0 && !is_sensitive {
            RecommendationLevel::PolicyApproved
        } else if candidate_score >= 15.0 {
            RecommendationLevel::ReviewRequired
        } else {
            RecommendationLevel::Informational
        };

        let reason = if f.is_duplicate {
            "Another indexed file has the same SHA-256 checksum.".to_string()
        } else if is_sensitive {
            "Important/sensitive document; review manually before cloud archiving.".to_string()
        } else if f.size_bytes >= large_threshold_bytes {
            format!(
                "Large file ({:.1} MB), last accessed {} days ago.",
                f.size_bytes as f64 / (1024.0 * 1024.0),
                inactive_days
            )
        } else {
            format!(
                "Archive candidate (score {:.0}) based on age, size, and folder context.",
                candidate_score
            )
        };

        let risk_note = if is_sensitive {
            "Contains sensitive/financial context — explicit user confirmation required."
        } else if f.category == FileCategory::SoftwareDev.as_str() {
            "Development/project file — ensure project build is not actively referencing it."
        } else {
            "Low risk — original file is preserved until Drive upload & SHA-256 verification succeed."
        };

        recs.push(ArchiveRecommendation {
            file_id: f.id.clone(),
            path: f.path.clone(),
            filename: f.filename.clone(),
            size_bytes: f.size_bytes,
            category: f.category.clone(),
            labels: f.labels.clone(),
            level: level.as_str().to_string(),
            candidate_score,
            importance_score: f.importance_score,
            reason,
            considered_factors: factors,
            risk_note: risk_note.to_string(),
            approval_required: level != RecommendationLevel::PolicyApproved,
            estimated_savings_bytes: f.size_bytes,
            safe_to_archive: !is_sensitive,
        });
    }

    recs.sort_by(|a, b| {
        b.candidate_score
            .partial_cmp(&a.candidate_score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.estimated_savings_bytes.cmp(&a.estimated_savings_bytes))
    });
    recs
}
