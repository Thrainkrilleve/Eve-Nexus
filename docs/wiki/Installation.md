# Installation

Sovrel runs with Docker Compose: the repository's `docker-compose.yml` starts Sovrel, PostgreSQL
17 and a daily backup service, and optionally Caddy or a Cloudflare Tunnel connector for HTTPS.
This is the only supported way to install it. Plan on about an hour the first time, and check
the [Requirements](Requirements.md) first.

1. [Register an EVE application](#1-register-an-eve-application)
2. [Get Sovrel and choose the image](#2-get-sovrel-and-choose-the-image)
3. [Fill in the settings](#3-fill-in-the-settings)
4. [First start](#4-first-start)
5. [Sign in and make yourself superadmin](#5-sign-in-and-make-yourself-superadmin)
6. [Put it behind HTTPS](#6-put-it-behind-https)
7. [Final checks](#7-final-checks)

## 1. Register an EVE application

1. Go to <https://developers.eveonline.com>, sign in, open **Applications** and choose **Create new application**.
2. **Connection type:** *Authentication & API Access*.
3. **Permissions (scopes):** add every scope Sovrel may ask for. Sign-in asks for identity and
   corporation roles; pilots share the other categories later, and EVE refuses any request the
   application doesn't allow. Categories you turn off on **Admin → Organisation → What Sovrel
   asks pilots for** are never asked for. The full list (that page shows the exact set in use):

    ```text
    publicData esi-characters.read_corporation_roles.v1 esi-skills.read_skills.v1 esi-skills.read_skillqueue.v1 esi-clones.read_clones.v1 esi-clones.read_implants.v1 esi-universe.read_structures.v1 esi-location.read_location.v1 esi-location.read_ship_type.v1 esi-location.read_online.v1 esi-characters.read_contacts.v1 esi-characters.read_standings.v1 esi-killmails.read_killmails.v1 esi-corporations.read_contacts.v1 esi-alliances.read_contacts.v1 esi-wallet.read_character_wallet.v1 esi-assets.read_assets.v1 esi-contracts.read_character_contracts.v1 esi-mail.read_mail.v1 esi-markets.read_character_orders.v1 esi-characters.read_notifications.v1 esi-fleets.read_fleet.v1 esi-fittings.read_fittings.v1 esi-fittings.write_fittings.v1
    ```

    Also add `esi-wallet.read_corporation_wallets.v1` if leaders will connect corporation wallets
    (Management → Corp Wallets), and `esi-corporations.read_structures.v1` if they will connect
    structures (Operations → Structures). Only those connect sign-ins ask for them.

    You can add more later; pilots get new scopes the next time they sign in.

4. **Callback URL:** your public address followed by `/sso/callback`. It must match `PUBLIC_URL`
   exactly, including `https://` and with no trailing slash:
    - Production: `https://auth.example.com/sso/callback`
    - Local testing: `http://localhost:8080/sso/callback`
5. Save. Copy the **Client ID** and the **Secret Key**.

The **Secret Key** is a **Secret**. Store it in a password manager. If it leaks, regenerate it on the
same page and update `EVE_CLIENT_SECRET`.

## 2. Get Sovrel and choose the image

Clone the repository and check out the release you want to run, so the compose file matches
the image:

```bash
git clone https://github.com/Thrainkrilleve/Sovrel.git
cd Sovrel
git checkout v0.4.0
```

Release tags are protected and can't be moved or deleted. The
[releases page](https://github.com/Thrainkrilleve/Sovrel/releases) lists them.

Then pick where the Sovrel image comes from.

### Recommended: the signed release image

Each release publishes a container image to `ghcr.io/thrainkrilleve/sovrel` for `linux/amd64`
and `linux/arm64`, tagged with the version (for example `v0.4.0`). The release workflow signs it
with [cosign](https://docs.sigstore.dev/) using GitHub's OIDC identity, so there is no key to
download: the signature proves the image was built by this repository's release workflow from a
`v*` tag. Check it before you run it:

```bash
cosign verify ghcr.io/thrainkrilleve/sovrel:v0.4.0 \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \
  --certificate-identity-regexp '^https://github.com/Thrainkrilleve/Sovrel/\.github/workflows/release\.yml@refs/tags/v'
```

A good result lists the signature and says the claims were validated. Any error means the image
was not built by the release workflow: don't run it. The output includes the image's
`docker-manifest-digest` (`sha256:…`). Each image also carries an SBOM and a build provenance
attestation (`docker buildx imagetools inspect <image> --format '{{ json .Provenance }}'`).

Tell Compose to use that image, by digest, so the image you checked is the one you run. Create
`docker-compose.override.yml` next to `docker-compose.yml` (Compose reads it automatically, and
`git` leaves it alone):

```yaml
services:
  sovrel:
    build: !reset null
    image: ghcr.io/thrainkrilleve/sovrel@sha256:<digest from cosign verify>
```

`!reset` needs Docker Compose 2.24 or newer. It stops Compose from building the image itself.

### Or: build the image on this server

Leave out the override file. The first `docker compose up` then builds Sovrel from the checkout,
which takes about 10 minutes (later builds reuse the cache) and needs about 3 GB of disk for the
build cache.

Either way, Compose builds the small `cloudflared` connector image locally from
`docker/cloudflared/Dockerfile`; there is no published image for it.

## 3. Fill in the settings

Copy the template:

```bash
cp .env.example .env
```

Generate the vault key, which encrypts every pilot's ESI token:

```bash
python3 -c "import secrets;print('1:'+secrets.token_hex(32))"
```

On Windows without Python, use PowerShell (cryptographically secure):

```powershell
$b = New-Object byte[] 32; [Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($b); '1:' + -join ($b | % { $_.ToString('x2') })
```

In `.env`, set at least:

| Setting | Value |
|---|---|
| `POSTGRES_PASSWORD` | A long random password, letters and digits only. The schema owner. |
| `POSTGRES_APP_PASSWORD` | A different long random password, letters and digits only. The role Sovrel runs as. |
| `VAULT_MASTER_KEYS` | `1:` followed by the 64 hex characters you just generated. **Back it up.** |
| `EVE_CLIENT_ID`, `EVE_CLIENT_SECRET` | From step 1 |
| `PUBLIC_URL` | The address pilots use, for example `https://auth.example.com` (`http://localhost:8080` for local testing) |

Compose refuses to start while any of these is empty, and names the missing one.

`docker-compose.yml` builds `DATABASE_URL` and `DATABASE_MIGRATE_URL` from the two passwords,
and sets `BIND_ADDR`, `TRUSTED_PROXIES` and `CF_HEADER_PEERS` itself. The `.env.example` lines
for `DATABASE_URL`, `BIND_ADDR` and `TRUSTED_PROXIES` have no effect under Compose. Every
setting is explained in [Configuration](Configuration.md), including which ones Compose passes
to Sovrel.

**Back up `VAULT_MASTER_KEYS` now,** somewhere other than the server (a password manager). If you
lose it, every stored token is unreadable and every pilot must sign in again. The whole `.env`
file is **Secret**: restrict it to the account that runs Docker (`chmod 600 .env` on Linux).

## 4. First start

```bash
docker compose up -d
docker compose logs -f sovrel
```

Sovrel waits for PostgreSQL to report healthy, then creates its tables. A healthy first start
logs, in order:

```text
EVE SSO configured client_id=…
PostgreSQL connected and migrations verified
Sovrel core-api listening bind=0.0.0.0:8080 public_url=https://auth.example.com
New CCP SDE release detected; importing …
SDE import committed release=… types=… systems=…
```

The static data import takes 10–60 seconds. Until it finishes, items and systems show as numbers.
Sovrel is now on `http://localhost:8080`, on this machine only.

If it stops with an error instead, look it up in [Troubleshooting](Troubleshooting.md#server-wont-start).

## 5. Sign in and make yourself superadmin

1. Open `PUBLIC_URL` in a browser. EVE sends you back to `PUBLIC_URL/sso/callback`, so this
   works once that address reaches Sovrel: on a test install with `http://localhost:8080`, or
   after [step 6](#6-put-it-behind-https). To create the Cloudflare tunnel from Sovrel before
   that (step 6, Option A), sign in on the server with the
   [local admin account](Operations.md#local-admin-account) instead.
2. Choose **Sign in with EVE Online** and log in with your main character.
3. New accounts start as **Guest** with no admin rights. Promote your own account once, from the
   database (replace `Your Main Name`):

```bash
docker compose exec postgres psql -U sovrel_owner -d sovrel -c \
 "WITH promoted AS (
    UPDATE accounts SET is_superadmin = TRUE
    WHERE id = (
      SELECT account_id FROM characters
      WHERE character_name = 'Your Main Name' AND is_main
    )
    RETURNING id
  )
  INSERT INTO audit_logs (actor_account_id, action, target_type, target_id, metadata)
  SELECT id, 'account.superadmin_granted', 'account', id::text, '{\"via\":\"install\"}'::jsonb
  FROM promoted;"
```

The output should say `INSERT 0 1`. Refresh the page and the **Admin** section appears in the menu.
Only do this for people who should have full control. A superadmin bypasses every permission check.
The `is_main` match means a renamed alt is not enough. Then open **Security** and add a passkey
or security key: granting superadmin to anyone else from the web asks for it
([Admin MFA](Operations.md#admin-mfa-passkeys-and-authenticator-app)).

## 6. Put it behind HTTPS

Sovrel speaks plain HTTP, and Compose publishes it on `127.0.0.1` only. Something in front of
it must provide HTTPS. Pick **one**.

### Option A: Cloudflare Tunnel (no open ports)

`cloudflared` runs as its own Compose service, with only the connector token: no vault key, no
database password, and no route to PostgreSQL. Sovrel can create the tunnel, its public
hostname and the DNS record for you. You need a domain on Cloudflare.

1. Create a Cloudflare API token at <https://dash.cloudflare.com/profile/api-tokens>
   (**Create Token → Create Custom Token**) with these three permissions, and limit
   **Zone Resources** to the domain Sovrel will use:
    - Account › **Cloudflare Tunnel** › Edit
    - Zone › **DNS** › Edit
    - Zone › **Zone** › Read
2. In `.env`, set the address pilots will use, then run `docker compose up -d`:

    ```ini
    PUBLIC_URL=https://auth.example.com
    TRUST_CLOUDFLARE_IPS=true
    ```

    Compose already trusts the connector's address; you don't set `TRUSTED_PROXIES`.

3. On the server, open `http://localhost:8080`, sign in as a superadmin (or with the
   [local admin account](Operations.md#local-admin-account) at `/admin-login`) and open
   **Admin → Tunnel**.
   Enter the hostname (`auth.example.com`) and paste the API token, then **Create the tunnel**.
   If that name already has a DNS record, Sovrel stops and says so; choose **Replace the record**
   only if the old record can go (for example, it pointed at an older tunnel).
4. The page shows the connector token **once** and does not store it. Put it in
   `CLOUDFLARE_TUNNEL_TOKEN` in `.env` and run `docker compose up -d`. The public hostname's
   service is `http://sovrel:8080`. Open `https://auth.example.com` and sign in there from now on.

Sovrel does not store the Cloudflare API token either: paste it again to change the hostname or
to remove the tunnel. Sovrel does not start or stop `cloudflared`. **Remove** deletes the tunnel
and its DNS record at Cloudflare. Stop the connector with `docker compose stop cloudflared` if
Cloudflare says a connection is still up.

While `PUBLIC_URL` points at the tunnel, `http://localhost:8080` still works for admins on the
server itself, so you can't lock yourself out if the tunnel is down.

**Already have a tunnel?** Set `CLOUDFLARE_TUNNEL_TOKEN` to its connector token: the long
`eyJ...` string from the dashboard's install command, not the tunnel id. Set the public
hostname's service to `http://sovrel:8080` in the Cloudflare dashboard. There is no compose
profile for the tunnel; an empty token leaves the connector idle. Admin → Tunnel then stays
read only.

**Upgrading an install that ran cloudflared inside the sovrel container.** The public hostname's
service used to be `http://127.0.0.1:8080`, which was the API process in that same container.
The connector is now a different container, so that address is its own loopback and the tunnel
will not reach Sovrel. In the Cloudflare dashboard, set the public hostname's service to
`http://sovrel:8080`, keep `CLOUDFLARE_TUNNEL_TOKEN` in `.env`, and run `docker compose up -d`.
A tunnel created on Admin → Tunnel before this change still has the old origin at Cloudflare;
open Admin → Tunnel, save the hostname again (that rewrites the origin), copy the new connector
token into `CLOUDFLARE_TUNNEL_TOKEN`, and recreate the containers.

That `docker compose up` fails with `Pool overlaps with other one on this address space` while
the old `<project>_sovrel` network on `172.31.250.0/24` still exists, because the new edge
network uses the same subnet. Run `docker compose down`, then
`docker network rm <project>_sovrel`, then `docker compose up -d`. This compose file sets the
project name to `sovrel`, so the network is `sovrel_sovrel` unless the project name was
overridden.

### Option B: Caddy (built in, automatic certificates)

The compose file has a `caddy` profile that gets a certificate for your domain and forwards to
Sovrel. Point the domain's DNS at this server and open ports 80 and 443 to it, then in `.env`:

```ini
PUBLIC_URL=https://auth.example.com
SOVREL_DOMAIN=auth.example.com
```

```bash
docker compose --profile caddy up -d
```

Compose already trusts Caddy's address; you don't set `TRUSTED_PROXIES`. Keep using
`--profile caddy` on every later `docker compose up`, or set `COMPOSE_PROFILES=caddy` in `.env`.

### Option C: a reverse proxy you already run

A proxy on the same server (nginx, your own Caddy, Traefik) can forward to
`http://127.0.0.1:8080` (`SOVREL_PORT` in `.env` changes the port). It must send
`X-Forwarded-For` and `X-Forwarded-Proto`, for example in nginx:

```nginx
location / {
    proxy_pass http://127.0.0.1:8080;
    proxy_set_header Host $host;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    proxy_set_header X-Forwarded-Proto $scheme;
}
```

Connections to the published port reach Sovrel from the Docker network's gateway, which
`docker-compose.yml` does not list in `TRUSTED_PROXIES`, so Sovrel ignores those headers as
shipped. **Admin → System Health** shows the address as "Connecting peer". Add it to
`TRUSTED_PROXIES` in `docker-compose.override.yml`, keeping the addresses the compose file
already trusts:

```yaml
services:
  sovrel:
    environment:
      TRUSTED_PROXIES: 127.0.0.1/32,172.31.250.10/32,172.31.250.11/32,<connecting peer>/32
```

Option B avoids this step.

**Whichever you choose:** `PUBLIC_URL` must be the exact address pilots type, and the EVE
application's callback must be `PUBLIC_URL/sso/callback`. After the switch, open
**Admin → System Health**. It should report `Detected protocol: https` and no warnings.

## 7. Final checks

- [ ] `https://auth.example.com` loads, and **Sign in with EVE Online** works from a phone on mobile data (outside your network).
- [ ] **Admin → System Health** shows Status `ok`, Database `connected`, an SDE release, protocol `https`, and no warnings.
- [ ] Linking an alt works: **Characters & Tokens → + Link Alt Character**.
- [ ] `VAULT_MASTER_KEYS` and the EVE secret are in your password manager.
- [ ] The `backup` service has written its first backup, and the backup folder is copied off the server ([Operations → Backups](Operations.md#backups)).
- [ ] Sovrel comes back after a reboot. Every service has `restart: unless-stopped`, so this only needs Docker itself to start at boot (in Docker Desktop, turn on starting it when you sign in).

Done. Pilots can now sign in at your public address.
