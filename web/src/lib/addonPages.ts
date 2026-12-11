// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useEffect, useState } from "react";
import { apiGet } from "./api";

/** An add-on page this pilot may open (`GET /api/v1/addon-pages`). */
export interface AddonPageInfo {
  slug: string;
  addon: string;
  path: string;
  title: string;
  /** Menu section id: personal, operations, management, apps or admin. */
  section: string;
}

export interface AddonPages {
  pages: AddonPageInfo[];
  /** Per add-on, the pilot's own permissions in it (without `addon.<slug>.`). */
  permissions: Record<string, string[]>;
}

/** Fired after an admin installs, turns on or off, or removes an add-on. */
export const ADDONS_CHANGED = "sovrel:addons-changed";

/** Where an add-on page opens inside Sovrel. */
export const addonRoute = (p: { slug: string; path: string }) => `/addons/${p.slug}/${p.path}`;

/** The add-on pages this pilot may open. Empty for Guests, while loading and on error. */
export function useAddonPages(enabled: boolean): AddonPages | null {
  const [pages, setPages] = useState<AddonPages | null>(null);
  useEffect(() => {
    if (!enabled) {
      setPages(null);
      return;
    }
    let live = true;
    const load = () =>
      apiGet<AddonPages>("/api/v1/addon-pages")
        .then((p) => live && setPages(p))
        .catch(() => live && setPages({ pages: [], permissions: {} }));
    void load();
    window.addEventListener(ADDONS_CHANGED, load);
    return () => {
      live = false;
      window.removeEventListener(ADDONS_CHANGED, load);
    };
  }, [enabled]);
  return pages;
}
