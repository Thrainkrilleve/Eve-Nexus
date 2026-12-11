# Configuration

Sovrel reads its settings from environment variables. With Docker Compose you put them in the
`.env` file next to `docker-compose.yml`, and run `docker compose up -d` after any change.
Compose recreates the containers whose settings changed; `docker compose restart` does not
pick up a changed `.env`.

## How Compose passes settings

The `sovrel` container doesn't read `.env` itself. Compose reads it and passes the settings
listed under `sovrel: environment:` in `docker-compose.yml`. So:

- **From `.env`:** `VAULT_MASTER_KEYS`, `EVE_CLIENT_ID`, `EVE_CLIENT_SECRET`, `PUBLIC_URL`,
  `SOURCE_URL`, `TRUST_CLOUDFLARE_IPS`, `CONSENT_POLICY_VERSION`, `AFFILIATION_INTERVAL_MINUTES`,
  the five `DISCORD_*` settings, `TELEMETRY_URL`, `UPDATE_CHECK` and `RUST_LOG`.
- **Built or fixed by the compose file:** `DATABASE_URL` and `DATABASE_MIGRATE_URL` (from
  `POSTGRES_APP_PASSWORD` and `POSTGRES_PASSWORD`), `BIND_ADDR`, `TRUSTED_PROXIES`,
  `CF_HEADER_PEERS`, `TUNNEL_ORIGIN`, and `TUNNEL_CONNECTOR` (set when
  `CLOUDFLARE_TUNNEL_TOKEN` is). Values for these in `.env` are ignored.
- **Not passed at all:** `HSTS_INCLUDE_SUBDOMAINS` and the four `OIDC_*_PER_MINUTE` limits.
  Sovrel uses their defaults unless you add them in `docker-compose.override.yml`.

To set one of the last two kinds, add it in `docker-compose.override.yml` next to
`docker-compose.yml` (Compose reads that file automatically), then run `docker compose up -d`:

```yaml
services:
  sovrel:
    environment:
      OIDC_TOKEN_PER_MINUTE: "240"
      HSTS_INCLUDE_SUBDOMAINS: "true"
```

The rest of `.env` configures the other services: the database passwords, `SOVREL_DOMAIN` for
Caddy, `CLOUDFLARE_TUNNEL_TOKEN` for the connector, `SOVREL_PORT`, and the `BACKUP_*` settings.

## Reference

| Variable | Required | Default | What it does |
|---|---|---|---|
| `DATABASE_URL` | **yes** | set by Compose | PostgreSQL connection string for the API role. Compose sets it to `postgres://sovrel_app:<POSTGRES_APP_PASSWORD>@postgres:5432/sovrel`. That role does not own the tables. **Secret** (contains the password). |
| `DATABASE_MIGRATE_URL` | **yes** | set by Compose | Connection string for the schema owner. Migrations run as this role at startup; `DATABASE_URL` is only used afterwards. Compose sets it to `postgres://sovrel_owner:<POSTGRES_PASSWORD>@postgres:5432/sovrel`. Sovrel won't start without it (only a development database may use one role, see [Development](Development.md#running-locally)). **Secret.** |
| `VAULT_MASTER_KEYS` | **yes** | — | Encryption key(s) for stored ESI tokens, `1:<64 hex chars>`. Several keys are comma-separated: `1:<hex>,2:<hex>`. The highest version encrypts; all listed versions can decrypt. Also derives the key for sign-in cookies. **Secret. Back it up.** |
| `EVE_CLIENT_ID` | **yes** | empty | Client ID of your EVE application. Sign-in fails while it's empty (System Health warns). |
| `EVE_CLIENT_SECRET` | **yes** | — | Secret Key of your EVE application. Sovrel won't start without it. **Secret.** |
| `PUBLIC_URL` | **yes** | — | The exact address pilots use (`http://localhost:8080` for local testing), without a trailing slash. Drives the SSO callback (`PUBLIC_URL/sso/callback`), the OIDC issuer, secure cookies (on when it starts with `https://`) and the cross-site check on sign-out and consent. |
| `SOURCE_URL` | no | `https://github.com/Thrainkrilleve/Sovrel` | Repository linked from the web UI so people using this install can get its source (AGPL section 13). Must be an `http` or `https` URL with no username or password. A value that isn't is ignored. |
| `BIND_ADDR` | no | set by Compose | Address and port Sovrel listens on inside its container. Compose sets `0.0.0.0:8080` and publishes the port on `127.0.0.1` only (see `SOVREL_PORT`). |
| `TRUSTED_PROXIES` | no | set by Compose | Comma-separated IP ranges (CIDR) allowed to set `X-Forwarded-For` / `X-Forwarded-Proto`. Compose trusts loopback, the built-in Caddy (`172.31.250.10`) and the `cloudflared` connector (`172.31.250.11`), and nothing else. A proxy of your own needs an override: see [Installation, Option C](Installation.md#option-c-a-reverse-proxy-you-already-run). |
| `TRUST_CLOUDFLARE_IPS` | no | `false` | `true` when traffic arrives through Cloudflare. Sovrel then trusts `CF-Connecting-IP` for the real client IP, and keeps Cloudflare's published ranges updated daily. |
| `CF_HEADER_PEERS` | no | set by Compose | Peers, besides loopback and Cloudflare's own ranges, allowed to set `CF-Connecting-IP`. Compose sets the `cloudflared` connector's address. Caddy is a trusted proxy but is deliberately not listed, so it can't choose the client address with that header. Only used when `TRUST_CLOUDFLARE_IPS=true`. |
| `HSTS_INCLUDE_SUBDOMAINS` | no | `false` | `true` adds `includeSubDomains` to the HSTS header Sovrel sends over HTTPS. Set it only when every name under the parent domain is HTTPS. Not passed by Compose: set it in `docker-compose.override.yml`. |
| `CLOUDFLARE_TUNNEL_TOKEN` | no | not set | Connector token for the tunnel: the long `eyJ...` string from Admin → Tunnel or from the Cloudflare dashboard's install command, not the tunnel id. Compose passes it only to the `cloudflared` service, a separate container; Sovrel itself never receives it. The public hostname's service must be `http://sovrel:8080`. Empty leaves the connector idle. While it is set, Admin → Tunnel is read only. **Secret.** |
| `CONSENT_POLICY_VERSION` | no | `4` | Version label of the consent text pilots agree to before granting mail, wallet, assets or contracts access. The default text includes background checks and the HR snapshot. Raise it when you change that text; pilots then re-confirm. |
| `DISCORD_CLIENT_ID` | for Discord | not set | Application ID of your Discord app (Developer Portal → General Information). Discord sync is on only when all four `DISCORD_*` settings below are set. |
| `DISCORD_CLIENT_SECRET` | for Discord | not set | OAuth2 client secret of that app. **Secret.** |
| `DISCORD_BOT_TOKEN` | for Discord | not set | The app's bot token (Bot → Reset Token). **Secret.** |
| `DISCORD_GUILD_ID` | for Discord | not set | ID of your Discord server (Developer Mode on, right-click the server → Copy Server ID). |
| `DISCORD_SET_NICKNAMES` | no | `true` | `false` stops Sovrel setting members' server nicknames to their main character's name. |
| `AFFILIATION_INTERVAL_MINUTES` | no | `60` | How often each character's corporation and alliance are re-checked, 60 to 1440. CCP caches this data for an hour, so lower values wouldn't help. A pilot who leaves the corporation loses access within this interval plus up to an hour (System Health shows the worst case). Raise it only for very large installs. |
| `OIDC_AUTHORIZE_PER_MINUTE` | no | `30` | How many `/oauth/authorize` requests one client IP may make in a minute. Separate from the EVE sign-in limit. Not passed by Compose: set it in `docker-compose.override.yml`. 1 to 10000. |
| `OIDC_TOKEN_PER_MINUTE` | no | `120` | How many `/oauth/token` and `/oauth/revoke` requests one client id from one IP may make in a minute. Not passed by Compose: set it in `docker-compose.override.yml`. 1 to 10000. |
| `OIDC_TOKEN_IP_PER_MINUTE` | no | `60` | How many of those requests one IP may make in a minute, whatever client id it sends. Stops a caller from rotating ids to force a password hash on every try. Not passed by Compose: set it in `docker-compose.override.yml`. 1 to 10000. |
| `OIDC_JWKS_PER_MINUTE` | no | `60` | How many `/oauth/jwks` requests one client IP may make in a minute. Not passed by Compose: set it in `docker-compose.override.yml`. 1 to 10000. |
| `TELEMETRY_URL` | no | the project's receiver | Where the opt-in daily usage report goes. `off` disables it for this install, whatever the switch on System Health says. Any other value must be an `https://` URL with no username or password, or Sovrel won't start. Nothing is sent until a superadmin turns the report on. See [Telemetry](Telemetry.md). |
| `UPDATE_CHECK` | no | `on` | Once a day Sovrel asks GitHub for the latest Sovrel release, and System Health says when a newer one is out. Nothing about this install is sent. `off` stops it. See [Telemetry → Update check](Telemetry.md#update-check). |
| `BACKUP_DIR` | no | `./backups` | Docker Compose: the folder the `backup` service writes daily database backups to. Copy it off the server. See [Operations → Backups](Operations.md#backups). |
| `BACKUP_HOUR` | no | `3` | Docker Compose: the hour (UTC, 0 to 23) of the daily backup. |
| `BACKUP_KEEP_DAYS` | no | `14` | Docker Compose: backups older than this many days are deleted; the newest three always stay. |
| `RUST_LOG` | no | `core_api=info,esi_engine=info,tower_http=info,sqlx=warn` | Log detail. That is Compose's default when `.env` leaves it out; `.env.example` sets `core_api=debug`. See [Operations → Logs](Operations.md#logs). |
| `POSTGRES_PASSWORD` | **yes** | — | Docker Compose: password of the schema owner (`sovrel_owner`) of the bundled PostgreSQL. Letters and digits only. Takes effect only when the database volume is first created. **Secret.** |
| `POSTGRES_APP_PASSWORD` | **yes** | — | Docker Compose: password of the role Sovrel runs as (`sovrel_app`). Letters and digits only. Takes effect only when the database volume is first created. **Secret.** |
| `SOVREL_PORT` | no | `8080` | Docker Compose: the port on `127.0.0.1` where Sovrel is published on this machine. |
| `SOVREL_DOMAIN` | with Caddy | `localhost` | Docker Compose, `--profile caddy`: the domain Caddy gets a certificate for. Its DNS must point at this server. |

## Common setups

These go in `.env`, on top of the settings every install needs
([Installation, step 3](Installation.md#3-fill-in-the-settings)).

**Local testing on your own PC**

```ini
PUBLIC_URL=http://localhost:8080
```

Always browse to `http://localhost:8080`, not `http://127.0.0.1:8080`. Browsers treat them as
different sites, so sign-in breaks if you mix them.

**Built-in Caddy** (`docker compose --profile caddy up -d`)

```ini
PUBLIC_URL=https://auth.example.com
SOVREL_DOMAIN=auth.example.com
TRUST_CLOUDFLARE_IPS=false
```

**Cloudflare Tunnel** (the `cloudflared` service)

```ini
PUBLIC_URL=https://auth.example.com
TRUST_CLOUDFLARE_IPS=true
CLOUDFLARE_TUNNEL_TOKEN=<connector token>
```

Compose already trusts Caddy and the connector, so neither needs `TRUSTED_PROXIES`.

**A reverse proxy you already run:** set `PUBLIC_URL`, and add the proxy's address to
`TRUSTED_PROXIES` in `docker-compose.override.yml`, as in
[Installation, Option C](Installation.md#option-c-a-reverse-proxy-you-already-run).

## Discord

1. In the [Discord Developer Portal](https://discord.com/developers/applications), create an
   application. Under **OAuth2 → Redirects**, add `PUBLIC_URL/discord/callback`
   (for example `https://auth.example.com/discord/callback`).
2. Under **Bot**, reset and copy the token. No privileged intents are needed.
3. Put the four `DISCORD_*` settings in `.env` and run `docker compose up -d`.
4. Open **Admin → Access Control**. If the bot isn't in your server yet, the banner there has an
   **Invite the bot** link with the right permissions (Manage Roles, Manage Nicknames, Create
   Instant Invite).
5. In Discord, **Server Settings → Roles**: drag the bot's role **above** every role Sovrel should
   hand out. Roles above it show as "(above the bot's role)" in Sovrel and can't be picked.
6. In Access Control, pick a Discord role on a State or Group. Pilots link their account on
   **Connected Services**.

Sovrel only adds or removes the roles you've mapped to a State or Group; other roles members have
are left alone. A bot can never change the server owner's nickname, so the owner sees "Nickname
not set"; that's harmless.

## Sign in with Sovrel (OIDC)

There is no extra setting for this. The issuer other apps use is `PUBLIC_URL`. Signing keys are
created by Sovrel and sealed with `VAULT_MASTER_KEYS`; losing that key means Sovrel can no longer
sign ID tokens until you rotate the signing key on **Admin → OIDC Clients** (which needs the
vault key that is running now).

Register each app on **Admin → OIDC Clients**. The steps and an example client are in
[Operations → OIDC clients](Operations.md#oidc-clients-sign-in-with-sovrel).

## Checking your settings

Sign in as a superadmin and open **Admin → System Health**. It shows the public URL, the callback
Sovrel expects, the imported static data release, and how it sees your connection: client IP,
protocol, and whether your proxy is trusted. It also warns about common mistakes. Every warning
is explained in [Troubleshooting → System Health warnings](Troubleshooting.md#system-health-warnings).

The server log never prints secrets. At startup it logs the EVE client id, never the secret.
