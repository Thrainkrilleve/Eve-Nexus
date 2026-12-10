// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { ShieldCheck } from "lucide-react";
import { useDisclosure } from "../components/Disclosure";

/**
 * The privacy policy the sign-in screen links to. Public: readable before signing in. The
 * categories, who sees them, the version and the report retention come from the same API as
 * the sign-in screen, so the two can't drift apart.
 */
export function Privacy() {
  const { info, error } = useDisclosure(false);
  const days = info?.report_retention_days;

  return (
    <main className="min-h-screen bg-slate-950 px-4 py-10 text-slate-300">
      <article className="mx-auto max-w-2xl space-y-6 text-sm leading-relaxed">
        <header className="flex items-start gap-3">
          <span className="grid h-10 w-10 shrink-0 place-items-center rounded-xl bg-accent/12 text-accent">
            <ShieldCheck className="h-5 w-5" />
          </span>
          <div>
            <h1 className="text-xl font-bold text-slate-100">Privacy policy</h1>
            <p className="text-xs text-slate-500">
              Version {info?.policy_version ?? "…"}. Signing in to this site means you agree to this policy.
            </p>
          </div>
        </header>
        {error && <p className="text-xs text-red-300">{error}</p>}

        <Section title="Who runs this site">
          <p>
            This copy of Sovrel is run by its administrators on their own server. Your data is stored there. It is not sent
            to the people who make Sovrel, or to anyone else. Signing in goes through EVE Online&apos;s own login page; Sovrel never sees your EVE password.
          </p>
          <p>
            If an administrator turns on usage statistics, Sovrel sends one small report a day: a random install ID, the version
            and three error counts. Nothing about you or your organisation is in it.
          </p>
        </Section>

        <Section title="What Sovrel reads">
          <p>
            Signing in reads only your identity and corporation roles. Everything else is read only after you share it, per character, from the page that
            needs it. An HR application asks for all of it at once. When you apply to a corporation, its leaders and recruiters can see your
            answers, your characters and what you share while the application is open.
          </p>
          <ul className="space-y-2">
            {info?.available.map((c) => (
              <li key={c.key}>
                <strong className="text-slate-100">{c.label}.</strong> {c.description}{" "}
                <span className="text-slate-500">Who sees it: {c.who}.</span>
              </li>
            ))}
          </ul>
          <p>
            Sovrel keeps summaries, not copies: totals, counts and the latest few items. For mail it keeps the newest few subjects
            and senders, never the message text.
          </p>
        </Section>

        {info?.vetting && (
          <Section title={info.vetting.label}>
            <p>{info.vetting.description}</p>
            <p className="text-slate-500">Who sees it: {info.vetting.who}.</p>
          </Section>
        )}

        <Section title="What is recorded about you">
          <ul className="list-disc space-y-1 pl-5">
            <li>When you agree: what you agreed to, this policy&apos;s version, the time and your IP address.</li>
            <li>When you switch a category off or on: the time and your IP address.</li>
            <li>
              Actions on the site (yours, and leaders opening your pages) go in an audit log with the time and IP address. The
              audit log can&apos;t be edited.
            </li>
          </ul>
        </Section>

        <Section title="How long it is kept">
          <ul className="list-disc space-y-1 pl-5">
            <li>Character data is kept while you share it. Switching a category off deletes it at once.</li>
            <li>
              If you have applied to a corporation (and not withdrawn the application), switching a category off keeps a copy of
              what was stored at that moment for HR and the leaders and recruiters who may read your account, labelled with its date.
              Nothing new is read, you no longer see it, and nothing else uses it. The copy is deleted {days ?? "…"} days after
              you switched the category off, or at once when you switch it back on.
            </li>
            <li>If you remove Sovrel from your EVE account, the data goes within a few minutes.</li>
            <li>
              Background-check findings are kept for {days ?? "…"} days after they were last seen, then deleted. This also
              applies after you switch a category off: no new checks are made on that data, but findings already made are kept
              as a record until they expire.
            </li>
            <li>When an account or character is deleted, its data goes with it.</li>
          </ul>
        </Section>

        <Section title="Your choices">
          <ul className="list-disc space-y-1 pl-5">
            <li>
              Switch any category off, per character, on the <strong className="text-slate-100">Characters</strong> page. Some
              groups or access may need it.
            </li>
            <li>Remove Sovrel from your EVE account entirely on CCP&apos;s third-party applications page.</li>
            <li>For anything else, contact this site&apos;s administrators.</li>
          </ul>
        </Section>

        <Section title="Changes">
          <p>
            When this policy changes, its version number goes up and you are asked to agree again the next time you sign in.
          </p>
        </Section>

        <p className="pt-2">
          <a href="/" className="text-accent hover:underline">
            Back to Sovrel
          </a>
        </p>
      </article>
    </main>
  );
}

function Section({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <section className="space-y-2 rounded-xl border border-line bg-surface px-5 py-4">
      <h2 className="text-base font-semibold text-slate-100">{title}</h2>
      {children}
    </section>
  );
}
