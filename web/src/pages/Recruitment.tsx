// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

/**
 * Recruitment (docs/design/recruitment.md): the public recruiting pages and the apply form
 * (`/join`), the pilot's own applications (`/recruitment`), and the reviewers' list with each
 * corporation's page settings (`/hr/applications`).
 */

import { useCallback, useEffect, useMemo, useState } from "react";
import { Link, useNavigate, useParams, useSearchParams } from "react-router-dom";
import { ArrowLeft, Check, ChevronDown, ChevronUp, LogIn, Plus, Send, Trash2, UserPlus, X } from "lucide-react";
import { apiGet, apiSend, errorMessage } from "../lib/api";
import { evePortrait } from "../lib/eveImages";
import { useMe } from "../lib/me";

/* Mirrors crates/core-api/src/recruitment.rs */
interface PublicPage {
  org_unit_id: string;
  corporation_id: number | null;
  name: string;
  alliance: string | null;
  headline: string;
  body: string;
  requirements: string;
  questions: number;
}
interface Question {
  kind: "short" | "long" | "choice";
  prompt: string;
  choices: string[];
  required: boolean;
}
interface Answer {
  prompt: string;
  kind: string;
  answer: string;
}
interface MyApplication {
  id: string;
  org_unit_id: string;
  corporation: string;
  corporation_id: number | null;
  character_name: string | null;
  status: Status;
  answers: Answer[];
  missing: string[];
  submitted_at: string;
  decided_at: string | null;
}
type Status = "new" | "claimed" | "approved" | "rejected" | "withdrawn";
interface ApplicationRow {
  id: string;
  account_id: string;
  org_unit_id: string;
  corporation: string;
  character_id: number;
  character_name: string | null;
  main_name: string | null;
  status: Status;
  missing: string[];
  claimed_by_name: string | null;
  submitted_at: string;
  decided_at: string | null;
}
interface ApplicationDetail extends ApplicationRow {
  answers: Answer[];
  note: string;
  decided_by_name: string | null;
  characters: {
    character_id: number;
    character_name: string;
    corporation_id: number;
    corporation: string | null;
    is_main: boolean;
  }[];
  can_decide: boolean;
}
interface UnitOption {
  id: string;
  name: string;
  is_open: boolean;
  can_edit: boolean;
}
interface PageSettings {
  is_open: boolean;
  headline: string;
  body: string;
  requirements: string;
  recruiter_group_id: string | null;
  questions: Question[];
}

/** Set before signing in to apply; the shell opens the form once the pilot is back. */
export const APPLY_KEY = "sovrel.apply";

const card = "rounded-2xl border border-line bg-surface p-5";
const input =
  "w-full rounded-lg border border-line bg-canvas px-3 py-1.5 text-sm text-slate-100 placeholder:text-slate-500 focus:border-accent focus:outline-none";
const primaryBtn =
  "inline-flex items-center gap-1.5 rounded-md bg-accent px-3.5 py-1.5 text-xs font-semibold text-canvas hover:brightness-110 disabled:cursor-not-allowed disabled:opacity-40";
const ghostBtn =
  "inline-flex items-center gap-1.5 rounded-md border border-line px-3 py-1.5 text-xs text-slate-200 hover:border-slate-600 disabled:opacity-40";
const label = "mb-1 block text-[11px] font-semibold tracking-wide text-slate-500 uppercase";

const STATUS: Record<Status, { text: string; tone: string }> = {
  new: { text: "New", tone: "border-sky-500/40 bg-sky-500/10 text-sky-200" },
  claimed: {
    text: "In review",
    tone: "border-amber-500/40 bg-amber-500/10 text-amber-200",
  },
  approved: {
    text: "Approved",
    tone: "border-emerald-500/40 bg-emerald-500/10 text-emerald-200",
  },
  rejected: {
    text: "Rejected",
    tone: "border-red-500/40 bg-red-500/10 text-red-200",
  },
  withdrawn: { text: "Withdrawn", tone: "border-line text-slate-400" },
};
const day = (s: string) => new Date(s).toLocaleDateString(undefined, { dateStyle: "medium" });

function StatusBadge({ status }: { status: Status }) {
  const s = STATUS[status];
  return <span className={`rounded-full border px-2 py-0.5 text-[11px] ${s.tone}`}>{s.text}</span>;
}

function CorpLogo({ id, size = "h-10 w-10" }: { id: number | null; size?: string }) {
  if (!id) return <div className={`${size} shrink-0 rounded-lg bg-slate-800`} />;
  return <img src={evePortrait("corporations", id, 64)} alt="" className={`${size} shrink-0 rounded-lg`} />;
}

/** Plain text with its line breaks kept. */
function Text({ children }: { children: string }) {
  return <p className="text-sm whitespace-pre-line text-slate-300">{children}</p>;
}

/* ------------------------------------------------------------------------ */
/* Public: /join and /join/:unit                                            */
/* ------------------------------------------------------------------------ */

function PublicFrame({ children }: { children: React.ReactNode }) {
  return (
    <div className="min-h-screen bg-[#05070A] text-slate-100">
      <header className="flex items-center gap-3 p-6">
        <a href="/" className="flex items-center gap-3">
          <div className="grid h-8 w-8 place-items-center rounded-md bg-white text-sm font-black text-black">S</div>
          <span className="text-sm font-bold tracking-[0.35em]">SOVREL</span>
        </a>
      </header>
      <main className="mx-auto max-w-3xl space-y-4 px-6 pb-16">{children}</main>
    </div>
  );
}

/** The open recruiting pages, before or after signing in. */
export function JoinList() {
  const [pages, setPages] = useState<PublicPage[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    apiGet<PublicPage[]>("/api/v1/recruitment")
      .then(setPages)
      .catch((e) => setError(errorMessage(e)));
  }, []);
  return (
    <PublicFrame>
      <h1 className="text-3xl font-black tracking-tight">Recruiting now</h1>
      <p className="text-sm text-slate-400">Corporations looking for pilots. Pick one to read more and apply.</p>
      {error && <p className="text-sm text-red-300">{error}</p>}
      {pages && pages.length === 0 && <p className="text-sm text-slate-500">No corporation is recruiting at the moment.</p>}
      <PageCards pages={pages ?? []} />
    </PublicFrame>
  );
}

function PageCards({ pages }: { pages: PublicPage[] }) {
  return (
    <ul className="grid gap-3 sm:grid-cols-2">
      {pages.map((p) => (
        <li key={p.org_unit_id}>
          <Link
            to={`/join/${p.org_unit_id}`}
            className="flex h-full gap-3 rounded-2xl border border-line bg-surface p-4 hover:border-slate-600"
          >
            <CorpLogo id={p.corporation_id} />
            <div className="min-w-0">
              <div className="font-semibold text-slate-100">{p.name}</div>
              {p.alliance && <div className="text-xs text-slate-500">{p.alliance}</div>}
              <div className="mt-1 text-sm text-slate-300">{p.headline}</div>
            </div>
          </Link>
        </li>
      ))}
    </ul>
  );
}

/** One recruiting page: its text, and the form once the pilot is signed in. */
export function JoinPage() {
  const { unit } = useParams();
  const { state } = useMe();
  const [page, setPage] = useState<(PublicPage & { form: Question[] }) | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    apiGet<PublicPage & { form: Question[] }>(`/api/v1/recruitment/${unit}`)
      .then(setPage)
      .catch((e) => setError(errorMessage(e)));
  }, [unit]);

  const signIn = () => {
    localStorage.setItem(APPLY_KEY, unit ?? "");
    // The HR sign-in asks for every category the organisation uses.
    window.location.href = "/?apply=hr";
  };

  return (
    <PublicFrame>
      <Link to="/join" className="inline-flex items-center gap-1 text-xs text-slate-400 hover:text-slate-200">
        <ArrowLeft className="h-3.5 w-3.5" /> All recruiting corporations
      </Link>
      {error && <p className="text-sm text-red-300">{error}</p>}
      {page && (
        <>
          <section className={`${card} flex flex-wrap items-center gap-4`}>
            <CorpLogo id={page.corporation_id} size="h-16 w-16" />
            <div className="min-w-0 flex-1">
              <h1 className="text-2xl font-bold text-slate-100">{page.name}</h1>
              {page.alliance && <div className="text-sm text-slate-500">{page.alliance}</div>}
              <div className="mt-1 text-slate-200">{page.headline}</div>
            </div>
          </section>
          {page.body && (
            <section className={card}>
              <Text>{page.body}</Text>
            </section>
          )}
          {page.requirements && (
            <section className={card}>
              <h2 className={label}>Requirements</h2>
              <Text>{page.requirements}</Text>
            </section>
          )}
          {state.status === "ready" && !state.me.local ? (
            <ApplyForm unit={page.org_unit_id} corp={page.name} form={page.form} />
          ) : state.status === "loading" ? null : (
            <section className={card}>
              <p className="text-sm text-slate-300">
                Applying signs you in with EVE Online and shares everything this organisation uses with {page.name}&apos;s recruiters while
                they decide. You can switch categories off again afterwards.
              </p>
              <button
                onClick={signIn}
                className="mt-4 inline-flex items-center gap-2 rounded-full bg-white px-5 py-2.5 text-sm font-bold text-black"
              >
                <LogIn className="h-4 w-4" /> Sign in with EVE to apply
              </button>
            </section>
          )}
        </>
      )}
    </PublicFrame>
  );
}

function ApplyForm({ unit, corp, form }: { unit: string; corp: string; form: Question[] }) {
  const { state } = useMe();
  const me = state.status === "ready" ? state.me : null;
  const characters = me?.characters ?? [];
  const [character, setCharacter] = useState<number | null>(
    characters.find((c) => c.is_main)?.character_id ?? characters[0]?.character_id ?? null,
  );
  const [answers, setAnswers] = useState<string[]>(() => form.map(() => ""));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [sent, setSent] = useState(false);

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!character) return;
    setBusy(true);
    setError(null);
    try {
      await apiSend("POST", "/api/v1/applications", {
        org_unit_id: unit,
        character_id: character,
        answers,
      });
      setSent(true);
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  if (sent)
    return (
      <section className={card}>
        <p className="flex items-center gap-2 text-sm text-emerald-200">
          <Check className="h-4 w-4" /> Your application to {corp} is sent.
        </p>
        <p className="mt-2 text-sm text-slate-400">
          Follow it under{" "}
          <Link to="/recruitment" className="text-accent hover:underline">
            Recruitment
          </Link>
          . You can withdraw it there while it is open.
        </p>
      </section>
    );

  return (
    <form onSubmit={submit} className={`${card} space-y-4`}>
      <h2 className="text-lg font-semibold text-slate-100">Apply to {corp}</h2>
      <div>
        <span className={label}>Apply as</span>
        <div className="flex flex-wrap gap-1.5">
          {characters.map((c) => (
            <button
              type="button"
              key={c.character_id}
              onClick={() => setCharacter(c.character_id)}
              className={`flex items-center gap-1.5 rounded-full border py-0.5 pr-3 pl-0.5 text-sm ${character === c.character_id ? "border-accent bg-accent/10 text-slate-100" : "border-line text-slate-300"}`}
            >
              <img src={evePortrait("characters", c.character_id, 32)} alt="" className="h-6 w-6 rounded-full" />
              {c.character_name}
            </button>
          ))}
        </div>
      </div>
      {form.map((q, i) => (
        <label key={i} className="block">
          <span className="mb-1 block text-sm text-slate-200">
            {q.prompt}
            {q.required ? <span className="text-red-300"> *</span> : <span className="text-slate-500"> (optional)</span>}
          </span>
          {q.kind === "long" ? (
            <textarea
              rows={4}
              className={input}
              value={answers[i]}
              maxLength={4000}
              onChange={(e) => setAnswers((a) => a.map((v, j) => (j === i ? e.target.value : v)))}
            />
          ) : q.kind === "choice" ? (
            <select
              className={input}
              value={answers[i]}
              onChange={(e) => setAnswers((a) => a.map((v, j) => (j === i ? e.target.value : v)))}
            >
              <option value="">Choose…</option>
              {q.choices.map((c) => (
                <option key={c} value={c}>
                  {c}
                </option>
              ))}
            </select>
          ) : (
            <input
              className={input}
              value={answers[i]}
              maxLength={4000}
              onChange={(e) => setAnswers((a) => a.map((v, j) => (j === i ? e.target.value : v)))}
            />
          )}
        </label>
      ))}
      <p className="text-xs text-slate-500">
        {corp}&apos;s recruiters see your answers, your characters and what you share while the application is open. If you switch a
        category off after applying, they keep what was stored until then (see the{" "}
        <a href="/privacy" target="_blank" rel="noopener" className="text-accent hover:underline">
          privacy policy
        </a>
        ).
      </p>
      {error && <p className="text-sm text-red-300">{error}</p>}
      <button className={primaryBtn} disabled={busy || !character}>
        <Send className="h-3.5 w-3.5" /> Send application
      </button>
    </form>
  );
}

/* ------------------------------------------------------------------------ */
/* Pilot: /recruitment                                                      */
/* ------------------------------------------------------------------------ */

export function MyRecruitment() {
  const [apps, setApps] = useState<MyApplication[] | null>(null);
  const [pages, setPages] = useState<PublicPage[]>([]);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(() => {
    apiGet<MyApplication[]>("/api/v1/applications/mine")
      .then(setApps)
      .catch((e) => setError(errorMessage(e)));
    apiGet<PublicPage[]>("/api/v1/recruitment")
      .then(setPages)
      .catch(() => setPages([]));
  }, []);
  useEffect(load, [load]);

  const withdraw = async (a: MyApplication) => {
    if (!confirm(`Withdraw your application to ${a.corporation}?`)) return;
    try {
      await apiSend("POST", `/api/v1/applications/${a.id}/withdraw`);
      load();
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  return (
    <div className="space-y-4">
      <h1 className="text-xl font-semibold text-slate-100">Recruitment</h1>
      {error && <p className="text-sm text-red-300">{error}</p>}
      <section className="space-y-2">
        <h2 className={label}>Your applications</h2>
        {apps && apps.length === 0 && <p className="text-sm text-slate-500">You haven&apos;t applied anywhere.</p>}
        {apps?.map((a) => (
          <details key={a.id} className={card}>
            <summary className="flex cursor-pointer flex-wrap items-center gap-3">
              <CorpLogo id={a.corporation_id} size="h-8 w-8" />
              <span className="font-semibold text-slate-100">{a.corporation}</span>
              <StatusBadge status={a.status} />
              <span className="text-xs text-slate-500">
                as {a.character_name ?? "a character"} · sent {day(a.submitted_at)}
                {a.decided_at && a.status !== "withdrawn" ? ` · decided ${day(a.decided_at)}` : ""}
              </span>
              {(a.status === "new" || a.status === "claimed") && (
                <button
                  onClick={(e) => {
                    e.preventDefault();
                    void withdraw(a);
                  }}
                  className={`${ghostBtn} ml-auto`}
                >
                  <X className="h-3.5 w-3.5" /> Withdraw
                </button>
              )}
            </summary>
            <Answers answers={a.answers} />
          </details>
        ))}
      </section>
      <section className="space-y-2">
        <h2 className={label}>Recruiting now</h2>
        {pages.length === 0 ? (
          <p className="text-sm text-slate-500">No corporation is recruiting at the moment.</p>
        ) : (
          <PageCards pages={pages} />
        )}
      </section>
    </div>
  );
}

function Answers({ answers }: { answers: Answer[] }) {
  if (answers.length === 0) return <p className="mt-3 text-sm text-slate-500">No questions were asked.</p>;
  return (
    <dl className="mt-3 space-y-3">
      {answers.map((a, i) => (
        <div key={i}>
          <dt className="text-xs text-slate-500">{a.prompt}</dt>
          <dd className="text-sm whitespace-pre-line text-slate-200">{a.answer || <span className="text-slate-500">–</span>}</dd>
        </div>
      ))}
    </dl>
  );
}

/* ------------------------------------------------------------------------ */
/* Reviewers: /hr/applications                                              */
/* ------------------------------------------------------------------------ */

const FILTERS: { key: string; text: string }[] = [
  { key: "open", text: "Open" },
  { key: "approved", text: "Approved" },
  { key: "rejected", text: "Rejected" },
  { key: "withdrawn", text: "Withdrawn" },
  { key: "all", text: "All" },
];

export function Applications() {
  const [params, setParams] = useSearchParams();
  const filter = params.get("status") ?? "open";
  const open = params.get("id");
  const editing = params.get("page");
  const [data, setData] = useState<{
    applications: ApplicationRow[];
    units: UnitOption[];
  } | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(() => {
    apiGet<{ applications: ApplicationRow[]; units: UnitOption[] }>(`/api/v1/applications?status=${filter}`)
      .then(setData)
      .catch((e) => setError(errorMessage(e)));
  }, [filter]);
  useEffect(load, [load]);

  const set = (k: string, v: string | null) =>
    setParams((p) => {
      const n = new URLSearchParams(p);
      if (v === null) n.delete(k);
      else n.set(k, v);
      return n;
    });

  if (editing)
    return (
      <PageEditor
        unit={editing}
        name={data?.units.find((u) => u.id === editing)?.name ?? ""}
        onClose={() => {
          set("page", null);
          load();
        }}
      />
    );
  if (open)
    return (
      <ApplicationView
        id={open}
        onClose={() => {
          set("id", null);
          load();
        }}
      />
    );

  return (
    <div className="space-y-4">
      <h1 className="text-xl font-semibold text-slate-100">Applications</h1>
      {error && <p className="text-sm text-red-300">{error}</p>}
      {data && data.units.some((u) => u.can_edit) && (
        <section className={card}>
          <h2 className={label}>Recruiting pages</h2>
          <ul className="flex flex-wrap gap-2">
            {data.units
              .filter((u) => u.can_edit)
              .map((u) => (
                <li key={u.id}>
                  <button onClick={() => set("page", u.id)} className={ghostBtn}>
                    {u.name}
                    <span className={u.is_open ? "text-emerald-300" : "text-slate-500"}>{u.is_open ? "open" : "closed"}</span>
                  </button>
                </li>
              ))}
          </ul>
        </section>
      )}
      <nav className="flex flex-wrap gap-1.5">
        {FILTERS.map((f) => (
          <button
            key={f.key}
            onClick={() => set("status", f.key === "open" ? null : f.key)}
            className={`rounded-full border px-3 py-1 text-xs ${filter === f.key ? "border-accent bg-accent/10 text-slate-100" : "border-line text-slate-400"}`}
          >
            {f.text}
          </button>
        ))}
      </nav>
      {data && data.applications.length === 0 && <p className="text-sm text-slate-500">No applications here.</p>}
      <ul className="space-y-2">
        {data?.applications.map((a) => (
          <li key={a.id}>
            <button
              onClick={() => set("id", a.id)}
              className={`${card} flex w-full flex-wrap items-center gap-3 p-3 text-left hover:border-slate-600`}
            >
              <img src={evePortrait("characters", a.character_id, 32)} alt="" className="h-8 w-8 rounded-full" />
              <span className="font-semibold text-slate-100">{a.character_name ?? a.character_id}</span>
              {a.main_name && a.main_name !== a.character_name && <span className="text-xs text-slate-500">main {a.main_name}</span>}
              <span className="text-xs text-slate-400">→ {a.corporation}</span>
              <StatusBadge status={a.status} />
              {a.claimed_by_name && a.status === "claimed" && <span className="text-xs text-slate-500">by {a.claimed_by_name}</span>}
              {a.missing.length > 0 && <span className="text-xs text-amber-300">{a.missing.length} not shared</span>}
              <span className="ml-auto text-xs text-slate-500">{day(a.submitted_at)}</span>
            </button>
          </li>
        ))}
      </ul>
    </div>
  );
}

function ApplicationView({ id, onClose }: { id: string; onClose: () => void }) {
  const [a, setA] = useState<ApplicationDetail | null>(null);
  const [note, setNote] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(() => {
    apiGet<ApplicationDetail>(`/api/v1/applications/${id}`)
      .then((d) => {
        setA(d);
        setNote(d.note);
      })
      .catch((e) => setError(errorMessage(e)));
  }, [id]);
  useEffect(load, [load]);

  const act = async (action: string) => {
    if (
      (action === "approve" || action === "reject") &&
      !confirm(`${action === "approve" ? "Approve" : "Reject"} this application? The pilot sees the outcome.`)
    )
      return;
    setBusy(true);
    setError(null);
    try {
      await apiSend("POST", `/api/v1/applications/${id}`, { action, note });
      load();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  if (!a) return error ? <p className="text-sm text-red-300">{error}</p> : <p className="text-xs text-slate-500">Loading…</p>;
  const openApp = a.status === "new" || a.status === "claimed";

  return (
    <div className="space-y-4">
      <button onClick={onClose} className="inline-flex items-center gap-1 text-xs text-slate-400 hover:text-slate-200">
        <ArrowLeft className="h-3.5 w-3.5" /> Applications
      </button>
      <section className={`${card} flex flex-wrap items-center gap-4`}>
        <img src={evePortrait("characters", a.character_id, 64)} alt="" className="h-14 w-14 rounded-full" />
        <div className="min-w-0 flex-1">
          <h1 className="text-xl font-semibold text-slate-100">{a.character_name ?? a.character_id}</h1>
          <div className="text-sm text-slate-400">
            Applied to {a.corporation} on {day(a.submitted_at)}
          </div>
        </div>
        <StatusBadge status={a.status} />
        {openApp && (
          <Link to={`/account/${a.account_id}`} className={ghostBtn}>
            Open account
          </Link>
        )}
      </section>
      {a.missing.length > 0 && (
        <p className="rounded-xl border border-amber-500/30 bg-amber-500/10 px-4 py-2 text-sm text-amber-200">
          Not shared when applying: {a.missing.join(", ")}.
        </p>
      )}
      <div className="grid gap-4 lg:grid-cols-[1fr_18rem]">
        <section className={card}>
          <h2 className={label}>Answers</h2>
          <Answers answers={a.answers} />
        </section>
        <section className={card}>
          <h2 className={label}>Characters</h2>
          <ul className="space-y-1.5">
            {a.characters.map((c) => (
              <li key={c.character_id} className="flex items-center gap-2 text-sm">
                <img src={evePortrait("characters", c.character_id, 32)} alt="" className="h-6 w-6 rounded-full" />
                <span className="text-slate-100">{c.character_name}</span>
                {c.is_main && <span className="text-[10px] text-slate-500 uppercase">main</span>}
                <span className="truncate text-xs text-slate-500">{c.corporation ?? c.corporation_id}</span>
              </li>
            ))}
          </ul>
        </section>
      </div>
      <section className={`${card} space-y-3`}>
        <h2 className={label}>Reviewers&apos; note (the pilot never sees it)</h2>
        <textarea
          rows={3}
          className={input}
          value={note}
          maxLength={4000}
          onChange={(e) => setNote(e.target.value)}
          disabled={!a.can_decide}
        />
        {a.decided_by_name && !openApp && (
          <p className="text-xs text-slate-500">
            {STATUS[a.status].text} by {a.decided_by_name}
            {a.decided_at ? ` on ${day(a.decided_at)}` : ""}
          </p>
        )}
        {error && <p className="text-sm text-red-300">{error}</p>}
        {a.can_decide ? (
          <div className="flex flex-wrap gap-2">
            {a.status === "new" && (
              <button disabled={busy} onClick={() => void act("claim")} className={ghostBtn}>
                <UserPlus className="h-3.5 w-3.5" /> Claim
              </button>
            )}
            {a.status === "claimed" && (
              <button disabled={busy} onClick={() => void act("release")} className={ghostBtn}>
                Release
              </button>
            )}
            {openApp && (
              <>
                <button disabled={busy} onClick={() => void act("approve")} className={primaryBtn}>
                  <Check className="h-3.5 w-3.5" /> Approve
                </button>
                <button disabled={busy} onClick={() => void act("reject")} className={ghostBtn}>
                  <X className="h-3.5 w-3.5" /> Reject
                </button>
              </>
            )}
            <button disabled={busy || note === a.note} onClick={() => void act("note")} className={ghostBtn}>
              Save note
            </button>
          </div>
        ) : (
          <p className="text-xs text-slate-500">You can read this application but not decide it.</p>
        )}
      </section>
    </div>
  );
}

function PageEditor({ unit, name, onClose }: { unit: string; name: string; onClose: () => void }) {
  const [page, setPage] = useState<PageSettings | null>(null);
  const [groups, setGroups] = useState<{ id: string; name: string }[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);

  useEffect(() => {
    apiGet<{ page: PageSettings; groups: { id: string; name: string }[] }>(`/api/v1/recruitment/${unit}/settings`)
      .then((d) => {
        setPage(d.page);
        setGroups(d.groups);
      })
      .catch((e) => setError(errorMessage(e)));
  }, [unit]);

  const publicLink = useMemo(() => `${window.location.origin}/join/${unit}`, [unit]);
  if (!page) return error ? <p className="text-sm text-red-300">{error}</p> : <p className="text-xs text-slate-500">Loading…</p>;

  const patch = (p: Partial<PageSettings>) => {
    setSaved(false);
    setPage({ ...page, ...p });
  };
  const setQ = (i: number, q: Partial<Question>) =>
    patch({
      questions: page.questions.map((x, j) => (j === i ? { ...x, ...q } : x)),
    });
  const move = (i: number, d: -1 | 1) => {
    const qs = [...page.questions];
    const j = i + d;
    if (j < 0 || j >= qs.length) return;
    [qs[i], qs[j]] = [qs[j], qs[i]];
    patch({ questions: qs });
  };

  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      await apiSend("PUT", `/api/v1/recruitment/${unit}/settings`, page);
      setSaved(true);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="space-y-4">
      <button onClick={onClose} className="inline-flex items-center gap-1 text-xs text-slate-400 hover:text-slate-200">
        <ArrowLeft className="h-3.5 w-3.5" /> Applications
      </button>
      <h1 className="text-xl font-semibold text-slate-100">Recruiting page{name ? `: ${name}` : ""}</h1>
      <section className={`${card} space-y-3`}>
        <label className="flex items-center gap-2 text-sm text-slate-200">
          <input type="checkbox" checked={page.is_open} onChange={(e) => patch({ is_open: e.target.checked })} />
          Open: listed on the sign-in page and at{" "}
          <a href={publicLink} target="_blank" rel="noopener" className="text-accent hover:underline">
            {publicLink}
          </a>
        </label>
        <label className="block">
          <span className={label}>Headline</span>
          <input
            className={input}
            maxLength={120}
            value={page.headline}
            onChange={(e) => patch({ headline: e.target.value })}
            placeholder="Nullsec PvP corp, EU and US timezones"
          />
        </label>
        <label className="block">
          <span className={label}>About us</span>
          <textarea rows={6} className={input} maxLength={4000} value={page.body} onChange={(e) => patch({ body: e.target.value })} />
        </label>
        <label className="block">
          <span className={label}>Requirements</span>
          <textarea
            rows={4}
            className={input}
            maxLength={4000}
            value={page.requirements}
            onChange={(e) => patch({ requirements: e.target.value })}
          />
        </label>
        <label className="block">
          <span className={label}>Recruiter group</span>
          <select
            className={input}
            value={page.recruiter_group_id ?? ""}
            onChange={(e) => patch({ recruiter_group_id: e.target.value || null })}
          >
            <option value="">Only the corporation&apos;s leaders</option>
            {groups.map((g) => (
              <option key={g.id} value={g.id}>
                {g.name}
              </option>
            ))}
          </select>
          <span className="mt-1 block text-xs text-slate-500">
            Members of this group see and decide applications to this corporation, and can open an applicant&apos;s account while the
            application is open.
          </span>
        </label>
      </section>
      <section className={`${card} space-y-3`}>
        <div className="flex items-center justify-between">
          <h2 className={label}>Questions</h2>
          <button
            disabled={page.questions.length >= 30}
            onClick={() =>
              patch({
                questions: [...page.questions, { kind: "short", prompt: "", choices: [], required: true }],
              })
            }
            className={ghostBtn}
          >
            <Plus className="h-3.5 w-3.5" /> Add question
          </button>
        </div>
        {page.questions.length === 0 && <p className="text-sm text-slate-500">No questions: applying is just choosing a character.</p>}
        {page.questions.map((q, i) => (
          <div key={i} className="space-y-2 rounded-xl border border-line p-3">
            <div className="flex flex-wrap items-center gap-2">
              <input
                className={`${input} min-w-0 flex-1`}
                maxLength={300}
                value={q.prompt}
                placeholder="Question"
                onChange={(e) => setQ(i, { prompt: e.target.value })}
              />
              <select
                className="rounded-lg border border-line bg-canvas px-2 py-1.5 text-sm text-slate-100"
                value={q.kind}
                onChange={(e) => setQ(i, { kind: e.target.value as Question["kind"] })}
              >
                <option value="short">Short text</option>
                <option value="long">Long text</option>
                <option value="choice">Choice</option>
              </select>
              <label className="flex items-center gap-1 text-xs text-slate-300">
                <input type="checkbox" checked={q.required} onChange={(e) => setQ(i, { required: e.target.checked })} /> Required
              </label>
              <button onClick={() => move(i, -1)} className="rounded p-1 text-slate-400 hover:text-slate-100" aria-label="Move up">
                <ChevronUp className="h-4 w-4" />
              </button>
              <button onClick={() => move(i, 1)} className="rounded p-1 text-slate-400 hover:text-slate-100" aria-label="Move down">
                <ChevronDown className="h-4 w-4" />
              </button>
              <button
                onClick={() => patch({ questions: page.questions.filter((_, j) => j !== i) })}
                className="rounded p-1 text-slate-400 hover:text-red-300"
                aria-label="Remove"
              >
                <Trash2 className="h-4 w-4" />
              </button>
            </div>
            {q.kind === "choice" && (
              <textarea
                rows={3}
                className={input}
                placeholder="One choice per line"
                value={q.choices.join("\n")}
                onChange={(e) => setQ(i, { choices: e.target.value.split("\n") })}
              />
            )}
          </div>
        ))}
        <p className="text-xs text-slate-500">Changing the questions never changes applications already sent.</p>
      </section>
      {error && <p className="text-sm text-red-300">{error}</p>}
      <div className="flex items-center gap-3">
        <button disabled={busy} onClick={() => void save()} className={primaryBtn}>
          Save
        </button>
        {saved && (
          <span className="flex items-center gap-1 text-xs text-emerald-300">
            <Check className="h-3.5 w-3.5" /> Saved
          </span>
        )}
      </div>
    </div>
  );
}

/** After signing in to apply, opens the form the pilot started from. */
export function useResumeApply() {
  const navigate = useNavigate();
  const { state } = useMe();
  useEffect(() => {
    if (state.status !== "ready" || state.me.local) return;
    const unit = localStorage.getItem(APPLY_KEY);
    if (!unit) return;
    localStorage.removeItem(APPLY_KEY);
    if (/^[0-9a-f-]{36}$/i.test(unit)) navigate(`/join/${unit}`, { replace: true });
  }, [state, navigate]);
}
