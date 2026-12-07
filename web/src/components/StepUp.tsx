// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useEffect, useState, type ReactNode } from "react";
import { Link } from "react-router-dom";
import { KeyRound, Loader2, ShieldAlert } from "lucide-react";
import {
  apiGet,
  apiSend,
  errorMessage,
  setStepUpHandler,
  type StepUpLevel,
} from "../lib/api";
import { ceremonyMessage, provePasskey } from "../lib/webauthn";
import { useMe } from "../lib/me";

/** Mirrors `StatusView` in crates/core-api/src/mfa.rs. */
export interface MfaStatus {
  credentials: {
    id: string;
    name: string;
    created_at: string;
    last_used_at: string | null;
  }[];
  totp: boolean;
  required: boolean;
  is_superadmin: boolean;
  fresh_until: string | null;
  fresh_method: "webauthn" | "totp" | null;
  passkeys_available: boolean;
  locked: boolean;
}

/** Tells the reminder banner to look again. */
export const MFA_CHANGED = "sovrel:mfa-changed";

interface Request {
  level: StepUpLevel;
  action: string;
  resolve: (ok: boolean) => void;
}

/** Answers `step_up_required` from any API call with a "confirm it's you" dialog. */
export function StepUpProvider({ children }: { children: ReactNode }) {
  const [request, setRequest] = useState<Request | null>(null);
  useEffect(() => {
    setStepUpHandler(
      (level, action) =>
        new Promise<boolean>((resolve) =>
          setRequest({ level, action, resolve }),
        ),
    );
    return () => setStepUpHandler(null);
  }, []);
  const done = (ok: boolean) => {
    request?.resolve(ok);
    setRequest(null);
  };
  return (
    <>
      {children}
      {request && (
        <StepUpDialog
          level={request.level}
          action={request.action}
          onDone={done}
        />
      )}
    </>
  );
}

function StepUpDialog({
  level,
  action,
  onDone,
}: {
  level: StepUpLevel;
  action: string;
  onDone: (ok: boolean) => void;
}) {
  const [status, setStatus] = useState<MfaStatus | null>(null);
  const [code, setCode] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    apiGet<MfaStatus>("/api/v1/me/mfa")
      .then(setStatus)
      .catch((e) => setError(errorMessage(e)));
  }, []);

  const run = async (f: () => Promise<unknown>, passkey: boolean) => {
    setBusy(true);
    setError(null);
    try {
      await f();
      onDone(true);
    } catch (e) {
      setError(passkey ? ceremonyMessage(e) : errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const hasKey = (status?.credentials.length ?? 0) > 0;
  const codeOk = level === "any" && status?.totp;

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4"
      role="dialog"
      aria-modal="true"
      aria-labelledby="stepup-title"
    >
      <div className="w-full max-w-sm space-y-4 rounded-2xl border border-line bg-surface p-5 shadow-xl">
        <div className="flex items-start gap-3">
          <ShieldAlert className="mt-0.5 h-5 w-5 text-amber-300" />
          <div>
            <h2
              id="stepup-title"
              className="text-base font-semibold text-slate-100"
            >
              Confirm it's you
            </h2>
            <p className="mt-1 text-xs text-slate-400">
              {level === "webauthn"
                ? "This change needs your passkey or security key."
                : "This change needs your passkey, security key or authenticator code."}{" "}
              It stays confirmed for 5 minutes.
              {action && (
                <span className="block pt-1 font-mono text-[11px] text-slate-500">
                  {action}
                </span>
              )}
            </p>
          </div>
        </div>
        {!status && !error && (
          <Loader2 className="mx-auto h-5 w-5 animate-spin text-slate-500" />
        )}
        {status && hasKey && (
          <button
            className="flex w-full items-center justify-center gap-2 rounded-lg bg-accent/15 px-3 py-2 text-sm font-semibold text-accent hover:bg-accent/25 disabled:opacity-50"
            disabled={busy || status.locked}
            onClick={() => run(() => provePasskey(action), true)}
            autoFocus
          >
            <KeyRound className="h-4 w-4" /> Use passkey or security key
          </button>
        )}
        {status && codeOk && (
          <form
            className="flex gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              run(
                () =>
                  apiSend("POST", "/api/v1/me/mfa/verify/totp", {
                    code,
                    action,
                  }),
                false,
              );
            }}
          >
            <input
              className="min-w-0 flex-1 rounded-lg border border-line bg-canvas px-3 py-1.5 text-center font-mono text-sm tracking-widest text-slate-100 focus:border-accent focus:outline-none"
              placeholder="123456"
              inputMode="numeric"
              autoComplete="one-time-code"
              maxLength={7}
              value={code}
              onChange={(e) => setCode(e.target.value)}
              autoFocus={!hasKey}
              aria-label="Authenticator code"
            />
            <button
              className="rounded-lg border border-line px-3 py-1.5 text-xs text-slate-200 hover:border-accent disabled:opacity-50"
              disabled={busy || status.locked || code.trim().length < 6}
            >
              Confirm
            </button>
          </form>
        )}
        {status && !hasKey && !codeOk && (
          <p className="text-xs text-slate-300">
            {level === "webauthn"
              ? "Add a passkey or security key"
              : "Add a passkey or an authenticator app"}{" "}
            on the{" "}
            <Link
              to="/security"
              className="text-accent hover:underline"
              onClick={() => onDone(false)}
            >
              Security
            </Link>{" "}
            page first.
          </p>
        )}
        {status?.locked && (
          <p className="text-xs text-red-300">
            Too many wrong tries. Wait 15 minutes.
          </p>
        )}
        {error && <p className="text-xs text-red-300">{error}</p>}
        <div className="flex justify-end">
          <button
            className="text-xs text-slate-400 hover:text-slate-200"
            onClick={() => onDone(false)}
          >
            Cancel
          </button>
        </div>
      </div>
    </div>
  );
}

/** Reminds superadmins without a second factor; admin actions will need one. */
export function MfaNag() {
  const { state } = useMe();
  const superadmin = state.status === "ready" && state.me.is_superadmin;
  const [status, setStatus] = useState<MfaStatus | null>(null);
  useEffect(() => {
    if (!superadmin) return;
    const load = () =>
      apiGet<MfaStatus>("/api/v1/me/mfa")
        .then(setStatus)
        .catch(() => {});
    load();
    window.addEventListener(MFA_CHANGED, load);
    return () => window.removeEventListener(MFA_CHANGED, load);
  }, [superadmin]);
  if (!status || status.credentials.length > 0) return null;
  return (
    <div className="mb-4 flex flex-wrap items-center gap-2 rounded-xl border border-amber-500/30 bg-amber-500/10 px-4 py-2 text-xs text-amber-200">
      <ShieldAlert className="h-4 w-4" />
      <span className="flex-1">
        {status.required
          ? "Admin actions need a passkey or security key, and your account has none."
          : "Add a passkey or security key. Admin actions will soon require one."}
      </span>
      <Link
        to="/security"
        className="font-semibold text-amber-100 hover:underline"
      >
        Set it up
      </Link>
    </div>
  );
}
