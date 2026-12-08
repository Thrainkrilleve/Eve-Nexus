// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useCallback, useEffect, useMemo, useState } from "react";
import { useNavigate, useParams } from "react-router-dom";
import { AlertTriangle, Loader2, Lock, RefreshCw } from "lucide-react";
import { apiGet, apiSend, errorMessage } from "../lib/api";
import { evePortrait, typeRender } from "../lib/eveImages";
import { Disclosure, type GrantTarget, type ScopeCategory } from "../components/Disclosure";
import { StructureHint } from "../components/StructureHint";

/** Mirrors `Profile` in crates/core-api/src/pilot.rs. */
interface CharacterRow {
  character_id: number;
  character_name: string;
  is_main: boolean;
  corporation_id: number;
  alliance_id: number | null;
  token_status: string | null;
}
interface SectionView {
  key: string;
  category: ScopeCategory | null;
  state: "on" | "off" | "no_token" | "not_granted" | "declined" | "not_requested";
  fetched_at: string | null;
  error: string | null;
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  data: any;
}
interface Profile {
  account_id: string;
  character: CharacterRow;
  own: boolean;
  viewing_as_leader_of: string | null;
  characters: CharacterRow[];
  sections: SectionView[];
  names: Record<string, string>;
  types: Record<string, { name: string; group: string | null }>;
  structure_scope_missing: boolean;
}

const TITLES: Record<string, string> = {
  public: "Public record",
  skills: "Skills and clones",
  location: "Where they are",
  wallet: "Wallet",
  assets: "Assets",
  contracts: "Contracts",
  mail: "Mail",
  killmails: "Kills and losses",
  contacts: "Contacts and standings",
  market: "Market orders",
  notifications: "Notifications",
};

const isk = (n: number) =>
  n >= 1e9 ? `${(n / 1e9).toFixed(2)}b ISK` : n >= 1e6 ? `${(n / 1e6).toFixed(1)}m ISK` : `${Math.round(n).toLocaleString()} ISK`;
const sp = (n: number) => (n >= 1e6 ? `${(n / 1e6).toFixed(1)}m SP` : `${Math.round(n / 1000)}k SP`);
const date = (s: string | null | undefined) => (s ? new Date(s).toLocaleDateString(undefined, { year: "numeric", month: "short", day: "numeric", timeZone: "UTC" }) : "—");
function ago(s: string | null | undefined): string {
  if (!s) return "never";
  const mins = Math.round((Date.now() - new Date(s).getTime()) / 60000);
  if (mins < 0 || !isFinite(mins)) return "just now";
  if (mins < 60) return `${mins} min ago`;
  if (mins < 48 * 60) return `${Math.round(mins / 60)} h ago`;
  return `${Math.round(mins / 1440)} days ago`;
}
function age(birthday: string): string {
  const days = (Date.now() - new Date(birthday).getTime()) / 864e5;
  const years = Math.floor(days / 365.25);
  const months = Math.floor((days - years * 365.25) / 30.44);
  return years > 0 ? `${years} y ${months} mo` : `${months} mo`;
}

/** Old character links (`/pilot/<id>`) open the account overview with that character selected. */
export function Pilot() {
  const { id } = useParams();
  const navigate = useNavigate();
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    apiGet<{ account_id: string }>(`/api/v1/characters/${id}/account`)
      .then((r) => navigate(`/account/${r.account_id}?character=${id}`, { replace: true }))
      .catch((e) => setError(errorMessage(e)));
  }, [id, navigate]);
  if (error)
    return (
      <div className="mx-auto max-w-3xl rounded-2xl border border-line bg-surface p-6 text-sm text-slate-300">
        {error.includes("not found") ? "This character isn't on your account, and you don't lead their corporation or alliance." : error}
      </div>
    );
  return (
    <div className="grid place-items-center py-20 text-slate-500">
      <Loader2 className="h-5 w-5 animate-spin" />
    </div>
  );
}

/** One character's summary cards and corporation history (the account overview's Overview tab). */
export function PilotView({ id }: { id: number }) {
  const [profile, setProfile] = useState<Profile | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [refreshing, setRefreshing] = useState(false);
  const [grant, setGrant] = useState<GrantTarget | null>(null);

  const load = useCallback(() => {
    apiGet<Profile>(`/api/v1/characters/${id}/profile`)
      .then((p) => {
        setProfile(p);
        setError(null);
      })
      .catch((e) => setError(errorMessage(e)));
  }, [id]);
  useEffect(() => {
    setProfile(null);
    load();
  }, [load]);

  const refresh = async () => {
    setRefreshing(true);
    try {
      await apiSend("POST", `/api/v1/characters/${id}/refresh`);
      // The sweep runs in the background; look again after it has had a moment.
      setTimeout(() => {
        load();
        setRefreshing(false);
      }, 8000);
    } catch (e) {
      setError(errorMessage(e));
      setRefreshing(false);
    }
  };

  if (error)
    return (
      <div className="mx-auto max-w-3xl rounded-2xl border border-line bg-surface p-6 text-sm text-slate-300">
        {error.includes("not found") || error.includes("404") ? "This character isn't on your account, and you don't lead their corporation or alliance." : error}
      </div>
    );
  if (!profile)
    return (
      <div className="grid place-items-center py-20 text-slate-500">
        <Loader2 className="h-5 w-5 animate-spin" />
      </div>
    );

  const c = profile.character;
  const name = (n: number | null | undefined) => (n == null ? "—" : (profile.names[n] ?? `#${n}`));
  const pub = profile.sections.find((s) => s.key === "public")?.data;
  /** Categories this pilot could share from the cards below; one EVE sign-in can take them all. */
  const unshared = profile.own
    ? [...new Set(profile.sections.filter((s) => (s.state === "not_granted" || s.state === "declined") && s.category).map((s) => s.category!.key))]
    : [];

  return (
    <div className="space-y-5">
      <header className="flex flex-wrap items-center gap-5 rounded-2xl border border-line bg-surface p-5">
        <img
          src={evePortrait("characters", c.character_id, 256)}
          alt=""
          style={{ viewTransitionName: `pilot-${c.character_id}` }}
          className="h-24 w-24 rounded-2xl"
        />
        <div className="min-w-0 flex-1">
          <h1 className="flex items-center gap-2 text-2xl font-bold text-slate-100">
            {c.character_name}
            {c.is_main && <span className="rounded bg-accent/15 px-1.5 py-0.5 text-[10px] font-bold text-accent">MAIN</span>}
          </h1>
          <div className="mt-1 flex flex-wrap items-center gap-3 text-sm text-slate-300">
            <span className="flex items-center gap-1.5">
              <img src={evePortrait("corporations", c.corporation_id, 32)} alt="" className="h-5 w-5 rounded" />
              {name(c.corporation_id)}
            </span>
            {c.alliance_id && (
              <span className="flex items-center gap-1.5">
                <img src={evePortrait("alliances", c.alliance_id, 32)} alt="" className="h-5 w-5 rounded" />
                {name(c.alliance_id)}
              </span>
            )}
          </div>
          {pub && (
            <div className="mt-2 flex flex-wrap gap-4 text-xs text-slate-400">
              <span>
                Born {date(pub.birthday)} <span className="text-slate-500">({age(pub.birthday)})</span>
              </span>
              {pub.security_status != null && (
                <span>
                  Security <strong className={pub.security_status < 0 ? "text-red-300" : "text-slate-200"}>{Number(pub.security_status).toFixed(2)}</strong>
                </span>
              )}
            </div>
          )}
        </div>
        {profile.own && (
          <button
            onClick={refresh}
            disabled={refreshing}
            className="inline-flex items-center gap-1.5 rounded-full border border-line px-3 py-1.5 text-xs text-slate-300 hover:text-slate-100 disabled:opacity-50"
          >
            <RefreshCw className={`h-3.5 w-3.5 ${refreshing ? "animate-spin" : ""}`} /> {refreshing ? "Refreshing…" : "Refresh now"}
          </button>
        )}
      </header>

      {unshared.length > 1 && (
        <div className="flex flex-wrap items-center gap-3 rounded-2xl border border-line bg-surface px-5 py-3 text-xs text-slate-300">
          <span className="flex-1">{unshared.length} sections below aren&apos;t shared yet. Share them all with one EVE sign-in, or pick them one by one.</span>
          <button
            onClick={() => setGrant({ characterId: c.character_id, characterName: c.character_name, categories: unshared })}
            className="rounded-full bg-accent px-3 py-1 font-semibold text-canvas hover:brightness-110"
          >
            Share all {unshared.length}
          </button>
        </div>
      )}

      <div className="grid gap-5 lg:grid-cols-[1fr_18rem]">
        <div className="grid content-start gap-4 md:grid-cols-2">
          {profile.sections
            .filter((s) => s.key !== "public")
            .map((s) => (
              <SectionCard
                key={s.key}
                s={s}
                profile={profile}
                own={profile.own}
                onShare={(category) => setGrant({ characterId: profile.character.character_id, characterName: profile.character.character_name, categories: [category] })}
                onChanged={load}
              />
            ))}
        </div>
        {grant && <Disclosure link={false} grant={grant} onClose={() => setGrant(null)} />}

        <aside className="space-y-4">
          {pub && (
            <section className="rounded-2xl border border-line bg-surface p-4">
              <h2 className="mb-2 text-xs font-semibold tracking-wide text-slate-400 uppercase">Corporation history</h2>
              <ol className="max-h-96 space-y-1.5 overflow-y-auto">
                {(pub.history as { corporation_id: number; start_date: string; is_deleted: boolean }[]).map((h, i) => (
                  <li key={`${h.corporation_id}-${i}`} className="flex items-center gap-2 text-xs text-slate-300">
                    <img src={evePortrait("corporations", h.corporation_id, 32)} alt="" className="h-5 w-5 rounded" />
                    <span className="flex-1 truncate">
                      {name(h.corporation_id)}
                      {h.is_deleted && <span className="text-slate-500"> (closed)</span>}
                    </span>
                    <span className="font-mono-tabular text-slate-500">{date(h.start_date)}</span>
                  </li>
                ))}
              </ol>
              <p className="mt-2 text-[11px] text-slate-500">Public data, updated daily.</p>
            </section>
          )}
        </aside>
      </div>
    </div>
  );
}

function SectionCard({
  s,
  profile,
  own,
  onShare,
  onChanged,
}: {
  s: SectionView;
  profile: Profile;
  own: boolean;
  onShare: (category: string) => void;
  onChanged: () => void;
}) {
  const title = TITLES[s.key] ?? s.key;
  const body = useMemo(() => (s.state === "on" && s.data ? <SectionBody s={s} profile={profile} /> : null), [s, profile]);

  return (
    <section className="flex flex-col rounded-2xl border border-line bg-surface p-4">
      <header className="mb-2 flex items-center gap-2">
        <h2 className="flex-1 text-sm font-semibold text-slate-100">{title}</h2>
        {s.category?.sensitive && <span className="rounded-full bg-warn/15 px-2 py-0.5 text-[10px] font-semibold text-amber-300">Private</span>}
      </header>
      {s.state === "off" ? (
        <p className="flex items-center gap-1.5 text-xs text-slate-400">
          <Lock className="h-3.5 w-3.5" /> {own ? "You switched this off. Sovrel doesn't read it." : "The pilot switched this off."}
        </p>
      ) : s.state === "no_token" ? (
        <p className="flex items-center gap-1.5 text-xs text-amber-300/80">
          <AlertTriangle className="h-3.5 w-3.5" /> {own ? "Sovrel lost access to this character. Sign in again on Characters." : "Sovrel lost access to this character; nothing is being read."}
        </p>
      ) : s.state === "not_requested" ? (
        <p className="text-xs text-slate-500">This organisation has it turned off.</p>
      ) : (s.state === "not_granted" || s.state === "declined") && own && s.category ? (
        <ShareCard s={s} characterId={profile.character.character_id} onShare={onShare} onChanged={onChanged} />
      ) : s.state === "not_granted" ? (
        <p className="text-xs text-slate-400">Not shared yet.</p>
      ) : s.state === "declined" ? (
        <p className="text-xs text-slate-400">The pilot chose not to share this.</p>
      ) : !s.data ? (
        <p className="text-xs text-slate-500">{s.error ? `Couldn't read it: ${s.error}` : "Not read yet. It appears within a few minutes."}</p>
      ) : (
        body
      )}
      <footer className="mt-auto pt-3 text-[11px] text-slate-500">
        {s.category && <span>Who sees it: {s.category.who}. </span>}
        {s.fetched_at && <span>Updated {ago(s.fetched_at)}.</span>}
        {s.state === "on" && s.data && s.error && <span className="text-amber-300/80"> Last try failed: {s.error}</span>}
      </footer>
    </section>
  );
}

/** What a section would read, with Share and Not now (docs/design/scope-model.md). */
function ShareCard({
  s,
  characterId,
  onShare,
  onChanged,
}: {
  s: SectionView;
  characterId: number;
  onShare: (category: string) => void;
  onChanged: () => void;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const cat = s.category!;
  const answer = async (declined: boolean) => {
    setBusy(true);
    setError(null);
    try {
      await apiSend("POST", `/api/v1/characters/${characterId}/categories/${cat.key}/decline`, { declined });
      onChanged();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="space-y-2">
      <p className="text-xs text-slate-300">{cat.description}</p>
      {s.state === "declined" && <p className="text-xs text-slate-500">You chose not to share this. You can still share it.</p>}
      <div className="flex items-center gap-3">
        <button
          onClick={() => onShare(cat.key)}
          className="rounded-full bg-accent px-3 py-1 text-xs font-semibold text-canvas hover:brightness-110"
        >
          Share {cat.label}
        </button>
        {s.state === "not_granted" && (
          <button onClick={() => void answer(true)} disabled={busy} className="text-xs text-slate-400 hover:text-slate-100 disabled:opacity-50">
            Not now
          </button>
        )}
      </div>
      {error && <p className="text-xs text-red-300">{error}</p>}
    </div>
  );
}

function Stat({ label, value }: { label: string; value: React.ReactNode }) {
  return (
    <div>
      <div className="text-[11px] text-slate-500">{label}</div>
      <div className="font-mono-tabular text-sm text-slate-100">{value}</div>
    </div>
  );
}

function SectionBody({ s, profile }: { s: SectionView; profile: Profile }) {
  const d = s.data;
  const name = (n: number | null | undefined) => (n == null ? "—" : (profile.names[n] ?? `#${n}`));
  const place = (n: number | null | undefined) => {
    if (n == null) return "—";
    const known = profile.names[n];
    if (known) return known;
    if (n > 1e12) return `Player structure #${n}`;
    if (n >= 30_000_000 && n < 33_000_000) return `System #${n}`;
    return `#${n}`;
  };
  const type = (n: number | null | undefined) => (n == null ? "—" : (profile.types[n]?.name ?? `#${n}`));

  switch (s.key) {
    case "skills": {
      const groups = new Map<string, number>();
      for (const [id, , points] of d.skills as [number, number, number][]) {
        const g = profile.types[id]?.group ?? "Other";
        groups.set(g, (groups.get(g) ?? 0) + points);
      }
      const top = [...groups.entries()].sort((a, b) => b[1] - a[1]).slice(0, 6);
      const max = top[0]?.[1] ?? 1;
      return (
        <div className="space-y-3">
          <div className="grid grid-cols-3 gap-2">
            <Stat label="Total" value={sp(d.total_sp)} />
            <Stat label="Unallocated" value={sp(d.unallocated_sp)} />
            <Stat label="Skills" value={(d.skills as unknown[]).length} />
          </div>
          <ul className="space-y-1">
            {top.map(([g, n]) => (
              <li key={g} className="text-xs">
                <div className="flex justify-between text-slate-300">
                  <span>{g}</span>
                  <span className="font-mono-tabular text-slate-500">{sp(n)}</span>
                </div>
                <div className="mt-0.5 h-1 rounded bg-canvas">
                  <div className="h-1 rounded bg-accent/60" style={{ width: `${(n / max) * 100}%` }} />
                </div>
              </li>
            ))}
          </ul>
          <div className="text-xs text-slate-300">
            {d.queue_length > 0 ? (
              <>
                Training <strong>{type(d.queue[0]?.skill_id)} {d.queue[0]?.level}</strong>
                <span className="text-slate-500">
                  {" "}
                  · {d.queue_length} in queue{d.queue_ends ? `, ends ${date(d.queue_ends)}` : ""}
                </span>
              </>
            ) : (
              <span className="text-amber-300/80">Skill queue is empty</span>
            )}
          </div>
          <div className="text-xs text-slate-400">
            Home: {place(d.home_location_id)} · {(d.jump_clones as unknown[]).length} jump clone(s) · active clone: {(d.implants as unknown[]).length} implants
          </div>
          {profile.structure_scope_missing && <StructureHint />}
        </div>
      );
    }
    case "location":
      return (
        <div className="flex items-center gap-3">
          <img src={typeRender(d.ship_type_id, 64)} alt="" className="h-14 w-14 rounded-lg bg-black mix-blend-screen" />
          <div className="min-w-0 text-xs text-slate-300">
            <div className="text-sm text-slate-100">
              {name(d.solar_system_id)}
              {d.station_id && <span className="text-slate-400"> · {place(d.station_id)}</span>}
              {d.structure_id && !d.station_id && <span className="text-slate-400"> · {place(d.structure_id)}</span>}
            </div>
            <div>
              {d.ship_name} <span className="text-slate-500">({type(d.ship_type_id)})</span>
            </div>
            <div className={d.online ? "text-emerald-300" : "text-slate-500"}>{d.online ? "Online now" : `Offline · last login ${ago(d.last_login)}`}</div>
          </div>
        </div>
      );
    case "wallet":
      return <div className="font-mono-tabular text-xl text-slate-100">{isk(d.balance)}</div>;
    case "assets":
      return (
        <div className="space-y-2">
          <div className="grid grid-cols-3 gap-2">
            <Stat label="Item stacks" value={d.stacks.toLocaleString()} />
            <Stat label="Ships" value={d.ships} />
            <Stat label="Places" value={d.places} />
          </div>
          <ul className="space-y-0.5 text-xs text-slate-300">
            {(d.top_places as { location_id: number; stacks: number }[]).map((p) => (
              <li key={p.location_id} className="flex justify-between gap-2">
                <span className="truncate">{profile.names[p.location_id] ?? (p.location_id > 1e12 ? "A player structure" : `#${p.location_id}`)}</span>
                <span className="font-mono-tabular text-slate-500">{p.stacks}</span>
              </li>
            ))}
          </ul>
        </div>
      );
    case "contracts":
      return (
        <div className="space-y-2">
          <div className="grid grid-cols-2 gap-2">
            <Stat label="Recent contracts" value={d.total} />
            <Stat label="Outstanding" value={d.outstanding} />
          </div>
          <ul className="space-y-0.5 text-xs text-slate-300">
            {(d.recent as { type: string; status: string; date_issued: string; price: number | null; title: string | null }[]).map((k, i) => (
              <li key={i} className="flex justify-between gap-2">
                <span className="truncate">
                  {k.type.replace("_", " ")} {k.title ? `· ${k.title}` : ""} <span className="text-slate-500">({k.status.replace("_", " ")})</span>
                </span>
                <span className="font-mono-tabular text-slate-500">{k.price ? isk(k.price) : date(k.date_issued)}</span>
              </li>
            ))}
          </ul>
        </div>
      );
    case "mail":
      return (
        <div className="space-y-2">
          <div className="grid grid-cols-2 gap-2">
            <Stat label="Recent mails" value={d.recent_count} />
            <Stat label="Unread" value={d.unread} />
          </div>
          <ul className="space-y-0.5 text-xs text-slate-300">
            {(d.recent as { subject: string | null; from: number | null; timestamp: string | null }[]).map((m, i) => (
              <li key={i} className="truncate">
                <span className="text-slate-500">{date(m.timestamp)}</span> {name(m.from)}: {m.subject || "(no subject)"}
              </li>
            ))}
          </ul>
        </div>
      );
    case "killmails":
      return <Stat label="Kills and losses in the last 90 days" value={d.recent_count} />;
    case "contacts":
      return (
        <div className="grid grid-cols-3 gap-2">
          <Stat label="Contacts" value={d.contacts} />
          <Stat label="Positive" value={<span className="text-sky-300">{d.positive}</span>} />
          <Stat label="Negative" value={<span className="text-red-300">{d.negative}</span>} />
          <Stat label="NPC standings" value={d.npc_standings} />
          <Stat label="Negative NPC" value={d.npc_negative} />
        </div>
      );
    case "market":
      return (
        <div className="grid grid-cols-3 gap-2">
          <Stat label="Open orders" value={d.open} />
          <Stat label="Sell orders worth" value={isk(d.sell_value ?? 0)} />
          <Stat label="In buy escrow" value={isk(d.buy_escrow ?? 0)} />
        </div>
      );
    case "notifications":
      return (
        <div className="grid grid-cols-2 gap-2">
          <Stat label="Recent notifications" value={d.recent_count} />
          <Stat label="Unread" value={d.unread} />
        </div>
      );
    default:
      return <pre className="text-[11px] text-slate-400">{JSON.stringify(d, null, 2)}</pre>;
  }
}
