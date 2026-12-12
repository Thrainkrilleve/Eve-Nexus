// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { Fragment, useCallback, useEffect, useState } from "react";
import { Link, useNavigate, useParams } from "react-router-dom";
import { ArrowLeft, Check, Copy, RefreshCw, Search } from "lucide-react";
import { apiGet, apiSend, errorMessage } from "../lib/api";
import { Loading, Note, card, input, td, th, typeIcon } from "./Account";
import { Disclosure, type GrantTarget } from "../components/Disclosure";

/** Mirrors crates/core-api/src/buyback.rs. */
interface Program {
  id: string;
  unit_id: string;
  unit_name: string;
  name: string;
  receiver_character_id: number;
  receiver_name: string | null;
  location: string;
  rate_percent: number;
  quote_hours: number;
  enabled: boolean;
  last_error: string | null;
  checked_at: string | null;
  can_manage: boolean;
}
interface QuotedItem {
  type_id: number;
  name: string;
  quantity: number;
  unit_price: number;
  jita_buy: number | null;
}
interface Quote {
  id: string;
  program_id: string;
  program_name: string;
  receiver_name: string | null;
  location: string;
  pilot_name: string | null;
  code: string;
  items: QuotedItem[];
  total: number;
  rate_percent: number;
  status: "open" | "matched" | "problem" | "expired";
  problem: string | null;
  contract_id: number | null;
  contract_status: string | null;
  created_at: string;
  expires_at: string;
  matched_at: string | null;
}
interface Unit {
  id: string;
  kind: string;
  name: string;
}
interface MyCharacter {
  character_id: number;
  character_name: string;
  shares_contracts: boolean;
  shares_places: boolean;
}
interface Overview {
  programs: Program[];
  quotes: Quote[];
  manageable_units: Unit[];
  characters: MyCharacter[];
}
interface QuoteView {
  items: QuotedItem[];
  total: number;
  rate_percent: number;
  unknown: string[];
  not_bought: string[];
  /** Items whose Jita price didn't arrive in time; pricing again finishes them. */
  pending: string[];
  price_error: string | null;
  quote: Quote | null;
}
interface TopItem {
  type_id: number;
  name: string;
  quantity: number;
  isk: number;
}
interface TopSeller {
  pilot_name: string | null;
  quotes: number;
  isk: number;
}
interface Day {
  day: string;
  quotes: number;
  isk: number;
}
interface ProgramDetail {
  program: Program;
  stats: {
    open: number;
    open_isk: number;
    problems: number;
    matched_30d: number;
    matched_30d_isk: number;
    matched_isk: number;
    sellers_30d: number;
    expired_30d: number;
  };
  top_items: TopItem[];
  top_sellers: TopSeller[];
  days: Day[];
}
interface Place {
  id: number;
  name: string;
  kind: "station" | "structure";
}
interface ProgramQuotes {
  quotes: Quote[];
  open: number;
  problems: number;
  matched_30d_isk: number;
}

const button =
  "inline-flex items-center gap-1.5 rounded-full border border-line px-3 py-1.5 text-xs text-slate-300 hover:text-slate-100 disabled:opacity-50";
const primary =
  "inline-flex items-center gap-1.5 rounded-full bg-accent px-3 py-1.5 text-xs font-medium text-slate-950 disabled:opacity-50";

function isk(n: number | null | undefined, exact = false): string {
  if (n == null) return "—";
  if (exact) return Math.round(n).toLocaleString();
  if (n >= 1e9) return `${(n / 1e9).toFixed(2)}b`;
  if (n >= 1e6) return `${(n / 1e6).toFixed(1)}m`;
  return n.toLocaleString(undefined, { maximumFractionDigits: 2 });
}

const STATUS_STYLE: Record<Quote["status"], string> = {
  open: "bg-sky-500/15 text-sky-300",
  matched: "bg-emerald-500/15 text-emerald-300",
  problem: "bg-red-500/15 text-red-300",
  expired: "bg-slate-500/15 text-slate-400",
};

function Status({ q }: { q: Quote }) {
  return (
    <span
      className={`rounded-full px-2 py-0.5 text-[11px] ${STATUS_STYLE[q.status]}`}
    >
      {q.status}
      {q.contract_status &&
        q.status !== "open" &&
        ` · contract ${q.contract_status}`}
    </span>
  );
}

function CopyText({ text }: { text: string }) {
  const [done, setDone] = useState(false);
  return (
    <button
      className={button}
      onClick={async () => {
        await navigator.clipboard.writeText(text);
        setDone(true);
        setTimeout(() => setDone(false), 2000);
      }}
    >
      {done ? (
        <Check className="h-3.5 w-3.5" />
      ) : (
        <Copy className="h-3.5 w-3.5" />
      )}
      {done ? "Copied" : "Copy"}
    </button>
  );
}

export function Buyback() {
  const [data, setData] = useState<Overview | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(() => {
    apiGet<Overview>("/api/v1/buyback")
      .then(setData)
      .catch((e) => setError(errorMessage(e)));
  }, []);
  useEffect(load, [load]);

  if (error && !data) return <Note>{error}</Note>;
  if (!data) return <Loading />;
  const open = data.programs.filter((p) => p.enabled);

  const cancel = async (id: string) => {
    if (!confirm("Cancel this quote?")) return;
    try {
      await apiSend("DELETE", `/api/v1/buyback/quotes/${id}`);
      load();
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  return (
    <div className="space-y-4">
      <h1 className="text-xl font-semibold text-slate-100">Buyback</h1>
      <p className="text-sm text-slate-400">
        Sell items to your corporation or alliance at a share of the Jita buy
        price. Get a quote, then make the contract in game; Sovrel checks it.
      </p>
      {error && <Note>{error}</Note>}

      {open.length === 0 ? (
        <section className={card}>
          <p className="text-sm text-slate-500">
            No buyback program is running for you yet.
          </p>
        </section>
      ) : (
        <Sell programs={open} onQuoted={load} />
      )}

      {data.quotes.length > 0 && (
        <section className={`${card} space-y-3`}>
          <h2 className="font-medium text-slate-100">Your quotes</h2>
          <table className="w-full text-sm">
            <thead>
              <tr>
                <th className={th}>Code</th>
                <th className={th}>Program</th>
                <th className={th}>Total</th>
                <th className={th}>Status</th>
                <th className={th}>Expires</th>
                <th className={th} />
              </tr>
            </thead>
            <tbody>
              {data.quotes.map((q) => (
                <tr key={q.id} className="align-top">
                  <td className={`${td} font-mono`}>{q.code}</td>
                  <td className={td}>{q.program_name}</td>
                  <td className={td}>{isk(q.total, true)} ISK</td>
                  <td className={td}>
                    <Status q={q} />
                    {q.problem && (
                      <div className="mt-1 text-xs text-red-300">
                        {q.problem}
                      </div>
                    )}
                  </td>
                  <td className={td}>
                    {new Date(q.expires_at).toLocaleString()}
                  </td>
                  <td className={`${td} text-right`}>
                    {q.status === "open" && (
                      <button className={button} onClick={() => cancel(q.id)}>
                        Cancel
                      </button>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </section>
      )}

      {data.manageable_units.length > 0 && (
        <p className="text-sm text-slate-400">
          You run buyback programs:{" "}
          <Link to="/manage/buyback" className="text-accent hover:underline">
            open Buyback Programs
          </Link>
          .
        </p>
      )}
    </div>
  );
}

function Sell({
  programs,
  onQuoted,
}: {
  programs: Program[];
  onQuoted: () => void;
}) {
  const [program, setProgram] = useState(programs[0].id);
  const [items, setItems] = useState("");
  const [view, setView] = useState<QuoteView | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const p = programs.find((x) => x.id === program) ?? programs[0];

  const price = async (accept: boolean) => {
    setBusy(true);
    setError(null);
    try {
      const v = await apiSend<QuoteView>(
        "POST",
        `/api/v1/buyback/programs/${p.id}/quote`,
        { items, accept },
      );
      setView(v);
      if (accept) onQuoted();
    } catch (e) {
      setError(errorMessage(e));
    }
    setBusy(false);
  };

  const q = view?.quote;
  return (
    <section className={`${card} space-y-3`}>
      <div className="flex flex-wrap items-center gap-2">
        <h2 className="font-medium text-slate-100">Sell</h2>
        <select
          className={input}
          value={program}
          onChange={(e) => {
            const x = programs.find((y) => y.id === e.target.value);
            if (x) {
              setProgram(x.id);
              setView(null);
            }
          }}
          aria-label="Program"
        >
          {programs.map((x) => (
            <option key={x.id} value={x.id}>
              {x.name} ({x.unit_name})
            </option>
          ))}
        </select>
        <span className="text-xs text-slate-500">
          pays {p.rate_percent}% of Jita buy · quotes hold {p.quote_hours}h
        </span>
      </div>
      {q ? (
        <div className="space-y-3 rounded-xl border border-emerald-500/40 p-3">
          <p className="text-sm text-slate-200">
            Quote accepted. In game, make an <b>item exchange</b> contract:
          </p>
          <ul className="space-y-1.5 text-sm text-slate-300">
            <li>
              To: <b>{q.receiver_name ?? "the buyback character"}</b>
              {q.location && (
                <>
                  {" "}
                  at <b>{q.location}</b>
                </>
              )}
            </li>
            <li className="flex flex-wrap items-center gap-2">
              Asking exactly <b>{isk(q.total, true)} ISK</b>
              <CopyText text={String(q.total)} />
            </li>
            <li className="flex flex-wrap items-center gap-2">
              With <b className="font-mono">{q.code}</b> in the description
              <CopyText text={q.code} />
            </li>
            <li>
              Before {new Date(q.expires_at).toLocaleString()}, with exactly the
              items below.
            </li>
          </ul>
          <button
            className="text-xs text-slate-400 hover:text-slate-100"
            onClick={() => {
              setView(null);
              setItems("");
            }}
          >
            Sell something else
          </button>
        </div>
      ) : (
        <>
          <textarea
            className={`${input} h-40 w-full font-mono text-xs`}
            value={items}
            onChange={(e) => {
              setItems(e.target.value);
              setView(null);
            }}
            placeholder={
              "Select items in your inventory, Ctrl+C, paste here.\nOr one per line: Tritanium x 1000"
            }
            spellCheck={false}
          />
          <div className="flex items-center gap-2">
            <button
              className={button}
              disabled={busy || !items.trim()}
              onClick={() => price(false)}
            >
              {busy && !view
                ? "Getting prices…"
                : view?.pending.length
                  ? "Price it again"
                  : "Price it"}
            </button>
            {view &&
              view.unknown.length === 0 &&
              view.not_bought.length === 0 &&
              view.pending.length === 0 && (
                <button
                  className={primary}
                  disabled={busy}
                  onClick={() => price(true)}
                >
                  <Check className="h-3.5 w-3.5" /> Accept {isk(view.total)} ISK
                </button>
              )}
          </div>
        </>
      )}
      {error && <Note>{error}</Note>}
      {view && view.unknown.length > 0 && (
        <Note>EVE has no item called: {view.unknown.join(", ")}.</Note>
      )}
      {view && view.pending.length > 0 && (
        <Note>
          Still getting Jita prices for {view.pending.length} item
          {view.pending.length === 1 ? "" : "s"} ({view.pending.join(", ")}).
          Prices that arrived are kept, so press Price it again to finish.
          {view.price_error && ` Last error: ${view.price_error}`}
        </Note>
      )}
      {view && view.not_bought.length > 0 && (
        <Note>
          Nobody buys these in Jita, so the program can't price them; leave them
          out: {view.not_bought.join(", ")}.
        </Note>
      )}
      {view && view.items.length > 0 && (
        <table className="w-full text-sm">
          <thead>
            <tr>
              <th className={th}>Item</th>
              <th className={`${th} text-right`}>Quantity</th>
              <th className={`${th} text-right`}>Jita buy</th>
              <th className={`${th} text-right`}>Paid each</th>
              <th className={`${th} text-right`}>Total</th>
            </tr>
          </thead>
          <tbody>
            {view.items.map((i) => (
              <tr key={i.type_id}>
                <td className={td}>
                  <span className="inline-flex items-center gap-2">
                    <img src={typeIcon(i.type_id)} alt="" className="h-5 w-5" />
                    {i.name}
                  </span>
                </td>
                <td className={`${td} text-right`}>
                  {i.quantity.toLocaleString()}
                </td>
                <td className={`${td} text-right`}>{isk(i.jita_buy)}</td>
                <td className={`${td} text-right`}>{isk(i.unit_price)}</td>
                <td className={`${td} text-right`}>
                  {isk(i.unit_price * i.quantity)}
                </td>
              </tr>
            ))}
            <tr>
              <td className={`${td} font-medium text-slate-100`} colSpan={4}>
                Total
              </td>
              <td className={`${td} text-right font-medium text-slate-100`}>
                {isk(view.total, true)} ISK
              </td>
            </tr>
          </tbody>
        </table>
      )}
    </section>
  );
}

// ---------------------------------------------------------------------------
// Managers
// ---------------------------------------------------------------------------

/** Management → Buyback Programs: the programs the viewer runs, and starting a new one. */
export function BuybackPrograms() {
  const [data, setData] = useState<Overview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const navigate = useNavigate();

  const load = useCallback(() => {
    apiGet<Overview>("/api/v1/buyback")
      .then(setData)
      .catch((e) => setError(errorMessage(e)));
  }, []);
  useEffect(load, [load]);

  if (error && !data) return <Note>{error}</Note>;
  if (!data) return <Loading />;
  const mine = data.programs.filter((p) => p.can_manage);
  const free = data.manageable_units.filter(
    (u) => !mine.some((p) => p.unit_id === u.id),
  );

  return (
    <div className="space-y-4">
      <h1 className="text-xl font-semibold text-slate-100">Buyback Programs</h1>
      {data.manageable_units.length === 0 ? (
        <Note>
          Running a buyback program needs the Run buyback programs permission
          (ops.buyback.manage), from a group that grants it.
        </Note>
      ) : (
        <>
          <section className={`${card} space-y-3`}>
            <h2 className="font-medium text-slate-100">Your programs</h2>
            {mine.length === 0 ? (
              <p className="text-sm text-slate-500">
                No program yet. Start one below.
              </p>
            ) : (
              <table className="w-full text-sm">
                <thead>
                  <tr>
                    <th className={th}>Program</th>
                    <th className={th}>Page</th>
                    <th className={th}>Pays</th>
                    <th className={th}>Buyback character</th>
                    <th className={th}>Status</th>
                  </tr>
                </thead>
                <tbody>
                  {mine.map((p) => (
                    <tr
                      key={p.id}
                      className="cursor-pointer hover:bg-surface"
                      onClick={() => navigate(`/manage/buyback/${p.id}`)}
                    >
                      <td className={td}>
                        <Link
                          to={`/manage/buyback/${p.id}`}
                          className="text-slate-100 hover:underline"
                        >
                          {p.name}
                        </Link>
                      </td>
                      <td className={td}>{p.unit_name}</td>
                      <td className={td}>{p.rate_percent}% of Jita buy</td>
                      <td className={td}>{p.receiver_name ?? "—"}</td>
                      <td className={td}>
                        {p.last_error ? (
                          <span className="text-red-300">Needs attention</span>
                        ) : p.enabled ? (
                          <span className="text-emerald-300">
                            Taking quotes
                          </span>
                        ) : (
                          <span className="text-slate-400">Paused</span>
                        )}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
          </section>
          {free.length > 0 && (
            <StartProgram
              units={free}
              characters={data.characters}
              onStarted={load}
            />
          )}
        </>
      )}
    </div>
  );
}

function StartProgram({
  units,
  characters,
  onStarted,
}: {
  units: Unit[];
  characters: MyCharacter[];
  onStarted: () => void;
}) {
  const [unit, setUnit] = useState(units[0].id);
  return (
    <section className={`${card} space-y-4`}>
      <div className="flex flex-wrap items-center gap-2">
        <h2 className="font-medium text-slate-100">Start a program</h2>
        <select
          className={input}
          value={unit}
          onChange={(e) => setUnit(e.target.value)}
          aria-label="Page"
        >
          {units.map((u) => (
            <option key={u.id} value={u.id}>
              {u.name}
            </option>
          ))}
        </select>
        <span className="text-xs text-slate-500">
          one program per page; members of the page and the pages under it can
          sell
        </span>
      </div>
      <ProgramEditor
        key={unit}
        unit={unit}
        characters={characters}
        onChanged={onStarted}
      />
    </section>
  );
}

/** Management → Buyback Programs → one program: stats, quotes and settings. */
export function BuybackProgram() {
  const { id } = useParams();
  const navigate = useNavigate();
  const [detail, setDetail] = useState<ProgramDetail | null>(null);
  const [characters, setCharacters] = useState<MyCharacter[]>([]);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(() => {
    Promise.all([
      apiGet<ProgramDetail>(`/api/v1/buyback/programs/${id}`),
      apiGet<Overview>("/api/v1/buyback"),
    ])
      .then(([d, o]) => {
        setDetail(d);
        setCharacters(o.characters);
      })
      .catch((e) => setError(errorMessage(e)));
  }, [id]);
  useEffect(load, [load]);

  if (error && !detail) return <Note>{error}</Note>;
  if (!detail) return <Loading />;
  const { program: p, stats } = detail;
  const peak = Math.max(1, ...detail.days.map((d) => d.isk));

  return (
    <div className="space-y-4">
      <Link
        to="/manage/buyback"
        className="inline-flex items-center gap-1 text-xs text-slate-400 hover:text-slate-100"
      >
        <ArrowLeft className="h-3.5 w-3.5" /> Buyback Programs
      </Link>
      <div>
        <h1 className="text-xl font-semibold text-slate-100">{p.name}</h1>
        <p className="text-sm text-slate-400">
          {p.unit_name} · pays {p.rate_percent}% of Jita buy · quotes hold{" "}
          {p.quote_hours}h · contracts to{" "}
          {p.receiver_name ?? "the buyback character"}
          {p.location && ` at ${p.location}`}
          {!p.enabled && " · paused"}
        </p>
      </div>
      {p.last_error && <Note>{p.last_error}</Note>}

      <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
        <Tile
          label="Bought, 30 days"
          value={`${isk(stats.matched_30d_isk)} ISK`}
        >
          {stats.matched_30d} contract{stats.matched_30d === 1 ? "" : "s"} from{" "}
          {stats.sellers_30d} pilot{stats.sellers_30d === 1 ? "" : "s"}
        </Tile>
        <Tile
          label="Waiting for a contract"
          value={`${isk(stats.open_isk)} ISK`}
        >
          {stats.open} open quote{stats.open === 1 ? "" : "s"}
        </Tile>
        <Tile label="Problems" value={String(stats.problems)}>
          {stats.expired_30d} expired in 30 days
        </Tile>
        <Tile label="Bought, all time" value={`${isk(stats.matched_isk)} ISK`}>
          {p.checked_at
            ? `contracts checked ${new Date(p.checked_at).toLocaleTimeString()}`
            : "contracts not checked yet"}
        </Tile>
      </div>

      {detail.days.length > 0 && (
        <section className={`${card} space-y-2`}>
          <h2 className="text-sm font-medium text-slate-200">
            Bought per day, last 30 days
          </h2>
          <div className="flex h-24 items-end gap-1">
            {detail.days.map((d) => (
              <div
                key={d.day}
                className="flex-1 rounded-t bg-accent/70"
                style={{ height: `${Math.max(4, (d.isk / peak) * 100)}%` }}
                title={`${d.day}: ${isk(d.isk, true)} ISK, ${d.quotes} contract${d.quotes === 1 ? "" : "s"}`}
              />
            ))}
          </div>
        </section>
      )}

      {(detail.top_items.length > 0 || detail.top_sellers.length > 0) && (
        <div className="grid gap-4 lg:grid-cols-2">
          <section className={`${card} space-y-2`}>
            <h2 className="text-sm font-medium text-slate-200">
              Top items, 30 days
            </h2>
            <table className="w-full text-sm">
              <tbody>
                {detail.top_items.map((i) => (
                  <tr key={i.type_id}>
                    <td className={td}>
                      <span className="inline-flex items-center gap-2">
                        <img
                          src={typeIcon(i.type_id)}
                          alt=""
                          className="h-5 w-5"
                        />
                        {i.name}
                      </span>
                    </td>
                    <td className={`${td} text-right`}>
                      {i.quantity.toLocaleString()}
                    </td>
                    <td className={`${td} text-right`}>{isk(i.isk)} ISK</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </section>
          <section className={`${card} space-y-2`}>
            <h2 className="text-sm font-medium text-slate-200">
              Top sellers, 30 days
            </h2>
            <table className="w-full text-sm">
              <tbody>
                {detail.top_sellers.map((s, n) => (
                  <tr key={n}>
                    <td className={td}>{s.pilot_name ?? "—"}</td>
                    <td className={`${td} text-right`}>
                      {s.quotes} contract{s.quotes === 1 ? "" : "s"}
                    </td>
                    <td className={`${td} text-right`}>{isk(s.isk)} ISK</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </section>
        </div>
      )}

      <section className={card}>
        <ProgramQuotesView program={p} onChecked={load} />
      </section>

      <section className={`${card} space-y-3`}>
        <h2 className="font-medium text-slate-100">Settings</h2>
        <ProgramEditor
          unit={p.unit_id}
          program={p}
          characters={characters}
          onChanged={load}
          onDeleted={() => navigate("/manage/buyback")}
        />
      </section>
    </div>
  );
}

function Tile({
  label,
  value,
  children,
}: {
  label: string;
  value: string;
  children: React.ReactNode;
}) {
  return (
    <div className={`${card} space-y-1`}>
      <p className="text-xs text-slate-400">{label}</p>
      <p className="text-lg font-semibold text-slate-100">{value}</p>
      <p className="text-xs text-slate-500">{children}</p>
    </div>
  );
}

function ProgramEditor({
  unit,
  program,
  characters,
  onChanged,
  onDeleted,
}: {
  unit: string;
  program?: Program;
  characters: MyCharacter[];
  onChanged: () => void;
  onDeleted?: () => void;
}) {
  const [name, setName] = useState(program?.name ?? "Buyback");
  const [receiver, setReceiver] = useState(
    program?.receiver_character_id ?? characters[0]?.character_id ?? 0,
  );
  const [location, setLocation] = useState(program?.location ?? "");
  const [rate, setRate] = useState(program?.rate_percent ?? 90);
  const [hours, setHours] = useState(program?.quote_hours ?? 24);
  const [enabled, setEnabled] = useState(program?.enabled ?? true);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  const [grant, setGrant] = useState<GrantTarget | null>(null);
  const mine = characters.find((c) => c.character_id === receiver);

  const save = async () => {
    setError(null);
    setSaved(false);
    try {
      await apiSend("PUT", `/api/v1/buyback/units/${unit}`, {
        name,
        receiver_character_id: receiver,
        location,
        rate_percent: rate,
        quote_hours: hours,
        enabled,
      });
      setSaved(true);
      onChanged();
    } catch (e) {
      setError(errorMessage(e));
    }
  };
  const remove = async () => {
    if (!confirm("Delete this buyback program and all its quotes?")) return;
    try {
      await apiSend("DELETE", `/api/v1/buyback/units/${unit}`);
      (onDeleted ?? onChanged)();
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  return (
    <div className="space-y-3">
      <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
        <label className="space-y-1 text-xs text-slate-400">
          <span>Name</span>
          <input
            className={`${input} w-full`}
            value={name}
            maxLength={100}
            onChange={(e) => setName(e.target.value)}
          />
        </label>
        <label className="space-y-1 text-xs text-slate-400">
          <span>Buyback character (pilots contract to it)</span>
          <select
            className={`${input} w-full`}
            value={receiver}
            onChange={(e) => {
              const c = characters.find(
                (x) => String(x.character_id) === e.target.value,
              );
              if (c) setReceiver(c.character_id);
            }}
          >
            {program && !mine && (
              <option value={program.receiver_character_id}>
                {program.receiver_name ?? program.receiver_character_id}
              </option>
            )}
            {characters.map((c) => (
              <option key={c.character_id} value={c.character_id}>
                {c.character_name}
              </option>
            ))}
          </select>
        </label>
        <PlaceField
          value={location}
          onChange={setLocation}
          character={mine}
          onShare={(c) =>
            setGrant({
              characterId: c.character_id,
              characterName: c.character_name,
              categories: ["places"],
            })
          }
        />
        <label className="space-y-1 text-xs text-slate-400">
          <span>Pays this % of Jita buy</span>
          <input
            className={`${input} w-full`}
            type="number"
            min={1}
            max={100}
            value={rate}
            onChange={(e) => setRate(Number(e.target.value))}
          />
        </label>
        <label className="space-y-1 text-xs text-slate-400">
          <span>Quotes hold (hours)</span>
          <input
            className={`${input} w-full`}
            type="number"
            min={1}
            max={168}
            value={hours}
            onChange={(e) => setHours(Number(e.target.value))}
          />
        </label>
        <label className="flex items-center gap-2 self-end text-xs text-slate-300">
          <input
            type="checkbox"
            checked={enabled}
            onChange={(e) => setEnabled(e.target.checked)}
          />
          Taking quotes
        </label>
      </div>
      {mine && !mine.shares_contracts && (
        <Note>
          <span className="inline-flex flex-wrap items-center gap-2">
            {mine.character_name} doesn't share Contracts, so Sovrel can't match
            contracts made to it.
            <button
              className={button}
              onClick={() =>
                setGrant({
                  characterId: mine.character_id,
                  characterName: mine.character_name,
                  categories: ["contracts"],
                })
              }
            >
              Share Contracts
            </button>
          </span>
        </Note>
      )}
      {program?.last_error && <Note>{program.last_error}</Note>}
      {error && <Note>{error}</Note>}
      <div className="flex items-center gap-3">
        <button className={primary} onClick={save}>
          {program ? "Save" : "Start program"}
        </button>
        {saved && <span className="text-xs text-emerald-300">Saved</span>}
        {program && (
          <button className={button} onClick={remove}>
            Delete program
          </button>
        )}
      </div>
      {grant && (
        <Disclosure
          link={false}
          grant={grant}
          onClose={() => {
            setGrant(null);
            onChanged();
          }}
        />
      )}
    </div>
  );
}

const FILTERS = ["all", "open", "problem", "matched", "expired"] as const;

function ProgramQuotesView({
  program,
  onChecked,
}: {
  program: Program;
  onChecked?: () => void;
}) {
  const [status, setStatus] = useState<(typeof FILTERS)[number]>("all");
  const [data, setData] = useState<ProgramQuotes | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [open, setOpen] = useState<string | null>(null);
  const [checking, setChecking] = useState(false);

  const load = useCallback(() => {
    apiGet<ProgramQuotes>(
      `/api/v1/buyback/programs/${program.id}/quotes?status=${status}`,
    )
      .then(setData)
      .catch((e) => setError(errorMessage(e)));
  }, [program.id, status]);
  useEffect(load, [load]);

  const check = async () => {
    setChecking(true);
    setError(null);
    try {
      await apiSend("POST", `/api/v1/buyback/programs/${program.id}/check`);
      load();
      onChecked?.();
    } catch (e) {
      setError(errorMessage(e));
    }
    setChecking(false);
  };

  if (!data) return error ? <Note>{error}</Note> : <Loading />;
  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center gap-2">
        <h3 className="text-sm font-medium text-slate-200">Quotes</h3>
        <span className="text-xs text-slate-500">
          {data.open} open · {data.problems} with problems ·{" "}
          {isk(data.matched_30d_isk)} ISK matched in 30 days
          {program.checked_at &&
            ` · contracts checked ${new Date(program.checked_at).toLocaleTimeString()}`}
        </span>
        <span className="flex-1" />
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
        <button className={button} disabled={checking} onClick={check}>
          <RefreshCw className="h-3.5 w-3.5" /> Check contracts now
        </button>
      </div>
      {error && <Note>{error}</Note>}
      {data.quotes.length === 0 ? (
        <p className="text-sm text-slate-500">No quotes.</p>
      ) : (
        <table className="w-full text-sm">
          <thead>
            <tr>
              <th className={th}>Code</th>
              <th className={th}>Pilot</th>
              <th className={th}>Total</th>
              <th className={th}>Status</th>
              <th className={th}>Quoted</th>
            </tr>
          </thead>
          <tbody>
            {data.quotes.map((q) => (
              <Fragment key={q.id}>
                <tr
                  className="cursor-pointer align-top hover:bg-surface"
                  onClick={() => setOpen(open === q.id ? null : q.id)}
                >
                  <td className={`${td} font-mono`}>{q.code}</td>
                  <td className={td}>{q.pilot_name}</td>
                  <td className={td}>{isk(q.total, true)} ISK</td>
                  <td className={td}>
                    <Status q={q} />
                    {q.problem && (
                      <div className="mt-1 text-xs text-red-300">
                        {q.problem}
                      </div>
                    )}
                  </td>
                  <td className={td}>
                    {new Date(q.created_at).toLocaleString()}
                  </td>
                </tr>
                {open === q.id && (
                  <tr>
                    <td className={td} colSpan={5}>
                      <ul className="grid gap-x-6 text-xs text-slate-300 sm:grid-cols-2 lg:grid-cols-3">
                        {q.items.map((i) => (
                          <li key={i.type_id}>
                            {i.quantity.toLocaleString()} × {i.name} @{" "}
                            {isk(i.unit_price)}
                          </li>
                        ))}
                      </ul>
                    </td>
                  </tr>
                )}
              </Fragment>
            ))}
          </tbody>
        </table>
      )}
    </div>
  );
}

/**
 * "Where to contract": free text, with a search of stations and structures through the buyback
 * character's Find stations and structures sharing (ESI search shows the structures it can dock at).
 */
function PlaceField({
  value,
  onChange,
  character,
  onShare,
}: {
  value: string;
  onChange: (v: string) => void;
  character?: MyCharacter;
  onShare: (c: MyCharacter) => void;
}) {
  const [results, setResults] = useState<Place[] | null>(null);
  const [searching, setSearching] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const search = async () => {
    if (!character) return;
    setSearching(true);
    setError(null);
    try {
      const q = encodeURIComponent(value.trim());
      setResults(
        await apiGet<Place[]>(
          `/api/v1/buyback/places?character_id=${character.character_id}&q=${q}`,
        ),
      );
    } catch (e) {
      setError(errorMessage(e));
    }
    setSearching(false);
  };

  return (
    <div className="relative space-y-1 text-xs text-slate-400">
      <label className="space-y-1">
        <span>Where to contract</span>
        <div className="flex gap-1.5">
          <input
            className={`${input} w-full`}
            value={value}
            maxLength={100}
            onChange={(e) => {
              onChange(e.target.value);
              setResults(null);
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter" && character?.shares_places) {
                e.preventDefault();
                search();
              }
            }}
            placeholder="Jita IV - Moon 4 - Caldari Navy Assembly Plant"
          />
          {character?.shares_places && (
            <button
              type="button"
              className={button}
              disabled={searching || value.trim().length < 3}
              onClick={search}
              title="Search stations and structures"
              aria-label="Search stations and structures"
            >
              <Search className="h-3.5 w-3.5" />
            </button>
          )}
        </div>
      </label>
      {character && !character.shares_places && (
        <button
          type="button"
          className="text-[11px] text-slate-500 hover:text-slate-200"
          onClick={() => onShare(character)}
        >
          Search by name: share Find stations and structures for{" "}
          {character.character_name}
        </button>
      )}
      {error && <p className="text-red-300">{error}</p>}
      {results && (
        <ul className="absolute z-10 mt-1 max-h-60 w-full overflow-auto rounded-xl border border-line bg-surface p-1 shadow-lg">
          {results.length === 0 ? (
            <li className="px-2 py-1.5 text-slate-500">
              Nothing found that {character?.character_name} can see.
            </li>
          ) : (
            results.map((r) => (
              <li key={r.id}>
                <button
                  type="button"
                  className="w-full rounded-lg px-2 py-1.5 text-left text-slate-200 hover:bg-white/5"
                  onClick={() => {
                    onChange(r.name.slice(0, 100));
                    setResults(null);
                  }}
                >
                  {r.name} <span className="text-slate-500">({r.kind})</span>
                </button>
              </li>
            ))
          )}
        </ul>
      )}
    </div>
  );
}
