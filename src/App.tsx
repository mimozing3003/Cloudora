import { AppUpdates } from "./components/AppUpdates";
import { useEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  AlertTriangle,
  CheckCircle2,
  Cloud,
  Database,
  FolderSearch,
  Lightbulb,
  Lock,
  Pin,
  PinOff,
  RefreshCw,
  RotateCcw,
  ShieldCheck,
  Sparkles,
  UploadCloud,
  Users,
} from "lucide-react";
import { Sidebar } from "./components/Sidebar";
import { StorageRing } from "./components/StorageRing";
import { ConfirmArchiveModal } from "./components/ConfirmArchiveModal";
import { formatBytes, formatTimestamp, cloudoraApi } from "./services/cloudoraApi";
import type {
  AppSettings,
  ArchiveRecommendation,
  ArchiveRecord,
  AuditLogEntry,
  DriveStatus,
  GoogleDriveSetup,
  FileRecord,
  JobRecord,
  NavTab,
  ReArchiveCandidate,
  ScanProgress,
  StorageOverview,
  UserProfile,
} from "./types/cloudora";

const DEFAULT_SETTINGS: AppSettings = {
  profile_id: "default",
  dry_run_mode: true,
  auto_delete_approved: false,
  storage_guardian_mode: true,
  placeholder_format: "lnk",
  min_restored_days: 30,
  inactivity_archive_days: 60,
  large_file_threshold_mb: 100,
  max_file_size_mb: 5120,
  max_cpu_percent: 65,
  theme_mode: "light",
  watched_folders: [],
  excluded_paths: [],
  excluded_extensions: ["exe", "dll", "sys", "msi", "lnk", "nova"],
  google_client_id: "",
  google_client_secret: "",
  drive_root_folder: "Cloudora",
  scoring_weights: {
    old_file_bonus: 15,
    large_file_bonus: 15,
    duplicate_bonus: 25,
    downloads_bonus: 10,
    recent_activity_penalty: 30,
    pinned_penalty: 100,
  },
  automation: {
    auto_scan: false,
    auto_classify: true,
    auto_recommend: true,
    auto_upload: false,
    auto_delete_local: false,
    auto_rearchive: false,
    wifi_only: false,
    upload_concurrency: 2,
    scan_frequency_hours: 24,
    storage_warning_pct: 15,
    pause_all: false,
    emergency_stop: false,
  },
};

export function App() {
  const [activeTab, setActiveTab] = useState<NavTab>("dashboard");
  const [settings, setSettings] = useState<AppSettings>(DEFAULT_SETTINGS);
  const [profiles, setProfiles] = useState<UserProfile[]>([]);
  const [newProfileName, setNewProfileName] = useState("");
  const [overview, setOverview] = useState<StorageOverview | null>(null);
  const [files, setFiles] = useState<FileRecord[]>([]);
  const filePageSize = 100;
  const [filePage, setFilePage] = useState(0);
  const [fileSearch, setFileSearch] = useState("");
  const [fileRevision, setFileRevision] = useState(0);
  const [fileLoading, setFileLoading] = useState(false);
  const [transferActive, setTransferActive] = useState(false);
  const [transferPaused, setTransferPaused] = useState(false);
  const [scanPaused, setScanPaused] = useState(false);
  const manualScan = useRef(false);
  const localRefresh = useRef(0);
  const selectionSizes = useRef(new Map<string, number>());
  const [recommendations, setRecommendations] = useState<ArchiveRecommendation[]>([]);
  const [archives, setArchives] = useState<ArchiveRecord[]>([]);
  const [rearchiveCandidates, setRearchiveCandidates] = useState<ReArchiveCandidate[]>([]);
  const [jobs, setJobs] = useState<JobRecord[]>([]);
  const [auditLogs, setAuditLogs] = useState<AuditLogEntry[]>([]);
  const [driveStatus, setDriveStatus] = useState<DriveStatus | null>(null);
  const [driveSetup, setDriveSetup] = useState<GoogleDriveSetup | null>(null);
  const [driveError, setDriveError] = useState<string | null>(null);
  const [driveAction, setDriveAction] = useState<"saving" | "connecting" | "cancelling" | "checking" | "disconnecting" | null>(null);
  const [scanProgress, setScanProgress] = useState<ScanProgress | null>(null);
  const [isScanning, setIsScanning] = useState(false);
  const [selectedIds, setSelectedIds] = useState<string[]>([]);
  const [confirmOpen, setConfirmOpen] = useState(false);
  const [categoryFilter, setCategoryFilter] = useState<string>("All");
  const [customRestoreDir, setCustomRestoreDir] = useState("");
  const [statusBanner, setStatusBanner] = useState<string | null>(null);
  const [errorBanner, setErrorBanner] = useState<string | null>(null);
  const [highlightedArchiveId, setHighlightedArchiveId] = useState<string | null>(null);
  const [dbIntegrityOk, setDbIntegrityOk] = useState<boolean | null>(null);

  const refreshAll = async () => {
    const request = ++localRefresh.current;
    const [s, profs, ov, rec, arch, rcan, jb, aud] = await Promise.allSettled([
      cloudoraApi.getSettings(),
      cloudoraApi.listProfiles(),
      cloudoraApi.getStorageOverview(),
      cloudoraApi.getRecommendations(),
      cloudoraApi.listArchives(),
      cloudoraApi.getRearchiveCandidates(),
      cloudoraApi.listJobs(),
      cloudoraApi.listAuditLogs(100),
    ]);
    if (request !== localRefresh.current) return;
    const errors: string[] = [];
    const apply = <T,>(result: PromiseSettledResult<T>, update: (value: T) => void) => {
      if (result.status === "fulfilled") update(result.value);
      else errors.push(String(result.reason));
    };
    apply(s, setSettings);
    apply(profs, setProfiles);
    apply(ov, setOverview);
    apply(rec, setRecommendations);
    apply(arch, setArchives);
    apply(rcan, setRearchiveCandidates);
    apply(jb, setJobs);
    apply(aud, setAuditLogs);
    setFileRevision((revision) => revision + 1);
    if (errors.length) setErrorBanner(errors[0]);
  };

  const refreshDrive = async () => {
    setDriveAction("checking");
    setDriveError(null);
    try {
      const [setup, status] = await Promise.allSettled([
        cloudoraApi.getGoogleDriveSetup(),
        cloudoraApi.getDriveStatus(),
      ]);
      if (setup.status === "fulfilled") setDriveSetup(setup.value);
      if (status.status === "rejected") throw status.reason;
      setDriveStatus(status.value);
    } catch (error) {
      setDriveStatus(null);
      setDriveError(String(error));
    } finally {
      setDriveAction(null);
    }
  };

  useEffect(() => {
    refreshAll();
    void refreshDrive();
    cloudoraApi
      .getPendingRestoreId()
      .then((id) => {
        if (id) {
          setHighlightedArchiveId(id);
          setActiveTab("restore");
        }
      })
      .catch(() => {});

    let disposed = false;
    let unlisten: (() => void) | undefined;
    listen<ScanProgress>("scan-progress", ({ payload }) => {
      if (disposed) return;
      setScanProgress(payload);
      setIsScanning(payload.status === "running");
      if (payload.status !== "running") {
        setScanPaused(false);
        if (!manualScan.current) void refreshAll();
      }
    })
      .then((fn) => {
        if (disposed) fn();
        else unlisten = fn;
      })
      .catch(() => {});

    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    if (activeTab !== "storage") return;
    let disposed = false;
    const timer = window.setTimeout(async () => {
      setFileLoading(true);
      try {
        const results = await cloudoraApi.listFiles(
          filePageSize + 1,
          categoryFilter === "All" ? undefined : categoryFilter,
          filePage * filePageSize,
          fileSearch.trim() || undefined
        );
        if (!disposed) setFiles(results);
      } catch (error) {
        if (!disposed) setErrorBanner(String(error));
      } finally {
        if (!disposed) setFileLoading(false);
      }
    }, fileSearch.trim() ? 180 : 0);
    return () => {
      disposed = true;
      window.clearTimeout(timer);
    };
  }, [activeTab, categoryFilter, filePage, fileSearch, fileRevision]);

  useEffect(() => {
    if (!transferActive || activeTab !== "activity") return;
    let disposed = false;
    let timer: number;
    const refreshJobs = async () => {
      try {
        const jobs = await cloudoraApi.listJobs();
        if (!disposed) setJobs(jobs);
      } catch (error) {
        if (!disposed) setErrorBanner(String(error));
      } finally {
        if (!disposed) timer = window.setTimeout(refreshJobs, 750);
      }
    };
    void refreshJobs();
    return () => {
      disposed = true;
      window.clearTimeout(timer);
    };
  }, [activeTab, transferActive]);

  const handleSaveDriveCredentials = async () => {
    setDriveAction("saving");
    setDriveError(null);
    try {
      await cloudoraApi.saveSettings(settings);
      setSettings((current) => ({ ...current, google_client_secret: "" }));
      setDriveSetup(await cloudoraApi.getGoogleDriveSetup());
    } catch (error) {
      setDriveError(String(error));
    } finally {
      setDriveAction(null);
    }
  };

  const handleConnect = async () => {
    setDriveAction("connecting");
    setDriveError(null);
    setErrorBanner(null);
    setStatusBanner(null);
    try {
      const status = await cloudoraApi.connectGoogleDrive();
      if (!status?.connected) throw new Error("Google Drive did not verify the connection.");
      setDriveStatus(status);
      setStatusBanner("Google Drive account verified.");
    } catch (error) {
      setDriveError(String(error));
    } finally {
      setDriveAction(null);
    }
  };

  const openDriveSignIn = () => {
    setConfirmOpen(false);
    setActiveTab("settings");
    if (driveSetup?.configured && !driveAction) void handleConnect();
  };

  const handleDisconnect = async () => {
    setDriveAction("disconnecting");
    setDriveError(null);
    setStatusBanner(null);
    try {
      await cloudoraApi.disconnectGoogleDrive();
      setDriveStatus(null);
      setStatusBanner("Google Drive disconnected.");
    } catch (error) {
      setDriveStatus(null);
      setDriveError(String(error));
    } finally {
      setDriveAction(null);
    }
  };

  const handleSwitchProfile = async (profile: string) => {
    if (!profile || driveAction || isScanning || transferActive) return;
    setErrorBanner(null);
    setDriveStatus(null);
    try {
      const id = await cloudoraApi.switchProfile(profile);
      setSelectedIds([]);
      selectionSizes.current.clear();
      setFilePage(0);
      setCategoryFilter("All");
      setFileSearch("");
      setNewProfileName("");
      setDbIntegrityOk(null);
      setScanProgress(null);
      await Promise.all([refreshAll(), refreshDrive()]);
      setStatusBanner(`Switched to profile ${id}`);
    } catch (error) {
      setErrorBanner(String(error));
    }
  };

  const handleScan = async () => {
    manualScan.current = true;
    setIsScanning(true);
    setErrorBanner(null);
    setStatusBanner("Scanning approved personal folders...");
    try {
      const res = await cloudoraApi.startScan(settings.watched_folders);
      setScanProgress(res);
      setStatusBanner(
        `Scan ${res.status.replace(/_/g, " ")} · ${res.files_scanned} files (${formatBytes(res.bytes_scanned)})${res.skipped_errors ? ` · ${res.skipped_errors} unreadable entries` : ""}`
      );
      await refreshAll();
    } catch (e) {
      setErrorBanner(String(e));
    } finally {
      manualScan.current = false;
      setIsScanning(false);
      setScanPaused(false);
    }
  };

  const handleScanControl = async (action: "pause" | "resume" | "cancel") => {
    try {
      await cloudoraApi.controlScan(action);
      if (action !== "cancel") setScanPaused(action === "pause");
    } catch (error) {
      setErrorBanner(String(error));
    }
  };

  const handleTransferControl = async (action: "pause" | "resume" | "cancel") => {
    try {
      await cloudoraApi.controlTransfer(action);
      if (action !== "cancel") setTransferPaused(action === "pause");
    } catch (error) {
      setErrorBanner(String(error));
    }
  };

  const handleArchiveSelected = async (dryRun: boolean) => {
    setConfirmOpen(false);
    await handleArchive(selectedIds, undefined, dryRun);
  };

  const handleArchive = async (ids: string[], retryJobId?: string, dryRun?: boolean) => {
    if (ids.length === 0 || transferActive) return;
    setTransferActive(true);
    setErrorBanner(null);
    setStatusBanner(`Processing ${ids.length} file(s)…`);
    try {
      const res = await cloudoraApi.archiveFiles(ids, retryJobId, dryRun);
      setSelectedIds([]);
      selectionSizes.current.clear();
      setStatusBanner(
        `Completed ${res.length} archive operation(s) (${
          res.every((record) => record.dry_run) ? "Dry-run checks" : "Uploaded and verified"
        })`
      );
    } catch (error) {
      setStatusBanner(null);
      setErrorBanner(String(error));
    } finally {
      setTransferActive(false);
      setTransferPaused(false);
      await refreshAll();
    }
  };

  const handleRestore = async (archiveId: string, overwrite = false) => {
    setTransferActive(true);
    setErrorBanner(null);
    setStatusBanner("Restoring and verifying SHA-256 checksum...");
    try {
      const dest = await cloudoraApi.restoreFile(
        archiveId,
        customRestoreDir.trim() || undefined,
        overwrite
      );
      setStatusBanner(`Restored & verified: ${dest}`);
      await refreshAll();
    } catch (e) {
      const msg = String(e);
      if (msg.includes("Conflict detected")) {
        const approve = window.confirm(
          `${msg}\n\nOverwrite the existing file? Cancel to keep existing file.`
        );
        if (approve) {
          await handleRestore(archiveId, true);
          return;
        }
      }
      setErrorBanner(msg);
      await refreshAll();
    } finally {
      setTransferActive(false);
      setTransferPaused(false);
    }
  };

  const handleTogglePin = async (fileId: string, current: boolean) => {
    try {
      await cloudoraApi.setFilePinned(fileId, !current);
      await refreshAll();
    } catch (e) {
      setErrorBanner(String(e));
    }
  };

  const handleSaveSettings = async (next: AppSettings) => {
    setSettings(next);
    try {
      await cloudoraApi.saveSettings(next);
      setStatusBanner("Settings saved safely.");
      await refreshAll();
    } catch (e) {
      setErrorBanner(String(e));
    }
  };

  const selected = useMemo(() => new Set(selectedIds), [selectedIds]);
  const selectedBytes = selectedIds.reduce((sum, id) => sum + (selectionSizes.current.get(id) ?? 0), 0);
  const categories = ["All", ...(overview?.category_breakdown.map((category) => category.category) ?? [])];
  const visibleFiles = files.slice(0, filePageSize);

  return (
    <div
      className={`cloudora-ambient-bg min-h-screen h-screen p-4 md:p-5 flex gap-5 ${
        settings.theme_mode === "dark" ? "dark-soft" : ""
      }`}
    >
      <Sidebar
        activeTab={activeTab}
        onSelect={setActiveTab}
        dryRunMode={settings.dry_run_mode}
        guardianMode={settings.storage_guardian_mode}
        pausedAll={settings.automation.pause_all}
        emergencyStop={settings.automation.emergency_stop}
        onTogglePause={() =>
          handleSaveSettings({
            ...settings,
            automation: {
              ...settings.automation,
              pause_all: !settings.automation.pause_all,
            },
          })
        }
        onToggleEmergencyStop={() =>
          handleSaveSettings({
            ...settings,
            automation: {
              ...settings.automation,
              emergency_stop: !settings.automation.emergency_stop,
            },
          })
        }
      />

      <main className="flex-1 overflow-y-auto pr-1 space-y-5">
        {overview?.warning_triggered && (
          <div className="liquid-glass rounded-2xl px-4 py-3 text-xs bg-[#FFE0CA]/80 flex items-center gap-2 text-[#343746] font-medium">
            <AlertTriangle className="w-4 h-4 shrink-0" />
            <span>
              Low local storage warning: {overview.free_percent.toFixed(1)}% free (threshold:{" "}
              {settings.automation.storage_warning_pct}%). Review Smart Suggestions to free space.
            </span>
          </div>
        )}

        {isScanning && (
          <div className="liquid-glass rounded-2xl p-3 flex flex-wrap gap-3 items-center text-xs">
            <span role="status">{scanPaused ? "Scan paused" : "Scanning"} · {scanProgress?.files_scanned ?? 0} files indexed</span>
            <button onClick={() => handleScanControl(scanPaused ? "resume" : "pause")}>{scanPaused ? "Resume scan" : "Pause scan"}</button>
            <button onClick={() => handleScanControl("cancel")}>Cancel scan</button>
          </div>
        )}
        {transferActive && (
          <div className="liquid-glass rounded-2xl p-3 flex flex-wrap gap-3 items-center text-xs">
            <span>{transferPaused ? "Transfer pause requested" : "Cloud transfer in progress"}</span>
            <button onClick={() => handleTransferControl(transferPaused ? "resume" : "pause")}>
              {transferPaused ? "Resume transfer" : "Pause transfer"}
            </button>
            <button onClick={() => handleTransferControl("cancel")}>Cancel transfer</button>
          </div>
        )}
        {(statusBanner || errorBanner) && (
          <div
            className={`liquid-glass rounded-2xl px-4 py-3 text-xs flex items-center justify-between ${
              errorBanner ? "bg-[#FFD6E7]/75" : "bg-[#D7F5E8]/75"
            }`}
          >
            <span className="font-medium text-[#343746]">
              {errorBanner || statusBanner}
            </span>
            <button
              onClick={() => {
                setErrorBanner(null);
                setStatusBanner(null);
              }}
              className="text-[#858797] hover:text-[#343746] cursor-pointer"
            >
              Dismiss
            </button>
          </div>
        )}

        {activeTab === "dashboard" && (
          <div className="space-y-5">
            <section className="liquid-glass rounded-3xl p-6 flex flex-col md:flex-row md:items-center justify-between gap-4">
              <div>
                <p className="text-xs font-medium text-[#858797] uppercase tracking-wider">
                  Cloudora • Profile: {settings.profile_id}
                </p>
                <h2 className="text-2xl font-semibold text-[#343746] mt-1">
                  Your files. Your cloud. Your freedom.
                </h2>
                <p className="text-sm text-[#858797] mt-1">
                  {overview?.scanned_files_count ?? 0} files indexed •{" "}
                  {formatBytes(overview?.recoverable_bytes ?? 0)} suggested for archiving
                </p>
              </div>
              <button
                onClick={handleScan}
                disabled={isScanning || transferActive}
                className="px-5 py-3 rounded-2xl text-sm font-semibold bg-gradient-to-r from-[#FFF0A8] via-[#FFD6E7] to-[#CDEBFF] text-[#343746] shadow-sm hover:opacity-95 flex items-center gap-2 cursor-pointer disabled:opacity-60"
              >
                <RefreshCw className={`w-4 h-4 ${isScanning ? "animate-spin" : ""}`} />
                <span>{isScanning ? "Scanning..." : "Scan Personal Folders"}</span>
              </button>
            </section>

            {scanProgress && isScanning && (
              <div className="liquid-glass rounded-2xl p-4 text-xs text-[#343746]">
                Scanning: {scanProgress.files_scanned} files •{" "}
                <span className="text-[#858797] truncate">{scanProgress.current_path}</span>
              </div>
            )}

            <div className="grid grid-cols-1 xl:grid-cols-3 gap-5">
              <div className="liquid-glass liquid-glass-hover rounded-3xl p-6 xl:col-span-2">
                <h3 className="text-sm font-semibold text-[#343746] mb-5">
                  Storage Overview
                </h3>
                <StorageRing overview={overview} />
              </div>

              <div className="liquid-glass liquid-glass-hover rounded-3xl p-6 flex flex-col justify-between space-y-4">
                <div>
                  <div className="flex items-center justify-between">
                    <h3 className="text-sm font-semibold text-[#343746]">Google Drive</h3>
                    <span
                      className={`px-2.5 py-1 rounded-full text-[11px] font-medium ${
                        driveStatus?.connected ? "bg-[#D7F5E8]" : "bg-[#FFE0CA]"
                      }`}
                    >
                      {driveStatus?.connected ? "Connected" : "Not Connected"}
                    </span>
                  </div>
                  <p className="text-xs text-[#858797] mt-2">
                    {driveStatus?.user_email ||
                      "Sign in to upload the files you select."}
                  </p>
                </div>

                <div className="space-y-2.5">
                  <div className="rounded-2xl bg-[#E5D9FF]/45 p-3.5 flex justify-between text-xs">
                    <span className="text-[#858797]">Archived Files</span>
                    <span className="font-semibold text-[#343746]">
                      {overview?.archived_files_count ?? 0} (
                      {formatBytes(overview?.archived_bytes ?? 0)})
                    </span>
                  </div>
                  <div className="rounded-2xl bg-[#CDEBFF]/45 p-3.5 flex justify-between text-xs">
                    <span className="text-[#858797]">Pending / Failed Jobs</span>
                    <span className="font-semibold text-[#343746]">
                      {overview?.pending_uploads ?? 0} / {overview?.failed_uploads ?? 0}
                    </span>
                  </div>
                </div>

                <button
                  onClick={driveStatus?.connected ? () => setActiveTab("settings") : openDriveSignIn}
                  disabled={!!driveAction}
                  className="w-full py-2.5 rounded-2xl text-xs font-medium bg-white/70 hover:bg-white text-[#343746] cursor-pointer"
                >
                  {driveStatus?.connected ? "Manage Drive Connection" : "Sign in with Google"}
                </button>
              </div>
            </div>

            <div className="grid grid-cols-1 lg:grid-cols-2 gap-5">
              <div className="liquid-glass rounded-3xl p-6 space-y-3">
                <div className="flex items-center justify-between">
                  <h3 className="text-sm font-semibold text-[#343746]">
                    Top Smart Suggestions
                  </h3>
                  <button
                    onClick={() => setActiveTab("suggestions")}
                    className="text-xs text-[#858797] hover:text-[#343746] cursor-pointer"
                  >
                    View all
                  </button>
                </div>
                {recommendations.slice(0, 4).map((rec) => (
                  <div
                    key={rec.file_id}
                    className="rounded-2xl bg-white/60 p-3.5 flex items-center justify-between gap-3"
                  >
                    <div className="min-w-0">
                      <p className="text-xs font-semibold text-[#343746] truncate">
                        {rec.filename}
                      </p>
                      <p className="text-[11px] text-[#858797] truncate">{rec.reason}</p>
                    </div>
                    <span className="text-xs font-semibold text-[#343746] shrink-0">
                      {formatBytes(rec.size_bytes)}
                    </span>
                  </div>
                ))}
                {recommendations.length === 0 && (
                  <p className="text-xs text-[#858797] py-4">
                    Run a scan to generate local explainable recommendations.
                  </p>
                )}
              </div>

              <div className="liquid-glass rounded-3xl p-6 space-y-3">
                <div className="flex items-center justify-between">
                  <h3 className="text-sm font-semibold text-[#343746]">Recent Activity</h3>
                  <button
                    onClick={() => setActiveTab("activity")}
                    className="text-xs text-[#858797] hover:text-[#343746] cursor-pointer"
                  >
                    Full log
                  </button>
                </div>
                {auditLogs.slice(0, 5).map((log) => (
                  <div
                    key={log.id}
                    className="rounded-2xl bg-white/60 p-3 flex items-center justify-between gap-3 text-xs"
                  >
                    <div className="flex items-center gap-2.5 min-w-0">
                      <span
                        className={`w-2 h-2 rounded-full shrink-0 ${
                          log.outcome === "success" ? "bg-emerald-400" : "bg-amber-400"
                        }`}
                      />
                      <div className="min-w-0">
                        <p className="font-medium text-[#343746] truncate">{log.action}</p>
                        <p className="text-[11px] text-[#858797] truncate">{log.details}</p>
                      </div>
                    </div>
                    <span className="text-[11px] text-[#A6A7B4] shrink-0">
                      {formatTimestamp(log.timestamp)}
                    </span>
                  </div>
                ))}
                {auditLogs.length === 0 && (
                  <p className="text-xs text-[#858797] py-4">No activity recorded yet.</p>
                )}
              </div>
            </div>
          </div>
        )}

        {activeTab === "storage" && (
          <div className="liquid-glass rounded-3xl p-6 space-y-4">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div>
                <h2 className="text-lg font-semibold text-[#343746]">My Storage Explorer</h2>
                <p className="text-xs text-[#858797]">
                  Multi-label file intelligence with Storage Guardian pin protection.
                </p>
              </div>
              <div className="flex items-center gap-2">
                {selectedIds.length > 0 && (
                  <button
                    onClick={() => setConfirmOpen(true)}
                    className="px-4 py-2 rounded-2xl text-xs font-semibold bg-gradient-to-r from-[#CDEBFF] to-[#E5D9FF] text-[#343746] flex items-center gap-1.5 cursor-pointer"
                  >
                    <UploadCloud className="w-4 h-4" />
                    <span>Archive {selectedIds.length} Selected</span>
                  </button>
                )}
                <button
                  onClick={handleScan}
                  disabled={isScanning || transferActive}
                  className="px-4 py-2 rounded-2xl text-xs font-medium bg-white/75 hover:bg-white text-[#343746] flex items-center gap-1.5 cursor-pointer"
                >
                  <FolderSearch className="w-4 h-4" />
                  <span>Rescan</span>
                </button>
              </div>
            </div>

            <div className="flex flex-wrap gap-2">
              {categories.map((cat) => (
                <button
                  key={cat}
                  onClick={() => {
                    setCategoryFilter(cat);
                    setFilePage(0);
                  }}
                  className={`px-3 py-1.5 rounded-full text-xs font-medium cursor-pointer ${
                    categoryFilter === cat
                      ? "bg-[#E5D9FF] text-[#343746]"
                      : "bg-white/60 text-[#858797] hover:text-[#343746]"
                  }`}
                >
                  {cat}
                </button>
              ))}
            </div>

            <input
              aria-label="Search indexed files"
              placeholder="Search indexed files"
              value={fileSearch}
              onChange={(event) => {
                setFileSearch(event.target.value);
                setFilePage(0);
              }}
              className="w-full rounded-xl bg-white/75 px-3 py-2 text-xs"
            />
            <div className="overflow-x-auto">
              <table className="w-full text-left text-xs">
                <thead>
                  <tr className="text-[#858797] border-b border-white/60">
                    <th className="py-2.5 pr-3">Select</th>
                    <th className="py-2.5 pr-3">Filename</th>
                    <th className="py-2.5 pr-3">Labels</th>
                    <th className="py-2.5 pr-3">Size</th>
                    <th className="py-2.5 pr-3">Importance</th>
                    <th className="py-2.5">Pin</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-white/40">
                  {visibleFiles.map((f) => {
                    const checked = selected.has(f.id);
                    return (
                      <tr key={f.id} className="hover:bg-white/40">
                        <td className="py-2.5 pr-3">
                          <input
                            type="checkbox"
                            checked={checked}
                            disabled={f.is_pinned || f.is_archived}
                            onChange={(e) => {
                              if (e.target.checked) {
                                selectionSizes.current.set(f.id, f.size_bytes);
                                setSelectedIds((prev) => [...prev, f.id]);
                              } else {
                                setSelectedIds((prev) => prev.filter((id) => id !== f.id));
                              }
                            }}
                          />
                        </td>
                        <td className="py-2.5 pr-3 max-w-xs">
                          <p className="font-medium text-[#343746] truncate">{f.filename}</p>
                          <p className="text-[10.5px] text-[#A6A7B4] truncate">{f.path}</p>
                        </td>
                        <td className="py-2.5 pr-3">
                          <div className="flex flex-wrap gap-1">
                            <span className="px-2 py-0.5 rounded-full bg-[#CDEBFF]/65 text-[10.5px]">
                              {f.category}
                            </span>
                            {(f.is_duplicate && !f.labels.includes("Duplicate")
                              ? ["Duplicate", ...f.labels] : f.labels).slice(0, 2).map((lbl) => (
                              <span
                                key={lbl}
                                className="px-2 py-0.5 rounded-full bg-[#E5D9FF]/60 text-[10px]"
                              >
                                {lbl}
                              </span>
                            ))}
                          </div>
                        </td>
                        <td className="py-2.5 pr-3 font-medium">{formatBytes(f.size_bytes)}</td>
                        <td className="py-2.5 pr-3">{Math.round(f.importance_score)}/100</td>
                        <td className="py-2.5">
                          <button
                            onClick={() => handleTogglePin(f.id, f.is_pinned)}
                            className={`p-1.5 rounded-xl cursor-pointer ${
                              f.is_pinned
                                ? "bg-[#E5D9FF] text-[#343746]"
                                : "hover:bg-white/70 text-[#858797]"
                            }`}
                          >
                            {f.is_pinned ? (
                              <Pin className="w-3.5 h-3.5" />
                            ) : (
                              <PinOff className="w-3.5 h-3.5" />
                            )}
                          </button>
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
              {visibleFiles.length === 0 && (
                <p className="text-xs text-[#858797] py-8 text-center">
                  {fileLoading ? "Loading files…" : fileSearch ? "No matching files." : "No indexed files in this view."}
                </p>
              )}
            </div>
            {(filePage > 0 || files.length > filePageSize) && (
              <div className="flex items-center justify-end gap-3 text-xs">
                <button disabled={filePage === 0 || fileLoading} onClick={() => setFilePage((page) => page - 1)}>Previous</button>
                <span>Page {filePage + 1}</span>
                <button disabled={files.length <= filePageSize || fileLoading} onClick={() => setFilePage((page) => page + 1)}>Next</button>
              </div>
            )}
          </div>
        )}

        {activeTab === "ai" && (
          <div className="liquid-glass rounded-3xl p-6 space-y-4">
            <div className="flex items-center gap-3">
              <div className="w-10 h-10 rounded-2xl bg-[#E5D9FF]/80 flex items-center justify-center">
                <Sparkles className="w-5 h-5 text-[#343746]" />
              </div>
              <div>
                <h2 className="text-lg font-semibold text-[#343746]">
                  AI Assistant — Local Hybrid Classification
                </h2>
                <p className="text-xs text-[#858797]">
                  Zero paid API keys. Magic-byte signature verification + local metadata & scoring.
                </p>
              </div>
            </div>

            <div className="grid grid-cols-1 md:grid-cols-3 gap-3.5">
              {(overview?.category_breakdown ?? []).map((cat) => (
                <div key={cat.category} className="rounded-2xl bg-white/65 p-4 space-y-1">
                  <p className="text-xs font-semibold text-[#343746]">{cat.category}</p>
                  <p className="text-sm font-semibold text-[#343746]">
                    {formatBytes(cat.total_bytes)}
                  </p>
                  <p className="text-[11px] text-[#858797]">{cat.file_count} files</p>
                </div>
              ))}
            </div>
          </div>
        )}

        {activeTab === "suggestions" && (
          <div className="liquid-glass rounded-3xl p-6 space-y-4">
            <div className="flex items-center justify-between">
              <div className="flex items-center gap-3">
                <div className="w-10 h-10 rounded-2xl bg-[#FFF0A8]/80 flex items-center justify-center">
                  <Lightbulb className="w-5 h-5 text-[#343746]" />
                </div>
                <div>
                  <h2 className="text-lg font-semibold text-[#343746]">Smart Suggestions</h2>
                  <p className="text-xs text-[#858797]">
                    Explainable recommendations backed by real discovered files & transparent scores.
                  </p>
                </div>
              </div>
              {recommendations.some((r) => r.safe_to_archive) && (
                <button
                  onClick={() => {
                    const candidates = recommendations.filter((r) => r.safe_to_archive);
                    selectionSizes.current = new Map(candidates.map((r) => [r.file_id, r.size_bytes]));
                    setSelectedIds(candidates.map((r) => r.file_id));
                    setConfirmOpen(true);
                  }}
                  className="px-4 py-2 rounded-2xl text-xs font-semibold bg-gradient-to-r from-[#FFF0A8] to-[#FFD6E7] text-[#343746] cursor-pointer"
                >
                  Select Suggested Files
                </button>
              )}
            </div>

            <div className="grid grid-cols-1 md:grid-cols-2 gap-3.5">
              {recommendations.map((rec) => (
                <div
                  key={rec.file_id}
                  className="rounded-2xl bg-white/65 p-4 flex flex-col justify-between gap-3"
                >
                  <div className="space-y-1.5">
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-xs font-semibold text-[#343746] truncate">
                        {rec.filename}
                      </span>
                      <span className="px-2.5 py-0.5 rounded-full text-[10.5px] bg-[#D7F5E8] shrink-0">
                        {formatBytes(rec.size_bytes)}
                      </span>
                    </div>
                    <div className="flex flex-wrap gap-1">
                      <span className="px-2 py-0.5 rounded-full text-[10px] bg-[#E5D9FF]">
                        {rec.level}
                      </span>
                      <span className="px-2 py-0.5 rounded-full text-[10px] bg-[#CDEBFF]">
                        Score {Math.round(rec.candidate_score)}
                      </span>
                    </div>
                    <p className="text-[11px] text-[#343746]">{rec.reason}</p>
                    <p className="text-[10.5px] text-[#858797]">
                      Factors: {rec.considered_factors.join(" • ") || "Metadata"}
                    </p>
                    <p className="text-[10.5px] text-[#A6A7B4]">{rec.risk_note}</p>
                  </div>
                  <div className="flex items-center justify-between pt-2 border-t border-white/70">
                    <span className="text-[10.5px] text-[#858797] truncate max-w-[200px]">
                      {rec.path}
                    </span>
                    <button
                      onClick={() => {
                        selectionSizes.current.set(rec.file_id, rec.size_bytes);
                        setSelectedIds([rec.file_id]);
                        setConfirmOpen(true);
                      }}
                      className="px-3 py-1.5 rounded-xl text-xs font-medium bg-[#CDEBFF]/80 hover:bg-[#CDEBFF] text-[#343746] cursor-pointer"
                    >
                      Archive
                    </button>
                  </div>
                </div>
              ))}
              {recommendations.length === 0 && (
                <p className="text-xs text-[#858797] py-6">
                  No recommendations yet. Scan your personal folders first.
                </p>
              )}
            </div>
          </div>
        )}

        {activeTab === "archive" && (
          <div className="space-y-5">
            <div className="liquid-glass rounded-3xl p-6 space-y-4">
              <h2 className="text-lg font-semibold text-[#343746]">Cloud Archive Vault</h2>
              <div className="space-y-2.5">
                {archives.map((a) => (
                  <div
                    key={a.id}
                    className="rounded-2xl bg-white/65 p-4 flex flex-col md:flex-row md:items-center justify-between gap-3"
                  >
                    <div className="min-w-0">
                      <div className="flex items-center gap-2">
                        <Cloud className="w-4 h-4 text-[#343746] shrink-0" />
                        <p className="text-xs font-semibold text-[#343746] truncate">
                          {a.original_filename}
                        </p>
                        <span
                          className={`px-2 py-0.5 rounded-full text-[10px] ${
                            a.dry_run ? "bg-[#FFF0A8]" : "bg-[#D7F5E8]"
                          }`}
                        >
                          {a.archive_status}
                        </span>
                      </div>
                      <p className="text-[11px] text-[#858797] mt-1 truncate">
                        Cloudora/{a.drive_folder_name} • Drive ID: {a.drive_file_id}
                      </p>
                      <p className="text-[10.5px] text-[#A6A7B4] truncate">
                        SHA-256: {a.sha256}
                      </p>
                    </div>
                    <div className="flex items-center gap-2 shrink-0">
                      <span className="text-xs font-medium">{formatBytes(a.size_bytes)}</span>
                      {!a.dry_run && a.restoration_status !== "restored" && (
                        <button
                          disabled={isScanning || transferActive}
                  onClick={() => handleRestore(a.id)}
                          className="px-3 py-1.5 rounded-xl text-xs font-medium bg-[#CDEBFF] text-[#343746] cursor-pointer"
                        >
                          Restore
                        </button>
                      )}
                    </div>
                  </div>
                ))}
                {archives.length === 0 && (
                  <p className="text-xs text-[#858797] py-6 text-center">
                    No archived records yet.
                  </p>
                )}
              </div>
            </div>

            <div className="liquid-glass rounded-3xl p-6 space-y-3">
              <h3 className="text-sm font-semibold text-[#343746]">
                Re-Archiving Eligibility
              </h3>
              {rearchiveCandidates.map((c) => (
                <div
                  key={c.archive_id}
                  className="rounded-2xl bg-white/60 p-3.5 flex items-center justify-between text-xs"
                >
                  <div>
                    <p className="font-semibold text-[#343746]">{c.filename}</p>
                    <p className="text-[11px] text-[#858797]">{c.reason}</p>
                  </div>
                  <span
                    className={`px-2.5 py-1 rounded-full text-[11px] ${
                      c.eligible ? "bg-[#FFF0A8]" : "bg-[#E5D9FF]/60"
                    }`}
                  >
                    {c.eligible ? "Eligible" : "Protected"}
                  </span>
                </div>
              ))}
              {rearchiveCandidates.length === 0 && (
                <p className="text-xs text-[#858797]">
                  No restored files awaiting re-archiving evaluation.
                </p>
              )}
            </div>
          </div>
        )}

        {activeTab === "restore" && (
          <div className="liquid-glass rounded-3xl p-6 space-y-4">
            <div>
              <h2 className="text-lg font-semibold text-[#343746]">On-Demand Restore Center</h2>
              <p className="text-xs text-[#858797]">
                Downloads by Google Drive file ID, verifies SHA-256, and checks for filename conflicts.
              </p>
            </div>

            <input
              type="text"
              value={customRestoreDir}
              onChange={(e) => setCustomRestoreDir(e.target.value)}
              placeholder="Optional custom restore folder (leave blank for original path)"
              className="w-full px-4 py-2.5 rounded-2xl bg-white/75 border border-white text-xs text-[#343746] outline-none"
            />

            <div className="space-y-2.5">
              {archives
                .filter((a) => !a.dry_run)
                .map((a) => (
                  <div
                    key={a.id}
                    className={`rounded-2xl p-4 flex items-center justify-between gap-3 ${
                      highlightedArchiveId === a.id
                        ? "bg-[#FFF0A8]/70 ring-2 ring-[#343746]/20"
                        : "bg-white/65"
                    }`}
                  >
                    <div className="min-w-0">
                      <p className="text-xs font-semibold text-[#343746] truncate">
                        {a.original_filename}
                      </p>
                      <p className="text-[11px] text-[#858797] truncate">{a.original_path}</p>
                    </div>
                    <button
                      disabled={isScanning || transferActive}
                  onClick={() => handleRestore(a.id)}
                      className="px-4 py-2 rounded-2xl text-xs font-semibold bg-[#CDEBFF] hover:opacity-90 text-[#343746] flex items-center gap-1.5 cursor-pointer shrink-0"
                    >
                      <RotateCcw className="w-3.5 h-3.5" />
                      <span>Restore & Verify</span>
                    </button>
                  </div>
                ))}
              {archives.filter((a) => !a.dry_run).length === 0 && (
                <p className="text-xs text-[#858797] py-6 text-center">
                  No cloud-only archived files require restoration.
                </p>
              )}
            </div>
          </div>
        )}

        {activeTab === "activity" && (
          <div className="grid grid-cols-1 lg:grid-cols-2 gap-5">
            <div className="liquid-glass rounded-3xl p-6 space-y-3">
              <h2 className="text-base font-semibold text-[#343746]">Background Job Queue</h2>
              {jobs.map((j) => (
                <div key={j.id} className="rounded-2xl bg-white/60 p-3.5 text-xs space-y-1">
                  <div className="flex justify-between font-semibold text-[#343746]">
                    <span className="truncate">{j.file_path}</span>
                    <span>{j.status}</span>
                  </div>
                  <div className="w-full h-1.5 rounded-full bg-white overflow-hidden">
                    <div
                      className="h-full bg-gradient-to-r from-[#CDEBFF] to-[#E5D9FF]"
                      style={{ width: `${j.progress_pct}%` }}
                    />
                  </div>
                  {["failed", "pending", "cancelled"].includes(j.status) && (
                    j.job_type === "upload" ? (
                      <button className="underline" disabled={isScanning || transferActive || !driveStatus?.connected}
                        onClick={() => handleArchive([j.target_id], j.id, false)}>Retry upload</button>
                    ) : (
                      <button className="underline" disabled={isScanning || transferActive} onClick={() => {
                        setHighlightedArchiveId(j.target_id);
                        const separator = Math.max(j.file_path.lastIndexOf("\\"), j.file_path.lastIndexOf("/"));
                        setCustomRestoreDir(separator >= 0 ? j.file_path.slice(0, separator + 1) : "");
                        setActiveTab("restore");
                      }}>Review restore</button>
                    )
                  )}
                </div>
              ))}
              {jobs.length === 0 && <p className="text-xs text-[#858797]">No jobs queued.</p>}
            </div>

            <div className="liquid-glass rounded-3xl p-6 space-y-3">
              <h2 className="text-base font-semibold text-[#343746]">Audit History</h2>
              <div className="space-y-2 max-h-[520px] overflow-y-auto pr-1">
                {auditLogs.map((log) => (
                  <div key={log.id} className="rounded-2xl bg-white/60 p-3 text-xs">
                    <div className="flex justify-between font-medium text-[#343746]">
                      <span>{log.action}</span>
                      <span className="text-[#858797]">{formatTimestamp(log.timestamp)}</span>
                    </div>
                    <p className="text-[11px] text-[#858797] mt-0.5">{log.details}</p>
                  </div>
                ))}
              </div>
            </div>
          </div>
        )}

        {activeTab === "security" && (
          <div className="liquid-glass rounded-3xl p-6 space-y-5">
            <div className="flex items-center gap-3">
              <div className="w-10 h-10 rounded-2xl bg-[#D7F5E8] flex items-center justify-center">
                <ShieldCheck className="w-5 h-5 text-[#343746]" />
              </div>
              <div>
                <h2 className="text-lg font-semibold text-[#343746]">Security & Recovery Center</h2>
                <p className="text-xs text-[#858797]">
                  DPAPI token vault, protected Windows OS paths, symlink/junction guard & SQLite integrity.
                </p>
              </div>
            </div>

            <div className="grid grid-cols-1 md:grid-cols-3 gap-4 text-xs">
              <div className="rounded-2xl bg-[#FFF0A8]/55 p-4 space-y-1">
                <p className="font-semibold text-[#343746] flex items-center gap-1.5">
                  <Lock className="w-4 h-4" /> OAuth Token Vault
                </p>
                <p className="text-[#858797]">
                  Encrypted per-profile via Windows DPAPI (CryptProtectData).
                </p>
              </div>
              <div className="rounded-2xl bg-[#CDEBFF]/55 p-4 space-y-1">
                <p className="font-semibold text-[#343746] flex items-center gap-1.5">
                  <CheckCircle2 className="w-4 h-4" /> Protected OS Guardrail
                </p>
                <p className="text-[#858797]">
                  Blocks Windows, Program Files, System32, SysWOW64, Boot & Reparse Points.
                </p>
              </div>
              <div className="rounded-2xl bg-[#E5D9FF]/55 p-4 space-y-2">
                <p className="font-semibold text-[#343746] flex items-center gap-1.5">
                  <Database className="w-4 h-4" /> Database Recovery
                </p>
                <div className="flex gap-2">
                  <button
                    onClick={async () => {
                      try {
                        setDbIntegrityOk(await cloudoraApi.checkDatabaseIntegrity());
                      } catch (error) {
                        setErrorBanner(String(error));
                      }
                    }}
                    className="px-3 py-1.5 rounded-xl bg-white/80 font-medium cursor-pointer"
                  >
                    Integrity Check
                  </button>
                  <button
                    onClick={async () => {
                      try {
                        const path = await cloudoraApi.backupDatabase();
                        setStatusBanner(`Database backed up to ${path}`);
                      } catch (error) {
                        setErrorBanner(String(error));
                      }
                    }}
                    className="px-3 py-1.5 rounded-xl bg-white/80 font-medium cursor-pointer"
                  >
                    Backup DB
                  </button>
                </div>
                {dbIntegrityOk !== null && (
                  <p className="text-[11px] font-medium">
                    Integrity: {dbIntegrityOk ? "OK (Passed)" : "Failed"}
                  </p>
                )}
              </div>
            </div>
          </div>
        )}

        {activeTab === "settings" && (
          <div className="liquid-glass rounded-3xl p-6 space-y-5 max-w-3xl">
            <h2 className="text-lg font-semibold text-[#343746]">
              Settings, Automation & Profiles
            </h2>

            <AppUpdates />

            <div className="rounded-2xl bg-white/60 p-4 space-y-3 text-xs">
              <p className="font-semibold text-[#343746] flex items-center gap-1.5">
                <Users className="w-4 h-4" /> Local User Profiles
              </p>
              <div className="flex flex-wrap gap-2">
                {profiles.map((p) => (
                  <button
                    key={p.id}
                    disabled={!!driveAction || isScanning || transferActive}
                    onClick={() => handleSwitchProfile(p.id)}
                    className={`px-3 py-1.5 rounded-xl font-medium cursor-pointer ${
                      settings.profile_id === p.id
                        ? "bg-[#E5D9FF] text-[#343746]"
                        : "bg-white text-[#858797]"
                    }`}
                  >
                    {p.display_name}
                  </button>
                ))}
              </div>
              <div className="flex gap-2">
                <input
                  type="text"
                  value={newProfileName}
                  onChange={(e) => setNewProfileName(e.target.value)}
                  placeholder="Create new profile (e.g. user2)"
                  className="flex-1 px-3 py-2 rounded-xl bg-white outline-none"
                />
                <button
                  disabled={!!driveAction || isScanning || transferActive}
                  onClick={() => handleSwitchProfile(newProfileName.trim())}
                  className="px-4 py-2 rounded-xl bg-[#D7F5E8] font-medium cursor-pointer"
                >
                  Create & Switch
                </button>
              </div>
            </div>

            <div className="space-y-2.5 text-xs">
              <label className="flex items-center justify-between rounded-2xl bg-white/60 p-4 cursor-pointer">
                <div>
                  <p className="font-semibold text-[#343746]">Dry-Run Mode (Default Safe)</p>
                  <p className="text-[#858797]">
                    Sets the default for archive commands. You can choose a local check or a Drive upload when confirming selected files.
                  </p>
                </div>
                <input
                  type="checkbox"
                  checked={settings.dry_run_mode}
                  onChange={(e) =>
                    handleSaveSettings({ ...settings, dry_run_mode: e.target.checked })
                  }
                />
              </label>

              <label className="flex items-center justify-between rounded-2xl bg-white/60 p-4 cursor-pointer">
                <div>
                  <p className="font-semibold text-[#343746]">Dark Soft Theme</p>
                  <p className="text-[#858797]">Switch between warm pastel light and soft dark mode.</p>
                </div>
                <input
                  type="checkbox"
                  checked={settings.theme_mode === "dark"}
                  onChange={(e) =>
                    handleSaveSettings({
                      ...settings,
                      theme_mode: e.target.checked ? "dark" : "light",
                    })
                  }
                />
              </label>
            </div>

            <div className="rounded-2xl bg-white/60 p-4 space-y-3 text-xs">
              <h3 className="font-semibold text-[#343746]">Watched folders</h3>
              <label className="block">
                One absolute folder path per line. An empty list uses your Windows personal folders for manual scans.
                <textarea
                  value={settings.watched_folders.join("\n")}
                  onChange={(event) => setSettings({ ...settings, watched_folders: event.target.value.split("\n") })}
                  className="block w-full min-h-20 rounded-xl bg-white p-2"
                />
              </label>
              <label className="flex gap-2">
                <input type="checkbox" checked={settings.automation.auto_scan}
                  onChange={(event) => setSettings({
                    ...settings, automation: { ...settings.automation, auto_scan: event.target.checked },
                  })} />
                Scan saved folders automatically while Cloudora is open
              </label>
              <label className="flex items-center gap-2">
                Scan interval in hours
                <input type="number" min={1} max={720} value={settings.automation.scan_frequency_hours}
                  onChange={(event) => setSettings({
                    ...settings, automation: { ...settings.automation, scan_frequency_hours: Number(event.target.value) },
                  })} />
              </label>
              <button className="px-4 py-2 rounded-xl bg-white font-medium" onClick={() => handleSaveSettings({
                ...settings, watched_folders: settings.watched_folders.map((folder) => folder.trim()).filter(Boolean),
              })}>Save scan settings</button>
            </div>

            <div className="rounded-2xl bg-white/60 p-4 space-y-3 text-xs">
              <h3 className="font-semibold text-[#343746]">Cloudora Cloud Connection</h3>
              <p>Cloudora uses access to the Drive files and folders it creates for your archives.</p>
              <p aria-live="polite">
                {driveAction === "saving" ? "Saving OAuth configuration…"
                  : driveAction === "connecting" ? "Complete Google sign-in in your browser."
                  : driveAction === "cancelling" ? "Cancelling Google sign-in…"
                  : driveAction === "checking" ? "Verifying Google Drive…"
                  : driveAction === "disconnecting" ? "Disconnecting Google Drive…"
                  : driveStatus?.connected ? "Connected" : "Disconnected"}
              </p>
              {driveStatus?.connected && (
                <div>
                  <p>{[driveStatus.user_name, driveStatus.user_email].filter(Boolean).join(" · ")}</p>
                  {driveStatus.used_quota_bytes != null && (
                    <p>Storage used {formatBytes(driveStatus.used_quota_bytes)}{driveStatus.total_quota_bytes != null && ` of ${formatBytes(driveStatus.total_quota_bytes)}`}</p>
                  )}
                  <p>Drive uploads are enabled for files you select.</p>
                  {driveStatus.verified_at && <p>Last verified {formatTimestamp(driveStatus.verified_at)}</p>}
                </div>
              )}
              {driveError && <p role="alert" className="text-red-800">{driveError}</p>}
              {driveSetup && !driveSetup.configured && (
                <p>The app owner needs to enable Google sign-in for this installation.</p>
              )}
              {driveSetup && !driveSetup.packaged && (
                <details className="rounded-xl bg-white/70 p-3">
                  <summary className="cursor-pointer font-medium">App owner setup</summary>
                  <div className="mt-3 space-y-2">
                    <input
                      type="text"
                      disabled={!!driveAction}
                      value={settings.google_client_id}
                      onChange={(event) => setSettings({ ...settings, google_client_id: event.target.value })}
                      placeholder="Google OAuth Client ID"
                      className="w-full px-3.5 py-2 rounded-xl bg-white"
                    />
                    <input
                      type="password"
                      disabled={!!driveAction}
                      value={settings.google_client_secret}
                      onChange={(event) => setSettings({ ...settings, google_client_secret: event.target.value })}
                      placeholder="Google OAuth Desktop Client Secret"
                      className="w-full px-3.5 py-2 rounded-xl bg-white"
                    />
                    <button disabled={!!driveAction} onClick={handleSaveDriveCredentials}
                      className="px-4 py-2 rounded-xl bg-white font-medium">
                      Save app credentials
                    </button>
                  </div>
                </details>
              )}
              <div className="flex flex-wrap gap-2">
                {driveAction === "connecting" || driveAction === "cancelling" ? (
                  <button
                    disabled={driveAction === "cancelling"}
                    onClick={async () => {
                      setDriveAction("cancelling");
                      try {
                        await cloudoraApi.cancelGoogleDriveConnection();
                      } catch (error) {
                        setDriveError(String(error));
                        setDriveAction("connecting");
                      }
                    }}
                    className="px-4 py-2 rounded-xl bg-[#FFD6E7] font-medium"
                  >
                    Cancel sign-in
                  </button>
                ) : (
                  <button
                    disabled={!!driveAction || (!driveStatus?.connected && !driveSetup?.configured)}
                    onClick={driveStatus?.connected ? refreshDrive : handleConnect}
                    className="px-4 py-2 rounded-xl bg-[#CDEBFF] font-semibold text-[#343746]"
                  >
                    {driveStatus?.connected ? "Verify connection" : "Sign in with Google"}
                  </button>
                )}
                {(driveStatus?.connected || driveError) && (
                  <button
                    disabled={!!driveAction}
                    onClick={handleDisconnect}
                    className="px-4 py-2 rounded-xl bg-[#FFD6E7] font-medium text-[#343746]"
                  >
                    Disconnect
                  </button>
                )}
              </div>
            </div>
          </div>
        )}
      </main>

      <ConfirmArchiveModal
        open={confirmOpen}
        fileCount={selectedIds.length}
        totalBytes={selectedBytes}
        canUpload={driveStatus?.connected === true}
        transferDisabled={isScanning || transferActive || settings.automation.pause_all || settings.automation.emergency_stop}
        onCancel={() => setConfirmOpen(false)}
        onSignIn={openDriveSignIn}
        onConfirm={handleArchiveSelected}
      />
    </div>
  );
}

export default App;
