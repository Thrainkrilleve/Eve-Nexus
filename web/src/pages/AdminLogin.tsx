// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useState, type FormEvent } from "react";
import { KeyRound, Loader2 } from "lucide-react";
import { errorMessage } from "../lib/api";

const input =
  "w-full rounded-lg border border-line bg-canvas px-3 py-2 text-sm text-slate-100 placeholder:text-slate-500 focus:border-accent focus:outline-none";

/**
 * Sign-in for the local admin account (docs/design/admin-mfa.md): for when EVE sign-in is
 * down or no EVE superadmin can sign in. The account is made with `core-api admin init`.
 */
export function AdminLogin() {
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [code, setCode] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      const res = await fetch("/api/v1/local-admin/login", {
        method: "POST",
        credentials: "same-origin",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ username: username.trim().toLowerCase(), password, code }),
      });
      if (!res.ok) {
        const text = (await res.text().catch(() => "")).trim();
        throw new Error(text && text.length < 300 ? text : `Server returned ${res.status}`);
      }
      const view = (await res.json()) as { recovery: boolean; recovery_codes_left: number };
      // A recovery-code sign-in has to add a new factor before anything else.
      window.location.assign(view.recovery ? "/security" : "/admin/health");
    } catch (err) {
      setError(errorMessage(err));
      setBusy(false);
      setCode("");
    }
  };

  return (
    <div className="flex min-h-screen items-center justify-center bg-canvas p-6">
      <form onSubmit={(e) => void submit(e)} className="w-full max-w-sm space-y-4 rounded-2xl border border-line bg-surface p-6">
        <header>
          <h1 className="flex items-center gap-2 text-base font-bold text-slate-100">
            <KeyRound className="h-4 w-4 text-accent" /> Local admin sign-in
          </h1>
          <p className="mt-1 text-xs text-slate-400">
            For when EVE sign-in is down. Pilots sign in with EVE Online on the{" "}
            <a href="/" className="text-accent hover:underline">
              main page
            </a>
            .
          </p>
        </header>
        <label className="block space-y-1 text-xs text-slate-300">
          <span>Username</span>
          <input
            className={input}
            autoComplete="username"
            autoCapitalize="none"
            spellCheck={false}
            required
            value={username}
            onChange={(e) => setUsername(e.target.value)}
          />
        </label>
        <label className="block space-y-1 text-xs text-slate-300">
          <span>Password</span>
          <input
            className={input}
            type="password"
            autoComplete="current-password"
            required
            value={password}
            onChange={(e) => setPassword(e.target.value)}
          />
        </label>
        <label className="block space-y-1 text-xs text-slate-300">
          <span>Authenticator code or recovery code</span>
          <input
            className={`${input} font-mono-tabular`}
            autoComplete="one-time-code"
            autoCapitalize="none"
            spellCheck={false}
            required
            value={code}
            onChange={(e) => setCode(e.target.value)}
          />
        </label>
        {error && <p className="text-xs text-red-300">{error}</p>}
        <button
          type="submit"
          disabled={busy}
          className="flex w-full items-center justify-center gap-2 rounded-lg bg-accent px-3 py-2 text-sm font-semibold text-canvas hover:brightness-110 disabled:opacity-50"
        >
          {busy && <Loader2 className="h-4 w-4 animate-spin" />} Sign in
        </button>
      </form>
    </div>
  );
}
