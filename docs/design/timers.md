<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Timer board

Status: built (December 2026), the second Phase 4 module. Code: `crates/core-api/src/timers.rs`,
`web/src/pages/Timers.tsx`, migration 0035. Operator guide:
[Operations → Timer board](../wiki/Operations.md#timer-board).

## Goal

One board of structure and sovereignty timers across the coalition: our own reinforced
structures, and the enemy timers FCs plan around. Each pilot sees the timers meant for their
corporation, alliance and coalition, and a Discord channel gets a reminder an hour before each
one comes out.

## Decisions (2026-12-08)

- **Each timer has a reach.** It is posted for one page (coalition, alliance or corporation).
  Members of that page and of every page under it see it; so do leaders of it or of a page
  above it. A corporation-only timer stays inside the corporation.
- **Who posts.** Pilots holding `ops.timers.manage` (given through a group or State) post for
  their own corporation, alliance or coalition. Leaders post for the pages they lead and
  everything under them. The same rule edits and deletes; moving a timer needs it on both
  pages.
- **Discord reminders ship with the board.** One webhook per page, set by that page's leaders.

## Shape

- **Timers** (`timers`). Kind (armor, hull, anchoring, unanchoring, sovereignty, moon
  extraction, other), whose structure (ours to defend, theirs to attack, third party), solar
  system (from the SDE), structure type and name, owner, notes and the time it comes out. Times
  are EVE time. A timer can be at most 30 days ahead; past timers stay on the board for 48 hours
  and are deleted after 30 days.
- **Our structures.** The sweep (`ops.timers.sweep`, standard priority, every 5 minutes) reads
  `corp_structures` (see [Structures](structures.md)): a structure that is armor or hull
  reinforced, anchoring or unanchoring gets a timer, posted for the owning corporation's alliance
  page (or the corporation page if it isn't under one). When the structure is repaired or the
  timer changes, the old one still ahead is removed. These timers can be moved to another page
  and given notes, not deleted: they follow the game.
- **Reminders.** When a timer is under an hour away it is claimed and posted once to the webhook
  of its own page. A page's channel never gets a timer posted for a narrower page, so a
  corporation-only timer can't reach an alliance channel. Timers with no webhook on their page
  are marked handled. A failed post is recorded on the timer and not retried. Changing a
  timer's time gives it a new reminder.
- **Webhooks** (`timer_webhooks`) are sealed with the token vault, the associated data naming
  the page, and re-sealed on use when the vault key has moved on, like the structure alert
  webhooks. Mentions are off and every player-written field is escaped.
- **Audit log:** `timers.created`, `timers.updated`, `timers.deleted`, `timers.webhook_set`,
  `timers.webhook_removed`.

## Not covered yet

- Timers read from notifications alone (skyhooks, sovereignty hubs, customs offices, control
  towers): they aren't in the structure list. Add them by hand for now.
- Pings (`@here`, role mentions) and several reminders per timer.
- Holding corporations (see the roadmap): their structures will be corporation-only by default.
- Fleets: a timer will be the natural place to attach a fleet once fleets and PAPs are built.
