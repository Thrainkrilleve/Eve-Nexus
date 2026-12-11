// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

// The docs site: Starlight (Astro), built from the Markdown pages in docs/.
// Build: npm ci && npm run build   (output in dist/). See README.md.
// The site is served at the root of docs.thrainkrill.space. DOCS_BASE serves it under a path
// instead. Avoid a path that starts with a language code such as /en/: Astro then takes that
// code for the reader's language, and untranslated pages show their menus in English.

import { readFileSync } from 'node:fs';
import { defineConfig } from 'astro/config';
import { satteri } from '@astrojs/markdown-satteri';
import starlight from '@astrojs/starlight';
import { LOCALES, idOf } from './src/pages.mjs';
import { sovrelHeadingIds, sovrelMarkdown } from './src/plugins/sovrel-markdown.mjs';

const base = process.env.DOCS_BASE ?? '/';

// Sidebar labels come from the same JSON files Weblate translates.
const strings = (file) => JSON.parse(readFileSync(new URL(`./src/content/i18n/${file}.json`, import.meta.url), 'utf8'));
const label = (key) => ({
  label: strings('en')[key],
  translations: Object.fromEntries(
    Object.values(LOCALES).map(({ lang }) => [lang, strings(lang)[key]]).filter(([, v]) => v),
  ),
});
const item = (file, key) => ({ slug: idOf(file), ...label(key) });

export default defineConfig({
  site: 'https://docs.thrainkrill.space',
  base,
  trailingSlash: 'always',
  integrations: [
    starlight({
      title: 'Sovrel',
      description: 'Self-hosted auth and member management for EVE Online alliances and corporations.',
      social: [{ icon: 'github', label: 'GitHub', href: 'https://github.com/Thrainkrilleve/Sovrel' }],
      editLink: { baseUrl: 'https://github.com/Thrainkrilleve/Sovrel/edit/main/docs/' },
      defaultLocale: 'root',
      locales: {
        root: { label: 'English', lang: 'en' },
        ...LOCALES,
      },
      // Styling: colours, fonts and layout go in custom.css (Starlight's --sl-* variables or any
      // CSS). To change markup, override a component here, e.g. Header: './src/components/Header.astro'.
      // https://starlight.astro.build/guides/overriding-components/
      customCss: [
        './src/styles/custom.css',
        // Mockup: the docs-site looks being compared. Once one is chosen it moves into custom.css.
        './src/styles/fonts.css',
        './src/styles/looks/hero.css',
        './src/styles/looks/hangar.css',
        './src/styles/looks/manual.css',
        './src/styles/looks/briefing.css',
      ],
      components: {
        Head: './src/components/Head.astro',
        PageTitle: './src/components/PageTitle.astro',
        SkipLink: './src/components/SkipLink.astro',
      },
      // Starlight's own Markdown extras (notes, heading links) only run on pages in its folder
      // unless told otherwise.
      markdown: { processedDirs: ['../docs/'] },
      sidebar: [
        item('index.md', 'sidebar.home'),
        item('wiki/Using-Sovrel.md', 'sidebar.using-sovrel'),
        {
          ...label('sidebar.running-sovrel'),
          items: [
            item('wiki/Home.md', 'sidebar.overview'),
            item('wiki/Requirements.md', 'sidebar.requirements'),
            item('wiki/Installation.md', 'sidebar.installation'),
            item('wiki/Configuration.md', 'sidebar.configuration'),
            item('wiki/Operations.md', 'sidebar.operations'),
            item('wiki/Troubleshooting.md', 'sidebar.troubleshooting'),
            item('security/incident-runbook.md', 'sidebar.incident-runbook'),
            item('wiki/Getting-Help.md', 'sidebar.getting-help'),
            item('wiki/Architecture.md', 'sidebar.architecture'),
            item('wiki/Telemetry.md', 'sidebar.telemetry'),
          ],
        },
        {
          ...label('sidebar.building-on-sovrel'),
          items: [
            item('wiki/Connecting-Apps.md', 'sidebar.connecting-apps'),
            item('wiki/Writing-Add-ons.md', 'sidebar.writing-add-ons'),
            item('wiki/Development.md', 'sidebar.development'),
          ],
        },
        item('translating.md', 'sidebar.translating'),
      ],
    }),
  ],
  markdown: {
    processor: satteri({ mdastPlugins: [sovrelMarkdown({ base })], hastPlugins: [sovrelHeadingIds()] }),
  },
});
