<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Changelog

## v0.2.0 (2026-12-07)

### Upgrading from v0.1.0

- **Pilots agree to the consent text again.** The default `CONSENT_POLICY_VERSION` is now `3`.
  If your `.env` sets `CONSENT_POLICY_VERSION=2`, change it to `3`; otherwise pilots keep
  agreeing to the old text.
- No new database migrations. Pull, then `docker compose up -d --build` as usual
  ([Operations](docs/wiki/Operations.md)).

### New

- **Read API v1 for outside apps.** `GET /ext/v1/me`, `/ext/v1/me/groups` and
  `/ext/v1/me/characters` with an OIDC access token, and a new `characters` scope. Unknown
  `/ext` paths answer a JSON 404. See [Read API](docs/design/read-api.md).
- **Privacy policy page** at `/privacy`, readable without signing in. The sign-in screen links
  to it and says that continuing means agreeing to it.
- **Opt-in telemetry** now has a working default receiver. It stays off until a superadmin turns
  it on. See [Telemetry](docs/wiki/Telemetry.md).

### Changed

- **Background-check reports are kept after a category is switched off.** Nexus still deletes
  the data itself and stops new checks on it, but findings already made are kept as a record
  until the retention window ends (180 days by default, at most a year).
- **The "Who sees it" line for background checks is fixed:** leaders can read a report unless the
  pilot holds a higher post than they do.
- **The Security page says plainly** that "MFA required" needs a passkey or security key on your
  own account, and that an authenticator app is optional. The switch stays greyed out until you
  have one.

### Fixed

- An authenticator code now counts as proof on a sign-in that had never proved a second factor.
  Before, the code was accepted but forgotten, so an account with only an authenticator app
  couldn't add a passkey.

### Docs and project

- Docs site home rewritten. Install commands fixed (`POSTGRES_APP_PASSWORD`, the `nexus_owner`
  role for the superadmin, backup and restore commands). Requirements list Docker and the
  optional outbound hosts.
- Governance, code of conduct, architecture and assurance case documents; a coverage workflow;
  OpenSSF Best Practices passing badge; Scorecard on pull requests.

## v0.1.0 (2026-12-06)

First public release: a signed multi-arch container image on GHCR with an SBOM and build
provenance.
