import {
  Activity,
  Cloud,
  HardDrive,
  LayoutDashboard,
  Lightbulb,
  OctagonAlert,
  PauseCircle,
  RotateCcw,
  Settings,
  ShieldCheck,
  Sparkles,
} from "lucide-react";
import type { NavTab } from "../types/cloudora";

interface SidebarProps {
  activeTab: NavTab;
  onSelect: (tab: NavTab) => void;
  dryRunMode: boolean;
  guardianMode: boolean;
  pausedAll: boolean;
  emergencyStop: boolean;
  onTogglePause: () => void;
  onToggleEmergencyStop: () => void;
}

const NAV_ITEMS: { id: NavTab; label: string; icon: typeof LayoutDashboard }[] = [
  { id: "dashboard", label: "Dashboard", icon: LayoutDashboard },
  { id: "storage", label: "My Storage", icon: HardDrive },
  { id: "ai", label: "AI Assistant", icon: Sparkles },
  { id: "suggestions", label: "Smart Suggestions", icon: Lightbulb },
  { id: "archive", label: "Cloud Archive", icon: Cloud },
  { id: "restore", label: "Restore Center", icon: RotateCcw },
  { id: "activity", label: "Activity History", icon: Activity },
  { id: "security", label: "Security Center", icon: ShieldCheck },
  { id: "settings", label: "Settings", icon: Settings },
];

export function Sidebar({
  activeTab,
  onSelect,
  dryRunMode,
  guardianMode,
  pausedAll,
  emergencyStop,
  onTogglePause,
  onToggleEmergencyStop,
}: SidebarProps) {
  return (
    <aside className="liquid-glass rounded-3xl p-4 flex flex-col justify-between w-64 shrink-0 h-full overflow-y-auto">
      <div>
        <div className="flex items-center gap-3 px-3 py-2.5 mb-3">
          <div className="w-10 h-10 rounded-2xl bg-gradient-to-br from-[#FFF0A8] via-[#FFD6E7] to-[#CDEBFF] flex items-center justify-center shadow-sm">
            <Cloud className="w-5 h-5 text-[#343746]" />
          </div>
          <div>
            <h1 className="text-[15px] font-semibold tracking-tight text-[#343746]">
              Cloudora
            </h1>
            <p className="text-[10.5px] text-[#858797]">Your files. Your cloud.</p>
          </div>
        </div>

        <nav className="space-y-1" aria-label="Main Navigation">
          {NAV_ITEMS.map((item) => {
            const Icon = item.icon;
            const active = activeTab === item.id;
            return (
              <button
                key={item.id}
                onClick={() => onSelect(item.id)}
                className={`w-full flex items-center gap-3 px-3.5 py-2 rounded-2xl text-[13px] font-medium transition-all cursor-pointer ${
                  active
                    ? "bg-gradient-to-r from-[#E5D9FF]/80 via-[#CDEBFF]/70 to-[#FFD6E7]/60 text-[#343746] shadow-sm"
                    : "text-[#858797] hover:bg-white/50 hover:text-[#343746]"
                }`}
              >
                <Icon className="w-4 h-4 shrink-0" />
                <span>{item.label}</span>
              </button>
            );
          })}
        </nav>
      </div>

      <div className="space-y-2 pt-3 border-t border-white/60">
        <div
          className={`px-3 py-2 rounded-2xl text-[11px] font-medium flex items-center justify-between ${
            dryRunMode
              ? "bg-[#FFF0A8]/65 text-[#343746]"
              : "bg-[#D7F5E8]/75 text-[#343746]"
          }`}
        >
          <span>{dryRunMode ? "Dry-Run Mode" : "Live Archive Mode"}</span>
          <span className="w-2 h-2 rounded-full bg-[#343746]/70" />
        </div>

        {guardianMode && (
          <div className="px-3 py-1.5 rounded-2xl text-[11px] font-medium bg-[#E5D9FF]/55 text-[#343746] flex items-center gap-2">
            <ShieldCheck className="w-3.5 h-3.5" />
            <span>Guardian Active</span>
          </div>
        )}

        <div className="grid grid-cols-2 gap-1.5">
          <button
            onClick={onTogglePause}
            className={`px-2.5 py-1.5 rounded-xl text-[10.5px] font-medium flex items-center justify-center gap-1 cursor-pointer ${
              pausedAll ? "bg-[#FFE0CA] text-[#343746]" : "bg-white/65 text-[#858797]"
            }`}
          >
            <PauseCircle className="w-3.5 h-3.5" />
            <span>{pausedAll ? "Paused" : "Pause"}</span>
          </button>
          <button
            onClick={onToggleEmergencyStop}
            className={`px-2.5 py-1.5 rounded-xl text-[10.5px] font-semibold flex items-center justify-center gap-1 cursor-pointer ${
              emergencyStop
                ? "bg-[#FFD6E7] text-[#343746] ring-1 ring-[#343746]/30"
                : "bg-white/65 text-[#858797]"
            }`}
          >
            <OctagonAlert className="w-3.5 h-3.5" />
            <span>{emergencyStop ? "STOPPED" : "E-Stop"}</span>
          </button>
        </div>
      </div>
    </aside>
  );
}
