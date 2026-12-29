use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum FileCategory {
    Academic,
    Professional,
    Financial,
    Personal,
    PersonalPhotos,
    Media,
    SoftwareDev,
    Archives,
    Downloads,
    Duplicate,
    LargeFile,
    TemporaryUser,
    PotentiallySensitive,
    Unknown,
}

impl FileCategory {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Academic => "Academic",
            Self::Professional => "Professional",
            Self::Financial => "Financial",
            Self::Personal => "Personal",
            Self::PersonalPhotos => "Personal Photographs",
            Self::Media => "Media",
            Self::SoftwareDev => "Software Development",
            Self::Archives => "Archives",
            Self::Downloads => "Downloads",
            Self::Duplicate => "Duplicate",
            Self::LargeFile => "Large File",
            Self::TemporaryUser => "Temporary User File",
            Self::PotentiallySensitive => "Potentially Sensitive",
            Self::Unknown => "Unknown",
        }
    }

    pub fn drive_subfolder(&self) -> &'static str {
        match self {
            Self::Academic => "Academic",
            Self::Professional => "Professional",
            Self::Financial => "Financial",
            Self::Personal | Self::PotentiallySensitive => "Documents",
            Self::PersonalPhotos => "Images",
            Self::Media => "Videos",
            Self::Archives
            | Self::Downloads
            | Self::Duplicate
            | Self::LargeFile
            | Self::TemporaryUser => "Archives",
            Self::SoftwareDev | Self::Unknown => "Other",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum ArchiveState {
    Discovered,
    Classified,
    Recommended,
    AwaitingApproval,
    Queued,
    Uploading,
    Uploaded,
    Verifying,
    Verified,
    ManifestCommitted,
    PlaceholderCreated,
    LocalOriginalRemoved,
    Archived,
    UploadFailed,
    VerifyFailed,
    Conflict,
    RestoreRequired,
    RecoveryPending,
}

impl ArchiveState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Discovered => "DISCOVERED",
            Self::Classified => "CLASSIFIED",
            Self::Recommended => "RECOMMENDED",
            Self::AwaitingApproval => "AWAITING_APPROVAL",
            Self::Queued => "QUEUED",
            Self::Uploading => "UPLOADING",
            Self::Uploaded => "UPLOADED",
            Self::Verifying => "VERIFYING",
            Self::Verified => "VERIFIED",
            Self::ManifestCommitted => "MANIFEST_COMMITTED",
            Self::PlaceholderCreated => "PLACEHOLDER_CREATED",
            Self::LocalOriginalRemoved => "LOCAL_ORIGINAL_REMOVED",
            Self::Archived => "ARCHIVED",
            Self::UploadFailed => "UPLOAD_FAILED",
            Self::VerifyFailed => "VERIFY_FAILED",
            Self::Conflict => "CONFLICT",
            Self::RestoreRequired => "RESTORE_REQUIRED",
            Self::RecoveryPending => "RECOVERY_PENDING",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum RecommendationLevel {
    Informational,
    ReviewRequired,
    PolicyApproved,
}

impl RecommendationLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Informational => "INFORMATIONAL",
            Self::ReviewRequired => "REVIEW_REQUIRED",
            Self::PolicyApproved => "POLICY_APPROVED",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScoringWeights {
    pub old_file_bonus: f64,
    pub large_file_bonus: f64,
    pub duplicate_bonus: f64,
    pub downloads_bonus: f64,
    pub recent_activity_penalty: f64,
    pub pinned_penalty: f64,
}

impl Default for ScoringWeights {
    fn default() -> Self {
        Self {
            old_file_bonus: 15.0,
            large_file_bonus: 15.0,
            duplicate_bonus: 25.0,
            downloads_bonus: 10.0,
            recent_activity_penalty: 30.0,
            pinned_penalty: 100.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileRecord {
    pub id: String,
    pub path: String,
    pub filename: String,
    pub extension: String,
    pub detected_mime: String,
    pub size_bytes: u64,
    pub sha256: Option<String>,
    pub created_at: i64,
    pub modified_at: i64,
    pub accessed_at: i64,
    pub category: String,
    pub labels: Vec<String>,
    pub importance_score: f64,
    pub is_duplicate: bool,
    pub is_pinned: bool,
    pub is_archived: bool,
    pub last_scanned_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveRecord {
    pub id: String,
    pub file_id: String,
    pub original_path: String,
    pub original_filename: String,
    pub placeholder_path: String,
    pub drive_file_id: String,
    pub drive_folder_id: String,
    pub drive_folder_name: String,
    pub size_bytes: u64,
    pub mime_type: String,
    pub sha256: String,
    pub md5_checksum: Option<String>,
    pub original_modified_at: i64,
    pub archived_at: i64,
    pub archive_status: String,
    pub restoration_status: String,
    pub dry_run: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageOverview {
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub available_bytes: u64,
    pub free_percent: f64,
    pub warning_triggered: bool,
    pub scanned_files_count: u64,
    pub scanned_bytes: u64,
    pub archived_files_count: u64,
    pub archived_bytes: u64,
    pub recoverable_bytes: u64,
    pub pending_uploads: u64,
    pub failed_uploads: u64,
    pub duplicate_count: u64,
    pub duplicate_wasted_bytes: u64,
    pub category_breakdown: Vec<CategoryStat>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CategoryStat {
    pub category: String,
    pub file_count: u64,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanProgress {
    pub scan_id: String,
    pub status: String,
    pub files_scanned: u64,
    pub bytes_scanned: u64,
    pub current_path: String,
    pub skipped_protected: u64,
    pub skipped_symlinks: u64,
    pub skipped_errors: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveRecommendation {
    pub file_id: String,
    pub path: String,
    pub filename: String,
    pub size_bytes: u64,
    pub category: String,
    pub labels: Vec<String>,
    pub level: String,
    pub candidate_score: f64,
    pub importance_score: f64,
    pub reason: String,
    pub considered_factors: Vec<String>,
    pub risk_note: String,
    pub approval_required: bool,
    pub estimated_savings_bytes: u64,
    pub safe_to_archive: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobRecord {
    pub id: String,
    pub job_type: String,
    pub target_id: String,
    pub file_path: String,
    pub status: String,
    pub priority: i32,
    pub progress_pct: f64,
    pub bytes_transferred: u64,
    pub total_bytes: u64,
    pub retry_count: i32,
    pub error_message: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditLogEntry {
    pub id: i64,
    pub timestamp: i64,
    pub actor: String,
    pub action: String,
    pub target_path: Option<String>,
    pub outcome: String,
    pub details: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutomationPolicy {
    pub auto_scan: bool,
    pub auto_classify: bool,
    pub auto_recommend: bool,
    pub auto_upload: bool,
    pub auto_delete_local: bool,
    pub auto_rearchive: bool,
    pub wifi_only: bool,
    pub upload_concurrency: u32,
    pub scan_frequency_hours: u32,
    pub storage_warning_pct: f64,
    pub pause_all: bool,
    pub emergency_stop: bool,
}

impl Default for AutomationPolicy {
    fn default() -> Self {
        Self {
            auto_scan: false,
            auto_classify: true,
            auto_recommend: true,
            auto_upload: false,
            auto_delete_local: false,
            auto_rearchive: false,
            wifi_only: false,
            upload_concurrency: 2,
            scan_frequency_hours: 24,
            storage_warning_pct: 15.0,
            pause_all: false,
            emergency_stop: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub profile_id: String,
    pub dry_run_mode: bool,
    pub auto_delete_approved: bool,
    pub storage_guardian_mode: bool,
    pub placeholder_format: String, // "lnk" | "nova"
    pub min_restored_days: i64,
    pub inactivity_archive_days: i64,
    pub large_file_threshold_mb: u64,
    pub max_file_size_mb: u64,
    pub max_cpu_percent: f32,
    pub theme_mode: String, // "light" | "dark"
    pub watched_folders: Vec<String>,
    pub excluded_paths: Vec<String>,
    pub excluded_extensions: Vec<String>,
    pub google_client_id: String,
    pub google_client_secret: String,
    pub drive_root_folder: String,
    pub scoring_weights: ScoringWeights,
    pub automation: AutomationPolicy,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            profile_id: "default".to_string(),
            dry_run_mode: true,
            auto_delete_approved: false,
            storage_guardian_mode: true,
            placeholder_format: "lnk".to_string(),
            min_restored_days: 30,
            inactivity_archive_days: 60,
            large_file_threshold_mb: 100,
            max_file_size_mb: 5120,
            max_cpu_percent: 65.0,
            theme_mode: "light".to_string(),
            watched_folders: Vec::new(),
            excluded_paths: Vec::new(),
            excluded_extensions: vec![
                "exe".to_string(),
                "dll".to_string(),
                "sys".to_string(),
                "msi".to_string(),
                "lnk".to_string(),
                "nova".to_string(),
            ],
            google_client_id: String::new(),
            google_client_secret: String::new(),
            drive_root_folder: "Cloudora".to_string(),
            scoring_weights: ScoringWeights::default(),
            automation: AutomationPolicy::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct GoogleDriveSetup {
    pub packaged: bool,
    pub configured: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DriveStatus {
    pub connected: bool,
    pub user_email: Option<String>,
    pub user_name: Option<String>,
    pub total_quota_bytes: Option<u64>,
    pub used_quota_bytes: Option<u64>,
    pub root_folder_id: Option<String>,
    pub verified_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReArchiveCandidate {
    pub archive_id: String,
    pub file_id: String,
    pub local_path: String,
    pub filename: String,
    pub size_bytes: u64,
    pub restored_at: i64,
    pub days_since_restore: i64,
    pub modified_since_restore: bool,
    pub is_pinned: bool,
    pub eligible: bool,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserProfile {
    pub id: String,
    pub display_name: String,
    pub created_at: i64,
}
