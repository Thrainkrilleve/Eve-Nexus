# Sovrel roadmap

Working roadmap for the repository.

## Where things stand (2026-12-12)

- **Released:** [v0.5.0](https://github.com/Thrainkrilleve/Sovrel/releases/tag/v0.5.0): add-ons
  slices 3 to 5 (background jobs and the network; reading Sovrel, ESI loans and Discord posts;
  the `sovrel-addon` author kit and the Kill feed add-on), a hardening pass on add-ons, the
  Alliance Auth exporter relicensed to MIT, Buyback Programs (a page per program, run only by
  holders of *Run buyback programs*, station and structure search) and Buyback fixes. Docker
  Compose with the signed GHCR image is the only supported install, and the Cloudflare API token
  for **Admin → Tunnel** is kept sealed with the vault key. **PostgreSQL moves from 17 to 18:**
  every existing install runs `scripts/upgrade-postgres.sh` once (dump and restore, the 17 data
  kept for a rollback), as the release notes say first. CI guards released migrations, tests the
  upgrade from the last release, and runs that Postgres upgrade end to end. See the
  [changelog](https://github.com/Thrainkrilleve/Sovrel/blob/main/CHANGELOG.md) and
  [keeping components current](#keeping-components-current-added-2026-12-11).
  Before it, [v0.4.0](https://github.com/Thrainkrilleve/Sovrel/releases/tag/v0.4.0): add-ons
  installed inside Sovrel (a WebAssembly sandbox, signed packages, their own API, storage and
  pages), custom menus, apps in the menu, apps added from their manifest, scopes that follow
  features with module switches, smart groups, the Alliance Auth import (slice 1: identity,
  and smart groups) and the Guest lockdown.
  Before it, [v0.3.0](https://github.com/Thrainkrilleve/Sovrel/releases/tag/v0.3.0): Phase 4
  operations (structures, timer board, fleets and PAPs, doctrines with a fit simulator, SRP,
  buyback), holding corporations, the ESI token loan for apps, recruiting pages and
  applications with the HR snapshot, a local admin account, automatic backups and languages.
  Before it, [v0.2.1](https://github.com/Thrainkrilleve/Sovrel/releases/tag/v0.2.1): required
  settings checked at startup, a smaller sign-in (each other category is shared when a page needs
  it), an update notice on System Health, `TELEMETRY_URL` in Compose and faster release builds.
  Before it,
  [v0.2.0](https://github.com/Thrainkrilleve/Sovrel/releases/tag/v0.2.0): the read API for outside
  apps (v1), a privacy policy page, background-check reports kept until retention, MFA fixes and
  a working telemetry receiver. See the [changelog](https://github.com/Thrainkrilleve/Sovrel/blob/main/CHANGELOG.md).
  Each release is a signed container image with an SBOM and build provenance.
- **Next, v0.6.0:** the IT and admin screens ([IT operations](design/it-operations.md): host
  commands and a read-only IT page), tested and polished, then released as v0.6.0.
- **Add-on path proven (2026-12-08):** an outside test app signed in with Sovrel and read the
  read API. It passed the OIDC and read API checklist and a set of "malicious add-on" probes
  (cross-client codes and tokens, forged tokens, scope escalation, redirect tricks, cookie use).
- **Docs moved (2026-12-11):** the documentation site is built with Starlight and published on
  Cloudflare Pages at [docs.thrainkrill.space](https://docs.thrainkrill.space/). Read the Docs
  is closed. The site holds how-to pages only; this roadmap, the designs, decisions and the
  threat model stay in the repository.
- **After v0.6.0:** the rest of the Alliance Auth import (slice 2, app data, and slice 3, held
  history) and the setup wizard, in the
  [build order](#build-order-agreed-2026-12-05). The [scope model change](design/scope-model.md)
  is done: slice 1 shipped in v0.2.1, slices 2 and 3 in v0.3.0.
- **Phase 4 operations, done:** [Structures](design/structures.md) and the
  [timer board](design/timers.md), [fleets and PAPs](design/fleets.md),
  [doctrines](design/doctrines.md), [SRP](design/srp.md) and [buyback](design/buyback.md) are
  built.

## Releases and project health

| Item | Status |
|---|---|
| v0.1.0: multi-arch image on GHCR, signed with cosign (keyless), SBOM and provenance attached, immutable release | Done |
| v0.2.0: read API v1, privacy policy page, reports kept until retention, MFA fixes, telemetry receiver, docs refresh | Done |
| v0.2.1: install and operations fixes (required settings checked at startup, update notice on System Health, `TELEMETRY_URL` in Compose), scope model slice 1 (identity-only sign-in, per-category sharing) and a faster multi-arch release build | Done |
| v0.3.0: Phase 4 operations, holding corporations, ESI token loan, recruitment and the HR snapshot (scope model slices 2 and 3), local admin account, automatic backups, languages | Done |
| v0.4.0: add-ons (slices 1 and 2: runtime, install, pages), custom menus, apps in the menu, app manifests, scopes follow features, smart groups, Alliance Auth import (slice 1: identity, and smart groups), Guest lockdown | Done |
| v0.5.0: add-ons slices 3 to 5 (jobs and network; reading Sovrel, ESI loans, Discord; author kit and Kill feed), add-on hardening, Alliance Auth exporter relicensed to MIT, Buyback Programs and fixes, Docker Compose with the signed image as the only install, the tunnel API token sealed, PostgreSQL 18 with `scripts/upgrade-postgres.sh` | Done |
| v0.6.0: IT and admin screens (host commands, read-only IT page), tested and polished | Next |
| Documentation site built from `docs/` with Starlight, published on Cloudflare Pages at docs.thrainkrill.space (moved from MkDocs and Read the Docs on 2026-12-11) | Done |
| OpenSSF Best Practices: passing badge | Done |
| OpenSSF Best Practices: silver (80% test coverage, reproducible builds, a second maintainer) | Later. Coverage is measured on every push to `main` |
| CI on every PR: Rust and frontend tests, PostgreSQL integration tests, cargo-deny, CodeQL, Trivy, gitleaks, SPDX headers, docs build, API scan (every route refuses without a session or token, plus Schemathesis fuzzing) | Done |
| CI upgrade safety: released migrations can't change, the schema upgrades from the last release, and the PostgreSQL 17 to 18 upgrade runs end to end (old release with data, upgrade, rollback, upgrade again) | Done |

## Phase 1: Identity and data foundation (complete)

| Item | Status |
|---|---|
| EVE SSO login (PKCE, JWKS-verified tokens), sessions, logout | Done, tested live |
| Alt linking (explicit `?link=1`), main character, owner-hash change detection | Done, tested live |
| Sensitive-scope consent with policy versioning | Done, tested live |
| Encrypted token vault (AES-GCM, key rotation, per-character binding) | Done |
| State engine (corp / alliance / faction / standings rules) | Done; managed on Admin → Access Control |
| ESI engine (ETag cache, X-Pages snapshots, shared error-budget tracking) | Done |
| Postgres job queue (priorities, retries, dead-letter) with worker and stale-lock sweep | Done |
| SDE importer (at boot, every 6 h, 15 min retry after failure) and ID-to-name resolution | Done |
| Trusted-proxy / Cloudflare client-IP handling, CSRF origin checks, security headers | Done |
| System Health page | Done |
| Token refresh: daily per token, rotated refresh tokens re-sealed, revoked / transferred tokens flagged and audited | Done, tested live |
| Affiliation re-sync: every character hourly, States re-evaluated on change, so leaving the corp removes access without a new sign-in | Done, tested live |
| Contacts sync: `contact_standings` filled from corp / alliance contact lists every 30 min, so `standing_min` rules can match | Done, tested live |

**Phase 1 is complete.** Every item above is built and has been tested against CCP's live SSO and ESI.

### Phase 1 follow-ups

| Item | Review | Status |
|---|---|---|
| `docker-compose.yml` + `Dockerfile`: Sovrel + PostgreSQL 17 with a `pg_isready` healthcheck, required settings checked up front, pinned image tags, `TRUSTED_PROXIES` set to the edge containers only; `caddy` profile (the Cloudflare Tunnel is built in) | 1.3 | Done; image built and the stack booted from an empty database |
| Sign-in rate limit: 30 requests a minute per client IP on `/sso/*` and `/discord/*`, in every topology | 2.7 | Done, tested live (31st request gets 429) |
| Access-token cache per character until a minute before the JWT `exp`; single flight on a cache miss; the daily sweep still checks every refresh token at CCP | 2.1 | Done (unit tested; no ESI module calls it often yet) |
| Consent withdrawal on Characters; consent records kept and stamped; retention and erasure policy written down (audit entries pseudonymised, not deleted) | 2.4 | Done, endpoint tested live on a test account |
| `AFFILIATION_INTERVAL_MINUTES` (60 to 1440), shown on System Health with the worst case; docs say "within N minutes", not "instant" | 2.2 | Done, tested live |
| Threat model: [docs/security/threat-model.md](security/threat-model.md) | 2.8 | Done |
| Multi-tenancy decided: one database per tenant, federated by OIDC: [docs/decisions/0001-multi-tenancy.md](decisions/0001-multi-tenancy.md) | 2.5 | Done |
| "Compile-time checked SQL": dropped as a claim. Queries are runtime `sqlx::query`, covered by the Postgres integration tests; revisit `query!` with offline mode if schema drift bites | 1.6 | Decided |
| Vault rotation docs: tokens move to the new key on the daily refresh, not only at sign-in | — | Done |
| Setup wizard and baseline benchmarks | 3 | Setup wizard stays last (build order below). Benchmarks stay with Phase 3 |

The default token categories requested at first sign-in will shrink with the scope model
change in the [build order](#build-order-agreed-2026-12-05). A section will ask for the scopes
it needs when a pilot first uses it, instead of one large request up front.

## New items

### UI redesign (not generic)
Replace the current "dark dashboard" look with a distinct visual identity.
- [x] Round 1 (six themed directions): rejected as too gimmicky and still generic
- [x] Round 2, five modern-app directions with dark/light toggle. Also rejected: "looks AI generated"
- [x] Options brief (real CCP art, living map, alliance theming, motion, identity)
- [x] Slice 1 (pilot as hero, ship renders, accent from the corp / alliance logo, motion), built behind a flag and judged with live data
- [x] **Adopted** as the look for every screen; the flag and the old home screen are gone
- [x] Design tokens (colour, type, motion) in `web/src/index.css`: use `bg-surface`, `border-line`, `text-accent`, `bg-accent/12`, never hex values
- [x] Shell, Overview, Characters and System Health use the tokens
- [ ] Every new module ships in the new style (Access Control is the first)
- [ ] Later: slice 2, the living map of New Eden (option 2 in the options brief)

### Languages (added 2026-12-08)
Sovrel and its docs in more than English. See the [design](design/i18n.md).
- [x] Groundwork: message catalogues and a language picker in the web app, translated docs with
  a language switcher, a translation check in CI
- [x] German as the sample language: shell, sign-in, timer board and the docs home page
- [x] Russian: shell, sign-in, timer board and the docs home page (first draft)
- [x] Chinese (Simplified): shell, sign-in, timer board and the docs home page (first draft)
- [ ] Native-speaker review of German, then Russian, French, Spanish and Chinese
- [ ] Convert the remaining pages and formatters
- [ ] Message codes for server errors
- [ ] Save the language with the account
- [x] Weblate for translators, with LibreTranslate suggestions (self-hosted)

### Maps (added 2026-12-08)
Three maps, kept separate: each has its own page, data and permissions.
- [ ] **Pilot map:** where your own characters are, from the Location category.
- [ ] **Corporation / alliance map:** members who share Location, sovereignty, structures and
      timers, for leaders of that unit. Builds on Phase 4 structures and timers.
- [ ] **Wormhole map:** [Wormies](https://github.com/Thrainkrilleve/wormies-beta), a
      WormholeSystems build (MIT) that already runs beside Sovrel. See
      [Wormies](#wormies-wormhole-mapper-added-2026-12-08).
- The New Eden maps may reuse Wormies' map rendering (MIT, kept with its notice) where it
  fits. They stay their own screens; the slice 2 "living map" in the UI redesign is the same
  work as the corporation / alliance map.

### Wormies (wormhole mapper, added 2026-12-08)
Wormies signs in through an outside OIDC provider today (Alliance Auth), reading groups, state,
characters and a permission from the ID token. Sovrel is an OIDC provider, so:
- [x] Sign in to Wormies with Sovrel (tested 2026-12-09 on a Wormies test stack): a
      Sovrel OIDC client for Wormies, with the claims it
      reads (groups, State, characters, a "may use the mapper" permission). Wormies keeps its
      own map data.
- [x] **ESI token loan for apps (decided 2026-12-08, built: [design](design/esi-token-loan.md)).** Apps get ESI access tokens from
      Sovrel through the read API, so Wormies and other apps don't need EVE applications of
      their own. With Alliance Auth a plugin does the same for Wormies. Limits:
      - each app declares the ESI scopes it needs; adding the app grants them
        automatically, and an admin can narrow or widen the list later (see
        [Scopes follow features](#scopes-follow-features-added-2026-12-08));
      - the pilot sees the app's scopes once, on its consent screen; a category the pilot
        doesn't share yet is asked for through the usual share flow. An app only gets
        scopes of categories the pilot shares; switching a category off or revoking the
        app stops it at once;
      - only short-lived access tokens are lent, never refresh tokens;
      - each loan is rate-limited and written to the audit log, and the pilot sees which
        apps borrowed what.
- Later, Wormies may become an installable add-on (build order step 5).

### Scopes follow features (added 2026-12-08)
Too much about scopes is set by hand today. The rule from now on: what's installed decides the
scopes, and an admin only adjusts.

Built 2026-12-10 ([design](design/scopes-follow-features.md)): module switches, Automatic
category levels, app manifests and one-time setup links.

- [x] **Apps declare their scopes.** An OIDC client (and later an add-on) carries the ESI
      scopes it needs. Adding it grants them; no ticking per scope.
- [x] **Modules declare their categories.** Turning a module on (structures, doctrines,
      buyback, Wormies) sets the categories it needs to Requested; turning it off sets them
      back, unless an admin chose a level by hand.
- [x] **Manual override stays.** Admin → Organisation and the app's page show what was set
      automatically and why, and any level or scope can be changed there. A hand-set value
      isn't overwritten by automation.

### Holding corporations (added 2026-12-08)
Corporations often keep a holding corp outside the alliance for structures, assets or ISK.
- [x] **A corporation adds its own holding corps.** A leader of the corporation page adds a
      corporation that isn't in the alliance as its holding corp. It hangs under that
      corporation's page only.
- [x] **Only the corporation that added it sees it.** Its leaders see the holding corp on
      their pages (Members, Corp Wallets, Structures) and can connect its wallet and
      structures. Alliance and coalition pages never include it: their roll-ups, member
      counts and searches leave it out, and their leaders can't open it.
- [x] **No access from being in it.** Membership in a holding corp gives no State or group;
      its pilots get access from their main as today.
- Decided 2026-12-08: the corporation's leaders add holding corps on their own, with no admin
  approval (written to the audit log). Superadmins can see them, as they can see everything.
- Built ([design](design/holding-corps.md)).

### IT wiki (install, troubleshoot, get help)
Documentation for the people who run Sovrel, linked from the Discord help section.
- [x] Wiki: [docs/wiki/Home.md](wiki/Home.md)
- [ ] Create the Discord help forum and tags described in [Getting Help](wiki/Getting-Help.md)
- [x] Publish the wiki: the documentation site, built from `docs/`, at
  [docs.thrainkrill.space](https://docs.thrainkrill.space/)
- [ ] Keep it current: every release that changes setup updates the wiki in the same PR

### Keeping components current (added 2026-12-11)
No install stuck on an old version, and no upgrade that breaks a running service, for every
component: PostgreSQL, Caddy, cloudflared, the backup service, the Sovrel image and its Debian
base. See the [design](design/upgrades.md).
- [x] Dependabot proposes minors and patches; PostgreSQL and Caddy majors wait for a plan
- [x] PostgreSQL 17 to 18 by dump and restore: `scripts/upgrade-postgres.sh` (check, run,
  rollback, forget-old), the 17 data kept in the volume for a rollback. First used by v0.5.0
- [x] That upgrade tested end to end in CI: v0.4.0 on 17 with data, the image built from the
  tree on 18, rollback, upgrade again
- [x] `sovrel update` designed to recreate every service whose image changed, not only Sovrel,
  so a PostgreSQL, cloudflared or Caddy fix in a release actually starts (built with IT
  operations, below; today's manual update already does this)
- [ ] A CI check that every PostgreSQL tag in the repository matches
- [ ] A nightly scan of the released images, and a patch release when a fix is out
- [ ] Publish the cloudflared image, signed, instead of building it on the host
- [ ] Debian bookworm to trixie for the images
- [ ] Rename the required check "Backend (Rust + Postgres 17)": it runs 18. Needs the check
  name changed in the `main` ruleset at the same time

## Coalition redesign (next, agreed 2026-12-03)

Design: [docs/design/coalition-structure.md](design/coalition-structure.md). Build order:

- [x] 1. Org tree (coalition › alliances › corps) and scoped access; leaders from in-game roles + leadership groups. Done: **Admin → Organisation**, server-side `can_see` / `can_lead`, tested live against ESI on a test database
- [x] 2. Home page per org unit with editable updates. Done: **Home Pages** (tabs for corp / alliance / coalition, about text, pinned updates, Markdown editor with preview), leaders only, audit-logged
- [x] 3. Automatic tokens: scope categories, one disclosure at first sign-in, per-category switches. Done: disclosure before every EVE sign-in, category picker on Admin → Organisation, switches on Characters, switched-off categories in leaders' member lists
- [x] 4. In-depth character page (also the leadership background-check view). Done: `/pilot/<id>` from Characters and member lists, ESI sweep per category into summaries, leader views audit-logged, data deleted when a category is switched off
- [x] 5. Leadership tools: member lists, compliance, checks. Done: **Members** (Management), per-unit member list with checks, registration per corp, CSV export (audit-logged)
- [ ] 6. Setup wizard, last, tested on a fresh `docker compose up`. It also asks who runs the
      install, for the privacy policy's "Who runs this site" section (today it says "its administrators")

The OIDC provider was next after step 5; it is built (see Phase 2).

## Character overview and user management (next, agreed 2026-12-04)

Design: [docs/design/character-and-user-management.md](design/character-and-user-management.md).
Inspired by the Alliance Auth + CorpTools test install; Reporter is ported in (its detection rules stay private).

- [x] 1. **Admin → Users** (directory, account panel, main / groups / re-check / Discord / sign-out / superadmin) and **Admin → Audit Log**. Pilots change their own main on Characters
- [x] Cloudflare Tunnel (**Admin → Tunnel**): Sovrel creates the tunnel, hostname and DNS record through the Cloudflare API. `cloudflared` is its own compose service and holds only the connector token. The API token is sealed with the vault key. The public hostname's service is `http://sovrel:8080`
- [x] 2. Account overview, first cut: Overview, Skills, Clones, Assets, Wallet (detail tables, 180-day history). Done: `/account/<id>` with a character switcher; skills, queue, SP history, clones, assets (with ship and container names, values from CCP's average prices) and wallet journal / transactions stored by the character sweep; leader views audit-logged per tab; `/pilot/<id>` links open it
- [x] Skills and wallet charts: skill points by group with what each skill leads to; wallet Breakdown (ISK in and out by day, by type and by counterparty)
- [x] Corporation and alliance wallets (Management → Corp Wallets): a leader connects a corporation once with an accountant or director; alliances and coalitions add up their connected corporations
- [x] 3. Account overview, rest: Market and contracts, Mail (leaders may read, audited), Notifications, Contacts, Kills, History. Done: new categories **Market orders** and **Notifications**; mail text read from EVE on open, never stored, each leader open audit-logged
- [x] 4. Members filters and the Reporter port (checks, report, hostile and watch lists, blacklist, Discord alerts), with HR. Done: 16 checks every 30 minutes, a plain-language Report tab, filters and flags on Members, Admin → Background Checks and Blacklist (blacklisted characters can't sign in), Discord alerts and digest, and the HR queue

## Build order (agreed 2026-12-05)

What comes after the OIDC provider, in this order:

1. **OIDC provider and a small read API.** The provider is done in this phase: another app can
   use Sign in with Sovrel (authorization code, PKCE, client registry, consent, revoke). The
   read API v1 is built: a versioned, bearer-only REST API so that app can read what the
   token's scopes allow (character, corporation, alliance, State, groups, linked characters)
   without using the pilot UI. See [Read API](design/read-api.md). The
   access token from this provider is the credential. No implicit grant, no client-credentials
   grant, no dynamic registration. Tested end to end with an outside app (2026-12-08), the
   first proof of the add-on path.
2. **Scope model change** (design, then build). `publicData` is always required. Every other
   scope is requested by the section that needs it, the first time the pilot uses that section
   or is asked for it (incremental consent), instead of one big request at first sign-in.
   Applying through HR requests everything; after HR is done the pilot may switch categories
   off again. Leaders still see switched-off categories. [Design](design/scope-model.md) agreed
   2026-12-08; slice 1 (identity-only sign-in, per-category sharing, levels) is in v0.2.1.
3. **Phase 4 operations:** timers, structures, fleets and PAPs, doctrines, SRP, buyback.
   See [Phase 4 details](#phase-4-details-added-2026-12-08). Structures is built first
   ([design](design/structures.md)), then the timer board on its timers
   ([design](design/timers.md)). Fleets and PAPs are built ([design](design/fleets.md)), doctrines
   ([design](design/doctrines.md)), SRP ([design](design/srp.md)) and buyback
   ([design](design/buyback.md)).
4. **Alliance Auth import,** moved up from Phase 5. Export from a live Alliance Auth
   install and import it into Sovrel, mainly to get a large real data set and see what breaks.
   [Design](design/aa-import.md) agreed 2026-12-10: an AA plugin exports (read only, no
   tokens), Sovrel imports identity first, then app data, then held pilot history. Slice 1
   (identity) is built and tested on a real AA 5.6 export (123 users, 341 characters). AA's
   smart groups (`securegroups`) come across too, as Sovrel smart groups. Slice 2 (app data:
   blacklist, fleets and PAPs, doctrines, SRP, timers, HR applications, buyback settings,
   BigBrother notes) and slice 3 (held history from CorpTools) are not started. The exporter
   in `integrations/allianceauth` is MIT, not AGPL, because it runs inside Alliance Auth.
5. **Add-ons (decided 2026-12-07).** Both paths, in this order. First, separate apps that
   integrate through OIDC and the read API; that works now, and proving it comes first. Then
   add-ons that anyone can write and admins install from inside Sovrel, like Alliance Auth
   apps, run in a sandbox (WebAssembly first) so an add-on can't reach more than it is given.
   A guide and a template for authors come with it. The live map of New Eden comes after
   that.
   [Design](design/addons.md) agreed 2026-12-10, in five slices. Slice 1 (runtime and install:
   packages, signatures, the sandbox, the add-on's own API, storage and log) and slice 2
   (pages in a sandboxed frame, the bridge, menu entries), slice 3 (jobs on a schedule,
   `fetch` to approved hosts), slice 4 (members, ESI loans with pilot consent, Discord
   posts) and slice 5 (the `sovrel-addon` kit, Rust and TypeScript templates, the wiki guide
   and the Kill feed add-on, the first add-on beyond the example) are built.
6. **IT operations: host commands, and a read-only IT page.** Reworked 2026-12-11
   ([design](design/it-operations.md)): the server looks after itself (daily backups with an
   offsite copy, and automatic updates if the operator turns them on), and the `sovrel` host
   command does the rare or dangerous work (update, rollback, restore, export, `doctor`), on
   Linux or Windows with Docker Engine or Docker Desktop. The IT page shows status and a
   cheat sheet of the commands, and keeps only low-risk actions. `sovrel update` recreates
   every service whose image changed and stops on a PostgreSQL major, which is
   `sovrel upgrade postgres` (today `scripts/upgrade-postgres.sh`). Automatic database backups
   moved ahead of it (2026-12-08): a daily `backup` service in Docker Compose, shown on
   System Health. The IT page came next (2026-12-11): System Health became Admin → IT, with the
   job queue, failed jobs and retry, a static data check, a Discord re-check, maintenance mode
   and the host command cheat sheet. The `sovrel` host tool is still to build.
7. **Setup wizard,** last, tested on a fresh `docker compose up`.

## Phase 4 details (added 2026-12-08)

- **Doctrines and fittings, synced with the game.** ESI reads and writes a character's own saved
  fittings (`esi-fittings.read_fittings.v1`, `esi-fittings.write_fittings.v1`). There is no ESI
  route for corporation or alliance fittings (as far as found; check before building), so the
  in-game corporation fittings tab can't be synced. Instead:
  - import a doctrine from a fit manager's saved fittings, or from an EFT paste;
  - push doctrine fits into each pilot's own in-game fittings, with their consent (a new
    category);
  - show who can fly each fit, from the skills Sovrel already reads.
  Built ([design](design/doctrines.md)): EFT paste or saved fittings, a new **Fittings**
  category, readiness per character, and "who can fly it" for leaders. Each fit also shows
  its ship stats from EVEShip.fit's dogma engine ([fit simulator](design/fit-simulator.md)).
- **Buyback.** A pilot pastes items and gets a quote priced from market data (Jita by
  default), then makes the item exchange contract in game (ESI can't create contracts).
  Sovrel matches it through the corporation's contracts (connected once, like corp wallets)
  and marks it matched, wrong or late. Built ([design](design/buyback.md)), matching contracts
  to a buyback character; contracts to a corporation are a follow-up.
- **Structures first:** fuel and attack notices to Discord; the timer board builds on it.
  Built ([design](design/structures.md)).
- **Timer board:** timers posted per page (corporation, alliance or coalition), our reinforced
  structures and notification timers added on their own, new timers and reminders posted to
  Discord with a ping of the page's choosing. Built
  ([design](design/timers.md)).

## Phase 2: Access, Discord, OIDC (in progress)

| Item | Status |
|---|---|
| Access Control admin (`/admin/states`): States with rules and permissions; Groups with eligible States, Discord role and permissions; permission matrix. ESI scopes come from Admin → Organisation categories, not from a State. Changes are audit-logged and re-check every pilot within seconds | Done, tested live |
| Groups directory (`/groups`): open groups to join, requestable groups with manager approval, invite-only groups; managers handle requests and members, admins pick managers. Pilots whose State stops qualifying leave the group automatically | Done, tested live |
| Discord sync: pilots link on Connected Services (and are added to the server); roles follow their State and Groups, nickname set to the main character; only mapped roles are touched; unmapped roles are stripped; role pickers in Access Control | Done, tested live |
| Cut-down OIDC provider and client registry | Done; tested end to end with an outside app |
| Bearer REST API for outside apps (versioned; uses the OIDC access token) | v1 built: `/ext/v1/me`, `/me/groups`, `/me/characters` ([design](design/read-api.md)). Data about other pilots comes later |
| Admin MFA, part 1: passkeys, security keys and authenticator apps on EVE accounts; step-up before dangerous admin actions; a switch to require it for admins ([design](design/admin-mfa.md)) | Done |
| Admin MFA, part 2: a local install account with a password, authenticator app and recovery codes, for when EVE sign-in is down ([Operations](wiki/Operations.md#local-admin-account)) | Done |
| Emergency revoke (**Admin → Emergency**): revoke every ESI grant at CCP, end every session and OIDC token, optional maintenance mode | Done |
| Opt-in telemetry: a daily anonymous report (version and error counts), off by default ([what's sent](wiki/Telemetry.md)) | Done |
| Setup wizard | Last in the build order above |

## Planned modules

These are defined in `web/src/nav.ts` with `live: false`, so they stay hidden until their API
exists. To ship one, build the API, add the page to `PAGES` in `web/src/App.tsx`, and set
`live: true`. No page may show sample data.

| Area | Module | Route | Phase |
|---|---|---|---|
| Personal | Connected Services (Discord, and OIDC apps the pilot can revoke) | `/services` | done |
| Personal | My SRP: claim losses, by link too ([design](design/srp.md)) | `/srp` | done (Phase 4) |
| Operations | Timer Board: per-page reach, timers from structures and notifications, Discord posts with reminder steps and pings ([design](design/timers.md)) | `/ops/timers` | done (Phase 4) |
| Operations | Structures: fuel, timers, attack and fuel alerts to Discord ([design](design/structures.md)) | `/ops/structures` | done (Phase 4, first module) |
| Operations | Fleets & PAPs: EVE fleet tracking, PAP links, statistics ([design](design/fleets.md)) | `/ops/fleets` | done (Phase 4) |
| Operations | Doctrines & Fittings: EFT or in-game import, save to game, who can fly ([design](design/doctrines.md)) | `/ops/doctrines` | done (Phase 4) |
| Personal | Recruitment: open recruiting pages, my applications ([design](design/recruitment.md)) | `/recruitment`, `/join` | done |
| Management | Applications: per-corporation forms and recruiters, recruiting page editor ([design](design/recruitment.md)) | `/hr/applications` | done |
| Management | HR Recruitment Queue | `/hr/queue` | done |
| Management | Members & Compliance (was ESI Compliance Monitor) | `/leadership/members` | done (coalition step 5) |
| Management | SRP Payout Queue: approve, reject, mark paid, CSV ([design](design/srp.md)) | `/manage/srp` | done (Phase 4) |
| Admin | OIDC Client Registry | `/admin/oidc` | done |

## Later phases

Planned split:

- **Phase 2:** see the Phase 2 table above.
- **Phase 3:** HR and audit (recruitment queue, compliance, pilot audit views).
- **Phase 4:** Operations (timers, structures, fleets/PAPs, doctrines, SRP, buyback).
- **Phase 5:** SeAT import and multi-tenant mode. The Alliance Auth import moved up: see the
  build order (agreed 2026-12-05). EVE logins only work with the EVE application that issued
  them, so an imported pilot signs in once more unless Sovrel uses that same application.
