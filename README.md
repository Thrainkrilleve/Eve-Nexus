# EVE Nexus

[![OpenSSF Best Practices](https://www.bestpractices.dev/projects/17597/badge)](https://www.bestpractices.dev/projects/17597)

**One place to run your EVE Online corporation, alliance or coalition.**

Pilots sign in with their EVE account, link their alts and choose what they share. Leaders see
who's in their corp, who isn't set up properly and what their members can fly. Admins decide
who gets in and what each person can do, and the Discord roles follow along by themselves.

![The Nexus sign-in page](docs/screenshots/sign-in.png)

> Every screenshot here uses a made-up alliance, Ashen Meridian, with made-up pilots.

- **Setting it up?** The [wiki](docs/wiki/Home.md) walks you through installing and running it.
- **What's done and what's coming:** the [roadmap](docs/ROADMAP.md).

---

## For pilots

### Sign in and see your pilots

Sign in with EVE Online. There's no separate password. Your home screen shows your main, your
alts and whether everything is synced.

![Command Overview](docs/screenshots/command-overview.png)

### You choose what you share

When you link a character, Nexus shows a single page explaining what it will ask EVE for. After
that, every character has its own switches: skills, wallet, assets, mail and so on. Switching
one off removes that data from Nexus straight away. Leaders can see that something is switched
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

---

## For admins

### Organisation

Set up your coalition, its alliances and their corporations, and pick a leadership group for
each. Choose which kinds of data Nexus asks pilots for.

![Organisation](docs/screenshots/organisation.png)

### Who gets in, and what they can do

- **States** decide what someone is. For example, anyone whose main is in your alliance is a
  "Member", and everyone else is a "Guest". Each State can require certain permissions from EVE
  and comes with its own Discord role.
- **Groups** add extra access on top, and their own Discord roles too.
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

### Putting it online

Nexus can set up its own Cloudflare Tunnel. Enter your domain and a Cloudflare token on the
Tunnel page, and Nexus is online with HTTPS and no ports opened on your network.

![Tunnel](docs/screenshots/tunnel.png)

**System Health** checks that the database, sign-in and your web address are set up correctly.

---

## Keeping things safe

- Nexus stores EVE logins encrypted, and only keeps what pilots agree to share.
- Switching a category off deletes that data, and the background-check findings, summaries and alert text built from it. Findings from data a pilot still shares are kept for 180 days, and never more than a year.
- Leaders see only their own members, and every look is logged.
- Background checks write a short report on each member for leadership and HR. Pilots can't see their own, and mail is only checked for who wrote to whom.

The full details are in the [threat model](docs/security/threat-model.md).

---

## What's next

Coming up:

- Letting other tools sign in with Nexus
- A setup wizard for new installs

See the [roadmap](docs/ROADMAP.md) for the full list.

---

## Running Nexus

Nexus is a single program plus a database. The easiest way to run it is with Docker. The
[Installation guide](docs/wiki/Installation.md) covers everything from creating your EVE
application to signing in for the first time.

- [Wiki home](docs/wiki/Home.md): installation, settings, day-to-day running, troubleshooting
- [Development](docs/wiki/Development.md): building Nexus, running the tests and working on the
  code

## License

EVE Nexus is free software under the GNU Affero General Public License version 3 only.
See [LICENSE](LICENSE). Copyright (C) 2026 Thrainkrilleve.

The web app links to the source, so people using a hosted copy can get it (AGPL section 13).
An operator points that link at their own repository with `SOURCE_URL`.

EVE Online and the EVE logo are registered trademarks of CCP hf. All rights reserved.
Material from EVE Online is used with limited permission and is not endorsed by CCP.
The full notice is in [NOTICE](NOTICE).
