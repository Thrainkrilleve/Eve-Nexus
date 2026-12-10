<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Scopes follow features

Status: agreed 2026-12-10 (module switches, app manifest, one-time setup link).

Today an admin sets every category level by hand on Admin → Organisation and ticks every
category an app may borrow on Admin → OIDC Clients. The rule from now on: **what's installed
decides the scopes; an admin only adjusts.** See the
[roadmap](../ROADMAP.md#scopes-follow-features-added-2026-12-08).

## 1. Category levels: automatic unless set by hand

Each category on Admin → Organisation gets a fourth choice, **Automatic**, next to Off,
Optional and Requested.

- **Automatic** is the default for every category. It means **Requested** while something
  that is turned on needs the category, and **Optional** otherwise. The page says what needs
  it: "Requested: Fleets module, Wormies app".
- **Off, Optional or Requested** chosen by hand stays as chosen. Automation never changes it.
  "Automatic" hands it back.
- Existing installs: every level saved before this change (Off or Requested) counts as set by
  hand. Categories that were Optional become Automatic.
- If a category is Off by hand and a module or app needs it, the page warns: the module's
  pages say the category is off, and an app can't borrow it.

`org.scope_categories` keeps its format: a map of the categories set by hand. A category not
in the map is automatic. Only the reading side changes: `scopes::scope_choice` merges the
automatic layer in, so sign-in, grants, reminders and Members & Compliance all see the
effective level without changes of their own.

## 2. Module switches

Admin → Organisation gets a **Modules** section with an on/off switch per module:

| Module | Categories it needs |
|---|---|
| Structures (and the timer board, which reads structure notifications) | none: leaders connect a director character with its own grant |
| Fleets and PAPs | Fleet command |
| Doctrines | Fittings |
| SRP | none |
| Buyback | Contracts |

- Every module starts **on**, so nothing changes for an existing install.
- **Off** hides the module's pages from the nav and refuses its API with 404 "This module is
  turned off". Its data stays; turning it back on brings everything back.
- Turning a module on or off changes the automatic level of its categories at once. Hand-set
  levels don't move.
- Stored in `system_config` under `org.modules` as a map of module → on/off; a missing module
  is on. Changing it needs the Organisation permission and a step-up, and is audited
  (`org.module_changed`).
- `/api/v1/me` carries the modules that are off, so the web app hides them.

## 3. Apps describe themselves: the manifest

An app that signs in with Sovrel publishes a small JSON file at a fixed address:

`https://<app>/.well-known/sovrel-app.json`

```json
{
  "name": "Wormies",
  "description": "Wormhole mapper",
  "client_type": "confidential",
  "redirect_uris": ["https://wormies.example.com/auth/sovrel/callback"],
  "scopes": ["openid", "profile", "characters", "groups"],
  "refresh_tokens": true,
  "esi_categories": ["location"],
  "setup_uri": "https://wormies.example.com/auth/sovrel/setup"
}
```

- **Adding an app:** on Admin → OIDC Clients the admin enters only the app's address. Sovrel
  reads the manifest and shows what it would create: name, return URLs, sign-in claims, the
  categories it borrows. The admin can untick anything, sets who may use the app (State and
  group rules, as today), and creates it. Nobody types a URL.
- **Granted on adding:** the categories in the manifest are the app's borrowable categories,
  and while the app is enabled they count as "needed" for automatic levels (section 1).
- **Update from app:** the app page has a button that reads the manifest again and shows what
  changed. Nothing changes until the admin applies it. A new category the app asks to borrow
  asks pilots again on their next sign-in to the app, as today.
- The manifest is advice to the admin, never trusted on its own: every field goes through the
  same checks as a hand-typed client (return URLs, known scopes, known categories, borrowing
  only for confidential apps).
- Apps without a manifest are added by hand, as today.

**Reading the manifest safely.** Only an admin can make Sovrel fetch it. The address must be
`https`; private, loopback and link-local addresses are refused (so the fetch can't probe the
server's own network); no redirects; 64 KB at most; 5 seconds. A development install whose
`PUBLIC_URL` is `http://localhost` may read `http://localhost` manifests.

## 4. Sovrel to the app: discovery and the setup link

- **Sovrel's addresses** already come from `/.well-known/openid-configuration`; an app needs
  only Sovrel's base URL to find sign-in, tokens, user info, keys and sign-out.
- **The client id and secret** are handed over by a **one-time setup link**. After creating
  a confidential app whose manifest has a `setup_uri`, Sovrel shows a button
  **Finish setup in <app>**. It opens
  `<setup_uri>?issuer=<Sovrel base URL>&code=<one-time code>`.
- The app's server then calls `POST <Sovrel>/ext/v1/app-setup` with `{"code": "…"}` and gets
  `{"client_id": "…", "client_secret": "…", "issuer": "…"}` back. The code:
  - works once, for 15 minutes, for that app only;
  - is stored hashed (`oidc_setup_codes`); a used or expired one answers 400
    `invalid_grant`;
  - is audited when created and when used (`oidc.setup_code_created`, `oidc.setup_code_used`).
- The secret is shown once on the admin page too, as today, for apps without a `setup_uri`.
  Rotating the secret offers a new setup link the same way.
- The code is in the URL the admin's browser opens, so it travels the same path as an OAuth
  authorization code: short-lived and single use. The app should check that `issuer` is a
  Sovrel it expects before calling it.

## Data

- Migration `0047_scopes_follow_features.sql`:
  - `oidc_clients.manifest_url TEXT`, `oidc_clients.manifest_fetched_at TIMESTAMPTZ`.
  - `oidc_setup_codes (code_hash BYTEA PRIMARY KEY, client_id UUID REFERENCES oidc_clients ON
    DELETE CASCADE, created_by UUID, created_at, expires_at, used_at)`.
- `system_config` keys: `org.scope_categories` (unchanged format, now hand-set only),
  `org.modules` (new).

## Not in this change

- Add-ons installed inside Sovrel ([roadmap](../ROADMAP.md) build order item 5). They will
  declare their categories the same way, so section 1 is written for "modules, apps and
  add-ons".
- Wormies itself: its manifest and setup page are a change in the Wormies repository.
