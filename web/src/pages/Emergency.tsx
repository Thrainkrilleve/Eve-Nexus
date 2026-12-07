// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useCallback, useEffect, useState } from "react";
import { AlertTriangle, Loader2 } from "lucide-react";
import { apiGet, apiSend, errorMessage } from "../lib/api";

interface Job {
  id: string;
  total: number;
  done: number;
  failed: number;
  status: string;
}
interface Status {
  maintenance: boolean;
  mass_phrase: string;
  account_phrase: string;
  job: Job | null;
}

interface PilotHit {
  character_name: string;
  account_id: string;
  main_name: string;
}

interface Report {
  job_id: string;
  characters: number;
  wiped: number;
  sessions: number;
  oidc_access: number;
  oidc_refresh: number;
  maintenance: boolean;
  status: string;
}

const input = "w-full rounded-lg border border-line bg-canvas px-3 py-2 text-sm text-slate-200 placeholder:text-slate-500";
const btn = "inline-flex items-center gap-1.5 rounded-lg border border-red-500/40 px-3 py-1.5 text-xs text-red-200 hover:bg-red-500/10 disabled:opacity-50";

function ReportView({ report, job }: { report: Report; job: Job | null }) {
  const progress = job && job.id === report.job_id ? job : null;
  return (
    <div className="rounded-md border border-line bg-canvas px-3 py-2 text-xs text-slate-300">
      <p>
        Local kill is done: {report.wiped} ciphertext wiped, {report.sessions} sessions ended, {report.oidc_access} OIDC access tokens and {report.oidc_refresh} refresh tokens revoked. Maintenance: {report.maintenance ? "on" : "off"}.
      </p>
      <p className="mt-2">
        CCP revoke {progress ? `${progress.done} of ${progress.total}, ${progress.failed} failed (${progress.status})` : report.status}. A failed revoke cannot be retried. Reset the EVE application secret if any fail, and during a real incident do that anyway.
      </p>
    </div>
  );
}

/** Admin → Emergency. Superadmin by default (`admin.emergency.revoke`). */
export function Emergency() {
  const [status, setStatus] = useState<Status | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [massPhrase, setMassPhrase] = useState("");
  const [maintenance, setMaintenance] = useState(false);
  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<PilotHit[]>([]);
  const [picked, setPicked] = useState<PilotHit | null>(null);
  const [accountPhrase, setAccountPhrase] = useState("");
  const [maintPhrase, setMaintPhrase] = useState("");
  const [report, setReport] = useState<Report | null>(null);

  const load = useCallback(() => {
    apiGet<Status>("/api/v1/admin/emergency")
      .then(setStatus)
      .catch((e) => setError(errorMessage(e)));
  }, []);
  useEffect(() => {
    load();
    const timer = setInterval(load, status?.job?.status === "running" ? 2000 : 15000);
    return () => clearInterval(timer);
  }, [load, status?.job?.status]);

  const run = async (fn: () => Promise<Report | null>) => {
    setBusy(true);
    setError(null);
    try {
      const r = await fn();
      if (r) setReport(r);
      setMassPhrase("");
      setAccountPhrase("");
      setPicked(null);
      setQuery("");
      setHits([]);
      setMaintPhrase("");
      load();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  if (!status)
    return error ? (
      <div className="mx-auto max-w-3xl rounded-2xl border border-line bg-surface p-6 text-sm text-slate-300">{error}</div>
    ) : (
      <div className="grid place-items-center py-20 text-slate-500">
        <Loader2 className="h-5 w-5 animate-spin" />
      </div>
    );

  return (
    <div className="mx-auto max-w-3xl space-y-4">
      <header>
        <h1 className="text-xl font-bold text-slate-100">Emergency revoke</h1>
        <p className="text-xs text-slate-400">
          Wipes every stored ESI refresh token, ends every Sovrel session, and revokes every OIDC token, then tells CCP from memory. This page returns as soon as that local wipe commits. A failed CCP revoke cannot be retried. Reset the EVE application secret if any fail, and during a real incident do that anyway.
        </p>
      </header>

      {error && <p className="rounded-md border border-red-500/30 bg-red-500/10 px-3 py-2 text-xs text-red-200">{error}</p>}
      {status.maintenance && (
        <p className="rounded-md border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-xs text-amber-100">Maintenance mode is on. Pilots cannot use Sovrel until it is turned off.</p>
      )}
      {report && <ReportView report={report} job={status.job} />}

      <section className="space-y-3 rounded-2xl border border-red-500/30 bg-surface p-5">
        <h2 className="flex items-center gap-2 text-sm font-semibold text-red-200">
          <AlertTriangle className="h-4 w-4" /> Every pilot
        </h2>
        <p className="text-xs text-slate-400">
          Type <code className="text-slate-200">{status.mass_phrase}</code>. This cannot be undone. Pilots sign in with EVE again afterwards, which creates new grants.
        </p>
        <label className="flex items-center gap-2 text-xs text-slate-300">
          <input type="checkbox" checked={maintenance} onChange={(e) => setMaintenance(e.target.checked)} />
          Leave maintenance mode on after CCP finishes. It stays on while the revoke is running either way, so a new sign-in cannot mint a token the wipe already missed.
        </label>
        <input className={input} value={massPhrase} onChange={(e) => setMassPhrase(e.target.value)} autoComplete="off" spellCheck={false} placeholder={status.mass_phrase} />
        <button
          className={btn}
          disabled={busy || massPhrase.trim() !== status.mass_phrase}
          onClick={() =>
            void run(async () => {
              const r = await apiSend<Report>("POST", "/api/v1/admin/emergency", { confirm: massPhrase.trim(), maintenance });
              return r;
            })
          }
        >
          {busy && <Loader2 className="h-3.5 w-3.5 animate-spin" />} Revoke every ESI grant
        </button>
      </section>

      <section className="space-y-3 rounded-2xl border border-line bg-surface p-5">
        <h2 className="text-sm font-semibold text-slate-100">One pilot</h2>
        <p className="text-xs text-slate-400">
          Search by character name. The name and main are shown before the confirmation is accepted. The server checks the account id again when the revoke runs. Type <code className="text-slate-200">{status.account_phrase}</code>.
        </p>
        <input
          className={input}
          value={query}
          onChange={(e) => {
            const value = e.target.value;
            setQuery(value);
            setPicked(null);
            setAccountPhrase("");
            if (value.trim().length < 2) {
              setHits([]);
              return;
            }
            apiGet<PilotHit[]>(`/api/v1/admin/emergency/pilots?q=${encodeURIComponent(value.trim())}`)
              .then(setHits)
              .catch((err) => setError(errorMessage(err)));
          }}
          autoComplete="off"
          spellCheck={false}
          placeholder="Character name"
        />
        {hits.length > 0 && !picked && (
          <ul className="max-h-48 overflow-y-auto rounded-lg border border-line">
            {hits.map((hit) => (
              <li key={`${hit.account_id}-${hit.character_name}`}>
                <button
                  type="button"
                  className="block w-full px-3 py-2 text-left text-sm text-slate-200 hover:bg-slate-800"
                  onClick={() => {
                    setPicked(hit);
                    setHits([]);
                    setAccountPhrase("");
                  }}
                >
                  {hit.character_name}
                  <span className="ml-2 text-xs text-slate-500">main {hit.main_name}</span>
                </button>
              </li>
            ))}
          </ul>
        )}
        {picked && (
          <p className="rounded-md border border-line bg-canvas px-3 py-2 text-sm text-slate-200">
            {picked.character_name}
            <span className="ml-2 text-xs text-slate-400">main {picked.main_name}</span>
          </p>
        )}
        <input className={input} value={accountPhrase} onChange={(e) => setAccountPhrase(e.target.value)} autoComplete="off" spellCheck={false} placeholder={status.account_phrase} disabled={!picked} />
        <button
          className={btn}
          disabled={busy || !picked || accountPhrase.trim() !== status.account_phrase}
          onClick={() =>
            void run(async () => {
              if (!picked) return null;
              const r = await apiSend<Report>("POST", `/api/v1/admin/users/${picked.account_id}/revoke-esi`, {
                confirm: accountPhrase.trim(),
              });
              return r;
            })
          }
        >
          Revoke this pilot's ESI grants
        </button>
      </section>

      <section className="space-y-3 rounded-2xl border border-line bg-surface p-5">
        <h2 className="text-sm font-semibold text-slate-100">Maintenance mode</h2>
        <p className="text-xs text-slate-400">
          While it is on, pilots get 503. Health and this page stay up. Only a superadmin, or someone with permission to run this page, can finish signing in. Type <code>ENABLE MAINTENANCE</code> or <code>DISABLE MAINTENANCE</code>.
        </p>
        <input className={input} value={maintPhrase} onChange={(e) => setMaintPhrase(e.target.value)} autoComplete="off" spellCheck={false} placeholder={status.maintenance ? "DISABLE MAINTENANCE" : "ENABLE MAINTENANCE"} />
        <button
          className={btn}
          disabled={busy || (maintPhrase.trim() !== "ENABLE MAINTENANCE" && maintPhrase.trim() !== "DISABLE MAINTENANCE")}
          onClick={() =>
            void run(async () => {
              const enabled = maintPhrase.trim() === "ENABLE MAINTENANCE";
              await apiSend("PUT", "/api/v1/admin/emergency/maintenance", { enabled, confirm: maintPhrase.trim() });
              return null;
            })
          }
        >
          {status.maintenance ? "Update maintenance mode" : "Turn maintenance mode on or off"}
        </button>
      </section>
    </div>
  );
}
