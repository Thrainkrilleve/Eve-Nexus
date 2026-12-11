---
title: A new home for the docs
date: 2026-12-11
excerpt: The docs moved to a new site, in four languages, with a changelog, a glossary and a printable copy.
---
<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

The Sovrel docs now live at [docs.thrainkrill.space](https://docs.thrainkrill.space/), built with
Starlight. The pages are the same Markdown files in the repository's `docs/` folder, so they still
read well on GitHub, and every old link redirects to its new address.

What's new:

- **Four languages.** Every page is in English, German, Russian and Chinese. The translations are
  drafts; corrections are welcome through [Weblate](/translating/).
- **A sidebar for each kind of reader.** Pick *Using Sovrel*, *Running Sovrel* or *Building on
  Sovrel* at the top of the sidebar, and tags show who each page is for.
- **The [changelog](/changelog/) is on the site**, and a banner at the top of each page carries
  upgrade steps you must not miss, such as the move to PostgreSQL 18 in the next release.
- **A glossary.** EVE and Sovrel terms such as ESI, SRP and the vault key link to a short
  definition wherever they appear.
- **For AI tools,** the whole site is in [`/llms.txt`](/llms.txt), and every page has a button to
  copy it as Markdown.
- **An offline copy.** The English docs are also a [PDF](/sovrel-docs.pdf) for reading offline.
