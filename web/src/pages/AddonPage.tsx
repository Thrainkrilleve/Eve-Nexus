// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { useEffect, useRef, useState } from "react";
import { useNavigate, useParams } from "react-router-dom";
import { KeyRound, Puzzle } from "lucide-react";
import { useT } from "../i18n";
import { useMe } from "../lib/me";
import { useAddonPages } from "../lib/addonPages";
import { apiGet, apiSend, errorMessage } from "../lib/api";
import { type AddonConsent, laterKey, needsConsent } from "../lib/addonConsents";

/** Messages a page sends through `sovrel-addon.js` (crates/core-api/src/addons/). */
type BridgeMessage =
  | { sovrel: 1; id: number; type: "call"; method: string; path: string; body: unknown }
  | { sovrel: 1; id: number; type: "me" | "theme" }
  | { sovrel: 1; id: 0; type: "navigate"; path: string }
  | { sovrel: 1; id: 0; type: "resize"; height: number };

const METHODS = new Set(["GET", "POST", "PUT", "PATCH", "DELETE"]);

/**
 * The address of a call into the add-on's own API, or null when the path could leave it
 * (`..`, encoded dots or slashes, backslashes, a second `//`). Checked again after the browser
 * resolves it.
 */
export function addonApiUrl(slug: string, path: string): string | null {
  if (typeof path !== "string" || !path.startsWith("/") || path.length > 2000) return null;
  const [route] = path.split("?");
  if (/\\|\/\/|%2e|%2f|%5c/i.test(route) || route.split("/").some((s) => s === "." || s === "..")) return null;
  if (!/^[A-Za-z0-9\-._~/%?=&+,:@!$'()*;]*$/.test(path)) return null;
  const base = `/api/v1/addons/${slug}`;
  const url = new URL(base + path, window.location.origin);
  return url.pathname === base || url.pathname.startsWith(`${base}/`) ? url.pathname + url.search : null;
}

function accent(): string {
  const rgb = getComputedStyle(document.documentElement).getPropertyValue("--nx-accent-rgb").trim();
  const parts = rgb.split(/\s+/).map(Number);
  if (parts.length !== 3 || parts.some((n) => !Number.isFinite(n))) return "#d4a64a";
  return `#${parts.map((n) => Math.round(n).toString(16).padStart(2, "0")).join("")}`;
}

/**
 * An add-on's page, in a sandboxed frame (docs/design/addons.md, slice 2). The frame has an
 * opaque origin and no network; this page answers its bridge messages, calling only that
 * add-on's own API as the signed-in pilot.
 */
export function AddonPage() {
  const { t } = useT();
  const { slug = "", "*": rest = "" } = useParams();
  const navigate = useNavigate();
  const { state } = useMe();
  const me = state.status === "ready" ? state.me : null;
  const pages = useAddonPages(!!me && !me.guest && !me.local);
  const frame = useRef<HTMLIFrameElement>(null);
  const [height, setHeight] = useState(600);
  // undefined while loading; null when nothing needs agreeing.
  const [consent, setConsent] = useState<AddonConsent | null | undefined>(undefined);
  const [consentError, setConsentError] = useState<string | null>(null);

  useEffect(() => {
    setConsent(undefined);
    apiGet<AddonConsent[]>("/api/v1/me/addon-consents")
      .then((all) => {
        const c = all.find((x) => x.slug === slug);
        setConsent(c && needsConsent(c) && !sessionStorage.getItem(laterKey(slug)) ? c : null);
      })
      // The page works without lending; don't block it on this.
      .catch(() => setConsent(null));
  }, [slug]);

  const path = rest.replace(/\/+$/, "");
  const page = pages?.pages.find((p) => p.slug === slug && p.path === path);
  const permissions = pages?.permissions[slug] ?? [];
  const main = me ? (me.characters.find((c) => c.is_main) ?? me.characters[0]) : undefined;

  useEffect(() => {
    if (!page) return;
    const onMessage = async (event: MessageEvent) => {
      const source = frame.current?.contentWindow;
      if (!source || event.source !== source) return;
      const m = event.data as BridgeMessage;
      if (!m || typeof m !== "object" || m.sovrel !== 1 || typeof m.id !== "number") return;
      const reply = (ok: boolean, result?: unknown, error?: string) =>
        source.postMessage({ sovrel: 1, id: m.id, ok, result, error }, "*");

      switch (m.type) {
        case "resize":
          if (Number.isFinite(m.height)) setHeight(Math.min(20000, Math.max(120, Math.ceil(m.height))));
          return;
        case "navigate":
          if (typeof m.path === "string" && m.path.startsWith("/") && !m.path.startsWith("//")) navigate(m.path);
          return;
        case "me":
          return reply(true, {
            character_id: main?.character_id ?? null,
            character_name: main?.character_name ?? null,
            permissions,
          });
        case "theme":
          return reply(true, { mode: "dark", accent: accent() });
        case "call": {
          const method = String(m.method).toUpperCase();
          const url = addonApiUrl(slug, m.path);
          if (!METHODS.has(method) || !url) return reply(false, undefined, "Not a call Sovrel passes on");
          try {
            const res = await fetch(url, {
              method,
              credentials: "same-origin",
              headers: m.body !== null && method !== "GET" ? { "Content-Type": "application/json" } : undefined,
              body: m.body !== null && method !== "GET" ? JSON.stringify(m.body) : undefined,
            });
            const text = await res.text();
            let body: unknown = text;
            try {
              body = text ? JSON.parse(text) : null;
            } catch {
              // Not JSON: hand over the text.
            }
            return reply(true, { status: res.status, body });
          } catch {
            return reply(false, undefined, "Sovrel couldn't reach the add-on");
          }
        }
      }
    };
    const listener = (e: MessageEvent) => void onMessage(e);
    window.addEventListener("message", listener);
    return () => window.removeEventListener("message", listener);
  }, [page, slug, navigate, main?.character_id, main?.character_name, permissions]);

  if (!pages || consent === undefined) return <p className="text-xs text-slate-500">{t("addonPage.loading")}</p>;
  if (!page) {
    return (
      <div className="rounded-xl border border-line bg-surface p-6">
        <h1 className="text-lg font-bold text-slate-100">{t("error.notFound.title")}</h1>
        <p className="mt-1 text-xs text-slate-400">{t("addonPage.missing")}</p>
      </div>
    );
  }
  if (consent) {
    const later = () => {
      sessionStorage.setItem(laterKey(slug), "1");
      setConsent(null);
    };
    const allow = () => {
      setConsentError(null);
      apiSend("PUT", `/api/v1/me/addon-consents/${encodeURIComponent(slug)}`)
        .then(() => setConsent(null))
        .catch((e) => setConsentError(errorMessage(e)));
    };
    return (
      <div className="mx-auto max-w-xl space-y-4 rounded-2xl border border-line bg-surface p-6">
        <div className="flex items-center gap-2">
          <KeyRound className="h-5 w-5 text-accent" aria-hidden="true" />
          <h1 className="text-lg font-bold text-slate-100">{t("addonPage.consent.title", { addon: consent.name })}</h1>
        </div>
        <p className="text-sm text-slate-300">{t("addonPage.consent.asks")}</p>
        <ul className="list-inside list-disc text-sm text-slate-200">
          {consent.categories.map((c) => (
            <li key={c.key}>{c.label}</li>
          ))}
        </ul>
        <p className="text-sm text-slate-400">{t("addonPage.consent.how")}</p>
        <p className="text-xs text-slate-500">{t("addonPage.consent.undo")}</p>
        {consentError && <p className="text-sm text-red-400">{consentError}</p>}
        <div className="flex gap-2">
          <button
            onClick={allow}
            className="inline-flex items-center gap-1.5 rounded-md bg-accent px-3.5 py-1.5 text-xs font-semibold text-canvas hover:brightness-110"
          >
            {t("addonPage.consent.allow")}
          </button>
          <button onClick={later} className="rounded-md border border-line px-3 py-1.5 text-xs text-slate-200 hover:border-slate-600">
            {t("addonPage.consent.later")}
          </button>
        </div>
      </div>
    );
  }

  return (
    <div className="space-y-3">
      <div className="flex items-center gap-2">
        <Puzzle className="h-4 w-4 text-slate-500" aria-hidden="true" />
        <h1 className="text-xl font-bold text-slate-100">{page.title}</h1>
        <span className="text-xs text-slate-500">{t("addonPage.by", { addon: page.addon })}</span>
      </div>
      {/* The border sits on a wrapper so the frame's height is all page. */}
      <div className="overflow-hidden rounded-xl border border-line bg-surface">
      <iframe
        ref={frame}
        key={`${slug}/${path}`}
        title={page.title}
        src={`/addon-ui/${encodeURIComponent(slug)}/${path.split("/").map(encodeURIComponent).join("/")}`}
        sandbox="allow-scripts allow-forms"
        referrerPolicy="no-referrer"
        className="block w-full border-0"
        style={{ height }}
      />
      </div>
    </div>
  );
}
