// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useCallback, useEffect, useState } from "react";
import { AppWindow, Puzzle, type LucideIcon } from "lucide-react";
import { LIVE_NAV_SECTIONS } from "../nav";
import { useT, type MessageKey } from "../i18n";
import { apiGet } from "./api";
import { useMenuApps } from "./apps";
import { addonRoute, useAddonPages } from "./addonPages";
import { guestAllowed, hasPermission, localAllowed, moduleOff, useMe } from "./me";

/**
 * Custom menus (docs/design/custom-menu.md). Mirrors `Layout` in
 * crates/core-api/src/menu_layout.rs. Entries are page paths or `app:<client_id>`.
 * A layout only arranges the menu: what a pilot may open is decided before it is applied.
 */
export interface Layout {
  sections: { id: string; items: string[] }[];
  hidden: string[];
  favourites: string[];
}

export interface MenuEntry {
  key: string;
  label: string;
  icon: LucideIcon;
  /** A page inside Sovrel. */
  to?: string;
  /** An app, opened in a new tab. */
  href?: string;
}

export interface MenuSection {
  id: string;
  /** Message key of the heading; also the key the open/closed state is remembered by. */
  title: MessageKey;
  entries: MenuEntry[];
}

/** Every section in Sovrel's built-in order. Apps sit above Admin, so Admin stays last. */
export const SECTIONS: { id: string; title: MessageKey }[] = [
  { id: "personal", title: "nav.section.personal" },
  { id: "operations", title: "nav.section.operations" },
  { id: "management", title: "nav.section.management" },
  { id: "apps", title: "nav.section.apps" },
  { id: "admin", title: "nav.section.admin" },
];

const idOf = (title: MessageKey) => title.replace(/^nav\.section\./, "");

/** The entries this pilot may open, in their built-in sections (empty sections included). */
export function useAvailableMenu(): MenuSection[] {
  const { t } = useT();
  const { state } = useMe();
  const me = state.status === "ready" ? state.me : null;
  const apps = useMenuApps(!!me && !me.guest);
  const addonPages = useAddonPages(!!me && !me.guest && !me.local);
  const pages = new Map<string, MenuEntry[]>();
  for (const s of LIVE_NAV_SECTIONS) {
    pages.set(
      idOf(s.title),
      s.items
        .filter(
          (i) =>
            hasPermission(me, i.permission) &&
            (!me?.local || localAllowed(i.to)) &&
            (!me?.guest || guestAllowed(i.to)) &&
            !moduleOff(me, i.to),
        )
        .map((i) => ({ key: i.to, label: t(i.label), icon: i.icon, to: i.to })),
    );
  }
  pages.set(
    "apps",
    apps.map((a) => ({ key: `app:${a.client_id}`, label: a.name, icon: AppWindow, href: a.url })),
  );
  // Add-on pages go in the section their manifest names, after Sovrel's own.
  for (const p of addonPages?.pages ?? []) {
    const to = addonRoute(p);
    pages.get(p.section)?.push({ key: to, label: p.title, icon: Puzzle, to });
  }
  return SECTIONS.map((s) => ({ ...s, entries: pages.get(s.id) ?? [] }));
}

/**
 * A complete layout for the editor: every section, and every available entry placed exactly
 * once. Entries the layout doesn't mention go to the end of their built-in section.
 */
export function fullLayout(available: MenuSection[], layout: Layout | null): Layout {
  const exists = new Set(available.flatMap((s) => s.entries.map((e) => e.key)));
  const known = new Set(SECTIONS.map((s) => s.id));
  const order = (layout?.sections ?? []).map((s) => s.id).filter((id) => known.has(id));
  // Sections the layout doesn't list go back where they are in the built-in order.
  SECTIONS.forEach((s, i) => {
    if (order.includes(s.id)) return;
    const next = SECTIONS.slice(i + 1).find((n) => order.includes(n.id));
    if (next) order.splice(order.indexOf(next.id), 0, s.id);
    else order.push(s.id);
  });
  const placed = new Set<string>();
  const items = new Map<string, string[]>(order.map((id) => [id, []]));
  for (const s of layout?.sections ?? []) {
    if (!items.has(s.id)) continue;
    for (const key of s.items) {
      if (exists.has(key) && !placed.has(key)) {
        placed.add(key);
        items.get(s.id)!.push(key);
      }
    }
  }
  for (const s of available) {
    for (const e of s.entries) {
      if (!placed.has(e.key)) {
        placed.add(e.key);
        items.get(s.id)?.push(e.key);
      }
    }
  }
  return {
    sections: order.map((id) => ({ id, items: items.get(id) ?? [] })),
    hidden: [...new Set(layout?.hidden ?? [])].filter((k) => exists.has(k)),
    favourites: [...new Set(layout?.favourites ?? [])].filter((k) => exists.has(k)),
  };
}

/** What the menu shows: Favourites first, then each section without its hidden entries. */
export function applyLayout(
  available: MenuSection[],
  layout: Layout | null,
): { favourites: MenuEntry[]; sections: MenuSection[] } {
  const byKey = new Map(available.flatMap((s) => s.entries.map((e) => [e.key, e] as const)));
  const full = fullLayout(available, layout);
  const hidden = new Set(full.hidden);
  const pick = (keys: string[]) => keys.flatMap((k) => byKey.get(k) ?? []);
  return {
    favourites: pick(full.favourites),
    sections: full.sections
      .map((s) => ({
        id: s.id,
        title: SECTIONS.find((x) => x.id === s.id)!.title,
        entries: pick(s.items.filter((k) => !hidden.has(k))),
      }))
      .filter((s) => s.entries.length > 0),
  };
}

/** Fired after a layout is saved, so the menu reads it again. */
export const MENU_CHANGED = "sovrel:menu-changed";

/** The org's default layout and the pilot's own (`GET /api/v1/me/menu`). */
export function useMenuLayouts(enabled: boolean) {
  const [layouts, setLayouts] = useState<{ default: Layout | null; mine: Layout | null }>({
    default: null,
    mine: null,
  });
  const load = useCallback(() => {
    if (!enabled) return;
    apiGet<{ default: Layout | null; mine: Layout | null }>("/api/v1/me/menu")
      .then((l) => l && setLayouts(l))
      .catch(() => undefined);
  }, [enabled]);
  useEffect(() => {
    load();
    window.addEventListener(MENU_CHANGED, load);
    return () => window.removeEventListener(MENU_CHANGED, load);
  }, [load]);
  return layouts;
}
