# Sovrel

[![CI](https://img.shields.io/github/actions/workflow/status/Thrainkrilleve/Sovrel/ci.yml?branch=main&label=CI&logo=github)](https://github.com/Thrainkrilleve/Sovrel/actions/workflows/ci.yml)
[![Images](https://img.shields.io/github/actions/workflow/status/Thrainkrilleve/Sovrel/release.yml?label=images&logo=github)](https://github.com/Thrainkrilleve/Sovrel/actions/workflows/release.yml)
[![Release](https://img.shields.io/github/v/release/Thrainkrilleve/Sovrel?label=release&color=0a7bbb)](https://github.com/Thrainkrilleve/Sovrel/releases/latest)
[![Docs](https://img.shields.io/github/actions/workflow/status/Thrainkrilleve/Sovrel/docs.yml?branch=main&label=docs&logo=readthedocs&logoColor=white)](https://sovrel.readthedocs.io/)
[![License](https://img.shields.io/github/license/Thrainkrilleve/Sovrel?color=green)](LICENSE)
[![OpenSSF Best Practices](https://www.bestpractices.dev/projects/17597/badge)](https://www.bestpractices.dev/projects/17597)
[![Discord](https://img.shields.io/badge/discord-join-5865F2?logo=discord&logoColor=white)](https://discord.gg/SpJGhxCha2)
[![Translation status](https://weblate.thrainkrill.space/widget/sovrel/svg-badge.svg?capitalize=1)](https://weblate.thrainkrill.space/engage/sovrel/)

**One place to run your EVE Online corporation, alliance or coalition.**

Pilots sign in with their EVE account, link their alts and choose what they share. Leaders see
who's in their corp, who isn't set up properly and what their members can fly. Admins decide
who gets in and what each person can do, and the Discord roles follow along by themselves.

![The Sovrel sign-in page](docs/screenshots/sign-in.png)

> Every screenshot here uses a made-up alliance, Ashen Meridian, with made-up pilots.

- **Setting it up?** The [documentation site](https://sovrel.readthedocs.io/) (also in
  [docs/wiki](docs/wiki/Home.md)) walks you through installing and running it.
- **What's done and what's coming:** the [roadmap](docs/ROADMAP.md).
- **Speak another language?** Help translate Sovrel on
  [Weblate](https://weblate.thrainkrill.space/engage/sovrel/), with machine suggestions to start
  from. See [Translating Sovrel](docs/translating.md).
- **Latest release:** [on GitHub](https://github.com/Thrainkrilleve/Sovrel/releases/latest), a
  signed container image for Docker.
- **Questions and help:** the [Sovrel Discord](https://discord.gg/SpJGhxCha2).

---

## For pilots

### Sign in and see your pilots

Sign in with EVE Online. There's no separate password. Your home screen shows your main, your
alts and whether everything is synced.

![Command Overview](docs/screenshots/command-overview.png)

### You choose what you share

When you link a character, Sovrel shows a single page explaining what it will ask EVE for. After
that, every character has its own switches: skills, wallet, assets, mail and so on. Switching
one off removes that data from Sovrel straight away. Leaders can see that something is switched
off, but they never see the data.

![Characters & Tokens](docs/screenshots/characters.png)

### Your corp and alliance pages

Each corporation, alliance and coalition gets a home page with news posts from its leaders,
who the leaders are and a short about section. You only see the pages you belong to.

![An alliance home page](docs/screenshots/home-page.png)

### Groups

Join fleet, capital, industry or any other interest groups. Some are open, and some need a
leader to approve you. Groups can come with a Discord role.

![Groups & SIGs](docs/screenshots/groups.png)

---

## For leaders

CEOs and directors are recognised from the game automatically. Admins can also make a group the
leaders of a corp, alliance or coalition.

### Members and compliance

See every pilot whose main is in your corp or alliance. It shows how many of each corp have
registered, and who needs attention: tokens that stopped working, missing permissions, data
switched off or no Discord linked. You can export it to a spreadsheet.

![Members & compliance](docs/screenshots/members.png)

### The account overview

Open any member to see their whole account in one place: every character, their skill points,
wallets, the value of what they own and which ships they have.

![Account overview](docs/screenshots/account-overview.png)

The tabs break it down:

| Tab | What you see |
| --- | --- |
| **Skills** | Where their skill points are, by group, and where the training queue is taking them. Pick any skill to see what it needs, what it leads to and which ships it opens up |
| **Clones** | Jump clones and their implants |
| **Assets** | Everything they own, station by station, with ships and containers opened up and an estimated value |
| **Wallet** | Balances, where ISK came from and where it went (by type, day by day, and with whom), the wallet journal and market transactions |
| **Market** | Open buy and sell orders, and finished ones from the last 90 days |
| **Contracts** | Contracts they issued or received, with who, what and for how much |
| **Mail** | Their mail. Leaders can open a mail to read it, and every mail they open is logged |
| **Notifications** | Structure alerts, war declarations, corp applications and the rest of their in-game notifications |
| **Contacts** | Their contacts and standings, and their NPC standings |
| **Kills** | Kills and losses, with what each was worth |
| **History** | Which corporations each character has been in, and for how long |

![Skills](docs/screenshots/account-skills.png)

![Assets in one station](docs/screenshots/account-assets.png)

![Where ISK came from and went](docs/screenshots/account-wallet.png)

![Kills and losses](docs/screenshots/account-kills.png)

**It stays fair to the pilot:**

- Leaders only see members of the units they lead.
- Anything a pilot has switched off stays hidden, even from leaders.
- Every time a leader opens someone's account, it's written to the audit log. Every mail a
  leader opens is logged too.

### Corporation and alliance wallets

Connect your corporation's wallet once, signing in with a director or accountant, and see where
the corp's ISK comes from and where it goes: taxes, payouts, market and contracts, division by
division. Alliance and coalition pages add up every connected corporation. Only leaders see it,
and connecting or disconnecting is logged.

![Corporation wallets](docs/screenshots/corp-wallets.png)

### Operations

- **Structures:** fuel and attack alerts posted to Discord.
- **Timer board:** timers per corporation, alliance or coalition page, filled in from your
  reinforced structures and notifications, with Discord reminders and pings.
- **Fleets and PAPs:** fleet tracking, PAP links and statistics.
- **Doctrines and fittings:** import from an EFT paste or saved fittings, ship stats for each
  fit, push fits to pilots' in-game fittings, and see who can fly what.
- **SRP:** pilots claim losses, and leaders approve, reject and mark them paid.
- **Buyback:** pilots get a quote for their items, and Sovrel matches the contract they make in
  game.

Each module can be turned off on Admin → Organisation.

---

## For admins

### Organisation

Set up your coalition, its alliances and their corporations, and pick a leadership group for
each. Choose which kinds of data Sovrel asks pilots for.

![Organisation](docs/screenshots/organisation.png)

### Who gets in, and what they can do

- **States** decide what someone is. For example, anyone whose main is in your alliance is a
  "Member", and everyone else is a "Guest". Each State can require certain permissions from EVE
  and comes with its own Discord role.
- **Groups** add extra access on top, and their own Discord roles too.
- Linked pilots' Discord nicknames are set to their main character's name (an admin can turn
  this off).
- Pilots are checked again every hour. Someone who leaves your corp loses access without
  anyone having to do anything.

### Users

Find any account by any of its characters. From there you can change their main, add or remove
groups, re-check their State or sign them out everywhere.

![Users](docs/screenshots/users.png)

![One user's account](docs/screenshots/user-detail.png)

### Audit log

Every change an admin makes, and every time a leader looks at someone's data, is recorded. You
can't edit or delete the entries.

### A second lock on admin powers

Admins can add a passkey, a security key or an authenticator app to their account. Sovrel asks
for it again before anything dangerous, like making someone a superadmin, blacklisting a pilot
or changing the tunnel, so a stolen login alone can't take over your install. You can make it
required for every admin.

### Emergency stop

If something goes wrong, **Admin → Emergency** cuts every EVE connection Sovrel holds, signs
everyone out of Sovrel and the tools that sign in with it, and can put the site into
maintenance, all in one step. Pilots sign in and reconnect their characters afterwards.

### Sign in with Sovrel for your other tools

Your other tools (a wiki, a fleet tracker, a corp tool) can let pilots sign in with Sovrel
instead of each having its own EVE login. Sovrel checks the pilot's State and groups every
time, so someone who leaves your alliance loses access to those tools too. Pilots see what
each tool asks for and can cut it off on **Connected Services**.

Those tools can also read what the pilot agreed to share, like their characters, State and
groups, through a small read API. The details for tool builders are in the
[OIDC provider](docs/design/oidc-provider.md) and [read API](docs/design/read-api.md) pages.

### Add-ons

Admins can install add-ons on **Admin → Add-ons**, from a signed package file or a web address.
Each one runs walled off from the rest of Sovrel. It gets only what the install screen lists
and the admin approves: its own pages in the menu, its own storage, background jobs, the web
addresses it may reach, the member list, posting to a Discord channel, or borrowing a pilot's EVE
access. Borrowing EVE access also needs each pilot's agreement, and pilots can stop it on
**Connected Services**. Anyone can write one: [Writing add-ons](docs/wiki/Writing-Add-ons.md)
covers the `sovrel-addon` kit and its templates, and the
[Kill feed](examples/addons/zkill-feed) example posts the organisation's kills to Discord.

### Moving from Alliance Auth

An exporter installed in Alliance Auth (or run once from its shell) writes one file, and
**Admin → Import** brings it in: accounts, characters, States, groups and their members,
pending group requests, Discord links and smart groups. You see a preview before anything
changes. Pilots sign in with EVE once more and land in their imported account. Data from
Alliance Auth's other apps (fleets, SRP, doctrines, timers and so on) doesn't come across yet.
See the [import design](docs/design/aa-import.md) and the
[exporter's instructions](integrations/allianceauth/README.md).

### Putting it online

Sovrel can set up its own Cloudflare Tunnel. Enter your domain and a Cloudflare token on the
Tunnel page, and Sovrel is online with HTTPS and no ports opened on your network.

![Tunnel](docs/screenshots/tunnel.png)

**System Health** checks that the database, sign-in and your web address are set up correctly.

---

## Keeping things safe

- Sovrel stores EVE logins encrypted, and only keeps what pilots agree to share.
- Switching a category off deletes that data and stops new checks on it. Background-check findings already made are kept as a record for 180 days by default, and never more than a year.
- Leaders see only their own members, and every look is logged.
- Background checks write a short report on each member for leadership and HR. Pilots can't see their own, and mail is only checked for who wrote to whom.
- Admins can be required to confirm dangerous changes with a passkey or authenticator app.
- Every release is signed, so you can check that the image you run is the one this project
  built. The [installation guide](docs/wiki/Installation.md#verifying-a-release) shows how.
- The project holds the [OpenSSF Best Practices](https://www.bestpractices.dev/projects/17597)
  passing badge, and every change goes through code scanning and an automatic security scan
  of the whole API.

The full details are in the [threat model](docs/security/threat-model.md) and the
[assurance case](docs/security/assurance-case.md).

---

## What's next

Coming up:

- **More from Alliance Auth:** data from its apps (blacklist, fleets and PAPs, doctrines, SRP,
  timers, applications, buyback settings), then the character history CorpTools keeps.
- **An admin screen** for updates, backups, logs and health checks.
- **Maps:** your own pilots, your corporation or alliance, and wormholes.
- **A setup wizard** for new installs, last.

See the [roadmap](docs/ROADMAP.md) for the full list.

---

## Running Sovrel

Sovrel is a single program plus a database. The easiest way to run it is with Docker. The
[Installation guide](docs/wiki/Installation.md) covers everything from creating your EVE
application to signing in for the first time.

Sovrel can send an anonymous daily count (version and error counts, no names or addresses) so
we know how many installs there are and whether they're healthy. It's **off** until an admin
turns it on. See [Telemetry](docs/wiki/Telemetry.md) for exactly what's sent.

- [Wiki home](docs/wiki/Home.md): installation, settings, day-to-day running, troubleshooting
- [Architecture](docs/wiki/Architecture.md): how the pieces fit together
- [Contributing](CONTRIBUTING.md), [security policy](SECURITY.md) and
  [governance](GOVERNANCE.md)
- [Development](docs/wiki/Development.md): building Sovrel, running the tests and working on the
  code

## License

Sovrel is free software under the GNU Affero General Public License version 3 only.
See [LICENSE](LICENSE). Copyright (C) 2026 Thrainkrilleve.
The Alliance Auth exporter in [integrations/allianceauth](integrations/allianceauth) is MIT
instead, because it runs inside Alliance Auth.

The web app links to the source, so people using a hosted copy can get it (AGPL section 13).
An operator points that link at their own repository with `SOURCE_URL`.

EVE Online and the EVE logo are registered trademarks of CCP hf. All rights reserved.
Material from EVE Online is used with limited permission and is not endorsed by CCP.
The full notice is in [NOTICE](NOTICE).
