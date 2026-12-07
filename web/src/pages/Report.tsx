// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { Fragment, useCallback, useEffect, useState } from "react";
import { Link } from "react-router-dom";
import { Ban, Check, ChevronRight, ExternalLink, Loader2, RotateCcw, ShieldAlert, X } from "lucide-react";
import { apiGet, apiSend, errorMessage } from "../lib/api";
import { Loading, Note, ago, card, date, input, td, th } from "./Account";

/* Types: mirror crates/core-api/src/reporter/{report,api}.rs */

interface BlacklistEntry {
  id: number;
  source: string;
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
interface EntityRef {
  kind: string;
  id: number;
  account_id: string | null;
}
export interface ReportItem {
  pattern: string;
  severity: "high" | "medium";
  confidence: string;
  score: number;
  names: string[];
  text: string;
  ask: string;
  clears: string;
  finding_ids: number[];
  latest: string | null;
  blacklist: BlacklistEntry[];
  entities: Record<string, EntityRef>;
}
interface Report {
  items: ReportItem[];
  background: ReportItem[];
  coverage: string[];
  raw_only: number;
  applicant: boolean;
  window_days: number | null;
  background_days: number | null;
  older: number;
  verdict: string;
}
interface ReportView {
  report: Report;
  blacklisted_at: string | null;
  can_blacklist: boolean;
  can_review: boolean;
  last_run_at: string | null;
  review: { status: string; claimed_by: string | null; note: string; updated_at: string } | null;
}
interface Finding {
  id: number;
  check_name: string;
  character_name: string | null;
  subject_id: number | null;
  severity: number;
  evidence: Record<string, unknown> & { subject?: { name?: string }; window?: { start?: string; end?: string }; amount?: number | null };
  first_seen: string;
  last_seen: string;
  status: "new" | "expected" | "dismissed";
  status_note: string;
}

const SEVERITY_STYLE: Record<string, string> = {
  high: "border-red-500/40 bg-red-500/10 text-red-300",
  medium: "border-amber-500/40 bg-amber-500/10 text-amber-200",
};
const RESTRICTION = ["Anyone who can read the blacklist", "Restricted", "Ultra restricted"];
const CHECK_LABEL: Record<string, string> = {
  isk_with_unregistered: "ISK or items with someone off this account",
  donor_burst: "Several payers at once",
  liquidation_then_outflow: "Sold off, then sent away",
  contract_with_unregistered: "Contract with someone off this account",
  corp_hopping: "Short corporation stay",
  hostile_corp_history: "Past hostile corporation",
  hostile_mail: "Mail with a hostile",
  shared_watched_contact: "Contact watched on several characters",
  watched_contact_single: "Watched contact",
  hostile_standings: "Positive standing to a hostile",
  hostile_membership: "In a hostile group",
  audit_health: "Data coverage",
  fresh_character: "New character",
  shared_corp_history: "Joined corporations together",
  counterparty_corp_cluster: "Counterparties in one corporation",
  awox_kill: "Kill on our side",
  hostile_fleet: "Flew with hostiles",
};
const severityName = (s: number) => (s >= 30 ? "high" : s >= 20 ? "medium" : "low");

/** EveWho / zKillboard for a name the report mentions; Sovrel's own page for a character on another account. */
function EntityLink({ name, e }: { name: string; e: EntityRef }) {
  if (e.account_id)
    return (
      <Link to={`/account/${e.account_id}?tab=report`} className="text-accent hover:underline">
        {name}
      </Link>
    );
  const kind = e.kind === "corporation" ? "corporation" : e.kind === "alliance" ? "alliance" : "character";
  return (
    <a href={`https://zkillboard.com/${kind}/${e.id}/`} target="_blank" rel="noreferrer noopener" className="inline-flex items-center gap-0.5 text-slate-300 hover:text-accent">
      {name}
      <ExternalLink className="h-3 w-3" />
    </a>
  );
}

export function ReportTab({ accountId }: { accountId: string }) {
  const [windowDays, setWindowDays] = useState<number | null>(null);
  const [data, setData] = useState<ReportView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [nonce, setNonce] = useState(0);
  const reload = useCallback(() => setNonce((n) => n + 1), []);

  useEffect(() => {
    let live = true;
    setError(null);
    apiGet<ReportView>(`/api/v1/accounts/${accountId}/report${windowDays ? `?window_days=${windowDays}` : ""}`)
      .then((d) => live && setData(d))
      .catch((e) => live && setError(errorMessage(e)));
    return () => {
      live = false;
    };
  }, [accountId, windowDays, nonce]);

  if (error) return <Note>{error}</Note>;
  if (!data) return <Loading />;
  const r = data.report;

  return (
    <div className="space-y-4">
      {data.blacklisted_at && (
        <div className="flex items-start gap-2 rounded-xl border border-red-500/40 bg-red-500/10 px-4 py-3 text-sm text-red-200">
          <Ban className="mt-0.5 h-4 w-4 shrink-0" />
          <span>
            Blacklisted on {date(data.blacklisted_at)}. Its characters can't sign in, and it stays in the default State.
          </span>
        </div>
      )}

      <section className={`${card} flex flex-wrap items-center gap-4`}>
        <ShieldAlert className="h-6 w-6 text-accent" />
        <div className="min-w-0 flex-1">
          <h2 className="text-base font-semibold text-slate-100">{r.verdict}</h2>
          <p className="text-xs text-slate-400">
            {r.applicant
              ? "Applicant: everything on record counts."
              : `Member: activity in the last ${r.window_days} days counts${r.older ? ` (${r.older} older findings left out)` : ""}.`}{" "}
            Checks last ran {ago(data.last_run_at)}. Built from stored findings when you open it; every view is in the audit log.
          </p>
          {data.review && (
            <p className="mt-1 text-xs text-slate-400">
              HR review: <strong className="text-slate-200">{data.review.status}</strong>
              {data.review.claimed_by && <> by {data.review.claimed_by}</>}
              {data.review.note && <> · {data.review.note}</>}
            </p>
          )}
        </div>
        {!r.applicant && (
          <label className="flex items-center gap-2 text-xs text-slate-400">
            Window
            <select className={input} value={windowDays ?? ""} onChange={(e) => setWindowDays(e.target.value ? Number(e.target.value) : null)}>
              <option value="">Default ({r.window_days} days)</option>
              {[30, 90, 180, 365].map((d) => (
                <option key={d} value={d}>
                  {d} days
                </option>
              ))}
            </select>
          </label>
        )}
        {data.can_blacklist && <BlacklistButton accountId={accountId} blacklisted={!!data.blacklisted_at} done={reload} />}
      </section>

      {r.items.length === 0 && <Note>Nothing in the report. Raw findings below still list everything the checks recorded.</Note>}
      {r.items.map((item) => (
        <ItemCard key={item.pattern + item.names.join("|")} item={item} done={reload} canReview={data.can_review} />
      ))}

      {r.background.length > 0 && (
        <details className={card}>
          <summary className="cursor-pointer text-sm text-slate-300">
            Background: {r.background.length} item{r.background.length === 1 ? "" : "s"} older than {r.background_days} days (not counted in the verdict)
          </summary>
          <div className="mt-3 space-y-3">
            {r.background.map((item) => (
              <ItemCard key={item.pattern + item.names.join("|")} item={item} done={reload} canReview={data.can_review} />
            ))}
          </div>
        </details>
      )}

      {r.coverage.length > 0 && (
        <section className={card}>
          <h3 className="text-sm font-semibold text-slate-200">What couldn't be checked</h3>
          <ul className="mt-2 list-disc space-y-1 pl-5 text-xs text-slate-400">
            {r.coverage.map((c) => (
              <li key={c}>{c}</li>
            ))}
          </ul>
        </section>
      )}

      <RawFindings accountId={accountId} rawOnly={r.raw_only} nonce={nonce} done={reload} canReview={data.can_review} />
    </div>
  );
}

function ItemCard({ item, done, canReview }: { item: ReportItem; done: () => void; canReview: boolean }) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const mark = async (status: "expected" | "dismissed") => {
    const note = window.prompt(status === "expected" ? "Why is this expected? (optional)" : "Why dismiss it? (optional)") ?? null;
    if (note === null) return;
    setBusy(true);
    setError(null);
    try {
      for (const id of item.finding_ids) await apiSend("POST", `/api/v1/reporter/findings/${id}/status`, { status, note });
      done();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };
  const named = Object.entries(item.entities);
  return (
    <article className={`${card} space-y-2`}>
      <div className="flex flex-wrap items-center gap-2">
        <span className={`rounded-full border px-2 py-0.5 text-[11px] font-semibold uppercase ${SEVERITY_STYLE[item.severity]}`}>{item.severity}</span>
        <span className="text-[11px] text-slate-500">
          {item.confidence} · score {item.score}
          {item.latest && <> · latest {date(item.latest)}</>}
        </span>
        <span className="flex-1" />
        {canReview && (
          <>
            <button disabled={busy} onClick={() => mark("expected")} className="inline-flex items-center gap-1 rounded-lg border border-line px-2 py-1 text-xs text-slate-300 hover:text-slate-100">
              <Check className="h-3.5 w-3.5" /> Expected
            </button>
            <button disabled={busy} onClick={() => mark("dismissed")} className="inline-flex items-center gap-1 rounded-lg border border-line px-2 py-1 text-xs text-slate-300 hover:text-slate-100">
              <X className="h-3.5 w-3.5" /> Dismiss
            </button>
          </>
        )}
      </div>
      <p className="text-sm leading-relaxed text-slate-100">{item.text}</p>
      {item.ask && <p className="text-xs text-slate-300">Ask: {item.ask}</p>}
      {item.clears && <p className="text-xs text-slate-500">{item.clears}</p>}
      {item.blacklist.length > 0 && (
        <ul className="space-y-1 rounded-lg border border-red-500/30 bg-red-500/5 p-2 text-xs text-slate-300">
          {item.blacklist.map((b) => (
            <li key={b.id}>
              <strong>{b.name}</strong> ({b.source === "alliance" ? "alliance blacklist" : "Sovrel blacklist"}
              {b.added_on && <>, {b.added_on}</>}
              {b.added_by && <>, by {b.added_by}</>}): {b.reason || <em className="text-slate-500">reason restricted</em>}
            </li>
          ))}
        </ul>
      )}
      {named.length > 0 && (
        <p className="flex flex-wrap gap-x-3 gap-y-1 text-xs">
          {named.map(([name, e]) => (
            <EntityLink key={name} name={name} e={e} />
          ))}
        </p>
      )}
      {error && <p className="text-xs text-red-300">{error}</p>}
    </article>
  );
}

function BlacklistButton({ accountId, blacklisted, done }: { accountId: string; blacklisted: boolean; done: () => void }) {
  const [open, setOpen] = useState(false);
  const [reason, setReason] = useState("");
  const [restriction, setRestriction] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const send = async (method: "POST" | "DELETE") => {
    setBusy(true);
    setError(null);
    try {
      await apiSend(method, `/api/v1/accounts/${accountId}/blacklist`, method === "POST" ? { reason, restriction } : undefined);
      setOpen(false);
      done();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };
  if (blacklisted)
    return (
      <button
        disabled={busy}
        onClick={() => window.confirm("Lift the blacklisting? Its characters can sign in again and its State is re-checked.") && send("DELETE")}
        className="inline-flex items-center gap-1 rounded-lg border border-line px-3 py-1.5 text-xs text-slate-200 hover:border-accent"
      >
        <RotateCcw className="h-3.5 w-3.5" /> Lift blacklisting
      </button>
    );
  return (
    <div className="w-full sm:w-auto">
      {!open ? (
        <button onClick={() => setOpen(true)} className="inline-flex items-center gap-1 rounded-lg border border-red-500/40 px-3 py-1.5 text-xs text-red-200 hover:bg-red-500/10">
          <Ban className="h-3.5 w-3.5" /> Blacklist account
        </button>
      ) : (
        <div className="space-y-2 rounded-xl border border-red-500/40 p-3">
          <p className="text-xs text-slate-300">
            Signs the account out, removes its groups, keeps it in the default State and stops every character on it from signing in again.
          </p>
          <textarea className={`${input} w-full`} rows={3} placeholder="Reason (kept with the entry)" value={reason} onChange={(e) => setReason(e.target.value)} />
          <select className={input} value={restriction} onChange={(e) => setRestriction(Number(e.target.value))}>
            {RESTRICTION.map((t, i) => (
              <option key={t} value={i}>
                Reason readable by: {t}
              </option>
            ))}
          </select>
          {error && <p className="text-xs text-red-300">{error}</p>}
          <div className="flex gap-2">
            <button disabled={busy || !reason.trim()} onClick={() => send("POST")} className="rounded-lg bg-red-600 px-3 py-1.5 text-xs font-semibold text-white disabled:opacity-50">
              {busy ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : "Blacklist"}
            </button>
            <button onClick={() => setOpen(false)} className="rounded-lg border border-line px-3 py-1.5 text-xs text-slate-300">
              Cancel
            </button>
          </div>
        </div>
      )}
    </div>
  );
}

function RawFindings({ accountId, rawOnly, nonce, done, canReview }: { accountId: string; rawOnly: number; nonce: number; done: () => void; canReview: boolean }) {
  const [open, setOpen] = useState(false);
  const [status, setStatus] = useState("all");
  const [rows, setRows] = useState<Finding[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [shown, setShown] = useState<number | null>(null);

  useEffect(() => {
    if (!open) return;
    let live = true;
    apiGet<Finding[]>(`/api/v1/accounts/${accountId}/findings?status=${status}`)
      .then((d) => live && setRows(d))
      .catch((e) => live && setError(errorMessage(e)));
    return () => {
      live = false;
    };
  }, [open, status, accountId, nonce]);

  const restore = async (id: number) => {
    try {
      await apiSend("POST", `/api/v1/reporter/findings/${id}/status`, { status: "new", note: "" });
      done();
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  return (
    <details className={card} onToggle={(e) => setOpen((e.target as HTMLDetailsElement).open)}>
      <summary className="cursor-pointer text-sm text-slate-300">
        Raw findings{rawOnly ? ` (${rawOnly} not in the report)` : ""}
      </summary>
      <div className="mt-3 space-y-2">
        <select className={input} value={status} onChange={(e) => setStatus(e.target.value)}>
          <option value="all">All</option>
          <option value="new">Open</option>
          <option value="expected">Marked expected</option>
          <option value="dismissed">Dismissed</option>
        </select>
        {error && <p className="text-xs text-red-300">{error}</p>}
        {!rows ? (
          <Loading />
        ) : rows.length === 0 ? (
          <p className="text-xs text-slate-500">None.</p>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full text-xs">
              <thead>
                <tr>
                  <th className={th}>Check</th>
                  <th className={th}>Severity</th>
                  <th className={th}>Character</th>
                  <th className={th}>About</th>
                  <th className={th}>When</th>
                  <th className={th}>Status</th>
                  <th className={th} />
                </tr>
              </thead>
              <tbody>
                {rows.map((f) => (
                  <Fragment key={f.id}>
                    <tr className="border-t border-line/60 text-slate-300">
                      <td className={td}>{CHECK_LABEL[f.check_name] ?? f.check_name}</td>
                      <td className={td}>{severityName(f.severity)}</td>
                      <td className={td}>{f.character_name ?? "—"}</td>
                      <td className={td}>{f.evidence.subject?.name ?? "—"}</td>
                      <td className={td}>{date(f.evidence.window?.end ?? f.evidence.window?.start ?? f.last_seen)}</td>
                      <td className={td}>
                        {f.status === "new" ? "open" : f.status}
                        {f.status_note && <span className="text-slate-500"> · {f.status_note}</span>}
                      </td>
                      <td className={`${td} whitespace-nowrap text-right`}>
                        {canReview && f.status !== "new" && (
                          <button onClick={() => restore(f.id)} className="mr-2 text-slate-400 hover:text-slate-100" title="Back into the report">
                            <RotateCcw className="inline h-3.5 w-3.5" />
                          </button>
                        )}
                        <button onClick={() => setShown(shown === f.id ? null : f.id)} className="text-slate-400 hover:text-slate-100" title="Evidence">
                          <ChevronRight className={`inline h-3.5 w-3.5 transition-transform ${shown === f.id ? "rotate-90" : ""}`} />
                        </button>
                      </td>
                    </tr>
                    {shown === f.id && (
                      <tr>
                        <td colSpan={7} className="pb-2">
                          {/* Player-written text in here is shown as plain text, never as markup. */}
                          <pre className="max-h-72 overflow-auto rounded-lg bg-canvas p-2 text-[11px] text-slate-400">{JSON.stringify(f.evidence, null, 2)}</pre>
                        </td>
                      </tr>
                    )}
                  </Fragment>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </div>
    </details>
  );
}
