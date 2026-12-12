<!-- Übersetzung von Installation.md (Entwurf, noch nicht von Muttersprachlern geprüft). Bei Änderungen an Installation.md bitte hier nachziehen. -->

# Installation

Sovrel läuft mit Docker Compose: Die `docker-compose.yml` des Repositorys startet Sovrel,
PostgreSQL 18 und einen täglichen Backup-Dienst, und optional Caddy oder einen
Cloudflare-Tunnel-Connector für HTTPS. Das ist der einzige unterstützte Weg, es zu installieren.
Plane beim ersten Mal etwa eine Stunde ein, und prüfe vorher die
[Voraussetzungen](Requirements.md).

1. [Eine EVE-Anwendung registrieren](#1-register-an-eve-application)
2. [Sovrel holen und das Image prüfen](#2-get-sovrel-and-check-the-image)
3. [Die Einstellungen ausfüllen](#3-fill-in-the-settings)
4. [Erster Start](#4-first-start)
5. [Anmelden und dich zum Superadmin machen](#5-sign-in-and-make-yourself-superadmin)
6. [Hinter HTTPS stellen](#6-put-it-behind-https)
7. [Abschließende Prüfungen](#7-final-checks)

## 1. Eine EVE-Anwendung registrieren

1. Geh auf <https://developers.eveonline.com>, melde dich an, öffne **Applications** und wähle **Create new application**.
2. **Connection type:** *Authentication & API Access*.
3. **Permissions (scopes):** Füge jeden Scope hinzu, den Sovrel anfragen könnte. Die Anmeldung
   fragt Identität und Corporation-Rollen an; die anderen Kategorien teilen Piloten später, und
   EVE lehnt jede Anfrage ab, die die Anwendung nicht erlaubt. Kategorien, die du unter
   **Admin → Organisation → What Sovrel asks pilots for** ausschaltest, werden nie angefragt.
   Die volle Liste (diese Seite zeigt die genaue Auswahl, die gerade genutzt wird):

    ```text
    publicData esi-characters.read_corporation_roles.v1 esi-skills.read_skills.v1 esi-skills.read_skillqueue.v1 esi-clones.read_clones.v1 esi-clones.read_implants.v1 esi-universe.read_structures.v1 esi-location.read_location.v1 esi-location.read_ship_type.v1 esi-location.read_online.v1 esi-characters.read_contacts.v1 esi-characters.read_standings.v1 esi-killmails.read_killmails.v1 esi-corporations.read_contacts.v1 esi-alliances.read_contacts.v1 esi-wallet.read_character_wallet.v1 esi-assets.read_assets.v1 esi-contracts.read_character_contracts.v1 esi-search.search_structures.v1 esi-mail.read_mail.v1 esi-markets.read_character_orders.v1 esi-characters.read_notifications.v1 esi-fleets.read_fleet.v1 esi-fittings.read_fittings.v1 esi-fittings.write_fittings.v1
    ```

    Füge außerdem `esi-wallet.read_corporation_wallets.v1` hinzu, wenn Leiter Wallets von
    Corporations verbinden werden (Verwaltung → Corp-Wallets), und
    `esi-corporations.read_structures.v1`, wenn sie Strukturen verbinden werden
    (Operationen → Strukturen). Nur diese Verbindungs-Anmeldungen fragen sie an.

    Du kannst später weitere hinzufügen; Piloten bekommen neue Scopes bei ihrer nächsten
    Anmeldung.

4. **Callback URL:** deine öffentliche Adresse, gefolgt von `/sso/callback`. Sie muss genau zu
   `PUBLIC_URL` passen, mit `https://` und ohne abschließenden Schrägstrich:
    - Produktion: `https://auth.example.com/sso/callback`
    - Lokaler Test: `http://localhost:8080/sso/callback`
5. Speichere. Kopiere die **Client ID** und den **Secret Key**.

Der **Secret Key** ist ein **Geheimnis**. Bewahre ihn in einem Passwortmanager auf. Wenn er
bekannt wird, erzeuge ihn auf derselben Seite neu und aktualisiere `EVE_CLIENT_SECRET`.

## 2. Sovrel holen und das Image prüfen

Klone das Repository und checke das Release aus, das du betreiben willst, damit die
Compose-Datei zum Image passt:

```bash
git clone https://github.com/Thrainkrilleve/Sovrel.git
cd Sovrel
git checkout v0.5.0
```

Release-Tags sind geschützt und können nicht verschoben oder gelöscht werden. Die
[Release-Seite](https://github.com/Thrainkrilleve/Sovrel/releases) listet sie auf.

Sovrel läuft aus dem signierten Release-Image: Compose lädt es, und auf deinem Server wird nichts
gebaut außer dem kleinen Image des Connectors `cloudflared` (aus
`docker/cloudflared/Dockerfile`). Jedes Release veröffentlicht das Image unter
`ghcr.io/thrainkrilleve/sovrel` für `linux/amd64` und `linux/arm64`, getaggt mit der Version
(zum Beispiel `v0.5.0`). Der Release-Workflow signiert es mit
[cosign](https://docs.sigstore.dev/) über die OIDC-Identität von GitHub, es gibt also keinen
Schlüssel zum Herunterladen: Die Signatur beweist, dass das Image vom Release-Workflow dieses
Repositorys aus einem `v*`-Tag gebaut wurde. Prüfe es, bevor du es ausführst:

```bash
cosign verify ghcr.io/thrainkrilleve/sovrel:v0.5.0 \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \
  --certificate-identity-regexp '^https://github.com/Thrainkrilleve/Sovrel/\.github/workflows/release\.yml@refs/tags/v'
```

Ein gutes Ergebnis listet die Signatur auf und sagt, dass die Claims bestätigt wurden. Jeder
Fehler bedeutet, dass das Image nicht vom Release-Workflow gebaut wurde: Führ es nicht aus. Die
Ausgabe enthält den `docker-manifest-digest` des Images (`sha256:…`), den auch die Release Notes
zeigen. Jedes Image trägt außerdem eine SBOM und eine Build-Provenance-Attestation
(`docker buildx imagetools inspect <image> --format '{{ json .Provenance }}'`).

Pinne diesen Digest in `.env` (nächster Schritt), damit das Image, das du geprüft hast, auch das
ist, das du ausführst, selbst wenn ein Tag je neu gepusht würde:

```ini
SOVREL_IMAGE=ghcr.io/thrainkrilleve/sovrel@sha256:<digest from cosign verify>
```

Ohne `SOVREL_IMAGE` führt Compose das Release-Tag aus, das in `docker-compose.yml` steht.

**v0.4.0 und älter:** Deren `docker-compose.yml` baut das Image auf dem Server und kennt kein
`SOVREL_IMAGE`. Um dort das signierte Image auszuführen, leg daneben eine
`docker-compose.override.yml` an (Compose liest sie automatisch; für `!reset` braucht sie
Compose 2.24 oder neuer):

```yaml
services:
  sovrel:
    build: !reset null
    image: ghcr.io/thrainkrilleve/sovrel@sha256:<digest from cosign verify>
```

## 3. Die Einstellungen ausfüllen

Kopiere die Vorlage:

```bash
cp .env.example .env
```

Erzeuge den Vault-Schlüssel, der das ESI-Token jedes Piloten verschlüsselt:

```bash
python3 -c "import secrets;print('1:'+secrets.token_hex(32))"
```

Unter Windows ohne Python nimm PowerShell (kryptografisch sicher):

```powershell
$b = New-Object byte[] 32; [Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($b); '1:' + -join ($b | % { $_.ToString('x2') })
```

Setze in `.env` mindestens:

| Einstellung | Wert |
|---|---|
| `POSTGRES_PASSWORD` | Ein langes zufälliges Passwort, nur Buchstaben und Ziffern. Der Besitzer des Schemas. |
| `POSTGRES_APP_PASSWORD` | Ein anderes langes zufälliges Passwort, nur Buchstaben und Ziffern. Die Rolle, unter der Sovrel läuft. |
| `VAULT_MASTER_KEYS` | `1:` gefolgt von den 64 Hex-Zeichen, die du gerade erzeugt hast. **Sichere ihn.** |
| `EVE_CLIENT_ID`, `EVE_CLIENT_SECRET` | Aus Schritt 1 |
| `PUBLIC_URL` | Die Adresse, die Piloten nutzen, zum Beispiel `https://auth.example.com` (`http://localhost:8080` für lokale Tests) |
| `SOVREL_IMAGE` | Empfohlen: `ghcr.io/thrainkrilleve/sovrel@sha256:…`, der Digest, den du in Schritt 2 geprüft hast |

Compose startet nicht, solange einer der ersten sechs leer ist, und nennt den fehlenden.

`docker-compose.yml` baut `DATABASE_URL` und `DATABASE_MIGRATE_URL` aus den beiden Passwörtern
und setzt `BIND_ADDR`, `TRUSTED_PROXIES` und `CF_HEADER_PEERS` selbst. Jede Einstellung wird
unter [Konfiguration](Configuration.md) erklärt.

**Sichere `VAULT_MASTER_KEYS` jetzt,** an einem anderen Ort als dem Server (einem
Passwortmanager). Wenn du ihn verlierst, ist jedes gespeicherte Token unlesbar und jeder Pilot
muss sich neu anmelden. Die ganze Datei `.env` ist **geheim**: Beschränke sie auf das Konto, das
Docker ausführt (`chmod 600 .env` unter Linux).

## 4. Erster Start

```bash
docker compose up -d
docker compose logs -f sovrel
```

Compose lädt die Images. Sovrel wartet dann, bis PostgreSQL gesund meldet, und legt seine
Tabellen an. Ein gesunder erster Start schreibt der Reihe nach ins Log:

```text
EVE SSO configured client_id=…
PostgreSQL connected and migrations verified
Sovrel core-api listening bind=0.0.0.0:8080 public_url=https://auth.example.com
New CCP SDE release detected; importing …
SDE import committed release=… types=… systems=…
```

Der Import der statischen Daten dauert 10–60 Sekunden. Bis er fertig ist, erscheinen Items und
Systeme als Zahlen. Sovrel ist jetzt unter `http://localhost:8080` erreichbar, nur auf diesem
Rechner.

Wenn es stattdessen mit einem Fehler anhält, schlag ihn in der
[Fehlerbehebung](Troubleshooting.md#server-wont-start) nach.

## 5. Anmelden und dich zum Superadmin machen

1. Öffne `PUBLIC_URL` in einem Browser. EVE schickt dich zurück zu `PUBLIC_URL/sso/callback`,
   das funktioniert also, sobald diese Adresse Sovrel erreicht: auf einer Testinstallation mit
   `http://localhost:8080`, oder nach [Schritt 6](#6-put-it-behind-https). Um den
   Cloudflare-Tunnel vorher aus Sovrel heraus anzulegen (Schritt 6, Option A), melde dich
   stattdessen auf dem Server mit dem [lokalen Admin-Konto](Operations.md#local-admin-account)
   an.
2. Wähle **Sign in with EVE Online** und melde dich mit deinem Main an.
3. Neue Konten starten als **Guest** ohne Admin-Rechte. Befördere dein eigenes Konto einmal über
   die Datenbank (ersetze `Your Main Name`):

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

Die Ausgabe sollte `INSERT 0 1` lauten. Lade die Seite neu, und der Bereich **Admin** erscheint
im Menü. Tu das nur für Leute, die volle Kontrolle haben sollen. Ein Superadmin umgeht jede
Berechtigungsprüfung. Der Abgleich mit `is_main` bedeutet, dass ein umbenannter Twink nicht
reicht. Öffne dann **Sicherheit** und füge einen Passkey oder Sicherheitsschlüssel hinzu: Wer
über das Web jemand anderem Superadmin gibt, wird danach gefragt
([Admin-MFA](Operations.md#admin-mfa-passkeys-and-authenticator-app)).

## 6. Hinter HTTPS stellen

Sovrel spricht einfaches HTTP, und Compose veröffentlicht es nur auf `127.0.0.1`. Etwas davor
muss HTTPS bereitstellen. Wähle **eines** davon.

### Option A: Cloudflare Tunnel (keine offenen Ports)

`cloudflared` läuft als eigener Compose-Dienst, nur mit dem Connector-Token: kein
Vault-Schlüssel, kein Datenbankpasswort und kein Weg zu PostgreSQL. Sovrel kann den Tunnel,
seinen öffentlichen Hostnamen und den DNS-Eintrag für dich anlegen. Du brauchst eine Domain bei
Cloudflare.

1. Erstelle unter <https://dash.cloudflare.com/profile/api-tokens> ein Cloudflare-API-Token
   (**Create Token → Create Custom Token**) mit diesen drei Berechtigungen, und beschränke
   **Zone Resources** auf die Domain, die Sovrel nutzen wird:
    - Account › **Cloudflare Tunnel** › Edit
    - Zone › **DNS** › Edit
    - Zone › **Zone** › Read
2. Setze in `.env` die Adresse, die Piloten nutzen werden, und führe dann `docker compose up -d`
   aus:

    ```ini
    PUBLIC_URL=https://auth.example.com
    TRUST_CLOUDFLARE_IPS=true
    ```

    Compose vertraut der Adresse des Connectors bereits; `TRUSTED_PROXIES` setzt du nicht.

3. Öffne auf dem Server `http://localhost:8080`, melde dich als Superadmin an (oder mit dem
   [lokalen Admin-Konto](Operations.md#local-admin-account) unter `/admin-login`) und öffne
   **Admin → Tunnel**.
   Gib den Hostnamen ein (`auth.example.com`), füge das API-Token ein und wähle dann
   **Create the tunnel**. Wenn dieser Name schon einen DNS-Eintrag hat, hält Sovrel an und sagt
   es; wähle **Replace the record** nur, wenn der alte Eintrag wegkann (zum Beispiel, weil er
   auf einen älteren Tunnel zeigte).
4. Die Seite zeigt das Connector-Token **einmal** und speichert es nicht. Trag es in
   `CLOUDFLARE_TUNNEL_TOKEN` in `.env` ein und führe `docker compose up -d` aus. Der Dienst des
   öffentlichen Hostnamens ist `http://sovrel:8080`. Öffne `https://auth.example.com` und melde
   dich ab jetzt dort an.

Sovrel speichert das Cloudflare-API-Token mit dem Vault-Schlüssel verschlüsselt, sodass du es
nicht noch einmal brauchst, wenn du später den Hostnamen änderst oder den Tunnel entfernst; füge
dort ein neues ein, um es zu ersetzen. Es zieht mit auf den neuen Schlüssel um, wenn du den
Vault-Schlüssel wechselst. Sovrel startet oder stoppt `cloudflared` nicht. **Remove** löscht den
Tunnel und seinen DNS-Eintrag bei Cloudflare. Stoppe den Connector mit
`docker compose stop cloudflared`, wenn Cloudflare sagt, dass noch eine Verbindung besteht.

Solange `PUBLIC_URL` auf den Tunnel zeigt, funktioniert `http://localhost:8080` für Admins auf
dem Server selbst weiter, du kannst dich also nicht aussperren, wenn der Tunnel ausfällt.

**Schon einen Tunnel?** Setze `CLOUDFLARE_TUNNEL_TOKEN` auf sein Connector-Token: die lange
Zeichenkette `eyJ...` aus dem Installationsbefehl im Dashboard, nicht die Tunnel-ID. Setze den
Dienst des öffentlichen Hostnamens im Cloudflare-Dashboard auf `http://sovrel:8080`. Für den
Tunnel gibt es kein Compose-Profil; ein leeres Token lässt den Connector untätig. Admin → Tunnel
bleibt dann schreibgeschützt.

**Upgrade einer Installation, die cloudflared im Container sovrel ausgeführt hat.** Der Dienst
des öffentlichen Hostnamens war früher `http://127.0.0.1:8080`, also der API-Prozess im selben
Container. Der Connector ist jetzt ein anderer Container, also ist diese Adresse sein eigenes
Loopback, und der Tunnel erreicht Sovrel nicht. Setze im Cloudflare-Dashboard den Dienst des
öffentlichen Hostnamens auf `http://sovrel:8080`, behalte `CLOUDFLARE_TUNNEL_TOKEN` in `.env`
und führe `docker compose up -d` aus. Ein Tunnel, der vor dieser Änderung unter Admin → Tunnel
angelegt wurde, hat bei Cloudflare noch den alten Ursprung; öffne Admin → Tunnel, speichere den
Hostnamen noch einmal (das schreibt den Ursprung neu), kopiere das neue Connector-Token in
`CLOUDFLARE_TUNNEL_TOKEN` und erstelle die Container neu.

Dieses `docker compose up` scheitert mit `Pool overlaps with other one on this address space`,
solange das alte Netzwerk `<project>_sovrel` auf `172.31.250.0/24` noch existiert, weil das neue
Edge-Netzwerk dasselbe Subnetz nutzt. Führe `docker compose down` aus, dann
`docker network rm <project>_sovrel`, dann `docker compose up -d`. Diese Compose-Datei setzt den
Projektnamen auf `sovrel`, also heißt das Netzwerk `sovrel_sovrel`, sofern der Projektname nicht
überschrieben wurde.

### Option B: Caddy (eingebaut, automatische Zertifikate)

Die Compose-Datei hat ein Profil `caddy`, das ein Zertifikat für deine Domain holt und an Sovrel
weiterleitet. Lass das DNS der Domain auf diesen Server zeigen und öffne die Ports 80 und 443
dorthin, dann in `.env`:

```ini
PUBLIC_URL=https://auth.example.com
SOVREL_DOMAIN=auth.example.com
```

```bash
docker compose --profile caddy up -d
```

Compose vertraut der Adresse von Caddy bereits; `TRUSTED_PROXIES` setzt du nicht. Nutze
`--profile caddy` bei jedem späteren `docker compose up` weiter, oder setze
`COMPOSE_PROFILES=caddy` in `.env`.

### Option C: ein Reverse Proxy, den du schon betreibst

Ein Proxy auf demselben Server (nginx, dein eigenes Caddy, Traefik) kann an
`http://127.0.0.1:8080` weiterleiten (`SOVREL_PORT` in `.env` ändert den Port). Er muss
`X-Forwarded-For` und `X-Forwarded-Proto` senden, zum Beispiel in nginx:

```nginx
location / {
    proxy_pass http://127.0.0.1:8080;
    proxy_set_header Host $host;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    proxy_set_header X-Forwarded-Proto $scheme;
}
```

Verbindungen zum veröffentlichten Port erreichen Sovrel vom Gateway des Docker-Netzwerks, dem
Compose standardmäßig nicht vertraut, also ignoriert Sovrel diese Header, bis du es einträgst.
Melde dich an und öffne **Admin → Systemzustand**: Dort steht diese Adresse als „Connecting
peer“. Trag sie in `.env` ein und führe `docker compose up -d` aus:

```ini
TRUSTED_PROXIES_EXTRA=<connecting peer>
```

Option B erspart dir diesen Schritt.

**Egal, was du wählst:** `PUBLIC_URL` muss genau die Adresse sein, die Piloten eintippen, und
der Callback der EVE-Anwendung muss `PUBLIC_URL/sso/callback` sein. Öffne nach dem Umstellen
**Admin → Systemzustand**. Es sollte `Detected protocol: https` und keine Warnungen melden.

## 7. Abschließende Prüfungen

- [ ] `https://auth.example.com` lädt, und **Sign in with EVE Online** funktioniert von einem Handy über mobile Daten (außerhalb deines Netzwerks).
- [ ] **Admin → Systemzustand** zeigt Status `ok`, Database `connected`, ein SDE-Release, Protokoll `https` und keine Warnungen.
- [ ] Einen Twink verknüpfen funktioniert: **Charaktere & Tokens → + Link Alt Character**.
- [ ] `VAULT_MASTER_KEYS` und das EVE-Secret liegen in deinem Passwortmanager.
- [ ] Der Dienst `backup` hat sein erstes Backup geschrieben, und der Backup-Ordner wird vom Server weg kopiert ([Betrieb → Backups](Operations.md#backups)).
- [ ] Sovrel kommt nach einem Neustart wieder hoch. Jeder Dienst hat `restart: unless-stopped`, also muss nur Docker selbst beim Booten starten (in Docker Desktop schalte das Starten bei der Anmeldung ein).

Fertig. Piloten können sich jetzt unter deiner öffentlichen Adresse anmelden.
