// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useCallback, useEffect, useState } from "react";
import { Copy, RotateCcw, Terminal, Wrench } from "lucide-react";
import { apiGet, apiSend, errorMessage } from "../lib/api";
import { hasPermission, useMe } from "../lib/me";

/** Mirrors `Overview` in crates/core-api/src/it.rs. */
interface ItOverview {
  schema_version: number | null;
  maintenance: boolean;
  discord_configured: boolean;
  sde: {
    running: boolean;
    requested: boolean;
    last_check_at: string | null;
    last_ok: boolean | null;
    last_imported: boolean;
    last_error: string | null;
  };
  queues: {
    queue: string;
    waiting: number;
    retrying: number;
    running: number;
    failed: number;
    next_run_at: string | null;
  }[];
  failed: {
    id: number;
    queue: string;
    attempts: number;
    max_attempts: number;
    last_error: string | null;
    failed_at: string | null;
  }[];
  failed_total: number;
}

function when(iso: string | null): string {
  return iso ? new Date(iso).toLocaleString() : "never";
}

/** "now" when due, the time when due today, otherwise the date and time. */
function nextRun(iso: string): string {
  const at = new Date(iso);
  if (at.getTime() <= Date.now()) return "now";
  return at.toDateString() === new Date().toDateString()
    ? at.toLocaleTimeString()
    : at.toLocaleString();
}

/** The job queue, the static data check, and the page's few actions (GET /api/v1/admin/it). */
export function ItOperations({ onChanged }: { onChanged: () => void }) {
  const { state: meState } = useMe();
  const me = meState.status === "ready" ? meState.me : null;
  const [data, setData] = useState<ItOverview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);

  const load = useCallback(() => {
    apiGet<ItOverview>("/api/v1/admin/it")
      .then((d) => {
        setData(d);
        setError(null);
      })
      .catch((e) => setError(errorMessage(e)));
  }, []);
  useEffect(load, [load]);

  // While a static data check runs, look again every few seconds.
  const checking = data?.sde.running || data?.sde.requested;
  useEffect(() => {
    if (!checking) return;
    const timer = window.setInterval(load, 5000);
    return () => window.clearInterval(timer);
  }, [checking, load]);

  const run = async (key: string, action: () => Promise<string | null>) => {
    setBusy(key);
    setError(null);
    setNotice(null);
    try {
      setNotice(await action());
      load();
      onChanged();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(null);
    }
  };

  const can = (code: string) => hasPermission(me, code);

  const toggleMaintenance = (enabled: boolean) => {
    const question = enabled
      ? "Turn maintenance mode on? Pilots can't use Sovrel until it's off again. Sign-in, this page and Admin → Emergency stay open."
      : "Turn maintenance mode off? Pilots can use Sovrel again.";
    if (!window.confirm(question)) return;
    void run("maintenance", async () => {
      await apiSend("PUT", "/api/v1/admin/it/maintenance", { enabled });
      return enabled ? "Maintenance mode is on." : "Maintenance mode is off.";
    });
  };

  const sdeImport = () =>
    run("sde", async () => {
      await apiSend("POST", "/api/v1/admin/it/sde-import");
      return "Checking for new EVE static data. A new release takes a minute or two to import.";
    });

  const discordSync = () => {
    if (
      !window.confirm(
        "Re-check every linked pilot's Discord roles now? Large alliances take a while; it runs in the background.",
      )
    )
      return;
    void run("discord", async () => {
      const r = await apiSend<{ accounts: number }>(
        "POST",
        "/api/v1/admin/it/discord-sync",
      );
      return `Queued: ${r?.accounts ?? 0} linked pilots will be re-checked.`;
    });
  };

  const retry = (id: number) =>
    run(`retry-${id}`, async () => {
      await apiSend("POST", `/api/v1/admin/it/jobs/${id}/retry`);
      return `Job ${id} will run again now.`;
    });

  if (!data) {
    return error ? (
      <p className="text-xs text-red-300">
        Could not load the IT overview: {error}
      </p>
    ) : null;
  }

  const sde = data.sde;
  const sdeText = sde.running
    ? "checking now…"
    : sde.requested
      ? "check requested, starting…"
      : sde.last_ok === null
        ? "not checked since Sovrel started"
        : sde.last_ok
          ? `${sde.last_imported ? "imported a new release" : "up to date"}, ${when(sde.last_check_at)}`
          : `failed ${when(sde.last_check_at)}: ${sde.last_error ?? "no reason given"}`;

  return (
    <>
      {data.maintenance && (
        <p className="flex items-center gap-2 rounded-xl border border-amber-500/40 bg-amber-500/10 p-4 text-xs text-amber-200">
          <Wrench className="h-4 w-4 shrink-0" /> Maintenance mode is on. Pilots
          can&apos;t use Sovrel until it&apos;s turned off.
        </p>
      )}
      {error && <p className="text-xs text-red-300">{error}</p>}
      {notice && <p className="text-xs text-emerald-300">{notice}</p>}

      <Card title="Server">
        <Row
          label="Database schema"
          value={
            data.schema_version === null
              ? "unknown"
              : `migration ${data.schema_version}`
          }
        />
        <Row
          label="EVE static data check"
          value={sdeText}
          good={sde.last_ok === null ? undefined : sde.last_ok}
        />
        <Row
          label="Maintenance mode"
          value={data.maintenance ? "on" : "off"}
          good={!data.maintenance}
        />
        <div className="flex flex-wrap gap-2 pt-3">
          {can("it.trigger_sde_import") && (
            <Button
              disabled={busy !== null || !!checking || data.maintenance}
              onClick={() => void sdeImport()}
            >
              Check static data now
            </Button>
          )}
          {can("it.trigger_discord_sync") && data.discord_configured && (
            <Button
              disabled={busy !== null || data.maintenance}
              onClick={discordSync}
            >
              Re-check Discord roles
            </Button>
          )}
          {can("it.maintenance_mode") && (
            <Button
              disabled={busy !== null}
              onClick={() => toggleMaintenance(!data.maintenance)}
            >
              {data.maintenance
                ? "Turn maintenance off"
                : "Turn maintenance on"}
            </Button>
          )}
        </div>
        {data.maintenance &&
          (can("it.trigger_sde_import") || can("it.trigger_discord_sync")) && (
            <p className="pt-2 text-xs text-slate-500">
              The other actions wait until maintenance mode is off.
            </p>
          )}
      </Card>

      <Card title="Background jobs">
        {data.queues.length === 0 ? (
          <p className="text-xs text-slate-400">The queue is empty.</p>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full text-xs">
              <thead className="text-left text-slate-400">
                <tr>
                  <th className="py-1.5 pr-3 font-normal">Queue</th>
                  <th className="py-1.5 pr-3 text-right font-normal">
                    Waiting
                  </th>
                  <th className="py-1.5 pr-3 text-right font-normal">
                    Retrying
                  </th>
                  <th className="py-1.5 pr-3 text-right font-normal">
                    Running
                  </th>
                  <th className="py-1.5 pr-3 text-right font-normal">Failed</th>
                  <th className="py-1.5 font-normal">Next run</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-slate-800/60 font-mono-tabular text-slate-200">
                {data.queues.map((q) => (
                  <tr key={q.queue}>
                    <td className="py-1.5 pr-3">{q.queue}</td>
                    <td className="py-1.5 pr-3 text-right">{q.waiting}</td>
                    <td
                      className={`py-1.5 pr-3 text-right ${q.retrying > 0 ? "text-amber-300" : ""}`}
                    >
                      {q.retrying}
                    </td>
                    <td className="py-1.5 pr-3 text-right">{q.running}</td>
                    <td
                      className={`py-1.5 pr-3 text-right ${q.failed > 0 ? "text-red-300" : ""}`}
                    >
                      {q.failed}
                    </td>
                    <td className="py-1.5 text-slate-400">
                      {q.next_run_at ? nextRun(q.next_run_at) : ""}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
        <p className="pt-2 text-xs text-slate-500">
          A job that fails tries again, waiting longer each time. One that runs
          out of attempts is listed below and kept for a week. Sweeps that fail
          are queued again on their own within five minutes.
        </p>
      </Card>

      <Card title={`Failed jobs (${data.failed_total})`}>
        {data.failed.length === 0 ? (
          <p className="text-xs text-emerald-300">No failed jobs.</p>
        ) : (
          <ul className="divide-y divide-slate-800/60">
            {data.failed.map((j) => (
              <li
                key={j.id}
                className="flex items-start justify-between gap-4 py-2"
              >
                <div className="min-w-0 text-xs">
                  <p className="text-slate-200">
                    <span className="font-mono-tabular">{j.queue}</span>{" "}
                    <span className="text-slate-500">
                      #{j.id}, {j.attempts} of {j.max_attempts} attempts, failed{" "}
                      {when(j.failed_at)}
                    </span>
                  </p>
                  <p className="break-words text-red-300">
                    {j.last_error ?? "no error recorded"}
                  </p>
                </div>
                {can("it.retry_job") && (
                  <Button
                    disabled={busy !== null || data.maintenance}
                    onClick={() => void retry(j.id)}
                  >
                    <RotateCcw className="h-3.5 w-3.5" /> Retry
                  </Button>
                )}
              </li>
            ))}
          </ul>
        )}
        {data.failed_total > data.failed.length && (
          <p className="pt-2 text-xs text-slate-500">
            Showing the newest {data.failed.length}.
          </p>
        )}
      </Card>
    </>
  );
}

/** Host commands, run in the install folder. Restore, export and updates live here, not on the web. */
const COMMANDS: { group: string; items: { what: string; cmd: string }[] }[] = [
  {
    group: "Status and logs",
    items: [
      { what: "What's running", cmd: "docker compose ps" },
      {
        what: "Sovrel's log, last hour",
        cmd: "docker compose logs --since 1h sovrel",
      },
      { what: "Follow Sovrel's log", cmd: "docker compose logs -f sovrel" },
      { what: "Backup log", cmd: "docker compose logs backup" },
      { what: "Tunnel log", cmd: "docker compose logs cloudflared" },
    ],
  },
  {
    group: "Backups",
    items: [
      { what: "Back up now", cmd: "docker compose exec backup backup.sh now" },
      {
        what: "Stop Sovrel before a restore",
        cmd: "docker compose stop sovrel",
      },
    ],
  },
  {
    group: "Updates",
    items: [
      { what: "Get the new release", cmd: "docker compose pull" },
      { what: "Start it", cmd: "docker compose up -d" },
    ],
  },
  {
    group: "Accounts",
    items: [
      {
        what: "Local admin account",
        cmd: "docker compose exec sovrel core-api admin status",
      },
      {
        what: "Clear an admin's second factor",
        cmd: 'docker compose exec sovrel core-api mfa-reset "Character Name"',
      },
    ],
  },
];

/** A pop-out cheat sheet of today's host commands. */
export function CommandSheet() {
  const [copied, setCopied] = useState<string | null>(null);
  const copy = (cmd: string) => {
    void navigator.clipboard?.writeText(cmd).then(() => {
      setCopied(cmd);
      window.setTimeout(() => setCopied((c) => (c === cmd ? null : c)), 1500);
    });
  };
  return (
    <details className="rounded-xl border border-line bg-surface p-4">
      <summary className="flex cursor-pointer items-center gap-2 text-sm font-semibold text-slate-100">
        <Terminal className="h-4 w-4" /> Host commands
      </summary>
      <p className="mt-2 text-xs text-slate-400">
        Restores, backup copies and updates are done on the server, not here.
        Run these in the folder that holds Sovrel&apos;s{" "}
        <code>docker-compose.yml</code>, over SSH or on the server itself.
        They&apos;re the same on Linux and Windows. Restoring a backup is step
        by step in the Operations guide, under Backups.
      </p>
      {COMMANDS.map((g) => (
        <div key={g.group} className="mt-3">
          <h3 className="mb-1 text-xs font-semibold text-slate-300">
            {g.group}
          </h3>
          <ul className="space-y-1">
            {g.items.map((c) => (
              <li key={c.cmd} className="flex items-center gap-3 text-xs">
                <span className="w-44 shrink-0 text-slate-400">{c.what}</span>
                <code className="min-w-0 flex-1 break-words rounded bg-canvas px-2 py-1 text-slate-200">
                  {c.cmd}
                </code>
                <button
                  onClick={() => copy(c.cmd)}
                  title="Copy"
                  className="flex items-center gap-1 rounded border border-line px-2 py-1 text-slate-300 hover:border-slate-600"
                >
                  <Copy className="h-3 w-3" />{" "}
                  {copied === c.cmd ? "Copied" : "Copy"}
                </button>
              </li>
            ))}
          </ul>
        </div>
      ))}
    </details>
  );
}

function Card({
  title,
  children,
}: {
  title: string;
  children: React.ReactNode;
}) {
  return (
    <div className="rounded-xl border border-line bg-surface p-4">
      <h2 className="mb-2 border-b border-line pb-2.5 text-sm font-semibold text-slate-100">
        {title}
      </h2>
      {children}
    </div>
  );
}

function Row({
  label,
  value,
  good,
}: {
  label: string;
  value: string;
  good?: boolean;
}) {
  const color =
    good === undefined
      ? "text-slate-200"
      : good
        ? "text-emerald-300"
        : "text-amber-300";
  return (
    <div className="flex items-center justify-between gap-4 border-b border-slate-800/60 py-2 text-sm">
      <span className="text-xs text-slate-400">{label}</span>
      <span className={`font-mono-tabular truncate text-xs ${color}`}>
        {value}
      </span>
    </div>
  );
}

function Button({
  disabled,
  onClick,
  children,
}: {
  disabled?: boolean;
  onClick: () => void;
  children: React.ReactNode;
}) {
  return (
    <button
      disabled={disabled}
      onClick={onClick}
      className="flex shrink-0 items-center gap-1.5 rounded-md border border-line px-3 py-1.5 text-xs text-slate-200 hover:border-slate-600 disabled:opacity-50"
    >
      {children}
    </button>
  );
}
