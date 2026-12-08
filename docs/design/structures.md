<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Structures

Status: built (December 2026), the first Phase 4 module. Code: `crates/core-api/src/structures.rs`,
`web/src/pages/Structures.tsx`, migration 0034. Operator guide:
[Operations → Structures](../wiki/Operations.md#structures).

## Goal

Leaders see their corporations' Upwell structures (fuel, state, timers, services) in one
place, and hear about attacks and low fuel in Discord without anyone watching the game. The
[timer board](timers.md) builds on the timers stored here.

## Shape

It follows Corp Wallets (`corp_wallet.rs`) on purpose: same connect flow, same viewers, same
disconnect rule.

- **Source.** One character per corporation (`structure_sources`). A leader of the corporation
  page, or of a page above it, connects it through the EVE sign-in with the feature's scopes
  added (`structures::SCOPES`). The callback checks leadership, that the character is in the
  corporation, that CCP granted `esi-corporations.read_structures.v1`, and that the character
  holds Station Manager or Director (from the synced corporation roles), or is the CEO. Later
  sign-ins on that account keep asking for the scopes, so they aren't lost. This is "scopes
  follow features": the feature declares what it needs and the connect asks for it; no admin
  picks scopes by hand.
- **Viewers.** Leaders of the unit or a unit above it (`org::can_lead`); 404 for everyone else.
  Registered in `routes.rs` so the guard test covers every route.
- **Reading.** One sweep (`esi.structures.sweep`, standard priority, queued every 5 minutes):
  structures when an hour has passed (EVE's cache), notifications when 10 minutes have passed.
  A structure missing from a read is gone and its row is deleted.
- **Notifications.** Only the kinds in `structures::KINDS` are stored, with a few fields read
  from the YAML text by pattern (structure, system, type, timer end, attacker corporation and
  alliance, hit points). No YAML parser: the wanted fields are flat, and an unknown layout just
  leaves them empty. Kept 90 days.
- **Alerts.** A Discord webhook per corporation, sealed with the token vault (associated data
  names the corporation) and re-sealed on use when the vault key has moved on. New
  notifications are posted once; a failed post isn't retried, because a late attack alert does
  more harm than good. Fuel warnings at 168, 72 and 24 hours, once each until a refuel moves
  the expiry past 168 hours again. Nothing older than 6 hours is sent, so connecting or adding
  a webhook doesn't replay history. Mentions are off and player text is escaped.

## Privacy

`esi-characters.read_notifications.v1` is also the Notifications category's scope. Granting it
for the connect makes the pilot sync read that character's notifications too, exactly as if the
pilot had shared the category. The connect screen says this. A pilot who switches the category
off removes the scope from what Sovrel may use, and the corporation card then says attacks
aren't seen. Structure events are stored per corporation, not per character.

## Not covered

- Skyhooks, sovereignty hubs and Mercenary Dens aren't in EVE's corporation structure list; they
  show only through their notifications.
- Starbases (control towers) and customs offices have their own ESI lists; only their
  notifications are handled.
- Alert routing per kind or per channel, and pings: one webhook per corporation for now.
- A shared timer board across corporations and alliances: built, see [Timer board](timers.md).
