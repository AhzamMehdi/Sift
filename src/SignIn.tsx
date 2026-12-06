// Optional "Sign in to VORP" dialog (File menu). WinBS works without an account; signing
// in only links it to VORP. Password sign-in with the 2FA step, or a one-time code sent by
// email. All requests go through Rust.

import { useState, type FormEvent, type ReactNode } from "react";
import { api, errorMessage } from "./lib/api";
import { setState, signedIn } from "./lib/store";
import type { SignInOutcome } from "./lib/types";
import { AppLogo, InfoBar, ProgressBar } from "./win/Controls";

type Step = { kind: "password" } | { kind: "2fa"; pendingToken: string } | { kind: "email" } | { kind: "code" };

function Row({ label, children }: { label: string; children: ReactNode }) {
  return (
    <label className="grid grid-cols-[88px_1fr] items-center gap-[7px]">
      <span>{label}</span>
      {children}
    </label>
  );
}

const close = () => setState({ dialog: null });

export function SignInDialog() {
  const [step, setStep] = useState<Step>({ kind: "password" });
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [code, setCode] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [info, setInfo] = useState<string | null>(null);

  const go = (next: Step) => {
    setStep(next);
    setCode("");
    setError(null);
    setInfo(null);
  };

  const run = async (work: () => Promise<SignInOutcome | void>) => {
    setBusy(true);
    setError(null);
    try {
      const outcome = await work();
      if (outcome?.status === "signedIn") await signedIn(outcome.user);
      else if (outcome?.status === "needs2fa") go({ kind: "2fa", pendingToken: outcome.pendingToken });
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (busy) return;
    if (step.kind === "password") void run(() => api.vorpSignIn(email, password));
    else if (step.kind === "2fa") void run(() => api.vorpVerify2fa(step.pendingToken, code));
    else if (step.kind === "email")
      void run(async () => {
        await api.vorpRequestCode(email);
        go({ kind: "code" });
        setInfo(`We sent a code to ${email.trim()}. It may take a minute to arrive.`);
      });
    else void run(() => api.vorpVerifyCode(email, code));
  };

  const title = step.kind === "2fa" ? "Two-step verification" : step.kind === "code" ? "Enter your code" : "Sign in to VORP";
  const action = step.kind === "email" ? "Send code" : step.kind === "password" ? "Sign in" : "Verify";

  return (
    <div className="dialog-layer" onKeyDown={(e) => e.key === "Escape" && !busy && close()}>
      <form className="dialog" role="dialog" aria-modal="true" style={{ width: 400 }} onSubmit={submit} aria-label={title}>
        <div className="dialog-title">
          <span>{title}</span>
        </div>
        <div className="dialog-body flex flex-col gap-[11px]">
          <div className="flex gap-[11px]">
            <AppLogo size={48} className="shrink-0" />
            <div style={{ color: "var(--text-2)" }}>
              {step.kind === "2fa"
                ? "Enter the 6-digit code from your authenticator app, or one of your backup codes."
                : step.kind === "code"
                  ? info
                  : "Optional. Link WinBS to your VORP account. Your scans stay on this PC; WinBS only tells VORP how much it has scanned."}
            </div>
          </div>

          {(step.kind === "password" || step.kind === "email") && (
            <Row label="Email">
              <input className="field" type="email" autoComplete="username" autoFocus value={email} onChange={(e) => setEmail(e.target.value)} disabled={busy} />
            </Row>
          )}
          {step.kind === "password" && (
            <Row label="Password">
              <input className="field" type="password" autoComplete="current-password" value={password} onChange={(e) => setPassword(e.target.value)} disabled={busy} />
            </Row>
          )}
          {(step.kind === "2fa" || step.kind === "code") && (
            <Row label="Code">
              <input className="field" inputMode="numeric" autoComplete="one-time-code" autoFocus value={code} onChange={(e) => setCode(e.target.value)} disabled={busy} />
            </Row>
          )}

          {error && <InfoBar>{error}</InfoBar>}
          {busy && <ProgressBar label="Signing in" />}

          <div className="flex flex-col items-start gap-[3px]">
            {step.kind === "password" && (
              <button type="button" className="link" onClick={() => go({ kind: "email" })} disabled={busy}>
                Email me a sign-in code instead
              </button>
            )}
            {step.kind !== "password" && (
              <button type="button" className="link" onClick={() => go({ kind: "password" })} disabled={busy}>
                Sign in with a password instead
              </button>
            )}
            {(step.kind === "password" || step.kind === "email") && (
              <button type="button" className="link" onClick={() => void api.vorpOpenSite().catch(() => undefined)}>
                No VORP account? Get VORP free at vorpit.com
              </button>
            )}
          </div>
        </div>
        <div className="dialog-buttons">
          <button type="submit" className="btn default" disabled={busy}>
            {action}
          </button>
          <button type="button" className="btn" onClick={close} disabled={busy}>
            Cancel
          </button>
        </div>
      </form>
    </div>
  );
}
