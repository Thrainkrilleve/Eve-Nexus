// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

/** Shown when a player structure is on the page and the character has not granted structure names. */
export function StructureHint() {
  return (
    <p className="text-[11px] text-slate-400">
      Structure names need the EVE permission to read structures. Sign in with this character again and grant it.
    </p>
  );
}
