// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { Fragment, useEffect, useMemo, useState } from "react";
import { Link } from "react-router-dom";
import { AlertTriangle, ChevronRight, Download, Info, Loader2, ShieldAlert, SlidersHorizontal } from "lucide-react";
import { apiGet, errorMessage } from "../lib/api";
import { evePortrait } from "../lib/eveImages";
import { OrgLogo } from "../components/OrgLogo";
import { ListSearch, Pager, usePaged } from "../components/Pager";

/** Mirrors crates/core-api/src/leadership.rs. */
interface UnitSummary {
  id: string;
  kind: "coalition" | "alliance" | "corporation";
  name: string;
  eve_id: number | null;
  parent_id: string | null;
}
interface Character {
  character_id: number;
  character_name: string;
  is_main: boolean;
  corporation_id: number;
  alliance_id: number | null;
  token_status: string | null;
  restricted: string[];
  in_org: boolean;
  /** Each Requested category's answer for this character. */
  answers: Record<string, Answer>;
  /** When the pilot declined a Requested category for this character. */
  declined_at: Record<string, string>;
  birthday: string | null;
  corp_since: string | null;
  total_sp: number | null;
  last_login: string | null;
  ship_type_id: number | null;
  solar_system_id: number | null;
  home_location_id: number | null;
}
interface Check {
  key: string;
  severity: "problem" | "note";
  text: string;
}
interface Member {
  account_id: string;
  main: Character;
  characters: Character[];
  state: string | null;
  joined_at: string;
  last_login: string | null;
  online: boolean;
  total_sp: number;
  discord_linked: boolean;
  checks: Check[];
  /** Each Requested category across the account's characters: granted only if all granted. */
  answers: Record<string, Answer>;
  /** Background checks in brief (never on your own account). */
  report: { blacklisted: boolean; high: number; medium: number; background: number; top: string; built_at: string } | null;
}
const flagged = (m: Member) => !!m.report && (m.report.high > 0 || m.report.medium > 0);
interface Corp {
  unit_id: string;
  corporation_id: number;
  name: string;
  in_game_members: number | null;
  registered_characters: number;
  registered_mains: number;
}
type Answer = "granted" | "declined" | "no_answer" | "switched_off" | "no_token";
const ANSWER_LABEL: Record<Answer, string> = {
  granted: "Granted",
  declined: "Declined",
  no_answer: "No answer",
  switched_off: "Switched off",
  no_token: "No token",
};
const ANSWER_STYLE: Record<Answer, string> = {
  granted: "text-emerald-300/80",
  declined: "text-slate-400",
  no_answer: "text-amber-300",
  switched_off: "text-slate-400",
  no_token: "text-red-300",
};
interface MembersPage {
  unit: UnitSummary;
  /** Categories the organisation set to Requested: one column each. */
  requested: { key: string; label: string }[];
  corporations: Corp[];
  members: Member[];
  truncated: boolean;
  discord_configured: boolean;
  names: Record<string, string>;
  types: Record<string, { name: string; group: string | null }>;
}

/** Members filters. Empty string means "any". Ages and times are in days, SP in millions. */
interface Filters {
  age: string;
  inCorp: string;
  spMin: string;
  spMax: string;
  ship: string;
  system: string;
  home: string;
  login: string;
  outside: boolean;
}
const NO_FILTERS: Filters = { age: "", inCorp: "", spMin: "", spMax: "", ship: "", system: "", home: "", login: "", outside: false };

/** "<30" = under 30 days, ">365" = over 365 days. */
const AGE_CHOICES: [string, string][] = [
  ["", "Any age"],
  ["<30", "Main under 30 days old"],
  ["<180", "Main under 6 months old"],
  ["<365", "Main under 1 year old"],
  [">365", "Main over 1 year old"],
  [">1095", "Main over 3 years old"],
];
const IN_CORP_CHOICES: [string, string][] = [
  ["", "Any time in corp"],
  ["<7", "In corp under 7 days"],
  ["<30", "In corp under 30 days"],
  ["<90", "In corp under 90 days"],
  [">365", "In corp over 1 year"],
];
const LOGIN_CHOICES: [string, string][] = [
  ["", "Any last login"],
  ["<1", "Logged in today"],
  ["<7", "Logged in this week"],
  [">30", "Not logged in for 30+ days"],
  [">90", "Not logged in for 90+ days"],
];

const daysSince = (s: string | null) => (s ? (Date.now() - new Date(s).getTime()) / 864e5 : null);
/** Whether `days` passes a "<n" / ">n" choice. Unknown values never pass a set choice. */
function within(choice: string, days: number | null): boolean {
  if (!choice) return true;
  if (days == null) return false;
  const n = Number(choice.slice(1));
  return choice[0] === "<" ? days < n : days > n;
}
function matches(m: Member, f: Filters): boolean {
  if (!within(f.age, daysSince(m.main.birthday))) return false;
  if (!within(f.inCorp, daysSince(m.main.corp_since))) return false;
  if (f.login) {
    const last = m.online ? 0 : daysSince(m.last_login);
    if (!within(f.login, last)) return false;
  }
  const spM = m.total_sp / 1e6;
  if (f.spMin && spM < Number(f.spMin)) return false;
  if (f.spMax && spM > Number(f.spMax)) return false;
  if (f.ship && !m.characters.some((c) => String(c.ship_type_id) === f.ship)) return false;
  if (f.system && !m.characters.some((c) => String(c.solar_system_id) === f.system)) return false;
  if (f.home && !m.characters.some((c) => String(c.home_location_id) === f.home)) return false;
  if (f.outside && !m.characters.some((c) => !c.in_org)) return false;
  return true;
}
const activeFilters = (f: Filters) =>
  Object.entries(f).filter(([, v]) => v !== "" && v !== false).length;

const CHECK_LABELS: Record<string, string> = {
  token_lost: "No working token",
  missing_scopes: "Missing scopes",
  state: "Not a member State",
  alts_outside: "Characters outside",
  restricted: "Switched off data",
  inactive: "Inactive 30+ days",
  discord: "Discord",
};

function age(s: string | null): string {
  const d = daysSince(s);
  if (d == null) return "—";
  return d < 60 ? `${Math.floor(d)} d` : d < 730 ? `${Math.floor(d / 30.4)} mo` : `${(d / 365.25).toFixed(1)} y`;
}

function ago(s: string | null): string {
  if (!s) return "—";
  const days = Math.floor((Date.now() - new Date(s).getTime()) / 864e5);
  return days <= 0 ? "today" : days === 1 ? "yesterday" : `${days} d ago`;
}
const sp = (n: number) => (n === 0 ? "—" : n >= 1e6 ? `${(n / 1e6).toFixed(1)}m` : `${Math.round(n / 1000)}k`);

export function Members() {
  const [leads, setLeads] = useState<UnitSummary[] | null>(null);
  const [unitId, setUnitId] = useState<string | null>(null);
  const [page, setPage] = useState<MembersPage | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<string>("all");
  const [open, setOpen] = useState<string | null>(null);
  const [filters, setFilters] = useState<Filters>(NO_FILTERS);
  const [showFilters, setShowFilters] = useState(false);
  const set = (k: keyof Filters) => (v: string | boolean) => setFilters((f) => ({ ...f, [k]: v }));

  useEffect(() => {
    apiGet<{ leads: UnitSummary[] }>("/api/v1/org")
      .then((o) => {
        // Highest units first: coalition, then alliances, then corporations.
        const order = { coalition: 0, alliance: 1, corporation: 2 };
        const sorted = [...o.leads].sort((a, b) => order[a.kind] - order[b.kind] || a.name.localeCompare(b.name));
        setLeads(sorted);
        setUnitId((u) => u ?? sorted[0]?.id ?? null);
      })
      .catch((e) => setError(errorMessage(e)));
  }, []);

  useEffect(() => {
    if (!unitId) return;
    setPage(null);
    apiGet<MembersPage>(`/api/v1/leadership/units/${unitId}/members`)
      .then(setPage)
      .catch((e) => setError(errorMessage(e)));
  }, [unitId]);

  const counts = useMemo(() => {
    const c: Record<string, number> = { all: 0, problems: 0 };
    for (const m of page?.members ?? []) {
      c.all++;
      if (m.checks.some((k) => k.severity === "problem")) c.problems++;
      for (const k of m.checks) c[k.key] = (c[k.key] ?? 0) + 1;
      if (flagged(m)) c.flagged = (c.flagged ?? 0) + 1;
      if (m.report?.blacklisted) c.blacklisted = (c.blacklisted ?? 0) + 1;
      for (const [k, a] of Object.entries(m.answers)) if (a === "no_answer") c[`noanswer:${k}`] = (c[`noanswer:${k}`] ?? 0) + 1;
    }
    return c;
  }, [page]);

  const shown = useMemo(() => {
    const q = query.trim().toLowerCase();
    return (page?.members ?? []).filter((m) => {
      if (filter === "problems" && !m.checks.some((k) => k.severity === "problem")) return false;
      if (filter === "flagged") {
        if (!flagged(m)) return false;
      } else if (filter === "blacklisted") {
        if (!m.report?.blacklisted) return false;
      } else if (filter.startsWith("noanswer:")) {
        if (m.answers[filter.slice("noanswer:".length)] !== "no_answer") return false;
      } else if (filter !== "all" && filter !== "problems" && !m.checks.some((k) => k.key === filter)) return false;
      if (!matches(m, filters)) return false;
      return !q || m.characters.some((c) => c.character_name.toLowerCase().includes(q));
    });
  }, [page, query, filter, filters]);
  const { rows, pager } = usePaged(shown, `${unitId}|${query}|${filter}|${JSON.stringify(filters)}`);

  /** Choices for the ship, system and home filters: only what the members actually have. */
  const options = useMemo(() => {
    const count = (pick: (c: Character) => number | null) => {
      const seen = new Map<number, number>();
      for (const m of page?.members ?? []) {
        // Count each member once per value, however many of their characters match.
        for (const v of new Set(m.characters.map(pick).filter((v): v is number => v != null))) seen.set(v, (seen.get(v) ?? 0) + 1);
      }
      return [...seen.entries()];
    };
    return { ships: count((c) => c.ship_type_id), systems: count((c) => c.solar_system_id), homes: count((c) => c.home_location_id) };
  }, [page]);

  if (error) return <div className="mx-auto max-w-3xl rounded-2xl border border-line bg-surface p-6 text-sm text-slate-300">{error}</div>;
  if (leads && leads.length === 0)
    return (
      <div className="mx-auto max-w-3xl rounded-2xl border border-line bg-surface p-6 text-sm text-slate-300">
        You don't lead any page. CEOs, directors, executor-corp leaders and leadership groups set on Admin → Organisation see their members here.
      </div>
    );

  const name = (id: number | null) => (id == null ? "" : (page?.names[id] ?? `#${id}`));
  const place = (id: number) => page?.names[id] ?? (id > 1e12 ? `Structure #${id}` : `#${id}`);
  const shipName = (id: number) => page?.types[id]?.name ?? `Type #${id}`;
  const sorted = (list: [number, number][], label: (id: number) => string) =>
    list.map(([id, n]) => [id, `${label(id)} (${n})`] as const).sort((a, b) => a[1].localeCompare(b[1]));
  const nFilters = activeFilters(filters);
  const select = "rounded-lg border border-line bg-canvas px-2 py-1.5 text-xs text-slate-200";

  return (
    <div className="nx-quick mx-auto max-w-7xl space-y-5">
      <header className="flex flex-wrap items-center gap-3">
        {page && <OrgLogo unit={page.unit} />}
        <div className="flex-1">
          <h1 className="text-xl font-bold text-slate-100">Members & compliance</h1>
          <p className="text-xs text-slate-400">
            Pilots whose main is in this page or below it. Open a pilot to see their character page; that view is audit-logged.
          </p>
        </div>
        {leads && leads.length > 1 && (
          <select
            value={unitId ?? ""}
            onChange={(e) => setUnitId(e.target.value)}
            className="rounded-lg border border-line bg-canvas px-3 py-2 text-sm text-slate-200"
            aria-label="Page"
          >
            {leads.map((u) => (
              <option key={u.id} value={u.id}>
                {u.kind === "coalition" ? "" : u.kind === "alliance" ? "· " : "·· "}
                {u.name}
              </option>
            ))}
          </select>
        )}
        {page && (
          <a
            href={`/api/v1/leadership/units/${page.unit.id}/members.csv`}
            className="inline-flex items-center gap-1.5 rounded-full border border-line px-3 py-2 text-xs text-slate-300 hover:text-slate-100"
            title="Download as a spreadsheet. Each export is recorded in the audit log."
          >
            <Download className="h-3.5 w-3.5" /> Export CSV
          </a>
        )}
      </header>

      {!page ? (
        <div className="grid place-items-center py-20 text-slate-500">
          <Loader2 className="h-5 w-5 animate-spin" />
        </div>
      ) : (
        <>
          {page.corporations.length > 0 && (
            <section className="rounded-2xl border border-line bg-surface p-4">
              <h2 className="mb-2 flex items-center gap-1.5 text-xs font-semibold tracking-wide text-slate-400 uppercase">
                Registration by corporation
                <span title="In-game members come from EVE's public data, read hourly. Registered counts every character (mains and alts) signed in to Sovrel.">
                  <Info className="h-3.5 w-3.5" />
                </span>
              </h2>
              <div className="grid gap-x-6 gap-y-2 sm:grid-cols-2 lg:grid-cols-3">
                {page.corporations.map((c) => {
                  const pct = c.in_game_members ? Math.min(100, Math.round((c.registered_characters / c.in_game_members) * 100)) : null;
                  return (
                    <div key={c.unit_id} className="text-xs">
                      <div className="flex items-center gap-2">
                        <img src={evePortrait("corporations", c.corporation_id, 32)} alt="" className="h-5 w-5 rounded" />
                        <span className="flex-1 truncate text-slate-200">{c.name}</span>
                        <span className="font-mono-tabular text-slate-400">
                          {c.registered_characters}/{c.in_game_members ?? "?"}
                        </span>
                      </div>
                      <div className="mt-1 h-1 rounded bg-canvas">
                        <div
                          className={`h-1 rounded ${pct == null ? "" : pct >= 90 ? "bg-emerald-400/70" : pct >= 60 ? "bg-accent/70" : "bg-amber-400/70"}`}
                          style={{ width: `${pct ?? 0}%` }}
                        />
                      </div>
                      <div className="mt-0.5 text-[11px] text-slate-500">
                        {pct == null ? "In-game count not read yet" : `${pct}% registered`} · {c.registered_mains} main
                        {c.registered_mains === 1 ? "" : "s"}
                      </div>
                    </div>
                  );
                })}
              </div>
            </section>
          )}

          <section className="rounded-2xl border border-line bg-surface p-4">
            <div className="mb-3 flex flex-wrap items-center gap-2">
              <ListSearch value={query} onChange={setQuery} placeholder="Find a pilot or alt" />
              <button
                onClick={() => setShowFilters((v) => !v)}
                aria-expanded={showFilters}
                className={`inline-flex items-center gap-1 rounded-full border px-2.5 py-1 text-xs ${nFilters ? "border-accent/50 text-accent" : "border-line text-slate-300 hover:text-slate-100"}`}
              >
                <SlidersHorizontal className="h-3.5 w-3.5" /> Filters{nFilters > 0 && ` (${nFilters})`}
              </button>
              {["all", "problems", "flagged", "blacklisted", ...Object.keys(CHECK_LABELS), ...page.requested.map((r) => `noanswer:${r.key}`)].map((k) =>
                k !== "all" && k !== "problems" && !counts[k] ? null : (
                  <button
                    key={k}
                    onClick={() => setFilter(k)}
                    className={`rounded-full px-2.5 py-1 text-xs ${filter === k ? "bg-accent/15 text-accent" : "text-slate-400 hover:text-slate-200"}`}
                  >
                    {k === "all"
                      ? "Everyone"
                      : k === "problems"
                        ? "Needs action"
                        : k === "flagged"
                          ? "Report items"
                          : k === "blacklisted"
                            ? "Blacklisted"
                            : k.startsWith("noanswer:")
                              ? `No answer: ${page.requested.find((r) => `noanswer:${r.key}` === k)?.label ?? k}`
                              : CHECK_LABELS[k]}{" "}
                    <span className="font-mono-tabular text-slate-500">{counts[k] ?? 0}</span>
                  </button>
                ),
              )}
            </div>
            {showFilters && (
              <div className="mb-3 flex flex-wrap items-center gap-2 rounded-xl border border-line bg-canvas/40 p-3">
                <select className={select} value={filters.age} onChange={(e) => set("age")(e.target.value)} aria-label="Character age">
                  {AGE_CHOICES.map(([v, l]) => (
                    <option key={v} value={v}>{l}</option>
                  ))}
                </select>
                <select className={select} value={filters.inCorp} onChange={(e) => set("inCorp")(e.target.value)} aria-label="Time in corporation">
                  {IN_CORP_CHOICES.map(([v, l]) => (
                    <option key={v} value={v}>{l}</option>
                  ))}
                </select>
                <select className={select} value={filters.login} onChange={(e) => set("login")(e.target.value)} aria-label="Last login">
                  {LOGIN_CHOICES.map(([v, l]) => (
                    <option key={v} value={v}>{l}</option>
                  ))}
                </select>
                <label className="flex items-center gap-1 text-xs text-slate-400">
                  SP
                  <input type="number" min={0} inputMode="decimal" placeholder="min" value={filters.spMin} onChange={(e) => set("spMin")(e.target.value)} className={`${select} w-16`} aria-label="Minimum SP in millions" />
                  –
                  <input type="number" min={0} inputMode="decimal" placeholder="max" value={filters.spMax} onChange={(e) => set("spMax")(e.target.value)} className={`${select} w-16`} aria-label="Maximum SP in millions" />
                  m
                </label>
                <select className={select} value={filters.ship} onChange={(e) => set("ship")(e.target.value)} aria-label="Current ship">
                  <option value="">Any ship</option>
                  {sorted(options.ships, shipName).map(([id, l]) => (
                    <option key={id} value={id}>{l}</option>
                  ))}
                </select>
                <select className={select} value={filters.system} onChange={(e) => set("system")(e.target.value)} aria-label="Current system">
                  <option value="">Any location</option>
                  {sorted(options.systems, place).map(([id, l]) => (
                    <option key={id} value={id}>{l}</option>
                  ))}
                </select>
                <select className={select} value={filters.home} onChange={(e) => set("home")(e.target.value)} aria-label="Home station">
                  <option value="">Any home</option>
                  {sorted(options.homes, place).map(([id, l]) => (
                    <option key={id} value={id}>{l}</option>
                  ))}
                </select>
                <label className="flex items-center gap-1.5 text-xs text-slate-300">
                  <input type="checkbox" checked={filters.outside} onChange={(e) => set("outside")(e.target.checked)} />
                  Has a character outside
                </label>
                {nFilters > 0 && (
                  <button onClick={() => setFilters(NO_FILTERS)} className="text-xs text-slate-400 underline hover:text-slate-200">
                    Clear
                  </button>
                )}
                <p className="w-full text-[11px] text-slate-500">
                  Ship, location and home match any of a pilot's characters. Age and time in corp are the main's. Characters that don't share
                  that data don't match a set filter.
                </p>
              </div>
            )}
            {page.truncated && <p className="mb-2 text-xs text-amber-300">Showing the first 5,000 pilots. Pick a page lower down to see the rest.</p>}

            <div className="overflow-x-auto">
              <table className="w-full text-sm">
                <thead className="text-left text-[11px] tracking-wide text-slate-500 uppercase">
                  <tr>
                    <th className="py-2 pr-3">Pilot</th>
                    <th className="py-2 pr-3">Corporation</th>
                    <th className="py-2 pr-3">State</th>
                    <th className="py-2 pr-3" title="Age of the main character">Age</th>
                    <th className="py-2 pr-3" title="How long the main has been in its corporation">In corp</th>
                    <th className="py-2 pr-3 text-right">SP</th>
                    <th className="py-2 pr-3">Last login</th>
                    {page.requested.map((r) => (
                      <th key={r.key} className="py-2 pr-3" title={`Requested on Admin → Organisation. Granted only when every character shares it.`}>
                        {r.label}
                      </th>
                    ))}
                    <th className="py-2">Checks</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-slate-800/60">
                  {rows.map((m) => {
                    const expanded = open === m.account_id;
                    return (
                      <Fragment key={m.account_id}>
                        <tr className="align-top">
                          <td className="py-2 pr-3">
                            <div className="flex items-center gap-2">
                              <button
                                onClick={() => setOpen(expanded ? null : m.account_id)}
                                className="text-slate-500 hover:text-slate-200"
                                aria-label={expanded ? "Hide characters" : "Show characters"}
                                aria-expanded={expanded}
                              >
                                <ChevronRight className={`h-3.5 w-3.5 transition ${expanded ? "rotate-90" : ""}`} />
                              </button>
                              <img src={evePortrait("characters", m.main.character_id, 32)} alt="" className="h-6 w-6 rounded-full" />
                              <Link to={`/pilot/${m.main.character_id}`} className="font-semibold text-slate-100 hover:text-accent">
                                {m.main.character_name}
                              </Link>
                              {m.characters.length > 1 && <span className="text-[11px] text-slate-500">+{m.characters.length - 1}</span>}
                              {m.online && <span className="h-1.5 w-1.5 rounded-full bg-emerald-400" title="Online" />}
                            </div>
                          </td>
                          <td className="py-2 pr-3 text-xs text-slate-300">
                            {name(m.main.corporation_id)}
                            {m.main.alliance_id && <div className="text-slate-500">{name(m.main.alliance_id)}</div>}
                          </td>
                          <td className="py-2 pr-3 text-xs text-slate-300">{m.state ?? "—"}</td>
                          <td className="py-2 pr-3 text-xs text-slate-400">{age(m.main.birthday)}</td>
                          <td className="py-2 pr-3 text-xs text-slate-400">{age(m.main.corp_since)}</td>
                          <td className="py-2 pr-3 text-right font-mono-tabular text-xs text-slate-300">{sp(m.total_sp)}</td>
                          <td className="py-2 pr-3 text-xs text-slate-400">{m.online ? "Online" : ago(m.last_login)}</td>
                          {page.requested.map((r) => {
                            const a = m.answers[r.key] ?? "granted";
                            return (
                              <td key={r.key} className={`py-2 pr-3 text-xs ${ANSWER_STYLE[a]}`}>
                                {ANSWER_LABEL[a]}
                              </td>
                            );
                          })}
                          <td className="py-2">
                            <div className="flex flex-wrap gap-1">
                              {m.report && (m.report.blacklisted || flagged(m)) && (
                                <Link
                                  to={`/account/${m.account_id}?tab=report`}
                                  title={m.report.top || "Open the report"}
                                  className="inline-flex items-center gap-1 rounded-full bg-red-500/20 px-2 py-0.5 text-[11px] font-semibold text-red-200 hover:bg-red-500/30"
                                >
                                  <ShieldAlert className="h-3 w-3" />
                                  {[
                                    m.report.blacklisted && "Blacklisted",
                                    m.report.high > 0 && `${m.report.high} High`,
                                    m.report.medium > 0 && `${m.report.medium} Medium`,
                                  ]
                                    .filter(Boolean)
                                    .join(" · ")}
                                </Link>
                              )}
                              {m.checks.length === 0 && !flagged(m) && <span className="text-xs text-emerald-300/80">All good</span>}
                              {m.checks.map((k) => (
                                <span
                                  key={k.key}
                                  title={k.text}
                                  className={`inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-[11px] ${k.severity === "problem" ? "bg-red-500/15 text-red-300" : "bg-warn/15 text-amber-300"}`}
                                >
                                  {k.severity === "problem" && <AlertTriangle className="h-3 w-3" />}
                                  {CHECK_LABELS[k.key] ?? k.key}
                                </span>
                              ))}
                            </div>
                          </td>
                        </tr>
                        {expanded && (
                          <tr>
                            <td colSpan={8 + page.requested.length} className="bg-canvas/50 px-3 py-2">
                              <ul className="space-y-1 text-xs">
                                {m.report?.top && (
                                  <li className="text-red-200">
                                    Report: {m.report.top}{" "}
                                    <Link to={`/account/${m.account_id}?tab=report`} className="text-accent hover:underline">
                                      Open report
                                    </Link>
                                  </li>
                                )}
                                {m.checks.map((k) => (
                                  <li key={k.key} className={k.severity === "problem" ? "text-red-300" : "text-amber-300"}>
                                    {k.text}
                                  </li>
                                ))}
                              </ul>
                              <table className="mt-2 w-full text-xs">
                                <tbody>
                                  {m.characters.map((c) => (
                                    <tr key={c.character_id}>
                                      <td className="py-1 pr-3">
                                        <Link to={`/pilot/${c.character_id}`} className="flex items-center gap-2 text-slate-200 hover:text-accent">
                                          <img src={evePortrait("characters", c.character_id, 32)} alt="" className="h-5 w-5 rounded-full" />
                                          {c.character_name}
                                          {c.is_main && <span className="text-[10px] font-bold text-accent">MAIN</span>}
                                        </Link>
                                      </td>
                                      <td className="py-1 pr-3 text-slate-400">
                                        {name(c.corporation_id)}
                                        {c.alliance_id && ` · ${name(c.alliance_id)}`}
                                        {!c.in_org && <span className="ml-1 text-amber-300">(outside)</span>}
                                      </td>
                                      <td className="py-1 pr-3 text-slate-400">
                                        {c.token_status === "valid"
                                          ? "Token OK"
                                          : c.token_status === "missing_scopes"
                                            ? "Missing scopes"
                                            : c.token_status
                                              ? "Token lost"
                                              : "No token"}
                                      </td>
                                      <td className="py-1 pr-3 text-slate-400">
                                        {c.ship_type_id != null && shipName(c.ship_type_id)}
                                        {c.solar_system_id != null && ` · ${place(c.solar_system_id)}`}
                                      </td>
                                      <td className="py-1 pr-3 text-slate-500">
                                        {page.requested
                                          .filter((r) => c.answers[r.key] && c.answers[r.key] !== "granted")
                                          .map((r) => {
                                            const a = c.answers[r.key];
                                            const at = c.declined_at[r.key];
                                            return `${r.label}: ${ANSWER_LABEL[a].toLowerCase()}${a === "declined" && at ? ` ${new Date(at).toLocaleDateString()}` : ""}`;
                                          })
                                          .join(" · ")}
                                      </td>
                                      <td className="py-1 text-slate-500">{c.restricted.length > 0 && `Off: ${c.restricted.join(", ")}`}</td>
                                    </tr>
                                  ))}
                                </tbody>
                              </table>
                              <p className="mt-1 text-[11px] text-slate-500">
                                Registered {new Date(m.joined_at).toLocaleDateString()} · Discord {m.discord_linked ? "linked" : "not linked"}
                              </p>
                            </td>
                          </tr>
                        )}
                      </Fragment>
                    );
                  })}
                  {shown.length === 0 && (
                    <tr>
                      <td colSpan={8 + page.requested.length} className="py-6 text-center text-xs text-slate-500">
                        No pilots match.
                      </td>
                    </tr>
                  )}
                </tbody>
              </table>
            </div>
            <Pager {...pager} />
          </section>
        </>
      )}
    </div>
  );
}
