// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import { useSearchParams } from "react-router-dom";
import { AlertTriangle, Check, Loader2, Plus, RefreshCw, Search, ShieldCheck, Trash2, UserPlus, UsersRound, X } from "lucide-react";
import { apiGet, apiSend, errorMessage } from "../lib/api";
import { ListSearch, PAGE_SIZE, Pager } from "../components/Pager";
import { evePortrait } from "../lib/eveImages";
import { useMe } from "../lib/me";
import { GroupRules } from "../components/GroupRules";

/* ── API shapes (mirror crates/core-api/src/admin.rs) ─────────────────────────── */

interface Rule {
  id: string;
  entity_type: "corporation" | "alliance" | "faction" | "standing_min";
  entity_id: number | null;
  entity_name: string | null;
  min_standing: number | null;
  contacts_synced_at: string | null;
  contacts_count: number | null;
  contacts_error: string | null;
}

interface StateDef {
  id: string;
  slug: string;
  name: string;
  priority: number;
  is_default: boolean;
  permissions: string[];
  account_count: number;
  discord_role_id: string | null;
  rules: Rule[];
}

interface GroupDef {
  id: string;
  slug: string;
  name: string;
  description: string;
  kind: "auto" | "open" | "requestable" | "hidden";
  discord_role_id: string | null;
  eligible_state_ids: string[];
  permissions: string[];
  member_count: number;
}

interface Permission {
  code: string;
  description: string;
}

interface Access {
  states: StateDef[];
  groups: GroupDef[];
  permissions: Permission[];
  reevaluating: boolean;
}

interface LookupHit {
  id: number;
  name: string;
  category: "corporation" | "alliance" | "faction";
}

/** Mirrors `AdminOverview` in crates/core-api/src/discord.rs. */
interface DiscordAdmin {
  enabled: boolean;
  guild_name: string | null;
  roles: { id: string; name: string; color: number; position: number; assignable: boolean }[];
  error: string | null;
  invite_url: string | null;
}

/** The server's roles, for the role pickers; null until loaded (or if loading failed). */
const DiscordContext = createContext<DiscordAdmin | null>(null);

/* ── Shared bits ───────────────────────────────────────────────────────────────── */

const input =
  "w-full rounded-md border border-line bg-canvas px-2.5 py-1.5 text-sm text-slate-100 placeholder:text-slate-600 focus:border-accent focus:outline-none";
const primaryBtn =
  "inline-flex items-center gap-1.5 rounded-md bg-accent px-3.5 py-1.5 text-xs font-semibold text-canvas hover:brightness-110 disabled:cursor-not-allowed disabled:opacity-40";
const ghostBtn =
  "inline-flex items-center gap-1.5 rounded-md border border-line px-3 py-1.5 text-xs text-slate-200 hover:border-slate-600 disabled:opacity-40";
const dangerBtn =
  "inline-flex items-center gap-1.5 rounded-md px-3 py-1.5 text-xs text-red-300 hover:bg-red-500/10 disabled:opacity-40";

function Field({ label, hint, children }: { label: string; hint?: React.ReactNode; children: React.ReactNode }) {
  return (
    <label className="block">
      <span className="mb-1 block text-[11px] font-semibold tracking-wider text-slate-400 uppercase">{label}</span>
      {children}
      {hint && <span className="mt-1 block text-xs text-slate-500">{hint}</span>}
    </label>
  );
}

function Section({ title, hint, children }: { title: string; hint?: string; children: React.ReactNode }) {
  return (
    <section className="space-y-3 border-t border-line pt-5">
      <div>
        <h3 className="text-sm font-semibold text-slate-100">{title}</h3>
        {hint && <p className="mt-0.5 text-xs text-slate-500">{hint}</p>}
      </div>
      {children}
    </section>
  );
}

function ErrorNote({ message }: { message: string | null }) {
  if (!message) return null;
  return (
    <p role="alert" className="flex gap-2 rounded-md border border-red-500/30 bg-red-500/10 px-3 py-2 text-xs text-red-200">
      <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" /> {message}
    </p>
  );
}

/** Choose a role from the Discord server; falls back to typing an ID when Discord isn't set up. */
function DiscordRolePicker({ value, onChange }: { value: string; onChange: (id: string) => void }) {
  const discord = useContext(DiscordContext);
  if (!discord?.enabled || discord.roles.length === 0) {
    return (
      <input
        className={`${input} font-mono-tabular max-w-xs`}
        value={value}
        onChange={(e) => onChange(e.target.value)}
        placeholder="Role ID (optional)"
        inputMode="numeric"
      />
    );
  }
  const known = discord.roles.some((r) => r.id === value);
  const current = discord.roles.find((r) => r.id === value);
  return (
    <div className="space-y-1">
      <div className="flex max-w-sm items-center gap-2">
        <span
          className="h-3 w-3 shrink-0 rounded-full border border-white/10"
          style={{ background: current?.color ? `#${current.color.toString(16).padStart(6, "0")}` : "transparent" }}
        />
        <select className={input} value={value} onChange={(e) => onChange(e.target.value)}>
          <option value="">No Discord role</option>
          {value && !known && <option value={value}>Unknown role {value}</option>}
          {discord.roles.map((r) => (
            <option key={r.id} value={r.id} disabled={!r.assignable}>
              {r.name}
              {r.assignable ? "" : " (above the bot's role)"}
            </option>
          ))}
        </select>
      </div>
      {current && !current.assignable && <p className="text-xs text-warn">The bot can't assign this role. Move the bot's role above it in Discord.</p>}
      {value && !known && <p className="text-xs text-warn">This role no longer exists on the server.</p>}
    </div>
  );
}

/** Lowercase, dashes, no leading/trailing dash: what the server accepts. */
const toSlug = (name: string) =>
  name
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 40);

/* ── Page ──────────────────────────────────────────────────────────────────────── */

type Tab = "states" | "groups" | "matrix";

/** Admin → Access control (admin.states.manage): States, Groups and what they grant. */
export function AccessControl() {
  const [params] = useSearchParams();
  const requested = params.get("tab");
  const [data, setData] = useState<Access | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [tab, setTab] = useState<Tab>(requested === "groups" || requested === "matrix" ? requested : "states");
  const [discord, setDiscord] = useState<DiscordAdmin | null>(null);
  const { reload: reloadMe } = useMe();

  useEffect(() => {
    apiGet<DiscordAdmin>("/api/v1/admin/discord")
      .then(setDiscord)
      .catch((e) => setDiscord({ enabled: true, guild_name: null, roles: [], error: errorMessage(e), invite_url: null }));
  }, []);

  const load = useCallback(() => {
    apiGet<Access>("/api/v1/admin/access")
      .then((d) => {
        setData(d);
        setError(null);
      })
      .catch((e) => setError(errorMessage(e)));
  }, []);

  useEffect(load, [load]);

  // While every account is being re-checked, refresh so pilot counts settle on their own.
  useEffect(() => {
    if (!data?.reevaluating) return;
    const t = setTimeout(load, 4000);
    return () => clearTimeout(t);
  }, [data, load]);

  /** After any change: reload this page's data, and the signed-in user's own permissions. */
  const changed = useCallback(() => {
    load();
    reloadMe();
  }, [load, reloadMe]);

  return (
    <div className="mx-auto max-w-6xl space-y-5">
      <div className="flex flex-wrap items-end justify-between gap-4">
        <div>
          <h1 className="text-xl font-bold text-slate-100">Access control</h1>
          <p className="text-xs text-slate-400">
            Which State each pilot gets, and what States and Groups are allowed to do. Every change is audit-logged.
          </p>
        </div>
        <div className="flex items-center gap-2">
          {data?.reevaluating && (
            <span className="flex items-center gap-1.5 rounded-full border border-accent/40 bg-accent/10 px-3 py-1 text-xs font-medium text-accent">
              <Loader2 className="h-3.5 w-3.5 animate-spin" /> Re-checking every pilot…
            </span>
          )}
          <button onClick={load} className={ghostBtn}>
            <RefreshCw className="h-3.5 w-3.5" /> Refresh
          </button>
        </div>
      </div>

      <nav className="flex gap-1 border-b border-line" aria-label="Access control sections">
        {(
          [
            ["states", "States", data?.states.length],
            ["groups", "Groups", data?.groups.length],
            ["matrix", "Permission matrix", data?.permissions.length],
          ] as const
        ).map(([id, label, count]) => (
          <button
            key={id}
            onClick={() => setTab(id)}
            aria-current={tab === id ? "page" : undefined}
            className={`-mb-px border-b-2 px-3.5 py-2 text-sm transition-colors ${
              tab === id ? "border-accent font-semibold text-slate-100" : "border-transparent text-slate-400 hover:text-slate-200"
            }`}
          >
            {label}
            {count !== undefined && <span className="ml-1.5 font-mono-tabular text-xs text-slate-500">{count}</span>}
          </button>
        ))}
      </nav>

      {error && !data && <ErrorNote message={`Could not load access settings: ${error}`} />}
      {!data && !error && <p className="text-xs text-slate-500">Loading…</p>}
      {discord?.enabled && (
        <p
          className={`flex flex-wrap items-center gap-x-2 gap-y-1 rounded-xl border px-4 py-2.5 text-xs ${
            discord.error ? "border-warn/30 bg-warn/10 text-amber-200" : "border-line bg-surface text-slate-400"
          }`}
        >
          {discord.error ? <AlertTriangle className="h-3.5 w-3.5 shrink-0" /> : <Check className="h-3.5 w-3.5 shrink-0 text-ok" />}
          {discord.error ?? (
            <>
              Discord: connected to <strong className="text-slate-200">{discord.guild_name}</strong>. Pick a role on a State or Group and
              Sovrel keeps members in step.
            </>
          )}
          {discord.error && discord.invite_url && (
            <a href={discord.invite_url} target="_blank" rel="noreferrer" className="font-semibold text-accent underline">
              Invite the bot
            </a>
          )}
        </p>
      )}
      <DiscordContext.Provider value={discord}>
        {data && tab === "states" && <StatesTab data={data} onChanged={changed} />}
        {data && tab === "groups" && (
          <GroupsTab data={data} onChanged={changed} initialId={params.get("group")} />
        )}
      </DiscordContext.Provider>
      {data && tab === "matrix" && <Matrix data={data} />}
    </div>
  );
}

/* ── States ────────────────────────────────────────────────────────────────────── */

function StatesTab({ data, onChanged }: { data: Access; onChanged: () => void }) {
  const [selected, setSelected] = useState<string | "new">(() => data.states[0]?.id ?? "new");
  const current = data.states.find((s) => s.id === selected);
  // A deleted State disappears from the list: fall back to the first one.
  useEffect(() => {
    if (selected !== "new" && !current && data.states[0]) setSelected(data.states[0].id);
  }, [selected, current, data.states]);

  return (
    <div className="grid gap-5 lg:grid-cols-[280px_1fr]">
      <aside className="space-y-2">
        <p className="px-1 text-xs text-slate-500">Highest priority first. A pilot gets the first State whose rules match their main.</p>
        <ul className="space-y-1.5">
          {data.states.map((s) => (
            <li key={s.id}>
              <button
                onClick={() => setSelected(s.id)}
                className={`w-full rounded-xl border px-3.5 py-3 text-left transition-colors ${
                  s.id === selected ? "border-accent/60 bg-accent/10" : "border-line bg-surface hover:border-slate-600"
                }`}
              >
                <div className="flex items-center justify-between gap-2">
                  <span className="truncate font-semibold text-slate-100">{s.name}</span>
                  <span className="font-mono-tabular shrink-0 text-xs text-slate-500">P{s.priority}</span>
                </div>
                <div className="mt-1 flex flex-wrap gap-x-3 text-xs text-slate-400">
                  <span>
                    {s.account_count} pilot{s.account_count === 1 ? "" : "s"}
                  </span>
                  <span>{s.is_default ? "Default" : `${s.rules.length} rule${s.rules.length === 1 ? "" : "s"}`}</span>
                  {s.permissions.length > 0 && (
                    <span>
                      {s.permissions.length} permission{s.permissions.length === 1 ? "" : "s"}
                    </span>
                  )}
                </div>
              </button>
            </li>
          ))}
        </ul>
        <button
          onClick={() => setSelected("new")}
          className={`flex w-full items-center justify-center gap-1.5 rounded-xl border-2 border-dashed py-3 text-xs font-semibold transition-colors ${
            selected === "new" ? "border-accent text-accent" : "border-line text-slate-400 hover:border-accent hover:text-accent"
          }`}
        >
          <Plus className="h-3.5 w-3.5" /> New State
        </button>
      </aside>

      <div className="space-y-5">
        <div className="rounded-2xl border border-line bg-surface p-5">
          {selected === "new" ? (
            <StateEditor
              key="new"
              permissions={data.permissions}
              onSaved={(id) => {
                onChanged();
                if (id) setSelected(id);
              }}
            />
          ) : current ? (
            <StateEditor key={current.id} state={current} permissions={data.permissions} onSaved={onChanged} />
          ) : null}
        </div>
        {current && <StateMembers stateId={current.id} stateName={current.name} />}
      </div>
    </div>
  );
}

function StateEditor({
  state,
  permissions,
  onSaved,
}: {
  state?: StateDef;
  permissions: Permission[];
  onSaved: (createdId?: string) => void;
}) {
  const isNew = !state;
  const [name, setName] = useState(state?.name ?? "");
  const [slug, setSlug] = useState(state?.slug ?? "");
  const [slugTouched, setSlugTouched] = useState(false);
  const [priority, setPriority] = useState(String(state?.priority ?? ""));
  const [perms, setPerms] = useState<string[]>(state?.permissions ?? []);
  const [discordRole, setDiscordRole] = useState(state?.discord_role_id ?? "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);

  const dirty =
    isNew ||
    name !== state.name ||
    priority !== String(state.priority) ||
    discordRole !== (state.discord_role_id ?? "") ||
    [...perms].sort().join() !== state.permissions.join();

  const save = async () => {
    setBusy(true);
    setError(null);
    const body = {
      slug,
      name,
      priority: Number(priority),
      permissions: perms,
      discord_role_id: discordRole.trim() || null,
    };
    try {
      if (isNew) {
        const created = await apiSend<{ id: string }>("POST", "/api/v1/admin/states", body);
        onSaved(created?.id);
      } else {
        await apiSend("PUT", `/api/v1/admin/states/${state.id}`, body);
        setSaved(true);
        setTimeout(() => setSaved(false), 2000);
        onSaved();
      }
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const remove = async () => {
    if (!state) return;
    const who = state.account_count ? ` Its ${state.account_count} pilot(s) will be re-checked against the other States.` : "";
    if (!window.confirm(`Delete the State "${state.name}"?${who}`)) return;
    setBusy(true);
    try {
      await apiSend("DELETE", `/api/v1/admin/states/${state.id}`);
      onSaved();
    } catch (e) {
      setError(errorMessage(e));
      setBusy(false);
    }
  };

  const priorityValid = priority.trim() !== "" && Number.isInteger(Number(priority));

  return (
    <div className="space-y-5">
      <div className="flex items-start justify-between gap-4">
        <div>
          <h2 className="text-lg font-bold text-slate-100">{isNew ? "New State" : state.name}</h2>
          <p className="text-xs text-slate-500">
            {isNew
              ? "Create it, then add the rules that decide who gets it."
              : state.is_default
                ? "The default State: pilots who match no other State get this one. It can't have rules or be deleted."
                : `${state.account_count} pilot${state.account_count === 1 ? "" : "s"} currently in this State.`}
          </p>
        </div>
        {!isNew && !state.is_default && (
          <button onClick={remove} disabled={busy} className={dangerBtn}>
            <Trash2 className="h-3.5 w-3.5" /> Delete
          </button>
        )}
      </div>

      <div className="grid gap-4 sm:grid-cols-[1fr_1fr_120px]">
        <Field label="Name">
          <input
            className={input}
            value={name}
            maxLength={80}
            onChange={(e) => {
              setName(e.target.value);
              if (isNew && !slugTouched) setSlug(toSlug(e.target.value));
            }}
            placeholder="Member"
          />
        </Field>
        <Field label="Slug" hint={isNew ? "Permanent ID used in exports and logs." : undefined}>
          <input
            className={`${input} font-mono-tabular ${isNew ? "" : "cursor-not-allowed opacity-60"}`}
            value={slug}
            readOnly={!isNew}
            maxLength={40}
            onChange={(e) => {
              setSlugTouched(true);
              setSlug(e.target.value);
            }}
            placeholder="member"
          />
        </Field>
        <Field label="Priority">
          <input
            className={`${input} font-mono-tabular`}
            inputMode="numeric"
            value={priority}
            onChange={(e) => setPriority(e.target.value)}
            placeholder="100"
          />
        </Field>
      </div>

      {!isNew && !state.is_default && <RuleEditor state={state} onChanged={() => onSaved()} />}

      <Section title="Discord role" hint="Every linked pilot in this State gets this role on the Discord server.">
        <DiscordRolePicker value={discordRole} onChange={setDiscordRole} />
      </Section>

      <Section title="Permissions" hint="What pilots in this State can do. Superadmins can always do everything.">
        <PermissionPicker all={permissions} selected={perms} onChange={setPerms} />
      </Section>

      <ErrorNote message={error} />
      <div className="flex items-center justify-end gap-3 border-t border-line pt-4">
        {saved && (
          <span className="flex items-center gap-1 text-xs text-ok">
            <Check className="h-3.5 w-3.5" /> Saved
          </span>
        )}
        <button onClick={save} disabled={busy || !dirty || !name.trim() || !priorityValid || (isNew && !slug)} className={primaryBtn}>
          {busy && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
          {isNew ? "Create State" : "Save changes"}
        </button>
      </div>
    </div>
  );
}

const RULE_LABEL: Record<Rule["entity_type"], string> = {
  corporation: "Corporation",
  alliance: "Alliance",
  faction: "Faction warfare",
  standing_min: "Standings",
};

function RuleLogo({ category, id }: { category: string; id: number | null }) {
  if (!id || (category !== "corporation" && category !== "alliance")) {
    return <div className="grid h-9 w-9 shrink-0 place-items-center rounded-lg bg-raised text-slate-500"><ShieldCheck className="h-4 w-4" /></div>;
  }
  return <img src={evePortrait(category === "corporation" ? "corporations" : "alliances", id, 64)} alt="" className="h-9 w-9 shrink-0 rounded-lg" />;
}

function RuleEditor({ state, onChanged }: { state: StateDef; onChanged: () => void }) {
  const [error, setError] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);

  const remove = async (rule: Rule) => {
    setError(null);
    try {
      await apiSend("DELETE", `/api/v1/admin/states/${state.id}/rules/${rule.id}`);
      onChanged();
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  return (
    <Section title="Who gets this State" hint="A pilot qualifies if their main character matches any one rule.">
      {state.rules.length === 0 ? (
        <p className="rounded-lg border border-dashed border-line px-3 py-4 text-center text-xs text-slate-500">
          No rules yet, so nobody gets this State.
        </p>
      ) : (
        <ul className="divide-y divide-line rounded-xl border border-line">
          {state.rules.map((r) => {
            const logoKind =
              r.entity_type === "standing_min" ? (r.entity_id && r.entity_id >= 99000000 && r.entity_id < 100000000 ? "alliance" : "corporation") : r.entity_type;
            const name = r.entity_name ?? `#${r.entity_id}`;
            return (
              <li key={r.id} className="flex items-center gap-3 px-3 py-2.5">
                <RuleLogo category={logoKind} id={r.entity_id} />
                <div className="min-w-0 flex-1">
                  <div className="truncate text-sm text-slate-100">
                    {r.entity_type === "standing_min" ? (
                      <>
                        Standing <strong className="font-mono-tabular">≥ {r.min_standing! > 0 ? "+" : ""}{r.min_standing!.toFixed(1)}</strong> on{" "}
                        <strong>{name}</strong>’s contacts
                      </>
                    ) : (
                      <strong>{name}</strong>
                    )}
                  </div>
                  <div className="text-xs text-slate-500">
                    {RULE_LABEL[r.entity_type]}
                    {r.entity_type === "standing_min" && <ContactSyncNote rule={r} />}
                  </div>
                </div>
                <button onClick={() => remove(r)} className="rounded p-1.5 text-slate-500 hover:bg-red-500/10 hover:text-red-300" aria-label={`Remove rule for ${name}`}>
                  <X className="h-4 w-4" />
                </button>
              </li>
            );
          })}
        </ul>
      )}
      <ErrorNote message={error} />
      {adding ? (
        <AddRule
          stateId={state.id}
          onDone={(ok) => {
            setAdding(false);
            if (ok) onChanged();
          }}
        />
      ) : (
        <button onClick={() => setAdding(true)} className={ghostBtn}>
          <Plus className="h-3.5 w-3.5" /> Add rule
        </button>
      )}
    </Section>
  );
}

function ContactSyncNote({ rule }: { rule: Rule }) {
  if (rule.contacts_error) return <span className="text-warn"> · Contacts not readable: {rule.contacts_error}</span>;
  if (!rule.contacts_synced_at) return <span> · Contact list not read yet (within 5 minutes)</span>;
  return (
    <span>
      {" "}
      · {rule.contacts_count ?? 0} contacts, read {new Date(rule.contacts_synced_at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}
    </span>
  );
}

function AddRule({ stateId, onDone }: { stateId: string; onDone: (ok: boolean) => void }) {
  const [type, setType] = useState<Rule["entity_type"]>("corporation");
  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<LookupHit[] | null>(null);
  const [picked, setPicked] = useState<LookupHit | null>(null);
  const [standing, setStanding] = useState("5");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const wanted = type === "standing_min" ? ["corporation", "alliance"] : [type];
  const visible = hits?.filter((h) => wanted.includes(h.category)) ?? null;

  const search = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    setPicked(null);
    // A number is taken as an ID directly; the server checks what it really is.
    if (/^\d+$/.test(query.trim())) {
      const id = Number(query.trim());
      const category: LookupHit["category"] =
        type === "standing_min" ? (id >= 99000000 && id < 100000000 ? "alliance" : "corporation") : type;
      const hit = { id, name: `#${id}`, category };
      setHits([hit]);
      setPicked(hit);
      return;
    }
    setBusy(true);
    try {
      const list = await apiGet<LookupHit[]>(`/api/v1/admin/lookup?name=${encodeURIComponent(query.trim())}`);
      setHits(list);
      const match = list.filter((h) => wanted.includes(h.category));
      if (match.length === 1) setPicked(match[0]);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const add = async () => {
    if (!picked) return;
    setBusy(true);
    setError(null);
    try {
      await apiSend("POST", `/api/v1/admin/states/${stateId}/rules`, {
        entity_type: type,
        entity_id: picked.id,
        min_standing: type === "standing_min" ? Number(standing) : undefined,
      });
      onDone(true);
    } catch (e) {
      setError(errorMessage(e));
      setBusy(false);
    }
  };

  const standingValid = Number.isFinite(Number(standing)) && Math.abs(Number(standing)) <= 10;

  return (
    <div className="space-y-3 rounded-xl border border-accent/30 bg-canvas/60 p-4">
      <div className="flex flex-wrap gap-1.5">
        {(Object.keys(RULE_LABEL) as Rule["entity_type"][]).map((t) => (
          <button
            key={t}
            onClick={() => {
              setType(t);
              setPicked(null);
            }}
            className={`rounded-full border px-3 py-1 text-xs ${type === t ? "border-accent bg-accent/15 text-accent" : "border-line text-slate-400 hover:text-slate-200"}`}
          >
            {RULE_LABEL[t]}
          </button>
        ))}
      </div>

      <form onSubmit={search} className="flex gap-2">
        <input
          className={input}
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder={
            type === "standing_min"
              ? "Whose contact list? Exact corporation or alliance name"
              : type === "faction"
                ? "Exact faction name, e.g. Caldari State"
                : `Exact ${type} name, or its ID`
          }
          autoFocus
        />
        <button type="submit" disabled={busy || query.trim().length < 3} className={ghostBtn}>
          {busy ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <Search className="h-3.5 w-3.5" />} Find
        </button>
      </form>

      {visible && visible.length === 0 && (
        <p className="text-xs text-slate-500">No {wanted.join(" or ")} has exactly that name. EVE needs the full name, including any trailing dot.</p>
      )}
      {visible && visible.length > 0 && (
        <ul className="flex flex-wrap gap-2">
          {visible.map((h) => (
            <li key={`${h.category}-${h.id}`}>
              <button
                onClick={() => setPicked(h)}
                className={`flex items-center gap-2 rounded-lg border px-2.5 py-1.5 text-sm ${
                  picked?.id === h.id ? "border-accent bg-accent/10 text-slate-100" : "border-line text-slate-300 hover:border-slate-600"
                }`}
              >
                <RuleLogo category={h.category} id={h.id} />
                <span>
                  {h.name}
                  <span className="block text-xs text-slate-500">{h.category}</span>
                </span>
              </button>
            </li>
          ))}
        </ul>
      )}

      {type === "standing_min" && (
        <Field label="Minimum standing" hint="Pilots whose character, corporation or alliance has at least this standing on that contact list.">
          <input className={`${input} font-mono-tabular w-28`} value={standing} onChange={(e) => setStanding(e.target.value)} inputMode="decimal" />
        </Field>
      )}

      <ErrorNote message={error} />
      <div className="flex justify-end gap-2">
        <button onClick={() => onDone(false)} className="rounded-md px-3 py-1.5 text-xs text-slate-300 hover:text-slate-100">
          Cancel
        </button>
        <button onClick={add} disabled={busy || !picked || (type === "standing_min" && !standingValid)} className={primaryBtn}>
          Add rule
        </button>
      </div>
    </div>
  );
}

function PermissionPicker({ all, selected, onChange }: { all: Permission[]; selected: string[]; onChange: (p: string[]) => void }) {
  const toggle = (code: string) => onChange(selected.includes(code) ? selected.filter((c) => c !== code) : [...selected, code]);
  return (
    <div className="grid gap-2 sm:grid-cols-2">
      {all.map((p) => {
        const on = selected.includes(p.code);
        return (
          <label
            key={p.code}
            className={`flex cursor-pointer items-start gap-2.5 rounded-lg border px-3 py-2 transition-colors ${on ? "border-accent/50 bg-accent/[0.07]" : "border-line hover:border-slate-600"}`}
          >
            <input type="checkbox" className="mt-0.5 accent-[var(--nx-accent)]" checked={on} onChange={() => toggle(p.code)} />
            <span className="min-w-0">
              <span className="font-mono-tabular block text-xs font-semibold text-slate-100">{p.code}</span>
              <span className="block text-xs text-slate-400">{p.description}</span>
            </span>
          </label>
        );
      })}
    </div>
  );
}

/* ── Groups ────────────────────────────────────────────────────────────────────── */

const KIND_INFO: Record<GroupDef["kind"], string> = {
  open: "Anyone in an eligible State can join",
  requestable: "Pilots ask to join; a group manager approves",
  hidden: "Not listed; members are added by managers",
  auto: "Sovrel adds and removes members by the group’s rules",
};

function GroupsTab({
  data,
  onChanged,
  initialId,
}: {
  data: Access;
  onChanged: () => void;
  initialId?: string | null;
}) {
  const [selected, setSelected] = useState<string | "new">(() =>
    initialId && data.groups.some((g) => g.id === initialId) ? initialId : (data.groups[0]?.id ?? "new"),
  );
  const current = data.groups.find((g) => g.id === selected);
  useEffect(() => {
    if (selected !== "new" && !current) setSelected(data.groups[0]?.id ?? "new");
  }, [selected, current, data.groups]);

  return (
    <div className="grid gap-5 lg:grid-cols-[280px_1fr]">
      <aside className="space-y-2">
        <p className="px-1 text-xs text-slate-500">Groups add permissions on top of a pilot’s State: SIGs, fleet commanders, directors.</p>
        <ul className="space-y-1.5">
          {data.groups.map((g) => (
            <li key={g.id}>
              <button
                onClick={() => setSelected(g.id)}
                className={`w-full rounded-xl border px-3.5 py-3 text-left transition-colors ${
                  g.id === selected ? "border-accent/60 bg-accent/10" : "border-line bg-surface hover:border-slate-600"
                }`}
              >
                <div className="truncate font-semibold text-slate-100">{g.name}</div>
                <div className="mt-1 flex gap-3 text-xs text-slate-400">
                  <span className="capitalize">{g.kind}</span>
                  <span>
                    {g.member_count} member{g.member_count === 1 ? "" : "s"}
                  </span>
                </div>
              </button>
            </li>
          ))}
        </ul>
        <button
          onClick={() => setSelected("new")}
          className={`flex w-full items-center justify-center gap-1.5 rounded-xl border-2 border-dashed py-3 text-xs font-semibold transition-colors ${
            selected === "new" ? "border-accent text-accent" : "border-line text-slate-400 hover:border-accent hover:text-accent"
          }`}
        >
          <Plus className="h-3.5 w-3.5" /> New Group
        </button>
      </aside>

      <div className="rounded-2xl border border-line bg-surface p-5">
        {selected === "new" ? (
          <GroupEditor
            key="new"
            data={data}
            onSaved={(id) => {
              onChanged();
              if (id) setSelected(id);
            }}
          />
        ) : current ? (
          <GroupEditor key={current.id} group={current} data={data} onSaved={onChanged} />
        ) : null}
      </div>
    </div>
  );
}

function GroupEditor({ group, data, onSaved }: { group?: GroupDef; data: Access; onSaved: (createdId?: string) => void }) {
  const isNew = !group;
  const [name, setName] = useState(group?.name ?? "");
  const [slug, setSlug] = useState(group?.slug ?? "");
  const [slugTouched, setSlugTouched] = useState(false);
  const [description, setDescription] = useState(group?.description ?? "");
  const [kind, setKind] = useState<GroupDef["kind"]>(group?.kind ?? "requestable");
  const [discordRole, setDiscordRole] = useState(group?.discord_role_id ?? "");
  const [states, setStates] = useState<string[]>(group?.eligible_state_ids ?? []);
  const [perms, setPerms] = useState<string[]>(group?.permissions ?? []);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);

  const save = async () => {
    setBusy(true);
    setError(null);
    const body = {
      slug,
      name,
      description,
      kind,
      discord_role_id: discordRole.trim() || null,
      eligible_state_ids: states,
      permissions: perms,
    };
    try {
      if (isNew) {
        const created = await apiSend<{ id: string }>("POST", "/api/v1/admin/groups", body);
        onSaved(created?.id);
      } else {
        await apiSend("PUT", `/api/v1/admin/groups/${group.id}`, body);
        setSaved(true);
        setTimeout(() => setSaved(false), 2000);
        onSaved();
      }
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const remove = async () => {
    if (!group) return;
    const who = group.member_count ? ` Its ${group.member_count} member(s) lose its permissions.` : "";
    if (!window.confirm(`Delete the group "${group.name}"?${who}`)) return;
    setBusy(true);
    try {
      await apiSend("DELETE", `/api/v1/admin/groups/${group.id}`);
      onSaved();
    } catch (e) {
      setError(errorMessage(e));
      setBusy(false);
    }
  };

  const toggleState = (id: string) => setStates((s) => (s.includes(id) ? s.filter((x) => x !== id) : [...s, id]));

  return (
    <div className="space-y-5">
      <div className="flex items-start justify-between gap-4">
        <div>
          <h2 className="flex items-center gap-2 text-lg font-bold text-slate-100">
            <UsersRound className="h-5 w-5 text-accent" /> {isNew ? "New Group" : group.name}
          </h2>
          <p className="text-xs text-slate-500">
            {isNew
              ? "Pilots find it under Groups & SIGs. The permissions apply as soon as they’re in."
              : `${group.member_count} member${group.member_count === 1 ? "" : "s"}.`}
          </p>
        </div>
        {!isNew && (
          <button onClick={remove} disabled={busy} className={dangerBtn}>
            <Trash2 className="h-3.5 w-3.5" /> Delete
          </button>
        )}
      </div>

      <fieldset className="space-y-5">
        <div className="grid gap-4 sm:grid-cols-2">
          <Field label="Name">
            <input
              className={input}
              value={name}
              maxLength={80}
              onChange={(e) => {
                setName(e.target.value);
                if (isNew && !slugTouched) setSlug(toSlug(e.target.value));
              }}
              placeholder="Capital pilots"
            />
          </Field>
          <Field label="Slug">
            <input
              className={`${input} font-mono-tabular ${isNew ? "" : "cursor-not-allowed opacity-60"}`}
              value={slug}
              readOnly={!isNew}
              maxLength={40}
              onChange={(e) => {
                setSlugTouched(true);
                setSlug(e.target.value);
              }}
              placeholder="capital-pilots"
            />
          </Field>
        </div>
        <Field label="Description">
          <textarea className={`${input} min-h-[64px]`} value={description} maxLength={500} onChange={(e) => setDescription(e.target.value)} />
        </Field>

        <Section title="How pilots join">
          <div className="grid gap-2 sm:grid-cols-2 lg:grid-cols-4">
            {(["open", "requestable", "hidden", "auto"] as const).map((k) => (
              <label
                key={k}
                className={`cursor-pointer rounded-lg border px-3 py-2 ${kind === k ? "border-accent/50 bg-accent/[0.07]" : "border-line hover:border-slate-600"}`}
              >
                <input type="radio" name="kind" className="sr-only" checked={kind === k} onChange={() => setKind(k)} />
                <span className="block text-sm font-semibold text-slate-100 capitalize">{k === "auto" ? "automatic" : k}</span>
                <span className="block text-xs text-slate-400">{KIND_INFO[k]}</span>
              </label>
            ))}
          </div>
          <div id="eligible-states">
            <p className="mb-1.5 text-[11px] font-semibold tracking-wider text-slate-400 uppercase">Eligible States</p>
            <div className="flex flex-wrap gap-1.5">
              {data.states.map((s) => (
                <button
                  key={s.id}
                  type="button"
                  onClick={() => toggleState(s.id)}
                  className={`rounded-full border px-3 py-1 text-xs ${
                    states.includes(s.id) ? "border-accent bg-accent/15 text-accent" : "border-line text-slate-400 hover:text-slate-200"
                  }`}
                >
                  {s.name}
                </button>
              ))}
            </div>
            <p className="mt-1 text-xs text-slate-500">{states.length ? "Only pilots in these States can join." : "None picked: nobody can join."}</p>
          </div>
        </Section>

        <Section title="Discord role" hint="Every linked member of this group gets this role on the Discord server.">
          <DiscordRolePicker value={discordRole} onChange={setDiscordRole} />
        </Section>

        <Section title="Permissions" hint="Granted to members in addition to their State’s permissions.">
          <PermissionPicker all={data.permissions} selected={perms} onChange={setPerms} />
        </Section>
      </fieldset>

      <ErrorNote message={error} />
      <div className="flex items-center justify-end gap-3 border-t border-line pt-4">
        {saved && (
          <span className="flex items-center gap-1 text-xs text-ok">
            <Check className="h-3.5 w-3.5" /> Saved
          </span>
        )}
        <button onClick={save} disabled={busy || !name.trim() || (isNew && !slug)} className={primaryBtn}>
          {busy && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
          {isNew ? "Create Group" : "Save changes"}
        </button>
      </div>

      {!isNew && (
        <Section
          title="Rules"
          hint={kind === "auto" ? "Who Sovrel puts in this group." : "Optional: what pilots must pass to join and to stay."}
        >
          {kind !== group.kind && <p className="text-xs text-amber-300">Save the change of how pilots join first.</p>}
          <GroupRules
            key={`${group.id}-${group.kind}`}
            groupId={group.id}
            kind={group.kind}
            groups={data.groups.map((g) => ({ id: g.id, name: g.name }))}
            states={data.states.map((s) => ({ id: s.id, name: s.name }))}
          />
        </Section>
      )}
    </div>
  );
}

/* ── Matrix ────────────────────────────────────────────────────────────────────── */

function Matrix({ data }: { data: Access }) {
  const columns = useMemo(
    () => [
      ...data.states.map((s) => ({ key: s.id, name: s.name, kind: "State" as const, perms: s.permissions })),
      ...data.groups.map((g) => ({ key: g.id, name: g.name, kind: "Group" as const, perms: g.permissions })),
    ],
    [data],
  );
  return (
    <div className="space-y-2">
      <p className="text-xs text-slate-500">Who holds each permission. A pilot has a permission if their State or any of their groups grants it. Edit on the States and Groups tabs.</p>
      <div className="overflow-x-auto rounded-2xl border border-line bg-surface">
        <table className="w-full text-left text-sm">
          <thead>
            <tr className="border-b border-line">
              <th className="sticky left-0 bg-surface px-4 py-3 text-[11px] font-semibold tracking-wider text-slate-500 uppercase">Permission</th>
              {columns.map((c) => (
                <th key={c.key} className="px-3 py-3 text-center whitespace-nowrap">
                  <span className="block text-xs font-semibold text-slate-100">{c.name}</span>
                  <span className={`block text-[10px] tracking-wider uppercase ${c.kind === "State" ? "text-accent" : "text-slate-500"}`}>{c.kind}</span>
                </th>
              ))}
            </tr>
          </thead>
          <tbody className="divide-y divide-line">
            {data.permissions.map((p) => (
              <tr key={p.code} className="hover:bg-raised/60">
                <td className="sticky left-0 bg-surface px-4 py-2.5">
                  <span className="font-mono-tabular block text-xs font-semibold text-slate-100">{p.code}</span>
                  <span className="block text-xs text-slate-500">{p.description}</span>
                </td>
                {columns.map((c) => (
                  <td key={c.key} className="px-3 py-2.5 text-center">
                    {c.perms.includes(p.code) ? (
                      <Check className="mx-auto h-4 w-4 text-accent" aria-label="granted" />
                    ) : (
                      <span className="text-slate-700" aria-label="not granted">
                        ·
                      </span>
                    )}
                  </td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
}

interface StateMember {
  account_id: string;
  character_id: number | null;
  character_name: string | null;
  corporation_name: string | null;
  alliance_name: string | null;
  source: "automatic" | "manual";
  reason: string | null;
  added_by_name: string | null;
  added_at: string | null;
  until: string | null;
}

interface StateMemberPage {
  members: StateMember[];
  total: number;
  page: number;
}

interface StatePilotHit {
  account_id: string;
  character_id: number;
  character_name: string;
  main_name: string;
  corporation_name: string | null;
  state_name: string | null;
}

/** Who is in a State, and a manual override that affiliation re-check will not overwrite. */
function StateMembers({ stateId, stateName }: { stateId: string; stateName: string }) {
  const [pageData, setPageData] = useState<StateMemberPage | null>(null);
  const [query, setQuery] = useState("");
  const [debounced, setDebounced] = useState("");
  const [page, setPage] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [pilotQuery, setPilotQuery] = useState("");
  const [hits, setHits] = useState<StatePilotHit[]>([]);
  const [picked, setPicked] = useState<StatePilotHit | null>(null);
  const [reason, setReason] = useState("");
  const [until, setUntil] = useState("");
  const searchGen = useRef(0);

  useEffect(() => {
    const t = setTimeout(() => {
      const next = query.trim();
      setDebounced((prev) => {
        if (prev !== next) setPage(0);
        return next;
      });
    }, 250);
    return () => clearTimeout(t);
  }, [query]);

  const load = useCallback(() => {
    const params = new URLSearchParams();
    if (debounced) params.set("q", debounced);
    params.set("page", String(page));
    apiGet<StateMemberPage>(`/api/v1/admin/states/${stateId}/members?${params}`)
      .then((d) => {
        setPageData(d);
        setError(null);
      })
      .catch((e) => setError(errorMessage(e)));
  }, [stateId, debounced, page]);
  useEffect(load, [load]);

  useEffect(() => {
    if (picked) return;
    const q = pilotQuery.trim();
    if (q.length < 3) {
      setHits([]);
      return;
    }
    const gen = ++searchGen.current;
    const t = setTimeout(() => {
      apiGet<StatePilotHit[]>(`/api/v1/admin/states/${stateId}/pilots?q=${encodeURIComponent(q)}`)
        .then((rows) => {
          if (searchGen.current === gen) setHits(rows);
        })
        .catch((e) => {
          if (searchGen.current === gen) setError(errorMessage(e));
        });
    }, 300);
    return () => clearTimeout(t);
  }, [pilotQuery, picked, stateId]);

  const force = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!picked) return;
    setBusy("add");
    setError(null);
    try {
      await apiSend("POST", `/api/v1/admin/states/${stateId}/members`, {
        account_id: picked.account_id,
        reason: reason.trim() || null,
        until: until ? new Date(until).toISOString() : null,
      });
      setPicked(null);
      setPilotQuery("");
      setHits([]);
      setReason("");
      setUntil("");
      load();
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(null);
    }
  };

  const clearOverride = async (member: StateMember) => {
    if (!window.confirm(`Clear the manual State for ${member.character_name ?? "this pilot"}? Affiliation decides their State again.`)) return;
    setBusy(member.account_id);
    setError(null);
    try {
      await apiSend("DELETE", `/api/v1/admin/states/${stateId}/members/${member.account_id}`);
      load();
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(null);
    }
  };

  const when = (iso: string | null) =>
    iso
      ? new Date(iso).toLocaleString([], { day: "numeric", month: "short", year: "numeric", hour: "2-digit", minute: "2-digit" })
      : "";

  return (
    <section className="space-y-3 rounded-2xl border border-line bg-surface p-5">
      <div>
        <h2 className="text-sm font-semibold text-slate-100">
          Pilots in {stateName}{" "}
          <span className="font-mono-tabular text-xs text-slate-500">{pageData?.total ?? ""}</span>
        </h2>
        <p className="text-xs text-slate-500">
          Automatic means affiliation put them here. Manual is a forced State. The re-check keeps it until it expires or someone clears it, and ends a non-member override early if the pilot leaves the organisation. An override that forces a member State stays and is flagged.
        </p>
      </div>
      {error && <p className="rounded-md border border-red-500/30 bg-red-500/10 px-3 py-2 text-xs text-red-200">{error}</p>}
      <form onSubmit={force} className="space-y-2">
        <div className="flex gap-2">
          <input
            className={input}
            value={pilotQuery}
            onChange={(e) => {
              setPilotQuery(e.target.value);
              setPicked(null);
            }}
            placeholder="Search pilots to force this State (3 or more characters)"
            autoComplete="off"
            spellCheck={false}
            aria-label="Search pilots to force this State"
          />
          <button type="submit" className={ghostBtn} disabled={!picked || busy !== null}>
            {busy === "add" ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <UserPlus className="h-3.5 w-3.5" />} Force
          </button>
        </div>
        {hits.length > 0 && !picked && (
          <ul className="max-h-48 overflow-y-auto rounded-lg border border-line">
            {hits.map((hit) => (
              <li key={`${hit.account_id}-${hit.character_id}`}>
                <button
                  type="button"
                  className="block w-full px-3 py-2 text-left text-sm text-slate-200 hover:bg-slate-800"
                  onClick={() => {
                    setPicked(hit);
                    setHits([]);
                    setPilotQuery(hit.character_name);
                  }}
                >
                  {hit.character_name}
                  <span className="mt-0.5 block text-xs text-slate-500">
                    main {hit.main_name} · {hit.corporation_name ?? "—"} · {hit.state_name ?? "No State"}
                  </span>
                </button>
              </li>
            ))}
          </ul>
        )}
        {picked && (
          <div className="grid gap-2 sm:grid-cols-2">
            <input className={input} value={reason} onChange={(e) => setReason(e.target.value)} maxLength={500} placeholder="Reason (optional)" />
            <input className={input} type="datetime-local" value={until} onChange={(e) => setUntil(e.target.value)} aria-label="Override expiry" />
          </div>
        )}
      </form>
      <ListSearch value={query} onChange={setQuery} placeholder="Find a pilot by character name" className="w-full" />
      {!pageData ? (
        <p className="text-xs text-slate-500">Loading…</p>
      ) : pageData.total === 0 && !debounced ? (
        <p className="text-xs text-slate-500">Nobody is in this State.</p>
      ) : pageData.members.length === 0 ? (
        <p className="text-xs text-slate-500">No pilots match.</p>
      ) : (
        <ul className="divide-y divide-line rounded-xl border border-line">
          {pageData.members.map((m) => (
            <li key={m.account_id} className="flex items-start gap-3 px-3 py-2.5">
              <div className="min-w-0 flex-1">
                <div className="truncate text-sm font-semibold text-slate-100">{m.character_name ?? "Unknown pilot"}</div>
                <div className="text-xs text-slate-500">
                  {m.corporation_name ?? "—"}
                  {m.alliance_name ? ` · ${m.alliance_name}` : ""}
                </div>
                <div className="text-xs text-slate-500">
                  {m.source === "manual"
                    ? `Manual${m.added_by_name ? ` by ${m.added_by_name}` : ""}${m.added_at ? ` · ${when(m.added_at)}` : ""}${m.until ? ` · until ${when(m.until)}` : ""}${m.reason ? ` · ${m.reason}` : ""}`
                    : "Automatic, by affiliation"}
                </div>
              </div>
              {m.source === "manual" && (
                <button type="button" className={dangerBtn} disabled={busy !== null} onClick={() => void clearOverride(m)}>
                  {busy === m.account_id ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <X className="h-3.5 w-3.5" />} Clear
                </button>
              )}
            </li>
          ))}
        </ul>
      )}
      {pageData && (
        <Pager
          page={pageData.page}
          pages={Math.max(1, Math.ceil(pageData.total / PAGE_SIZE))}
          total={pageData.total}
          setPage={setPage}
        />
      )}
    </section>
  );
}
