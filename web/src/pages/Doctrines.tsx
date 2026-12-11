// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import {
  type ReactNode,
  useCallback,
  useEffect,
  useRef,
  useState,
} from "react";
import {
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  Pencil,
  Plus,
  Save,
  Trash2,
  Users,
} from "lucide-react";
import { apiGet, apiSend, errorMessage } from "../lib/api";
import { evePortrait } from "../lib/eveImages";
import { Loading, Note, card, input, td, th, typeIcon } from "./Account";
import { Disclosure, type GrantTarget } from "../components/Disclosure";

/** Mirrors crates/core-api/src/doctrines.rs. */
interface Fit {
  id: string;
  doctrine_id: string;
  name: string;
  role: string;
  ship_type_id: number;
  ship_name: string | null;
  eft: string;
  my_ready: number;
}
interface Doctrine {
  id: string;
  unit_id: string;
  unit_name: string;
  name: string;
  description: string;
  updated_at: string;
  updated_by_name: string | null;
  can_manage: boolean;
  fits: Fit[];
}
interface Unit {
  id: string;
  kind: string;
  name: string;
}
interface MyCharacter {
  character_id: number;
  character_name: string;
  is_main: boolean;
  can_read: boolean;
  can_write: boolean;
}
interface ListView {
  doctrines: Doctrine[];
  units: Unit[];
  characters: MyCharacter[];
}
interface FitDetail {
  fit: Fit;
  items: {
    type_id: number;
    name: string | null;
    flag: string;
    quantity: number;
  }[];
  skills: { skill_id: number; name: string | null; level: number }[];
  mine: {
    character_id: number;
    character_name: string;
    shares_skills: boolean;
    missing: [number, number, number][];
  }[];
  can_manage: boolean;
  can_see_pilots: boolean;
}
interface PilotsView {
  can_fly: {
    character_id: number;
    character_name: string;
    main_id: number;
    main_name: string;
  }[];
  checked: number;
  not_shared: number;
}
/** Mirrors crates/core-api/src/fitsim.rs and the stats view in doctrines.rs. */
interface Layer {
  hp: number;
  ehp: number;
  /** EM, thermal, kinetic, explosive; 0 to 1. */
  resists: [number, number, number, number];
}
/** Hit points a second. */
interface Rate {
  hp: number;
  ehp: number;
}
interface Use {
  used: number;
  total: number;
}
interface ShipStats {
  dps: number;
  drone_dps: number;
  fighter_dps: number;
  volley: number;
  ehp: number;
  shield: Layer;
  armor: Layer;
  hull: Layer;
  repairs: {
    shield_boost: Rate;
    armor: Rate;
    hull: Rate;
    passive_shield: Rate;
  };
  capacitor: number;
  capacitor_recharge: number;
  capacitor_stable: number | null;
  capacitor_lasts: number | null;
  max_velocity: number;
  align_time: number;
  signature_radius: number;
  lock_range: number;
  scan_resolution: number;
  max_targets: number;
  ship_max_targets: number;
  lock_times: [number, number, number];
  cpu: Use;
  powergrid: Use;
  calibration: Use;
  drones: Use;
  drone_bandwidth: Use;
  fighter_tubes: Use;
  fighter_bay: Use;
  problems: string[];
}
type ModuleState = "offline" | "online" | "active" | "overload";
interface SimItem {
  name: string;
  type_id: number;
  slot:
    | "high"
    | "mid"
    | "low"
    | "rig"
    | "subsystem"
    | "service"
    | "drone"
    | "fighter";
  quantity: number;
  state: ModuleState;
  max_state: ModuleState;
  charge: number | null;
  charges: { type_id: number; name: string }[];
  /** Drones: how many are in space. Fighters: how many squadrons are. */
  launched: number | null;
  /** Fighters only: how many make a full squadron. */
  squadron: number | null;
}
/** What the stats endpoint takes per item, index-parallel to `items`. */
interface SimSetting {
  state: ModuleState;
  charge: number | null;
  launched: number | null;
}
interface StatsView {
  available: boolean;
  data_version: string | null;
  error: string | null;
  lock_targets: [number, number, number];
  items: SimItem[];
  profiles: {
    character_id: number | null;
    name: string;
    shares_skills: boolean;
    /** Implants and boosters flown with: the active clone's, unless changed. */
    augments: number[];
    stats: ShipStats | null;
  }[];
}
interface AugmentSlot {
  slot: number;
  choices: { type_id: number; name: string }[];
}
/** Every implant and booster in the simulator's data, by slot. */
interface AugmentsView {
  available: boolean;
  implants?: AugmentSlot[];
  boosters?: AugmentSlot[];
}
/** Implants and boosters changed on the page, by profile ("all-v" or a character id). */
type AugmentOverrides = Record<string, number[]>;
const profileKey = (id: number | null) => (id === null ? "all-v" : String(id));
interface GameFitting {
  name: string;
  ship_name: string;
  eft: string;
}

const button =
  "inline-flex items-center gap-1.5 rounded-full border border-line px-3 py-1.5 text-xs text-slate-300 hover:text-slate-100 disabled:opacity-50";
const primary =
  "inline-flex items-center gap-1.5 rounded-full bg-accent px-3 py-1.5 text-xs font-medium text-slate-950 disabled:opacity-50";
const ROMAN = ["0", "I", "II", "III", "IV", "V"];

export function Doctrines() {
  const [data, setData] = useState<ListView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [creating, setCreating] = useState(false);
  const [open, setOpen] = useState<string | null>(null);

  const load = useCallback(() => {
    apiGet<ListView>("/api/v1/doctrines")
      .then(setData)
      .catch((e) => setError(errorMessage(e)));
  }, []);
  useEffect(load, [load]);

  if (error) return <Note>{error}</Note>;
  if (!data) return <Loading />;
  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-2">
        <h1 className="text-xl font-semibold text-slate-100">Doctrines</h1>
        <span className="flex-1" />
        {data.units.length > 0 && !creating && (
          <button className={primary} onClick={() => setCreating(true)}>
            <Plus className="h-3.5 w-3.5" /> New doctrine
          </button>
        )}
      </div>
      <p className="text-sm text-slate-400">
        The ships and fits your groups fly. Open a fit to copy it into EVE, save
        it to your fittings, and see which of your characters can fly it.
      </p>
      {creating && (
        <DoctrineEditor
          units={data.units}
          onDone={(id) => {
            setCreating(false);
            if (id) setOpen(id);
            load();
          }}
        />
      )}
      {data.doctrines.length === 0 && !creating && (
        <section className={card}>
          <p className="text-sm text-slate-400">
            No doctrines yet.
            {data.units.length > 0
              ? " Create one and add its fits."
              : " Your leaders haven't posted any."}
          </p>
        </section>
      )}
      {data.doctrines.map((d) => (
        <DoctrineCard
          key={d.id}
          doctrine={d}
          data={data}
          open={open === d.id}
          onToggle={() => setOpen(open === d.id ? null : d.id)}
          onChanged={load}
        />
      ))}
    </div>
  );
}

function DoctrineEditor({
  units,
  doctrine,
  onDone,
}: {
  units: Unit[];
  doctrine?: Doctrine;
  onDone: (id?: string) => void;
}) {
  const [unit, setUnit] = useState(doctrine?.unit_id ?? units[0]?.id ?? "");
  const [name, setName] = useState(doctrine?.name ?? "");
  const [description, setDescription] = useState(doctrine?.description ?? "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const submit = async () => {
    setBusy(true);
    setError(null);
    try {
      const body = { unit_id: unit || null, name, description };
      if (doctrine) {
        await apiSend("PUT", `/api/v1/doctrines/${doctrine.id}`, body);
        onDone(doctrine.id);
      } else {
        const res = await apiSend<{ id: string }>(
          "POST",
          "/api/v1/doctrines",
          body,
        );
        onDone(res?.id);
      }
    } catch (e) {
      setError(errorMessage(e));
      setBusy(false);
    }
  };
  return (
    <section className={`${card} space-y-3`}>
      <div className="grid gap-3 sm:grid-cols-2">
        <label className="space-y-1 text-xs text-slate-400">
          <span>Name</span>
          <input
            className={`${input} w-full`}
            value={name}
            maxLength={100}
            onChange={(e) => setName(e.target.value)}
            placeholder="Ferox fleet"
          />
        </label>
        <label className="space-y-1 text-xs text-slate-400">
          <span>Page</span>
          <select
            className={`${input} w-full`}
            value={unit}
            onChange={(e) => {
              const picked = units.find((u) => u.id === e.target.value);
              if (picked) setUnit(picked.id);
            }}
          >
            {doctrine && !units.some((u) => u.id === doctrine.unit_id) && (
              <option value={doctrine.unit_id}>{doctrine.unit_name}</option>
            )}
            {units.map((u) => (
              <option key={u.id} value={u.id}>
                {u.name}
              </option>
            ))}
          </select>
        </label>
      </div>
      <label className="block space-y-1 text-xs text-slate-400">
        <span>Notes for pilots (optional)</span>
        <textarea
          className={`${input} h-20 w-full`}
          value={description}
          maxLength={2000}
          onChange={(e) => setDescription(e.target.value)}
          placeholder="When we fly it, implants, who to x up as."
        />
      </label>
      {error && <Note>{error}</Note>}
      <div className="flex items-center gap-3">
        <button className={primary} disabled={busy} onClick={submit}>
          {doctrine ? "Save" : "Create doctrine"}
        </button>
        <button
          className="text-xs text-slate-400 hover:text-slate-100"
          onClick={() => onDone()}
        >
          Cancel
        </button>
      </div>
    </section>
  );
}

function DoctrineCard({
  doctrine: d,
  data,
  open,
  onToggle,
  onChanged,
}: {
  doctrine: Doctrine;
  data: ListView;
  open: boolean;
  onToggle: () => void;
  onChanged: () => void;
}) {
  const [editing, setEditing] = useState(false);
  const [adding, setAdding] = useState(false);
  const [fit, setFit] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const remove = async () => {
    if (!confirm(`Delete the doctrine "${d.name}" and all its fits?`)) return;
    try {
      await apiSend("DELETE", `/api/v1/doctrines/${d.id}`);
      onChanged();
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  if (editing)
    return (
      <DoctrineEditor
        units={data.units}
        doctrine={d}
        onDone={() => {
          setEditing(false);
          onChanged();
        }}
      />
    );
  return (
    <section className={`${card} space-y-3`}>
      <button
        className="flex w-full items-center gap-2 text-left"
        onClick={onToggle}
      >
        {open ? (
          <ChevronDown className="h-4 w-4 text-slate-500" />
        ) : (
          <ChevronRight className="h-4 w-4 text-slate-500" />
        )}
        <span className="font-medium text-slate-100">{d.name}</span>
        <span className="text-xs text-slate-500">{d.unit_name}</span>
        <span className="flex-1" />
        <span className="text-xs text-slate-500">
          {d.fits.length} {d.fits.length === 1 ? "fit" : "fits"}
        </span>
      </button>
      {open && (
        <div className="space-y-3">
          {d.description && (
            <p className="whitespace-pre-wrap text-sm text-slate-300">
              {d.description}
            </p>
          )}
          <div className="grid gap-2 sm:grid-cols-2 lg:grid-cols-3">
            {d.fits.map((f) => (
              <button
                key={f.id}
                onClick={() => setFit(fit === f.id ? null : f.id)}
                className={`flex items-center gap-3 rounded-xl border p-2 text-left ${
                  fit === f.id
                    ? "border-accent bg-surface"
                    : "border-line hover:border-slate-500"
                }`}
              >
                <img
                  src={typeIcon(f.ship_type_id)}
                  alt=""
                  className="h-10 w-10 rounded"
                />
                <span className="min-w-0 flex-1">
                  <span className="block truncate text-sm text-slate-100">
                    {f.name}
                  </span>
                  <span className="block truncate text-xs text-slate-500">
                    {f.ship_name ?? `Type ${f.ship_type_id}`}
                    {f.role && ` · ${f.role}`}
                  </span>
                </span>
                {f.my_ready > 0 && (
                  <span
                    className="inline-flex items-center gap-1 rounded-full bg-emerald-500/15 px-2 py-0.5 text-[11px] text-emerald-300"
                    title="Characters of yours that can fly it"
                  >
                    <Check className="h-3 w-3" /> {f.my_ready}
                  </span>
                )}
              </button>
            ))}
            {d.can_manage && !adding && (
              <button
                onClick={() => setAdding(true)}
                className="flex items-center justify-center gap-1.5 rounded-xl border border-dashed border-line p-2 text-xs text-slate-400 hover:text-slate-100"
              >
                <Plus className="h-3.5 w-3.5" /> Add a fit
              </button>
            )}
          </div>
          {adding && (
            <FitEditor
              doctrineId={d.id}
              characters={data.characters}
              onDone={() => {
                setAdding(false);
                onChanged();
              }}
            />
          )}
          {fit && (
            <FitPanel
              key={fit}
              id={fit}
              doctrineId={d.id}
              characters={data.characters}
              onChanged={() => {
                setFit(null);
                onChanged();
              }}
            />
          )}
          {error && <Note>{error}</Note>}
          <div className="flex flex-wrap items-center gap-3 text-xs text-slate-500">
            <span>
              Updated {new Date(d.updated_at).toLocaleString()}
              {d.updated_by_name && ` by ${d.updated_by_name}`}
            </span>
            <span className="flex-1" />
            {d.can_manage && (
              <>
                <button className={button} onClick={() => setEditing(true)}>
                  <Pencil className="h-3.5 w-3.5" /> Edit
                </button>
                <button className={button} onClick={remove}>
                  <Trash2 className="h-3.5 w-3.5" /> Delete
                </button>
              </>
            )}
          </div>
        </div>
      )}
    </section>
  );
}

/** Asks for the Fittings category for a character, through the usual share screen. */
function ShareFittings({
  characters,
  onDone,
}: {
  characters: MyCharacter[];
  onDone: () => void;
}) {
  const [grant, setGrant] = useState<GrantTarget | null>(null);
  const [who, setWho] = useState(characters[0]?.character_id ?? 0);
  const picked = characters.find((c) => c.character_id === who);
  if (characters.length === 0) return null;
  return (
    <span className="inline-flex items-center gap-2">
      <select
        className={input}
        value={who}
        onChange={(e) => {
          const c = characters.find(
            (x) => String(x.character_id) === e.target.value,
          );
          if (c) setWho(c.character_id);
        }}
        aria-label="Character"
      >
        {characters.map((c) => (
          <option key={c.character_id} value={c.character_id}>
            {c.character_name}
          </option>
        ))}
      </select>
      <button
        className={button}
        onClick={() =>
          picked &&
          setGrant({
            characterId: picked.character_id,
            characterName: picked.character_name,
            categories: ["fittings"],
          })
        }
      >
        Share Fittings
      </button>
      {grant && (
        <Disclosure
          link={false}
          grant={grant}
          onClose={() => {
            setGrant(null);
            onDone();
          }}
        />
      )}
    </span>
  );
}

function FitEditor({
  doctrineId,
  fit,
  characters,
  onDone,
}: {
  doctrineId: string;
  fit?: Fit;
  characters: MyCharacter[];
  onDone: () => void;
}) {
  const [name, setName] = useState(fit?.name ?? "");
  const [role, setRole] = useState(fit?.role ?? "");
  const [eft, setEft] = useState(fit?.eft ?? "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const readers = characters.filter((c) => c.can_read);
  const [from, setFrom] = useState(readers[0]?.character_id ?? 0);
  const [game, setGame] = useState<GameFitting[] | null>(null);
  const [loadingGame, setLoadingGame] = useState(false);

  const loadGame = async () => {
    setLoadingGame(true);
    setError(null);
    try {
      setGame(
        await apiGet<GameFitting[]>(
          `/api/v1/doctrines/my-fittings?character_id=${from}`,
        ),
      );
    } catch (e) {
      setError(errorMessage(e));
    }
    setLoadingGame(false);
  };

  const submit = async () => {
    setBusy(true);
    setError(null);
    try {
      const body = { name: name || null, role, eft };
      if (fit) await apiSend("PUT", `/api/v1/doctrines/fits/${fit.id}`, body);
      else await apiSend("POST", `/api/v1/doctrines/${doctrineId}/fits`, body);
      onDone();
    } catch (e) {
      setError(errorMessage(e));
      setBusy(false);
    }
  };

  return (
    <div className="space-y-3 rounded-xl border border-line p-3">
      <div className="grid gap-3 sm:grid-cols-2">
        <label className="space-y-1 text-xs text-slate-400">
          <span>Fit name (optional: taken from the EFT)</span>
          <input
            className={`${input} w-full`}
            value={name}
            maxLength={100}
            onChange={(e) => setName(e.target.value)}
          />
        </label>
        <label className="space-y-1 text-xs text-slate-400">
          <span>Role</span>
          <input
            className={`${input} w-full`}
            value={role}
            maxLength={50}
            list="doctrine-roles"
            onChange={(e) => setRole(e.target.value)}
            placeholder="DPS, Logistics, Tackle…"
          />
          <datalist id="doctrine-roles">
            {[
              "DPS",
              "Logistics",
              "Tackle",
              "Support",
              "Booster",
              "Scout",
              "FC",
            ].map((r) => (
              <option key={r} value={r} />
            ))}
          </datalist>
        </label>
      </div>
      <div className="flex flex-wrap items-center gap-2 text-xs text-slate-400">
        <span>From your fittings in game:</span>
        {readers.length > 0 ? (
          <>
            <select
              className={input}
              value={from}
              onChange={(e) => {
                const c = readers.find(
                  (x) => String(x.character_id) === e.target.value,
                );
                if (c) setFrom(c.character_id);
              }}
              aria-label="Character"
            >
              {readers.map((c) => (
                <option key={c.character_id} value={c.character_id}>
                  {c.character_name}
                </option>
              ))}
            </select>
            <button
              className={button}
              disabled={loadingGame}
              onClick={loadGame}
            >
              Load fittings
            </button>
          </>
        ) : (
          <ShareFittings characters={characters} onDone={() => {}} />
        )}
      </div>
      {game && (
        <select
          className={`${input} w-full`}
          defaultValue=""
          onChange={(e) => {
            const g = game[Number(e.target.value)];
            if (g) {
              setEft(g.eft);
              if (!name) setName(g.name);
            }
          }}
          aria-label="Saved fitting"
        >
          <option value="" disabled>
            {game.length === 0
              ? "No saved fittings"
              : `Pick one of ${game.length} saved fittings`}
          </option>
          {game.map((g, i) => (
            <option key={i} value={i}>
              {g.ship_name}: {g.name}
            </option>
          ))}
        </select>
      )}
      <label className="block space-y-1 text-xs text-slate-400">
        <span>EFT (in EVE's fitting window: Save, then Copy to clipboard)</span>
        <textarea
          className={`${input} h-56 w-full font-mono text-xs`}
          value={eft}
          onChange={(e) => setEft(e.target.value)}
          placeholder={"[Ferox, Fleet Ferox]\nDamage Control II\n…"}
          spellCheck={false}
        />
      </label>
      {error && <Note>{error}</Note>}
      <div className="flex items-center gap-3">
        <button
          className={primary}
          disabled={busy || !eft.trim()}
          onClick={submit}
        >
          {fit ? "Save fit" : "Add fit"}
        </button>
        <button
          className="text-xs text-slate-400 hover:text-slate-100"
          onClick={onDone}
        >
          Cancel
        </button>
      </div>
    </div>
  );
}

function FitPanel({
  id,
  doctrineId,
  characters,
  onChanged,
}: {
  id: string;
  doctrineId: string;
  characters: MyCharacter[];
  onChanged: () => void;
}) {
  const [detail, setDetail] = useState<FitDetail | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [editing, setEditing] = useState(false);
  const [copied, setCopied] = useState(false);
  const [pilots, setPilots] = useState<PilotsView | null>(null);
  const writers = characters.filter((c) => c.can_write);
  const [to, setTo] = useState(writers[0]?.character_id ?? 0);
  const [saved, setSaved] = useState<string | null>(null);

  const load = useCallback(() => {
    apiGet<FitDetail>(`/api/v1/doctrines/fits/${id}`)
      .then(setDetail)
      .catch((e) => setError(errorMessage(e)));
  }, [id]);
  useEffect(load, [load]);

  if (error) return <Note>{error}</Note>;
  if (!detail) return <Loading />;
  const f = detail.fit;
  const skillName = (sid: number) =>
    detail.skills.find((s) => s.skill_id === sid)?.name ?? `Skill ${sid}`;

  const copy = async () => {
    await navigator.clipboard.writeText(f.eft);
    setCopied(true);
    setTimeout(() => setCopied(false), 2000);
  };
  const saveToGame = async () => {
    setSaved(null);
    setError(null);
    try {
      await apiSend("POST", `/api/v1/doctrines/fits/${id}/save`, {
        character_id: to,
      });
      const who = writers.find((c) => c.character_id === to);
      setSaved(`Saved to ${who?.character_name ?? "your"} fittings in EVE.`);
    } catch (e) {
      setError(errorMessage(e));
    }
  };
  const remove = async () => {
    if (!confirm(`Delete the fit "${f.name}"?`)) return;
    try {
      await apiSend("DELETE", `/api/v1/doctrines/fits/${id}`);
      onChanged();
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  if (editing)
    return (
      <FitEditor
        doctrineId={doctrineId}
        fit={f}
        characters={characters}
        onDone={() => {
          setEditing(false);
          onChanged();
        }}
      />
    );

  return (
    <div className="space-y-4 rounded-xl border border-line p-3">
      <div className="flex flex-wrap items-center gap-2">
        <span className="font-medium text-slate-100">{f.name}</span>
        <span className="text-xs text-slate-500">
          {f.ship_name}
          {f.role && ` · ${f.role}`}
        </span>
        <span className="flex-1" />
        <button className={button} onClick={copy}>
          {copied ? (
            <Check className="h-3.5 w-3.5" />
          ) : (
            <Copy className="h-3.5 w-3.5" />
          )}
          {copied ? "Copied" : "Copy EFT"}
        </button>
        {detail.can_manage && (
          <>
            <button className={button} onClick={() => setEditing(true)}>
              <Pencil className="h-3.5 w-3.5" /> Edit
            </button>
            <button className={button} onClick={remove}>
              <Trash2 className="h-3.5 w-3.5" /> Delete
            </button>
          </>
        )}
      </div>

      <div className="grid gap-4 lg:grid-cols-2">
        <pre className="max-h-80 overflow-auto rounded-lg bg-surface p-3 font-mono text-xs text-slate-300">
          {f.eft}
        </pre>
        <div className="space-y-3">
          <div className="space-y-1">
            <h3 className="text-xs font-medium uppercase tracking-wide text-slate-500">
              Your characters
            </h3>
            {detail.mine.map((c) => (
              <div key={c.character_id} className="text-sm">
                <div className="flex items-center gap-2">
                  <img
                    src={evePortrait("characters", c.character_id, 32)}
                    alt=""
                    className="h-5 w-5 rounded-full"
                  />
                  <span className="text-slate-200">{c.character_name}</span>
                  {!c.shares_skills ? (
                    <span className="text-xs text-slate-500">
                      doesn't share Skills & clones
                    </span>
                  ) : c.missing.length === 0 ? (
                    <span className="text-xs text-emerald-300">can fly it</span>
                  ) : (
                    <span className="text-xs text-amber-300">
                      {c.missing.length} skill
                      {c.missing.length === 1 ? "" : "s"} short
                    </span>
                  )}
                </div>
                {c.missing.length > 0 && (
                  <ul className="ml-7 text-xs text-slate-400">
                    {c.missing.map(([sid, have, need]) => (
                      <li key={sid}>
                        {skillName(sid)}: {ROMAN[have] ?? have} →{" "}
                        {ROMAN[need] ?? need}
                      </li>
                    ))}
                  </ul>
                )}
              </div>
            ))}
          </div>
          <div className="flex flex-wrap items-center gap-2 text-xs text-slate-400">
            <span>Save to your fittings in EVE:</span>
            {writers.length > 0 ? (
              <>
                <select
                  className={input}
                  value={to}
                  onChange={(e) => {
                    const c = writers.find(
                      (x) => String(x.character_id) === e.target.value,
                    );
                    if (c) setTo(c.character_id);
                  }}
                  aria-label="Character"
                >
                  {writers.map((c) => (
                    <option key={c.character_id} value={c.character_id}>
                      {c.character_name}
                    </option>
                  ))}
                </select>
                <button className={button} onClick={saveToGame}>
                  <Save className="h-3.5 w-3.5" /> Save
                </button>
              </>
            ) : (
              <ShareFittings characters={characters} onDone={onChanged} />
            )}
          </div>
          {saved && <Note>{saved}</Note>}
        </div>
      </div>

      <FitStats id={id} />

      <details>
        <summary className="cursor-pointer text-xs text-slate-400">
          Skills needed ({detail.skills.length})
        </summary>
        <div className="mt-2 grid gap-x-6 text-xs text-slate-300 sm:grid-cols-2 lg:grid-cols-3">
          {detail.skills.map((s) => (
            <span key={s.skill_id}>
              {s.name ?? `Skill ${s.skill_id}`} {ROMAN[s.level] ?? s.level}
            </span>
          ))}
        </div>
      </details>

      {detail.can_see_pilots && (
        <div className="space-y-2">
          {!pilots ? (
            <button
              className={button}
              onClick={() =>
                apiGet<PilotsView>(`/api/v1/doctrines/fits/${id}/pilots`)
                  .then(setPilots)
                  .catch((e) => setError(errorMessage(e)))
              }
            >
              <Users className="h-3.5 w-3.5" /> Who can fly it
            </button>
          ) : (
            <>
              <p className="text-xs text-slate-400">
                {pilots.can_fly.length} of {pilots.checked} member characters
                that share skills can fly it.
                {pilots.not_shared > 0 &&
                  ` ${pilots.not_shared} don't share skills.`}
              </p>
              {pilots.can_fly.length > 0 && (
                <table className="w-full text-sm">
                  <thead>
                    <tr>
                      <th className={th}>Pilot (main)</th>
                      <th className={th}>Character</th>
                    </tr>
                  </thead>
                  <tbody>
                    {pilots.can_fly.map((p) => (
                      <tr key={p.character_id}>
                        <td className={td}>{p.main_name}</td>
                        <td className={td}>{p.character_name}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
            </>
          )}
        </div>
      )}
    </div>
  );
}

const whole = (n: number) => Math.round(n).toLocaleString();
const one = (n: number) =>
  n.toLocaleString(undefined, {
    minimumFractionDigits: 1,
    maximumFractionDigits: 1,
  });
const pct = (n: number) => `${Math.round(n * 100)}%`;
const minSec = (s: number) => {
  const m = Math.floor(s / 60);
  const r = Math.round(s % 60);
  return m > 0 ? `${m}m ${String(r).padStart(2, "0")}s` : `${r}s`;
};
const km = (m: number) => `${one(m / 1000)} km`;
const RESISTS = ["EM", "Thermal", "Kinetic", "Explosive"];
const LOCK_LABELS = ["frigate", "cruiser", "battleship"];
const RESIST_TINT = [
  "text-sky-300",
  "text-rose-300",
  "text-slate-300",
  "text-amber-300",
];

function StatGroup({
  title,
  children,
}: {
  title: string;
  children: ReactNode;
}) {
  return (
    <div className="space-y-1 rounded-lg bg-surface p-2">
      <h4 className="text-[11px] font-medium uppercase tracking-wide text-slate-500">
        {title}
      </h4>
      <dl className="space-y-0.5 text-xs">{children}</dl>
    </div>
  );
}

function Stat({ label, value }: { label: string; value: ReactNode }) {
  return (
    <div className="flex justify-between gap-3">
      <dt className="text-slate-400">{label}</dt>
      <dd className="text-right tabular-nums text-slate-200">{value}</dd>
    </div>
  );
}

function UseStat({
  label,
  use,
  fmt = one,
}: {
  label: string;
  use: Use;
  fmt?: (n: number) => string;
}) {
  const over = use.used > use.total + 1e-6;
  return (
    <Stat
      label={label}
      value={
        <span className={over ? "text-amber-300" : undefined}>
          {fmt(use.used)} / {fmt(use.total)}
        </span>
      }
    />
  );
}

const RESIST_SHORT = ["EM", "Th", "Ki", "Ex"];

/** Column labels for the layer rows below it. */
function LayerHeader() {
  return (
    <div className="flex items-center justify-between gap-2 text-[11px] text-slate-500">
      <span />
      <span className="flex gap-2">
        {RESIST_SHORT.map((r, i) => (
          <span key={r} className="w-9 text-right" title={RESISTS[i]}>
            {r}
          </span>
        ))}
        <span className="w-14 text-right" title="Hit points">
          HP
        </span>
        <span
          className="w-14 text-right"
          title="Effective hit points: HP against even damage, after resists"
        >
          EHP
        </span>
      </span>
    </div>
  );
}

function LayerRow({ name, layer }: { name: string; layer: Layer }) {
  return (
    <div className="flex items-center justify-between gap-2">
      <dt className="text-slate-400">{name}</dt>
      <dd className="flex gap-2 tabular-nums">
        {layer.resists.map((r, i) => (
          <span
            key={i}
            className={`w-9 text-right ${RESIST_TINT[i]}`}
            title={`${RESISTS[i]} resistance`}
          >
            {pct(r)}
          </span>
        ))}
        <span className="w-14 text-right text-slate-200">
          {whole(layer.hp)}
        </span>
        <span className="w-14 text-right text-slate-400">
          {whole(layer.ehp)}
        </span>
      </dd>
    </div>
  );
}

/** Column labels for the repair rows below it. */
function RepairHeader() {
  return (
    <div className="flex items-center justify-between gap-2 pt-1 text-[11px] text-slate-500">
      <span>Repairs, per second</span>
      <span className="flex gap-2">
        <span className="w-14 text-right" title="Hit points a second">
          HP/s
        </span>
        <span
          className="w-14 text-right"
          title="Effective hit points a second, against even damage"
        >
          EHP/s
        </span>
      </span>
    </div>
  );
}

function RepairRow({
  name,
  rate,
  title,
}: {
  name: string;
  rate: Rate;
  title?: string;
}) {
  const none = rate.hp <= 0;
  return (
    <div className="flex items-center justify-between gap-2" title={title}>
      <dt className="text-slate-400">{name}</dt>
      <dd className="flex gap-2 tabular-nums">
        <span
          className={`w-14 text-right ${none ? "text-slate-600" : "text-slate-200"}`}
        >
          {none ? "–" : one(rate.hp)}
        </span>
        <span className="w-14 text-right text-slate-400">
          {none ? "–" : one(rate.ehp)}
        </span>
      </dd>
    </div>
  );
}

const STATES: { state: ModuleState; label: string; title: string }[] = [
  { state: "offline", label: "Off", title: "Offline" },
  { state: "online", label: "On", title: "Online, not running" },
  { state: "active", label: "Run", title: "Active" },
  { state: "overload", label: "Heat", title: "Overheated" },
];
const RANK: Record<ModuleState, number> = {
  offline: 0,
  online: 1,
  active: 2,
  overload: 3,
};
const SLOT_TITLES: [SimItem["slot"], string][] = [
  ["high", "High slots"],
  ["mid", "Mid slots"],
  ["low", "Low slots"],
  ["rig", "Rigs"],
  ["subsystem", "Subsystems"],
  ["service", "Service slots"],
  ["drone", "Drones"],
  ["fighter", "Fighters"],
];

const settingsOf = (items: SimItem[]): SimSetting[] =>
  items.map((i) => ({
    state: i.state,
    charge: i.charge,
    launched: i.launched,
  }));

/** Drones a stack can put in space, or squadrons a fighter stack can. */
const launchable = (item: SimItem) =>
  item.squadron !== null
    ? Math.ceil(item.quantity / item.squadron)
    : item.quantity;

/** One module, drone stack or fighter stack, with what can be changed about it. */
function SimRow({
  item,
  setting,
  onChange,
}: {
  item: SimItem;
  setting: SimSetting;
  onChange: (s: SimSetting) => void;
}) {
  const states = STATES.filter((s) => RANK[s.state] <= RANK[item.max_state]);
  return (
    <li className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1 py-0.5">
      <span className="flex min-w-0 items-center gap-1.5">
        <img
          src={typeIcon(item.type_id)}
          alt=""
          loading="lazy"
          className="h-5 w-5 shrink-0 rounded"
        />
        <span
          className={`truncate ${setting.state === "offline" || setting.launched === 0 ? "text-slate-500" : "text-slate-200"}`}
        >
          {item.name}
        </span>
      </span>
      <span className="flex flex-wrap items-center gap-1.5">
        {item.charges.length > 0 && (
          <select
            className={`${input} max-w-[14rem] py-0.5 text-xs`}
            value={setting.charge ?? ""}
            onChange={(e) =>
              onChange({
                ...setting,
                charge: e.target.value === "" ? null : Number(e.target.value),
              })
            }
            aria-label={`Charge in ${item.name}`}
          >
            <option value="">No charge</option>
            {item.charges.map((c) => (
              <option key={c.type_id} value={c.type_id}>
                {c.name}
              </option>
            ))}
          </select>
        )}
        {item.launched !== null ? (
          <label className="flex items-center gap-1 text-slate-400">
            {item.squadron !== null ? "squadrons in space" : "in space"}
            <select
              className={`${input} py-0.5 text-xs`}
              value={setting.launched ?? 0}
              onChange={(e) =>
                onChange({ ...setting, launched: Number(e.target.value) })
              }
              aria-label={`${item.name} ${item.squadron !== null ? "squadrons" : ""} in space`}
            >
              {Array.from({ length: launchable(item) + 1 }, (_, n) => (
                <option key={n} value={n}>
                  {n}
                </option>
              ))}
            </select>
            {item.squadron !== null
              ? `of ${launchable(item)} (${item.quantity} fighters, ${item.squadron} a squadron)`
              : `of ${item.quantity}`}
          </label>
        ) : (
          states.length > 1 &&
          item.slot !== "rig" && (
            <span
              className="inline-flex overflow-hidden rounded border border-slate-700"
              role="group"
              aria-label={`State of ${item.name}`}
            >
              {states.map((s) => (
                <button
                  key={s.state}
                  type="button"
                  title={s.title}
                  aria-pressed={setting.state === s.state}
                  onClick={() => onChange({ ...setting, state: s.state })}
                  className={`px-1.5 py-0.5 text-[11px] ${
                    setting.state === s.state
                      ? s.state === "overload"
                        ? "bg-amber-600/40 text-amber-100"
                        : "bg-sky-600/40 text-sky-100"
                      : "text-slate-400 hover:bg-slate-700/50"
                  }`}
                >
                  {s.label}
                </button>
              ))}
            </span>
          )
        )}
      </span>
    </li>
  );
}

/** The fit's modules and drones, set the way the stats are worked out. */
function SimPanel({
  items,
  settings,
  onChange,
  onReset,
  busy,
}: {
  items: SimItem[];
  settings: SimSetting[];
  onChange: (i: number, s: SimSetting) => void;
  onReset: () => void;
  busy: boolean;
}) {
  return (
    <div className="space-y-1 rounded-lg bg-surface p-2 text-xs">
      <div className="flex items-center justify-between gap-2">
        <h4 className="text-[11px] font-medium uppercase tracking-wide text-slate-500">
          Modules, ammo and drones
        </h4>
        <span className="flex items-center gap-2">
          {busy && <span className="text-slate-500">Updating…</span>}
          <button
            type="button"
            className="text-sky-300 hover:underline"
            onClick={onReset}
          >
            Reset
          </button>
        </span>
      </div>
      {SLOT_TITLES.map(([slot, title]) => {
        const rows = items
          .map((item, i) => ({ item, i }))
          .filter((r) => r.item.slot === slot);
        if (rows.length === 0) return null;
        return (
          <div key={slot}>
            <h5 className="mt-1 text-[11px] text-slate-500">{title}</h5>
            <ul className="divide-y divide-slate-800">
              {rows.map(({ item, i }) => (
                <SimRow
                  key={i}
                  item={item}
                  setting={settings[i]}
                  onChange={(s) => onChange(i, s)}
                />
              ))}
            </ul>
          </div>
        );
      })}
    </div>
  );
}

/** One select per implant or booster slot, for the profile shown. */
function AugmentPanel({
  catalog,
  chosen,
  onChange,
}: {
  catalog: AugmentsView;
  chosen: number[];
  onChange: (next: number[]) => void;
}) {
  const groups: [string, string, AugmentSlot[]][] = [
    ["implants", "Implants", catalog.implants ?? []],
    ["boosters", "Boosters and consumables", catalog.boosters ?? []],
  ];
  return (
    <div className="space-y-1 rounded-lg bg-surface p-2 text-xs">
      {groups.map(([key, title, slots]) => (
        <div key={key}>
          <h4 className="text-[11px] font-medium uppercase tracking-wide text-slate-500">
            {title}
          </h4>
          <ul className="divide-y divide-slate-800">
            {slots.map((slot) => {
              const ids = new Set(slot.choices.map((c) => c.type_id));
              const current = chosen.find((c) => ids.has(c)) ?? 0;
              return (
                <li
                  key={slot.slot}
                  className="flex items-center justify-between gap-2 py-0.5"
                >
                  <span className="shrink-0 text-slate-500">
                    Slot {slot.slot}
                  </span>
                  <select
                    className={`${input} min-w-0 max-w-[22rem] flex-1 py-0.5`}
                    value={current}
                    aria-label={`${title} slot ${slot.slot}`}
                    onChange={(e) => {
                      const pick = Number(e.target.value);
                      const rest = chosen.filter((c) => !ids.has(c));
                      onChange(pick ? [...rest, pick] : rest);
                    }}
                  >
                    <option value={0}>Empty</option>
                    {slot.choices.map((c) => (
                      <option key={c.type_id} value={c.type_id}>
                        {c.name}
                      </option>
                    ))}
                  </select>
                </li>
              );
            })}
          </ul>
        </div>
      ))}
    </div>
  );
}

/** Ship stats from the fit simulator (docs/design/fit-simulator.md). */
function FitStats({ id }: { id: string }) {
  const [view, setView] = useState<StatsView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [pick, setPick] = useState(0);
  /** The fit as the simulator sets it up, for Reset. */
  const [defaults, setDefaults] = useState<SimSetting[]>([]);
  const [settings, setSettings] = useState<SimSetting[]>([]);
  const [overrides, setOverrides] = useState<AugmentOverrides>({});
  const [catalog, setCatalog] = useState<AugmentsView | null>(null);
  const [busy, setBusy] = useState(false);
  const latest = useRef(0);

  useEffect(() => {
    apiGet<AugmentsView>("/api/v1/doctrines/augments")
      .then(setCatalog)
      .catch(() => setCatalog(null));
  }, []);

  useEffect(() => {
    setView(null);
    setPick(0);
    setError(null);
    setOverrides({});
    latest.current += 1;
    apiGet<StatsView>(`/api/v1/doctrines/fits/${id}/stats`)
      .then((v) => {
        setView(v);
        setDefaults(settingsOf(v.items));
        setSettings(settingsOf(v.items));
      })
      .catch((e) => setError(errorMessage(e)));
  }, [id]);

  /** Sends the settings; only the answer to the last one sent is shown. */
  const simulate = (
    next: SimSetting[],
    nextOverrides: AugmentOverrides = overrides,
  ) => {
    setSettings(next);
    setOverrides(nextOverrides);
    const n = ++latest.current;
    setBusy(true);
    apiSend<StatsView>("POST", `/api/v1/doctrines/fits/${id}/stats`, {
      items: next,
      augments: Object.entries(nextOverrides).map(([key, types]) => ({
        character_id: key === "all-v" ? null : Number(key),
        types,
      })),
    })
      .then((v) => {
        if (n !== latest.current || !v) return;
        setView(v);
        setSettings(settingsOf(v.items));
      })
      .catch((e) => {
        if (n === latest.current) setError(errorMessage(e));
      })
      .finally(() => {
        if (n === latest.current) setBusy(false);
      });
  };

  const heading = (
    <h3 className="text-xs font-medium uppercase tracking-wide text-slate-500">
      Ship stats
    </h3>
  );
  if (error)
    return (
      <div className="space-y-1">
        {heading}
        <Note>{error}</Note>
      </div>
    );
  if (!view)
    return (
      <div className="space-y-1">
        {heading}
        <Loading />
      </div>
    );
  if (!view.available)
    return (
      <div className="space-y-1">
        {heading}
        <p className="text-xs text-slate-400">
          The fit simulator is still fetching its data. Check back in a few
          minutes.
        </p>
      </div>
    );
  if (view.error)
    return (
      <div className="space-y-1">
        {heading}
        <Note>{view.error}</Note>
      </div>
    );

  const profile = view.profiles[pick] ?? view.profiles[0];
  const s = profile?.stats;
  return (
    <div className="space-y-2">
      <div className="flex flex-wrap items-center gap-2">
        {heading}
        <select
          className={input}
          value={pick}
          onChange={(e) => setPick(Number(e.target.value))}
          aria-label="Skills to simulate with"
        >
          {view.profiles.map((p, i) => (
            <option key={p.character_id ?? "all-v"} value={i}>
              {p.name}
              {p.shares_skills ? "" : " (skills not shared)"}
            </option>
          ))}
        </select>
        <span className="text-[11px] text-slate-500">
          Modules, implants and boosters as set below (a character starts with
          its active clone's implants), no fleet boosts, even damage. Data{" "}
          {view.data_version}, by EVEShip.fit.
        </span>
      </div>
      <div className="@container">
        <div className="grid items-start gap-2 @4xl:grid-cols-2">
          <div className="space-y-2">
            {view.items.length > 0 && settings.length === view.items.length && (
              <SimPanel
                items={view.items}
                settings={settings}
                busy={busy}
                onChange={(i, next) =>
                  simulate(settings.map((s, j) => (j === i ? next : s)))
                }
                onReset={() => simulate(defaults, {})}
              />
            )}
            {catalog?.available && profile?.shares_skills && (
              <AugmentPanel
                catalog={catalog}
                chosen={profile.augments}
                onChange={(next) =>
                  simulate(settings, {
                    ...overrides,
                    [profileKey(profile.character_id)]: next,
                  })
                }
              />
            )}
          </div>
          {!s ? (
            <p className="text-xs text-slate-400">
              {profile?.name} doesn't share Skills & clones, so there's nothing
              to simulate with.
            </p>
          ) : (
            <div className="space-y-2">
              <div className="grid gap-2 sm:grid-cols-2">
                <StatGroup title="Damage">
                  <Stat label="DPS" value={one(s.dps)} />
                  {s.drone_dps > 0 && (
                    <Stat label="of which drones" value={one(s.drone_dps)} />
                  )}
                  {s.fighter_dps > 0 && (
                    <Stat
                      label="of which fighters"
                      value={one(s.fighter_dps)}
                    />
                  )}
                  <Stat label="Volley" value={whole(s.volley)} />
                  {s.drone_bandwidth.total > 0 && (
                    <>
                      <UseStat
                        label="Drones in space"
                        use={s.drones}
                        fmt={whole}
                      />
                      <UseStat
                        label="Drone bandwidth"
                        use={s.drone_bandwidth}
                        fmt={whole}
                      />
                    </>
                  )}
                  {s.fighter_tubes.total > 0 && (
                    <>
                      <UseStat
                        label="Squadrons in space"
                        use={s.fighter_tubes}
                        fmt={whole}
                      />
                      <UseStat
                        label="Fighter bay, m³"
                        use={s.fighter_bay}
                        fmt={whole}
                      />
                    </>
                  )}
                </StatGroup>
                <StatGroup title="Tank">
                  <Stat label="EHP" value={whole(s.ehp)} />
                  <LayerHeader />
                  <LayerRow name="Shield" layer={s.shield} />
                  <LayerRow name="Armour" layer={s.armor} />
                  <LayerRow name="Hull" layer={s.hull} />
                  <RepairHeader />
                  <RepairRow
                    name="Shield boost"
                    rate={s.repairs.shield_boost}
                  />
                  <RepairRow name="Armour repair" rate={s.repairs.armor} />
                  <RepairRow name="Hull repair" rate={s.repairs.hull} />
                  <RepairRow
                    name="Passive shield"
                    rate={s.repairs.passive_shield}
                    title="The shield's own recharge at its fastest, around a quarter full"
                  />
                </StatGroup>
                <StatGroup title="Capacitor">
                  <Stat label="Capacity" value={`${whole(s.capacitor)} GJ`} />
                  <Stat label="Recharge" value={minSec(s.capacitor_recharge)} />
                  <Stat
                    label="As set"
                    value={
                      s.capacitor_stable !== null ? (
                        <span className="text-emerald-300">
                          stable at {Math.round(s.capacitor_stable)}%
                        </span>
                      ) : (
                        <span className="text-amber-300">
                          lasts {minSec(s.capacitor_lasts ?? 0)}
                        </span>
                      )
                    }
                  />
                </StatGroup>
                <StatGroup title="Navigation">
                  <Stat
                    label="Top speed"
                    value={`${whole(s.max_velocity)} m/s`}
                  />
                  <Stat label="Align time" value={`${one(s.align_time)} s`} />
                  <Stat
                    label="Signature"
                    value={`${whole(s.signature_radius)} m`}
                  />
                </StatGroup>
                <StatGroup title="Targeting">
                  <Stat label="Lock range" value={km(s.lock_range)} />
                  <Stat
                    label="Scan resolution"
                    value={`${Math.floor(s.scan_resolution).toLocaleString()} mm`}
                  />
                  <Stat
                    label="Max targets"
                    value={
                      s.max_targets < s.ship_max_targets ? (
                        <span title="What these skills can lock; EVE's fitting window shows the ship's limit">
                          {whole(s.max_targets)} (ship{" "}
                          {whole(s.ship_max_targets)})
                        </span>
                      ) : (
                        whole(s.ship_max_targets)
                      )
                    }
                  />
                  {view.lock_targets.map((sig, i) => (
                    <Stat
                      key={sig}
                      label={`Lock time, ${LOCK_LABELS[i]} (${sig} m)`}
                      value={`${one(s.lock_times[i])} s`}
                    />
                  ))}
                </StatGroup>
                <StatGroup title="Fitting">
                  <UseStat label="CPU" use={s.cpu} />
                  <UseStat label="Powergrid" use={s.powergrid} />
                  <UseStat label="Calibration" use={s.calibration} />
                </StatGroup>
              </div>
              {s.problems.length > 0 && (
                <ul className="space-y-0.5 text-xs text-amber-300">
                  {s.problems.map((p, i) => (
                    <li key={i}>{p}</li>
                  ))}
                </ul>
              )}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
