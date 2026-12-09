// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useCallback, useEffect, useState } from "react";
import { Link, useParams, useSearchParams } from "react-router-dom";
import {
  Check,
  ChevronRight,
  Copy,
  Download,
  Plus,
  Radio,
  Trash2,
} from "lucide-react";
import { apiGet, apiSend, errorMessage } from "../lib/api";
import { evePortrait } from "../lib/eveImages";
import { Loading, Note, card, input, td, th } from "./Account";
import { Disclosure, type GrantTarget } from "../components/Disclosure";

/** Mirrors crates/core-api/src/fleets.rs. */
interface Rights {
  see: boolean;
  see_paps: boolean;
  manage: boolean;
  delete: boolean;
}
interface Fleet {
  id: string;
  unit_id: string;
  unit_name: string;
  unit_kind: string;
  name: string;
  kind: string;
  doctrine: string;
  fc_character_id: number | null;
  fc_name: string | null;
  created_by_name: string | null;
  started_at: string;
  ended_at: string | null;
  tracking: boolean;
  tracked_at: string | null;
  track_error: string | null;
  link_expires_at: string | null;
  pap_count: number;
  my_paps: number;
  rights: Rights | null;
}
interface Unit {
  id: string;
  kind: string;
  name: string;
  can_post: boolean;
  leads: boolean;
}
interface MyCharacter {
  character_id: number;
  character_name: string;
  is_main: boolean;
  can_track: boolean;
}
interface ListView {
  fleets: Fleet[];
  units: Unit[];
  characters: MyCharacter[];
  kinds: { key: string; label: string }[];
  now: string;
}
interface Pap {
  character_id: number;
  character_name: string;
  main_id: number | null;
  main_name: string | null;
  corporation_id: number | null;
  ship_type_id: number | null;
  solar_system_id: number | null;
  system_name: string | null;
  source: "esi" | "link" | "manual";
  recorded_at: string;
  mine: boolean;
}
interface Detail {
  fleet: Fleet;
  paps: Pap[];
  names: Record<string, string>;
  types: Record<string, { name: string; group: string | null }>;
}
interface Created {
  id: string;
  link_code: string | null;
  link_expires_at: string | null;
}

const LINK_CHOICES = [15, 30, 60, 120, 240];
const PERIODS = [30, 90, 365];
const SOURCE: Record<Pap["source"], string> = {
  esi: "EVE fleet",
  link: "PAP link",
  manual: "Added",
};
const when = (s: string) =>
  new Date(s).toLocaleString(undefined, {
    dateStyle: "medium",
    timeStyle: "short",
  });
const linkUrl = (code: string) =>
  `${window.location.origin}/ops/fleets/pap/${code}`;

export function Fleets() {
  const [params, setParams] = useSearchParams();
  const tab = params.get("tab") ?? "fleets";
  const [data, setData] = useState<ListView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const reload = useCallback(() => {
    apiGet<ListView>("/api/v1/fleets")
      .then(setData)
      .catch((e) => setError(errorMessage(e)));
  }, []);
  useEffect(reload, [reload]);

  if (error) return <Note>{error}</Note>;
  if (!data) return <Loading />;
  const leads = data.units.filter((u) => u.leads);
  const tabs: [string, string][] = [
    ["fleets", "Fleets"],
    ["mine", "My PAPs"],
    ...(leads.length > 0
      ? ([["stats", "Statistics"]] as [string, string][])
      : []),
  ];

  return (
    <div className="mx-auto max-w-6xl space-y-5">
      <header>
        <h1 className="text-xl font-bold text-slate-100">Fleets &amp; PAPs</h1>
        <p className="text-xs text-slate-400">
          Fleets for your corporation, alliance and coalition. A PAP records
          that a character was there, read from the FC's fleet in EVE or claimed
          with the FC's PAP link.
        </p>
      </header>
      <nav className="flex gap-1">
        {tabs.map(([k, label]) => (
          <button
            key={k}
            onClick={() => setParams(k === "fleets" ? {} : { tab: k })}
            className={`rounded-full px-3 py-1 text-xs ${tab === k ? "bg-accent/15 text-accent" : "text-slate-400 hover:text-slate-200"}`}
          >
            {label}
          </button>
        ))}
      </nav>
      {tab === "mine" ? (
        <MyPaps />
      ) : tab === "stats" && leads.length > 0 ? (
        <Stats units={leads} />
      ) : (
        <FleetList data={data} reload={reload} />
      )}
    </div>
  );
}

function FleetList({ data, reload }: { data: ListView; reload: () => void }) {
  const [creating, setCreating] = useState(false);
  const [open, setOpen] = useState<string | null>(null);
  const [link, setLink] = useState<{
    fleet: string;
    code: string;
    expires: string;
  } | null>(null);
  const postable = data.units.filter((u) => u.can_post);
  const kindLabel = (k: string) =>
    data.kinds.find((x) => x.key === k)?.label ?? k;

  return (
    <>
      {postable.length > 0 && !creating && (
        <button
          onClick={() => setCreating(true)}
          className="inline-flex items-center gap-1.5 rounded-lg bg-accent px-3.5 py-2 text-xs font-semibold text-canvas hover:brightness-110"
        >
          <Plus className="h-3.5 w-3.5" /> New fleet
        </button>
      )}
      {creating && (
        <CreateFleet
          data={data}
          units={postable}
          onCancel={() => setCreating(false)}
          onCreated={(c) => {
            setCreating(false);
            setOpen(c.id);
            if (c.link_code && c.link_expires_at)
              setLink({
                fleet: c.id,
                code: c.link_code,
                expires: c.link_expires_at,
              });
            reload();
          }}
          onChanged={reload}
        />
      )}
      <section className={card}>
        {data.fleets.length === 0 ? (
          <p className="py-6 text-center text-xs text-slate-500">
            No fleets in the last 90 days.
          </p>
        ) : (
          <table className="w-full text-sm">
            <thead>
              <tr>
                <th className={th}>Fleet</th>
                <th className={th}>Type</th>
                <th className={th}>Page</th>
                <th className={th}>FC</th>
                <th className={th}>Started</th>
                <th className={`${th} text-right`}>PAPs</th>
                <th className={th}>You</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-slate-800/60">
              {data.fleets.map((f) => (
                <FleetRowView
                  key={f.id}
                  f={f}
                  kindLabel={kindLabel}
                  open={open === f.id}
                  onToggle={() => setOpen(open === f.id ? null : f.id)}
                  link={link?.fleet === f.id ? link : null}
                  setLink={setLink}
                  characters={data.characters}
                  reload={reload}
                />
              ))}
            </tbody>
          </table>
        )}
      </section>
    </>
  );
}

function FleetRowView({
  f,
  kindLabel,
  open,
  onToggle,
  link,
  setLink,
  characters,
  reload,
}: {
  f: Fleet;
  kindLabel: (k: string) => string;
  open: boolean;
  onToggle: () => void;
  link: { fleet: string; code: string; expires: string } | null;
  setLink: (l: { fleet: string; code: string; expires: string } | null) => void;
  characters: MyCharacter[];
  reload: () => void;
}) {
  return (
    <>
      <tr className="align-top">
        <td className={td}>
          <button
            onClick={onToggle}
            className="inline-flex items-center gap-1.5 text-left font-semibold text-slate-100 hover:text-accent"
            aria-expanded={open}
          >
            <ChevronRight
              className={`h-3.5 w-3.5 shrink-0 transition ${open ? "rotate-90" : ""}`}
            />
            {f.name}
          </button>
          {f.doctrine && (
            <div className="pl-5 text-xs text-slate-500">{f.doctrine}</div>
          )}
        </td>
        <td className={`${td} text-xs text-slate-300`}>{kindLabel(f.kind)}</td>
        <td className={`${td} text-xs text-slate-300`}>{f.unit_name}</td>
        <td className={`${td} text-xs text-slate-300`}>
          {f.fc_name ?? f.created_by_name ?? "—"}
        </td>
        <td className={`${td} text-xs text-slate-400`}>
          {when(f.started_at)}
          <div>
            {f.ended_at ? (
              <span className="text-slate-500">Ended</span>
            ) : (
              <span className="text-emerald-300">
                Running{f.tracking && " · tracking"}
              </span>
            )}
          </div>
        </td>
        <td
          className={`${td} text-right font-mono-tabular text-xs text-slate-300`}
        >
          {f.pap_count}
        </td>
        <td className={td}>
          {f.my_paps > 0 && (
            <Check
              className="h-4 w-4 text-emerald-300"
              aria-label="You have a PAP"
            />
          )}
        </td>
      </tr>
      {open && (
        <tr>
          <td colSpan={7} className="bg-canvas/50 px-3 py-3">
            <FleetDetail
              id={f.id}
              link={link}
              setLink={setLink}
              characters={characters}
              kindLabel={kindLabel}
              onChanged={reload}
            />
          </td>
        </tr>
      )}
    </>
  );
}

function CreateFleet({
  data,
  units,
  onCancel,
  onCreated,
  onChanged,
}: {
  data: ListView;
  units: Unit[];
  onCancel: () => void;
  onCreated: (c: Created) => void;
  onChanged: () => void;
}) {
  const [unit, setUnit] = useState(units[0]?.id ?? "");
  const [name, setName] = useState("");
  const [kind, setKind] = useState("roam");
  const [doctrine, setDoctrine] = useState("");
  const [fc, setFc] = useState<number | "">(
    data.characters.find((c) => c.can_track)?.character_id ??
      data.characters[0]?.character_id ??
      "",
  );
  const [track, setTrack] = useState(false);
  const [withLink, setWithLink] = useState(true);
  const [minutes, setMinutes] = useState(60);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [grant, setGrant] = useState<GrantTarget | null>(null);
  const fcChar = data.characters.find((c) => c.character_id === fc);

  const submit = async () => {
    setBusy(true);
    setError(null);
    try {
      const res = await apiSend<Created>("POST", "/api/v1/fleets", {
        unit_id: unit,
        name,
        kind,
        doctrine,
        fc_character_id: fc === "" ? null : fc,
        track,
        link_minutes: withLink ? minutes : null,
      });
      if (res) onCreated(res);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className={`${card} space-y-3`}>
      <h2 className="text-sm font-semibold text-slate-100">New fleet</h2>
      <div className="grid gap-3 sm:grid-cols-2">
        <label className="space-y-1 text-xs text-slate-400">
          Name
          <input
            className={`${input} w-full`}
            value={name}
            maxLength={100}
            onChange={(e) => setName(e.target.value)}
            placeholder="Saturday stratop"
          />
        </label>
        <label className="space-y-1 text-xs text-slate-400">
          Page (who sees it)
          <select
            className={`${input} w-full`}
            value={unit}
            onChange={(e) => setUnit(e.target.value)}
          >
            {units.map((u) => (
              <option key={u.id} value={u.id}>
                {u.name}
              </option>
            ))}
          </select>
        </label>
        <label className="space-y-1 text-xs text-slate-400">
          Type
          <select
            className={`${input} w-full`}
            value={kind}
            onChange={(e) => setKind(e.target.value)}
          >
            {data.kinds.map((k) => (
              <option key={k.key} value={k.key}>
                {k.label}
              </option>
            ))}
          </select>
        </label>
        <label className="space-y-1 text-xs text-slate-400">
          Doctrine (optional)
          <input
            className={`${input} w-full`}
            value={doctrine}
            maxLength={100}
            onChange={(e) => setDoctrine(e.target.value)}
            placeholder="Ferox fleet"
          />
        </label>
        <label className="space-y-1 text-xs text-slate-400">
          FC character
          <select
            className={`${input} w-full`}
            value={fc}
            onChange={(e) =>
              setFc(e.target.value ? Number(e.target.value) : "")
            }
          >
            {data.characters.map((c) => (
              <option key={c.character_id} value={c.character_id}>
                {c.character_name}
                {c.can_track ? "" : " (doesn't share Fleet command)"}
              </option>
            ))}
          </select>
        </label>
        <div className="space-y-2 pt-4 text-xs text-slate-300">
          <label className="flex items-center gap-2">
            <input
              type="checkbox"
              checked={track}
              onChange={(e) => setTrack(e.target.checked)}
            />
            Track with EVE (the FC must be fleet boss)
          </label>
          {track && fcChar && !fcChar.can_track && (
            <p className="text-amber-300">
              {fcChar.character_name} doesn't share Fleet command yet.{" "}
              <button
                className="font-semibold text-accent hover:underline"
                onClick={() =>
                  setGrant({
                    characterId: fcChar.character_id,
                    characterName: fcChar.character_name,
                    categories: ["fleets"],
                  })
                }
              >
                Share it
              </button>
            </p>
          )}
          <label className="flex items-center gap-2">
            <input
              type="checkbox"
              checked={withLink}
              onChange={(e) => setWithLink(e.target.checked)}
            />
            Open a PAP link for
            <select
              className={input}
              value={minutes}
              disabled={!withLink}
              onChange={(e) => setMinutes(Number(e.target.value))}
            >
              {LINK_CHOICES.map((m) => (
                <option key={m} value={m}>
                  {m} min
                </option>
              ))}
            </select>
          </label>
        </div>
      </div>
      {error && <p className="text-xs text-red-300">{error}</p>}
      <div className="flex gap-3">
        <button
          onClick={() => void submit()}
          disabled={busy || !name.trim()}
          className="rounded-lg bg-accent px-3.5 py-2 text-xs font-semibold text-canvas hover:brightness-110 disabled:opacity-50"
        >
          Create fleet
        </button>
        <button
          onClick={onCancel}
          className="text-xs text-slate-400 hover:text-slate-100"
        >
          Cancel
        </button>
      </div>
      {grant && (
        <Disclosure
          link={false}
          grant={grant}
          onClose={() => {
            setGrant(null);
            onChanged();
          }}
        />
      )}
    </section>
  );
}

function LinkBox({
  code,
  expires,
  onClose,
}: {
  code: string;
  expires: string;
  onClose: () => void;
}) {
  const [copied, setCopied] = useState(false);
  const url = linkUrl(code);
  return (
    <div className="rounded-lg border border-accent/40 bg-accent/5 p-3 text-xs">
      <p className="mb-1 text-slate-300">
        Paste this in fleet chat. It works until {when(expires)}, and is shown
        only now.
      </p>
      <div className="flex items-center gap-2">
        <code className="flex-1 truncate rounded bg-canvas px-2 py-1 text-slate-200">
          {url}
        </code>
        <button
          onClick={() => {
            void navigator.clipboard.writeText(url);
            setCopied(true);
          }}
          className="inline-flex items-center gap-1 text-accent hover:brightness-125"
        >
          <Copy className="h-3.5 w-3.5" /> {copied ? "Copied" : "Copy"}
        </button>
        <button
          onClick={onClose}
          className="text-slate-500 hover:text-slate-200"
          aria-label="Hide"
        >
          ×
        </button>
      </div>
    </div>
  );
}

function FleetDetail({
  id,
  link,
  setLink,
  characters,
  kindLabel,
  onChanged,
}: {
  id: string;
  link: { fleet: string; code: string; expires: string } | null;
  setLink: (l: { fleet: string; code: string; expires: string } | null) => void;
  characters: MyCharacter[];
  kindLabel: (k: string) => string;
  onChanged: () => void;
}) {
  const [d, setD] = useState<Detail | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [minutes, setMinutes] = useState(60);
  const [grant, setGrant] = useState<GrantTarget | null>(null);
  const load = useCallback(() => {
    apiGet<Detail>(`/api/v1/fleets/${id}`)
      .then(setD)
      .catch((e) => setError(errorMessage(e)));
  }, [id]);
  useEffect(load, [load]);

  const act = async (
    key: string,
    fn: () => Promise<unknown>,
    confirm?: string,
  ) => {
    if (confirm && !window.confirm(confirm)) return;
    setBusy(key);
    setError(null);
    try {
      await fn();
      load();
      onChanged();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(null);
    }
  };

  if (!d)
    return error ? (
      <p className="text-xs text-red-300">{error}</p>
    ) : (
      <Loading />
    );
  const f = d.fleet;
  const r = f.rights;
  const fc = characters.find((c) => c.character_id === f.fc_character_id);
  const btn =
    "rounded-full border border-line px-3 py-1 text-xs text-slate-300 hover:text-slate-100 disabled:opacity-50";

  return (
    <div className="space-y-3">
      <p className="text-xs text-slate-400">
        {kindLabel(f.kind)} for {f.unit_name}, created by{" "}
        {f.created_by_name ?? "someone who left"}.{" "}
        {f.ended_at ? `Ended ${when(f.ended_at)}.` : "Running."}
      </p>
      {link && (
        <LinkBox
          code={link.code}
          expires={link.expires}
          onClose={() => setLink(null)}
        />
      )}
      {r?.manage && !f.ended_at && (
        <div className="space-y-2 rounded-lg border border-line bg-surface p-3">
          <div className="flex flex-wrap items-center gap-2">
            <Radio
              className={`h-4 w-4 ${f.tracking ? "text-emerald-300" : "text-slate-500"}`}
            />
            <span className="text-xs text-slate-300">
              {f.tracking
                ? `Tracking ${f.fc_name ?? "the FC"}'s EVE fleet${f.tracked_at ? `, last read ${when(f.tracked_at)}` : ""}.`
                : f.fc_name
                  ? `Not tracking. FC: ${f.fc_name}.`
                  : "Not tracking. No FC character set."}
            </span>
            <span className="flex-1" />
            {f.fc_character_id && (
              <button
                className={btn}
                disabled={busy !== null}
                onClick={() =>
                  void act("record", () =>
                    apiSend("POST", `/api/v1/fleets/${id}/record`),
                  )
                }
              >
                Record now
              </button>
            )}
            {f.fc_character_id && (
              <button
                className={btn}
                disabled={busy !== null}
                onClick={() =>
                  void act("track", () =>
                    apiSend("PUT", `/api/v1/fleets/${id}`, {
                      track: !f.tracking,
                    }),
                  )
                }
              >
                {f.tracking ? "Stop tracking" : "Track with EVE"}
              </button>
            )}
          </div>
          {f.track_error && (
            <p className="text-xs text-amber-300">{f.track_error}</p>
          )}
          {fc && !fc.can_track && (
            <p className="text-xs text-amber-300">
              {fc.character_name} doesn't share Fleet command, so Sovrel can't
              read the fleet.{" "}
              <button
                className="font-semibold text-accent hover:underline"
                onClick={() =>
                  setGrant({
                    characterId: fc.character_id,
                    characterName: fc.character_name,
                    categories: ["fleets"],
                  })
                }
              >
                Share it
              </button>
            </p>
          )}
          <div className="flex flex-wrap items-center gap-2 text-xs text-slate-300">
            {f.link_expires_at ? (
              <>
                <span>PAP link open until {when(f.link_expires_at)}.</span>
                <button
                  className={btn}
                  disabled={busy !== null}
                  onClick={() =>
                    void act("close", () =>
                      apiSend("DELETE", `/api/v1/fleets/${id}/link`),
                    )
                  }
                >
                  Close link
                </button>
              </>
            ) : (
              <span>No PAP link open.</span>
            )}
            <select
              className={input}
              value={minutes}
              onChange={(e) => setMinutes(Number(e.target.value))}
              aria-label="Link stays open"
            >
              {LINK_CHOICES.map((m) => (
                <option key={m} value={m}>
                  {m} min
                </option>
              ))}
            </select>
            <button
              className={btn}
              disabled={busy !== null}
              onClick={() =>
                void act("link", async () => {
                  const c = await apiSend<Created>(
                    "POST",
                    `/api/v1/fleets/${id}/link`,
                    { minutes },
                  );
                  if (c?.link_code && c.link_expires_at)
                    setLink({
                      fleet: id,
                      code: c.link_code,
                      expires: c.link_expires_at,
                    });
                })
              }
            >
              {f.link_expires_at ? "New link" : "Open link"}
            </button>
            <span className="flex-1" />
            <button
              className={btn}
              disabled={busy !== null}
              onClick={() =>
                void act(
                  "end",
                  () => apiSend("PUT", `/api/v1/fleets/${id}`, { end: true }),
                  "End this fleet? Tracking stops and the PAP link closes.",
                )
              }
            >
              End fleet
            </button>
          </div>
        </div>
      )}
      {r?.delete && (
        <button
          className="inline-flex items-center gap-1 text-xs text-red-300 hover:text-red-200"
          disabled={busy !== null}
          onClick={() =>
            void act(
              "delete",
              () => apiSend("DELETE", `/api/v1/fleets/${id}`),
              `Delete ${f.name} and its ${f.pap_count} PAPs? This can't be undone.`,
            )
          }
        >
          <Trash2 className="h-3.5 w-3.5" /> Delete fleet
        </button>
      )}
      {error && <p className="text-xs text-red-300">{error}</p>}
      <div>
        <h3 className="mb-1 text-xs font-semibold tracking-wide text-slate-400 uppercase">
          {r?.see_paps ? `Who was there (${d.paps.length})` : "Your PAPs"}
        </h3>
        {d.paps.length === 0 ? (
          <p className="text-xs text-slate-500">
            {r?.see_paps
              ? "No PAPs yet."
              : "None of your characters has a PAP on this fleet."}
          </p>
        ) : (
          <table className="w-full text-xs">
            <thead>
              <tr>
                <th className={th}>Character</th>
                {r?.see_paps && <th className={th}>Main</th>}
                <th className={th}>Ship</th>
                <th className={th}>System</th>
                <th className={th}>How</th>
                <th className={th}>When</th>
                {r?.manage && <th className={th} />}
              </tr>
            </thead>
            <tbody className="divide-y divide-slate-800/60">
              {d.paps.map((p) => (
                <tr key={p.character_id}>
                  <td className={td}>
                    <span className="flex items-center gap-2 text-slate-200">
                      <img
                        src={evePortrait("characters", p.character_id, 32)}
                        alt=""
                        className="h-5 w-5 rounded-full"
                      />
                      {p.main_id ? (
                        <Link
                          to={`/pilot/${p.character_id}`}
                          className="hover:text-accent"
                        >
                          {p.character_name}
                        </Link>
                      ) : (
                        <>
                          {p.character_name}{" "}
                          <span className="text-amber-300/80">
                            (not registered)
                          </span>
                        </>
                      )}
                    </span>
                  </td>
                  {r?.see_paps && (
                    <td className={`${td} text-slate-400`}>
                      {p.main_name ?? "—"}
                    </td>
                  )}
                  <td className={`${td} text-slate-400`}>
                    {p.ship_type_id != null
                      ? (d.types[p.ship_type_id]?.name ?? `#${p.ship_type_id}`)
                      : "—"}
                  </td>
                  <td className={`${td} text-slate-400`}>
                    {p.system_name ?? "—"}
                  </td>
                  <td className={`${td} text-slate-500`}>{SOURCE[p.source]}</td>
                  <td className={`${td} text-slate-500`}>
                    {when(p.recorded_at)}
                  </td>
                  {r?.manage && (
                    <td className={`${td} text-right`}>
                      <button
                        className="text-slate-500 hover:text-red-300"
                        aria-label={`Remove ${p.character_name}'s PAP`}
                        disabled={busy !== null}
                        onClick={() =>
                          void act(
                            "pap",
                            () =>
                              apiSend(
                                "DELETE",
                                `/api/v1/fleets/${id}/paps/${p.character_id}`,
                              ),
                            `Remove ${p.character_name}'s PAP?`,
                          )
                        }
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                      </button>
                    </td>
                  )}
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </div>
      {grant && (
        <Disclosure
          link={false}
          grant={grant}
          onClose={() => {
            setGrant(null);
            onChanged();
          }}
        />
      )}
    </div>
  );
}

interface MyPap {
  fleet_id: string;
  fleet_name: string;
  kind: string;
  unit_name: string;
  character_id: number;
  character_name: string;
  started_at: string;
  source: Pap["source"];
}

function MyPaps() {
  const [rows, setRows] = useState<MyPap[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    apiGet<MyPap[]>("/api/v1/fleets/mine")
      .then(setRows)
      .catch((e) => setError(errorMessage(e)));
  }, []);
  if (error) return <Note>{error}</Note>;
  if (!rows) return <Loading />;
  if (rows.length === 0)
    return (
      <Note>
        No PAPs yet. Join a fleet and the FC records you, or open the PAP link
        they paste in fleet chat.
      </Note>
    );
  return (
    <section className={card}>
      <p className="mb-2 text-xs text-slate-400">
        {rows.length} PAPs in the last year.
      </p>
      <table className="w-full text-sm">
        <thead>
          <tr>
            <th className={th}>Fleet</th>
            <th className={th}>Page</th>
            <th className={th}>Character</th>
            <th className={th}>When</th>
            <th className={th}>How</th>
          </tr>
        </thead>
        <tbody className="divide-y divide-slate-800/60">
          {rows.map((p) => (
            <tr key={`${p.fleet_id}-${p.character_id}`}>
              <td className={`${td} text-slate-200`}>{p.fleet_name}</td>
              <td className={`${td} text-xs text-slate-400`}>{p.unit_name}</td>
              <td className={`${td} text-xs text-slate-300`}>
                {p.character_name}
              </td>
              <td className={`${td} text-xs text-slate-400`}>
                {when(p.started_at)}
              </td>
              <td className={`${td} text-xs text-slate-500`}>
                {SOURCE[p.source]}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </section>
  );
}

interface Stats {
  unit: Unit;
  days: number;
  fleets: number;
  paps: number;
  active_pilots: number;
  pilots: {
    account_id: string;
    main_id: number;
    main_name: string;
    corporation_id: number;
    paps: number;
    fleets: number;
    last_pap: string | null;
  }[];
  corporations: {
    corporation_id: number;
    mains: number;
    active_mains: number;
    paps: number;
  }[];
  kinds: { kind: string; fleets: number; paps: number }[];
  names: Record<string, string>;
}

function Stats({ units }: { units: Unit[] }) {
  const [unit, setUnit] = useState(units[0].id);
  const [days, setDays] = useState(30);
  const [s, setS] = useState<Stats | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    setS(null);
    apiGet<Stats>(`/api/v1/fleets/units/${unit}/stats?days=${days}`)
      .then(setS)
      .catch((e) => setError(errorMessage(e)));
  }, [unit, days]);
  const tile = "rounded-xl border border-line bg-surface p-3";
  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-2">
        <select
          className={input}
          value={unit}
          onChange={(e) => {
            // Only a page from the list: its ID comes from the server, not the DOM.
            const picked = units.find((u) => u.id === e.target.value);
            if (picked) setUnit(picked.id);
          }}
          aria-label="Page"
        >
          {units.map((u) => (
            <option key={u.id} value={u.id}>
              {u.name}
            </option>
          ))}
        </select>
        <select
          className={input}
          value={days}
          onChange={(e) => {
            const d = PERIODS.find((p) => String(p) === e.target.value);
            if (d) setDays(d);
          }}
          aria-label="Period"
        >
          {PERIODS.map((d) => (
            <option key={d} value={d}>
              Last {d} days
            </option>
          ))}
        </select>
        <span className="flex-1" />
        <a
          href={`/api/v1/fleets/units/${encodeURIComponent(unit)}/stats.csv?days=${days}`}
          className="inline-flex items-center gap-1.5 rounded-full border border-line px-3 py-1.5 text-xs text-slate-300 hover:text-slate-100"
          title="Download as a spreadsheet. Each export is recorded in the audit log."
        >
          <Download className="h-3.5 w-3.5" /> Export CSV
        </a>
      </div>
      {error && <Note>{error}</Note>}
      {!s ? (
        !error && <Loading />
      ) : (
        <>
          <div className="grid gap-3 sm:grid-cols-4">
            <div className={tile}>
              <div className="text-[11px] text-slate-500 uppercase">Fleets</div>
              <div className="font-mono-tabular text-xl text-slate-100">
                {s.fleets}
              </div>
            </div>
            <div className={tile}>
              <div className="text-[11px] text-slate-500 uppercase">PAPs</div>
              <div className="font-mono-tabular text-xl text-slate-100">
                {s.paps}
              </div>
            </div>
            <div className={tile}>
              <div className="text-[11px] text-slate-500 uppercase">
                Pilots with a PAP
              </div>
              <div className="font-mono-tabular text-xl text-slate-100">
                {s.active_pilots}
                <span className="text-sm text-slate-500">
                  {" "}
                  / {s.pilots.length}
                </span>
              </div>
            </div>
            <div className={tile}>
              <div className="text-[11px] text-slate-500 uppercase">
                By type
              </div>
              <div className="text-xs text-slate-300">
                {s.kinds
                  .map((k) => `${k.kind.replace("_", " ")} ${k.fleets}`)
                  .join(" · ") || "—"}
              </div>
            </div>
          </div>
          <section className={card}>
            <h2 className="mb-2 text-xs font-semibold tracking-wide text-slate-400 uppercase">
              By corporation
            </h2>
            <table className="w-full text-sm">
              <thead>
                <tr>
                  <th className={th}>Corporation</th>
                  <th className={`${th} text-right`}>Mains</th>
                  <th className={`${th} text-right`}>With a PAP</th>
                  <th className={`${th} text-right`}>PAPs</th>
                  <th className={`${th} text-right`}>PAPs per main</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-slate-800/60">
                {s.corporations.map((c) => (
                  <tr key={c.corporation_id}>
                    <td className={`${td} text-slate-200`}>
                      {s.names[c.corporation_id] ?? `#${c.corporation_id}`}
                    </td>
                    <td
                      className={`${td} text-right font-mono-tabular text-xs`}
                    >
                      {c.mains}
                    </td>
                    <td
                      className={`${td} text-right font-mono-tabular text-xs`}
                    >
                      {c.active_mains}
                    </td>
                    <td
                      className={`${td} text-right font-mono-tabular text-xs`}
                    >
                      {c.paps}
                    </td>
                    <td
                      className={`${td} text-right font-mono-tabular text-xs`}
                    >
                      {c.mains ? (c.paps / c.mains).toFixed(1) : "—"}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </section>
          <section className={card}>
            <h2 className="mb-2 text-xs font-semibold tracking-wide text-slate-400 uppercase">
              By pilot (main and alts together)
            </h2>
            <table className="w-full text-sm">
              <thead>
                <tr>
                  <th className={th}>Pilot</th>
                  <th className={th}>Corporation</th>
                  <th className={`${th} text-right`}>PAPs</th>
                  <th className={`${th} text-right`}>Fleets</th>
                  <th className={th}>Last PAP</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-slate-800/60">
                {s.pilots.map((p) => (
                  <tr key={p.account_id}>
                    <td className={td}>
                      <Link
                        to={`/pilot/${p.main_id}`}
                        className="text-slate-200 hover:text-accent"
                      >
                        {p.main_name}
                      </Link>
                    </td>
                    <td className={`${td} text-xs text-slate-400`}>
                      {s.names[p.corporation_id] ?? `#${p.corporation_id}`}
                    </td>
                    <td
                      className={`${td} text-right font-mono-tabular text-xs`}
                    >
                      {p.paps}
                    </td>
                    <td
                      className={`${td} text-right font-mono-tabular text-xs`}
                    >
                      {p.fleets}
                    </td>
                    <td className={`${td} text-xs text-slate-400`}>
                      {p.last_pap ? when(p.last_pap) : "—"}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </section>
        </>
      )}
    </div>
  );
}

/** /ops/fleets/pap/:code — the page a PAP link opens. */
export function PapClaim() {
  const { code = "" } = useParams();
  const [data, setData] = useState<{
    fleet: Fleet;
    characters: {
      character_id: number;
      character_name: string;
      is_main: boolean;
      has_pap: boolean;
    }[];
  } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [picked, setPicked] = useState<number[]>([]);
  const [done, setDone] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const load = useCallback(() => {
    apiGet<NonNullable<typeof data>>(
      `/api/v1/fleets/pap/${encodeURIComponent(code)}`,
    )
      .then((d) => {
        setData(d);
        setPicked(
          d.characters
            .filter((c) => c.is_main && !c.has_pap)
            .map((c) => c.character_id),
        );
      })
      .catch((e) => setError(errorMessage(e)));
  }, [code]);
  useEffect(load, [load]);

  if (error)
    return (
      <Note>
        {error.includes("not found") || error.includes("404")
          ? "This PAP link is closed, has expired, or isn't for a fleet you can see."
          : error}
      </Note>
    );
  if (!data) return <Loading />;
  const f = data.fleet;
  return (
    <div className="mx-auto max-w-lg space-y-4">
      <section className={`${card} space-y-3`}>
        <h1 className="text-lg font-semibold text-slate-100">{f.name}</h1>
        <p className="text-xs text-slate-400">
          {f.unit_name} · FC {f.fc_name ?? f.created_by_name ?? "—"} · started{" "}
          {when(f.started_at)}
        </p>
        <p className="text-sm text-slate-300">
          Which of your characters were in this fleet?
        </p>
        <ul className="space-y-1.5">
          {data.characters.map((c) => (
            <li key={c.character_id}>
              <label className="flex items-center gap-2 text-sm text-slate-200">
                <input
                  type="checkbox"
                  disabled={c.has_pap}
                  checked={c.has_pap || picked.includes(c.character_id)}
                  onChange={(e) =>
                    setPicked((p) =>
                      e.target.checked
                        ? [...p, c.character_id]
                        : p.filter((x) => x !== c.character_id),
                    )
                  }
                />
                <img
                  src={evePortrait("characters", c.character_id, 32)}
                  alt=""
                  className="h-5 w-5 rounded-full"
                />
                {c.character_name}
                {c.has_pap && (
                  <span className="text-xs text-emerald-300">has a PAP</span>
                )}
              </label>
            </li>
          ))}
        </ul>
        {done !== null && (
          <p className="text-xs text-emerald-300">
            Recorded {done} PAP{done === 1 ? "" : "s"}.
          </p>
        )}
        <button
          disabled={busy || picked.length === 0}
          onClick={async () => {
            setBusy(true);
            try {
              const r = await apiSend<{ added: number }>(
                "POST",
                `/api/v1/fleets/pap/${encodeURIComponent(code)}`,
                { character_ids: picked },
              );
              setDone(r?.added ?? 0);
              load();
            } catch (e) {
              setError(errorMessage(e));
            } finally {
              setBusy(false);
            }
          }}
          className="rounded-lg bg-accent px-3.5 py-2 text-xs font-semibold text-canvas hover:brightness-110 disabled:opacity-50"
        >
          Record my PAP
        </button>
        <p className="text-[11px] text-slate-500">
          The FC can remove a PAP claimed for a character that wasn't there.
        </p>
      </section>
      <Link to="/ops/fleets" className="text-xs text-accent hover:underline">
        All fleets
      </Link>
    </div>
  );
}
