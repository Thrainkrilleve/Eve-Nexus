// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

// The how-to pages the site publishes, and how a Markdown file in docs/ maps to a page id.
// The pages stay where they are: docs/ is still the one source, read on GitHub and by Weblate.
// A translation sits next to its English page with the language code before .md
// (index.md, index.ru.md), the same layout mkdocs-static-i18n used.

import { readFileSync } from 'node:fs';
import path from 'node:path';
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
