import { AlertTriangle, CheckCircle2, ShieldCheck, X } from "lucide-react";
import { formatBytes } from "../services/cloudoraApi";

interface ConfirmArchiveModalProps {
  open: boolean;
  fileCount: number;
  totalBytes: number;
  canUpload: boolean;
  transferDisabled: boolean;
  onCancel: () => void;
  onSignIn: () => void;
  onConfirm: (dryRun: boolean) => void;
}

export function ConfirmArchiveModal({
  open,
  fileCount,
  totalBytes,
  canUpload,
  transferDisabled,
  onCancel,
  onSignIn,
  onConfirm,
}: ConfirmArchiveModalProps) {
  if (!open) return null;

  const isSimulation = !canUpload;

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-[#343746]/25 backdrop-blur-sm p-4">
      <div className="liquid-glass rounded-3xl max-w-md w-full p-6 space-y-5">
        <div className="flex items-start justify-between">
          <div className="flex items-center gap-3">
            <div
              className={`w-10 h-10 rounded-2xl flex items-center justify-center ${
                isSimulation ? "bg-[#FFF0A8]/80" : "bg-[#CDEBFF]/80"
              }`}
            >
              {isSimulation ? (
                <ShieldCheck className="w-5 h-5 text-[#343746]" />
              ) : (
                <AlertTriangle className="w-5 h-5 text-[#343746]" />
              )}
            </div>
            <div>
              <h3 className="text-base font-semibold text-[#343746]">
                {isSimulation ? "Archive selected files" : "Confirm Google Drive upload"}
              </h3>
              <p className="text-xs text-[#858797]">
                {fileCount} file(s) • {formatBytes(totalBytes)}
              </p>
            </div>
          </div>
          <button
            onClick={onCancel}
            className="p-1.5 rounded-xl hover:bg-white/60 text-[#858797] cursor-pointer"
            aria-label="Close modal"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        <div className="rounded-2xl bg-white/60 p-4 text-xs text-[#343746] space-y-2">
          <div className="flex items-center gap-2 font-medium">
            <CheckCircle2 className="w-4 h-4 text-emerald-600 shrink-0" />
            <span>Protected paths, symlinks & file locks will be checked first.</span>
          </div>
          <div className="flex items-center gap-2 font-medium">
            <CheckCircle2 className="w-4 h-4 text-emerald-600 shrink-0" />
            <span>
              {isSimulation
                ? "Sign in to upload a copy to Google Drive. You can also check the files locally."
                : "Cloudora verifies the Drive copy and keeps the local file."}
            </span>
          </div>
        </div>

        <div className="flex items-center justify-end gap-2.5">
          <button
            onClick={onCancel}
            className="px-4 py-2 rounded-2xl text-xs font-medium bg-white/70 hover:bg-white text-[#343746] cursor-pointer"
          >
            Cancel
          </button>
          <button
            onClick={() => onConfirm(true)}
            disabled={transferDisabled}
            className="px-4 py-2 rounded-2xl text-xs font-medium bg-white/70 text-[#343746] disabled:opacity-50"
          >
            Check locally
          </button>
          <button
            onClick={canUpload ? () => onConfirm(false) : onSignIn}
            disabled={transferDisabled}
            className="px-4 py-2 rounded-2xl text-xs font-semibold bg-gradient-to-r from-[#CDEBFF] to-[#E5D9FF] text-[#343746] disabled:opacity-50"
          >
            {canUpload ? "Upload & Verify" : "Sign in with Google"}
          </button>
        </div>
      </div>
    </div>
  );
}
