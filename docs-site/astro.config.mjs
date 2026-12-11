// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

// Trial: the docs site on Starlight instead of Material for MkDocs.
// Build: npm ci && npm run build   (output in dist/)
// DOCS_BASE is the path the site is served under. Read the Docs serves each version under
// /<language>/<version>/, so CI sets it per branch or tag; it defaults to /en/main/.

import { readFileSync } from 'node:fs';
import { defineConfig } from 'astro/config';
import { satteri } from '@astrojs/markdown-satteri';
import starlight from '@astrojs/starlight';
import { LOCALES, idOf } from './src/pages.mjs';
import { sovrelMarkdown } from './src/plugins/sovrel-markdown.mjs';

const base = process.env.DOCS_BASE ?? '/en/main/';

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
      customCss: ['./src/styles/custom.css'],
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
    processor: satteri({ mdastPlugins: [sovrelMarkdown({ base })] }),
  },
});
