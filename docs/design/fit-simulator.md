<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Fit simulator

Status: **built** (migration 0041). Follows [doctrines and fittings](doctrines.md).

A doctrine fit shows its ship stats: damage, tank, capacitor, speed, targeting and fitting use.
Stats are worked out for "all skills V" and for each of the viewer's own characters, with their
real skills, so a pilot sees what the fit does when they fly it.

## Engine

EVE's ship stats come from its dogma system: every item has attributes, and effects change the
attributes of the ship, its modules and charges. Some effects are not in CCP's static data at
all; the game client hard-codes them. A fitting tool needs an engine plus hand-made patches
for those effects. Writing both ourselves is a project of its own, so we use an existing one.

| Engine | Language | Licence (read from its LICENSE file and crate metadata) | Notes |
| --- | --- | --- | --- |
| **EVEShip.fit `dogma-engine`** (`esf-dogma-engine`, `esf-data`, `esf-format` on crates.io) | Rust, stable | MIT | Maintained (release 15.2.1, December 2026). Same results in Rust and WebAssembly. Reads EFT. Works out the derived stats (DPS, EHP, align time, cap stability) itself. |
| `reefast`, now named `refine` (DarkFenX) | Rust, nightly only | AGPL-3.0-or-later | Not on crates.io; the HTTP interface is the main one and is not documented yet. |
| osmium-org `libdogma` | C | AGPL-3.0 (`COPYING`) | Archived in 2017; its data is years out of date. |
| Pyfa `eos` | Python | LGPL-3.0 | Would need a Python service next to the Rust server. |

All four licences are compatible with Sovrel's AGPL-3.0-only (MIT and LGPL code can be
combined into it; "or later" code can be used under version 3). **We use EVEShip.fit's
engine:** it builds on stable Rust, is published as ordinary crates, is kept up to date, and
already returns the stats a fit panel shows. Its MIT notice goes in `NOTICE`.

**It runs in `core-api`, not in the browser.** Skills stay on the server, as they do for the
existing "can fly it" check: the browser only ever receives the stats of the viewer's own
characters. A browser build would also need the engine's data file (10 MB) downloaded by every
pilot. One calculation takes a few milliseconds.

## Data

The engine does not read CCP's SDE directly. It reads `sde.dat`, a compact file that
EVEShip.fit builds from the SDE with its patches applied (the [sde-patched](https://github.com/EVEShipFit/sde-patched)
project, MIT for its own code and data; the EVE data in it falls under CCP's developer licence,
like the SDE we already import). It is published as the npm package `@eveshipfit/sde`.

Importing the SDE's `dogmaAttributes`, `dogmaEffects` and full `typeDogma` tables into Postgres
would not help: the engine cannot read them, and they lack the patched effects and the derived
stats. So instead:

- **The SDE sync also fetches `sde.dat`.** Every 6 hours, next to the SDE check, the server reads
  the npm registry entry for `@eveshipfit/sde`, picks the newest version whose major version the
  engine crate reads (pinned in code, today 14), and downloads it when it is newer than ours.
  The tarball is checked against the registry's `sha512` integrity value, `package/dist/sde.dat`
  is taken out, and it must load in the engine before it is stored.
- **Migration 0041** adds `sde_dogma_file`: one row with the package version, the file's SHA-256,
  the file itself (`bytea`), and when it was fetched. A failed download or a file that does
  not load changes nothing; the old file stays in use.
- **`core-api` keeps the loaded file in memory** and loads it again when the stored version
  changes. Until the first download finishes, the stats section says the simulator is still
  getting its data.

No pilot data leaves the server: the download is a plain GET of a public package.

## What is simulated

- **The fit:** the stored EFT text, read by the engine's EFT importer, so a charge stays in the
  module it is loaded in and `/OFFLINE` modules stay offline. Modules run the way EVE would put
  them (weapons, propulsion and hardeners active). No fleet boosts, no implants, no boosters,
  an even damage profile (25% of each type), high-security space.
- **Skill profiles:**
  - *All skills V*: every published skill at level 5.
  - *Each of the viewer's characters* that shares *Skills & clones*: their active skill levels
    from `character_skills` (so alpha clone limits count). Characters that don't share skills
    are listed without stats.
- **Fitting rules:** the engine also reports what EVE would not let you fit or run with those
  skills, such as CPU or powergrid over the limit. These show as warnings under the stats.

## Stats shown

| Group | Stats |
| --- | --- |
| Damage | DPS (turrets, launchers and drones), volley |
| Tank | EHP total and per layer (shield, armour, hull); resistances per layer (EM, thermal, kinetic, explosive) |
| Capacitor | Capacity; stable at N% or lasts m:ss with everything running |
| Navigation | Top speed, align time, signature radius |
| Targeting | Lock range, scan resolution, max locked targets, lock time against a frigate (35 m), cruiser (125 m) and battleship (400 m) signature |
| Fitting | CPU, powergrid and calibration used of available |

Lock time is EVE's formula, `40000 / (scan resolution × asinh(signature)²)` seconds.

## API and UI

- `GET /api/v1/doctrines/fits/{fit}/stats`: same access as the fit itself (members of the
  doctrine's page and pages under it; 404 for anyone else). Returns the data version and one
  entry per profile: *All skills V* first, then the viewer's characters. Read-only, not audited.
- The fit panel gets a **Ship stats** section under the EFT text, loaded after the rest of the
  panel. A picker chooses the profile (*All skills V* by default); the stats show in a compact
  grid, with fitting warnings below in amber.

## Tests

- Known-value tests, checked against numbers worked out by hand from the items' base
  attributes and the published skill bonuses: a bare Rifter untrained and at all skills V
  (speed, HP and EHP, CPU, powergrid, capacitor, recharge, lock range, align time), a Rifter
  with three 200mm AutoCannon IIs (volley and DPS, with only the hull skill and at all V), a
  Vexor with five Hammerhead IIs (drone DPS), a Caracal with a shield extender, and a fit
  that breaks slot, powergrid and one-per-ship rules. They need `sde.dat`, so they run when
  `SOVREL_ESF_SDE` points at a copy; `scripts/fetch_esf_sde.py` fetches one, and CI runs it.
- Without the data file: lock time, picking the npm version, the integrity check, and taking
  the file out of the tarball.
- The route guard registry in `routes.rs`, clippy with `-D warnings`, `tsc` and the web build.

## Not in this slice

- Implants and boosters from the character's active clone.
- Choosing module states, damage profiles, fleet boosts or a target to apply damage to.
- Stats in the "Who can fly it" list for leaders, and comparing fits side by side.
