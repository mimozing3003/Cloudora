import { invoke } from "@tauri-apps/api/core";
import type {
  AppSettings,
  ArchiveRecommendation,
  ArchiveRecord,
  AuditLogEntry,
  DriveStatus,
  GoogleDriveSetup,
  FileRecord,
  JobRecord,
  ReArchiveCandidate,
  ScanProgress,
  StorageOverview,
  UserProfile,
} from "../types/cloudora";

export const cloudoraApi = {
  getPendingRestoreId: () => invoke<string | null>("get_pending_restore_id"),
  listProfiles: () => invoke<UserProfile[]>("list_profiles"),
  switchProfile: (profileId: string) => invoke<string>("switch_profile", { profileId }),
  getDefaultFolders: () => invoke<string[]>("get_default_folders"),
  getSettings: () => invoke<AppSettings>("get_settings"),
  saveSettings: (settings: AppSettings) => invoke<void>("save_settings", { settings }),
  startScan: (folders?: string[]) => invoke<ScanProgress>("start_scan", { folders }),
  controlScan: (action: "pause" | "resume" | "cancel") => invoke<void>("control_scan", { action }),
  getStorageOverview: () => invoke<StorageOverview>("get_storage_overview"),
  listFiles: (limit?: number, category?: string, offset?: number, search?: string) =>
    invoke<FileRecord[]>("list_files", { limit, category, offset, search }),
  setFilePinned: (fileId: string, pinned: boolean) =>
    invoke<void>("set_file_pinned", { fileId, pinned }),
  getRecommendations: () => invoke<ArchiveRecommendation[]>("get_recommendations"),
  connectGoogleDrive: () => invoke<DriveStatus>("connect_google_drive"),
  cancelGoogleDriveConnection: () => invoke<void>("cancel_google_drive_connection"),
  disconnectGoogleDrive: () => invoke<void>("disconnect_google_drive"),
  getGoogleDriveSetup: () => invoke<GoogleDriveSetup>("get_google_drive_setup"),
  getDriveStatus: () => invoke<DriveStatus>("get_drive_status"),
  controlTransfer: (action: "pause" | "resume" | "cancel") => invoke<void>("control_transfer", { action }),
  archiveFiles: (fileIds: string[], retryJobId?: string, dryRun?: boolean) =>
    invoke<ArchiveRecord[]>("archive_files", { fileIds, retryJobId, dryRun }),
  listArchives: () => invoke<ArchiveRecord[]>("list_archives"),
  restoreFile: (
    archiveId: string,
    customDestDir?: string,
    overwriteApproved?: boolean
  ) =>
    invoke<string>("restore_file", {
      archiveId,
      customDestDir,
      overwriteApproved,
    }),
  getRearchiveCandidates: () =>
    invoke<ReArchiveCandidate[]>("get_rearchive_candidates"),
  listJobs: () => invoke<JobRecord[]>("list_jobs"),
  listAuditLogs: (limit?: number) => invoke<AuditLogEntry[]>("list_audit_logs", { limit }),
  backupDatabase: () => invoke<string>("backup_database"),
  checkDatabaseIntegrity: () => invoke<boolean>("check_database_integrity"),
};

export function formatBytes(bytes: number): string {
  if (!bytes || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const idx = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  const val = bytes / Math.pow(1024, idx);
  return `${val.toFixed(idx === 0 ? 0 : 1)} ${units[idx]}`;
}

export function formatTimestamp(ts: number): string {
  if (!ts) return "—";
  return new Date(ts * 1000).toLocaleString();
}
