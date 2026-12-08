<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Timer board

Status: built (December 2026), the second Phase 4 module. Code: `crates/core-api/src/timers.rs`,
`web/src/pages/Timers.tsx`, migrations 0035 and 0036 (part 2: new-timer posts, reminder
steps, pings, notification timers). Operator guide:
[Operations → Timer board](../wiki/Operations.md#timer-board).

## Goal

One board of structure and sovereignty timers across the coalition: our own reinforced
structures, and the enemy timers FCs plan around. Each pilot sees the timers meant for their
corporation, alliance and coalition, and a Discord channel gets each new timer and reminders
before it comes out.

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

- **Timers** (`timers`). Kind (armor, hull, reinforced, anchoring, unanchoring, sovereignty,
  moon extraction, other), whose structure (ours to defend, theirs to attack, third party), solar
  system (from the SDE), structure type and name, owner, notes and the time it comes out. Times
  are EVE time. A timer can be at most 30 days ahead; past timers stay on the board for 48 hours
  and are deleted after 30 days.
- **Our structures.** The sweep (`ops.timers.sweep`, standard priority, every 5 minutes) reads
  `corp_structures` (see [Structures](structures.md)): a structure that is armor or hull
  reinforced, anchoring or unanchoring gets a timer, posted for the owning corporation's alliance
  page (or the corporation page if it isn't under one). When the structure is repaired or the
  timer changes, the old one still ahead is removed. These timers can be moved to another page
  and given notes, not deleted: they follow the game.
- **Notification timers.** Skyhooks, sovereignty hubs, customs offices and mercenary dens aren't
  in the structure list. The same sweep reads their reinforcement notifications from
  `structure_events` (`SkyhookLostShields`, `SovStructureReinforced`, `OrbitalReinforced`,
  `MercenaryDenReinforced`) and adds one timer per notification, for the same page as above.
  Like structure timers they can be moved and given notes, not deleted. Customs offices give
  their exit time as `reinforceExitTime`, read as a Windows file time.
- **Discord posts.** Each timer goes only to the webhook of its own page. A page's channel
  never gets a timer posted for a narrower page, so a corporation-only timer can't reach an
  alliance channel. Per webhook, leaders choose:
  - **New timers** (on by default): posted once as they're added. Only timers added in the
    last hour, and after the webhook was set, so a new webhook or an outage doesn't replay the
    board. Adding or editing a timer runs the sweep straight away; so does a structure read
    that found something.
  - **Reminder steps** (`remind_minutes`, default an hour): any of 24 h, 6 h, 3 h, 1 h, 30, 15
    and 5 minutes before. Each step is sent once (`reminded_steps`); when several are due at
    once, only the nearest is posted and the rest are marked. A new-timer post counts for the
    steps already due. Setting a webhook or changing the steps marks the steps already behind
    each timer, so nothing floods the channel.
  - **Ping**: none, `@here`, `@everyone` or one role, picked from the server's roles when the
    Discord bot is set up (`GET /timers/discord-roles`, leaders only) or typed as an ID, on reminders, and on new-timer posts
    too if chosen. `allowed_mentions` allows only that ping.

  Each timer is claimed before posting, so two workers never post it twice. A failed post is
  recorded on the timer and not retried. Changing a timer's time clears its steps.
- **Webhooks** (`timer_webhooks`) are sealed with the token vault, the associated data naming
  the page, and re-sealed on use when the vault key has moved on, like the structure alert
  webhooks. Mentions are off and every player-written field is escaped.
- **Audit log:** `timers.created`, `timers.updated`, `timers.deleted`, `timers.webhook_set`,
  `timers.webhook_settings`, `timers.webhook_removed`.

## Not covered yet

- Control towers (POS): their notifications aren't read yet. Add them by hand.
- Moon extraction timers from the mining observer API.
- Holding corporations (see the roadmap): their structures will be corporation-only by default.
- Fleets: a timer will be the natural place to attach a fleet once fleets and PAPs are built.
