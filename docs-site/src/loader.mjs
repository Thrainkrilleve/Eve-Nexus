// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

// Loads the how-to pages straight from docs/ instead of Starlight's src/content/docs/.
// Starlight wants a `title` in each page's front matter. Our pages are plain Markdown that also
// reads well on GitHub, so the title comes from the page's `# ` heading instead (and the search
// description from its first paragraph), and
// plugins/sovrel-markdown.mjs removes that heading from the body so it isn't shown twice.

import { glob } from 'astro/loaders';
import path from 'node:path';
import { DOCS_DIR, descriptionOf, idOf, patterns, titleOf } from './pages.mjs';

export function docsFolderLoader() {
  const inner = glob({
    base: DOCS_DIR,
    pattern: patterns(),
    generateId: ({ entry }) => idOf(entry),
  });
  return {
    name: 'sovrel-docs-loader',
    load(context) {
      const parseData = context.parseData;
      return inner.load({
        ...context,
        parseData(props) {
          if (props.data && props.filePath) {
            const file = path.resolve(props.filePath);
            props = {
              ...props,
              data: {
                ...props.data,
                title: props.data.title ?? titleOf(file),
                description: props.data.description ?? descriptionOf(file),
              },
            };
          }
          return parseData(props);
        },
      });
    },
  };
}
