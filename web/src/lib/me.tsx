// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { createContext, useCallback, useContext, useEffect, useState, type ReactNode } from "react";

/** Mirrors `MeResponse` in crates/core-api/src/api.rs. */
export interface Me {
  account_id: string;
  is_superadmin: boolean;
  /** In the default State (Guest): only personal pages and recruitment (opsec). */
  guest: boolean;
  /** Modules turned off on Admin → Organisation. */
  modules_off: string[];
  state: { slug: string; name: string } | null;
  permissions: string[];
  characters: CharacterInfo[];
  token_health: { total_characters: number; valid_tokens: number; attention_needed: number };
  consent_policy_version: string;
  /** The local admin account: no characters, admin pages only. */
  local: boolean;
  /** Signed in with a recovery code: must add a passkey or authenticator first. */
  recovery: boolean;
  /** The local account's username; null for EVE accounts. */
  username: string | null;
}

export interface CharacterInfo {
  character_id: number;
  character_name: string;
  is_main: boolean;
  corporation_id: number;
  alliance_id: number | null;
  faction_id: number | null;
  /** Resolved server-side; null when the name isn't known yet (raw ID is shown instead). */
  corporation_name: string | null;
  alliance_name: string | null;
  faction_name: string | null;
  token_status: "valid" | "missing_scopes" | "revoked" | "owner_changed" | null;
  /** Scopes Sovrel may use: what CCP granted minus restricted categories. */
  granted_scopes: string[];
  missing_scopes: string[];
  /** What CCP granted. */
  ccp_scopes: string[];
  /** Scope categories switched off for this character. */
  restricted_categories: string[];
  /** Categories the pilot declined ("Not now") for this character. */
  declined_categories: string[];
}

export type MeState =
  | { status: "loading" }
  | { status: "signed_out" }
  | { status: "error"; message: string }
  | { status: "ready"; me: Me };

interface MeContextValue {
  state: MeState;
  reload: () => void;
}

const MeContext = createContext<MeContextValue | null>(null);

export function MeProvider({ children }: { children: ReactNode }) {
  const [state, setState] = useState<MeState>({ status: "loading" });
  const [nonce, setNonce] = useState(0);
  const reload = useCallback(() => setNonce((n) => n + 1), []);

  useEffect(() => {
    const ctrl = new AbortController();
    fetch("/api/v1/me", { credentials: "same-origin", signal: ctrl.signal })
      .then(async (res) => {
        if (res.status === 401) return setState({ status: "signed_out" });
        if (!res.ok) return setState({ status: "error", message: `Server returned ${res.status}` });
        setState({ status: "ready", me: (await res.json()) as Me });
      })
      .catch((err: unknown) => {
        if (ctrl.signal.aborted) return;
        setState({ status: "error", message: err instanceof Error ? err.message : "Network error" });
      });
    return () => ctrl.abort();
  }, [nonce]);

  return <MeContext.Provider value={{ state, reload }}>{children}</MeContext.Provider>;
}

export function useMe(): MeContextValue {
  const ctx = useContext(MeContext);
  if (!ctx) throw new Error("useMe must be used inside <MeProvider>");
  return ctx;
}

/** Pages the local admin account can use: it has no characters, so only admin pages and Security. */
export function localAllowed(path: string): boolean {
  return path === "/security" || path.startsWith("/admin/") || path === "/hr/queue";
}

/** The module a page belongs to (crates/core-api/src/modules.rs). */
const PAGE_MODULE: Record<string, string> = {
  "/ops/structures": "structures",
  "/ops/timers": "structures",
  "/ops/fleets": "fleets",
  "/ops/doctrines": "doctrines",
  "/srp": "srp",
  "/manage/srp": "srp",
  "/ops/buyback": "buyback",
  "/manage/buyback": "buyback",
};

/** Whether a page's module is turned off. */
export function moduleOff(me: Me | null, path: string): boolean {
  const m = PAGE_MODULE[path] ?? (path.startsWith("/ops/fleets/") ? "fleets" : path.startsWith("/manage/buyback/") ? "buyback" : undefined);
  return !!m && !!me?.modules_off?.includes(m);
}

/** Pages a Guest can use. The server refuses Guests everything else. */
export function guestAllowed(path: string): boolean {
  return ["/", "/characters", "/services", "/security", "/recruitment"].includes(path);
}

/** Superadmins bypass every permission check (matches CurrentAccount::has_permission). */
export function hasPermission(me: Me | null, code?: string): boolean {
  if (!code) return true;
  if (!me) return false;
  return me.is_superadmin || code.split("|").some((c) => me.permissions.includes(c));
}
