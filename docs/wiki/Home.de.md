<!-- Übersetzung von Home.md (Entwurf, noch nicht von Muttersprachlern geprüft). Bei Änderungen an Home.md bitte hier nachziehen. -->

# Sovrel IT-Wiki

Für alle, die Sovrel für eine Allianz oder Corporation installieren und betreiben. Piloten
brauchen nichts davon; sie melden sich einfach mit EVE Online an.

## Hier anfangen

| Ich möchte … | Lesen |
|---|---|
| Prüfen, ob mein Server Sovrel ausführen kann | [Voraussetzungen](Requirements.md) |
| Sovrel zum ersten Mal installieren | [Installation](Installation.md) |
| Eine Einstellung nachschlagen | [Konfiguration](Configuration.md) |
| Aktualisieren, sichern, Schlüssel wechseln, Logs lesen | [Betrieb](Operations.md) |
| Etwas reparieren, das nicht funktioniert | [Fehlerbehebung](Troubleshooting.md) |
| Auf Discord oder GitHub um Hilfe bitten | [Hilfe bekommen](Getting-Help.md) |
| Sehen, was Piloten, Leiter und Admins tun | [Sovrel benutzen](Using-Sovrel.md) |
| Auf ein Datenleck oder gestohlene Zugangsdaten reagieren | [Notfallplan](../security/incident-runbook.md) |
| Sehen, wie die Teile zusammenpassen | [Architektur](Architecture.md) |
| Sovrel bauen oder am Code arbeiten | [Entwicklung](Development.md) |
| Eine andere App anbinden (Anmeldung, Lese-API, ESI) | [Apps anbinden](Connecting-Apps.md) |
| Ein Add-on schreiben | [Add-ons schreiben](Writing-Add-ons.md) |
| Sehen, was der optionale Nutzungsbericht sendet | [Telemetrie](Telemetry.md) |

## Was Sovrel ist, in einem Absatz

Sovrel ist ein Serverprogramm (`core-api`) plus eine PostgreSQL-Datenbank, die zusammen mit
Docker Compose laufen. Piloten melden sich über das SSO von EVE Online an. Sovrel speichert ihre
Charaktere und verschlüsselten ESI-Tokens, ermittelt, worauf jedes Konto zugreifen darf, und
liefert die Weboberfläche aus demselben Programm aus. Es gibt also keinen separaten Webserver
und keinen Worker-Prozess. Compose startet außerdem einen täglichen Backup-Dienst und optional
Caddy oder einen Cloudflare-Tunnel-Connector für HTTPS. Sovrel spricht mit vier Diensten von
CCP: EVE SSO, ESI, dem statischen Datenexport (SDE) und dem Bildserver. Discord und der
Cloudflare Tunnel sind optional.

```text
 Pilots' browsers ──HTTPS──> [ Caddy / Cloudflare Tunnel / your proxy ] ──HTTP──> sovrel :8080 ──> postgres
                                                                                     │
                                            login.eveonline.com, esi.evetech.net, sde.evetech.net
```

## Welche Version

Diese Seiten folgen dem Branch `main`. Was sich in jedem Release geändert hat und wie du darauf
aktualisierst, steht im [Changelog](https://github.com/Thrainkrilleve/Sovrel/blob/main/CHANGELOG.md).

## Konventionen auf diesen Seiten

- Befehle stehen für **Linux** (bash) und **Windows** (PowerShell) dort, wo sie sich
  unterscheiden.
- `<like-this>` heißt „durch deinen Wert ersetzen“.
- Alles, was als **Geheim** markiert ist, darf nie in Discord, ein Ticket oder einen Screenshot.
