<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Übersetzung von Telemetry.md (Entwurf, noch nicht von Muttersprachlern geprüft). Bei Änderungen an Telemetry.md bitte hier nachziehen. -->

# Telemetrie: was Sovrel sendet

Sovrel kann dem Projekt einmal am Tag einen kleinen, anonymen Bericht schicken. Er hilft uns zu
sehen, wie viele Installationen laufen, welche Versionen sie nutzen und ob sie auf Fehler stoßen.

**Er ist aus, bis du ihn einschaltest.** Vorher wird nichts gesendet.

## Ein- oder ausschalten

**Systemzustand** → **Anonymous usage report** → **Send the daily report**. Nur ein Superadmin kann
das ändern, Sovrel fragt vorher nach deinem zweiten Faktor, und die Änderung wird ins
Audit-Log geschrieben. Dieselbe Karte zeigt den nächsten Bericht genau so, wie er gesendet würde.

Damit eine Installation ihn nie sendet, egal was der Schalter sagt, setze `TELEMETRY_URL=off`
(siehe [Konfiguration](Configuration.md)).

## Was der Bericht enthält

```json
{
  "schema": 1,
  "install_id": "5f0c6c1e-8a43-4f61-9d3c-2a7b9b4f2c11",
  "version": "0.4.0",
  "counts": {
    "server_errors": 0,
    "job_failures": 3,
    "jobs_dead_lettered": 0
  }
}
```

| Feld | Was es ist |
|---|---|
| `install_id` | Eine zufällige ID, die beim ersten Einschalten des Berichts erzeugt wird. Sie beruht auf nichts, was deine Installation betrifft. |
| `version` | Die Sovrel-Version, die du nutzt. |
| `server_errors` | Wie viele Anfragen seit dem letzten Bericht mit einem Serverfehler gescheitert sind. |
| `job_failures` | Wie viele Versuche von Hintergrundjobs seit dem letzten Bericht gescheitert sind. |
| `jobs_dead_lettered` | Wie viele Hintergrundjobs in den letzten 24 Stunden nach allen Wiederholungen aufgegeben haben. |

Das ist alles. Keine Domain, keine Allianz-, Corporation-, Charakter- oder Mitgliederdaten und
kein Fehlertext. Die Anfrage trägt den User-Agent `Sovrel-telemetry`, nicht deine `PUBLIC_URL`.

## Wohin er geht

An den Empfänger des Projekts unter `https://telemetry.thrainkrill.space/v1/report`, einen
kleinen Cloudflare Worker, dessen Code in diesem Repository liegt (`telemetry/worker/`). Er
speichert eine Zeile pro Installation und Tag und speichert nie IP-Adressen. Berichte, die älter
als ein Jahr sind, werden gelöscht.

## Update-Prüfung

Getrennt vom Bericht und standardmäßig an: Einmal am Tag fragt Sovrel GitHub, welches
Sovrel-Release das neueste ist (`api.github.com/repos/Thrainkrilleve/Sovrel/releases/latest`).
Der **Systemzustand** zeigt die Version dieses Servers und, falls es eines gibt, ein neueres Release mit
einem Link zu seinen Release Notes.

Die Anfrage sendet nichts über deine Installation: keine ID, Version, Domain oder
Mitgliederdaten. Ihr User-Agent ist `Sovrel-update-check`. GitHub sieht die IP-Adresse deines
Servers, wie bei jedem Download. Die Antwort wird nur im Speicher gehalten. Setze
`UPDATE_CHECK=off`, um sie abzuschalten.
