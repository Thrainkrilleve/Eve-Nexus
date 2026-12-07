// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useCallback, useEffect, useState } from "react";
import { Link } from "react-router-dom";
import { Ban, Loader2, Play, Plus, Send, Trash2 } from "lucide-react";
import { apiGet, apiSend, errorMessage } from "../lib/api";
import { evePortrait } from "../lib/eveImages";

/* Types: mirror crates/core-api/src/reporter/api.rs */

interface Threshold {
  key: string;
  value: number;
  default: number;
  description: string;
}
interface Pattern {
  key: string;
  enabled: boolean;
  requires: string[];
  boosted_by: Record<string, number>;
  group_by: string;
  relation: string;
  base_score: number;
  templates: string[];
}
interface Settings {
  thresholds: Threshold[];
  retention_days: number;
  alert_mediums: boolean;
  alert_new_users: boolean;
  digest: "off" | "daily" | "weekly";
  alliance_blacklist_url: string;
  alliance_blacklist_status: string;
  alliance_blacklist_fetched_at: string | null;
  webhook_set: boolean;
  webhook_valid: boolean;
  webhook_error: string | null;
  can_set_secrets: boolean;
  retention_max: number;
  digest_sent_at: string | null;
  last_run_at: string | null;
  last_run: Record<string, unknown> | null;
  patterns: Pattern[];
  open_findings: number;
  accounts_with_findings: number;
  /** Findings on accounts the HR queue would list (not a superadmin, still in the default State). */
  queue_findings: number;
  queue_accounts: number;
  org_configured: boolean;
}
interface ListEntry {
  id: number;
  list: "hostile" | "friendly";
  entity_id: number;
  entity_type: string;
  name: string;
  note: string;
  added_at: string;
}
interface Lists {
  manual: ListEntry[];
  total: number;
  hostile_total: number;
  from_standings: { hostile: number; friendly: number };
  hostile_standing_max: number;
  friendly_standing_min: number;
  friendly_overrides: { name: string; entity_id: number; blacklist_source: string }[];
}

const card = "rounded-2xl border border-line bg-surface p-4";
const input = "rounded-lg border border-line bg-canvas px-3 py-1.5 text-sm text-slate-100 placeholder:text-slate-500 focus:border-accent focus:outline-none";
const button = "inline-flex items-center gap-1.5 rounded-lg border border-line px-3 py-1.5 text-xs text-slate-200 hover:border-accent disabled:opacity-50";
const when = (s: string | null) => (s ? new Date(s).toLocaleString(undefined, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" }) : "never");
const imgKind = (t: string) => (t === "corporation" ? "corporations" : t === "alliance" ? "alliances" : "characters");

function useLoad<T>(url: string) {
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [nonce, setNonce] = useState(0);
  useEffect(() => {
    let live = true;
    apiGet<T>(url)
      .then((d) => live && setData(d))
      .catch((e) => live && setError(errorMessage(e)));
    return () => {
      live = false;
    };
  }, [url, nonce]);
  return { data, error, reload: useCallback(() => setNonce((n) => n + 1), []) };
}

/** Runs an action and shows its message or error under the section. */
function useAction() {
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ ok: boolean; text: string } | null>(null);
  const run = useCallback(async (f: () => Promise<string | void>) => {
    setBusy(true);
    setMessage(null);
    try {
      const text = await f();
      if (text) setMessage({ ok: true, text });
    } catch (e) {
      setMessage({ ok: false, text: errorMessage(e) });
    } finally {
      setBusy(false);
    }
  }, []);
  const view = message && <p className={`text-xs ${message.ok ? "text-emerald-300" : "text-red-300"}`}>{message.text}</p>;
  return { busy, run, view };
}

function Page({ title, lead, children }: { title: string; lead: string; children: React.ReactNode }) {
  return (
    <div className="nx-quick mx-auto max-w-5xl space-y-4">
      <header>
        <h1 className="text-xl font-bold text-slate-100">{title}</h1>
        <p className="mt-1 text-sm text-slate-400">{lead}</p>
      </header>
      {children}
    </div>
  );
}

/* ------------------------------------------------------------------------ */
/* Settings                                                                 */
/* ------------------------------------------------------------------------ */

export function ChecksSettings() {
  const { data, error, reload } = useLoad<Settings>("/api/v1/reporter/settings");
  if (error) return <p className="text-sm text-red-300">{error}</p>;
  if (!data) return <Loader2 className="mx-auto mt-16 h-5 w-5 animate-spin text-slate-500" />;
  return (
    <Page
      title="Background checks"
      lead="Sovrel reads members' wallets, contracts, contacts, mail headers, kills and corporation history in the background and writes a report per account. These settings decide what counts and who hears about it."
    >
      <RunCard data={data} reload={reload} />
      <AlertsCard data={data} reload={reload} />
      <ListsCard />
      <SheetCard data={data} reload={reload} />
      <ThresholdsCard data={data} reload={reload} />
      <PatternsCard data={data} reload={reload} />
    </Page>
  );
}

/** The open-findings count is every account. The HR queue and Users do not show all of them. */
function findingsSentence(data: Settings): string {
  const n = data.accounts_with_findings;
  const noun = n === 1 ? "account" : "accounts";
  let text = `Open findings: ${data.open_findings} on ${n} ${noun}.`;
  if (data.open_findings === 0) return text;
  const hidden = n - data.queue_accounts;
  if (hidden > 0) {
    text +=
      " The HR queue only lists pilots who are not superadmins and are still in the default State, so it does not show every account counted here. Users does not list findings.";
  }
  if (!data.org_configured) {
    text += " No organisation is configured yet, so there is no Members list for them either.";
  }
  if (hidden > 0 || !data.org_configured) {
    text += " Open the account report to read them.";
  }
  return text;
}

function RunCard({ data, reload }: { data: Settings; reload: () => void }) {
  const a = useAction();
  const last = data.last_run ?? {};
  return (
    <section className={`${card} space-y-2`}>
      <div className="flex flex-wrap items-center gap-3">
        <h2 className="flex-1 text-sm font-semibold text-slate-200">Runs</h2>
        <button
          className={button}
          disabled={a.busy}
          onClick={() => a.run(async () => (await apiSend<{ message: string }>("POST", "/api/v1/reporter/actions/run"))?.message)}
        >
          <Play className="h-3.5 w-3.5" /> Run now
        </button>
        <button className={button} onClick={reload}>
          Refresh
        </button>
      </div>
      <p className="text-xs text-slate-400">
        Every 30 minutes. Last run {when(data.last_run_at)}
        {typeof last.accounts === "number" && (
          <>
            : {String(last.accounts)} accounts, {String(last.created ?? 0)} new findings, {String(last.purged ?? 0)} expired, {String(last.seconds ?? "?")} s
          </>
        )}
        . {findingsSentence(data)}
      </p>
      {a.view}
    </section>
  );
}

function AlertsCard({ data, reload }: { data: Settings; reload: () => void }) {
  const [url, setUrl] = useState("");
  const a = useAction();
  const save = (patch: Partial<Settings>) =>
    a.run(async () => {
      await apiSend("PUT", "/api/v1/reporter/settings", patch);
      reload();
    });
  return (
    <section className={`${card} space-y-3`}>
      <h2 className="text-sm font-semibold text-slate-200">Discord alerts</h2>
      <p className="text-xs text-slate-400">
        New High items (and Medium, if on) and new registrations post once each: the pilot's name and a link to the report, not the finding itself. Evidence, blacklist reasons and mail stay in Sovrel. The first
        time alerts can post, what already exists is recorded without posting. Only a superadmin can set the webhook.
      </p>
      <div className="flex flex-wrap items-center gap-2">
        <span className={`text-xs ${data.webhook_error ? "text-red-300" : data.webhook_set ? (data.webhook_valid ? "text-emerald-300" : "text-red-300") : "text-slate-500"}`}>
          {data.webhook_error
            ? data.webhook_error
            : data.webhook_set
              ? data.webhook_valid
                ? "Webhook set"
                : "Webhook isn't a Discord webhook"
              : "No webhook: alerts are off"}
        </span>
        {data.can_set_secrets && (
          <>
            <input className={`${input} min-w-72 flex-1`} placeholder="https://discord.com/api/webhooks/..." value={url} onChange={(e) => setUrl(e.target.value)} type="password" autoComplete="off" />
            <button
              className={button}
              disabled={a.busy || !url.trim()}
              onClick={() =>
                a.run(async () => {
                  await apiSend("PUT", "/api/v1/reporter/webhook", { url });
                  setUrl("");
                  reload();
                  return "Webhook saved (stored encrypted).";
                })
              }
            >
              Save webhook
            </button>
            {data.webhook_set && (
              <button
                className={button}
                disabled={a.busy}
                onClick={() =>
                  window.confirm("Remove the webhook? Alerts stop.") &&
                  a.run(async () => {
                    await apiSend("PUT", "/api/v1/reporter/webhook", { url: null });
                    reload();
                  })
                }
              >
                Remove
              </button>
            )}
          </>
        )}
        {data.webhook_set && data.webhook_valid && (
          <button className={button} disabled={a.busy} onClick={() => a.run(async () => (await apiSend<{ message: string }>("POST", "/api/v1/reporter/actions/test"))?.message)}>
            <Send className="h-3.5 w-3.5" /> Test
          </button>
        )}
      </div>
      <div className="flex flex-wrap items-center gap-4 text-xs text-slate-300">
        <label className="flex items-center gap-2">
          <input type="checkbox" checked={data.alert_mediums} onChange={(e) => save({ alert_mediums: e.target.checked })} /> Medium items too
        </label>
        <label className="flex items-center gap-2">
          <input type="checkbox" checked={data.alert_new_users} onChange={(e) => save({ alert_new_users: e.target.checked })} /> New registrations
        </label>
        <label className="flex items-center gap-2">
          Digest
          <select className={input} value={data.digest} onChange={(e) => save({ digest: e.target.value as Settings["digest"] })}>
            <option value="off">Off</option>
            <option value="daily">Daily</option>
            <option value="weekly">Weekly</option>
          </select>
        </label>
        <span className="text-slate-500">Last digest {when(data.digest_sent_at)}</span>
        {data.webhook_set && (
          <button className={button} disabled={a.busy} onClick={() => a.run(async () => (await apiSend<{ message: string }>("POST", "/api/v1/reporter/actions/digest"))?.message)}>
            Send digest now
          </button>
        )}
      </div>
      {a.view}
    </section>
  );
}

function ListsCard() {
  const { data, error, reload } = useLoad<Lists>("/api/v1/reporter/lists");
  const [name, setName] = useState("");
  const [list, setList] = useState<"hostile" | "friendly">("hostile");
  const [note, setNote] = useState("");
  const a = useAction();
  return (
    <section className={`${card} space-y-3`}>
      <h2 className="text-sm font-semibold text-slate-200">Hostile and friendly lists</h2>
      {error && <p className="text-xs text-red-300">{error}</p>}
      {data && (
        <p className="text-xs text-slate-400">
          Built each run from: our corporations and alliances (friendly), their in-game standings ({data.from_standings.hostile} at {data.hostile_standing_max} or below are
          hostile, {data.from_standings.friendly} at +{data.friendly_standing_min} or above friendly), both blacklists (hostile) and the entries below. {data.hostile_total} hostile
          of {data.total} in all.
        </p>
      )}
      {data && data.friendly_overrides.length > 0 && (
        <p className="rounded-lg border border-amber-500/40 bg-amber-500/10 px-3 py-2 text-xs text-amber-100">
          A friendly entry overrides a blacklist hit for{" "}
          {data.friendly_overrides.map((o) => o.name).join(", ")}. Those names are not treated as blacklisted until the friendly entry is removed.
        </p>
      )}
      <div className="flex flex-wrap items-center gap-2">
        <select className={input} value={list} onChange={(e) => setList(e.target.value as "hostile" | "friendly")}>
          <option value="hostile">Hostile</option>
          <option value="friendly">Friendly</option>
        </select>
        <input className={`${input} min-w-56 flex-1`} placeholder="Exact character, corporation or alliance name" value={name} onChange={(e) => setName(e.target.value)} />
        <input className={`${input} min-w-40`} placeholder="Note (optional)" value={note} onChange={(e) => setNote(e.target.value)} />
        <button
          className={button}
          disabled={a.busy || !name.trim()}
          onClick={() =>
            a.run(async () => {
              const r = await apiSend<{ name: string; kind: string }>("POST", "/api/v1/reporter/lists", { list, name, note });
              setName("");
              setNote("");
              reload();
              return r ? `Added ${r.name} (${r.kind}).` : undefined;
            })
          }
        >
          <Plus className="h-3.5 w-3.5" /> Add
        </button>
      </div>
      {a.view}
      {data && data.manual.length > 0 && (
        <ul className="divide-y divide-line/60 text-sm">
          {data.manual.map((e) => (
            <li key={e.id} className="flex items-center gap-2 py-1.5">
              <img src={evePortrait(imgKind(e.entity_type), e.entity_id, 32)} alt="" className="h-6 w-6 rounded" />
              <span className="text-slate-100">{e.name}</span>
              <span className={`rounded-full px-2 py-0.5 text-[11px] ${e.list === "hostile" ? "bg-red-500/15 text-red-300" : "bg-emerald-500/15 text-emerald-300"}`}>{e.list}</span>
              <span className="text-xs text-slate-500">{e.entity_type}</span>
              <span className="flex-1 truncate text-xs text-slate-400">{e.note}</span>
              <button
                className="text-slate-500 hover:text-red-300"
                aria-label={`Remove ${e.name}`}
                onClick={() =>
                  a.run(async () => {
                    await apiSend("DELETE", `/api/v1/reporter/lists/${e.id}`);
                    reload();
                  })
                }
              >
                <Trash2 className="h-3.5 w-3.5" />
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

function SheetCard({ data, reload }: { data: Settings; reload: () => void }) {
  const [url, setUrl] = useState(data.alliance_blacklist_url);
  const a = useAction();
  return (
    <section className={`${card} space-y-2`}>
      <h2 className="text-sm font-semibold text-slate-200">Alliance blacklist sheet</h2>
      <p className="text-xs text-slate-400">
        A Google Sheet shared as "anyone with the link can view". Read daily; names are matched to EVE IDs. If a read fails, or the list shrinks by more than half, the previous
        copy is kept.
      </p>
      {data.can_set_secrets ? (
        <div className="flex flex-wrap gap-2">
          <input className={`${input} min-w-72 flex-1`} placeholder="https://docs.google.com/spreadsheets/d/..." value={url} onChange={(e) => setUrl(e.target.value)} />
          <button
            className={button}
            disabled={a.busy}
            onClick={() =>
              a.run(async () => {
                await apiSend("PUT", "/api/v1/reporter/settings", { alliance_blacklist_url: url });
                reload();
                return "Saved. It's read within the hour.";
              })
            }
          >
            Save
          </button>
          {data.alliance_blacklist_url && (
            <button className={button} disabled={a.busy} onClick={() => a.run(async () => (await apiSend<{ message: string }>("POST", "/api/v1/reporter/actions/sheet"))?.message)}>
              Read now
            </button>
          )}
        </div>
      ) : (
        <p className="text-xs text-slate-500">Only a superadmin can set or change the sheet link.</p>
      )}
      {data.alliance_blacklist_status && <p className="text-xs text-slate-400">{data.alliance_blacklist_status}</p>}
      {a.view}
    </section>
  );
}

function ThresholdsCard({ data, reload }: { data: Settings; reload: () => void }) {
  const [values, setValues] = useState<Record<string, string>>(() => Object.fromEntries(data.thresholds.map((t) => [t.key, String(t.value)])));
  const [retention, setRetention] = useState(String(data.retention_days));
  const a = useAction();
  const changed = data.thresholds.filter((t) => values[t.key] !== String(t.value));
  return (
    <details className={card}>
      <summary className="cursor-pointer text-sm font-semibold text-slate-200">Thresholds</summary>
      <div className="mt-3 grid gap-2 sm:grid-cols-2">
        {data.thresholds.map((t) => (
          <label key={t.key} className="flex items-center gap-2 text-xs text-slate-300">
            <input className={`${input} w-32 text-right`} inputMode="decimal" value={values[t.key]} onChange={(e) => setValues({ ...values, [t.key]: e.target.value })} />
            <span>
              {t.description}
              {t.value !== t.default && <span className="text-slate-500"> (default {t.default.toLocaleString()})</span>}
            </span>
          </label>
        ))}
        <label className="flex items-center gap-2 text-xs text-slate-300">
          <input className={`${input} w-32 text-right`} inputMode="numeric" value={retention} onChange={(e) => setRetention(e.target.value)} />
          Days a finding is kept after it was last seen (7 to {data.retention_max})
        </label>
      </div>
      <div className="mt-3 flex items-center gap-2">
        <button
          className={button}
          disabled={a.busy}
          onClick={() =>
            a.run(async () => {
              await apiSend("PUT", "/api/v1/reporter/settings", {
                thresholds: Object.fromEntries(changed.map((t) => [t.key, Number(values[t.key])])),
                retention_days: Number(retention),
              });
              reload();
              return "Saved. The next run uses them.";
            })
          }
        >
          Save thresholds
        </button>
        {a.view}
      </div>
    </details>
  );
}

function PatternsCard({ data, reload }: { data: Settings; reload: () => void }) {
  const a = useAction();
  const save = (key: string, patch: { enabled?: boolean; base_score?: number }) =>
    a.run(async () => {
      await apiSend("PUT", `/api/v1/reporter/patterns/${key}`, patch);
      reload();
    });
  return (
    <details className={card}>
      <summary className="cursor-pointer text-sm font-semibold text-slate-200">Report rules</summary>
      <p className="mt-2 text-xs text-slate-400">
        Each rule needs certain findings and adds a score for supporting ones. 80+ is High (very likely), 60+ High (likely), 40+ Medium (possibly); below 40 stays in raw
        findings. Earlier rules take the findings they use.
      </p>
      {a.view}
      <table className="mt-2 w-full text-xs">
        <tbody className="divide-y divide-line/60">
          {data.patterns.map((p) => (
            <tr key={p.key} className="align-top text-slate-300">
              <td className="py-2 pr-2">
                <input type="checkbox" checked={p.enabled} onChange={(e) => save(p.key, { enabled: e.target.checked })} aria-label={`Use ${p.key}`} />
              </td>
              <td className="py-2 pr-3">
                <div className="font-semibold text-slate-100">{p.key}</div>
                <div className="text-slate-500">{p.templates[0]}</div>
              </td>
              <td className="py-2 pr-3 text-slate-400">
                needs {p.requires.join(" or ")}
                {Object.keys(p.boosted_by).length > 0 && <div>boosted by {Object.entries(p.boosted_by).map(([k, v]) => `${k} +${v}`).join(", ")}</div>}
              </td>
              <td className="py-2">
                <input
                  className={`${input} w-16 text-right`}
                  defaultValue={p.base_score}
                  inputMode="numeric"
                  aria-label={`Base score of ${p.key}`}
                  onBlur={(e) => Number(e.target.value) !== p.base_score && save(p.key, { base_score: Number(e.target.value) })}
                />
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </details>
  );
}

/* ------------------------------------------------------------------------ */
/* Blacklist                                                                */
/* ------------------------------------------------------------------------ */

interface Entry {
  id: number;
  source: "alliance" | "sovrel";
  entity_id: number | null;
  entity_type: string;
  name: string;
  main_name: string;
  reason: string;
  added_by: string;
  added_on: string;
  verification: string;
  restriction: number;
  account_id: string | null;
}
interface BlacklistView {
  entries: Entry[];
  counts: Record<string, number>;
  can_manage: boolean;
  restriction_level: number;
}

export function BlacklistPage() {
  const [q, setQ] = useState("");
  const [source, setSource] = useState("");
  const url = `/api/v1/blacklist?${new URLSearchParams({ ...(q.trim() ? { q: q.trim() } : {}), ...(source ? { source } : {}) })}`;
  const { data, error, reload } = useLoad<BlacklistView>(url);
  const [name, setName] = useState("");
  const [reason, setReason] = useState("");
  const [restriction, setRestriction] = useState(0);
  const a = useAction();
  return (
    <Page
      title="Blacklist"
      lead="Blacklisting an account, or a character on the Sovrel blacklist, blocks that character from signing in and ends its sessions. Corporation entries, alliance entries and the alliance sheet do not block sign-in: they flag dealings in reports. Blacklist an account from its Report tab; add anyone else here."
    >
      {data?.can_manage && (
        <section className={`${card} space-y-2`}>
          <h2 className="text-sm font-semibold text-slate-200">Add to the Sovrel blacklist</h2>
          <div className="flex flex-wrap gap-2">
            <input className={`${input} min-w-56 flex-1`} placeholder="Exact character, corporation or alliance name" value={name} onChange={(e) => setName(e.target.value)} />
            <select className={input} value={restriction} onChange={(e) => setRestriction(Number(e.target.value))}>
              {["Reason: anyone who can read the list", "Reason: restricted", "Reason: ultra restricted"].slice(0, data.restriction_level + 1).map((t, i) => (
                <option key={t} value={i}>
                  {t}
                </option>
              ))}
            </select>
          </div>
          <textarea className={`${input} w-full`} rows={2} placeholder="Reason" value={reason} onChange={(e) => setReason(e.target.value)} />
          <button
            className={button}
            disabled={a.busy || !name.trim() || !reason.trim()}
            onClick={() =>
              a.run(async () => {
                const r = await apiSend<{ name: string; kind: string }>("POST", "/api/v1/blacklist", { name, reason, restriction });
                setName("");
                setReason("");
                reload();
                return r ? `Blacklisted ${r.name} (${r.kind}).` : undefined;
              })
            }
          >
            <Ban className="h-3.5 w-3.5" /> Blacklist
          </button>
          {a.view}
        </section>
      )}
      <section className={`${card} space-y-3`}>
        <div className="flex flex-wrap items-center gap-2">
          <input className={`${input} min-w-56 flex-1`} placeholder="Search names" value={q} onChange={(e) => setQ(e.target.value)} />
          <select className={input} value={source} onChange={(e) => setSource(e.target.value)}>
            <option value="">Both lists</option>
            <option value="sovrel">Sovrel ({data?.counts.sovrel ?? 0})</option>
            <option value="alliance">Alliance sheet ({data?.counts.alliance ?? 0})</option>
          </select>
        </div>
        {error && <p className="text-xs text-red-300">{error}</p>}
        {!data ? (
          <Loader2 className="mx-auto h-5 w-5 animate-spin text-slate-500" />
        ) : data.entries.length === 0 ? (
          <p className="text-xs text-slate-500">No entries.</p>
        ) : (
          <ul className="divide-y divide-line/60">
            {data.entries.map((e) => (
              <li key={e.id} className="flex items-start gap-3 py-2 text-sm">
                {e.entity_id ? (
                  <img src={evePortrait(imgKind(e.entity_type), e.entity_id, 32)} alt="" className="h-8 w-8 rounded" />
                ) : (
                  <span className="h-8 w-8 rounded bg-canvas" title="Name not found in EVE" />
                )}
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-2">
                    {e.account_id ? (
                      <Link to={`/account/${e.account_id}?tab=report`} className="font-semibold text-accent hover:underline">
                        {e.name}
                      </Link>
                    ) : (
                      <span className="font-semibold text-slate-100">{e.name}</span>
                    )}
                    <span className="text-[11px] text-slate-500">
                      {e.entity_type} · {e.source === "alliance" ? "alliance sheet" : "Sovrel"}
                      {e.main_name && e.main_name !== e.name && <> · main {e.main_name}</>}
                      {e.added_on && <> · {e.added_on}</>}
                      {e.added_by && <> · by {e.added_by}</>}
                    </span>
                  </div>
                  <p className="text-xs text-slate-400">{e.reason || <em className="text-slate-500">Reason restricted</em>}</p>
                </div>
                {data.can_manage && e.source === "sovrel" && !e.account_id && (
                  <button
                    className="text-slate-500 hover:text-red-300"
                    aria-label={`Remove ${e.name}`}
                    onClick={() =>
                      window.confirm(`Remove ${e.name} from the Sovrel blacklist?`) &&
                      a.run(async () => {
                        await apiSend("DELETE", `/api/v1/blacklist/${e.id}`);
                        reload();
                      })
                    }
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                  </button>
                )}
              </li>
            ))}
          </ul>
        )}
      </section>
    </Page>
  );
}

/* ------------------------------------------------------------------------ */
/* HR queue                                                                 */
/* ------------------------------------------------------------------------ */

interface Applicant {
  account_id: string;
  main_name: string | null;
  main_id: number | null;
  corporation_id: number | null;
  corporation: string | null;
  characters: number;
  registered: string;
  blacklisted: boolean;
  high: number | null;
  medium: number | null;
  background: number | null;
  top: string | null;
  summary_built: string | null;
  status: "new" | "claimed" | "approved" | "rejected";
  claimed_by: string | null;
  claimed_by_me: boolean;
  note: string;
  reviewed_at: string | null;
}
interface Queue {
  applicants: Applicant[];
  can_act: boolean;
  can_view_reports: boolean;
}

const STATUS_STYLE: Record<string, string> = {
  new: "bg-sky-500/15 text-sky-300",
  claimed: "bg-amber-500/15 text-amber-300",
  approved: "bg-emerald-500/15 text-emerald-300",
  rejected: "bg-red-500/15 text-red-300",
};

export function HrQueue() {
  const [status, setStatus] = useState("open");
  const { data, error, reload } = useLoad<Queue>(`/api/v1/hr/applicants?status=${status}`);
  const a = useAction();
  const act = (id: string, action: string) =>
    a.run(async () => {
      const note = action === "approve" || action === "reject" ? window.prompt("Note for the record (optional)") : undefined;
      if (note === null) return;
      await apiSend("POST", `/api/v1/hr/applicants/${id}`, { action, note });
      reload();
    });
  return (
    <Page
      title="HR recruitment queue"
      lead="Everyone signed in who isn't in a member State yet, with their background-check report in brief. Claim one to review it; approving or rejecting is recorded here and in the audit log. Membership itself still follows the State rules."
    >
      <div className="flex flex-wrap gap-1.5">
        {[
          ["open", "Open"],
          ["approved", "Approved"],
          ["rejected", "Rejected"],
          ["all", "All"],
        ].map(([k, t]) => (
          <button key={k} onClick={() => setStatus(k)} className={`rounded-full px-2.5 py-1 text-xs ${status === k ? "bg-accent/15 text-accent" : "text-slate-400 hover:text-slate-200"}`}>
            {t}
          </button>
        ))}
      </div>
      {a.view}
      {error && <p className="text-sm text-red-300">{error}</p>}
      {!data ? (
        <Loader2 className="mx-auto mt-10 h-5 w-5 animate-spin text-slate-500" />
      ) : data.applicants.length === 0 ? (
        <p className={`${card} text-sm text-slate-400`}>Nobody here.</p>
      ) : (
        <ul className="space-y-2">
          {data.applicants.map((p) => (
            <li key={p.account_id} className={`${card} flex flex-wrap items-start gap-3`}>
              {p.main_id && <img src={evePortrait("characters", p.main_id, 64)} alt="" className="h-10 w-10 rounded-xl" />}
              <div className="min-w-0 flex-1 space-y-1">
                <div className="flex flex-wrap items-center gap-2">
                  {data.can_view_reports ? (
                    <Link to={`/account/${p.account_id}?tab=report`} className="font-semibold text-slate-100 hover:text-accent">
                      {p.main_name ?? "Unknown"}
                    </Link>
                  ) : (
                    <span className="font-semibold text-slate-100">{p.main_name ?? "Unknown"}</span>
                  )}
                  <span className={`rounded-full px-2 py-0.5 text-[11px] ${STATUS_STYLE[p.status]}`}>
                    {p.status}
                    {p.claimed_by && ` · ${p.claimed_by}`}
                  </span>
                  {p.blacklisted && <span className="rounded-full bg-red-500/20 px-2 py-0.5 text-[11px] font-semibold text-red-200">Blacklisted</span>}
                  {(p.high ?? 0) > 0 && <span className="rounded-full bg-red-500/15 px-2 py-0.5 text-[11px] text-red-300">{p.high} High</span>}
                  {(p.medium ?? 0) > 0 && <span className="rounded-full bg-amber-500/15 px-2 py-0.5 text-[11px] text-amber-300">{p.medium} Medium</span>}
                </div>
                <p className="text-xs text-slate-400">
                  {p.corporation ?? "—"} · {p.characters} character{p.characters === 1 ? "" : "s"} · signed up {when(p.registered)}
                  {!p.summary_built && " · not checked yet"}
                </p>
                {p.top && <p className="text-xs text-slate-300">{p.top}</p>}
                {p.note && <p className="text-xs text-slate-500">Note: {p.note}</p>}
              </div>
              {data.can_act && (
                <div className="flex flex-wrap gap-1.5">
                  {p.status === "new" && (
                    <button className={button} disabled={a.busy} onClick={() => act(p.account_id, "claim")}>
                      Claim
                    </button>
                  )}
                  {p.status === "claimed" && p.claimed_by_me && (
                    <>
                      <button className={button} disabled={a.busy} onClick={() => act(p.account_id, "approve")}>
                        Approve
                      </button>
                      <button className={button} disabled={a.busy} onClick={() => act(p.account_id, "reject")}>
                        Reject
                      </button>
                      <button className={button} disabled={a.busy} onClick={() => act(p.account_id, "release")}>
                        Release
                      </button>
                    </>
                  )}
                  {(p.status === "approved" || p.status === "rejected") && (
                    <button className={button} disabled={a.busy} onClick={() => act(p.account_id, "reopen")}>
                      Reopen
                    </button>
                  )}
                </div>
              )}
            </li>
          ))}
        </ul>
      )}
    </Page>
  );
}
