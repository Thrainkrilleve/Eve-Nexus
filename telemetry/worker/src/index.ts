// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

// Receives the opt-in daily report from EVE Nexus installs (docs/design/telemetry.md).
// Stores one row per install per UTC day. Never reads or stores the IP address, headers
// or location of the sender.

interface D1Statement {
  bind(...values: unknown[]): D1Statement;
  run(): Promise<unknown>;
}
interface D1Database {
  prepare(sql: string): D1Statement;
}
interface Env {
  DB: D1Database;
}

const MAX_BODY = 1024;
const MAX_COUNT = 1_000_000_000;
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const VERSION = /^[0-9A-Za-z.+-]{1,32}$/;
const COUNT_KEYS = ["server_errors", "job_failures", "jobs_dead_lettered"] as const;

export interface Report {
  install_id: string;
  version: string;
  counts: Record<(typeof COUNT_KEYS)[number], number>;
}

const isObject = (v: unknown): v is Record<string, unknown> =>
  typeof v === "object" && v !== null && !Array.isArray(v);

const sameKeys = (o: Record<string, unknown>, keys: readonly string[]) => {
  const have = Object.keys(o).sort();
  const want = [...keys].sort();
  return have.length === want.length && have.every((k, i) => k === want[i]);
};

/** Returns the report, or null when anything about it is unexpected. */
export function parseReport(body: unknown): Report | null {
  if (!isObject(body) || !sameKeys(body, ["schema", "install_id", "version", "counts"])) return null;
  if (body.schema !== 1) return null;
  if (typeof body.install_id !== "string" || !UUID.test(body.install_id)) return null;
  if (typeof body.version !== "string" || !VERSION.test(body.version)) return null;
  const counts = body.counts;
  if (!isObject(counts) || !sameKeys(counts, COUNT_KEYS)) return null;
  for (const k of COUNT_KEYS) {
    const n = counts[k];
    if (typeof n !== "number" || !Number.isInteger(n) || n < 0 || n > MAX_COUNT) return null;
  }
  return {
    install_id: body.install_id,
    version: body.version,
    counts: counts as Report["counts"],
  };
}

const reply = (status: number) => new Response(null, { status });

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    const url = new URL(request.url);
    if (url.pathname !== "/v1/report") return reply(404);
    if (request.method !== "POST") return reply(405);

    const text = await request.text();
    if (text.length > MAX_BODY) return reply(413);
    let body: unknown;
    try {
      body = JSON.parse(text);
    } catch {
      return reply(400);
    }
    const report = parseReport(body);
    if (!report) return reply(400);

    const now = new Date().toISOString();
    await env.DB.prepare(
      `INSERT INTO reports (install_id, day, version, server_errors, job_failures, jobs_dead_lettered, received_at)
       VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
       ON CONFLICT (install_id, day) DO UPDATE SET
         version = excluded.version,
         server_errors = excluded.server_errors,
         job_failures = excluded.job_failures,
         jobs_dead_lettered = excluded.jobs_dead_lettered,
         received_at = excluded.received_at`,
    )
      .bind(
        report.install_id,
        now.slice(0, 10),
        report.version,
        report.counts.server_errors,
        report.counts.job_failures,
        report.counts.jobs_dead_lettered,
        now,
      )
      .run();
    return reply(204);
  },

  // Daily (see [triggers] in wrangler.toml): reports are kept for a year.
  async scheduled(_event: unknown, env: Env): Promise<void> {
    await env.DB.prepare("DELETE FROM reports WHERE day < date('now', '-365 days')").run();
  },
};
