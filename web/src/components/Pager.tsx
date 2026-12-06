// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useEffect, useMemo, useState } from "react";
import { ChevronLeft, ChevronRight, Search } from "lucide-react";

/** Every list that can grow shows at most this many rows at a time. */
export const PAGE_SIZE = 50;

/**
 * Splits `items` into pages of PAGE_SIZE. Goes back to the first page when
 * `resetKey` changes (a new search or filter), and clamps when the list shrinks.
 */
export function usePaged<T>(items: T[], resetKey: unknown = null) {
  const [page, setPage] = useState(0);
  const pages = Math.max(1, Math.ceil(items.length / PAGE_SIZE));

  useEffect(() => setPage(0), [resetKey]);
  const current = Math.min(page, pages - 1);

  const rows = useMemo(() => items.slice(current * PAGE_SIZE, (current + 1) * PAGE_SIZE), [items, current]);
  return {
    rows,
    pager: { page: current, pages, total: items.length, setPage },
  };
}

export function Pager({ page, pages, total, setPage }: { page: number; pages: number; total: number; setPage: (p: number) => void }) {
  if (pages <= 1) return null;
  const from = page * PAGE_SIZE + 1;
  const to = Math.min(total, (page + 1) * PAGE_SIZE);
  const btn = "rounded-md p-1.5 text-slate-400 hover:bg-raised hover:text-slate-100 disabled:opacity-30 disabled:hover:bg-transparent";
  return (
    <nav className="mt-3 flex items-center justify-end gap-2 text-xs text-slate-400" aria-label="Pages">
      <span className="font-mono-tabular">
        {from}–{to} of {total}
      </span>
      <button className={btn} onClick={() => setPage(page - 1)} disabled={page === 0} aria-label="Previous page">
        <ChevronLeft className="h-4 w-4" />
      </button>
      <span className="font-mono-tabular">
        {page + 1} / {pages}
      </span>
      <button className={btn} onClick={() => setPage(page + 1)} disabled={page >= pages - 1} aria-label="Next page">
        <ChevronRight className="h-4 w-4" />
      </button>
    </nav>
  );
}

/** Small search box used above paged lists. */
export function ListSearch({
  value,
  onChange,
  placeholder,
  className = "w-56",
}: {
  value: string;
  onChange: (v: string) => void;
  placeholder: string;
  className?: string;
}) {
  return (
    <label className="relative block">
      <Search className="pointer-events-none absolute top-2 left-2.5 h-3.5 w-3.5 text-slate-500" />
      <input
        value={value}
        onChange={(e) => onChange(e.target.value)}
        placeholder={placeholder}
        aria-label={placeholder}
        className={`${className} rounded-lg border border-line bg-canvas py-1.5 pr-3 pl-8 text-sm text-slate-200 placeholder:text-slate-500`}
      />
    </label>
  );
}
