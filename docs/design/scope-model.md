<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Scope model: ask for each category when it's needed

Status: **agreed**. Slices 1, 2 and 3 built (slice 3: the HR snapshot, see [recruitment](recruitment.md)). Build order step 2
([roadmap](../ROADMAP.md)).

## Why

Today the first sign-in asks CCP for every category the organisation picked on
Admin → Organisation, in one large request. Pilots see a long list before they have used
anything, and the grant is all or nothing at that point. This change asks for a category when
it's needed instead (incremental consent).

## Decisions (agreed 2026-12-08)

1. **First sign-in asks for the minimum:** the *Identity & corporation roles* category
   (`publicData` and corporation roles). Roles decide who leads a page, and they aren't
   sensitive. Nothing else is asked for at sign-in.
2. **Each section asks for its own category.** A section whose category this character hasn't
   granted shows a card that says what it would read and who sees it, with a **Grant** button.
   Grant opens a short disclosure for that one category, then CCP sign-in for that character.
   On Characters a pilot can tick several categories first and grant them in one CCP sign-in
   (`grant=skills,wallet`); a section page with several unshared sections offers the same.
3. **Leadership can request a category.** On Admin → Organisation each category is **Off**,
   **Optional** or **Requested**:
   - *Off:* the section is hidden and Sovrel never asks for it.
   - *Optional:* the pilot can grant it from the section card; nothing reminds them.
   - *Requested:* the pilot also sees a reminder (Home and Characters) until they grant it or
     decline it. Leaders see who granted, declined or hasn't answered.
   There is no *Required* level: a missing category never takes away a State or Group.
4. **HR asks for everything.** Applying through HR (`hr=1`) asks for every category that isn't
   Off, as today. After the application is decided, the pilot may switch categories off again.
5. **Leaders keep the HR snapshot.** When a pilot switches a category off after an HR
   application, leaders keep the data captured up to that moment, labelled with its date and
   "switched off since". Nothing new is fetched. The pilot's own view and every other use stop
   at once, as today.

## How a grant works at CCP

CCP issues one token per character with a fixed scope list. Adding a category means a new
sign-in for that character asking for **the scopes it already has plus the new ones**; CCP
then replaces the token. So:

- The request is `usable scopes ∪ new category`, never the new category alone, or the other
  categories would drop out.
- CCP's page lets the pilot pick any character. If the token that comes back is for a
  different character, Sovrel discards it and says which character to pick. It never links an
  alt by accident from this flow.
- If the pilot unticks scopes on CCP's page, the category stays *not granted*; the card says
  what's missing.
- Declining is a button on the card (and on the reminder). It records a decline for that
  character and category; the card stays, the reminder goes.

## Data and states

- `system_config` key `org.scope_categories` becomes a map of category → `off | optional |
  requested`. A category missing from the map, or an install that never saved anything, is
  `optional`. The old saved list reads as `requested` for each listed category and `optional`
  for the rest: before this change an HR application already asked for those. The required
  identity category is always on.
- A later plain sign-in mustn't narrow what a character shares. If the stored token still has
  more scopes than the new sign-in, Sovrel refreshes it on the spot: if CCP still honours it
  with more scopes, it is kept and the new token is dropped. CCP's documentation doesn't say
  whether an older refresh token survives a narrower authorisation, so this checks instead of
  assuming.
- New table `scope_answers(character_id, category, answer, answered_at)` with `answer` in
  `declined`. A grant isn't stored here: the token's scopes are the truth. Switching a category
  off keeps using `scope_restrictions`.
- Section states (`pilot.rs`): `on`, `off`, `no_token`, `not_granted`, `not_requested` stay;
  `declined` is added. The card shows for `not_granted` and `declined`.
- Members & Compliance gets a column per *Requested* category: granted, declined, no answer,
  switched off.

## HR snapshot

Today switching a category off deletes that category's stored data at once
(`forget_category`), and the privacy policy says so. With the snapshot:

- When a category is switched off and the character has an HR application, the stored rows
  are **frozen** instead of deleted: kept, no longer refreshed, shown only to leaders who can
  see that pilot, labelled "captured on <date>, switched off since <date>".
- Frozen data is deleted when the background-check report retention ends, or when the account or character is deleted.
- Without an HR application, switching off deletes at once, as today.
- **This needs an HR application record.** Sovrel has the `hr=1` sign-in but no application
  table yet (the HR queue is Phase 3). The snapshot is built with a minimal record: who applied,
  when, decided when. The HR queue builds on it later.
- The privacy policy and consent text change, so `CONSENT_POLICY_VERSION` goes up and pilots
  re-confirm.

## Not changing

- The OIDC provider: outside apps never get ESI scopes from signing in. Lending ESI access
  tokens to apps through the read API is a separate, later change (decided 2026-12-08, see
  the [roadmap](../ROADMAP.md)): the scopes the app declares (an admin may adjust them), of
  categories the pilot shares, after the pilot agreed to that app.
- The corporation wallet scope: still asked for from the corp wallet page by its leader.
- The structure-names scope: still part of *Skills & clones*, with its existing hint.

## Build slices

1. **Per-section grant:** org setting as a map (read the old list) with the level picker on
   Admin → Organisation, sign-in asks for the identity category only, section card with Share
   (union of scopes, wrong-character check), Not now, and keeping a wider stored token.
2. **Requested categories:** reminder on Home and Characters, the Members & Compliance column.
3. **HR record and snapshot:** minimal application record, freeze instead of delete, leader
   label, retention purge, privacy policy and consent text, `CONSENT_POLICY_VERSION` bump.

Each slice is its own PR. 1 and 2 need no database change beyond `scope_answers`; 3 adds the
application table and a `frozen_at` marker on the stored rows.

## Settled details (2026-12-08)

- **Reminder:** always visible on Home and Characters while a *Requested* category has no
  answer. It goes when the pilot grants or declines; there are no timers or pop-ups.
- **Decline:** stands until the pilot changes it. The reminder stops for good; the section
  card stays, so the pilot can still grant later. Leaders see "declined" and the date.
- **HR snapshot retention:** the same retention as background-check reports, so the privacy
  policy has one number to explain.
