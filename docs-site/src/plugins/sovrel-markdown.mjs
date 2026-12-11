// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

// A Markdown plugin (for Sätteri, Astro's Markdown processor) so the pages in docs/ work
// unchanged on the Starlight site:
//  1. Drop the page's `# ` heading: Starlight shows the title itself (see loader.mjs).
//  2. Turn links between pages (`Installation.md#2-set-up-postgresql`) into site URLs
//     (`/en/main/wiki/installation/#2-set-up-postgresql`), in the reader's language.
//     A link to a file the site doesn't publish goes to the file on GitHub instead.

import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { DOCS_DIR, PAGES, slugOf, splitLocale } from '../pages.mjs';

const GITHUB = 'https://github.com/Thrainkrilleve/Sovrel/blob/main/docs/';

export function sovrelMarkdown({ base }) {
  const root = base.endsWith('/') ? base : `${base}/`;
  return ({ fileURL }) => {
    const abs = fileURL && fileURLToPath(fileURL);
    if (!abs || !abs.startsWith(DOCS_DIR)) return null;
    const rel = path.relative(DOCS_DIR, abs).split(path.sep).join('/');
    const { locale } = splitLocale(rel);
    let titleDropped = false;

    const rewrite = (url) => {
      if (!url || /^[a-z][a-z0-9+.-]*:/i.test(url) || url.startsWith('#') || url.startsWith('/')) return;
      const [target, hash] = url.split('#');
      if (!target.endsWith('.md')) return;
      const resolved = path.posix.normalize(path.posix.join(path.posix.dirname(rel), target));
      const { source } = splitLocale(resolved);
      const anchor = hash ? `#${hash}` : '';
      if (!PAGES.includes(source)) return `${GITHUB}${resolved}${anchor}`;
      const parts = [locale, slugOf(source)].filter(Boolean).join('/');
      return `${root}${parts ? `${parts}/` : ''}${anchor}`;
    };

    return {
      name: 'sovrel-markdown',
      heading(node, ctx) {
        if (node.depth === 1 && !titleDropped) {
          titleDropped = true;
          ctx.removeNode(node);
        }
      },
      link(node, ctx) {
        const url = rewrite(node.url);
        if (url) ctx.setProperty(node, 'url', url);
      },
      definition(node, ctx) {
        const url = rewrite(node.url);
        if (url) ctx.setProperty(node, 'url', url);
      },
    };
  };
}
