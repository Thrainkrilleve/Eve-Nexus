// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

/**
 * Admin → Import (docs/design/aa-import.md): upload an Alliance Auth export, read the preview,
 * pick which Sovrel permissions stand in for AA's, then apply or discard. Superadmins only.
 */

import { useCallback, useEffect, useState } from "react";
import { AlertTriangle, Check, Trash2, Upload } from "lucide-react";
import { ApiError, apiGet, apiSend, errorMessage } from "../lib/api";

/* Mirrors crates/core-api/src/aa_import.rs */
interface Header {
  allianceauth: string | null;
  exported_at: string | null;
  counts: Record<string, number>;
  exported: string[];
  skipped: string[];
}
interface ImportRow {
  id: string;
  status: "uploaded" | "applied" | "discarded";
  header: Header;
  uploaded_at: string;
  uploaded_by_name: string | null;
  decided_at: string | null;
  report: Record<string, number> | null;
}
interface Plan {
  accounts_new: number;
  accounts_existing: number;
  users_without_characters: number;
  characters_new: number;
  characters_existing: number;
  character_conflicts: { character_id: number; name: string; reason: string }[];
  states: { name: string; priority: number; default: boolean; existing: boolean; rules: number; characters_not_ruled: number }[];
  states_removed: { name: string; accounts: number; app_rules: number; permissions: string[] }[];
  groups: { name: string; kind: string; existing: boolean; members: number; rules: string | null; rules_skipped: string[] }[];
  memberships: number;
  requests: number;
  discord_links: number;
  discord_conflicts: number;
  permissions: { aa: string; description: string; used_by: string[]; suggested: string[] }[];
}

const card = "rounded-2xl border border-line bg-surface p-5";
const primaryBtn =
  "inline-flex items-center gap-1.5 rounded-md bg-accent px-3.5 py-1.5 text-xs font-semibold text-canvas hover:brightness-110 disabled:cursor-not-allowed disabled:opacity-40";
const ghostBtn =
  "inline-flex items-center gap-1.5 rounded-md border border-line px-3 py-1.5 text-xs text-slate-200 hover:border-slate-600 disabled:opacity-40";
const label = "mb-2 block text-[11px] font-semibold tracking-wide text-slate-500 uppercase";
const when = (s: string) => new Date(s).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });

/** The Sovrel permissions an admin can map AA ones to. */
const SOVREL_PERMISSIONS = [
  "groups.members.manage",
  "hr.audit.view",
  "hr.applications.act",
  "blacklist.manage",
  "blacklist.view_restricted",
  "reporter.manage",
  "ops.fleets.manage",
  "ops.doctrines.manage",
  "ops.srp.approve",
  "ops.buyback.manage",
  "ops.timers.manage",
  "admin.users.view",
  "admin.audit.view",
];

export function Import() {
  const [rows, setRows] = useState<ImportRow[] | null>(null);
  const [open, setOpen] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(() => {
    apiGet<ImportRow[]>("/api/v1/admin/imports")
      .then(setRows)
      .catch((e) => setError(errorMessage(e)));
  }, []);
  useEffect(load, [load]);

  const upload = async (file: File) => {
    setBusy(true);
    setError(null);
    try {
      const res = await fetch("/api/v1/admin/imports", {
        method: "POST",
        credentials: "same-origin",
        headers: { "Content-Type": "application/gzip" },
        body: file,
      });
      const text = await res.text();
      if (!res.ok) throw new ApiError(res.status, text || res.statusText);
      setOpen((JSON.parse(text) as { id: string }).id);
      load();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  if (open)
    return (
      <Preview
        id={open}
        onClose={() => {
          setOpen(null);
          load();
        }}
      />
    );

  return (
    <div className="space-y-4">
      <h1 className="text-xl font-semibold text-slate-100">Import from Alliance Auth</h1>
      <section className={`${card} space-y-3 text-sm text-slate-300`}>
        <p>
          Export from Alliance Auth with the <code>aa-sovrel-export</code> plugin, or without installing anything:{" "}
          <code>SOVREL_EXPORT_OUT=/tmp/export.json.gz python manage.py shell &lt; exporter.py</code>. The export only reads, and carries no
          ESI tokens, passwords or secrets.
        </p>
        <p>Uploading changes nothing. You see a preview first, then apply or discard it.</p>
        <label className={`${primaryBtn} cursor-pointer ${busy ? "opacity-40" : ""}`}>
          <Upload className="h-3.5 w-3.5" /> Upload export (.json.gz)
          <input
            type="file"
            accept=".gz,application/gzip"
            className="hidden"
            disabled={busy}
            onChange={(e) => {
              const f = e.target.files?.[0];
              if (f) void upload(f);
              e.target.value = "";
            }}
          />
        </label>
        {error && <p className="text-sm text-red-300">{error}</p>}
      </section>
      <section className="space-y-2">
        <h2 className={label}>Imports</h2>
        {rows && rows.length === 0 && <p className="text-sm text-slate-500">Nothing imported yet.</p>}
        {rows?.map((r) => (
          <button
            key={r.id}
            onClick={() => setOpen(r.id)}
            className={`${card} flex w-full flex-wrap items-center gap-3 p-3 text-left hover:border-slate-600`}
          >
            <span className="font-semibold text-slate-100">Alliance Auth {r.header.allianceauth ?? ""}</span>
            <span className="text-xs text-slate-400">
              {r.header.counts.users ?? 0} users · {r.header.counts.characters ?? 0} characters · {r.header.counts.groups ?? 0} groups
            </span>
            <span
              className={`rounded-full border px-2 py-0.5 text-[11px] ${
                r.status === "applied"
                  ? "border-emerald-500/40 text-emerald-200"
                  : r.status === "uploaded"
                    ? "border-sky-500/40 text-sky-200"
                    : "border-line text-slate-400"
              }`}
            >
              {r.status === "uploaded" ? "Waiting" : r.status === "applied" ? "Applied" : "Discarded"}
            </span>
            <span className="ml-auto text-xs text-slate-500">
              {when(r.uploaded_at)}
              {r.uploaded_by_name ? ` by ${r.uploaded_by_name}` : ""}
            </span>
          </button>
        ))}
      </section>
    </div>
  );
}

function Stat({ n, text, warn }: { n: number; text: string; warn?: boolean }) {
  return (
    <div className="rounded-xl border border-line px-3 py-2">
      <div className={`text-lg font-semibold ${warn && n > 0 ? "text-amber-300" : "text-slate-100"}`}>{n}</div>
      <div className="text-xs text-slate-400">{text}</div>
    </div>
  );
}

function Preview({ id, onClose }: { id: string; onClose: () => void }) {
  const [data, setData] = useState<{ import: ImportRow; plan: Plan | null } | null>(null);
  const [map, setMap] = useState<Record<string, string[]>>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(() => {
    apiGet<{ import: ImportRow; plan: Plan | null }>(`/api/v1/admin/imports/${id}`)
      .then((d) => {
        setData(d);
        if (d.plan) setMap(Object.fromEntries(d.plan.permissions.map((p) => [p.aa, p.suggested])));
      })
      .catch((e) => setError(errorMessage(e)));
  }, [id]);
  useEffect(load, [load]);

  const apply = async () => {
    if (!data?.plan) return;
    const removed = data.plan.states_removed.map((s) => s.name).join(", ");
    if (
      !confirm(
        `Apply this import?${removed ? `\n\nSovrel's States ${removed} are removed and every account is placed by Alliance Auth's States.` : ""}\n\nThis can't be undone from here.`,
      )
    )
      return;
    setBusy(true);
    setError(null);
    try {
      await apiSend("POST", `/api/v1/admin/imports/${id}/apply`, { permissions: map });
      load();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };
  const discard = async () => {
    if (!confirm("Discard this upload? The file is deleted.")) return;
    try {
      await apiSend("POST", `/api/v1/admin/imports/${id}/discard`);
      onClose();
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  if (!data) return error ? <p className="text-sm text-red-300">{error}</p> : <p className="text-xs text-slate-500">Reading the export…</p>;
  const { import: row, plan } = data;

  return (
    <div className="space-y-4">
      <button onClick={onClose} className="text-xs text-slate-400 hover:text-slate-200">
        ← Imports
      </button>
      <h1 className="text-xl font-semibold text-slate-100">Alliance Auth {row.header.allianceauth ?? ""} export</h1>
      <p className="text-sm text-slate-400">
        Exported {row.header.exported_at ? when(row.header.exported_at) : "at an unknown time"}, uploaded {when(row.uploaded_at)}.
      </p>

      {row.status === "applied" && row.report && (
        <section className={card}>
          <h2 className={label}>Applied {row.decided_at ? when(row.decided_at) : ""}</h2>
          <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
            {Object.entries(row.report).map(([k, v]) => (
              <Stat key={k} n={v} text={k.replaceAll("_", " ")} />
            ))}
          </div>
        </section>
      )}
      {row.status === "discarded" && <p className="text-sm text-slate-500">Discarded.</p>}

      {plan && (
        <>
          <section className={card}>
            <h2 className={label}>Accounts and characters</h2>
            <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
              <Stat n={plan.accounts_new} text="new accounts" />
              <Stat n={plan.accounts_existing} text="join an existing account" />
              <Stat n={plan.characters_new} text="new characters" />
              <Stat n={plan.users_without_characters} text="AA users without characters (skipped)" />
              <Stat n={plan.memberships} text="group memberships" />
              <Stat n={plan.requests} text="pending group requests" />
              <Stat n={plan.discord_links} text="Discord links" />
              <Stat n={plan.discord_conflicts + plan.character_conflicts.length} text="conflicts (skipped)" warn />
            </div>
            {plan.character_conflicts.length > 0 && (
              <ul className="mt-3 space-y-1 text-sm">
                {plan.character_conflicts.map((c) => (
                  <li key={c.character_id} className="text-amber-200">
                    {c.name}: {c.reason}
                  </li>
                ))}
              </ul>
            )}
          </section>

          <section className={card}>
            <h2 className={label}>States (Alliance Auth&apos;s replace Sovrel&apos;s)</h2>
            <table className="w-full text-sm">
              <tbody>
                {plan.states.map((s) => (
                  <tr key={s.name} className="border-t border-line/60">
                    <td className="py-1.5 text-slate-100">
                      {s.name} {s.default && <span className="text-xs text-slate-500">(default)</span>}
                    </td>
                    <td className="text-xs text-slate-400">priority {s.priority}</td>
                    <td className="text-xs text-slate-400">{s.existing ? "updates the Sovrel State" : "new"}</td>
                    <td className="text-xs text-slate-400">
                      {s.rules} rules
                      {s.characters_not_ruled > 0 && (
                        <span className="text-amber-300"> · {s.characters_not_ruled} listed characters not carried over</span>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
            {plan.states_removed.length > 0 && (
              <div className="mt-3 rounded-xl border border-amber-500/30 bg-amber-500/10 p-3 text-sm text-amber-100">
                <p className="flex items-center gap-1.5 font-semibold">
                  <AlertTriangle className="h-4 w-4" /> Removed from Sovrel
                </p>
                <ul className="mt-1 space-y-0.5">
                  {plan.states_removed.map((s) => (
                    <li key={s.name}>
                      {s.name}: {s.accounts} accounts move to the new States
                      {s.app_rules > 0 ? `, ${s.app_rules} app access rules removed` : ""}
                      {s.permissions.length > 0 ? `, permissions ${s.permissions.join(", ")} go` : ""}
                    </li>
                  ))}
                </ul>
              </div>
            )}
          </section>

          <section className={card}>
            <h2 className={label}>Groups</h2>
            {plan.groups.some((g) => g.rules) && (
              <p className="mb-2 text-xs text-slate-500">
                Groups with rules check their members right after applying. Imported pilots have no ESI tokens yet, so a rule like
                &ldquo;every character shares all requested categories&rdquo; removes them until they share again.
              </p>
            )}
            <ul className="grid gap-1 text-sm sm:grid-cols-2">
              {plan.groups.map((g) => (
                <li key={g.name}>
                  <div className="flex gap-2">
                    <span className="text-slate-100">{g.name}</span>
                    <span className="text-xs text-slate-500">
                      {g.kind === "auto" ? "automatic" : g.kind} · {g.members} members · {g.existing ? "joins the Sovrel group" : "new"}
                    </span>
                  </div>
                  {g.rules && <p className="text-xs text-slate-400">Rules: {g.rules}</p>}
                  {g.rules_skipped.length > 0 && <p className="text-xs text-warn">Not imported: {g.rules_skipped.join("; ")}</p>}
                </li>
              ))}
            </ul>
          </section>

          <section className={card}>
            <h2 className={label}>Permissions</h2>
            <p className="mb-3 text-sm text-slate-400">
              Tick the Sovrel permissions to grant where Alliance Auth had each one. Nothing is granted unless ticked.
            </p>
            <div className="space-y-2">
              {plan.permissions.map((p) => (
                <div key={p.aa} className="rounded-lg border border-line/60 p-2">
                  <div className="text-sm text-slate-100">
                    <code>{p.aa}</code> <span className="text-xs text-slate-400">{p.description}</span>
                  </div>
                  <div className="text-xs text-slate-500">{p.used_by.join(", ")}</div>
                  <div className="mt-1 flex flex-wrap gap-1">
                    {SOVREL_PERMISSIONS.map((s) => {
                      const on = map[p.aa]?.includes(s) ?? false;
                      return (
                        <button
                          key={s}
                          onClick={() =>
                            setMap((m) => ({ ...m, [p.aa]: on ? (m[p.aa] ?? []).filter((x) => x !== s) : [...(m[p.aa] ?? []), s] }))
                          }
                          className={`rounded-full border px-2 py-0.5 text-[11px] ${on ? "border-accent bg-accent/10 text-slate-100" : "border-line text-slate-500"}`}
                        >
                          {s}
                        </button>
                      );
                    })}
                  </div>
                </div>
              ))}
            </div>
          </section>

          {row.header.skipped.length > 0 && (
            <section className={card}>
              <h2 className={label}>Not imported (set up by hand)</h2>
              <p className="text-sm text-slate-400">{row.header.skipped.join(", ")}</p>
            </section>
          )}

          {error && <p className="text-sm text-red-300">{error}</p>}
          <div className="flex gap-2">
            <button disabled={busy} onClick={() => void apply()} className={primaryBtn}>
              <Check className="h-3.5 w-3.5" /> Apply import
            </button>
            <button disabled={busy} onClick={() => void discard()} className={ghostBtn}>
              <Trash2 className="h-3.5 w-3.5" /> Discard
            </button>
          </div>
        </>
      )}
    </div>
  );
}
