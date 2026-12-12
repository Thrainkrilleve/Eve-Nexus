<!-- Übersetzung von Operations.md (Entwurf, noch nicht von Muttersprachlern geprüft). Bei Änderungen an Operations.md bitte hier nachziehen. -->

# Betrieb

Der laufende Betrieb: Upgrades, Backups, Schlüssel, Logs und Zustand.

## Upgrades

Vor jedem Upgrade:

1. Lies die Release Notes auf der [Release-Seite](https://github.com/Thrainkrilleve/Sovrel/releases)
   auf neue Einstellungen.
2. Mach ein Datenbank-Backup: `docker compose exec backup backup.sh now`.

Dann checke das neue Release aus, damit die Compose-Datei zum Image passt:

```bash
cd Sovrel
git fetch --tags
git checkout v0.5.0          # the release you're moving to
```

Prüfe das neue Tag mit `cosign verify` wie in
[Installation, Schritt 2](Installation.md#2-get-sovrel-and-check-the-image), trage den neuen Digest in
`SOVREL_IMAGE` in der `.env` ein und dann:

```bash
docker compose pull
docker compose up -d
```

Häng bei beiden `--profile caddy` an, wenn du das eingebaute Caddy nutzt. `docker compose up -d` baut
außerdem das kleine `cloudflared`-Image neu, wenn sich seine Version ändert.

Datenbankänderungen werden beim Start der neuen Version automatisch angewendet („migrations verified“ in
`docker compose logs sovrel`).

Für ein Rollback spielst du das vor dem Upgrade gemachte Backup zurück und gehst zum vorherigen Release
zurück (sein Tag und sein Digest in `SOVREL_IMAGE`). Neuere Datenbankänderungen werden nicht automatisch
rückgängig gemacht, ein Backup ist also der einzige Weg zurück.

Das Release, das `cloudflared` in einem eigenen Container betreibt, verwendet `172.31.250.0/24` für das
Edge-Netz. Eine Installation, die noch das alte Netz `<project>_sovrel` auf diesem Subnetz hat, scheitert bei
`docker compose up` mit `Pool overlaps with other one on this address space`. Führe
`docker compose down` aus, dann `docker network rm <project>_sovrel`, dann `docker compose up -d`.
Mit dem Projektnamen aus dieser Compose-Datei heißt das Netz `sovrel_sovrel`. Der Dienst des öffentlichen
Hostnamens muss `http://sovrel:8080` sein; siehe
[Installation, Option A](Installation.md#option-a-cloudflare-tunnel-no-open-ports).

> **Bearbeite niemals Dateien in `migrations/`.** Sovrel vergleicht jede Datei Byte für Byte mit dem, was
> bereits angewendet wurde. Das Release-Image bringt seine eigene Kopie mit, das betrifft also nur ein Image,
> das aus einem veränderten Checkout gebaut wurde. Siehe
> [Fehlerbehebung → migration was modified](Troubleshooting.md#migration--was-previously-applied-but-has-been-modified).

### PostgreSQL upgraden

Kleinere PostgreSQL-Releases (18.7 auf 18.8) kommen mit Sovrel-Releases und brauchen nichts von dir. Eine
neue Hauptversion (17 auf 18) kann die Daten der alten nicht lesen. Das Release, das auf eine neue wechselt,
sagt das deshalb in seinen Notes, und die Datenbank muss mit `scripts/upgrade-postgres.sh` umgezogen werden,
bevor der Stack startet. Das Skript exportiert die Datenbank mit der alten Hauptversion, legt die alten Daten
im selben Volume beiseite, spielt sie in die neue Hauptversion ein, prüft, dass jede Tabelle gleich viele
Zeilen hat, startet Sovrel und macht ein erstes Backup. Es läuft unter Linux und unter Windows aus einer
WSL-Shell (Docker Desktop nutzt ohnehin WSL 2).

1. Checke das neue Release aus und setze sein `SOVREL_IMAGE` wie oben. **Führe
   `docker compose up` noch nicht aus.**
2. Schau dir an, was das Skript tun wird. Es ändert nichts:

    ```bash
    scripts/upgrade-postgres.sh check
    ```

3. Führe es aus. Sovrel ist während des ganzen Laufs nicht erreichbar, bei den meisten Allianzen ein bis zwei
   Minuten. Es braucht freien Speicher in doppelter Größe der Datenbank und startet ohne ihn gar nicht erst:

    ```bash
    scripts/upgrade-postgres.sh run
    ```

    Schlägt etwas fehl, bevor Sovrel läuft und gesund ist, legt das Skript die alten Daten zurück und
    sagt das. Checke dein vorheriges Release aus und führe `docker compose up -d` aus, um wie bisher weiterzumachen.

4. Starte den Rest des Stacks: `docker compose up -d` (häng `--profile caddy` an, wenn du es nutzt).

Stell den Befehlen `sudo` voran, wenn dein Benutzer `docker` nicht ohne ausführen darf.

Hast du das neue Release gestartet, bevor du das Skript ausgeführt hast, startet der `postgres`-Container
immer wieder neu mit `Error: in 18+, these Docker images are configured to store database data in
a format which is compatible with "pg_ctlcluster"`. Das ist das Image, das sich weigert, auf alten Daten zu
starten, und es geht nichts verloren. Führe das Skript aus.

**Zurückrollen.** Die alten Daten bleiben im Volume, bis du sie löschst. Um zurückzugehen:

```bash
scripts/upgrade-postgres.sh rollback --yes
git checkout v0.4.0             # the release you came from, and its SOVREL_IMAGE
docker compose up -d
```

Ein Rollback verliert alles, was seit dem Upgrade geschrieben wurde. Das Skript speichert diese Datenbank
vorher als Dump im Backup-Ordner (`sovrel-pg18-before-rollback-….dump`), aber der Dump einer neueren
Hauptversion lässt sich nicht einfach so in die ältere laden.

**Platz freigeben.** Wenn Sovrel eine Weile gut auf der neuen Hauptversion gelaufen ist, lösch die alten
Daten mit `scripts/upgrade-postgres.sh forget-old --yes`. Danach geht es nur noch über die Wiederherstellung
eines Dumps zurück.

## Backups

Zwei Dinge müssen gesichert werden, und zwar **getrennt**:

| Was | Wie oft | Wo |
|---|---|---|
| Die PostgreSQL-Datenbank | Täglich, plus vor Upgrades | Nicht auf dem Server |
| `VAULT_MASTER_KEYS` (und der Rest der `.env`) | Einmal, dann bei jeder Änderung | Passwort-Manager |

Ein Datenbank-Backup ohne den Vault-Schlüssel kann gespeicherte Tokens nicht entschlüsseln. Wenn beides
getrennt liegt, ist ein gestohlenes Backup allein für einen Angreifer nutzlos. Ein Backup enthält trotzdem,
was Piloten teilen (Wallets, Kontakte, Mail-Header), also halte die Kopien privat.

**Automatische Backups (Docker Compose).** Der Dienst `backup` sichert die Datenbank jeden Tag um
03:00 UTC nach `./backups` auf dem Server, und einmal beim Start, wenn kein Backup jünger als einen Tag
ist. Jedes Backup wird durch Zurücklesen geprüft, bevor es zählt. Backups, die älter als 14 Tage sind,
werden nach einem erfolgreichen Lauf gelöscht, aber die neuesten drei bleiben immer, damit eine Serie von
Fehlschlägen nie die letzten guten Kopien entfernt. Ein fehlgeschlagenes Backup wird stündlich wiederholt.
Ordner, Uhrzeit und Tage änderst du mit `BACKUP_DIR`, `BACKUP_HOUR` und `BACKUP_KEEP_DAYS` in der `.env`.

- Die **IT-Seite** zeigt das letzte gute Backup und warnt, wenn der letzte Lauf fehlgeschlagen ist oder
  es seit 36 Stunden kein gutes Backup gab. Das Log des Dienstes hat die Details:
  `docker compose logs backup`.
- **Die Backups liegen auf demselben Server wie die Datenbank.** Kopiere den Ordner zusätzlich woanders
  hin, zum Beispiel mit einem nächtlichen `rsync` oder `rclone` nach 03:00. Die Dateien sind nur für root
  lesbar.
- **Vor einem Upgrade** mach eins von Hand: `docker compose exec backup backup.sh now`.

Bei einer bestehenden Installation startet `docker compose up -d` den neuen Dienst; das erste
Backup läuft innerhalb einer Minute.

**Von Hand sichern:**

```bash
docker compose exec -T postgres pg_dump -U sovrel_owner -Fc sovrel > sovrel-$(date +%F).dump
```

**Wiederherstellen** in eine leere Datenbank, mit gestopptem Sovrel (`docker compose stop sovrel`):

```bash
docker compose exec -T postgres pg_restore -U sovrel_owner -d sovrel --clean --if-exists < sovrel-2026-12-03.dump
```

Eins der automatischen Backups stellst du genauso wieder her:
`< backups/sovrel-2026-12-03T030000Z.dump` (als root, weil die Dateien root gehören).

Teste mindestens einmal eine Wiederherstellung, auf einer Ersatz-Datenbank.

## Den Vault-Schlüssel rotieren

Rotiere, wenn jemand geht, der den Schlüssel hatte, oder nach Plan.

1. Erzeuge einen neuen Schlüssel ([Installation, Schritt 3](Installation.md#3-fill-in-the-settings)).
2. **Füge** ihn mit einer höheren Version hinzu und behalte den alten: `VAULT_MASTER_KEYS=1:<old>,2:<new>`.
3. Führe `docker compose up -d` aus (Compose erstellt `sovrel` mit dem neuen Wert neu). Neue und erneuerte Tokens werden mit Schlüssel 2 verschlüsselt. Bestehende Tokens lassen sich weiter mit Schlüssel 1 entschlüsseln.
4. Lass Schlüssel 1 eingetragen, während die Tokens umziehen. Ein Token wird mit Schlüssel 2 neu
   verschlüsselt, sobald es erneuert wird, und der tägliche Erneuerungslauf erneuert jedes nutzbare Token,
   also ist nach ein bis zwei Tagen jedes nutzbare Token auf Schlüssel 2. Prüfe das mit
   `SELECT key_version, count(*) FROM esi_tokens WHERE status IN ('valid','missing_scopes') GROUP BY 1;`
   Zeigt das nur noch Version 2, kann Schlüssel 1 weg. Widerrufene Tokens bleiben eventuell auf Schlüssel 1;
   sie sind ohnehin unbrauchbar.

Außerdem:
- Sovrels OIDC-Signaturschlüssel ziehen beim Start von Sovrel auf den neuen Schlüssel um.
- Das gespeicherte Cloudflare-API-Token (Admin → Tunnel) zieht beim Start von Sovrel auf den neuen Schlüssel um.
  Das Connector-Token wird nie gespeichert, der Tunnel läuft also weiter.
- Wer beim Neustart gerade mitten in der Anmeldung ist, muss neu anfangen (sein Anmelde-Cookie
  war mit dem alten Schlüssel geschützt). Bestehende Sitzungen sind nicht betroffen.
- **Schlüssel komplett verloren?** Setze einen neuen Schlüssel `1:<new>`. Jedes gespeicherte Token wird
  unbrauchbar, Piloten müssen sich also anmelden und ihre Twinks neu verknüpfen. Ihre Konten und Charaktere bleiben erhalten.

## Das EVE-Secret rotieren

1. Öffne auf developers.eveonline.com deine Anwendung und erzeuge den Secret Key neu.
2. Aktualisiere `EVE_CLIENT_SECRET` in der `.env` und führe `docker compose up -d` aus. Anmeldungen, die
   vor dem Neustart begonnen wurden, können einmal fehlschlagen.

## Logs

Jeder Dienst schreibt seine Logs auf die Standardausgabe, und Docker bewahrt sie auf:

```bash
docker compose logs -f sovrel                    # Sovrel itself
docker compose logs --since 15m sovrel           # the last 15 minutes
docker compose logs backup                       # the daily backups
docker compose logs cloudflared                  # the tunnel connector
docker compose logs postgres                     # the database
```

| Stufe | Bedeutung |
|---|---|
| `INFO` | Normale Ereignisse: Start, Importe statischer Daten, Aktualisierung der Cloudflare-Bereiche |
| `WARN` | Etwas ist eingeschränkt, aber Sovrel lief weiter: ESI nicht erreichbar, ein Import wiederholt, eine Abfrage fehlgeschlagen |
| `ERROR` | Eine Anfrage ist wegen eines serverseitigen Problems fehlgeschlagen (meist die Datenbank) |

Mehr Details für eine Support-Anfrage:

```ini
RUST_LOG=core_api=debug,esi_engine=debug,tower_http=debug,sqlx=warn
```

Trag das in die `.env` ein und führe `docker compose up -d` aus. Stell es danach zurück; Debug-Logs sind groß. Logs enthalten nie Secrets oder Tokens, aber sie
enthalten Charakter-IDs und IP-Adressen. Kürze sie, wenn du Logs öffentlich postest
([Hilfe bekommen](Getting-Help.md#sharing-logs-safely)).

## Zustandsprüfungen

| Prüfung | Wer sie sieht | Wofür |
|---|---|---|
| `GET /api/v1/health` | Alle | Uptime-Monitore und Load Balancer. `200 {"status":"ok"}`, wenn die Datenbank erreichbar ist, sonst `503`. Verrät sonst nichts. |
| **Admin → IT** | Superadmins und `admin.system.view` | Datenbank, Release der statischen Daten, öffentliche URL und Callback, Proxy-/IP-Erkennung und Konfigurationswarnungen, Backups, Hintergrund-Jobs |

Richte einen Uptime-Monitor (UptimeRobot, Uptime Kuma, Healthchecks…) auf `https://auth.example.com/api/v1/health`.

### Die IT-Seite

**Admin → IT** zeigt, wie es der Installation geht. Sie liest nur; Wiederherstellungen,
Backup-Kopien und Updates laufen auf dem Server mit den Befehlen aus dieser Anleitung, nie über
eine Webseite. Ihr Abschnitt **Host commands** listet die gängigen, zum Kopieren bereit.

- **Background jobs:** für jede Warteschlange, wie viele Jobs warten, nach einem Fehler erneut
  versuchen, laufen und fehlgeschlagen sind. Ein Job, der fehlschlägt, versucht es erneut und
  wartet jedes Mal länger. Einer, dem die Versuche ausgehen, steht mit seinem letzten Fehler unter
  **Failed jobs** und wird nach einer Woche gelöscht.
- **Server:** das Datenbankschema (die neueste angewendete Migration), wann die statischen
  EVE-Daten zuletzt geprüft wurden, und der Wartungsmodus.

Einige Aktionen bleiben auf der Seite. Jede hat ihre eigene Berechtigung, du kannst also eine
vergeben, ohne die anderen; ein Superadmin hat alle. Jede Nutzung steht im Audit-Log.

| Aktion | Berechtigung | Was sie tut |
|---|---|---|
| **Retry** bei einem fehlgeschlagenen Job | `it.retry_job` | Gibt dem Job seine Versuche zurück und startet ihn sofort |
| **Check static data now** | `it.trigger_sde_import` | Sucht jetzt nach einem neuen SDE-Release statt bei der nächsten sechsstündlichen Prüfung, und importiert es |
| **Re-check Discord roles** | `it.trigger_discord_sync` | Stellt für jeden Piloten mit verknüpftem Discord eine Rollenprüfung in die Warteschlange. Nur sichtbar, wenn Discord eingerichtet ist |
| **Turn maintenance on / off** | `it.maintenance_mode` | Wartungsmodus wie unter Admin → Emergency, mit einer Rückfrage statt eines getippten Satzes |

Solange der Wartungsmodus an ist, bleiben die IT-Seite und ihr Wartungsschalter erreichbar, damit
du ihn wieder ausschalten kannst. Ihre anderen Aktionen warten, bis er aus ist.

## Hintergrundaufgaben

Was Sovrel von selbst tut, damit es dich in den Logs nicht überrascht:

| Aufgabe | Wann |
|---|---|
| CCPs statische Daten (SDE) importieren: Namen, Gruppen, Karte und die Skills, die jedes Item braucht | Beim Start, dann alle 6 Stunden, wenn CCP ein neues Release veröffentlicht hat; 15 Minuten nach einem fehlgeschlagenen Import |
| Abgelaufene Sitzungen löschen | Stündlich (Sitzungen halten 14 Tage) |
| Cloudflare-IP-Bereiche aktualisieren | Täglich, nur mit `TRUST_CLOUDFLARE_IPS=true` |
| Charakternamen, Corps, Allianzen nachschlagen | Wenn eine Seite sie braucht, 7 Tage zwischengespeichert |
| Corporation / Allianz jedes Charakters neu prüfen und States der Konten aktualisieren | Jeder Charakter alle `AFFILIATION_INTERVAL_MINUTES` (Standard 60; Durchlauf alle 5 Minuten, 1000 Charaktere pro ESI-Aufruf). CCP speichert diese Daten eine Stunde zwischen, ein Pilot, der die Corporation verlässt, verliert den Zugang also innerhalb des Intervalls plus bis zu einer Stunde, nicht sofort. Die IT-Seite zeigt den schlimmsten Fall. |
| ESI-Tokens erneuern | Jedes Token täglich, bis zu 100 pro Durchlauf, wodurch es auch auf den neuesten Vault-Schlüssel umzieht. Access-Tokens bleiben bis eine Minute vor Ablauf im Speicher, damit Jobs nicht bei jedem ESI-Aufruf ein Token erneuern. Ein Token, das CCP ablehnt, wird als **revoked** markiert; das eines übertragenen Charakters als **owner changed** (beides landet im Audit-Log). Der Pilot meldet sich mit dem Charakter erneut an, um das zu beheben. |
| Kontaktlisten für standingbasierte States lesen | Alle 30 Minuten pro Corp / Allianz, die in einer `standing_min`-Regel steht |
| Eine fehlgeschlagene Corporation-Abfrage aus der Anmeldung wiederholen | Innerhalb von Sekunden, mit Backoff |
| Den State jedes Piloten neu prüfen | Sekunden, nachdem ein Admin die Regeln oder die Priorität eines States ändert oder einen State löscht |
| Discord-Rollen und -Nicknames abgleichen | Sekunden, nachdem sich State oder Gruppen eines verknüpften Piloten ändern oder ein Admin eine Rollenzuordnung ändert; jedes verknüpfte Konto stündlich neu geprüft (nur mit eingerichtetem Discord) |
| Die Seitendaten jedes Charakters lesen (Skills, Standort, Wallet, Assets, Verträge, Mails, Kills, Kontakte, öffentlicher Werdegang) | Pro Bereich in eigenem Intervall: Standort alle 15 Minuten, Skills / Wallet / Verträge / Mails / Kills stündlich, Assets und Kontakte alle 6 Stunden, öffentlicher Werdegang täglich. Nur für Charaktere, deren Token diese Kategorie gewährt; bis zu 25 Charaktere pro Bereich pro Durchlauf (alle 5 Minuten). Bereiche, deren Kategorie abgeschaltet wurde oder deren Token verloren ging, werden beim nächsten Durchlauf gelöscht. |
| Verbundene Corporation-Wallets lesen (Salden der sieben Divisionen und ihr Journal) | Jede verbundene Corporation stündlich, bis zu 20 pro Durchlauf (alle 5 Minuten). Eine Corporation, deren Charakter sie verlassen, die Ingame-Rolle verloren oder seinen Login verloren hat, wird übersprungen, und der Grund steht auf der Seite Corp-Wallets. Journaleinträge werden 180 Tage aufbewahrt |
| Hintergrundprüfungen (siehe [Hintergrundprüfungen](#background-checks-reports-and-hr)) | Alle 30 Minuten über alle Konten, wobei nur seit dem letzten Lauf gespeicherte Zeilen gelesen werden; Admin → Hintergrundprüfungen → **Run now** startet sofort einen. Öffentliche Daten zu fremden Charakteren (Corporation, Werdegang) werden alle 5 Minuten in kleinen Paketen abgefragt. Die Blacklist-Tabelle der Allianz wird täglich gelesen (nach einem Fehler stündliche Wiederholung). Der Discord-Digest geht täglich oder wöchentlich raus, falls eingerichtet |
| CEOs, Allianz-Executors und Direktorrollen für den Organisationsbaum lesen | Jede Einheit stündlich (Durchlauf alle 5 Minuten); sofort eingereiht, nachdem ein Admin eine Allianz hinzufügt |
| Die Job-Warteschlange aufräumen | Jede Minute: Jobs freigeben, deren Worker abgestürzt ist; fehlgeschlagene Jobs nach 7 Tagen löschen |

All das läuft als Jobs in der Tabelle `background_jobs`. Ein Job, der immer wieder scheitert, hat am Ende
`failed_at` gesetzt und den Grund in `last_error`:

```sql
SELECT queue, attempts, failed_at, last_error FROM background_jobs ORDER BY id DESC LIMIT 20;
```

**Standingbasierte States brauchen einen Kontakte-Scope.** Die Kontaktliste einer Corporation wird mit
dem Token eines beliebigen Mitglieds gelesen, das `esi-corporations.read_contacts.v1` gewährt hat (für eine Allianz:
`esi-alliances.read_contacts.v1`). Schalte **Corp & alliance contacts** unter Admin →
Organisation ein oder lass ein Mitglied ihn gewähren. Bis dahin kann die Regel nicht greifen, und
`contact_sync_status.last_error` sagt, warum.

## Anmelde-Ratenbegrenzung

Jede Client-IP darf 30 Anfragen pro Minute an `/sso/*`, `/discord/*` und die OIDC-Endpunkte authorize,
token und revocation stellen (eine Anmeldung braucht zwei).
Weitere bekommen für den Rest der Minute `429 Too Many Requests`, und das Log sagt
„Sign-in rate limit hit“. Das ist immer aktiv, egal was vor Sovrel steht. Hinter einem Proxy
wirkt die Begrenzung nur pro Pilot, wenn `TRUSTED_PROXIES` stimmt: sonst scheinen alle Piloten
von der Adresse des Proxys zu kommen und teilen sich ein Kontingent.

## Einwilligung und Pilotendaten

- **Was die Anmeldung erfragt.** Die Anmeldung fragt EVE nur nach *Identity & corporation roles*,
  nach einem Bildschirm, der das erklärt. Jede andere Kategorie wird pro Charakter geteilt, aus dem
  Bereich, der sie braucht (oder aus Charaktere): ein kurzer Bildschirm dazu, was geteilt wird, dann
  EVEs Seite, auf der der Pilot genau diesen Charakter wählen muss (jeder andere wird ignoriert). Die Anfrage
  behält, was der Charakter bereits teilt.
- **Mehrere auf einmal.** Auf **Charaktere & Tokens** hakt ein Pilot jede gewünschte Kategorie für einen Charakter an
  und drückt dann **Share N with one EVE sign-in**: ein Bildschirm listet sie alle, und eine EVE-Anmeldung
  fragt alle an (`POST /sso/start` mit `grant=skills,wallet`). **Turn all on** macht dasselbe
  für alles, was die Organisation nicht abgeschaltet hat, und **Turn all off** schaltet jede
  Kategorie außer Identity ab. Eine Charakterseite mit mehreren nicht geteilten Bereichen bietet
  ebenfalls **Share all** an. Gewährt EVE nur einen Teil, bleibt der gewährte Teil erhalten, und die Seite
  sagt, was fehlt. **I agree** hält die Zustimmung fest (Scopes, Richtlinienversion,
  Zeit, IP in `scope_consents`). Eine HR-Bewerbung fragt alle Kategorien auf einmal an.
- **Stufen.** Unter Admin → Organisation → **What Sovrel asks pilots for** ist jede Kategorie
  **Off** (nie angefragt, Bereiche ausgeblendet), **Optional** (Standard: Piloten können sie teilen) oder
  **Requested** (Piloten werden zusätzlich erinnert). **Set every category to** Off, Optional oder
  Requested ändert alle auf einmal (zum Übernehmen speichern). Scopes werden nicht pro State gesetzt. Ein Pilot kann
  in einem Bereich **Not now** antworten; Leiter sehen „chose not to share“.
- **Erinnerungen für Requested-Kategorien.** Startseite und Charaktere zeigen eine Karte, die pro
  Charakter jede Requested-Kategorie auflistet, die er nicht teilt, mit **Share** (eine EVE-Anmeldung für alle)
  und **Not now**. Ein Charakter mit verlorenem Token erscheint nicht; er braucht zuerst eine Anmeldung.
  Die Karte verschwindet, sobald jede Kategorie geteilt oder abgelehnt ist. Einem Piloten, der ablehnt,
  wird nichts weggenommen: Es gibt keine Stufe „Required“.
- **Was Leiter sehen.** Mitglieder & Compliance hat eine Spalte pro Requested-Kategorie: *Granted*
  (jeder Charakter teilt sie), *No answer*, *Declined*, *Switched off* oder *No token*, wobei der Wert
  angezeigt wird, der am meisten Aufmerksamkeit braucht. Öffnet man einen Piloten, steht dort die Antwort jedes Charakters, mit dem
  Datum einer Ablehnung. Ein Filter **No answer** pro Kategorie findet, wer nicht geantwortet hat, und der CSV-Export
  hat dieselben Spalten.
- **Eine spätere Anmeldung behält, was geteilt wurde.** Funktioniert das gespeicherte Token eines Charakters noch und
  enthält mehr als die neue Anmeldung, behält Sovrel es (es fragt vorher bei EVE nach).
- **Nachträglich einschränken.** Auf **Charaktere & Tokens** hat jeder Charakter einen Schalter pro Kategorie
  (Identity & corporation roles ist immer an). Eine abzuschalten schreibt eine Zeile in `scope_restrictions`
  (Zeit, IP) und `consent.category_restricted` ins Audit-Log; Sovrel nutzt diese
  Scopes sofort nicht mehr und löscht die gespeicherten Zeilen. Befunde der Hintergrundprüfung, die bereits aus dieser
  Kategorie entstanden sind, bleiben als Nachweis erhalten, bis die Aufbewahrungsfrist sie entfernt (siehe unten). Leiter sehen
  die Daten selbst nicht mehr. Die Kategorie bleibt auch bei späteren Anmeldungen aus, obwohl
  EVEs eigene Freigabe den Scope noch auflistet (`esi_tokens.ccp_scopes`). Wieder Einschalten
  stellt sie sofort wieder her, wenn EVE sie noch gewährt; sonst meldet sich der Pilot noch einmal an.
  Leiter sehen die abgeschalteten Kategorien jedes Mitglieds in der Mitgliederliste ihrer Startseite.
  Eine Kategorie abzuschalten markiert das Token nicht als ungültig. Charaktere listet Anmelde-Scopes,
  die EVE nicht gewährt hat und die eine weitere Anmeldung brauchen. Piloten können
  Sovrel auf CCPs Seite für Drittanbieter-Anwendungen vollständig entfernen.
- **Was gespeichert wird.** Die Charakterseite speichert Zusammenfassungen, keine Kopien: Summen, Anzahlen und die
  letzten paar Einträge (bei Mail: die 5 neuesten Betreffe und Absender, nie Inhalte; bei Assets:
  Anzahlen und die 5 größten Orte; bei der Wallet: nur den Saldo), eine Zeile pro Charakter und
  Bereich in `character_snapshots`.
- **Aufbewahrung.** Ein Bereich wird gelöscht, sobald seine Kategorie abgeschaltet wird, und beim nächsten
  Durchlauf (innerhalb von 5 Minuten), nachdem das Token verloren ging oder der Scope verschwindet. Befunde, die bereits
  aus diesem Bereich entstanden sind, bleiben, bis die Aufbewahrungsfrist sie entfernt. Das Konto
  oder den Charakter zu löschen löscht alles davon. Ein Pilot, der geht, bleibt nur für Leiter der Einheiten
  lesbar, in denen sein Main jetzt ist, denn die Sichtbarkeit folgt dem Main; für Daten von Piloten, die
  gegangen sind, aber ihr Token behalten, gibt es noch keine Frist.
- **Löschanfragen.** Widerrufe vor dem SQL-Delete die ESI-Freigaben dieses Piloten
  (**Admin → Notfall** oder `POST /api/v1/admin/users/<account id>/revoke-esi` mit der
  Bestätigungsphrase). Das Delete vernichtet den Geheimtext, und CCP kann danach nicht mehr benachrichtigt werden.
  Einen Piloten zu bannen führt denselben Widerruf aus, bevor das lokale Token gelöscht wird. Ein Konto zu löschen
  entfernt seine Charaktere, Tokens, Sitzungen, Einwilligungsnachweise
  und Gruppenmitgliedschaften (`DELETE FROM accounts WHERE id = '<account id>';`). Das Audit-Log
  ist nur erweiterbar und wird nicht gelöscht: Die Verknüpfung seiner Einträge mit dem Konto wird entfernt,
  aber die Einträge behalten die IDs, um die es ging, und manche behalten einen Namen in ihren Details (zum Beispiel ein
  Charakter, der zu einer Gruppe hinzugefügt wurde). Das ist so gewollt: Audit-Einträge werden aufbewahrt und pseudonymisiert,
  nicht gelöscht, weil sie festhalten, wer worauf Zugriff hatte. Sag das dem Piloten.

## Organisation (Koalition, Allianzen, Corporations)

**Admin → Organisation** (braucht `admin.org.manage`) legt einmal die Form der Seite fest: eine
Koalition, eine Allianz oder eine Corporation. Eine Koalition bekommt dann Mitgliedsallianzen, die über den
exakten Namen hinzugefügt werden. Corporation-Seiten entstehen von selbst, sobald sich ein Pilot, dessen **Main** in
einer Mitgliedsallianz ist, anmeldet oder neu geprüft wird, und wandern mit, wenn die Corp die Allianz wechselt.

| Wer | Sieht | Leitet |
|---|---|---|
| Ein Pilot | Die Corporation seines Mains, deren Allianz und die Koalitions-Startseite | Nichts |
| CEO und Direktoren einer Corp | Wie oben | Ihre Corporation-Seite und deren Mitglieder |
| CEO und Direktoren der Executor-Corp | Wie oben | Ihre Allianz und jede Corp darin |
| Mitglieder der Leitungsgruppe einer Seite | Wie oben | Diese Seite und alles darunter |
| Superadmins | Alles | Alles |

Piloten sehen nie die Seiten einer anderen Allianz oder Corporation; der Server antwortet ihnen mit 404.
CEOs und Executors werden stündlich aus EVEs öffentlichen Daten gelesen (oder mit **Refresh from EVE**).
Direktoren werden nur bei Piloten erkannt, die
`esi-characters.read_corporation_roles.v1` gewährt haben; ein Direktor, dessen Rollen seit 26
Stunden nicht neu gelesen wurden, zählt nicht mehr. Jede Änderung auf der Seite wird ins Audit-Log geschrieben (`org.*`).

**Module.** Dieselbe Seite hat einen Ein/Aus-Schalter für Strukturen und Timer, Flotten und PAPs,
Doktrinen, SRP und Buyback. Aus blendet die Seiten des Moduls aus, und seine API antwortet mit 404; seine Daten bleiben
und kommen zurück, wenn du es wieder einschaltest. Jedes Modul ist anfangs an.

**What Sovrel asks pilots for.** Jede EVE-Scope-Kategorie ist **Automatic**, außer du wählst
eine Stufe von Hand. Automatic heißt *Requested*, solange ein eingeschaltetes Modul oder eine aktivierte App, die
die Kategorie ausleiht, sie braucht, und sonst *Optional*; die Seite sagt, was sie braucht. Eine Stufe,
die du von Hand wählst (Off, Optional oder Requested), bleibt, bis du sie wieder auf Automatic setzt.

### Kontoübersicht

Jedes Konto hat eine Übersicht (`/account/<account id>`). Links zu einem Charakter
(`/pilot/<character id>`, aus **Charaktere & Tokens**, Mitgliederlisten oder **Admin → Benutzer**) öffnen sie mit
diesem Charakter ausgewählt. Oben: der Main und Summen für das ganze Konto (Skill-
punkte, Wallets, geschätzter Asset-Wert, Schiffe). Darunter ein Charakterwechsler („All
characters“ oder einer) und diese Tabs:

| Tab | Zeigt |
|---|---|
| Overview | Alle Charaktere in einer Tabelle (SP, Wallet, Assets, Schiff, Standort, letzter Login) oder die Seite eines Charakters (unten) |
| Skills | Gesamte und nicht verteilte SP, einen SP-Verlauf (ein Punkt pro Tag), die Trainingswarteschlange und ein Diagramm, wo die SP stecken (trainiert oder noch in der Warteschlange), mit jeder Skill-Gruppe als aufklappbarem Balken. Wählt man einen Skill, sieht man, was er braucht, zu welchen Skills er führt und welche Schiffe ihn brauchen, markiert danach, ob dieser Pilot sie schon trainieren oder fliegen kann |
| Clones | Heimatstation, letzter Klonsprung, aktive Implantate, Sprungklone mit ihren Implantaten |
| Assets | Wert nach Ort; öffne einen Ort, dann jedes Schiff oder jeden Container darin. Suche nach Item, Name oder Gruppe; **Ships only** listet jedes Schiff |
| Wallet | Saldo und 30-Tage-Ein-/Ausgänge pro Charakter; eine **Breakdown** (Standard) der ISK-Ein- und -Ausgänge pro Tag und nach Eintragsart, für 7, 30 oder 90 Tage oder alles Gespeicherte, mit den größten Gegenparteien jeder Art; das Journal (Suche, Filter nach Eintragsart); Markttransaktionen; **Who ISK moved to and from**, wobei die eigenen Charaktere des Kontos markiert sind |
| Market | Offene Kauf- und Verkaufsaufträge (mit dem Wert der Verkaufsaufträge und dem, was im Kauf-Escrow liegt) und abgeschlossene Aufträge der letzten 90 Tage |
| Contracts | Ausgestellte oder erhaltene Verträge (EVE listet etwa die letzten 30 Tage): Art, Titel, wer an wen, Preis oder Belohnung, Status. Filter offen oder abgeschlossen, Suche nach Titel |
| Mail | Mail-Header (Absender, Betreff, Empfänger). Öffnet man eine Mail, wird ihr Text in dem Moment von EVE gelesen; der Text wird nie gespeichert. **Jede Mail, die ein Leiter oder Superadmin öffnet, wird ins Audit-Log geschrieben** (`account.mail_read`) |
| Notifications | Ingame-Benachrichtigungen (Strukturalarme, Kriegserklärungen, Corp-Bewerbungen und so weiter), gefiltert nach Art, mit den Details, die EVE schickt |
| Contacts | Die Kontaktliste mit Standings, Beobachtet- und Blockiert-Markierungen und NPC-Standings (Fraktionen, NPC-Corporations, Agenten) |
| Kills | Kills und Verluste mit Schiff, Opfer, System und geschätztem Wert (CCPs Durchschnittspreise), mit Summen |
| History | Werdegang jedes Charakters, Charakteralter und Sicherheitsstatus (öffentliche Daten, täglich gelesen) |

Listen zeigen 50 pro Seite. Asset-Werte nutzen CCPs durchschnittliche Marktpreise, täglich aktualisiert: eine
Schätzung, nicht das, was die Items beim Verkauf bringen würden. Blaupausenkopien zählen als null.

**Was gesammelt wird und wie lange es bleibt.** Der Charakterdurchlauf liest jede geteilte
Kategorie in ihrem eigenen Intervall und speichert:

- Skills, die Warteschlange, Sprungklone und Assets: bei jedem Lesen ersetzt (Assets alle 6 Stunden);
- das Wallet-Journal, Markttransaktionen und die täglichen SP-Punkte: ergänzt und nach
  **180 Tagen** gelöscht. EVE selbst liefert nur die letzten 30 Tage des Journals, der Verlauf wächst also
  ab dem Tag, an dem ein Pilot seine Wallet teilt.
- Mail-Header und Benachrichtigungen: ergänzt, nach **180 Tagen** gelöscht. Mail-Texte werden nie
  gespeichert;
- Verträge und Marktaufträge: bei jedem Lesen aktualisiert; abgeschlossene werden nach
  **180 Tagen** gelöscht;
- Kontakte und NPC-Standings: bei jedem Lesen ersetzt;
- Killmails: an welchen jeder Charakter beteiligt war (wird mit der Kategorie gelöscht), und die Killmails
  selbst, die öffentlich sind und aufbewahrt werden. Pro Charakter und Lauf werden bis zu 25 neue Killmails gelesen.

Schaltet ein Pilot eine Kategorie ab, werden ihre Zeilen sofort gelöscht. Geht ein Token verloren oder
gewährt es die Scopes nicht mehr, verschwinden sie beim nächsten Durchlauf (innerhalb von etwa 5 Minuten).

**Wer es sieht:** der Besitzer; Leiter der Einheit, zu der der Main des Besitzers gehört, oder einer Einheit darüber;
Superadmins. Alle anderen bekommen 404. Jeder Tab, den ein Leiter oder Superadmin öffnet, wird ins
Audit-Log als `account.viewed` geschrieben (mit dem Tab), höchstens einmal pro Tab alle 10 Minuten. Jede Mail,
die sie öffnen, wird jedes Mal getrennt als `account.mail_read` protokolliert:

```sql
SELECT created_at, actor_account_id, target_id, metadata->>'tab', metadata->>'as_leader_of'
FROM audit_logs WHERE action = 'account.viewed' ORDER BY id DESC LIMIT 20;
```

### Charakterseiten

Jeder Charakter hat außerdem eine Seite, die im Tab Overview der Kontoübersicht erscheint, wenn dieser
Charakter ausgewählt ist: Porträt, Corporation und Allianz, Alter, Sicherheitsstatus, Corporation-
Werdegang und eine Karte pro Kategorie mit dem, was sie ist und wer sie sieht. Eine Karte, deren Kategorie abgeschaltet ist, sagt das und zeigt nichts, auch wenn vorher Daten
gesammelt wurden. Piloten können **Refresh now** drücken (höchstens einmal pro Minute).

Leiter der Einheit, zu der der **Main** eines Piloten gehört, oder einer Einheit darüber, können dieselbe
Seite schreibgeschützt für jeden Charakter dieses Piloten öffnen: das ist die Hintergrundprüfung. Jeder Aufruf wird
ins Audit-Log als `character.profile_viewed` geschrieben, mit der Einheit, für die der Leiter gehandelt hat.
Alle anderen bekommen 404.

```sql
SELECT created_at, actor_account_id, target_id, metadata->>'as_leader_of'
FROM audit_logs WHERE action = 'character.profile_viewed' ORDER BY id DESC LIMIT 20;
```

### Mitglieder und Compliance

**Mitglieder** (unter Verwaltung) erscheint für alle, die eine Seite leiten. Wähle eine Seite, die du leitest, um
jeden Piloten zu sehen, dessen Main in ihr oder darunter ist, eine Zeile pro Pilot mit seinen Charakteren
darunter eingeklappt. Jede Zeile listet ihre Prüfungen:

| Prüfung | Art | Bedeutet |
|---|---|---|
| No working token | Problem | Das Token eines Charakters wurde widerrufen, hat den Besitzer gewechselt oder hat nie existiert |
| Missing scopes | — | Wird nicht aus einem State abgeleitet. Scopes sind die Kategorien unter Admin → Organisation. Ein Token bleibt gültig, außer EVE widerruft es oder der Charakter wechselt den Besitzer. Charaktere listet Organisations-Scopes, die EVE nicht gewährt hat. |
| Not a member State | Problem | Der Pilot hat keinen State oder nur den Standard-State |
| Characters outside | Hinweis | Ein Twink ist in einer Corporation / Allianz außerhalb der Organisation |
| Switched off data | Hinweis | Der Pilot hat Kategorien abgeschaltet (welche) |
| Inactive 30+ days | Hinweis | Seit 30 Tagen hat sich kein Charakter eingeloggt (braucht die Kategorie Standort) |
| Discord | Hinweis | Discord ist nicht verknüpft, oder der Pilot hat den Server verlassen (nur mit eingerichtetem Discord) |

**Registration by corporation** vergleicht die in Sovrel registrierten Charaktere mit der
Ingame-Mitgliederzahl der Corporation (EVEs öffentliche Daten, stündlich gelesen).

**Export CSV** lädt die Liste herunter; jeder Export wird ins Audit-Log geschrieben als
`leadership.members_exported`. Pro Seite werden bis zu 5.000 Piloten gelistet; wähle für
größere Gruppen eine tiefere Seite. Leiter einer benachbarten Allianz oder Corporation können die Listen der anderen nicht öffnen (404).

**Filter.** Chips über der Liste grenzen sie auf Piloten mit Problemen, Hinweisen, offenen Berichtspunkten
oder einer Blacklist-Markierung ein. Ein rotes Schild in einer Zeile heißt, dass ihr Bericht der Hintergrundprüfung Punkte der Stufe High oder
Medium hat; es öffnet den Bericht.

### Hintergrundprüfungen, Berichte und HR

Sovrel liest im Hintergrund, was Mitglieder teilen (Wallet, Verträge, Kontakte, Mail-Header, Kills, Corporation-
Werdegang), und schreibt pro Konto einen **Bericht** in einfachen Sätzen, zum Beispiel,
dass ein Pilot wahrscheinlich ein nicht registrierter Twink ist oder mit einer feindlichen Corporation gehandelt hat. Jeder Punkt sagt,
was man den Piloten fragen sollte und was ihn entkräften würde. Der Bericht steht im Tab **Report** der Kontoseite.

- **Wer einen Bericht sehen kann:** Superadmins, Inhaber von `hr.audit.view` und Leiter einer Seite,
  in der der Pilot ist, außer der Pilot hat einen höheren Posten als sie. Wer kein Superadmin ist, kann den Bericht
  eines Superadmins nicht öffnen. Nie der Pilot selbst (dieselbe 404 wie bei einem fehlenden Konto). Jeder Aufruf wird
  ins Audit-Log geschrieben. Ein anderes Konto, das in einem Bericht genannt wird, ist verborgen, außer der Betrachter könnte
  dessen Bericht öffnen.
- **Schweregrad:** Punkte der Stufe High sind „likely“ oder „very likely“, Medium „possibly“. Schwächere Signale bleiben
  unten in **Raw findings**. HR oder ein Superadmin kann einen Punkt als **Expected** markieren (ein bekannter
  Twink, ein abgesprochenes Geschäft) oder ihn **Dismiss**en; dieser Status gilt global, und der vorherige Status und die
  Notiz stehen im Audit-Log. Wiederherstellen kannst du ihn aus Raw findings. Bewerber werden auf alles geprüft;
  Mitglieder auf ein jüngeres Zeitfenster, von 1 bis 365 Tagen.
- **Mail:** nur wer wem wann geschrieben hat. Betreffe und Inhalte werden von den Prüfungen nie gelesen.
- **Aufbewahrung:** Ein Befund aus Daten, die der Pilot noch teilt, wird die unter
  Thresholds eingestellte Zahl an Tagen (Standard 180, höchstens 365) nach dem letzten Auftreten aufbewahrt und dann gelöscht, zusammen mit
  Abfragen und Alarmzeilen, auf die nichts mehr verweist. Eine Kategorie abzuschalten oder das
  Token zu verlieren stoppt neue Prüfungen auf diesen Daten, aber bereits erstellte Befunde bleiben als Nachweis und
  laufen genauso ab, gezählt ab ihrem jeweils letzten Auftreten.

**Admin → Hintergrundprüfungen** (`reporter.manage`): jetzt ausführen; testen; Alarme für Medium-Punkte und
neue Registrierungen; täglicher oder wöchentlicher Digest; die manuellen Listen feindlich und freundlich (Standings,
unsere eigenen Einheiten und beide Blacklists werden automatisch hinzugefügt); Schwellenwerte; und die Berichtsregeln
(eine Regel abschalten oder ihre Punktzahl ändern). Ein freundlicher Eintrag, der einen Blacklist-Treffer überstimmt, wird
auf der Listenseite hervorgehoben. Der Discord-Webhook und der Link zur Allianztabelle sind
nur für Superadmins. Alarme posten den Namen des Piloten und einen Link, nicht den Befund: Belege, Blacklist-
Gründe, Mails und Schlussfolgerungen bleiben in Sovrel. Befunde werden 7 bis 365 Tage nach ihrem letzten
Auftreten aufbewahrt (standardmäßig 180).

**Blacklist** (`blacklist.manage`): Ein Konto auf die Blacklist zu setzen oder einen Charakter auf die Sovrel-
Blacklist zu setzen sperrt diesem Charakter die Anmeldung, beendet die Sitzungen des Kontos, widerruft seine ESI-
Tokens und stuft das Konto auf den Standard-State zurück. Corporation-Einträge, Allianz-Einträge und
die Allianztabelle sperren die Anmeldung nicht; sie tauchen in Berichten auf. Einen Leiter, der nicht unter dir steht,
kannst du nicht auf die Blacklist setzen. Setze ein Mitglied über seinen Tab Report auf die Blacklist, oder füge einen beliebigen Charakter,
eine Corporation oder Allianz per Name unter **Admin → Sperrliste** hinzu. Gründe können auf
`blacklist.view_restricted` oder `blacklist.view_ultra_restricted` beschränkt werden, und einen Eintrag oberhalb
deiner Stufe kannst du weder ändern noch entfernen. Einträge aus der Allianztabelle sind in Sovrel schreibgeschützt.

**HR → HR-Prüfliste** (`hr.applications.act`): alle Angemeldeten, die noch nicht in einem Mitglieds-
State sind. Die Berichtsspalten brauchen zusätzlich `hr.audit.view`. Beanspruche einen Bewerber; nur die
Person, die ihn beansprucht hat, kann annehmen, ablehnen oder freigeben, und ein zweiter Anspruch wird abgewiesen.
Notizen werden als Verlauf aufbewahrt, nicht überschrieben. Das hält die Entscheidung fest; die Mitgliedschaft selbst
folgt weiter den State-Regeln. Jede Aktion und jeder Blick auf die Warteschlange wird im Audit-Log protokolliert.

### Rekrutierung und Bewerbungen

Jede Corporation kann eine öffentliche **Rekrutierungsseite** haben. Ihre Leiter öffnen **Verwaltung →
Bewerbungen**, wählen die Corporation unter *Recruiting pages* und schreiben eine Überschrift, ein
*About us*, Anforderungen und bis zu 30 Fragen (kurzer Text, langer Text oder Auswahl). Hake
*Open* an, um sie unter `/join` und auf der Anmeldeseite zu listen; der Link zur Seite steht neben dem Kästchen.
Holding-Corporations und Allianzseiten können nicht rekrutieren.

- **Rekrutierer:** Wähle eine Gruppe als Rekrutierergruppe der Corporation. Ihre Mitglieder, die
  Leiter der Corporation (nach der üblichen Rangregel), Inhaber von `hr.audit.view` oder
  `hr.applications.act` und Superadmins sehen die Bewerbungen der Corporation. HR mit nur
  `hr.audit.view` liest, kann aber nicht entscheiden.
- **Bewerben:** Der Pilot meldet sich über die Seite an (die nach jeder Kategorie fragt, die die
  Organisation nutzt), wählt einen Charakter und beantwortet die Fragen. Eine offene Bewerbung pro
  Corporation. Nicht geteilte Kategorien werden in der Bewerbung aufgeführt.
- **Prüfen:** beanspruchen, freigeben, annehmen oder ablehnen, mit einer Notiz, die der Pilot nie sieht. Solange eine
  Bewerbung offen ist, dürfen ihre Prüfer Konto, Bericht und HR-Snapshot des Bewerbers öffnen,
  obwohl der Pilot noch nicht in der Corporation ist; das Audit-Log sagt *Application to …*.
  Annehmen hält nur die Entscheidung fest: Lade den Piloten im Spiel ein, und die Mitgliedschaft folgt den
  State-Regeln, sobald er beitritt.
- **HR-Snapshot:** Schaltet ein Bewerber eine Kategorie ab, werden die Daten, die Sovrel hatte, in einen
  schreibgeschützten Snapshot kopiert (höchstens 5.000 Zeilen pro Tabelle), bevor sie gelöscht werden, und im
  Tab **HR snapshot** des Kontos allen gezeigt, die das Konto lesen dürfen, nie dem Piloten. Er wird
  gelöscht, wenn die Kategorie wieder geteilt wird, oder nach der Berichtsaufbewahrung unter *Thresholds*.
- **Audit-Log:** `recruitment.page_saved`, `application.*` und `hr.snapshot_frozen`.

### Corporation-Wallets

**Corp-Wallets** (unter Verwaltung) erscheint für alle, die eine Seite leiten. Eine Corporation-Seite
zeigt ihre eigene Wallet; eine Allianz- oder Koalitionsseite (Allianzen haben in EVE keine Wallet) summiert
jede verbundene Corporation darunter, und du kannst eine Corporation wählen, um sie einzeln zu sehen.
Ansichten: eine **Breakdown** der ISK-Ein- und -Ausgänge pro Tag und nach Eintragsart, das **Journal** (nach
Division, Suche, Eintragsart) und **Who ISK moved to and from**.

**Eine Wallet verbinden.** Ein Leiter der Corporation (oder einer Seite darüber) klickt **Connect
wallet** und meldet sich einmal bei EVE an, als Charakter in dieser Corporation mit der Rolle
**Accountant**, **Junior Accountant** oder **Director**. Diese Anmeldung fragt einen zusätzlichen
Scope an, `esi-wallet.read_corporation_wallets.v1`; gewöhnliche Piloten werden nie danach gefragt. Der
Charakter wird dem Konto des Leiters hinzugefügt, falls er noch nicht dazugehört, und spätere Anmeldungen auf diesem
Konto fragen den Scope weiter an, damit er nicht verloren geht. **Deine EVE-Anwendung muss diesen
Scope erlauben** (siehe [Installation](Installation.md)), sonst lehnt EVE die Verbindungsanmeldung ab.

- Nur Leiter der Corporation und der Seiten darüber können ihre Wallet sehen (404 für
  alle anderen), wie bei Mitglieder.
- Verbinden ersetzt einen früheren Charakter für diese Corporation. **Disconnect** stoppt das Lesen
  und löscht die gespeicherten Salden und das Journal. Beides wird ins Audit-Log geschrieben
  (`corp_wallet.connected`, `corp_wallet.disconnected`).
- Verliert der Charakter die Rolle, verlässt die Corporation oder funktioniert sein Login nicht mehr, sagt die
  Corporation-Karte das. Verbinde erneut mit einem anderen Charakter.

### Strukturen

**Strukturen** (unter Operationen) erscheint für alle, die eine Seite leiten, wie Corp-Wallets. Sie
listet die Upwell-Strukturen der verbundenen Corporations mit ihrem Zustand, Reinforcement-Timer
(EVE-Zeit), verbleibendem Treibstoff und Diensten sowie die Strukturbenachrichtigungen der letzten 90 Tage.

**Verbinden.** Ein Leiter der Corporation (oder einer Seite darüber) klickt **Connect
structures** und meldet sich einmal bei EVE an, als Charakter in dieser Corporation mit der Rolle **Station
Manager** oder **Director** (oder als CEO). Diese Anmeldung fragt
`esi-corporations.read_structures.v1` und `esi-characters.read_notifications.v1` an. **Deine EVE-
Anwendung muss beide erlauben** (siehe [Installation](Installation.md)). Sovrel liest dann:

- die Strukturliste jede Stunde (so lange speichert EVE sie zwischen);
- die EVE-Benachrichtigungen dieses Charakters alle 10 Minuten, wobei nur die zu Strukturen behalten werden: Angriffe,
  Schild und Panzerung verloren, zerstört, wenig Energie, Treibstoff, Dienste offline, Verankern und
  Lösen, dazu Alarme zu Skyhooks, Souveränität, Zollämtern und Kontrolltürmen.

Benachrichtigungen zu lesen ist derselbe Scope wie die Kategorie **Notifications**, der verbindende
Charakter teilt also auch seine Benachrichtigungen wie jeder Pilot, der diese Kategorie teilt. Der Verbindungs-
bildschirm sagt das. Schaltet der Pilot diese Kategorie später ab, sagt die Karte, dass Angriffe nicht
gesehen werden.

**Discord-Alarme.** Bei einer verbundenen Corporation nimmt **Add Discord alerts** einen Webhook-Link
(Kanaleinstellungen → Integrationen → Webhooks); **Send a test** prüft ihn. Sovrel postet neue
Strukturbenachrichtigungen sowie Treibstoff unter 7 Tagen, 3 Tagen und 1 Tag (jeweils einmal bis zum Auftanken).
Alles, was älter als 6 Stunden ist, wird nicht gesendet, Verbinden oder einen Webhook hinzufügen spielt also keine alten
Alarme ab. Der Webhook wird mit dem Vault-Schlüssel verschlüsselt gespeichert. Angreifernamen in Alarmen sind Text anderer
Spieler und werden maskiert.

- Nur Leiter der Corporation und der Seiten darüber können sie sehen (404 für alle anderen).
- **Disconnect** stoppt das Lesen und löscht die gespeicherten Strukturen, Benachrichtigungen und den Webhook.
  Audit-Log: `structures.connected`, `structures.disconnected`, `structures.webhook_set`,
  `structures.webhook_removed`.
- Skyhooks und Souveränitäts-Hubs stehen nicht in EVEs Strukturliste, sie tauchen also nur über
  ihre Benachrichtigungen auf.

### Timer-Board

**Timer-Board** (unter Operationen) steht jedem Piloten offen. Es listet die Struktur- und
Souveränitätstimer, die für seine Corporation, Allianz und Koalition eingetragen wurden, mit der Zeit in EVE-
Zeit und einem Countdown, und hält vergangene Timer 48 Stunden lang.

**Reichweite.** Jeder Timer wird für eine Seite eingetragen. Mitglieder dieser Seite und der Seiten darunter
sehen ihn, ebenso Leiter darüber. Ein Timer, der für eine Corporation eingetragen wurde, bleibt in ihr.

**Timer hinzufügen.** Gib FCs die Berechtigung `ops.timers.manage` über eine Gruppe oder einen State (Admin →
Zugriffskontrolle). Sie fügen Timer für ihre eigene Corporation, Allianz oder Koalition hinzu; Leiter fügen
sie für die Seiten hinzu, die sie leiten. **Add timer** nimmt die Seite, wem die Struktur gehört (uns,
ihnen, Dritten), die Art, das System, die Struktur, den Besitzer, Notizen und wann sie
herauskommt: entweder die Restzeit, wie EVE sie zeigt (`1d 4h 30m`), oder die EVE-Zeit (`2026.12.10 14:30`).
Dieselben Leute bearbeiten und löschen sie.

**Unsere Strukturen**, die unter [Strukturen](#structures) verbunden sind, fügen eigene Timer hinzu: Wird eine
in Panzerung oder Hülle reinforced, verankert oder gelöst, erscheint ihr Timer auf dem Board für die
Allianz der Corporation direkt nach dem stündlichen Lesen der Strukturen. Eine Reparatur entfernt ihn.
Skyhooks, Souveränitäts-Hubs, Zollämter und Mercenary Dens stehen nicht in dieser Liste, also fügen stattdessen ihre
Reinforcement-Benachrichtigungen Timer hinzu. Leiter können diese Spiel-Timer auf eine andere
Seite verschieben und Notizen ergänzen, aber nicht löschen.

**Discord.** Leiter sehen unten auf dem Board **Discord reminders**: ein Webhook pro Seite,
die sie leiten, mit **Send a test**. Timer gehen an den Webhook der Seite, für die sie eingetragen wurden, und
nur an diesen, ein Allianzkanal bekommt also nie einen Timer nur für eine Corporation. Ist ein Webhook
gesetzt, wähle dafür:

- **Post new timers as they're added** (standardmäßig an).
- **Reminders before the timer:** beliebige von 24 h, 6 h, 3 h, 1 h, 30 min, 15 min und 5 min (standardmäßig
  1 h). Stufen, die beim Speichern schon hinter einem Timer liegen, werden nicht gesendet.
- **Ping:** keiner, `@here`, `@everyone` oder eine Rolle. Mit verbundenem [Discord](Configuration.md#discord) wählst du die
  Rolle aus der Liste des Servers; sonst gib ihre ID ein (schalte in Discord den Entwicklermodus ein,
  Rechtsklick auf die Rolle und **Rollen-ID kopieren**). Pings gehen an Erinnerungen und auch an neue Timer, wenn
  du das anhakst. Sovrel warnt, wenn die Rolle nicht erwähnbar ist: Schalte **Allen erlauben, diese Rolle zu
  @erwähnen** ein (Servereinstellungen → Rollen), damit der Ping benachrichtigt.

Der Webhook wird mit dem Vault-Schlüssel verschlüsselt gespeichert; Notizen und Namen werden maskiert, und nichts
außer dem gewählten Ping kann jemanden erwähnen.

- Audit-Log: `timers.created`, `timers.updated`, `timers.deleted`, `timers.webhook_set`,
  `timers.webhook_settings`, `timers.webhook_removed`.
- Kontrolltürme werden noch nicht gelesen; füge ihre Timer von Hand hinzu.

### Flotten und PAPs

**Operationen → Flotten & PAPs** hält fest, wer in einer Flotte war.

- **Wer Flotten anlegt:** Piloten mit `ops.fleets.manage` (gib sie einer FC-Gruppe unter **Admin →
  Zugriffskontrolle**) für ihre eigene Corporation, Allianz oder Koalition; Leiter für die Seiten,
  die sie leiten. Eine Flotte sehen Mitglieder ihrer Seite und jeder Seite darunter. Ihr Ersteller und
  die Leiter ihrer Seite sehen, wer dabei war; nur Leiter löschen sie.
- **Mit EVE verfolgen:** Wähle den FC-Charakter und hake **Track with EVE** an. Der Charakter
  teilt einmal **Fleet command** (`esi-fleets.read_fleet.v1`), von der Flottenseite aus, und muss
  im Spiel der Fleet Boss sein. Sovrel liest die Flotte alle 5 Minuten für bis zu 12 Stunden; **Record
  now** liest sofort. Füge `esi-fleets.read_fleet.v1` zu den Scopes der EVE-Anwendung hinzu.
- **PAP-Links:** Öffne einen für 15 Minuten bis 4 Stunden und füge ihn in den Flottenchat ein. Piloten, die
  die Flotte sehen können, haken an, welche ihrer Charaktere dabei waren. Der FC kann einen falschen PAP entfernen.
- **My PAPs** listet die eigenen PAPs eines Piloten. **Statistics** (Leiter) zeigt 30, 90 oder 365 Tage pro
  Pilot, Corporation und Flottenart, mit einem CSV-Export, der ins Audit-Log geschrieben wird.
- Flotten und PAPs werden ein Jahr aufbewahrt. Anlegen, Beenden und Löschen von Flotten, Links, entfernte PAPs und
  Exporte werden im Audit-Log protokolliert.

### Doktrinen und Fittings

**Operationen → Doktrinen** listet die Schiffe und Fits, die eure Gruppen fliegen.

- **Wer verwaltet:** Piloten mit `ops.doctrines.manage` (*Create and edit doctrines*, gib sie einer
  Fitting- oder FC-Gruppe unter **Admin → Zugriffskontrolle**) für ihre eigene Corporation, Allianz oder
  Koalition; Leiter für die Seiten, die sie leiten. Mitglieder einer Seite und jeder Seite darunter sehen
  ihre Doktrinen.
- **Ein Fit hinzufügen:** Füge es im EFT-Format ein (im Fitting-Fenster von EVE **Copy to clipboard**) oder
  lade eins deiner gespeicherten Fittings aus dem Spiel. Jedes Item muss zu EVEs Daten passen; falsch geschriebene Zeilen
  werden aufgelistet, und nichts wird gespeichert.
- **Ein Fit nutzen:** **Copy EFT**, um es in EVE einzufügen, oder **Save**, um es in die Fittings eines deiner
  Charaktere im Spiel zu speichern. Fittings laden und speichern braucht die Kategorie **Fittings**
  (`esi-fittings.read_fittings.v1`, `esi-fittings.write_fittings.v1`), geteilt von der Seite aus;
  füge beide Scopes zur EVE-Anwendung hinzu.
- **Kann ich es fliegen?** Jedes Fit zeigt, welche deiner Charaktere es fliegen können und welche Skills jedem
  fehlen, aus der Kategorie *Skills & clones*. Leiter der Seite sehen zusätzlich **Who can fly it**
  unter ihren Mitgliedern.
- **Schiffswerte:** Jedes Fit zeigt DPS und Volley, EHP und Resistenzen, Kondensator, Geschwindigkeit und Align-
  Zeit, Zielerfassung und Lock-Zeiten sowie die Fitting-Auslastung, berechnet von der Dogma-Engine von EVEShip.fit. Wähle *All skills V* oder einen deiner Charaktere, um
  das Fit mit dessen Skills zu sehen; alles, was er nicht fitten könnte (CPU, Powergrid, Slots), erscheint in Bernstein.
  Unter *Modules, ammo and drones* kannst du jedes Modul aus, an, aktiv oder überhitzt schalten,
  die Munition oder das Skript in jedem Modul wählen und festlegen, wie viele Drohnen oder Jägerstaffeln
  draußen sind, wie in EVEs eigener Simulation; die Werte folgen, und *Reset* geht zurück. Tank zeigt außerdem
  Schildboost, Panzerungs- und Hüllenreparatur und passive Schildregeneration in HP/s. Fits, die aus dem
  Spiel gelesen werden, laden die Munition in ihrem Frachtraum.
  Keine Implantate, Boosts oder Flottenboni. Der Server holt die Daten der Engine
  mit der SDE aus der npm-Registry; bis der erste Abruf fertig ist, sagt der Bereich das.
- Anlegen, Ändern und Löschen von Doktrinen und Fits werden im Audit-Log protokolliert.

### Schiffsersatz (SRP)

**Mein SRP** und **Verwaltung → SRP-Auszahlungen**.

- **Beantragen:** Piloten beantragen einen Verlust ihrer eigenen Charaktere aus den letzten 30 Tagen. Verluste von
  Charakteren, die *Kills* teilen, werden aufgelistet; jeden anderen Verlust kann man beantragen, indem man seinen ESI-
  Killmail-Link einfügt (im Spiel: *Copy External Kill Link*). Verknüpfe die Flotte, in der er verloren ging, oder wähle die
  Corporation, Allianz oder Koalition, die zahlen soll.
- **Genehmigen:** Leiter der Seite des Antrags und deren Mitglieder mit `ops.srp.approve` (gib sie
  einer SRP-Gruppe unter **Admin → Zugriffskontrolle**) genehmigen mit einem Betrag (der Wert der Killmail
  wird vorgeschlagen; gib `50m` oder `1.2b` ein) oder lehnen mit einem Grund ab, den der Pilot sieht. Niemand entscheidet
  über seinen eigenen Antrag. Die Warteschlange zeigt, ob der Charakter einen PAP in der verknüpften Flotte hat.
- **Auszahlen:** Zahl im Spiel aus, hake dann die genehmigten Anträge an und **Mark paid**. **Export CSV** im
  Tab Approved ist die Zahlungsliste.
- Anträge, Entscheidungen, Zahlungen und Exporte werden im Audit-Log protokolliert.
### Buyback

**Operationen → Buyback** kauft Piloten Items zu einem Anteil des Jita-Preises ab.
Programme werden unter **Verwaltung → Ankaufprogramme** geführt.

- **Wer Programme führt:** nur wer `ops.buyback.manage` (*Run buyback programs*) hat, für die
  Seiten, denen er angehört oder die er leitet. Eine Seite zu leiten reicht allein nicht: Vergib
  die Berechtigung über eine Gruppe (Superadmins haben sie immer).
- **Ein Programm starten:** Wähle unter **Ankaufprogramme** bei **Start a program** eine Seite
  und lege fest:
  - den **Buyback-Charakter**, an den Piloten Verträge schicken (einer deiner eigenen Charaktere, der
    *Contracts* teilt);
  - wo der Vertrag erstellt wird. Tippe den Namen oder suche: Teilt der Buyback-Charakter
    *Find stations and structures*, listet die Suchschaltfläche Stationen und die Strukturen, an
    denen er andocken kann;
  - den gezahlten Anteil am Jita-Kaufpreis;
  - wie lange Angebote gelten.
- **Die Seite eines Programms:** Klicke ein Programm an, um seine Zahlen zu sehen (in den letzten
  30 Tagen und insgesamt angekaufte ISK, offene Angebote, Probleme, ISK pro Tag, Top-Items und
  Top-Verkäufer), seine Angebote und seine Einstellungen.
- **Verkaufen:** Piloten fügen Items ein (EVEs Inventarkopie oder Zeilen wie `Tritanium x 1000`) und bekommen
  jedes zum Anteil des Programms am besten Kaufauftrag in Jita 4-4 bepreist. Bei einer langen Liste
  können einige Items noch auf ihren Preis warten: Drücke **Price it again**. Annehmen liefert einen
  Code. Der Pilot erstellt dann einen Item-Exchange-Vertrag an den Buyback-Charakter, der genau die
  Summe verlangt, mit dem Code in der Beschreibung.
- **Prüfen:** Alle 5 Minuten liest Sovrel die Verträge des Buyback-Charakters und markiert jedes
  Angebot als **matched** oder **problem** mit dem Grund (falscher Preis, fehlende oder zusätzliche Items, zu
  spät erstellt). **Check contracts now** auf der Seite des Programms liest sofort. Nimm den Vertrag
  wie gewohnt im Spiel an.
- Programmänderungen, Angebote, Stornierungen und Prüfungen werden im Audit-Log protokolliert.

### Holding-Corporations

Eine Corporation kann Holding-Corps außerhalb der Allianz für Strukturen, Assets oder ISK halten. Ihr
CEO, ihre Direktoren oder ihre Leitungsgruppe fügen sie auf der Seite der Corporation unter **Startseiten** bei **Holding
corps** hinzu: Suche die Corporation per Name und wähle sie. Keine Admin-Freigabe nötig; jede Änderung steht
im Audit-Log (`org.holding_added`, `org.holding_removed`).

- Nur die Leiter dieser Corporation (und CEO und Direktoren der Holding-Corp selbst) sehen eine Holding-
  Corp. Allianz- und Koalitionsleiter nicht, und Allianzseiten, Mitgliederzahlen und Zusammenfassungen
  lassen sie weg. Superadmins sehen alles.
- Ihre Seite funktioniert wie die jeder Corporation: Verbinde ihre Wallet unter **Corp-Wallets** und ihre
  Strukturen unter **Strukturen**. Timer ihrer Strukturen gehen an das Timer-Board der Corporation,
  nie an das der Allianz.
- In einer Holding-Corp zu sein gibt keinen Zugang: Piloten gehören dahin, wo ihr Main ist. Twinks in einer Holding-
  Corp zählen auf der Seite Mitglieder nicht als „außerhalb der Organisation“.
- Eine Corporation in einer Mitgliedsallianz oder eine, die bereits eine Seite hat, kann keine Holding-Corp sein.
  Eine Holding-Corp zu entfernen löscht ihre Seite und ihre Wallet- und Strukturverbindungen.

### Startseiten

**Startseiten** zeigt jedem Piloten seine Corporation, Allianz und Koalition als Tabs. Jede Seite hat
einen Infotext und einen Feed mit Neuigkeiten (angeheftete zuerst, dann die neuesten). Leiter einer Seite oder einer Seite
darüber sehen **New update**, können Neuigkeiten bearbeiten, anheften und löschen und den Infotext bearbeiten; Leiter
sehen außerdem die Seiten unter ihren und die Mitgliederliste. Neuigkeiten nutzen eine kleine Teilmenge von Markdown (fett,
kursiv, Links, Listen, Überschriften, Zitate, Code); rohes HTML wird nie dargestellt, und Links führen nur zu
`http(s)`, `mailto` oder dieser Seite. Jede Änderung wird im Audit-Log protokolliert (`home.*`).

## Import aus Alliance Auth

**Admin → Import** (Superadmins) überträgt eine Alliance-Auth-Installation in Sovrel. Mach vorher ein Backup.

1. **Exportiere** auf dem AA-Server, entweder mit der App `aa-sovrel-export` (**Export to Sovrel** im
   AA-Menü oder `python manage.py sovrel_export export.json.gz`) oder ohne etwas zu installieren
   (siehe `integrations/allianceauth/README.md`). Der Export liest nur und enthält keine ESI-Tokens,
   Passwörter oder Secrets. Er enthält aber Charakternamen, Owner-Hashes und Discord-IDs: Halte ihn
   privat.
2. **Lade** ihn hoch. Noch ändert sich nichts.
3. **Lies die Vorschau:** neue Konten und Charaktere, Charaktere, die schon woanders sind oder
   den Besitzer gewechselt haben (übersprungen), AAs States und welche Sovrel-States sie entfernen, Gruppen und
   die verwendeten AA-Berechtigungen. Hake die Sovrel-Berechtigung an, die jeweils dafür steht; nichts wird
   gewährt, was nicht angehakt ist.
4. **Wende an** oder verwirf. Anwenden fragt nach deinem zweiten Faktor, falls du einen hast, läuft in einer
   Transaktion und ordnet jedes Konto nach den neuen States ein.

Die Secure Groups von Alliance Auth kommen als Regeln intelligenter Gruppen herüber (siehe unten); Filter, für die Sovrel keine
Regel hat, stehen in der Vorschau und werden weggelassen.

**Was heute herüberkommt:** Konten, Charaktere, States, Gruppen, Mitgliedschaften, offene Gruppen-
anfragen, Discord-Verknüpfungen und intelligente Gruppen. Daten aus den anderen Apps von Alliance Auth (Blacklist,
Flotten und PAPs, Fittings, SRP, Timer, HR-Bewerbungen, Buyback, BigBrother, CorpTools-Verlauf)
kommen noch nicht herüber; der Header des Exports listet diese Apps als übersprungen. Richte sie von Hand ein.

Piloten melden sich wie bisher mit EVE an und landen in ihrem importierten Konto. Sie haben in Sovrel noch keine ESI-Tokens,
also teilen sie ihre Kategorien erneut. AA-States, die einzelne Charaktere auflisten
(oft ein *Blacklist*-State), haben in Sovrel keine Entsprechung: Füge diese Charaktere von Hand zur Blacklist
hinzu. Einen neueren Export später zu importieren ergänzt, was neu ist, und lässt den Rest. Audit-Log:
`import.uploaded`, `import.applied`, `import.discarded`.

## Gäste

Ein Pilot im Standard-State (Guest oder noch kein State) sieht nur seine eigenen Seiten und die
Rekrutierung: **Übersicht, Charaktere, Dienste, Sicherheit und Rekrutierung**. Jede andere Seite ist
ausgeblendet, und der Server verweigert den Rest der API mit „Not available to guests“ (403). Das
dient der Opsec: Jemand außerhalb der Organisation kann Gruppen, Timer, Flotten, Doktrinen,
SRP, Buyback und den News-Feed nicht sehen und nicht beantragen, Gruppen beizutreten.

- Gäste haben **keine Berechtigungen**, auch nicht aus einer Gruppe, in der sie sind.
- Superadmins werden nie als Gäste behandelt.
- Mit Sovrel anmelden (OIDC-Apps) bleibt unverändert: Die State-Regeln jeder App entscheiden.
- Sobald der State eines Piloten zu einem Mitglieds-State wechselt, sieht die nächste Anfrage alles, was sein
  State und seine Gruppen erlauben.

## Intelligente Gruppen

Eine Gruppe kann Regeln folgen (**Zugriffskontrolle → Gruppen → Rules**): ein Charakter in einer Corporation,
Allianz oder Fraktion, jeder Charakter vollständig geteilt, in oder nicht in einer anderen Gruppe, in einem State, eine
Anzahl PAPs in den letzten Tagen oder Discord verknüpft. Wähle *all of* oder *any of* und *must not*
für jede Bedingung. **Preview** zeigt vor dem Speichern, wer hinzugefügt, entfernt oder mit Schonfrist versehen würde.

- **Automatische** Gruppen („How pilots join“ → Automatic): Sovrel fügt jeden Piloten hinzu, der die Regeln erfüllt und
  dessen State berechtigt ist, und entfernt die, die sie nicht mehr erfüllen. Niemand kann beitreten oder anfragen.
- **Offene, beantragbare und versteckte** Gruppen mit Regeln: Piloten müssen die Regeln erfüllen, um beizutreten oder genehmigt zu werden,
  und werden entfernt, wenn sie sie nicht mehr erfüllen.
- **Schonfrist** (0 bis 30 Tage): Ein Mitglied, das die Regeln nicht mehr erfüllt, sieht einen Hinweis auf der Seite Gruppen und
  verlässt die Gruppe, wenn sie abläuft.
- Mitglieder, die ein Verwalter **von Hand hinzugefügt** hat, bleiben, egal was die Regeln sagen; die Mitgliederliste markiert sie.

Regeln werden geprüft, wenn du sie speicherst, wenn der State eines Piloten neu geprüft wird (Anmeldung, Zugehörigkeits-
oder Scope-Änderungen) und etwa stündlich für jede Gruppe. Änderungen werden im Audit-Log als
`group.member_added`, `group.member_removed` und `group.rules_grace_started` mit dem Grund
`rules` protokolliert, Regeländerungen als `group.rules_updated`.

## OIDC-Clients (Mit Sovrel anmelden)

Eine andere App (ein Wiki, ein Forum, ein Mapper) kann Piloten hierher schicken, statt eine eigene EVE-
Anwendung zu betreiben. Du brauchst `admin.oidc.manage` (Superadmins haben es). Öffne **Admin → OIDC-Clients**.

**Eine App mit Manifest hinzufügen (der einfache Weg).** Klicke **Add an app** und gib die Adresse der App
ein. Sovrel liest dort `/.well-known/sovrel-app.json` und füllt Name, Rücksprung-
URLs, Scopes, Refresh-Tokens und die EVE-Kategorien aus, die sie ausleiht. Wähle, wer sich anmelden darf, dann
speichere. Nennt das Manifest eine Einrichtungsseite, bekommst du einen Knopf **Finish setup in …**: Er öffnet die
App einmal und übergibt ihr Client-ID und Secret, sodass nichts von Hand kopiert wird (der Link funktioniert
einmal, 15 Minuten lang). **Update from app** beim Client liest das Manifest erneut und zeigt vor dem Speichern, was sich
geändert hat. Es werden nur öffentliche `https`-Adressen gelesen.

App-Autoren: Wie man ein Manifest und eine Einrichtungsseite schreibt, steht unter
[Apps anbinden](Connecting-Apps.md#let-admins-add-your-app-in-one-step).

**Das Menü Apps.** Jede aktivierte App erscheint in einem Bereich **Apps** im Menü der Mitglieder,
für die Piloten, die sich laut ihren Zugriffsregeln anmelden dürfen (Superadmins sehen jede App). Sie öffnet sich in einem neuen Tab,
unter der eigenen Adresse der App oder, falls keine gesetzt ist, unter der Seite hinter ihrer ersten Redirect-URI
(`https://map.example.com/`). Gäste sehen keine Apps. Entferne den Haken bei **Show in members' Apps menu** für eine
App, die Mitglieder nicht direkt öffnen sollen, etwa einen Bot oder einen Hintergrunddienst; sie kann sich trotzdem
anmelden.

**Das Menü anordnen.** Unter Admin → Organisation legt **Default menu** das Menü fest, mit dem jeder Pilot
beginnt: die Reihenfolge der Bereiche und Seiten, in welchem Bereich eine Seite oder App steht, ausgeblendete Seiten
und oben angeheftete Favoriten. Jeder Pilot kann sein eigenes mit **Customize menu** unten im Menü ändern
und mit **Use the default menu** zu deinem zurückkehren. Ein Layout ändert nie den
Zugriff: Eine Seite, die ein Pilot nicht öffnen darf, erscheint nicht, wo immer sie platziert ist.

**Eine App von Hand hinzufügen:**

1. **New client by hand.** Gib ihr einen Namen, wähle vertraulich (sie hat ein Secret) oder öffentlich (nur PKCE).
2. Füge die Redirect-URL der App ein, eine pro Zeile. Sie muss exakt passen. Nur `https`, außer
   `http://localhost` und `http://127.0.0.1` für einen Entwicklungsrechner. Keine Platzhalter.
3. Hake die Scopes an, die die App anfragen darf. `openid` ist immer an. Refresh-Tokens bleiben aus, außer
   du schaltest sie ein und nimmst `offline_access` dazu.
4. Wähle, welche States oder Gruppen sich anmelden dürfen. Ist nichts gewählt, können das nur Superadmins. Das ist
   der Standard, damit ein neuer Client nicht für alle offen ist.
5. Speichern. Kopiere die Client-ID und, bei einem vertraulichen Client, das Secret. Das Secret wird
   einmal angezeigt. Es zu rotieren ersetzt das alte sofort und meldet Piloten von dieser App ab,
   außer du hakst **Keep current sign-ins** an.
6. Piloten sehen beim ersten Mal einen Einwilligungsbildschirm und erneut, wenn die App mehr anfragt. Sie können
   eine App unter **Verbundene Dienste** widerrufen.
7. Optional, nur vertrauliche Clients: Hake Kategorien für **ESI token loan** an. Die App kann dann
   kurzlebigen EVE-Zugriff für die Charaktere von Piloten ausleihen (`POST /ext/v1/esi-token` mit ihrer
   Client-ID und ihrem Secret), beschränkt auf diese Kategorien, auf das, dem jeder Pilot auf dem
   Einwilligungsbildschirm zugestimmt hat, und auf das, was jeder Charakter teilt. Piloten sehen unter
   **Verbundene Dienste**, welche Apps was ausgeliehen haben. Siehe [EVE-Zugriff ausleihen](Connecting-Apps.md#borrow-eve-access).

**Beispiel Wormies** (der Wurmloch-Mapper unter `https://map.example.com`): ein vertraulicher
Client mit Redirect `https://map.example.com/auth/allianceauth/callback`, Scopes
`openid profile groups characters offline_access`, Refresh-Tokens an, die Gruppen, die den
Mapper nutzen dürfen, und die Leihkategorie **Location**. Wormies liest `character_id`,
`character_name`, `characters`, `groups` und `state` aus userinfo; setze seinen Berechtigungs-Claim auf
`app_access`.

Der Issuer, den andere Apps nutzen, ist deine `PUBLIC_URL`. Wie eine App Piloten anmeldet, die Lese-API nutzt
und ESI ausleiht, mit Code, steht unter [Apps anbinden](Connecting-Apps.md).

## Add-ons

**Admin → Add-ons** (`admin.addons.manage`) installiert Add-ons: Funktionen, die jeder schreiben kann und die
in Sovrel in einer Sandbox laufen. Ein Add-on ist eine WebAssembly-Komponente. Es erreicht nur, was es
angegeben und du genehmigt hast: keine Dateien, keine Umgebung, kein Netzwerk außer den Hosts, die du genehmigst,
und keine von Sovrels eigenen Tabellen.

Ein Add-on kann eine **eigene API, eigenen Speicher, eigene Seiten, Hintergrundjobs und Netzwerkzugriff** auf die
von dir genehmigten Hosts haben und, wenn sein Paket es anfragt und du es genehmigst, **Sovrels Mitglieder lesen**, für
Piloten, die zustimmen, **ESI ausleihen** und **in einen Discord-Kanal posten**, den du wählst.

### Installieren

1. **Lade** ein `.sovrel-addon`-Paket hoch oder füge eine `https://`-Adresse dazu ein (nur öffentliche
   Adressen, keine Weiterleitungen, höchstens 20 MB). Noch wird nichts installiert.
2. **Lies die Prüfung:** Name, Autor, Version und der Fingerabdruck des Signaturschlüssels, dann alles,
   was es anfragt, in einfachen Worten, und etwaige Probleme. Ein Paket, dessen Signatur nicht zu seinen Dateien passt
   oder dessen Code kein Sovrel-Add-on ist, lässt sich nicht installieren.
3. **Installieren.** Es fragt nach deinem Passkey. Ein unsigniertes Paket braucht den Haken bei „I trust this package without
   a signature“.

Die erste Installation merkt sich den Signaturschlüssel. Ein Update, das mit einem anderen Schlüssel signiert ist, wird rot angezeigt
und braucht „Accept the new signing key“; nimm das nur an, wenn der Autor dir gesagt hat, dass er den Schlüssel gewechselt hat.
Ein Update listet, was es anfragt, was die installierte Version nicht angefragt hat.

### Betrieb von Add-ons

- Piloten erreichen ein Add-on unter `/api/v1/addons/<slug>/...`. Sovrel prüft zuerst die Sitzung: Gäste
  und abgemeldete Besucher erreichen es nie. Dem Add-on wird gesagt, wer es aufruft (Konto, Main-
  Charakter, State) und welche seiner eigenen Berechtigungen dieser hat.
- Seine Berechtigungen (`addon.<slug>.<code>`) erscheinen in **Zugriffskontrolle** wie alle anderen; gewähre sie
  States oder Gruppen.
- **Seiten** erscheinen im Menü in dem Bereich, den das Add-on nennt (Apps, wenn es keinen nennt), nur für
  Piloten mit der Berechtigung der Seite, und lassen sich wie jede andere Seite mit
  **Customize menu** verschieben. Eine Seite öffnet sich unter `/addons/<slug>/<page>` in Sovrel, in einem Sandbox-Frame:
  Sie kann Sovrels Cookies oder Seiten nicht lesen und hat kein eigenes Netzwerk.
- **Jobs** laufen nach dem Zeitplan in `[[jobs]]` des Add-ons (höchstens jede Minute), nur
  solange es an ist. Seine Karte listet jeden Job mit seinem letzten und nächsten Lauf. Ein Job, der
  fünfmal hintereinander scheitert, wird **pausiert**, und sein letzter Fehler wird angezeigt; **Resume** (oder **Run now**) führt
  ihn sofort aus. Ein Update zu installieren setzt pausierte Jobs fort.
- **Mitglieder:** Ein Add-on, das Mitglieder liest („Reads every member's main…“), sieht den Main-
  Charakter, die Corporation, Allianz, den State und die Gruppen jedes Mitglieds sowie dessen Charaktere. Mitglieder sind
  aktive Konten außerhalb des State Guest. Ohne das sieht ein Add-on nur den Piloten, der es aufruft.
- **ESI:** Ein Add-on, das eine Kategorie ausleiht („Borrows Location & ship access…“), bekommt
  kurzlebige Tokens nur für Piloten, die zustimmen. Beim ersten Öffnen einer seiner Seiten fragt
  Sovrel den Piloten; er kann „Not now“ sagen und die Zustimmung später unter **Verbundene Dienste** zurücknehmen,
  wo auch steht, wie oft es ausgeliehen hat. Ein Token deckt nur ab, was der Charakter jetzt teilt
  (Charaktere & Tokens), nie die Charaktere eines Gasts, und jede Ausleihe wird festgehalten (Audit-Log
  `esi.token_lent`). Die Kategorien, die es ausleiht, zählen als benötigt für die automatischen Scope-Stufen unter
  Admin → Organisation.
- **Discord:** Ein Add-on, das in Discord postet, hat auf seiner Karte ein Feld **Discord channel**: Füge
  einen Webhook aus Integrationen → Webhooks des Kanals ein. Bis dahin werden seine Posts abgelehnt. Posts
  gehen unter dem Namen des Add-ons mit abgeschalteten Erwähnungen raus, höchstens 30 pro Minute, und werden protokolliert
  (`addon.discord_posted`).
- **Netzwerk:** Ein Add-on erreicht nur die Hosts, die auf seiner Karte stehen („Talks to …“), über https,
  nur unter öffentlichen Adressen, und folgt nie einer Weiterleitung. Alles andere wird abgelehnt.
- **Grenzen:** 5 Sekunden pro Anfrage und 60 pro Job, 64 MB Speicher, 4 Aufrufe gleichzeitig (Anfragen
  und Jobs zusammen; weitere Anfragen warten und bekommen dann 503, ein Job wird bis zum nächsten Mal übersprungen),
  1 MB pro Anfrage und Antwort, Speicher bis zur `storage.quota_mb` des Pakets und pro Netzwerk-
  aufruf 10 Sekunden und 5 MB, 600 Aufrufe pro Minute. Ein Aufruf, der eine Grenze überschreitet, wird gestoppt (504 oder
  502 für eine Anfrage, ein Fehler für einen Job); Sovrel und andere Add-ons laufen weiter.
- **Log:** die eigenen Logzeilen des Add-ons und jede gestoppte Anfrage, die letzten 1.000, unter **Log** auf
  seiner Karte.
- **Turn off** antwortet auf seiner API mit 404 und behält alles. **Remove** löscht seinen Code und seine
  Berechtigungen (mit jeder Vergabe davon) und behält seine Daten 30 Tage, eine erneute Installation
  bringt die Daten also zurück; hake „Delete its data now“ an, um sie sofort zu löschen.

Seine Daten liegen in Sovrels Datenbank, also hat jedes Backup sie. Audit-Log: `addon.installed`,
`addon.updated`, `addon.enabled`, `addon.disabled`, `addon.uninstalled`, `addon.job_run`,
`addon.discord_set`, `addon.discord_posted`, `addon.consent_given`, `addon.consent_withdrawn`.

### Selbst eins schreiben

[Add-ons schreiben](Writing-Add-ons.md) behandelt das Kit `sovrel-addon`, die Rust- und TypeScript-
Vorlagen, jeden Host-Aufruf, die Grenzen und das Veröffentlichen. Das Sovrel-Image enthält auch die Befehle des Kits
(`docker compose exec sovrel core-api addon ...`), aber weder Rust noch Node.js und ein
schreibgeschütztes Dateisystem, also baue und packe Add-ons auf einem anderen Rechner.

## Zugriffskontrolle

States, ihre Regeln und Berechtigungen sowie Gruppen werden unter
**Admin → Zugriffskontrolle** verwaltet (braucht `admin.states.manage`). Nach welchen ESI-Kategorien Piloten gefragt werden,
wird unter **Admin → Organisation** festgelegt (die Stufe jeder Kategorie), nicht an einem State. Regelziele werden über ihren exakten
Ingame-Namen gefunden (zum Beispiel `Example Alliance.`, mit dem Punkt). Jede Änderung wird ins Audit-Log geschrieben,
mit wer sie gemacht hat und von welcher IP, und Piloten wechseln innerhalb von Sekunden in ihren neuen State.

Piloten treten Gruppen unter **Gruppen & SIGs** bei:

| Art | Wie Piloten hineinkommen |
|---|---|
| Offen | Direkt beitreten, wenn ihr State berechtigt ist |
| Auf Anfrage | Anfragen; ein Gruppenverwalter genehmigt oder lehnt in **Manage** ab |
| Nur auf Einladung | Für Nichtmitglieder verborgen; Verwalter fügen Piloten per Charaktername hinzu |

Nur Admins (`admin.states.manage`) machen jemanden zum Gruppenverwalter oder entziehen das. `groups.members.manage`
kann Mitglieder jeder Gruppe hinzufügen und entfernen; ein Gruppenverwalter kann das für seine eigene Gruppe.
Keiner von beiden kann eine Gruppe vergeben, die eine Berechtigung trägt, die er selbst nicht hat. Nur ein Superadmin kann
die Mitgliedschaft eines Superadmins ändern oder die einer Gruppe, die `admin.states.manage` gewährt.

Ein **Mitglieds-State** hat eine Corporation- oder Allianzregel. Guest (der Standard) und Blue (ein State,
dessen Regeln nur Standings oder eine Fraktion sind) sind Nicht-Mitglieds-States.

Die Mitgliedschaft folgt drei Regeln:

- Eine **manuelle Aufnahme** (aus Manage oder aus dem Kontobereich, einschließlich „add anyway“, wenn der
  State des Piloten nicht berechtigt ist) bleibt, wenn der Pilot von einem Mitglieds-State in einen anderen wechselt
  und wenn jemand die erlaubten States der Gruppe ändert. Sie wird entfernt, wenn der Pilot aus einem
  Mitglieds-State in einen Nicht-Mitglieds-State fällt. Jede dieser Entfernungen wird im Audit-Log mit dem Grund
  `left organization` protokolliert, und der Discord-Rollenabgleich wird in derselben Änderung eingereiht.
- Eine **automatische** Mitgliedschaft (ein offener Beitritt, eine genehmigte Anfrage oder eine Zeile aus der Zeit vor der
  manuellen Mitgliedschaft) wird entfernt, wenn der State des Piloten nicht mehr berechtigt ist. Diese Entfernung wird
  im Audit-Log mit dem Grund `state_not_eligible` protokolliert.
- Eine **manuelle Entfernung** sperrt den Piloten für einen erneuten Beitritt oder die Genehmigung einer Anfrage,
  bis ein Verwalter ihn wieder hinzufügt. Die Organisation zu verlassen schreibt diese Sperre nicht.

`states.members.manage` (und `admin.states.manage`) kann den State eines Piloten erzwingen, mit optionalem
Grund und optionalem Ablauf. Die Neuprüfung der Zugehörigkeit behält diesen State. Fällt die Zugehörigkeit selbst
in einen Nicht-Mitglieds-State, wird eine Nicht-Mitglieds-Übersteuerung vorzeitig aufgehoben und mit dem Grund
`left organization` protokolliert. Eine Übersteuerung, die einen Mitglieds-State erzwingt, bleibt, und eine Audit-Zeile markiert,
dass sie den Piloten hält, nachdem er gegangen ist. Die Übersteuerung aufzuheben oder ablaufen zu lassen bringt
den Piloten zurück in die automatische Auswertung.
Dieselbe Vergaberegel gilt: Du kannst keinen State erzwingen, der eine Berechtigung trägt, die du nicht hast,
und nur ein Superadmin kann einen State erzwingen, der `admin.states.manage` gewährt, oder den State eines
Superadmins ändern. Der erzwungene State wird auf der State-Seite und im Kontobereich angezeigt.

- **Superadmin** umgeht alles. Beschränke das auf zwei oder drei vertrauenswürdige Personen. Ein Superadmin ernennt
  oder entzieht andere unter **Admin → Benutzer**; niemand kann dort seinen eigenen Superadmin entfernen.
- Der allererste Superadmin muss in der Datenbank angelegt werden:
  `UPDATE accounts SET is_superadmin = TRUE WHERE id = (SELECT account_id FROM characters WHERE character_name = '<name>');`
- Jede Statusänderung wird in die Tabelle `audit_logs` geschrieben. Ein Datenbank-Trigger blockiert Änderungen und
  Löschungen bestehender Zeilen, das Log kann also nur wachsen. Lies es unter **Admin → Audit-Log**.

## Benutzer

**Admin → Benutzer** listet jedes Konto, durchsuchbar nach jedem seiner Charaktere (auch Twinks), mit
Filtern für State, Gruppe, Token-Probleme, Standard-State, kein Discord und Superadmins. 50 Konten
pro Seite.

| Berechtigung | Gibt |
|---|---|
| `admin.users.view` | Das Verzeichnis und jeden Kontobereich, nur lesend |
| `admin.users.manage` | Die Aktionen unten (und die Ansicht) |
| `admin.audit.view` | **Admin → Audit-Log** |
| `groups.members.manage` | Mitglieder jeder Gruppe hinzufügen und entfernen |
| `states.members.manage` | Den State eines Piloten erzwingen oder aufheben |

Ein Kontobereich zeigt:
- seine Charaktere, mit Token-Status, Organisations-Scopes, die EVE nicht gewährt hat, und abgeschalteten Kategorien
- seinen State und die Regel, die ihn vergeben hat
- seine Gruppen und offenen Anfragen
- seine Discord-Verknüpfung und den letzten Abgleichfehler
- aktive Sitzungen und die letzte Anmeldung
- seinen Verlauf aus dem Audit-Log

**Aktionen**, jeweils mit dem Ausführenden ins Audit-Log geschrieben:
- den Main ändern (State, Gruppen und Startseiten folgen)
- zu einer Gruppe hinzufügen oder daraus entfernen (nur Gruppen, denen sein State beitreten darf; eine manuelle Aufnahme bleibt, wenn sich der State später ändert)
- einen State erzwingen oder diese Übersteuerung aufheben, wenn das Konto auch `states.members.manage` oder `admin.states.manage` hat
- den State jetzt neu prüfen
- Discord neu abgleichen
- überall abmelden

Piloten können ihren Main auch selbst unter **Charaktere → Make main** ändern.

Die Blacklist liegt unter **Admin → Sperrliste**: Charaktere auf der Blacklist können sich nicht anmelden.

## Audit-Log

**Admin → Audit-Log** zeigt jeden Eintrag, neueste zuerst, 50 pro Seite. Filtere nach Aktion (oder jeder
Aktion einer Art, etwa allen Gruppenaktionen), nach Datum, nach Text in den IDs und Details oder nach
Konto. Aus einem Kontobereich öffnet **Full history** das Log gefiltert auf dieses Konto. Dieser
Filter umfasst, was mit ihm gemacht wurde, was es getan hat, seine Charaktere und Gruppenänderungen, die es betreffen.
Einträge, deren Akteur als „Sovrel“ erscheint, stammen von Sovrel selbst oder von einem Konto, das inzwischen
gelöscht wurde.

## Admin-MFA (Passkeys und Authenticator-App)

**Sicherheit** (unter Persönlich) lässt jeden einen zweiten Faktor zu seinem Konto hinzufügen:

- **Passkeys und Sicherheitsschlüssel:** ein YubiKey oder ein anderer Schlüssel, Windows Hello, Touch ID oder ein Passkey
  in einem Handy oder Passwort-Manager. Braucht Sovrel über https (`PUBLIC_URL`); einfaches `http://localhost`
  funktioniert für die Entwicklung.
- **Authenticator-App:** ein 6-stelliger Code (Aegis, Google Authenticator, 1Password und so weiter). Das
  Secret ist mit dem Vault-Schlüssel versiegelt, wie ESI-Tokens.

Vor einer gefährlichen Änderung bittet Sovrel die Person, mit einem Faktor zu bestätigen, und die Bestätigung
gilt 5 Minuten für diese Browser-Sitzung. Die Prüfung passiert auf dem Server: Die API antwortet
`401 step_up_required:<level>:<action>`, und die Web-App zeigt einen Dialog „Confirm it's you“.

| Braucht einen Passkey oder Sicherheitsschlüssel | Braucht einen beliebigen Faktor |
|---|---|
| Superadmin vergeben oder entziehen | Auf die Blacklist setzen und davon nehmen (Konten und Einträge) |
| Tunnel einrichten und entfernen | Den Discord-Webhook und den Link zur Allianztabelle |
| Rotation von OIDC-Signaturschlüssel und Client-Secret | Einen OIDC-Client löschen |
| Notfall-Widerruf jeder ESI-Freigabe | Die Scope-Kategorien der Organisation |
| **Require MFA for admin actions** ein- oder ausschalten | Eigene Faktoren hinzufügen oder entfernen (sobald du einen hast; einen Passkey, sobald du einen Passkey hast) |

**Der erste Faktor** braucht eine frische EVE-Anmeldung: Liegt die letzte mehr als 10 Minuten zurück,
melde dich ab, wieder an und füge ihn sofort hinzu. Das hindert jemanden mit einer kopierten Sitzung daran,
seinen eigenen Faktor hinzuzufügen.

**Einführung.** Anfangs wird jemand ohne Faktor nicht aufgehalten; Superadmins sehen ein Erinnerungs-
banner. Halte diese Phase kurz: Solange der Schalter aus ist, stehen die Step-up-Aktionen einer kopierten
Sitzung von jedem ohne Faktor offen. Sobald jeder Admin einen Faktor hinzugefügt hat (Superadmins einen Passkey),
schaltet ein Superadmin **Sicherheit → Require MFA for admin actions** ein (gespeichert als `admin_mfa_required`).
Ab dann wird jedem ohne den passenden Faktor diese Aktionen verweigert, auch Blacklist-
Verwaltern und OIDC-Admins, und ein Superadmin kann seinen letzten Faktor nicht entfernen.

**Fünf falsche Codes oder Schlüssel in 15 Minuten** sperren die Bestätigungen dieses Kontos für 15 Minuten
(`mfa.locked` im Audit-Log). Die Sperre löst sich von selbst.

**Alle Schlüssel verloren?** Entferne auf dem Server die Faktoren dieses Kontos über den Namen seines Main-Charakters:

```bash
docker compose exec sovrel core-api mfa-reset "Main Character Name"
```

Das schreibt `mfa.reset` ins Audit-Log. Die Person meldet sich dann erneut mit EVE an und fügt einen neuen
Faktor hinzu. Prüfe, wer fragt, bevor du das ausführst: Es ist der Weg an der MFA dieses Kontos vorbei.

Audit-Log-Einträge: `mfa.enrolled`, `mfa.removed`, `mfa.step_up` (mit der Aktion, für die er war),
`mfa.locked`, `mfa.counter_regressed` (der Zähler eines Sicherheitsschlüssels ging rückwärts: möglicherweise ein
geklonter Schlüssel; entferne diesen Schlüssel), `mfa.required_changed` und `mfa.reset`.

## Lokales Admin-Konto

Ein optionaler Superadmin, der sich ohne EVE anmeldet, für den Fall, dass die EVE-Anmeldung ausfällt oder sich kein EVE-
Superadmin anmelden kann. Es gibt keinen, bis du einen anlegst. Er hat keine Charaktere, kann Discord nicht
verknüpfen, sich nicht bei externen Apps anmelden und erscheint nicht unter Benutzer. Er kann jede Admin-
Seite öffnen, und jede seiner Aktionen steht unter seinem Benutzernamen im Audit-Log.

Leg ihn auf dem Server an (einer pro Installation):

```bash
docker compose exec sovrel core-api admin init
```

Er fragt nach einem Benutzernamen und einem Passwort (mindestens 15 Zeichen), zeigt einen QR-Code für eine
Authenticator-App, prüft einen Code aus der App und gibt dann zehn Wiederherstellungscodes aus. Bewahre die
Wiederherstellungscodes offline auf, getrennt vom Passwort: Sie werden einmal angezeigt. `PUBLIC_URL` muss
`https` sein (oder eine Loopback-Adresse bei einer Testinstallation).

Melde dich unter `/admin-login` mit Benutzername, Passwort und einem Code aus der App an. Ein Wiederherstellungscode
funktioniert anstelle des App-Codes, jeder einmal; diese Sitzung kann nur einen neuen Passkey oder
Authenticator unter **Sicherheit** hinzufügen, bis sie das getan hat. Sitzungen halten höchstens 8 Stunden und enden nach
15 Minuten Untätigkeit. Jede Admin-Aktion, die einen zweiten Faktor verlangt, verlangt ihn auch vom lokalen Konto,
ohne Schonfrist. **Sicherheit** erzeugt auch neue Wiederherstellungscodes (die alten funktionieren dann nicht mehr).

Fünf fehlgeschlagene Anmeldungen für einen Benutzernamen oder zwanzig von einer Adresse in 15 Minuten sperren die Anmeldung für
15 Minuten. Die Seite zeigt in beiden Fällen dieselbe Meldung.

Auf dem Server:

| Befehl | Was er tut |
|---|---|
| `core-api admin status` | Zeigt das Konto, seine Faktoren und unbenutzte Wiederherstellungscodes |
| `core-api admin disable` | Sperrt die Anmeldung und beendet seine Sitzungen |
| `core-api admin enable` | Schaltet es wieder ein; fragt nach einem Code aus seiner Authenticator-App |
| `core-api admin password` | Setzt ein neues Passwort und beendet seine Sitzungen |
| `core-api admin reset-mfa` | Entfernt seine Passkeys und den Authenticator, erzeugt einen neuen Authenticator und neue Wiederherstellungscodes |
| `core-api admin recovery-codes` | Gibt neue Wiederherstellungscodes aus; die alten funktionieren nicht mehr |

Führe sie mit `docker compose exec sovrel …` aus. Wer diese Befehle ausführen kann, kann die Installation
übernehmen, genau wie jeder mit Datenbankzugriff. Audit-Log-Einträge: `local_admin.created`,
`.enabled`, `.disabled`, `.login`, `.recovery_used`, `.locked`, `.password_changed`,
`.mfa_reset` und `.recovery_codes`. Zeilen aus dem Serverbefehl zeigen „the server command line“
als Ausführenden.

## Tunnel

**Admin → Tunnel** (nur Superadmins) erstellt den Cloudflare-Tunnel und seinen DNS-Eintrag; siehe
[Installation, Option A](Installation.md#option-a-cloudflare-tunnel-no-open-ports).
`cloudflared` ist ein eigener Container. Diese Seite startet ihn nicht und zeigt nicht das
Log des Connectors.

- **Create** speichert das Cloudflare-API-Token, mit dem Vault-Schlüssel versiegelt, und zeigt das
  Connector-Token einmal, ohne es zu speichern. Trag das Connector-Token in
  `CLOUDFLARE_TUNNEL_TOKEN` ein und führe `docker compose up -d` aus. Der Dienst des öffentlichen Hostnamens ist
  `http://sovrel:8080`.
- **Change** verlegt den Tunnel auf einen anderen Hostnamen. Lass das Token leer, um das gespeicherte zu nutzen,
  oder füge ein neues Token ein, um es zu ersetzen (zum Beispiel nachdem du das Token bei Cloudflare erneuert hast). Kopiere
  das neue Connector-Token nach `CLOUDFLARE_TUNNEL_TOKEN`.
- **Remove** löscht den Tunnel und seinen DNS-Eintrag bei Cloudflare mit dem gespeicherten Token und
  löscht das gespeicherte Token. Lehnt Cloudflare einen Teil davon ab (eine Verbindung besteht noch oder das
  Token wurde widerrufen), listet die Seite, was von Hand zu löschen bleibt. Stopp zuerst den Connector
  mit `docker compose stop cloudflared`. Es gibt keinen Knopf, der den Connector aus
  Sovrel heraus abschaltet.
- **Den Vault-Schlüssel rotieren** zieht das gespeicherte API-Token beim Start von Sovrel auf den neuen Schlüssel um
  („Cloudflare API token re-sealed with the new vault key“ im Log). Wird der Schlüssel, mit dem es
  versiegelt war, vorher entfernt, fragt die Seite erneut nach dem Token.
- Starte den Connector mit `docker compose restart cloudflared` neu.

Jede Änderung steht im Audit-Log (`tunnel.*`). Ist `CLOUDFLARE_TUNNEL_TOKEN` gesetzt (das Connector-
Token, die lange Zeichenkette `eyJ...`, nicht die Tunnel-ID), bleibt die Seite schreibgeschützt; ändere den
Tunnel dann im Cloudflare-Dashboard. Der Dienst des öffentlichen Hostnamens muss
`http://sovrel:8080` sein.

## Notfall-Widerruf

**Admin → Notfall** (Berechtigung `admin.emergency.revoke`; ein Superadmin hat sie ohne
Vergabe) widerruft ESI-Refresh-Tokens bei CCP, löscht den gespeicherten Geheimtext, beendet jede Sovrel-
Sitzung und jedes OIDC-Access- und -Refresh-Token und kann den Wartungsmodus einschalten. Die
Bestätigungsphrase steht auf der Seite. Ein einzelner Pilot kann von derselben Seite aus widerrufen werden, und einen Piloten
zu bannen führt den Widerruf dieses Piloten aus, bevor das lokale Token gelöscht wird. Siehe
[das Notfall-Runbook](../security/incident-runbook.md). Access-Tokens, die CCP bereits ausgestellt hat,
funktionieren noch etwa 20 Minuten. Eine Zeile, die bei CCP scheitert, wird hier trotzdem gelöscht und kann also nicht
erneut versucht werden; setze die EVE-Anwendung zurück, wenn diese Freigaben sterben müssen.

**Verbunden, aber die Seite zeigt einen Fehler:** Prüfe, dass `PUBLIC_URL` die Adresse des Tunnels ist (die
Seite warnt, wenn nicht) und dass kein anderer Tunnel in deinem Cloudflare-Konto denselben Hostnamen bedient.
