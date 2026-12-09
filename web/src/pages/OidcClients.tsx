// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useCallback, useEffect, useState } from "react";
import { Check, Copy, KeyRound, Loader2, Plus, Trash2 } from "lucide-react";
import { apiGet, apiSend, errorMessage } from "../lib/api";

interface Rule {
  state_id: string | null;
  group_id: string | null;
}
interface Client {
  id: string;
  client_id: string;
  name: string;
  kind: "confidential" | "public";
  redirect_uris: string[];
  allowed_scopes: string[];
  allow_refresh: boolean;
  enabled: boolean;
  rules: Rule[];
  esi_categories: string[];
}
interface Named {
  id: string;
  slug: string;
  name: string;
}
interface Scope {
  scope: string;
  label: string;
  description: string;
}
interface EsiCategory {
  key: string;
  label: string;
  description: string;
}
interface SigningKey {
  kid: string;
  created_at: string;
  active: boolean;
  publish_until: string | null;
}
interface Overview {
  clients: Client[];
  states: Named[];
  groups: Named[];
  scopes: Scope[];
  signing_keys: SigningKey[];
  esi_categories: EsiCategory[];
  access_default: string;
}

const input =
  "w-full rounded-md border border-line bg-canvas px-2.5 py-1.5 text-sm text-slate-100 placeholder:text-slate-600 focus:border-accent focus:outline-none";
const primary =
  "inline-flex items-center gap-1.5 rounded-md bg-accent px-3.5 py-1.5 text-xs font-semibold text-canvas hover:brightness-110 disabled:opacity-40";
const ghost =
  "inline-flex items-center gap-1.5 rounded-md border border-line px-3 py-1.5 text-xs text-slate-200 hover:border-slate-600 disabled:opacity-40";

function lines(value: string): string[] {
  return value
    .split("\n")
    .map((s) => s.trim())
    .filter(Boolean);
}

export function OidcClients() {
  const [data, setData] = useState<Overview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [secret, setSecret] = useState<string | null>(null);
  const [editing, setEditing] = useState<string | "new" | null>(null);

  const load = useCallback(() => {
    apiGet<Overview>("/api/v1/admin/oidc")
      .then(setData)
      .catch((e) => setError(errorMessage(e)));
  }, []);
  useEffect(load, [load]);

  const act = async (fn: () => Promise<unknown>) => {
    setError(null);
    try {
      const result = await fn();
      const shown = result as { client_secret?: string } | null;
      setSecret(shown?.client_secret ?? null);
      setEditing(null);
      load();
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  return (
    <div className="mx-auto max-w-4xl space-y-5">
      <div className="flex flex-wrap items-end justify-between gap-3">
        <div>
          <h1 className="text-xl font-bold text-slate-100">OIDC Client Registry</h1>
          <p className="text-xs text-slate-400">
            Apps that sign pilots in through Sovrel instead of their own EVE application.
          </p>
        </div>
        <button onClick={() => { setEditing("new"); setSecret(null); }} className={primary}>
          <Plus className="h-3.5 w-3.5" /> New client
        </button>
      </div>

      {error && <p className="text-xs text-red-300">{error}</p>}
      {secret && (
        <div className="rounded-xl border border-warn/40 bg-warn/10 p-4">
          <p className="text-sm font-semibold text-amber-200">Copy this secret now. Sovrel only stores a hash of it.</p>
          <div className="mt-2 flex items-center gap-2">
            <input readOnly value={secret} onFocus={(e) => e.target.select()} className={`${input} font-mono-tabular`} />
            <CopyButton value={secret} label="secret" />
          </div>
        </div>
      )}

      <section className="rounded-2xl border border-line bg-surface p-4">
        <div className="flex items-center gap-2 text-sm font-semibold text-slate-100">
          <KeyRound className="h-4 w-4 text-accent" /> Signing key
        </div>
        <p className="mt-1 text-xs text-slate-500">
          ID tokens are signed here. Rotating keeps the previous key published until those tokens expire (about 10 minutes).
        </p>
        <ul className="mt-3 space-y-1 text-xs text-slate-300">
          {(data?.signing_keys ?? []).map((k) => (
            <li key={k.kid} className="font-mono-tabular">
              {k.kid} {k.active ? "· signs new tokens" : "· previous, still published"}
            </li>
          ))}
          {data && data.signing_keys.length === 0 && <li className="text-slate-500">Created automatically the first time an app signs in.</li>}
        </ul>
        <button
          className={`${ghost} mt-3`}
          onClick={() => {
            if (window.confirm("Rotate the signing key? New tokens use the new key. The current key stays published until existing ID tokens expire.")) {
              void act(() => apiSend("POST", "/api/v1/admin/oidc/keys/rotate"));
            }
          }}
        >
          Rotate signing key
        </button>
      </section>

      {data && <p className="text-xs text-slate-500">{data.access_default}</p>}

      {editing && data && (
        <Editor
          overview={data}
          existing={editing === "new" ? null : data.clients.find((c) => c.id === editing) ?? null}
          onCancel={() => setEditing(null)}
          onSave={(body, id) =>
            act(() =>
              id
                ? apiSend("PUT", `/api/v1/admin/oidc/clients/${id}`, body)
                : apiSend("POST", "/api/v1/admin/oidc/clients", body),
            )
          }
        />
      )}

      <div className="space-y-3">
        {!data && !error && <p className="text-xs text-slate-500">Loading…</p>}
        {data?.clients.map((c) => (
          <article key={c.id} className="rounded-2xl border border-line bg-surface p-4">
            <div className="flex flex-wrap items-start justify-between gap-3">
              <div>
                <h2 className="font-semibold text-slate-100">
                  {c.name}{" "}
                  {!c.enabled && <span className="text-xs font-normal text-warn">disabled</span>}
                </h2>
                <p className="flex items-center gap-1 font-mono-tabular text-xs text-slate-500">
                  {c.client_id} <CopyButton value={c.client_id} label="client ID" />
                </p>
              </div>
              <div className="flex flex-wrap gap-2">
                <button className={ghost} onClick={() => { setEditing(c.id); setSecret(null); }}>Edit</button>
                {c.kind === "confidential" && (
                  <RotateSecret id={c.id} onDone={(result) => void act(async () => result)} />
                )}
                <button
                  className="inline-flex items-center gap-1.5 rounded-md px-3 py-1.5 text-xs text-red-300 hover:bg-red-500/10"
                  onClick={() => {
                    if (window.confirm(`Delete ${c.name}? Pilots will no longer be able to sign in to it.`)) {
                      void act(() => apiSend("DELETE", `/api/v1/admin/oidc/clients/${c.id}`));
                    }
                  }}
                >
                  <Trash2 className="h-3.5 w-3.5" /> Delete
                </button>
              </div>
            </div>
            <dl className="mt-3 grid gap-2 text-xs text-slate-400 sm:grid-cols-2">
              <div>{c.kind === "public" ? "Public client" : "Confidential client"} · {c.allow_refresh ? "refresh tokens on" : "no refresh tokens"}</div>
              <div>Scopes: {c.allowed_scopes.join(", ")}</div>
              <div className="sm:col-span-2">Redirects: {c.redirect_uris.join(", ")}</div>
              <div className="sm:col-span-2">
                ESI token loan:{" "}
                {c.esi_categories.length === 0
                  ? "off"
                  : c.esi_categories.map((k) => data.esi_categories.find((e) => e.key === k)?.label ?? k).join(", ")}
              </div>
              <div className="sm:col-span-2">
                Access:{" "}
                {c.rules.length === 0
                  ? "superadmins only"
                  : c.rules
                      .map((r) => data.states.find((s) => s.id === r.state_id)?.name ?? data.groups.find((g) => g.id === r.group_id)?.name ?? "removed")
                      .join(", ")}
              </div>
            </dl>
          </article>
        ))}
        {data && data.clients.length === 0 && !editing && (
          <p className="text-sm text-slate-500">No clients yet. Register one before another app can use Sign in with Sovrel.</p>
        )}
      </div>
    </div>
  );
}

function RotateSecret({ id, onDone }: { id: string; onDone: (result: unknown) => void }) {
  const [keep, setKeep] = useState(false);
  return (
    <form
      className="flex flex-wrap items-center gap-2"
      onSubmit={(e) => {
        e.preventDefault();
        const msg = keep
          ? "Replace this client's secret? Current sign-ins keep working until they expire."
          : "Replace this client's secret and sign every pilot out of this app?";
        if (window.confirm(msg)) {
          onDone(apiSend("POST", `/api/v1/admin/oidc/clients/${id}/secret`, { keep_refresh: keep }));
        }
      }}
    >
      <label className="flex items-center gap-1.5 text-xs text-slate-400">
        <input type="checkbox" checked={keep} onChange={(e) => setKeep(e.target.checked)} />
        Keep current sign-ins
      </label>
      <button className={ghost} type="submit">Rotate secret</button>
    </form>
  );
}

function Editor({
  overview,
  existing,
  onCancel,
  onSave,
}: {
  overview: Overview;
  existing: Client | null;
  onCancel: () => void;
  onSave: (body: unknown, id: string | null) => void;
}) {
  const [name, setName] = useState(existing?.name ?? "");
  const [kind, setKind] = useState(existing?.kind ?? "confidential");
  const [redirects, setRedirects] = useState(existing?.redirect_uris.join("\n") ?? "");
  const [scopes, setScopes] = useState<string[]>(existing?.allowed_scopes ?? ["openid"]);
  const [refresh, setRefresh] = useState(existing?.allow_refresh ?? false);
  const [enabled, setEnabled] = useState(existing?.enabled ?? true);
  const [states, setStates] = useState<string[]>(existing?.rules.flatMap((r) => (r.state_id ? [r.state_id] : [])) ?? []);
  const [groups, setGroups] = useState<string[]>(existing?.rules.flatMap((r) => (r.group_id ? [r.group_id] : [])) ?? []);
  const [esi, setEsi] = useState<string[]>(existing?.esi_categories ?? []);
  const [busy, setBusy] = useState(false);

  const toggle = (list: string[], set: (v: string[]) => void, id: string) =>
    set(list.includes(id) ? list.filter((x) => x !== id) : [...list, id]);

  return (
    <form
      className="space-y-4 rounded-2xl border border-line bg-surface p-4"
      onSubmit={(e) => {
        e.preventDefault();
        setBusy(true);
        onSave(
          {
            name,
            kind,
            redirect_uris: lines(redirects),
            allowed_scopes: scopes,
            allow_refresh: refresh,
            enabled,
            esi_categories: kind === "confidential" ? esi : [],
            rules: [
              ...states.map((state_id) => ({ state_id, group_id: null })),
              ...groups.map((group_id) => ({ state_id: null, group_id })),
            ],
          },
          existing?.id ?? null,
        );
      }}
    >
      <h2 className="text-sm font-semibold text-slate-100">{existing ? `Edit ${existing.name}` : "New client"}</h2>
      <label className="block text-xs text-slate-400">
        Name
        <input className={`${input} mt-1`} value={name} onChange={(e) => setName(e.target.value)} required maxLength={80} />
      </label>
      {!existing && (
        <label className="block text-xs text-slate-400">
          Kind
          <select className={`${input} mt-1`} value={kind} onChange={(e) => setKind(e.target.value as "confidential" | "public")}>
            <option value="confidential">Confidential (has a secret)</option>
            <option value="public">Public (PKCE only, no secret)</option>
          </select>
        </label>
      )}
      <label className="block text-xs text-slate-400">
        Redirect URIs, one per line. Exact match. https only, except http://localhost and http://127.0.0.1.
        <textarea className={`${input} mt-1 font-mono-tabular`} rows={3} value={redirects} onChange={(e) => setRedirects(e.target.value)} required />
      </label>
      <fieldset className="space-y-1">
        <legend className="text-xs text-slate-400">Scopes</legend>
        {overview.scopes.map((s) => (
          <label key={s.scope} className="flex items-start gap-2 text-sm text-slate-200">
            <input
              type="checkbox"
              className="mt-1"
              checked={scopes.includes(s.scope) || s.scope === "openid"}
              disabled={s.scope === "openid"}
              onChange={() => toggle(scopes, setScopes, s.scope)}
            />
            <span>
              <span className="font-medium">{s.label}</span>
              <span className="block text-xs text-slate-500">{s.description}</span>
            </span>
          </label>
        ))}
      </fieldset>
      {kind === "confidential" && (
        <fieldset className="space-y-1">
          <legend className="text-xs text-slate-400">
            ESI token loan. The app may borrow short-lived EVE access for these categories, so it needs no EVE
            application of its own. Each pilot agrees on the consent screen, and only categories they share are lent.
          </legend>
          <div className="grid gap-1 sm:grid-cols-2">
            {overview.esi_categories.map((c) => (
              <label key={c.key} className="flex items-start gap-2 text-sm text-slate-200" title={c.description}>
                <input type="checkbox" className="mt-1" checked={esi.includes(c.key)} onChange={() => toggle(esi, setEsi, c.key)} />
                {c.label}
              </label>
            ))}
          </div>
        </fieldset>
      )}
      <label className="flex items-center gap-2 text-sm text-slate-200">
        <input type="checkbox" checked={refresh} onChange={(e) => setRefresh(e.target.checked)} />
        Allow refresh tokens (the app must also request offline_access)
      </label>
      <label className="flex items-center gap-2 text-sm text-slate-200">
        <input type="checkbox" checked={enabled} onChange={(e) => setEnabled(e.target.checked)} />
        Enabled
      </label>
      <fieldset>
        <legend className="text-xs text-slate-400">Who may sign in. Leave both empty and only superadmins can.</legend>
        <div className="mt-2 grid gap-3 sm:grid-cols-2">
          <div>
            <p className="mb-1 text-[11px] font-semibold tracking-wider text-slate-500 uppercase">States</p>
            {overview.states.map((s) => (
              <label key={s.id} className="flex items-center gap-2 text-sm text-slate-200">
                <input type="checkbox" checked={states.includes(s.id)} onChange={() => toggle(states, setStates, s.id)} />
                {s.name}
              </label>
            ))}
          </div>
          <div>
            <p className="mb-1 text-[11px] font-semibold tracking-wider text-slate-500 uppercase">Groups</p>
            {overview.groups.map((g) => (
              <label key={g.id} className="flex items-center gap-2 text-sm text-slate-200">
                <input type="checkbox" checked={groups.includes(g.id)} onChange={() => toggle(groups, setGroups, g.id)} />
                {g.name}
              </label>
            ))}
          </div>
        </div>
      </fieldset>
      <div className="flex justify-end gap-2">
        <button type="button" className={ghost} onClick={onCancel}>Cancel</button>
        <button className={primary} disabled={busy}>
          {busy && <Loader2 className="h-3.5 w-3.5 animate-spin" />} Save
        </button>
      </div>
    </form>
  );
}

/** Copies a value, so IDs like `l` and `1` don't get mistyped. */
function CopyButton({ value, label }: { value: string; label: string }) {
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const t = window.setTimeout(() => setCopied(false), 1500);
    return () => window.clearTimeout(t);
  }, [copied]);
  return (
    <button
      type="button"
      title={copied ? "Copied" : `Copy ${label}`}
      aria-label={copied ? "Copied" : `Copy ${label}`}
      className="inline-flex shrink-0 items-center rounded p-1 text-slate-400 hover:bg-white/5 hover:text-slate-100"
      onClick={() => {
        void navigator.clipboard.writeText(value).then(() => setCopied(true));
      }}
    >
      {copied ? <Check className="h-3.5 w-3.5 text-emerald-400" /> : <Copy className="h-3.5 w-3.5" />}
    </button>
  );
}
