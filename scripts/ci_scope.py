#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Thrainkrilleve
# SPDX-License-Identifier: AGPL-3.0-only

"""Decide whether a CI job has anything to do for a diff.

Exit 0 when the job should run. Exit 2 when the diff cannot affect it, so the
workflow can succeed without doing the work. A docs-only change still reports
the required check names as success.

Unknown or empty input means run. That covers a new branch and a schedule.
"""

from __future__ import annotations

import argparse
import sys

WORKFLOW = ".github/workflows/"
RUST_PREFIXES = ("crates/", "migrations/")
RUST_FILES = {"Cargo.toml", "Cargo.lock", "deny.toml"}
WEB_PREFIXES = ("web/",)
DOCKER_PREFIXES = ("docker/",)
DOCKER_FILES = {
    "Dockerfile",
    "Cargo.toml",
    "Cargo.lock",
    "web/package.json",
    "web/package-lock.json",
}


def _hits(path: str) -> set[str]:
    hit: set[str] = set()
    if path.startswith(WORKFLOW):
        hit.update(("app", "deps"))
    if path in {".github/workflows/codeql.yml", ".github/workflows/trivy.yml"}:
        hit.add("docker")
    if path.startswith(RUST_PREFIXES) or path in RUST_FILES:
        # The API embeds web/dist, so a Rust change still builds the frontend,
        # and a frontend change still runs the Rust tests.
        hit.update(("app", "deps"))
    if path.startswith(WEB_PREFIXES):
        hit.add("app")
    if path.startswith(DOCKER_PREFIXES) or path in DOCKER_FILES:
        hit.add("docker")
    return hit


def job_needed(job: str, paths: list[str]) -> bool:
    if not paths:
        return True
    return any(job in _hits(path) for path in paths)


def self_test() -> None:
    docs = ["docs/security/ci.md", "docs/wiki/Operations.md"]
    assert not job_needed("app", docs)
    assert not job_needed("deps", docs)
    assert not job_needed("docker", docs)
    assert job_needed("app", ["crates/core-api/src/main.rs"])
    assert job_needed("app", ["web/src/pages/Groups.tsx"])
    assert job_needed("deps", ["Cargo.lock"])
    assert not job_needed("deps", ["web/src/pages/Groups.tsx"])
    assert job_needed("docker", ["Dockerfile"])
    assert job_needed("docker", ["docker/ci-runner/Dockerfile"])
    assert job_needed("docker", [".github/workflows/trivy.yml"])
    assert not job_needed("docker", [".github/workflows/ci.yml"])
    assert job_needed("app", [".github/workflows/ci.yml"])
    assert job_needed("app", [])
    print("ci_scope self-test ok")


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--job", choices=("app", "deps", "docker"))
    parser.add_argument("--all", action="store_true")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        self_test()
        return 0
    if args.job is None:
        parser.error("--job is required")
    if args.all:
        return 0
    paths = [line.strip() for line in sys.stdin if line.strip()]
    if job_needed(args.job, paths):
        return 0
    print(f"No {args.job} inputs in this diff.", file=sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
