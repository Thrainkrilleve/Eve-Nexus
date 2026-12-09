<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Doctrines and fittings

Status: **built** (migration 0039). Phase 4, after [fleets](fleets.md) ([roadmap](../ROADMAP.md)).

A doctrine is a named set of ship fits a page flies, for example "Ferox fleet" with a DPS fit,
a logistics fit and a tackle fit.

## Who does what

- **A doctrine belongs to one page**, like a timer or a fleet. Members of that page and of every
  page under it see it and its fits. Pilots holding `ops.doctrines.manage` (*Create and edit
  doctrines*) manage doctrines for their own pages; leaders for the pages they lead and
  everything below.
- **Every pilot** sees, for each fit, which of their characters can fly it and which skills are
  missing (from the *Skills & clones* category; characters that don't share it show as unknown).
- **Leaders** of the page also see who can fly each fit: every character of every member whose
  skills are shared, grouped by main.

## Fits

- **Adding a fit:** paste it in EFT format (EVE's own *Copy to clipboard* from the fitting
  window, and most fitting tools, produce it), or pick one of your own saved fittings in game.
  Reading saved fittings needs the **Fittings** category (`esi-fittings.read_fittings.v1` and
  `esi-fittings.write_fittings.v1`), shared with the usual one EVE sign-in.
- **EFT parsing:** the first line is `[Ship, Fit name]`. Sections separated by blank lines are,
  in order, low, medium and high slots, rigs and subsystems; lines ending in `xN` are drones,
  fighters or cargo. `Module, Charge` loads a charge; `[Empty ... slot]` keeps a slot empty.
  Every name must match an item in EVE's static data; unknown lines are listed and nothing is
  saved.
- **Skills needed:** the ship's and every item's required skills (the SDE's `requiredSkill1..6`),
  keeping the highest level each skill is needed at. A character can fly the fit when each of
  those skills is trained to that level (the active level, so alpha clone limits count).
- **Using a fit:** **Copy EFT** for pasting into EVE's fitting window, or **Save to my fittings**,
  which writes it to one of your characters' saved fittings in game (needs *Fittings*). Loaded
  charges go to cargo there.

## Data

- `doctrines`: page, name, description, who created and last changed it.
- `doctrine_fits`: doctrine, name, role (DPS, Logistics, Tackle, ...), ship, the EFT text, and the
  parsed items (`type_id`, ESI slot flag, quantity) as JSON.
- Creating, changing and deleting doctrines and fits are written to the audit log.

Ship stats for each fit come from the [fit simulator](fit-simulator.md).

## Not in this slice

- Linking a fleet to a doctrine (a fleet names its doctrine as text).
- Skill plans to train toward a fit, and fit comparisons.
- Corporation fittings: ESI has no route for them.
