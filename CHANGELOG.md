<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Changelog

## v0.5.0 (2026-12-12)

### Upgrading from v0.4.0

This release moves PostgreSQL from 17 to 18 and switches Compose to the signed release image, so
follow these steps in order. Operations → Upgrading has the details.

1. **Back up first:** `docker compose exec backup backup.sh now`. Two migrations (0051 add-on
   jobs, 0052 add-on reads) run automatically at start.
2. **Check out `v0.5.0`** (`git fetch --tags && git checkout v0.5.0`). Its `docker-compose.yml`
   pulls the signed image instead of building Sovrel: verify it with `cosign verify` and put the
   digest in `SOVREL_IMAGE` in `.env` (Installation, step 2). If you made a
   `docker-compose.override.yml` to run the signed image on v0.4.0, delete it.
3. **Move the database to PostgreSQL 18 before starting:** `scripts/upgrade-postgres.sh run`.
   Then `docker compose up -d` (add `--profile caddy` if you use it). More below.
4. **New optional settings in `.env`:** `SOVREL_IMAGE` (step 2) and `TRUSTED_PROXIES_EXTRA` (a
   proxy of your own on the host). Nothing else needs changing.

- **Buyback: only `ops.buyback.manage` holders run programs now.** Page leaders no longer can
  without it. Grant *Run buyback programs* through a group to whoever should run them.
- **Add `esi-search.search_structures.v1` to your EVE application** (developers.eveonline.com)
  so managers can search stations and structures for buyback programs.
- **PostgreSQL moves from 17 to 18, and this needs a manual step.** Check out the release, then
  run `scripts/upgrade-postgres.sh run` **before** `docker compose up -d`. It dumps the database,
  keeps the Postgres 17 data in the volume for a rollback, restores into Postgres 18 and checks
  every table's row count. The 18 image refuses to start on 17's data, so starting first loses
  nothing; run the script then. See Operations → Upgrading PostgreSQL. The `pgdata` volume is now
  mounted at `/var/lib/postgresql`, the 18 image's layout.
- A self-hosted CI runner needs a `postgres-18` data folder (docs/security/ci.md).

### New

- **The IT page.** Admin → System Health is now **Admin → IT**. Besides what it showed before,
  it lists the background job queue (waiting, retrying, running and failed jobs per queue) and
  each failed job's last error, with a **Retry** button. It shows the database schema version and
  the last EVE static data check, and can check for new static data now, re-check every linked
  pilot's Discord roles, and turn maintenance mode on or off. A **Host commands** section lists
  the server commands for logs, backups, updates and accounts, ready to copy. Each action has its
  own permission: `it.retry_job`, `it.trigger_sde_import`, `it.trigger_discord_sync` and
  `it.maintenance_mode` (Access Control). Superadmins have them all; reading the page is still
  `admin.system.view`. See Operations → The IT page.
- **Buyback Programs.** Management → Buyback Programs lists the programs you run and starts new
  ones. Each program has its own page: ISK bought in the last 30 days and all time, open quotes,
  problems, ISK per day, top items and top sellers, its quotes and its settings. Operations →
  Buyback is now only for selling.
- **Find stations and structures.** "Where to contract" on a buyback program searches stations
  and the structures the buyback character can dock at, through ESI search. It needs the new
  optional *Find stations and structures* sharing (`esi-search.search_structures.v1`) on that
  character.
- **Add-on jobs and network.** An add-on can run background jobs on a schedule (every minute
  at the shortest, 60 seconds per run) and fetch from the hosts it lists, which the admin
  approves at install: https only, public addresses only, no redirects followed. Each add-on's
  card on Admin → Add-ons lists its jobs with their last and next run; a job that fails five
  times in a row is paused until an admin resumes it. Add-ons built for requests only keep
  working; ones with jobs build for the new `addon-with-jobs` world. The example add-on reads
  EVE's server status. Migration 0051.
- **Add-ons read Sovrel.** An add-on can read the member list (mains, corporations, States,
  groups), borrow ESI tokens like an app, and post to a Discord channel, each only if its
  package asks and the admin approves. Borrowing needs each pilot's agreement: the add-on's page
  asks the first time, and **Connected Services** lists the add-ons a pilot lends to, with a
  **Stop lending** button. An add-on's categories count for automatic scope levels. Admins set
  its Discord channel (a webhook) on its card. Migration 0052.
- **Add-on author kit.** `sovrel-addon` starts an add-on from a Rust or TypeScript template
  (`new`), builds it, packs and signs it (`pack`, `keygen`), and with `dev` reinstalls it on a
  local Sovrel at each save while printing its log. Install it with
  `cargo install --git https://github.com/Thrainkrilleve/Sovrel sovrel-addon`; `core-api addon`
  runs the same commands. The new wiki page **Writing add-ons** covers every host call, the
  limits and publishing. A second example, **Kill feed**, shows the organisation's kills from
  zKillboard on a page and posts new ones to Discord.

### Fixed

- **Buyback pricing no longer hangs.** Jita prices were read one item at a time inside the
  request, so a long paste kept "Price it" waiting for minutes and past Cloudflare's 100-second
  timeout. Prices are now read eight at a time, every page of orders is read, and the request
  answers within about 40 seconds: items still waiting are listed, and pressing **Price it
  again** finishes them, since every price that arrived is kept.
- **Buyback contract checks carry on past a bad contract.** One contract whose items ESI
  wouldn't return stopped every other quote of the program from being checked, with no message.
  The others are now checked, and the program shows which contract couldn't be read.
- **Buyback opens on a page that runs a program.** The manager form always started on the
  first page in its list, so a program saved for another page (an alliance, say) looked unsaved
  after coming back. The list now also shows which pages run a program.
- **Allowing an add-on later.** A pilot who answered "Not now" on an add-on's consent screen
  can now allow it on **Connected Services**, which lists every add-on that borrows EVE access,
  not only the allowed ones.
- **Guests can't list add-on consents.** `/api/v1/me/addon-consents` was open to Guests, who
  could see which add-ons the organisation runs and what EVE access they borrow. It is closed to
  them now.
- **A loan is cached only once it is recorded.** For add-ons and apps alike, a lent ESI token
  went into the cache before the loan and its audit entry were saved; now it is cached after.
- **Compiled add-on code is kept only for installed add-ons.** Packages under review, and the
  code an update replaces, no longer stay in memory.
- **Host calls stop at the call's deadline.** Every host call an add-on makes (fetch, Discord,
  storage, Sovrel reads, ESI loans) is cut off when the request's 5 seconds or the job's 60
  seconds run out. Before, a slow `fetch` could hold a request for about 15 seconds.
- **Add-on calls to ESI share Sovrel's error budget.** `fetch` to `esi.evetech.net` is refused
  while 50 or fewer of ESI's 100 errors a minute are left, and its answers (and any 420) update
  Sovrel's tracker. Sovrel's own calls keep going down to 10.
- **Settings Compose dropped.** `HSTS_INCLUDE_SUBDOMAINS` and the four `OIDC_*_PER_MINUTE`
  limits in `.env` never reached the container. Compose passes them now.
- **A proxy of your own on the host.** `TRUSTED_PROXIES_EXTRA` in `.env` adds its address to
  the proxies Compose trusts; before, its forwarding headers were ignored.
- **Vite dev server.** It proxied `/oauth2`, which matches no route. It now proxies the OIDC
  endpoints, `/discord` and `/.well-known`.
- **Release notes always carry the image digest.** When a release for the tag already exists,
  the release workflow adds the digest to it instead of making a second, draft release.

### Changed

- **Compose runs the signed release image.** `docker-compose.yml` no longer builds Sovrel: it
  pulls `ghcr.io/thrainkrilleve/sovrel` at the release tag, or the image in `SOVREL_IMAGE`,
  which should be the digest checked with `cosign verify`. Only the small `cloudflared`
  connector is still built locally. `.env.example` is laid out for Compose, with the settings
  for running `core-api` outside Docker in a development section.
- **Admin → Tunnel keeps the Cloudflare API token.** It is stored sealed with the vault key,
  moved to the newest key at startup after a vault key rotation, and replaced whenever a new
  one is pasted. Changing the hostname or removing the tunnel no longer asks for it again. The
  connector token is still shown once and not stored.

- **The Alliance Auth exporter is MIT.** `integrations/allianceauth` (`aa-sovrel-export`) is now
  under the MIT license, because it runs inside Alliance Auth beside plugins whose licenses
  can't be combined with AGPL code. Sovrel itself stays AGPL-3.0-only. The exporter's README
  says it is unofficial (help through Sovrel's issues), and that large installs should use the
  `sovrel_export` command rather than the download button.

## v0.4.0 (2026-12-10)

### Upgrading from v0.3.0

- **Back up first.** Six migrations (0045 to 0050) run automatically at start: the Alliance
  Auth import, smart groups, scopes follow features, add-ons, apps in the menu and custom
  menus.
- Then `docker compose up -d --build` (or pull `ghcr.io/thrainkrilleve/sovrel:v0.4.0`).
- **Guests see less.** Pilots in the default State (Guest) now reach only their own pages and
  recruitment. If you relied on Guests seeing Home, groups or timers, move those pilots into a
  member State.
- **Scope levels become Automatic.** Categories you set by hand keep their level; the rest
  follow the modules and apps that are on. Check Admin → Organisation after upgrading.
- No new settings in `.env`.

### New

- **Custom menus.** Pilots can arrange their own menu with **Customize menu**: reorder
  sections and pages, move a page or app to another section, hide pages and pin favourites to a
  **Favourites** section at the top. Admins set the organisation's default on Admin →
  Organisation → **Default menu**. A layout only arranges the menu; it never changes who may
  open a page.
- **Add-ons, first version.** Admin → Add-ons installs add-ons from a package file or an https
  address. Each runs as WebAssembly in a sandbox with time, memory and storage limits, and has
  its own API at `/api/v1/addons/<slug>/`, its own storage and its own permissions in Access
  Control. The install screen lists what it asks for in plain words and checks its Ed25519
  signature (the key is remembered; a new key needs accepting). Installing needs
  `admin.addons.manage` and a passkey. `core-api addon keygen` and `core-api addon pack` build
  and sign packages; `examples/addons/hello` is an example.
- **Add-on pages.** An add-on can add pages to the menu (in the section it names, under the
  page's own permission). They open inside Sovrel in a sandboxed frame that can't read
  Sovrel's cookies or pages and has no network; the page talks to its add-on's API through a
  small bridge (`/addon-ui/sovrel-addon.js`: `call`, `me`, `theme`, `navigate`, `resize`).
  Jobs, network access and reading Sovrel come next.
- **Scopes follow features.** EVE scope categories are now **Automatic** by default: a module
  that's on or an app that borrows a category makes it Requested, and it drops back to Optional
  when nothing needs it. Levels set by hand stay as set. Admin → Organisation shows what needs
  each category.
- **Module switches.** Structures and timers, Fleets and PAPs, Doctrines, SRP and Buyback can be
  turned off on Admin → Organisation. Off hides the pages and refuses the API; the data stays.
- **Add an app from its address.** Admin → OIDC Clients reads an app's
  `/.well-known/sovrel-app.json` manifest and fills in the client. A one-time setup link hands
  the app its client id and secret (`POST /ext/v1/app-setup`). **Update from app** shows what
  the manifest changed before you save.
- **Apps in the menu.** Apps that sign in with Sovrel now appear in an **Apps** section of the
  menu for the pilots their access rules let in, and open in a new tab. Each app has an address
  members open (from the manifest's `url`, or the site behind its first redirect URI) and a
  **Show in members' Apps menu** switch for bots and background services. Guests see none.
- **Import from Alliance Auth** (Admin → Import, superadmins). Export with the read-only
  `aa-sovrel-export` app or its script (`integrations/allianceauth/`), upload the file, read the
  preview, choose which Sovrel permissions stand in for AA's, then apply. Brings accounts,
  characters (matched by owner hash), States (AA's replace Sovrel's), groups, memberships,
  group requests and Discord links; importing a newer export later adds only what is new. No
  ESI tokens: pilots sign in and share their categories again. Migration 0045. See
  [Alliance Auth import](docs/design/aa-import.md).
- **Smart groups.** A group can have rules: a character in a corporation, alliance or faction,
  every character fully shared, in (or not in) another group, in a State, PAPs in the last N
  days, Discord linked. **Automatic** groups are filled by their rules; other groups with rules
  need them to pass to join or be approved. A member who stops passing gets 0 to 30 days of
  grace, then leaves; members added by hand stay and are flagged. Rules are edited under
  Access Control → Groups, with a preview. The Alliance Auth import brings Secure Groups over
  as rules. Migration 0046. See [Smart groups](docs/design/smart-groups.md).

### Changed

- **Guests see only their own pages and recruitment.** A pilot in the default State (Guest),
  unless a superadmin, now reaches only Overview, Characters, Services, Security and
  Recruitment. Everything else (Home, Groups, SRP, timers, fleets, doctrines, buyback and every
  management page) is hidden and refused by the server, and Guests hold no permissions, even
  from a group they're in. Moving into a member State opens the rest on the next request.

## v0.3.0 (2026-12-10)

### Upgrading from v0.2.1

- **Back up first.** Twelve migrations (0033 to 0044) run automatically at start: the local
  admin account, structures, timers, holding corporations, fleets, doctrines, SRP, buyback,
  the fit simulator's data file, the ESI token loan, and recruitment with the HR snapshot.
- Then `docker compose up -d --build` (or pull `ghcr.io/thrainkrilleve/sovrel:v0.3.0`).
- **Consent version 4.** The privacy policy now covers the HR snapshot. If your `.env` sets
  `CONSENT_POLICY_VERSION`, raise it to 4; pilots accept the policy again at their next
  sign-in.
- **New `backup` service** in Docker Compose: daily dumps into `BACKUP_DIR` (`./backups` by
  default). Copy that folder off the server. Optional settings in `.env.example`.
- **Outbound HTTPS to `registry.npmjs.org`** for the fit simulator's data file, fetched with
  the SDE. Without it, fits show no stats; everything else works.
- **Cloudflare Web Analytics:** if it is on for your domain, its injected script is blocked by
  Sovrel's Content Security Policy and shows as console errors. Turn off its automatic setup.

### New

- **Recruitment and applications.** A corporation's leaders write a recruiting page (headline,
  about us, requirements) with their own questions, and pick a recruiter group. Open pages are
  listed at `/join` and on the sign-in page; pilots apply with a character and follow their
  applications under **Recruitment**. Leaders and recruiters review under **Management →
  Applications**: claim, approve, reject, keep a private note, and open the applicant's account
  and report while the application is open. HR and superadmins see every corporation.
- **HR snapshot.** If a pilot with an application switches a category off, Sovrel keeps a
  read-only copy of what it held (at most 5,000 rows per table) for the people who may read
  their account, shown on the **HR snapshot** tab. The pilot never sees it; it is deleted when
  the category is shared again or after the report retention (180 days by default). The
  privacy policy says so, so the consent version is now **4**: if your `.env` sets
  `CONSENT_POLICY_VERSION`, raise it to 4 and pilots accept the policy again at their next
  sign-in. Migration 0044. See [Recruitment](docs/design/recruitment.md).
- **Fit simulator.** Each doctrine fit shows its ship stats: DPS and volley, EHP and
  resistances, capacitor, speed and align time, targeting and lock times, and CPU, powergrid
  and calibration use. Pick *All skills V* or one of your characters to see the fit with their
  real skills, plus anything they couldn't fit. Turn each module off, on, running or
  overheated (Bastion and siege modules too), pick the ammo or script in each module, and
  choose how many drones or fighter squadrons are out; the stats follow. Shield boost, armour
  and hull repair and passive shield recharge show in HP/s and EHP/s. Fits read from the game
  load the ammo in their cargo and keep their drones and fighters in their bays. Uses EVEShip.fit's dogma engine (MIT); the
  server fetches its data file (`@eveshipfit/sde` from the npm registry) with the SDE, so
  allow outbound HTTPS to `registry.npmjs.org`. Migration 0042. See
  [Operations → Doctrines and fittings](docs/wiki/Operations.md#doctrines-and-fittings).
- **ESI token loan for apps.** An app that signs in with Sovrel can borrow a short-lived EVE
  access token for a pilot's character (`POST /ext/v1/esi-token`), so it needs no EVE
  application of its own. Admins tick the categories on the app in **Admin → OIDC Clients**;
  pilots agree on the consent screen; only categories a character shares are lent, narrowed
  at EVE SSO to those scopes, never a refresh token. **Connected Services** shows what each app
  borrowed. Userinfo also gains `character_id`, `character_name`, `characters` and
  `app_access`, the claims Wormies reads. Migration 0043. See [ESI token loan](docs/design/esi-token-loan.md).
- **Ship replacement (SRP).** **My SRP** lists your characters' losses from the last 30
  days to claim, or takes a pasted killmail link, tied to a fleet or to the corporation or
  alliance that should pay. **SRP Payouts** lets leaders and `ops.srp.approve` holders approve
  with an amount or reject with a reason, mark claims paid in batches, and export the payment
  list. See [Operations → Ship replacement](docs/wiki/Operations.md#ship-replacement-srp).
- **Buyback.** Operations → Buyback. Leaders and `ops.buyback.manage` holders run a program
  for a page: a buyback character, a location, a share of Jita buy and a quote time. Pilots
  paste items, get a quote priced from the best Jita 4-4 buy orders, and contract to the
  buyback character with the quote's code; Sovrel checks the contract's price and items and
  marks it matched or flags the problem. See
  [Operations → Buyback](docs/wiki/Operations.md#buyback).
- **Doctrines and fittings.** Operations → Doctrines. Pilots with `ops.doctrines.manage` and
  leaders post doctrines for a page and add fits from an EFT paste or their saved fittings in
  game. Pilots copy a fit, save it to their own fittings in game, and see which of their
  characters can fly it and what skills are missing; leaders see who can fly it. Add
  `esi-fittings.read_fittings.v1` and `esi-fittings.write_fittings.v1` to your EVE
  application. See [Operations → Doctrines and fittings](docs/wiki/Operations.md#doctrines-and-fittings).
- **Fleets and PAPs.** Operations → Fleets & PAPs. FCs (`ops.fleets.manage`) and leaders
  create a fleet for a page; members see it. PAPs come from the FC's EVE fleet (tracked every 5
  minutes, the FC shares the new **Fleet command** category and is fleet boss) or from a PAP
  link pasted in fleet chat. Pilots see **My PAPs**; leaders see who was there and
  **Statistics** per pilot, corporation and fleet type, with a CSV export. Add
  `esi-fleets.read_fleet.v1` to your EVE application. See
  [Operations → Fleets and PAPs](docs/wiki/Operations.md#fleets-and-paps).
- **Reminders for Requested categories.** When Admin → Organisation sets a category to
  Requested, pilots see a card on Home and Characters listing what each character hasn't
  shared yet, with **Share** (one EVE sign-in) and **Not now**. Members & Compliance gets a
  column per Requested category (granted, no answer, declined, switched off, no token), a
  **No answer** filter, and the same columns in the CSV export. See
  [Operations → Consent and pilot data](docs/wiki/Operations.md#consent-and-pilot-data).
- **Languages.** The web app has a language menu (footer, and the sign-in screen). It starts in
  the language you picked, then your browser's language, then English. German, Russian and
  Chinese (Simplified) are the first other languages, on the menus, sign-in and the timer board; other
  pages are still English. Dates,
  numbers and countdowns follow the language; EVE time stays UTC. The docs have a language
  switcher too, with the home page in German, Russian and Chinese. Translators: Sovrel is on
  [Weblate](https://weblate.thrainkrill.space/engage/sovrel/); see
  [Languages](docs/design/i18n.md#translating-in-weblate).
- **Share several EVE categories with one sign-in.** On Characters, tick every category you
  want to share for a character, then press **Share N with one EVE sign-in**: one screen lists
  them and one EVE sign-in asks for all of them, instead of one sign-in per category.
  **Turn all on** and **Turn all off** switch every category for a character at once (turning
  all on ends in one sign-in for whatever isn't shared yet). A character page with several
  unshared sections has a **Share all** button. Admins can set every category to Off, Optional
  or Requested at once on Admin → Organisation. See
  [Operations → Consent and pilot data](docs/wiki/Operations.md#consent-and-pilot-data).
- **Automatic database backups.** A `backup` service in Docker Compose backs the database up
  daily (03:00 UTC, kept 14 days, into `./backups`), checks each backup and never deletes the
  last good ones. System Health shows the last good backup and warns when backups fail or
  stop. Copy the folder off the server. See [Operations → Backups](docs/wiki/Operations.md#backups).
- **Local admin account.** An optional superadmin that signs in without EVE, for when EVE
  sign-in is down or no EVE superadmin can sign in. Make it with
  `docker compose exec sovrel core-api admin init`: username, password, authenticator app and
  ten recovery codes. Sign in at `/admin-login`. It has no characters, sees only admin pages and
  Security, and always needs a second factor for dangerous actions. `core-api admin` also has
  `status`, `disable`, `enable`, `password`, `reset-mfa` and `recovery-codes`. Migration 0033
  adds its tables at start. See
  [Operations](docs/wiki/Operations.md#local-admin-account).
- **Structures** (Operations → Structures). Leaders connect a corporation with a Station
  Manager or Director character; Sovrel lists its Upwell structures with state, reinforcement
  timers, fuel and services, and keeps 90 days of structure notifications. With a Discord
  webhook set, attacks, reinforcements and fuel under 7, 3 and 1 days are posted there.
  Migration 0034 adds the tables. **Add `esi-corporations.read_structures.v1` to your EVE
  application** before connecting. See [Operations](docs/wiki/Operations.md#structures).
- **Timer board** (Operations → Timer Board). Structure and sovereignty timers for your
  corporation, alliance and coalition, each posted for one page and seen only by that page and
  the pages under it. Pilots with `ops.timers.manage` add timers for their own pages, leaders for
  the pages they lead; a time can be typed as EVE shows it (`1d 4h 30m`) or as EVE time.
  Reinforced, anchoring and unanchoring structures connected under Structures add their own
  timers, and so do reinforcement notifications for skyhooks, sovereignty hubs, customs offices
  and mercenary dens. Leaders set a Discord webhook per page: new timers are posted as they're
  added, with reminders at the times the page picks (24 h to 5 min before, an hour by default)
  and an optional `@here`, `@everyone` or role ping (picked from the Discord server's roles when
  the Discord bot is set up). Migrations 0035 and 0036 add the tables. See [Operations](docs/wiki/Operations.md#timer-board).

- **Holding corporations.** A corporation's CEO, directors or leadership group add the
  corporations it keeps outside the alliance on its Home page. Only that corporation's leaders
  see them, alongside their own wallets, structures and members. Alliance and coalition pages
  leave them out, and being in one gives no access. Timers from their structures go to the
  corporation's board. Migration 0037 adds the column. See
  [Operations](docs/wiki/Operations.md#holding-corporations).

### Fixed

- Updated `p521` for RUSTSEC-2026-0662. Only the passkey library uses it, to verify
  signatures; Sovrel never signs with a P-521 key.
- **HR Audit Queue** no longer fails (500) when it lists an applicant nobody has claimed.
- The sign-in page no longer asks Google for fonts that the Content Security Policy blocked
  anyway; pages use system fonts as before.
- The startup warning about requests without a client IP sharing one rate-limit bucket no
  longer shows on every start. Sovrel still warns when `TRUSTED_PROXIES` isn't set, or when a
  request really arrives without a client IP.

### Changed

- **Collapsible sidebar sections.** Click a section heading (Personal, Operations, Management,
  Admin) to fold it away. Each pilot's choice is remembered in this browser, and the section
  holding the page you're on always stays open.

## v0.2.1 (2026-12-08)

### Upgrading from v0.2.0

- **Check `.env` has `EVE_CLIENT_SECRET` and `PUBLIC_URL`.** Both are now required; Sovrel and
  Docker Compose stop at startup and name the missing one. Installs that followed the
  Installation guide already set both.
- Then `docker compose up -d --build` (or pull `ghcr.io/thrainkrilleve/sovrel:v0.2.1`). One
  new table (`scope_answers`, migration 0032) is added automatically at start.
- **Sign-in now asks EVE only for identity and corporation roles.** Tokens pilots already have
  keep what they share. New pilots and new alts share other categories from the pages that
  need them. Check Admin → Organisation: a saved list became Requested (listed categories) and
  Optional (the rest).
- Optional: `UPDATE_CHECK=off` in `.env` if this server shouldn't ask GitHub for new releases.

### New

- **Update notice.** System Health shows the version this server runs and, once a day, checks
  GitHub for the latest Sovrel release. When a newer one is out it says so and links the
  release notes. Nothing about the install is sent; `UPDATE_CHECK=off` stops the check. See
  [Telemetry → Update check](docs/wiki/Telemetry.md#update-check).
- **A smaller sign-in.** Signing in asks EVE only for identity and corporation roles. Every
  other category is shared per character from the section that needs it (or from Characters),
  after a short screen for that one category. EVE's page must be answered with that same
  character. A later sign-in keeps what a character already shares. Pilots can answer
  **Not now**. HR applications still ask for everything. See
  [Scope model](docs/design/scope-model.md).
- **Category levels.** Admin → Organisation sets each category to Off, Optional or Requested,
  instead of a sign-in list. A saved list carries over: listed categories become Requested,
  the rest Optional.

### Changed

- `EVE_CLIENT_SECRET` and `PUBLIC_URL` are now required. Sovrel and Docker Compose stop at
  startup and name the missing setting.
- The app's logo and name read "S" and "SOVREL" (they still said "N" and "EVE SOVREL").
- Docker Compose passes `TELEMETRY_URL` through, so `TELEMETRY_URL=off` in `.env` works there.
- Admin → OIDC Clients has Copy buttons for the client ID and a new secret.
- Release images build each platform on a native runner instead of emulating arm64, so a
  release takes minutes instead of about an hour.
- The image builds the web UI once instead of once per platform, and keeps a separate build
  cache per platform.
- The telemetry Worker serves only on its custom domain (`workers_dev = false`).

### Docs

- Wider pages and roomier tables on the docs site.
- Getting Help links GitHub issues, and the security policy for vulnerabilities.
- New screenshots.
- `BIND_ADDR`: the documented default is now the real one, `127.0.0.1:8080`.

## v0.2.0 (2026-12-07)

### Upgrading from v0.1.0

EVE Nexus is renamed Sovrel. This is a fresh start: create a new database and a new `.env`
from `.env.example`; the database, roles, Compose project, cookies, token prefixes and
settings are all renamed.

- **Start from a new database.** The database is now `sovrel`, owned by `sovrel_owner`, and the
  app connects as `sovrel_app`. Migrations were edited once for the rename, so a v0.1.0 database
  won't start. Stop the old stack (`docker compose down`), then `docker compose up -d --build`:
  the renamed Compose project starts on new volumes ([Installation](docs/wiki/Installation.md)).
- **Make a new `.env`** from `.env.example`. Settings that started with the old name now start
  with `SOVREL_` (`SOVREL_DOMAIN`, `SOVREL_PORT`, …). `CONSENT_POLICY_VERSION` defaults to `3`.
- **The Compose service is `sovrel`.** If you use a Cloudflare Tunnel, set the public hostname's
  service to `http://sovrel:8080`.
- **Everyone signs in again, and outside apps need new client IDs and secrets.** Cookies and
  token prefixes (`svc_`, `svs_`, `svat_`, `svrt_`, `svcd_`) changed.
- The image is now `ghcr.io/thrainkrilleve/sovrel`.

### New

- **Read API v1 for outside apps.** `GET /ext/v1/me`, `/ext/v1/me/groups` and
  `/ext/v1/me/characters` with an OIDC access token, and a new `characters` scope. Unknown
  `/ext` paths answer a JSON 404. See [Read API](docs/design/read-api.md).
- **Privacy policy page** at `/privacy`, readable without signing in. The sign-in screen links
  to it and says that continuing means agreeing to it.
- **Opt-in telemetry** now has a working default receiver. It stays off until a superadmin turns
  it on. See [Telemetry](docs/wiki/Telemetry.md).

### Changed

- **Background-check reports are kept after a category is switched off.** Sovrel still deletes
  the data itself and stops new checks on it, but findings already made are kept as a record
  until the retention window ends (180 days by default, at most a year).
- **The "Who sees it" line for background checks is fixed:** leaders can read a report unless the
  pilot holds a higher post than they do.
- **The Security page says plainly** that "MFA required" needs a passkey or security key on your
  own account, and that an authenticator app is optional. The switch stays greyed out until you
  have one.

### Fixed

- An authenticator code now counts as proof on a sign-in that had never proved a second factor.
  Before, the code was accepted but forgotten, so an account with only an authenticator app
  couldn't add a passkey.

### Docs and project

- Docs site home rewritten. Install commands fixed (`POSTGRES_APP_PASSWORD`, the owner role for
  the superadmin, backup and restore commands). Requirements list Docker and the optional
  outbound hosts.
- Governance, code of conduct, architecture and assurance case documents; a coverage workflow;
  OpenSSF Best Practices passing badge; Scorecard on pull requests.

## v0.1.0 (2026-12-06)

First public release, as EVE Nexus: a signed multi-arch container image on GHCR with an SBOM
and build provenance.
