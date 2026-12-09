// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

/**
 * Numbers and dates in the pilot's language, through `Intl`.
 * EVE time is always UTC and always written the way the game writes it, whatever the language.
 */

import { currentLocale, translate } from ".";

export const formatNumber = (n: number, options?: Intl.NumberFormatOptions) => new Intl.NumberFormat(currentLocale(), options).format(n);

/** A date and time in the pilot's language and own time zone. */
export const formatDateTime = (value: string | Date, options: Intl.DateTimeFormatOptions = { dateStyle: "medium", timeStyle: "short" }) =>
  new Intl.DateTimeFormat(currentLocale(), options).format(typeof value === "string" ? new Date(value) : value);

/** EVE time (UTC) as the game shows it, "2026-12-10 14:30". Pilots copy these, so it never changes with the language. */
export const eveTime = (d: Date) => d.toISOString().slice(0, 16).replace("T", " ");

/** "in 1d 4h", "30m ago": a short countdown in the pilot's language. */
export function countdown(ms: number): string {
  const locale = currentLocale();
  const unit = (n: number, u: "day" | "hour" | "minute") => new Intl.NumberFormat(locale, { style: "unit", unit: u, unitDisplay: "narrow" }).format(n);
  let mins = Math.round(Math.abs(ms) / 60000);
  const d = Math.floor(mins / 1440);
  mins -= d * 1440;
  const h = Math.floor(mins / 60);
  const m = mins % 60;
  const time = d ? `${unit(d, "day")} ${unit(h, "hour")}` : h ? `${unit(h, "hour")} ${unit(m, "minute")}` : unit(m, "minute");
  return translate(ms < 0 ? "time.ago" : "time.in", { time });
}
