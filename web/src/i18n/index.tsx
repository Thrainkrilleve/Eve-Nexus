// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

/**
 * Translations for the web app. See docs/design/i18n.md.
 *
 * Catalogues are flat JSON files in ./locales, one per language. English (en.json) is the source:
 * every key lives there first, and other languages may leave keys out (they show in English).
 * Keys use i18next-style plural suffixes (`_one`, `_other`, ...) and `{{name}}` placeholders, so
 * translation tools such as Weblate and Crowdin read the files as they are.
 */

import { createContext, Fragment, useCallback, useContext, useEffect, useMemo, useState, type ReactNode } from "react";
import en from "./locales/en.json";

type Catalogue = Record<string, string>;
type PluralSuffix = "zero" | "one" | "two" | "few" | "many" | "other";
type StripPlural<K> = K extends `${infer Base}_${PluralSuffix}` ? Base : K;

/** Every message key, with plural forms folded into their base key. */
export type MessageKey = StripPlural<keyof typeof en>;
export type Vars = Record<string, string | number>;

/** Languages offered in the picker. `name` is the language's own name for itself. */
export const LOCALES = [
  { code: "en", name: "English" },
  { code: "de", name: "Deutsch" },
  { code: "ru", name: "Русский" },
  { code: "zh-Hans", name: "简体中文" },
] as const;
export type Locale = (typeof LOCALES)[number]["code"];
const DEFAULT_LOCALE: Locale = "en";
const STORAGE_KEY = "sovrel.locale";

// Other languages load on demand, each in its own chunk.
const loaders = import.meta.glob<Catalogue>(["./locales/*.json", "!./locales/en.json"], { import: "default" });

const isLocale = (code: string | null | undefined): code is Locale => LOCALES.some((l) => l.code === code);

/** Browser language tags that mean a catalogue with a longer code. Simplified Chinese is written
 *  zh-CN, zh-SG or zh-Hans-*; Traditional (zh-TW, zh-HK, zh-Hant-*) stays on English for now. */
function aliasOf(tag: string): Locale | undefined {
  if (tag === "zh" || tag === "zh-cn" || tag === "zh-sg" || tag.startsWith("zh-hans")) return "zh-Hans";
  return undefined;
}

/** The pilot's saved choice, then the browser's languages (de-AT matches de), then English. */
export function detectLocale(): Locale {
  try {
    const saved = localStorage.getItem(STORAGE_KEY);
    if (isLocale(saved)) return saved;
  } catch {
    // Storage blocked: fall through to the browser.
  }
  for (const tag of navigator.languages ?? [navigator.language]) {
    const lower = tag.toLowerCase();
    if (isLocale(lower)) return lower;
    const alias = aliasOf(lower);
    if (alias) return alias;
    const base = lower.split("-")[0];
    if (isLocale(base)) return base;
  }
  return DEFAULT_LOCALE;
}

// Module-level copy for code outside React (formatters, API error text).
let activeLocale: Locale = DEFAULT_LOCALE;
let activeMessages: Catalogue = en;

/** The language the app is showing right now, for `Intl` formatters outside components. */
export const currentLocale = (): Locale => activeLocale;

function interpolate(text: string, vars?: Vars): string {
  if (!vars) return text;
  return text.replace(/\{\{\s*(\w+)\s*\}\}/g, (whole, name: string) => (name in vars ? String(vars[name]) : whole));
}

function lookup(messages: Catalogue, locale: Locale, key: string, vars?: Vars): string | undefined {
  if (vars && typeof vars.count === "number") {
    const form = new Intl.PluralRules(locale).select(vars.count);
    return messages[`${key}_${form}`] ?? messages[`${key}_other`] ?? messages[key];
  }
  return messages[key];
}

/** Translate outside React. Inside components, use `useT()` so a language change re-renders. */
export function translate(key: MessageKey, vars?: Vars, locale: Locale = activeLocale, messages: Catalogue = activeMessages): string {
  // Numbers in messages follow the language too ("1.234" in German).
  const shown = vars && Object.fromEntries(Object.entries(vars).map(([k, v]) => [k, typeof v === "number" ? new Intl.NumberFormat(locale).format(v) : v]));
  const text = lookup(messages, locale, key, vars) ?? lookup(en, "en", key, vars);
  if (text === undefined) {
    if (import.meta.env.DEV) console.warn(`i18n: missing key "${key}"`);
    return key;
  }
  return interpolate(text, shown);
}

export interface I18n {
  locale: Locale;
  setLocale: (locale: Locale) => void;
  /** Plain text. Pass `count` to pick a plural form. */
  t: (key: MessageKey, vars?: Vars) => string;
  /** Like `t`, but placeholders may be React nodes (links, `<code>`). */
  rich: (key: MessageKey, nodes: Record<string, ReactNode>) => ReactNode;
}

const I18nContext = createContext<I18n | null>(null);

export function I18nProvider({ children }: { children: ReactNode }) {
  const [locale, setLocaleState] = useState<Locale>(() => detectLocale());
  const [messages, setMessages] = useState<Catalogue>(en);

  useEffect(() => {
    let live = true;
    const apply = (m: Catalogue) => {
      if (!live) return;
      activeLocale = locale;
      activeMessages = m;
      setMessages(m);
      document.documentElement.lang = locale;
    };
    const load = loaders[`./locales/${locale}.json`];
    if (locale === "en" || !load) apply(en);
    else load().then(apply, () => apply(en));
    return () => {
      live = false;
    };
  }, [locale]);

  const setLocale = useCallback((next: Locale) => {
    try {
      localStorage.setItem(STORAGE_KEY, next);
    } catch {
      // Not saved; it still applies to this visit.
    }
    setLocaleState(next);
  }, []);

  const value = useMemo<I18n>(() => {
    const t = (key: MessageKey, vars?: Vars) => translate(key, vars, locale, messages);
    const rich = (key: MessageKey, nodes: Record<string, ReactNode>) => {
      const text = t(key);
      // Split on {{name}} and drop the matching node in its place.
      return text.split(/(\{\{\s*\w+\s*\}\})/g).map((part, i) => {
        const name = /^\{\{\s*(\w+)\s*\}\}$/.exec(part)?.[1];
        return <Fragment key={i}>{name && name in nodes ? nodes[name] : part}</Fragment>;
      });
    };
    return { locale, setLocale, t, rich };
  }, [locale, messages, setLocale]);

  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

export function useT(): I18n {
  const ctx = useContext(I18nContext);
  if (!ctx) throw new Error("useT() needs <I18nProvider> above it");
  return ctx;
}
