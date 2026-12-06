## Summary

<!-- What changed and why. -->

## Security checklist

- [ ] No secrets, tokens, credentials, or real pilot data
- [ ] New or changed endpoints check authorization and validate input
- [ ] Dependency changes are intentional, or there are none
- [ ] Network-facing changes still offer source via `SOURCE_URL` (AGPL section 13)
- [ ] Security-sensitive behavior is described above

## Checks

- [ ] `cargo fmt`, Clippy, and `cargo test`
- [ ] `npm run build` in `web/` if the UI changed
- [ ] New source files include the SPDX header (`SPDX-License-Identifier: AGPL-3.0-only`). Applied SQL migrations stay unheadered; sqlx checksums them.
