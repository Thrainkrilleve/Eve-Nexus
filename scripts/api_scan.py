# SPDX-FileCopyrightText: 2026 Thrainkrilleve
# SPDX-License-Identifier: AGPL-3.0-only
"""Helpers for the API scan workflow (.github/workflows/api-scan.yml).

    python scripts/api_scan.py spec  OUT.json   OpenAPI 3 description built from the routers
    python scripts/api_scan.py sweep BASE_URL   every /api/v1 route without a session must refuse

Sovrel has no hand-written OpenAPI file, so `spec` reads the `.route(...)` calls in
crates/core-api and the way main.rs nests the routers. Paths and methods come from the
code on every run, so the description can't drift. Bodies and query strings are not
described: the scan sends random JSON objects to write endpoints.

Routes that reach another service (EVE SSO and ESI, Discord, Cloudflare, outside URLs)
or that would end the scan (erasing the scan account, the maintenance gate) are left out
of the description. `sweep` still checks them without a session, which stops at the
sign-in check before any handler runs.

Standard library only.
"""

from __future__ import annotations

import json
import re
import sys
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "crates" / "core-api" / "src"

# Not fuzzed (left out of `spec`), with the reason.
EXCLUDED = [
    (r"^/sso(/|$)", "EVE SSO: redirects to and calls CCP"),
    (r"^/discord(/|$)", "Discord OAuth: calls Discord"),
    (r"^/oauth/authorize$", "sends the browser on to EVE SSO"),
    (r"^/oauth/end_session$", "signs the scan session out"),
    (r"^/api/v1/discord(/|$)", "calls the Discord API"),
    (r"^/api/v1/admin/discord(/|$)", "calls the Discord API"),
    (r"^/api/v1/universe/", "calls ESI"),
    (r"^/api/v1/admin/tunnel", "calls the Cloudflare API"),
    (r"^/api/v1/admin/emergency", "maintenance gate and mass revoke would stop the scan"),
    (r"^/api/v1/me/erase$", "deletes the scan account"),
    (r"^/api/v1/reporter/webhook$", "posts to an outside URL"),
    (r"^/api/v1/reporter/settings$", "can fetch an outside URL (alliance sheet)"),
    (r"^/api/v1/reporter/actions/", "runs lookups against ESI"),
]

# /api/v1 routes that answer without a session, on purpose.
PUBLIC = [
    r"^/api/v1/health$",
    r"^/api/v1/source$",
    r"^/api/v1/showcase$",
    r"^/api/v1/sign-in/disclosure$",  # shown on the sign-in page, before a session exists
    r"^/api/v1/local-admin/login$",  # the local admin sign-in itself (docs/design/admin-mfa.md)
    r"^/api/v1/local-admin/logout$",  # ends the local session if there is one; 204 either way
    r"^/api/v1/recruitment$",  # open recruiting pages, listed at /join before sign-in (docs/design/recruitment.md)
    r"^/api/v1/recruitment/\{[^}]+\}$",  # one open recruiting page and its questions, also before sign-in
    r"^/ext/v1/app-setup$",  # an app redeems its one-time setup code; the code is the credential
]

METHODS = ("get", "post", "put", "patch", "delete")


def module_files(path: str) -> list[Path]:
    """`reporter::api` -> reporter/api.rs; `oidc` -> oidc.rs or every file in oidc/."""
    parts = path.split("::")
    base = SRC.joinpath(*parts)
    if base.with_suffix(".rs").exists():
        return [base.with_suffix(".rs")]
    if base.is_dir():
        return sorted(base.rglob("*.rs"))
    raise SystemExit(f"module {path} not found")


def strip_tests(text: str) -> str:
    """Drops `#[cfg(test)] mod x { ... }` blocks so test routers don't count."""
    out, i = [], 0
    for m in re.finditer(r"#\[cfg\(test\)\]\s*(pub(\(crate\))?\s+)?mod\s+\w+\s*\{", text):
        if m.start() < i:
            continue
        out.append(text[i : m.start()])
        i = match_close(text, m.end() - 1) + 1
    out.append(text[i:])
    return "".join(out)


def match_close(text: str, open_at: int) -> int:
    pairs = {"(": ")", "{": "}", "[": "]"}
    opener = text[open_at]
    closer = pairs[opener]
    depth, i, in_str = 0, open_at, False
    while i < len(text):
        c = text[i]
        if in_str:
            if c == "\\":
                i += 1
            elif c == '"':
                in_str = False
        elif c == '"':
            in_str = True
        elif c == opener:
            depth += 1
        elif c == closer:
            depth -= 1
            if depth == 0:
                return i
        i += 1
    raise SystemExit("unbalanced source")


def routes_in(text: str) -> list[tuple[str, list[str]]]:
    found = []
    for m in re.finditer(r"\.route\(\s*\"([^\"]+)\"\s*,", text):
        end = match_close(text, m.start() + len(".route"))
        expr = text[m.end() : end]
        methods = set(re.findall(r"(?<![\w])(get|post|put|patch|delete)\s*\(", expr))
        # `any(...)` (the add-on API) answers every method: scan it as GET and POST.
        if re.search(r"(?<![\w])any\s*\(", expr):
            methods |= {"get", "post"}
        methods = sorted(methods)
        if methods:
            found.append((m.group(1), methods))
    return found


def fn_body(path: str, fn: str) -> str:
    for f in module_files(path):
        text = strip_tests(f.read_text(encoding="utf-8"))
        m = re.search(rf"fn\s+{fn}\s*\(\s*\)\s*->\s*Router", text)
        if m:
            start = text.index("{", m.end())
            return text[start : match_close(text, start) + 1]
    raise SystemExit(f"router {path}::{fn} not found")


def collect() -> dict[str, set[str]]:
    main = strip_tests((SRC / "main.rs").read_text(encoding="utf-8"))
    a = main.index("let api_routes = Router::new()")
    api_block = main[a : main.index(";", a)]
    b = main.index("let app = Router::new()")
    app_block = main[b : main.index(";", b)]

    routes: dict[str, set[str]] = {}

    def add(prefix: str, items: list[tuple[str, list[str]]]) -> None:
        for path, methods in items:
            full = (prefix + path).rstrip("/") or "/"
            routes.setdefault(full, set()).update(methods)

    add("/api/v1", routes_in(api_block))
    for mod, fn in re.findall(r"\.merge\(\s*([\w:]+)::(\w+)\(\)", api_block):
        add("/api/v1", routes_in(fn_body(mod, fn)))
    add("", routes_in(app_block))
    for mod, fn in re.findall(r"\.merge\(\s*([\w:]+)::(\w+)\(\)", app_block):
        add("", routes_in(fn_body(mod, fn)))
    for prefix, mod, fn in re.findall(r"\.nest\(\s*\"([^\"]+)\"\s*,\s*([\w:]+)::(\w+)\(\)", app_block):
        add(prefix, routes_in(fn_body(mod, fn)))
    if len(routes) < 50:
        raise SystemExit(f"only {len(routes)} routes found; the parser no longer matches main.rs")
    return routes


def spec(out: str) -> None:
    paths = {}
    skipped = 0
    for path, methods in sorted(collect().items()):
        if any(re.search(p, path) for p, _ in EXCLUDED):
            skipped += 1
            continue
        path = path.replace("{*", "{")  # axum's catch-all `{*rest}` is a plain parameter here
        params = [
            {"name": n, "in": "path", "required": True, "schema": {"type": "string"}}
            for n in re.findall(r"\{(\w+)\}", path)
        ]
        item = {}
        for method in sorted(methods):
            op = {
                "operationId": f"{method}_{re.sub(r'[^A-Za-z0-9]+', '_', path).strip('_')}",
                "responses": {"default": {"description": "any"}},
            }
            if params:
                op["parameters"] = params
            if method in ("post", "put", "patch"):
                op["requestBody"] = {
                    "required": False,
                    "content": {"application/json": {"schema": {"type": "object"}}},
                }
            if not path.startswith("/api/v1") or any(re.search(p, path) for p in PUBLIC):
                op["security"] = []
            item[method] = op
        paths[path] = item
    doc = {
        "openapi": "3.0.3",
        "info": {"title": "Sovrel (generated from the routers)", "version": "scan"},
        "paths": paths,
        "components": {
            "securitySchemes": {
                "session": {"type": "apiKey", "in": "cookie", "name": "sovrel_session"}
            }
        },
        "security": [{"session": []}],
    }
    Path(out).write_text(json.dumps(doc, indent=1), encoding="utf-8")
    print(f"{len(paths)} paths written to {out}; {skipped} left out (see EXCLUDED)")


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):  # a 3xx is an answer, not something to follow
        return None


def _status(url: str, method: str, origin: str) -> int:
    req = urllib.request.Request(url, method=method.upper(), data=b"{}" if method != "get" else None)
    req.add_header("Content-Type", "application/json")
    req.add_header("Origin", origin)
    try:
        with urllib.request.build_opener(_NoRedirect).open(req, timeout=15) as res:
            return res.status
    except urllib.error.HTTPError as e:
        return e.code
    except (urllib.error.URLError, TimeoutError, ConnectionError):
        return 0  # no answer at all counts as broken


def sweep(base: str) -> None:
    """Every non-public /api/v1 route, and every /ext/v1 read API route, called without a
    session or token, must refuse: any 4xx.
    A 2xx or 3xx means it answered someone who isn't signed in; a 5xx means it broke.
    Ids are tried as a UUID and as a number, keeping the answer closest to the sign-in
    check, so a route that rejects the id's shape first doesn't hide a missing check."""
    base = base.rstrip("/")
    failures, tally = [], {}
    for path, methods in sorted(collect().items()):
        if not path.startswith(("/api/v1", "/ext/v1")) or any(re.search(p, path) for p in PUBLIC):
            continue
        for method in sorted(methods):
            seen = []
            for fill in ("00000000-0000-0000-0000-000000000001", "1"):
                seen.append(_status(base + re.sub(r"\{\*?\w+\}", fill, path), method, base))
                if "{" not in path:
                    break
            bad = [s for s in seen if s < 400 or s >= 500]
            status = bad[0] if bad else min(seen, key=lambda s: (s not in (401, 403), s))
            tally[status] = tally.get(status, 0) + 1
            if bad:
                failures.append(f"{method.upper()} {path} -> {seen}")
    print("Without a session: " + ", ".join(f"{n} x {s}" for s, n in sorted(tally.items())))
    if failures:
        print("Answered without a session or failed (add to PUBLIC only if that is intended):")
        print("\n".join(failures))
        raise SystemExit(1)


if __name__ == "__main__":
    if len(sys.argv) != 3 or sys.argv[1] not in ("spec", "sweep"):
        raise SystemExit(__doc__)
    {"spec": spec, "sweep": sweep}[sys.argv[1]](sys.argv[2])
