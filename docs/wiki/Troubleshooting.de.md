<!-- Übersetzung von Troubleshooting.md (Entwurf, noch nicht von Muttersprachlern geprüft). Bei Änderungen an Troubleshooting.md bitte hier nachziehen. -->

# Fehlerbehebung

Such dein Symptom und folge dann der Lösung. Fehlermeldungen stehen genau so da, wie Sovrel oder
CCP sie zeigen, du kannst also auf dieser Seite danach suchen (Strg+F). Kommst du nicht weiter?
Siehe [Hilfe bekommen](Getting-Help.md).

**Zuerst, immer:** Prüfe das Server-Log (`docker compose logs --since 15m sovrel`) auf Zeilen mit
`WARN`/`ERROR` und öffne **Admin → Systemzustand**, wenn du dich anmelden kannst.

- [Der Server startet nicht](#server-wont-start)
- [Probleme bei der Anmeldung](#sign-in-problems)
- [Angemeldet, aber …](#signed-in-but)
- [Namen und Daten](#names-and-data)
- [Warnungen im Systemzustand](#system-health-warnings)

---

## Der Server startet nicht

`docker compose ps` zeigt, dass `sovrel` neu startet, und die letzte Zeile von
`docker compose logs sovrel` beginnt mit `Error:`.

### `required variable POSTGRES_PASSWORD is missing a value: Set POSTGRES_PASSWORD in .env …`
Compose hat angehalten, bevor irgendetwas startete: Eine Einstellung, die jede Installation
braucht, ist in `.env` leer oder falsch geschrieben. Die Meldung nennt sie. Führe
`docker compose` aus dem Ordner aus, in dem `.env` und `docker-compose.yml` liegen. Dasselbe gilt
für `POSTGRES_APP_PASSWORD`, `VAULT_MASTER_KEYS`, `EVE_CLIENT_ID`, `EVE_CLIENT_SECRET` und
`PUBLIC_URL`.

### `VAULT_MASTER_KEYS is missing or malformed`
Der Wert muss `<version>:<64 hex characters>` sein, zum Beispiel `1:3fa9…` (insgesamt 66 Zeichen
für einen Schlüssel). Häufige Ursachen: `1:` fehlt, ein mitkopiertes Leerzeichen oder
Anführungszeichen, ein zu kurzer Schlüssel oder dieselbe Versionsnummer zweimal. Erzeuge einen
neuen Schlüssel ([Installation, Schritt 3](Installation.md#3-fill-in-the-settings)), außer
Piloten haben schon Tokens gespeichert: Dann stell den ursprünglichen Schlüssel aus deinem Backup
wieder her.

### `error communicating with database` / `Connection refused` / `password authentication failed`
- Läuft PostgreSQL und ist es gesund? `docker compose ps postgres`, dann
  `docker compose logs postgres`.
- `POSTGRES_PASSWORD` und `POSTGRES_APP_PASSWORD` dürfen nur Buchstaben und Ziffern enthalten:
  Compose setzt sie in die Verbindungs-URLs ein.
- Hast du nach dem ersten Start ein Passwort in `.env` geändert? PostgreSQL behält die
  Passwörter, mit denen es angelegt wurde; die Werte in `.env` wirken nur bei einem neuen
  Datenbank-Volume. Trag die alten Passwörter wieder ein, oder ändere sie auch in der Datenbank
  (`docker compose exec postgres psql -U sovrel_owner -d sovrel -c "ALTER ROLE sovrel_app PASSWORD '…'"`).

### `migration … was previously applied but has been modified`
Eine Migration im Image unterscheidet sich von der Kopie, die schon angewendet wurde. Die
signierten Release-Images ändern nie eine angewendete Migration, das heißt also: Das Image ist
kein Release-Image (prüfe `SOVREL_IMAGE`), oder die Datenbank wurde von einem veränderten Build
migriert. Geh zurück zum signierten Image des Releases, das du vorher betrieben hast. „Repariere“
das nie, indem du die Tabelle `_sqlx_migrations` bearbeitest.

### `Bind for 127.0.0.1:8080 failed: port is already allocated`
Etwas anderes auf diesem Rechner nutzt Port 8080, oft eine zweite Kopie von Sovrel. Stoppe es,
oder setze `SOVREL_PORT` in `.env` auf einen freien Port (und lass deinen Proxy dorthin zeigen).
Mit Caddy müssen auch die Ports 80 und 443 frei sein.

### `jsonwebtoken has no crypto backend`
Das Image wurde mit veränderten Abhängigkeiten gebaut. Nutze das signierte Release-Image.

### Die Seite sagt nur „Sovrel Core API is running. Build web/dist…“
Das Image wurde ohne die Weboberfläche gebaut, was bei den Release-Images nie der Fall ist. Nutze
das signierte Release-Image (prüfe `SOVREL_IMAGE`).

---

## Probleme bei der Anmeldung

### Die Seite von CCP sagt, der Redirect/Callback sei ungültig
Der auf developers.eveonline.com registrierte Callback muss **genau** `PUBLIC_URL` +
`/sso/callback` sein: dasselbe `http`/`https`, derselbe Host, derselbe Port, kein abschließender
Schrägstrich. Der Systemzustand zeigt den Callback, den Sovrel nutzt.

### `EVE SSO rejected the sign-in`
CCP hat den Login-Code abgelehnt. Meist ist `EVE_CLIENT_ID` oder `EVE_CLIENT_SECRET` falsch, oder
das Secret wurde auf der Seite von CCP neu erzeugt, ohne `.env` zu aktualisieren. Kopiere beide
noch einmal, führe `docker compose up -d` aus und versuch es erneut.

### `Client credentials should only be provided once`
In aktuellen Versionen behoben. [Aktualisiere](Operations.md#upgrading).

### `EVE SSO token was issued to a different application`
`EVE_CLIENT_ID` passt nicht zu der Anwendung, die den Login ausgestellt hat. Prüfe, ob es eine
zweite EVE-Anwendung mit ähnlichem Namen gibt.

### `Sign-in session expired; please try again`
Der Browser kam ohne das kurzlebige Anmelde-Cookie von CCP zurück, oder mit einem, das Sovrel
nicht mehr lesen kann. Ursachen, die häufigsten zuerst:
- Du hast auf `http://127.0.0.1:8080` angefangen, aber `PUBLIC_URL` ist `http://localhost:8080`
  (oder umgekehrt), also hat CCP dich zu einer anderen Site zurückgeschickt. Nutze immer genau
  die Adresse aus `PUBLIC_URL`.
- Zwischen dem Klick auf Anmelden und der Rückkehr von CCP sind mehr als 10 Minuten vergangen.
- `VAULT_MASTER_KEYS` hat sich geändert, oder Sovrel wurde mitten in der Anmeldung mit einem
  anderen Schlüssel neu gestartet.
- Der Browser blockiert Cookies für die Site.

### `Sign-in session invalid; please try again`
Das Anmelde-Cookie war lesbar, aber beschädigt. Selten. Lösch die Cookies der Site und versuch es
noch einmal.

### `SSO state mismatch (CSRF check failed)`
Zwei Anmeldungen wurden in verschiedenen Tabs begonnen, oder ein Link wurde wiederverwendet.
Schließ die zusätzlichen Tabs und fang auf der Sovrel-Seite neu an.

### Die Seite zeigt `?sso_error=cancelled`
Der Pilot hat auf der Seite von CCP abgebrochen, oder der Login von CCP hatte ein Problem. Versuch
es noch einmal. Passiert es wieder, prüfe <https://status.eveonline.com>.

### `Could not reach EVE SSO`
Der Server erreicht `login.eveonline.com` nicht. Prüfe ausgehendes HTTPS, DNS und
Firewall-Regeln ([Voraussetzungen → Netzwerk](Requirements.md#network)).

### `Character is already linked to another account`
Dieser Charakter gehört zu einem anderen Sovrel-Konto. Das ist Absicht: Ein Charakter kann nicht
zweimal beansprucht werden. Die Meldung erscheint nur beim *Verknüpfen* (der Button
**+ Link Alt Character**); ein einfaches **Sign in** mit diesem Charakter wechselt stattdessen zu
seinem eigenen Konto. Der Pilot sollte sich mit dem ursprünglichen Konto dieses Charakters
anmelden und von dort verknüpfen. Hat der Besitzer wirklich gewechselt (ein Charakterverkauf),
muss ein Admin ihn in der Datenbank verschieben oder entfernen.

### `You were signed out during alt linking; please sign in and try again`
Die Session endete, während ein Twink verknüpft wurde (Abmeldung in einem anderen Tab, oder sie
ist abgelaufen). Melde dich mit dem Main an und verknüpfe den Twink noch einmal.

### `Sign-in from this address only accepts publicData`
Jemand hat einen alten Anmeldelink geöffnet, der direkt Mails, Wallet, Assets oder Verträge
anfragt. Melde dich mit dem Button auf der Startseite von Sovrel an (oder
**Link Alt Character**): Er zeigt, was geteilt wird, und hält zuerst die Zustimmung des Piloten
fest.

### Die Anmeldeseite von EVE sagt, der Scope sei ungültig
Die EVE-Anwendung erlaubt einen Scope nicht, den Sovrel anfragt. Öffne **Admin → Organisation →
What Sovrel asks pilots for**, wähle **Show the … scopes your EVE application must allow** und
füge jeden davon der Anwendung auf developers.eveonline.com hinzu (oder nimm das Häkchen bei den
Kategorien weg, die du nicht willst).

### `What Sovrel asks for has changed; please review it again and continue`
`CONSENT_POLICY_VERSION` hat sich geändert, während der Hinweisbildschirm offen war. Schließ ihn
und melde dich neu an.

---

## Angemeldet, aber …

### Ich lande direkt nach dem Login wieder auf der Anmeldeseite
Das Session-Cookie wird nicht behalten:
- `PUBLIC_URL` beginnt mit `https://`, aber du surfst über einfaches `http://`. Sichere Cookies
  werden über HTTP verworfen. Surfe über HTTPS, oder korrigiere `PUBLIC_URL` für lokale Tests.
- Ein Proxy entfernt den Header `Set-Cookie` oder liefert einen anderen Hostnamen als
  `PUBLIC_URL` aus.

### `Cross-origin request rejected` beim Abmelden oder bei der Zustimmung
Die Adresse im Browser passt nicht zu `PUBLIC_URL` (anderes Schema, anderer Host oder Port).
Häufige Fälle: der Dev-Server auf Port 5173, oder der Server wird über die IP aufgerufen. Nutze
die Adresse aus `PUBLIC_URL`, oder setze für den Vite-Dev-Server
`PUBLIC_URL=http://localhost:5173`.

### `The consent policy has changed; please review the current version and try again`
Ein Admin hat `CONSENT_POLICY_VERSION` erhöht, während der Zustimmungsbildschirm offen war. Lade
die Seite neu und stimme noch einmal zu.

### Ich sehe das Admin-Menü nicht
Das Konto ist kein Superadmin und hat keine Admin-Berechtigungen. Siehe
[Installation, Schritt 5](Installation.md#5-sign-in-and-make-yourself-superadmin).

### `Missing required permission`
Die Seite oder API braucht eine Berechtigung, die das Konto nicht hat. Für normale Piloten
erwartet.

---

## Namen und Daten

### Items, Systeme oder Regionen erscheinen als Zahlen (`#30000142`)
Die statischen Daten von CCP wurden nicht importiert. Der Systemzustand zeigt „not imported
yet“. Prüfe das Log:
- `SDE import committed` heißt, es hat geklappt; lade die Seite neu.
- `SDE sync failed; will retry at the next interval` heißt, der Server erreicht
  `sde.evetech.net` nicht, oder die Datenbank hat den Import abgelehnt. Der Fehlertext sagt,
  was davon. Es wird alle 6 Stunden erneut versucht, oder beim nächsten Neustart.

### Corporation oder Allianz erscheint als Zahl oder als „syncing…“
- **Zahl:** ESI war beim Laden der Seite nicht erreichbar. Es wird beim nächsten Laden der Seite
  erneut versucht.
- **„syncing…“:** Die Abfrage der Corporation ist bei der Anmeldung gescheitert, und der
  Retry-Worker läuft noch nicht ([bekannte Einschränkung](Operations.md#background-behaviour)).
  Sich mit diesem Charakter neu anzumelden behebt es.

### Spielerstrukturen (Citadels, Fortizars …) haben keine Namen
Strukturnamen brauchen `esi-universe.read_structures.v1` für diesen Charakter, und der Charakter
muss andocken dürfen. Melde dich mit dem Charakter neu an und erteile den Scope, wenn die Seite
danach fragt. Eine Struktur, an der der Charakter nicht andocken darf, wird als Name des
Sonnensystems plus „structure“ angezeigt. NPC-Stationen werden ohne diese Berechtigung aus ESI
benannt.

### `ESI /universe/names failed; showing raw IDs` im Log
ESI war kurz ausgefallen oder hat gedrosselt. Seiten zeigen dann IDs und versuchen es später
erneut. Hält es an, prüfe <https://status.eveonline.com> und den ausgehenden Zugriff auf
`esi.evetech.net`.

---

## Warnungen im Systemzustand

### „PUBLIC_URL uses HTTPS but no trusted proxy reported X-Forwarded-Proto: https…“
Sovrel kann nicht bestätigen, dass die Verbindung HTTPS ist. Entweder sendet der Proxy
`X-Forwarded-Proto` nicht (füge in nginx `proxy_set_header X-Forwarded-Proto $scheme;` hinzu),
oder die IP des Proxys steht nicht in `TRUSTED_PROXIES`. Vergleiche „Connecting peer“ auf der
Seite Systemzustand mit `TRUSTED_PROXIES`. Compose vertraut nur seinem eigenen Caddy und
`cloudflared`; ein eigener Proxy gehört in `TRUSTED_PROXIES_EXTRA`
([Installation, Option C](Installation.md#option-c-a-reverse-proxy-you-already-run)).

### „Cloudflare traffic detected (CF-Ray present) while TRUST_CLOUDFLARE_IPS=false…“
Der Verkehr kommt über Cloudflare, aber Sovrel speichert die IP von Cloudflare statt der des
Piloten. Setze `TRUST_CLOUDFLARE_IPS=true` in `.env` und führe `docker compose up -d` aus.

### „X-Forwarded-For was sent by an untrusted peer and ignored…“
Etwas vor Sovrel sendet Weiterleitungs-Header, aber seine Adresse steht nicht in
`TRUSTED_PROXIES`. Ist es dein Proxy, füge seine IP (angezeigt als „Connecting peer“) hinzu, wie
unter [Installation, Option C](Installation.md#option-c-a-reverse-proxy-you-already-run). Hast du
keinen Proxy, versucht jemand, seine IP zu fälschen, und Sovrel hat das zu Recht ignoriert.

### „EVE_CLIENT_ID is not set; EVE SSO login will fail.“
Füge `EVE_CLIENT_ID` zu `.env` hinzu und führe `docker compose up -d` aus.

### „The EVE static data (SDE) has not been imported yet…“
Siehe [Items, Systeme oder Regionen erscheinen als Zahlen](#items-systems-or-regions-show-as-numbers-30000142).
