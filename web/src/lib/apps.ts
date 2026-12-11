// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useEffect, useState } from "react";
import { apiGet } from "./api";

/** An app in the pilot's Apps menu (`GET /api/v1/apps`). */
export interface MenuApp {
  client_id: string;
  name: string;
  url: string;
}

/** Fired after an admin changes apps, so the menu reads the list again. */
export const APPS_CHANGED = "sovrel:apps-changed";

/** The apps this pilot may open. Empty for Guests and while loading or on error. */
export function useMenuApps(enabled: boolean): MenuApp[] {
  const [apps, setApps] = useState<MenuApp[]>([]);
  useEffect(() => {
    if (!enabled) {
      setApps([]);
      return;
    }
    let live = true;
    const load = () =>
      apiGet<MenuApp[]>("/api/v1/apps")
        .then((a) => live && setApps(a ?? []))
        .catch(() => live && setApps([]));
    void load();
    window.addEventListener(APPS_CHANGED, load);
    return () => {
      live = false;
      window.removeEventListener(APPS_CHANGED, load);
    };
  }, [enabled]);
  return apps;
}
