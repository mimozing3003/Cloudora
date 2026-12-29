export interface CategoryStat {
  category: string;
  file_count: number;
  total_bytes: number;
}

export interface StorageOverview {
  total_bytes: number;
  used_bytes: number;
  available_bytes: number;
  free_percent: number;
  warning_triggered: boolean;
  scanned_files_count: number;
  scanned_bytes: number;
  archived_files_count: number;
  archived_bytes: number;
  recoverable_bytes: number;
  pending_uploads: number;
  failed_uploads: number;
  duplicate_count: number;
  duplicate_wasted_bytes: number;
  category_breakdown: CategoryStat[];
}

export interface FileRecord {
  id: string;
  path: string;
  filename: string;
  extension: string;
  detected_mime: string;
  size_bytes: number;
  sha256: string | null;
  created_at: number;
  modified_at: number;
  accessed_at: number;
  category: string;
  labels: string[];
  importance_score: number;
  is_duplicate: boolean;
  is_pinned: boolean;
  is_archived: boolean;
  last_scanned_at: number;
}

export interface ArchiveRecord {
  id: string;
  file_id: string;
  original_path: string;
  original_filename: string;
  placeholder_path: string;
  drive_file_id: string;
  drive_folder_id: string;
  drive_folder_name: string;
  size_bytes: number;
  mime_type: string;
  sha256: string;
  md5_checksum: string | null;
  original_modified_at: number;
  archived_at: number;
  archive_status: string;
  restoration_status: string;
  dry_run: boolean;
}

export interface ScanProgress {
  scan_id: string;
  status: string;
  files_scanned: number;
  bytes_scanned: number;
  current_path: string;
  skipped_protected: number;
  skipped_symlinks: number;
  skipped_errors: number;
}

export interface ArchiveRecommendation {
  file_id: string;
  path: string;
  filename: string;
  size_bytes: number;
  category: string;
  labels: string[];
  level: string;
  candidate_score: number;
  importance_score: number;
  reason: string;
  considered_factors: string[];
  risk_note: string;
  approval_required: boolean;
  estimated_savings_bytes: number;
  safe_to_archive: boolean;
}

export interface JobRecord {
  id: string;
  job_type: string;
  target_id: string;
  file_path: string;
  status: string;
  priority: number;
  progress_pct: number;
  bytes_transferred: number;
  total_bytes: number;
  retry_count: number;
  error_message: string | null;
  created_at: number;
  updated_at: number;
}

export interface AuditLogEntry {
  id: number;
  timestamp: number;
  actor: string;
  action: string;
  target_path: string | null;
  outcome: string;
  details: string;
}

export interface ScoringWeights {
  old_file_bonus: number;
  large_file_bonus: number;
  duplicate_bonus: number;
  downloads_bonus: number;
  recent_activity_penalty: number;
  pinned_penalty: number;
}

export interface AutomationPolicy {
  auto_scan: boolean;
  auto_classify: boolean;
  auto_recommend: boolean;
  auto_upload: boolean;
  auto_delete_local: boolean;
  auto_rearchive: boolean;
  wifi_only: boolean;
  upload_concurrency: number;
  scan_frequency_hours: number;
  storage_warning_pct: number;
  pause_all: boolean;
  emergency_stop: boolean;
}

export interface AppSettings {
  profile_id: string;
  dry_run_mode: boolean;
  auto_delete_approved: boolean;
  storage_guardian_mode: boolean;
  placeholder_format: string;
  min_restored_days: number;
  inactivity_archive_days: number;
  large_file_threshold_mb: number;
  max_file_size_mb: number;
  max_cpu_percent: number;
  theme_mode: string;
  watched_folders: string[];
  excluded_paths: string[];
  excluded_extensions: string[];
  google_client_id: string;
  google_client_secret: string;
  drive_root_folder: string;
  scoring_weights: ScoringWeights;
  automation: AutomationPolicy;
}

export interface GoogleDriveSetup {
  packaged: boolean;
  configured: boolean;
}

export interface DriveStatus {
  connected: boolean;
  user_email: string | null;
  user_name: string | null;
  total_quota_bytes: number | null;
  used_quota_bytes: number | null;
  root_folder_id: string | null;
  verified_at: number | null;
}

export interface ReArchiveCandidate {
  archive_id: string;
  file_id: string;
  local_path: string;
  filename: string;
  size_bytes: number;
  restored_at: number;
  days_since_restore: number;
  modified_since_restore: boolean;
  is_pinned: boolean;
  eligible: boolean;
  reason: string;
}

export interface UserProfile {
  id: string;
  display_name: string;
  created_at: number;
}

export type NavTab =
  | "dashboard"
  | "storage"
  | "ai"
  | "suggestions"
  | "archive"
  | "restore"
  | "activity"
  | "security"
  | "settings";
