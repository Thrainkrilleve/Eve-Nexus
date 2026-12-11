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
import mermaid from 'astro-mermaid';
import starlightAnnouncement from 'starlight-announcement';
import starlightBlog from 'starlight-blog';
import starlightChangelogs, { makeChangelogsSidebarLinks } from 'starlight-changelogs';
import starlightCodeBlockFullscreen from 'starlight-codeblock-fullscreen';
import starlightImageZoom from 'starlight-image-zoom';
import starlightLlmsTxt from 'starlight-llms-txt';
import starlightSeo from 'starlight-seo';
import starlightSidebarTopics from 'starlight-sidebar-topics';
import starlightStaticGlossary from 'starlight-static-glossary';
import starlightTags from 'starlight-tags';
import starlightTelescope from 'starlight-telescope';
import { pageMarkdown } from './src/integrations/page-markdown.mjs';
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
// The same labels in the shape plugins want: { en: …, de: …, ru: …, 'zh-CN': … }.
const labels = (key) => {
  const { label: en, translations } = label(key);
  return { en, ...translations };
};
const site = 'https://docs.thrainkrill.space';

export default defineConfig({
  site,
  base,
  trailingSlash: 'always',
  integrations: [
    // Mermaid diagrams in ```mermaid code blocks, drawn in the browser. Must come before Starlight.
    mermaid({ autoTheme: true }),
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
      customCss: ['./src/styles/custom.css'],
      components: {
        PageTitle: './src/components/PageTitle.astro',
      },
      // Starlight's own Markdown extras (notes, heading links) only run on pages in its folder
      // unless told otherwise.
      markdown: { processedDirs: ['../docs/'] },
      plugins: [
        // One sidebar per kind of reader, picked at the top of the sidebar.
        starlightSidebarTopics(
          [
            {
              id: 'using',
              label: labels('sidebar.using-sovrel'),
              link: '/wiki/Using-Sovrel/',
              icon: 'open-book',
              items: [
                item('index.md', 'sidebar.home'),
                item('wiki/Using-Sovrel.md', 'sidebar.using-sovrel'),
                item('wiki/Getting-Help.md', 'sidebar.getting-help'),
                { link: '/glossary/', ...label('sidebar.glossary') },
                ...makeChangelogsSidebarLinks([{ type: 'all', base: 'changelog', label: labels('sidebar.changelog') }]),
              ],
            },
            {
              id: 'running',
              label: labels('sidebar.running-sovrel'),
              link: '/wiki/Home/',
              icon: 'laptop',
              items: [
                item('wiki/Home.md', 'sidebar.overview'),
                item('wiki/Requirements.md', 'sidebar.requirements'),
                item('wiki/Installation.md', 'sidebar.installation'),
                item('wiki/Configuration.md', 'sidebar.configuration'),
                item('wiki/Operations.md', 'sidebar.operations'),
                item('wiki/Troubleshooting.md', 'sidebar.troubleshooting'),
                item('security/incident-runbook.md', 'sidebar.incident-runbook'),
                item('wiki/Architecture.md', 'sidebar.architecture'),
                item('wiki/Telemetry.md', 'sidebar.telemetry'),
                // A full URL, so Starlight doesn't add the language or a trailing slash.
                { link: `${site}${base.replace(/\/?$/, '/')}sovrel-docs.pdf`, ...label('sidebar.pdf') },
              ],
            },
            {
              id: 'building',
              label: labels('sidebar.building-on-sovrel'),
              link: '/wiki/Connecting-Apps/',
              icon: 'puzzle',
              items: [
                item('wiki/Connecting-Apps.md', 'sidebar.connecting-apps'),
                item('wiki/Writing-Add-ons.md', 'sidebar.writing-add-ons'),
                item('wiki/Development.md', 'sidebar.development'),
                item('translating.md', 'sidebar.translating'),
              ],
            },
          ],
          // Pages no topic lists (blog, tags, changelog versions) show the "Using" sidebar.
          {
            topics: {
              using: ['', ...Object.keys(LOCALES).map((l) => `/${l}`)].flatMap((prefix) =>
                ['/blog/**', '/tags/**', '/changelog/**', '/glossary/'].map((p) => `${prefix}${p}`),
              ),
            },
          },
        ),
        starlightBlog({ title: labels('sidebar.blog'), rss: true, metrics: { readingTime: true } }),
        starlightChangelogs(),
        starlightTags({ configPath: 'src/data/tags.yml' }),
        // EVE and Sovrel terms link to /glossary/ wherever they appear. Definitions are English.
        starlightStaticGlossary({ data: './src/data/glossary.json', sidebar: false }),
        starlightImageZoom(),
        starlightLlmsTxt({
          projectName: 'Sovrel',
          optionalLinks: [
            { label: 'Glossary', url: `${site}/glossary/glossary.md`, description: 'EVE and Sovrel terms used in the docs' },
          ],
        }),
        starlightCodeBlockFullscreen(),
        starlightTelescope(),
        // Search titles, Open Graph and JSON-LD, plus an audit after the build that fails on a
        // missing or duplicate title or description. Short titles like "Installation | Sovrel"
        // are fine for docs, so that check is off.
        starlightSeo({
          image: { src: '/og.png', width: 1200, height: 630, alt: 'Sovrel documentation' },
          // The audit checks the pages in docs/. The pages plugins generate (blog lists, tags,
          // changelog versions, glossary) share one title per section by design, so they're left out.
          audit: {
            rules: { 'title.short': 'off' },
            exclude: ['', ...Object.keys(LOCALES).map((l) => `/${l}`)].flatMap((prefix) =>
              ['/blog/**', '/tags/**', '/changelog/**', '/glossary/**'].map((p) => `${prefix}${p}`),
            ),
          },
          // Search titles for pages whose own title is the same in two languages or too bare.
          title: {
            templates: [
              {
                match: '/',
                template: {
                  en: 'Sovrel: self-hosted auth for EVE Online alliances',
                  de: 'Sovrel: selbst gehostete Anmeldung für EVE-Online-Allianzen',
                  ru: 'Sovrel: своя авторизация для альянсов EVE Online',
                  'zh-CN': 'Sovrel：自托管的 EVE Online 联盟认证与成员管理',
                },
              },
              {
                match: '/wiki/Installation/',
                template: {
                  en: 'Install Sovrel with Docker Compose',
                  de: 'Sovrel mit Docker Compose installieren',
                  ru: 'Установка Sovrel через Docker Compose',
                  'zh-CN': '用 Docker Compose 安装 Sovrel',
                },
              },
            ],
          },
        }),
        // A notice at the top of every page, for upgrade steps readers must not miss. Readers can
        // close it. Set startDate/endDate to schedule one.
        starlightAnnouncement({
          announcements: [
            {
              id: 'postgres-18-upgrade',
              variant: 'caution',
              content: {
                en: 'The next release moves to PostgreSQL 18. Run the upgrade script before you start it.',
                de: 'Das nächste Release wechselt zu PostgreSQL 18. Führe vor dem Start das Upgrade-Skript aus.',
                ru: 'Следующий релиз переходит на PostgreSQL 18. Перед запуском выполни скрипт обновления.',
                'zh-CN': '下一个版本将升级到 PostgreSQL 18。启动前请先运行升级脚本。',
              },
              link: {
                text: { en: 'How to upgrade', de: 'So geht das Upgrade', ru: 'Как обновить', 'zh-CN': '升级方法' },
                href: '/wiki/Operations/#upgrading-postgresql',
              },
            },
          ],
        }),
      ],
    }),
    // Each page's Markdown at <page>.md, for the Copy page button.
    pageMarkdown(),
  ],
  markdown: {
    processor: satteri({ mdastPlugins: [sovrelMarkdown({ base })], hastPlugins: [sovrelHeadingIds()] }),
  },
});
