// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useState } from "react";
import { Link } from "react-router-dom";
import { Disclosure } from "../components/Disclosure";
import { Plus } from "lucide-react";
import { useMe, type CharacterInfo, type Me } from "../lib/me";
import { evePortrait } from "../lib/eveImages";
import { stagger, useFirstVisitThisSession } from "../lib/motion";

/**
 * Home screen: the signed-in pilot is the hero. Everything comes from GET /api/v1/me; panels for
 * modules that don't exist yet (timers, fleets, doctrines) are left out until their API is live.
 */
export function Overview() {
  const { state } = useMe();
  const firstVisit = useFirstVisitThisSession("home");
  if (state.status !== "ready") return null;
  const { me } = state;
  const main = me.characters.find((c) => c.is_main) ?? me.characters[0];
  if (!main) return null;
  const alts = me.characters.filter((c) => c !== main);
  const needsAttention = me.characters.filter((c) => c.token_status !== "valid");

  return (
    <div className={`mx-auto max-w-6xl space-y-8 ${firstVisit ? "nx-reveal" : "nx-quick"}`}>
      <Hero me={me} main={main} />
      <Filmstrip characters={[main, ...alts]} />
      {needsAttention.length > 0 && <Attention characters={needsAttention} />}
    </div>
  );
}

function Hero({ me, main }: { me: Me; main: CharacterInfo }) {
  const access = me.is_superadmin ? "Superadmin" : (me.state?.name ?? "No state");
  return (
    <section className="relative isolate min-h-[420px] overflow-hidden rounded-3xl bg-[#080B10] ring-1 ring-white/5">
      {/* Corporation logo watermark, huge and faint, behind the type. (Alliance art belongs on an alliance page.) */}
      <img
        src={evePortrait("corporations", main.corporation_id, 256)}
        alt=""
        aria-hidden
        className="nx-watermark pointer-events-none absolute -bottom-24 -left-20 -z-10 h-[520px] w-[520px] opacity-[0.05] blur-[1px] grayscale"
      />

      {/* The portrait: 1024 px, graded towards the alliance accent, fading into the canvas. */}
      <div className="nx-portrait absolute inset-y-0 right-0 -z-10 w-full sm:w-[62%]">
        <img
          src={evePortrait("characters", main.character_id, 1024)}
          alt=""
          className="h-full w-full object-cover object-[50%_25%] opacity-40 brightness-[1.45] contrast-[1.08] saturate-[1.1] sm:opacity-100"
        />
        {/* Lift: an accent-coloured key light behind the pilot, then a gentle grade. */}
        <div className="absolute inset-0 bg-[radial-gradient(ellipse_55%_70%_at_62%_38%,rgb(var(--nx-accent-rgb)/0.28),transparent_70%)] mix-blend-screen" />
        <div className="absolute inset-0 bg-[rgb(var(--nx-accent-rgb)/0.2)] mix-blend-soft-light" />
        <div className="absolute inset-0 bg-gradient-to-r from-[#080B10] via-[#080B10]/25 via-30% to-transparent to-55%" />
        <div className="absolute inset-0 bg-gradient-to-t from-[#080B10]/85 to-transparent to-30%" />
      </div>

      <div className="flex min-h-[420px] max-w-xl flex-col justify-end gap-6 p-8 sm:p-10">
        <div>
          <div className="nx-rise text-xs font-semibold tracking-[0.3em] text-accent uppercase" style={stagger(0)}>
            Welcome back
          </div>
          <h1
            className="nx-rise mt-2 text-5xl leading-[0.95] font-black tracking-tight text-white sm:text-6xl"
            style={stagger(1)}
          >
            {main.character_name}
          </h1>
          <div className="nx-rise mt-4 flex flex-wrap items-center gap-x-5 gap-y-2 text-sm text-slate-300" style={stagger(2)}>
            {main.corporation_id !== 0 && (
              <span className="flex items-center gap-2">
                <img src={evePortrait("corporations", main.corporation_id, 64)} alt="" className="h-6 w-6" />
                {main.corporation_name ?? `#${main.corporation_id}`}
              </span>
            )}
            {main.alliance_id !== null && (
              <span className="flex items-center gap-2">
                <img src={evePortrait("alliances", main.alliance_id, 64)} alt="" className="h-6 w-6" />
                {main.alliance_name ?? `#${main.alliance_id}`}
              </span>
            )}
            {main.faction_id !== null && <span className="text-amber-300/90">{main.faction_name ?? `#${main.faction_id}`}</span>}
          </div>
        </div>

        <dl className="nx-rise grid grid-cols-3 gap-6 border-t border-white/10 pt-5" style={stagger(3)}>
          <Stat label="Pilots" value={me.token_health.total_characters} />
          <Stat
            label="Tokens healthy"
            value={me.token_health.valid_tokens}
            suffix={`/${me.token_health.total_characters}`}
            tone={me.token_health.attention_needed ? "warn" : "ok"}
          />
          <div>
            <dt className="text-[11px] font-semibold tracking-widest text-slate-500 uppercase">Access</dt>
            <dd className="mt-1 truncate text-lg font-bold text-slate-100">{access}</dd>
          </div>
        </dl>
      </div>
    </section>
  );
}

function Stat({ label, value, suffix, tone }: { label: string; value: number; suffix?: string; tone?: "ok" | "warn" }) {
  const color = tone === "warn" ? "text-amber-300" : tone === "ok" ? "text-emerald-300" : "text-white";
  return (
    <div>
      <dt className="text-[11px] font-semibold tracking-widest text-slate-500 uppercase">{label}</dt>
      <dd className={`font-mono-tabular mt-1 text-3xl font-bold ${color}`}>
        {value}
        {suffix && <span className="text-lg text-slate-500">{suffix}</span>}
      </dd>
    </div>
  );
}

const RING: Record<string, string> = {
  valid: "ring-emerald-400/70",
  missing_scopes: "ring-amber-400/80",
  revoked: "ring-red-500/80",
  owner_changed: "ring-red-500/80",
};

function Filmstrip({ characters }: { characters: CharacterInfo[] }) {
  const [linking, setLinking] = useState(false);
  return (
    <section>
      <div className="mb-3 flex items-baseline justify-between">
        <h2 className="text-sm font-semibold tracking-wide text-slate-300">Your pilots</h2>
        <Link viewTransition to="/characters" className="text-xs font-semibold text-accent hover:brightness-125">
          Manage →
        </Link>
      </div>
      <ul className="flex gap-4 overflow-x-auto pb-2">
        {characters.map((c, i) => (
          <li key={c.character_id} className="nx-rise w-32 shrink-0" style={stagger(4 + i)}>
            <Link viewTransition to="/characters" className="group block" title={tokenLabel(c)}>
              <div className={`relative overflow-hidden rounded-2xl ring-2 ${ringFor(c)}`}>
                <img
                  src={evePortrait("characters", c.character_id, 256)}
                  alt=""
                  style={{ viewTransitionName: `pilot-${c.character_id}` }}
                  className="aspect-square w-full object-cover transition-transform duration-500 group-hover:scale-105"
                />
                {c.is_main && (
                  <span className="absolute top-2 left-2 rounded-full bg-black/60 px-2 py-0.5 text-[10px] font-bold tracking-wider text-accent backdrop-blur">
                    MAIN
                  </span>
                )}
              </div>
              <div className="mt-2 truncate text-sm font-semibold text-slate-100">{c.character_name}</div>
              <div className="truncate text-xs text-slate-500">{tokenLabel(c)}</div>
            </Link>
          </li>
        ))}
        <li className="nx-rise w-32 shrink-0" style={stagger(4 + characters.length)}>
          <button
            onClick={() => setLinking(true)}
            className="grid aspect-square w-full place-items-center rounded-2xl border-2 border-dashed border-white/10 text-slate-500 transition-colors hover:border-accent hover:text-accent"
          >
            <span className="flex flex-col items-center gap-1 text-xs font-semibold">
              <Plus className="h-6 w-6" /> Link an alt
            </span>
          </button>
          {linking && <Disclosure link onClose={() => setLinking(false)} />}
        </li>
      </ul>
    </section>
  );
}

function orgScopesMissing(c: CharacterInfo): boolean {
  return c.missing_scopes.length > 0 && (c.token_status === "valid" || c.token_status === "missing_scopes");
}

function ringFor(c: CharacterInfo): string {
  if (orgScopesMissing(c)) return RING.missing_scopes;
  return RING[c.token_status ?? "revoked"];
}

function tokenLabel(c: CharacterInfo): string {
  if (orgScopesMissing(c)) {
    return `Missing ${c.missing_scopes.length} scope${c.missing_scopes.length === 1 ? "" : "s"}`;
  }
  switch (c.token_status) {
    case "valid":
      return "Synced";
    case "missing_scopes":
      return `Missing ${c.missing_scopes.length} scope${c.missing_scopes.length === 1 ? "" : "s"}`;
    case "owner_changed":
      return "Changed owner";
    default:
      return "Re-auth needed";
  }
}

function Attention({ characters }: { characters: CharacterInfo[] }) {
  return (
    <section className="nx-rise rounded-2xl border border-amber-400/20 bg-amber-400/[0.04] p-5" style={stagger(6)}>
      <div className="flex items-center justify-between">
        <h2 className="text-sm font-semibold text-amber-200">
          {characters.length} pilot{characters.length === 1 ? " needs" : "s need"} attention
        </h2>
        <Link viewTransition to="/characters" className="text-xs font-semibold text-amber-200 hover:text-amber-100">
          Fix on Characters →
        </Link>
      </div>
      <ul className="mt-3 flex flex-wrap gap-2">
        {characters.map((c) => (
          <li key={c.character_id} className="flex items-center gap-2 rounded-full bg-black/30 py-1 pr-3 pl-1 text-xs text-slate-200">
            <img src={evePortrait("characters", c.character_id, 32)} alt="" className="h-6 w-6 rounded-full" />
            {c.character_name}
            <span className="text-amber-300/80">· {tokenLabel(c)}</span>
          </li>
        ))}
      </ul>
    </section>
  );
}
