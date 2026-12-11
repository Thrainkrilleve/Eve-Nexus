#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Thrainkrilleve
# SPDX-License-Identifier: AGPL-3.0-only

"""Require an SPDX license header on first-party source files.

sqlx stores a checksum of each applied migration. Editing a file under
migrations/ after it has shipped fails startup, so the migrations that
already exist are exempt. A new migration is not in that list and must
carry the header before it is committed.
"""

from __future__ import annotations

import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MARKER = "SPDX-License-Identifier: AGPL-3.0-only"
COPYRIGHT = "SPDX-FileCopyrightText: 2026 Thrainkrilleve"
# Folders under another license. The Alliance Auth exporter runs inside Alliance Auth, next to
# plugins under many licenses, so it is MIT.
OTHER_LICENSES = {
    "integrations/allianceauth/": "SPDX-License-Identifier: MIT",
}

# Migrations already applied (or merged) before this header convention.
# sqlx compares each file to the checksum stored in `_sqlx_migrations`.
EXEMPT_MIGRATIONS = {
    "0001_core_identity_and_access.sql",
    "0002_sessions_consent_and_pg_queue.sql",
    "0003_sde_tables.sql",
    "0004_hardening.sql",
    "0005_name_resolution.sql",
    "0006_sync_jobs.sql",
    "0007_discord.sql",
    "0008_consent_withdrawal.sql",
    "0009_org_tree.sql",
    "0010_home_posts.sql",
    "0011_scope_categories.sql",
    "0012_character_snapshots.sql",
    "0013_user_admin.sql",
    "0014_tunnel.sql",
    "0015_account_overview.sql",
    "0016_skill_requirements.sql",
    "0017_corp_wallets.sql",
    "0018_account_activity.sql",
    "0019_reporter.sql",
    "0020_hr_review_events.sql",
    "0021_app_role_and_group_perms.sql",
    "0022_drop_state_required_scopes.sql",
    "0023_oidc.sql",
    "0024_oidc_auth_time.sql",
    "0025_oidc_grace_and_freshness.sql",
    "0026_emergency_revoke.sql",
    "0027_revoke_jobs_and_tunnel_token.sql",
    "0028_session_idle_and_audit_copy.sql",
}

SKIP_DIRS = {
    ".git",
    "node_modules",
    "dist",
    "target",
    "web/dist",
    "_build",
}

STYLE = {
    ".rs": "slash",
    ".ts": "slash",
    ".tsx": "slash",
    ".js": "slash",
    ".css": "css",
    ".sql": "sql",
    ".sh": "hash",
    ".yml": "hash",
    ".yaml": "hash",
    ".py": "hash",
}


def style_for(path: Path) -> str | None:
    if path.name == "Dockerfile" or path.name.startswith("Dockerfile."):
        return "hash"
    return STYLE.get(path.suffix)


def rel(path: Path) -> str:
    return path.relative_to(ROOT).as_posix()


def marker_for(path: Path) -> str:
    name = rel(path)
    for prefix, marker in OTHER_LICENSES.items():
        if name.startswith(prefix):
            return marker
    return MARKER


def exempt(path: Path) -> bool:
    return (
        path.parent == ROOT / "migrations" and path.name in EXEMPT_MIGRATIONS
    )


def tracked_files() -> list[Path]:
    found: list[Path] = []
    for path in ROOT.rglob("*"):
        if not path.is_file():
            continue
        parts = set(path.relative_to(ROOT).parts)
        if parts & SKIP_DIRS or "node_modules" in parts:
            continue
        if style_for(path) is None or exempt(path):
            continue
        found.append(path)
    return sorted(found)


def header_block(style: str, marker: str) -> str:
    if style == "css":
        lines = [f"/* {COPYRIGHT} */", f"/* {marker} */", ""]
    else:
        prefix = {"slash": "// ", "hash": "# ", "sql": "-- "}[style]
        lines = [prefix + COPYRIGHT, prefix + marker, ""]
    return "\n".join(lines) + "\n"


def insert_point(text: str, path: Path) -> int:
    if text.startswith("#!"):
        nl = text.find("\n")
        return len(text) if nl < 0 else nl + 1
    if path.name.startswith("Dockerfile") and text.startswith("# syntax="):
        nl = text.find("\n")
        return len(text) if nl < 0 else nl + 1
    return 0


def add_header(path: Path) -> bool:
    style = style_for(path)
    if style is None:
        return False
    text = path.read_text(encoding="utf-8")
    marker = marker_for(path)
    if marker in text:
        return False
    at = insert_point(text, path)
    path.write_text(text[:at] + header_block(style, marker) + text[at:], encoding="utf-8")
    return True


def main() -> int:
    write = "--write" in sys.argv
    missing: list[str] = []
    written = 0
    for path in tracked_files():
        text = path.read_text(encoding="utf-8")
        if marker_for(path) in text:
            continue
        if write:
            add_header(path)
            written += 1
        else:
            missing.append(rel(path))
    if write:
        print(f"added SPDX headers to {written} files")
        return 0
    if missing:
        print("missing its SPDX-License-Identifier (AGPL-3.0-only, or MIT under", file=sys.stderr)
        print("integrations/allianceauth/):", file=sys.stderr)
        for name in missing:
            print(f"  {name}", file=sys.stderr)
        return 1
    print(f"SPDX headers ok ({len(tracked_files())} files)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
