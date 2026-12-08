// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import {
  Activity,
  Fingerprint,
  Building2,
  House,
  ClipboardList,
  Cloud,
  AlertTriangle,
  KeyRound,
  LayoutDashboard,
  LifeBuoy,
  Link2,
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

export interface NavItem {
  /** Short sidebar label. */
  label: string;
  /** Full page title (page header + command palette). */
  title: string;
  to: string;
  icon: LucideIcon;
  /** RBAC permission required to see and open the page (superadmins bypass). */
  permission?: string;
  /**
   * True once the page is backed by a real API. Planned modules stay out of the sidebar,
   * command palette and router until then: flip this and register the page in App.tsx.
   */
  live?: boolean;
}

export interface NavSection {
  title: string;
  items: NavItem[];
}

/** Single source of truth for the sidebar, command palette, and route guards. */
export const NAV_SECTIONS: NavSection[] = [
  {
    title: "Personal",
    items: [
      { label: "Command Overview", title: "Command Overview", to: "/", icon: LayoutDashboard, live: true },
      { label: "Home Pages", title: "Corporation, Alliance & Coalition Home", to: "/home", icon: House, live: true },
      { label: "Characters & Tokens", title: "Characters & Token Compliance", to: "/characters", icon: Users, live: true },
      { label: "Connected Services", title: "Connected Services", to: "/services", icon: Link2, live: true },
      { label: "Groups & SIGs", title: "Groups & SIG Directory", to: "/groups", icon: UsersRound, live: true },
      { label: "Security", title: "Security: Passkeys & Authenticator", to: "/security", icon: Fingerprint, live: true },
      { label: "My SRP", title: "My SRP Submissions", to: "/srp", icon: LifeBuoy },
    ],
  },
  {
    title: "Operations",
    items: [
      { label: "Timer Board", title: "Sovereignty & Structure Timer Board", to: "/ops/timers", icon: Timer, live: true },
      // "org.lead": leaders see the corporations they lead; the server checks every request.
      { label: "Structures", title: "Structures: Fuel, Timers & Attacks", to: "/ops/structures", icon: Building2, permission: "org.lead", live: true },
      { label: "Fleets & PAPs", title: "Fleets & PAP Analytics", to: "/ops/fleets", icon: Swords },
      { label: "Doctrines", title: "Doctrines & Fittings", to: "/ops/doctrines", icon: ListChecks },
    ],
  },
  {
    title: "Management",
    items: [
      { label: "HR Audit Queue", title: "HR Recruitment Queue", to: "/hr/queue", icon: ClipboardList, permission: "hr.applications.act", live: true },
      // "org.lead" is added to /me for anyone who leads a page; the server checks every request.
      { label: "Members", title: "Members & Compliance", to: "/leadership/members", icon: ShieldCheck, permission: "org.lead", live: true },
      { label: "Corp Wallets", title: "Corporation & Alliance Wallets", to: "/leadership/wallets", icon: Landmark, permission: "org.lead", live: true },
      { label: "SRP Payouts", title: "SRP Payout Queue", to: "/manage/srp", icon: Wallet, permission: "ops.srp.approve" },
    ],
  },
  {
    title: "Admin",
    items: [
      { label: "Organisation", title: "Organisation: Coalition, Alliances & Corporations", to: "/admin/org", icon: Network, permission: "admin.org.manage", live: true },
      { label: "Users", title: "Users", to: "/admin/users", icon: UserCog, permission: "admin.users.view", live: true },
      { label: "Access Control", title: "Access Control: States, Groups & Permissions", to: "/admin/states", icon: ShieldCheck, permission: "admin.states.manage", live: true },
      { label: "OIDC Clients", title: "OIDC Client Registry", to: "/admin/oidc", icon: KeyRound, permission: "admin.oidc.manage", live: true },
      { label: "Background Checks", title: "Background Checks", to: "/admin/checks", icon: ShieldCheck, permission: "reporter.manage", live: true },
      { label: "Blacklist", title: "Blacklist", to: "/admin/blacklist", icon: ScrollText, permission: "blacklist.manage", live: true },
      { label: "Audit Log", title: "Audit Log", to: "/admin/audit", icon: ScrollText, permission: "admin.audit.view", live: true },
      // Only superadmins: no permission grants it (hasPermission lets superadmins through).
      { label: "Tunnel", title: "Cloudflare Tunnel", to: "/admin/tunnel", icon: Cloud, permission: "superadmin", live: true },
      { label: "Emergency", title: "Emergency revoke", to: "/admin/emergency", icon: AlertTriangle, permission: "admin.emergency.revoke", live: true },
      { label: "System Health", title: "System Health", to: "/admin/health", icon: Activity, permission: "admin.system.view", live: true },
    ],
  },
];

/** Sections containing only live pages (what users can actually open). */
export const LIVE_NAV_SECTIONS: NavSection[] = NAV_SECTIONS.map((s) => ({
  ...s,
  items: s.items.filter((i) => i.live),
})).filter((s) => s.items.length > 0);

export const NAV_ITEMS: (NavItem & { section: string })[] = LIVE_NAV_SECTIONS.flatMap((s) =>
  s.items.map((i) => ({ ...i, section: s.title }))
);
