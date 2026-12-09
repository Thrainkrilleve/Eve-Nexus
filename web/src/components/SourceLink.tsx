// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useEffect, useState } from "react";
import { useT } from "../i18n";

/** Same default as `config::DEFAULT_SOURCE_URL`, used if the API cannot be reached. */
const DEFAULT_SOURCE_URL = "https://github.com/Thrainkrilleve/Sovrel";

function isHttpUrl(value: string): boolean {
  try {
    const url = new URL(value);
    return (url.protocol === "https:" || url.protocol === "http:") && url.username === "" && url.password === "";
  } catch {
    return false;
  }
}

/**
 * AGPL section 13: a link to the source of the copy that is serving this page.
 * The server reads `SOURCE_URL` and falls back to the repository above.
 */
export function SourceLink({ className }: { className?: string }) {
  const { t } = useT();
  const [href, setHref] = useState(DEFAULT_SOURCE_URL);

  useEffect(() => {
    const ctrl = new AbortController();
    fetch("/api/v1/source", { credentials: "same-origin", signal: ctrl.signal })
      .then(async (res) => {
        if (!res.ok) return;
        const body = (await res.json()) as { source_url?: unknown };
        if (typeof body.source_url === "string" && isHttpUrl(body.source_url)) {
          setHref(body.source_url);
        }
      })
      .catch(() => {
        // Keep the default repository.
      });
    return () => ctrl.abort();
  }, []);

  return (
    <a className={className} href={href} rel="noreferrer" target="_blank">
      {t("shell.source")}
    </a>
  );
}
