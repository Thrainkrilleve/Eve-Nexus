// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

// Fails the build on a broken link between pages, or a link to a heading that isn't there.
// It reads the built site in dist/, so it checks what readers get, in every language.
// (starlight-links-validator only understands pages kept in src/content/docs/; ours are in docs/.)
// The redirects in public/_redirects are not checked.

import { readdirSync, readFileSync, existsSync, statSync } from 'node:fs';
import path from 'node:path';

const dist = path.resolve(process.argv[2] ?? 'dist');
const base = (process.env.DOCS_BASE ?? '/').replace(/\/?$/, '/');

const htmlFiles = [];
(function walk(dir) {
  for (const e of readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name);
    if (e.isDirectory()) walk(p);
    else if (e.name.endsWith('.html')) htmlFiles.push(p);
  }
})(dist);

const idsCache = new Map();
const idsOf = (file) => {
  if (!idsCache.has(file)) {
    const html = readFileSync(file, 'utf8');
    idsCache.set(file, new Set([...html.matchAll(/\sid="([^"]+)"/g)].map((m) => m[1])));
  }
  return idsCache.get(file);
};

let bad = 0;
for (const file of htmlFiles) {
  const html = readFileSync(file, 'utf8');
  if (html.includes('http-equiv="refresh"')) continue; // redirect pages for old URLs
  const article = html.match(/<main[\s\S]*<\/main>/)?.[0] ?? '';
  for (const [, href] of article.matchAll(/<a\s[^>]*href="([^"]+)"/g)) {
    if (!href.startsWith(base)) continue;
    const [p, hash] = href.slice(base.length).split('#');
    let target = path.join(dist, decodeURIComponent(p));
    if (existsSync(target) && statSync(target).isDirectory()) target = path.join(target, 'index.html');
    const where = path.relative(dist, file);
    if (!existsSync(target)) {
      console.error(`${where}: broken link ${href}`);
      bad++;
    } else if (hash && target.endsWith('.html') && !idsOf(target).has(decodeURIComponent(hash))) {
      console.error(`${where}: no heading #${hash} in ${href}`);
      bad++;
    }
  }
}
console.log(`Checked links in ${htmlFiles.length} pages: ${bad} broken.`);
process.exit(bad ? 1 : 0);
