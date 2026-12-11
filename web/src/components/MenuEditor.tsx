// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { ArrowDown, ArrowUp, Eye, EyeOff, Loader2, RotateCcw, Star, X } from "lucide-react";
import { useT } from "../i18n";
import { fullLayout, type Layout, type MenuSection } from "../lib/menuLayout";

const iconButton =
  "rounded p-1 text-slate-400 hover:bg-raised hover:text-slate-100 disabled:opacity-30 disabled:hover:bg-transparent focus-visible:ring-1 focus-visible:ring-accent focus-visible:outline-none";

function move<T>(list: T[], from: number, to: number): T[] {
  if (to < 0 || to >= list.length) return list;
  const next = [...list];
  const [x] = next.splice(from, 1);
  next.splice(to, 0, x);
  return next;
}

/**
 * Arranges the menu: section order, page order, which section a page is in, hidden pages and
 * Favourites. Used for a pilot's own menu and for the org's default. It only arranges entries
 * the editor's user can see; the server and the menu still check access.
 */
export function MenuEditor({
  title,
  intro,
  available,
  initial,
  resetLabel,
  onSave,
  onReset,
  onClose,
}: {
  title: string;
  intro: string;
  available: MenuSection[];
  initial: Layout | null;
  resetLabel: string;
  onSave: (layout: Layout) => Promise<void>;
  onReset: () => Promise<void>;
  onClose: () => void;
}) {
  const { t } = useT();
  const [layout, setLayout] = useState<Layout>(() => fullLayout(available, initial));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const byKey = new Map(available.flatMap((s) => s.entries.map((e) => [e.key, e] as const)));
  const titleOf = (id: string) => {
    const s = available.find((x) => x.id === id);
    return s ? t(s.title) : id;
  };
  const hidden = new Set(layout.hidden);
  const favourite = new Set(layout.favourites);

  const toggle = (list: "hidden" | "favourites", key: string) =>
    setLayout((l) => ({
      ...l,
      [list]: l[list].includes(key) ? l[list].filter((k) => k !== key) : [...l[list], key],
    }));
  const moveItem = (sectionIndex: number, from: number, to: number) =>
    setLayout((l) => ({
      ...l,
      sections: l.sections.map((s, i) => (i === sectionIndex ? { ...s, items: move(s.items, from, to) } : s)),
    }));
  const moveToSection = (key: string, target: string) =>
    setLayout((l) => ({
      ...l,
      sections: l.sections.map((s) =>
        s.id === target
          ? { ...s, items: [...s.items.filter((k) => k !== key), key] }
          : { ...s, items: s.items.filter((k) => k !== key) },
      ),
    }));

  const run = async (fn: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await fn();
      onClose();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  // Drawn on <body>: a card with a transform (the rise animation) would otherwise trap a
  // fixed overlay inside itself.
  return createPortal(
    <div className="fixed inset-0 z-50 flex items-start justify-center overflow-y-auto bg-black/60 p-4 sm:p-10" onClick={onClose}>
      <div
        role="dialog"
        aria-modal="true"
        aria-labelledby="menu-editor-title"
        className="w-full max-w-2xl rounded-2xl border border-line bg-surface p-5 shadow-xl"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="mb-3 flex items-start justify-between gap-3">
          <div>
            <h2 id="menu-editor-title" className="text-base font-semibold text-slate-100">
              {title}
            </h2>
            <p className="mt-1 text-xs text-slate-400">{intro}</p>
          </div>
          <button type="button" className={iconButton} onClick={onClose} aria-label={t("menu.close")}>
            <X className="h-4 w-4" />
          </button>
        </div>

        <section className="mb-4 rounded-xl border border-line p-3">
          <h3 className="mb-1 flex items-center gap-1.5 text-[11px] font-bold tracking-widest text-slate-500 uppercase">
            <Star className="h-3 w-3" /> {t("nav.section.favourites")}
          </h3>
          {layout.favourites.length === 0 && <p className="text-xs text-slate-500">{t("menu.noFavourites")}</p>}
          <ul className="space-y-0.5">
            {layout.favourites.map((key, i) => {
              const e = byKey.get(key);
              if (!e) return null;
              const Icon = e.icon;
              return (
                <li key={key} className="flex items-center gap-2 rounded px-1 py-0.5 text-sm text-slate-200">
                  <Icon className="h-4 w-4 shrink-0 text-slate-400" />
                  <span className="flex-1 truncate">{e.label}</span>
                  <button type="button" className={iconButton} disabled={i === 0} aria-label={t("menu.moveUp", { name: e.label })}
                    onClick={() => setLayout((l) => ({ ...l, favourites: move(l.favourites, i, i - 1) }))}>
                    <ArrowUp className="h-3.5 w-3.5" />
                  </button>
                  <button type="button" className={iconButton} disabled={i === layout.favourites.length - 1} aria-label={t("menu.moveDown", { name: e.label })}
                    onClick={() => setLayout((l) => ({ ...l, favourites: move(l.favourites, i, i + 1) }))}>
                    <ArrowDown className="h-3.5 w-3.5" />
                  </button>
                  <button type="button" className={iconButton} aria-label={t("menu.unpin", { name: e.label })} onClick={() => toggle("favourites", key)}>
                    <X className="h-3.5 w-3.5" />
                  </button>
                </li>
              );
            })}
          </ul>
        </section>

        <div className="space-y-3">
          {layout.sections.map((section, si) => (
            <section key={section.id} className="rounded-xl border border-line p-3">
              <div className="mb-1 flex items-center gap-2">
                <h3 className="flex-1 text-[11px] font-bold tracking-widest text-slate-500 uppercase">{titleOf(section.id)}</h3>
                <button type="button" className={iconButton} disabled={si === 0} aria-label={t("menu.moveUp", { name: titleOf(section.id) })}
                  onClick={() => setLayout((l) => ({ ...l, sections: move(l.sections, si, si - 1) }))}>
                  <ArrowUp className="h-3.5 w-3.5" />
                </button>
                <button type="button" className={iconButton} disabled={si === layout.sections.length - 1} aria-label={t("menu.moveDown", { name: titleOf(section.id) })}
                  onClick={() => setLayout((l) => ({ ...l, sections: move(l.sections, si, si + 1) }))}>
                  <ArrowDown className="h-3.5 w-3.5" />
                </button>
              </div>
              {section.items.length === 0 && <p className="text-xs text-slate-500">{t("menu.emptySection")}</p>}
              <ul className="space-y-0.5">
                {section.items.map((key, i) => {
                  const e = byKey.get(key);
                  if (!e) return null;
                  const Icon = e.icon;
                  const off = hidden.has(key);
                  return (
                    <li key={key} className={`flex items-center gap-2 rounded px-1 py-0.5 text-sm ${off ? "text-slate-500 line-through" : "text-slate-200"}`}>
                      <Icon className="h-4 w-4 shrink-0 text-slate-400" />
                      <span className="flex-1 truncate">{e.label}</span>
                      <select
                        className="rounded border border-line bg-raised px-1 py-0.5 text-xs text-slate-300"
                        value={section.id}
                        aria-label={t("menu.section", { name: e.label })}
                        onChange={(ev) => moveToSection(key, ev.target.value)}
                      >
                        {layout.sections.map((s) => (
                          <option key={s.id} value={s.id}>{titleOf(s.id)}</option>
                        ))}
                      </select>
                      <button type="button" className={iconButton} disabled={i === 0} aria-label={t("menu.moveUp", { name: e.label })} onClick={() => moveItem(si, i, i - 1)}>
                        <ArrowUp className="h-3.5 w-3.5" />
                      </button>
                      <button type="button" className={iconButton} disabled={i === section.items.length - 1} aria-label={t("menu.moveDown", { name: e.label })} onClick={() => moveItem(si, i, i + 1)}>
                        <ArrowDown className="h-3.5 w-3.5" />
                      </button>
                      <button type="button" className={`${iconButton} ${favourite.has(key) ? "text-amber-300" : ""}`} aria-pressed={favourite.has(key)}
                        aria-label={t(favourite.has(key) ? "menu.unpin" : "menu.pin", { name: e.label })} onClick={() => toggle("favourites", key)}>
                        <Star className="h-3.5 w-3.5" fill={favourite.has(key) ? "currentColor" : "none"} />
                      </button>
                      <button type="button" className={iconButton} aria-pressed={off}
                        aria-label={t(off ? "menu.show" : "menu.hide", { name: e.label })} onClick={() => toggle("hidden", key)}>
                        {off ? <EyeOff className="h-3.5 w-3.5" /> : <Eye className="h-3.5 w-3.5" />}
                      </button>
                    </li>
                  );
                })}
              </ul>
            </section>
          ))}
        </div>

        <p className="mt-3 text-xs text-slate-500">{t("menu.accessNote")}</p>
        {error && <p className="mt-2 text-xs text-red-300">{error}</p>}
        <div className="mt-4 flex flex-wrap justify-between gap-2">
          <button type="button" disabled={busy} onClick={() => void run(onReset)}
            className="inline-flex items-center gap-1.5 rounded-lg border border-line px-3 py-1.5 text-xs text-slate-300 hover:bg-raised">
            <RotateCcw className="h-3.5 w-3.5" /> {resetLabel}
          </button>
          <div className="flex gap-2">
            <button type="button" onClick={onClose} className="rounded-lg border border-line px-3 py-1.5 text-xs text-slate-300 hover:bg-raised">
              {t("menu.cancel")}
            </button>
            <button type="button" disabled={busy} onClick={() => void run(() => onSave(layout))}
              className="inline-flex items-center gap-1.5 rounded-lg bg-accent px-3 py-1.5 text-xs font-semibold text-canvas hover:brightness-110 disabled:opacity-40">
              {busy && <Loader2 className="h-3.5 w-3.5 animate-spin" />} {t("menu.save")}
            </button>
          </div>
        </div>
      </div>
    </div>,
    document.body,
  );
}
