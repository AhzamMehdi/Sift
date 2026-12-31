// The Windows tool running now, above the lists of the System and PC Setup tabs.

import { useApp } from "../lib/store";
import { InfoBar, ProgressBar } from "../win/Controls";

export function JobBar() {
  const job = useApp((s) => s.job);
  if (!job) return null;
  return (
    <div className="pt-[10px]">
      <InfoBar kind="info">
        <div className="flex items-center gap-[11px]">
          <span className="min-w-0 truncate" title={job.label}>
            {job.label}…{job.percent != null && ` ${Math.floor(job.percent)}%`}
          </span>
          <ProgressBar width={180} value={job.percent == null ? null : job.percent / 100} label={job.label} />
          {job.stop ? (
            <>
              <button type="button" className="btn small" onClick={job.stop} disabled={job.stopping}>
                {job.stopping ? "Stopping…" : "Stop"}
              </button>
              <span className="truncate" style={{ color: "var(--text-2)" }}>
                {job.stopping ? "Finishing what has already started." : "You can use other tabs meanwhile. Keep Sift open."}
              </span>
            </>
          ) : (
            <span style={{ color: "var(--text-2)" }}>You can use other tabs meanwhile. Keep Sift open.</span>
          )}
        </div>
      </InfoBar>
    </div>
  );
}
