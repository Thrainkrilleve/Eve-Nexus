<!-- Übersetzung von Configuration.md (Entwurf, noch nicht von Muttersprachlern geprüft). Bei Änderungen an Configuration.md bitte hier nachziehen. -->

# Konfiguration

Sovrel liest seine Einstellungen aus Umgebungsvariablen. Mit Docker Compose trägst du sie in die
Datei `.env` neben `docker-compose.yml` ein und führst nach jeder Änderung
`docker compose up -d` aus. Compose erstellt die Container neu, deren Einstellungen sich geändert
haben; `docker compose restart` übernimmt eine geänderte `.env` nicht.

## Wie Compose Einstellungen weitergibt

Der Container `sovrel` liest `.env` nicht selbst. Compose liest sie und gibt die Einstellungen
weiter, die in `docker-compose.yml` unter `sovrel: environment:` stehen. Also:

- **Aus `.env`:** `VAULT_MASTER_KEYS`, `EVE_CLIENT_ID`, `EVE_CLIENT_SECRET`, `PUBLIC_URL`,
  `SOURCE_URL`, `TRUST_CLOUDFLARE_IPS`, `HSTS_INCLUDE_SUBDOMAINS`, `CONSENT_POLICY_VERSION`,
  `AFFILIATION_INTERVAL_MINUTES`, die fünf Einstellungen `DISCORD_*`, die vier Grenzen
  `OIDC_*_PER_MINUTE`, `TELEMETRY_URL`, `UPDATE_CHECK` und `RUST_LOG`.
- **Von der Compose-Datei gebaut oder festgelegt:** `DATABASE_URL` und `DATABASE_MIGRATE_URL`
  (aus `POSTGRES_APP_PASSWORD` und `POSTGRES_PASSWORD`), `BIND_ADDR`, `TRUSTED_PROXIES` (plus
  `TRUSTED_PROXIES_EXTRA`), `CF_HEADER_PEERS`, `TUNNEL_ORIGIN` und `TUNNEL_CONNECTOR` (gesetzt,
  wenn `CLOUDFLARE_TUNNEL_TOKEN` gesetzt ist). Werte dafür in `.env` werden ignoriert.

Der Rest von `.env` konfiguriert Compose und die anderen Dienste: `SOVREL_IMAGE`, die
Datenbankpasswörter, `SOVREL_DOMAIN` für Caddy, `CLOUDFLARE_TUNNEL_TOKEN` für den Connector,
`SOVREL_PORT` und die Einstellungen `BACKUP_*`.

## Referenz

| Variable | Erforderlich | Standard | Was sie tut |
|---|---|---|---|
| `DATABASE_URL` | **ja** | von Compose gesetzt | PostgreSQL-Verbindungszeichenkette für die API-Rolle. Compose setzt sie auf `postgres://sovrel_app:<POSTGRES_APP_PASSWORD>@postgres:5432/sovrel`. Dieser Rolle gehören die Tabellen nicht. **Geheim** (enthält das Passwort). |
| `DATABASE_MIGRATE_URL` | **ja** | von Compose gesetzt | Verbindungszeichenkette für den Besitzer des Schemas. Migrationen laufen beim Start als diese Rolle; `DATABASE_URL` wird erst danach genutzt. Compose setzt sie auf `postgres://sovrel_owner:<POSTGRES_PASSWORD>@postgres:5432/sovrel`. Ohne sie startet Sovrel nicht (nur eine Entwicklungsdatenbank darf eine einzige Rolle nutzen, siehe [Entwicklung](Development.md#running-locally)). **Geheim.** |
| `VAULT_MASTER_KEYS` | **ja** | — | Schlüssel für gespeicherte ESI-Tokens, `1:<64 hex chars>`. Mehrere Schlüssel werden durch Kommas getrennt: `1:<hex>,2:<hex>`. Die höchste Version verschlüsselt; alle aufgeführten Versionen können entschlüsseln. Leitet auch den Schlüssel für Anmelde-Cookies ab. **Geheim. Sichere ihn.** |
| `EVE_CLIENT_ID` | **ja** | leer | Client ID deiner EVE-Anwendung. Die Anmeldung scheitert, solange sie leer ist (der Systemzustand warnt). |
| `EVE_CLIENT_SECRET` | **ja** | — | Secret Key deiner EVE-Anwendung. Ohne ihn startet Sovrel nicht. **Geheim.** |
| `PUBLIC_URL` | **ja** | — | Die genaue Adresse, die Piloten nutzen (`http://localhost:8080` für lokale Tests), ohne abschließenden Schrägstrich. Bestimmt den SSO-Callback (`PUBLIC_URL/sso/callback`), den OIDC-Issuer, sichere Cookies (an, wenn sie mit `https://` beginnt) und die Cross-Site-Prüfung bei Abmeldung und Zustimmung. |
| `SOURCE_URL` | nein | `https://github.com/Thrainkrilleve/Sovrel` | Repository, das in der Weboberfläche verlinkt ist, damit Nutzer dieser Installation an ihren Quellcode kommen (AGPL Abschnitt 13). Muss eine `http`- oder `https`-URL ohne Benutzername oder Passwort sein. Ein anderer Wert wird ignoriert. |
| `BIND_ADDR` | nein | von Compose gesetzt | Adresse und Port, auf denen Sovrel in seinem Container lauscht. Compose setzt `0.0.0.0:8080` und veröffentlicht den Port nur auf `127.0.0.1` (siehe `SOVREL_PORT`). |
| `TRUSTED_PROXIES` | nein | von Compose gesetzt | Durch Kommas getrennte IP-Bereiche (CIDR), die `X-Forwarded-For` / `X-Forwarded-Proto` setzen dürfen. Compose vertraut Loopback, dem eingebauten Caddy (`172.31.250.10`) und dem Connector `cloudflared` (`172.31.250.11`), plus `TRUSTED_PROXIES_EXTRA`. Einträge dürfen einzelne Adressen sein (`10.0.0.5` heißt `10.0.0.5/32`). |
| `TRUSTED_PROXIES_EXTRA` | nein | leer | Docker Compose: durch Kommas getrennte Adressen oder Bereiche, die zu `TRUSTED_PROXIES` hinzukommen, für einen eigenen Proxy. Siehe [Installation, Option C](Installation.md#option-c-a-reverse-proxy-you-already-run). |
| `TRUST_CLOUDFLARE_IPS` | nein | `false` | `true`, wenn der Verkehr über Cloudflare kommt. Sovrel vertraut dann `CF-Connecting-IP` für die echte Client-IP und hält die veröffentlichten Bereiche von Cloudflare täglich aktuell. |
| `CF_HEADER_PEERS` | nein | von Compose gesetzt | Gegenstellen außer Loopback und den eigenen Bereichen von Cloudflare, die `CF-Connecting-IP` setzen dürfen. Compose setzt die Adresse des Connectors `cloudflared`. Caddy ist ein vertrauenswürdiger Proxy, steht aber absichtlich nicht drin, damit er die Client-Adresse nicht über diesen Header wählen kann. Wird nur mit `TRUST_CLOUDFLARE_IPS=true` genutzt. |
| `HSTS_INCLUDE_SUBDOMAINS` | nein | `false` | `true` fügt dem HSTS-Header, den Sovrel über HTTPS sendet, `includeSubDomains` hinzu. Setze es nur, wenn jeder Name unter der übergeordneten Domain HTTPS nutzt. |
| `CLOUDFLARE_TUNNEL_TOKEN` | nein | nicht gesetzt | Connector-Token für den Tunnel: die lange Zeichenkette `eyJ...` aus Admin → Tunnel oder aus dem Installationsbefehl im Cloudflare-Dashboard, nicht die Tunnel-ID. Compose gibt es nur an den Dienst `cloudflared` weiter, einen eigenen Container; Sovrel selbst bekommt es nie. Der Dienst des öffentlichen Hostnamens muss `http://sovrel:8080` sein. Leer lässt den Connector untätig. Solange es gesetzt ist, ist Admin → Tunnel schreibgeschützt. **Geheim.** |
| `CONSENT_POLICY_VERSION` | nein | `4` | Versionsbezeichnung des Zustimmungstexts, dem Piloten zustimmen, bevor sie Zugriff auf Mails, Wallet, Assets oder Verträge geben. Der Standardtext umfasst Hintergrundprüfungen und den HR-Snapshot. Erhöhe sie, wenn du diesen Text änderst; Piloten bestätigen dann erneut. |
| `DISCORD_CLIENT_ID` | für Discord | nicht gesetzt | Application ID deiner Discord-App (Developer Portal → General Information). Der Discord-Abgleich ist nur an, wenn alle vier Einstellungen `DISCORD_*` unten gesetzt sind. |
| `DISCORD_CLIENT_SECRET` | für Discord | nicht gesetzt | OAuth2-Client-Secret dieser App. **Geheim.** |
| `DISCORD_BOT_TOKEN` | für Discord | nicht gesetzt | Das Bot-Token der App (Bot → Reset Token). **Geheim.** |
| `DISCORD_GUILD_ID` | für Discord | nicht gesetzt | ID deines Discord-Servers (Entwicklermodus an, Rechtsklick auf den Server → Server-ID kopieren). |
| `DISCORD_SET_NICKNAMES` | nein | `true` | `false` hindert Sovrel daran, die Server-Nicknames der Mitglieder auf den Namen ihres Mains zu setzen. |
| `AFFILIATION_INTERVAL_MINUTES` | nein | `60` | Wie oft Corporation und Allianz jedes Charakters neu geprüft werden, 60 bis 1440. CCP cacht diese Daten eine Stunde lang, niedrigere Werte würden also nicht helfen. Ein Pilot, der die Corporation verlässt, verliert den Zugriff innerhalb dieses Intervalls plus bis zu einer Stunde (der Systemzustand zeigt den schlimmsten Fall). Erhöhe es nur für sehr große Installationen. |
| `OIDC_AUTHORIZE_PER_MINUTE` | nein | `30` | Wie viele Anfragen an `/oauth/authorize` eine Client-IP pro Minute stellen darf. Getrennt vom Limit für die EVE-Anmeldung. 1 bis 10000. |
| `OIDC_TOKEN_PER_MINUTE` | nein | `120` | Wie viele Anfragen an `/oauth/token` und `/oauth/revoke` eine Client-ID von einer IP pro Minute stellen darf. 1 bis 10000. |
| `OIDC_TOKEN_IP_PER_MINUTE` | nein | `60` | Wie viele dieser Anfragen eine IP pro Minute stellen darf, egal welche Client-ID sie schickt. Verhindert, dass ein Aufrufer IDs durchwechselt, um bei jedem Versuch einen Passwort-Hash zu erzwingen. 1 bis 10000. |
| `OIDC_JWKS_PER_MINUTE` | nein | `60` | Wie viele Anfragen an `/oauth/jwks` eine Client-IP pro Minute stellen darf. 1 bis 10000. |
| `TELEMETRY_URL` | nein | der Empfänger des Projekts | Wohin der optionale tägliche Nutzungsbericht geht. `off` schaltet ihn für diese Installation ab, egal was der Schalter im Systemzustand sagt. Jeder andere Wert muss eine `https://`-URL ohne Benutzername oder Passwort sein, sonst startet Sovrel nicht. Nichts wird gesendet, bis ein Superadmin den Bericht einschaltet. Siehe [Telemetrie](Telemetry.md). |
| `UPDATE_CHECK` | nein | `on` | Einmal am Tag fragt Sovrel GitHub nach dem neuesten Sovrel-Release, und der Systemzustand sagt, wenn ein neueres da ist. Nichts über diese Installation wird gesendet. `off` schaltet es ab. Siehe [Telemetrie → Update-Prüfung](Telemetry.md#update-check). |
| `BACKUP_DIR` | nein | `./backups` | Docker Compose: der Ordner, in den der Dienst `backup` die täglichen Datenbank-Backups schreibt. Kopiere ihn vom Server weg. Siehe [Betrieb → Backups](Operations.md#backups). |
| `BACKUP_HOUR` | nein | `3` | Docker Compose: die Stunde (UTC, 0 bis 23) des täglichen Backups. |
| `BACKUP_KEEP_DAYS` | nein | `14` | Docker Compose: Backups, die älter als so viele Tage sind, werden gelöscht; die drei neuesten bleiben immer. |
| `RUST_LOG` | nein | `core_api=info,esi_engine=info,tower_http=info,sqlx=warn` | Detailgrad des Logs. Siehe [Betrieb → Logs](Operations.md#logs). |
| `SOVREL_IMAGE` | empfohlen | das Release-Tag in `docker-compose.yml` | Docker Compose: das Sovrel-Image, das ausgeführt wird. Setze es auf `ghcr.io/thrainkrilleve/sovrel@sha256:…`, den Digest, den du mit cosign geprüft hast ([Installation, Schritt 2](Installation.md#2-get-sovrel-and-check-the-image)). |
| `POSTGRES_PASSWORD` | **ja** | — | Docker Compose: Passwort des Schema-Besitzers (`sovrel_owner`) des mitgelieferten PostgreSQL. Nur Buchstaben und Ziffern. Wirkt nur, wenn das Datenbank-Volume zum ersten Mal angelegt wird. **Geheim.** |
| `POSTGRES_APP_PASSWORD` | **ja** | — | Docker Compose: Passwort der Rolle, unter der Sovrel läuft (`sovrel_app`). Nur Buchstaben und Ziffern. Wirkt nur, wenn das Datenbank-Volume zum ersten Mal angelegt wird. **Geheim.** |
| `SOVREL_PORT` | nein | `8080` | Docker Compose: der Port auf `127.0.0.1`, unter dem Sovrel auf diesem Rechner veröffentlicht wird. |
| `SOVREL_DOMAIN` | mit Caddy | `localhost` | Docker Compose, `--profile caddy`: die Domain, für die Caddy ein Zertifikat holt. Ihr DNS muss auf diesen Server zeigen. |

## Übliche Setups

Diese kommen in `.env`, zusätzlich zu den Einstellungen, die jede Installation braucht
([Installation, Schritt 3](Installation.md#3-fill-in-the-settings)).

**Lokaler Test auf deinem eigenen PC**

```ini
PUBLIC_URL=http://localhost:8080
```

Öffne immer `http://localhost:8080`, nicht `http://127.0.0.1:8080`. Browser behandeln das als
verschiedene Sites, die Anmeldung geht also kaputt, wenn du sie mischst.

**Eingebautes Caddy** (`docker compose --profile caddy up -d`)

```ini
PUBLIC_URL=https://auth.example.com
SOVREL_DOMAIN=auth.example.com
TRUST_CLOUDFLARE_IPS=false
```

**Cloudflare Tunnel** (der Dienst `cloudflared`)

```ini
PUBLIC_URL=https://auth.example.com
TRUST_CLOUDFLARE_IPS=true
CLOUDFLARE_TUNNEL_TOKEN=<connector token>
```

Compose vertraut Caddy und dem Connector bereits, keiner von beiden braucht also
`TRUSTED_PROXIES`.

**Ein Reverse Proxy, den du schon betreibst:** setze `PUBLIC_URL` und die Adresse des Proxys in
`TRUSTED_PROXIES_EXTRA`, wie unter
[Installation, Option C](Installation.md#option-c-a-reverse-proxy-you-already-run).

## Discord

1. Erstelle im [Discord Developer Portal](https://discord.com/developers/applications) eine
   Anwendung. Füge unter **OAuth2 → Redirects** `PUBLIC_URL/discord/callback` hinzu
   (zum Beispiel `https://auth.example.com/discord/callback`).
2. Setze unter **Bot** das Token zurück und kopiere es. Privilegierte Intents sind nicht nötig.
3. Trag die vier Einstellungen `DISCORD_*` in `.env` ein und führe `docker compose up -d` aus.
4. Öffne **Admin → Zugriffskontrolle**. Wenn der Bot noch nicht auf deinem Server ist, hat das
   Banner dort einen Link **Invite the bot** mit den richtigen Berechtigungen (Rollen verwalten,
   Nicknames verwalten, Einladung erstellen).
5. In Discord unter **Servereinstellungen → Rollen**: Zieh die Rolle des Bots **über** jede
   Rolle, die Sovrel vergeben soll. Rollen darüber erscheinen in Sovrel als „(above the bot's
   role)“ und können nicht gewählt werden.
6. Wähle in der Zugriffskontrolle eine Discord-Rolle für einen State oder eine Gruppe. Piloten
   verknüpfen ihr Konto unter **Verbundene Dienste**.

Sovrel fügt nur die Rollen hinzu oder entfernt sie, die du einem State oder einer Gruppe
zugeordnet hast; andere Rollen der Mitglieder bleiben unberührt. Ein Bot kann nie den Nickname
des Server-Besitzers ändern, der Besitzer sieht also „Nickname not set“; das ist harmlos.

## Mit Sovrel anmelden (OIDC)

Dafür gibt es keine zusätzliche Einstellung. Der Issuer, den andere Apps nutzen, ist
`PUBLIC_URL`. Signaturschlüssel erzeugt Sovrel selbst und versiegelt sie mit
`VAULT_MASTER_KEYS`; geht dieser Schlüssel verloren, kann Sovrel keine ID-Tokens mehr signieren,
bis du den Signaturschlüssel unter **Admin → OIDC-Clients** wechselst (wofür der gerade laufende
Vault-Schlüssel nötig ist).

Registriere jede App unter **Admin → OIDC-Clients**. Die Schritte und ein Beispiel-Client stehen
unter [Betrieb → OIDC-Clients](Operations.md#oidc-clients-sign-in-with-sovrel).

## Deine Einstellungen prüfen

Melde dich als Superadmin an und öffne **Admin → Systemzustand**. Dort stehen die öffentliche
URL, der Callback, den Sovrel erwartet, das importierte Release der statischen Daten und wie
Sovrel deine Verbindung sieht: Client-IP, Protokoll und ob dein Proxy vertrauenswürdig ist. Es
warnt auch vor häufigen Fehlern. Jede Warnung wird unter
[Fehlerbehebung → Warnungen im Systemzustand](Troubleshooting.md#system-health-warnings)
erklärt.

Das Server-Log gibt nie Geheimnisse aus. Beim Start schreibt es die EVE-Client-ID ins Log, nie
das Secret.
