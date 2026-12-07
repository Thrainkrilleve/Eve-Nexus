// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useEffect, useState } from "react";

export const prefersReducedMotion = () => window.matchMedia("(prefers-reduced-motion: reduce)").matches;

/** True the first time it's called in a browser session; the big home-screen reveal plays only then. */
export function useFirstVisitThisSession(key: string): boolean {
  const [first] = useState(() => sessionStorage.getItem(`sovrel.seen.${key}`) !== "1");
  useEffect(() => {
    sessionStorage.setItem(`sovrel.seen.${key}`, "1");
  }, [key]);
  return first;
}

/** Counts from 0 up to `target` with an ease-out curve. Jumps straight there when motion is reduced. */
export function useCountUp(target: number, durationMs = 900, delayMs = 0): number {
  const [value, setValue] = useState(() => (prefersReducedMotion() ? target : 0));
  useEffect(() => {
    if (prefersReducedMotion()) return setValue(target);
    let frame = 0;
    const start = performance.now() + delayMs;
    const tick = (now: number) => {
      const t = Math.min(1, Math.max(0, (now - start) / durationMs));
      setValue(Math.round(target * (1 - (1 - t) ** 3)));
      if (t < 1) frame = requestAnimationFrame(tick);
    };
    frame = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(frame);
  }, [target, durationMs, delayMs]);
  return value;
}

/** Inline style for staggered entrance animations (`nx-rise` reads `--i`). */
export const stagger = (i: number) => ({ "--i": i }) as React.CSSProperties;
