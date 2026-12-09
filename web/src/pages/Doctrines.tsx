// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useCallback, useEffect, useState } from "react";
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
