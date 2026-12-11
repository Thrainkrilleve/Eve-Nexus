// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useCallback, useEffect, useState } from "react";
import {
  Check,
  Copy,
  ExternalLink,
  KeyRound,
  Loader2,
  Plus,
  RefreshCw,
  Trash2,
} from "lucide-react";
import { apiGet, apiSend, errorMessage } from "../lib/api";
import { APPS_CHANGED } from "../lib/apps";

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
  manifest_url: string | null;
  manifest_fetched_at: string | null;
  setup_uri: string | null;
  launch_url: string | null;
  in_menu: boolean;
  opens_at: string | null;
}
/** What an app's manifest proposes (crates/core-api/src/oidc/manifest.rs). */
interface Proposal {
  manifest_url: string;
  name: string;
  kind: "confidential" | "public";
  redirect_uris: string[];
  allowed_scopes: string[];
  allow_refresh: boolean;
  esi_categories: string[];
  setup_uri: string | null;
  launch_url: string | null;
  notes: string[];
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
  const [draft, setDraft] = useState<Proposal | null>(null);
  const [setupUrl, setSetupUrl] = useState<{ url: string; app: string } | null>(
    null,
  );
  const [adding, setAdding] = useState(false);
  const [reading, setReading] = useState<string | null>(null);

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
      window.dispatchEvent(new Event(APPS_CHANGED));
      const shown = result as {
        client_secret?: string;
        setup_url?: string;
        client?: { name: string };
      } | null;
      setSecret(shown?.client_secret ?? null);
      setSetupUrl(
        shown?.setup_url
          ? { url: shown.setup_url, app: shown.client?.name ?? "the app" }
          : null,
      );
      setEditing(null);
      setDraft(null);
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
        <div className="flex flex-wrap gap-2">
          <button
            onClick={() => {
              setAdding(true);
              setEditing(null);
              setSecret(null);
              setSetupUrl(null);
            }}
            className={primary}
          >
            <Plus className="h-3.5 w-3.5" /> Add an app
          </button>
          <button
            onClick={() => {
              setEditing("new");
              setDraft(null);
              setAdding(false);
              setSecret(null);
              setSetupUrl(null);
            }}
            className={ghost}
          >
            New client by hand
          </button>
        </div>
      </div>

      {adding && (
        <AddFromManifest
          onCancel={() => setAdding(false)}
          onRead={(p) => {
            setAdding(false);
            setDraft(p);
            setEditing("new");
          }}
        />
      )}

      {error && <p className="text-xs text-red-300">{error}</p>}
      {secret && (
        <div className="rounded-xl border border-warn/40 bg-warn/10 p-4">
          <p className="text-sm font-semibold text-amber-200">Copy this secret now. Sovrel only stores a hash of it.</p>
          <div className="mt-2 flex items-center gap-2">
            <input readOnly value={secret} onFocus={(e) => e.target.select()} className={`${input} font-mono-tabular`} />
            <CopyButton value={secret} label="secret" />
          </div>
          {setupUrl && (
            <div className="mt-3 border-t border-warn/30 pt-3">
              <p className="text-xs text-amber-100">
                Or let {setupUrl.app} pick up its client ID and secret by
                itself. The link works once, for 15 minutes.
              </p>
              <a
                href={setupUrl.url}
                target="_blank"
                rel="noreferrer"
                className={`${primary} mt-2`}
              >
                <ExternalLink className="h-3.5 w-3.5" /> Finish setup in{" "}
                {setupUrl.app}
              </a>
            </div>
          )}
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
          existing={
            editing === "new"
              ? null
              : (data.clients.find((c) => c.id === editing) ?? null)
          }
          draft={draft}
          onCancel={() => {
            setEditing(null);
            setDraft(null);
          }}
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
                <button
                  className={ghost}
                  onClick={() => {
                    setEditing(c.id);
                    setDraft(null);
                    setSecret(null);
                  }}
                >
                  Edit
                </button>
                {c.manifest_url && (
                  <button
                    className={ghost}
                    disabled={reading !== null}
                    title={`Reads ${c.manifest_url} again and shows what changed`}
                    onClick={() => {
                      setReading(c.id);
                      setError(null);
                      apiSend<Proposal>(
                        "POST",
                        `/api/v1/admin/oidc/clients/${c.id}/manifest`,
                      )
                        .then((p) => {
                          setDraft(p);
                          setEditing(c.id);
                          setSecret(null);
                        })
                        .catch((e) => setError(errorMessage(e)))
                        .finally(() => setReading(null));
                    }}
                  >
                    {reading === c.id ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    ) : (
                      <RefreshCw className="h-3.5 w-3.5" />
                    )}{" "}
                    Update from app
                  </button>
                )}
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
              <div className="sm:col-span-2">
                Redirects: {c.redirect_uris.join(", ")}
              </div>
              <div className="sm:col-span-2">
                {c.in_menu && c.enabled && c.opens_at
                  ? `In members' Apps menu, opens ${c.opens_at}`
                  : "Not in members' Apps menu"}
              </div>
              {c.manifest_url && (
                <div className="sm:col-span-2">
                  Manifest: {c.manifest_url}
                  {c.manifest_fetched_at &&
                    ` · read ${new Date(c.manifest_fetched_at).toLocaleString()}`}
                  {c.setup_uri && " · setup page known"}
                </div>
              )}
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
  draft,
  onCancel,
  onSave,
}: {
  overview: Overview;
  existing: Client | null;
  /** Values read from the app's manifest; they replace the current ones until saved. */
  draft: Proposal | null;
  onCancel: () => void;
  onSave: (body: unknown, id: string | null) => void;
}) {
  const [name, setName] = useState(draft?.name ?? existing?.name ?? "");
  const [kind, setKind] = useState(
    existing?.kind ?? draft?.kind ?? "confidential",
  );
  const [redirects, setRedirects] = useState(
    (draft?.redirect_uris ?? existing?.redirect_uris ?? []).join("\n"),
  );
  const [scopes, setScopes] = useState<string[]>(
    draft?.allowed_scopes ?? existing?.allowed_scopes ?? ["openid"],
  );
  const [refresh, setRefresh] = useState(
    draft?.allow_refresh ?? existing?.allow_refresh ?? false,
  );
  const [enabled, setEnabled] = useState(existing?.enabled ?? true);
  const [launch, setLaunch] = useState(
    draft?.launch_url ?? existing?.launch_url ?? "",
  );
  const [inMenu, setInMenu] = useState(existing?.in_menu ?? true);
  const [states, setStates] = useState<string[]>(
    existing?.rules.flatMap((r) => (r.state_id ? [r.state_id] : [])) ?? [],
  );
  const [groups, setGroups] = useState<string[]>(
    existing?.rules.flatMap((r) => (r.group_id ? [r.group_id] : [])) ?? [],
  );
  const [esi, setEsi] = useState<string[]>(
    draft?.esi_categories ?? existing?.esi_categories ?? [],
  );
  const changes = existing && draft ? diff(existing, draft, overview) : [];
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
            launch_url: launch.trim(),
            in_menu: inMenu,
            esi_categories: kind === "confidential" ? esi : [],
            ...(draft
              ? {
                  manifest_url: draft.manifest_url,
                  setup_uri: draft.setup_uri ?? "",
                }
              : {}),
            rules: [
              ...states.map((state_id) => ({ state_id, group_id: null })),
              ...groups.map((group_id) => ({ state_id: null, group_id })),
            ],
          },
          existing?.id ?? null,
        );
      }}
    >
      <h2 className="text-sm font-semibold text-slate-100">
        {existing
          ? draft
            ? `Update ${existing.name} from its manifest`
            : `Edit ${existing.name}`
          : draft
            ? `Add ${draft.name}`
            : "New client"}
      </h2>
      {draft && (
        <div className="space-y-1 rounded-lg border border-line bg-canvas px-3 py-2 text-xs text-slate-400">
          <p>
            Filled in from{" "}
            <span className="font-mono-tabular text-slate-300">
              {draft.manifest_url}
            </span>
            . Check it, choose who may sign in, then save.
            {draft.setup_uri &&
              " After saving you get a one-time link that hands the app its client ID and secret."}
          </p>
          {existing &&
            (changes.length === 0 ? (
              <p className="text-slate-300">
                Nothing changed since it was added.
              </p>
            ) : (
              <ul className="list-disc pl-4 text-slate-300">
                {changes.map((c) => (
                  <li key={c}>{c}</li>
                ))}
              </ul>
            ))}
          {draft.notes.map((n) => (
            <p key={n} className="text-amber-300">
              {n}
            </p>
          ))}
        </div>
      )}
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
      <label className="flex items-center gap-2 text-sm text-slate-200">
        <input type="checkbox" checked={inMenu} onChange={(e) => setInMenu(e.target.checked)} />
        Show in members' Apps menu (turn off for bots and background services)
      </label>
      {inMenu && (
        <label className="block text-xs text-slate-400">
          Where members open the app. Leave empty for the site behind the first redirect URI.
          <input
            className={`${input} mt-1`}
            value={launch}
            onChange={(e) => setLaunch(e.target.value)}
            placeholder={siteOf(lines(redirects)[0]) ?? "https://app.example.com/"}
          />
        </label>
      )}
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

/** The site behind an address (`https://host/`), the default place an app opens. */
function siteOf(uri: string | undefined): string | null {
  if (!uri) return null;
  try {
    return `${new URL(uri).origin}/`;
  } catch {
    return null;
  }
}

/** What a manifest would change on an existing client, in words. */
function diff(c: Client, p: Proposal, overview: Overview): string[] {
  const out: string[] = [];
  const label = (k: string) =>
    overview.esi_categories.find((e) => e.key === k)?.label ?? k;
  const added = (a: string[], b: string[]) => b.filter((x) => !a.includes(x));
  if (c.name !== p.name) out.push(`Name: ${c.name} → ${p.name}`);
  for (const r of added(c.redirect_uris, p.redirect_uris))
    out.push(`New redirect: ${r}`);
  for (const r of added(p.redirect_uris, c.redirect_uris))
    out.push(`Redirect removed: ${r}`);
  for (const s of added(c.allowed_scopes, p.allowed_scopes))
    out.push(`New scope: ${s}`);
  for (const s of added(p.allowed_scopes, c.allowed_scopes))
    out.push(`Scope removed: ${s}`);
  for (const k of added(c.esi_categories, p.esi_categories))
    out.push(`Borrows ${label(k)} (pilots are asked again)`);
  for (const k of added(p.esi_categories, c.esi_categories))
    out.push(`No longer borrows ${label(k)}`);
  if (c.allow_refresh !== p.allow_refresh)
    out.push(p.allow_refresh ? "Refresh tokens on" : "Refresh tokens off");
  if ((c.setup_uri ?? null) !== (p.setup_uri ?? null))
    out.push(`Setup page: ${p.setup_uri ?? "none"}`);
  if (p.launch_url && p.launch_url !== c.launch_url)
    out.push(`Opens at: ${p.launch_url}`);
  return out;
}

/** Reads an app's manifest from its address. */
function AddFromManifest({
  onCancel,
  onRead,
}: {
  onCancel: () => void;
  onRead: (p: Proposal) => void;
}) {
  const [url, setUrl] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  return (
    <form
      className="space-y-3 rounded-2xl border border-line bg-surface p-4"
      onSubmit={(e) => {
        e.preventDefault();
        setBusy(true);
        setError(null);
        apiSend<Proposal>("POST", "/api/v1/admin/oidc/manifest", { url })
          .then((p) => p && onRead(p))
          .catch((err) => setError(errorMessage(err)))
          .finally(() => setBusy(false));
      }}
    >
      <h2 className="text-sm font-semibold text-slate-100">Add an app</h2>
      <label className="block text-xs text-slate-400">
        The app&apos;s address. Sovrel reads what the app needs from its
        manifest (
        <span className="font-mono-tabular">/.well-known/sovrel-app.json</span>)
        and fills everything in; nothing is created until you save.
        <input
          className={`${input} mt-1`}
          value={url}
          onChange={(e) => setUrl(e.target.value)}
          placeholder="https://wormies.example.com"
          required
          autoFocus
        />
      </label>
      {error && <p className="text-xs text-red-300">{error}</p>}
      <div className="flex justify-end gap-2">
        <button type="button" className={ghost} onClick={onCancel}>
          Cancel
        </button>
        <button className={primary} disabled={busy || !url.trim()}>
          {busy && <Loader2 className="h-3.5 w-3.5 animate-spin" />} Read
          manifest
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
