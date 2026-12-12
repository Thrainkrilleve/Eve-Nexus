// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useCallback, useEffect, useState } from "react";
import { AlertTriangle, ArrowUpCircle, CheckCircle2, RefreshCw } from "lucide-react";
import { apiGet, apiSend, errorMessage } from "../lib/api";
import { useMe } from "../lib/me";
import { CommandSheet, ItOperations } from "./ItOps";

/** Mirrors `AdminHealthResponse` in crates/core-api/src/api.rs. */
interface AdminHealth {
  status: "ok" | "degraded";
  database: string;
  public_url: string;
  eve_sso_callback: string;
  sde_release: string | null;
  affiliation_interval_minutes: number;
  affiliation_worst_case_minutes: number;
  edge_diagnostics: {
    peer_ip: string | null;
    resolved_client_ip: string | null;
    detected_proto: string;
    peer_is_trusted_proxy: boolean;
    cloudflare_ray_present: boolean;
    warnings: string[];
  };
  update: {
    enabled: boolean;
    current_version: string;
    latest: { version: string; url: string; checked_at: string } | null;
    update_available: boolean;
  };
  backup: {
    state: "none" | "ok" | "stale" | "failed";
    last_run_at: string | null;
    reason: string | null;
    last_ok_at: string | null;
    last_ok_file: string | null;
    last_ok_bytes: number | null;
    keep_days: number | null;
    hour_utc: number | null;
  };
}

type LoadState = { status: "loading" } | { status: "error"; message: string } | { status: "ready"; data: AdminHealth };

/** The IT page: GET /api/v1/admin/health and /api/v1/admin/it (admin.system.view). */
export function SystemHealth() {
  const [state, setState] = useState<LoadState>({ status: "loading" });
  // Bumped by Refresh so the IT overview loads again too.
  const [round, setRound] = useState(0);

  const load = useCallback(() => {
    setState({ status: "loading" });
    fetch("/api/v1/admin/health", { credentials: "same-origin" })
      .then(async (res) => {
        if (!res.ok) return setState({ status: "error", message: `Server returned ${res.status}` });
        setState({ status: "ready", data: (await res.json()) as AdminHealth });
      })
      .catch((e: unknown) => setState({ status: "error", message: e instanceof Error ? e.message : "Network error" }));
  }, []);

  useEffect(load, [load]);

  return (
    <div className="mx-auto max-w-4xl space-y-5">
      <div className="flex items-center justify-between">
        <div>
          <h1 className="text-xl font-bold text-slate-100">IT</h1>
          <p className="text-xs text-slate-400">How this server is doing: backups, background jobs, static data and the network edge.</p>
        </div>
        <button
          onClick={() => {
            load();
            setRound((r) => r + 1);
          }}
          className="flex items-center gap-1.5 rounded-md border border-line px-3 py-1.5 text-xs text-slate-200 hover:border-slate-600"
        >
          <RefreshCw className="h-3.5 w-3.5" /> Refresh
        </button>
      </div>

      {state.status === "loading" && <p className="text-xs text-slate-500">Checking…</p>}
      {state.status === "error" && <p className="text-xs text-red-300">Could not load health: {state.message}</p>}
      {state.status === "ready" && <HealthView data={state.data} />}
      <ItOperations key={round} onChanged={load} />
      <CommandSheet />
      <TelemetryCard />
    </div>
  );
}

function HealthView({ data }: { data: AdminHealth }) {
  const edge = data.edge_diagnostics;
  const update = data.update;
  return (
    <>
      {update.update_available && update.latest && (
        <p className="flex items-center gap-2 rounded-xl border border-sky-500/40 bg-sky-500/10 p-4 text-xs text-sky-200">
          <ArrowUpCircle className="h-4 w-4 shrink-0" />
          <span>
            Sovrel {update.latest.version} is available (this server runs {update.current_version}).{" "}
            <a href={update.latest.url} target="_blank" rel="noopener noreferrer" className="underline hover:text-sky-100">
              Release notes
            </a>
          </span>
        </p>
      )}

      {edge.warnings.length > 0 ? (
        <div className="space-y-2 rounded-xl border border-amber-500/40 bg-amber-500/10 p-4">
          {edge.warnings.map((w) => (
            <p key={w} className="flex gap-2 text-xs text-amber-200">
              <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" /> {w}
            </p>
          ))}
        </div>
      ) : (
        <p className="flex items-center gap-2 rounded-xl border border-emerald-500/30 bg-emerald-500/10 p-4 text-xs text-emerald-300">
          <CheckCircle2 className="h-4 w-4" /> No configuration warnings.
        </p>
      )}

      <Section title="Core">
        <Row label="Status" value={data.status} good={data.status === "ok"} />
        <Row label="Version" value={update.current_version} />
        <Row label="Latest release" value={latestText(update)} good={update.latest ? !update.update_available : undefined} />
        <Row label="Database" value={data.database} good={data.database === "connected"} />
        <Row label="EVE static data (SDE)" value={data.sde_release ?? "not imported yet"} good={data.sde_release !== null} />
        <Row label="Public URL" value={data.public_url} />
        <Row label="EVE SSO callback" value={data.eve_sso_callback} />
        <Row label="Corp / alliance re-check" value={`every ${data.affiliation_interval_minutes} min (AFFILIATION_INTERVAL_MINUTES)`} />
        <Row label="Leaving the corp removes access" value={`within ${data.affiliation_worst_case_minutes} min at most (CCP caches for 1 h)`} />
      </Section>

      <Section title="Database backups">
        <Row label="Last good backup" value={lastBackupText(data.backup)} good={data.backup.state === "none" ? undefined : data.backup.state === "ok"} />
        {data.backup.state === "failed" && (
          <Row label="Last run" value={`failed ${when(data.backup.last_run_at)}: ${data.backup.reason ?? "no reason given"}`} good={false} />
        )}
        <Row label="Schedule" value={scheduleText(data.backup)} />
      </Section>

      <Section title="Network edge (this request)">
        <Row label="Connecting peer" value={edge.peer_ip ?? "unknown"} />
        <Row label="Resolved client IP" value={edge.resolved_client_ip ?? "unknown"} />
        <Row label="Detected protocol" value={edge.detected_proto} />
        <Row label="Peer is a trusted proxy" value={edge.peer_is_trusted_proxy ? "yes" : "no"} />
        <Row label="Cloudflare (CF-Ray) seen" value={edge.cloudflare_ray_present ? "yes" : "no"} />
      </Section>
    </>
  );
}

function latestText(update: AdminHealth["update"]): string {
  if (!update.enabled) return "not checked (UPDATE_CHECK=off)";
  if (!update.latest) return "not checked yet";
  const checked = new Date(update.latest.checked_at).toLocaleString();
  return `${update.latest.version}${update.update_available ? " (update available)" : " (up to date)"}, checked ${checked}`;
}

function when(iso: string | null): string {
  return iso ? new Date(iso).toLocaleString() : "never";
}

function lastBackupText(b: AdminHealth["backup"]): string {
  if (b.state === "none") return "no backups reported (is the backup service running?)";
  if (!b.last_ok_at) return "none yet";
  const size = b.last_ok_bytes === null ? "" : `, ${(b.last_ok_bytes / 1048576).toFixed(1)} MB`;
  return `${when(b.last_ok_at)} (${b.last_ok_file ?? "?"}${size})`;
}

function scheduleText(b: AdminHealth["backup"]): string {
  if (b.hour_utc === null || b.keep_days === null) return "daily (backup service in docker-compose.yml)";
  return `daily at ${String(b.hour_utc).padStart(2, "0")}:00 UTC, kept ${b.keep_days} days (BACKUP_HOUR, BACKUP_KEEP_DAYS)`;
}

function Section({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <div className="rounded-xl border border-line bg-surface p-4">
      <h2 className="mb-2 border-b border-line pb-2.5 text-sm font-semibold text-slate-100">{title}</h2>
      <dl className="divide-y divide-slate-800/60 text-sm">{children}</dl>
    </div>
  );
}

function Row({ label, value, good }: { label: string; value: string; good?: boolean }) {
  const color = good === undefined ? "text-slate-200" : good ? "text-emerald-300" : "text-amber-300";
  return (
    <div className="flex items-center justify-between gap-4 py-2">
      <dt className="text-xs text-slate-400">{label}</dt>
      <dd className={`font-mono-tabular truncate text-xs ${color}`}>{value}</dd>
    </div>
  );
}

/** Mirrors `StatusResponse` in crates/core-api/src/telemetry.rs. */
interface Telemetry {
  enabled: boolean;
  receiver: string | null;
  last_sent_at: string | null;
  preview: unknown;
}

/** Opt-in daily report: shows exactly what would be sent, and the switch (superadmin only). */
function TelemetryCard() {
  const { state: meState } = useMe();
  const isSuperadmin = meState.status === "ready" && meState.me.is_superadmin;
  const [data, setData] = useState<Telemetry | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(() => {
    apiGet<Telemetry>("/api/v1/admin/telemetry")
      .then(setData)
      .catch((e) => setError(errorMessage(e)));
  }, []);
  useEffect(load, [load]);

  const toggle = async (enabled: boolean) => {
    setBusy(true);
    setError(null);
    try {
      await apiSend("PUT", "/api/v1/admin/telemetry", { enabled });
      load();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="space-y-3 rounded-xl border border-line bg-surface p-4">
      <h2 className="border-b border-line pb-2.5 text-sm font-semibold text-slate-100">Anonymous usage report</h2>
      <p className="text-xs text-slate-400">
        Off unless you turn it on. Once a day Sovrel sends the report below to the project, so we can see how many
        installs are running, which versions, and whether they hit errors. It holds a random ID, the version and three
        counts. No names, domain, characters or members. The receiver doesn&apos;t keep IP addresses.
      </p>
      {error && <p className="text-xs text-red-300">{error}</p>}
      {data && (
        <>
          {data.receiver === null ? (
            <p className="text-xs text-slate-400">Reports are switched off for this install (TELEMETRY_URL).</p>
          ) : (
            <label className="flex items-center gap-2 text-sm text-slate-200">
              <input
                type="checkbox"
                checked={data.enabled}
                disabled={busy || !isSuperadmin}
                onChange={(e) => void toggle(e.target.checked)}
              />
              Send the daily report
              {!isSuperadmin && <span className="text-xs text-slate-500">(superadmin only)</span>}
            </label>
          )}
          <dl className="divide-y divide-slate-800/60 text-sm">
            <Row label="Receiver" value={data.receiver ?? "none"} />
            <Row label="Last sent" value={data.last_sent_at ? new Date(data.last_sent_at).toLocaleString() : "never"} />
          </dl>
          <div>
            <p className="mb-1 text-xs text-slate-400">Next report, exactly as it would be sent:</p>
            <pre className="overflow-x-auto rounded-lg border border-line bg-canvas p-3 text-xs text-slate-200">
              {JSON.stringify(data.preview, null, 2)}
            </pre>
          </div>
        </>
      )}
    </div>
  );
}
