# Sovrel

[![CI](https://img.shields.io/github/actions/workflow/status/Thrainkrilleve/Sovrel/ci.yml?branch=main&label=CI&logo=github)](https://github.com/Thrainkrilleve/Sovrel/actions/workflows/ci.yml)
[![Images](https://img.shields.io/github/actions/workflow/status/Thrainkrilleve/Sovrel/release.yml?label=images&logo=github)](https://github.com/Thrainkrilleve/Sovrel/actions/workflows/release.yml)
[![Release](https://img.shields.io/github/v/release/Thrainkrilleve/Sovrel?label=release&color=0a7bbb)](https://github.com/Thrainkrilleve/Sovrel/releases/latest)
[![Docs](https://img.shields.io/github/actions/workflow/status/Thrainkrilleve/Sovrel/docs.yml?branch=main&label=docs&logo=readthedocs&logoColor=white)](https://docs.thrainkrill.space/en/main/)
[![License](https://img.shields.io/github/license/Thrainkrilleve/Sovrel?color=green)](LICENSE)
[![OpenSSF Best Practices](https://www.bestpractices.dev/projects/17597/badge)](https://www.bestpractices.dev/projects/17597)
[![Discord](https://img.shields.io/badge/discord-join-5865F2?logo=discord&logoColor=white)](https://discord.gg/SpJGhxCha2)
[![Translation status](https://weblate.thrainkrill.space/widget/sovrel/svg-badge.svg?capitalize=1)](https://weblate.thrainkrill.space/engage/sovrel/)

**One place to run your EVE Online corporation, alliance or coalition.**

Pilots sign in with their EVE account, link their alts and choose what they share. Leaders see
who's in their corp, who isn't set up properly and what their members can fly. Admins decide
who gets in and what each person can do, and the Discord roles follow along by themselves.

![The Sovrel sign-in page](docs/screenshots/sign-in.png)

## What it does

- **Sign-in and access:** EVE sign-in, alts, States and groups, Discord roles and nicknames,
  and access that follows pilots when they leave.
- **Leadership:** member lists and compliance, the account overview, background checks,
  recruitment and corporation wallets.
- **Operations:** structures, timer board, fleets and PAPs, doctrines with a fit simulator, SRP
  and buyback.
- **Your other tools:** let them sign in with Sovrel, read what pilots share and borrow EVE
  access. Or install add-ons that run walled off inside Sovrel.
- **Moving from Alliance Auth:** import its accounts, characters, States, groups and Discord
  links.

## Documentation

Everything is on the [documentation site](https://docs.thrainkrill.space/en/main/).

| I want to… | Read |
|---|---|
| See what pilots, leaders and admins can do | [Using Sovrel](https://docs.thrainkrill.space/en/main/wiki/Using-Sovrel/) |
| Install it | [Installation](https://docs.thrainkrill.space/en/main/wiki/Installation/) |
| Run, upgrade or back it up | [Operations](https://docs.thrainkrill.space/en/main/wiki/Operations/) |
| Connect another app | [Connecting apps](https://docs.thrainkrill.space/en/main/wiki/Connecting-Apps/) |
| Write an add-on | [Writing add-ons](https://docs.thrainkrill.space/en/main/wiki/Writing-Add-ons/) |
| Get help | [Sovrel Discord](https://discord.gg/SpJGhxCha2) |

## Quick start

You need Docker and an [EVE application](https://developers.eveonline.com/).

```bash
git clone https://github.com/Thrainkrilleve/Sovrel.git
cd Sovrel
cp .env.example .env    # then fill in the settings the installation guide lists
docker compose up -d
```

The [Installation guide](https://docs.thrainkrill.space/en/main/wiki/Installation/) covers the settings, HTTPS and making yourself
superadmin. Each release is also a [signed container image](https://github.com/Thrainkrilleve/Sovrel/releases/latest).

## Contributing

[Contributing](CONTRIBUTING.md), [security policy](SECURITY.md),
[governance](GOVERNANCE.md), the [roadmap](docs/ROADMAP.md) and the
[changelog](CHANGELOG.md). Translations are done on
[Weblate](https://weblate.thrainkrill.space/engage/sovrel/).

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
