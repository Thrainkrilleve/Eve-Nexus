// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { defineCollection, z } from 'astro:content';
import { i18nLoader } from '@astrojs/starlight/loaders';
import { docsSchema, i18nSchema } from '@astrojs/starlight/schema';
import { docsFolderLoader } from './loader.mjs';
import english from './content/i18n/en.json';

export const collections = {
  // Pages come from docs/ at the repository root; see loader.mjs.
  docs: defineCollection({ loader: docsFolderLoader(), schema: docsSchema() }),
  // UI strings: one JSON file per language in src/content/i18n/, translated in Weblate.
  // Starlight ships its own UI strings in 40 languages; ours are the sidebar labels, and every
  // key in en.json is allowed.
  i18n: defineCollection({
    loader: i18nLoader(),
    schema: i18nSchema({
      extend: z.object(Object.fromEntries(Object.keys(english).map((key) => [key, z.string().optional()]))),
    }),
  }),
};
