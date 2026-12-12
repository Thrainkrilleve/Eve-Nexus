# Operations

Day-to-day running: upgrades, backups, keys, logs and health.

## Upgrading

Before every upgrade:

1. Read the release notes on the [releases page](https://github.com/Thrainkrilleve/Sovrel/releases)
   for new settings.
2. Take a database backup: `docker compose exec backup backup.sh now`.

Then check out the new release, so the compose file matches the image:

```bash
cd Sovrel
git fetch --tags
git checkout v0.5.0          # the release you're moving to
```

Verify the new tag with `cosign verify` as in
[Installation, step 2](Installation.md#2-get-sovrel-and-check-the-image), put the new digest in
`SOVREL_IMAGE` in `.env`, then:

```bash
docker compose pull
docker compose up -d
```

Add `--profile caddy` to both if you use the built-in Caddy. `docker compose up -d` also
rebuilds the small `cloudflared` image when its version changes.

Database changes apply automatically when the new version starts ("migrations verified" in
`docker compose logs sovrel`).

To roll back, restore the backup taken before the upgrade and go back to the previous release
(its tag, and its digest in `SOVREL_IMAGE`). Newer database changes are not undone
automatically, so a backup is the only way back.

The release that runs `cloudflared` in its own container reuses `172.31.250.0/24` for the edge
network. An install that still has the old `<project>_sovrel` network on that subnet fails
`docker compose up` with `Pool overlaps with other one on this address space`. Run
`docker compose down`, then `docker network rm <project>_sovrel`, then `docker compose up -d`.
With the project name in this compose file, that network is `sovrel_sovrel`. The public
hostname's service must be `http://sovrel:8080`; see
[Installation, Option A](Installation.md#option-a-cloudflare-tunnel-no-open-ports).

> **Never edit files in `migrations/`.** Sovrel checks each one byte-for-byte against what it has
> already applied. The release image carries its own copy, so this only comes up with an image
> built from a modified checkout. See
> [Troubleshooting → migration was modified](Troubleshooting.md#migration--was-previously-applied-but-has-been-modified).

### Upgrading PostgreSQL

Minor PostgreSQL releases (18.7 to 18.8) come with Sovrel releases and need nothing from you. A
new major (17 to 18) can't read the old major's data, so the release that moves to one says so
in its notes, and the database has to be moved with `scripts/upgrade-postgres.sh` before the
stack starts. The script dumps the database with the old major, sets the old data aside inside
the same volume, restores into the new major, checks that every table has the same number of
rows, starts Sovrel and takes a first backup. It works on Linux, and on Windows from a WSL
shell (Docker Desktop already uses WSL 2).

1. Check out the new release and set its `SOVREL_IMAGE`, as above. **Don't run
   `docker compose up` yet.**
2. See what the script will do. It changes nothing:

    ```bash
    scripts/upgrade-postgres.sh check
    ```

3. Run it. Sovrel is down for the whole run, a minute or two for most alliances. It needs free
   disk for twice the database's size, and refuses to start without it:

    ```bash
    scripts/upgrade-postgres.sh run
    ```

    If anything fails before Sovrel is up and healthy, the script puts the old data back and
    says so. Check out your previous release and `docker compose up -d` to carry on as before.

4. Start the rest of the stack: `docker compose up -d` (add `--profile caddy` if you use it).

Prefix the commands with `sudo` if your user can't run `docker` without it.

If you started the new release before running the script, the `postgres` container restarts
over and over with `Error: in 18+, these Docker images are configured to store database data in
a format which is compatible with "pg_ctlcluster"`. That's the image refusing to start on old
data, and nothing is lost. Run the script.

**Rolling back.** The old data stays in the volume until you delete it. To go back:

```bash
scripts/upgrade-postgres.sh rollback --yes
git checkout v0.4.0             # the release you came from, and its SOVREL_IMAGE
docker compose up -d
```

A rollback loses everything written since the upgrade. The script saves that database as a dump
in the backup folder first (`sovrel-pg18-before-rollback-….dump`), but a newer major's dump
can't be loaded into the older one as it is.

**Freeing the space.** Once Sovrel has run well on the new major for a while, delete the old
data with `scripts/upgrade-postgres.sh forget-old --yes`. After that, the only way back is a
restore from a dump.

## Backups

Two things must be backed up, and **separately**:

| What | How often | Where |
|---|---|---|
| The PostgreSQL database | Daily, plus before upgrades | Off the server |
| `VAULT_MASTER_KEYS` (and the rest of `.env`) | Once, then whenever it changes | Password manager |

A database backup without the vault key can't decrypt stored tokens. Keeping them apart means a
stolen backup alone is useless to an attacker. A backup still holds what pilots share (wallets,
contacts, mail headers), so keep the copies private.

**Automatic backups (Docker Compose).** The `backup` service backs the database up every day
at 03:00 UTC into `./backups` on the server, and once at start when no backup is newer than a
day. Each backup is checked by reading it back before it counts. Backups older than 14 days
are deleted after a good run, but the newest three always stay, so a run of failures never
removes the last good copies. A failed backup is tried again every hour. Change the folder,
hour and days with `BACKUP_DIR`, `BACKUP_HOUR` and `BACKUP_KEEP_DAYS` in `.env`.

- The **IT** page shows the last good backup, and warns when the last run failed or there
  has been no good backup for 36 hours. The service's log has the details:
  `docker compose logs backup`.
- **The backups are on the same server as the database.** Copy the folder somewhere else as
  well, for example with a nightly `rsync` or `rclone` after 03:00. The files are readable by
  root only.
- **Before an upgrade,** take one by hand: `docker compose exec backup backup.sh now`.

Upgrading an existing install: `docker compose up -d` starts the new service; the first
backup runs within a minute.

**Back up by hand:**

```bash
docker compose exec -T postgres pg_dump -U sovrel_owner -Fc sovrel > sovrel-$(date +%F).dump
```

**Restore** into an empty database, with Sovrel stopped (`docker compose stop sovrel`):

```bash
docker compose exec -T postgres pg_restore -U sovrel_owner -d sovrel --clean --if-exists < sovrel-2026-12-03.dump
```

Restoring one of the automatic backups works the same way:
`< backups/sovrel-2026-12-03T030000Z.dump` (as root, since the files are root's).

Test a restore at least once, on a spare database.

## Rotating the vault key

Rotate when someone who had the key leaves, or on a schedule.

1. Generate a new key ([Installation, step 3](Installation.md#3-fill-in-the-settings)).
2. **Add** it with a higher version and keep the old one: `VAULT_MASTER_KEYS=1:<old>,2:<new>`.
3. Run `docker compose up -d` (Compose recreates `sovrel` with the new value). New and refreshed tokens are encrypted with key 2. Existing tokens still decrypt with key 1.
4. Keep key 1 listed while tokens move over. A token is re-encrypted with key 2 whenever it is
   refreshed, and the daily refresh sweep refreshes every usable token, so within a day or two
   every usable token is on key 2. Check with
   `SELECT key_version, count(*) FROM esi_tokens WHERE status IN ('valid','missing_scopes') GROUP BY 1;`
   Once that shows only version 2, key 1 can go. Revoked tokens may stay on key 1; they are
   unusable anyway.

Also note:
- Sovrel's OIDC signing keys move to the new key when Sovrel starts.
- The stored Cloudflare API token (Admin → Tunnel) moves to the new key when Sovrel starts.
  The connector token is never stored, so the tunnel keeps running.
- Anyone in the middle of signing in when you restart has to start again (their sign-in cookie
  was protected by the old key). Existing sessions are not affected.
- **Lost the key entirely?** Set a new `1:<new>` key. Every stored token becomes unusable, so
  pilots must sign in and re-link alts. Their accounts and characters are kept.

## Rotating the EVE secret

1. On developers.eveonline.com, open your application and regenerate the Secret Key.
2. Update `EVE_CLIENT_SECRET` in `.env` and run `docker compose up -d`. Sign-ins started before
   the restart may fail once.

## Logs

Every service logs to standard output, and Docker keeps the logs:

```bash
docker compose logs -f sovrel                    # Sovrel itself
docker compose logs --since 15m sovrel           # the last 15 minutes
docker compose logs backup                       # the daily backups
docker compose logs cloudflared                  # the tunnel connector
docker compose logs postgres                     # the database
```

| Level | Meaning |
|---|---|
| `INFO` | Normal events: startup, static data imports, Cloudflare range refreshes |
| `WARN` | Something degraded but Sovrel kept going: ESI unreachable, an import retried, a lookup failed |
| `ERROR` | A request failed because of a server-side problem (usually the database) |

More detail for a support request:

```ini
RUST_LOG=core_api=debug,esi_engine=debug,tower_http=debug,sqlx=warn
```

Put that in `.env` and run `docker compose up -d`. Set it back afterwards; debug logs are large. Logs never contain secrets or tokens, but they do
contain character IDs and IP addresses. Trim those if you post logs publicly
([Getting Help](Getting-Help.md#sharing-logs-safely)).

## Health checks

| Check | Who can see it | Use it for |
|---|---|---|
| `GET /api/v1/health` | Anyone | Uptime monitors and load balancers. `200 {"status":"ok"}` when the database is reachable, `503` when not. Reveals nothing else. |
| **Admin → IT** | Superadmins and `admin.system.view` | Database, static data release, public URL and callback, proxy/IP detection and configuration warnings, backups, background jobs |

Point an uptime monitor (UptimeRobot, Uptime Kuma, Healthchecks…) at `https://auth.example.com/api/v1/health`.

### The IT page

**Admin → IT** shows how the install is doing. It reads; restores, backup copies and updates are
done on the server with the commands in this guide, never from a web page. Its **Host commands**
section lists the common ones, ready to copy.

- **Background jobs:** for each queue, how many jobs are waiting, retrying after a failure,
  running and failed. A job that fails tries again, waiting longer each time. One that runs out of
  attempts is listed under **Failed jobs** with its last error, and deleted after a week.
- **Server:** the database schema (the newest migration applied), when the EVE static data was
  last checked, and maintenance mode.

A few actions stay on the page. Each has its own permission, so you can hand one out without the
others; a superadmin has them all. Every use is in the audit log.

| Action | Permission | What it does |
|---|---|---|
| **Retry** a failed job | `it.retry_job` | Gives the job its attempts back and runs it now |
| **Check static data now** | `it.trigger_sde_import` | Looks for a new SDE release now instead of at the next six-hourly check, and imports it |
| **Re-check Discord roles** | `it.trigger_discord_sync` | Queues a role check for every pilot with Discord linked. Shown only when Discord is set up |
| **Turn maintenance on / off** | `it.maintenance_mode` | Maintenance mode, as on Admin → Emergency, after a confirmation instead of a typed phrase |

While maintenance mode is on, the IT page and its maintenance switch stay open, so you can turn it
off again. Its other actions wait until it's off.

## Background behaviour

What Sovrel does on its own, so it doesn't surprise you in the logs:

| Task | When |
|---|---|
| Import CCP's static data (SDE): names, groups, map, and the skills each item needs | At startup, then every 6 hours if CCP published a new release; 15 minutes after a failed import |
| Delete expired sessions | Hourly (sessions last 14 days) |
| Refresh Cloudflare IP ranges | Daily, only with `TRUST_CLOUDFLARE_IPS=true` |
| Look up character names, corps, alliances | When a page needs them, cached for 7 days |
| Re-check every character's corporation / alliance, and update account States | Each character every `AFFILIATION_INTERVAL_MINUTES` (default 60; sweep every 5 minutes, 1000 characters per ESI call). CCP caches this data for an hour, so a pilot who leaves the corporation loses access within the interval plus up to an hour, not instantly. The IT page shows the worst case. |
| Refresh ESI tokens | Each token daily, up to 100 per sweep, which also moves it onto the newest vault key. Access tokens are kept in memory until a minute before they expire, so jobs don't refresh a token on every ESI call. A token CCP rejects is marked **revoked**; a transferred character's is marked **owner changed** (both go to the audit log). The pilot signs in with that character again to fix it. |
| Read contact lists for standings-based States | Every 30 minutes per corp / alliance named in a `standing_min` rule |
| Retry a failed corporation lookup from sign-in | Within seconds, with backoff |
| Re-check every pilot's State | Seconds after an admin changes a State's rules or priority, or deletes a State |
| Sync Discord roles and nicknames | Seconds after a linked pilot's State or groups change, or an admin changes a role mapping; every linked account re-checked hourly (only with Discord set up) |
| Read each character's page data (skills, location, wallet, assets, contracts, mail, kills, contacts, public record) | Per section on its own interval: location every 15 minutes, skills / wallet / contracts / mail / kills hourly, assets and contacts every 6 hours, public record daily. Only for characters whose token grants that category; up to 25 characters per section per sweep (every 5 minutes). Sections whose category was switched off or whose token was lost are deleted at the next sweep. |
| Read connected corporation wallets (balances of the seven divisions and their journal) | Each connected corporation hourly, up to 20 per sweep (every 5 minutes). A corporation whose character left it, lost the in-game role or lost its login is skipped, and the reason is shown on the Corp Wallets page. Journal entries are kept 180 days |
| Background checks (see [Background checks](#background-checks-reports-and-hr)) | Every 30 minutes over every account, reading only rows stored since the last run; Admin → Background Checks → **Run now** starts one at once. Public data on outside characters (corporation, history) is looked up in small batches every 5 minutes. The alliance blacklist sheet is read daily (hourly retries after a failure). The Discord digest goes out daily or weekly, if set |
| Read CEOs, alliance executors and director roles for the org tree | Every unit hourly (sweep every 5 minutes); queued at once after an admin adds an alliance |
| Clean up the job queue | Every minute: release jobs whose worker crashed; delete failed jobs after 7 days |

All of these run as jobs in the `background_jobs` table. A job that keeps failing ends up with
`failed_at` set and the reason in `last_error`:

```sql
SELECT queue, attempts, failed_at, last_error FROM background_jobs ORDER BY id DESC LIMIT 20;
```

**Standings-based States need a contacts scope.** The contact list of a corporation is read with
the token of any member who granted `esi-corporations.read_contacts.v1` (for an alliance:
`esi-alliances.read_contacts.v1`). Turn on **Corp & alliance contacts** under Admin →
Organisation, or have one member grant it. Until then the rule can't match, and
`contact_sync_status.last_error` says why.

## Sign-in rate limit

Each client IP may make 30 requests a minute to `/sso/*`, `/discord/*`, and the OIDC authorize,
token, and revocation endpoints (a sign-in takes two).
More get `429 Too Many Requests` for the rest of the minute, and the log says
"Sign-in rate limit hit". This is always on, whatever sits in front of Sovrel. Behind a proxy,
the limit only works per pilot if `TRUSTED_PROXIES` is right: otherwise every pilot appears to
come from the proxy's address and they share one allowance.

## Consent and pilot data

- **What sign-in asks for.** Signing in asks EVE only for *Identity & corporation roles*,
  after one screen that explains it. Every other category is shared per character, from the
  section that needs it (or from Characters): a short screen for what is being shared, then
  EVE's page, where the pilot must pick that same character (any other is ignored). The request
  keeps what the character already shares.
- **Several at once.** On **Characters & Tokens** a pilot ticks every category they want for a character,
  then presses **Share N with one EVE sign-in**: one screen lists them all and one EVE sign-in
  asks for all of them (`POST /sso/start` with `grant=skills,wallet`). **Turn all on** does the
  same for everything the organisation hasn't turned off, and **Turn all off** switches every
  category off except identity. A character page with several unshared sections offers
  **Share all** too. If EVE grants only some of them, the ones it granted are kept and the page
  says which are missing. **I agree** records the agreement (scopes, policy version,
  time, IP in `scope_consents`). An HR application asks for every category at once.
- **Levels.** On Admin → Organisation → **What Sovrel asks pilots for**, each category is
  **Off** (never asked for, sections hidden), **Optional** (the default: pilots can share it) or
  **Requested** (pilots are also reminded). **Set every category to** Off, Optional or
  Requested changes them all at once (save to apply). Scopes are not set per State. A pilot can
  answer **Not now** on a section; leaders see "chose not to share".
- **Reminders for Requested categories.** Home and Characters show a card listing, per
  character, each Requested category it hasn't shared, with **Share** (one EVE sign-in for all
  of them) and **Not now**. A character with a lost token isn't listed; it needs a sign-in
  first. The card goes once every category is shared or declined. Nothing is taken away from a
  pilot who declines: there is no Required level.
- **What leaders see.** Members & Compliance has a column per Requested category: *Granted*
  (every character shares it), *No answer*, *Declined*, *Switched off* or *No token*, showing
  the one that most needs attention. Opening a pilot lists each character's answer, with the
  date of a decline. A **No answer** filter per category finds who hasn't answered, and the CSV
  export has the same columns.
- **A later sign-in keeps what was shared.** If a character's stored token still works and
  carries more than the new sign-in, Sovrel keeps it (it checks with EVE first).
- **Restricting afterwards.** On **Characters & Tokens**, each character has a switch per category
  (Identity & corporation roles is always on). Switching one off writes a `scope_restrictions`
  row (time, IP) and `consent.category_restricted` to the audit log; Sovrel stops using those
  scopes at once and deletes the stored rows. Background-check findings already built from that
  category are kept as a record until retention expires them (see below). Leaders no longer see
  the data itself. It stays off on later sign-ins, even
  though EVE's own grant still lists the scope (`esi_tokens.ccp_scopes`). Switching back on
  restores it straight away if EVE still grants it; otherwise the pilot signs in once more.
  Leaders see each member's switched-off categories in the member list of their home page.
  Switching a category off does not mark the token invalid. Characters lists sign-in scopes
  EVE has not granted, which need another sign-in. Pilots can
  remove Sovrel entirely on CCP's third-party applications page.
- **What is kept.** The character page stores summaries, not copies: totals, counts and the
  latest few items (for mail: the 5 newest subjects and senders, never bodies; for assets:
  counts and the 5 biggest places; for wallet: the balance only), one row per character and
  section in `character_snapshots`.
- **Retention.** A section is deleted the moment its category is switched off, and at the next
  sweep (within 5 minutes) after the token is lost or the scope disappears. Findings already
  built from that section are kept until retention expires them. Deleting the account
  or character deletes all of it. A pilot who leaves stays readable only by leaders of the units
  their main is now in, because visibility follows the main; there is no time limit yet for data
  of pilots who have left but keep their token.
- **Erasure requests.** Before the SQL delete, revoke that pilot's ESI grants
  (**Admin → Emergency**, or `POST /api/v1/admin/users/<account id>/revoke-esi` with the
  confirmation phrase). The delete destroys the ciphertext, and CCP cannot be told afterwards.
  Banning a pilot does the same revoke before the local token is wiped. Deleting an account
  removes its characters, tokens, sessions, consent
  records and group memberships (`DELETE FROM accounts WHERE id = '<account id>';`). The audit
  log is append-only and is not deleted: the link from its entries to the account is cleared,
  but entries keep the IDs they were about, and some keep a name in their details (for example a
  character added to a group). That is the policy: audit entries are kept and pseudonymised,
  not deleted, because they are the record of who had access to what. Tell the pilot so.

## Organisation (coalition, alliances, corporations)

**Admin → Organisation** (needs `admin.org.manage`) sets the shape of the site once: a
coalition, one alliance, or one corporation. A coalition then gets member alliances, added by
exact name. Corporation pages are created by themselves as soon as a pilot whose **main** is in
a member alliance signs in or is re-checked, and move if the corp changes alliance.

| Who | Sees | Leads |
|---|---|---|
| A pilot | Their main's corporation, its alliance and the coalition home | Nothing |
| Corp CEO and directors | As above | Their corporation page and its members |
| Executor corp's CEO and directors | As above | Their alliance and every corp in it |
| Members of a page's leadership group | As above | That page and everything below it |
| Superadmins | Everything | Everything |

Pilots never see another alliance's or corporation's pages; the server answers 404 for them.
CEOs and executors are read from EVE's public data hourly (or with **Refresh from EVE**).
Directors are recognised only for pilots who granted
`esi-characters.read_corporation_roles.v1`; a director whose roles haven't been re-read for 26
hours stops counting. Every change on the page is written to the audit log (`org.*`).

**Modules.** The same page has an on/off switch for Structures and timers, Fleets and PAPs,
Doctrines, SRP and Buyback. Off hides the module's pages and its API answers 404; its data stays
and comes back when you turn it on. Every module starts on.

**What Sovrel asks pilots for.** Each EVE scope category is **Automatic** unless you pick a
level by hand. Automatic means *Requested* while a module that's on, or an enabled app that
borrows it, needs the category, and *Optional* otherwise; the page says what needs it. A level
you choose by hand (Off, Optional or Requested) stays until you set it back to Automatic.

### Account overview

Every account has an overview (`/account/<account id>`). Links to a character
(`/pilot/<character id>`, from **Characters & Tokens**, member lists or **Admin → Users**) open it with
that character picked. Across the top: the main, and totals for the whole account (skill
points, wallets, estimated asset value, ships). Below that, a character switcher ("All
characters" or one) and these tabs:

| Tab | Shows |
|---|---|
| Overview | All characters in one table (SP, wallet, assets, ship, location, last login), or one character's page (below) |
| Skills | Total and unallocated SP, an SP graph (one point a day), the training queue, and a chart of where the SP is (trained, or still in the queue) with each skill group as a bar you can open. Picking a skill shows what it needs, which skills it leads to and which ships need it, marked by whether this pilot can already train or fly them |
| Clones | Home station, last clone jump, active implants, jump clones with their implants |
| Assets | Value by location; open a location, then any ship or container inside it. Search by item, name or group; **Ships only** lists every ship |
| Wallet | Balance and 30-day in/out per character; a **Breakdown** (the default) of ISK in and out per day and by entry type, for 7, 30 or 90 days or everything kept, with each type's biggest counterparties; the journal (search, filter by entry type); market transactions; **Who ISK moved to and from**, with the account's own characters marked |
| Market | Open buy and sell orders (with what sell orders are worth and what's held in buy escrow), and finished orders from the last 90 days |
| Contracts | Contracts issued or received (EVE lists about the last 30 days): type, title, who to whom, price or reward, status. Filter outstanding or finished, search by title |
| Mail | Mail headers (sender, subject, recipients). Opening a mail reads its text from EVE at that moment; the text is never stored. **Every mail a leader or superadmin opens is written to the audit log** (`account.mail_read`) |
| Notifications | In-game notifications (structure alerts, war declarations, corp applications and so on), filtered by type, with the details EVE sends |
| Contacts | The contact list with standings, watched and blocked marks, and NPC standings (factions, NPC corporations, agents) |
| Kills | Kills and losses with ship, victim, system and an estimated value (CCP's average prices), with totals |
| History | Employment history of every character, character age and security status (public data, read daily) |

Lists are 50 a page. Asset values use CCP's average market prices, refreshed daily: an
estimate, not what the items would sell for. Blueprint copies count as zero.

**What is collected, and how long it is kept.** The character sweep reads each shared
category on its own interval and keeps:

- skills, the queue, jump clones and assets: replaced on every read (assets every 6 hours);
- the wallet journal, market transactions and the daily SP points: added to, and deleted
  after **180 days**. EVE itself only returns the last 30 days of journal, so history builds
  up from the day a pilot shares their wallet.
- mail headers and notifications: added to, deleted after **180 days**. Mail text is never
  stored;
- contracts and market orders: updated on every read; finished ones are deleted after
  **180 days**;
- contacts and NPC standings: replaced on every read;
- killmails: which ones each character was on (deleted with the category), and the killmails
  themselves, which are public and kept. Up to 25 new killmails are read per character per run.

When a pilot switches a category off, its rows are deleted at once. When a token is lost or
stops granting the scopes, they go at the next sweep (within about 5 minutes).

**Who sees it:** the owner; leaders of the unit the owner's main belongs to, or any unit above
it; superadmins. Anyone else gets 404. Each tab a leader or superadmin opens is written to the
audit log as `account.viewed` (with the tab), at most once per tab every 10 minutes. Every mail
they open is logged separately as `account.mail_read`, every time:

```sql
SELECT created_at, actor_account_id, target_id, metadata->>'tab', metadata->>'as_leader_of'
FROM audit_logs WHERE action = 'account.viewed' ORDER BY id DESC LIMIT 20;
```

### Character pages

Each character also has a page, shown on the account overview's Overview tab when that
character is picked: portrait, corporation and alliance, age, security status, corporation
history, and one card per category with what it is and who sees it. A card whose category is switched off says so and shows nothing, even if data was
collected before. Pilots can press **Refresh now** (at most once a minute).

Leaders of the unit a pilot's **main** belongs to, or of any unit above it, can open the same
page read-only for any of that pilot's characters: this is the background check. Each view is
written to the audit log as `character.profile_viewed` with the unit the leader acted for.
Anyone else gets 404.

```sql
SELECT created_at, actor_account_id, target_id, metadata->>'as_leader_of'
FROM audit_logs WHERE action = 'character.profile_viewed' ORDER BY id DESC LIMIT 20;
```

### Members and compliance

**Members** (under Management) appears for anyone who leads a page. Pick a page you lead to see
every pilot whose main is in it or below it, one row per pilot with their characters folded
underneath. Each row lists its checks:

| Check | Kind | Means |
|---|---|---|
| No working token | Problem | A character's token was revoked, changed owner, or never existed |
| Missing scopes | — | Not raised from a State. Scopes are the categories on Admin → Organisation. A token stays valid unless EVE revokes it or the character changes owner. Characters lists organisation scopes EVE has not granted. |
| Not a member State | Problem | The pilot has no State, or only the default one |
| Characters outside | Note | An alt is in a corporation / alliance outside the organisation |
| Switched off data | Note | The pilot switched off categories (which ones) |
| Inactive 30+ days | Note | No character has logged in for 30 days (needs the location category) |
| Discord | Note | Discord isn't linked, or the pilot left the server (only with Discord set up) |

**Registration by corporation** compares the characters registered in Sovrel with the
corporation's in-game member count (EVE's public data, read hourly).

**Export CSV** downloads the list; each export is written to the audit log as
`leadership.members_exported`. Up to 5,000 pilots are listed per page; pick a lower page for
bigger groups. Leaders of a sibling alliance or corporation can't open each other's lists (404).

**Filters.** Chips above the list narrow it to pilots with problems, notes, open report items
or a blacklist mark. A red shield on a row means its background-check report has High or
Medium items; it opens the report.

### Background checks, reports and HR

Sovrel reads what members share (wallet, contracts, contacts, mail headers, kills, corporation
history) in the background and writes a **report** per account in plain sentences, for example
that a pilot is likely an unregistered alt, or dealt with a hostile corporation. Each item says
what to ask the pilot and what would clear it. The report is on the account page's **Report**
tab.

- **Who can see a report:** superadmins, holders of `hr.audit.view`, and leaders of a page
  the pilot is in, unless the pilot holds a higher post than they do. A non-superadmin cannot open a superadmin's
  report. Never the pilot themself (the same 404 as a missing account). Each view is written
  to the audit log. Another account named in a report is hidden unless the viewer could open
  that report.
- **Severity:** High items are "likely" or "very likely", Medium "possibly". Weaker signals stay
  in **Raw findings** at the bottom. HR or a superadmin can mark an item **Expected** (a known
  alt, an agreed deal) or **Dismiss** it; that status is global, and the previous status and
  note are in the audit log. Restore it from Raw findings. Applicants are checked on everything;
  members on a recent window, from 1 to 365 days.
- **Mail:** only who wrote to whom and when. Subjects and bodies are never read by the checks.
- **Retention:** a finding from data the pilot still shares is kept for the days set under
  Thresholds (default 180, at most 365) after it was last seen, then deleted, along with
  lookups and alert rows that nothing still cites. Switching a category off, or losing the
  token, stops new checks on that data, but findings already made are kept as a record and
  expire the same way, counted from when each was last seen.

**Admin → Background Checks** (`reporter.manage`): run now; test; alerts for Medium items and
new registrations; daily or weekly digest; the manual hostile and friendly lists (standings,
our own units and both blacklists are added automatically); thresholds; and the report rules
(turn a rule off or change its score). A friendly entry that overrides a blacklist hit is
called out on the lists page. The Discord webhook and the alliance sheet link are
superadmin-only. Alerts post the pilot's name and a link, not the finding: evidence, blacklist
reasons, mail and conclusions stay in Sovrel. Findings are kept 7 to 365 days after they were
last seen (180 by default).

**Blacklist** (`blacklist.manage`): blacklisting an account, or adding a character to the Sovrel
blacklist, blocks that character from signing in, ends the account's sessions, revokes its ESI
tokens and drops the account to the default State. Corporation entries, alliance entries and
the alliance sheet do not block sign-in; they show up in reports. You cannot blacklist a
leader you do not outrank. Blacklist a member from their Report tab, or add any character,
corporation or alliance by name on **Admin → Blacklist**. Reasons can be restricted to
`blacklist.view_restricted` or `blacklist.view_ultra_restricted`, and you cannot change or
remove an entry above your level. Entries from the alliance sheet are read-only in Sovrel.

**HR → HR Audit Queue** (`hr.applications.act`): everyone signed in who isn't in a member
State yet. The report columns need `hr.audit.view` as well. Claim an applicant; only the
person who claimed them can approve, reject or release, and a second claim is rejected.
Notes are kept as a history, not overwritten. This records the decision; membership itself
still follows the State rules. Every action, and each look at the queue, is audit-logged.

### Recruitment and applications

Each corporation can have a public **recruiting page**. Its leaders open **Management →
Applications**, pick the corporation under *Recruiting pages*, and write a headline, an
*About us*, requirements and up to 30 questions (short text, long text or a choice). Tick
*Open* to list it at `/join` and on the sign-in page; the page link is shown next to the box.
Holding corporations and alliance pages can't recruit.

- **Recruiters:** pick a group as the corporation's recruiter group. Its members, the
  corporation's leaders (by the usual rank rule), holders of `hr.audit.view` or
  `hr.applications.act`, and superadmins see the corporation's applications. HR with only
  `hr.audit.view` reads but can't decide.
- **Applying:** the pilot signs in through the page (which asks for every category the
  organisation uses), picks a character and answers the questions. One open application per
  corporation. Categories not shared are listed on the application.
- **Reviewing:** claim, release, approve or reject, with a note the pilot never sees. While an
  application is open its reviewers may open the applicant's account, report and HR snapshot,
  even though the pilot isn't in the corporation yet; the audit log says *Application to …*.
  Approving records the decision only: invite the pilot in game, and membership follows the
  State rules once they join.
- **HR snapshot:** if an applicant switches a category off, the data Sovrel held is copied to a
  read-only snapshot (at most 5,000 rows per table) before it is deleted, shown on the
  account's **HR snapshot** tab to anyone who may read the account, never to the pilot. It is
  deleted when the category is shared again, or after the report retention under *Thresholds*.
- **Audit log:** `recruitment.page_saved`, `application.*` and `hr.snapshot_frozen`.

### Corporation wallets

**Corp Wallets** (under Management) appears for anyone who leads a page. A corporation page
shows its own wallet; an alliance or coalition page (alliances have no wallet in EVE) adds up
every connected corporation below it, and you can pick one corporation to see it on its own.
Views: a **Breakdown** of ISK in and out per day and by entry type, the **Journal** (by
division, search, entry type) and **Who ISK moved to and from**.

**Connecting a wallet.** A leader of the corporation (or of a page above it) clicks **Connect
wallet** and signs in with EVE once, as a character in that corporation with the
**Accountant**, **Junior Accountant** or **Director** role. That sign-in asks for one extra
scope, `esi-wallet.read_corporation_wallets.v1`; ordinary pilots are never asked for it. The
character is added to the leader's account if it isn't already, and later sign-ins on that
account keep asking for the scope so it isn't lost. **Your EVE application must allow this
scope** (see [Installation](Installation.md)), or EVE refuses the connect sign-in.

- Only leaders of the corporation and of the pages above it can see its wallet (404 for
  everyone else), as on Members.
- Connecting replaces any earlier character for that corporation. **Disconnect** stops the reads
  and deletes the stored balances and journal. Both are written to the audit log
  (`corp_wallet.connected`, `corp_wallet.disconnected`).
- If the character loses the role, leaves the corporation or its login stops working, the
  corporation card says so. Connect again with another character.

### Structures

**Structures** (under Operations) appears for anyone who leads a page, like Corp Wallets. It
lists the connected corporations' Upwell structures with their state, reinforcement timer
(EVE time), fuel left and services, and the last 90 days of structure notifications.

**Connecting.** A leader of the corporation (or of a page above it) clicks **Connect
structures** and signs in with EVE once, as a character in that corporation with the **Station
Manager** or **Director** role (or the CEO). That sign-in asks for
`esi-corporations.read_structures.v1` and `esi-characters.read_notifications.v1`. **Your EVE
application must allow both** (see [Installation](Installation.md)). Sovrel then reads:

- the structure list every hour (EVE caches it that long);
- that character's EVE notifications every 10 minutes, keeping only structure ones: attacks,
  shields and armor lost, destroyed, low power, fuel, services offline, anchoring and
  unanchoring, plus skyhook, sovereignty, customs office and control tower alerts.

Reading notifications is the same scope as the **Notifications** category, so the connecting
character also shares its notifications like any pilot who shares that category. The connect
screen says so. If the pilot switches that category off later, the card says attacks aren't
seen.

**Discord alerts.** On a connected corporation, **Add Discord alerts** takes a webhook link
(channel settings → Integrations → Webhooks); **Send a test** checks it. Sovrel posts new
structure notifications, and fuel under 7 days, 3 days and 1 day (once each until refuelled).
Anything older than 6 hours isn't sent, so connecting or adding a webhook doesn't replay old
alerts. The webhook is stored encrypted with the vault key. Attacker names in alerts are other
players' text and are escaped.

- Only leaders of the corporation and of the pages above it can see it (404 for everyone else).
- **Disconnect** stops the reads and deletes the stored structures, notifications and webhook.
  Audit log: `structures.connected`, `structures.disconnected`, `structures.webhook_set`,
  `structures.webhook_removed`.
- Skyhooks and sovereignty hubs aren't in EVE's structure list, so they only show up through
  their notifications.

### Timer board

**Timer Board** (under Operations) is open to every pilot. It lists the structure and
sovereignty timers posted for their corporation, alliance and coalition, with the time in EVE
time and a countdown, and keeps past timers for 48 hours.

**Reach.** Every timer is posted for one page. Members of that page and of the pages under it
see it, and so do leaders above it. A timer posted for a corporation stays inside it.

**Adding timers.** Give FCs the `ops.timers.manage` permission through a group or State (Admin →
Access control). They add timers for their own corporation, alliance or coalition; leaders add
them for the pages they lead. **Add timer** takes the page, whose structure it is (ours,
theirs, third party), the kind, the system, the structure, the owner, notes and when it comes
out: either the time left as EVE shows it (`1d 4h 30m`) or the EVE time (`2026.12.10 14:30`).
The same people edit and delete them.

**Our structures** connected under [Structures](#structures) add their own timers: when one is
armor or hull reinforced, anchoring or unanchoring, its timer appears on the board for the
corporation's alliance straight after the hourly structure read. A repair removes it.
Skyhooks, sovereignty hubs, customs offices and mercenary dens aren't in that list, so their
reinforcement notifications add timers instead. Leaders can move these game timers to another
page and add notes, but not delete them.

**Discord.** Leaders see **Discord reminders** at the bottom of the board: one webhook per page
they lead, with **Send a test**. Timers go to the webhook of the page they were posted for, and
only that one, so an alliance channel never gets a corporation-only timer. Once a webhook is
set, choose for it:

- **Post new timers as they're added** (on by default).
- **Reminders before the timer:** any of 24 h, 6 h, 3 h, 1 h, 30 min, 15 min and 5 min (1 h by
  default). Steps already behind a timer when you save aren't sent.
- **Ping:** none, `@here`, `@everyone` or a role. With [Discord](Configuration.md#discord) connected, pick the
  role from the server's list; otherwise type its ID (turn on Developer Mode in Discord,
  right-click the role and **Copy Role ID**). Pings go on reminders, and on new timers too if
  you tick that. Sovrel warns when the role isn't mentionable: turn on **Allow anyone to
  @mention this role** (Server Settings → Roles) so the ping notifies.

The webhook is stored encrypted with the vault key; notes and names are escaped and nothing
but the chosen ping can mention anyone.

- Audit log: `timers.created`, `timers.updated`, `timers.deleted`, `timers.webhook_set`,
  `timers.webhook_settings`, `timers.webhook_removed`.
- Control towers aren't read yet; add their timers by hand.

### Fleets and PAPs

**Operations → Fleets & PAPs** records who was in a fleet.

- **Who creates fleets:** pilots with `ops.fleets.manage` (give it to an FC group on **Admin →
  Access control**) for their own corporation, alliance or coalition; leaders for the pages
  they lead. A fleet is seen by members of its page and of every page under it. Its creator and
  the leaders of its page see who was there; only leaders delete it.
- **Tracking with EVE:** pick the FC character and tick **Track with EVE**. The character
  shares **Fleet command** (`esi-fleets.read_fleet.v1`) once, from the fleet page, and must be
  the fleet boss in game. Sovrel reads the fleet every 5 minutes for up to 12 hours; **Record
  now** reads at once. Add `esi-fleets.read_fleet.v1` to the EVE application's scopes.
- **PAP links:** open one for 15 minutes to 4 hours and paste it in fleet chat. Pilots who can
  see the fleet tick which of their characters were there. The FC can remove a wrong PAP.
- **My PAPs** lists a pilot's own PAPs. **Statistics** (leaders) shows 30, 90 or 365 days per
  pilot, corporation and fleet type, with a CSV export that is written to the audit log.
- Fleets and PAPs are kept a year. Creating, ending and deleting fleets, links, removed PAPs and
  exports are audit-logged.

### Doctrines and fittings

**Operations → Doctrines** lists the ships and fits your groups fly.

- **Who manages:** pilots with `ops.doctrines.manage` (*Create and edit doctrines*, give it to a
  fitting or FC group on **Admin → Access Control**) for their own corporation, alliance or
  coalition; leaders for the pages they lead. Members of a page and of every page under it see
  its doctrines.
- **Adding a fit:** paste it in EFT format (in EVE's fitting window, **Copy to clipboard**), or
  load one of your saved fittings in game. Every item must match EVE's data; misspelt lines
  are listed and nothing is saved.
- **Using a fit:** **Copy EFT** to paste into EVE, or **Save** it to one of your characters'
  fittings in game. Loading and saving fittings needs the **Fittings** category
  (`esi-fittings.read_fittings.v1`, `esi-fittings.write_fittings.v1`), shared from the page;
  add both scopes to the EVE application.
- **Can I fly it?** Each fit shows which of your characters can fly it and the skills each is
  short, from the *Skills & clones* category. Leaders of the page also see **Who can fly it**
  among their members.
- **Ship stats:** each fit shows DPS and volley, EHP and resistances, capacitor, speed and align
  time, targeting and lock times, and fitting use, worked out by EVEShip.fit's dogma engine. Pick *All skills V* or one of your characters to see
  the fit with their skills; anything they couldn't fit (CPU, powergrid, slots) shows in amber.
  Under *Modules, ammo and drones* you can turn each module off, on, running or overheated,
  pick the ammo or script in each module and choose how many drones or fighter squadrons are
  out, as in EVE's own simulation; the stats follow, and *Reset* goes back. Tank also shows
  shield boost, armour and hull repair and passive shield recharge in HP/s. Fits read from the
  game load the ammo in their cargo.
  No implants, boosts or fleet bonuses. The server fetches the engine's
  data from the npm registry with the SDE; until the first fetch finishes the section says so.
- Creating, changing and deleting doctrines and fits are audit-logged.

### Ship replacement (SRP)

**My SRP** and **Management → SRP Payouts**.

- **Claiming:** pilots claim a loss of their own characters from the last 30 days. Losses from
  characters that share *Kills* are listed; any other loss can be claimed by pasting its ESI
  killmail link (in game: *Copy External Kill Link*). Link the fleet it was lost in, or pick the
  corporation, alliance or coalition that should pay.
- **Approving:** leaders of the claim's page, and members of it with `ops.srp.approve` (give it
  to an SRP group on **Admin → Access Control**), approve with an amount (the killmail's value
  is suggested; type `50m` or `1.2b`) or reject with a reason the pilot sees. Nobody decides
  their own claim. The queue shows whether the character has a PAP in the linked fleet.
- **Paying:** pay in game, then tick the approved claims and **Mark paid**. **Export CSV** on
  the Approved tab is the payment list.
- Claims, decisions, payments and exports are audit-logged.
### Buyback

**Operations → Buyback** buys items from pilots at a share of the Jita price.
**Management → Buyback Programs** is where programs are run.

- **Who runs programs:** only people holding `ops.buyback.manage` (*Run buyback programs*),
  for the pages they belong to or lead. Leading a page alone isn't enough: grant the permission
  through a group (superadmins always have it).
- **Starting a program:** on **Buyback Programs**, pick a page under **Start a program** and set:
  - the **buyback character** pilots contract to (one of your own characters, sharing
    *Contracts*);
  - where to contract. Type the name, or search: with *Find stations and structures* shared
    for the buyback character, the search button lists the stations and the structures it can
    dock at;
  - the share of Jita buy paid;
  - how long quotes hold.
- **A program's page:** click a program for its numbers (ISK bought in the last 30 days and all
  time, open quotes, problems, ISK per day, top items and sellers), its quotes, and its
  settings.
- **Selling:** pilots paste items (EVE's inventory copy, or `Tritanium x 1000` lines) and get
  each priced at the program's share of the best Jita 4-4 buy order. A long paste may come
  back with some items still waiting for prices: press **Price it again**. Accepting gives a
  code. The pilot then makes an item exchange contract to the buyback character, asking exactly
  the total, with the code in the description.
- **Checking:** every 5 minutes Sovrel reads the buyback character's contracts and marks each
  quote **matched**, or **problem** with the reason (wrong price, missing or extra items, made
  late). **Check contracts now** on the program's page reads at once. Accept the contract in
  game as usual.
- Program changes, quotes, cancels and checks are audit-logged.

### Holding corporations

A corporation can keep holding corps outside the alliance for structures, assets or ISK. Its
CEO, directors or leadership group add them on the corporation's page in **Home Pages** under **Holding
corps**: find the corporation by name and pick it. No admin approval is needed; every change is
in the audit log (`org.holding_added`, `org.holding_removed`).

- Only that corporation's leaders (and the holding corp's own CEO and directors) see a holding
  corp. Alliance and coalition leaders don't, and alliance pages, member counts and roll-ups
  leave it out. Superadmins see everything.
- Its page works like any corporation's: connect its wallet under **Corp Wallets** and its
  structures under **Structures**. Timers from its structures go to the corporation's timer
  board, never the alliance's.
- Being in a holding corp gives no access: pilots belong where their main is. Alts in a holding
  corp don't count as "outside the organisation" on the Members page.
- A corporation in a member alliance, or one that already has a page, can't be a holding corp.
  Removing a holding corp deletes its page and its wallet and structure connections.

### Home pages

**Home Pages** shows each pilot their corporation, alliance and coalition as tabs. Each page has
an about text and an updates feed (pinned first, then newest). Leaders of a page, or of any page
above it, see **New update**, can edit, pin and delete updates and edit the about text; leaders
also see the pages below theirs and the member list. Updates use a small Markdown subset (bold,
italic, links, lists, headings, quotes, code); raw HTML is never rendered, and links only go to
`http(s)`, `mailto` or this site. Every change is audit-logged (`home.*`).

## Importing from Alliance Auth

**Admin → Import** (superadmins) moves an Alliance Auth install into Sovrel. Back up first.

1. **Export** on the AA server, either with the `aa-sovrel-export` app (**Export to Sovrel** in
   AA's menu, or `python manage.py sovrel_export export.json.gz`) or without installing anything
   (see `integrations/allianceauth/README.md`). The export only reads, and has no ESI tokens,
   passwords or secrets. It does have character names, owner hashes and Discord IDs: keep it
   private.
2. **Upload** it. Nothing changes yet.
3. **Read the preview:** new accounts and characters, characters that are already elsewhere or
   have changed hands (skipped), AA's States and which Sovrel States they remove, groups, and
   the AA permissions in use. Tick the Sovrel permission that stands in for each; nothing is
   granted unless ticked.
4. **Apply**, or discard. Applying asks for your second factor if you have one, runs in one
   transaction, and places every account by the new States.

Alliance Auth's Secure Groups come over as smart group rules (see below); filters Sovrel has no
rule for are listed in the preview and left out.

**What comes across today:** accounts, characters, States, groups, memberships, pending group
requests, Discord links and smart groups. Data from Alliance Auth's other apps (blacklist,
fleets and PAPs, fittings, SRP, timers, HR applications, buyback, BigBrother, CorpTools history)
doesn't come across yet; the export header lists those apps as skipped. Set them up by hand.

Pilots sign in with EVE as before and land in their imported account. They have no ESI tokens
in Sovrel yet, so they share their categories again. AA States that list single characters
(often a *Blacklist* State) have no Sovrel equivalent: add those characters to the blacklist by
hand. Importing a newer export later adds what is new and leaves the rest. Audit log:
`import.uploaded`, `import.applied`, `import.discarded`.

## Guests

A pilot in the default State (Guest, or no State yet) sees only their own pages and
recruitment: **Overview, Characters, Services, Security and Recruitment**. Every other page is
hidden, and the server refuses the rest of the API with "Not available to guests" (403). This
is for opsec: someone outside the organisation can't see groups, timers, fleets, doctrines,
SRP, buyback or the news feed, and can't ask to join groups.

- Guests hold **no permissions**, even from a group they're in.
- Superadmins are never treated as Guests.
- Sign in with Sovrel (OIDC apps) is unchanged: each app's State rules decide.
- The moment a pilot's State changes to a member State, the next request sees everything their
  State and groups allow.

## Smart groups

A group can follow rules (**Access Control → Groups → Rules**): a character in a corporation,
alliance or faction, every character fully shared, in or not in another group, in a State, a
number of PAPs in the last days, or Discord linked. Choose *all of* or *any of*, and *must not*
for any condition. **Preview** shows who'd be added, removed or given grace before you save.

- **Automatic** groups ("How pilots join" → Automatic): Sovrel adds every pilot who passes and
  whose State is eligible, and removes those who stop passing. Nobody can join or ask.
- **Open, requestable and hidden** groups with rules: pilots must pass to join or be approved,
  and are removed when they stop passing.
- **Grace** (0 to 30 days): a member who stops passing sees a notice on the Groups page and
  leaves when it runs out.
- Members a manager **added by hand** stay whatever the rules say; the member list flags them.

Rules are checked when you save them, when a pilot's State is re-checked (sign-in, affiliation
or scope changes), and about hourly for every group. Changes are audited as
`group.member_added`, `group.member_removed` and `group.rules_grace_started` with reason
`rules`, and rule edits as `group.rules_updated`.

## OIDC clients (Sign in with Sovrel)

Another app (a wiki, a forum, a mapper) can send pilots here instead of running its own EVE
application. You need `admin.oidc.manage` (superadmins have it). Open **Admin → OIDC Clients**.

**Adding an app that has a manifest (the easy way).** Click **Add an app** and enter the app's
address. Sovrel reads `/.well-known/sovrel-app.json` from it and fills in the name, return
URLs, scopes, refresh tokens and the EVE categories it borrows. Choose who may sign in, then
save. If the manifest names a setup page, you get a **Finish setup in …** button: it opens the
app once and hands it its client id and secret, so nothing is copied by hand (the link works
once, for 15 minutes). **Update from app** on the client reads the manifest again and shows what
changed before you save. Only public `https` addresses are read.

App authors: how to write a manifest and a setup page is in
[Connecting apps](Connecting-Apps.md#let-admins-add-your-app-in-one-step).

**The Apps menu.** Every app that's enabled appears in an **Apps** section of members' menu,
for the pilots its access rules let sign in (superadmins see every app). It opens in a new tab,
at the app's own address or, if none is set, at the site behind its first redirect URI
(`https://map.example.com/`). Guests see no apps. Untick **Show in members' Apps menu** for an
app members shouldn't open directly, such as a bot or a background service; it can still sign
in.

**Arranging the menu.** On Admin → Organisation, **Default menu** sets the menu every pilot
starts with: the order of sections and pages, which section a page or app is in, hidden pages,
and Favourites pinned at the top. Each pilot can change their own with **Customize menu** at the
bottom of the menu, and go back to yours with **Use the default menu**. A layout never changes
access: a page a pilot may not open doesn't show, wherever it's placed.

**Adding an app by hand:**

1. **New client by hand.** Name it, pick confidential (it has a secret) or public (PKCE only).
2. Paste the app's redirect URL, one per line. It must match exactly. `https` only, except
   `http://localhost` and `http://127.0.0.1` for a dev machine. No wildcards.
3. Tick the scopes the app may ask for. `openid` is always on. Refresh tokens stay off unless
   you turn them on and include `offline_access`.
4. Pick which States or groups may sign in. With none selected, only superadmins can. That is
   the default so a new client is not open to everyone.
5. Save. Copy the client id and, for a confidential client, the secret. The secret is shown
   once. Rotating it replaces the old one immediately and signs pilots out of that app,
   unless you tick **Keep current sign-ins**.
6. Pilots see a consent screen the first time, and again if the app asks for more. They can
   revoke an app on **Connected Services**.
7. Optional, confidential clients only: tick **ESI token loan** categories. The app can then
   borrow short-lived EVE access for pilots' characters (`POST /ext/v1/esi-token` with its
   client id and secret), limited to those categories, to what each pilot agreed to on the
   consent screen, and to what each character shares. Pilots see which apps borrowed what on
   **Connected Services**. See [Borrow EVE access](Connecting-Apps.md#borrow-eve-access).

**Example, Wormies** (the wormhole mapper, at `https://map.example.com`): a confidential
client with redirect `https://map.example.com/auth/allianceauth/callback`, scopes
`openid profile groups characters offline_access`, refresh tokens on, the groups that may use
the mapper, and the **Location** loan category. Wormies reads `character_id`,
`character_name`, `characters`, `groups` and `state` from userinfo; set its permission claim to
`app_access`.

The issuer other apps use is your `PUBLIC_URL`. How an app signs pilots in, reads the read API
and borrows ESI, with code, is in [Connecting apps](Connecting-Apps.md).

## Add-ons

**Admin → Add-ons** (`admin.addons.manage`) installs add-ons: features anyone can write that
run inside Sovrel, in a sandbox. An add-on is a WebAssembly component. It reaches only what it
declared and you approved: no files, no environment, no network beyond the hosts you approve,
and none of Sovrel's own tables.

An add-on can have its **own API, storage, pages, background jobs and network access** to the
hosts you approve, and, as its package asks and you approve, **read Sovrel's members**, **borrow
ESI** for pilots who agree, and **post to a Discord channel** you pick.

### Installing

1. **Upload** a `.sovrel-addon` package, or paste an `https://` address to one (public addresses
   only, no redirects, 20 MB at most). Nothing is installed yet.
2. **Read the review:** name, author, version and the signing key's fingerprint, then everything
   it asks for in plain words, and any problem. A package whose signature doesn't match its files,
   or whose code isn't a Sovrel add-on, can't be installed.
3. **Install.** It asks for your passkey. An unsigned package needs "I trust this package without
   a signature" ticked.

The first install remembers the signing key. An update signed by a different key is shown in red
and needs "Accept the new signing key"; only accept it if the author told you they changed keys.
An update lists what it asks for that the installed version didn't.

### Running

- Pilots reach an add-on at `/api/v1/addons/<slug>/...`. Sovrel checks the session first: Guests
  and signed-out visitors never reach it. The add-on is told who is calling (account, main
  character, State) and which of its own permissions they hold.
- Its permissions (`addon.<slug>.<code>`) appear in **Access Control** like any other; grant them
  to States or groups.
- **Pages** appear in the menu in the section the add-on names (Apps if it names none), only for
  pilots who hold the page's permission, and can be moved like any other page with
  **Customize menu**. A page opens at `/addons/<slug>/<page>` inside Sovrel, in a sandboxed frame:
  it can't read Sovrel's cookies or pages and has no network of its own.
- **Jobs** run on the schedule in the add-on's `[[jobs]]` (every minute at the shortest), only
  while it is on. Its card lists each job with when it last ran and next runs. A job that fails
  five times in a row is **paused** with its last error shown; **Resume** (or **Run now**) runs
  it at once. Installing an update resumes paused jobs.
- **Members:** an add-on that reads members ("Reads every member's main…") sees every member's
  main character, corporation, alliance, State and groups, and their characters. Members are
  active accounts outside the Guest State. Without it, an add-on sees only the pilot calling it.
- **ESI:** an add-on that borrows a category ("Borrows Location & ship access…") gets
  short-lived tokens only for pilots who agree. The first time a pilot opens one of its pages,
  Sovrel asks them; they can say "Not now", and take it back later on **Connected Services**,
  which also shows how often it borrowed. A token covers only what the character shares now
  (Characters & Tokens), never a Guest's characters, and every loan is recorded (audit log
  `esi.token_lent`). The categories it borrows count as needed for automatic scope levels on
  Admin → Organisation.
- **Discord:** an add-on that posts to Discord has a **Discord channel** field on its card: paste
  a webhook from the channel's Integrations → Webhooks. Until then its posts are refused. Posts
  go out under the add-on's name with mentions off, 30 a minute at most, and are audited
  (`addon.discord_posted`).
- **Network:** an add-on reaches only the hosts listed on its card ("Talks to …"), over https,
  at public addresses only, and never follows a redirect. Everything else is refused.
- **Limits:** 5 seconds per request and 60 per job, 64 MB of memory, 4 calls at once (requests
  and jobs together; other requests wait, then get 503, and a job is skipped until next time),
  1 MB per request and answer, storage up to the package's `storage.quota_mb`, and per network
  call 10 seconds and 5 MB, 600 calls a minute. A call that breaks a limit is stopped (504 or
  502 for a request, an error for a job); Sovrel and other add-ons keep running.
- **Log:** the add-on's own log lines and every stopped request, the last 1,000, under **Log** on
  its card.
- **Turn off** answers 404 on its API and keeps everything. **Remove** deletes its code and its
  permissions (with every grant of them) and keeps its data for 30 days, so installing it again
  brings the data back; tick "Delete its data now" to delete it at once.

Its data is in Sovrel's database, so every backup has it. Audit log: `addon.installed`,
`addon.updated`, `addon.enabled`, `addon.disabled`, `addon.uninstalled`, `addon.job_run`,
`addon.discord_set`, `addon.discord_posted`, `addon.consent_given`, `addon.consent_withdrawn`.

### Writing one

[Writing add-ons](Writing-Add-ons.md) covers the `sovrel-addon` kit, the Rust and TypeScript
templates, every host call, the limits and how to publish. The Sovrel image also has the kit's
commands (`docker compose exec sovrel core-api addon ...`), but no Rust or Node.js and a
read-only file system, so build and pack add-ons on another machine.

## Access control

States, their rules and permissions, and Groups are managed on
**Admin → Access Control** (needs `admin.states.manage`). Which ESI categories pilots are asked
for is set on **Admin → Organisation** (each category's level), not on a State. Rule targets are found by their exact
in-game name (for example `Example Alliance.`, with the dot). Every change is written to the audit log
with who made it and from which IP, and pilots move to their new State within seconds.

Pilots join groups on **Groups & SIGs**:

| Kind | How pilots get in |
|---|---|
| Open | Join directly, if their State is eligible |
| On request | Ask; a group manager approves or rejects in **Manage** |
| Invite only | Hidden from non-members; managers add pilots by character name |

Only admins (`admin.states.manage`) make or unmake group managers. `groups.members.manage`
can add and remove members of any group; a group manager can do that for their own group.
Neither can grant a group that carries a permission they do not hold. Only a superadmin can
change the membership of a superadmin, or of a group that grants `admin.states.manage`.

A **member State** has a corporation or alliance rule. Guest (the default) and Blue (a State
whose rules are only standings or a faction) are non-member States.

Membership follows three rules:

- A **manual add** (from Manage, or from the account panel, including "add anyway" when the
  pilot's State is not eligible) stays when the pilot moves from one member State to another,
  and when someone edits the group's allowed States. It is removed when the pilot falls from a
  member State to a non-member State. Each of those removals is audit-logged with the reason
  `left organization`, and Discord role sync is queued in that same change.
- An **automatic** membership (an open join, an approved request, or a row from before manual
  membership existed) is removed when the pilot's State is no longer eligible. That removal is
  audit-logged with the reason `state_not_eligible`.
- A **manual remove** blocks the pilot from joining again, or from having a request approved,
  until a manager adds them back. Leaving the organisation does not write that block.

`states.members.manage` (and `admin.states.manage`) can force a pilot's State, with an optional
reason and an optional expiry. The affiliation re-check keeps that State. If affiliation itself
falls to a non-member State, a non-member override is cleared early and audited with the reason
`left organization`. An override that forces a member State is kept, and one audit row flags
that it is holding the pilot after they left. Clearing the override, or letting it expire, puts
the pilot back on automatic evaluation.
The same grant rule applies: you cannot force a State that carries a permission you do not hold,
and only a superadmin can force a State that grants `admin.states.manage` or change a
superadmin's State. The forced State is shown on the State page and on the account panel.

- **Superadmin** bypasses everything. Keep it to two or three trusted people. A superadmin makes
  or unmakes others on **Admin → Users**; nobody can remove their own superadmin there.
- The very first superadmin has to be made in the database:
  `UPDATE accounts SET is_superadmin = TRUE WHERE id = (SELECT account_id FROM characters WHERE character_name = '<name>');`
- Every state change is written to the `audit_logs` table. A database trigger blocks edits and
  deletes of existing rows, so the log can only grow. Read it on **Admin → Audit Log**.

## Users

**Admin → Users** lists every account, searchable by any of its characters (alts too), with
filters for State, group, token problems, default State, no Discord and superadmins. 50 accounts
a page.

| Permission | Gives |
|---|---|
| `admin.users.view` | The directory and every account panel, read-only |
| `admin.users.manage` | The actions below (and the view) |
| `admin.audit.view` | **Admin → Audit Log** |
| `groups.members.manage` | Add and remove members of any group |
| `states.members.manage` | Force or clear a pilot's State |

An account panel shows:
- its characters, with token status, organisation scopes EVE has not granted, and switched-off categories
- its State and the rule that gave it
- its groups and pending requests
- its Discord link and the last sync error
- active sessions and the last sign-in
- its history from the audit log

**Actions,** each written to the audit log with who did it:
- change the main (the State, groups and home pages follow)
- add to or remove from a group (only groups its State may join; a manual add is kept if the State later changes)
- force a State, or clear that override, when the account also holds `states.members.manage` or `admin.states.manage`
- re-check the State now
- re-sync Discord
- sign out everywhere

Pilots can also change their own main on **Characters → Make main**.

Blacklisting is on **Admin → Blacklist**: blacklisted characters can't sign in.

## Audit log

**Admin → Audit Log** shows every entry, newest first, 50 a page. Filter by action (or every
action of a kind, such as all group actions), by date, by text in the IDs and details, or by
account. From an account panel, **Full history** opens the log filtered to that account. That
filter covers what was done to it, what it did, its characters, and group changes about it.
Entries whose actor shows as "Sovrel" were made by Sovrel itself, or by an account that has since
been deleted.

## Admin MFA (passkeys and authenticator app)

**Security** (under Personal) lets anyone add a second factor to their account:

- **Passkeys and security keys:** a YubiKey or other key, Windows Hello, Touch ID, or a passkey
  in a phone or password manager. Needs Sovrel on https (`PUBLIC_URL`); plain `http://localhost`
  works for development.
- **Authenticator app:** a 6-digit code (Aegis, Google Authenticator, 1Password and so on). The
  secret is sealed with the vault key, like ESI tokens.

Before a dangerous change, Sovrel asks the person to confirm with a factor, and the confirmation
lasts 5 minutes for that browser session. The check is on the server: the API answers
`401 step_up_required:<level>:<action>` and the web app shows a "Confirm it's you" dialog.

| Needs a passkey or security key | Needs any factor |
|---|---|
| Granting or removing superadmin | Blacklisting and lifting (accounts and entries) |
| Tunnel setup and removal | The Discord webhook and the alliance sheet link |
| OIDC signing-key and client-secret rotation | Deleting an OIDC client |
| Emergency revoke of every ESI grant | The organisation's scope categories |
| Turning **Require MFA for admin actions** on or off | Adding or removing your own factors (once you have one; a passkey once you have a passkey) |

**The first factor** needs a recent EVE sign-in: if the last one was more than 10 minutes ago,
sign out, sign in again, and add it straight away. This stops someone with a copied session from
adding their own factor.

**Rolling it out.** At first, someone with no factor isn't stopped; superadmins see a reminder
banner. Keep this short: until the switch is on, the step-up actions are open to a copied
session of anyone without a factor. Once every admin has added a factor (superadmins a passkey),
a superadmin turns on **Security → Require MFA for admin actions** (stored as `admin_mfa_required`).
From then on, anyone without the right factor is refused those actions, including blacklist
managers and OIDC admins, and a superadmin can't remove their last factor.

**Five wrong codes or keys in 15 minutes** lock that account's confirmations for 15 minutes
(`mfa.locked` in the audit log). It unlocks by itself.

**Lost every key?** On the server, remove that account's factors by its main character's name:

```bash
docker compose exec sovrel core-api mfa-reset "Main Character Name"
```

It writes `mfa.reset` to the audit log. The person then signs in with EVE again and adds a new
factor. Check who is asking before you run it: it is the way around MFA for that account.

Audit log entries: `mfa.enrolled`, `mfa.removed`, `mfa.step_up` (with the action it was for),
`mfa.locked`, `mfa.counter_regressed` (a security key's counter went backwards: possibly a
cloned key; remove that key), `mfa.required_changed` and `mfa.reset`.

## Local admin account

An optional superadmin that signs in without EVE, for when EVE sign-in is down or no EVE
superadmin can sign in. There is none until you make one. It has no characters, can't link
Discord, can't sign in to outside apps, and doesn't show in Users. It can open every admin
page, and every action it takes is in the audit log under its username.

Make it on the server (one per install):

```bash
docker compose exec sovrel core-api admin init
```

It asks for a username and a password (at least 15 characters), shows a QR code for an
authenticator app, checks one code from the app, then prints ten recovery codes. Store the
recovery codes offline, away from the password: they are shown once. `PUBLIC_URL` must be
`https` (or a loopback address on a test install).

Sign in at `/admin-login` with the username, password and a code from the app. A recovery code
works in place of the app code, once each; that session can only add a new passkey or
authenticator under **Security** until it does. Sessions last at most 8 hours and end after
15 idle minutes. Every admin action that asks for a second factor asks the local account too,
with no grace period. **Security** also makes new recovery codes (the old ones stop working).

Five failed sign-ins for a username, or twenty from one address, in 15 minutes lock sign-in for
15 minutes. The page shows the same message either way.

On the server:

| Command | What it does |
|---|---|
| `core-api admin status` | Shows the account, its factors and unused recovery codes |
| `core-api admin disable` | Stops sign-in and ends its sessions |
| `core-api admin enable` | Turns it back on; asks for a code from its authenticator app |
| `core-api admin password` | Sets a new password and ends its sessions |
| `core-api admin reset-mfa` | Removes its passkeys and authenticator, makes a new authenticator and new recovery codes |
| `core-api admin recovery-codes` | Prints new recovery codes; the old ones stop working |

Run them with `docker compose exec sovrel …`. Anyone who can run these can take over the
install, the same as anyone with database access. Audit log entries: `local_admin.created`,
`.enabled`, `.disabled`, `.login`, `.recovery_used`, `.locked`, `.password_changed`,
`.mfa_reset` and `.recovery_codes`. Rows from the server command show "the server command line"
as who did it.

## Tunnel

**Admin → Tunnel** (superadmins only) creates the Cloudflare tunnel and its DNS record; see
[Installation, Option A](Installation.md#option-a-cloudflare-tunnel-no-open-ports).
`cloudflared` is a separate container. This page does not start it, and it does not show the
connector's log.

- **Create** stores the Cloudflare API token, sealed with the vault key, and shows the
  connector token once without storing it. Put the connector token in
  `CLOUDFLARE_TUNNEL_TOKEN` and run `docker compose up -d`. The public hostname's service is
  `http://sovrel:8080`.
- **Change** moves the tunnel to another hostname. Leave the token empty to use the stored one,
  or paste a new token to replace it (for example after rolling the token at Cloudflare). Copy
  the new connector token into `CLOUDFLARE_TUNNEL_TOKEN`.
- **Remove** deletes the tunnel and its DNS record at Cloudflare with the stored token, and
  deletes the stored token. If Cloudflare refuses part of it (a connection is still up, or the
  token was revoked), the page lists what is left to delete by hand. Stop the connector first
  with `docker compose stop cloudflared`. There is no button that turns the connector off from
  inside Sovrel.
- **Rotating the vault key** moves the stored API token to the new key when Sovrel starts
  ("Cloudflare API token re-sealed with the new vault key" in the log). If the key it was
  sealed with is removed first, the page asks for the token again.
- Restart the connector with `docker compose restart cloudflared`.

Every change is in the audit log (`tunnel.*`). With `CLOUDFLARE_TUNNEL_TOKEN` set (the connector
token, the long `eyJ...` string, not the tunnel id), the page stays read only; change the
tunnel in the Cloudflare dashboard instead. The public hostname's service must be
`http://sovrel:8080`.

## Emergency revoke

**Admin → Emergency** (permission `admin.emergency.revoke`; a superadmin has it without a
grant) revokes ESI refresh tokens at CCP, wipes the stored ciphertext, ends every Sovrel
session and every OIDC access and refresh token, and can turn maintenance mode on. The
confirmation phrase is on the page. One pilot can be revoked from the same page, and banning
a pilot does that pilot's revoke before the local token is wiped. See
[the incident runbook](../security/incident-runbook.md). Access tokens CCP has already issued
keep working for about 20 minutes. A row that fails at CCP is still wiped here, so it cannot
be retried; reset the EVE application if those grants must die.

**Connected but the site shows an error:** check that `PUBLIC_URL` is the tunnel's address (the
page warns if not), and that no other tunnel in your Cloudflare account serves the same hostname.
