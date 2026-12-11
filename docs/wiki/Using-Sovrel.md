<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Using Sovrel

What pilots, leaders and admins do in Sovrel, and where to find it. The admin pages are
covered in more depth in [Operations](Operations.md).

> Every screenshot here uses a made-up alliance, Ashen Meridian, with made-up pilots.

## For pilots

### Sign in and link your alts

1. Open your organisation's Sovrel and choose **Sign in with EVE Online**. There's no separate
   password, and Sovrel never sees your EVE password.
2. Read the page that explains what Sovrel will ask EVE for, then sign in on EVE's site.
3. To add an alt, use **+ Link Alt Character** on **Characters & Tokens** and sign in with that
   character.
4. To pick which character is your main, use **Make main** on **Characters & Tokens**. Your main's name
   is the one leaders see, and the one Discord shows.

Your home screen shows your main, your alts and whether everything is synced.

![Command Overview](../screenshots/command-overview.png)

### Choose what you share

Every character has its own switches on **Characters & Tokens**: skills, wallet, assets, mail and so on.

- Switching one off removes that data from Sovrel straight away and stops new checks on it.
- Leaders can see that something is switched off, but never the data.
- A page that needs a category you don't share asks for it the first time you open it.

![Characters & Tokens](../screenshots/characters.png)

### Read your corporation and alliance pages

**Home Pages** has a page for each corporation, alliance and coalition you belong to, with news from
its leaders, who the leaders are and a short about section. You only see your own.

![An alliance home page](../screenshots/home-page.png)

### Join groups

Open **Groups & SIGs** to join fleet, capital, industry or other interest groups. Open groups let you
straight in; others need a manager to approve you. Some groups add you on their own when you
meet their rules. A group can come with a Discord role.

![Groups & SIGs](../screenshots/groups.png)

### Link Discord and your other tools

- **Link Discord** on **Connected Services** links your Discord account and adds you to the server. Your
  roles follow your State and groups, and your nickname is set to your main's name.
- Tools that sign in with Sovrel open from the **Apps** section of the menu. The first time, you
  see what the tool asks for. **Connected Services** lists every tool and add-on you've allowed,
  and what EVE access each borrowed. **Revoke** or **Stop lending** cuts one off at once.

### Apply to a corporation

**Recruitment** lists the corporations that are recruiting. Pick one, answer its questions and
send the application. Applying asks you to share every category for the recruiter's check;
once HR is done you can switch categories off again.

### Operations

Each of these shows only if your organisation has it turned on:

- **Timer Board:** upcoming structure timers for your corporation, alliance or coalition.
- **Fleets & PAPs:** open the PAP link your FC posts and tick which of your characters were
  there.
- **Doctrines:** see which doctrine fits each of your characters can fly, and save a
  fit to your in-game fittings.
- **My SRP:** claim a loss, or paste its killmail link.
- **Buyback:** paste your items to get a quote, then make the item exchange contract in game.

## For leaders

CEOs and directors are recognised from the game. Admins can also make a group the leaders of a
corporation, alliance or coalition.

### Check who's set up

**Members** lists every pilot whose main is in your unit, how many of each corporation have
registered, and who needs attention: tokens that stopped working, missing permissions, data
switched off or no Discord linked. **Export CSV** downloads it as a spreadsheet.

![Members & compliance](../screenshots/members.png)

### Look at a member's account

Open a member from **Members** to see their whole account: every character, skill points,
wallets, what they own and which ships they have.

![Account overview](../screenshots/account-overview.png)

| Tab | What you see |
| --- | --- |
| **Skills** | Skill points by group and where the queue is going. Pick a skill to see what it needs, what it leads to and which ships it opens up |
| **Clones** | Jump clones and their implants |
| **Assets** | Everything they own, station by station, with ships and containers opened up and an estimated value |
| **Wallet** | Balances, where ISK came from and went (by type, by day and by counterparty), the journal and market transactions |
| **Market** | Open orders, and finished ones from the last 90 days |
| **Contracts** | Contracts issued or received |
| **Mail** | Their mail headers. Opening a mail reads it from EVE, and every open is logged |
| **Notifications** | Structure alerts, war declarations, corporation applications and the rest |
| **Contacts** | Contacts and standings, and NPC standings |
| **Kills** | Kills and losses, with what each was worth |
| **History** | Which corporations each character has been in, and for how long |

![Skills](../screenshots/account-skills.png)

![Where ISK came from and went](../screenshots/account-wallet.png)

What keeps it fair to the pilot:

- You only see members of the units you lead.
- Anything a pilot switched off stays hidden from you.
- Every account you open, and every mail you read, is written to the audit log.

### Connect your corporation's wallet

On **Corp Wallets**, connect your corporation once by signing in with a director or
accountant. You then see where the corporation's ISK comes from and goes, division by
division. Alliance and coalition pages add up every connected corporation. Connecting and
disconnecting are logged.

![Corporation wallets](../screenshots/corp-wallets.png)

### Post news

**Home Pages** lets a unit's leaders edit its about text and post updates, in Markdown with a
preview.

## For admins

Each of these has its own section in [Operations](Operations.md).

### Set up your organisation

**Admin → Organisation** holds your coalition, its alliances and their corporations, the
leadership group for each, which kinds of data Sovrel asks pilots for, and which modules are on.

![Organisation](../screenshots/organisation.png)

### Decide who gets in

On **Admin → Access Control**:

- **States** decide what someone is. For example, anyone whose main is in your alliance is a
  "Member", and everyone else is a "Guest". Each State has its own permissions and Discord role.
- **Groups** add access on top, and their own Discord roles. A group can follow rules, so
  pilots join and leave it on their own.

Pilots are checked again every hour, so someone who leaves your corporation loses access
without anyone doing anything. See [Access control](Operations.md#access-control).

### Manage users

**Admin → Users** finds any account by any of its characters. From there you can change the
main, add or remove groups, re-check the State or sign the account out everywhere.

![Users](../screenshots/users.png)

### Protect admin powers

Add a passkey, security key or authenticator app to your account on **Security**. Sovrel asks
for it again before anything dangerous, such as making someone a superadmin, blacklisting a
pilot or changing the tunnel. You can make it required for every admin. See
[Admin MFA](Operations.md#admin-mfa-passkeys-and-authenticator-app).

### Let your other tools sign in with Sovrel

Register a wiki, mapper or other tool on **Admin → OIDC Clients**, and pilots sign in to it
with Sovrel. Sovrel checks their State and groups each time. See
[Connecting apps](Connecting-Apps.md).

### Install add-ons

**Admin → Add-ons** installs add-ons from a signed package file or an https address. Each runs
walled off from the rest of Sovrel and gets only what its install screen lists and you approve.
See [Add-ons](Operations.md#add-ons), or [Writing add-ons](Writing-Add-ons.md) to make one.

### Move from Alliance Auth

**Admin → Import** brings in an export from Alliance Auth: accounts, characters, States, groups
and their members, group requests, Discord links and smart groups. Data from Alliance Auth's
other apps doesn't come across yet. See
[Importing from Alliance Auth](Operations.md#importing-from-alliance-auth).

### Put it online

**Admin → Tunnel** sets up a Cloudflare Tunnel from your domain and a Cloudflare token: HTTPS
with no ports opened on your network.

![Tunnel](../screenshots/tunnel.png)

### In an emergency

**Admin → Emergency** cuts every EVE connection Sovrel holds, signs everyone out of Sovrel and
the tools that sign in with it, and can put the site into maintenance, in one step. See the
[Incident runbook](../security/incident-runbook.md).
