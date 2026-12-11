<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Buyback

Status: **built** (migration 0041). Phase 4, the last piece ([roadmap](../ROADMAP.md)).

A corporation or alliance buys items from its pilots at a share of the Jita price. ESI can't
create contracts or move ISK, so the pilot makes the contract in game and Sovrel checks it.

## Programs

- **One program per page.** Members or leaders of the page holding `ops.buyback.manage`
  (*Run buyback programs*) set it up. Leading the page alone isn't enough (decided
  2026-12-11): starting a buyback is a deliberate grant.
- **Where managers work:** Management → Buyback Programs lists their programs and starts new
  ones; each program has its own page with its numbers (`GET /buyback/programs/{id}`: ISK bought
  in 30 days and all time, open quotes and their ISK, problems, sellers, ISK per day, top items
  and sellers), its quotes and its settings. Operations → Buyback is for selling.
- **Settings:**
  - the **buyback character** pilots contract to. It must be one of the manager's own
    characters, sharing *Contracts* (`esi-contracts.read_character_contracts.v1`, an existing
    category);
  - where to contract: free text, with a search (`GET /buyback/places`) of stations and the
    structures the buyback character can dock at, through ESI search
    (`esi-search.search_structures.v1`, the *Find stations and structures* category, optional and
    asked only when a manager shares it; structure names ride along with it);
  - the share of the Jita buy price paid (default 90%);
  - how long a quote holds (default 24 hours, up to 7 days);
  - whether it is taking quotes.
- **Who can sell:** members of the page and of every page under it see the program and can sell.

## Quotes

- **Pasting:** the pilot pastes items, either EVE's inventory copy (*Ctrl+C* on selected items)
  or lines like `Tritanium x 1000`. Names are matched against EVE's static data, and lines with
  the same item are added up.
- **Pricing:**
  - Each item is priced at the program's share of the **best buy order in Jita 4-4**, read
    from ESI (`/markets/10000002/orders`).
  - Prices are kept an hour. Missing ones are read eight at a time (every page of orders), and
    a quote waits at most 40 seconds for them: items still waiting are listed, and pricing
    again finishes them.
  - Items nobody buys in Jita can't be priced, and must be left out.
  - The total is rounded down to whole ISK.
- **Accepting:**
  - Accepting keeps the quote and gives a code (`BB-` and 8 letters/digits).
  - The pilot makes an item exchange contract to the buyback character, asking exactly the
    total, with the code in its description.
  - An open quote can be cancelled.

## Matching

Every 5 minutes (`ops.buyback.sweep`), or on **Check contracts now**, Sovrel reads the buyback
character's contracts. For each open quote it looks for a contract that:

- is an item exchange to the buyback character;
- comes from one of the pilot's characters;
- was made after the quote;
- has the code in its description.

The contract's items are read and compared with the quote. The quote becomes:

- **matched:** the price, every item and quantity are right, it asks for nothing in return, and
  it was made before the quote expired;
- **problem**, with the reasons: a wrong price, missing or extra items, items asked in return,
  or made late.

A contract whose items can't be read is skipped and named in the program's error; the other
quotes are still checked, and the next sweep tries it again.

The contract's status (outstanding, finished, …) is kept up to date. Open quotes with no contract
expire; expired quotes are still looked for for 7 days, so a late contract is flagged.

## Data and audit

- `buyback_programs`, `buyback_quotes` (items and prices as quoted), `market_hub_prices`.
- Saving and deleting programs, quotes, cancels and manual checks are written to the audit log.

## Not in this slice

- Contracts to a corporation (would need a corporation contracts connection like corp wallets).
- Other hubs, per-item rates, refining ore at reprocessed value, blocked item lists.
- Discord notices for matched contracts and problems.
