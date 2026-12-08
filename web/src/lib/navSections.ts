// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useCallback, useEffect, useState } from "react";

/** One key per account, so pilots sharing a browser keep their own layout. */
function storageKey(accountId: string) {
  return `sovrel.nav.closed.${accountId}`;
}

function readClosed(accountId: string | undefined): Set<string> {
  if (!accountId) return new Set();
  try {
    const raw = window.localStorage.getItem(storageKey(accountId));
    const parsed: unknown = raw ? JSON.parse(raw) : [];
    return new Set(Array.isArray(parsed) ? parsed.filter((v): v is string => typeof v === "string") : []);
  } catch {
    return new Set();
  }
}

/**
 * Which sidebar sections the pilot has closed, remembered in localStorage.
 * Sections are keyed by their untranslated title and open by default.
 */
export function useNavSectionState(accountId: string | undefined) {
  const [closed, setClosed] = useState<Set<string>>(() => readClosed(accountId));

  // The session loads after the first render; pick up that account's layout then.
  useEffect(() => setClosed(readClosed(accountId)), [accountId]);

  const toggle = useCallback(
    (title: string) => {
      setClosed((prev) => {
        const next = new Set(prev);
        if (next.has(title)) next.delete(title);
        else next.add(title);
        if (accountId) {
          try {
            window.localStorage.setItem(storageKey(accountId), JSON.stringify([...next]));
          } catch {
            // Storage full or blocked: the toggle still works for this visit.
          }
        }
        return next;
      });
    },
    [accountId]
  );

  const isOpen = useCallback((title: string) => !closed.has(title), [closed]);

  return { isOpen, toggle };
}
