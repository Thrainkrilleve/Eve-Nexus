// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useCallback, useEffect, useState } from "react";
import { Building2, Crown, Loader2, Plus, RefreshCw, Search, Trash2, Users } from "lucide-react";
import { apiGet, apiSend, errorMessage } from "../lib/api";
import { OrgLogo as Logo } from "../components/OrgLogo";
import type { ScopeCategory } from "../components/Disclosure";
import { useMe } from "../lib/me";
import { useT } from "../i18n";
import { MenuEditor } from "../components/MenuEditor";
import { MENU_CHANGED, useAvailableMenu, type Layout } from "../lib/menuLayout";

/** Mirrors `AdminOrg` in crates/core-api/src/org.rs. */
interface Leader {
  source: "ceo" | "director" | "executor_ceo" | "executor_director" | "group";
  character_id: number | null;
  character_name: string | null;
}
interface Unit {
  id: string;
  kind: "coalition" | "alliance" | "corporation";
  name: string;
  slug: string;
  eve_id: number | null;
  parent_id: string | null;
  leader_group_id: string | null;
  leader_group_name: string | null;
  member_count: number;
  leaders: Leader[];
  info_synced_at: string | null;
}
interface AdminOrg {
  units: Unit[];
  groups: { id: string; name: string }[];
  roles_scope_granted: number;
  roles_scope: string;
  known: (LookupHit & { pilots: number })[];
}
interface LookupHit {
  id: number;
  name: string;
  category: "alliance" | "corporation" | "faction";
}

const input =
  "w-full rounded-md border border-line bg-canvas px-2.5 py-1.5 text-sm text-slate-100 placeholder:text-slate-600 focus:border-accent focus:outline-none";
const primaryBtn =
  "inline-flex items-center gap-1.5 rounded-md bg-accent px-3.5 py-1.5 text-xs font-semibold text-canvas hover:brightness-110 disabled:cursor-not-allowed disabled:opacity-40";
const ghostBtn =
  "inline-flex items-center gap-1.5 rounded-md border border-line px-3 py-1.5 text-xs text-slate-200 hover:border-slate-600 disabled:opacity-40";

const SOURCE: Record<Leader["source"], string> = {
  ceo: "CEO",
  director: "Director",
  executor_ceo: "Executor CEO",
  executor_director: "Executor director",
  group: "Leadership group",
};

/** Finds an alliance or corporation by its exact in-game name. */
function EvePicker({
  want,
  onPick,
  busy,
  known = [],
  exclude = [],
}: {
  want: "alliance" | "corporation";
  onPick: (hit: LookupHit) => void;
  busy: boolean;
  known?: AdminOrg["known"];
  exclude?: number[];
}) {
  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<LookupHit[] | null>(null);
  const [searching, setSearching] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const search = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    setSearching(true);
    try {
      const list = await apiGet<LookupHit[]>(`/api/v1/admin/lookup?name=${encodeURIComponent(query.trim())}`);
      setHits(list.filter((h) => h.category === want));
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setSearching(false);
    }
  };

  const picks = known.filter((k) => k.category === want && !exclude.includes(k.id));

  return (
    <div className="space-y-2">
      {picks.length > 0 && (
        <div className="space-y-1.5">
          <p className="text-xs text-slate-400">Pilots here are in:</p>
          <div className="flex flex-wrap gap-2">
            {picks.map((k) => (
              <button
                key={k.id}
                disabled={busy}
                onClick={() => onPick(k)}
                className="inline-flex items-center gap-2 rounded-full border border-line py-1 pr-3 pl-1 text-xs text-slate-200 hover:border-accent disabled:opacity-40"
              >
                <Logo unit={{ kind: want, eve_id: k.id }} size="h-6 w-6" />
                {k.name}
                <span className="text-slate-500">
                  {k.pilots} pilot{k.pilots === 1 ? "" : "s"}
                </span>
              </button>
            ))}
          </div>
          <p className="pt-1 text-xs text-slate-500">Or search for another:</p>
        </div>
      )}
      <form onSubmit={search} className="flex gap-2">
        <input className={input} value={query} onChange={(e) => setQuery(e.target.value)} placeholder={`${want === "alliance" ? "Alliance" : "Corporation"} name`} />
        <button className={ghostBtn} disabled={searching || query.trim().length < 3}>
          {searching ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <Search className="h-3.5 w-3.5" />} Find
        </button>
      </form>
      {error && <p className="text-xs text-red-300">{error}</p>}
      {hits && hits.length === 0 && <p className="text-xs text-slate-500">No {want} found. Type the in-game name in full (EVE only matches whole names), or part of the name of one a pilot here is in.</p>}
      {hits?.map((h) => (
        <div key={h.id} className="flex items-center gap-3 rounded-lg border border-line px-3 py-2">
          <Logo unit={{ kind: want, eve_id: h.id }} size="h-8 w-8" />
          <span className="flex-1 text-sm text-slate-100">{h.name}</span>
          <button className={primaryBtn} disabled={busy} onClick={() => onPick(h)}>
            <Plus className="h-3.5 w-3.5" /> Add
          </button>
        </div>
      ))}
    </div>
  );
}

/** First run: "Is this a coalition?" (the setup wizard will ask the same). */
function SetUp({ known, onDone }: { known: AdminOrg["known"]; onDone: () => void }) {
  const [mode, setMode] = useState<"coalition" | "alliance" | "corporation">("coalition");
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const create = async (body: { kind: string; name: string; eve_id?: number }) => {
    setBusy(true);
    setError(null);
    try {
      await apiSend("POST", "/api/v1/admin/org/root", body);
      onDone();
    } catch (e) {
      setError(errorMessage(e));
      setBusy(false);
    }
  };

  const choice = (value: typeof mode, title: string, text: string) => (
    <button
      onClick={() => setMode(value)}
      className={`rounded-xl border px-4 py-3 text-left ${mode === value ? "border-accent bg-accent/10" : "border-line hover:border-slate-600"}`}
    >
      <div className="text-sm font-semibold text-slate-100">{title}</div>
      <div className="text-xs text-slate-400">{text}</div>
    </button>
  );

  return (
    <section className="nx-rise space-y-4 rounded-2xl border border-line bg-surface p-5">
      <div>
        <h2 className="font-semibold text-slate-100">Is this a coalition?</h2>
        <p className="text-xs text-slate-400">This decides the shape of the site. A coalition gets a home page, one per member alliance, and one per corporation in them.</p>
      </div>
      <div className="grid gap-3 sm:grid-cols-3">
        {choice("coalition", "Yes, a coalition", "Several alliances, each with its own pages")}
        {choice("alliance", "No, one alliance", "An alliance home and a page per corp")}
        {choice("corporation", "No, one corporation", "A single corp home page")}
      </div>
      {mode === "coalition" ? (
        <form
          className="flex gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            void create({ kind: "coalition", name });
          }}
        >
          <input className={input} value={name} onChange={(e) => setName(e.target.value)} placeholder="Coalition name" />
          <button className={primaryBtn} disabled={busy || !name.trim()}>
            Create
          </button>
        </form>
      ) : (
        <EvePicker key={mode} want={mode} busy={busy} known={known} onPick={(h) => void create({ kind: mode, name: h.name, eve_id: h.id })} />
      )}
      {error && <p className="text-xs text-red-300">{error}</p>}
    </section>
  );
}

function Leaders({ leaders }: { leaders: Leader[] }) {
  if (leaders.length === 0) return <span className="text-slate-500">No leaders recognised yet</span>;
  return (
    <span className="flex flex-wrap gap-1.5">
      {leaders.map((l, i) => (
        <span key={i} className="rounded-full border border-line px-2 py-0.5 text-slate-200">
          {l.character_name ?? "Unknown pilot"} <span className="text-slate-500">· {SOURCE[l.source]}</span>
        </span>
      ))}
    </span>
  );
}

function UnitCard({ unit, data, children, onChanged }: { unit: Unit; data: AdminOrg; children?: React.ReactNode; onChanged: () => void }) {
  const [name, setName] = useState(unit.name);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const save = async (body: { name?: string; leader_group_id: string | null }) => {
    setBusy(true);
    setError(null);
    try {
      await apiSend("PUT", `/api/v1/admin/org/units/${unit.id}`, body);
      onChanged();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const remove = async () => {
    const what = unit.parent_id
      ? `Remove ${unit.name} and its corporation pages? Its pilots lose access to the coalition pages.`
      : `Remove the whole organisation (${unit.name}) and every page in it?`;
    if (!window.confirm(what)) return;
    setBusy(true);
    try {
      await apiSend("DELETE", `/api/v1/admin/org/units/${unit.id}`);
      onChanged();
    } catch (e) {
      setError(errorMessage(e));
      setBusy(false);
    }
  };

  const kindLabel = unit.kind === "coalition" ? "Coalition" : unit.kind === "alliance" ? "Alliance" : "Corporation";

  return (
    <section className="nx-rise overflow-hidden rounded-2xl border border-line bg-surface">
      <div className="flex flex-wrap items-center gap-3 border-b border-line px-5 py-4">
        <Logo unit={unit} />
        <div className="min-w-0 flex-1">
          {unit.kind === "coalition" ? (
            <form
              className="flex max-w-sm gap-2"
              onSubmit={(e) => {
                e.preventDefault();
                void save({ name, leader_group_id: unit.leader_group_id });
              }}
            >
              <input className={`${input} font-semibold`} value={name} onChange={(e) => setName(e.target.value)} />
              {name.trim() !== unit.name && (
                <button className={primaryBtn} disabled={busy || !name.trim()}>
                  Save
                </button>
              )}
            </form>
          ) : (
            <h2 className="truncate font-semibold text-slate-100">{unit.name}</h2>
          )}
          <p className="text-xs text-slate-400">
            {kindLabel} · <Users className="inline h-3 w-3" /> {unit.member_count} pilot{unit.member_count === 1 ? "" : "s"}
            {unit.kind !== "coalition" && !unit.info_synced_at && " · CEO not read from EVE yet"}
          </p>
        </div>
        {(unit.kind !== "corporation" || !unit.parent_id) && (
          <button onClick={remove} disabled={busy} className="inline-flex items-center gap-1.5 rounded-md px-2.5 py-1.5 text-xs text-red-300 hover:bg-red-500/10">
            <Trash2 className="h-3.5 w-3.5" /> Remove
          </button>
        )}
      </div>
      <dl className="grid gap-3 px-5 py-4 text-xs sm:grid-cols-[10rem_1fr]">
        <dt className="font-semibold tracking-wider text-slate-500 uppercase">Leaders</dt>
        <dd>
          <Leaders leaders={unit.leaders} />
        </dd>
        <dt className="pt-1.5 font-semibold tracking-wider text-slate-500 uppercase">Leadership group</dt>
        <dd className="max-w-sm">
          <select
            className={input}
            value={unit.leader_group_id ?? ""}
            disabled={busy}
            onChange={(e) => void save({ leader_group_id: e.target.value || null })}
          >
            <option value="">None</option>
            {data.groups.map((g) => (
              <option key={g.id} value={g.id}>
                {g.name}
              </option>
            ))}
          </select>
          <p className="mt-1 text-slate-500">Members of this group lead this page and everything below it, on top of the in-game leaders.</p>
        </dd>
      </dl>
      {error && <p className="px-5 pb-3 text-xs text-red-300">{error}</p>}
      {children && <div className="space-y-3 border-t border-line bg-canvas/40 px-5 py-4">{children}</div>}
    </section>
  );
}

function CorpRow({ unit }: { unit: Unit }) {
  return (
    <div className="flex flex-wrap items-center gap-3 rounded-lg border border-line bg-surface px-3 py-2 text-xs">
      <Logo unit={unit} size="h-7 w-7" />
      <span className="min-w-40 font-medium text-slate-100">{unit.name}</span>
      <span className="text-slate-400">
        {unit.member_count} pilot{unit.member_count === 1 ? "" : "s"}
      </span>
      <span className="flex-1">
        <Leaders leaders={unit.leaders} />
      </span>
    </div>
  );
}

interface AdminScopes {
  categories: ScopeCategory[];
  enabled: string[];
  /** Effective levels. */
  levels: Record<string, Level>;
  /** Levels set by hand; every other category is automatic. */
  manual: Record<string, Level>;
  /** What makes each automatic category Requested. */
  needed_by: Record<string, string[]>;
  requested_scopes: string[];
}

type Level = "off" | "optional" | "requested";
type Setting = Level | "automatic";

const LEVELS: { value: Setting; label: string; hint: string }[] = [
  {
    value: "automatic",
    label: "Automatic",
    hint: "Requested while a module or app needs it, otherwise optional",
  },
  {
    value: "off",
    label: "Off",
    hint: "Never asked for; its sections are hidden",
  },
  {
    value: "optional",
    label: "Optional",
    hint: "Pilots can share it from its section",
  },
  {
    value: "requested",
    label: "Requested",
    hint: "Pilots are also asked to share or decline it",
  },
];

const LEVEL_LABEL: Record<Level, string> = {
  off: "Off",
  optional: "Optional",
  requested: "Requested",
};

/** How much the organisation wants each scope category (docs/design/scopes-follow-features.md). */
function ScopeSettings({ reloadKey }: { reloadKey: number }) {
  const [data, setData] = useState<AdminScopes | null>(null);
  const [settings, setSettings] = useState<Record<string, Setting>>({});
  const [busy, setBusy] = useState(false);
  const [saved, setSaved] = useState(false);
  const [showScopes, setShowScopes] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(() => {
    apiGet<AdminScopes>("/api/v1/admin/org/scopes")
      .then((d) => {
        setData(d);
        setSettings(
          Object.fromEntries(
            d.categories
              .filter((c) => !c.required)
              .map((c) => [c.key, d.manual[c.key] ?? "automatic"]),
          ),
        );
      })
      .catch((e) => setError(errorMessage(e)));
  }, []);
  useEffect(load, [load, reloadKey]);

  if (!data)
    return error ? <p className="text-xs text-red-300">{error}</p> : null;
  const optional = data.categories.filter((c) => !c.required);
  const dirty = optional.some(
    (c) => (data.manual[c.key] ?? "automatic") !== settings[c.key],
  );

  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      await apiSend("PUT", "/api/v1/admin/org/scopes", { levels: settings });
      setSaved(true);
      load();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="nx-rise space-y-3 rounded-2xl border border-line bg-surface p-5">
      <div>
        <h2 className="font-semibold text-slate-100">What Sovrel asks pilots for</h2>
        <p className="text-xs text-slate-400">
          Signing in asks EVE only for identity and corporation roles. Everything else is shared per character, from the section that needs it, after a screen
          that explains it. An HR application asks for every category that isn&apos;t off. Pilots can switch any category off again; leaders see who did.
        </p>
        <p className="mt-1 text-xs text-slate-400">
          <span className="text-slate-200">Automatic</span> categories follow
          what&apos;s turned on: a module or app that needs one makes it
          Requested. A level you choose by hand stays until you set it back to
          Automatic.
        </p>
      </div>
      <div className="flex flex-wrap items-center gap-2 text-xs">
        <span className="text-slate-400">Set every category to</span>
        {LEVELS.map((l) => {
          const already = optional.every((c) => settings[c.key] === l.value);
          return (
            <button
              key={l.value}
              title={l.hint}
              disabled={already}
              onClick={() => {
                setSaved(false);
                setSettings(
                  Object.fromEntries(optional.map((c) => [c.key, l.value])),
                );
              }}
              className="rounded-full border border-line px-2.5 py-0.5 text-slate-300 hover:text-slate-100 disabled:opacity-40"
            >
              {l.label}
            </button>
          );
        })}
        <span className="text-[11px] text-slate-500">Nothing changes until you save.</span>
      </div>
      <div className="grid gap-2 sm:grid-cols-2">
        {data.categories.map((c) => {
          const setting = settings[c.key] ?? "automatic";
          const needed = data.needed_by[c.key] ?? [];
          const autoLevel: Level = needed.length > 0 ? "requested" : "optional";
          return (
            <div
              key={c.key}
              className={`flex gap-3 rounded-xl border border-line px-3 py-2 ${c.required ? "opacity-70" : ""}`}
            >
              <span className="min-w-0 flex-1">
                <span className="flex items-center gap-2 text-sm font-semibold text-slate-100">
                  {c.label}
                  {c.sensitive && (
                    <span className="rounded-full bg-warn/15 px-1.5 py-0.5 text-[10px] font-semibold text-amber-300">
                      Private
                    </span>
                  )}
                </span>
                <span className="block text-xs text-slate-400">
                  {c.description}
                </span>
                {!c.required && setting === "automatic" && (
                  <span className="mt-0.5 block text-[11px] text-slate-500">
                    {LEVEL_LABEL[autoLevel]}
                    {needed.length > 0
                      ? `: needed by ${needed.join(", ")}`
                      : ": nothing needs it"}
                  </span>
                )}
                {!c.required && setting === "off" && needed.length > 0 && (
                  <span className="mt-0.5 block text-[11px] text-amber-300">
                    Off, but needed by {needed.join(", ")}. They won&apos;t get
                    it.
                  </span>
                )}
              </span>
              {c.required ? (
                <span className="shrink-0 pt-0.5 text-[11px] text-slate-500">
                  At sign-in
                </span>
              ) : (
                <select
                  aria-label={`${c.label}: level`}
                  value={setting}
                  title={LEVELS.find((l) => l.value === setting)?.hint}
                  onChange={(e) => {
                    setSaved(false);
                    setSettings((prev) => ({
                      ...prev,
                      [c.key]: e.target.value as Setting,
                    }));
                  }}
                  className="h-7 shrink-0 rounded-md border border-line bg-canvas px-2 text-xs text-slate-200"
                >
                  {LEVELS.map((l) => (
                    <option key={l.value} value={l.value}>
                      {l.label}
                    </option>
                  ))}
                </select>
              )}
            </div>
          );
        })}
      </div>
      <p className="text-[11px] text-slate-500">{LEVELS.map((l) => `${l.label}: ${l.hint}.`).join(" ")}</p>
      <div className="flex flex-wrap items-center justify-between gap-3">
        <button onClick={() => setShowScopes((v) => !v)} className="text-xs text-slate-400 hover:text-slate-200">
          {showScopes ? "Hide" : "Show"} the {data.requested_scopes.length} scopes your EVE application must allow
        </button>
        <div className="flex items-center gap-2">
          {saved && !dirty && <span className="text-xs text-ok">Saved.</span>}
          <button onClick={() => void save()} disabled={busy || !dirty} className={primaryBtn}>
            Save
          </button>
        </div>
      </div>
      {showScopes && (
        <p className="rounded-lg border border-line bg-canvas px-3 py-2 font-mono-tabular text-[11px] break-all text-slate-400">
          {data.requested_scopes.join(" ")}
        </p>
      )}
      {error && <p className="text-xs text-red-300">{error}</p>}
    </section>
  );
}

interface ModuleView {
  key: string;
  label: string;
  categories: string[];
  on: boolean;
}

/** Module switches: off hides a module's pages and refuses its API. Its data stays. */
function ModuleSettings({ onChanged }: { onChanged: () => void }) {
  const [modules, setModules] = useState<ModuleView[] | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const { reload } = useMe();

  const load = useCallback(() => {
    apiGet<ModuleView[]>("/api/v1/admin/org/modules")
      .then(setModules)
      .catch((e) => setError(errorMessage(e)));
  }, []);
  useEffect(load, [load]);

  if (!modules)
    return error ? <p className="text-xs text-red-300">{error}</p> : null;

  const toggle = async (m: ModuleView) => {
    setBusy(m.key);
    setError(null);
    try {
      await apiSend("PUT", "/api/v1/admin/org/modules", {
        modules: { [m.key]: !m.on },
      });
      load();
      onChanged();
      reload();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(null);
    }
  };

  return (
    <section className="nx-rise space-y-3 rounded-2xl border border-line bg-surface p-5">
      <div>
        <h2 className="font-semibold text-slate-100">Modules</h2>
        <p className="text-xs text-slate-400">
          Turn off what your organisation doesn&apos;t use. Its pages disappear
          and nothing asks pilots for its categories; its data stays, and
          turning it back on brings everything back.
        </p>
      </div>
      <div className="grid gap-2 sm:grid-cols-2">
        {modules.map((m) => (
          <label
            key={m.key}
            className="flex cursor-pointer items-center gap-3 rounded-xl border border-line px-3 py-2"
          >
            <span className="min-w-0 flex-1">
              <span className="block text-sm font-semibold text-slate-100">
                {m.label}
              </span>
              <span className="block text-[11px] text-slate-500">
                {m.categories.length > 0
                  ? `Needs from pilots: ${m.categories.join(", ")}`
                  : "Needs nothing from pilots"}
              </span>
            </span>
            {busy === m.key && (
              <Loader2 size={14} className="animate-spin text-slate-400" />
            )}
            <input
              type="checkbox"
              checked={m.on}
              disabled={busy !== null}
              onChange={() => void toggle(m)}
              aria-label={`${m.label}: on`}
            />
          </label>
        ))}
      </div>
      {error && <p className="text-xs text-red-300">{error}</p>}
    </section>
  );
}

/** The org's default menu: the layout every pilot starts with (docs/design/custom-menu.md). */
function DefaultMenu() {
  const { t } = useT();
  const available = useAvailableMenu();
  const [layout, setLayout] = useState<Layout | null | undefined>(undefined);
  const [editing, setEditing] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(() => {
    apiGet<Layout | null>("/api/v1/admin/org/menu")
      .then((l) => setLayout(l ?? null))
      .catch((e) => setError(errorMessage(e)));
  }, []);
  useEffect(load, [load]);

  const changed = () => {
    load();
    window.dispatchEvent(new Event(MENU_CHANGED));
  };

  return (
    <section className="nx-rise space-y-3 rounded-2xl border border-line bg-surface p-5">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h2 className="font-semibold text-slate-100">{t("menu.adminTitle")}</h2>
          <p className="text-xs text-slate-400">{t("menu.adminIntro")}</p>
          <p className="mt-1 text-[11px] text-slate-500">
            {layout === undefined ? "Loading…" : layout ? "A custom default is set." : "Sovrel's built-in menu is in use."}
          </p>
        </div>
        <button
          type="button"
          disabled={layout === undefined}
          onClick={() => setEditing(true)}
          className="rounded-lg border border-line px-3 py-1.5 text-xs text-slate-200 hover:bg-raised disabled:opacity-40"
        >
          Edit default menu
        </button>
      </div>
      {error && <p className="text-xs text-red-300">{error}</p>}
      {editing && layout !== undefined && (
        <MenuEditor
          title={t("menu.adminTitle")}
          intro={t("menu.adminIntro")}
          available={available}
          initial={layout}
          resetLabel={t("menu.adminReset")}
          onSave={async (l) => {
            await apiSend("PUT", "/api/v1/admin/org/menu", l);
            changed();
          }}
          onReset={async () => {
            await apiSend("DELETE", "/api/v1/admin/org/menu");
            changed();
          }}
          onClose={() => setEditing(false)}
        />
      )}
    </section>
  );
}

/** Admin → Organisation: the coalition, its member alliances and their corporations. */
export function Organisation() {
  const [data, setData] = useState<AdminOrg | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [adding, setAdding] = useState(false);
  const [scopesKey, setScopesKey] = useState(0);

  const load = useCallback(() => {
    apiGet<AdminOrg>("/api/v1/admin/org")
      .then(setData)
      .catch((e) => setError(errorMessage(e)));
  }, []);
  useEffect(load, [load]);

  const act = async (fn: () => Promise<unknown>) => {
    setBusy(true);
    setError(null);
    try {
      await fn();
      load();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const root = data?.units.find((u) => !u.parent_id);
  const childrenOf = (id: string) => data?.units.filter((u) => u.parent_id === id) ?? [];

  return (
    <div className="mx-auto max-w-5xl space-y-5">
      <div className="flex flex-wrap items-end justify-between gap-4">
        <div>
          <h1 className="text-xl font-bold text-slate-100">Organisation</h1>
          <p className="text-xs text-slate-400">
            Who belongs where, and who leads it. Pilots see their own corporation, alliance and coalition pages, never other alliances' or corps'.
          </p>
        </div>
        {root && (
          <button onClick={() => void act(() => apiSend("POST", "/api/v1/admin/org/sync"))} disabled={busy} className={ghostBtn}>
            {busy ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <RefreshCw className="h-3.5 w-3.5" />} Refresh from EVE
          </button>
        )}
      </div>

      {error && <p className="text-xs text-red-300">{error}</p>}
      {!data && !error && <p className="text-xs text-slate-500">Loading…</p>}

      {data && !root && <SetUp known={data.known} onDone={load} />}

      {data && root && (
        <>
          <p className="rounded-xl border border-line bg-surface px-4 py-3 text-xs text-slate-400">
            <Crown className="mr-1 inline h-3.5 w-3.5 text-accent" />
            In-game leaders are recognised automatically: each corporation's CEO from public data, and directors once they grant{" "}
            <code className="text-slate-300">{data.roles_scope}</code> ({data.roles_scope_granted} pilot{data.roles_scope_granted === 1 ? " has" : "s have"} so far). An
            alliance is led by its executor corporation's CEO and directors. Corporation pages appear by themselves when a pilot from a member alliance signs in.
          </p>

          <UnitCard key={root.id} unit={root} data={data} onChanged={load}>
            {root.kind === "coalition" && (
              <>
                <div className="flex items-center justify-between">
                  <h3 className="text-xs font-semibold tracking-wider text-slate-500 uppercase">Member alliances</h3>
                  <button className={ghostBtn} onClick={() => setAdding((a) => !a)}>
                    <Plus className="h-3.5 w-3.5" /> Add alliance
                  </button>
                </div>
                {adding && (
                  <div className="rounded-xl border border-line bg-surface p-3">
                    <EvePicker
                      want="alliance"
                      busy={busy}
                      known={data.known}
                      exclude={data.units.flatMap((u) => (u.kind === "alliance" && u.eve_id ? [u.eve_id] : []))}
                      onPick={(h) =>
                        void act(async () => {
                          await apiSend("POST", "/api/v1/admin/org/alliances", { eve_id: h.id, name: h.name });
                          setAdding(false);
                        })
                      }
                    />
                  </div>
                )}
                {childrenOf(root.id).length === 0 && !adding && <p className="text-xs text-slate-500">No member alliances yet.</p>}
              </>
            )}
            {root.kind === "alliance" && <CorpList corps={childrenOf(root.id)} />}
          </UnitCard>

          {root.kind === "coalition" &&
            childrenOf(root.id).map((alliance) => (
              <UnitCard key={alliance.id} unit={alliance} data={data} onChanged={load}>
                <CorpList corps={childrenOf(alliance.id)} />
              </UnitCard>
            ))}

          <ModuleSettings onChanged={() => setScopesKey((k) => k + 1)} />
          <DefaultMenu />
          <ScopeSettings reloadKey={scopesKey} />
        </>
      )}
    </div>
  );
}

function CorpList({ corps }: { corps: Unit[] }) {
  return (
    <>
      <h3 className="flex items-center gap-1.5 text-xs font-semibold tracking-wider text-slate-500 uppercase">
        <Building2 className="h-3.5 w-3.5" /> Corporations
      </h3>
      {corps.length === 0 ? (
        <p className="text-xs text-slate-500">None yet. A corporation appears as soon as a pilot whose main is in it signs in or is re-checked.</p>
      ) : (
        corps.map((c) => <CorpRow key={c.id} unit={c} />)
      )}
    </>
  );
}
