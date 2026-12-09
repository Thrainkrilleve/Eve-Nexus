// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useCallback, useEffect, useMemo, useState } from "react";
import { Link, useSearchParams } from "react-router-dom";
import {
  ChevronRight,
  Eye,
  Loader2,
  Pencil,
  Pin,
  PinOff,
  Plus,
  Trash2,
  Users,
} from "lucide-react";
import { apiGet, apiSend, errorMessage } from "../lib/api";
import { Markdown } from "../lib/markdown";
import { OrgLogo } from "../components/OrgLogo";
import { ListSearch, Pager, usePaged } from "../components/Pager";
import { hasPermission, useMe } from "../lib/me";
import { ShareReminder } from "../components/ShareReminder";

/** Mirrors crates/core-api/src/org.rs and home.rs. */
interface UnitSummary {
  id: string;
  kind: "coalition" | "alliance" | "corporation";
  name: string;
  slug: string;
  eve_id: number | null;
  parent_id: string | null;
  /** A corporation outside the alliance that a member corporation keeps (org.rs). */
  is_holding?: boolean;
}
interface MyOrg {
  configured: boolean;
  chain: UnitSummary[];
  leads: UnitSummary[];
}
interface Leader {
  source: string;
  character_id: number | null;
  character_name: string | null;
}
interface UnitDetail {
  unit: UnitSummary;
  about: string;
  path: UnitSummary[];
  can_lead: boolean;
  leaders: Leader[];
  member_count: number;
  children: (UnitSummary & { member_count: number })[] | null;
  members:
    | {
        character_id: number;
        character_name: string;
        corporation_id: number;
        alliance_id: number | null;
        token_status: string | null;
        restricted_categories: string[];
      }[]
    | null;
}
interface Post {
  id: string;
  title: string;
  body: string;
  pinned: boolean;
  author_character_id: number | null;
  author_name: string | null;
  edited_by_name: string | null;
  created_at: string;
  updated_at: string;
}
interface Feed {
  can_edit: boolean;
  posts: Post[];
}

const input =
  "w-full rounded-md border border-line bg-canvas px-2.5 py-1.5 text-sm text-slate-100 placeholder:text-slate-600 focus:border-accent focus:outline-none";
const primaryBtn =
  "inline-flex items-center gap-1.5 rounded-md bg-accent px-3.5 py-1.5 text-xs font-semibold text-canvas hover:brightness-110 disabled:cursor-not-allowed disabled:opacity-40";
const ghostBtn =
  "inline-flex items-center gap-1.5 rounded-md border border-line px-3 py-1.5 text-xs text-slate-200 hover:border-slate-600 disabled:opacity-40";

const KIND = {
  coalition: "Coalition",
  alliance: "Alliance",
  corporation: "Corporation",
} as const;
const SOURCE: Record<string, string> = {
  ceo: "CEO",
  director: "Director",
  executor_ceo: "Executor CEO",
  executor_director: "Executor director",
  group: "Leadership",
};

const when = (iso: string) =>
  new Date(iso).toLocaleString([], {
    day: "numeric",
    month: "short",
    year: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });

const MD_HELP =
  "**bold**, *italic*, [link](https://…), - lists, # headings, > quotes";

/** Text area with a Write / Preview switch. */
function MarkdownField({
  value,
  onChange,
  rows,
  placeholder,
}: {
  value: string;
  onChange: (v: string) => void;
  rows: number;
  placeholder: string;
}) {
  const [preview, setPreview] = useState(false);
  return (
    <div className="space-y-1.5">
      <div className="flex gap-1 text-xs">
        {(["Write", "Preview"] as const).map((t) => (
          <button
            key={t}
            type="button"
            onClick={() => setPreview(t === "Preview")}
            className={`rounded-md px-2.5 py-1 ${preview === (t === "Preview") ? "bg-accent/12 text-accent" : "text-slate-400 hover:text-slate-200"}`}
          >
            {t === "Preview" && <Eye className="mr-1 inline h-3 w-3" />}
            {t}
          </button>
        ))}
      </div>
      {preview ? (
        <div className="min-h-24 rounded-md border border-line bg-canvas px-3 py-2">
          {value.trim() ? (
            <Markdown text={value} />
          ) : (
            <p className="text-xs text-slate-500">Nothing to preview.</p>
          )}
        </div>
      ) : (
        <textarea
          className={`${input} font-sans`}
          rows={rows}
          value={value}
          onChange={(e) => onChange(e.target.value)}
          placeholder={placeholder}
        />
      )}
      <p className="text-[11px] text-slate-500">{MD_HELP}</p>
    </div>
  );
}

function PostEditor({
  initial,
  onSave,
  onCancel,
}: {
  initial?: Post;
  onSave: (p: {
    title: string;
    body: string;
    pinned: boolean;
  }) => Promise<void>;
  onCancel: () => void;
}) {
  const [title, setTitle] = useState(initial?.title ?? "");
  const [body, setBody] = useState(initial?.body ?? "");
  const [pinned, setPinned] = useState(initial?.pinned ?? false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      await onSave({ title, body, pinned });
    } catch (err) {
      setError(errorMessage(err));
      setBusy(false);
    }
  };

  return (
    <form
      onSubmit={submit}
      className="nx-rise space-y-3 rounded-2xl border border-accent/40 bg-surface p-4"
    >
      <input
        className={`${input} font-semibold`}
        value={title}
        onChange={(e) => setTitle(e.target.value)}
        placeholder="Title"
        maxLength={120}
        autoFocus
      />
      <MarkdownField
        value={body}
        onChange={setBody}
        rows={8}
        placeholder="What's happening? Fleet times, ops, news…"
      />
      <div className="flex flex-wrap items-center justify-between gap-3">
        <label className="flex items-center gap-2 text-xs text-slate-300">
          <input
            type="checkbox"
            checked={pinned}
            onChange={(e) => setPinned(e.target.checked)}
            className="accent-[var(--color-accent)]"
          />
          Pin to the top
        </label>
        <div className="flex gap-2">
          <button type="button" onClick={onCancel} className={ghostBtn}>
            Cancel
          </button>
          <button className={primaryBtn} disabled={busy || !title.trim()}>
            {busy && <Loader2 className="h-3.5 w-3.5 animate-spin" />}{" "}
            {initial ? "Save" : "Post update"}
          </button>
        </div>
      </div>
      {error && <p className="text-xs text-red-300">{error}</p>}
    </form>
  );
}

function PostCard({
  post,
  canEdit,
  onChanged,
}: {
  post: Post;
  canEdit: boolean;
  onChanged: () => void;
}) {
  const [editing, setEditing] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const save = async (p: { title: string; body: string; pinned: boolean }) => {
    await apiSend("PUT", `/api/v1/org/posts/${post.id}`, p);
    setEditing(false);
    onChanged();
  };
  const run = async (fn: () => Promise<unknown>) => {
    setError(null);
    try {
      await fn();
      onChanged();
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  if (editing)
    return (
      <PostEditor
        initial={post}
        onSave={save}
        onCancel={() => setEditing(false)}
      />
    );

  const edited = post.updated_at !== post.created_at;
  return (
    <article
      className={`nx-rise rounded-2xl border bg-surface p-5 ${post.pinned ? "border-accent/40" : "border-line"}`}
    >
      <header className="mb-3 flex items-start gap-3">
        {post.author_character_id ? (
          <img
            src={`https://images.evetech.net/characters/${post.author_character_id}/portrait?size=64`}
            alt=""
            className="h-9 w-9 rounded-full"
          />
        ) : (
          <span className="h-9 w-9 rounded-full bg-canvas" />
        )}
        <div className="min-w-0 flex-1">
          <h3 className="flex items-center gap-2 font-semibold text-slate-100">
            {post.pinned && (
              <Pin
                className="h-3.5 w-3.5 shrink-0 text-accent"
                aria-label="Pinned"
              />
            )}
            <span className="truncate">{post.title}</span>
          </h3>
          <p className="text-xs text-slate-500">
            {post.author_name ?? "Former member"} · {when(post.created_at)}
            {edited &&
              ` · edited${post.edited_by_name ? ` by ${post.edited_by_name}` : ""} ${when(post.updated_at)}`}
          </p>
        </div>
        {canEdit && (
          <div className="flex shrink-0 gap-1">
            <button
              title={post.pinned ? "Unpin" : "Pin to the top"}
              onClick={() =>
                void run(() =>
                  apiSend("PUT", `/api/v1/org/posts/${post.id}`, {
                    title: post.title,
                    body: post.body,
                    pinned: !post.pinned,
                  }),
                )
              }
              className="rounded-md p-1.5 text-slate-400 hover:bg-canvas hover:text-slate-100"
            >
              {post.pinned ? (
                <PinOff className="h-3.5 w-3.5" />
              ) : (
                <Pin className="h-3.5 w-3.5" />
              )}
            </button>
            <button
              title="Edit"
              onClick={() => setEditing(true)}
              className="rounded-md p-1.5 text-slate-400 hover:bg-canvas hover:text-slate-100"
            >
              <Pencil className="h-3.5 w-3.5" />
            </button>
            <button
              title="Delete"
              onClick={() => {
                if (
                  window.confirm(
                    `Delete "${post.title}"? This can't be undone.`,
                  )
                )
                  void run(() =>
                    apiSend("DELETE", `/api/v1/org/posts/${post.id}`),
                  );
              }}
              className="rounded-md p-1.5 text-slate-400 hover:bg-red-500/10 hover:text-red-300"
            >
              <Trash2 className="h-3.5 w-3.5" />
            </button>
          </div>
        )}
      </header>
      {post.body && <Markdown text={post.body} />}
      {error && <p className="mt-2 text-xs text-red-300">{error}</p>}
    </article>
  );
}

function About({
  detail,
  onChanged,
}: {
  detail: UnitDetail;
  onChanged: () => void;
}) {
  const [editing, setEditing] = useState(false);
  const [text, setText] = useState(detail.about);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  if (!detail.about && !detail.can_lead) return null;

  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      await apiSend("PUT", `/api/v1/org/units/${detail.unit.id}/about`, {
        about: text,
      });
      setEditing(false);
      onChanged();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="rounded-2xl border border-line bg-surface p-5">
      <div className="mb-2 flex items-center justify-between">
        <h2 className="text-xs font-semibold tracking-wider text-slate-500 uppercase">
          About
        </h2>
        {detail.can_lead && !editing && (
          <button
            onClick={() => {
              setText(detail.about);
              setEditing(true);
            }}
            className="inline-flex items-center gap-1 text-xs text-slate-400 hover:text-slate-100"
          >
            <Pencil className="h-3 w-3" /> Edit
          </button>
        )}
      </div>
      {editing ? (
        <div className="space-y-2">
          <MarkdownField
            value={text}
            onChange={setText}
            rows={5}
            placeholder="Who you are, how to join fleets, where the Discord channels are…"
          />
          <div className="flex justify-end gap-2">
            <button onClick={() => setEditing(false)} className={ghostBtn}>
              Cancel
            </button>
            <button
              onClick={() => void save()}
              disabled={busy}
              className={primaryBtn}
            >
              Save
            </button>
          </div>
          {error && <p className="text-xs text-red-300">{error}</p>}
        </div>
      ) : detail.about ? (
        <Markdown text={detail.about} />
      ) : (
        <p className="text-xs text-slate-500">
          Nothing here yet. Add a short welcome: who you are, fleet times, where
          to ask for help.
        </p>
      )}
    </section>
  );
}

function UnitPage({
  id,
  onOpen,
}: {
  id: string;
  onOpen: (id: string) => void;
}) {
  const [detail, setDetail] = useState<UnitDetail | null>(null);
  const [feed, setFeed] = useState<Feed | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [writing, setWriting] = useState(false);
  const [showMembers, setShowMembers] = useState(false);
  const [memberQuery, setMemberQuery] = useState("");
  const foundMembers = useMemo(() => {
    const q = memberQuery.trim().toLowerCase();
    return (detail?.members ?? []).filter(
      (m) => !q || m.character_name.toLowerCase().includes(q),
    );
  }, [detail?.members, memberQuery]);
  const { rows: memberRows, pager: memberPager } = usePaged(
    foundMembers,
    `${id}|${memberQuery}`,
  );

  const load = useCallback(() => {
    setError(null);
    Promise.all([
      apiGet<UnitDetail>(`/api/v1/org/units/${id}`),
      apiGet<Feed>(`/api/v1/org/units/${id}/posts`),
    ])
      .then(([d, f]) => {
        setDetail(d);
        setFeed(f);
      })
      .catch((e) => setError(errorMessage(e)));
  }, [id]);
  useEffect(() => {
    setDetail(null);
    setFeed(null);
    setWriting(false);
    setShowMembers(false);
    load();
  }, [load]);

  if (error) return <p className="text-sm text-red-300">{error}</p>;
  if (!detail || !feed)
    return <p className="text-xs text-slate-500">Loading…</p>;
  const u = detail.unit;

  return (
    <div className="space-y-5">
      <section className="nx-rise flex flex-wrap items-center gap-4 rounded-2xl border border-line bg-surface p-5">
        <OrgLogo unit={u} size="h-16 w-16" />
        <div className="min-w-0 flex-1">
          {detail.path.length > 0 && (
            <nav className="mb-0.5 flex flex-wrap items-center gap-1 text-xs text-slate-500">
              {detail.path.map((p) => (
                <span key={p.id} className="flex items-center gap-1">
                  <button
                    onClick={() => onOpen(p.id)}
                    className="hover:text-slate-200"
                  >
                    {p.name}
                  </button>
                  <ChevronRight className="h-3 w-3" />
                </span>
              ))}
            </nav>
          )}
          <h1 className="truncate text-2xl font-bold text-slate-100">
            {u.name}
          </h1>
          {u.is_holding ? (
            <p className="text-xs text-slate-400">
              Holding corporation
              {detail.path.length > 0 &&
                ` of ${detail.path[detail.path.length - 1].name}`}{" "}
              · seen only by its leaders
            </p>
          ) : (
            <p className="text-xs text-slate-400">
              {KIND[u.kind]} · <Users className="inline h-3 w-3" />{" "}
              {detail.member_count} pilot
              {detail.member_count === 1 ? "" : "s"} on Sovrel
            </p>
          )}
        </div>
        {detail.leaders.length > 0 && (
          <div className="flex flex-wrap gap-1.5 text-xs">
            {detail.leaders.slice(0, 6).map((l, i) => (
              <span
                key={i}
                className="flex items-center gap-1.5 rounded-full border border-line py-0.5 pr-2.5 pl-0.5 text-slate-200"
              >
                {l.character_id && (
                  <img
                    src={`https://images.evetech.net/characters/${l.character_id}/portrait?size=32`}
                    alt=""
                    className="h-5 w-5 rounded-full"
                  />
                )}
                {l.character_name ?? "Pilot"}{" "}
                <span className="text-slate-500">
                  {SOURCE[l.source] ?? l.source}
                </span>
              </span>
            ))}
            {detail.leaders.length > 6 && (
              <span className="py-0.5 text-slate-500">
                +{detail.leaders.length - 6} more
              </span>
            )}
          </div>
        )}
      </section>

      <div className="grid gap-5 lg:grid-cols-[1fr_18rem]">
        <div className="space-y-4">
          <div className="flex items-center justify-between">
            <h2 className="text-xs font-semibold tracking-wider text-slate-500 uppercase">
              Updates
            </h2>
            {feed.can_edit && !writing && (
              <button onClick={() => setWriting(true)} className={primaryBtn}>
                <Plus className="h-3.5 w-3.5" /> New update
              </button>
            )}
          </div>
          {writing && (
            <PostEditor
              onCancel={() => setWriting(false)}
              onSave={async (p) => {
                await apiSend("POST", `/api/v1/org/units/${id}/posts`, p);
                setWriting(false);
                load();
              }}
            />
          )}
          {feed.posts.length === 0 && !writing && (
            <p className="rounded-2xl border border-dashed border-line px-5 py-8 text-center text-sm text-slate-500">
              No updates yet.
              {feed.can_edit &&
                " Post the first one: fleet times, news, or a welcome."}
            </p>
          )}
          {feed.posts.map((p) => (
            <PostCard
              key={p.id}
              post={p}
              canEdit={feed.can_edit}
              onChanged={load}
            />
          ))}
        </div>

        <aside className="space-y-4">
          <About key={detail.about} detail={detail} onChanged={load} />
          {u.kind === "corporation" && !u.is_holding && detail.can_lead && (
            <HoldingCorps unitId={u.id} onOpen={onOpen} />
          )}
          {detail.children && detail.children.some((c) => !c.is_holding) && (
            <section className="rounded-2xl border border-line bg-surface p-5">
              <h2 className="mb-2 text-xs font-semibold tracking-wider text-slate-500 uppercase">
                {u.kind === "coalition" ? "Alliances" : "Corporations"}
              </h2>
              <ul className="space-y-1">
                {detail.children
                  .filter((c) => !c.is_holding)
                  .map((c) => (
                    <li key={c.id}>
                      <button
                        onClick={() => onOpen(c.id)}
                        className="flex w-full items-center gap-2 rounded-lg px-1.5 py-1 text-left text-sm text-slate-200 hover:bg-canvas"
                      >
                        <OrgLogo unit={c} size="h-6 w-6" />
                        <span className="flex-1 truncate">{c.name}</span>
                        <span className="text-xs text-slate-500">
                          {c.member_count}
                        </span>
                      </button>
                    </li>
                  ))}
              </ul>
            </section>
          )}
          {detail.members && (
            <section className="rounded-2xl border border-line bg-surface p-5">
              <button
                onClick={() => setShowMembers((s) => !s)}
                className="flex w-full items-center justify-between text-xs font-semibold tracking-wider text-slate-500 uppercase"
              >
                Members ({detail.members.length}){" "}
                <ChevronRight
                  className={`h-3.5 w-3.5 transition ${showMembers ? "rotate-90" : ""}`}
                />
              </button>
              {showMembers && detail.members.length > 10 && (
                <div className="mt-2">
                  <ListSearch
                    value={memberQuery}
                    onChange={setMemberQuery}
                    placeholder="Find a member"
                    className="w-full"
                  />
                </div>
              )}
              {showMembers && (
                <ul className="mt-2 space-y-1">
                  {memberRows.length === 0 && (
                    <li className="text-xs text-slate-500">
                      No members match.
                    </li>
                  )}
                  {memberRows.map((m) => (
                    <li key={m.character_id} className="text-sm text-slate-300">
                      <div className="flex items-center gap-2">
                        <img
                          src={`https://images.evetech.net/characters/${m.character_id}/portrait?size=32`}
                          alt=""
                          className="h-5 w-5 rounded-full"
                        />
                        <Link
                          to={`/pilot/${m.character_id}`}
                          className="flex-1 truncate hover:text-accent"
                          title="Open the character page (recorded in the audit log)"
                        >
                          {m.character_name}
                        </Link>
                        {m.token_status !== "valid" && (
                          <span className="rounded-full bg-warn/15 px-1.5 py-0.5 text-[10px] text-amber-300">
                            {m.token_status === "missing_scopes"
                              ? "Missing scopes"
                              : m.token_status
                                ? "Token lost"
                                : "No token"}
                          </span>
                        )}
                      </div>
                      {m.restricted_categories.length > 0 && (
                        <p className="pl-7 text-[11px] text-slate-500">
                          Switched off: {m.restricted_categories.join(", ")}
                        </p>
                      )}
                    </li>
                  ))}
                </ul>
              )}
              {showMembers && <Pager {...memberPager} />}
              <p className="mt-2 text-[11px] text-slate-500">
                Only leaders see this list.
              </p>
            </section>
          )}
        </aside>
      </div>
    </div>
  );
}

interface Holding {
  id: string;
  corporation_id: number;
  name: string;
  alliance_id: number | null;
  member_count: number | null;
  registered_characters: number;
}
interface CorpHit {
  id: number;
  name: string;
}

/**
 * A corporation's holding corps, for its CEO, directors and leadership group. The server answers
 * 404 to anyone else (alliance leaders included), and the section stays hidden.
 */
function HoldingCorps({
  unitId,
  onOpen,
}: {
  unitId: string;
  onOpen: (id: string) => void;
}) {
  const [list, setList] = useState<Holding[] | null>(null);
  const [hidden, setHidden] = useState(false);
  const [adding, setAdding] = useState(false);
  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<CorpHit[] | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const base = `/api/v1/org/units/${unitId}/holdings`;

  const load = useCallback(() => {
    apiGet<Holding[]>(base)
      .then(setList)
      .catch(() => setHidden(true));
  }, [base]);
  useEffect(load, [load]);

  const run = async (f: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await f();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };
  const search = (e: React.FormEvent) => {
    e.preventDefault();
    void run(async () => {
      setHits(
        await apiGet<CorpHit[]>(
          `/api/v1/org/holdings/lookup?name=${encodeURIComponent(query.trim())}`,
        ),
      );
    });
  };

  if (hidden || !list) return null;
  return (
    <section className="rounded-2xl border border-line bg-surface p-5">
      <div className="mb-2 flex items-center justify-between">
        <h2 className="text-xs font-semibold tracking-wider text-slate-500 uppercase">
          Holding corps
        </h2>
        <button
          onClick={() => {
            setAdding((a) => !a);
            setHits(null);
            setError(null);
          }}
          className="flex items-center gap-1 text-xs text-slate-400 hover:text-slate-100"
        >
          <Plus className="h-3.5 w-3.5" /> Add
        </button>
      </div>
      <p className="mb-2 text-[11px] text-slate-500">
        Corporations outside the alliance that you keep for structures, assets
        or ISK. Only your corporation&apos;s leaders see them; alliance pages
        leave them out. Being in one gives no access.
      </p>
      {adding && (
        <div className="mb-3 space-y-2 rounded-xl border border-line p-2.5">
          <form onSubmit={search} className="flex gap-1.5">
            <input
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="Corporation name"
              aria-label="Corporation name"
              className="min-w-0 flex-1 rounded-lg border border-line bg-canvas px-2 py-1 text-xs text-slate-100"
            />
            <button
              disabled={busy || query.trim().length < 3}
              className="rounded-lg border border-line px-2 text-xs text-slate-200 disabled:opacity-40"
            >
              Find
            </button>
          </form>
          {hits && hits.length === 0 && (
            <p className="text-[11px] text-slate-500">
              No corporation by that name. EVE matches whole names.
            </p>
          )}
          {hits?.map((h) => (
            <button
              key={h.id}
              disabled={busy}
              onClick={() =>
                void run(async () => {
                  await apiSend("POST", base, { corporation_id: h.id });
                  setAdding(false);
                  setHits(null);
                  setQuery("");
                  load();
                })
              }
              className="flex w-full items-center gap-2 rounded-lg px-1.5 py-1 text-left text-xs text-slate-200 hover:bg-canvas disabled:opacity-40"
            >
              <img
                src={`https://images.evetech.net/corporations/${h.id}/logo?size=32`}
                alt=""
                className="h-5 w-5 rounded"
              />
              <span className="flex-1 truncate">{h.name}</span>
              <Plus className="h-3.5 w-3.5 text-slate-500" />
            </button>
          ))}
        </div>
      )}
      {error && <p className="mb-2 text-[11px] text-red-300">{error}</p>}
      {list.length === 0 ? (
        <p className="text-xs text-slate-500">None yet.</p>
      ) : (
        <ul className="space-y-1">
          {list.map((h) => (
            <li key={h.id} className="flex items-center gap-2">
              <button
                onClick={() => onOpen(h.id)}
                className="flex min-w-0 flex-1 items-center gap-2 rounded-lg px-1.5 py-1 text-left text-sm text-slate-200 hover:bg-canvas"
              >
                <img
                  src={`https://images.evetech.net/corporations/${h.corporation_id}/logo?size=32`}
                  alt=""
                  className="h-6 w-6 rounded"
                />
                <span className="flex-1 truncate">{h.name}</span>
                <span
                  className="text-xs text-slate-500"
                  title="Characters on Sovrel in this corporation"
                >
                  {h.registered_characters}
                </span>
              </button>
              <button
                disabled={busy}
                onClick={() => {
                  if (
                    !window.confirm(
                      `Remove ${h.name} as a holding corp? Its page, wallet and structure connections go with it.`,
                    )
                  )
                    return;
                  void run(async () => {
                    await apiSend("DELETE", `${base}/${h.id}`);
                    load();
                  });
                }}
                aria-label={`Remove ${h.name}`}
                className="rounded p-1 text-slate-500 hover:text-red-300 disabled:opacity-40"
              >
                <Trash2 className="h-3.5 w-3.5" />
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

/** Home pages: the pilot's corp, alliance and coalition, plus any page they lead. */
export function Home() {
  const { state } = useMe();
  const me = state.status === "ready" ? state.me : null;
  const [org, setOrg] = useState<MyOrg | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [params, setParams] = useSearchParams();

  useEffect(() => {
    apiGet<MyOrg>("/api/v1/org")
      .then(setOrg)
      .catch((e) => setError(errorMessage(e)));
  }, []);

  const open = (id: string) => setParams({ unit: id });

  if (error) return <p className="text-sm text-red-300">{error}</p>;
  if (!org) return <p className="text-xs text-slate-500">Loading…</p>;

  const isOrgAdmin = hasPermission(me, "admin.org.manage");
  if (!org.configured) {
    return (
      <div className="mx-auto max-w-xl rounded-2xl border border-line bg-surface p-6 text-sm text-slate-300">
        <h1 className="mb-1 text-lg font-semibold text-slate-100">
          No home pages yet
        </h1>
        <p>
          This Sovrel hasn't set up its coalition, alliance or corporation yet.
        </p>
        {isOrgAdmin && (
          <Link to="/admin/org" className={`${primaryBtn} mt-4`}>
            Set it up in Admin → Organisation
          </Link>
        )}
      </div>
    );
  }

  const extra = org.leads.filter((u) => !org.chain.some((c) => c.id === u.id));
  const selected = params.get("unit") ?? org.chain[0]?.id ?? org.leads[0]?.id;

  if (!selected) {
    return (
      <div className="mx-auto max-w-xl rounded-2xl border border-line bg-surface p-6 text-sm text-slate-300">
        <h1 className="mb-1 text-lg font-semibold text-slate-100">
          No home page for you yet
        </h1>
        <p>
          Your main character isn't in a member corporation or alliance. If
          you've just joined one, it shows up within the hour.
        </p>
      </div>
    );
  }

  return (
    <div className="mx-auto max-w-6xl space-y-5">
      <ShareReminder />
      <div className="flex flex-wrap items-center gap-2">
        {org.chain.map((u) => (
          <button
            key={u.id}
            onClick={() => open(u.id)}
            className={`inline-flex items-center gap-2 rounded-full border py-1 pr-3.5 pl-1 text-sm ${selected === u.id ? "border-accent bg-accent/10 text-slate-100" : "border-line text-slate-300 hover:border-slate-600"}`}
          >
            <OrgLogo unit={u} size="h-6 w-6" />
            {u.name}
          </button>
        ))}
        {extra.length > 0 && (
          <select
            className="rounded-full border border-line bg-canvas px-3 py-1.5 text-sm text-slate-300 focus:border-accent focus:outline-none"
            value={extra.some((u) => u.id === selected) ? selected : ""}
            onChange={(e) => e.target.value && open(e.target.value)}
          >
            <option value="">Pages you lead…</option>
            {extra.map((u) => (
              <option key={u.id} value={u.id}>
                {KIND[u.kind]}: {u.name}
              </option>
            ))}
          </select>
        )}
      </div>
      <UnitPage id={selected} onOpen={open} />
    </div>
  );
}
