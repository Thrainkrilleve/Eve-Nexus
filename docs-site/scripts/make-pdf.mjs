// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

// Builds dist/sovrel-docs.pdf: every English page, in sidebar order, as one printable manual
// with a cover, a contents list and the PDF outline. Runs after `astro build`: it serves dist/,
// opens each page in Chrome or Chromium (so Mermaid diagrams are drawn), takes the article and
// prints them together with the site's own styles.
//
// Browser: PDF_BROWSER=/path/to/chrome, else Google Chrome (installed on GitHub's runners), else
// a chromium on the PATH. SKIP_PDF=1 skips it for a quick local build; the link check then
// reports the missing PDF.

import { createReadStream, existsSync, statSync } from 'node:fs';
import { createServer } from 'node:http';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { chromium } from 'playwright-core';
import { PAGES, slugOf } from '../src/pages.mjs';

if (process.env.SKIP_PDF) {
  console.log('make-pdf: skipped (SKIP_PDF is set).');
  process.exit(0);
}

const dist = path.resolve('dist');
const base = (process.env.DOCS_BASE ?? '/').replace(/\/?$/, '/');
const TYPES = { '.html': 'text/html', '.css': 'text/css', '.js': 'text/javascript', '.svg': 'image/svg+xml',
  '.png': 'image/png', '.webp': 'image/webp', '.jpg': 'image/jpeg', '.woff2': 'font/woff2', '.json': 'application/json' };

// A minimal static server for dist/, with the site's base path.
const server = createServer((req, res) => {
  const url = decodeURIComponent(new URL(req.url, 'http://x').pathname);
  let file = path.join(dist, url.startsWith(base) ? url.slice(base.length) : url);
  if (!file.startsWith(dist)) return res.writeHead(403).end();
  if (existsSync(file) && statSync(file).isDirectory()) file = path.join(file, 'index.html');
  if (!existsSync(file)) return res.writeHead(404).end();
  res.writeHead(200, { 'content-type': TYPES[path.extname(file)] ?? 'application/octet-stream' });
  createReadStream(file).pipe(res);
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${server.address().port}`;

function findBrowser() {
  if (process.env.PDF_BROWSER) return { executablePath: process.env.PDF_BROWSER };
  for (const name of ['google-chrome', 'google-chrome-stable', 'chromium', 'chromium-browser']) {
    try {
      return { executablePath: execFileSync('which', [name], { encoding: 'utf8' }).trim() };
    } catch {}
  }
  throw new Error('make-pdf: no Chrome or Chromium found. Set PDF_BROWSER, or SKIP_PDF=1 to skip.');
}

const browser = await chromium.launch(findBrowser());
try {
  const page = await browser.newPage();
  const sections = [];
  for (const source of PAGES) {
    const url = `${origin}${base}${slugOf(source) ? `${slugOf(source)}/` : ''}`;
    await page.goto(url, { waitUntil: 'networkidle' });
    // Wait for Mermaid, if the page has a diagram.
    await page.waitForFunction(() => !document.querySelector('pre.mermaid:not([data-processed])'), null, { timeout: 15000 });
    sections.push(
      await page.evaluate(() => {
        const title = document.querySelector('main h1')?.textContent?.trim() ?? '';
        const body = document.querySelector('main .sl-markdown-content')?.cloneNode(true);
        body?.querySelectorAll('.sl-anchor-link, script').forEach((n) => n.remove());
        // Links between pages point at the published site, so they work from the PDF.
        body?.querySelectorAll('a[href^="/"]').forEach((a) => a.setAttribute('href', `https://docs.thrainkrill.space${a.getAttribute('href')}`));
        return { title, html: body?.innerHTML ?? '' };
      }),
    );
  }

  // One document with the site's styles, in the light theme.
  await page.goto(`${origin}${base}`, { waitUntil: 'networkidle' });
  const version = new Date().toISOString().slice(0, 10);
  await page.evaluate(
    ({ sections, version }) => {
      document.documentElement.dataset.theme = 'light';
      const esc = (s) => s.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]);
      const toc = sections.map((s, i) => `<li><a href="#pdf-${i}">${esc(s.title)}</a></li>`).join('');
      const body = sections
        .map((s, i) => `<section class="pdf-page"><h1 id="pdf-${i}">${esc(s.title)}</h1><div class="sl-markdown-content">${s.html}</div></section>`)
        .join('');
      document.body.innerHTML = `
        <style>
          body { padding: 0; background: #fff; }
          .pdf-cover { height: 24cm; display: flex; flex-direction: column; justify-content: center; }
          .pdf-cover h1 { font-size: 3rem; margin: 0; }
          .pdf-cover p { color: #555; font-size: 1.1rem; }
          .pdf-page { break-before: page; }
          .pdf-page > h1 { font-size: 2rem; margin: 0 0 1.5rem; }
          .pdf-toc { break-before: page; }
          .pdf-toc li { margin: 0.3rem 0; }
          pre, table, img, svg { break-inside: avoid; }
          .sl-markdown-content { max-width: none; }
        </style>
        <section class="pdf-cover"><h1>Sovrel documentation</h1>
          <p>Self-hosted auth and member management for EVE Online alliances and corporations.</p>
          <p>docs.thrainkrill.space · built ${version}</p></section>
        <section class="pdf-toc"><h1>Contents</h1><ol>${toc}</ol></section>
        <main>${body}</main>`;
    },
    { sections, version },
  );
  await page.emulateMedia({ media: 'print' });
  await page.pdf({
    path: path.join(dist, 'sovrel-docs.pdf'),
    format: 'A4',
    margin: { top: '1.5cm', bottom: '1.5cm', left: '1.5cm', right: '1.5cm' },
    printBackground: true,
    outline: true,
    tagged: true,
    displayHeaderFooter: true,
    headerTemplate: '<span></span>',
    footerTemplate: '<div style="font-size:8px;width:100%;text-align:center;color:#777"><span class="pageNumber"></span> / <span class="totalPages"></span></div>',
  });
  console.log(`make-pdf: wrote dist/sovrel-docs.pdf (${sections.length} pages of docs).`);
} finally {
  await browser.close();
  server.close();
}
