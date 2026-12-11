// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

/* Mirrors crates/core-api/src/addons/org.rs (`Consent`). */
export interface AddonConsent {
  slug: string;
  name: string;
  /** What the add-on borrows now. */
  categories: { key: string; label: string }[];
  /** What the pilot agreed to, if anything. */
  agreed: string[] | null;
  agreed_at: string | null;
  loans_30d: number;
  characters: string[];
}

/** Whether the pilot still has to agree: never did, or the add-on now borrows more. */
export function needsConsent(c: AddonConsent): boolean {
  return c.categories.length > 0 && (!c.agreed || c.categories.some((k) => !c.agreed!.includes(k.key)));
}

/** "Not now" on the consent screen holds for this browser tab's session. */
export const laterKey = (slug: string) => `sovrel:addon-consent-later:${slug}`;
