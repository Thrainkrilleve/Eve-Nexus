// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useEffect, useState } from "react";
import { Link, useSearchParams } from "react-router-dom";
import { LogIn, Megaphone } from "lucide-react";
import { typeRender } from "../lib/eveImages";
import { prefersReducedMotion } from "../lib/motion";
import { Disclosure } from "./Disclosure";
import { SourceLink } from "./SourceLink";
import { LanguagePicker } from "./LanguagePicker";
import { useT } from "../i18n";

interface ShowcaseShip {
  type_id: number;
  name: string;
  group_name: string | null;
}

const ROTATE_MS = 6500;

/**
 * "New look" sign-in screen: CCP's studio renders of capital hulls, crossfading behind the sign-in.
 * Ships come from GET /api/v1/showcase (names from the SDE); with no SDE imported yet it shows no ships.
 */
export function SignInShowcase({ ssoCancelled }: { ssoCancelled: boolean }) {
  const { t } = useT();
  const [params] = useSearchParams();
  const hrApply = params.get("apply") === "hr";
  const [disclosing, setDisclosing] = useState(false);
  const [ships, setShips] = useState<ShowcaseShip[]>([]);
  const [index, setIndex] = useState(0);
  const [recruiting, setRecruiting] = useState(0);

  useEffect(() => {
    fetch("/api/v1/recruitment")
      .then((r) => (r.ok ? r.json() : []))
      .then((list: unknown[]) => setRecruiting(list.length))
      .catch(() => setRecruiting(0));
  }, []);

  useEffect(() => {
    fetch("/api/v1/showcase")
      .then((r) => (r.ok ? r.json() : []))
      .then((list: ShowcaseShip[]) => {
        // Start somewhere different each visit.
        setShips(list);
        setIndex(list.length ? Math.floor(Math.random() * list.length) : 0);
      })
      .catch(() => setShips([]));
  }, []);

  useEffect(() => {
    if (ships.length < 2 || prefersReducedMotion()) return;
    const timer = setInterval(() => setIndex((i) => (i + 1) % ships.length), ROTATE_MS);
    return () => clearInterval(timer);
  }, [ships.length]);

  // Preload the next render so the crossfade never shows a half-loaded image.
  useEffect(() => {
    if (ships.length < 2) return;
    new Image().src = typeRender(ships[(index + 1) % ships.length].type_id, 1024);
  }, [index, ships]);

  const continuing = new URLSearchParams(window.location.search).get("oidc") === "1";
  const current = ships[index];

  return (
    <div className="relative isolate flex h-screen flex-col overflow-hidden bg-[#05070A] text-slate-100">
      {/* Renders are on black: `screen` drops the black so only the hull shows. */}
      {ships.map((s, i) => (
        <img
          key={s.type_id}
          // Only the current and outgoing hulls hold an image, so the outgoing one can fade out.
          src={i === index || i === (index - 1 + ships.length) % ships.length ? typeRender(s.type_id, 1024) : undefined}
          alt=""
          aria-hidden
          className={`nx-drift absolute top-1/2 right-[-6%] -z-10 h-[115vh] max-w-none -translate-y-1/2 mix-blend-screen transition-opacity duration-[1800ms] ease-in-out ${
            i === index ? "opacity-100" : "opacity-0"
          }`}
        />
      ))}
      <div className="absolute inset-0 -z-10 bg-gradient-to-r from-[#05070A] via-[#05070A]/70 to-transparent" />
      <div className="absolute inset-0 -z-10 bg-[radial-gradient(ellipse_at_70%_50%,transparent_40%,#05070A_85%)]" />

      <header className="flex items-center gap-3 p-8">
        <div className="grid h-8 w-8 place-items-center rounded-md bg-white text-sm font-black text-black">S</div>
        <span className="text-sm font-bold tracking-[0.35em]">SOVREL</span>
        <LanguagePicker className="ml-auto" />
      </header>

      <main className="flex flex-1 items-center px-8 sm:px-16">
        <div className="nx-reveal max-w-md">
          <h1 className="nx-rise text-5xl leading-[0.95] font-black tracking-tight sm:text-7xl" style={{ "--i": 0 } as React.CSSProperties}>
            {t("signIn.headline")}
          </h1>
          <p className="nx-rise mt-5 text-base text-slate-400" style={{ "--i": 1 } as React.CSSProperties}>
            {continuing ? t("signIn.introOidc") : t("signIn.intro")}
          </p>
          {ssoCancelled && <p className="mt-4 text-sm text-amber-300">{t("signIn.cancelled")}</p>}
          <button
            onClick={() => setDisclosing(true)}
            className="nx-rise mt-8 inline-flex items-center gap-2.5 rounded-full bg-white px-6 py-3 text-sm font-bold text-black transition-transform hover:scale-[1.03] active:scale-[0.98]"
            style={{ "--i": 2 } as React.CSSProperties}
          >
            <LogIn className="h-4 w-4" /> {t("signIn.button")}
          </button>
          {recruiting > 0 && !continuing && (
            <Link
              to="/join"
              className="nx-rise mt-4 flex items-center gap-2 text-sm text-slate-300 hover:text-white"
              style={{ "--i": 3 } as React.CSSProperties}
            >
              <Megaphone className="h-4 w-4" /> {t("signIn.recruiting", { count: recruiting })}
            </Link>
          )}
          {disclosing && <Disclosure link={false} hrApply={hrApply} onClose={() => setDisclosing(false)} />}
        </div>
      </main>

      <footer className="flex items-end justify-between gap-6 p-8 text-xs text-slate-500">
        <div className="max-w-lg space-y-2 leading-relaxed">
          <p>{t("signIn.ccp")}</p>
          <SourceLink className="text-slate-400 underline decoration-slate-600 underline-offset-2 hover:text-slate-200" />
        </div>
        {current && (
          <div key={current.type_id} className="nx-rise shrink-0 text-right">
            <div className="text-sm font-semibold tracking-wide text-slate-200">{current.name}</div>
            {current.group_name && <div className="tracking-widest uppercase">{current.group_name}</div>}
          </div>
        )}
      </footer>
    </div>
  );
}
