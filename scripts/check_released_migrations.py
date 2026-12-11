#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Thrainkrilleve
# SPDX-License-Identifier: AGPL-3.0-only

"""Fail when a migration that shipped in a release was edited, renamed or deleted.

sqlx stores a checksum of each applied migration and refuses to start when a
file no longer matches it, or when an applied migration is missing. A change
to a released migration would stop every live install at its next upgrade.
Add a new migration instead.

Usage:
  check_released_migrations.py TAG              compare TAG with the working tree
  check_released_migrations.py TAG --extract DIR also write TAG's migrations to DIR

TAG must already be in the local repository (CI fetches it first). --extract
feeds the upgrade test in crates/core-api/tests/migration_upgrade.rs.
"""

from __future__ import annotations

import argparse
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MIGRATIONS = "migrations/"


def git(*args: str) -> bytes:
    return subprocess.run(
        ["git", *args], cwd=ROOT, check=True, capture_output=True
    ).stdout


def changed_released(tag: str) -> list[str]:
    """Released migrations whose bytes differ in the working tree, or that are gone.

    git diff against the working tree also catches uncommitted edits. Added files
    (status A) are new migrations and fine.
    """
    out = git("diff", "--name-status", "--no-renames", tag, "--", MIGRATIONS)
    bad = []
    for line in out.decode().splitlines():
        status, _, path = line.partition("\t")
        if status != "A":
            bad.append(f"{status}\t{path}")
    return bad


def extract(tag: str, dest: Path) -> int:
    names = git("ls-tree", "--name-only", f"{tag}:{MIGRATIONS}").decode().split()
    dest.mkdir(parents=True, exist_ok=True)
    count = 0
    for name in names:
        if not name.endswith(".sql"):
            continue
        (dest / name).write_bytes(git("show", f"{tag}:{MIGRATIONS}{name}"))
        count += 1
    return count


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("tag", help="release tag to compare with, e.g. v0.4.0")
    parser.add_argument("--extract", type=Path, help="write the tag's migrations here")
    args = parser.parse_args()

    bad = changed_released(args.tag)
    if bad:
        print(
            f"These migrations shipped in {args.tag} and have changed:", file=sys.stderr
        )
        for line in bad:
            print(f"  {line}", file=sys.stderr)
        print(
            "sqlx checksums applied migrations, so a live install would refuse to start.\n"
            "Restore the file and put the change in a new migration.",
            file=sys.stderr,
        )
        return 1
    print(f"Migrations released in {args.tag} are unchanged.")

    if args.extract:
        n = extract(args.tag, args.extract)
        print(f"Wrote {n} migrations from {args.tag} to {args.extract}.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
