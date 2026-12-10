// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

// Smart group rules editor (docs/design/smart-groups.md). Mirrors `Rule` in
// crates/core-api/src/smart_groups.rs. The editor handles "all of" / "any of" a list of
// conditions, each of which can be negated; deeper trees are shown read-only.

import { useEffect, useState } from "react";
import { Check, Eye, Loader2, Plus, Search, Trash2, X } from "lucide-react";
import { apiGet, apiSend, errorMessage } from "../lib/api";

type Leaf =
  | { kind: "affiliation"; characters: "main" | "any"; corporations: number[]; alliances: number[]; factions: number[] }
  | { kind: "fully_shared" }
  | { kind: "in_group"; group: string }
  | { kind: "in_state"; states: string[] }
  | { kind: "paps"; count: number; days: number }
  | { kind: "discord" };
type Rule = { all: Rule[] } | { any: Rule[] } | { not: Rule } | Leaf;

interface Condition {
  negate: boolean;
  leaf: Leaf;
}

interface RulesView {
  rule: Rule | null;
  description: string | null;
  grace_days: number;
  kind: string;
  checked_at: string | null;
}

interface Pilot {
  account_id: string;
  name: string;
}
interface Preview {
  description: string | null;
  passing: number;
  added: Pilot[];
  removed: Pilot[];
  grace: Pilot[];
  manual_not_matching: Pilot[];
}

interface LookupHit {
  id: number;
  name: string;
  category: "corporation" | "alliance" | "faction";
}

interface Named {
  id: string;
  name: string;
}

const input =
  "w-full rounded-md border border-line bg-canvas px-2.5 py-1.5 text-sm text-slate-100 placeholder:text-slate-600 focus:border-accent focus:outline-none";
const primaryBtn =
  "inline-flex items-center gap-1.5 rounded-md bg-accent px-3.5 py-1.5 text-xs font-semibold text-canvas hover:brightness-110 disabled:cursor-not-allowed disabled:opacity-40";
const ghostBtn =
  "inline-flex items-center gap-1.5 rounded-md border border-line px-3 py-1.5 text-xs text-slate-200 hover:border-slate-600 disabled:opacity-40";

const LEAF_LABEL: Record<Leaf["kind"], string> = {
  affiliation: "In a corporation, alliance or faction",
  fully_shared: "Fully shared",
  in_group: "Member of a group",
  in_state: "In a State",
  paps: "PAPs",
  discord: "Discord linked",
};

const fresh = (kind: Leaf["kind"], groups: Named[], states: Named[]): Leaf => {
  switch (kind) {
    case "affiliation":
      return { kind, characters: "any", corporations: [], alliances: [], factions: [] };
    case "in_group":
      return { kind, group: groups[0]?.id ?? "" };
    case "in_state":
      return { kind, states: states[0] ? [states[0].id] : [] };
    case "paps":
      return { kind, count: 1, days: 30 };
    default:
      return { kind } as Leaf;
  }
};

const isLeaf = (r: Rule): r is Leaf => "kind" in r;

/** The editor's flat form of a rule, or null when the tree is deeper than it handles. */
function flatten(rule: Rule | null): { mode: "all" | "any"; list: Condition[] } | null {
  if (!rule) return { mode: "all", list: [] };
  const cond = (r: Rule): Condition | null => {
    if (isLeaf(r)) return { negate: false, leaf: r };
    if ("not" in r && isLeaf(r.not)) return { negate: true, leaf: r.not };
    return null;
  };
  const parts = "all" in rule ? rule.all : "any" in rule ? rule.any : [rule];
  const list = parts.map(cond);
  if (list.some((c) => c === null)) return null;
  return { mode: "any" in rule ? "any" : "all", list: list as Condition[] };
}

function build(mode: "all" | "any", list: Condition[]): Rule | null {
  if (!list.length) return null;
  const parts: Rule[] = list.map((c) => (c.negate ? { not: c.leaf } : c.leaf));
  return mode === "all" ? { all: parts } : { any: parts };
}

export function GroupRules({ groupId, kind, groups, states }: { groupId: string; kind: string; groups: Named[]; states: Named[] }) {
  const [view, setView] = useState<RulesView | null>(null);
  const [mode, setMode] = useState<"all" | "any">("all");
  const [list, setList] = useState<Condition[]>([]);
  const [tooDeep, setTooDeep] = useState(false);
  const [grace, setGrace] = useState(0);
  const [names, setNames] = useState<Record<number, string>>({});
  const [preview, setPreview] = useState<Preview | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState<string | null>(null);
  const otherGroups = groups.filter((g) => g.id !== groupId);

  useEffect(() => {
    let live = true;
    apiGet<RulesView>(`/api/v1/admin/groups/${groupId}/rules`)
      .then(async (v) => {
        if (!live) return;
        setView(v);
        setGrace(v.grace_days);
        const flat = flatten(v.rule);
        setTooDeep(flat === null);
        if (flat) {
          setMode(flat.mode);
          setList(flat.list);
          const ids = flat.list.flatMap((c) =>
            c.leaf.kind === "affiliation" ? [...c.leaf.corporations, ...c.leaf.alliances, ...c.leaf.factions] : [],
          );
          if (ids.length) {
            const found = await apiGet<Record<string, { name: string }>>(`/api/v1/universe/names?ids=${ids.join(",")}`).catch(() => ({}));
            if (live) setNames(Object.fromEntries(Object.entries(found).map(([k, v]) => [Number(k), v.name])));
          }
        }
      })
      .catch((e) => live && setError(errorMessage(e)));
    return () => {
      live = false;
    };
  }, [groupId]);

  const rule = build(mode, list);
  const body = { rule, grace_days: grace };
  const update = (i: number, c: Condition) => {
    setPreview(null);
    setList((l) => l.map((x, j) => (j === i ? c : x)));
  };

  const run = async (what: "preview" | "save") => {
    setBusy(true);
    setError(null);
    setSaved(null);
    try {
      if (what === "preview") {
        setPreview(await apiSend<Preview>("POST", `/api/v1/admin/groups/${groupId}/rules/preview`, body));
      } else {
        const r = await apiSend<{ added: string[]; removed: string[]; grace_started: string[] }>(
          "PUT",
          `/api/v1/admin/groups/${groupId}/rules`,
          body,
        );
        setPreview(null);
        setSaved(r ? `Saved. ${r.added.length} added, ${r.removed.length} removed, ${r.grace_started.length} in grace.` : "Saved.");
      }
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  if (!view) return error ? <p className="text-xs text-red-300">{error}</p> : <Loader2 className="h-4 w-4 animate-spin text-slate-500" />;

  if (tooDeep)
    return (
      <div className="space-y-2 text-sm text-slate-300">
        <p>{view.description}</p>
        <p className="text-xs text-slate-500">These rules nest deeper than this editor shows. Change them through the API.</p>
      </div>
    );

  const auto = kind === "auto";
  return (
    <div className="space-y-3">
      <p className="text-xs text-slate-500">
        {auto
          ? "Sovrel adds every pilot who passes these rules and whose State is eligible, and removes those who stop passing."
          : "Pilots must pass these rules to join or be approved, and are removed when they stop passing."}{" "}
        Pilots a manager added by hand stay either way; the member list flags them.
      </p>

      {list.length > 1 && (
        <div className="flex gap-1.5 text-xs">
          {(["all", "any"] as const).map((m) => (
            <button
              key={m}
              type="button"
              onClick={() => {
                setMode(m);
                setPreview(null);
              }}
              className={`rounded-full border px-3 py-1 ${mode === m ? "border-accent bg-accent/15 text-accent" : "border-line text-slate-400"}`}
            >
              {m === "all" ? "Pass all of these" : "Pass any of these"}
            </button>
          ))}
        </div>
      )}

      <ul className="space-y-2">
        {list.map((c, i) => (
          <li key={i} className="space-y-2 rounded-lg border border-line bg-canvas/50 p-3">
            <div className="flex items-center justify-between gap-2">
              <span className="text-sm font-semibold text-slate-100">{LEAF_LABEL[c.leaf.kind]}</span>
              <div className="flex items-center gap-2">
                <label className="flex items-center gap-1 text-xs text-slate-400">
                  <input type="checkbox" checked={c.negate} onChange={(e) => update(i, { ...c, negate: e.target.checked })} /> Must not
                </label>
                <button
                  type="button"
                  aria-label="Remove condition"
                  onClick={() => {
                    setPreview(null);
                    setList((l) => l.filter((_, j) => j !== i));
                  }}
                  className="text-slate-500 hover:text-red-300"
                >
                  <Trash2 className="h-3.5 w-3.5" />
                </button>
              </div>
            </div>
            <LeafFields
              leaf={c.leaf}
              names={names}
              groups={otherGroups}
              states={states}
              onName={(id, name) => setNames((n) => ({ ...n, [id]: name }))}
              onChange={(leaf) => update(i, { ...c, leaf })}
            />
          </li>
        ))}
      </ul>

      <AddCondition
        onAdd={(k) => {
          setPreview(null);
          setList((l) => [...l, { negate: false, leaf: fresh(k, otherGroups, states) }]);
        }}
        canGroup={otherGroups.length > 0}
      />

      <label className="flex items-center gap-2 text-xs text-slate-400">
        Grace before removal
        <input
          type="number"
          min={0}
          max={30}
          value={grace}
          onChange={(e) => {
            setPreview(null);
            setGrace(Math.max(0, Math.min(30, Number(e.target.value) || 0)));
          }}
          className={`${input} w-20`}
        />
        days {grace === 0 && "(removed at the next check)"}
      </label>

      {preview && (
        <div className="space-y-1.5 rounded-lg border border-line p-3 text-xs text-slate-300">
          {preview.description && <p className="text-slate-100">{preview.description}</p>}
          <p>{preview.passing} pilot(s) pass now.</p>
          <PilotList label={auto ? "Would be added" : null} pilots={preview.added} />
          <PilotList label="Would be removed" pilots={preview.removed} />
          <PilotList label={`Would get ${grace} day(s) of grace`} pilots={preview.grace} />
          <PilotList label="Added by hand and don't pass (they stay)" pilots={preview.manual_not_matching} />
        </div>
      )}
      {error && <p className="text-xs text-red-300">{error}</p>}
      <div className="flex flex-wrap items-center justify-end gap-2">
        {saved && (
          <span className="flex items-center gap-1 text-xs text-ok">
            <Check className="h-3.5 w-3.5" /> {saved}
          </span>
        )}
        <button type="button" onClick={() => run("preview")} disabled={busy || !rule} className={ghostBtn}>
          <Eye className="h-3.5 w-3.5" /> Preview
        </button>
        <button type="button" onClick={() => run("save")} disabled={busy || (!rule && !view.rule)} className={primaryBtn}>
          {busy && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
          {rule ? "Save rules" : "Remove rules"}
        </button>
      </div>
    </div>
  );
}

function PilotList({ label, pilots }: { label: string | null; pilots: Pilot[] }) {
  if (!label || !pilots.length) return null;
  const shown = pilots.slice(0, 30);
  return (
    <p>
      <span className="text-slate-400">
        {label} ({pilots.length}):
      </span>{" "}
      {shown.map((p) => p.name).join(", ")}
      {pilots.length > shown.length && ", …"}
    </p>
  );
}

function AddCondition({ onAdd, canGroup }: { onAdd: (k: Leaf["kind"]) => void; canGroup: boolean }) {
  return (
    <div className="flex flex-wrap gap-1.5">
      {(Object.keys(LEAF_LABEL) as Leaf["kind"][])
        .filter((k) => k !== "in_group" || canGroup)
        .map((k) => (
          <button key={k} type="button" onClick={() => onAdd(k)} className={ghostBtn}>
            <Plus className="h-3 w-3" /> {LEAF_LABEL[k]}
          </button>
        ))}
    </div>
  );
}

function LeafFields({
  leaf,
  names,
  groups,
  states,
  onName,
  onChange,
}: {
  leaf: Leaf;
  names: Record<number, string>;
  groups: Named[];
  states: Named[];
  onName: (id: number, name: string) => void;
  onChange: (l: Leaf) => void;
}) {
  switch (leaf.kind) {
    case "affiliation": {
      const chips = [
        ...leaf.corporations.map((id) => ({ id, key: "corporations" as const })),
        ...leaf.alliances.map((id) => ({ id, key: "alliances" as const })),
        ...leaf.factions.map((id) => ({ id, key: "factions" as const })),
      ];
      return (
        <div className="space-y-2">
          <select
            className={`${input} w-auto`}
            value={leaf.characters}
            onChange={(e) => onChange({ ...leaf, characters: e.target.value as "main" | "any" })}
          >
            <option value="any">Any character (alts count)</option>
            <option value="main">Main only</option>
          </select>
          <div className="flex flex-wrap gap-1.5">
            {chips.map((c) => (
              <span
                key={`${c.key}-${c.id}`}
                className="inline-flex items-center gap-1 rounded-full border border-line px-2.5 py-0.5 text-xs text-slate-200"
              >
                {names[c.id] ?? `#${c.id}`}
                <button
                  type="button"
                  aria-label="Remove"
                  onClick={() => onChange({ ...leaf, [c.key]: leaf[c.key].filter((x) => x !== c.id) })}
                  className="text-slate-500 hover:text-red-300"
                >
                  <X className="h-3 w-3" />
                </button>
              </span>
            ))}
          </div>
          <EntitySearch
            onPick={(hit) => {
              onName(hit.id, hit.name);
              const key = hit.category === "corporation" ? "corporations" : hit.category === "alliance" ? "alliances" : "factions";
              if (!leaf[key].includes(hit.id)) onChange({ ...leaf, [key]: [...leaf[key], hit.id] });
            }}
          />
        </div>
      );
    }
    case "in_group":
      return (
        <select className={`${input} w-auto`} value={leaf.group} onChange={(e) => onChange({ ...leaf, group: e.target.value })}>
          {groups.map((g) => (
            <option key={g.id} value={g.id}>
              {g.name}
            </option>
          ))}
        </select>
      );
    case "in_state":
      return (
        <div className="flex flex-wrap gap-1.5">
          {states.map((s) => {
            const on = leaf.states.includes(s.id);
            return (
              <button
                key={s.id}
                type="button"
                onClick={() => onChange({ ...leaf, states: on ? leaf.states.filter((x) => x !== s.id) : [...leaf.states, s.id] })}
                className={`rounded-full border px-3 py-1 text-xs ${on ? "border-accent bg-accent/15 text-accent" : "border-line text-slate-400"}`}
              >
                {s.name}
              </button>
            );
          })}
        </div>
      );
    case "paps":
      return (
        <div className="flex flex-wrap items-center gap-2 text-xs text-slate-400">
          At least
          <input
            type="number"
            min={1}
            max={1000}
            value={leaf.count}
            onChange={(e) => onChange({ ...leaf, count: Number(e.target.value) || 1 })}
            className={`${input} w-20`}
          />
          PAPs in the last
          <input
            type="number"
            min={1}
            max={365}
            value={leaf.days}
            onChange={(e) => onChange({ ...leaf, days: Number(e.target.value) || 1 })}
            className={`${input} w-20`}
          />
          days
        </div>
      );
    case "fully_shared":
      return <p className="text-xs text-slate-500">Every character has a working token and shares every Requested category.</p>;
    case "discord":
      return <p className="text-xs text-slate-500">The pilot has linked Discord.</p>;
  }
}

function EntitySearch({ onPick }: { onPick: (hit: LookupHit) => void }) {
  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<LookupHit[] | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const search = async () => {
    setError(null);
    setBusy(true);
    try {
      setHits(await apiGet<LookupHit[]>(`/api/v1/admin/lookup?name=${encodeURIComponent(query.trim())}`));
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="space-y-1.5">
      <div className="flex gap-2">
        <input
          className={input}
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              if (query.trim().length >= 3) void search();
            }
          }}
          placeholder="Corporation, alliance or faction name"
        />
        <button type="button" onClick={search} disabled={busy || query.trim().length < 3} className={ghostBtn}>
          {busy ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <Search className="h-3.5 w-3.5" />}
        </button>
      </div>
      {error && <p className="text-xs text-red-300">{error}</p>}
      {hits && (
        <div className="flex flex-wrap gap-1.5">
          {hits.length === 0 && <span className="text-xs text-slate-500">Nothing found.</span>}
          {hits.map((h) => (
            <button
              key={`${h.category}-${h.id}`}
              type="button"
              onClick={() => {
                onPick(h);
                setHits(null);
                setQuery("");
              }}
              className={ghostBtn}
            >
              <Plus className="h-3 w-3" /> {h.name} <span className="text-slate-500 capitalize">{h.category}</span>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
