<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Ship replacement (SRP)

Status: **built** (migration 0040). Phase 4, after [doctrines](doctrines.md) ([roadmap](../ROADMAP.md)).

## Claims

- **What can be claimed:** a loss of one of your own characters from the last 30 days, one claim
  per killmail.
- **Where losses come from:**
  - the losses Sovrel already reads (the *Kills* category), listed on **My SRP**;
  - or a pasted killmail link. An ESI link (in game: *Copy External Kill Link*) carries the hash,
    so Sovrel can read any loss. A zKillboard link only works for losses Sovrel has already read.
- **Who pays:**
  - when the pilot links a fleet, the claim goes to that fleet's page, and Sovrel suggests the
    fleet the character has a PAP in around the time of the loss;
  - otherwise the pilot picks a corporation, alliance or coalition they are in.
- **Withdrawing:** a pending claim can be withdrawn, and the loss can then be claimed again.

## Decisions

- **Approvers** are the leaders of the claim's page or above, and members of it holding
  `ops.srp.approve`. Nobody decides their own claim or marks it paid (superadmins excepted).
- **Approve:** with a payout in ISK. The killmail's value (CCP's average prices) is suggested,
  and the payout is capped at 100 billion to catch typos.
- **Reject:** with a reason, which the pilot sees.
- **Changing a decision:** an approved or rejected claim can be changed until it is paid.
- **Paying:** ESI can't send ISK, so approvers pay in game and then mark claims paid, one at a
  time or in a batch. The CSV export of approved claims is the payment list.
- **Totals:** the queue shows what's waiting, what's approved and not paid, and what was paid
  in the last 30 days.
- **Audit:** claims, withdrawals, decisions, payments and exports are written to the audit log.

## Not in this slice

- Payout rules per ship or doctrine fit (fixed amounts, percentages).
- Matching payments against the corporation wallet journal.
- Discord notices for new claims and decisions.
