<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Smart groups

Status: **agreed** (2026-12-10). Steps 1 and 2 built; tested on a real AA 5.6 export.

Groups whose membership follows rules, like Alliance Auth's *Secure Groups*. Needed so groups
imported from AA keep working: on the live AA, *Authed* (every character fully shared) and
*oblivion* (an alt in corporation 786) are automatic, and 8 more groups are smart groups with no
filters yet (*Industry*, *Staff*, *FC*, *Mining FC*, *Support FC*, *Recruiter*, *Wormies*,
*High-Sec Division Permissions*). There is also an unused AFAT filter (*BTV*: PAPs in 30 days).

## Decisions

- **Rules** (first build): character in a corporation, alliance or faction (alts count); fully
  shared; in or not in another group; in one of some States; PAPs in the last N days; Discord
  linked. Later: skills, corporation roles, main's age, and rules from add-ons.
- **Two modes**, per group:
  - **Automatic**: Sovrel adds everyone who passes and removes those who stop passing. Nobody
    joins or requests. Uses the existing `group_kind` value `auto`.
  - **Checked**: the group stays open, requestable or hidden as today, but joining, approval and
    "add" need the rules to pass, and a member who stops passing is removed.
- **Grace**: per group, 0 to 30 days. A member who stops passing sees a notice on the Groups
  page and is removed when the grace runs out, unless they pass again first. 0 means removed at
  the next check. A Discord DM for the notice needs the bot to send DMs, which it doesn't yet.
- **Manual wins**: a manager's manual add stays even when the pilot doesn't pass. The member
  list flags it: *added by hand, doesn't match the rules*. Removing the flag is a manual remove.

## Rules

A group has one rule tree, stored in the existing `groups.auto_rule` JSONB column:

```json
{ "all": [
    { "kind": "affiliation", "corporations": [98000001], "alliances": [], "factions": [],
      "characters": "any" },
    { "kind": "fully_shared" },
    { "not": { "kind": "in_group", "group": "<uuid>" } }
] }
```

- Nodes: `all`, `any`, `not`, and these leaves:

  | Leaf | Passes when | AA filter it replaces |
  |---|---|---|
  | `affiliation` | `characters: "main"` the main, or `"any"` any character, is in one of the listed corporations, alliances or factions | alt corp / alliance / faction |
  | `fully_shared` | every character shares every Requested category (what Leadership calls *granted*) | charlink compliance (*Authed*) |
  | `in_group` | member of the group | user in group |
  | `in_state` | the account's State is one of the listed | — |
  | `paps` | at least `count` PAPs on the account's characters in the last `days` days | AFAT fats in time |
  | `discord` | Discord linked | Discord active |

- Each leaf is a SQL predicate over one account, built from a fixed list (no admin-written SQL),
  so the check is one query per group and runs for every account at once.
- `in_group` can't point at itself, or at a group whose rules lead back to it (checked on save).
- The editor (Access Control → Groups → Rules) shows "pass all of / any of" a list of
  conditions, each of which can be "must not". Deeper trees (from the API) are shown read-only.
  **Preview** shows how many accounts pass, who'd be added, removed or given grace, and who was
  added by hand and doesn't pass, before saving.

## When rules are checked

- A sweep checks every smart group not checked in the last hour (the scheduler runs every five
  minutes), and the State job checks the groups of an account
  whenever it re-evaluates that account (sign-in, affiliation change, scope change, State rule
  change). Saving a group's rules checks that group at once.
- A check, per account and group:
  - passes, not a member: automatic groups add (`source = automatic`); checked groups do nothing.
  - passes, in grace: grace cleared.
  - fails, automatic member: grace starts (or, with 0 days, removed). When grace ends, removed.
  - fails, manual member: stays, flagged.
- Removals and adds are audited (`group.member_added` / `group.member_removed` with reason
  `rules`), and Discord sync is queued, as for any membership change.
- State eligibility still applies first: a pilot whose State can't join the group isn't added,
  whatever the rules say.

## Data

Migration:

- `group_rule_grace (group_id, account_id, failed_at, expires_at, notified_at)`, primary key
  (group, account).
- `groups.grace_days SMALLINT NOT NULL DEFAULT 0 CHECK (0..30)`,
  `groups.rules_checked_at TIMESTAMPTZ`.
- `groups.auto_rule` (exists) holds the rule tree; NULL means no rules. A checked group is an
  open/requestable/hidden group with rules; an automatic group is kind `auto`.

## Import from Alliance Auth

The exporter adds `securegroups` (SmartGroup, its filters and grace settings), and the import
maps them:

- `auto_group` → kind `auto`; otherwise the group keeps its kind and becomes *checked*.
- An AA group with no States is open to every State in AA, so it gets every imported State as
  eligible.
- Members of automatic groups aren't imported: the rules decide. Members of checked groups are
  imported as automatic, so the rules can remove them. A group that already has rules in Sovrel
  keeps them; a later import doesn't overwrite them.
- Alt corporation / alliance / faction filters → `affiliation` with `characters: "any"`;
  charlink compliance → `fully_shared`; user in group → `in_group`; AFAT fats in time →
  `paps`; Discord active → `discord`. Several filters → `all`. `negate`/`reversed_logic` →
  `not`.
- AA's `FilterExpression` (and/or/xor of two filters) → `all`/`any`; xor is listed as not
  imported. Exempt corporations and alliances on alt filters → `any` with the main in them.
  AFAT with 0 FATs needed always passes, so it's left out.
- A filter Sovrel has no rule for is listed in the preview and left out; the group imports
  without that rule.
- Smart groups with no filters import as plain groups (in AA they'd remove everyone, which is
  why they're unused).

## Permissions and API

- Editing rules: `admin.states.manage` (as for group settings today).
- `GET/PUT /api/v1/admin/groups/{id}/rules`, `POST /api/v1/admin/groups/{id}/rules/preview`.
- The groups directory shows a checked group's rules in plain words ("Any character in
  Oblivion"), and why a pilot can't join ("You need to share all categories first").

## Build order

1. Rule tree, check job, grace, automatic and checked modes, editor with preview.
2. Import of AA smart groups.
3. More rules (skills, roles, main age) and add-on rules.
