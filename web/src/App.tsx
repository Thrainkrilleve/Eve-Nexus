// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { BrowserRouter, Navigate, Route, Routes } from "react-router-dom";
import { AppShell } from "./components/AppShell";
import { Overview } from "./pages/Overview";
import { Characters } from "./pages/Characters";
import { SystemHealth } from "./pages/SystemHealth";
import { AccessControl } from "./pages/AccessControl";
import { Groups } from "./pages/Groups";
import { Services } from "./pages/Services";
import { Home } from "./pages/Home";
import { Organisation } from "./pages/Organisation";
import { Pilot } from "./pages/Pilot";
import { Account } from "./pages/Account";
import { Members } from "./pages/Members";
import { Wallets } from "./pages/Wallets";
import { Structures } from "./pages/Structures";
import { Timers } from "./pages/Timers";
import { Buyback, BuybackProgram, BuybackPrograms } from "./pages/Buyback";
import { Doctrines } from "./pages/Doctrines";
import { MySrp, SrpQueue } from "./pages/Srp";
import { Fleets, PapClaim } from "./pages/Fleets";
import { UserDetail, Users } from "./pages/Users";
import { AuditLog } from "./pages/AuditLog";
import { Tunnel } from "./pages/Tunnel";
import { Import } from "./pages/Import";
import { Emergency } from "./pages/Emergency";
import { BlacklistPage, ChecksSettings, HrQueue } from "./pages/Checks";
import { Applications, JoinList, JoinPage, MyRecruitment } from "./pages/Recruitment";
import { OidcClients } from "./pages/OidcClients";
import { AddOns } from "./pages/AddOns";
import { OidcConsent } from "./pages/OidcConsent";
import { OidcLogout } from "./pages/OidcLogout";
import { Security } from "./pages/Security";
import { Privacy } from "./pages/Privacy";
import { AdminLogin } from "./pages/AdminLogin";
import { StepUpProvider } from "./components/StepUp";
import { NAV_ITEMS, type NavItem } from "./nav";
import { AddonPage } from "./pages/AddonPage";
import { MeProvider, guestAllowed, hasPermission, localAllowed, moduleOff, useMe } from "./lib/me";
import { useT } from "./i18n";

function NotFound() {
  const { t } = useT();
  return (
    <div className="rounded-xl border border-line bg-surface p-6">
      <h1 className="text-lg font-bold text-slate-100">{t("error.notFound.title")}</h1>
      <p className="mt-1 text-xs text-slate-400">{t("error.notFound.body")}</p>
    </div>
  );
}

/** Server-side checks are authoritative; this just avoids rendering pages the user can't use. */
function Guarded({ item, children }: { item: NavItem; children: React.ReactNode }) {
  const { t, rich } = useT();
  const { state } = useMe();
  const me = state.status === "ready" ? state.me : null;
  // A recovery sign-in must add a new factor first; the local account has no pilot pages.
  if (me?.recovery && item.to !== "/security") return <Navigate to="/security" replace />;
  if (me?.local && !localAllowed(item.to)) return <Navigate to="/admin/health" replace />;
  if (me?.guest && !guestAllowed(item.to)) return <Navigate to="/" replace />;
  if (moduleOff(me, item.to)) return <NotFound />;
  if (!hasPermission(me, item.permission)) {
    return (
      <div className="rounded-xl border border-red-500/30 bg-surface p-6">
        <h1 className="text-lg font-bold text-slate-100">{t("error.denied.title")}</h1>
        <p className="mt-1 text-xs text-slate-400">
          {item.permission?.split("|").includes("org.lead")
            ? t("error.denied.leaders")
            : item.permission === "superadmin"
              ? t("error.denied.superadmin")
              : rich("error.denied.permission", { permission: <code className="text-red-300">{item.permission}</code> })}
        </p>
      </div>
    );
  }
  return <>{children}</>;
}

/** Every live nav item must have a page here (NAV_ITEMS only contains live items). */
const PAGES: Record<string, React.ReactNode> = {
  "/": <Overview />,
  "/home": <Home />,
  "/characters": <Characters />,
  "/services": <Services />,
  "/groups": <Groups />,
  "/security": <Security />,
  "/leadership/members": <Members />,
  "/leadership/wallets": <Wallets />,
  "/ops/timers": <Timers />,
  "/ops/fleets": <Fleets />,
  "/ops/doctrines": <Doctrines />,
  "/srp": <MySrp />,
  "/manage/srp": <SrpQueue />,
  "/ops/buyback": <Buyback />,
  "/manage/buyback": <BuybackPrograms />,
  "/ops/structures": <Structures />,
  "/admin/org": <Organisation />,
  "/admin/users": <Users />,
  "/admin/audit": <AuditLog />,
  "/admin/checks": <ChecksSettings />,
  "/admin/blacklist": <BlacklistPage />,
  "/hr/queue": <HrQueue />,
  "/recruitment": <MyRecruitment />,
  "/hr/applications": <Applications />,
  "/admin/tunnel": <Tunnel />,
  "/admin/import": <Import />,
  "/admin/emergency": <Emergency />,
  "/admin/states": <AccessControl />,
  "/admin/oidc": <OidcClients />,
  "/admin/addons": <AddOns />,
  "/admin/health": <SystemHealth />,
};

export function App() {
  return (
    <MeProvider>
      <BrowserRouter>
        <StepUpProvider>
          <Routes>
            {/* Public: the sign-in screen links here, so it must open without a session. */}
            <Route path="/privacy" element={<Privacy />} />
            <Route path="/admin-login" element={<AdminLogin />} />
            {/* Public recruiting pages: open before signing in; the form needs a session. */}
            <Route path="/join" element={<JoinList />} />
            <Route path="/join/:unit" element={<JoinPage />} />
            <Route element={<AppShell />}>
              {NAV_ITEMS.map((item) => (
                <Route
                  key={item.to}
                  path={item.to}
                  element={<Guarded item={item}>{PAGES[item.to] ?? <NotFound />}</Guarded>}
                />
              ))}
              {/* Not in the nav: opened from Characters and from member lists. The API decides who may see it. */}
              <Route path="/pilot/:id" element={<Pilot />} />
              {/* A PAP link from fleet chat. The API decides whether the fleet is visible. */}
              <Route path="/ops/fleets/pap/:code" element={<PapClaim />} />
              <Route path="/account/:id" element={<Account />} />
              <Route path="/oauth/consent" element={<OidcConsent />} />
              <Route path="/oauth/logout" element={<OidcLogout />} />
              <Route
                path="/admin/users/:id"
                element={
                  <Guarded item={NAV_ITEMS.find((i) => i.to === "/admin/users")!}>
                    <UserDetail />
                  </Guarded>
                }
              />
              <Route
                path="/manage/buyback/:id"
                element={
                  <Guarded item={NAV_ITEMS.find((i) => i.to === "/manage/buyback")!}>
                    <BuybackProgram />
                  </Guarded>
                }
              />
              <Route path="/addons/:slug/*" element={<AddonPage />} />
              <Route path="*" element={<NotFound />} />
            </Route>
          </Routes>
        </StepUpProvider>
      </BrowserRouter>
    </MeProvider>
  );
}
