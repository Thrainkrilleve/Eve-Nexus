<!-- Übersetzung von Getting-Help.md (Entwurf, noch nicht von Muttersprachlern geprüft). Bei Änderungen an Getting-Help.md bitte hier nachziehen. -->

# Hilfe bekommen

## Bevor du fragst

1. Suche in der [Fehlerbehebung](Troubleshooting.md) nach dem genauen Fehlertext.
2. Durchsuche das Discord-Hilfeforum und die [GitHub-Issues](https://github.com/Thrainkrilleve/Sovrel/issues?q=is%3Aissue). Vielleicht hat es schon jemand gelöst.
3. Schau auf <https://status.eveonline.com>. Wenn SSO oder ESI von CCP ausgefallen sind, kann Sovrel das nicht beheben.

## Auf Discord fragen

Poste im Forum **#sovrel-help**, **ein Beitrag pro Problem**, mit dieser Vorlage:

```
**What I was doing:**
(e.g. "first install, signing in for the first time")

**What happened:**
(exact error text or a screenshot — see "Never share" below)

**What I expected:**

**Setup:**
- Sovrel version: (shown on Admin → System Health, or the release tag you checked out)
- Image: (the `SOVREL_IMAGE` digest, if set)
- OS and Docker: (e.g. Ubuntu 24.04 with Docker Engine, Windows 11 with Docker Desktop)
- In front of Sovrel: (Cloudflare Tunnel / built-in Caddy / my own proxy / nothing)

**System Health:** (screenshot of Admin → System Health, if you can sign in)

**Log:** (the 20–30 lines around the error, see "Sharing logs safely")

**What I've tried:**
```

Wähle den passenden Tag (siehe [die Forum-Tags](#discord-help-section-setup)). Wenn das Problem
gelöst ist, antworte mit der Lösung und setze den Tag **solved**, damit die nächste Person die
Antwort findet.

## Ein GitHub-Issue eröffnen

Für einen Bug oder einen Feature-Wunsch eröffne ein Issue auf
[GitHub](https://github.com/Thrainkrilleve/Sovrel/issues/new/choose). Gib dieselben Angaben an wie
in der Discord-Vorlage oben. Issues sind öffentlich, also gilt die Liste „Niemals teilen“ unten.

Eine Sicherheitslücke gefunden? Eröffne kein Issue. Melde sie vertraulich, wie in der
[Sicherheitsrichtlinie](https://github.com/Thrainkrilleve/Sovrel/security/policy) beschrieben.

## Niemals teilen

Das sind **Geheimnisse**. Wer sie hat, kann sich als die Anwendung deiner Allianz ausgeben oder
die Daten von Piloten lesen:

- Die Datei `.env` oder irgendeine Zeile daraus
- `VAULT_MASTER_KEYS`
- `EVE_CLIENT_SECRET`
- `POSTGRES_PASSWORD` und `POSTGRES_APP_PASSWORD`
- `CLOUDFLARE_TUNNEL_TOKEN`, das Cloudflare-API-Token und die `DISCORD_*`-Geheimnisse
- Cookies (`sovrel_session`) oder alles, was aus den Entwicklertools des Browsers kopiert wurde
- Datenbank-Dumps oder Zeilen aus `esi_tokens`

Deine **Client ID** und deine **öffentliche URL** darfst du teilen.

Aus Versehen ein Geheimnis gepostet? Lösch die Nachricht und wechsle dann das Geheimnis: Erzeuge
den EVE Secret Key auf developers.eveonline.com neu, ändere das Datenbankpasswort oder wechsle
den Vault-Schlüssel ([Betrieb](Operations.md#rotating-the-vault-key)).

## Logs sicher teilen

Sovrel schreibt nie Geheimnisse oder Tokens ins Log. Es schreibt aber **Charakter-IDs** und
**IP-Adressen**. Für einen öffentlichen Kanal ersetze IPs durch `x.x.x.x`.

```bash
docker compose logs --no-color --since 15m sovrel | sed -E 's/[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+/x.x.x.x/g' > sovrel-log.txt
```

Unter Windows (PowerShell):

```powershell
docker compose logs --no-color --since 15m sovrel | ForEach-Object { $_ -replace '\d+\.\d+\.\d+\.\d+','x.x.x.x' } | Set-Content sovrel-log.txt
```

Für mehr Details schalte zuerst das Debug-Logging ein ([Betrieb → Logs](Operations.md#logs)),
stelle das Problem nach und sammle dann das Log.

## Ist es ein Bug?

| Es ist wahrscheinlich die **Konfiguration**, wenn … | Es ist wahrscheinlich ein **Bug**, wenn … |
|---|---|
| Es hat auf dieser Installation nie funktioniert | Es hat funktioniert und ist nach einem Upgrade ohne Konfigurationsänderung kaputtgegangen |
| Der Systemzustand zeigt eine Warnung | Das Log zeigt `ERROR` mit einer Datenbankmeldung, oder einen Absturz/Panic |
| Der Fehler steht in der Fehlerbehebung | Dieselben Schritte scheitern auf einer frischen Testinstallation |

Melde Bugs mit dem Tag **bug-report** oder als GitHub-Issue im Sovrel-Repository, mit derselben
Vorlage. Eine Absturz- oder Panic-Meldung ist das Nützlichste, was du mitschicken kannst.

## Was du erwarten kannst

Hilfe kommt von Freiwilligen. Ein klarer Beitrag mit ausgefüllter Vorlage wird zuerst
beantwortet. Bei etwas Dringendem („niemand in der Allianz kann sich anmelden“) schreib das in
den Titel und setze den Tag **urgent**.

---

## Einrichtung des Discord-Hilfebereichs

Für Server-Admins, die den Hilfebereich einrichten. Vorgeschlagener Aufbau:

**Kategorie: SOVREL SUPPORT**

| Kanal | Typ | Wer posten darf | Zweck |
|---|---|---|---|
| `#sovrel-announcements` | Ankündigungen | IT-Leitung | Releases, geplante Ausfälle, inkompatible Änderungen |
| `#sovrel-wiki` | Text, nur lesen | IT-Leitung | Angeheftete Links zu den Seiten dieses Wikis |
| `#sovrel-help` | **Forum** | Alle | Ein Beitrag pro Problem, mit der Vorlage oben |
| `#sovrel-it` | Text, privat | IT-Team | Abstimmung, und alles, was Geheimnisse betrifft |

**Forum-Tags für `#sovrel-help`** (Forum-Einstellungen → Tags, und einen Tag für neue Beiträge
verlangen):

`install` · `sign-in` · `names-data` · `proxy-network` · `upgrade` · `bug-report` · `question` · `urgent` · `solved`

**Forum-Einstellungen:**
- *Richtlinien für Beiträge:* die Vorlage und die Liste „Niemals teilen“ einfügen.
- *Standardlayout:* Listenansicht; *sortieren nach:* letzte Aktivität.
- *Automatisch archivieren:* nach 1 Woche ohne Aktivität.

**Angeheftet in `#sovrel-wiki`:** Links zu [Start](Home.md), [Installation](Installation.md),
[Fehlerbehebung](Troubleshooting.md) und dieser Seite. Sobald das Wiki veröffentlicht ist
(GitHub-Wiki oder die Sovrel-Seite), hefte die veröffentlichten URLs statt der Dateien im
Repository an.

**Rollen:** Gib `@Sovrel IT` die Aufgabe, `#sovrel-help` täglich zu sichten, `solved` zu setzen
und wiederkehrende Fragen in neue Einträge der Fehlerbehebung zu verwandeln.
