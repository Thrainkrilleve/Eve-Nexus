<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Holding corporations

Status: built (December 2026). Code: `crates/core-api/src/org.rs` (holdings routes, leadership
rules), the roll-ups in `leadership.rs`, `corp_wallet.rs` and `structures.rs`, and
`web/src/pages/Home.tsx`. Migration 0037. Operator guide:
[Operations → Holding corporations](../wiki/Operations.md#holding-corporations).

## Goal

Corporations often keep a holding corp outside the alliance for structures, assets or ISK.
Its leaders want its wallet, structures and timers next to their own, without the alliance
seeing into it.

## Decisions (2026-12-08)

- **The corporation adds its own holding corps.** Its CEO, directors or leadership group add
  them, with no admin approval. Every change is written to the audit log. Leading the alliance
  above isn't enough.
- **Only that corporation sees them.** Alliance and coalition pages never include a holding
  corp: their roll-ups, member counts and page lists leave it out, and their leaders can't open
  it. Superadmins can, as they can see everything.
- **No access from being in one.** A holding corp gives no membership, State or group; its
  pilots get access from their main as before.

## Shape

- **A page under the corporation.** A holding corp is an `org_units` corporation row with
  `is_holding = TRUE` and the owning corporation as its parent. A check keeps it a corporation
  with a parent. It can't have holding corps of its own, and a corporation that already has a
  page (a member corp) can't be one.
- **Adding** (`POST /api/v1/org/units/{corp}/holdings`, by EVE corporation ID; names are looked
  up with `GET /api/v1/org/holdings/lookup`). Sovrel reads the corporation's public info (or
  uses what it read in the last hour) and refuses it if it is in a member alliance, already has
  a page, or is another corporation's holding corp. At most 20 per corporation. Removing it
  (`DELETE .../holdings/{id}`) deletes its page, and with it its wallet and structure
  connections and its timers.
- **Leadership.** `led_units` doesn't flow down into holding corps. It adds the holding corps
  of the corporations the account leads directly, and all of them for superadmins. `can_lead`
  for a holding corp only accepts its own leaders and those of its corporation. The holding
  corp's own CEO and directors lead it as any corporation's do.
- **Membership.** `org_base_unit` never returns a holding corp, so no main belongs to one. A
  holding corp's Members page lists the accounts that have a character in it. Characters in a
  holding corp count as inside the organisation in the compliance checks.
- **Roll-ups.** Members, Corp Wallets and Structures include a holding corp only from its own
  corporation's page, and only for viewers who lead it. From the alliance, or for an alliance
  leader looking at the corporation, it is left out.
- **Timers.** Timers from a holding corp's structures and notifications go to the corporation
  that holds it, so its members see them. They never go to the alliance.
- **Audit log:** `org.holding_added`, `org.holding_removed`.

## Not covered yet

- Moving a holding corp to another corporation: remove it and add it again.
- A holding corp that later joins a member alliance stays a holding corp until removed. Its
  pilots still belong where their mains are.
