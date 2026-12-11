<!-- Übersetzung von Requirements.md (Entwurf, noch nicht von Muttersprachlern geprüft). Bei Änderungen an Requirements.md bitte hier nachziehen. -->

# Voraussetzungen

## Server

Sovrel läuft in Docker. Docker Compose startet Sovrel, PostgreSQL 18 und den Backup-Dienst für
dich, es gibt also sonst nichts zu installieren.

| | Minimum | Empfohlen |
|---|---|---|
| Betriebssystem | 64-Bit-Linux mit Docker Engine oder Docker Desktop; Windows 10/11 mit Docker Desktop (WSL 2) | Linux (Debian/Ubuntu LTS) |
| Docker | Docker Compose v2.24 oder neuer (`docker compose version`) | Das neueste Docker-Release |
| Architektur | `amd64` oder `arm64` (das Release-Image wird für beide gebaut) | |
| CPU / RAM | 1 vCPU / 1 GB (plus was PostgreSQL braucht) | 2 vCPU / 4 GB |
| Festplatte | 2 GB frei (die Datenbank ist nach dem Import der statischen Daten etwa 20 MB groß und wächst mit den Piloten), plus Platz für die täglichen Backups | 20 GB SSD |

Sovrel läuft aus dem signierten Release-Image, auf dem Server wird also nichts kompiliert. Wie
du Sovrel selbst baust, um am Code zu arbeiten, steht unter [Entwicklung](Development.md).

## Netzwerk

**Eingehend:** eine HTTPS-Adresse, die deine Piloten erreichen, zum Beispiel
`https://auth.example.com`. Sovrel selbst lauscht auf einfachem HTTP (standardmäßig Port 8080)
hinter einem Reverse Proxy oder Tunnel, der HTTPS übernimmt. Siehe
[Installation, Schritt 6](Installation.md#6-put-it-behind-https).

**Ausgehend** (HTTPS, Port 443) vom Server zu:

| Host | Wofür |
|---|---|
| `login.eveonline.com` | Anmeldung über EVE SSO und Signaturschlüssel |
| `esi.evetech.net` | Zugehörigkeit und Namen von Charakteren, später alle ESI-Daten |
| `sde.evetech.net` | Die statischen Daten von CCP (Items, Systeme, Regionen) beim Start und alle 6 Stunden |
| `www.cloudflare.com` | Nur mit `TRUST_CLOUDFLARE_IPS=true`: tägliche Aktualisierung der IP-Bereiche von Cloudflare |
| `discord.com` | Nur mit der Discord-Integration: Konten verknüpfen, Rollen und Nicknames |
| Das Tunnel-Netzwerk von Cloudflare | Nur mit dem Cloudflare Tunnel (Dienst `cloudflared`; ausgehend Port 7844, oder 443 als Ausweichlösung) |
| `ghcr.io` | Um das signierte Release-Image zu laden |
| Docker Hub (`registry-1.docker.io`) | Um die Images von PostgreSQL und Caddy zu laden, und die Basis-Images des Connectors `cloudflared`, den Compose lokal baut |
| `api.cloudflare.com` | Nur beim Anlegen, Ändern oder Entfernen des Tunnels unter Admin → Tunnel |
| `api.github.com` | Tägliche Prüfung auf ein neueres Sovrel-Release, außer mit `UPDATE_CHECK=off` (siehe [Telemetrie](Telemetry.md#update-check)) |
| Der Telemetrie-Empfänger | Nur wenn ein Superadmin den täglichen Nutzungsbericht einschaltet (siehe [Telemetrie](Telemetry.md)) |

Die Browser der Piloten laden außerdem Porträts und Logos von `images.evetech.net`.

## Konten, die du brauchst

- Eine **EVE-Online-Entwickleranwendung** unter <https://developers.eveonline.com> (kostenlos;
  jedes EVE-Konto kann eine anlegen). Siehe
  [Installation, Schritt 1](Installation.md#1-register-an-eve-application).
- Ein **Domainname** für die öffentliche Adresse (empfohlen; für HTTPS erforderlich).
