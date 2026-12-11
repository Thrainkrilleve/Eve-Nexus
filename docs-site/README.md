<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Docs site on Starlight (trial)

A trial of building the docs site with [Starlight](https://starlight.astro.build) (Astro) instead
of Material for MkDocs, which reaches end of life on 2027-05-05. Nothing here is wired into CI or
the live site yet; `mkdocs.yml` still builds the published site.

The pages are not copied or converted. Starlight reads them straight from `docs/`, so the
Markdown files, their GitHub view, the Weblate setup and MkDocs all keep working as they are.

## Build

```sh
cd docs-site
npm ci
npm run build          # astro build, then scripts/check-links.mjs
npx astro preview      # http://localhost:4321/en/main/
```

`DOCS_BASE` sets the path the site is served under (default `/en/main/`, as on Read the Docs).

## How it fits together

| File | What it does |
|---|---|
| `src/pages.mjs` | The list of published pages, the languages, and how a file maps to a URL. |
| `src/loader.mjs` | Loads pages from `docs/`, taking each title from the page's `# ` heading. |
| `src/plugins/sovrel-markdown.mjs` | Drops that heading (Starlight shows the title) and turns `Page.md#anchor` links into site URLs in the reader's language. |
| `src/content/i18n/*.json` | Sidebar labels, one file per language, for Weblate. Starlight's own UI strings come built in. |
| `scripts/check-links.mjs` | Fails the build on a broken link or missing heading in the built site, like `mkdocs build --strict`. |

A new page goes in `PAGES` in `src/pages.mjs` and in the sidebar in `astro.config.mjs`, with a
label key in `src/content/i18n/en.json`.

## What the trial showed

Works:

- All 16 pages in 4 languages build. The 64 page URLs are the same as the MkDocs site's, and all
  192 heading anchors on the English pages match, so existing links keep working without
  redirects. Capitals in URLs (`/wiki/Installation/`) are kept on purpose for this.
- Translations keep the current layout (`index.md`, `index.ru.md`). An untranslated page shows
  in English with a "not translated yet" notice, and the sidebar is always complete.
- Sidebar labels are translated from the same words MkDocs had in `nav_translations`.
- Search (Pagefind), the language menu, light and dark mode, code copy buttons, edit links and
  image optimisation come built in.
- Callouts (`:::note`, `:::caution[Title]`) work, but no page uses MkDocs admonitions or tabs
  today, so there was nothing to convert.

Doesn't convert cleanly:

- Starlight expects pages in `src/content/docs/<lang>/` with a `title:` in front matter. Keeping
  `docs/` as is needs the small loader and Markdown plugin above (about 150 lines). Plugins that
  assume the standard folder don't understand it: `starlight-links-validator` reported every link
  as broken, so `scripts/check-links.mjs` replaces it.
- Astro 7 uses a new Markdown processor (Sätteri). remark plugins need an extra package, so the
  Markdown plugin is written for Sätteri.
- With a base path starting with `/en/`, Astro mistakes `en` for the reader's language. On an
  untranslated page in another language, the header and the "not translated yet" notice show in
  English. Building at `/` shows them correctly. A base without a language code avoids it.
- Callout titles ("Note") stay English on translated pages, because Starlight infers the language
  from the folder, not the `.ru.md` suffix. No page uses callouts yet.
- Starlight has no version menu. Each Read the Docs version can still be built with its own
  `DOCS_BASE`.
- The Material CSS tweaks (wider page, roomier tables) don't carry over; Starlight's layout is
  different. Only the "keep setting names on one line" rule is kept.
- `npm audit` lists 7 moderate advisories in Astro's build-time dependencies (svgo, css-what).
  The web app's CI threshold is `high`, so it would pass.

## Weblate

- Pages: nothing changes. Each page stays a Markdown component with the English file as the
  template and `docs/<page>.*.md` as the file mask. Titles are the page's `# ` heading, so
  translators see no front matter.
- Sidebar labels: one new component, format "JSON file", file mask
  `docs-site/src/content/i18n/*.json`, template `docs-site/src/content/i18n/en.json`. Chinese is
  `zh-CN.json`, so Weblate needs `zh-CN` as an alias for `zh_Hans`.
- Starlight's own UI strings (search, "On this page", the fallback notice) are already
  translated for German, Russian and Chinese, and about 40 languages in all.
