# Contributing

## Proposing a change

1. Open an issue first for anything larger than a small fix, so the approach can be agreed
   before you write the code. Use the bug report or feature request template.
2. Work on a branch and open a pull request against `main`. Fill in the pull request
   template.
3. Every pull request must pass the required CI checks before it can merge: formatting,
   Clippy with warnings as errors, the Rust and database tests, the web build, SPDX headers,
   cargo-deny, gitleaks, Trivy, CodeQL and the API scan.
4. Sign off each commit (`git commit -s`) to certify the
   [Developer Certificate of Origin](https://developercertificate.org/).

Security problems go through [SECURITY.md](SECURITY.md), never a public issue.

## Translations

Translate in [Weblate](https://weblate.thrainkrill.space/engage/sovrel/), no Git needed. The
rules for translators are in [Translating Sovrel](docs/translating.md).

## Tests

New functionality comes with tests in the same pull request, and a bug fix comes with a test
that fails without the fix. Put unit tests next to the code (`#[cfg(test)]`) and database
tests where the existing ones live. New API routes must refuse requests without a session
unless they are meant to be public; the API scan in CI checks this for every route.

Run the checks locally before pushing. The commands are in
[Development](docs/wiki/Development.md):

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
python3 scripts/check_spdx.py
```

## Code conventions

The conventions (layout, error handling, naming, EVE names) are in
[Development](docs/wiki/Development.md#conventions).

## License headers

Sovrel is licensed under AGPL-3.0-only. Every first-party source file starts with:

```
SPDX-FileCopyrightText: 2026 Thrainkrilleve
SPDX-License-Identifier: AGPL-3.0-only
```

Use the language's line comment (`//` for Rust and TypeScript, `#` for shell, YAML, Dockerfiles, and Python, `--` for SQL). CSS has no line comments, so each line is a block comment. Keep a shebang, or a Dockerfile `# syntax=` directive, on the first line and put the header immediately after it.

The one exception is the Alliance Auth exporter in `integrations/allianceauth/`, which is MIT: its files carry `SPDX-License-Identifier: MIT`, and contributions to it are under MIT.

`scripts/check_spdx.py` fails CI when a covered file is missing the identifier. It covers Rust, TypeScript, JavaScript, CSS, shell, Python, Dockerfiles, Compose, and YAML. It skips generated output, vendored trees, lockfiles, JSON, and markdown.

Do not add the header to a migration that has already shipped. sqlx stores a checksum of each applied file and refuses to start if the bytes change. Those files are listed in `scripts/check_spdx.py`. A new migration, added before it is applied anywhere, does get the header.
