<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Übersetzung von Writing-Add-ons.md (Entwurf, noch nicht von Muttersprachlern geprüft). Bei Änderungen an Writing-Add-ons.md bitte hier nachziehen. -->

# Add-ons schreiben

Ein Add-on fügt Sovrel eine Funktion hinzu, ohne Sovrel zu ändern. Jeder Admin kann eines unter
**Admin → Add-ons** installieren, und jeder kann eines schreiben. Es ist eine
WebAssembly-Komponente, die in einer Sandbox läuft: Sie erreicht nur, was ihr Paket anfragt und
der Admin genehmigt hat, nie Sovrels eigene Daten, Dateien oder Geheimnisse.

Ein Add-on kann haben:

- **eine eigene API** unter `/api/v1/addons/<slug>/`, für angemeldete Piloten;
- **Seiten** im Menü von Sovrel;
- **Speicher**, einen privaten Key-Value-Store;
- **Hintergrundjobs** nach Zeitplan;
- **Netzwerkzugriff** auf die Hosts, die es auflistet;
- **Lesezugriff auf Sovrel**: die Mitgliederliste, ESI-Tokens, die Piloten zu leihen bereit
  sind, und einen Discord-Kanal.

Installieren und Betreiben von Add-ons steht unter [Betrieb](Operations.md#add-ons). Diese
Seite ist für Autoren.

## Das Kit

`sovrel-addon` erstellt, baut, packt, signiert und installiert Add-ons zum Testen. Installiere
es mit Rust:

```sh
cargo install --git https://github.com/Thrainkrilleve/Sovrel sovrel-addon
```

Dann, je nach Sprache, in der du schreibst:

- **Rust:** `rustup target add wasm32-wasip2`.
- **TypeScript:** Node.js 20 oder neuer. Die eigene `package.json` der Vorlage bringt
  [jco](https://github.com/bytecodealliance/jco) mit, das TypeScript in eine Komponente
  verwandelt.

Das Sovrel-Image hat dieselben Befehle (`docker compose exec sovrel core-api addon <command>`),
aber kein Rust oder Node.js und ein schreibgeschütztes Dateisystem. Baue und packe also auf
deinem eigenen Rechner.

## Eines anfangen

```sh
sovrel-addon new my-addon          # Rust
sovrel-addon new my-addon --ts     # TypeScript
```

Der Name des Ordners wird zum Slug des Add-ons. Jede der beiden Vorlagen ist ein
funktionierendes Add-on: eine Seite, eine API-Route, ein Hintergrundjob und Speicher, mit einer
eigenen `README.md`.

| Datei | Was sie ist |
|---|---|
| `addon.toml` | Was das Add-on ist und was es anfragt. Der Admin genehmigt alles davon. |
| `src/lib.rs` oder `src/addon.ts` | Das Add-on: beantwortet Anfragen und führt Jobs aus. |
| `ui/` | Seine Seiten. |
| `wit/sovrel-addon.wit` | Die Schnittstelle zu Sovrel. `sovrel-addon wit` aktualisiert sie. |

## Bauen, packen und signieren

```sh
sovrel-addon keygen ../my-addon.key        # once
sovrel-addon pack --key ../my-addon.key    # writes my-addon-0.1.0.sovrel-addon
```

`pack` baut zuerst (`--no-build` überspringt das), packt dann `addon.toml`, `addon.wasm` und
`ui/` in ein Zip und signiert sie. `SOVREL_ADDON_KEY` kann statt `--key` den Schlüssel angeben.

**Halte den Schlüssel geheim und bewahre eine Kopie auf.** Sovrel vertraut einem Schlüssel, wenn
ein Add-on zum ersten Mal installiert wird. Ein Update, das mit einem anderen Schlüssel signiert
ist, lässt den Admin zuerst den neuen Schlüssel akzeptieren, und für ein unsigniertes Paket muss
der Admin ein Häkchen setzen, dass er ihm trotzdem vertraut.

## Auf einem lokalen Sovrel ausprobieren

```sh
export SOVREL_SESSION=...    # the sovrel_session cookie of a signed-in admin tab
sovrel-addon dev --server http://localhost:8080 --key ../my-addon.key
```

`dev` baut und installiert das Add-on jedes Mal, wenn du eine Datei speicherst, und gibt sein
Log aus, während es wächst. Es installiert ohne den Prüfbildschirm, spricht also nur mit einem
Sovrel auf deinem Rechner, außer du fügst `--remote` hinzu. Wenn Sovrel vor dem Installieren
einen Passkey will, bestätige im Browser unter Admin → Add-ons und speichere dann eine Datei, um
es erneut zu versuchen.

## addon.toml

```toml
slug = "zkill-feed"            # 3–40 lowercase letters, digits and dashes
name = "Kill feed"
version = "0.1.0"              # semver; each update must be newer
description = "One sentence."  # optional
author = "Your corporation"    # optional
homepage = "https://…"         # optional, https
sovrel_version = ">=0.5"       # optional: the Sovrel versions it runs on

[[pages]]                      # any number
path = "feed"                  # opens at /addons/zkill-feed/feed
title = "Kill feed"
section = "apps"               # personal, operations, management, apps or admin
permission = "view"            # optional: one of its own permissions

[permissions]                  # its own, as addon.zkill-feed.<code> in Access Control
settings = "Change what the kill feed posts"

[[jobs]]                       # any number
name = "poll"
every = "10m"                  # 1m to 30d, in m, h or d

[storage]
quota_mb = 20                  # 10 when left out

[network]
hosts = ["zkillboard.com"]     # exact host names, https only

[sovrel]
members = true                 # read the member list
esi_categories = ["killmails"] # borrow ESI tokens, for pilots who agree
discord = true                 # post to a Discord channel an admin picks
```

Unbekannte Schlüssel werden abgelehnt, damit kein Tippfehler durchrutscht. Die ESI-Kategorien
sind die unter Admin → Organisation: `core`, `skills`, `location`, `contacts`, `killmails`,
`corp_contacts`, `wallet`, `assets`, `contracts`, `market`, `notifications`, `mail`, `fleets`,
`fittings`, `places`.

## Anfragen

Sovrel prüft die Session und ruft dann `handle-request` auf mit:

- der Methode;
- dem Pfad nach dem Slug, beginnend mit `/`;
- der Query ohne `?`;
- dem Body als Bytes.

Das Add-on antwortet mit einem Status und einem Body, den Sovrel als JSON sendet. Gäste und
abgemeldete Besucher erreichen das Add-on nie.

`get-caller()` sagt, wer aufruft:

- seine Konto-ID, sein Main und sein State;
- welche der eigenen Berechtigungen des Add-ons er hat, ohne das Präfix `addon.<slug>.`.

Prüfe eine Berechtigung, bevor du tust, was sie schützt. In Rust:

```rust
wit_bindgen::generate!({ path: "wit", world: "addon-with-jobs" });

use serde_json::json;
use sovrel::addon::host::{get_caller, log, Level};
use sovrel::addon::kv;

struct Addon;

fn answer(status: u16, body: serde_json::Value) -> Response {
    Response { status, body: body.to_string().into_bytes() }
}

fn route(req: &Request) -> Result<Response, String> {
    let caller = get_caller().ok_or("no caller")?;
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/notes") => {
            let note = kv::get(&format!("note/{}", caller.account_id))?;
            let text = note.map(|v| String::from_utf8_lossy(&v).into_owned());
            Ok(answer(200, json!({ "note": text })))
        }
        ("DELETE", "/notes") => {
            if !caller.permissions.iter().any(|p| p == "settings") {
                return Ok(answer(403, json!({ "error": "Not allowed" })));
            }
            let keys = kv::list_keys("note/", None, 1000)?;
            kv::batch(&keys.into_iter().map(kv::Op::Delete).collect::<Vec<_>>())?;
            Ok(answer(200, json!({ "deleted": true })))
        }
        _ => Ok(answer(404, json!({ "error": "Not found" }))),
    }
}

impl Guest for Addon {
    fn handle_request(req: Request) -> Response {
        route(&req).unwrap_or_else(|e| {
            log(Level::Error, &e);
            answer(500, json!({ "error": "Something went wrong" }))
        })
    }

    fn run_job(_name: String) -> Result<(), String> {
        Ok(())
    }
}

export!(Addon);
```

Dasselbe in TypeScript:

```ts
import { getCaller, log } from "sovrel:addon/host@0.1.2";
import * as kv from "sovrel:addon/kv@0.1.2";
import type { Request, Response } from "sovrel:addon/types@0.1.2";

const enc = new TextEncoder();
const dec = new TextDecoder();
const answer = (status: number, body: unknown): Response => ({
  status,
  body: enc.encode(JSON.stringify(body)),
});

export function handleRequest(req: Request): Response {
  try {
    const caller = getCaller();
    if (!caller) throw new Error("no caller");
    if (req.method === "GET" && req.path === "/notes") {
      const v = kv.get(`note/${caller.accountId}`);
      return answer(200, { note: v ? dec.decode(v) : null });
    }
    return answer(404, { error: "Not found" });
  } catch (e) {
    log("error", String(e));
    return answer(500, { error: "Something went wrong" });
  }
}

export function runJob(_name: string): void {}
```

Die Version in den Importnamen (`@0.1.2`) ist die WIT-Version in deinem Ordner `wit/`;
`sovrel-addon new` schreibt die richtige.

## Host-Aufrufe

Alles, was ein Add-on außerhalb seines eigenen Codes tun kann, läuft über diese Aufrufe. In Rust
sind es aus dem WIT erzeugte Module (`sovrel::addon::kv::get`). In TypeScript sind es Importe:

```ts
import * as kv from "sovrel:addon/kv@0.1.2";
```

Ein Aufruf, der scheitert, liefert in Rust ein `Err` und wirft in TypeScript die Meldung.

| Aufruf | Was er tut |
|---|---|
| `host.get-caller()` | Der Pilot, der die Anfrage stellt; in einem Job keiner. |
| `host.log(level, line)` | Eine Zeile im Log des Add-ons, auf seiner Karte. |
| `kv.get`, `set`, `delete` | Sein Speicher. Schlüssel bis 512 Bytes, Werte bis 1 MB. |
| `kv.list-keys(prefix, after, limit)` | Schlüssel in Reihenfolge, bis zu 1.000 auf einmal. |
| `kv.batch(ops)` | Mehrere Sets und Deletes, alle oder keiner. |
| `net.fetch(request)` | Ein https-Aufruf an einen aufgelisteten Host. Liefert Status, Header und Body. Ein 3xx kommt unverändert zurück. |
| `org.characters(account)` | Die Charaktere eines Kontos, der Main zuerst. Die des Aufrufers immer; die von anderen brauchen `members`. |
| `org.members()` | Jedes Mitglied: aktive Konten außerhalb des States Guest, jedes mit Main, State und Gruppen. Braucht `members`. |
| `org.groups()`, `org.states()` | Slugs und Namen. Brauchen `members`. |
| `org.esi-token(character)` | Ein Access-Token für einen Charakter. Braucht `esi_categories`; mehr unten. |
| `org.discord-send(text)` | Bis zu 2.000 Zeichen in den Discord-Kanal des Add-ons, Erwähnungen aus. Braucht `discord`. |

**Einen aufgelisteten Host aufrufen.** `fetch` nimmt die Methode, die volle https-URL, Header und
einen Body und liefert Status, Header und Body. Eine Antwort außerhalb von 2xx ist kein Fehler;
prüfe den Status:

```rust
use sovrel::addon::net::{fetch, HttpRequest};

let resp = fetch(&HttpRequest {
    method: "GET".into(),
    url: "https://esi.evetech.net/status".into(),
    headers: vec![("x-compatibility-date".into(), "2025-08-26".into())],
    body: vec![],
})?;
if resp.status != 200 {
    return Err(format!("ESI answered {}", resp.status));
}
let status: serde_json::Value = serde_json::from_slice(&resp.body).map_err(|e| e.to_string())?;
```

**Den ESI-Zugriff eines Piloten leihen**, hier für den Main des Aufrufers:

```rust
use sovrel::addon::org;

let main = get_caller().and_then(|c| c.main_character_id).ok_or("no main")?;
let token = org::esi_token(main)?; // fails the same way for every refusal
let resp = fetch(&HttpRequest {
    method: "GET".into(),
    url: format!("https://esi.evetech.net/characters/{main}/location"),
    headers: vec![
        ("authorization".into(), format!("Bearer {}", token.access_token)),
        ("x-compatibility-date".into(), "2025-08-26".into()),
    ],
    body: vec![],
})?;
```

**Mitglieder lesen und in Discord posten:**

```rust
let members = org::members()?;
let in_fc = members.iter().filter(|m| m.groups.iter().any(|g| g == "fc")).count();
org::discord_send(&format!("{in_fc} FCs are registered."))?;
```

`esi-token` funktioniert nur für Charaktere, deren Pilot zugestimmt hat, diesem Add-on seine
Kategorien zu leihen. Wenn ein Pilot zum ersten Mal eine seiner Seiten öffnet, fragt Sovrel ihn,
und er kann es unter Verbundene Dienste zurücknehmen. Was du bekommst:

- **Scope:** eingeschränkt auf das, was der Charakter gerade teilt;
- **Lebensdauer:** etwa 20 Minuten; nie ein Refresh-Token;
- **Protokoll:** jede Leihe wird festgehalten;
- **Ablehnungen:** alle liefern denselben Fehler, damit ein Add-on nicht erkennen kann, wer
  existiert oder wer zugestimmt hat.

Es funktioniert auch in Jobs.

## Jobs

Führe jeden Job in `addon.toml` auf. Baue für die World `addon-with-jobs`, die den Export
`run-job` hinzufügt; beide Vorlagen tun das. Sovrel ruft `run-job(name)` nach Zeitplan auf, ohne
Aufrufer.

Um einen Fehlschlag zu zählen, gib einen Fehler zurück (Rust) oder wirf einen (TypeScript). Fünf
Fehlschläge hintereinander pausieren den Job, bis ein Admin **Run now** drückt. Ein Lauf, der
noch läuft, wenn der nächste fällig ist, wird übersprungen.

```toml
[[jobs]]
name = "poll"
every = "10m"
```

```rust
fn run_job(name: String) -> Result<(), String> {
    match name.as_str() {
        "poll" => {
            let resp = fetch(&HttpRequest {
                method: "GET".into(),
                url: "https://zkillboard.com/api/kills/allianceID/99000001/".into(),
                headers: vec![("accept".into(), "application/json".into())],
                body: vec![],
            })?;
            kv::set("last-poll", &resp.body)?;
            Ok(())
        }
        _ => Err(format!("no job named {name}")),
    }
}
```

## Seiten

Eine Seite ist `ui/<path>.html`, `ui/<path>/index.html` oder `ui/index.html` für eine
Single-Page-App. Sie läuft in einem abgeschotteten Frame:

- sie hat kein Netzwerk, also kann nichts geladen werden;
- sie erreicht nichts von Sovrel;
- ihre Skripte müssen Dateien sein, nicht inline.

Sie lädt die Brücke mit `<script src="/addon-ui/sovrel-addon.js"></script>`, die
`window.Sovrel` bereitstellt:

- `await Sovrel.call(method, path, body)` ruft die API des Add-ons als der Pilot auf und liefert
  `{ status, body }`;
- `await Sovrel.me()` liefert den Main des Piloten und welche Berechtigungen des Add-ons er hat;
- `await Sovrel.theme()` liefert `{ mode, accent }`, um die Farben von Sovrel zu übernehmen;
- `Sovrel.navigate("/ops/timers")` öffnet eine Seite von Sovrel.

Der Frame passt seine Höhe von selbst an die Seite an. Seitendateien werden ohne Session
ausgeliefert, also halte Daten hinter der API, nicht in den Dateien.

`ui/notes.html`:

```html
<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8" />
    <title>Notes</title>
    <script src="/addon-ui/sovrel-addon.js"></script>
    <script src="notes.js" defer></script>
  </head>
  <body>
    <h2 id="hello">Notes</h2>
    <p id="note"></p>
  </body>
</html>
```

`ui/notes.js`:

```js
(async function () {
  const theme = await Sovrel.theme();
  document.documentElement.style.setProperty("--accent", theme.accent);

  const me = await Sovrel.me();
  document.getElementById("hello").textContent = `Notes for ${me.character_name ?? "you"}`;

  // Calls GET /api/v1/addons/<slug>/notes as the pilot.
  const r = await Sovrel.call("GET", "/notes");
  document.getElementById("note").textContent =
    r.status === 200 ? r.body.note ?? "No note yet." : r.body.error;
})();
```

## Grenzen

| Was | Grenze |
|---|---|
| Anfrage | 5 Sekunden; 1 MB rein und raus |
| Job | 60 Sekunden |
| Speicher | 64 MB |
| Gleichzeitig | 4 Anfragen und Jobs zusammen, pro Sovrel |
| Netzwerkaufruf | 10 Sekunden und 5 MB, und nicht länger, als der Anfrage oder dem Job noch bleibt; 600 Aufrufe pro Minute |
| Aufrufe an ESI | Abgelehnt, solange nur noch 50 oder weniger der 100 Fehler pro Minute von ESI übrig sind |
| Discord | 30 Posts pro Minute |
| Paket | 20 MB |

Ein Aufruf, der eine Grenze verletzt, wird gestoppt: Eine Anfrage bekommt 502 oder 504, ein Job
bekommt einen Fehler. Sovrel und andere Add-ons laufen weiter.

Das Fehlerlimit von ESI wird pro Server gezählt, also zählen die fehlschlagenden ESI-Aufrufe
eines Add-ons gegen das von Sovrel selbst. Sovrel beobachtet die Fehler-Header in jeder
ESI-Antwort, die ein Add-on bekommt. Solange das Budget knapp ist, liefert `fetch` an
`esi.evetech.net` einen Fehler, der sagt, wie lange ESI-Aufrufe pausiert sind, und Sovrel behält
den Rest des Budgets für sich.

Ein TypeScript-Add-on bringt seine JavaScript-Engine mit, ist also gepackt etwa 4 MB groß statt
einiger zehn Kilobyte bei Rust, und Sovrel braucht beim Installieren etwa eine Sekunde, um es zu
kompilieren. Anfragen sind in beiden Fällen gleich schnell.

## Veröffentlichen

1. Erhöhe `version` in `addon.toml` für jedes Release; ein Update muss neuer sein als das, was
   installiert ist.
2. Führe `sovrel-addon pack --key <key>` aus.
3. Leg die Datei `.sovrel-addon` irgendwo mit einer https-Adresse ab, zum Beispiel in einem
   GitHub-Release.

Admins können es aus der Datei oder von dieser Adresse installieren (**Read from address** unter
Admin → Add-ons). Vor dem Installieren sehen sie:

- alles, was es anfragt;
- den Fingerprint seines Signaturschlüssels;
- bei einem Update, was sich geändert hat.

Piloten werden erneut gefragt, wenn ein Update eine neue ESI-Kategorie leiht.

## Beispiele

- [`examples/addons/hello`](https://github.com/Thrainkrilleve/Sovrel/tree/main/examples/addons/hello): jeder Host-Aufruf in einem kleinen Add-on.
- [`examples/addons/zkill-feed`](https://github.com/Thrainkrilleve/Sovrel/tree/main/examples/addons/zkill-feed): die Kills der Organisation von
  zKillboard, auf einer Seite und in Discord.
