// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

// The how-to pages the site publishes, and how a Markdown file in docs/ maps to a page id.
// The pages stay where they are: docs/ is still the one source, read on GitHub and by Weblate.
// A translation sits next to its English page with the language code before .md
// (index.md, index.ru.md), the same layout mkdocs-static-i18n used.

import { readFileSync } from 'node:fs';
import path from 'node:path';
import GithubSlugger from 'github-slugger';
import { fileURLToPath } from 'node:url';

export const DOCS_DIR = fileURLToPath(new URL('../../docs/', import.meta.url));

// Translated languages. The key is the file suffix and the URL folder (/ru/).
export const LOCALES = {
  de: { label: 'Deutsch', lang: 'de' },
  ru: { label: 'Русский', lang: 'ru' },
  zh: { label: '简体中文', lang: 'zh-CN' },
};

// English source pages, relative to docs/. Everything else in docs/ (design notes, decisions,
// roadmap, security write-ups) stays in the repository and is read on GitHub.
export const PAGES = [
  'index.md',
  'wiki/Using-Sovrel.md',
  'wiki/Home.md',
  'wiki/Requirements.md',
  'wiki/Installation.md',
  'wiki/Configuration.md',
  'wiki/Operations.md',
  'wiki/Troubleshooting.md',
  'security/incident-runbook.md',
  'wiki/Getting-Help.md',
  'wiki/Architecture.md',
  'wiki/Telemetry.md',
  'wiki/Connecting-Apps.md',
  'wiki/Writing-Add-ons.md',
  'wiki/Development.md',
  'translating.md',
];

// Who each page is for: its tags (starlight-tags; the tags are defined in src/data/tags.yml).
// Keyed by English source page. Only the English page carries them; see loader.mjs.
export const TAGS = {
  'wiki/Using-Sovrel.md': ['pilots', 'leaders', 'admins'],
  'wiki/Home.md': ['operators'],
  'wiki/Requirements.md': ['operators'],
  'wiki/Installation.md': ['operators'],
  'wiki/Configuration.md': ['operators', 'admins'],
  'wiki/Operations.md': ['operators', 'admins'],
  'wiki/Troubleshooting.md': ['operators', 'admins'],
  'security/incident-runbook.md': ['operators', 'admins'],
  'wiki/Getting-Help.md': ['pilots', 'leaders', 'admins', 'operators'],
  'wiki/Architecture.md': ['operators', 'developers'],
  'wiki/Telemetry.md': ['operators'],
  'wiki/Connecting-Apps.md': ['developers', 'admins'],
  'wiki/Writing-Add-ons.md': ['developers'],
  'wiki/Development.md': ['developers'],
  'translating.md': ['translators'],
};

const LOCALE_SUFFIX = new RegExp(`\\.(${Object.keys(LOCALES).join('|')})\\.md$`);

/** Splits `wiki/Installation.ru.md` into { locale: 'ru', source: 'wiki/Installation.md' }. */
export function splitLocale(file) {
  const m = file.match(LOCALE_SUFFIX);
  return m ? { locale: m[1], source: file.replace(LOCALE_SUFFIX, '.md') } : { locale: undefined, source: file };
}

/**
 * The URL slug of an English source page: `wiki/Installation.md` -> `wiki/Installation`.
 * Capitals are kept on purpose, so every URL the MkDocs site had still works as it is.
 */
export function slugOf(source) {
  const s = source.replace(/\.md$/, '');
  return s === 'index' ? '' : s.replace(/\/index$/, '');
}

/** The content-collection id Starlight expects: locale folder first, then the slug. */
export function idOf(file) {
  const { locale, source } = splitLocale(file);
  const slug = slugOf(source);
  if (!locale) return slug || 'index';
  return slug ? `${locale}/${slug}` : locale;
}

/** The glob patterns for every published page and its translations. */
export function patterns() {
  return PAGES.flatMap((p) => [p, p.replace(/\.md$/, '.*.md')]);
}

/** The first `# ` heading outside code fences: the page title, as on GitHub. */
export function titleOf(absPath) {
  let fence = null;
  for (const line of readFileSync(absPath, 'utf8').split('\n')) {
    const f = line.match(/^\s*(```+|~~~+)/);
    if (f) {
      if (!fence) fence = f[1];
      else if (f[1].startsWith(fence)) fence = null;
      continue;
    }
    if (!fence) {
      const h = line.match(/^# (.+?)\s*#*\s*$/);
      if (h) return h[1];
    }
  }
  return path.basename(absPath, '.md');
}

/**
 * The anchor ids of a page's headings below the title, in order, as GitHub and the site make
 * them from the English text. A translated page gets the same ids as its English page (see
 * plugins/sovrel-markdown.mjs), so `Installation.md#2-set-up-postgresql` works in every language.
 */
export function headingIdsOf(absPath) {
  const slugger = new GithubSlugger();
  const out = [];
  let fence = null;
  let seenTitle = false;
  for (const line of readFileSync(absPath, 'utf8').split('\n')) {
    const f = line.match(/^\s*(```+|~~~+)/);
    if (f) {
      if (!fence) fence = f[1];
      else if (f[1].startsWith(fence)) fence = null;
      continue;
    }
    if (fence) continue;
    const h = line.match(/^(#{1,6}) (.+?)\s*#*\s*$/);
    if (!h) continue;
    if (h[1].length === 1 && !seenTitle) {
      seenTitle = true;
      continue;
    }
    out.push({ depth: h[1].length, id: slugger.slug(plainText(h[2])) });
  }
  return out;
}

/** Heading Markdown to the text a reader sees: links, code marks and emphasis removed. */
function plainText(md) {
  return md
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, '$1')
    .split(/(`[^`]*`)/)
    .map((part) => (part.startsWith('`') ? part.slice(1, -1) : part.replace(/\*\*|__|\*/g, '')))
    .join('');
}

/** The page's first paragraph as plain text, cut to about 160 characters: its search description. */
export function descriptionOf(absPath) {
  const lines = readFileSync(absPath, 'utf8').split('\n');
  let i = lines.findIndex((l) => /^# /.test(l));
  const para = [];
  for (i += 1; i < lines.length; i++) {
    const l = lines[i].trim();
    if (!l) {
      if (para.length) break;
      continue;
    }
    if (/^(#|<!--|!\[|```|\||- |\d+\. |>|:::)/.test(l)) {
      if (para.length) break;
      continue;
    }
    para.push(l);
  }
  const text = plainText(para.join(' ')).replace(/\s+/g, ' ').trim();
  if (text.length <= 160) return text || undefined;
  const cut = text.slice(0, 157);
  return `${cut.slice(0, cut.lastIndexOf(' '))}…`;
}
