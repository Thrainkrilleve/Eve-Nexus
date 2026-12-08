// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useEffect, useMemo, useState } from "react";
import { Bell, Building2, Pencil, Plus, Send, Trash2, X } from "lucide-react";
import { apiGet, apiSend, errorMessage } from "../lib/api";
import { Loading, Note, card, input, td, th } from "./Account";
import { useT, type I18n, type MessageKey } from "../i18n";
import { countdown, eveTime, formatNumber } from "../i18n/format";

/** Mirrors crates/core-api/src/timers.rs. */
interface Timer {
  id: string;
  unit_id: string;
  unit_name: string;
  unit_kind: UnitKind;
  kind: string;
  side: Side;
  system_id: number;
  system_name: string | null;
  region_name: string | null;
  security: number | null;
  structure_type: string | null;
  structure_name: string | null;
  owner: string | null;
  notes: string;
  ends_at: string;
  source: "manual" | "structures" | "notifications";
  created_by_name: string | null;
  created_at: string;
  reminded_at: string | null;
  remind_error: string | null;
  can_edit: boolean;
}
type UnitKind = "coalition" | "alliance" | "corporation";
type Side = "friendly" | "hostile" | "third_party";
interface Unit {
  id: string;
  kind: UnitKind;
  name: string;
  parent_id: string | null;
  webhook_set: boolean;
  /** The webhook's settings, for leaders only. */
  ping: string | null;
  ping_new: boolean | null;
  announce_new: boolean | null;
  remind_minutes: number[] | null;
  can_post: boolean;
  leads: boolean;
}
interface Board {
  timers: Timer[];
  units: Unit[];
  now: string;
}
interface SystemHit {
  id: number;
  name: string;
  region: string | null;
  security: number;
}

const KINDS = ["armor", "hull", "reinforced", "anchoring", "unanchoring", "sov", "moon", "other"] as const;
/** The kind's name in the pilot's language; a kind this build doesn't know shows as sent. */
const kindLabel = (t: I18n["t"], k: string) => ((KINDS as readonly string[]).includes(k) ? t(`timers.kind.${k}` as MessageKey) : k);
/** Mirrors timers::STEPS: minutes before the timer comes out. */
const STEPS = [1440, 360, 180, 60, 30, 15, 5];
/** "24 h", "30 min": a reminder step in the pilot's language. */
const stepLabel = (min: number) =>
  min >= 60
    ? formatNumber(min / 60, { style: "unit", unit: "hour", unitDisplay: "short" })
    : formatNumber(min, { style: "unit", unit: "minute", unitDisplay: "short" });
/** Where a timer that wasn't typed in came from; empty for manual ones. */
const sourceLabel = (t: I18n["t"], source: Timer["source"]) =>
  source === "structures" ? t("timers.fromStructures") : source === "notifications" ? t("timers.fromNotifications") : "";
const SIDES: { value: Side; tone: string }[] = [
  { value: "friendly", tone: "border-amber-500/40 bg-amber-500/10 text-amber-200" },
  { value: "hostile", tone: "border-red-500/40 bg-red-500/10 text-red-200" },
  { value: "third_party", tone: "border-sky-500/40 bg-sky-500/10 text-sky-200" },
];
const sideKey = (s: Side) => `timers.side.${s}` as const;
const sideOf = (s: Side) => SIDES.find((x) => x.value === s) ?? SIDES[2];
const STRUCTURE_TYPES = [
  "Astrahus",
  "Fortizar",
  "Keepstar",
  "Raitaru",
  "Azbel",
  "Sotiyo",
  "Athanor",
  "Tatara",
  "Metenox Moon Drill",
  "Ansiblex Jump Bridge",
  "Pharolux Cyno Beacon",
  "Tenebrex Cyno Jammer",
  "Orbital Skyhook",
  "Sovereignty Hub",
  "Mercenary Den",
  "Control Tower",
  "Customs Office",
];

/**
 * Reads "1d 4h 30m" (time left, as EVE shows a reinforcement) or "2026.12.10 14:30" / "2026-12-10 14:30"
 * (EVE time). Returns null when it is neither.
 */
function parseWhen(text: string, now: Date): Date | null {
  const t = text.trim();
  if (!t) return null;
  const rel = /^(?:(\d+)\s*d(?:ays?)?)?\s*(?:(\d+)\s*h(?:ours?)?)?\s*(?:(\d+)\s*m(?:in(?:utes?)?)?)?\s*(?:(\d+)\s*s(?:ec(?:onds?)?)?)?$/i.exec(t);
  if (rel && rel.slice(1).some(Boolean)) {
    const [d, h, m, s] = rel.slice(1).map((v) => Number(v ?? 0));
    return new Date(now.getTime() + (((d * 24 + h) * 60 + m) * 60 + s) * 1000);
  }
  const abs = /^(\d{4})[-./](\d{1,2})[-./](\d{1,2})[ T]+(\d{1,2}):(\d{2})(?::(\d{2}))?$/.exec(t);
  if (abs) {
    const [y, mo, d, h, mi, s] = abs.slice(1).map((v) => Number(v ?? 0));
    const date = new Date(Date.UTC(y, mo - 1, d, h, mi, s));
    return isNaN(date.getTime()) ? null : date;
  }
  return null;
}

function SecStatus({ sec }: { sec: number | null }) {
  if (sec == null) return null;
  const r = Math.round(sec * 10) / 10;
  const tone = r >= 0.5 ? "text-emerald-300" : r > 0 ? "text-amber-300" : "text-red-300";
  return <span className={`font-mono-tabular text-[11px] ${tone}`}>{r.toFixed(1)}</span>;
}

type PingRole = { id: string; name: string; color: number; mentionable: boolean };
type RoleList = { enabled: boolean; roles: PingRole[]; error: string | null };

export function Timers() {
  const { t } = useT();
  const [data, setData] = useState<Board | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [reload, setReload] = useState(0);
  const [tab, setTab] = useState<"upcoming" | "past">("upcoming");
  const [editing, setEditing] = useState<Timer | "new" | null>(null);
  const [now, setNow] = useState(() => Date.now());

  useEffect(() => {
    let live = true;
    apiGet<Board>("/api/v1/timers")
      .then((d) => live && setData(d))
      .catch((e) => live && setError(errorMessage(e)));
    return () => {
      live = false;
    };
  }, [reload]);
  // Countdowns tick; the board itself reloads every minute for timers others add.
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), 15000);
    const r = setInterval(() => setReload((n) => n + 1), 60000);
    return () => {
      clearInterval(t);
      clearInterval(r);
    };
  }, []);
  const refresh = () => setReload((n) => n + 1);

  const [upcoming, past] = useMemo(() => {
    const all = data?.timers ?? [];
    return [all.filter((x) => new Date(x.ends_at).getTime() > now), all.filter((x) => new Date(x.ends_at).getTime() <= now).reverse()];
  }, [data, now]);

  const remove = async (timer: Timer) => {
    if (!confirm(t("timers.confirmDelete", { kind: kindLabel(t, timer.kind), system: timer.system_name ?? t("timers.thisSystem") }))) return;
    try {
      await apiSend("DELETE", `/api/v1/timers/${timer.id}`);
      refresh();
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  if (error && !data) return <div className="mx-auto max-w-3xl rounded-2xl border border-line bg-surface p-6 text-sm text-slate-300">{error}</div>;

  const postable = data?.units.filter((u) => u.can_post) ?? [];
  const led = data?.units.filter((u) => u.leads) ?? [];
  const leadsAny = led.length > 0;
  // The Discord server's roles for the ping picker, read through Sovrel's bot.
  const [roles, setRoles] = useState<RoleList | null>(null);
  useEffect(() => {
    if (!leadsAny) return;
    let live = true;
    apiGet<RoleList>("/api/v1/timers/discord-roles")
      .then((r) => live && setRoles(r))
      .catch((e) => live && setRoles({ enabled: true, roles: [], error: errorMessage(e) }));
    return () => {
      live = false;
    };
  }, [leadsAny]);
  const shown = tab === "upcoming" ? upcoming : past;

  return (
    <div className="nx-quick mx-auto max-w-7xl space-y-5">
      <header className="flex flex-wrap items-center gap-3">
        <div className="flex-1">
          <h1 className="text-xl font-bold text-slate-100">{t("timers.title")}</h1>
          <p className="text-xs text-slate-400">{t("timers.intro")}</p>
        </div>
        {postable.length > 0 && (
          <button onClick={() => setEditing("new")} className="inline-flex items-center gap-1.5 rounded-full bg-accent px-4 py-2 text-sm font-semibold text-slate-950 hover:brightness-110">
            <Plus className="h-4 w-4" /> {t("timers.add")}
          </button>
        )}
      </header>

      {error && <p className="rounded-xl border border-red-500/30 bg-red-500/10 px-4 py-2 text-sm text-red-200">{error}</p>}

      {!data ? (
        <Loading />
      ) : (
        <>
          <section className={card}>
            <div className="mb-3 flex items-center gap-1">
              {(
                [
                  ["upcoming", t("timers.tab.upcoming", { count: upcoming.length })],
                  ["past", t("timers.tab.past", { count: past.length })],
                ] as const
              ).map(([v, label]) => (
                <button
                  key={v}
                  onClick={() => setTab(v)}
                  className={`rounded-full px-3 py-1 text-xs ${tab === v ? "bg-slate-700/60 text-slate-100" : "text-slate-400 hover:text-slate-200"}`}
                >
                  {label}
                </button>
              ))}
            </div>
            {shown.length === 0 ? (
              <p className="py-8 text-center text-xs text-slate-500">
                {tab === "upcoming"
                  ? postable.length
                    ? t("timers.empty.upcomingPoster")
                    : t("timers.empty.upcoming")
                  : t("timers.empty.past")}
              </p>
            ) : (
              <div className="overflow-x-auto">
                <table className="w-full text-sm">
                  <thead>
                    <tr>
                      <th className={th}>{t("timers.col.comesOut")}</th>
                      <th className={th}>{t("timers.col.timer")}</th>
                      <th className={th}>{t("timers.col.system")}</th>
                      <th className={th}>{t("timers.col.structure")}</th>
                      <th className={th}>{t("timers.col.owner")}</th>
                      <th className={th}>{t("timers.col.postedFor")}</th>
                      <th className={th}>{t("timers.col.notes")}</th>
                      <th className={th} />
                    </tr>
                  </thead>
                  <tbody>
                    {shown.map((row) => {
                      const ends = new Date(row.ends_at);
                      const ms = ends.getTime() - now;
                      const soon = ms > 0 && ms <= 3600000;
                      const side = sideOf(row.side);
                      return (
                        <tr key={row.id} className={`border-t border-line/60 ${tab === "past" ? "opacity-60" : ""}`}>
                          <td className={`${td} whitespace-nowrap`}>
                            <div className="font-mono-tabular text-slate-100">{eveTime(ends)}</div>
                            <div className={`text-[11px] ${soon ? "font-semibold text-red-300" : "text-slate-500"}`}>{countdown(ms)}</div>
                          </td>
                          <td className={td}>
                            <div className="text-slate-200">{kindLabel(t, row.kind)}</div>
                            <span className={`mt-0.5 inline-block rounded-full border px-2 py-px text-[10px] ${side.tone}`}>{t(sideKey(side.value))}</span>
                          </td>
                          <td className={td}>
                            <div className="flex items-baseline gap-1.5 text-slate-200">
                              {row.system_name ?? t("timers.systemId", { id: row.system_id })} <SecStatus sec={row.security} />
                            </div>
                            <div className="text-[11px] text-slate-500">{row.region_name}</div>
                          </td>
                          <td className={td}>
                            <div className="flex items-center gap-1.5 text-slate-200">
                              {row.source !== "manual" && <Building2 className="h-3.5 w-3.5 shrink-0 text-slate-500" aria-label={sourceLabel(t, row.source)} />}
                              {row.structure_name ?? row.structure_type ?? "—"}
                            </div>
                            {row.structure_name && row.structure_type && <div className="text-[11px] text-slate-500">{row.structure_type}</div>}
                          </td>
                          <td className={`${td} text-slate-300`}>{row.owner ?? "—"}</td>
                          <td className={`${td} text-slate-400`}>
                            {row.unit_name}
                            <div className="text-[11px] text-slate-500">{row.source !== "manual" ? sourceLabel(t, row.source) : row.created_by_name ? t("timers.by", { name: row.created_by_name }) : ""}</div>
                          </td>
                          <td className={`${td} max-w-xs text-slate-300`}>
                            <span className="line-clamp-2 whitespace-pre-line" title={row.notes}>
                              {row.notes || "—"}
                            </span>
                          </td>
                          <td className={`${td} whitespace-nowrap text-right`}>
                            {row.reminded_at && (
                              <Bell
                                className={`mr-1 inline h-3.5 w-3.5 ${row.remind_error ? "text-red-300" : "text-emerald-300"}`}
                                aria-label={row.remind_error ? t("timers.reminderFailed", { error: row.remind_error }) : t("timers.reminderHandled")}
                              >
                                <title>{row.remind_error ? t("timers.reminderFailed", { error: row.remind_error }) : t("timers.reminderHandled")}</title>
                              </Bell>
                            )}
                            {row.can_edit && tab === "upcoming" && (
                              <>
                                <button onClick={() => setEditing(row)} className="rounded p-1 text-slate-500 hover:text-slate-200" aria-label={t("common.edit")}>
                                  <Pencil className="h-3.5 w-3.5" />
                                </button>
                                {row.source === "manual" && (
                                  <button onClick={() => void remove(row)} className="rounded p-1 text-slate-500 hover:text-red-300" aria-label={t("common.delete")}>
                                    <Trash2 className="h-3.5 w-3.5" />
                                  </button>
                                )}
                              </>
                            )}
                          </td>
                        </tr>
                      );
                    })}
                  </tbody>
                </table>
              </div>
            )}
          </section>

          {data.units.length === 0 && data.timers.length === 0 && (
            <Note>{t("timers.noUnits")}</Note>
          )}

          {led.length > 0 && (
            <section className={card}>
              <h2 className="text-sm font-semibold text-slate-100">{t("timers.discord.title")}</h2>
              <p className="mb-3 mt-1 text-xs text-slate-400">{t("timers.discord.intro")}</p>
              <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
                {led.map((u) => (
                  <WebhookCard key={u.id} unit={u} roles={roles} onChanged={refresh} />
                ))}
              </div>
            </section>
          )}
        </>
      )}

      {editing && data && (
        <TimerDialog
          timer={editing === "new" ? null : editing}
          units={postable}
          onClose={() => setEditing(null)}
          onSaved={() => {
            setEditing(null);
            refresh();
          }}
        />
      )}
    </div>
  );
}

function WebhookCard({ unit: u, roles, onChanged }: { unit: Unit; roles: RoleList | null; onChanged: () => void }) {
  const { t } = useT();
  const [open, setOpen] = useState(false);
  const [url, setUrl] = useState("");
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ ok: boolean; text: string } | null>(null);
  const hook = `/api/v1/timers/webhooks/${u.id}`;
  const run = async (f: () => Promise<string>) => {
    setBusy(true);
    setMessage(null);
    try {
      setMessage({ ok: true, text: await f() });
    } catch (e) {
      setMessage({ ok: false, text: errorMessage(e) });
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="rounded-xl border border-line p-3">
      <div className="flex items-center gap-2">
        <span className="flex-1 truncate text-sm text-slate-100">
          {u.name} <span className="text-[11px] text-slate-500">{t(`unit.${u.kind}`)}</span>
        </span>
        {u.webhook_set && <Bell className="h-3.5 w-3.5 text-emerald-300" aria-label={t("timers.discord.on")} />}
        <button onClick={() => setOpen((v) => !v)} className="rounded-full border border-line px-2.5 py-0.5 text-[11px] text-slate-300 hover:text-slate-100">
          {u.webhook_set ? t("common.change") : t("timers.discord.add")}
        </button>
      </div>
      {open && (
        <div className="mt-2 space-y-2">
          <input
            className={`${input} w-full`}
            type="url"
            placeholder={u.webhook_set ? t("timers.discord.replace") : "https://discord.com/api/webhooks/…"}
            value={url}
            onChange={(e) => setUrl(e.target.value)}
            autoComplete="off"
            spellCheck={false}
          />
          <div className="flex flex-wrap gap-2">
            <button
              disabled={busy || !url.trim()}
              onClick={() =>
                void run(async () => {
                  await apiSend("PUT", hook, { url: url.trim() });
                  setUrl("");
                  onChanged();
                  return t("timers.discord.saved");
                })
              }
              className="rounded-full bg-accent px-3 py-1 text-xs font-semibold text-slate-950 hover:brightness-110 disabled:opacity-40"
            >
              {t("common.save")}
            </button>
            {u.webhook_set && (
              <>
                <button
                  disabled={busy}
                  onClick={() =>
                    void run(async () => {
                      await apiSend("POST", `${hook}/test`);
                      return t("timers.discord.testSent");
                    })
                  }
                  className="inline-flex items-center gap-1 rounded-full border border-line px-3 py-1 text-xs text-slate-300 hover:text-slate-100 disabled:opacity-40"
                >
                  <Send className="h-3 w-3" /> {t("timers.discord.test")}
                </button>
                <button
                  disabled={busy}
                  onClick={() =>
                    void run(async () => {
                      await apiSend("PUT", hook, { url: null });
                      onChanged();
                      return t("timers.discord.off");
                    })
                  }
                  className="rounded-full px-3 py-1 text-xs text-slate-500 hover:text-red-300 disabled:opacity-40"
                >
                  {t("common.remove")}
                </button>
              </>
            )}
          </div>
          {message && <p className={`text-[11px] ${message.ok ? "text-emerald-300" : "text-red-300"}`}>{message.text}</p>}
        </div>
      )}
      {u.webhook_set && <WebhookSettings unit={u} roles={roles} onChanged={onChanged} />}
    </div>
  );
}

function WebhookSettings({ unit: u, roles, onChanged }: { unit: Unit; roles: RoleList | null; onChanged: () => void }) {
  const { t } = useT();
  const initialPing = u.ping ?? "none";
  const [steps, setSteps] = useState<number[]>(u.remind_minutes ?? [60]);
  const [announce, setAnnounce] = useState(u.announce_new ?? true);
  const [pingKind, setPingKind] = useState(initialPing.startsWith("role:") ? "role" : initialPing);
  const [role, setRole] = useState(initialPing.startsWith("role:") ? initialPing.slice(5) : "");
  const [pingNew, setPingNew] = useState(u.ping_new ?? false);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ ok: boolean; text: string } | null>(null);
  // Pick from the server's roles when the bot can read them; otherwise type the ID.
  const picker = roles?.enabled && roles.roles.length > 0 ? roles.roles : null;
  const toggle = (m: number) => setSteps((s) => (s.includes(m) ? s.filter((x) => x !== m) : [...s, m]));
  const save = async () => {
    setBusy(true);
    setMessage(null);
    try {
      await apiSend("PUT", `/api/v1/timers/webhooks/${u.id}/settings`, {
        ping: pingKind === "role" ? `role:${role.trim()}` : pingKind,
        ping_new: pingNew,
        announce_new: announce,
        remind_minutes: steps,
      });
      setMessage({ ok: true, text: t("timers.settings.saved") });
      onChanged();
    } catch (e) {
      setMessage({ ok: false, text: errorMessage(e) });
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="mt-3 space-y-2.5 border-t border-line pt-3 text-xs text-slate-300">
      <label className="flex items-center gap-2">
        <input type="checkbox" checked={announce} onChange={(e) => setAnnounce(e.target.checked)} />
        {t("timers.settings.announce")}
      </label>
      <div>
        <div className="mb-1 text-[11px] text-slate-500">{t("timers.settings.steps")}</div>
        <div className="flex flex-wrap gap-1.5">
          {STEPS.map((m) => (
            <button
              key={m}
              type="button"
              onClick={() => toggle(m)}
              aria-pressed={steps.includes(m)}
              className={`rounded-full border px-2 py-0.5 text-[11px] ${steps.includes(m) ? "border-accent/60 bg-accent/15 text-slate-100" : "border-line text-slate-500 hover:text-slate-300"}`}
            >
              {stepLabel(m)}
            </button>
          ))}
        </div>
      </div>
      <div className="flex flex-wrap items-center gap-2">
        <span className="text-[11px] text-slate-500">{t("timers.settings.ping")}</span>
        <select className={input} value={pingKind} onChange={(e) => setPingKind(e.target.value)} aria-label={t("timers.settings.ping")}>
          <option value="none">{t("timers.settings.noPing")}</option>
          <option value="here">@here</option>
          <option value="everyone">@everyone</option>
          <option value="role">{t("timers.settings.aRole")}</option>
        </select>
        {pingKind === "role" &&
          (picker ? (
            <select className={`${input} w-44`} value={role} onChange={(e) => setRole(e.target.value)} aria-label={t("timers.settings.role")}>
              <option value="">{t("timers.settings.pickRole")}</option>
              {role && !picker.some((r) => r.id === role) && <option value={role}>{t("timers.settings.roleGone", { id: role })}</option>}
              {picker.map((r) => (
                <option key={r.id} value={r.id}>
                  @{r.name}
                </option>
              ))}
            </select>
          ) : (
            <input className={`${input} w-44`} value={role} onChange={(e) => setRole(e.target.value)} placeholder={t("timers.settings.roleId")} inputMode="numeric" spellCheck={false} aria-label={t("timers.settings.roleIdLabel")} />
          ))}
      </div>
      {pingKind === "role" && <RoleHint roles={roles} role={role} />}
      {pingKind !== "none" && (
        <label className="flex items-center gap-2">
          <input type="checkbox" checked={pingNew} onChange={(e) => setPingNew(e.target.checked)} />
          {t("timers.settings.pingNew")}
        </label>
      )}
      <div className="flex items-center gap-2">
        <button
          disabled={busy || steps.length === 0 || (pingKind === "role" && !role.trim())}
          onClick={() => void save()}
          className="rounded-full border border-line px-3 py-1 text-xs text-slate-200 hover:text-slate-50 disabled:opacity-40"
        >
          {t("timers.settings.save")}
        </button>
        {message && <span className={`text-[11px] ${message.ok ? "text-emerald-300" : "text-red-300"}`}>{message.text}</span>}
      </div>
    </div>
  );
}

function RoleHint({ roles, role }: { roles: RoleList | null; role: string }) {
  const { t } = useT();
  const hint = "text-[11px] text-slate-500";
  if (!roles) return <p className={hint}>{t("timers.roles.reading")}</p>;
  if (!roles.enabled) return <p className={hint}>{t("timers.roles.noDiscord")}</p>;
  if (roles.error || roles.roles.length === 0)
    return <p className={hint}>{roles.error ? t("timers.roles.failedWhy", { error: roles.error }) : t("timers.roles.failed")}</p>;
  const picked = roles.roles.find((r) => r.id === role);
  if (picked && !picked.mentionable) return <p className="text-[11px] text-amber-300">{t("timers.roles.notMentionable", { name: picked.name })}</p>;
  return null;
}

function SystemPicker({ value, onPick }: { value: { id: number; name: string } | null; onPick: (s: { id: number; name: string } | null) => void }) {
  const { t } = useT();
  const [q, setQ] = useState(value?.name ?? "");
  const [hits, setHits] = useState<SystemHit[]>([]);
  const [open, setOpen] = useState(false);
  useEffect(() => {
    const term = q.trim();
    if (!open || term.length < 2) {
      setHits([]);
      return;
    }
    let live = true;
    const t = setTimeout(() => {
      apiGet<SystemHit[]>(`/api/v1/timers/systems?q=${encodeURIComponent(term)}`)
        .then((h) => live && setHits(h))
        .catch(() => live && setHits([]));
    }, 200);
    return () => {
      live = false;
      clearTimeout(t);
    };
  }, [q, open]);
  return (
    <div className="relative">
      <input
        className={`${input} w-full`}
        value={q}
        placeholder={t("timers.dialog.systemPlaceholder")}
        onChange={(e) => {
          setQ(e.target.value);
          setOpen(true);
          if (value) onPick(null);
        }}
        onFocus={() => setOpen(true)}
        onBlur={() => setTimeout(() => setOpen(false), 150)}
        autoComplete="off"
        spellCheck={false}
        aria-label={t("timers.dialog.systemLabel")}
      />
      {open && hits.length > 0 && (
        <ul className="absolute z-10 mt-1 max-h-60 w-full overflow-y-auto rounded-xl border border-line bg-surface py-1 shadow-xl">
          {hits.map((h) => (
            <li key={h.id}>
              <button
                type="button"
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => {
                  onPick({ id: h.id, name: h.name });
                  setQ(h.name);
                  setOpen(false);
                }}
                className="flex w-full items-baseline gap-2 px-3 py-1.5 text-left text-sm text-slate-200 hover:bg-slate-700/40"
              >
                {h.name} <SecStatus sec={h.security} />
                <span className="ml-auto text-[11px] text-slate-500">{h.region}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

function TimerDialog({ timer, units, onClose, onSaved }: { timer: Timer | null; units: Unit[]; onClose: () => void; onSaved: () => void }) {
  const { t } = useT();
  const fromStructures = timer != null && timer.source !== "manual";
  const [unitId, setUnitId] = useState(timer?.unit_id ?? units.find((u) => u.kind === "alliance")?.id ?? units[0]?.id ?? "");
  const [side, setSide] = useState<Side>(timer?.side ?? "hostile");
  const [kind, setKind] = useState(timer?.kind ?? "armor");
  const [system, setSystem] = useState<{ id: number; name: string } | null>(timer ? { id: timer.system_id, name: timer.system_name ?? `#${timer.system_id}` } : null);
  const [structureType, setStructureType] = useState(timer?.structure_type ?? "");
  const [structureName, setStructureName] = useState(timer?.structure_name ?? "");
  const [owner, setOwner] = useState(timer?.owner ?? "");
  const [notes, setNotes] = useState(timer?.notes ?? "");
  const [when, setWhen] = useState(timer ? eveTime(new Date(timer.ends_at)) : "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [tick, setTick] = useState(() => Date.now());
  useEffect(() => {
    const id = setInterval(() => setTick(Date.now()), 15000);
    return () => clearInterval(id);
  }, []);
  const ends = parseWhen(when, new Date(tick));
  // A moved timer's page must be one the viewer can post for; keep its own page listed.
  const choices = timer && !units.some((u) => u.id === timer.unit_id) ? [{ id: timer.unit_id, name: timer.unit_name, kind: timer.unit_kind } as Unit, ...units] : units;

  const save = async () => {
    setError(null);
    if (!fromStructures) {
      if (!system) return setError(t("timers.dialog.pickSystem"));
      if (!ends) return setError(t("timers.dialog.badWhen"));
    }
    setBusy(true);
    try {
      const body = {
        unit_id: unitId,
        kind,
        side,
        system_id: system?.id ?? timer?.system_id,
        structure_type: structureType || null,
        structure_name: structureName || null,
        owner: owner || null,
        notes,
        ends_at: (ends ?? new Date(timer!.ends_at)).toISOString(),
      };
      if (timer) await apiSend("PUT", `/api/v1/timers/${timer.id}`, body);
      else await apiSend("POST", "/api/v1/timers", body);
      onSaved();
    } catch (e) {
      setError(errorMessage(e));
      setBusy(false);
    }
  };

  const label = "mb-1 block text-[11px] font-medium uppercase tracking-wide text-slate-500";
  return (
    <div className="fixed inset-0 z-50 grid place-items-center overflow-y-auto bg-slate-950/80 p-4 backdrop-blur-sm" role="dialog" aria-modal="true" aria-labelledby="timer-title">
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void save();
        }}
        className="nx-rise w-full max-w-xl rounded-2xl border border-line bg-surface text-left"
      >
        <header className="flex items-start gap-3 border-b border-line px-6 py-4">
          <h2 id="timer-title" className="flex-1 text-base font-bold text-slate-100">
            {timer ? t("timers.dialog.edit") : t("timers.dialog.add")}
          </h2>
          <button type="button" onClick={onClose} className="rounded-md p-1 text-slate-500 hover:text-slate-200" aria-label={t("common.close")}>
            <X className="h-4 w-4" />
          </button>
        </header>
        <div className="grid gap-4 px-6 py-5 sm:grid-cols-2">
          {fromStructures && (
            <p className="text-xs text-slate-400 sm:col-span-2">
              {t("timers.dialog.fromGame")}
            </p>
          )}
          <label className="sm:col-span-2">
            <span className={label}>{t("timers.col.postedFor")}</span>
            <select className={`${input} w-full`} value={unitId} onChange={(e) => setUnitId(e.target.value)}>
              {choices.map((u) => (
                <option key={u.id} value={u.id}>
                  {u.name} ({t(`unit.${u.kind}`)})
                </option>
              ))}
            </select>
            <span className="mt-1 block text-[11px] text-slate-500">{t("timers.dialog.postedForHint")}</span>
          </label>
          {!fromStructures && (
            <>
              <fieldset className="sm:col-span-2">
                <legend className={label}>{t("timers.dialog.whose")}</legend>
                <div className="flex flex-wrap gap-2">
                  {SIDES.map((s) => (
                    <button
                      key={s.value}
                      type="button"
                      onClick={() => setSide(s.value)}
                      className={`rounded-full border px-3 py-1 text-xs ${side === s.value ? s.tone : "border-line text-slate-400 hover:text-slate-200"}`}
                      aria-pressed={side === s.value}
                    >
                      {t(sideKey(s.value))}
                    </button>
                  ))}
                </div>
              </fieldset>
              <label>
                <span className={label}>{t("timers.col.timer")}</span>
                <select className={`${input} w-full`} value={kind} onChange={(e) => setKind(e.target.value)}>
                  {KINDS.map((v) => (
                    <option key={v} value={v}>
                      {kindLabel(t, v)}
                    </option>
                  ))}
                </select>
              </label>
              <div>
                <span className={label}>{t("timers.col.system")}</span>
                <SystemPicker value={system} onPick={setSystem} />
              </div>
              <label>
                <span className={label}>{t("timers.dialog.structureType")}</span>
                <input className={`${input} w-full`} list="timer-structure-types" value={structureType} onChange={(e) => setStructureType(e.target.value)} maxLength={100} />
                <datalist id="timer-structure-types">
                  {STRUCTURE_TYPES.map((name) => (
                    <option key={name} value={name} />
                  ))}
                </datalist>
              </label>
              <label>
                <span className={label}>{t("timers.dialog.structureName")}</span>
                <input className={`${input} w-full`} value={structureName} onChange={(e) => setStructureName(e.target.value)} maxLength={100} placeholder={t("common.optional")} />
              </label>
              <label>
                <span className={label}>{t("timers.col.owner")}</span>
                <input className={`${input} w-full`} value={owner} onChange={(e) => setOwner(e.target.value)} maxLength={100} placeholder={t("timers.dialog.ownerPlaceholder")} />
              </label>
              <label>
                <span className={label}>{t("timers.col.comesOut")}</span>
                <input className={`${input} w-full font-mono-tabular`} value={when} onChange={(e) => setWhen(e.target.value)} placeholder={t("timers.dialog.whenPlaceholder")} spellCheck={false} />
                <span className={`mt-1 block text-[11px] ${when && !ends ? "text-amber-300" : "text-slate-500"}`}>
                  {ends
                    ? t("timers.dialog.whenParsed", { time: eveTime(ends), countdown: countdown(ends.getTime() - tick) })
                    : when
                      ? t("timers.dialog.whenInvalid")
                      : t("timers.dialog.whenHint")}
                </span>
              </label>
            </>
          )}
          <label className="sm:col-span-2">
            <span className={label}>{t("timers.col.notes")}</span>
            <textarea className={`${input} min-h-[4.5rem] w-full`} value={notes} onChange={(e) => setNotes(e.target.value)} maxLength={1000} placeholder={t("timers.dialog.notesPlaceholder")} />
          </label>
          {error && <p className="text-sm text-red-300 sm:col-span-2">{error}</p>}
        </div>
        <footer className="flex justify-end gap-2 border-t border-line px-6 py-4">
          <button type="button" onClick={onClose} className="rounded-full px-4 py-2 text-sm text-slate-400 hover:text-slate-200">
            {t("common.cancel")}
          </button>
          <button type="submit" disabled={busy} className="rounded-full bg-accent px-4 py-2 text-sm font-semibold text-slate-950 hover:brightness-110 disabled:opacity-40">
            {timer ? t("common.save") : t("timers.add")}
          </button>
        </footer>
      </form>
    </div>
  );
}
