// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useEffect, useState } from "react";
import { Lock, LogIn, ShieldCheck, X } from "lucide-react";
import { apiGet, errorMessage } from "../lib/api";

/** Mirrors `CategoryView` / `Disclosure` in crates/core-api/src/scopes.rs. */
export interface ScopeCategory {
  key: string;
  label: string;
  description: string;
  who: string;
  sensitive: boolean;
  required: boolean;
  scopes: string[];
}
export interface AvailableCategory extends ScopeCategory {
  level: "optional" | "requested";
}

export interface DisclosureInfo {
  org_name: string | null;
  policy_version: string;
  /** What this request asks EVE for. */
  categories: ScopeCategory[];
  /** Every category the organisation hasn't turned off: what a pilot may share later. */
  available: AvailableCategory[];
  vetting: { label: string; description: string; who: string };
  report_retention_days: number;
}

/** `category`: a grant's categories, comma-separated (`skills,wallet`). `skip`: the caller already has it. */
export function useDisclosure(hrApply = false, category?: string, skip = false) {
  const [info, setInfo] = useState<DisclosureInfo | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (skip) return;
    const query = hrApply ? "?flow=hr" : category ? `?category=${encodeURIComponent(category)}` : "";
    apiGet<DisclosureInfo>(`/api/v1/sign-in/disclosure${query}`)
      .then(setInfo)
      .catch((e) => setError(errorMessage(e)));
  }, [hrApply, category, skip]);
  return { info, error };
}

/** Sharing categories for one character with one EVE sign-in (docs/design/scope-model.md). */
export interface GrantTarget {
  characterId: number;
  characterName: string;
  categories: string[];
}

/**
 * The screen pilots see before EVE's sign-in: what Sovrel will read and who can see it.
 * "Continue" posts a real form to /sso/start, which checks the Origin and the policy version.
 * A sign-in asks EVE for identity and roles; a grant adds the chosen categories for one character;
 * an HR application asks for every category. Pilots switch categories off on Characters.
 */
export function Disclosure({
  link,
  onClose,
  characterName,
  hrApply = false,
  grant,
}: {
  link: boolean;
  onClose: () => void;
  characterName?: string;
  /** HR application: the disclosure lists every category, and the form sends hr=1. */
  hrApply?: boolean;
  /** Share one or more categories for one of the account's characters, in one EVE sign-in. */
  grant?: GrantTarget;
}) {
  const grantKeys = grant?.categories.join(",");
  const { info, error } = useDisclosure(hrApply, grantKeys);
  const grantLabel = grant
    ? info && info.categories.length > 1
      ? `${info.categories.length} categories`
      : (info?.categories[0]?.label ?? "this")
    : null;

  return (
    <div className="fixed inset-0 z-50 grid place-items-center overflow-y-auto bg-slate-950/80 p-4 backdrop-blur-sm" role="dialog" aria-modal="true" aria-labelledby="disclosure-title">
      <form method="post" action="/sso/start" className="nx-rise my-8 w-full max-w-xl rounded-2xl border border-line bg-surface text-left">
        <header className="flex items-start gap-3 border-b border-line px-6 py-5">
          <span className="grid h-10 w-10 shrink-0 place-items-center rounded-xl bg-accent/12 text-accent">
            <ShieldCheck className="h-5 w-5" />
          </span>
          <div className="flex-1">
            <h2 id="disclosure-title" className="text-base font-bold text-slate-100">
              {grant
                ? `Share ${grantLabel} for ${grant.characterName}`
                : characterName
                  ? `Sign in again with ${characterName}`
                  : link
                    ? "Add a character"
                    : "Before you sign in"}
            </h2>
            <p className="mt-0.5 text-xs text-slate-400">
              {grant ? (
                <>
                  EVE will ask you to confirm. On EVE&apos;s page, pick <strong className="text-slate-200">{grant.characterName}</strong>; Sovrel ignores any
                  other character. What {grant.characterName} already shares stays as it is.
                  {grant.categories.length > 1 && " One EVE sign-in asks for everything listed below."}
                </>
              ) : (
                <>
                  {info?.org_name ? `${info.org_name} uses Sovrel` : "Sovrel"} to check membership and run its pages. Signing in lets it read the following for
                  the character you pick.
                </>
              )}
            </p>
          </div>
          <button type="button" onClick={onClose} className="rounded-md p-1 text-slate-500 hover:text-slate-200" aria-label="Close">
            <X className="h-4 w-4" />
          </button>
        </header>

        <div className="max-h-[55vh] space-y-2 overflow-y-auto px-6 py-4">
          {error && <p className="text-xs text-red-300">{error}</p>}
          {!info && !error && <p className="text-xs text-slate-500">Loading…</p>}
          {info?.categories.map((c) => (
            <div key={c.key} className="rounded-xl border border-line px-3.5 py-2.5">
              <div className="flex items-center gap-2">
                <span className="text-sm font-semibold text-slate-100">{c.label}</span>
                {c.sensitive && <span className="rounded-full bg-warn/15 px-2 py-0.5 text-[10px] font-semibold text-amber-300">Private</span>}
                {c.required && (
                  <span className="flex items-center gap-1 text-[10px] text-slate-500">
                    <Lock className="h-3 w-3" /> always on
                  </span>
                )}
              </div>
              <p className="text-xs text-slate-300">{c.description}</p>
              <p className="mt-0.5 text-[11px] text-slate-500">Who sees it: {c.who}</p>
            </div>
          ))}
          {info && !grant && !hrApply && info.available.some((c) => !c.required) && (
            <p className="px-1 text-xs text-slate-400">
              Nothing else is read until you share it. Pages that need more, such as skills or wallet, ask first, per character.
            </p>
          )}
          {info?.vetting && (
            <div className="rounded-xl border border-amber-500/30 bg-amber-500/5 px-3.5 py-2.5">
              <span className="text-sm font-semibold text-slate-100">{info.vetting.label}</span>
              <p className="text-xs text-slate-300">{info.vetting.description}</p>
              <p className="mt-0.5 text-[11px] text-slate-500">Who sees it: {info.vetting.who}</p>
            </div>
          )}
        </div>

        <footer className="space-y-3 border-t border-line px-6 py-4">
          <p className="text-xs text-slate-400">
            By continuing, you agree to the{" "}
            <a href="/privacy" target="_blank" rel="noopener" className="text-accent hover:underline">
              privacy policy (version {info?.policy_version ?? "…"})
            </a>
            . Your agreement is recorded with the time and your IP address. You can switch any of these off later on{" "}
            <strong className="text-slate-200">Characters</strong>, per character, and Sovrel stops using it at once.
          </p>
          {info && <input type="hidden" name="policy_version" value={info.policy_version} />}
          {link && <input type="hidden" name="link" value="1" />}
          {hrApply && <input type="hidden" name="hr" value="1" />}
          {grant && (
            <>
              <input type="hidden" name="grant" value={grantKeys} />
              <input type="hidden" name="character" value={grant.characterId} />
            </>
          )}
          <div className="flex justify-end gap-2">
            <button type="button" onClick={onClose} className="rounded-md px-3 py-2 text-xs text-slate-300 hover:text-slate-100">
              Cancel
            </button>
            <button
              type="submit"
              disabled={!info}
              className="inline-flex items-center gap-2 rounded-full bg-white px-5 py-2 text-sm font-bold text-black hover:brightness-95 disabled:opacity-40"
            >
              <LogIn className="h-4 w-4" /> I agree, continue to EVE Online
            </button>
          </div>
        </footer>
      </form>
    </div>
  );
}
