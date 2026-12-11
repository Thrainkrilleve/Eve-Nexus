# Troubleshooting

Find your symptom, then follow the fix. Error messages are quoted exactly as Sovrel or CCP shows
them, so you can search this page for them (Ctrl+F). Still stuck? See [Getting Help](Getting-Help.md).

**First, always:** check the server log (`docker compose logs --since 15m sovrel`) for
`WARN`/`ERROR` lines, and open **Admin → System Health** if you can sign in.

- [Server won't start](#server-wont-start)
- [Sign-in problems](#sign-in-problems)
- [Signed in, but…](#signed-in-but)
- [Names and data](#names-and-data)
- [System Health warnings](#system-health-warnings)

---

## Server won't start

`docker compose ps` shows `sovrel` restarting, and the last line of
`docker compose logs sovrel` starts with `Error:`.

### `required variable POSTGRES_PASSWORD is missing a value: Set POSTGRES_PASSWORD in .env …`
Compose stopped before starting anything: a setting every install needs is empty or misspelled
in `.env`. The message names it. Run `docker compose` from the folder that holds `.env` and
`docker-compose.yml`. The same goes for `POSTGRES_APP_PASSWORD`, `VAULT_MASTER_KEYS`,
`EVE_CLIENT_ID`, `EVE_CLIENT_SECRET` and `PUBLIC_URL`.

### `VAULT_MASTER_KEYS is missing or malformed`
The value must be `<version>:<64 hex characters>`, for example `1:3fa9…` (66 characters in all for
one key). Common causes: missing `1:`, a copied space or quote, a key that's too short, or the same
version number used twice. Generate a fresh key ([Installation, step 3](Installation.md#3-fill-in-the-settings)),
unless pilots already have tokens stored: in that case restore the original key from your backup.

### `error communicating with database` / `Connection refused` / `password authentication failed`
- Is PostgreSQL running and healthy? `docker compose ps postgres`, then
  `docker compose logs postgres`.
- `POSTGRES_PASSWORD` and `POSTGRES_APP_PASSWORD` must be letters and digits only: Compose puts
  them into the connection URLs.
- Changed a password in `.env` after the first start? PostgreSQL keeps the passwords it was
  created with; the `.env` values only take effect on a new database volume. Put the old
  passwords back, or change them in the database too
  (`docker compose exec postgres psql -U sovrel_owner -d sovrel -c "ALTER ROLE sovrel_app PASSWORD '…'"`).

### `migration … was previously applied but has been modified`
A file in `migrations/` differs from the copy already applied. With the signed release image
this doesn't happen. With an image built on the server it is usually line endings (Windows
checkouts converting LF to CRLF). Restore the original files, then rebuild:

```bash
git checkout -- migrations/
git config core.autocrlf false
docker compose build sovrel
docker compose up -d
```

Never "fix" this by editing the `_sqlx_migrations` table.

### `Bind for 127.0.0.1:8080 failed: port is already allocated`
Something else on this machine uses port 8080, often a second copy of Sovrel. Stop it, or set
`SOVREL_PORT` in `.env` to a free port (and point your proxy there). With Caddy, ports 80 and
443 must be free as well.

### `jsonwebtoken has no crypto backend`
The image was built with modified dependencies. Use the signed release image, or build from an
unmodified checkout.

### The site only says "Sovrel Core API is running. Build web/dist…"
The image was built without the web interface, which only happens outside the repository's
`Dockerfile`. Use the signed release image, or build with `docker compose build sovrel`.

---

## Sign-in problems

### CCP's page says the redirect/callback is invalid
The callback registered on developers.eveonline.com must equal `PUBLIC_URL` + `/sso/callback`
**exactly**: same `http`/`https`, same host, same port, no trailing slash. System Health shows the
callback Sovrel is using.

### `EVE SSO rejected the sign-in`
CCP refused the login code. Usually the wrong `EVE_CLIENT_ID` or `EVE_CLIENT_SECRET`, or the
secret was regenerated on CCP's site without updating `.env`. Copy both again, run
`docker compose up -d`, and retry.

### `Client credentials should only be provided once`
Fixed in current versions. [Upgrade](Operations.md#upgrading).

### `EVE SSO token was issued to a different application`
`EVE_CLIENT_ID` doesn't match the application that issued the login. Check for a second EVE
application with a similar name.

### `Sign-in session expired; please try again`
The browser came back from CCP without the short-lived sign-in cookie, or with one Sovrel can no
longer read. Causes, most common first:
- You started on `http://127.0.0.1:8080` but `PUBLIC_URL` is `http://localhost:8080` (or the
  reverse), so CCP sent you back to a different site. Always use exactly the `PUBLIC_URL` address.
- More than 10 minutes passed between clicking sign-in and returning from CCP.
- `VAULT_MASTER_KEYS` changed, or Sovrel restarted with a different key, mid-sign-in.
- The browser blocks cookies for the site.

### `Sign-in session invalid; please try again`
The sign-in cookie was readable but corrupted. Rare. Clear the site's cookies and try again.

### `SSO state mismatch (CSRF check failed)`
Two sign-ins were started in different tabs, or a link was reused. Close the extra tabs and start
again from the Sovrel page.

### The page shows `?sso_error=cancelled`
The pilot pressed cancel on CCP's page, or CCP's login had a problem. Try again. If it repeats,
check <https://status.eveonline.com>.

### `Could not reach EVE SSO`
The server can't reach `login.eveonline.com`. Check outbound HTTPS, DNS and firewall rules
([Requirements → Network](Requirements.md#network)).

### `Character is already linked to another account`
That character belongs to a different Sovrel account. This is deliberate: one character can't be
claimed twice. It only appears when *linking* (the **+ Link Alt Character** button); a plain
**Sign in** with that character switches to its own account instead. The pilot should sign in with
that character's original account and link from there. If the owner really changed (a character
sale), an admin must move or remove it in the database.

### `You were signed out during alt linking; please sign in and try again`
The session ended while linking an alt (sign-out in another tab, or it expired). Sign in with the
main character, then link the alt again.

### `Sign-in from this address only accepts publicData`
Someone opened an old sign-in link that asks for mail, wallet, assets or contracts directly.
Sign in with the button on the Sovrel front page (or **Link Alt Character**): it shows what is
shared and records the pilot's agreement first.

### EVE's sign-in page says the scope is invalid
The EVE application doesn't allow a scope Sovrel asks for. Open **Admin → Organisation → What
Sovrel asks pilots for**, choose **Show the … scopes your EVE application must allow**, and add every one of them to the application on
developers.eveonline.com (or untick the categories you don't want).

### `What Sovrel asks for has changed; please review it again and continue`
`CONSENT_POLICY_VERSION` changed while the disclosure screen was open. Close it and sign in again.

---

## Signed in, but…

### I'm sent back to the sign-in page right after logging in
The session cookie isn't being kept:
- `PUBLIC_URL` starts with `https://` but you're browsing over plain `http://`. Secure cookies are
  dropped over HTTP. Browse via HTTPS, or fix `PUBLIC_URL` for local testing.
- A proxy strips the `Set-Cookie` header, or serves a different host name than `PUBLIC_URL`.

### `Cross-origin request rejected` when signing out or granting consent
The browser's address doesn't match `PUBLIC_URL` (different scheme, host or port). Common cases:
the dev server on port 5173, or reaching the server by IP. Use the `PUBLIC_URL` address, or for
the Vite dev server set `PUBLIC_URL=http://localhost:5173`.

### `The consent policy has changed; please review the current version and try again`
An admin raised `CONSENT_POLICY_VERSION` while the consent screen was open. Reload the page and
grant again.

### I don't see the Admin menu
The account isn't a superadmin and has no admin permissions. See
[Installation, step 5](Installation.md#5-sign-in-and-make-yourself-superadmin).

### `Missing required permission`
The page or API needs a permission the account doesn't have. Expected for normal pilots.

---

## Names and data

### Items, systems or regions show as numbers (`#30000142`)
CCP's static data hasn't been imported. System Health shows "not imported yet". Check the log:
- `SDE import committed` means it worked; reload the page.
- `SDE sync failed; will retry at the next interval` means the server can't reach `sde.evetech.net`,
  or the database refused the import. The error text says which. It retries every 6 hours, or at
  the next restart.

### Corporation or alliance shows as a number, or as "syncing…"
- **Number:** ESI was unreachable when the page loaded. It's retried on the next page load.
- **"syncing…":** the corporation lookup failed at sign-in and the retry worker isn't running yet
  ([known limitation](Operations.md#background-behaviour)). Signing in again with that character fixes it.

### Player structures (citadels, Fortizars…) have no names
Structure names need `esi-universe.read_structures.v1` on that character, and the character
has to be allowed to dock. Sign in with the character again and grant it when the page says
so. A structure the character cannot dock at is shown as the solar system name plus
"structure". NPC stations are named from ESI without that permission.

### `ESI /universe/names failed; showing raw IDs` in the log
ESI was down or rate-limited for a moment. Pages fall back to IDs and retry later. If it
persists, check <https://status.eveonline.com> and outbound access to `esi.evetech.net`.

---

## System Health warnings

### "PUBLIC_URL uses HTTPS but no trusted proxy reported X-Forwarded-Proto: https…"
Sovrel can't confirm the connection is HTTPS. Either the proxy doesn't send `X-Forwarded-Proto`
(add `proxy_set_header X-Forwarded-Proto $scheme;` in nginx), or the proxy's IP isn't in
`TRUSTED_PROXIES`. Compare "Connecting peer" on the System Health page with `TRUSTED_PROXIES`.
Compose trusts only its own Caddy and `cloudflared`; a proxy of your own needs
[an override](Installation.md#option-c-a-reverse-proxy-you-already-run).

### "Cloudflare traffic detected (CF-Ray present) while TRUST_CLOUDFLARE_IPS=false…"
Traffic comes through Cloudflare, but Sovrel records Cloudflare's IP instead of the pilot's. Set
`TRUST_CLOUDFLARE_IPS=true` in `.env` and run `docker compose up -d`.

### "X-Forwarded-For was sent by an untrusted peer and ignored…"
Something in front of Sovrel sends forwarding headers, but its address isn't in `TRUSTED_PROXIES`.
If it's your proxy, add its IP (shown as "Connecting peer") as in
[Installation, Option C](Installation.md#option-c-a-reverse-proxy-you-already-run). If you don't have a proxy, someone is
trying to spoof their IP, and Sovrel correctly ignored it.

### "EVE_CLIENT_ID is not set; EVE SSO login will fail."
Add `EVE_CLIENT_ID` to `.env` and run `docker compose up -d`.

### "The EVE static data (SDE) has not been imported yet…"
See [Items, systems or regions show as numbers](#items-systems-or-regions-show-as-numbers-30000142).
