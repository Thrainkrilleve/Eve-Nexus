// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { Fragment, type ReactNode } from "react";

/**
 * A small, safe Markdown renderer for home-page updates. It builds React elements directly and
 * never injects HTML, so text written by leaders can't run script or add markup.
 *
 * Supported: # / ## / ### headings, paragraphs (a single newline is a line break), - or *
 * lists, 1. lists, > quotes, ``` code blocks, --- rules, **bold**, *italic* / _italic_,
 * `code`, [links](https://…) and bare https:// links. Links only to http(s), mailto or a path
 * on this site.
 */

// A site path is one slash not followed by another slash or a backslash, so `/\\evil.com`
// is not treated as a local link (browsers can read that as a protocol-relative URL).
const SAFE_URL = /^(https?:\/\/|mailto:|\/(?![\/\\]))/i;

const INLINE =
  /(`[^`\n]+`)|(\*\*[^*\n]+\*\*)|(\*[^*\s\n][^*\n]*\*|_[^_\s\n][^_\n]*_)|(\[[^\]\n]+\]\([^)\s]+\))|(https?:\/\/[^\s<)]+[^\s<).,;:!?'"])/g;

function inline(text: string, keyBase: string): ReactNode[] {
  const out: ReactNode[] = [];
  let last = 0;
  let i = 0;
  for (const m of text.matchAll(INLINE)) {
    const start = m.index ?? 0;
    if (start > last) out.push(text.slice(last, start));
    const key = `${keyBase}-${i++}`;
    const [whole, code, bold, italic, link, bare] = m;
    if (code) {
      out.push(
        <code key={key} className="rounded bg-canvas px-1 py-0.5 font-mono-tabular text-[0.9em] text-slate-200">
          {code.slice(1, -1)}
        </code>,
      );
    } else if (bold) {
      out.push(
        <strong key={key} className="font-semibold text-slate-100">
          {inline(bold.slice(2, -2), key)}
        </strong>,
      );
    } else if (italic) {
      out.push(<em key={key}>{inline(italic.slice(1, -1), key)}</em>);
    } else if (link) {
      const split = link.indexOf("](");
      const label = link.slice(1, split);
      const url = link.slice(split + 2, -1);
      out.push(SAFE_URL.test(url) ? <A key={key} href={url}>{inline(label, key)}</A> : whole);
    } else if (bare) {
      out.push(
        <A key={key} href={bare}>
          {bare}
        </A>,
      );
    }
    last = start + whole.length;
  }
  if (last < text.length) out.push(text.slice(last));
  return out;
}

function A({ href, children }: { href: string; children: ReactNode }) {
  const external = !href.startsWith("/");
  return (
    <a
      href={href}
      className="text-accent underline decoration-accent/40 underline-offset-2 hover:decoration-accent"
      {...(external ? { target: "_blank", rel: "noopener noreferrer nofollow" } : {})}
    >
      {children}
    </a>
  );
}

/** Lines joined with <br>, each rendered inline. */
function lines(text: string, key: string): ReactNode[] {
  return text.split("\n").map((line, i) => (
    <Fragment key={`${key}-l${i}`}>
      {i > 0 && <br />}
      {inline(line, `${key}-l${i}`)}
    </Fragment>
  ));
}

export function Markdown({ text, className = "" }: { text: string; className?: string }) {
  const src = text.replace(/\r\n?/g, "\n").split("\n");
  const blocks: ReactNode[] = [];
  let i = 0;
  let n = 0;
  const isBlockStart = (l: string) => /^(#{1,3}\s|[-*]\s|\d+[.)]\s|>\s?|```|---\s*$)/.test(l);

  while (i < src.length) {
    const line = src[i];
    const key = `b${n++}`;
    if (!line.trim()) {
      i++;
      continue;
    }
    if (line.startsWith("```")) {
      const body: string[] = [];
      i++;
      while (i < src.length && !src[i].startsWith("```")) body.push(src[i++]);
      i++;
      blocks.push(
        <pre key={key} className="overflow-x-auto rounded-lg border border-line bg-canvas p-3 font-mono-tabular text-xs text-slate-200">
          {body.join("\n")}
        </pre>,
      );
      continue;
    }
    const h = /^(#{1,3})\s+(.*)$/.exec(line);
    if (h) {
      const size = h[1].length === 1 ? "text-lg" : h[1].length === 2 ? "text-base" : "text-sm";
      blocks.push(
        <p key={key} role="heading" aria-level={h[1].length + 2} className={`${size} font-semibold text-slate-100`}>
          {inline(h[2], key)}
        </p>,
      );
      i++;
      continue;
    }
    if (/^---\s*$/.test(line)) {
      blocks.push(<hr key={key} className="border-line" />);
      i++;
      continue;
    }
    if (/^>\s?/.test(line)) {
      const body: string[] = [];
      while (i < src.length && /^>\s?/.test(src[i])) body.push(src[i++].replace(/^>\s?/, ""));
      blocks.push(
        <blockquote key={key} className="border-l-2 border-accent/50 pl-3 text-slate-400">
          {lines(body.join("\n"), key)}
        </blockquote>,
      );
      continue;
    }
    const ordered = /^\d+[.)]\s/.test(line);
    if (ordered || /^[-*]\s/.test(line)) {
      const re = ordered ? /^\d+[.)]\s+/ : /^[-*]\s+/;
      const items: string[] = [];
      while (i < src.length && re.test(src[i])) items.push(src[i++].replace(re, ""));
      const children = items.map((it, j) => <li key={`${key}-${j}`}>{inline(it, `${key}-${j}`)}</li>);
      blocks.push(
        ordered ? (
          <ol key={key} className="list-decimal space-y-1 pl-5">
            {children}
          </ol>
        ) : (
          <ul key={key} className="list-disc space-y-1 pl-5">
            {children}
          </ul>
        ),
      );
      continue;
    }
    const para: string[] = [];
    while (i < src.length && src[i].trim() && (para.length === 0 || !isBlockStart(src[i]))) para.push(src[i++]);
    blocks.push(<p key={key}>{lines(para.join("\n"), key)}</p>);
  }

  return <div className={`space-y-3 text-sm leading-relaxed text-slate-300 ${className}`}>{blocks}</div>;
}
