// Track an install (src-tauri/src/leftovers/tracking.rs): Sift notes what's on the PC, the
// user installs an app, then Sift records what the install added. When that app is later
// uninstalled, the leftover search offers what it added.

import { useState } from "react";
import { api, errorMessage } from "./lib/api";
import { formatCount } from "./lib/format";
import { loadApps, setState } from "./lib/store";
import type { LeftoverKind, TrackResult } from "./lib/types";
import { Dialog, ProgressBar } from "./win/Controls";
import { G, Glyph } from "./win/Glyph";

type Step = "intro" | "noting" | "waiting" | "comparing" | "done";

const GROUPS: { kinds: LeftoverKind[]; title: string; g: string }[] = [
  { kinds: ["folder"], title: "Folders", g: G.folder },
  { kinds: ["shortcut"], title: "Shortcuts", g: G.link },
  { kinds: ["registryKey", "registryValue"], title: "Registry", g: G.settings },
  { kinds: ["service", "task"], title: "Services and tasks", g: G.services },
];

export function TrackInstallDialog() {
  const [step, setStep] = useState<Step>("intro");
  const [result, setResult] = useState<TrackResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  const busy = step === "noting" || step === "comparing";

  const close = () => {
    if (busy) return;
    if (step === "waiting") void api.cancelTracking();
    setState({ dialog: null });
  };

  const start = async () => {
    setError(null);
    setStep("noting");
    try {
      await api.startTracking();
      setStep("waiting");
    } catch (e) {
      setError(errorMessage(e));
      setStep("intro");
    }
  };

  const finish = async () => {
    setError(null);
    setStep("comparing");
    try {
      setResult(await api.finishTracking());
      setStep("done");
      void loadApps();
    } catch (e) {
      setError(errorMessage(e));
      setStep("intro");
    }
  };

  const buttons =
    step === "intro" ? (
      <>
        <button type="button" className="btn default" onClick={() => void start()}>
          Start
        </button>
        <button type="button" className="btn" onClick={close}>
          Cancel
        </button>
      </>
    ) : step === "waiting" ? (
      <>
        <button type="button" className="btn default" onClick={() => void finish()}>
          Done installing
        </button>
        <button type="button" className="btn" onClick={close}>
          Cancel
        </button>
      </>
    ) : (
      <button type="button" className="btn default" onClick={close} disabled={busy}>
        Close
      </button>
    );

  return (
    <Dialog title="Track an install" onClose={close} width={620} buttons={buttons}>
      {error && (
        <div className="mb-[7px] flex gap-[7px]" style={{ color: "var(--protected)" }}>
          <Glyph g={G.error} size={14} />
          <span>{error}</span>
        </div>
      )}

      {step === "intro" && (
        <div className="flex flex-col gap-[7px]">
          <p>
            Sift notes what's on this PC, you install an app, then Sift records what the install added: folders, shortcuts, registry entries, services and
            scheduled tasks.
          </p>
          <p style={{ color: "var(--text-2)" }}>
            When you later uninstall the app, Sift can find everything its uninstaller leaves behind, not just what it can guess from the app's name.
            Sift only reads while it takes notes; nothing is changed.
          </p>
        </div>
      )}

      {step === "noting" && <ProgressBar label="Noting what's on this PC" />}

      {step === "waiting" && (
        <div className="flex gap-[11px]">
          <Glyph g={G.play} size={28} style={{ color: "var(--accent)" }} />
          <div className="flex flex-col gap-[7px]">
            <p>Now install the app: run its installer as usual and follow its steps. When it has finished, click Done installing.</p>
            <p style={{ color: "var(--text-2)" }}>
              Leave other installs and updates for later: anything they add meanwhile would be recorded too.
            </p>
          </div>
        </div>
      )}

      {step === "comparing" && <ProgressBar label="Comparing with the notes" />}

      {step === "done" && result && <TrackSummary result={result} />}
    </Dialog>
  );
}

function TrackSummary({ result }: { result: TrackResult }) {
  if (!result.saved)
    return (
      <div className="flex flex-col gap-[7px]">
        <p>No new app appeared in Installed Apps, so nothing was recorded.</p>
        <p style={{ color: "var(--text-2)" }}>
          If the installer updated an app that was already installed, or is still running, there's nothing new to record yet. Store apps aren't tracked:
          Windows removes them with their data.
        </p>
      </div>
    );
  const names = result.apps.map((a) => a.name).join(", ");
  return (
    <div className="flex flex-col gap-[9px]">
      <div className="flex gap-[11px]">
        <Glyph g={G.completed} size={28} style={{ color: "var(--safe)" }} />
        <div>
          <div>
            Recorded the install of {names}: {result.items.length === 1 ? "1 thing" : `${formatCount(result.items.length)} things`} added.
          </div>
          <div style={{ color: "var(--text-2)" }}>When you uninstall it, Sift's leftover search also offers what's still there from this list.</div>
        </div>
      </div>
      {result.items.length > 0 && (
        <div className="max-h-[300px] overflow-y-auto border" style={{ borderColor: "var(--line)" }}>
          {GROUPS.map((group) => {
            const items = result.items.filter((i) => group.kinds.includes(i.kind));
            if (items.length === 0) return null;
            return (
              <div key={group.title}>
                <div className="flex items-center gap-[7px] px-[7px] py-[5px]" style={{ background: "var(--chrome)", borderBottom: "1px solid var(--line)", fontWeight: 600 }}>
                  <Glyph g={group.g} size={14} style={{ color: "var(--text-2)" }} />
                  {group.title}
                  <span style={{ color: "var(--text-2)", fontWeight: 400 }}>{formatCount(items.length)}</span>
                </div>
                {items.map((i) => (
                  <div key={i.location} className="selectable truncate px-[7px] py-[3px]" style={{ borderBottom: "1px solid var(--line)" }} title={i.location}>
                    {i.location}
                  </div>
                ))}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
