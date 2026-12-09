// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useCallback, useEffect, useState } from "react";
import { Check, Download, ExternalLink, X } from "lucide-react";
import { apiGet, apiSend, errorMessage } from "../lib/api";
import { Loading, Note, card, input, td, th, typeIcon } from "./Account";

/** Mirrors crates/core-api/src/srp.rs. */
interface Claim {
  id: string;
  unit_id: string;
  unit_name: string;
  character_id: number;
  character_name: string | null;
  main_name: string | null;
  killmail_id: number;
  killmail_time: string;
  ship_type_id: number;
  ship_name: string | null;
  system_name: string | null;
  value: number | null;
  fleet_id: string | null;
  fleet_name: string | null;
  has_pap: boolean;
  note: string;
  status: "pending" | "approved" | "rejected" | "paid";
  payout: number | null;
  reason: string;
  decided_by_name: string | null;
  decided_at: string | null;
  paid_by_name: string | null;
  paid_at: string | null;
  created_at: string;
}
interface Loss {
  killmail_id: number;
  killmail_time: string;
  character_id: number;
  character_name: string;
  ship_type_id: number;
  ship_name: string | null;
  system_name: string | null;
  value: number | null;
  suggested_fleet: string | null;
}
interface Unit {
  id: string;
  kind: string;
  name: string;
}
interface Fleet {
  id: string;
  name: string;
  unit_id: string;
  started_at: string;
}
interface MineView {
  claims: Claim[];
  losses: Loss[];
  units: Unit[];
  fleets: Fleet[];
  window_days: number;
  without_kills: string[];
}
interface QueueView {
  claims: Claim[];
  pending: number;
  approved_count: number;
  approved_isk: number;
  paid_30d_isk: number;
}

const button =
  "inline-flex items-center gap-1.5 rounded-full border border-line px-3 py-1.5 text-xs text-slate-300 hover:text-slate-100 disabled:opacity-50";
const primary =
  "inline-flex items-center gap-1.5 rounded-full bg-accent px-3 py-1.5 text-xs font-medium text-slate-950 disabled:opacity-50";

export function isk(n: number | null | undefined): string {
  if (n == null) return "—";
  if (n >= 1e9) return `${(n / 1e9).toFixed(2)}b`;
  if (n >= 1e6) return `${(n / 1e6).toFixed(1)}m`;
  return Math.round(n).toLocaleString();
}

/** "50m", "1.2b", "350,000,000" → whole ISK. */
function parseIsk(text: string): number | null {
  const t = text
    .trim()
    .toLowerCase()
    .replace(/[\s,_]/g, "");
  const m = /^(\d+(?:\.\d+)?)([kmb]?)$/.exec(t);
  if (!m) return null;
  const mult = { "": 1, k: 1e3, m: 1e6, b: 1e9 }[m[2] as "" | "k" | "m" | "b"];
  return Math.round(Number(m[1]) * mult);
}

const STATUS_STYLE: Record<Claim["status"], string> = {
  pending: "bg-amber-500/15 text-amber-300",
  approved: "bg-sky-500/15 text-sky-300",
  rejected: "bg-red-500/15 text-red-300",
  paid: "bg-emerald-500/15 text-emerald-300",
};

function Status({ s }: { s: Claim["status"] }) {
  return (
    <span className={`rounded-full px-2 py-0.5 text-[11px] ${STATUS_STYLE[s]}`}>
      {s}
    </span>
  );
}

function Ship({
  c,
}: {
  c: { ship_type_id: number; ship_name: string | null; killmail_id: number };
}) {
  return (
    <span className="inline-flex items-center gap-2">
      <img src={typeIcon(c.ship_type_id)} alt="" className="h-6 w-6 rounded" />
      <span className="text-slate-200">
        {c.ship_name ?? `Type ${c.ship_type_id}`}
      </span>
      <a
        href={`https://zkillboard.com/kill/${c.killmail_id}/`}
        target="_blank"
        rel="noreferrer noopener"
        className="text-slate-500 hover:text-slate-200"
        title="Open on zKillboard"
      >
        <ExternalLink className="h-3.5 w-3.5" />
      </a>
    </span>
  );
}

// ---------------------------------------------------------------------------
// My SRP
// ---------------------------------------------------------------------------

export function MySrp() {
  const [data, setData] = useState<MineView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [claiming, setClaiming] = useState<Loss | "link" | null>(null);

  const load = useCallback(() => {
    apiGet<MineView>("/api/v1/srp/mine")
      .then(setData)
      .catch((e) => setError(errorMessage(e)));
  }, []);
  useEffect(load, [load]);

  if (error && !data) return <Note>{error}</Note>;
  if (!data) return <Loading />;

  const withdraw = async (id: string) => {
    if (!confirm("Withdraw this claim?")) return;
    try {
      await apiSend("DELETE", `/api/v1/srp/${id}`);
      load();
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  return (
    <div className="space-y-4">
      <h1 className="text-xl font-semibold text-slate-100">My SRP</h1>
      <p className="text-sm text-slate-400">
        Claim ship replacement for a loss from the last {data.window_days} days.
        Your leaders approve it and pay you in game.
      </p>
      {error && <Note>{error}</Note>}

      <section className={`${card} space-y-3`}>
        <div className="flex flex-wrap items-center gap-2">
          <h2 className="font-medium text-slate-100">Losses you can claim</h2>
          <span className="flex-1" />
          <button className={button} onClick={() => setClaiming("link")}>
            Paste a killmail link
          </button>
        </div>
        {data.without_kills.length > 0 && (
          <p className="text-xs text-slate-500">
            Not shared (Kills): {data.without_kills.join(", ")}. Their losses
            only show here if you share Kills, or paste the killmail link.
          </p>
        )}
        {claiming && (
          <ClaimForm
            loss={claiming === "link" ? null : claiming}
            data={data}
            onDone={(changed) => {
              setClaiming(null);
              if (changed) load();
            }}
          />
        )}
        {data.losses.length === 0 ? (
          <p className="text-sm text-slate-500">No unclaimed losses.</p>
        ) : (
          <table className="w-full text-sm">
            <thead>
              <tr>
                <th className={th}>Ship</th>
                <th className={th}>Character</th>
                <th className={th}>Where, when</th>
                <th className={th}>Value</th>
                <th className={th} />
              </tr>
            </thead>
            <tbody>
              {data.losses.map((l) => (
                <tr key={l.killmail_id}>
                  <td className={td}>
                    <Ship c={l} />
                  </td>
                  <td className={td}>{l.character_name}</td>
                  <td className={td}>
                    {l.system_name ?? "?"} ·{" "}
                    {new Date(l.killmail_time).toLocaleString()}
                  </td>
                  <td className={td}>{isk(l.value)}</td>
                  <td className={`${td} text-right`}>
                    <button className={button} onClick={() => setClaiming(l)}>
                      Claim
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </section>

      <section className={`${card} space-y-3`}>
        <h2 className="font-medium text-slate-100">Your claims</h2>
        {data.claims.length === 0 ? (
          <p className="text-sm text-slate-500">No claims yet.</p>
        ) : (
          <table className="w-full text-sm">
            <thead>
              <tr>
                <th className={th}>Ship</th>
                <th className={th}>Character</th>
                <th className={th}>For</th>
                <th className={th}>Status</th>
                <th className={th}>Payout</th>
                <th className={th} />
              </tr>
            </thead>
            <tbody>
              {data.claims.map((c) => (
                <tr key={c.id}>
                  <td className={td}>
                    <Ship c={c} />
                  </td>
                  <td className={td}>{c.character_name}</td>
                  <td className={td}>
                    {c.fleet_name
                      ? `${c.fleet_name} (${c.unit_name})`
                      : c.unit_name}
                  </td>
                  <td className={td}>
                    <Status s={c.status} />
                    {c.reason && (
                      <div className="mt-1 text-xs text-slate-400">
                        {c.reason}
                      </div>
                    )}
                  </td>
                  <td className={td}>{isk(c.payout)}</td>
                  <td className={`${td} text-right`}>
                    {c.status === "pending" && (
                      <button className={button} onClick={() => withdraw(c.id)}>
                        Withdraw
                      </button>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </section>
    </div>
  );
}

function ClaimForm({
  loss,
  data,
  onDone,
}: {
  loss: Loss | null;
  data: MineView;
  onDone: (changed: boolean) => void;
}) {
  const [link, setLink] = useState("");
  const [fleet, setFleet] = useState(loss?.suggested_fleet ?? "");
  const [unit, setUnit] = useState(data.units[0]?.id ?? "");
  const [note, setNote] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const submit = async () => {
    setBusy(true);
    setError(null);
    try {
      await apiSend("POST", "/api/v1/srp", {
        killmail_id: loss?.killmail_id ?? null,
        link: loss ? null : link,
        fleet_id: fleet || null,
        unit_id: fleet ? null : unit || null,
        note,
      });
      onDone(true);
    } catch (e) {
      setError(errorMessage(e));
      setBusy(false);
    }
  };

  return (
    <div className="space-y-3 rounded-xl border border-line p-3">
      {loss ? (
        <p className="text-sm text-slate-300">
          {loss.ship_name} lost by {loss.character_name},{" "}
          {new Date(loss.killmail_time).toLocaleString()}
        </p>
      ) : (
        <label className="block space-y-1 text-xs text-slate-400">
          <span>
            Killmail link (in game: the killmail's Copy External Kill Link; a
            zKillboard link works for losses Sovrel already read)
          </span>
          <input
            className={`${input} w-full`}
            value={link}
            onChange={(e) => setLink(e.target.value)}
            placeholder="https://esi.evetech.net/latest/killmails/…/…/"
          />
        </label>
      )}
      <div className="grid gap-3 sm:grid-cols-2">
        <label className="space-y-1 text-xs text-slate-400">
          <span>Fleet</span>
          <select
            className={`${input} w-full`}
            value={fleet}
            onChange={(e) => {
              const f = data.fleets.find((x) => x.id === e.target.value);
              setFleet(f ? f.id : "");
            }}
          >
            <option value="">No fleet</option>
            {data.fleets.map((f) => (
              <option key={f.id} value={f.id}>
                {f.name} · {new Date(f.started_at).toLocaleDateString()}
                {f.id === loss?.suggested_fleet ? " (you have a PAP)" : ""}
              </option>
            ))}
          </select>
        </label>
        {!fleet && (
          <label className="space-y-1 text-xs text-slate-400">
            <span>Who should pay</span>
            <select
              className={`${input} w-full`}
              value={unit}
              onChange={(e) => {
                const u = data.units.find((x) => x.id === e.target.value);
                if (u) setUnit(u.id);
              }}
            >
              {data.units.map((u) => (
                <option key={u.id} value={u.id}>
                  {u.name}
                </option>
              ))}
            </select>
          </label>
        )}
      </div>
      <label className="block space-y-1 text-xs text-slate-400">
        <span>Note (optional)</span>
        <input
          className={`${input} w-full`}
          value={note}
          maxLength={500}
          onChange={(e) => setNote(e.target.value)}
          placeholder="Doctrine fit, FC's call, …"
        />
      </label>
      {error && <Note>{error}</Note>}
      <div className="flex items-center gap-3">
        <button
          className={primary}
          disabled={busy || (!loss && !link.trim())}
          onClick={submit}
        >
          Submit claim
        </button>
        <button
          className="text-xs text-slate-400 hover:text-slate-100"
          onClick={() => onDone(false)}
        >
          Cancel
        </button>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// SRP payout queue
// ---------------------------------------------------------------------------

const FILTERS = ["pending", "approved", "paid", "rejected", "all"] as const;

export function SrpQueue() {
  const [status, setStatus] = useState<(typeof FILTERS)[number]>("pending");
  const [data, setData] = useState<QueueView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [done, setDone] = useState<string | null>(null);

  const load = useCallback(() => {
    apiGet<QueueView>(`/api/v1/srp/queue?status=${status}`)
      .then((d) => {
        setData(d);
        setPicked(new Set());
      })
      .catch((e) => setError(errorMessage(e)));
  }, [status]);
  useEffect(load, [load]);

  if (error && !data) return <Note>{error}</Note>;
  if (!data) return <Loading />;

  const payable = data.claims.filter((c) => c.status === "approved");
  const pickedIsk = payable
    .filter((c) => picked.has(c.id))
    .reduce((s, c) => s + (c.payout ?? 0), 0);

  const markPaid = async () => {
    if (!confirm(`Mark ${picked.size} claims (${isk(pickedIsk)} ISK) as paid?`))
      return;
    try {
      const r = await apiSend<{ paid: number; isk: number; skipped: number }>(
        "POST",
        "/api/v1/srp/paid",
        { ids: [...picked] },
      );
      setDone(
        `Marked ${r?.paid ?? 0} paid (${isk(r?.isk)} ISK)${
          r?.skipped ? `; ${r.skipped} skipped` : ""
        }.`,
      );
      load();
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const tile = "rounded-xl border border-line bg-surface p-3";
  return (
    <div className="space-y-4">
      <h1 className="text-xl font-semibold text-slate-100">SRP payouts</h1>
      <div className="grid gap-3 sm:grid-cols-3">
        <div className={tile}>
          <div className="text-xs text-slate-500">Waiting for a decision</div>
          <div className="text-lg text-slate-100">{data.pending}</div>
        </div>
        <div className={tile}>
          <div className="text-xs text-slate-500">Approved, not paid</div>
          <div className="text-lg text-slate-100">
            {data.approved_count} · {isk(data.approved_isk)} ISK
          </div>
        </div>
        <div className={tile}>
          <div className="text-xs text-slate-500">Paid, last 30 days</div>
          <div className="text-lg text-slate-100">
            {isk(data.paid_30d_isk)} ISK
          </div>
        </div>
      </div>
      <div className="flex flex-wrap items-center gap-2">
        {FILTERS.map((f) => (
          <button
            key={f}
            onClick={() => setStatus(f)}
            className={`rounded-full px-3 py-1 text-xs ${
              status === f
                ? "bg-accent text-slate-950"
                : "border border-line text-slate-400 hover:text-slate-100"
            }`}
          >
            {f}
          </button>
        ))}
        <span className="flex-1" />
        {status === "approved" && picked.size > 0 && (
          <button className={primary} onClick={markPaid}>
            <Check className="h-3.5 w-3.5" /> Mark {picked.size} paid (
            {isk(pickedIsk)})
          </button>
        )}
        <a
          href={`/api/v1/srp/queue.csv?status=${encodeURIComponent(status)}`}
          className={button}
          title="Download as a spreadsheet. Each export is recorded in the audit log."
        >
          <Download className="h-3.5 w-3.5" /> Export CSV
        </a>
      </div>
      {error && <Note>{error}</Note>}
      {done && <Note>{done}</Note>}
      {data.claims.length === 0 ? (
        <section className={card}>
          <p className="text-sm text-slate-500">Nothing here.</p>
        </section>
      ) : (
        <section className={`${card} overflow-x-auto`}>
          <table className="w-full text-sm">
            <thead>
              <tr>
                {status === "approved" && (
                  <th className={th}>
                    <input
                      type="checkbox"
                      aria-label="Pick all"
                      checked={
                        picked.size === payable.length && payable.length > 0
                      }
                      onChange={(e) =>
                        setPicked(
                          e.target.checked
                            ? new Set(payable.map((c) => c.id))
                            : new Set(),
                        )
                      }
                    />
                  </th>
                )}
                <th className={th}>Pilot</th>
                <th className={th}>Ship</th>
                <th className={th}>Fleet</th>
                <th className={th}>Value</th>
                <th className={th}>Decision</th>
              </tr>
            </thead>
            <tbody>
              {data.claims.map((c) => (
                <QueueRow
                  key={c.id}
                  c={c}
                  selectable={status === "approved"}
                  picked={picked.has(c.id)}
                  onPick={(on) => {
                    const next = new Set(picked);
                    if (on) next.add(c.id);
                    else next.delete(c.id);
                    setPicked(next);
                  }}
                  onChanged={load}
                />
              ))}
            </tbody>
          </table>
        </section>
      )}
    </div>
  );
}

function QueueRow({
  c,
  selectable,
  picked,
  onPick,
  onChanged,
}: {
  c: Claim;
  selectable: boolean;
  picked: boolean;
  onPick: (on: boolean) => void;
  onChanged: () => void;
}) {
  const [amount, setAmount] = useState(
    c.payout != null ? String(c.payout) : c.value ? isk(c.value) : "",
  );
  const [reason, setReason] = useState(c.reason);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const decide = async (approve: boolean) => {
    setError(null);
    const payout = approve ? parseIsk(amount) : null;
    if (approve && payout == null) {
      setError("Give the payout like 50m, 1.2b or 50000000");
      return;
    }
    setBusy(true);
    try {
      await apiSend("PUT", `/api/v1/srp/${c.id}/decision`, {
        approve,
        payout,
        reason,
      });
      onChanged();
    } catch (e) {
      setError(errorMessage(e));
      setBusy(false);
    }
  };

  return (
    <tr className="align-top">
      {selectable && (
        <td className={td}>
          <input
            type="checkbox"
            checked={picked}
            onChange={(e) => onPick(e.target.checked)}
            aria-label="Pick"
          />
        </td>
      )}
      <td className={td}>
        <div className="text-slate-200">{c.character_name}</div>
        {c.main_name && c.main_name !== c.character_name && (
          <div className="text-xs text-slate-500">main: {c.main_name}</div>
        )}
        <div className="text-xs text-slate-500">{c.unit_name}</div>
      </td>
      <td className={td}>
        <Ship c={c} />
        <div className="text-xs text-slate-500">
          {c.system_name ?? "?"} · {new Date(c.killmail_time).toLocaleString()}
        </div>
        {c.note && (
          <div className="mt-1 text-xs text-slate-400">“{c.note}”</div>
        )}
      </td>
      <td className={td}>
        {c.fleet_name ? (
          <>
            <div className="text-slate-300">{c.fleet_name}</div>
            <div
              className={`text-xs ${c.has_pap ? "text-emerald-300" : "text-amber-300"}`}
            >
              {c.has_pap ? "has a PAP" : "no PAP in this fleet"}
            </div>
          </>
        ) : (
          <span className="text-xs text-slate-500">none</span>
        )}
      </td>
      <td className={td}>{isk(c.value)}</td>
      <td className={td}>
        <div className="flex items-center gap-2">
          <Status s={c.status} />
          {c.payout != null && (
            <span className="text-slate-200">{isk(c.payout)}</span>
          )}
        </div>
        {(c.decided_by_name || c.paid_by_name) && (
          <div className="mt-1 text-xs text-slate-500">
            {c.decided_by_name && `by ${c.decided_by_name}`}
            {c.paid_by_name && ` · paid by ${c.paid_by_name}`}
          </div>
        )}
        {c.status !== "paid" && (
          <div className="mt-2 space-y-2">
            <div className="flex flex-wrap items-center gap-2">
              <input
                className={`${input} w-28`}
                value={amount}
                onChange={(e) => setAmount(e.target.value)}
                aria-label="Payout"
                placeholder="50m"
              />
              <button
                className={button}
                disabled={busy}
                onClick={() => decide(true)}
              >
                <Check className="h-3.5 w-3.5" /> Approve
              </button>
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <input
                className={`${input} w-48`}
                value={reason}
                maxLength={500}
                onChange={(e) => setReason(e.target.value)}
                aria-label="Reason"
                placeholder="Reason (needed to reject)"
              />
              <button
                className={button}
                disabled={busy}
                onClick={() => decide(false)}
              >
                <X className="h-3.5 w-3.5" /> Reject
              </button>
            </div>
          </div>
        )}
        {error && <div className="mt-1 text-xs text-red-300">{error}</div>}
      </td>
    </tr>
  );
}
