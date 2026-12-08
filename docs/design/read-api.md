<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Read API for outside apps

Status: built (v1). An app that signs pilots in with Sovrel (see the
[OIDC provider](oidc-provider.md)) can read what the pilot agreed to share, with the same
access token, without touching the pilot UI. This is how add-ons that run as separate apps
get their data.

## Rules

- **Bearer only.** Send the access token as `Authorization: Bearer <token>`. Cookies are never
  read, so a browser session can't call these routes, and a token in the query string is
  refused (`invalid_request`) so it doesn't end up in logs.
- **Same checks as userinfo, on every call.** The token must exist, not be revoked or expired
  (10 minutes), the client must be enabled and still allow the scopes, the pilot's consent
  must still cover them, and the account must still match the client's access rules (State,
  group, not blacklisted). A token that fails the later checks is revoked on the spot.
- **Scopes decide what comes back.** A route that needs a scope the token doesn't have answers
  `403` with `WWW-Authenticate: Bearer error="insufficient_scope"`.
- **Versioned.** Everything is under `/ext/v1`. A breaking change gets `/ext/v2`; v1 keeps
  working until it is retired in a release note.
- `Cache-Control: no-store` on every answer. CORS is open (`*`) because there are no cookies to
  protect; the token is the credential.
- Rate limit: the same per-IP budget as userinfo.
- During maintenance (emergency gate) these routes answer `503`, like `/oauth/*`.

## Endpoints

| Route | Scope | Returns |
|---|---|---|
| `GET /ext/v1/me` | `openid` | `account_id`, the granted `scopes`, and: with `profile` or `eve`, `main_character`; with `groups`, `state` and `groups` |
| `GET /ext/v1/me/groups` | `groups` | `state` (`{slug, name}` or `null`) and `groups` (`[{slug, name}]`, by slug) |
| `GET /ext/v1/me/characters` | `characters` | `characters`: every character on the account, main first, then by name |

A character is:

```json
{
  "character_id": 2112345678,
  "name": "Pilot Name",
  "is_main": true,
  "corporation": { "id": 98000001, "name": "Corp Name" },
  "alliance": { "id": 99000001, "name": "Alliance Name" }
}
```

`corporation` and `alliance` are `null` when Sovrel doesn't know them; `name` inside them is
`null` until Sovrel has resolved the name.

Errors use the OAuth shape: `{"error": "...", "error_description": "..."}`.

| Status | `error` | When |
|---|---|---|
| 400 | `invalid_request` | The token was sent in the query string |
| 401 | `invalid_token` | No token, or it is unknown, expired, revoked, or no longer allowed |
| 403 | `insufficient_scope` | The token is fine but lacks the route's scope |
| 429 | | Over the rate limit |
| 503 | | Maintenance |

## The `characters` scope

New with this API. Alts are often private, so they are behind their own scope with its own
line on the consent screen ("Linked characters"). `profile` and `eve` still release only the
main character. The admin must tick `characters` on the client in **Admin → OIDC Clients**
before an app can ask for it. It adds no claims to the ID token or userinfo.

## Example

```sh
curl -s https://auth.example.com/ext/v1/me/characters \
  -H "Authorization: Bearer $ACCESS_TOKEN"
```

## Not in v1

Data about other pilots (directories, group member lists, corporation rosters). Those need a
permission model for apps as well as for pilots, and come later. Token introspection (RFC
7662) is also not built: an app checks a token by calling `/ext/v1/me`.

ESI access tokens for apps (decided 2026-12-08, not built). An app will be able to borrow a
pilot's short-lived ESI access token through this API, so it doesn't need an EVE application
of its own. The app declares the scopes it needs and gets them when it's added; an admin can
adjust the list. It only gets scopes of categories the pilot shares, after the pilot agreed
to that app; never a refresh token; every loan audited. See the
[roadmap](../ROADMAP.md).
