// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useCallback, useEffect, useState } from "react";
import { useSearchParams } from "react-router-dom";
import { AlertTriangle, CheckCircle2, Landmark, Unplug, X } from "lucide-react";
import { apiGet, apiSend, errorMessage } from "../lib/api";
import { evePortrait } from "../lib/eveImages";
import { OrgLogo } from "../components/OrgLogo";
import { PAGE_SIZE, Pager } from "../components/Pager";
import { Chip, Loading, Note, QueryBox, WalletBreakdown, ago, card, dateTime, date, input, isk, refLabel, td, th } from "./Account";
import type { Go } from "./Account";

/** Mirrors crates/core-api/src/corp_wallet.rs. */
interface Unit {
  id: string;
  kind: "coalition" | "alliance" | "corporation";
  name: string;
  eve_id: number | null;
  parent_id: string | null;
}
interface Corp {
  unit_id: string;
  corporation_id: number;
  name: string;
  character_id: number | null;
  character_name: string | null;
  connected_at: string | null;
  fetched_at: string | null;
  last_error: string | null;
  balances: [number, number][];
}
interface CorpWallet {
  unit: Unit;
  corporations: Corp[];
  shown: number[];
  division: number | null;
  view: "breakdown" | "journal" | "parties";
  days: number;
  by_type: { ref_type: string; income: number; spent: number; entries: number; top: [number, number][] }[];
  daily: { day: string; income: number; spent: number }[];
  journal: {
    corporation_id: number;
    division: number;
    ref_id: number;
    date: string;
    ref_type: string;
    amount: number | null;
    balance: number | null;
    first_party_id: number | null;
    second_party_id: number | null;
    description: string;
    reason: string | null;
  }[];
  parties: { party_id: number; received: number; sent: number; entries: number; last_date: string }[];
  ref_types: string[];
  total: number;
  page: number;
  names: Record<string, string>;
  keep_days: number;
  policy_version: string;
}

const CONNECT_ERRORS: Record<string, string> = {
  not_corp: "Only a corporation's wallet can be connected.",
  not_leader: "You need to lead that corporation (or a page above it) to connect its wallet.",
  wrong_corp: "The character you signed in with isn't in that corporation. Sign in with a character who is.",
  not_granted: "EVE didn't grant permission to read the corporation wallet. Try again and leave every box ticked.",
  not_role: "That character needs the Director, Accountant or Junior Accountant role in the corporation. A CEO can connect it too.",
  failed: "Something went wrong while connecting. Try again in a minute.",
};

const division = (d: number) => (d === 1 ? "Master wallet" : `Division ${d}`);
const sum = (c: Corp) => c.balances.reduce((n, [, b]) => n + b, 0);

export function Wallets() {
  const [params, setParams] = useSearchParams();
  const [leads, setLeads] = useState<Unit[] | null>(null);
  const [data, setData] = useState<CorpWallet | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [connecting, setConnecting] = useState<Corp | null>(null);
  const [reload, setReload] = useState(0);
  const unitId = params.get("unit") ?? leads?.[0]?.id ?? null;
  const view = params.get("view") ?? "breakdown";
  const page = Number(params.get("page") ?? 0);

  useEffect(() => {
    apiGet<{ leads: Unit[] }>("/api/v1/org")
      .then((o) => {
        const order = { coalition: 0, alliance: 1, corporation: 2 };
        setLeads([...o.leads].sort((a, b) => order[a.kind] - order[b.kind] || a.name.localeCompare(b.name)));
      })
      .catch((e) => setError(errorMessage(e)));
  }, []);

  const query = new URLSearchParams();
  for (const k of ["corp", "division", "view", "days", "q", "ref_type", "page"]) {
    const v = params.get(k);
    if (v) query.set(k, v);
  }
  const url = unitId ? `/api/v1/leadership/units/${unitId}/wallet?${query}` : null;
  useEffect(() => {
    if (!url) return;
    let live = true;
    apiGet<CorpWallet>(url)
      .then((d) => live && setData(d))
      .catch((e) => live && setError(errorMessage(e)));
    return () => {
      live = false;
    };
  }, [url, reload]);

  /** Changes the query string; filters reset unless kept. The page and the connect notice stay. */
  const go: Go = useCallback(
    (changes, keep = false) => {
      const next = new URLSearchParams(keep ? params : undefined);
      if (!keep) {
        for (const k of ["unit", "corp", "division"]) {
          const v = params.get(k);
          if (v) next.set(k, v);
        }
      }
      next.delete("connected");
      next.delete("wallet_error");
      for (const [k, v] of Object.entries(changes)) {
        if (v === null || v === "") next.delete(k);
        else next.set(k, String(v));
      }
      if (next.toString() !== params.toString()) setParams(next);
    },
    [params, setParams],
  );

  const disconnect = async (c: Corp) => {
    if (!confirm(`Stop reading ${c.name}'s wallet? Sovrel deletes the balances and journal it stored for it.`)) return;
    try {
      await apiSend("DELETE", `/api/v1/leadership/units/${c.unit_id}/wallet`);
      setReload((n) => n + 1);
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  if (error) return <div className="mx-auto max-w-3xl rounded-2xl border border-line bg-surface p-6 text-sm text-slate-300">{error}</div>;
  if (leads && leads.length === 0)
    return (
      <div className="mx-auto max-w-3xl rounded-2xl border border-line bg-surface p-6 text-sm text-slate-300">
        You don't lead any page. CEOs, directors and leadership groups set on Admin → Organisation see their corporation wallets here.
      </div>
    );

  const name = (id: number | null) => (id == null ? "—" : (data?.names[id] ?? data?.corporations.find((c) => c.corporation_id === id)?.name ?? `#${id}`));
  const corpName = (id: number) => data?.corporations.find((c) => c.corporation_id === id)?.name ?? `#${id}`;
  const amount = (n: number | null) =>
    n == null ? "—" : <span className={n < 0 ? "text-red-300" : "text-emerald-300"}>{`${n < 0 ? "−" : "+"}${isk(Math.abs(n))}`}</span>;
  const picked = params.get("corp") ? Number(params.get("corp")) : null;
  const single = data && data.shown.length === 1 ? data.corporations.find((c) => c.corporation_id === data.shown[0]) : undefined;
  const connected = data?.corporations.filter((c) => c.character_id != null) ?? [];
  const notice = params.get("connected") ? "connected" : params.get("wallet_error");

  return (
    <div className="nx-quick mx-auto max-w-7xl space-y-5">
      <header className="flex flex-wrap items-center gap-3">
        {data && <OrgLogo unit={data.unit} />}
        <div className="flex-1">
          <h1 className="text-xl font-bold text-slate-100">Corporation wallets</h1>
          <p className="text-xs text-slate-400">
            {data?.unit.kind === "corporation"
              ? "Where the corporation's ISK came from and where it went."
              : "Every connected corporation below this page, added together. Pick one to see it on its own."}
          </p>
        </div>
        {leads && leads.length > 1 && (
          <select value={unitId ?? ""} onChange={(e) => setParams(new URLSearchParams({ unit: e.target.value }))} className={input} aria-label="Page">
            {leads.map((u) => (
              <option key={u.id} value={u.id}>
                {u.kind === "coalition" ? "" : u.kind === "alliance" ? "· " : "·· "}
                {u.name}
              </option>
            ))}
          </select>
        )}
      </header>

      {notice && (
        <div
          className={`flex items-start gap-2 rounded-xl border px-4 py-3 text-sm ${notice === "connected" ? "border-emerald-500/30 bg-emerald-500/10 text-emerald-200" : "border-amber-500/30 bg-amber-500/10 text-amber-200"}`}
        >
          {notice === "connected" ? <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0" /> : <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" />}
          <span className="flex-1">
            {notice === "connected" ? "Wallet connected. Sovrel reads it within a few minutes, then every hour." : (CONNECT_ERRORS[notice] ?? CONNECT_ERRORS.failed)}
          </span>
          <button onClick={() => go({}, true)} className="text-current/70 hover:text-current" aria-label="Dismiss">
            <X className="h-4 w-4" />
          </button>
        </div>
      )}

      {!data ? (
        <Loading />
      ) : data.corporations.length === 0 ? (
        <Note>There are no corporations on this page yet. Admins add them on Admin → Organisation.</Note>
      ) : (
        <>
          <section className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
            {data.corporations.map((c) => {
              const on = picked === c.corporation_id;
              return (
                <div key={c.corporation_id} className={`${card} ${on ? "border-accent/60" : ""}`}>
                  <button
                    className="flex w-full items-center gap-2 text-left"
                    onClick={() => go({ corp: on ? null : c.corporation_id, division: null, page: null }, true)}
                    disabled={data.corporations.length === 1}
                    title={data.corporations.length > 1 ? (on ? "Show every corporation" : "Show only this corporation") : undefined}
                  >
                    <img src={evePortrait("corporations", c.corporation_id, 32)} alt="" className="h-7 w-7 rounded" />
                    <span className="flex-1 truncate text-sm font-semibold text-slate-100">{c.name}</span>
                    {c.character_id != null && <span className="font-mono-tabular text-sm text-slate-100">{c.balances.length ? `${isk(sum(c))} ISK` : "—"}</span>}
                  </button>
                  <div className="mt-2 text-[11px] text-slate-500">
                    {c.character_id == null ? (
                      "Not connected"
                    ) : (
                      <>
                        Read with {c.character_name} · {c.fetched_at ? `updated ${ago(c.fetched_at)}` : "waiting for the first read"}
                      </>
                    )}
                  </div>
                  {c.last_error && (
                    <p className="mt-1.5 flex items-start gap-1.5 text-[11px] text-amber-300">
                      <AlertTriangle className="mt-px h-3.5 w-3.5 shrink-0" /> {c.last_error}
                    </p>
                  )}
                  <div className="mt-3 flex gap-2">
                    <button onClick={() => setConnecting(c)} className="inline-flex items-center gap-1.5 rounded-full border border-line px-3 py-1 text-xs text-slate-300 hover:text-slate-100">
                      <Landmark className="h-3.5 w-3.5" /> {c.character_id == null ? "Connect wallet" : "Reconnect"}
                    </button>
                    {c.character_id != null && (
                      <button onClick={() => disconnect(c)} className="inline-flex items-center gap-1.5 rounded-full px-3 py-1 text-xs text-slate-500 hover:text-red-300">
                        <Unplug className="h-3.5 w-3.5" /> Disconnect
                      </button>
                    )}
                  </div>
                </div>
              );
            })}
          </section>

          {connected.length === 0 ? (
            <Note>
              No wallet is connected yet. A director or accountant of the corporation clicks <strong>Connect wallet</strong> and signs in with EVE once; Sovrel then reads it every hour.
            </Note>
          ) : (
            <>
              {single && single.balances.length > 0 && (
                <div className="flex flex-wrap items-center gap-2">
                  <Chip active={data.division == null} onClick={() => go({ division: null, page: null }, true)}>
                    All divisions · {isk(sum(single))}
                  </Chip>
                  {single.balances.map(([d, b]) => (
                    <Chip key={d} active={data.division === d} onClick={() => go({ division: d, page: null }, true)}>
                      {division(d)} · {isk(b)}
                    </Chip>
                  ))}
                </div>
              )}

              <div className="flex flex-wrap items-center gap-2">
                {(
                  [
                    ["breakdown", "Breakdown"],
                    ["journal", "Journal"],
                    ["parties", "Who ISK moved to and from"],
                  ] as const
                ).map(([k, label]) => (
                  <Chip key={k} active={view === k} onClick={() => go({ view: k === "breakdown" ? null : k, ref_type: null, q: null, page: null, days: null })}>
                    {label}
                  </Chip>
                ))}
                <span className="flex-1" />
                {view === "journal" && <QueryBox key={`${unitId}-${picked ?? "all"}`} params={params} go={go} placeholder="Find in description or reason" />}
                {view !== "breakdown" && (
                  <select className={input} value={params.get("ref_type") ?? ""} onChange={(e) => go({ ref_type: e.target.value || null, page: null }, true)}>
                    <option value="">All entry types</option>
                    {data.ref_types.map((r) => (
                      <option key={r} value={r}>
                        {refLabel(r)}
                      </option>
                    ))}
                  </select>
                )}
              </div>

              {data.view === "breakdown" ? (
                <WalletBreakdown data={data} name={name} go={go} />
              ) : (
                <section className={card}>
                  <div className="overflow-x-auto">
                    {data.view === "journal" && (
                      <table className="w-full text-sm">
                        <thead>
                          <tr className="border-b border-line">
                            <th className={th}>When</th>
                            {data.shown.length > 1 && <th className={th}>Corporation</th>}
                            <th className={th}>Division</th>
                            <th className={th}>Type</th>
                            <th className={th}>Description</th>
                            <th className={`${th} text-right`}>Amount</th>
                            <th className={`${th} text-right`}>Balance</th>
                          </tr>
                        </thead>
                        <tbody>
                          {data.journal.map((j) => (
                            <tr key={`${j.corporation_id}-${j.division}-${j.ref_id}`} className="border-b border-line/50 align-top">
                              <td className={`${td} text-xs whitespace-nowrap text-slate-400`}>{dateTime(j.date)}</td>
                              {data.shown.length > 1 && <td className={`${td} text-xs text-slate-400`}>{corpName(j.corporation_id)}</td>}
                              <td className={`${td} text-xs text-slate-400`}>{division(j.division)}</td>
                              <td className={`${td} text-xs text-slate-300`}>{refLabel(j.ref_type)}</td>
                              <td className={`${td} text-xs text-slate-300`}>
                                {j.description}
                                {j.reason && <span className="block text-slate-500">“{j.reason}”</span>}
                                <span className="block text-[11px] text-slate-500">
                                  {name(j.first_party_id)} → {name(j.second_party_id)}
                                </span>
                              </td>
                              <td className={`${td} text-right font-mono-tabular`}>{amount(j.amount)}</td>
                              <td className={`${td} text-right font-mono-tabular text-slate-400`}>{j.balance != null ? isk(j.balance) : "—"}</td>
                            </tr>
                          ))}
                        </tbody>
                      </table>
                    )}
                    {data.view === "parties" && (
                      <table className="w-full text-sm">
                        <thead>
                          <tr className="border-b border-line">
                            <th className={th}>Counterparty</th>
                            <th className={`${th} text-right`}>Received</th>
                            <th className={`${th} text-right`}>Sent</th>
                            <th className={`${th} text-right`}>Entries</th>
                            <th className={th}>Last</th>
                          </tr>
                        </thead>
                        <tbody>
                          {data.parties.map((p) => (
                            <tr key={p.party_id} className="border-b border-line/50">
                              <td className={`${td} text-slate-200`}>{name(p.party_id)}</td>
                              <td className={`${td} text-right font-mono-tabular text-emerald-300`}>{p.received ? isk(p.received) : "—"}</td>
                              <td className={`${td} text-right font-mono-tabular text-red-300`}>{p.sent ? isk(p.sent) : "—"}</td>
                              <td className={`${td} text-right font-mono-tabular text-slate-400`}>{p.entries}</td>
                              <td className={`${td} text-xs text-slate-400`}>{date(p.last_date)}</td>
                            </tr>
                          ))}
                        </tbody>
                      </table>
                    )}
                    {data.total === 0 && <p className="py-6 text-center text-xs text-slate-500">Nothing here yet.</p>}
                  </div>
                  <Pager page={page} pages={Math.max(1, Math.ceil(data.total / PAGE_SIZE))} total={data.total} setPage={(p) => go({ page: p || null }, true)} />
                  <p className="mt-2 text-[11px] text-slate-500">
                    EVE shows the last 30 days of journal; Sovrel keeps entries for {data.keep_days} days from when it first read them.
                  </p>
                </section>
              )}
            </>
          )}
        </>
      )}

      {connecting && data && <ConnectDialog corp={connecting} policyVersion={data.policy_version} onClose={() => setConnecting(null)} />}
    </div>
  );
}

/** Explains what connecting does, then posts to /sso/start like the disclosure screen. */
function ConnectDialog({ corp, policyVersion, onClose }: { corp: Corp; policyVersion: string; onClose: () => void }) {
  return (
    <div className="fixed inset-0 z-50 grid place-items-center overflow-y-auto bg-slate-950/80 p-4 backdrop-blur-sm" role="dialog" aria-modal="true" aria-labelledby="connect-title">
      <form method="post" action="/sso/start" className="nx-rise w-full max-w-lg rounded-2xl border border-line bg-surface text-left">
        <header className="flex items-start gap-3 border-b border-line px-6 py-5">
          <img src={evePortrait("corporations", corp.corporation_id, 64)} alt="" className="h-10 w-10 rounded-lg" />
          <div className="flex-1">
            <h2 id="connect-title" className="text-base font-bold text-slate-100">
              Connect {corp.name}'s wallet
            </h2>
            <p className="mt-0.5 text-xs text-slate-400">You'll sign in with EVE once, as a character who can see the wallet in game.</p>
          </div>
          <button type="button" onClick={onClose} className="rounded-md p-1 text-slate-500 hover:text-slate-200" aria-label="Close">
            <X className="h-4 w-4" />
          </button>
        </header>
        <div className="space-y-3 px-6 py-5 text-sm text-slate-300">
          <p>
            Pick a character in <strong>{corp.name}</strong> with the <strong>Accountant</strong>, <strong>Junior Accountant</strong> or <strong>Director</strong> role. EVE won't show the
            wallet to anyone else.
          </p>
          <ul className="list-disc space-y-1 pl-5 text-xs text-slate-400">
            <li>Sovrel reads the balance of all seven divisions and their journal every hour.</li>
            <li>Leaders of {corp.name} and of the pages above it can see it here. Nobody else can.</li>
            <li>The character is added to your Sovrel account if it isn't already.</li>
            <li>Disconnecting stops the reads and deletes what Sovrel stored. Both are written to the audit log.</li>
          </ul>
        </div>
        <input type="hidden" name="policy_version" value={policyVersion} />
        <input type="hidden" name="link" value="1" />
        <input type="hidden" name="corp_wallet" value={corp.unit_id} />
        <footer className="flex justify-end gap-2 border-t border-line px-6 py-4">
          <button type="button" onClick={onClose} className="rounded-full px-4 py-2 text-sm text-slate-400 hover:text-slate-200">
            Cancel
          </button>
          <button type="submit" className="inline-flex items-center gap-1.5 rounded-full bg-accent px-4 py-2 text-sm font-semibold text-slate-950 hover:brightness-110">
            <Landmark className="h-4 w-4" /> Sign in with EVE
          </button>
        </footer>
      </form>
    </div>
  );
}
