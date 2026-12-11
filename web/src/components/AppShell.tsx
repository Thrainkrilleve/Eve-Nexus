// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useEffect, useState } from "react";
import { matchPath, NavLink, Outlet, useLocation } from "react-router-dom";
import { ChevronDown, ChevronLeft, ChevronRight, Clock, ExternalLink, LogOut, Search, SlidersHorizontal } from "lucide-react";
import { CommandPalette } from "./CommandPalette";
import { useNavSectionState } from "../lib/navSections";
import { useMe } from "../lib/me";
import { useAllianceAccent } from "../lib/palette";
import { SignInShowcase } from "./SignInShowcase";
import { apiSend } from "../lib/api";
import { SourceLink } from "./SourceLink";
import { MfaNag } from "./StepUp";
import { LanguagePicker } from "./LanguagePicker";
import { useT, type MessageKey } from "../i18n";
import { useResumeApply } from "../pages/Recruitment";
import { MenuEditor } from "./MenuEditor";
import { applyLayout, MENU_CHANGED, useAvailableMenu, useMenuLayouts, type MenuSection } from "../lib/menuLayout";

export function AppShell() {
  useResumeApply();
  const { t } = useT();
  const { state } = useMe();
  const me = state.status === "ready" ? state.me : null;
  const main = me ? (me.characters.find((c) => c.is_main) ?? me.characters[0]) : undefined;
  useAllianceAccent(main?.alliance_id, main?.corporation_id);

  const [collapsed, setCollapsed] = useState(false);
  const [compact, setCompact] = useState(false);
  const [cmdOpen, setCmdOpen] = useState(false);
  const { pathname } = useLocation();
  const navSections = useNavSectionState(me?.account_id);
  const [utcTime, setUtcTime] = useState(() => new Date().toISOString().slice(11, 19));

  useEffect(() => {
    const timer = setInterval(() => setUtcTime(new Date().toISOString().slice(11, 19)), 1000);
    return () => clearInterval(timer);
  }, []);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setCmdOpen((prev) => !prev);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  // The pages and apps this pilot may open, arranged by their own layout, else the org's.
  const available = useAvailableMenu();
  const layouts = useMenuLayouts(!!me);
  const menu = applyLayout(available, layouts.mine ?? layouts.default);
  const [editingMenu, setEditingMenu] = useState(false);
  const sections: MenuSection[] = [
    ...(menu.favourites.length > 0
      ? [{ id: "favourites", title: "nav.section.favourites" as MessageKey, entries: menu.favourites }]
      : []),
    ...menu.sections,
  ];

  if (state.status === "signed_out") {
    return <SignInShowcase ssoCancelled={new URLSearchParams(window.location.search).get("sso_error") === "cancelled"} />;
  }

  return (
    <div className={`flex h-screen flex-col overflow-hidden bg-canvas ${compact ? "density-compact" : ""}`}>
      {/* Top 54px Command Bar */}
      <header className="flex h-[54px] shrink-0 items-center justify-between border-b border-line bg-rail px-4">
        <div className="flex items-center gap-3">
          <div className="grid h-7 w-7 place-items-center rounded-md bg-accent text-xs font-extrabold text-canvas">
            S
          </div>
          <span className="text-sm font-bold tracking-wider text-slate-100">SOVREL</span>
          <button
            onClick={() => setCollapsed((c) => !c)}
            className="ml-2 rounded p-1 text-slate-400 hover:bg-slate-800 hover:text-slate-100"
            title={collapsed ? t("shell.expandSidebar") : t("shell.collapseSidebar")}
            aria-label={collapsed ? t("shell.expandSidebar") : t("shell.collapseSidebar")}
          >
            {collapsed ? <ChevronRight className="h-4 w-4" /> : <ChevronLeft className="h-4 w-4" />}
          </button>
        </div>

        {/* Global Cmd+K Trigger */}
        {me && (
          <button
            onClick={() => setCmdOpen(true)}
            className="hidden w-80 items-center justify-between rounded-lg border border-line bg-surface px-3 py-1.5 text-xs text-slate-400 hover:border-slate-600 hover:text-slate-200 md:flex"
          >
            <span className="flex items-center gap-2">
              <Search className="h-3.5 w-3.5" />
              {t("shell.jump")}
            </span>
            <kbd className="rounded border border-slate-700 bg-slate-800 px-1.5 py-0.5 text-[10px] text-slate-300">
              Ctrl+K
            </kbd>
          </button>
        )}

        {/* Right Telemetry Strip */}
        <div className="flex items-center gap-3">
          <button
            onClick={() => setCompact((d) => !d)}
            className="rounded-md border border-line bg-surface px-2.5 py-1 text-xs font-medium text-slate-300 hover:border-slate-600"
            title={t("shell.density.toggle")}
          >
            {compact ? t("shell.density.compact") : t("shell.density.comfortable")}
          </button>

          {me?.local && (
            <span className="rounded-md border border-amber-500/30 bg-amber-500/10 px-2 py-0.5 text-xs text-amber-200">
              {t("shell.localAdmin", { name: me.username ?? "" })}
            </span>
          )}
          {me && !me.local && <TokenHealthPill valid={me.token_health.valid_tokens} total={me.token_health.total_characters} />}

          <div className="font-mono-tabular flex items-center gap-1.5 text-xs whitespace-nowrap text-slate-400">
            <Clock className="h-3.5 w-3.5 text-slate-500" />
            {t("shell.utc", { time: utcTime })}
          </div>

          {me && !me.local && (
            <button
              type="button"
              className="rounded px-2 py-1 text-xs whitespace-nowrap text-slate-400 hover:bg-slate-800 hover:text-slate-100"
              title={t("shell.otherDevices.hint")}
              onClick={() => void apiSend("POST", "/api/v1/me/sessions/revoke-others")}
            >
              {t("shell.otherDevices")}
            </button>
          )}
          {me?.local && (
            <button
              type="button"
              className="rounded p-1.5 text-slate-400 hover:bg-slate-800 hover:text-slate-100"
              title={t("shell.signOut")}
              aria-label={t("shell.signOut")}
              onClick={() =>
                void apiSend("POST", "/api/v1/local-admin/logout").finally(() => window.location.assign("/admin-login"))
              }
            >
              <LogOut className="h-4 w-4" />
            </button>
          )}
          {me && !me.local && (
            <form method="post" action="/sso/logout">
              <button
                type="submit"
                className="rounded p-1.5 text-slate-400 hover:bg-slate-800 hover:text-slate-100"
                title={t("shell.signOut")}
                aria-label={t("shell.signOut")}
              >
                <LogOut className="h-4 w-4" />
              </button>
            </form>
          )}
        </div>
      </header>

      <div className="flex flex-1 overflow-hidden">
        {/* Collapsible 220px Left Rail */}
        {me && (
          <aside
            className={`shrink-0 overflow-y-auto border-r border-line bg-rail transition-all duration-150 ${
              collapsed ? "w-14 px-2 py-4" : "w-[220px] px-3 py-4"
            }`}
          >
            {sections.map((section) => {
              // The section holding the current page always stays open, and the icon-only
              // rail shows every item since it has no headings to click.
              const holdsCurrent = section.entries.some((e) => e.to && matchPath({ path: e.to, end: e.to === "/" }, pathname));
              const open = collapsed || holdsCurrent || navSections.isOpen(section.title);
              const listId = `nav-section-${section.id}`;
              return (
              <div key={section.id} className={open ? "mb-5" : "mb-2"}>
                {!collapsed && (
                  <button
                    type="button"
                    aria-expanded={open}
                    aria-controls={listId}
                    aria-disabled={holdsCurrent || undefined}
                    title={holdsCurrent ? t("shell.sectionHoldsCurrent") : undefined}
                    onClick={() => !holdsCurrent && navSections.toggle(section.title)}
                    className={`flex w-full items-center justify-between rounded px-2.5 pb-1.5 text-[10px] font-bold tracking-widest text-slate-500 uppercase focus-visible:ring-1 focus-visible:ring-accent focus-visible:outline-none ${
                      holdsCurrent ? "cursor-default" : "hover:text-slate-300"
                    }`}
                  >
                    {t(section.title)}
                    <ChevronDown
                      aria-hidden="true"
                      className={`h-3 w-3 shrink-0 transition-transform duration-150 ${open ? "" : "-rotate-90"} ${
                        holdsCurrent ? "opacity-40" : ""
                      }`}
                    />
                  </button>
                )}
                <nav id={listId} hidden={!open} className="space-y-0.5" aria-label={t(section.title)}>
                  {section.entries.map((entry) => {
                    const Icon = entry.icon;
                    const spacing = collapsed ? "justify-center px-0" : "px-2.5";
                    if (entry.href) {
                      return (
                        <a
                          key={entry.key}
                          href={entry.href}
                          target="_blank"
                          rel="noopener noreferrer"
                          title={collapsed ? entry.label : t("nav.appOpensNewTab")}
                          className={`group flex items-center gap-2.5 rounded-md py-1.5 text-[13px] text-slate-400 transition-colors hover:bg-raised hover:text-slate-100 ${spacing}`}
                        >
                          <Icon className="h-4 w-4 shrink-0" />
                          {!collapsed && (
                            <>
                              <span className="truncate">{entry.label}</span>
                              <ExternalLink aria-hidden="true" className="ml-auto h-3 w-3 shrink-0 opacity-0 group-hover:opacity-60" />
                            </>
                          )}
                        </a>
                      );
                    }
                    return (
                      <NavLink
                        key={entry.key}
                        to={entry.to!}
                        end={entry.to === "/"}
                        viewTransition
                        title={collapsed ? entry.label : undefined}
                        aria-label={entry.label}
                        className={({ isActive }) =>
                          `flex items-center gap-2.5 rounded-md py-1.5 text-[13px] transition-colors ${spacing} ${
                            isActive
                              ? "bg-accent/12 font-semibold text-accent"
                              : "text-slate-400 hover:bg-raised hover:text-slate-100"
                          }`
                        }
                      >
                        <Icon className="h-4 w-4 shrink-0" />
                        {!collapsed && <span className="truncate">{entry.label}</span>}
                      </NavLink>
                    );
                  })}
                </nav>
              </div>
              );
            })}
            <button
              type="button"
              onClick={() => setEditingMenu(true)}
              title={collapsed ? t("menu.customize") : undefined}
              aria-label={t("menu.customize")}
              className={`flex w-full items-center gap-2.5 rounded-md py-1.5 text-[12px] text-slate-500 hover:bg-raised hover:text-slate-200 ${
                collapsed ? "justify-center px-0" : "px-2.5"
              }`}
            >
              <SlidersHorizontal className="h-3.5 w-3.5 shrink-0" />
              {!collapsed && <span>{t("menu.customize")}</span>}
            </button>
          </aside>
        )}

        {/* Primary Workspace */}
        <main className="flex-1 overflow-y-auto p-6">
          {me && <MfaNag />}
          <SessionGate />
        </main>
      </div>

      {me && <CommandPalette open={cmdOpen} onClose={() => setCmdOpen(false)} />}
      {me && editingMenu && (
        <MenuEditor
          title={t("menu.title")}
          intro={t("menu.intro")}
          available={available}
          initial={layouts.mine ?? layouts.default}
          resetLabel={t("menu.reset")}
          onSave={async (layout) => {
            await apiSend("PUT", "/api/v1/me/menu", layout);
            window.dispatchEvent(new Event(MENU_CHANGED));
          }}
          onReset={async () => {
            await apiSend("DELETE", "/api/v1/me/menu");
            window.dispatchEvent(new Event(MENU_CHANGED));
          }}
          onClose={() => setEditingMenu(false)}
        />
      )}

      <footer className="flex shrink-0 items-center justify-between gap-4 border-t border-line bg-rail px-4 py-1 text-[10px] text-slate-500">
        <p className="min-w-0 truncate">
          {t("shell.trademark")}
        </p>
        <div className="flex shrink-0 items-center gap-3">
          <LanguagePicker />
          <SourceLink className="hover:text-slate-300" />
        </div>
      </footer>
    </div>
  );
}

function TokenHealthPill({ valid, total }: { valid: number; total: number }) {
  const { t } = useT();
  const attention = total - valid;
  const healthy = attention === 0;
  return (
    <NavLink
      to="/characters"
      viewTransition
      // Stay on the client router. A document prefetch of this href is sent with no
      // session cookie, and Cloudflare answers that with 503.
      prefetch="none"
      discover="none"
      className={`flex items-center gap-2 rounded-full border px-3 py-1 text-xs font-semibold whitespace-nowrap ${
        healthy
          ? "border-emerald-500/35 bg-emerald-500/10 text-emerald-400"
          : "border-amber-500/40 bg-amber-500/15 text-amber-300"
      }`}
    >
      <span
        className={`h-2 w-2 rounded-full ${
          healthy ? "bg-emerald-400 shadow-[0_0_8px_var(--color-ok)]" : "bg-amber-400 shadow-[0_0_8px_var(--color-warn)]"
        }`}
      />
      <span>
        {healthy ? t("shell.tokens.synced", { valid, total }) : t("shell.tokens.reauth", { count: attention })}
      </span>
    </NavLink>
  );
}

/** Renders the routed page only once the session is known. */
function SessionGate() {
  const { t } = useT();
  const { state, reload } = useMe();
  if (state.status === "loading") {
    return <div className="text-xs text-slate-500">{t("shell.loadingSession")}</div>;
  }
  if (state.status === "error") {
    return (
      <Panel title={t("error.unreachable")}>
        <p className="text-xs text-slate-400">{state.message}</p>
        <button onClick={reload} className="mt-3 rounded-md border border-line px-3 py-1.5 text-xs text-slate-200 hover:border-slate-600">
          {t("common.retry")}
        </button>
      </Panel>
    );
  }
  return <Outlet />;
}

function Panel({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <div className="mx-auto mt-16 max-w-md rounded-xl border border-line bg-surface p-6">
      <h1 className="mb-2 text-lg font-bold text-slate-100">{title}</h1>
      {children}
    </div>
  );
}
