// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useCallback, useEffect, useRef, useState } from "react";
import { Link } from "react-router-dom";
import {
  Check,
  Crown,
  EyeOff,
  Loader2,
  Lock,
  LogOut,
  Settings2,
  UserPlus,
  Users,
  X,
} from "lucide-react";
import { apiGet, apiSend, errorMessage } from "../lib/api";
import { evePortrait } from "../lib/eveImages";
import { ListSearch, PAGE_SIZE, Pager, usePaged } from "../components/Pager";
import { useMe } from "../lib/me";
import { stagger } from "../lib/motion";

/* ── API shapes (mirror crates/core-api/src/groups.rs) ─────────────────────────── */

interface GroupCard {
  id: string;
  slug: string;
  name: string;
  description: string;
  kind: "open" | "requestable" | "hidden" | "auto";
  member_count: number;
  eligible: boolean;
  status: "member" | "manager" | "pending" | "none";
  can_manage: boolean;
  pending_count: number;
  /** You stopped passing the rules and leave the group then. */
  grace_until: string | null;
  /** The group's rules in plain words. */
  rules: string | null;
}

interface Person {
  account_id: string;
  character_id: number | null;
  character_name: string | null;
  corporation_name: string | null;
  alliance_name: string | null;
  state_name: string | null;
}

interface Member extends Person {
  is_manager: boolean;
  joined_at: string;
  source: "automatic" | "manual";
  added_by_name: string | null;
  grace_until: string | null;
  /** Null when the group has no rules. */
  matches_rules: boolean | null;
}

interface PilotHit {
  account_id: string;
  character_id: number;
  character_name: string;
  main_character_id: number;
  main_name: string;
  corporation_name: string | null;
  state_id: string | null;
  state_name: string | null;
  eligible: boolean;
}

interface JoinRequest extends Person {
  id: string;
  note: string | null;
  created_at: string;
  eligible: boolean;
}

interface ManageView {
  members: Member[];
  member_total: number;
  member_page: number;
  requests: JoinRequest[];
  can_set_managers: boolean;
  rules: string | null;
}

/* ── Shared bits ───────────────────────────────────────────────────────────────── */

const primaryBtn =
  "inline-flex items-center gap-1.5 rounded-md bg-accent px-3 py-1.5 text-xs font-semibold text-canvas hover:brightness-110 disabled:cursor-not-allowed disabled:opacity-40";
const ghostBtn =
  "inline-flex items-center gap-1.5 rounded-md border border-line px-3 py-1.5 text-xs text-slate-200 hover:border-slate-600 disabled:opacity-40";
const input =
  "w-full rounded-md border border-line bg-canvas px-2.5 py-1.5 text-sm text-slate-100 placeholder:text-slate-600 focus:border-accent focus:outline-none";

const KIND_LABEL: Record<GroupCard["kind"], string> = {
  open: "Open",
  requestable: "On request",
  hidden: "Invite only",
  auto: "Automatic",
};

function Portrait({
  id,
  size = "h-8 w-8",
}: {
  id: number | null;
  size?: string;
}) {
  if (!id) return <div className={`${size} shrink-0 rounded-lg bg-raised`} />;
  return (
    <img
      src={evePortrait("characters", id, 64)}
      alt=""
      className={`${size} shrink-0 rounded-lg`}
    />
  );
}

const when = (iso: string) =>
  new Date(iso).toLocaleDateString([], {
    day: "numeric",
    month: "short",
    year: "numeric",
  });

/* ── Page ──────────────────────────────────────────────────────────────────────── */

/** Groups & SIGs: join, ask to join, leave; managers handle requests and members. */
export function Groups() {
  const [groups, setGroups] = useState<GroupCard[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [managing, setManaging] = useState<GroupCard | null>(null);
  const { reload: reloadMe } = useMe();

  const load = useCallback(() => {
    apiGet<GroupCard[]>("/api/v1/groups")
      .then((g) => {
        setGroups(g);
        setError(null);
      })
      .catch((e) => setError(errorMessage(e)));
  }, []);
  useEffect(load, [load]);

  /** Membership changes permissions, so refresh the user's own access too. */
  const changed = useCallback(() => {
    load();
    reloadMe();
  }, [load, reloadMe]);

  const mine =
    groups?.filter((g) => g.status === "member" || g.status === "manager") ??
    [];
  const others =
    groups?.filter((g) => g.status !== "member" && g.status !== "manager") ??
    [];

  return (
    <div className="mx-auto max-w-6xl space-y-8">
      <div>
        <h1 className="text-xl font-bold text-slate-100">Groups &amp; SIGs</h1>
        <p className="text-xs text-slate-400">
          Special interest groups, squads and roles. Joining a group can give
          you extra access in Sovrel.
        </p>
      </div>

      {error && (
        <p className="text-xs text-red-300">Could not load groups: {error}</p>
      )}
      {!groups && !error && <p className="text-xs text-slate-500">Loading…</p>}

      {groups && groups.length === 0 && (
        <div className="rounded-2xl border border-dashed border-line px-6 py-12 text-center">
          <Users className="mx-auto h-8 w-8 text-slate-600" />
          <p className="mt-3 text-sm text-slate-300">No groups yet.</p>
          <p className="mt-1 text-xs text-slate-500">
            Admins create them under Admin → Access Control → Groups.
          </p>
        </div>
      )}

      {mine.length > 0 && (
        <section className="space-y-3">
          <h2 className="text-sm font-semibold text-slate-100">Your groups</h2>
          <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
            {mine.map((g, i) => (
              <Card
                key={g.id}
                group={g}
                index={i}
                onChanged={changed}
                onManage={() => setManaging(g)}
              />
            ))}
          </div>
        </section>
      )}

      {others.length > 0 && (
        <section className="space-y-3">
          <h2 className="text-sm font-semibold text-slate-100">
            {mine.length ? "More groups" : "Groups"}
          </h2>
          <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
            {others.map((g, i) => (
              <Card
                key={g.id}
                group={g}
                index={mine.length + i}
                onChanged={changed}
                onManage={() => setManaging(g)}
              />
            ))}
          </div>
        </section>
      )}

      {managing && (
        <ManageDrawer
          group={managing}
          onClose={() => setManaging(null)}
          onChanged={changed}
        />
      )}
    </div>
  );
}

function Card({
  group: g,
  index,
  onChanged,
  onManage,
}: {
  group: GroupCard;
  index: number;
  onChanged: () => void;
  onManage: () => void;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [asking, setAsking] = useState(false);
  const [note, setNote] = useState("");
  const isMember = g.status === "member" || g.status === "manager";

  const act = async (fn: () => Promise<unknown>) => {
    setBusy(true);
    setError(null);
    try {
      await fn();
      setAsking(false);
      onChanged();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };
  const join = (withNote?: string) =>
    act(() =>
      apiSend(
        "POST",
        `/api/v1/groups/${g.id}/join`,
        withNote ? { note: withNote } : {},
      ),
    );
  const leave = () => {
    if (
      g.status === "manager" &&
      !window.confirm(`You manage ${g.name}. Leave anyway?`)
    )
      return;
    void act(() => apiSend("POST", `/api/v1/groups/${g.id}/leave`));
  };

  return (
    <article
      className={`nx-rise flex flex-col rounded-2xl border p-4 transition-colors ${isMember ? "border-accent/40 bg-accent/[0.05]" : "border-line bg-surface"}`}
      style={stagger(index)}
    >
      <div className="flex items-start justify-between gap-2">
        <h3 className="font-semibold text-slate-100">{g.name}</h3>
        <span className="flex shrink-0 items-center gap-1 rounded-full border border-line px-2 py-0.5 text-[10px] font-semibold tracking-wider text-slate-400 uppercase">
          {g.kind === "hidden" && <EyeOff className="h-3 w-3" />}
          {KIND_LABEL[g.kind]}
        </span>
      </div>
      <p className="mt-1.5 line-clamp-3 flex-1 text-xs text-slate-400">
        {g.description || "No description."}
      </p>
      {g.rules && (
        <p className="mt-1.5 text-xs text-slate-400">
          <span className="font-semibold text-slate-300">Rules:</span> {g.rules}
        </p>
      )}
      {g.grace_until && (
        <p className="mt-1.5 rounded-md bg-warn/10 px-2 py-1 text-xs text-warn">
          You no longer meet this group&apos;s rules. You leave it on {new Date(g.grace_until).toLocaleDateString()} unless you meet them
          again.
        </p>
      )}

      <div className="mt-3 flex items-center gap-3 text-xs text-slate-500">
        <span className="flex items-center gap-1">
          <Users className="h-3.5 w-3.5" /> {g.member_count}
        </span>
        {g.status === "manager" && (
          <span className="flex items-center gap-1 text-accent">
            <Crown className="h-3.5 w-3.5" /> Manager
          </span>
        )}
        {g.can_manage && g.pending_count > 0 && (
          <span className="rounded-full bg-warn/15 px-2 py-0.5 font-semibold text-warn">
            {g.pending_count} request{g.pending_count === 1 ? "" : "s"}
          </span>
        )}
      </div>

      {asking && (
        <div className="mt-3 space-y-2">
          <textarea
            className={`${input} min-h-[60px] text-xs`}
            value={note}
            maxLength={500}
            onChange={(e) => setNote(e.target.value)}
            placeholder="Optional note for the managers (e.g. your experience)"
            autoFocus
          />
          <div className="flex justify-end gap-2">
            <button
              onClick={() => setAsking(false)}
              className="px-2 text-xs text-slate-400 hover:text-slate-200"
            >
              Cancel
            </button>
            <button
              onClick={() => join(note.trim() || undefined)}
              disabled={busy}
              className={primaryBtn}
            >
              Send request
            </button>
          </div>
        </div>
      )}

      {error && <p className="mt-2 text-xs text-red-300">{error}</p>}

      {!asking && (
        <div className="mt-4 flex items-center justify-between gap-2 border-t border-line pt-3">
          <div>
            {isMember ? (
              <button
                onClick={leave}
                disabled={busy}
                className="inline-flex items-center gap-1.5 text-xs text-slate-400 hover:text-red-300"
              >
                <LogOut className="h-3.5 w-3.5" /> Leave
              </button>
            ) : g.status === "pending" ? (
              <span className="flex items-center gap-2 text-xs text-slate-400">
                Request sent
                <button
                  onClick={() =>
                    act(() => apiSend("POST", `/api/v1/groups/${g.id}/leave`))
                  }
                  disabled={busy}
                  className="text-slate-500 underline hover:text-slate-200"
                >
                  Withdraw
                </button>
              </span>
            ) : !g.eligible ? (
              <span className="flex items-center gap-1.5 text-xs text-slate-500">
                <Lock className="h-3.5 w-3.5" /> Not open to your State
              </span>
            ) : g.kind === "open" ? (
              <button
                onClick={() => join()}
                disabled={busy}
                className={primaryBtn}
              >
                {busy && <Loader2 className="h-3.5 w-3.5 animate-spin" />} Join
              </button>
            ) : g.kind === "requestable" ? (
              <button
                onClick={() => setAsking(true)}
                disabled={busy}
                className={primaryBtn}
              >
                Ask to join
              </button>
            ) : g.kind === "auto" ? (
              <span className="text-xs text-slate-500">
                Added by its rules
              </span>
            ) : (
              <span className="text-xs text-slate-500">
                Managers add members
              </span>
            )}
          </div>
          {g.can_manage && (
            <button onClick={onManage} className={ghostBtn}>
              <Settings2 className="h-3.5 w-3.5" /> Manage
            </button>
          )}
        </div>
      )}
    </article>
  );
}

/* ── Manager drawer ────────────────────────────────────────────────────────────── */

function ManageDrawer({
  group,
  onClose,
  onChanged,
}: {
  group: GroupCard;
  onClose: () => void;
  onChanged: () => void;
}) {
  const [view, setView] = useState<ManageView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [pilotQuery, setPilotQuery] = useState("");
  const [hits, setHits] = useState<PilotHit[]>([]);
  const [picked, setPicked] = useState<PilotHit | null>(null);
  const [overrideEligibility, setOverrideEligibility] = useState(false);
  const [memberQuery, setMemberQuery] = useState("");
  const [debouncedQuery, setDebouncedQuery] = useState("");
  const [memberPage, setMemberPage] = useState(0);
  const searchGen = useRef(0);
  const { rows: requestRows, pager: requestPager } = usePaged(
    view?.requests ?? [],
  );
  const base = `/api/v1/groups/${group.id}`;

  useEffect(() => {
    const t = setTimeout(() => {
      const next = memberQuery.trim();
      setDebouncedQuery((prev) => {
        if (prev !== next) setMemberPage(0);
        return next;
      });
    }, 250);
    return () => clearTimeout(t);
  }, [memberQuery]);

  const load = useCallback(() => {
    const params = new URLSearchParams();
    if (debouncedQuery) params.set("q", debouncedQuery);
    params.set("page", String(memberPage));
    apiGet<ManageView>(`${base}/manage?${params}`)
      .then(setView)
      .catch((e) => setError(errorMessage(e)));
  }, [base, debouncedQuery, memberPage]);
  useEffect(load, [load]);

  useEffect(() => {
    if (picked) return;
    const q = pilotQuery.trim();
    if (q.length < 3) {
      setHits([]);
      return;
    }
    const gen = ++searchGen.current;
    const t = setTimeout(() => {
      apiGet<PilotHit[]>(`${base}/pilots?q=${encodeURIComponent(q)}`)
        .then((rows) => {
          if (searchGen.current === gen) setHits(rows);
        })
        .catch((e) => {
          if (searchGen.current === gen) setError(errorMessage(e));
        });
    }, 300);
    return () => clearTimeout(t);
  }, [pilotQuery, picked, base]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const act = async (key: string, fn: () => Promise<unknown>) => {
    setBusy(key);
    setError(null);
    try {
      await fn();
      load();
      onChanged();
      return true;
    } catch (e) {
      setError(errorMessage(e));
      return false;
    } finally {
      setBusy(null);
    }
  };

  const add = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!picked || (!picked.eligible && !overrideEligibility)) return;
    const accountId = picked.account_id;
    const override = !picked.eligible && overrideEligibility;
    if (
      await act("add", () =>
        apiSend("POST", `${base}/members`, {
          account_id: accountId,
          override_eligibility: override,
        }),
      )
    ) {
      setPilotQuery("");
      setPicked(null);
      setHits([]);
      setOverrideEligibility(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex justify-end bg-slate-950/70"
      onClick={onClose}
      role="dialog"
      aria-modal="true"
      aria-labelledby="manage-title"
    >
      <aside
        className="nx-rise flex h-full w-full max-w-lg flex-col border-l border-line bg-surface"
        onClick={(e) => e.stopPropagation()}
      >
        <header className="flex items-center justify-between border-b border-line px-5 py-4">
          <div>
            <h2
              id="manage-title"
              className="text-base font-bold text-slate-100"
            >
              {group.name}
            </h2>
            <p className="text-xs text-slate-500">Requests and members</p>
          </div>
          <button
            onClick={onClose}
            className="rounded p-1.5 text-slate-400 hover:bg-raised hover:text-slate-100"
            aria-label="Close"
          >
            <X className="h-4 w-4" />
          </button>
        </header>

        <div className="flex-1 space-y-6 overflow-y-auto p-5">
          {error && (
            <p className="rounded-md border border-red-500/30 bg-red-500/10 px-3 py-2 text-xs text-red-200">
              {error}
            </p>
          )}
          {!view && !error && (
            <p className="text-xs text-slate-500">Loading…</p>
          )}

          {view && (
            <>
              <section className="space-y-2">
                <h3 className="text-sm font-semibold text-slate-100">
                  Requests{" "}
                  <span className="font-mono-tabular text-xs text-slate-500">
                    {view.requests.length}
                  </span>
                </h3>
                {view.requests.length === 0 ? (
                  <p className="text-xs text-slate-500">Nobody is waiting.</p>
                ) : (
                  <ul className="divide-y divide-line rounded-xl border border-line">
                    {requestRows.map((r) => (
                      <li key={r.id} className="space-y-2 px-3 py-2.5">
                        <div className="flex items-center gap-3">
                          <Portrait id={r.character_id} />
                          <div className="min-w-0 flex-1">
                            <div className="truncate text-sm font-semibold text-slate-100">
                              {r.character_name ?? "Unknown pilot"}
                            </div>
                            <div className="text-xs text-slate-500">
                              {r.state_name ?? "No State"} · asked{" "}
                              {when(r.created_at)}
                            </div>
                          </div>
                          <button
                            onClick={() =>
                              act(r.id, () =>
                                apiSend("POST", `${base}/requests/${r.id}`, {
                                  approve: false,
                                }),
                              )
                            }
                            disabled={busy !== null}
                            className="rounded-md px-2.5 py-1.5 text-xs text-slate-400 hover:bg-red-500/10 hover:text-red-300"
                          >
                            Reject
                          </button>
                          <button
                            onClick={() =>
                              act(r.id, () =>
                                apiSend("POST", `${base}/requests/${r.id}`, {
                                  approve: true,
                                }),
                              )
                            }
                            disabled={busy !== null || !r.eligible}
                            title={
                              r.eligible
                                ? undefined
                                : "This pilot's State can't join the group"
                            }
                            className={primaryBtn}
                          >
                            {busy === r.id ? (
                              <Loader2 className="h-3.5 w-3.5 animate-spin" />
                            ) : (
                              <Check className="h-3.5 w-3.5" />
                            )}{" "}
                            Approve
                          </button>
                        </div>
                        {r.note && (
                          <p className="rounded-md bg-canvas px-3 py-2 text-xs text-slate-300">
                            “{r.note}”
                          </p>
                        )}
                        {!r.eligible && (
                          <p className="text-xs text-warn">
                            Their State can no longer join this group.
                          </p>
                        )}
                      </li>
                    ))}
                  </ul>
                )}
                <Pager {...requestPager} />
              </section>

              <section className="space-y-2">
                <h3 className="text-sm font-semibold text-slate-100">
                  Members{" "}
                  <span className="font-mono-tabular text-xs text-slate-500">
                    {view.member_total}
                  </span>
                </h3>
                <form onSubmit={add} className="space-y-2">
                  <div className="flex gap-2">
                    <input
                      className={input}
                      value={pilotQuery}
                      onChange={(e) => {
                        setPilotQuery(e.target.value);
                        setPicked(null);
                        setOverrideEligibility(false);
                      }}
                      placeholder="Search pilots (3 or more characters)"
                      autoComplete="off"
                      spellCheck={false}
                      aria-label="Search pilots to add"
                    />
                    <button
                      type="submit"
                      disabled={
                        !picked ||
                        (!picked.eligible && !overrideEligibility) ||
                        busy !== null
                      }
                      className={ghostBtn}
                    >
                      {busy === "add" ? (
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      ) : (
                        <UserPlus className="h-3.5 w-3.5" />
                      )}{" "}
                      Add
                    </button>
                  </div>
                  {hits.length > 0 && !picked && (
                    <ul className="max-h-48 overflow-y-auto rounded-lg border border-line">
                      {hits.map((hit) => (
                        <li key={`${hit.account_id}-${hit.character_id}`}>
                          <button
                            type="button"
                            className={`block w-full px-3 py-2 text-left text-sm hover:bg-slate-800 ${
                              hit.eligible ? "text-slate-200" : "text-slate-500"
                            }`}
                            onClick={() => {
                              setPicked(hit);
                              setHits([]);
                              setPilotQuery(hit.character_name);
                              setOverrideEligibility(false);
                            }}
                          >
                            {hit.character_name}
                            <span className="mt-0.5 block text-xs text-slate-500">
                              main {hit.main_name} · {hit.corporation_name ?? "—"} ·{" "}
                              {hit.state_name ?? "No State"}
                              {!hit.eligible && " · not eligible"}
                            </span>
                          </button>
                        </li>
                      ))}
                    </ul>
                  )}
                  {picked && (
                    <div className="rounded-md border border-line bg-canvas px-3 py-2 text-sm text-slate-200">
                      <p>
                        {picked.character_name}
                        <span className="ml-2 text-xs text-slate-400">
                          main {picked.main_name} · {picked.corporation_name ?? "—"} ·{" "}
                          {picked.state_name ?? "No State"}
                        </span>
                      </p>
                      {!picked.eligible && (
                        <div className="mt-2 space-y-2 text-xs text-slate-400">
                          <p>
                            State {picked.state_name ?? "Unknown"} isn't allowed in this group.{" "}
                            <Link
                              to={`/admin/states?tab=groups&group=${group.id}#eligible-states`}
                              className="text-accent hover:underline"
                            >
                              Allowed States
                            </Link>
                          </p>
                          <label className="flex items-start gap-2 text-slate-300">
                            <input
                              type="checkbox"
                              className="mt-0.5"
                              checked={overrideEligibility}
                              onChange={(e) => setOverrideEligibility(e.target.checked)}
                            />
                            <span>
                              Add anyway (override state restriction). This stays if they move
                              between member States, and is removed if they fall to a non-member
                              State such as Guest or Blue.
                            </span>
                          </label>
                        </div>
                      )}
                    </div>
                  )}
                </form>
                <ListSearch
                  value={memberQuery}
                  onChange={setMemberQuery}
                  placeholder="Find a member by character name"
                  className="w-full"
                />
                {view.member_total === 0 && !debouncedQuery ? (
                  <p className="text-xs text-slate-500">No members yet.</p>
                ) : view.members.length === 0 ? (
                  <p className="text-xs text-slate-500">No members match.</p>
                ) : (
                  <ul className="divide-y divide-line rounded-xl border border-line">
                    {view.members.map((m) => (
                      <li
                        key={m.account_id}
                        className="flex items-center gap-3 px-3 py-2.5"
                      >
                        <Portrait id={m.character_id} />
                        <div className="min-w-0 flex-1">
                          <div className="flex items-center gap-1.5 truncate text-sm font-semibold text-slate-100">
                            {m.character_name ?? "Unknown pilot"}
                            {m.is_manager && (
                              <Crown
                                className="h-3.5 w-3.5 text-accent"
                                aria-label="Manager"
                              />
                            )}
                          </div>
                          <div className="text-xs text-slate-500">
                            {m.corporation_name ?? "—"}
                            {m.alliance_name ? ` · ${m.alliance_name}` : ""} ·{" "}
                            {m.state_name ?? "No State"}
                          </div>
                          <div className="text-xs text-slate-500">
                            {m.source === "manual"
                              ? `Manual${m.added_by_name ? ` by ${m.added_by_name}` : ""} · ${when(m.joined_at)}`
                              : `Automatic · since ${when(m.joined_at)}`}
                          </div>
                          {m.grace_until && (
                            <div className="text-xs text-warn">
                              Doesn&apos;t meet the rules · leaves {when(m.grace_until)}
                            </div>
                          )}
                          {m.matches_rules === false && m.source === "manual" && (
                            <div className="text-xs text-warn">
                              Added by hand, doesn&apos;t meet the rules
                            </div>
                          )}
                        </div>
                        {view.can_set_managers && (
                          <button
                            onClick={() =>
                              act(`mgr-${m.account_id}`, () =>
                                apiSend(
                                  "PUT",
                                  `${base}/members/${m.account_id}/manager`,
                                  { is_manager: !m.is_manager },
                                ),
                              )
                            }
                            disabled={busy !== null}
                            className="rounded-md px-2.5 py-1.5 text-xs text-slate-400 hover:bg-raised hover:text-slate-100"
                          >
                            {m.is_manager ? "Unmake manager" : "Make manager"}
                          </button>
                        )}
                        {(!m.is_manager || view.can_set_managers) && (
                          <button
                            onClick={() => {
                              if (
                                window.confirm(
                                  `Remove ${m.character_name ?? "this pilot"} from ${group.name}?`,
                                )
                              )
                                void act(`rm-${m.account_id}`, () =>
                                  apiSend(
                                    "DELETE",
                                    `${base}/members/${m.account_id}`,
                                  ),
                                );
                            }}
                            disabled={busy !== null}
                            className="rounded p-1.5 text-slate-500 hover:bg-red-500/10 hover:text-red-300"
                            aria-label={`Remove ${m.character_name ?? "member"}`}
                          >
                            <X className="h-4 w-4" />
                          </button>
                        )}
                      </li>
                    ))}
                  </ul>
                )}
                <Pager
                  page={view.member_page}
                  pages={Math.max(1, Math.ceil(view.member_total / PAGE_SIZE))}
                  total={view.member_total}
                  setPage={setMemberPage}
                />
              </section>
            </>
          )}
        </div>
      </aside>
    </div>
  );
}
