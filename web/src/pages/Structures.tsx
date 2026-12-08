// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useEffect, useState } from "react";
import { useSearchParams } from "react-router-dom";
import { AlertTriangle, Bell, Building2, CheckCircle2, Send, Unplug, X } from "lucide-react";
import { apiGet, apiSend, errorMessage } from "../lib/api";
import { evePortrait } from "../lib/eveImages";
import { OrgLogo } from "../components/OrgLogo";
import { Loading, Note, ago, card, input, td, th, typeIcon } from "./Account";

/** Mirrors crates/core-api/src/structures.rs. */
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
  notified_at: string | null;
  notify_error: string | null;
  webhook_set: boolean;
}
interface Structure {
  structure_id: number;
  corporation_id: number;
  type_id: number;
  name: string | null;
  system_id: number;
  state: string;
  fuel_expires: string | null;
  state_timer_start: string | null;
  state_timer_end: string | null;
  unanchors_at: string | null;
  reinforce_hour: number | null;
  services: { name: string; state: string }[];
  updated_at: string;
}
interface StructureEvent {
  corporation_id: number;
  notification_id: number;
  kind: string;
  label: string;
  severity: "attack" | "warning" | "info";
  timestamp: string;
  structure_id: number | null;
  system_id: number | null;
  type_id: number | null;
  timer_ends: string | null;
  details: Record<string, string>;
  posted_at: string | null;
  post_error: string | null;
}
interface StructuresView {
  unit: Unit;
  corporations: Corp[];
  structures: Structure[];
  events: StructureEvent[];
  names: Record<string, string>;
  types: Record<string, string>;
  policy_version: string;
}

const CONNECT_ERRORS: Record<string, string> = {
  not_corp: "Only a corporation's structures can be connected.",
  not_leader: "You need to lead that corporation (or a page above it) to connect its structures.",
  wrong_corp: "The character you signed in with isn't in that corporation. Sign in with a character who is.",
  not_granted: "EVE didn't grant permission to read the corporation's structures. Try again and leave every box ticked.",
  not_role: "That character needs the Station Manager or Director role in the corporation. A CEO can connect it too.",
  failed: "Something went wrong while connecting. Try again in a minute.",
};

/** EVE's structure states, in plain words. */
const STATES: Record<string, string> = {
  shield_vulnerable: "Online",
  armor_vulnerable: "Armor timer over: armor vulnerable",
  hull_vulnerable: "Hull timer over: hull vulnerable",
  armor_reinforce: "Reinforced (armor timer)",
  hull_reinforce: "Reinforced (hull timer)",
  anchoring: "Anchoring",
  anchor_vulnerable: "Anchoring: vulnerable",
  onlining_vulnerable: "Onlining: vulnerable",
  deploy_vulnerable: "Deploying: vulnerable",
  fitting_invulnerable: "Fitting",
  unanchored: "Unanchored",
  online_deprecated: "Online",
  unknown: "Unknown",
};
const REINFORCED = ["armor_reinforce", "hull_reinforce", "armor_vulnerable", "hull_vulnerable"];
const reinforced = (s: string) => REINFORCED.includes(s);

/** A timer in EVE time (UTC), which is what pilots plan by. */
const eveTime = (s: string) => `${new Date(s).toISOString().slice(0, 16).replace("T", " ")} EVE`;
function left(s: string): { text: string; hours: number } {
  const mins = Math.round((new Date(s).getTime() - Date.now()) / 60000);
  const hours = mins / 60;
  if (mins <= 0) return { text: "now", hours };
  if (mins < 60) return { text: `${mins} min`, hours };
  if (mins < 48 * 60) return { text: `${Math.floor(mins / 60)} h ${mins % 60} min`, hours };
  return { text: `${Math.floor(mins / 1440)} d ${Math.floor((mins % 1440) / 60)} h`, hours };
}

export function Structures() {
  const [params, setParams] = useSearchParams();
  const [leads, setLeads] = useState<Unit[] | null>(null);
  const [data, setData] = useState<StructuresView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [connecting, setConnecting] = useState<Corp | null>(null);
  const [reload, setReload] = useState(0);
  const unitId = params.get("unit") ?? leads?.[0]?.id ?? null;

  useEffect(() => {
    apiGet<{ leads: Unit[] }>("/api/v1/org")
      .then((o) => {
        const order = { coalition: 0, alliance: 1, corporation: 2 };
        setLeads([...o.leads].sort((a, b) => order[a.kind] - order[b.kind] || a.name.localeCompare(b.name)));
      })
      .catch((e) => setError(errorMessage(e)));
  }, []);

  useEffect(() => {
    if (!unitId) return;
    let live = true;
    apiGet<StructuresView>(`/api/v1/leadership/units/${unitId}/structures`)
      .then((d) => live && setData(d))
      .catch((e) => live && setError(errorMessage(e)));
    return () => {
      live = false;
    };
  }, [unitId, reload]);

  const refresh = () => setReload((n) => n + 1);
  const disconnect = async (c: Corp) => {
    if (!confirm(`Stop reading ${c.name}'s structures? Sovrel deletes the structures, notifications and webhook it stored for it.`)) return;
    try {
      await apiSend("DELETE", `/api/v1/leadership/units/${c.unit_id}/structures`);
      refresh();
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  if (error) return <div className="mx-auto max-w-3xl rounded-2xl border border-line bg-surface p-6 text-sm text-slate-300">{error}</div>;
  if (leads && leads.length === 0)
    return (
      <div className="mx-auto max-w-3xl rounded-2xl border border-line bg-surface p-6 text-sm text-slate-300">
        You don't lead any page. CEOs, directors and leadership groups set on Admin → Organisation see their corporation structures here.
      </div>
    );

  const notice = params.get("connected") ? "connected" : params.get("structures_error");
  const system = (id: number | null) => (id == null ? "—" : (data?.names[id] ?? `System #${id}`));
  const typeName = (id: number | null) => (id == null ? "" : (data?.types[id] ?? `Type #${id}`));
  const corpName = (id: number) => data?.corporations.find((c) => c.corporation_id === id)?.name ?? `#${id}`;
  const structureName = (id: number | null) => data?.structures.find((s) => s.structure_id === id)?.name ?? null;
  const connected = data?.corporations.filter((c) => c.character_id != null) ?? [];

  return (
    <div className="nx-quick mx-auto max-w-7xl space-y-5">
      <header className="flex flex-wrap items-center gap-3">
        {data && <OrgLogo unit={data.unit} />}
        <div className="flex-1">
          <h1 className="text-xl font-bold text-slate-100">Structures</h1>
          <p className="text-xs text-slate-400">Fuel, timers and attacks for the connected corporations' Upwell structures. Times are EVE time.</p>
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
            {notice === "connected"
              ? "Structures connected. Sovrel reads them within a few minutes, then every hour, and checks for attacks every 10 minutes. Add a Discord webhook to get alerts."
              : (CONNECT_ERRORS[notice] ?? CONNECT_ERRORS.failed)}
          </span>
          <button
            onClick={() => {
              const next = new URLSearchParams(params);
              next.delete("connected");
              next.delete("structures_error");
              setParams(next);
            }}
            className="text-current/70 hover:text-current"
            aria-label="Dismiss"
          >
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
            {data.corporations.map((c) => (
              <CorpCard key={c.corporation_id} corp={c} onConnect={() => setConnecting(c)} onDisconnect={() => void disconnect(c)} onChanged={refresh} />
            ))}
          </section>

          {connected.length === 0 ? (
            <Note>
              No corporation is connected yet. A director or station manager clicks <strong>Connect structures</strong> and signs in with EVE once.
            </Note>
          ) : (
            <>
              <section className={card}>
                <h2 className="mb-2 text-sm font-semibold text-slate-100">Structures ({data.structures.length})</h2>
                <div className="overflow-x-auto">
                  <table className="w-full text-sm">
                    <thead>
                      <tr>
                        <th className={th}>Structure</th>
                        <th className={th}>System</th>
                        <th className={th}>State</th>
                        <th className={th}>Timer</th>
                        <th className={th}>Fuel left</th>
                        <th className={th}>Services</th>
                        {connected.length > 1 && <th className={th}>Corporation</th>}
                      </tr>
                    </thead>
                    <tbody>
                      {data.structures.map((s) => {
                        const fuel = s.fuel_expires ? left(s.fuel_expires) : null;
                        const online = s.services.filter((v) => v.state === "online").length;
                        return (
                          <tr key={s.structure_id} className="border-t border-line/60">
                            <td className={td}>
                              <div className="flex items-center gap-2">
                                <img src={typeIcon(s.type_id)} alt="" className="h-6 w-6 rounded" />
                                <div>
                                  <div className="text-slate-100">{s.name ?? typeName(s.type_id)}</div>
                                  <div className="text-[11px] text-slate-500">{typeName(s.type_id)}</div>
                                </div>
                              </div>
                            </td>
                            <td className={`${td} text-slate-300`}>{system(s.system_id)}</td>
                            <td className={`${td} ${reinforced(s.state) ? "text-red-300" : "text-slate-300"}`}>{STATES[s.state] ?? s.state}</td>
                            <td className={`${td} text-slate-300`}>
                              {s.state_timer_end ? (
                                <>
                                  {eveTime(s.state_timer_end)}
                                  <div className="text-[11px] text-slate-500">in {left(s.state_timer_end).text}</div>
                                </>
                              ) : s.unanchors_at ? (
                                <>Unanchors {eveTime(s.unanchors_at)}</>
                              ) : s.reinforce_hour != null ? (
                                <span className="text-slate-500">Reinforces at {String(s.reinforce_hour).padStart(2, "0")}:00</span>
                              ) : (
                                "—"
                              )}
                            </td>
                            <td className={`${td} font-mono-tabular ${!fuel ? "text-red-300" : fuel.hours <= 24 ? "text-red-300" : fuel.hours <= 168 ? "text-amber-300" : "text-slate-300"}`}>
                              {fuel ? fuel.text : "No fuel (low power)"}
                            </td>
                            <td className={`${td} text-slate-300`} title={s.services.map((v) => `${v.name}: ${v.state}`).join("\n")}>
                              {s.services.length ? `${online}/${s.services.length} online` : "—"}
                            </td>
                            {connected.length > 1 && <td className={`${td} text-slate-400`}>{corpName(s.corporation_id)}</td>}
                          </tr>
                        );
                      })}
                    </tbody>
                  </table>
                  {data.structures.length === 0 && <p className="py-6 text-center text-xs text-slate-500">No structures read yet.</p>}
                </div>
              </section>

              <section className={card}>
                <h2 className="mb-2 text-sm font-semibold text-slate-100">Recent notifications</h2>
                {data.events.length === 0 ? (
                  <p className="py-4 text-center text-xs text-slate-500">No structure notifications in the last 90 days.</p>
                ) : (
                  <ul className="divide-y divide-line/60">
                    {data.events.map((e) => {
                      const who = [e.details.corpName, e.details.allianceName].filter(Boolean).join(" / ");
                      return (
                        <li key={`${e.corporation_id}-${e.notification_id}`} className="flex flex-wrap items-baseline gap-x-3 gap-y-0.5 py-2 text-sm">
                          <span className={`font-semibold ${e.severity === "attack" ? "text-red-300" : e.severity === "warning" ? "text-amber-300" : "text-sky-300"}`}>{e.label}</span>
                          <span className="text-slate-200">{structureName(e.structure_id) || typeName(e.type_id) || "Structure"}</span>
                          <span className="text-slate-400">{system(e.system_id)}</span>
                          {who && <span className="text-slate-400">by {who}</span>}
                          {e.timer_ends && <span className="text-slate-300">timer {eveTime(e.timer_ends)}</span>}
                          <span className="ml-auto text-[11px] text-slate-500" title={e.post_error ?? (e.posted_at ? "Sent to Discord" : "Not sent yet")}>
                            {ago(e.timestamp)}
                            {e.posted_at && !e.post_error && " · sent"}
                          </span>
                        </li>
                      );
                    })}
                  </ul>
                )}
              </section>
            </>
          )}
        </>
      )}

      {connecting && data && <ConnectDialog corp={connecting} policyVersion={data.policy_version} onClose={() => setConnecting(null)} />}
    </div>
  );
}

function CorpCard({ corp: c, onConnect, onDisconnect, onChanged }: { corp: Corp; onConnect: () => void; onDisconnect: () => void; onChanged: () => void }) {
  const [editing, setEditing] = useState(false);
  const [url, setUrl] = useState("");
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ ok: boolean; text: string } | null>(null);
  const hook = `/api/v1/leadership/units/${c.unit_id}/structures/webhook`;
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
    <div className={card}>
      <div className="flex items-center gap-2">
        <img src={evePortrait("corporations", c.corporation_id, 32)} alt="" className="h-7 w-7 rounded" />
        <span className="flex-1 truncate text-sm font-semibold text-slate-100">{c.name}</span>
        {c.webhook_set && <Bell className="h-3.5 w-3.5 text-emerald-300" aria-label="Discord alerts on" />}
      </div>
      <div className="mt-2 text-[11px] text-slate-500">
        {c.character_id == null ? "Not connected" : <>Read with {c.character_name} · {c.fetched_at ? `updated ${ago(c.fetched_at)}` : "waiting for the first read"}</>}
      </div>
      {[c.last_error, c.notify_error].filter(Boolean).map((e) => (
        <p key={e} className="mt-1.5 flex items-start gap-1.5 text-[11px] text-amber-300">
          <AlertTriangle className="mt-px h-3.5 w-3.5 shrink-0" /> {e}
        </p>
      ))}
      <div className="mt-3 flex flex-wrap gap-2">
        <button onClick={onConnect} className="inline-flex items-center gap-1.5 rounded-full border border-line px-3 py-1 text-xs text-slate-300 hover:text-slate-100">
          <Building2 className="h-3.5 w-3.5" /> {c.character_id == null ? "Connect structures" : "Reconnect"}
        </button>
        {c.character_id != null && (
          <>
            <button onClick={() => setEditing((v) => !v)} className="inline-flex items-center gap-1.5 rounded-full border border-line px-3 py-1 text-xs text-slate-300 hover:text-slate-100">
              <Bell className="h-3.5 w-3.5" /> {c.webhook_set ? "Discord alerts" : "Add Discord alerts"}
            </button>
            <button onClick={onDisconnect} className="inline-flex items-center gap-1.5 rounded-full px-3 py-1 text-xs text-slate-500 hover:text-red-300">
              <Unplug className="h-3.5 w-3.5" /> Disconnect
            </button>
          </>
        )}
      </div>
      {editing && c.character_id != null && (
        <div className="mt-3 space-y-2 border-t border-line pt-3">
          <p className="text-[11px] text-slate-400">
            Paste a Discord webhook link (channel settings → Integrations → Webhooks). Attacks, reinforcement timers and fuel under 7, 3 and 1 days are posted there.
          </p>
          <input
            className={`${input} w-full`}
            type="url"
            placeholder={c.webhook_set ? "Paste a new link to replace the current one" : "https://discord.com/api/webhooks/…"}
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
                  return "Saved. Send a test message to check it.";
                })
              }
              className="rounded-full bg-accent px-3 py-1 text-xs font-semibold text-slate-950 hover:brightness-110 disabled:opacity-40"
            >
              Save
            </button>
            {c.webhook_set && (
              <>
                <button
                  disabled={busy}
                  onClick={() =>
                    void run(async () => {
                      await apiSend("POST", `${hook}/test`);
                      return "Test message sent.";
                    })
                  }
                  className="inline-flex items-center gap-1 rounded-full border border-line px-3 py-1 text-xs text-slate-300 hover:text-slate-100 disabled:opacity-40"
                >
                  <Send className="h-3 w-3" /> Send a test
                </button>
                <button
                  disabled={busy}
                  onClick={() =>
                    void run(async () => {
                      await apiSend("PUT", hook, { url: null });
                      onChanged();
                      return "Discord alerts turned off.";
                    })
                  }
                  className="rounded-full px-3 py-1 text-xs text-slate-500 hover:text-red-300 disabled:opacity-40"
                >
                  Remove
                </button>
              </>
            )}
          </div>
          {message && <p className={`text-[11px] ${message.ok ? "text-emerald-300" : "text-red-300"}`}>{message.text}</p>}
        </div>
      )}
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
              Connect {corp.name}'s structures
            </h2>
            <p className="mt-0.5 text-xs text-slate-400">You'll sign in with EVE once, as a character who manages the structures in game.</p>
          </div>
          <button type="button" onClick={onClose} className="rounded-md p-1 text-slate-500 hover:text-slate-200" aria-label="Close">
            <X className="h-4 w-4" />
          </button>
        </header>
        <div className="space-y-3 px-6 py-5 text-sm text-slate-300">
          <p>
            Pick a character in <strong>{corp.name}</strong> with the <strong>Station Manager</strong> or <strong>Director</strong> role. EVE won't list the structures to anyone else.
          </p>
          <ul className="list-disc space-y-1 pl-5 text-xs text-slate-400">
            <li>Sovrel reads the corporation's structures (fuel, state, timers, services) every hour.</li>
            <li>
              It also reads that character's EVE notifications every 10 minutes to spot attacks. This shares the character's <strong>Notifications</strong> with Sovrel, the same as sharing
              them under Characters. Structure notifications are kept 90 days.
            </li>
            <li>Leaders of {corp.name} and of the pages above it can see it here. Nobody else can.</li>
            <li>The character is added to your Sovrel account if it isn't already.</li>
            <li>Disconnecting stops the reads and deletes what Sovrel stored. Both are written to the audit log.</li>
          </ul>
        </div>
        <input type="hidden" name="policy_version" value={policyVersion} />
        <input type="hidden" name="link" value="1" />
        <input type="hidden" name="corp_structures" value={corp.unit_id} />
        <footer className="flex justify-end gap-2 border-t border-line px-6 py-4">
          <button type="button" onClick={onClose} className="rounded-full px-4 py-2 text-sm text-slate-400 hover:text-slate-200">
            Cancel
          </button>
          <button type="submit" className="inline-flex items-center gap-1.5 rounded-full bg-accent px-4 py-2 text-sm font-semibold text-slate-950 hover:brightness-110">
            <Building2 className="h-4 w-4" /> Sign in with EVE
          </button>
        </footer>
      </form>
    </div>
  );
}
