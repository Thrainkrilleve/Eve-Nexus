<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Fleets and PAPs

Status: **built** (migration 0038). Phase 4, after [structures](structures.md) and the
[timer board](timers.md) ([roadmap](../ROADMAP.md)).

A PAP (pilot activity point) records that a character was in a fleet. Fleet commanders create a
fleet in Sovrel and record who was there. Leaders see participation per pilot and per
corporation.

## Who does what

- **A fleet belongs to one page** (corporation, alliance or coalition), like a timer. Members of
  that page and of every page under it see the fleet in the list: name, type, doctrine, FC,
  when, and whether they have a PAP. Leaders of the page or of a page above it also see who was
  there.
- **Who creates a fleet:** pilots holding `ops.fleets.manage` (*Create fleets and record PAPs*),
  for their own pages; leaders, for the pages they lead and everything below. The person who
  created a fleet manages it: edits it, ends it, opens a PAP link, tracks it with EVE, removes
  a PAP. Leaders of its page can do the same, and delete it.
- **A pilot** sees their own PAPs on the same page (**My PAPs**).

## Recording PAPs

Two ways, usable together. A character has at most one PAP per fleet; whichever way records it
first is kept.

1. **Tracking with EVE.** The FC picks one of their characters. That character needs the
   **Fleet command** category (`esi-fleets.read_fleet.v1`), shared with the usual one EVE
   sign-in from the fleet page. While tracking is on, Sovrel reads the character's fleet every 5
   minutes and records everyone in it, with their ship and system. EVE only lists a fleet's
   members to its boss, so the character must be the fleet boss in game. Tracking stops when the
   fleet is ended, when the FC switches it off, or after 12 hours. **Record now** reads at once.
   Problems (not in a fleet, not the boss, the EVE login stopped working) show on the fleet.
2. **A PAP link.** The FC opens a link for 15 minutes to 4 hours (60 by default) and pastes it
   in fleet chat. A pilot who can see the fleet opens it, signed in to Sovrel, ticks which of
   their characters were there, and confirms. Nothing checks that they really were: the FC can
   remove a PAP. Only a hash of the link is stored; the FC can close it early or open a new one.

Characters in an EVE fleet that aren't registered in Sovrel get a PAP too, by character ID.
They count once someone registers that character, and the fleet page lists them as
"not registered", which is useful for recruitment and compliance.

## Statistics

**Operations → Fleets → Statistics**, for leaders, per page they lead, over 30, 90 or 365 days:

- totals: fleets, PAPs, pilots with at least one PAP;
- per pilot (account: main plus alts): PAPs, fleets attended, last PAP;
- per corporation: registered mains, mains with a PAP, PAPs, PAPs per registered main;
- per fleet type.

Fleets counted are those posted for the page or any page under it. The CSV export is written to
the audit log, like the Members export.

## Data

- `fleets`: page, name, type (`cta`, `stratop`, `roam`, `home_defense`, `mining`, `training`,
  `other`), doctrine (free text until Doctrines exists), FC character, created by, start, end,
  tracking state and its last error, the PAP link's hash and expiry.
- `fleet_paps`: fleet, character, ship and system (when EVE told us), how it was recorded
  (`esi`, `link`, `manual`), when, and who recorded it.
- PAPs and fleets are kept **one year**, then deleted. Creating, ending, deleting a fleet,
  opening a link, removing a PAP and exporting statistics are written to the audit log.

## Not in this slice

- Discord fleet pings (the timer board's webhook covers announcements for now).
- Doctrine links: a fleet names its doctrine as text; Doctrines comes next.
- Adding a PAP by hand for a pilot who missed both ways.
