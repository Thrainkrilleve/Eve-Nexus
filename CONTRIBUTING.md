# Contributing

EVE Nexus is licensed under AGPL-3.0-only. Every first-party source file starts with:

```
SPDX-FileCopyrightText: 2026 Thrainkrilleve
SPDX-License-Identifier: AGPL-3.0-only
```

Use the language's line comment (`//` for Rust and TypeScript, `#` for shell, YAML, Dockerfiles, and Python, `--` for SQL). CSS has no line comments, so each line is a block comment. Keep a shebang, or a Dockerfile `# syntax=` directive, on the first line and put the header immediately after it.

`scripts/check_spdx.py` fails CI when a covered file is missing the identifier. It covers Rust, TypeScript, JavaScript, CSS, shell, Python, Dockerfiles, Compose, and YAML. It skips generated output, vendored trees, lockfiles, JSON, and markdown.

Do not add the header to a migration that has already shipped. sqlx stores a checksum of each applied file and refuses to start if the bytes change. Those files are listed in `scripts/check_spdx.py`. A new migration, added before it is applied anywhere, does get the header.
