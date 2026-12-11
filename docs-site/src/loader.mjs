// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

// Loads the how-to pages straight from docs/ instead of Starlight's src/content/docs/.
// Starlight wants a `title` in each page's front matter. Our pages are plain Markdown that also
// reads well on GitHub, so the title comes from the page's `# ` heading instead (and the search
// description from its first paragraph), and
// plugins/sovrel-markdown.mjs removes that heading from the body so it isn't shown twice.

import { glob } from 'astro/loaders';
import path from 'node:path';
import { DOCS_DIR, TAGS, descriptionOf, idOf, patterns, splitLocale, titleOf } from './pages.mjs';

// Blog posts live in src/content/docs/blog/ (starlight-blog only finds posts there) and are
// loaded by a second glob loader into the same collection. Each loader sees only its own entries,
// so neither removes the other's when it prunes deleted files.
const isBlog = (id) => id === 'blog' || id.startsWith('blog/');
const scoped = (store, mine) => new Proxy(store, {
  get(target, prop) {
    if (prop === 'keys') return () => target.keys().filter(mine);
    const value = Reflect.get(target, prop, target);
    return typeof value === 'function' ? value.bind(target) : value;
  },
});

export function docsFolderLoader() {
  const blog = glob({ base: './src/content/docs', pattern: 'blog/**/*.md' });
  const inner = glob({
    base: DOCS_DIR,
    pattern: patterns(),
    generateId: ({ entry }) => idOf(entry),
  });
  return {
    name: 'sovrel-docs-loader',
    async load(context) {
      const parseData = context.parseData;
      await blog.load({ ...context, store: scoped(context.store, isBlog) });
      return inner.load({
        ...context,
        store: scoped(context.store, (id) => !isBlog(id)),
        parseData(props) {
          if (props.data && props.filePath) {
            const file = path.resolve(props.filePath);
            const { locale, source } = splitLocale(path.relative(DOCS_DIR, file).split(path.sep).join('/'));
            props = {
              ...props,
              data: {
                ...props.data,
                title: props.data.title ?? titleOf(file),
                description: props.data.description ?? descriptionOf(file),
                // Tags on English pages only: starlight-tags lists every tagged page under each
                // language's tag pages and adds the language itself, so /de/tags/… links to the
                // German pages through their English entries.
                tags: props.data.tags ?? (locale ? undefined : TAGS[source]),
              },
            };
          }
          return parseData(props);
        },
      });
    },
  };
}
