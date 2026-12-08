// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { Languages } from "lucide-react";
import { LOCALES, useT, type Locale } from "../i18n";

/** Language menu. The choice is kept in this browser. */
export function LanguagePicker({ className = "" }: { className?: string }) {
  const { locale, setLocale, t } = useT();
  return (
    <label className={`flex items-center gap-1.5 text-xs text-slate-400 ${className}`}>
      <Languages className="h-3.5 w-3.5 text-slate-500" aria-hidden />
      <span className="sr-only">{t("language.label")}</span>
      <select
        value={locale}
        onChange={(e) => setLocale(e.target.value as Locale)}
        className="rounded-md border border-line bg-surface px-1.5 py-1 text-xs text-slate-300 hover:border-slate-600"
      >
        {LOCALES.map((l) => (
          <option key={l.code} value={l.code} lang={l.code}>
            {l.name}
          </option>
        ))}
      </select>
    </label>
  );
}
