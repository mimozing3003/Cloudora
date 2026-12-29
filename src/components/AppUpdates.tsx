import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";

type UpdatePhase = "unconfigured" | "idle" | "checking" | "current" | "available" |
  "downloading" | "deferred" | "installing" | "error";

interface UpdateStatus {
  current_version: string;
  configured: boolean;
  automatic: boolean;
  phase: UpdatePhase;
  version: string | null;
  percent: number | null;
  message: string | null;
}

const PHASE_LABELS: Record<UpdatePhase, string> = {
  unconfigured: "A signed release channel is required for in-app updates.",
  idle: "",
  checking: "Checking for a Cloudora update…",
  current: "You’re on the latest version.",
  available: "An update is available.",
  downloading: "Downloading the signed Cloudora update…",
  deferred: "The update will be ready when Cloudora is idle.",
  installing: "Installing the verified update…",
  error: "Cloudora could not complete the update.",
};

export function AppUpdates() {
  const [status, setStatus] = useState<UpdateStatus | null>(null);
  const [requested, setRequested] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let disposed = false;
    let unsubscribe: (() => void) | undefined;

    listen<UpdateStatus>("cloudora-update-status", (event) => {
      if (!disposed) setStatus(event.payload);
    }).then((stop) => {
      if (disposed) stop();
      else unsubscribe = stop;
    }).catch(() => {});
    invoke<UpdateStatus>("get_update_status").then((result) => {
      if (!disposed) setStatus((previous) => previous ?? result);
    }).catch((reason) => {
      if (!disposed) setError(String(reason));
    });

    return () => {
      disposed = true;
      unsubscribe?.();
    };
  }, []);

  const run = async (command: string, args?: Record<string, string | boolean>) => {
    setRequested(true);
    setError(null);
    try {
      setStatus(await invoke<UpdateStatus>(command, args));
    } catch (reason) {
      setError(String(reason));
    } finally {
      setRequested(false);
    }
  };

  const busy = requested || ["checking", "downloading", "installing"].includes(status?.phase ?? "");

  return (
    <section className="rounded-2xl bg-white/60 p-4 space-y-3 text-xs" aria-labelledby="app-updates-heading">
      <h3 id="app-updates-heading" className="font-semibold text-[#343746]">App updates</h3>
      {status && <p>Cloudora {status.current_version}</p>}
      {status?.configured && (
        <>
          <label className="flex items-center gap-2">
            <input
              type="checkbox"
              checked={status.automatic}
              disabled={requested || status.phase === "installing"}
              onChange={(event) => void run("set_auto_update", { automatic: event.target.checked })}
            />
            Install updates automatically when Cloudora is idle
          </label>
          <div className="flex flex-wrap gap-2">
            <button
              type="button"
              disabled={busy}
              className="px-4 py-2 rounded-xl bg-white font-medium disabled:opacity-50"
              onClick={() => void run("check_app_updates")}
            >
              Check for updates
            </button>
            {status.version && ["available", "deferred", "error"].includes(status.phase) && (
              <button
                type="button"
                disabled={busy}
                className="px-4 py-2 rounded-xl bg-[#CDEBFF] font-semibold disabled:opacity-50"
                onClick={() => void run("install_app_update", { version: status.version! })}
              >
                Install {status.version} and restart
              </button>
            )}
          </div>
        </>
      )}
      <p aria-live="polite">
        {status ? status.message ?? PHASE_LABELS[status.phase] : "Loading update settings…"}
      </p>
      {status?.phase === "downloading" && (
        <progress aria-label="Update download" max={100} value={status.percent ?? undefined} />
      )}
      {error && <p role="alert" className="text-red-800">{error}</p>}
    </section>
  );
}
