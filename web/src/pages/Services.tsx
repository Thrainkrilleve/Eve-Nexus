// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useCallback, useEffect, useState } from "react";
import { AlertTriangle, CheckCircle2, Loader2, RefreshCw, Unlink } from "lucide-react";
import { apiGet, apiSend, errorMessage } from "../lib/api";
import { type AddonConsent, laterKey, needsConsent } from "../lib/addonConsents";
import { useMe } from "../lib/me";

/** Mirrors `StatusResponse` in crates/core-api/src/discord.rs. */
interface DiscordStatus {
  enabled: boolean;
  linked: {
    discord_id: string;
    username: string | null;
    avatar_url: string | null;
    linked_at: string | null;
    synced_at: string | null;
    in_guild: boolean | null;
    sync_error: string | null;
  } | null;
}

/** What /discord/callback reports in ?discord=… */
const OUTCOME: Record<string, { ok: boolean; text: string }> = {
  joined: { ok: true, text: "Linked, and you've been added to the Discord server." },
  linked: { ok: true, text: "Linked. Your roles will update in a few seconds." },
  linked_not_joined: { ok: false, text: "Linked, but Sovrel couldn't add you to the server. See the details below." },
  taken: { ok: false, text: "That Discord account is already linked to another Sovrel account. Unlink it there first." },
  cancelled: { ok: false, text: "Linking was cancelled." },
  expired: { ok: false, text: "The link took too long or was started in another browser. Try again." },
  failed: { ok: false, text: "Linking failed. Try again; if it keeps failing, tell an admin." },
};

function DiscordMark({ className = "h-5 w-5" }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" className={className} fill="currentColor" aria-hidden>
      <path d="M20.3 4.4A19.8 19.8 0 0 0 15.4 3l-.6 1.3a18.4 18.4 0 0 0-5.6 0L8.6 3a19.7 19.7 0 0 0-4.9 1.4C.6 9 0 13.6.3 18.1a19.9 19.9 0 0 0 6 3l1.3-2.1a12.9 12.9 0 0 1-2-1l.5-.4a14.2 14.2 0 0 0 12 0l.5.4c-.6.4-1.3.7-2 1l1.3 2.1a19.8 19.8 0 0 0 6-3c.4-5.2-.7-9.8-3.6-13.7ZM8.5 15.3c-1.2 0-2.2-1.1-2.2-2.4s1-2.4 2.2-2.4 2.2 1.1 2.2 2.4-1 2.4-2.2 2.4Zm7 0c-1.2 0-2.2-1.1-2.2-2.4s1-2.4 2.2-2.4 2.2 1.1 2.2 2.4-1 2.4-2.2 2.4Z" />
    </svg>
  );
}

const ago = (iso: string) => {
  const s = Math.round((Date.now() - new Date(iso).getTime()) / 1000);
  if (s < 60) return "just now";
  if (s < 3600) return `${Math.round(s / 60)} min ago`;
  if (s < 86400) return `${Math.round(s / 3600)} h ago`;
  return new Date(iso).toLocaleDateString();
};

interface ConnectedApp {
  client_id: string;
  name: string;
  scopes: string[];
  granted_at: string;
  esi_categories: string[];
  loans_30d: number;
  last_lent_at: string | null;
  borrowed_characters: string[];
}

/**
 * Connected Services: Discord, apps the pilot has allowed to sign in with Sovrel, and add-ons
 * the pilot lends EVE access to.
 */
export function Services() {
  const [status, setStatus] = useState<DiscordStatus | null>(null);
  const [apps, setApps] = useState<ConnectedApp[] | null>(null);
  const [addons, setAddons] = useState<AddonConsent[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [outcome] = useState(() => new URLSearchParams(window.location.search).get("discord"));
  const { state } = useMe();
  // Guests may not list add-ons: that would tell them which ones the organisation runs.
  const guest = state.status === "ready" && state.me.guest;

  const load = useCallback(() => {
    apiGet<DiscordStatus>("/api/v1/discord")
      .then(setStatus)
      .catch((e) => setError(errorMessage(e)));
    apiGet<ConnectedApp[]>("/api/v1/services/apps")
      .then(setApps)
      .catch((e) => setError(errorMessage(e)));
    if (guest) {
      setAddons([]);
      return;
    }
    apiGet<AddonConsent[]>("/api/v1/me/addon-consents")
      .then(setAddons)
      .catch(() => setAddons([]));
  }, [guest]);
  useEffect(load, [load]);

  // Clean the outcome out of the address bar so a reload doesn't repeat it.
  useEffect(() => {
    if (outcome) window.history.replaceState(null, "", "/services");
  }, [outcome]);

  // Freshly linked: the first sync runs within seconds, so look again shortly.
  useEffect(() => {
    if (!status?.linked || status.linked.synced_at) return;
    const t = setTimeout(load, 3000);
    return () => clearTimeout(t);
  }, [status, load]);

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

  const note = outcome ? OUTCOME[outcome] : undefined;
  const d = status?.linked;

  return (
    <div className="mx-auto max-w-3xl space-y-5">
      <div>
        <h1 className="text-xl font-bold text-slate-100">Connected Services</h1>
        <p className="text-xs text-slate-400">Accounts outside EVE that Sovrel keeps in step with your access.</p>
      </div>

      {note && (
        <p className={`flex gap-2 rounded-xl border px-4 py-3 text-sm ${note.ok ? "border-ok/30 bg-ok/10 text-emerald-200" : "border-warn/30 bg-warn/10 text-amber-200"}`}>
          {note.ok ? <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0" /> : <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" />}
          {note.text}
        </p>
      )}
      {error && <p className="text-xs text-red-300">{error}</p>}

      <section className="nx-rise overflow-hidden rounded-2xl border border-line bg-surface">
        <div className="flex items-center gap-3 border-b border-line bg-[#5865F2]/10 px-5 py-4">
          <span className="grid h-10 w-10 place-items-center rounded-xl bg-[#5865F2] text-white">
            <DiscordMark />
          </span>
          <div>
            <h2 className="font-semibold text-slate-100">Discord</h2>
            <p className="text-xs text-slate-400">Your roles on the alliance Discord follow your State and groups here.</p>
          </div>
        </div>

        <div className="p-5">
          {!status && !error && <p className="text-xs text-slate-500">Loading…</p>}

          {status && !status.enabled && (
            <p className="text-sm text-slate-400">Discord isn't set up on this Sovrel yet. An admin needs to add the bot settings.</p>
          )}

          {status?.enabled && !d && (
            <div className="flex flex-wrap items-center justify-between gap-4">
              <p className="max-w-md text-sm text-slate-300">
                Link your Discord account to join the server and get the roles your State and groups come with. Sovrel only sees your
                Discord name and ID.
              </p>
              <form method="post" action="/discord/link">
                <button type="submit" className="inline-flex items-center gap-2 rounded-lg bg-[#5865F2] px-4 py-2 text-sm font-semibold text-white hover:brightness-110">
                  <DiscordMark className="h-4 w-4" /> Link Discord
                </button>
              </form>
            </div>
          )}

          {status?.enabled && d && (
            <div className="space-y-4">
              <div className="flex items-center gap-4">
                {d.avatar_url ? (
                  <img src={d.avatar_url} alt="" className="h-14 w-14 rounded-full" />
                ) : (
                  <span className="grid h-14 w-14 place-items-center rounded-full bg-[#5865F2] text-white">
                    <DiscordMark className="h-7 w-7" />
                  </span>
                )}
                <div className="min-w-0 flex-1">
                  <div className="truncate text-lg font-semibold text-slate-100">{d.username ?? "Discord user"}</div>
                  <div className="font-mono-tabular text-xs text-slate-500">{d.discord_id}</div>
                </div>
              </div>

              <dl className="grid gap-3 text-sm sm:grid-cols-3">
                <div className="rounded-lg border border-line px-3 py-2">
                  <dt className="text-[11px] font-semibold tracking-wider text-slate-500 uppercase">Server</dt>
                  <dd className={d.in_guild === false ? "text-warn" : "text-slate-200"}>
                    {d.in_guild === null ? "Checking…" : d.in_guild ? "Member" : "Not in the server"}
                  </dd>
                </div>
                <div className="rounded-lg border border-line px-3 py-2">
                  <dt className="text-[11px] font-semibold tracking-wider text-slate-500 uppercase">Roles synced</dt>
                  <dd className="text-slate-200">{d.synced_at ? ago(d.synced_at) : "Pending…"}</dd>
                </div>
                <div className="rounded-lg border border-line px-3 py-2">
                  <dt className="text-[11px] font-semibold tracking-wider text-slate-500 uppercase">Linked</dt>
                  <dd className="text-slate-200">{d.linked_at ? new Date(d.linked_at).toLocaleDateString() : "—"}</dd>
                </div>
              </dl>

              {d.sync_error && (
                <p className="flex gap-2 rounded-lg border border-warn/30 bg-warn/10 px-3 py-2 text-xs text-amber-200">
                  <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" /> {d.sync_error}
                </p>
              )}

              <div className="flex flex-wrap justify-end gap-2 border-t border-line pt-4">
                {d.in_guild === false && (
                  <form method="post" action="/discord/link">
                    <button type="submit" className="inline-flex items-center gap-1.5 rounded-md bg-[#5865F2] px-3 py-1.5 text-xs font-semibold text-white hover:brightness-110">
                      Join the server
                    </button>
                  </form>
                )}
                <button onClick={() => act(() => apiSend("POST", "/api/v1/discord/sync"))} disabled={busy} className="inline-flex items-center gap-1.5 rounded-md border border-line px-3 py-1.5 text-xs text-slate-200 hover:border-slate-600">
                  {busy ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <RefreshCw className="h-3.5 w-3.5" />} Sync now
                </button>
                <button
                  onClick={() => {
                    if (window.confirm("Unlink Discord? Sovrel will take away the roles it gave you.")) void act(() => apiSend("POST", "/api/v1/discord/unlink"));
                  }}
                  disabled={busy}
                  className="inline-flex items-center gap-1.5 rounded-md px-3 py-1.5 text-xs text-red-300 hover:bg-red-500/10"
                >
                  <Unlink className="h-3.5 w-3.5" /> Unlink
                </button>
              </div>
            </div>
          )}
        </div>
      </section>

      <section className="overflow-hidden rounded-2xl border border-line bg-surface">
        <div className="border-b border-line px-5 py-4">
          <h2 className="font-semibold text-slate-100">Apps using your Sovrel sign-in</h2>
          <p className="text-xs text-slate-400">Revoking one stops that app from refreshing your sign-in. It does not sign you out of Sovrel.</p>
        </div>
        <div className="p-5">
          {!apps && !error && <p className="text-xs text-slate-500">Loading…</p>}
          {apps && apps.length === 0 && (
            <p className="text-sm text-slate-400">You haven't allowed any apps yet. When you sign in to another tool with Sovrel, it shows up here.</p>
          )}
          <ul className="space-y-3">
            {apps?.map((app) => (
              <li key={app.client_id} className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-line px-3.5 py-3">
                <div>
                  <div className="font-semibold text-slate-100">{app.name}</div>
                  <div className="text-xs text-slate-500">{app.scopes.join(", ")} · since {new Date(app.granted_at).toLocaleDateString()}</div>
                  {app.esi_categories.length > 0 && (
                    <div className="mt-1 text-xs text-slate-400">
                      May borrow EVE access for: {app.esi_categories.map((c) => c.replace(/_/g, " ")).join(", ")}.{" "}
                      {app.loans_30d === 0
                        ? "Nothing borrowed in the last 30 days."
                        : `Borrowed ${app.loans_30d} time${app.loans_30d === 1 ? "" : "s"} in 30 days, for ${app.borrowed_characters.join(", ")}${app.last_lent_at ? `; last ${ago(app.last_lent_at)}` : ""}.`}
                    </div>
                  )}
                </div>
                <button
                  disabled={busy}
                  onClick={() => {
                    if (window.confirm(`Revoke ${app.name}? It will have to ask you again next time.`)) {
                      void act(() => apiSend("POST", `/api/v1/services/apps/${encodeURIComponent(app.client_id)}/revoke`));
                    }
                  }}
                  className="inline-flex items-center gap-1.5 rounded-md px-3 py-1.5 text-xs text-red-300 hover:bg-red-500/10"
                >
                  <Unlink className="h-3.5 w-3.5" /> Revoke
                </button>
              </li>
            ))}
          </ul>
        </div>
      </section>

      {addons && addons.length > 0 && (
        <section className="overflow-hidden rounded-2xl border border-line bg-surface">
          <div className="border-b border-line px-5 py-4">
            <h2 className="font-semibold text-slate-100">Add-ons that borrow EVE access</h2>
            <p className="text-xs text-slate-400">Add-ons installed in Sovrel that can borrow tokens for your characters, if you allow them.</p>
          </div>
          <ul className="space-y-3 p-5">
            {addons.map((a) => {
              const asks = needsConsent(a);
              const allow = () =>
                void act(async () => {
                  await apiSend("PUT", `/api/v1/me/addon-consents/${encodeURIComponent(a.slug)}`);
                  sessionStorage.removeItem(laterKey(a.slug));
                });
              const stop = () => {
                if (window.confirm(`Stop lending to ${a.name}? It can't borrow for your characters from now on.`)) {
                  void act(() => apiSend("DELETE", `/api/v1/me/addon-consents/${encodeURIComponent(a.slug)}`));
                }
              };
              return (
                <li key={a.slug} className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-line px-3.5 py-3">
                  <div>
                    <div className="font-semibold text-slate-100">{a.name}</div>
                    {asks && (
                      <div className="text-xs text-slate-400">
                        {a.agreed ? "Now asks for" : "Asks for"}: {a.categories.map((c) => c.label).join(", ")}.{" "}
                        {a.agreed ? "It keeps what you allowed until you allow the rest." : "It can't borrow until you allow it."}
                      </div>
                    )}
                    {a.agreed && (
                      <div className="text-xs text-slate-400">
                        May borrow: {a.categories.filter((c) => a.agreed?.includes(c.key)).map((c) => c.label).join(", ")}
                        {a.agreed_at && <> · since {new Date(a.agreed_at).toLocaleDateString()}</>}.{" "}
                        {a.loans_30d === 0
                          ? "Nothing borrowed in the last 30 days."
                          : `Borrowed ${a.loans_30d} time${a.loans_30d === 1 ? "" : "s"} in 30 days, for ${a.characters.join(", ")}.`}
                      </div>
                    )}
                  </div>
                  <div className="flex gap-1">
                    {asks && (
                      <button
                        disabled={busy}
                        onClick={allow}
                        className="rounded-md bg-accent px-3 py-1.5 text-xs font-semibold text-canvas hover:brightness-110"
                      >
                        Allow
                      </button>
                    )}
                    {a.agreed && (
                      <button
                        disabled={busy}
                        onClick={stop}
                        className="inline-flex items-center gap-1.5 rounded-md px-3 py-1.5 text-xs text-red-300 hover:bg-red-500/10"
                      >
                        <Unlink className="h-3.5 w-3.5" /> Stop lending
                      </button>
                    )}
                  </div>
                </li>
              );
            })}
          </ul>
        </section>
      )}
    </div>
  );
}
