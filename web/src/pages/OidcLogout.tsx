// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useEffect, useState } from "react";
import { apiGet, apiSend, errorMessage } from "../lib/api";

interface LogoutView {
  client_name: string | null;
  redirect_host: string | null;
}

/** Confirm step for an app's sign-out request. A cross-site GET cannot finish it. */
export function OidcLogout() {
  const txn = new URLSearchParams(window.location.search).get("txn") ?? "";
  const [view, setView] = useState<LogoutView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (!txn) {
      setError("This sign-out link is missing its request.");
      return;
    }
    apiGet<LogoutView>(`/api/v1/oauth/logout?txn=${encodeURIComponent(txn)}`)
      .then(setView)
      .catch((e) => setError(errorMessage(e)));
  }, [txn]);

  const confirm = async () => {
    setBusy(true);
    setError(null);
    try {
      const res = await apiSend<{ redirect: string }>("POST", "/api/v1/oauth/logout", { txn });
      if (res?.redirect) window.location.assign(res.redirect);
    } catch (e) {
      setError(errorMessage(e));
      setBusy(false);
    }
  };

  return (
    <div className="mx-auto max-w-lg">
      <section className="rounded-2xl border border-line bg-surface p-6">
        <h1 className="text-base font-bold text-slate-100">Sign out of Sovrel?</h1>
        <p className="mt-1 text-sm text-slate-400">
          {view?.client_name
            ? `${view.client_name} asked to end your Sovrel session${view.redirect_host ? `, then send you back to ${view.redirect_host}` : ""}.`
            : "This ends your Sovrel session on this browser."}
        </p>
        {error && <p className="mt-3 text-sm text-red-300">{error}</p>}
        <div className="mt-5 flex justify-end gap-2">
          <a href="/" className="rounded-md border border-line px-3 py-1.5 text-xs text-slate-200 hover:border-slate-600">
            Stay signed in
          </a>
          <button
            type="button"
            disabled={busy || !view}
            onClick={() => void confirm()}
            className="rounded-md bg-accent px-3.5 py-1.5 text-xs font-semibold text-canvas hover:brightness-110 disabled:opacity-40"
          >
            Sign out
          </button>
        </div>
      </section>
    </div>
  );
}
