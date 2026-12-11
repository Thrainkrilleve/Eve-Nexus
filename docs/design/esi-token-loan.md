<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# ESI token loan for apps

Status: built. An app that signs pilots in with Sovrel (see the [OIDC provider](oidc-provider.md))
can borrow a short-lived EVE access token for one of a pilot's characters. The app then needs
no EVE application of its own: no developer account, no callback, no stored refresh tokens.
Wormies, the wormhole mapper, is the first app to use it.

Decided 2026-12-08 ([roadmap](../ROADMAP.md#wormies-wormhole-mapper-added-2026-12-08)).

## Who decides what

- **The admin** ticks the scope categories the app may borrow, on the app in
  **Admin → OIDC Clients** (the same categories as the Characters page: Location, Wallet and
  so on). Only a confidential app, one with a secret, can borrow: the loan is authenticated
  with that secret. An app with no categories can't borrow anything.
- **The pilot** sees the categories on the app's consent screen ("Borrow EVE access") and
  agrees once. If the admin later adds a category, the pilot is asked again on their next
  sign-in to the app; until then the app gets only what was agreed.
- **Each character** keeps its own switches on the Characters page. A category switched off
  there, or never granted to Sovrel, is never lent.

A token is lent for exactly the categories that pass all three: the app declares them, the
pilot agreed to them, and the character shares them now.

## The call

`POST /ext/v1/esi-token`, server to server.

- Authenticate as the app: HTTP Basic with the client id and secret, or `client_id` and
  `client_secret` in the JSON body.
- Body: `{"character_id": 2112345678}`.
- Answer:

```json
{
  "access_token": "eyJ…",
  "token_type": "Bearer",
  "expires_in": 1140,
  "scopes": ["esi-location.read_location.v1", "esi-location.read_online.v1", "esi-location.read_ship_type.v1"],
  "character_id": 2112345678
}
```

| Status | `error` | When |
|---|---|---|
| 400 | `invalid_request` | The body isn't `{"character_id": …}` JSON |
| 401 | `invalid_client` | Wrong client id or secret |
| 403 | `unauthorized_client` | The app is disabled, public, or borrows no categories |
| 404 | `no_token` | Anything about the character: unknown, no consent, not allowed by the app's access rules, no usable token, nothing left to lend. One answer for all, so an app can't probe which characters exist |
| 429 | | Over the rate limit (the same budget as `/oauth/token`, per app and per IP) |
| 503 | `temporarily_unavailable` | EVE SSO couldn't be reached; try again |

Every check runs on every call: the app, the consent, the app's State and group rules, the
token's status and the character's switches. Revoking the app on **Connected Services**,
switching a category off, or removing the pilot from the app's groups stops the next call.

## The token

- **Access token only.** Sovrel never hands out a refresh token.
- **Narrowed at CCP.** Sovrel refreshes the character's token at EVE SSO asking for only the
  lent scopes (EVE's refresh grant takes a `scope` subset), so the token the app gets can't be
  used for anything else. If CCP ever answered with more scopes than asked, the loan is
  refused. Sovrel's own cached token is not touched.
- If CCP rotates the refresh token on that call, Sovrel keeps the new one and logs a warning.
- **Reused while good.** A lent token is kept in memory and handed to the same app again until
  two minutes before it expires (EVE access tokens last about 20 minutes). A change in what
  may be lent, such as a category switched off, drops it. An app should still cache the token
  itself until `expires_in`.
- A token already handed out stays valid at CCP until it expires. Revoking stops new loans,
  not that one.

## Records

Each token fetched from CCP for an app is written to `esi_token_loans` (app, account,
character, categories, time; kept 90 days) and to the audit log as `esi.token_lent`. Repeat
answers from memory are not written. **Connected Services** shows the pilot, per app, the
categories it may borrow and how many times in the last 30 days it borrowed, for which
characters.

## Sign-in claims for Wormies-style apps

With the same change, userinfo carries what mapper-style apps built for Alliance Auth read:

- `character_id`, `character_name`: the main character (with `profile`, next to
  `eve_character_id` and `name`).
- `characters` (with the `characters` scope): every character on the account, flat:
  `character_id`, `character_name`, `is_main`, and `corporation_id` / `corporation_name` /
  `alliance_id` / `alliance_name` when known.
- `app_access: true`, always. Sovrel only issues tokens and answers userinfo while the app's
  access rules let the pilot in, so an app that wants a gate claim can point at this one.

## Add-ons

Add-ons installed in Sovrel borrow the same way, through the `esi-token` host call instead of
this endpoint: the admin approves the categories at install, each pilot agrees on the add-on's
consent screen, and the character's switches apply. Their loans are recorded in the same table
with `addon_id`, and show on **Connected Services**. See [add-ons](addons.md).

## Not built

- Contracts, structures or other data **about other pilots** for an app. A loan is always for
  one pilot's own character, with that pilot's agreement.
- A category for in-game UI actions (setting a waypoint, `esi-ui.write_waypoint.v1`), which
  Wormies can use. It would be a new category on the Characters page.
