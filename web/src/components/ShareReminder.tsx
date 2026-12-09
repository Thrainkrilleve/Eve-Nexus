// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useState } from "react";
import { Loader2, Share2 } from "lucide-react";
import { useMe, type CharacterInfo } from "../lib/me";
import { apiSend, errorMessage } from "../lib/api";
import {
  Disclosure,
  useDisclosure,
  type AvailableCategory,
  type DisclosureInfo,
  type GrantTarget,
} from "./Disclosure";

/** Requested categories this character hasn't answered: not shared, not declined, not switched off. */
export function unanswered(
  c: CharacterInfo,
  requested: AvailableCategory[],
): AvailableCategory[] {
  if (c.token_status !== "valid" && c.token_status !== "missing_scopes")
    return [];
  return requested.filter(
    (cat) =>
      !c.restricted_categories.includes(cat.key) &&
      !c.declined_categories.includes(cat.key) &&
      !cat.scopes.every((s) => c.granted_scopes.includes(s)),
  );
}

/**
 * The reminder for categories the organisation set to Requested (docs/design/scope-model.md):
 * shown on Home and Characters until the pilot shares or declines each one. No timers, no pop-ups.
 */
export function ShareReminder({
  info: given,
}: {
  info?: DisclosureInfo | null;
}) {
  const { state, reload } = useMe();
  const own = useDisclosure(false, undefined, given !== undefined);
  const info = given ?? own.info;
  const [grant, setGrant] = useState<GrantTarget | null>(null);
  const [busy, setBusy] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  if (state.status !== "ready" || !info) return null;
  const requested = info.available.filter(
    (c) => c.level === "requested" && !c.required,
  );
  const rows = state.me.characters
    .map((c) => ({ c, cats: unanswered(c, requested) }))
    .filter((r) => r.cats.length > 0);
  if (rows.length === 0) return null;
  const org = info.org_name ?? "Your organisation";

  const decline = async (c: CharacterInfo, cats: AvailableCategory[]) => {
    setBusy(c.character_id);
    setError(null);
    try {
      for (const cat of cats)
        await apiSend(
          "POST",
          `/api/v1/characters/${c.character_id}/categories/${cat.key}/decline`,
          { declined: true },
        );
      reload();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(null);
    }
  };

  return (
    <section
      className="rounded-2xl border border-accent/30 bg-accent/5 p-4"
      aria-label="Requested data"
    >
      <h2 className="flex items-center gap-2 text-sm font-semibold text-slate-100">
        <Share2 className="h-4 w-4 text-accent" /> {org} asks you to share
      </h2>
      <p className="mt-1 text-xs text-slate-400">
        Sharing is your choice. Nothing is taken away if you don't: "Not now"
        hides this, and you can still share later from Characters.
      </p>
      <ul className="mt-3 space-y-2">
        {rows.map(({ c, cats }) => (
          <li
            key={c.character_id}
            className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs"
          >
            <span className="font-semibold text-slate-200">
              {c.character_name}
            </span>
            <span className="flex-1 text-slate-400">
              {cats.map((x) => x.label).join(", ")}
            </span>
            <button
              onClick={() =>
                setGrant({
                  characterId: c.character_id,
                  characterName: c.character_name,
                  categories: cats.map((x) => x.key),
                })
              }
              disabled={busy !== null}
              className="rounded-full bg-accent px-3 py-1 font-semibold text-canvas hover:brightness-110 disabled:opacity-50"
            >
              Share
            </button>
            <button
              onClick={() => void decline(c, cats)}
              disabled={busy !== null}
              className="text-slate-400 hover:text-slate-100 disabled:opacity-50"
            >
              {busy === c.character_id ? (
                <Loader2 className="inline h-3.5 w-3.5 animate-spin" />
              ) : (
                "Not now"
              )}
            </button>
          </li>
        ))}
      </ul>
      {error && <p className="mt-2 text-xs text-red-300">{error}</p>}
      {grant && (
        <Disclosure link={false} grant={grant} onClose={() => setGrant(null)} />
      )}
    </section>
  );
}
