<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Fit simulator

Status: **built** (migration 0042). Follows [doctrines and fittings](doctrines.md).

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
- **Migration 0042** adds `sde_dogma_file`: one row with the package version, the file's SHA-256,
  the file itself (`bytea`), and when it was fetched. A failed download or a file that does
  not load changes nothing; the old file stays in use.
- **`core-api` keeps the loaded file in memory** and loads it again when the stored version
  changes. Until the first download finishes, the stats section says the simulator is still
  getting its data.

No pilot data leaves the server: the download is a plain GET of a public package.

## What is simulated

- **The fit:** the stored EFT text, read by the engine's EFT importer, so a charge stays in the
  module it is loaded in and `/OFFLINE` modules stay offline. It is then set up the way EVE sets
  up an imported fit:
  - Drones or fighters listed in a section with cargo go to their bay. EFT reads a section with
    anything but drones in it as cargo, and fits read from the game used to put drones, ammo and
    the rest of the hold in one section (they now get a section each).
  - A module that takes charges and has none loads the charge the cargo holds most of, or, for
    a weapon, its most damaging Tech I charge. Scripts are only loaded from the cargo.
  - Modules run where they can (weapons, propulsion, hardeners, Bastion and other siege
    modules); of a group with a limit, like two propulsion modules, the first one runs.
  - Drones launch, the most damaging first, up to what the ship's bandwidth and *Drones V*
    allow. Fighters launch a full squadron per tube, as far as the tubes for their class
    allow.
  No fleet boosts, an even damage profile (25% of each type), high-security space.
- **Implants and boosters:** every published implant and booster in the data file, by slot:
  implants by their `implantness` (slots 1 to 10, plus the odd cosmetic slot), boosters by
  their `boosterness`, which takes in cerebral accelerators and the other consumables a pilot
  can take (category 20 holds nothing else). Set bonuses, like the Nirvana set,
  come from the data and work as in EVE. Each character starts with the implants of its active
  clone, as the *Skills & clones* sync stored them; *All skills V* starts with none. Boosters
  run without their side effects.
- **Changing it:** the fit page lists every module and drone stack. Each module can be set
  offline, online, active or overheated (as far as it can go), each weapon or other
  charge-taking module can load any charge it takes, and each drone stack can have any number
  of its drones in space, each fighter stack any number of squadrons (full ones first, then
  what is left). Each profile's implant and booster slots can be set to anything that goes in
  that slot, or emptied. Every change is sent back and the stats are worked out again for all
  profiles. Changes are not saved: they last until the page is left or *Reset* is pressed.
- **Skill profiles:**
  - *All skills V*: every published skill at level 5.
  - *Each of the viewer's characters* that shares *Skills & clones*: their active skill levels
    from `character_skills` (so alpha clone limits count). Characters that don't share skills
    are listed without stats.
- **Fitting rules:** the engine also reports what EVE would not let you fit or run with those
  skills, such as CPU or powergrid over the limit. These show as warnings under the stats.
  The cargo hold's volume is not checked: a fit's cargo list is a suggestion, and one copied
  from EVE can list more than the hold takes (a Caiman's listed 3,726 m³ for its 2,750 m³).

## Stats shown

| Group | Stats |
| --- | --- |
| Damage | DPS (turrets, launchers, smartbombs, drones and fighters), volley; drones in space of how many can be controlled; drone bandwidth used; squadrons in space of the ship's tubes; fighter bay used by the fighters left in it (EVE doesn't count squadrons in space against the bay) |
| Tank | EHP total; per layer (shield, armour, hull) its HP, EHP and resistances (EM, thermal, kinetic, explosive); shield boost, armour repair, hull repair and passive shield recharge (at its peak) in HP/s and EHP/s |
| Capacitor | Capacity; stable at N% or lasts m:ss with the modules as set |
| Navigation | Top speed, align time, signature radius |
| Targeting | Lock range, scan resolution, max locked targets (what the skills allow, and the ship's limit EVE's fitting window shows when that is more), lock time against a frigate (35 m), cruiser (125 m) and battleship (400 m) signature |
| Fitting | CPU, powergrid and calibration used of available |

Lock time is EVE's formula, `40000 / (scan resolution × asinh(signature)²)` seconds.

Scan resolution is shown without its fraction, as EVE's fitting window shows it (93.75 mm reads
93 mm).

### Comparing with EVE's fitting window

EVE shows the stats of the character flying the ship, with their implants, boosters and any
fleet boosts, so its numbers match Sovrel's for the same skills, implants and boosters.
A sieged Caiman checked against EVE (test below) shows the usual causes of a difference:

- **Skills.** Four skills at IV account for the align time (one of Advanced Spaceship Command,
  Capital Ships or Evasive Maneuvering, each 5% a level: 271.0 s against 254.0 s), fighter bay
  (Fighter Hangar Management: 48,000 against 50,000 m³), fighter damage (Fighters: 0.96 of all
  V) and shield resists (Caldari Dreadnought: about one point lower each). Compare against the pilot's own profile, not *All skills V*.
- **Implants and boosters.** The Caiman's pilot has Mid-grade Nirvana Alpha to Epsilon and
  the 'Squire' EG-603: with them the simulator gives EVE's shield HP (417,620), powergrid
  (814,343.8) and EHP (1,832,079). A character's own profile starts with its active clone's
  implants, so it matches without changes; boosters have to be set by hand.
- **Fleet boosts,** which Sovrel doesn't simulate.
- **Still open: launcher damage.** With the fit copied from EVE, the right skills and
  implants, everything above matches, fighters included (2,560.2), but EVE shows 7,859.6 DPS
  for the three XL torpedo launchers and the engine 7,506.9 (4.7% less). The engine's number
  is what the items' attributes give by hand (14.09 s between launches, 35,269 damage a
  torpedo); no other charge, skill, implant or booster in the data comes to EVE's. EVE's
  rate of fire and torpedo damage for the fitted launcher (*Show Info*) would show which
  side the gap is on.
- **The CPU line.** EVE's fitting window shows CPU left over as well as used; 98.5 is what is
  left of 1,325 when 1,226.5 is used.

## API and UI

- `GET /api/v1/doctrines/fits/{fit}/stats`: same access as the fit itself (members of the
  doctrine's page and pages under it; 404 for anyone else). Returns the data version, the fit's
  modules and drone stacks as set up (`items`: name, slot, state, highest state, charge and the
  charges it can load, drones in space), and one entry per profile: *All skills V* first, then
  the viewer's characters, each with the implants and boosters it flies with (`augments`).
  Read-only, not audited.
- `GET /api/v1/doctrines/augments`: every implant and booster in the data file, by slot
  (`implants`, `boosters`: slot and choices). Game data only, the same for anyone signed in.
- `POST /api/v1/doctrines/fits/{fit}/stats`, body `{"items": [{"state", "charge",
  "launched"}], "augments": [{"character_id", "types"}]}`, one item entry per item of the GET
  answer in the same order, and implants and boosters for any profile (`character_id` null for
  *All skills V*) to fly with instead of its own: the same answer for the fit as set. Of
  `types`, anything that isn't an implant or booster is dropped, and of two for one slot the
  later stays. A state above what a module can reach is lowered to it, a charge it can't
  load unloads it, and a drone count is held to the stack. Nothing is stored. Skills stay on
  the server: the page sends only the modules' settings.
- The fit panel gets a **Ship stats** section under the EFT text, loaded after the rest of the
  panel. A picker chooses the profile (*All skills V* by default). Below it, *Modules, ammo and
  drones* lists the fit by rack, with Off / On / Run / Heat buttons, an ammo picker per
  charge-taking module and an "in space" count per drone stack, and *Reset* to go back to the
  fit as set up. Under it, *Implants* and *Boosters and consumables* show a picker per slot
  for the profile chosen. The stats show in a compact grid, with fitting warnings below in amber.

## Tests

- Known-value tests, checked against numbers worked out by hand from the items' base
  attributes and the published skill bonuses: a bare Rifter untrained and at all skills V
  (speed, HP and EHP, CPU, powergrid, capacitor, recharge, lock range, align time), a Rifter
  with three 200mm AutoCannon IIs (volley and DPS, with only the hull skill and at all V), a
  Vexor with five Hammerhead IIs (drone DPS), a Caracal with a shield extender, a fit
  that breaks slot, powergrid and one-per-ship rules, and a Kronos as a fit read from the game
  comes in (guns without ammo, drones listed with the cargo): ammo loaded from the cargo, drones
  launched, layer HP as EVE shows it (9,125 / 10,625 / 11,125 at all V), and settings that
  turn Bastion off, unload the guns, recall the drones and are held to what each item can do.
  A sieged Caiman as copied from EVE (XL torpedoes, shield tank, light fighters) checked against
  EVE's fitting window,
  at all skills V and with the four skills the in-game pilot has at IV (align, fighter bay,
  fighter damage, shield resists), then with the pilot's implants (shield HP, powergrid, EHP);
  and how implants and boosters are listed and checked.
  A Kronos and a Thanatos as stored from live doctrines are checked against EVE's fitting
  window: the Thanatos launches two squadrons of each fighter into its four tubes, and its
  fighter bay reads 76,000 m³ as in EVE. They need `sde.dat`, so they run when
  `SOVREL_ESF_SDE` points at a copy; `scripts/fetch_esf_sde.py` fetches one, and CI runs it.
- Without the data file: lock time, picking the npm version, the integrity check, and taking
  the file out of the tarball.
- The route guard registry in `routes.rs`, clippy with `-D warnings`, `tsc` and the web build.

## Not in this slice

- Booster side effects.
- Damage profiles, fleet boosts, a target to apply damage to, and reload time.
- Saving a set of module states, ammo and drones with the fit.
- Stats in the "Who can fly it" list for leaders, and comparing fits side by side.
