// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

// Publishes each page's Markdown next to it, for the "Copy page" button (components/PageTitle.astro)
// and for anyone who wants the source: /wiki/Installation/ -> /wiki/Installation.md,
// /ru/wiki/Installation/ -> /ru/wiki/Installation.md, a home page -> index.md in its folder.
// The file is the page as written in docs/, minus its one-line HTML comments (licence headers,
// notes to translators). starlight-page-actions does the same but only for pages in src/content/docs/.

import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { glob } from 'node:fs/promises';
import { DOCS_DIR, idOf, patterns } from '../pages.mjs';

/** The served path of a page's Markdown copy, from its content id. */
export function markdownPathOf(id) {
  const parts = id.split('/');
  const isLocaleHome = parts.length === 1 && id !== 'index' && !id.includes('.');
  if (id === 'index') return 'index.md';
  if (isLocaleHome) return `${id}/index.md`;
  return `${id}.md`;
}

export function pageMarkdown() {
  return {
    name: 'sovrel-page-markdown',
    hooks: {
      'astro:build:done': async ({ dir, logger }) => {
        const out = fileURLToPath(dir);
        let count = 0;
        for (const pattern of patterns()) {
          for await (const rel of glob(pattern, { cwd: DOCS_DIR })) {
            const file = rel.split(path.sep).join('/');
            const target = path.join(out, markdownPathOf(idOf(file)));
            // Drop the one-line comments our pages carry (licence headers, notes to translators).
            // This tidies our own files; it is not a filter for untrusted HTML.
            const isCommentLine = (line) => {
              const t = line.trim();
              return t.startsWith('<!--') && t.endsWith('-->');
            };
            const text = readFileSync(path.join(DOCS_DIR, file), 'utf8')
              .split('\n')
              .filter((line) => !isCommentLine(line))
              .join('\n')
              .replace(/^\n+/, '');
            mkdirSync(path.dirname(target), { recursive: true });
            writeFileSync(target, text);
            count++;
          }
        }
        logger.info(`Wrote the Markdown of ${count} pages.`);
      },
    },
  };
}
