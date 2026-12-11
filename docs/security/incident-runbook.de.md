<!-- Übersetzung von incident-runbook.md (Entwurf, noch nicht von Muttersprachlern geprüft). Bei Änderungen an incident-runbook.md bitte hier nachziehen. -->

# Notfallplan

Was zu tun ist, wenn der Vault-Schlüssel, die Datenbank oder eine Admin-Session kopiert worden
sein könnte. Sovrel speichert das EVE-SSO-Refresh-Token jedes Piloten. Schon eines davon, die
Datenbank, `VAULT_MASTER_KEYS` oder eine aktive Admin-Session, reicht, um Mails, Wallets und
Aufenthaltsorte zu lesen, bis die Freigaben bei CCP widerrufen sind.

Das ist die Notbremse für durchgesickerte ESI-Tokens. Sie ersetzt nicht, `VAULT_MASTER_KEYS` oder
die Datenbankpasswörter zu wechseln, sobald die Kopie eingedämmt ist.

## Was die Notbremse tut

**Admin → Notfall**, oder `POST /api/v1/admin/emergency`. Der Aufrufer braucht
`admin.emergency.revoke`. Ein Superadmin hat das auch ohne Zuweisung. Die Anfrage muss von
derselben Herkunft kommen, und der Body muss die Bestätigungsphrase genau enthalten:

```json
{ "confirm": "REVOKE ALL ESI GRANTS", "maintenance": true }
```

`maintenance` heißt „Wartungsmodus anlassen, wenn CCP fertig ist“. Ein Widerruf für alle Piloten
schaltet den Wartungsmodus in jedem Fall ein, für die ganze CCP-Schleife, damit eine neue
Anmeldung kein Token erzeugen kann, das die Löschung schon verpasst hat. Ohne Häkchen wird er
ausgeschaltet, wenn die Schleife fertig ist.

Der Reihe nach:

1. Jedes gespeicherte Refresh-Token wird in den Speicher entschlüsselt. An CCP wird noch nichts
   gesendet.
2. Eine Datenbanktransaktion schaltet den Wartungsmodus ein (bei einem Widerruf für alle
   Piloten), ersetzt jeden Chiffretext durch ein einzelnes Null-Byte, löscht die Sessions,
   widerruft OIDC-Access- und Refresh-Tokens und schreibt die zusammenfassende Audit-Zeile. Die
   Löschung läuft als letzte Anweisung noch einmal, sodass auch eine Anmeldung gelöscht wird, die
   während der offenen Transaktion festgeschrieben wurde. Scheitert das Einfügen in die
   Audit-Tabelle, wird das geloggt, und die Notbremse wird trotzdem festgeschrieben: Sessions
   dürfen nicht am Leben bleiben, weil die Audit-Tabelle eine Zeile abgelehnt hat.
3. Der Handler antwortet mit 202. Die Seite zeigt den Job (`total`, `done`, `failed`).
4. Eine Hintergrundaufgabe schickt jedes Token aus dem Speicher an CCP
   (`EVE_REVOKE_URL`, standardmäßig `https://login.eveonline.com/v2/oauth/revoke`), mit Abstand
   und Wiederholungen, und schreibt pro Charakter eine Audit-Zeile
   `emergency.character_revoked`. Der Widerruf irgendeines Refresh-Tokens beendet die ganze
   Freigabe dieses Charakters für diese EVE-Anwendung.

Ein gescheiterter Widerruf bei CCP kann nicht wiederholt werden. Der Chiffretext ist schon weg,
Sovrel hat das Refresh-Token also nicht mehr, um es zu senden. Setze das Secret der
EVE-Anwendung unter <https://developers.eveonline.com> zurück oder wechsle es. Tu das bei einem
echten Vorfall sowieso: Es beendet Freigaben, die diese Aktion nicht widerrufen konnte,
einschließlich bereits ausgestellter Access-Tokens (die sonst noch etwa 20 Minuten
funktionieren). Startet der Prozess neu, während der Job `running` ist, wird der Job als
`interrupted` markiert, und die restlichen Aufrufe werden aus demselben Grund nicht fortgesetzt.

Ist ein Discord-Webhook für Warnungen aus Hintergrundprüfungen eingerichtet, wird eine Nachricht
gepostet, wenn die lokale Notbremse festgeschrieben ist. Erwähnungen sind aus. Ein fehlender
Webhook lässt die Aktion nicht scheitern.

Access-Tokens, die CCP schon ausgestellt hat, funktionieren weiter, bis sie ablaufen, etwa 20
Minuten. Der Widerruf verkürzt das nicht.

## Ein Pilot

`POST /api/v1/admin/users/<account id>/revoke-esi` mit `{ "confirm": "REVOKE ESI GRANTS" }`.
Dieselbe Berechtigung und dieselbe Herkunftsprüfung. Andere Piloten bleiben unberührt.

Das Sperren eines Piloten entschlüsselt zuerst, schreibt die Sperre zusammen mit der Löschung,
dem Löschen der Sessions und dem OIDC-Widerruf fest und benachrichtigt dann CCP aus dem Speicher.
Tu das, **bevor** du ein Konto löschst. `DELETE FROM accounts` zerstört den Chiffretext, und CCP
kann danach nicht mehr benachrichtigt werden.

## Wartungsmodus

`PUT /api/v1/admin/emergency/maintenance` mit `{ "enabled": true, "confirm": "ENABLE MAINTENANCE" }`
oder `DISABLE MAINTENANCE`. Solange er an ist, bekommen Piloten auf der API 503. Der Callback
bleibt erreichbar, damit sich jemand anmelden und ihn ausschalten kann, aber nur ein Superadmin
oder jemand mit `admin.emergency.revoke` darf diese Anmeldung abschließen. Alle anderen werden
abgewiesen, und Sovrel speichert für sie kein Token und keine Session.

Der Schalter steht in `system_config` (`maintenance`). Er bleibt nach einem Neustart an, bis ihn
jemand ausschaltet.

## Wenn der Widerruf bei CCP scheitert

Die Zahl `failed` des Jobs sind die Charaktere, die CCP nicht angenommen hat. Diese Freigaben
funktionieren bei CCP vielleicht noch. Sie können aus Sovrel nicht wiederholt werden: Die lokale
Kopie wurde vor dem Aufruf gelöscht, absichtlich, damit eine verlorene Anfrage die Tokens nicht
in der Datenbank zurücklassen kann.

Setze das Secret der EVE-Anwendung unter <https://developers.eveonline.com> zurück oder wechsle
es. Tu das bei einem echten Vorfall auch dann, wenn jede Zeile geklappt hat. Aktualisiere
`EVE_CLIENT_ID` und `EVE_CLIENT_SECRET` und setze den Callback auf `PUBLIC_URL/sso/callback`.
Piloten melden sich neu an, was neue Freigaben erzeugt. Diese Anmeldung fragt nur Identität und
Corporation-Rollen an; andere Kategorien teilen Piloten wieder auf den Seiten, die sie brauchen.

Solange der Wartungsmodus an ist, können nur ein Superadmin oder jemand mit
`admin.emergency.revoke` die Anmeldung abschließen. Der Callback aller anderen wird abgewiesen
und speichert kein Token und keine Session.

Ist `EVE_CLIENT_ID` leer, weigert sich der Massenwiderruf, irgendetwas zu löschen, damit die
Tokens widerrufen werden können, sobald die Client-ID gesetzt ist.

## Nach dem Widerruf

1. Behandle `VAULT_MASTER_KEYS` als kompromittiert. Erzeuge einen neuen Schlüssel, stell ihn vor
   den alten (`2:<hex>,1:<old hex>`), damit vorhandener Chiffretext, der nicht gelöscht wurde,
   noch geöffnet werden kann, und entferne den alten Schlüssel erst, wenn jedes verbleibende
   Geheimnis neu versiegelt ist. Gelöschte ESI-Tokens brauchen den alten Schlüssel nicht.
2. Wechsle `POSTGRES_PASSWORD`, `POSTGRES_APP_PASSWORD` und das Discord-Bot-Token. PostgreSQL
   behält die Passwörter, mit denen es angelegt wurde, also ändere das Passwort jeder Rolle in
   der Datenbank (`docker compose exec postgres psql -U sovrel_owner -d sovrel`, dann
   `ALTER ROLE sovrel_owner PASSWORD '…';` und `ALTER ROLE sovrel_app PASSWORD '…';`) und in
   `.env`, und führe dann `docker compose up -d` aus. Sovrel speichert das Cloudflare-API-Token
   mit dem Vault-Schlüssel versiegelt, behandle es also als kopiert: Erneuere es bei Cloudflare
   und füge das neue unter Admin → Tunnel ein (**Change**). Das Connector-Token wird nicht
   gespeichert; ersetze `CLOUDFLARE_TUNNEL_TOKEN`, wenn es kopiert worden sein könnte.
3. Prüfe, dass das Audit-Log `emergency.revoke` und pro Charakter ein
   `emergency.character_revoked` enthält.
4. Sag den Piloten, dass sie sich neu anmelden sollen. Sag ihnen, dass die vorherige
   EVE-Freigabe widerrufen wurde.
5. Schalte den Wartungsmodus aus, wenn die Anmeldung funktioniert.

## Tunnel-Connector

`cloudflared` ist ein eigener Container. Er hat `CLOUDFLARE_TUNNEL_TOKEN` und keinen
Vault-Schlüssel. Ein Fehler im Connector kann `VAULT_MASTER_KEYS` oder `DATABASE_URL` nicht
lesen. Starte ihn mit `docker compose restart cloudflared` neu. Der Dienst des öffentlichen
Hostnamens ist `http://sovrel:8080`.

Das Upgrade einer Installation, die noch das alte Netzwerk `<project>_sovrel` auf
`172.31.250.0/24` hat, lässt `docker compose up` mit `Pool overlaps with other one on this
address space` scheitern. Das Edge-Netzwerk nutzt dieses Subnetz. Führe `docker compose down`
aus, dann `docker network rm <project>_sovrel` (`sovrel_sovrel` mit dem Projektnamen aus der
Compose-Datei), dann `docker compose up -d`.
