<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Sovrel

One place to run your EVE Online corporation, alliance or coalition. Pilots sign in with EVE
Online; leaders see their members; admins set up who gets in and what they can do from clear
pages. You run it yourself, on any machine with Docker. It's free and open source.

![The Sovrel home page](screenshots/home-page.png)

## What you get

**For pilots**

- Sign in with EVE Online. Sovrel never sees your EVE password.
- Link your alts and see them in one place, with data pulled in automatically.
- You choose what you share, per character, and can switch anything off at any time.

**For leaders**

- See who's in your corporation or alliance, and who hasn't set up properly.
- See what your members can fly, what they own and where their ISK goes.
- Leaders only see their own members, and every look is recorded.

**For admins**

- Set up who gets in, what they can do, groups, Discord roles and connected apps from clear
  pages, not an admin panel.
- Discord roles and nicknames update by themselves. Someone who leaves loses access
  automatically.
- Your other tools (wikis, fleet trackers) can use Sovrel as their login, and read a pilot's
  characters and groups through the [read API](wiki/Connecting-Apps.md#read-what-the-pilot-shares).

**Built to be safe**

- EVE logins are stored encrypted.
- Admin powers can need a second step: a passkey, security key or authenticator app.
- An emergency stop locks everything down if something goes wrong.
- Releases are signed. See the [threat model](https://github.com/Thrainkrilleve/Sovrel/blob/main/docs/security/threat-model.md).

## Where to start

| I want to… | Read |
|---|---|
| Install Sovrel | [Installation](wiki/Installation.md) (check the [Requirements](wiki/Requirements.md) first) |
| Run, upgrade or back up Sovrel | [Operations](wiki/Operations.md) |
| Learn what pilots, leaders and admins can do | [Using Sovrel](wiki/Using-Sovrel.md) |
| Fix something | [Troubleshooting](wiki/Troubleshooting.md), then [Getting help](wiki/Getting-Help.md) |
| Connect another app to Sovrel | [Connecting apps](wiki/Connecting-Apps.md) |
| Write an add-on | [Writing add-ons](wiki/Writing-Add-ons.md) |
| Check how Sovrel protects data | [Threat model](https://github.com/Thrainkrilleve/Sovrel/blob/main/docs/security/threat-model.md) |

The source code and releases are on [GitHub](https://github.com/Thrainkrilleve/Sovrel).
Sovrel is licensed under the GNU Affero General Public License v3.0.
