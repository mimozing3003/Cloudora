import { formatBytes } from "../services/cloudoraApi";
import type { StorageOverview } from "../types/cloudora";

interface StorageRingProps {
  overview: StorageOverview | null;
}

export function StorageRing({ overview }: StorageRingProps) {
  const total = overview?.total_bytes || 1;
  const used = overview?.used_bytes || 0;
  const archived = overview?.archived_bytes || 0;
  const recoverable = overview?.recoverable_bytes || 0;
  const available = overview?.available_bytes || 0;

  const usedPct = Math.min(100, Math.round((used / total) * 100));
  const radius = 78;
  const circumference = 2 * Math.PI * radius;

  const seg1 = Math.min(1, used / total) * circumference;
  const seg2 = Math.min(1, recoverable / total) * circumference;
  const seg3 = Math.min(1, archived / total) * circumference;

  return (
    <div className="flex flex-col sm:flex-row items-center gap-7">
      <div className="relative w-48 h-48 shrink-0 flex items-center justify-center">
        <svg className="w-48 h-48 -rotate-90" viewBox="0 0 190 190">
          <circle
            cx="95"
            cy="95"
            r={radius}
            fill="none"
            stroke="rgba(166, 167, 180, 0.18)"
            strokeWidth="18"
          />
          <circle
            cx="95"
            cy="95"
            r={radius}
            fill="none"
            stroke="#CDEBFF"
            strokeWidth="18"
            strokeLinecap="round"
            strokeDasharray={`${seg1} ${circumference}`}
          />
          <circle
            cx="95"
            cy="95"
            r={radius}
            fill="none"
            stroke="#FFF0A8"
            strokeWidth="18"
            strokeLinecap="round"
            strokeDasharray={`${seg2} ${circumference}`}
            strokeDashoffset={-seg1 * 0.85}
          />
          <circle
            cx="95"
            cy="95"
            r={radius}
            fill="none"
            stroke="#FFD6E7"
            strokeWidth="18"
            strokeLinecap="round"
            strokeDasharray={`${seg3} ${circumference}`}
            strokeDashoffset={-(seg1 + seg2) * 0.8}
          />
        </svg>
        <div className="absolute inset-0 flex flex-col items-center justify-center text-center">
          <span className="text-2xl font-semibold text-[#343746]">{overview ? ` ${usedPct}% `.trim() : "—"}</span>
          <span className="text-xs text-[#858797]">SSD Used</span>
        </div>
      </div>

      <div className="grid grid-cols-2 gap-3 w-full">
        <div className="rounded-2xl bg-[#CDEBFF]/45 p-3.5">
          <p className="text-xs text-[#858797]">Total Capacity</p>
          <p className="text-base font-semibold text-[#343746] mt-0.5">
            {formatBytes(overview?.total_bytes ?? 0)}
          </p>
        </div>
        <div className="rounded-2xl bg-[#FFD6E7]/45 p-3.5">
          <p className="text-xs text-[#858797]">Used Storage</p>
          <p className="text-base font-semibold text-[#343746] mt-0.5">
            {formatBytes(used)}
          </p>
        </div>
        <div className="rounded-2xl bg-[#D7F5E8]/55 p-3.5">
          <p className="text-xs text-[#858797]">Available</p>
          <p className="text-base font-semibold text-[#343746] mt-0.5">
            {formatBytes(available)}
          </p>
        </div>
        <div className="rounded-2xl bg-[#FFF0A8]/55 p-3.5">
          <p className="text-xs text-[#858797]">Suggested archive size</p>
          <p className="text-base font-semibold text-[#343746] mt-0.5">
            {formatBytes(recoverable)}
          </p>
        </div>
      </div>
    </div>
  );
}
