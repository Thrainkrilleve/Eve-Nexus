// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useEffect, useState } from "react";
import { Snowflake } from "lucide-react";
import { apiGet, errorMessage } from "../lib/api";
import { evePortrait } from "../lib/eveImages";

/* Mirrors crates/core-api/src/hr_snapshot.rs */
interface SnapshotTable {
  title: string;
  columns: string[];
  rows: unknown[][];
  truncated: boolean;
}
interface Snapshot {
  character_id: number;
  character_name: string | null;
  category: string;
  data: { tables: SnapshotTable[] };
  captured_at: string | null;
  frozen_at: string;
}

const ISO = /^\d{4}-\d{2}-\d{2}(T[\d:.]+(Z|[+-]\d{2}:?\d{2})?)?$/;
const date = (s: string) =>
  new Date(s).toLocaleString(undefined, {
    dateStyle: "medium",
    timeStyle: "short",
  });

function cell(v: unknown): string {
  if (v === null || v === undefined || v === "") return "–";
  if (typeof v === "boolean") return v ? "yes" : "no";
  if (typeof v === "number") return v.toLocaleString(undefined, { maximumFractionDigits: 2 });
  if (typeof v === "string" && ISO.test(v)) return v.length === 10 ? new Date(v).toLocaleDateString() : date(v);
  return String(v);
}

/**
 * What a pilot who applied shared before switching a category off (docs/design/recruitment.md).
 * Leaders and reviewers only; opening it is in the audit log.
 */
export function HrSnapshotTab({ accountId }: { accountId: string }) {
  const [list, setList] = useState<Snapshot[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    apiGet<Snapshot[]>(`/api/v1/accounts/${accountId}/hr-snapshots`)
      .then(setList)
      .catch((e) => setError(errorMessage(e)));
  }, [accountId]);

  if (error) return <p className="text-sm text-red-300">{error}</p>;
  if (!list) return <p className="text-xs text-slate-500">Loading…</p>;
  if (list.length === 0)
    return (
      <p className="rounded-2xl border border-dashed border-line px-5 py-8 text-center text-sm text-slate-500">
        No snapshot. A snapshot is kept when a pilot who applied to a corporation switches a category off.
      </p>
    );

  return (
    <div className="space-y-4">
      <p className="text-xs text-slate-500">
        Kept because this pilot applied to a corporation and later switched these categories off. Nothing new is read; the pilot no longer
        sees it. Deleted when the background-check retention runs out, or when the pilot shares the category again.
      </p>
      {list.map((s) => (
        <section key={`${s.character_id}-${s.category}`} className="rounded-2xl border border-line bg-surface p-4">
          <header className="mb-3 flex flex-wrap items-center gap-2">
            <img src={evePortrait("characters", s.character_id, 32)} alt="" className="h-6 w-6 rounded-full" />
            <h3 className="text-sm font-semibold text-slate-100">
              {s.character_name ?? s.character_id} · <span className="capitalize">{s.category}</span>
            </h3>
            <span className="flex items-center gap-1 rounded-full border border-sky-500/30 bg-sky-500/10 px-2 py-0.5 text-[11px] text-sky-200">
              <Snowflake className="h-3 w-3" />
              {s.captured_at ? `captured on ${date(s.captured_at)}, ` : ""}
              switched off since {date(s.frozen_at)}
            </span>
          </header>
          <div className="space-y-4">
            {s.data.tables.map((t) => (
              <div key={t.title}>
                <h4 className="mb-1 text-[11px] font-semibold tracking-wide text-slate-500 uppercase">
                  {t.title}{" "}
                  <span className="font-normal normal-case">
                    ({t.rows.length.toLocaleString()}
                    {t.truncated ? "+, the rest not kept" : ""})
                  </span>
                </h4>
                <div className="max-h-96 overflow-auto rounded-xl border border-line">
                  <table className="w-full text-xs">
                    <thead className="sticky top-0 bg-surface">
                      <tr>
                        {t.columns.map((c) => (
                          <th key={c} className="px-2 py-1.5 text-left font-semibold text-slate-400">
                            {c}
                          </th>
                        ))}
                      </tr>
                    </thead>
                    <tbody>
                      {t.rows.map((r, i) => (
                        <tr key={i} className="border-t border-line/60">
                          {r.map((v, j) => (
                            <td key={j} className="px-2 py-1 text-slate-200">
                              {cell(v)}
                            </td>
                          ))}
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              </div>
            ))}
          </div>
        </section>
      ))}
    </div>
  );
}
