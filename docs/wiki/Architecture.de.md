<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Übersetzung von Architecture.md (Entwurf, noch nicht von Muttersprachlern geprüft). Bei Änderungen an Architecture.md bitte hier nachziehen. -->

# Architektur

Wie Sovrel aufgebaut ist: die Teile, wie eine Anfrage durch sie läuft und wo Daten liegen. Die
Sicherheitsseite desselben Bildes steht im
[Bedrohungsmodell](https://github.com/Thrainkrilleve/Sovrel/blob/main/docs/security/threat-model.md)
auf GitHub.

## Die Teile

```
 Browser ──HTTPS──► edge (Caddy / Cloudflare Tunnel / your proxy) ────────HTTP──► core-api
                                                                                     │
                     ┌───────────────────────────────────────────────────────────────┤
                     ▼                    ▼                     ▼                     ▼
                PostgreSQL 18     EVE SSO, ESI, SDE        Discord API      telemetry receiver
                                  (CCP)                    (optional)       (opt-in, off by default)
```

| Teil | Was es ist |
|---|---|
| `core-api` | Ein Rust-Programm (Axum auf Tokio). Es liefert die JSON-API unter `/api/v1`, die Anmeldeabläufe unter `/sso` und `/discord`, den OIDC-Provider und die Web-App selbst aus. Es führt auch die Hintergrund-Worker aus. |
| Web-App | React 19 + Vite + Tailwind 4, gebaut nach `web/dist` und beim Kompilieren in das Binary `core-api` eingebettet. Es gibt keinen separaten Webserver. |
| PostgreSQL | Der einzige Zustand. Schemaänderungen sind SQLx-Migrationen in `migrations/`, die beim Start angewendet werden. |
| Crate `esi-engine` | Der ESI-Client (ETag-Cache, Rate Limits, Fehlerbudget), die Job-Queue, der Importer für die statischen Daten (SDE) und die Namensauflösung. |
| Crate `shared-models` | Typen, die die Crates gemeinsam nutzen. |
| `cloudflared` | Compose-Dienst, der den Cloudflare-Tunnel-Connector nur mit seinem Connector-Token ausführt. Er sitzt im Edge-Netzwerk und kann PostgreSQL nicht erreichen. Admin → Tunnel kann den Tunnel bei Cloudflare anlegen; es startet oder stoppt diesen Container nicht. |
| `caddy` | Optionaler Compose-Dienst (`--profile caddy`), der ein Zertifikat holt und HTTPS an `core-api` weiterleitet. |
| `backup` | Compose-Dienst, der die Datenbank jeden Tag sichert, jeden Dump prüft und alte löscht. |

## Eine Anfrage

1. Die Edge beendet TLS und leitet an `core-api` weiter. Weiterleitungs-Header werden nur von
   Gegenstellen akzeptiert, die in `TRUSTED_PROXIES` stehen (oder aus den Bereichen von
   Cloudflare, wenn `TRUST_CLOUDFLARE_IPS=true`).
2. Middleware fügt Sicherheits-Header hinzu (CSP, HSTS bei HTTPS, Framing-Verbot), wendet die
   Wartungssperre an und begrenzt die Anmelderate.
3. Der Session-Extractor liest das Cookie `sovrel_session`, sucht den SHA-256 seines Tokens und
   lädt das Konto mit seinen Berechtigungen. API-Routen verweigern standardmäßig: Jeder Handler
   verlangt eine benannte Berechtigung (`account.require("…")`), und gefährliche Admin-Aktionen
   verlangen zusätzlich einen frischen zweiten Faktor (Step-up).
4. Handler sprechen per SQLx mit PostgreSQL (nur parametrisierte Abfragen) und schreiben für
   alles, was Zugriffe ändert, eine Audit-Zeile in derselben Transaktion.

## Anmeldung und Zugriff

- Piloten melden sich mit EVE SSO an (OAuth 2.0 mit PKCE). Das zurückgegebene JWT wird gegen die
  veröffentlichten Schlüssel von CCP geprüft. Verknüpfte Twinks kommen zu dem Konto in der
  serverseitigen Session.
- Refresh-Tokens werden mit AES-256-GCM unter `VAULT_MASTER_KEYS` verschlüsselt (versioniert,
  damit Schlüssel gewechselt werden können) und an ihren Charakter gebunden.
- Die **State Engine** bestimmt den State jedes Kontos (member, ally, guest …) aus nach Priorität
  geordneten Regeln zu Corporation, Allianz, Standings und mehr. Gruppen und Discord-Rollen
  folgen daraus.
- Sovrel ist auch ein **OIDC-Provider**, sodass andere Allianz-Tools „Mit Sovrel anmelden“
  nutzen können, statt eine eigene EVE-Anwendung zu halten.

## Hintergrundarbeit

`core-api` führt neben dem Webserver drei Schleifen aus, alle im selben Prozess:

- einen **Scheduler**, der alle paar Minuten regelmäßige Durchläufe einreiht
  (Zugehörigkeitsprüfungen, Token-Aktualisierung, Kontakte, Corporation- und Wallet-Daten,
  Discord-Abgleich);
- einen **Worker**, der Jobs in Prioritätsreihenfolge aus der Tabelle `background_jobs` holt,
  Fehlschläge mit Backoff wiederholt und einen Job nach dem letzten Versuch als Dead Letter
  ablegt;
- einen **Janitor**, der Jobs freigibt, deren Worker gestorben ist, und alte Dead Letters
  entfernt.

Die Queue liegt in PostgreSQL, es muss also kein Message Broker laufen. Mehr als ein `core-api`
gegen dieselbe Datenbank laufen zu lassen, wird noch nicht unterstützt (Rate-Limit- und
Cache-Zustand gelten pro Prozess).

## Daten

| Daten | Wo | Hinweise |
|---|---|---|
| Konten, Charaktere, States, Gruppen | PostgreSQL | |
| ESI-Refresh-Tokens und andere Geheimnisse | PostgreSQL, versiegelt | AES-256-GCM; ein CHECK-Constraint lehnt unversiegelte Geheimnisse ab |
| Sessions | PostgreSQL | Nur der SHA-256 jedes Tokens |
| Charakterübersichten und Corp-Daten | PostgreSQL | Von den Hintergrunddurchläufen aktualisiert |
| Audit-Log | PostgreSQL | Für die Datenbankrolle der API nur anhängbar |
| In der Oberfläche geänderte Einstellungen | Tabelle `system_config` | Umgebungsvariablen decken den Rest ab ([Konfiguration](Configuration.md)) |

## Externe Dienste

| Dienst | Wofür | Erforderlich |
|---|---|---|
| EVE SSO, ESI, SDE, Bildserver (CCP) | Anmeldung und alle EVE-Daten | Ja |
| Discord | Abgleich von Rollen und Nicknames | Nein |
| Cloudflare | Eingebauter Tunnel | Nein |
| Telemetrie-Empfänger | Optionaler täglicher Nutzungsbericht ([Telemetrie](Telemetry.md)) | Nein, standardmäßig aus |

## Wo du mehr liest

- Code-Aufbau und wie man baut: [Entwicklung](Development.md).
- Design-Notizen zu einzelnen Funktionen: [`docs/design/`](https://github.com/Thrainkrilleve/Sovrel/tree/main/docs/design)
  auf GitHub.
- Sicherheitsgrenzen, Cookies und bekannte Lücken: [Bedrohungsmodell](https://github.com/Thrainkrilleve/Sovrel/blob/main/docs/security/threat-model.md).
