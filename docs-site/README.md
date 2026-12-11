<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Docs site

The docs site at <https://docs.thrainkrill.space/>, built with
[Starlight](https://starlight.astro.build) (Astro). The pages themselves are the Markdown files
in [`docs/`](../docs): this folder only holds the site's setup. They are not copied or
converted, so they read the same on GitHub and in Weblate.

## Build

```sh
cd docs-site
npm ci
npm run build          # astro build, then scripts/check-links.mjs
npx astro preview      # http://localhost:4321/
npm run dev            # live preview while you edit a page
```

`npm run build` fails on a broken link between pages or a link to a heading that isn't there,
in any language. CI runs it on every pull request (`.github/workflows/docs.yml`).

## Hosting

The site is on Cloudflare Pages, project `sovrel-docs`, deployed by `.github/workflows/docs.yml`:
a push to `main` updates the live site, and a pull request from this repository gets a preview
at `<branch>.sovrel-docs.pages.dev`. The workflow needs two repository secrets:
`CLOUDFLARE_API_TOKEN` (a custom token with Account > Cloudflare Pages > Edit) and
`CLOUDFLARE_ACCOUNT_ID`. Without them the site is still built and checked, just not deployed.

The site is built for the root of its domain. `DOCS_BASE` builds it under a path instead. Don't
use a path that starts with a language code such as `/en/`: Astro then takes that code for the
reader's language, and untranslated pages show their menus in English.

## How it fits together

| File | What it does |
|---|---|
| `src/pages.mjs` | The list of published pages, the languages, and how a file maps to a URL. |
| `astro.config.mjs` | Site settings and the sidebar. |
| `src/loader.mjs` | Loads pages from `docs/`, taking each title from the page's `# ` heading. |
| `src/plugins/sovrel-markdown.mjs` | Drops that heading (Starlight shows the title) and turns `Page.md#anchor` links into site URLs in the reader's language. |
| `src/content/i18n/*.json` | Sidebar labels, one file per language, translated in Weblate. Starlight's own UI words come built in. |
| `src/styles/custom.css` | Site styling. |
| `public/_redirects` | Sends old `/en/main/...` links to the same page at the root (Cloudflare Pages syntax). |
| `scripts/check-links.mjs` | The link check that runs after the build. |

## Adding a page

1. Write it in `docs/` like the others: plain Markdown, starting with a `# ` title.
2. Add it to `PAGES` in `src/pages.mjs`.
3. Add it to the sidebar in `astro.config.mjs` with a label key, and add that key to
   `src/content/i18n/en.json`.

Design notes, decisions, the roadmap and the security write-ups stay out of `PAGES`: they live
in the repository and are read on GitHub. A link from a page to one of them goes to GitHub.

Pages stay plain `.md`, not MDX: Weblate's MDX support is still marked as in development.
Starlight's callouts work in plain Markdown:

```md
:::note
Text of the note.
:::

:::caution[Your own title]
Text of the warning.
:::
```

## Styling

Starlight is styled with CSS variables (`--sl-color-accent`, `--sl-content-width`, fonts) and
plain CSS in `src/styles/custom.css`. To change markup, such as the header or the footer, override
the component under `components` in `astro.config.mjs`; see
[Overriding components](https://starlight.astro.build/guides/overriding-components/).

## Translations

- A translation sits next to its English page: `index.md` and `index.ru.md`. An untranslated
  page shows in English with a "not translated yet" notice.
- Languages are listed in `LOCALES` in `src/pages.mjs`.
- In Weblate, each page is a Markdown component: the English file is the template and
  `docs/<page>.*.md` is the file mask.
- The sidebar labels are one JSON component: file mask `docs-site/src/content/i18n/*.json`,
  template `docs-site/src/content/i18n/en.json`. Chinese is `zh-CN.json`, so `zh-CN` is an alias
  for `zh_Hans` in Weblate.

## Known limits

- Starlight has no version menu: the site shows the docs for `main`.
- Callout titles ("Note") stay in English on translated pages, because Starlight takes the
  language from a folder name, not from the `.ru.md` suffix. Give the callout its own title to
  translate it.
- Plugins that expect pages in `src/content/docs/` won't find ours. `starlight-links-validator`
  is one, which is why `scripts/check-links.mjs` exists.
