// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useEffect, useState } from "react";
import { ShieldCheck } from "lucide-react";
import { apiGet, apiSend, errorMessage } from "../lib/api";

interface Scope {
  scope: string;
  label: string;
  description: string;
}
interface Consent {
  client_name: string;
  redirect_host: string;
  scopes: Scope[];
  esi_categories: { key: string; label: string; description: string }[];
  needs_consent: boolean;
}

/** The screen a pilot sees before another app receives their Sovrel sign-in. */
export function OidcConsent() {
  const txn = new URLSearchParams(window.location.search).get("txn") ?? "";
  const [view, setView] = useState<Consent | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (!txn) {
      setError("This sign-in link is missing its request.");
      return;
    }
    apiGet<Consent>(`/api/v1/oauth/consent?txn=${encodeURIComponent(txn)}`)
      .then(setView)
      .catch((e) => setError(errorMessage(e)));
  }, [txn]);

  const decide = async (approve: boolean) => {
    setBusy(true);
    setError(null);
    try {
      const res = await apiSend<{ redirect: string }>("POST", "/api/v1/oauth/consent", { txn, approve });
      if (res?.redirect) window.location.assign(res.redirect);
    } catch (e) {
      setError(errorMessage(e));
      setBusy(false);
    }
  };

  useEffect(() => {
    if (view && !view.needs_consent && !busy && !error) void decide(true);
    // Continuing an existing grant should not wait on a click.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [view]);

  return (
    <div className="mx-auto max-w-lg">
      <section className="nx-rise rounded-2xl border border-line bg-surface">
        <header className="flex items-start gap-3 border-b border-line px-6 py-5">
          <span className="grid h-10 w-10 shrink-0 place-items-center rounded-xl bg-accent/12 text-accent">
            <ShieldCheck className="h-5 w-5" />
          </span>
          <div>
            <h1 className="text-base font-bold text-slate-100">
              {view ? `Allow ${view.client_name}?` : "Sign in with Sovrel"}
            </h1>
            <p className="mt-0.5 text-xs text-slate-400">
              {view
                ? view.esi_categories.length === 0
                  ? `You will be sent back to ${view.redirect_host}. Sovrel does not give this app your EVE token.`
                  : `You will be sent back to ${view.redirect_host}.`
                : "Checking this sign-in request."}
            </p>
          </div>
        </header>
        <div className="space-y-3 px-6 py-5">
          {error && <p className="text-sm text-red-300">{error}</p>}
          {!view && !error && <p className="text-xs text-slate-500">Loading…</p>}
          {view?.needs_consent &&
            view.scopes.map((s) => (
              <div key={s.scope} className="rounded-xl border border-line px-3.5 py-2.5">
                <div className="text-sm font-semibold text-slate-100">{s.label}</div>
                <p className="text-xs text-slate-400">{s.description}</p>
              </div>
            ))}
          {view?.needs_consent && view.esi_categories.length > 0 && (
            <div className="rounded-xl border border-warn/40 bg-warn/5 px-3.5 py-2.5">
              <div className="text-sm font-semibold text-slate-100">Borrow EVE access</div>
              <p className="text-xs text-slate-400">
                The app may ask Sovrel for short-lived EVE access for your characters, limited to:
              </p>
              <ul className="mt-1.5 space-y-1">
                {view.esi_categories.map((c) => (
                  <li key={c.key} className="text-xs text-slate-300">
                    <span className="font-semibold text-slate-100">{c.label}</span>: {c.description}
                  </li>
                ))}
              </ul>
              <p className="mt-1.5 text-xs text-slate-500">
                Only categories a character shares are lent, never your EVE sign-in itself. Switch a category off on
                Characters, or revoke the app on Connected Services, and it stops.
              </p>
            </div>
          )}
          {view && !view.needs_consent && !error && (
            <p className="text-sm text-slate-300">You've already allowed this. Sending you back…</p>
          )}
        </div>
        {view?.needs_consent && (
          <footer className="flex justify-end gap-2 border-t border-line px-6 py-4">
            <button
              type="button"
              disabled={busy}
              onClick={() => void decide(false)}
              className="rounded-md border border-line px-3 py-1.5 text-xs text-slate-200 hover:border-slate-600 disabled:opacity-40"
            >
              Deny
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={() => void decide(true)}
              className="rounded-md bg-accent px-3.5 py-1.5 text-xs font-semibold text-canvas hover:brightness-110 disabled:opacity-40"
            >
              Allow
            </button>
          </footer>
        )}
      </section>
    </div>
  );
}
