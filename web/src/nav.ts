// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import {
  Puzzle,
  Activity,
  Fingerprint,
  Building2,
  House,
  ClipboardList,
  Inbox,
  Megaphone,
  Cloud,
  AlertTriangle,
  KeyRound,
  LayoutDashboard,
  LifeBuoy,
  Link2,
  HandCoins,
  Import,
  ListChecks,
  Network,
  ScrollText,
  UserCog,
  Landmark,
  ShieldCheck,
  Swords,
  Timer,
  Users,
  UsersRound,
  Wallet,
  type LucideIcon,
} from "lucide-react";
import type { MessageKey } from "./i18n";

export interface NavItem {
  /** Message key of the short sidebar label. The full page title (command palette) is `${label}.title`. */
  label: MessageKey;
  to: string;
  icon: LucideIcon;
  /** RBAC permission required to see and open the page (superadmins bypass); "a|b" means either. */
  permission?: string;
  /**
   * True once the page is backed by a real API. Planned modules stay out of the sidebar,
   * command palette and router until then: flip this and register the page in App.tsx.
   */
  live?: boolean;
}

export interface NavSection {
  /** Message key of the section heading. */
  title: MessageKey;
  items: NavItem[];
}

/** Single source of truth for the sidebar, command palette, and route guards. */
export const NAV_SECTIONS: NavSection[] = [
  {
    title: "nav.section.personal",
    items: [
      { label: "nav.overview", to: "/", icon: LayoutDashboard, live: true },
      { label: "nav.home", to: "/home", icon: House, live: true },
      { label: "nav.characters", to: "/characters", icon: Users, live: true },
      { label: "nav.services", to: "/services", icon: Link2, live: true },
      { label: "nav.groups", to: "/groups", icon: UsersRound, live: true },
      { label: "nav.security", to: "/security", icon: Fingerprint, live: true },
      { label: "nav.srp", to: "/srp", icon: LifeBuoy, live: true },
      {
        label: "nav.recruitment",
        to: "/recruitment",
        icon: Megaphone,
        live: true,
      },
    ],
  },
  {
    title: "nav.section.operations",
    items: [
      { label: "nav.timers", to: "/ops/timers", icon: Timer, live: true },
      // "org.lead": leaders see the corporations they lead; the server checks every request.
      { label: "nav.structures", to: "/ops/structures", icon: Building2, permission: "org.lead", live: true },
      { label: "nav.fleets", to: "/ops/fleets", icon: Swords, live: true },
      { label: "nav.doctrines", to: "/ops/doctrines", icon: ListChecks, live: true },
      { label: "nav.buyback", to: "/ops/buyback", icon: HandCoins, live: true },
    ],
  },
  {
    title: "nav.section.management",
    items: [
      // "hr.recruit" is added to /me for anyone who reviews applications; the server checks every request.
      { label: "nav.applications", to: "/hr/applications", icon: Inbox, permission: "hr.recruit", live: true },
      { label: "nav.hrQueue", to: "/hr/queue", icon: ClipboardList, permission: "hr.applications.act", live: true },
      // "org.lead" is added to /me for anyone who leads a page; the server checks every request.
      { label: "nav.members", to: "/leadership/members", icon: ShieldCheck, permission: "org.lead", live: true },
      { label: "nav.wallets", to: "/leadership/wallets", icon: Landmark, permission: "org.lead", live: true },
      { label: "nav.srpPayouts", to: "/manage/srp", icon: Wallet, permission: "org.lead|ops.srp.approve", live: true },
      { label: "nav.buybackPrograms", to: "/manage/buyback", icon: HandCoins, permission: "ops.buyback.manage", live: true },
    ],
  },
  {
    title: "nav.section.admin",
    items: [
      { label: "nav.org", to: "/admin/org", icon: Network, permission: "admin.org.manage", live: true },
      { label: "nav.users", to: "/admin/users", icon: UserCog, permission: "admin.users.view", live: true },
      { label: "nav.access", to: "/admin/states", icon: ShieldCheck, permission: "admin.states.manage", live: true },
      { label: "nav.oidc", to: "/admin/oidc", icon: KeyRound, permission: "admin.oidc.manage", live: true },
      { label: "nav.addons", to: "/admin/addons", icon: Puzzle, permission: "admin.addons.manage", live: true },
      { label: "nav.checks", to: "/admin/checks", icon: ShieldCheck, permission: "reporter.manage", live: true },
      { label: "nav.blacklist", to: "/admin/blacklist", icon: ScrollText, permission: "blacklist.manage", live: true },
      { label: "nav.audit", to: "/admin/audit", icon: ScrollText, permission: "admin.audit.view", live: true },
      // Only superadmins: no permission grants it (hasPermission lets superadmins through).
      { label: "nav.tunnel", to: "/admin/tunnel", icon: Cloud, permission: "superadmin", live: true },
      { label: "nav.import", to: "/admin/import", icon: Import, permission: "superadmin", live: true },
      { label: "nav.emergency", to: "/admin/emergency", icon: AlertTriangle, permission: "admin.emergency.revoke", live: true },
      { label: "nav.health", to: "/admin/health", icon: Activity, permission: "admin.system.view", live: true },
    ],
  },
];

/** Sections containing only live pages (what users can actually open). */
export const LIVE_NAV_SECTIONS: NavSection[] = NAV_SECTIONS.map((s) => ({
  ...s,
  items: s.items.filter((i) => i.live),
})).filter((s) => s.items.length > 0);

export const NAV_ITEMS: (NavItem & { section: MessageKey })[] = LIVE_NAV_SECTIONS.flatMap((s) =>
  s.items.map((i) => ({ ...i, section: s.title }))
);

/** Message key of an item's full page title (page header + command palette). */
export const titleKey = (item: NavItem) => `${item.label}.title` as MessageKey;
