# Installation

Nine steps, about an hour the first time. Check the [Requirements](Requirements.md) first.
With Docker there is a shorter way: [Docker Compose](#docker-compose-shortest-path) below.

1. [Register an EVE application](#1-register-an-eve-application)
2. [Set up PostgreSQL](#2-set-up-postgresql)
3. [Get and build Sovrel](#3-get-and-build-sovrel)
4. [Create the configuration](#4-create-the-configuration)
5. [First start](#5-first-start)
6. [Sign in and make yourself superadmin](#6-sign-in-and-make-yourself-superadmin)
7. [Put it behind HTTPS](#7-put-it-behind-https)
8. [Run it as a service](#8-run-it-as-a-service)
9. [Final checks](#9-final-checks)

## Docker Compose (shortest path)

The repository's `docker-compose.yml` runs Sovrel and PostgreSQL 17, and optionally the HTTPS
front end. You still need step 1 (the EVE application) and step 6 (making yourself superadmin).

```bash
git clone https://github.com/Thrainkrilleve/Sovrel.git
cd Sovrel
cp .env.example .env
```

In `.env`, set at least:

| Setting | Value |
|---|---|
| `POSTGRES_PASSWORD` | A long random password, letters and digits only. The schema owner. |
| `POSTGRES_APP_PASSWORD` | A different long random password, letters and digits only. The role Sovrel runs as. Compose won't start without it. |
| `VAULT_MASTER_KEYS` | `1:` followed by 64 hex characters (see [step 4](#4-create-the-configuration)). **Back it up.** |
| `EVE_CLIENT_ID`, `EVE_CLIENT_SECRET` | From step 1 |
| `PUBLIC_URL` | The address pilots use, for example `https://auth.example.com` |

The compose file sets `DATABASE_URL`, `BIND_ADDR` and `TRUSTED_PROXIES` itself; values for
those in `.env` are ignored. Then start it one of two ways:

```bash
docker compose up -d                     # this machine only, or with the built-in Cloudflare Tunnel
docker compose --profile caddy up -d     # Caddy gets a certificate for SOVREL_DOMAIN (ports 80, 443)
```

- **Caddy:** set `SOVREL_DOMAIN=auth.example.com` and point its DNS at this server first.
- **Cloudflare Tunnel:** built in; nothing extra to run. Start without a profile, sign in at
  `http://localhost:8080` and follow [Option A in step 7](#option-a-cloudflare-tunnel-no-open-ports).
  The image already contains `cloudflared`.

The first `up` builds the image from source (about 10 minutes; later builds reuse the cache).
To skip the build, use the signed release image instead (see [Verifying a release](#verifying-a-release)).
Sovrel waits for PostgreSQL to report
healthy, then creates its tables. `docker compose logs -f sovrel` should end with
"Sovrel core-api listening". Continue with [step 6](#6-sign-in-and-make-yourself-superadmin),
using `docker compose exec postgres psql -U sovrel_owner -d sovrel` for the SQL.

## Verifying a release

Each release publishes a container image to `ghcr.io/thrainkrilleve/sovrel`, tagged with the
version (for example `v0.4.0`). The release workflow signs the image with
[cosign](https://docs.sigstore.dev/) using GitHub's OIDC identity, so there is no key to
download: the signature proves the image was built by this repository's release workflow from
a `v*` tag. Check it before you run it:

```bash
cosign verify ghcr.io/thrainkrilleve/sovrel:v0.4.0 \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \
  --certificate-identity-regexp '^https://github.com/Thrainkrilleve/Sovrel/\.github/workflows/release\.yml@refs/tags/v'
```

A good result lists the signature and says the claims were validated. Any error means the image
was not built by the release workflow: don't run it. Each image also carries an SBOM and a build
provenance attestation (`docker buildx imagetools inspect <image> --format '{{ json .Provenance }}'`).

Use the image by digest (`ghcr.io/thrainkrilleve/sovrel@sha256:…`, shown in the release
notes) so the image you checked is the one you run. Release tags are protected and can't be
moved or deleted.

---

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

## 2. Set up PostgreSQL

Any PostgreSQL 17+ works. Sovrel uses two roles. The **owner** creates and updates the tables.
The **app** role is what the API connects as: it can read and write rows, and it cannot change
the schema or turn off the audit trigger.

**Docker (simplest):**

```bash
docker run -d --name sovrel-pg --restart unless-stopped \
  -e POSTGRES_USER=sovrel_owner -e POSTGRES_PASSWORD='<owner-password>' -e POSTGRES_DB=sovrel \
  -e POSTGRES_APP_PASSWORD='<app-password>' \
  -v sovrel-pg-data:/var/lib/postgresql/data \
  -v "$PWD/docker/postgres/init-app-role.sh:/docker-entrypoint-initdb.d/10-app-role.sh:ro" \
  -p 127.0.0.1:5432:5432 postgres:17-alpine
```

Bind it to `127.0.0.1` as shown, so the database isn't reachable from the internet. The init
script runs only on a new data volume. Passwords are letters and digits only.

**Existing PostgreSQL server:**

```sql
CREATE ROLE sovrel_owner LOGIN PASSWORD '<owner-password>';
CREATE ROLE sovrel_app LOGIN PASSWORD '<app-password>';
CREATE DATABASE sovrel OWNER sovrel_owner;
GRANT CONNECT ON DATABASE sovrel TO sovrel_app;
```

Connect once as `sovrel_owner` and set `DATABASE_MIGRATE_URL` to that role. Set `DATABASE_URL`
to `sovrel_app`. On startup Sovrel migrates as the owner, which grants `sovrel_app` use of the
tables (migration 0021). A single-role install still works: set only `DATABASE_URL` to a role
that owns the database, and leave `DATABASE_MIGRATE_URL` unset.

## 3. Get and build Sovrel

```bash
git clone https://github.com/Thrainkrilleve/Sovrel.git
cd Sovrel
cd web && npm install && npm run build && cd ..     # must run first: the server embeds web/dist
cargo build --release -p core-api
```

The result is one file: `target/release/core-api` (`core-api.exe` on Windows).

> Build the web interface **before** the server. If you skip it, the site only shows
> "Sovrel Core API is running. Build web/dist…".

## 4. Create the configuration

Copy the template and fill it in:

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

Minimum `.env` for production:

```ini
DATABASE_URL=postgres://sovrel_app:<app-password>@127.0.0.1:5432/sovrel
DATABASE_MIGRATE_URL=postgres://sovrel_owner:<owner-password>@127.0.0.1:5432/sovrel
VAULT_MASTER_KEYS=1:<64 hex characters>
EVE_CLIENT_ID=<client id from step 1>
EVE_CLIENT_SECRET=<secret key from step 1>
PUBLIC_URL=https://auth.example.com
BIND_ADDR=127.0.0.1:8080
TRUSTED_PROXIES=127.0.0.1/32
```

Every setting is explained in [Configuration](Configuration.md).

**Back up `VAULT_MASTER_KEYS` now,** somewhere other than the server (a password manager). If you
lose it, every stored token is unreadable and every pilot must sign in again. The whole `.env`
file is **Secret**: restrict it to the account that runs Sovrel (`chmod 600 .env` on Linux).

## 5. First start

Run it from the folder that holds `.env`:

```bash
./target/release/core-api
```

A healthy first start logs, in order:

```
Loaded environment from .env
EVE SSO configured client_id=… client_secret="set"
PostgreSQL connected and migrations verified
Sovrel core-api listening bind=127.0.0.1:8080 public_url=https://auth.example.com
New CCP SDE release detected; importing …
SDE import committed release=… types=… systems=…
```

The static data import takes 10–60 seconds. Until it finishes, items and systems show as numbers.

If it stops with an error instead, look it up in [Troubleshooting](Troubleshooting.md#server-wont-start).

## 6. Sign in and make yourself superadmin

1. Open `PUBLIC_URL` in a browser (for local testing, `http://localhost:8080`).
2. Choose **Sign in with EVE Online** and log in with your main character.
3. New accounts start as **Guest** with no admin rights. Promote your own account once, from the
   database:

```bash
docker exec -it sovrel-pg psql -U sovrel_owner -d sovrel -c \
 "WITH promoted AS (
    UPDATE accounts SET is_superadmin = TRUE
    WHERE id = (
      SELECT account_id FROM characters
      WHERE character_name = '<Your Main Name>' AND is_main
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

## 7. Put it behind HTTPS

Sovrel speaks plain HTTP. Something in front of it must provide HTTPS. Pick **one**.

### Option A: Cloudflare Tunnel (no open ports)

Sovrel can create the tunnel, its public hostname and the DNS record. `cloudflared` runs in its
own container, with only the connector token. You need a domain on Cloudflare.

1. Create a Cloudflare API token at <https://dash.cloudflare.com/profile/api-tokens>
   (**Create Token → Create Custom Token**) with these three permissions:
   - Account › **Cloudflare Tunnel** › Edit
   - Zone › **DNS** › Edit
   - Zone › **Zone** › Read

   Limit **Zone Resources** to the domain Sovrel will use.
2. In `.env` set the address pilots will use, then restart:
   ```ini
   PUBLIC_URL=https://auth.example.com
   TRUSTED_PROXIES=127.0.0.1/32
   TRUST_CLOUDFLARE_IPS=true
   ```
   Compose already trusts the connector's address as well.
3. On the server, open `http://localhost:8080`, sign in as a superadmin and open **Admin → Tunnel**.
   Enter the hostname (`auth.example.com`) and paste the API token, then **Create the tunnel**.
   If that name already has a DNS record, Sovrel stops and says so; choose **Replace the record**
   only if the old record can go (for example, it pointed at an older tunnel).
4. The page shows the connector token **once** and does not store it. Put it in
   `CLOUDFLARE_TUNNEL_TOKEN` and run `docker compose up -d`. The public hostname's service
   must be `http://sovrel:8080`. Open `https://auth.example.com` and sign in there from now on.

Sovrel does not store the Cloudflare API token either. Paste it again to change the hostname
or to remove the tunnel. It does not start `cloudflared`. **Remove** deletes the tunnel and
its DNS record at Cloudflare. Stop the connector with `docker compose stop cloudflared` if
Cloudflare says a connection is still up. There is no in-app on/off switch for the connector.

While `PUBLIC_URL` points at the tunnel, `http://localhost:<port>` still works for admins on the
server itself, so you can't lock yourself out if the tunnel is down.

**Already have a tunnel?** Set `CLOUDFLARE_TUNNEL_TOKEN` to the connector token: the long `eyJ...`
string from the dashboard's install command, not the tunnel id. Compose runs `cloudflared` as
its own service, so the public hostname's service must be `http://sovrel:8080`. There is no
compose profile for the tunnel. The Tunnel page then stays read only.

**Upgrading an install that ran cloudflared inside the sovrel container.** The public hostname's
service used to be `http://127.0.0.1:8080`, which was the API process in that same container.
After this change the connector is a different container, so that address is its own loopback
and the tunnel will not reach Sovrel. In the Cloudflare dashboard, set the public hostname's
service to `http://sovrel:8080`, keep `CLOUDFLARE_TUNNEL_TOKEN` in `.env`, and run
`docker compose up -d`. The sovrel service no longer receives the token. A tunnel created on
Admin → Tunnel before this change still has the old origin at Cloudflare; open Admin → Tunnel,
save the hostname again (that rewrites the origin), copy the new connector token into
`CLOUDFLARE_TUNNEL_TOKEN`, and recreate the containers.

An install that still has the old `<project>_sovrel` network on `172.31.250.0/24` fails
that `docker compose up` with `Pool overlaps with other one on this address space`.
The new edge network uses the same subnet, and Docker will not create it while the old
network remains. Run `docker compose down`, then `docker network rm <project>_sovrel`,
then `docker compose up -d`. This compose file sets the project name to `sovrel`, so
the network is `sovrel_sovrel` unless the project name was overridden.

Outside Docker, run `cloudflared` yourself, as a user that cannot read `VAULT_MASTER_KEYS` or
the database password, and point it at `http://127.0.0.1:8080`. Do not put
`CLOUDFLARE_TUNNEL_TOKEN` in the same `.env` the API loads.

### Option B: Caddy (automatic certificates)

```
auth.example.com {
    reverse_proxy 127.0.0.1:8080
}
```

Caddy sends `X-Forwarded-For` and `X-Forwarded-Proto` for you. Keep `TRUSTED_PROXIES=127.0.0.1/32`.

### Option C: nginx

```nginx
server {
    listen 443 ssl http2;
    server_name auth.example.com;
    # ssl_certificate / ssl_certificate_key from certbot

    location / {
        proxy_pass http://127.0.0.1:8080;
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
    }
}
```

**Whichever you choose:** `PUBLIC_URL` must be the exact address pilots type, and the EVE
application's callback must be `PUBLIC_URL/sso/callback`. After the switch, open
**Admin → System Health**. It should report `Detected protocol: https` and no warnings.

## 8. Run it as a service

### Linux (systemd)

```bash
sudo useradd --system --home /opt/sovrel --shell /usr/sbin/nologin sovrel
sudo mkdir -p /opt/sovrel
sudo cp target/release/core-api /opt/sovrel/
sudo cp .env /opt/sovrel/.env
sudo chown -R sovrel:sovrel /opt/sovrel && sudo chmod 600 /opt/sovrel/.env
```

`/etc/systemd/system/sovrel.service`:

```ini
[Unit]
Description=Sovrel
After=network-online.target postgresql.service docker.service
Wants=network-online.target

[Service]
User=sovrel
WorkingDirectory=/opt/sovrel
ExecStart=/opt/sovrel/core-api
Restart=on-failure
RestartSec=5
NoNewPrivileges=true
ProtectSystem=strict
ProtectHome=true
PrivateTmp=true

[Install]
WantedBy=multi-user.target
```

```bash
sudo systemctl daemon-reload
sudo systemctl enable --now sovrel
journalctl -u sovrel -f        # live logs
```

### Windows

Use a service wrapper such as NSSM (<https://nssm.cc>):

```powershell
nssm install Sovrel C:\Sovrel\core-api.exe
nssm set Sovrel AppDirectory C:\Sovrel
nssm set Sovrel AppStdout C:\Sovrel\logs\sovrel.log
nssm set Sovrel AppStderr C:\Sovrel\logs\sovrel.log
nssm start Sovrel
```

Put `.env` in `C:\Sovrel` and limit its permissions to administrators and the service account.

## 9. Final checks

- [ ] `https://auth.example.com` loads, and **Sign in with EVE Online** works from a phone on mobile data (outside your network).
- [ ] **Admin → System Health** shows Status `ok`, Database `connected`, an SDE release, protocol `https`, and no warnings.
- [ ] Linking an alt works: **Characters & Tokens → + Link Alt Character**.
- [ ] `VAULT_MASTER_KEYS` and the EVE secret are in your password manager.
- [ ] Database backups are scheduled ([Operations → Backups](Operations.md#backups)).
- [ ] The service restarts after a reboot.

Done. Pilots can now sign in at your public address.
