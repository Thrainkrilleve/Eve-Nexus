// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useEffect, useState } from "react";
import { useNavigate, useSearchParams } from "react-router-dom";
import { ChevronLeft, ChevronRight, Loader2, X } from "lucide-react";
import { apiGet, errorMessage } from "../lib/api";
import { AuditList, actionText, type AuditEntry } from "../components/AuditList";
import { ListSearch } from "../components/Pager";

interface AuditPage {
  entries: AuditEntry[];
  page: number;
  has_more: boolean;
  actions: string[];
}

/** Admin → Audit log. Filters live in the address, so a filtered view can be shared. */
export function AuditLog() {
  const [params, setParams] = useSearchParams();
  const navigate = useNavigate();
  const [data, setData] = useState<AuditPage | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [q, setQ] = useState(params.get("q") ?? "");

  const set = (key: string, value: string | null) => {
    const next = new URLSearchParams(params);
    if (value) next.set(key, value);
    else next.delete(key);
    if (key !== "page") next.delete("page");
    setParams(next, { replace: true });
  };

  // Typing searches after a short pause.
  useEffect(() => {
    const t = setTimeout(() => {
      if ((params.get("q") ?? "") !== q) set("q", q.trim() || null);
    }, 350);
    return () => clearTimeout(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [q]);

  const query = params.toString();
  useEffect(() => {
    setData(null);
    setError(null);
    apiGet<AuditPage>(`/api/v1/admin/audit?${query}`)
      .then(setData)
      .catch((e) => setError(errorMessage(e)));
  }, [query]);

  const page = Number(params.get("page") ?? 0);
  const prefixes = [...new Set((data?.actions ?? []).map((a) => a.split(".")[0] + "."))];
  const account = params.get("account");
  const actor = params.get("actor");

  return (
    <div className="mx-auto max-w-6xl space-y-4">
      <header>
        <h1 className="text-xl font-bold text-slate-100">Audit log</h1>
        <p className="text-xs text-slate-400">Everything Sovrel and its admins changed, and every leader view of a pilot's data. Entries can't be edited or deleted.</p>
      </header>

      <section className="flex flex-wrap items-center gap-2 rounded-2xl border border-line bg-surface p-3">
        <ListSearch value={q} onChange={setQ} placeholder="Search IDs and details" />
        <select
          value={params.get("action") ?? ""}
          onChange={(e) => set("action", e.target.value || null)}
          className="rounded-lg border border-line bg-canvas px-3 py-1.5 text-sm text-slate-200"
          aria-label="Action"
        >
          <option value="">Every action</option>
          {prefixes.map((p) => (
            <option key={p} value={p}>
              All {p.slice(0, -1)} actions
            </option>
          ))}
          {(data?.actions ?? []).map((a) => (
            <option key={a} value={a}>
              {actionText(a)}
            </option>
          ))}
        </select>
        <label className="flex items-center gap-1.5 text-xs text-slate-400">
          From
          <input
            type="date"
            value={params.get("since")?.slice(0, 10) ?? ""}
            onChange={(e) => set("since", e.target.value ? `${e.target.value}T00:00:00Z` : null)}
            className="rounded-lg border border-line bg-canvas px-2 py-1 text-sm text-slate-200"
          />
        </label>
        <label className="flex items-center gap-1.5 text-xs text-slate-400">
          Until
          <input
            type="date"
            value={params.get("until") ? new Date(new Date(params.get("until")!).getTime() - 864e5).toISOString().slice(0, 10) : ""}
            onChange={(e) => set("until", e.target.value ? new Date(new Date(`${e.target.value}T00:00:00Z`).getTime() + 864e5).toISOString() : null)}
            className="rounded-lg border border-line bg-canvas px-2 py-1 text-sm text-slate-200"
          />
        </label>
        {(account || actor) && (
          <span className="inline-flex items-center gap-1 rounded-full bg-accent/15 px-2.5 py-1 text-xs text-accent">
            {account ? "About one account" : "By one account"}
            <button onClick={() => (account ? set("account", null) : set("actor", null))} aria-label="Clear account filter">
              <X className="h-3 w-3" />
            </button>
          </span>
        )}
      </section>

      {error && <p className="rounded-md border border-red-500/30 bg-red-500/10 px-3 py-2 text-xs text-red-200">{error}</p>}
      {!data && !error && (
        <div className="grid place-items-center py-16 text-slate-500">
          <Loader2 className="h-5 w-5 animate-spin" />
        </div>
      )}
      {data && (
        <>
          <AuditList entries={data.entries} onAccount={(id) => navigate(`/admin/users/${id}`)} empty="No entries match." />
          <nav className="flex items-center justify-end gap-2 text-xs text-slate-400" aria-label="Pages">
            <button
              onClick={() => set("page", page > 1 ? String(page - 1) : null)}
              disabled={page === 0}
              className="rounded-md p-1.5 hover:bg-raised hover:text-slate-100 disabled:opacity-30"
              aria-label="Newer entries"
            >
              <ChevronLeft className="h-4 w-4" />
            </button>
            <span className="font-mono-tabular">Page {page + 1}</span>
            <button
              onClick={() => set("page", String(page + 1))}
              disabled={!data.has_more}
              className="rounded-md p-1.5 hover:bg-raised hover:text-slate-100 disabled:opacity-30"
              aria-label="Older entries"
            >
              <ChevronRight className="h-4 w-4" />
            </button>
          </nav>
        </>
      )}
    </div>
  );
}
