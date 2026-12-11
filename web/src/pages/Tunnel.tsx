// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useCallback, useEffect, useState } from "react";
import { AlertTriangle, CheckCircle2, ExternalLink, Loader2, Trash2 } from "lucide-react";
import { apiGet, apiSend, ApiError, errorMessage } from "../lib/api";

/** Mirrors crates/core-api/src/tunnel.rs `StatusView`. */
interface Connector {
  state: "off" | "external" | "not_installed" | "starting" | "connected" | "reconnecting" | "waiting";
  connections: number;
  since: string | null;
  restarts: number;
  last_error: string | null;
  binary: string | null;
  version: string | null;
  log: string[];
}
interface TunnelStatus {
  mode: "none" | "api" | "env";
  setup: { hostname: string; zone_name: string; tunnel_id: string; tunnel_name: string; enabled: boolean; created_at: string } | null;
  connector: Connector;
  public_url: string;
  public_url_matches: boolean | null;
  origin: string;
  /** A Cloudflare API token is stored, sealed with the vault key. */
  api_token_stored: boolean;
}

const STATE_TEXT: Record<Connector["state"], [string, string]> = {
  off: ["Off", "text-slate-400"],
  external: ["Connector is a separate service", "text-slate-300"],
  not_installed: ["cloudflared isn't installed", "text-red-300"],
  starting: ["Starting…", "text-amber-300"],
  connected: ["Connected", "text-emerald-300"],
  reconnecting: ["Reconnecting…", "text-amber-300"],
  waiting: ["Stopped, retrying", "text-red-300"],
};

const input = "w-full rounded-lg border border-line bg-canvas px-3 py-2 text-sm text-slate-200 placeholder:text-slate-500";
const btn = "inline-flex items-center gap-1.5 rounded-lg border border-line px-3 py-1.5 text-xs text-slate-300 hover:bg-raised hover:text-slate-100 disabled:opacity-50";
const primary = "inline-flex items-center gap-1.5 rounded-lg bg-accent px-3.5 py-2 text-xs font-semibold text-canvas hover:brightness-110 disabled:opacity-50";

function SetupForm({ current, tokenStored, onDone }: { current: TunnelStatus["setup"]; tokenStored: boolean; onDone: () => void }) {
  const [token, setToken] = useState("");
  const [hostname, setHostname] = useState(current?.hostname ?? "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [conflict, setConflict] = useState<string | null>(null);
  const [issued, setIssued] = useState<{ connector_token: string; origin: string } | null>(null);

  const submit = async (replace_dns: boolean) => {
    setBusy(true);
    setError(null);
    try {
      const created = await apiSend<{ connector_token: string; origin: string }>("POST", "/api/v1/admin/tunnel/setup", {
        api_token: token,
        hostname,
        replace_dns,
      });
      setToken("");
      setConflict(null);
      setIssued(created);
      onDone();
    } catch (e) {
      if (e instanceof ApiError && e.status === 409) setConflict(e.message);
      else setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <form
      className="space-y-3"
      onSubmit={(e) => {
        e.preventDefault();
        void submit(false);
      }}
    >
      <label className="block space-y-1">
        <span className="text-xs font-semibold text-slate-300">Hostname</span>
        <input className={input} value={hostname} onChange={(e) => setHostname(e.target.value)} placeholder="sovrel.example.com" autoComplete="off" />
        <span className="text-[11px] text-slate-500">The address pilots will use. Its domain must be on your Cloudflare account.</span>
      </label>
      <label className="block space-y-1">
        <span className="text-xs font-semibold text-slate-300">Cloudflare API token</span>
        <input className={input} type="password" value={token} onChange={(e) => setToken(e.target.value)} autoComplete="off" spellCheck={false} />
        <span className="text-[11px] text-slate-500">
          {tokenStored
            ? "A token is stored. Leave this empty to use it, or paste a new one to replace it. "
            : ""}
          Create one at{" "}
          <a href="https://dash.cloudflare.com/profile/api-tokens" target="_blank" rel="noreferrer" className="text-accent">
            dash.cloudflare.com → API Tokens <ExternalLink className="inline h-3 w-3" />
          </a>{" "}
          with <b>Account › Cloudflare Tunnel: Edit</b>, <b>Zone › DNS: Edit</b> and <b>Zone › Zone: Read</b>, limited to your domain. Sovrel stores it encrypted with the
          vault key, moves it to the newest key when the vault key is rotated, and never shows it again.
        </span>
      </label>
      {error && <p className="rounded-md border border-red-500/30 bg-red-500/10 px-3 py-2 text-xs text-red-200">{error}</p>}
      {conflict ? (
        <div className="space-y-2 rounded-md border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-xs text-amber-200">
          <p>{conflict}</p>
          <div className="flex gap-2">
            <button type="button" className={primary} disabled={busy} onClick={() => void submit(true)}>
              {busy && <Loader2 className="h-3.5 w-3.5 animate-spin" />} Replace the record
            </button>
            <button type="button" className={btn} onClick={() => setConflict(null)}>
              Cancel
            </button>
          </div>
        </div>
      ) : (
          <button type="submit" className={primary} disabled={busy || !hostname.trim() || (!token.trim() && !tokenStored)}>
          {busy && <Loader2 className="h-3.5 w-3.5 animate-spin" />} {current ? "Save" : "Create the tunnel"}
        </button>
      )}
      {issued && (
        <div className="space-y-2 rounded-md border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-xs text-amber-100">
          <p>
            Put this connector token in <code>CLOUDFLARE_TUNNEL_TOKEN</code> and run <code>docker compose up -d</code>. It is shown only this once. The public hostname's service must be <code>{issued.origin}</code>.
          </p>
          <p className="break-all font-mono text-[11px] text-amber-50">{issued.connector_token}</p>
        </div>
      )}
    </form>
  );
}

/** Admin → Tunnel: Sovrel's own Cloudflare Tunnel. Superadmins only. */
export function Tunnel() {
  const [s, setS] = useState<TunnelStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [editing, setEditing] = useState(false);

  const load = useCallback(() => {
    apiGet<TunnelStatus>("/api/v1/admin/tunnel")
      .then(setS)
      .catch((e) => setError(errorMessage(e)));
  }, []);
  useEffect(() => {
    load();
    const t = setInterval(load, 5000);
    return () => clearInterval(t);
  }, [load]);

  const act = async (key: string, fn: () => Promise<unknown>) => {
    setBusy(key);
    setError(null);
    try {
      await fn();
      load();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(null);
    }
  };

  if (!s)
    return error ? (
      <div className="mx-auto max-w-3xl rounded-2xl border border-line bg-surface p-6 text-sm text-slate-300">{error}</div>
    ) : (
      <div className="grid place-items-center py-20 text-slate-500">
        <Loader2 className="h-5 w-5 animate-spin" />
      </div>
    );

  const [stateText, stateColor] = STATE_TEXT[s.connector.state];
  const c = s.connector;

  return (
    <div className="mx-auto max-w-4xl space-y-4">
      <header>
        <h1 className="text-xl font-bold text-slate-100">Tunnel</h1>
        <p className="text-xs text-slate-400">
          Puts Sovrel on the internet through Cloudflare, with no open ports. Sovrel can create the tunnel and its DNS record. cloudflared runs in its own container, with only the connector token.
        </p>
      </header>

      {error && <p className="rounded-md border border-red-500/30 bg-red-500/10 px-3 py-2 text-xs text-red-200">{error}</p>}

      {s.mode === "env" && (
        <p className="rounded-xl border border-line bg-surface px-4 py-3 text-xs text-slate-300">
          This tunnel comes from <code>CLOUDFLARE_TUNNEL_TOKEN</code> on the cloudflared service, so its hostname is set in the Cloudflare dashboard. The public hostname's service is <code>{s.origin}</code>. Remove that setting to manage the tunnel here.
        </p>
      )}

      {s.mode === "api" && s.public_url_matches === false && s.setup && (
        <div className="flex gap-2 rounded-xl border border-amber-500/30 bg-amber-500/10 px-4 py-3 text-xs text-amber-200">
          <AlertTriangle className="h-4 w-4 shrink-0" />
          <p>
            <code>PUBLIC_URL</code> is <code>{s.public_url}</code>. Set it to <code>https://{s.setup.hostname}</code> in <code>.env</code> and run <code>docker compose up -d</code>, and set your EVE application's
            callback to <code>https://{s.setup.hostname}/sso/callback</code>, or sign-in through the tunnel won't work.
          </p>
        </div>
      )}

      {s.mode !== "none" && (
        <section className="rounded-2xl border border-line bg-surface p-5">
          <div className="flex flex-wrap items-start gap-4">
            <div className="flex-1">
              <p className={`flex items-center gap-1.5 text-sm font-semibold ${stateColor}`}>
                {c.state === "connected" ? <CheckCircle2 className="h-4 w-4" /> : c.state === "starting" || c.state === "reconnecting" ? <Loader2 className="h-4 w-4 animate-spin" /> : null}
                {stateText}
                {c.state === "connected" && <span className="font-normal text-slate-400">· {c.connections} edge connections</span>}
              </p>
              {s.setup && (
                <p className="mt-1 text-sm text-slate-200">
                  <a href={`https://${s.setup.hostname}`} target="_blank" rel="noreferrer" className="hover:text-accent">
                    https://{s.setup.hostname} <ExternalLink className="inline h-3 w-3" />
                  </a>
                </p>
              )}
              <p className="mt-1 text-[11px] text-slate-500">
                {s.setup && `Tunnel ${s.setup.tunnel_name} · zone ${s.setup.zone_name} · `}
                sends traffic to {s.origin}
                {c.version && ` · cloudflared ${c.version}`}
                {c.restarts > 0 && ` · restarted ${c.restarts}×`}
              </p>
              {c.last_error && c.state !== "connected" && <p className="mt-2 break-all text-xs text-red-300">{c.last_error}</p>}
            </div>
            <div className="flex flex-wrap gap-2">
              <p className="text-[11px] text-slate-500">
                Stop the connector with <code>docker compose stop cloudflared</code>. Restart it with <code>docker compose restart cloudflared</code>.
              </p>
              {s.mode === "api" && s.setup && (
                <>
                  <button className={btn} onClick={() => setEditing((e) => !e)}>
                    Change
                  </button>
                  <button
                    className={`${btn} hover:border-red-500/40 hover:text-red-300`}
                    disabled={busy !== null}
                    onClick={() => {
                      let api_token = "";
                      if (!s.api_token_stored) {
                        const pasted = window.prompt("No Cloudflare API token is stored. Paste one to delete the tunnel at Cloudflare.");
                        if (!pasted) return;
                        api_token = pasted;
                      }
                      if (window.confirm(`Remove the tunnel? Sovrel deletes the tunnel and the DNS record for ${s.setup!.hostname} at Cloudflare, and stops being reachable there.`))
                        void act("remove", async () => {
                          const r = await apiSend<{ problems: string[] }>("DELETE", "/api/v1/admin/tunnel", { api_token });
                          if (r?.problems.length) setError(`Removed here, but at Cloudflare: ${r.problems.join("; ")}`);
                        });
                    }}
                  >
                    <Trash2 className="h-3.5 w-3.5" /> Remove
                  </button>
                </>
              )}
            </div>
          </div>
          {c.log.length > 0 && (
            <details className="mt-3">
              <summary className="cursor-pointer text-xs text-slate-400 hover:text-slate-200">cloudflared log</summary>
              <pre className="mt-2 max-h-72 overflow-auto rounded-md bg-canvas p-2 text-[11px] text-slate-400">{c.log.join("\n")}</pre>
            </details>
          )}
        </section>
      )}

      {(s.mode === "none" || editing) && s.mode !== "env" && (
        <section className="rounded-2xl border border-line bg-surface p-5">
          <h2 className="mb-3 text-sm font-semibold text-slate-100">{s.mode === "none" ? "Set up the tunnel" : "Change the tunnel"}</h2>
          <SetupForm
            current={s.setup}
            tokenStored={s.mode === "api" && s.api_token_stored}
            onDone={() => {
              setEditing(false);
              load();
            }}
          />
        </section>
      )}
    </div>
  );
}
