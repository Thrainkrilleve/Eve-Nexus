// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useCallback, useEffect, useMemo, useState } from "react";
import { Link, useParams, useSearchParams } from "react-router-dom";
import { AlertTriangle, ArrowLeft, Box, Check, ChevronRight, Eye, Loader2, Lock, Rocket, Search, X } from "lucide-react";
import { apiGet, errorMessage } from "../lib/api";
import { evePortrait, typeRender } from "../lib/eveImages";
import { PAGE_SIZE, Pager } from "../components/Pager";
import { PilotView } from "./Pilot";
import { ContactsTab, ContractsTab, HistoryTab, KillsTab, MailTab, MarketTab, NotificationsTab } from "./AccountActivity";
import { ReportTab } from "./Report";
import { HrSnapshotTab } from "./HrSnapshot";
import { useMe } from "../lib/me";
import { StructureHint } from "../components/StructureHint";

/* ------------------------------------------------------------------------ */
/* Types: mirror crates/core-api/src/account.rs                             */
/* ------------------------------------------------------------------------ */

type SectionState = "on" | "off" | "no_token" | "not_granted" | "declined" | "not_requested";
interface OverviewCharacter {
  character_id: number;
  character_name: string;
  is_main: boolean;
  corporation_id: number;
  alliance_id: number | null;
  token_status: string | null;
  sections: Record<string, SectionState>;
  total_sp: number | null;
  balance: number | null;
  assets_value: number | null;
  ships: number | null;
  location: {
    solar_system_id: number;
    station_id: number | null;
    structure_id: number | null;
    ship_type_id: number;
    ship_name: string;
    online: boolean;
    last_login: string | null;
  } | null;
  birthday: string | null;
  security_status: number | null;
}
interface Overview {
  account_id: string;
  own: boolean;
  viewing_as_leader_of: string | null;
  characters: OverviewCharacter[];
  totals: { total_sp: number; balance: number; assets_value: number; ships: number };
  names: Record<string, string>;
  types: Record<string, { name: string; group: string | null }>;
}

/* ------------------------------------------------------------------------ */
/* Formatting                                                               */
/* ------------------------------------------------------------------------ */

export const isk = (n: number) =>
  Math.abs(n) >= 1e12
    ? `${(n / 1e12).toFixed(2)}t`
    : Math.abs(n) >= 1e9
      ? `${(n / 1e9).toFixed(2)}b`
      : Math.abs(n) >= 1e6
        ? `${(n / 1e6).toFixed(1)}m`
        : Math.abs(n) >= 1e3
          ? `${(n / 1e3).toFixed(0)}k`
          : `${Math.round(n)}`;
const sp = (n: number) => (n >= 1e6 ? `${(n / 1e6).toFixed(1)}m` : `${Math.round(n / 1000)}k`);
const date = (s: string | null | undefined) => (s ? new Date(s).toLocaleDateString(undefined, { year: "numeric", month: "short", day: "numeric", timeZone: "UTC" }) : "—");
const dateTime = (s: string) => new Date(s).toLocaleString(undefined, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });
function ago(s: string | null | undefined): string {
  if (!s) return "never";
  const mins = Math.round((Date.now() - new Date(s).getTime()) / 60000);
  if (mins < 0 || !isFinite(mins)) return "just now";
  if (mins < 60) return `${mins} min ago`;
  if (mins < 48 * 60) return `${Math.round(mins / 60)} h ago`;
  return `${Math.round(mins / 1440)} days ago`;
}
function until(s: string | null): string {
  if (!s) return "paused";
  const mins = Math.round((new Date(s).getTime() - Date.now()) / 60000);
  if (mins <= 0) return "done";
  if (mins < 60) return `${mins} min`;
  if (mins < 48 * 60) return `${Math.floor(mins / 60)} h ${mins % 60} min`;
  return `${Math.floor(mins / 1440)} d ${Math.floor((mins % 1440) / 60)} h`;
}
const placeName = (names: Record<string, string>, id: number) =>
  names[id] ?? (id > 1e12 ? `Player structure #${id}` : id >= 30000000 && id < 33000000 ? `System #${id}` : `#${id}`);
const typeIcon = (typeId: number) => `https://images.evetech.net/types/${typeId}/icon?size=32`;

const STATE_TEXT: Record<SectionState, string> = {
  on: "",
  off: "Switched off by the pilot",
  no_token: "Sovrel lost access to this character",
  not_granted: "Not shared",
  declined: "The pilot chose not to share this",
  not_requested: "The organisation has this turned off",
};

const TABS = [
  { key: "overview", label: "Overview" },
  { key: "skills", label: "Skills" },
  { key: "clones", label: "Clones" },
  { key: "assets", label: "Assets" },
  { key: "wallet", label: "Wallet" },
  { key: "market", label: "Market" },
  { key: "contracts", label: "Contracts" },
  { key: "mail", label: "Mail" },
  { key: "notifications", label: "Notifications" },
  { key: "contacts", label: "Contacts" },
  { key: "kills", label: "Kills" },
  { key: "history", label: "History" },
  // Leaders, HR and superadmins only: never on the pilot's own account.
  { key: "report", label: "Report" },
  // What a pilot who applied shared before switching it off; leaders only.
  { key: "hr_snapshot", label: "HR snapshot" },
] as const;
type TabKey = (typeof TABS)[number]["key"];

const card = "rounded-2xl border border-line bg-surface p-4";
const th = "py-2 pr-3 text-left text-[11px] font-semibold tracking-wide text-slate-500 uppercase";
const td = "py-1.5 pr-3";
const input = "rounded-lg border border-line bg-canvas px-3 py-1.5 text-sm text-slate-100 placeholder:text-slate-500 focus:border-accent focus:outline-none";

/* ------------------------------------------------------------------------ */
/* Page                                                                     */
/* ------------------------------------------------------------------------ */

export function Account() {
  const { id } = useParams();
  const [params, setParams] = useSearchParams();
  const tab = (TABS.find((t) => t.key === params.get("tab"))?.key ?? "overview") as TabKey;
  const character = params.get("character") ? Number(params.get("character")) : null;
  const [data, setData] = useState<Overview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const { state: meState } = useMe();
  const isSuperadmin = meState.status === "ready" && meState.me.is_superadmin;

  useEffect(() => {
    setData(null);
    apiGet<Overview>(`/api/v1/accounts/${id}`)
      .then(setData)
      .catch((e) => setError(errorMessage(e)));
  }, [id]);

  /** Changes the query string; `page` and filters reset unless kept. */
  const go = useCallback(
    (changes: Record<string, string | number | null>, keep = false) => {
      const next = new URLSearchParams(keep ? params : undefined);
      if (!keep) {
        for (const k of ["tab", "character"]) {
          const v = params.get(k);
          if (v) next.set(k, v);
        }
      }
      for (const [k, v] of Object.entries(changes)) {
        if (v === null || v === "") next.delete(k);
        else next.set(k, String(v));
      }
      if (next.toString() !== params.toString()) setParams(next);
    },
    [params, setParams],
  );

  if (error)
    return (
      <div className="mx-auto max-w-3xl rounded-2xl border border-line bg-surface p-6 text-sm text-slate-300">
        {error.includes("not found") ? "This account isn't yours, and you don't lead its corporation or alliance." : error}
      </div>
    );
  if (!data)
    return (
      <div className="grid place-items-center py-20 text-slate-500">
        <Loader2 className="h-5 w-5 animate-spin" />
      </div>
    );

  const main = data.characters.find((c) => c.is_main) ?? data.characters[0];
  // The server decides (404 for anyone else); this only hides the tab from the pilot themself.
  const showReport = !data.own || isSuperadmin;
  const name = (n: number | null | undefined) => (n == null ? "—" : (data.names[n] ?? `#${n}`));

  return (
    <div className="nx-quick mx-auto max-w-6xl space-y-4">
      <Link to={data.own ? "/characters" : "/leadership/members"} className="inline-flex items-center gap-1 text-xs text-slate-400 hover:text-slate-200">
        <ArrowLeft className="h-3.5 w-3.5" /> {data.own ? "Characters" : "Members"}
      </Link>

      {data.viewing_as_leader_of && (
        <div className="flex items-start gap-2 rounded-xl border border-amber-500/30 bg-warn/10 px-4 py-3 text-xs text-amber-200">
          <Eye className="mt-0.5 h-4 w-4 shrink-0" />
          <span>
            Viewing as a leader of <strong>{data.viewing_as_leader_of}</strong> (read-only). Each tab you open is recorded in the audit log. The pilot decides what
            is shared on their own Characters page.
          </span>
        </div>
      )}

      {main && (
        <header className="flex flex-wrap items-center gap-5 rounded-2xl border border-line bg-surface p-5">
          <img src={evePortrait("characters", main.character_id, 128)} alt="" className="h-20 w-20 rounded-2xl" />
          <div className="min-w-0 flex-1">
            <h1 className="text-2xl font-bold text-slate-100">{main.character_name}</h1>
            <div className="mt-1 flex flex-wrap items-center gap-3 text-sm text-slate-300">
              <span className="flex items-center gap-1.5">
                <img src={evePortrait("corporations", main.corporation_id, 32)} alt="" className="h-5 w-5 rounded" />
                {name(main.corporation_id)}
              </span>
              {main.alliance_id && (
                <span className="flex items-center gap-1.5">
                  <img src={evePortrait("alliances", main.alliance_id, 32)} alt="" className="h-5 w-5 rounded" />
                  {name(main.alliance_id)}
                </span>
              )}
            </div>
          </div>
          <dl className="grid grid-cols-2 gap-x-6 gap-y-1 sm:grid-cols-5">
            <Total label="Characters" value={data.characters.length} />
            <Total label="Skill points" value={sp(data.totals.total_sp)} />
            <Total label="Wallets" value={`${isk(data.totals.balance)} ISK`} />
            <Total label="Assets (est.)" value={`${isk(data.totals.assets_value)} ISK`} />
            <Total label="Ships" value={data.totals.ships} />
          </dl>
        </header>
      )}

      <nav className="flex flex-wrap gap-1.5" aria-label="Characters">
        <Chip active={character == null} onClick={() => go({ character: null }, true)}>
          All characters
        </Chip>
        {data.characters.map((c) => (
          <Chip key={c.character_id} active={character === c.character_id} onClick={() => go({ character: c.character_id, page: null, container: null, location: null }, true)}>
            <img src={evePortrait("characters", c.character_id, 32)} alt="" className="h-5 w-5 rounded-full" />
            {c.character_name}
            {c.token_status !== "valid" && <AlertTriangle className="h-3 w-3 text-amber-400" aria-label="Token problem" />}
          </Chip>
        ))}
      </nav>

      <nav className="flex gap-1 overflow-x-auto border-b border-line" aria-label="Sections">
        {TABS.filter((t) => (t.key !== "report" || showReport) && (t.key !== "hr_snapshot" || !data.own)).map((t) => (
          <button
            key={t.key}
            onClick={() => go({ tab: t.key === "overview" ? null : t.key })}
            className={`-mb-px shrink-0 border-b-2 px-3 py-2 text-sm ${tab === t.key ? "border-accent text-slate-100" : "border-transparent text-slate-400 hover:text-slate-200"}`}
          >
            {t.label}
          </button>
        ))}
      </nav>

      {tab === "overview" &&
        (character != null ? <PilotView key={character} id={character} /> : <OverviewTab data={data} select={(c) => go({ character: c }, true)} />)}
      {tab === "skills" && <SkillsTab account={data} character={character} />}
      {tab === "clones" && <ClonesTab account={data} character={character} />}
      {tab === "assets" && <AssetsTab account={data} character={character} params={params} go={go} />}
      {tab === "wallet" && <WalletTab account={data} character={character} params={params} go={go} />}
      {tab === "market" && <MarketTab account={data} character={character} params={params} go={go} />}
      {tab === "contracts" && <ContractsTab account={data} character={character} params={params} go={go} />}
      {tab === "mail" && <MailTab account={data} character={character} params={params} go={go} />}
      {tab === "notifications" && <NotificationsTab account={data} character={character} params={params} go={go} />}
      {tab === "contacts" && <ContactsTab account={data} character={character} params={params} go={go} />}
      {tab === "kills" && <KillsTab account={data} character={character} params={params} go={go} />}
      {tab === "history" && <HistoryTab account={data} character={character} />}
      {tab === "report" && showReport && <ReportTab accountId={data.account_id} />}
      {tab === "hr_snapshot" && !data.own && <HrSnapshotTab accountId={data.account_id} />}
    </div>
  );
}

function Total({ label, value }: { label: string; value: React.ReactNode }) {
  return (
    <div>
      <dt className="text-[11px] text-slate-500">{label}</dt>
      <dd className="font-mono-tabular text-sm text-slate-100">{value}</dd>
    </div>
  );
}

function Chip({ active, onClick, children }: { active: boolean; onClick: () => void; children: React.ReactNode }) {
  return (
    <button
      onClick={onClick}
      className={`inline-flex items-center gap-1.5 rounded-full border px-2.5 py-1 text-xs ${active ? "border-accent bg-accent/12 text-slate-100" : "border-line text-slate-400 hover:text-slate-200"}`}
    >
      {children}
    </button>
  );
}

function Loading() {
  return (
    <div className="grid place-items-center py-16 text-slate-500">
      <Loader2 className="h-5 w-5 animate-spin" />
    </div>
  );
}

function Note({ children }: { children: React.ReactNode }) {
  return <div className={`${card} text-sm text-slate-400`}>{children}</div>;
}

/** Characters on the account whose category is not shared, with why. */
function NotShared({ account, section, label }: { account: Overview; section: string; label: string }) {
  const off = account.characters.filter((c) => c.sections[section] !== "on");
  if (!off.length) return null;
  return (
    <p className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px] text-slate-500">
      <Lock className="h-3 w-3" /> {label} not shown for:
      {off.map((c) => (
        <span key={c.character_id}>
          {c.character_name} <span className="text-slate-600">({STATE_TEXT[c.sections[section]].toLowerCase()})</span>
        </span>
      ))}
    </p>
  );
}

/** Loads a tab's data; `key` changes reload it. */
function useTab<T>(url: string | null) {
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!url) return;
    let live = true;
    setError(null);
    apiGet<T>(url)
      .then((d) => live && setData(d))
      .catch((e) => live && setError(errorMessage(e)));
    return () => {
      live = false;
    };
  }, [url]);
  return { data, error };
}

/* ------------------------------------------------------------------------ */
/* Overview                                                                 */
/* ------------------------------------------------------------------------ */

function OverviewTab({ data, select }: { data: Overview; select: (c: number) => void }) {
  const name = (n: number | null | undefined) => (n == null ? "—" : (data.names[n] ?? `#${n}`));
  const cell = (c: OverviewCharacter, section: string, v: React.ReactNode) =>
    c.sections[section] === "on" ? (
      v
    ) : (
      <span title={STATE_TEXT[c.sections[section]]} className="text-slate-600">
        <Lock className="inline h-3 w-3" />
      </span>
    );
  return (
    <section className={card}>
      <div className="overflow-x-auto">
        <table className="w-full text-sm">
          <thead>
            <tr className="border-b border-line">
              <th className={th}>Character</th>
              <th className={`${th} text-right`}>Skill points</th>
              <th className={`${th} text-right`}>Wallet</th>
              <th className={`${th} text-right`}>Assets (est.)</th>
              <th className={th}>Ship</th>
              <th className={th}>Location</th>
              <th className={th}>Last login</th>
            </tr>
          </thead>
          <tbody>
            {data.characters.map((c) => (
              <tr key={c.character_id} className="border-b border-line/50 hover:bg-canvas">
                <td className={td}>
                  <button onClick={() => select(c.character_id)} className="flex items-center gap-2 text-left text-slate-100 hover:text-accent">
                    <img src={evePortrait("characters", c.character_id, 32)} alt="" className="h-7 w-7 rounded-full" />
                    <span>
                      {c.character_name}
                      {c.is_main && <span className="ml-1.5 text-[10px] font-bold text-accent">MAIN</span>}
                      <span className="block text-[11px] text-slate-500">
                        {name(c.corporation_id)}
                        {c.birthday && ` · born ${date(c.birthday)}`}
                      </span>
                    </span>
                    {c.token_status !== "valid" && <AlertTriangle className="h-3.5 w-3.5 text-amber-400" aria-label="Token problem" />}
                  </button>
                </td>
                <td className={`${td} text-right font-mono-tabular`}>{cell(c, "skills", c.total_sp != null ? sp(c.total_sp) : "—")}</td>
                <td className={`${td} text-right font-mono-tabular`}>{cell(c, "wallet", c.balance != null ? isk(c.balance) : "—")}</td>
                <td className={`${td} text-right font-mono-tabular`}>{cell(c, "assets", c.assets_value != null ? isk(c.assets_value) : "—")}</td>
                <td className={td}>
                  {cell(
                    c,
                    "location",
                    c.location ? (
                      <span className="flex items-center gap-1.5 text-xs text-slate-300">
                        <img src={typeRender(c.location.ship_type_id, 64)} alt="" className="h-6 w-6 rounded bg-black mix-blend-screen" />
                        {data.types[c.location.ship_type_id]?.name ?? "—"}
                      </span>
                    ) : (
                      "—"
                    ),
                  )}
                </td>
                <td className={`${td} text-xs text-slate-300`}>
                  {cell(c, "location", c.location ? `${name(c.location.solar_system_id)}${c.location.station_id ? ` · ${name(c.location.station_id)}` : ""}` : "—")}
                </td>
                <td className={`${td} text-xs`}>
                  {cell(
                    c,
                    "location",
                    c.location ? <span className={c.location.online ? "text-emerald-300" : "text-slate-400"}>{c.location.online ? "Online" : ago(c.location.last_login)}</span> : "—",
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <p className="mt-3 text-[11px] text-slate-500">
        Pick a character for their page. Asset values use CCP's average market prices and are estimates. <Lock className="inline h-3 w-3" /> means the
        pilot doesn't share it.
      </p>
    </section>
  );
}

/* ------------------------------------------------------------------------ */
/* Skills                                                                   */
/* ------------------------------------------------------------------------ */

interface SkillsView {
  characters: number[];
  character_id: number | null;
  total_sp: number | null;
  unallocated_sp: number | null;
  fetched_at: string | null;
  skills: { skill_id: number; name: string | null; group_name: string | null; trained_level: number; active_level: number; skillpoints: number }[];
  queue: {
    queue_position: number;
    skill_id: number;
    name: string | null;
    group_name: string | null;
    finished_level: number;
    start_date: string | null;
    finish_date: string | null;
    level_start_sp: number | null;
    level_end_sp: number | null;
    training_start_sp: number | null;
  }[];
  history: { day: string; total_sp: number }[];
}

const ROMAN = ["0", "I", "II", "III", "IV", "V"];

function SkillsTab({ account, character }: { account: Overview; character: number | null }) {
  const { data, error } = useTab<SkillsView>(`/api/v1/accounts/${account.account_id}/skills${character ? `?character=${character}` : ""}`);
  const [filter, setFilter] = useState("");
  const [mode, setMode] = useState<"trained" | "queue">("trained");
  const [open, setOpen] = useState<string | null>(null);
  const [hover, setHover] = useState<string | null>(null);
  const [trail, setTrail] = useState<number[]>([]);
  const selected = trail.length ? trail[trail.length - 1] : null;

  // Groups by skill points, largest first; the top seven get their own colour.
  const groups = useMemo(() => {
    const m = new Map<string, { name: string; sp: number; skills: SkillsView["skills"] }>();
    for (const s of data?.skills ?? []) {
      const g = s.group_name ?? "Other";
      const e = m.get(g) ?? { name: g, sp: 0, skills: [] };
      e.sp += s.skillpoints;
      e.skills.push(s);
      m.set(g, e);
    }
    return [...m.values()].sort((a, b) => b.sp - a.sp).map((g, i) => ({ ...g, color: SERIES[Math.min(i, SERIES.length - 1)] }));
  }, [data]);
  const colorOf = (g: string) => groups.find((x) => x.name === g)?.color ?? SERIES[SERIES.length - 1];
  const levels = useMemo(() => new Map((data?.skills ?? []).map((s) => [s.skill_id, s.trained_level])), [data]);

  // Skill points still to train in the queue, by group.
  const queued = useMemo(() => {
    const m = new Map<string, number>();
    for (const q of data?.queue ?? []) {
      const start = Math.max(q.level_start_sp ?? 0, q.training_start_sp ?? 0);
      const left = Math.max(0, (q.level_end_sp ?? 0) - start);
      const g = q.group_name ?? "Other";
      m.set(g, (m.get(g) ?? 0) + left);
    }
    return [...m.entries()].map(([name, value]) => ({ name, value })).sort((a, b) => b.value - a.value);
  }, [data]);

  const pick = (id: number) => {
    setTrail((t) => [...t.filter((x) => x !== id), id]);
    requestAnimationFrame(() => document.getElementById("skill-detail")?.scrollIntoView({ behavior: "smooth", block: "nearest" }));
  };

  if (error) return <Note>{error}</Note>;
  if (!data) return <Loading />;
  if (data.character_id == null)
    return (
      <Note>
        {character ? "This character doesn't share skills." : "No character on this account shares skills."} <NotShared account={account} section="skills" label="Skills" />
      </Note>
    );
  const who = account.characters.find((c) => c.character_id === data.character_id);
  const level5 = data.skills.filter((s) => s.trained_level === 5).length;
  const q = filter.trim().toLowerCase();
  const matches = (s: SkillsView["skills"][number]) => !q || `${s.name} ${s.group_name}`.toLowerCase().includes(q);
  const shown = groups.filter((g) => g.skills.some(matches));
  const maxSp = Math.max(1, ...groups.map((g) => g.sp));

  // Donut: the top seven groups, then everything else in one slice.
  const slices =
    mode === "trained"
      ? [
          ...groups.slice(0, SERIES.length - 1).map((g) => ({ name: g.name, value: g.sp, color: g.color })),
          ...(groups.length >= SERIES.length
            ? [{ name: OTHER, value: groups.slice(SERIES.length - 1).reduce((n, g) => n + g.sp, 0), color: SERIES[SERIES.length - 1] }]
            : []),
        ]
      : queued.map((x) => ({ ...x, color: colorOf(x.name) }));
  const total = slices.reduce((n, s) => n + s.value, 0);
  const focus = slices.find((s) => s.name === (hover ?? open));

  return (
    <div className="space-y-4">
      {character == null && (
        <p className="text-xs text-slate-400">
          Showing <strong className="text-slate-200">{who?.character_name}</strong>. Skills are per character; pick one above.
        </p>
      )}
      <div className="grid gap-4 lg:grid-cols-[1fr_22rem]">
        <section className={card}>
          <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
            <Total label="Total" value={`${sp(data.total_sp ?? 0)} SP`} />
            <Total label="Unallocated" value={`${sp(data.unallocated_sp ?? 0)} SP`} />
            <Total label="Skills" value={data.skills.length} />
            <Total label="At level V" value={level5} />
          </div>
          <SpChart points={data.history} />
        </section>
        <section className={card}>
          <h2 className="mb-2 text-sm font-semibold text-slate-100">Training queue</h2>
          {data.queue.length === 0 ? (
            <p className="text-xs text-amber-300/80">The skill queue is empty.</p>
          ) : (
            <ol className="max-h-64 space-y-1.5 overflow-y-auto">
              {data.queue.map((q, i) => {
                const span = (q.level_end_sp ?? 0) - (q.level_start_sp ?? 0);
                const done = i === 0 && span > 0 && q.training_start_sp != null ? ((q.training_start_sp - (q.level_start_sp ?? 0)) / span) * 100 : 0;
                return (
                  <li key={q.queue_position} className="text-xs">
                    <div className="flex justify-between gap-2 text-slate-300">
                      <button className="flex min-w-0 items-center gap-1.5 truncate text-left hover:text-slate-100" onClick={() => pick(q.skill_id)}>
                        <span className={`h-2 w-2 shrink-0 rounded-full ${colorOf(q.group_name ?? "Other").bg}`} />
                        <span className="truncate">
                          {q.name ?? `#${q.skill_id}`} {ROMAN[q.finished_level]}
                        </span>
                      </button>
                      <span className="font-mono-tabular text-slate-500">{until(q.finish_date)}</span>
                    </div>
                    {i === 0 && (
                      <div className="mt-0.5 h-1 rounded bg-canvas">
                        <div className="h-1 rounded bg-accent/70" style={{ width: `${Math.max(2, Math.min(100, done))}%` }} />
                      </div>
                    )}
                  </li>
                );
              })}
            </ol>
          )}
        </section>
      </div>

      <section className={card}>
        <div className="mb-4 flex flex-wrap items-center gap-2">
          <h2 className="flex-1 text-sm font-semibold text-slate-100">Where the skill points are</h2>
          <div className="relative">
            <Search className="absolute top-2 left-2.5 h-3.5 w-3.5 text-slate-500" />
            <input className={`${input} pl-8`} placeholder="Find a skill" value={filter} onChange={(e) => setFilter(e.target.value)} />
          </div>
        </div>
        <div className="grid gap-6 lg:grid-cols-[15rem_1fr]">
          <div className="flex flex-col items-center gap-3">
            <div className="flex rounded-lg border border-line p-0.5 text-xs">
              {(["trained", "queue"] as const).map((m) => (
                <button
                  key={m}
                  onClick={() => setMode(m)}
                  className={`rounded-md px-2.5 py-1 ${mode === m ? "bg-raised text-slate-100" : "text-slate-400 hover:text-slate-200"}`}
                >
                  {m === "trained" ? "Trained" : "In the queue"}
                </button>
              ))}
            </div>
            <Donut
              slices={slices}
              active={focus?.name ?? null}
              onHover={setHover}
              onPick={(n) => n !== OTHER && setOpen((o) => (o === n ? null : n))}
              center={
                total === 0 ? (
                  <span className="text-xs text-slate-500">{mode === "queue" ? "Queue is empty" : "No skills"}</span>
                ) : focus ? (
                  <>
                    <span className="font-mono-tabular text-lg text-slate-100">{Math.round((focus.value / total) * 100)}%</span>
                    <span className="max-w-[7.5rem] text-center text-[11px] leading-tight text-slate-400">{focus.name}</span>
                    <span className="font-mono-tabular text-[11px] text-slate-500">{sp(focus.value)} SP</span>
                  </>
                ) : (
                  <>
                    <span className="font-mono-tabular text-lg text-slate-100">{sp(total)}</span>
                    <span className="text-[11px] text-slate-400">{mode === "trained" ? "SP trained" : "SP queued"}</span>
                  </>
                )
              }
            />
            <p className="text-center text-[11px] text-slate-500">
              {mode === "trained" ? "Share of trained skill points by group." : "Where the queued skill points will go."} Pick a slice to open its group.
            </p>
          </div>

          <ul className="space-y-1">
            {shown.length === 0 && <li className="text-xs text-slate-500">No skill matches “{filter}”.</li>}
            {shown.map((g) => {
              const isOpen = open === g.name || (q !== "" && shown.length <= 3);
              const atV = g.skills.filter((s) => s.trained_level === 5).length;
              return (
                <li key={g.name} onMouseEnter={() => setHover(g.name)} onMouseLeave={() => setHover(null)}>
                  <button
                    className={`grid w-full grid-cols-[1rem_11rem_1fr_4rem] items-center gap-3 rounded-lg px-2 py-1.5 text-left text-xs hover:bg-raised ${isOpen ? "bg-raised" : ""}`}
                    onClick={() => setOpen((o) => (o === g.name ? null : g.name))}
                    aria-expanded={isOpen}
                  >
                    <ChevronRight className={`h-3.5 w-3.5 text-slate-500 transition-transform ${isOpen ? "rotate-90" : ""}`} />
                    <span className="truncate text-slate-200">
                      {g.name} <span className="text-slate-500">· {g.skills.length}</span>
                    </span>
                    <span className="h-2 rounded-full bg-canvas">
                      <span className={`block h-2 rounded-full ${g.color.bg}`} style={{ width: `${Math.max(1, (g.sp / maxSp) * 100)}%` }} />
                    </span>
                    <span className="text-right font-mono-tabular text-slate-400">{sp(g.sp)}</span>
                  </button>
                  {isOpen && (
                    <div className="mb-2 ml-9 mt-1">
                      <p className="mb-1 text-[11px] text-slate-500">
                        {atV} of {g.skills.length} at level V. Pick a skill to see what it needs and unlocks.
                      </p>
                      <ul className="grid gap-x-6 gap-y-0.5 sm:grid-cols-2">
                        {g.skills.filter(matches).map((s) => (
                          <li key={s.skill_id}>
                            <button
                              onClick={() => pick(s.skill_id)}
                              className={`flex w-full items-center justify-between gap-2 rounded px-1.5 py-0.5 text-left text-xs hover:bg-canvas ${selected === s.skill_id ? "bg-canvas text-slate-100" : "text-slate-400"}`}
                            >
                              <span className="truncate">{s.name ?? `#${s.skill_id}`}</span>
                              <span className="flex items-center gap-2">
                                <span className="font-mono-tabular text-[11px] text-slate-600">{sp(s.skillpoints)}</span>
                                <Pips level={s.trained_level} active={s.active_level} />
                              </span>
                            </button>
                          </li>
                        ))}
                      </ul>
                    </div>
                  )}
                </li>
              );
            })}
          </ul>
        </div>
        <p className="mt-3 text-[11px] text-slate-500">Updated {ago(data.fetched_at)}. A dimmed pip is trained but not usable now (for example, an Alpha clone).</p>
      </section>

      {selected != null && (
        <SkillDetail
          id={selected}
          levels={levels}
          canBack={trail.length > 1}
          back={() => setTrail((t) => t.slice(0, -1))}
          close={() => setTrail([])}
          pick={pick}
        />
      )}
      <NotShared account={account} section="skills" label="Skills" />
    </div>
  );
}

/** Colour classes per chart series, written out in full so Tailwind generates them. */
const SERIES = [
  { bg: "bg-chart-1", stroke: "stroke-chart-1" },
  { bg: "bg-chart-2", stroke: "stroke-chart-2" },
  { bg: "bg-chart-3", stroke: "stroke-chart-3" },
  { bg: "bg-chart-4", stroke: "stroke-chart-4" },
  { bg: "bg-chart-5", stroke: "stroke-chart-5" },
  { bg: "bg-chart-6", stroke: "stroke-chart-6" },
  { bg: "bg-chart-7", stroke: "stroke-chart-7" },
  { bg: "bg-chart-8", stroke: "stroke-chart-8" },
];
const OTHER = "Everything else";

function Donut({
  slices,
  active,
  onHover,
  onPick,
  center,
  format = (v: number) => `${sp(v)} SP`,
  label = "Skill points by group",
}: {
  slices: { name: string; value: number; color: (typeof SERIES)[number] }[];
  active: string | null;
  onHover: (name: string | null) => void;
  onPick: (name: string) => void;
  center: React.ReactNode;
  format?: (v: number) => string;
  label?: string;
}) {
  const r = 70;
  const c = 2 * Math.PI * r;
  const total = slices.reduce((n, s) => n + s.value, 0);
  let offset = 0;
  return (
    <div className="relative h-48 w-48">
      <svg viewBox="0 0 180 180" className="h-full w-full -rotate-90" role="img" aria-label={label}>
        <circle cx={90} cy={90} r={r} fill="none" strokeWidth={22} className="stroke-canvas" />
        {total > 0 &&
          slices.map((s) => {
            const len = (s.value / total) * c;
            const gap = slices.length > 1 ? Math.min(1.5, len / 3) : 0;
            const el = (
              <circle
                key={s.name}
                cx={90}
                cy={90}
                r={r}
                fill="none"
                strokeWidth={active === s.name ? 28 : 22}
                strokeDasharray={`${Math.max(0, len - gap)} ${c}`}
                strokeDashoffset={-offset}
                className={`${s.color.stroke} cursor-pointer transition-[stroke-width,opacity] ${active && active !== s.name ? "opacity-40" : ""}`}
                onMouseEnter={() => onHover(s.name)}
                onMouseLeave={() => onHover(null)}
                onClick={() => onPick(s.name)}
              >
                <title>{`${s.name in REF_LABELS ? REF_LABELS[s.name] : s.name}: ${format(s.value)}`}</title>
              </circle>
            );
            offset += len;
            return el;
          })}
      </svg>
      <div className="pointer-events-none absolute inset-0 flex flex-col items-center justify-center">{center}</div>
    </div>
  );
}

interface SkillLinks {
  skill_id: number;
  name: string | null;
  group_name: string | null;
  requires: { type_id: number; name: string | null; group_name: string | null; level: number }[];
  unlocks: { type_id: number; name: string; group_name: string | null; category_id: number; level: number; needs: [number, number][] }[];
  other: { category: string; count: number }[];
}

/** What a skill needs, and what it opens up, against this pilot's trained levels. */
function SkillDetail({
  id,
  levels,
  canBack,
  back,
  close,
  pick,
}: {
  id: number;
  levels: Map<number, number>;
  canBack: boolean;
  back: () => void;
  close: () => void;
  pick: (id: number) => void;
}) {
  const { data, error } = useTab<SkillLinks>(`/api/v1/skills/${id}`);
  const [onlyUsable, setOnlyUsable] = useState(false);
  const has = (needs: [number, number][]) => needs.every(([s, l]) => (levels.get(s) ?? 0) >= l);
  const ready = data?.skill_id === id ? data : null;
  const skills = ready?.unlocks.filter((u) => u.category_id === SKILL_CATEGORY) ?? [];
  const ships = ready?.unlocks.filter((u) => u.category_id !== SKILL_CATEGORY) ?? [];
  const usable = ships.filter((s) => has(s.needs));
  const shipGroups = useMemo(() => {
    const m = new Map<string, typeof ships>();
    for (const s of onlyUsable ? ships.filter((x) => has(x.needs)) : ships) m.set(s.group_name ?? "Other", [...(m.get(s.group_name ?? "Other") ?? []), s]);
    return [...m.entries()];
  }, [ready, onlyUsable, levels]);
  const mine = levels.get(id) ?? 0;

  return (
    <section id="skill-detail" className={`${card} scroll-mt-4`}>
      <div className="mb-4 flex items-start gap-3">
        <div className="min-w-0 flex-1">
          <p className="text-[11px] uppercase tracking-wider text-slate-500">{ready?.group_name ?? "Skill"}</p>
          <h2 className="text-base font-semibold text-slate-100">{ready?.name ?? "…"}</h2>
          <p className="mt-0.5 flex items-center gap-2 text-xs text-slate-400">
            {mine > 0 ? (
              <>
                Trained to {ROMAN[mine]} <Pips level={mine} active={mine} />
              </>
            ) : (
              "Not trained"
            )}
          </p>
        </div>
        {canBack && (
          <button onClick={back} className="flex items-center gap-1 rounded-lg border border-line px-2.5 py-1 text-xs text-slate-300 hover:bg-raised">
            <ArrowLeft className="h-3.5 w-3.5" /> Back
          </button>
        )}
        <button onClick={close} className="rounded-lg border border-line px-2.5 py-1 text-xs text-slate-300 hover:bg-raised">
          Close
        </button>
      </div>
      {error && <Note>{error}</Note>}
      {!ready && !error && <Loading />}
      {ready && (
        <div className="grid gap-6 lg:grid-cols-[18rem_1fr]">
          <div>
            <h3 className="mb-2 text-xs font-semibold text-slate-300">Needs</h3>
            {ready.requires.length === 0 ? (
              <p className="text-xs text-slate-500">Nothing: any pilot can train it.</p>
            ) : (
              <ul className="space-y-1">
                {ready.requires.map((r) => {
                  const ok = (levels.get(r.type_id) ?? 0) >= r.level;
                  return (
                    <li key={r.type_id}>
                      <button onClick={() => pick(r.type_id)} className="flex w-full items-center gap-2 rounded px-1.5 py-1 text-left text-xs hover:bg-raised">
                        {ok ? <Check className="h-3.5 w-3.5 text-ok" /> : <X className="h-3.5 w-3.5 text-crit" />}
                        <span className="flex-1 truncate text-slate-300">
                          {r.name ?? `#${r.type_id}`} {ROMAN[r.level]}
                        </span>
                        <span className="text-[11px] text-slate-500">{levels.get(r.type_id) ? `has ${ROMAN[levels.get(r.type_id) ?? 0]}` : "not trained"}</span>
                      </button>
                    </li>
                  );
                })}
              </ul>
            )}
          </div>

          <div className="space-y-4">
            <div>
              <h3 className="mb-2 text-xs font-semibold text-slate-300">Leads to these skills</h3>
              {skills.length === 0 ? (
                <p className="text-xs text-slate-500">No other skill needs it.</p>
              ) : (
                <div className="flex flex-wrap gap-1.5">
                  {skills.map((s) => {
                    const trained = (levels.get(s.type_id) ?? 0) > 0;
                    const open = has(s.needs);
                    return (
                      <button
                        key={s.type_id}
                        onClick={() => pick(s.type_id)}
                        title={trained ? "Already trained" : open ? "Can be trained now" : "Needs more skills first"}
                        className={`rounded-full border px-2.5 py-0.5 text-xs hover:bg-raised ${
                          trained ? "border-accent/40 text-slate-200" : open ? "border-ok/40 text-ok" : "border-line text-slate-500"
                        }`}
                      >
                        {s.name} <span className="text-slate-500">needs {ROMAN[s.level]}</span>
                      </button>
                    );
                  })}
                </div>
              )}
            </div>

            <div>
              <div className="mb-2 flex items-center gap-3">
                <h3 className="flex-1 text-xs font-semibold text-slate-300">
                  Ships that need it {ships.length > 0 && <span className="font-normal text-slate-500">· can fly {usable.length} of {ships.length}</span>}
                </h3>
                {ships.length > 0 && (
                  <label className="flex items-center gap-1.5 text-[11px] text-slate-400">
                    <input type="checkbox" checked={onlyUsable} onChange={(e) => setOnlyUsable(e.target.checked)} /> Only ones they can fly
                  </label>
                )}
              </div>
              {ships.length === 0 ? (
                <p className="text-xs text-slate-500">No ship needs it directly.</p>
              ) : (
                <div className="space-y-2">
                  {shipGroups.map(([g, list]) => (
                    <div key={g}>
                      <p className="mb-1 text-[11px] text-slate-500">{g}</p>
                      <div className="flex flex-wrap gap-1.5">
                        {list.map((s) => (
                          <span
                            key={s.type_id}
                            title={has(s.needs) ? "Can fly it" : "Missing skills"}
                            className={`flex items-center gap-1.5 rounded-full border py-0.5 pr-2.5 pl-0.5 text-xs ${has(s.needs) ? "border-ok/40 text-slate-200" : "border-line text-slate-500"}`}
                          >
                            <img src={typeRender(s.type_id, 32)} alt="" className="h-5 w-5 rounded-full" loading="lazy" />
                            {s.name}
                            {s.level > 1 && <span className="text-slate-500">{ROMAN[s.level]}</span>}
                          </span>
                        ))}
                      </div>
                    </div>
                  ))}
                </div>
              )}
            </div>

            {ready.other.length > 0 && (
              <p className="text-[11px] text-slate-500">
                Also needed for {ready.other.map((o) => `${o.count} ${o.category.toLowerCase()}`).join(", ")} items.
              </p>
            )}
          </div>
        </div>
      )}
    </section>
  );
}

const SKILL_CATEGORY = 16;

function Pips({ level, active }: { level: number; active: number }) {
  return (
    <span className="flex shrink-0 gap-0.5" aria-label={`Level ${level}`}>
      {[1, 2, 3, 4, 5].map((i) => (
        <span key={i} className={`h-2 w-2 rounded-[2px] ${i <= active ? "bg-accent" : i <= level ? "bg-accent/35" : "bg-canvas"}`} />
      ))}
    </span>
  );
}

function SpChart({ points }: { points: { day: string; total_sp: number }[] }) {
  if (points.length < 2)
    return <p className="mt-4 text-[11px] text-slate-500">The SP graph fills in from today, one point a day (kept 180 days).</p>;
  const w = 600;
  const h = 90;
  const min = Math.min(...points.map((p) => p.total_sp));
  const max = Math.max(...points.map((p) => p.total_sp));
  const t0 = new Date(points[0].day).getTime();
  const t1 = new Date(points[points.length - 1].day).getTime();
  const x = (d: string) => ((new Date(d).getTime() - t0) / Math.max(1, t1 - t0)) * w;
  const y = (v: number) => h - ((v - min) / Math.max(1, max - min)) * (h - 8) - 4;
  const path = points.map((p, i) => `${i ? "L" : "M"}${x(p.day).toFixed(1)},${y(p.total_sp).toFixed(1)}`).join(" ");
  return (
    <figure className="mt-4">
      <svg viewBox={`0 0 ${w} ${h}`} className="h-24 w-full" preserveAspectRatio="none" role="img" aria-label="Skill points over time">
        <path d={path} fill="none" stroke="currentColor" strokeWidth={2} className="text-accent" vectorEffect="non-scaling-stroke" />
      </svg>
      <figcaption className="flex justify-between text-[11px] text-slate-500">
        <span>
          {date(points[0].day)} · {sp(min)}
        </span>
        <span>
          {date(points[points.length - 1].day)} · {sp(max)}
        </span>
      </figcaption>
    </figure>
  );
}

/* ------------------------------------------------------------------------ */
/* Clones                                                                   */
/* ------------------------------------------------------------------------ */

interface ClonesView {
  characters: {
    character_id: number;
    home_location_id: number | null;
    last_clone_jump: string | null;
    implants: number[];
    jump_clones: { jump_clone_id: number; location_id: number; location_type: string; name: string | null; implants: number[] }[];
    fetched_at: string | null;
  }[];
  names: Record<string, string>;
  types: Record<string, { name: string; group: string | null }>;
  structure_scope_missing: boolean;
}

function ClonesTab({ account, character }: { account: Overview; character: number | null }) {
  const { data, error } = useTab<ClonesView>(`/api/v1/accounts/${account.account_id}/clones`);
  if (error) return <Note>{error}</Note>;
  if (!data) return <Loading />;
  const list = data.characters.filter((c) => character == null || c.character_id === character);
  const charName = (id: number) => account.characters.find((c) => c.character_id === id)?.character_name ?? `#${id}`;
  const type = (id: number) => data.types[id]?.name ?? `#${id}`;
  const implants = (ids: number[]) =>
    ids.length ? (
      <ul className="space-y-0.5">
        {ids.map((i) => (
          <li key={i} className="flex items-center gap-1.5">
            <img src={typeIcon(i)} alt="" className="h-4 w-4" />
            {type(i)}
          </li>
        ))}
      </ul>
    ) : (
      <span className="text-slate-500">No implants</span>
    );

  return (
    <div className="space-y-4">
      {data.structure_scope_missing && <StructureHint />}
      {list.length === 0 && <Note>{character ? "This character doesn't share clones." : "No character on this account shares clones."}</Note>}
      {list.map((c) => (
        <section key={c.character_id} className={card}>
          <header className="mb-3 flex flex-wrap items-center gap-3">
            <img src={evePortrait("characters", c.character_id, 32)} alt="" className="h-8 w-8 rounded-full" />
            <h2 className="flex-1 text-sm font-semibold text-slate-100">{charName(c.character_id)}</h2>
            <span className="text-xs text-slate-400">
              Home: <span className="text-slate-200">{c.home_location_id ? placeName(data.names, c.home_location_id) : "—"}</span>
            </span>
            <span className="text-xs text-slate-400">Last jump: {c.last_clone_jump ? ago(c.last_clone_jump) : "never"}</span>
          </header>
          <div className="grid gap-4 md:grid-cols-[16rem_1fr]">
            <div className="text-xs text-slate-300">
              <h3 className="mb-1 font-semibold text-slate-400">Active clone</h3>
              {implants(c.implants)}
            </div>
            <div>
              <h3 className="mb-1 text-xs font-semibold text-slate-400">Jump clones ({c.jump_clones.length})</h3>
              {c.jump_clones.length === 0 ? (
                <p className="text-xs text-slate-500">None.</p>
              ) : (
                <table className="w-full text-xs">
                  <tbody>
                    {c.jump_clones.map((j) => (
                      <tr key={j.jump_clone_id} className="border-b border-line/50 align-top">
                        <td className={`${td} text-slate-200`}>
                          {placeName(data.names, j.location_id)}
                          {j.name && <span className="block text-slate-500">“{j.name}”</span>}
                        </td>
                        <td className={`${td} text-slate-300`}>{implants(j.implants)}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
            </div>
          </div>
          <p className="mt-3 text-[11px] text-slate-500">Updated {ago(c.fetched_at)}.</p>
        </section>
      ))}
      <NotShared account={account} section="skills" label="Clones" />
    </div>
  );
}

/* ------------------------------------------------------------------------ */
/* Assets                                                                   */
/* ------------------------------------------------------------------------ */

interface ItemRow {
  character_id: number;
  item_id: number;
  type_id: number;
  type_name: string | null;
  group_name: string | null;
  name: string | null;
  quantity: number;
  location_id: number;
  location_flag: string;
  root_location_id: number;
  is_singleton: boolean;
  is_blueprint_copy: boolean;
  value: number;
  contents: number;
  contents_value: number;
}
interface AssetsView {
  characters: number[];
  mode: "places" | "items";
  places: { location_id: number; stacks: number; value: number }[];
  items: ItemRow[];
  path: ItemRow[];
  total: number;
  total_value: number;
  page: number;
  names: Record<string, string>;
}

type Go = (changes: Record<string, string | number | null>, keep?: boolean) => void;

function useDebounced(value: string, ms = 300) {
  const [v, setV] = useState(value);
  useEffect(() => {
    const t = setTimeout(() => setV(value), ms);
    return () => clearTimeout(t);
  }, [value, ms]);
  return v;
}

/** A search box bound to the `q` query parameter. */
function QueryBox({ params, go, placeholder }: { params: URLSearchParams; go: Go; placeholder: string }) {
  const [text, setText] = useState(params.get("q") ?? "");
  const debounced = useDebounced(text);
  useEffect(() => {
    if ((params.get("q") ?? "") !== debounced) go({ q: debounced || null, page: null, location: null, container: null, ships: null }, true);
  }, [debounced]);
  return (
    <div className="relative">
      <Search className="absolute top-2 left-2.5 h-3.5 w-3.5 text-slate-500" />
      <input className={`${input} w-64 pl-8`} placeholder={placeholder} value={text} onChange={(e) => setText(e.target.value)} />
    </div>
  );
}

function AssetsTab({ account, character, params, go }: { account: Overview; character: number | null; params: URLSearchParams; go: Go }) {
  const query = new URLSearchParams();
  for (const k of ["location", "container", "q", "ships", "page"]) {
    const v = params.get(k);
    if (v) query.set(k, v);
  }
  if (character) query.set("character", String(character));
  const { data, error } = useTab<AssetsView>(`/api/v1/accounts/${account.account_id}/assets?${query}`);
  const page = Number(params.get("page") ?? 0);
  const location = params.get("location") ? Number(params.get("location")) : null;
  const ships = params.get("ships") === "true";
  const charName = (id: number) => account.characters.find((c) => c.character_id === id)?.character_name ?? `#${id}`;

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center gap-2">
        <QueryBox key={character ?? "all"} params={params} go={go} placeholder="Find an item, ship or group" />
        <button
          onClick={() => go({ ships: ships ? null : "true", page: null })}
          className={`inline-flex items-center gap-1.5 rounded-full border px-3 py-1.5 text-xs ${ships ? "border-accent bg-accent/12 text-slate-100" : "border-line text-slate-400 hover:text-slate-200"}`}
        >
          <Rocket className="h-3.5 w-3.5" /> Ships only
        </button>
        {data && <span className="ml-auto text-xs text-slate-400">Total estimated value: <strong className="font-mono-tabular text-slate-200">{isk(data.total_value)} ISK</strong></span>}
      </div>

      {(location != null || (data?.path.length ?? 0) > 0) && data && (
        <nav className="flex flex-wrap items-center gap-1 text-xs text-slate-400" aria-label="Where">
          <button className="hover:text-slate-200" onClick={() => go({})}>
            All locations
          </button>
          {(location ?? data.path[0]?.root_location_id) != null && (
            <>
              <ChevronRight className="h-3 w-3" />
              <button className="hover:text-slate-200" onClick={() => go({ location: location ?? data.path[0].root_location_id })}>
                {placeName(data.names, (location ?? data.path[0].root_location_id)!)}
              </button>
            </>
          )}
          {data.path.map((p) => (
            <span key={p.item_id} className="flex items-center gap-1">
              <ChevronRight className="h-3 w-3" />
              <button className="hover:text-slate-200" onClick={() => go({ container: p.item_id })}>
                {p.name ?? p.type_name}
              </button>
            </span>
          ))}
        </nav>
      )}

      <section className={card}>
        {error ? (
          <p className="text-sm text-slate-400">{error}</p>
        ) : !data ? (
          <Loading />
        ) : data.characters.length === 0 ? (
          <p className="text-sm text-slate-400">No character on this account shares assets.</p>
        ) : data.mode === "places" ? (
          <table className="w-full text-sm">
            <thead>
              <tr className="border-b border-line">
                <th className={th}>Location</th>
                <th className={`${th} text-right`}>Item stacks</th>
                <th className={`${th} text-right`}>Value (est.)</th>
              </tr>
            </thead>
            <tbody>
              {data.places.map((p) => (
                <tr key={p.location_id} className="border-b border-line/50 hover:bg-canvas">
                  <td className={td}>
                    <button className="text-left text-slate-100 hover:text-accent" onClick={() => go({ location: p.location_id })}>
                      {placeName(data.names, p.location_id)}
                    </button>
                  </td>
                  <td className={`${td} text-right font-mono-tabular text-slate-300`}>{p.stacks.toLocaleString()}</td>
                  <td className={`${td} text-right font-mono-tabular text-slate-300`}>{isk(p.value)}</td>
                </tr>
              ))}
              {data.places.length === 0 && (
                <tr>
                  <td colSpan={3} className="py-6 text-center text-xs text-slate-500">
                    No assets read yet. They appear within a few hours of sharing.
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        ) : (
          <table className="w-full text-sm">
            <thead>
              <tr className="border-b border-line">
                <th className={th}>Item</th>
                {character == null && <th className={th}>Character</th>}
                <th className={`${th} text-right`}>Quantity</th>
                <th className={th}>{location == null && !params.get("container") ? "Location" : "Where"}</th>
                <th className={`${th} text-right`}>Value (est.)</th>
              </tr>
            </thead>
            <tbody>
              {data.items.map((i) => (
                <tr key={i.item_id} className="border-b border-line/50 hover:bg-canvas">
                  <td className={td}>
                    <div className="flex items-center gap-2">
                      <img src={typeIcon(i.type_id)} alt="" className="h-6 w-6 rounded" loading="lazy" />
                      <div className="min-w-0">
                        {i.contents > 0 ? (
                          <button className="flex items-center gap-1 text-left text-slate-100 hover:text-accent" onClick={() => go({ container: i.item_id, location: null, q: null, ships: null })}>
                            <Box className="h-3.5 w-3.5 text-slate-500" />
                            {i.name ?? i.type_name ?? `#${i.type_id}`}
                          </button>
                        ) : (
                          <span className="text-slate-100">{i.name ?? i.type_name ?? `#${i.type_id}`}</span>
                        )}
                        <span className="block text-[11px] text-slate-500">
                          {i.name ? `${i.type_name} · ` : ""}
                          {i.group_name}
                          {i.is_blueprint_copy && " · copy"}
                          {i.contents > 0 && ` · ${i.contents} inside, ${isk(i.contents_value)} ISK`}
                        </span>
                      </div>
                    </div>
                  </td>
                  {character == null && <td className={`${td} text-xs text-slate-400`}>{charName(i.character_id)}</td>}
                  <td className={`${td} text-right font-mono-tabular text-slate-300`}>{i.quantity.toLocaleString()}</td>
                  <td className={`${td} text-xs text-slate-400`}>
                    {location == null && !params.get("container") ? placeName(data.names, i.root_location_id) : i.location_flag.replace(/([a-z])([A-Z0-9])/g, "$1 $2")}
                  </td>
                  <td className={`${td} text-right font-mono-tabular text-slate-300`}>{i.value > 0 ? isk(i.value) : "—"}</td>
                </tr>
              ))}
              {data.items.length === 0 && (
                <tr>
                  <td colSpan={5} className="py-6 text-center text-xs text-slate-500">
                    Nothing here.
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        )}
        {data && <Pager page={page} pages={Math.max(1, Math.ceil(data.total / PAGE_SIZE))} total={data.total} setPage={(p) => go({ page: p || null }, true)} />}
      </section>
      <NotShared account={account} section="assets" label="Assets" />
    </div>
  );
}

/* ------------------------------------------------------------------------ */
/* Wallet                                                                   */
/* ------------------------------------------------------------------------ */

interface WalletView {
  characters: number[];
  balances: { character_id: number; balance: number | null; income_30d: number; spent_30d: number; fetched_at: string | null }[];
  view: "journal" | "transactions" | "parties" | "breakdown";
  journal: {
    character_id: number;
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
  transactions: {
    character_id: number;
    transaction_id: number;
    date: string;
    type_id: number;
    type_name: string | null;
    quantity: number;
    unit_price: number;
    client_id: number;
    location_id: number;
    is_buy: boolean;
  }[];
  parties: { party_id: number; received: number; sent: number; entries: number; last_date: string; own: boolean }[];
  by_type: { ref_type: string; income: number; spent: number; entries: number; top: [number, number][] }[];
  daily: { day: string; income: number; spent: number }[];
  days: number;
  ref_types: string[];
  total: number;
  page: number;
  names: Record<string, string>;
  keep_days: number;
}

/** Plain names for the journal entry types pilots see most; the rest are spelled out. */
const REF_LABELS: Record<string, string> = {
  bounty_prizes: "Bounties",
  ess_escrow_transfer: "ESS payouts",
  agent_mission_reward: "Mission rewards",
  agent_mission_time_bonus_reward: "Mission time bonuses",
  market_transaction: "Market trades",
  market_escrow: "Buy orders (escrow)",
  brokers_fee: "Broker fees",
  transaction_tax: "Sales tax",
  player_donation: "Player donations",
  player_trading: "Direct trades",
  corporation_account_withdrawal: "Corp wallet payouts",
  contract_price: "Contract prices",
  contract_price_payment_corp: "Contract prices (corp)",
  contract_reward: "Contract rewards",
  contract_collateral: "Contract collateral",
  contract_brokers_fee: "Contract broker fees",
  contract_sales_tax: "Contract sales tax",
  insurance: "Insurance",
  planetary_import_tax: "PI import tax",
  planetary_export_tax: "PI export tax",
  industry_job_tax: "Industry job fees",
  manufacturing: "Manufacturing",
  reprocessing_tax: "Reprocessing tax",
  jump_clone_installation_fee: "Jump clone fees",
  jump_clone_activation_fee: "Clone jump fees",
  skill_purchase: "Skill books",
  structure_gate_jump: "Jump bridge fees",
  daily_goal_payouts: "Daily goals",
  project_discovery_reward: "Project Discovery",
  office_rental_fee: "Office rent",
  war_fee: "War fees",
  medal_creation: "Medals",
};
const refLabel = (s: string) => REF_LABELS[s] ?? s.charAt(0).toUpperCase() + s.slice(1).replace(/_/g, " ");
const PERIODS = [
  [7, "7 days"],
  [30, "30 days"],
  [90, "90 days"],
  [0, "Everything kept"],
] as const;

/** Where ISK came from and where it went, by journal entry type. */
function WalletBreakdown({ data, name, go }: { data: Pick<WalletView, "by_type" | "daily" | "days">; name: (id: number | null) => string; go: Go }) {
  const [flow, setFlow] = useState<"income" | "spent">("income");
  const [open, setOpen] = useState<string | null>(null);
  const [hover, setHover] = useState<string | null>(null);
  const income = data.by_type.reduce((n, t) => n + t.income, 0);
  const spent = data.by_type.reduce((n, t) => n + t.spent, 0);
  const rows = data.by_type.filter((t) => t[flow] > 0).sort((a, b) => b[flow] - a[flow]);
  const colored = rows.map((t, i) => ({ ...t, color: SERIES[Math.min(i, SERIES.length - 1)] }));
  const slices = [
    ...colored.slice(0, SERIES.length - 1).map((t) => ({ name: t.ref_type, value: t[flow], color: t.color })),
    ...(colored.length >= SERIES.length
      ? [{ name: OTHER, value: colored.slice(SERIES.length - 1).reduce((n, t) => n + t[flow], 0), color: SERIES[SERIES.length - 1] }]
      : []),
  ];
  const total = flow === "income" ? income : spent;
  const focus = slices.find((s) => s.name === (hover ?? open));
  const max = Math.max(1, ...rows.map((t) => t[flow]));

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center gap-2">
        {PERIODS.map(([d, label]) => (
          <Chip key={d} active={data.days === d} onClick={() => go({ days: d === 30 ? null : String(d) }, true)}>
            {label}
          </Chip>
        ))}
      </div>

      <section className={card}>
        <div className="grid grid-cols-3 gap-3">
          <Total label="Came in" value={<span className="text-emerald-300">+{isk(income)} ISK</span>} />
          <Total label="Went out" value={<span className="text-red-300">−{isk(spent)} ISK</span>} />
          <Total label="Net" value={<span className={income - spent < 0 ? "text-red-300" : "text-emerald-300"}>{`${income - spent < 0 ? "−" : "+"}${isk(Math.abs(income - spent))} ISK`}</span>} />
        </div>
        <FlowChart days={data.daily} />
      </section>

      <section className={card}>
        <div className="grid gap-6 lg:grid-cols-[15rem_1fr]">
          <div className="flex flex-col items-center gap-3">
            <div className="flex rounded-lg border border-line p-0.5 text-xs">
              {(["income", "spent"] as const).map((f) => (
                <button
                  key={f}
                  onClick={() => {
                    setFlow(f);
                    setOpen(null);
                  }}
                  className={`rounded-md px-2.5 py-1 ${flow === f ? "bg-raised text-slate-100" : "text-slate-400 hover:text-slate-200"}`}
                >
                  {f === "income" ? "Where it came from" : "Where it went"}
                </button>
              ))}
            </div>
            <Donut
              slices={slices}
              active={focus?.name ?? null}
              onHover={setHover}
              onPick={(n) => n !== OTHER && setOpen((o) => (o === n ? null : n))}
              format={(v) => `${isk(v)} ISK`}
              label={flow === "income" ? "ISK in by type" : "ISK out by type"}
              center={
                total === 0 ? (
                  <span className="text-xs text-slate-500">Nothing in this period</span>
                ) : focus ? (
                  <>
                    <span className="font-mono-tabular text-lg text-slate-100">{Math.round((focus.value / total) * 100)}%</span>
                    <span className="max-w-[7.5rem] text-center text-[11px] leading-tight text-slate-400">{focus.name === OTHER ? OTHER : refLabel(focus.name)}</span>
                    <span className="font-mono-tabular text-[11px] text-slate-500">{isk(focus.value)} ISK</span>
                  </>
                ) : (
                  <>
                    <span className="font-mono-tabular text-lg text-slate-100">{isk(total)}</span>
                    <span className="text-[11px] text-slate-400">{flow === "income" ? "ISK in" : "ISK out"}</span>
                  </>
                )
              }
            />
            <p className="text-center text-[11px] text-slate-500">Pick a slice or a bar to see who the ISK moved with.</p>
          </div>

          <ul className="space-y-1">
            {colored.length === 0 && <li className="text-xs text-slate-500">No ISK {flow === "income" ? "came in" : "went out"} in this period.</li>}
            {colored.map((t) => {
              const isOpen = open === t.ref_type;
              const top = t.top.filter(([, net]) => (flow === "income" ? net > 0 : net < 0));
              return (
                <li key={t.ref_type} onMouseEnter={() => setHover(t.ref_type)} onMouseLeave={() => setHover(null)}>
                  <button
                    className={`grid w-full grid-cols-[1rem_11rem_1fr_6rem] items-center gap-3 rounded-lg px-2 py-1.5 text-left text-xs hover:bg-raised ${isOpen ? "bg-raised" : ""}`}
                    onClick={() => setOpen((o) => (o === t.ref_type ? null : t.ref_type))}
                    aria-expanded={isOpen}
                  >
                    <ChevronRight className={`h-3.5 w-3.5 text-slate-500 transition-transform ${isOpen ? "rotate-90" : ""}`} />
                    <span className="truncate text-slate-200">
                      {refLabel(t.ref_type)} <span className="text-slate-500">· {t.entries}</span>
                    </span>
                    <span className="h-2 rounded-full bg-canvas">
                      <span className={`block h-2 rounded-full ${t.color.bg}`} style={{ width: `${Math.max(1, (t[flow] / max) * 100)}%` }} />
                    </span>
                    <span className="text-right font-mono-tabular text-slate-400">{isk(t[flow])}</span>
                  </button>
                  {isOpen && (
                    <div className="mb-2 ml-9 mt-1 space-y-1.5 text-xs">
                      {top.length === 0 ? (
                        <p className="text-slate-500">No counterparty recorded for these entries.</p>
                      ) : (
                        <ul className="space-y-0.5">
                          {top.map(([party, net]) => (
                            <li key={party} className="flex justify-between gap-3 px-1.5 text-slate-400">
                              <span className="truncate">{name(party)}</span>
                              <span className={`font-mono-tabular ${net < 0 ? "text-red-300" : "text-emerald-300"}`}>{`${net < 0 ? "−" : "+"}${isk(Math.abs(net))}`}</span>
                            </li>
                          ))}
                        </ul>
                      )}
                      <div className="flex gap-3 px-1.5 pt-1">
                        <button className="text-accent hover:underline" onClick={() => go({ view: "journal", ref_type: t.ref_type, page: null, days: null })}>
                          See these entries
                        </button>
                        <button className="text-accent hover:underline" onClick={() => go({ view: "parties", ref_type: t.ref_type, page: null, days: null })}>
                          Everyone involved
                        </button>
                      </div>
                    </div>
                  )}
                </li>
              );
            })}
          </ul>
        </div>
      </section>
    </div>
  );
}

/** ISK in (up) and out (down) per day. */
function FlowChart({ days }: { days: { day: string; income: number; spent: number }[] }) {
  if (days.length === 0) return <p className="mt-4 text-[11px] text-slate-500">No journal entries in this period.</p>;
  const w = 600;
  const h = 110;
  const mid = h / 2;
  const max = Math.max(1, ...days.map((d) => Math.max(d.income, d.spent)));
  const t0 = new Date(days[0].day).getTime();
  const span = Math.max(1, (new Date(days[days.length - 1].day).getTime() - t0) / 86_400_000) + 1;
  const bw = Math.max(1, (w / span) * 0.7);
  const x = (d: string) => ((new Date(d).getTime() - t0) / 86_400_000) * (w / span);
  return (
    <figure className="mt-4">
      <svg viewBox={`0 0 ${w} ${h}`} className="h-28 w-full" preserveAspectRatio="none" role="img" aria-label="ISK in and out per day">
        <line x1={0} x2={w} y1={mid} y2={mid} className="stroke-line" strokeWidth={1} vectorEffect="non-scaling-stroke" />
        {days.map((d) => (
          <g key={d.day}>
            <title>{`${date(d.day)}: +${isk(d.income)} / −${isk(d.spent)}`}</title>
            {d.income > 0 && <rect x={x(d.day)} width={bw} y={mid - (d.income / max) * (mid - 2)} height={(d.income / max) * (mid - 2)} className="fill-emerald-400/70" />}
            {d.spent > 0 && <rect x={x(d.day)} width={bw} y={mid} height={(d.spent / max) * (mid - 2)} className="fill-red-400/60" />}
          </g>
        ))}
      </svg>
      <figcaption className="flex justify-between text-[11px] text-slate-500">
        <span>{date(days[0].day)}</span>
        <span>
          <span className="text-emerald-300/80">In</span> above the line, <span className="text-red-300/80">out</span> below
        </span>
        <span>{date(days[days.length - 1].day)}</span>
      </figcaption>
    </figure>
  );
}

function WalletTab({ account, character, params, go }: { account: Overview; character: number | null; params: URLSearchParams; go: Go }) {
  const query = new URLSearchParams();
  for (const k of ["view", "q", "ref_type", "page", "days"]) {
    const v = params.get(k);
    if (v) query.set(k, v);
  }
  if (!query.has("view")) query.set("view", "breakdown");
  if (character) query.set("character", String(character));
  const { data, error } = useTab<WalletView>(`/api/v1/accounts/${account.account_id}/wallet?${query}`);
  const page = Number(params.get("page") ?? 0);
  const view = params.get("view") ?? "breakdown";
  const charName = (id: number) => account.characters.find((c) => c.character_id === id)?.character_name ?? `#${id}`;
  const name = (id: number | null) => (id == null ? "—" : (data?.names[id] ?? charName(id)));
  const amount = (n: number | null) =>
    n == null ? "—" : <span className={n < 0 ? "text-red-300" : "text-emerald-300"}>{`${n < 0 ? "−" : "+"}${isk(Math.abs(n))}`}</span>;

  if (error) return <Note>{error}</Note>;
  if (!data) return <Loading />;
  if (data.characters.length === 0)
    return (
      <Note>
        No character on this account shares their wallet. <NotShared account={account} section="wallet" label="Wallet" />
      </Note>
    );

  return (
    <div className="space-y-3">
      <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
        {data.balances.map((b) => (
          <div key={b.character_id} className={card}>
            <div className="flex items-center gap-2 text-xs text-slate-400">
              <img src={evePortrait("characters", b.character_id, 32)} alt="" className="h-5 w-5 rounded-full" />
              {charName(b.character_id)}
            </div>
            <div className="mt-1 font-mono-tabular text-lg text-slate-100">{b.balance != null ? `${isk(b.balance)} ISK` : "—"}</div>
            <div className="text-[11px] text-slate-500">
              30 days: <span className="text-emerald-300/80">+{isk(b.income_30d)}</span> / <span className="text-red-300/80">−{isk(b.spent_30d)}</span>
            </div>
          </div>
        ))}
      </div>

      <div className="flex flex-wrap items-center gap-2">
        {(
          [
            ["breakdown", "Breakdown"],
            ["journal", "Journal"],
            ["transactions", "Market transactions"],
            ["parties", "Who ISK moved to and from"],
          ] as const
        ).map(([k, label]) => (
          <Chip key={k} active={view === k} onClick={() => go({ view: k === "breakdown" ? null : k, ref_type: null, q: null, page: null, days: null })}>
            {label}
          </Chip>
        ))}
        <span className="flex-1" />
        {view !== "parties" && view !== "breakdown" && <QueryBox key={`${view}-${character ?? "all"}`} params={params} go={go} placeholder={view === "transactions" ? "Find an item" : "Find in description or reason"} />}
        {view !== "transactions" && view !== "breakdown" && (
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
                  {character == null && <th className={th}>Character</th>}
                  <th className={th}>Type</th>
                  <th className={th}>Description</th>
                  <th className={`${th} text-right`}>Amount</th>
                  <th className={`${th} text-right`}>Balance</th>
                </tr>
              </thead>
              <tbody>
                {data.journal.map((j) => (
                  <tr key={`${j.character_id}-${j.ref_id}`} className="border-b border-line/50 align-top">
                    <td className={`${td} text-xs whitespace-nowrap text-slate-400`}>{dateTime(j.date)}</td>
                    {character == null && <td className={`${td} text-xs text-slate-400`}>{charName(j.character_id)}</td>}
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
          {data.view === "transactions" && (
            <table className="w-full text-sm">
              <thead>
                <tr className="border-b border-line">
                  <th className={th}>When</th>
                  {character == null && <th className={th}>Character</th>}
                  <th className={th}>Item</th>
                  <th className={`${th} text-right`}>Quantity</th>
                  <th className={`${th} text-right`}>Price</th>
                  <th className={`${th} text-right`}>Total</th>
                  <th className={th}>With</th>
                  <th className={th}>Where</th>
                </tr>
              </thead>
              <tbody>
                {data.transactions.map((t) => (
                  <tr key={`${t.character_id}-${t.transaction_id}`} className="border-b border-line/50">
                    <td className={`${td} text-xs whitespace-nowrap text-slate-400`}>{dateTime(t.date)}</td>
                    {character == null && <td className={`${td} text-xs text-slate-400`}>{charName(t.character_id)}</td>}
                    <td className={`${td} text-xs text-slate-200`}>
                      <span className="flex items-center gap-1.5">
                        <img src={typeIcon(t.type_id)} alt="" className="h-5 w-5 rounded" loading="lazy" />
                        {t.type_name ?? `#${t.type_id}`}
                        <span className={`rounded px-1 text-[10px] ${t.is_buy ? "bg-red-500/10 text-red-300" : "bg-emerald-500/10 text-emerald-300"}`}>{t.is_buy ? "BUY" : "SELL"}</span>
                      </span>
                    </td>
                    <td className={`${td} text-right font-mono-tabular text-slate-300`}>{t.quantity.toLocaleString()}</td>
                    <td className={`${td} text-right font-mono-tabular text-slate-300`}>{isk(t.unit_price)}</td>
                    <td className={`${td} text-right font-mono-tabular`}>{amount((t.is_buy ? -1 : 1) * t.unit_price * t.quantity)}</td>
                    <td className={`${td} text-xs text-slate-400`}>{name(t.client_id)}</td>
                    <td className={`${td} text-xs text-slate-400`}>{placeName(data.names, t.location_id)}</td>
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
                    <td className={`${td} text-slate-200`}>
                      {name(p.party_id)}
                      {p.own && <span className="ml-1.5 rounded bg-accent/15 px-1 text-[10px] text-accent">same account</span>}
                    </td>
                    <td className={`${td} text-right font-mono-tabular text-emerald-300`}>{p.received ? isk(p.received) : "—"}</td>
                    <td className={`${td} text-right font-mono-tabular text-red-300`}>{p.sent ? isk(p.sent) : "—"}</td>
                    <td className={`${td} text-right font-mono-tabular text-slate-400`}>{p.entries}</td>
                    <td className={`${td} text-xs text-slate-400`}>{date(p.last_date)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          {data.total === 0 && <p className="py-6 text-center text-xs text-slate-500">Nothing yet. New entries appear within an hour.</p>}
        </div>
        <Pager page={page} pages={Math.max(1, Math.ceil(data.total / PAGE_SIZE))} total={data.total} setPage={(p) => go({ page: p || null }, true)} />
        <p className="mt-2 text-[11px] text-slate-500">
          EVE shows the last 30 days of journal; Sovrel keeps entries for {data.keep_days} days from when it first read them.
        </p>
      </section>
      )}
      <NotShared account={account} section="wallet" label="Wallet" />
    </div>
  );
}

// Shared with the corporation wallet page (Wallets.tsx).
export { Chip, Loading, Note, NotShared, QueryBox, Total, WalletBreakdown, ago, card, dateTime, date, input, placeName, refLabel, td, th, typeIcon, useTab };
export type { Go, Overview };
