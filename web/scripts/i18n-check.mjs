// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

// Compares every translation in src/i18n/locales with English (en.json).
// Fails on keys English does not have and on placeholders that differ from English.
// Keys a language has not translated yet do not fail: they show in English.
//
//   npm run i18n:check                  # summary and errors
//   npm run i18n:check -- --missing     # also list untranslated keys

import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const dir = join(dirname(fileURLToPath(import.meta.url)), "..", "src", "i18n", "locales");
const read = (file) => JSON.parse(readFileSync(join(dir, file), "utf8"));
const PLURAL = /_(zero|one|two|few|many|other)$/;
const base = (key) => key.replace(PLURAL, "");
const placeholders = (text) => [...text.matchAll(/\{\{\s*(\w+)\s*\}\}/g)].map((m) => m[1]).sort().join(",");

const en = read("en.json");
const enBases = new Set(Object.keys(en).map(base));
// Placeholders per base key; plural forms may drop {{count}} ("one alt"), so compare without it.
const enPlaceholders = new Map();
for (const [key, text] of Object.entries(en)) {
  enPlaceholders.set(base(key), placeholders(text.replaceAll(/\{\{\s*count\s*\}\}/g, "")));
}

let failed = false;
for (const file of readdirSync(dir).filter((f) => f.endsWith(".json") && f !== "en.json").sort()) {
  const messages = read(file);
  const problems = [];
  for (const [key, text] of Object.entries(messages)) {
    if (typeof text !== "string") problems.push(`${key}: not a string`);
    else if (!enBases.has(base(key))) problems.push(`${key}: not in en.json`);
    else if (placeholders(text.replaceAll(/\{\{\s*count\s*\}\}/g, "")) !== enPlaceholders.get(base(key)))
      problems.push(`${key}: placeholders differ from English`);
  }
  const have = new Set(Object.keys(messages).map(base));
  const missing = [...enBases].filter((k) => !have.has(k));
  const done = Math.round((100 * (enBases.size - missing.length)) / enBases.size);
  console.log(`${file}: ${done}% translated (${missing.length} of ${enBases.size} keys missing)`);
  if (process.argv.includes("--missing")) for (const k of missing) console.log(`  missing  ${k}`);
  for (const p of problems) console.log(`  ERROR    ${p}`);
  if (problems.length) failed = true;
}
process.exit(failed ? 1 : 0);
