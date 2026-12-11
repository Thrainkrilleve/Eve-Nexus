<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Alliance Auth import

Status: **agreed** (2026-12-10). Slice 1 (identity) built, with smart groups; tested on a real AA 5.6 export. Slices 2 and 3 not started. Build order step 4 ([roadmap](../ROADMAP.md)).

A corporation or alliance running Alliance Auth (AA) moves to Sovrel without starting over:
the accounts, characters, States, groups and the history its apps hold come along. It also
gives Sovrel a large real data set to test against.

## Decisions (2026-12-10)

- **One way: AA into Sovrel.** No export back to AA.
- **Export with an AA plugin**, `aa-sovrel-export`, installed into AA like any other app.
- **No ESI tokens.** The export never carries refresh tokens. Pilots sign in to Sovrel and share
  their categories again; nothing that only works on AA's EVE application is needed.
- **As much data as possible.** Core AA and every app Sovrel has a place for. What has no place
  is listed in the import report, so the admin knows what to set up by hand.
- **AA's States replace Sovrel's.** Applying an import that carries States removes Sovrel's own
  States and their permissions, creates AA's, and places every account by the new rules.
- **Pilot history is held until shared** (see [Held character history](#held-character-history)).

## The plugin (`aa-sovrel-export`)

AA is sensitive, so the plugin is built to change nothing:

- **No models, no migrations, no Celery tasks, no signals.** Installing it is `pip install`,
  one line in `INSTALLED_APPS` and a restart. Removing it is the reverse; it leaves nothing
  behind.
- **Read only.** Every query runs in a read-only transaction. It never calls ESI.
- **Superusers only.** A page under AA's admin menu, **Export to Sovrel**, and the same as a
  command, `python manage.py sovrel_export export.json.gz`, for large installs.
- **Each app is optional.** The plugin looks at `INSTALLED_APPS` and exports what is there. A
  missing or unknown version of an app is skipped and named in the file, never an error.
- **Never exported:** ESI tokens, passwords and password hashes, sessions, API keys, the Discord
  bot token, webhook URLs, OAuth client secrets, and mail bodies (Sovrel never stores mail text).

Lives in this repository under `integrations/allianceauth/`, released with Sovrel, under MIT (not
Sovrel's AGPL-3.0), because it runs inside Alliance Auth beside plugins under many licenses.
The same `exporter.py` also runs without installing anything, through
`python manage.py shell` (see its README), so an install can be exported before anyone decides
to add the app.

**Built (slice 1):** the exporter reads core AA (users, mains, characters and owner hashes,
ownership records, States, groups, memberships, requests, permissions) and the Discord service.
It also reads AA's smart groups (`securegroups`) and their filters, which become Sovrel
[smart groups](smart-groups.md): filters Sovrel can express become rules, and the rest are listed
in the preview.
Groups imported from AA keep their members as *manual* memberships, so Sovrel's State sweep
doesn't remove them from groups whose States they can't join. A Sovrel State with the same name
as an AA State is updated in place, so the accounts, groups and app rules on it stay attached.

### The export file

One gzip-compressed JSON file:

- a header: format version, export time, AA version, each exported app with its version, row
  counts, and a SHA-256 of the body;
- one section per app, rows keyed by AA's own IDs.

Sovrel refuses a file with an unknown format version or a wrong checksum.

## What comes across

| AA | Sovrel | Notes |
|---|---|---|
| Users, `UserProfile.main_character` | Accounts | Username kept as a label. Active flag, join date. Superusers are not made superadmins. |
| `CharacterOwnership` + `EveCharacter` | Characters on the account | Matched by character ID **and owner hash**, so a sold character is never attached to the buyer's old account. |
| `OwnershipRecord` | Shown on the account as earlier owners | Kept as history only. |
| States (priority, member characters, corporations, alliances, factions, default) | States and State rules, replacing Sovrel's | Sovrel has no per-character State rule, so those characters are listed instead. |
| Groups (internal, hidden, open, public, restricted States, leaders) | Groups, eligible States | `internal` or `hidden` → hidden, `open` → open, others → requestable. |
| Group members, pending requests | Group memberships, group requests | |
| Permissions on groups and States | Listed with a suggested Sovrel permission | The admin ticks which to apply; nothing is granted automatically. |
| Discord service (`discord_discorduser`) | `accounts.discord_id` | Skipped when that Discord account is already linked elsewhere. |
| Blacklist app | Blacklist | Characters, corporations, alliances, reasons. |
| AFAT, or AA's own fleet tracker | Fleets and PAPs | History, with FC and ship type where known. |
| Fittings (doctrines, fits) | Doctrines and fits | Fits as EFT. |
| SRP (AA's own) | SRP claims | Amounts, status, killmail links. |
| Timerboard, structures timers | Timer board | Only timers still in the future. |
| HR applications (AA's own) | Applications | Questions and answers as text; closed ones as history. |
| Buyback program | Buyback programs | Settings only; past contracts are listed, not imported. |
| BigBrother (`aa_bb`) notes and compliance tickets | Notes in the HR history | Text and author, dated. |
| CorpTools character history | Held history (see below) | Wallet journal, transactions, contracts, mail headers, notifications, contacts, killmails, corporation history. |

**Not imported, named in the report:** kill tracker, industry hubs, mining taxes, ledgers,
skill farm, pinger, pipelines and workflows, the forum, analytics, caches (`eveuniverse`,
`eve_sde`) and anything else unknown.

### Held character history

CorpTools keeps more history than ESI returns (ESI gives a wallet journal 30 days back, for
example). Sovrel only stores pilot data while the pilot shares that category, and imported
characters share nothing yet. So history is **held**: stored per character and category, read
by nobody, and merged into the normal tables when the pilot shares that category in Sovrel.
Held history a pilot never claims is deleted after the report retention (180 days by default).
The privacy policy says so.

## Importing in Sovrel

**Admin → Import** (superadmins, with a fresh step-up). Three steps:

1. **Upload.** The file is checked (format, checksum) and stored until applied or discarded.
2. **Preview.** Counts per section; conflicts (a character already on another Sovrel account, a
   Discord account already linked, a group name that exists); the States that will replace
   Sovrel's, with the accounts and groups on each; the group mapping and the permission
   suggestions, editable. Nothing is written yet.
3. **Apply.** One database transaction. Every row created is recorded against its AA ID
   (`import_links`), so importing a newer export later adds what is new and reports what
   differs, without duplicating or deleting.

Imported accounts have no sessions and no tokens. A pilot signs in with EVE as usual; when the
character and owner hash match, they land in their imported account with its groups and
State. Members & Compliance shows imported pilots who haven't signed in yet.

Audit log: `import.uploaded`, `import.previewed`, `import.applied` (with counts),
`import.discarded`.

## Build order

1. **Identity.** The plugin with core AA; Sovrel import of accounts, characters, States,
   groups, memberships, requests, Discord links; the preview and the report.
2. **App data.** Blacklist, fleets and PAPs, doctrines, SRP, timers, HR applications, buyback
   settings, BigBrother notes.
3. **Held history** from CorpTools, with the privacy policy change.

Each slice is tested on the export of a real AA install before it is merged.

## Replacing States

AA's default State (the one with no members, usually Guest) becomes Sovrel's default State.
Groups eligible for a removed Sovrel State are made eligible for the AA State the admin picks
in the preview, or for none. Permissions Sovrel's States had are listed in the preview before
they go, and the change is in the audit log. A file without States leaves Sovrel's alone.
