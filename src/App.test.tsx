import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import App from "./App";
import { invoke } from "@tauri-apps/api/core";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn((cmd: string) => {
    switch (cmd) {
      case "get_update_status":
        return Promise.resolve({ current_version: "1.0.3", configured: false, automatic: false, phase: "unconfigured", version: null, percent: null, message: null });
      case "get_pending_restore_id":
        return Promise.resolve(null);
      case "list_profiles":
        return Promise.resolve([
          { id: "default", display_name: "default", created_at: 1000 },
        ]);
      case "get_settings":
        return Promise.resolve({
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
          watched_folders: ["C:\\Users\\Test\\Documents"],
          excluded_paths: [],
          excluded_extensions: ["exe", "dll"],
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
            auto_scan: true,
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
        });
      case "get_storage_overview":
        return Promise.resolve({
          total_bytes: 512_000_000_000,
          used_bytes: 256_000_000_000,
          available_bytes: 256_000_000_000,
          free_percent: 50.0,
          warning_triggered: false,
          scanned_files_count: 12,
          scanned_bytes: 1_500_000_000,
          archived_files_count: 2,
          archived_bytes: 500_000_000,
          recoverable_bytes: 400_000_000,
          pending_uploads: 0,
          failed_uploads: 0,
          duplicate_count: 1,
          duplicate_wasted_bytes: 50_000_000,
          category_breakdown: [],
        });
      case "list_files":
        return Promise.resolve([]);
      case "get_recommendations":
        return Promise.resolve([]);
      case "list_archives":
        return Promise.resolve([]);
      case "get_rearchive_candidates":
        return Promise.resolve([]);
      case "list_jobs":
        return Promise.resolve([]);
      case "list_audit_logs":
        return Promise.resolve([]);
      case "get_google_drive_setup":
        return Promise.resolve({ packaged: true, configured: true });
      case "get_drive_status":
        return Promise.resolve({
          connected: false,
          user_email: null,
          user_name: null,
          total_quota_bytes: 0,
          used_quota_bytes: 0,
          root_folder_id: null,
        });
      default:
        return Promise.resolve(null);
    }
  }),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(() => Promise.resolve(() => {})),
}));

describe("Cloudora UI", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("renders Cloudora dashboard with Dry-Run Mode and Guardian Active badges", async () => {
    render(<App />);
    expect(screen.getByText("Cloudora")).toBeInTheDocument();
    await waitFor(() => {
      expect(screen.getByText("Dry-Run Mode")).toBeInTheDocument();
      expect(screen.getByText("Guardian Active")).toBeInTheDocument();
    });
  });

  it("navigates across all 9 main sections", async () => {
    render(<App />);
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("get_drive_status"));
    fireEvent.click(screen.getByText("My Storage"));
    expect(screen.getByText("My Storage Explorer")).toBeInTheDocument();

    fireEvent.click(screen.getByText("AI Assistant"));
    expect(
      screen.getByText("AI Assistant — Local Hybrid Classification")
    ).toBeInTheDocument();

    fireEvent.click(screen.getByText("Smart Suggestions"));
    expect(
      screen.getByText("Explainable recommendations backed by real discovered files & transparent scores.")
    ).toBeInTheDocument();

    fireEvent.click(screen.getByText("Cloud Archive"));
    expect(screen.getByText("Cloud Archive Vault")).toBeInTheDocument();

    fireEvent.click(screen.getByText("Restore Center"));
    expect(screen.getByText("On-Demand Restore Center")).toBeInTheDocument();

    fireEvent.click(screen.getByText("Activity History"));
    expect(screen.getByText("Background Job Queue")).toBeInTheDocument();

    fireEvent.click(screen.getByText("Security Center"));
    expect(screen.getByText("Security & Recovery Center")).toBeInTheDocument();

    fireEvent.click(screen.getByText("Settings"));
    expect(screen.getByText("Settings, Automation & Profiles")).toBeInTheDocument();
    expect(await screen.findByText("A signed release channel is required for in-app updates.")).toBeInTheDocument();
  });
  it("keeps Drive connection pending until the backend verifies the account", async () => {
    render(<App />);
    fireEvent.click(screen.getByText("Settings"));
    const button = await screen.findByRole("button", { name: "Sign in with Google" });
    await waitFor(() => expect(button).toBeEnabled());
    let complete: (status: unknown) => void = () => {};
    const pending = new Promise((resolve) => { complete = resolve; });
    const fakeInvoke = vi.mocked(invoke);
    const invokeNormally = fakeInvoke.getMockImplementation()!;
    fakeInvoke.mockImplementation((command, args) =>
      command === "connect_google_drive" ? pending as ReturnType<typeof invoke> : invokeNormally(command, args)
    );
    try {
      fireEvent.click(button);
      expect(await screen.findByText("Complete Google sign-in in your browser.")).toBeInTheDocument();
      expect(fakeInvoke).not.toHaveBeenCalledWith("save_settings", expect.anything());
      expect(screen.queryByPlaceholderText("Google OAuth Client ID")).not.toBeInTheDocument();
      expect(screen.queryByText("Google Drive account verified.")).not.toBeInTheDocument();
      complete({
        connected: true,
        user_email: "test@example.com",
        user_name: "Drive Fixture",
        total_quota_bytes: 4096,
        used_quota_bytes: 1024,
        verified_at: 1730000000,
      });
      expect(await screen.findByText("Drive Fixture · test@example.com")).toBeInTheDocument();
      expect(screen.getByText("Storage used 1.0 KB of 4.0 KB")).toBeInTheDocument();
    } finally {
      fakeInvoke.mockImplementation(invokeNormally);
    }
  });

  it("shows the backend error and recovery action when sign-in fails", async () => {
    render(<App />);
    fireEvent.click(screen.getByText("Settings"));
    const button = await screen.findByRole("button", { name: "Sign in with Google" });
    await waitFor(() => expect(button).toBeEnabled());
    const fakeInvoke = vi.mocked(invoke);
    const invokeNormally = fakeInvoke.getMockImplementation()!;
    fakeInvoke.mockImplementation((command, args) =>
      command === "connect_google_drive" ? Promise.reject("Google rejected the Desktop client") : invokeNormally(command, args)
    );
    try {
      fireEvent.click(button);
      expect(await screen.findByRole("alert")).toHaveTextContent("Google rejected the Desktop client");
      expect(screen.getByRole("button", { name: "Sign in with Google" })).toBeEnabled();
    } finally {
      fakeInvoke.mockImplementation(invokeNormally);
    }
  });

  it("offers an explicit verified-account upload with the local-check default still enabled", async () => {
    const fakeInvoke = vi.mocked(invoke);
    const invokeNormally = fakeInvoke.getMockImplementation()!;
    const records = [{ id: "fixture", filename: "fixture.txt", path: "fixture.txt", labels: [],
      category: "Personal", size_bytes: 10, importance_score: 45, is_pinned: false, is_archived: false }];
    fakeInvoke.mockImplementation((command, args) => {
      switch (command) {
        case "get_drive_status":
          return Promise.resolve({ connected: true, user_email: "test@example.com" }) as ReturnType<typeof invoke>;
        case "list_files":
          return Promise.resolve(records) as ReturnType<typeof invoke>;
        case "archive_files":
          return Promise.resolve([{ dry_run: false }]) as ReturnType<typeof invoke>;
        default:
          return invokeNormally(command, args);
      }
    });
    try {
      render(<App />);
      expect(await screen.findByText("test@example.com")).toBeInTheDocument();
      fireEvent.click(screen.getByRole("button", { name: "My Storage" }));
      expect(await screen.findByText("fixture.txt", { selector: "p.font-medium" })).toBeInTheDocument();
      fireEvent.click(screen.getByRole("checkbox"));
      fireEvent.click(screen.getByRole("button", { name: "Archive 1 Selected" }));
      fireEvent.click(screen.getByRole("button", { name: "Upload & Verify" }));
      await waitFor(() => expect(fakeInvoke).toHaveBeenCalledWith("archive_files", {
        fileIds: ["fixture"], retryJobId: undefined, dryRun: false,
      }));
      expect(fakeInvoke).not.toHaveBeenCalledWith("save_settings", expect.anything());
    } finally {
      fakeInvoke.mockImplementation(invokeNormally);
    }
  });

  it("checks for a signed release and installs the selected version through the backend", async () => {
    const fakeInvoke = vi.mocked(invoke);
    const invokeNormally = fakeInvoke.getMockImplementation()!;
    const initial = { current_version: "1.0.3", configured: true, automatic: false, phase: "idle", version: null, percent: null, message: null };
    const available = { ...initial, automatic: true, phase: "available", version: "1.0.4" };
    fakeInvoke.mockImplementation((command, args) => {
      if (command === "get_update_status") return Promise.resolve(initial) as ReturnType<typeof invoke>;
      if (command === "set_auto_update") return Promise.resolve({ ...initial, automatic: true }) as ReturnType<typeof invoke>;
      if (command === "check_app_updates") return Promise.resolve(available) as ReturnType<typeof invoke>;
      if (command === "install_app_update") return Promise.resolve({ ...available, phase: "installing" }) as ReturnType<typeof invoke>;
      return invokeNormally(command, args);
    });
    try {
      render(<App />);
      fireEvent.click(screen.getByText("Settings"));
      fireEvent.click(await screen.findByRole("checkbox", { name: "Install updates automatically when Cloudora is idle" }));
      await waitFor(() => expect(fakeInvoke).toHaveBeenCalledWith("set_auto_update", { automatic: true }));
      const check = screen.getByRole("button", { name: "Check for updates" });
      await waitFor(() => expect(check).toBeEnabled());
      fireEvent.click(check);
      fireEvent.click(await screen.findByRole("button", { name: "Install 1.0.4 and restart" }));
      await waitFor(() => expect(fakeInvoke).toHaveBeenCalledWith("install_app_update", { version: "1.0.4" }));
    } finally {
      fakeInvoke.mockImplementation(invokeNormally);
    }
  });

});
