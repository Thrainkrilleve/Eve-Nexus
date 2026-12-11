<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Перевод Writing-Add-ons.md (черновик, ещё не проверен носителем языка). При изменении Writing-Add-ons.md обнови и эту страницу. -->

# Написание дополнений

Дополнение добавляет в Sovrel функцию, не меняя сам Sovrel. Любой админ может установить его на странице
**Администрирование → Дополнения**, и написать его может любой. Это компонент WebAssembly, работающий в
песочнице: он достаёт только до того, что запрашивает его пакет и что одобрил админ, и никогда — до собственных
данных, файлов или секретов Sovrel.

У дополнения может быть:

- **собственный API** по адресу `/api/v1/addons/<slug>/` для вошедших пилотов;
- **страницы** в меню Sovrel;
- **хранилище** — приватное хранилище ключ–значение;
- **фоновые задачи** по расписанию;
- **доступ к сети** для хостов, которые оно перечисляет;
- **чтение из Sovrel**: список участников, токены ESI, которые пилоты согласились одолжить, и канал
  Discord.

Установка и работа дополнений описаны в [Эксплуатации](Operations.md#add-ons). Эта страница
для авторов.

## Набор инструментов

`sovrel-addon` создаёт, собирает, упаковывает, подписывает и тестово устанавливает дополнения. Установи его через Rust:

```sh
cargo install --git https://github.com/Thrainkrilleve/Sovrel sovrel-addon
```

Затем, в зависимости от языка:

- **Rust:** `rustup target add wasm32-wasip2`.
- **TypeScript:** Node.js 20 или новее. Собственный `package.json` шаблона подтягивает
  [jco](https://github.com/bytecodealliance/jco), который превращает TypeScript в компонент.

В образе Sovrel есть те же команды (`docker compose exec sovrel core-api addon <command>`),
но нет ни Rust, ни Node.js, а файловая система только для чтения, так что собирай и упаковывай на своей машине.

## Начало

```sh
sovrel-addon new my-addon          # Rust
sovrel-addon new my-addon --ts     # TypeScript
```

Имя папки становится slug дополнения. Любой из шаблонов — рабочее дополнение: страница,
маршрут API, фоновая задача и хранилище, со своим `README.md`.

| Файл | Что это |
|---|---|
| `addon.toml` | Что это за дополнение и что оно запрашивает. Админ одобряет всё это. |
| `src/lib.rs` или `src/addon.ts` | Само дополнение: отвечает на запросы и выполняет задачи. |
| `ui/` | Его страницы. |
| `wit/sovrel-addon.wit` | Интерфейс к Sovrel. `sovrel-addon wit` обновляет его. |

## Сборка, упаковка и подпись

```sh
sovrel-addon keygen ../my-addon.key        # once
sovrel-addon pack --key ../my-addon.key    # writes my-addon-0.1.0.sovrel-addon
```

`pack` сначала собирает (`--no-build` это пропускает), затем упаковывает в zip `addon.toml`, `addon.wasm` и `ui/`
и подписывает их. Вместо `--key` ключ можно указать через `SOVREL_ADDON_KEY`.

**Храни ключ в секрете и держи копию.** Sovrel доверяет ключу при первой установке дополнения.
Обновление, подписанное другим ключом, заставляет админа сначала принять новый ключ, а для
неподписанного пакета админ должен поставить галочку, что всё равно ему доверяет.

## Проверка на локальном Sovrel

```sh
export SOVREL_SESSION=...    # the sovrel_session cookie of a signed-in admin tab
sovrel-addon dev --server http://localhost:8080 --key ../my-addon.key
```

`dev` собирает и устанавливает дополнение при каждом сохранении файла и выводит его лог по мере
роста. Он устанавливает без экрана проверки, поэтому общается только с Sovrel на твоей машине,
если не добавить `--remote`. Если Sovrel перед установкой хочет ключ доступа, подтверди на
странице Администрирование → Дополнения в браузере, затем сохрани файл, чтобы попробовать снова.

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

Неизвестные ключи отклоняются, так что опечатка не проскочит. Категории ESI — те же, что на странице
Администрирование → Организация: `core`, `skills`, `location`, `contacts`, `killmails`, `corp_contacts`,
`wallet`, `assets`, `contracts`, `market`, `notifications`, `mail`, `fleets`, `fittings`, `places`.

## Запросы

Sovrel проверяет сессию, затем вызывает `handle-request` с:

- методом;
- путём после slug, начиная с `/`;
- строкой запроса без `?`;
- телом в виде байтов.

Дополнение отвечает статусом и телом, которые Sovrel отправляет как JSON. Гости и
невошедшие посетители до дополнения никогда не доходят.

`get-caller()` говорит, кто вызывает:

- ID его аккаунта, основной персонаж и State;
- какие из собственных разрешений дополнения у него есть, без префикса `addon.<slug>.`.

Проверяй разрешение, прежде чем делать то, что оно охраняет. На Rust:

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

То же на TypeScript:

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

Версия в именах импорта (`@0.1.2`) — это версия WIT в твоей папке `wit/`;
`sovrel-addon new` пишет правильную.

## Вызовы хоста

Всё, что дополнение может делать за пределами своего кода, идёт через эти вызовы. В Rust это
модули, сгенерированные из WIT (`sovrel::addon::kv::get`). В TypeScript это импорты:

```ts
import * as kv from "sovrel:addon/kv@0.1.2";
```

Неудачный вызов возвращает `Err` в Rust и выбрасывает сообщение в TypeScript.

| Вызов | Что делает |
|---|---|
| `host.get-caller()` | Пилот, сделавший запрос; в задаче его нет. |
| `host.log(level, line)` | Строка в логе дополнения, на его карточке. |
| `kv.get`, `set`, `delete` | Его хранилище. Ключи до 512 байт, значения до 1 МБ. |
| `kv.list-keys(prefix, after, limit)` | Ключи по порядку, до 1000 за раз. |
| `kv.batch(ops)` | Несколько set и delete, все или ни одного. |
| `net.fetch(request)` | Вызов по https к перечисленному хосту. Возвращает статус, заголовки и тело. Ответ 3xx возвращается как есть. |
| `org.characters(account)` | Персонажи аккаунта, мейн первым. Свои — всегда; чужие требуют `members`. |
| `org.members()` | Все участники: активные аккаунты вне State Guest, каждый с мейном, State и группами. Требует `members`. |
| `org.groups()`, `org.states()` | Slug-и и названия. Требуют `members`. |
| `org.esi-token(character)` | Access-токен для одного персонажа. Требует `esi_categories`; подробнее ниже. |
| `org.discord-send(text)` | До 2000 символов в канал Discord дополнения, упоминания выключены. Требует `discord`. |

**Вызов перечисленного хоста.** `fetch` принимает метод, полный https-URL, заголовки и тело
и возвращает статус, заголовки и тело. Ответ не из 2xx — не ошибка; проверяй статус:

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

**Заём доступа пилота к ESI**, здесь для мейна вызывающего:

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

**Чтение участников и публикация в Discord:**

```rust
let members = org::members()?;
let in_fc = members.iter().filter(|m| m.groups.iter().any(|g| g == "fc")).count();
org::discord_send(&format!("{in_fc} FCs are registered."))?;
```

`esi-token` работает только для персонажей, чей пилот согласился одалживать этому дополнению его категории.
Когда пилот впервые открывает одну из его страниц, Sovrel спрашивает его, и он может отозвать согласие на странице
Подключённые сервисы. Что ты получаешь:

- **Скоуп:** сужен до того, чем персонаж делится сейчас;
- **Срок жизни:** около 20 минут; никогда не refresh-токен;
- **Учёт:** каждая выдача записывается;
- **Отказы:** все дают одну и ту же ошибку, так что дополнение не может узнать, кто существует или кто согласился.

Это работает и в задачах.

## Задачи

Перечисли каждую задачу в `addon.toml`. Собирай под world `addon-with-jobs`, который добавляет
экспорт `run-job`; оба шаблона так и делают. Sovrel вызывает `run-job(name)` по расписанию, без
вызывающего.

Чтобы засчитать неудачу, верни ошибку (Rust) или выбрось исключение (TypeScript). Пять неудач подряд приостанавливают
задачу, пока админ не нажмёт **Run now**. Запуск, который ещё идёт, когда подошло время следующего,
пропускается.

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

## Страницы

Страница — это `ui/<path>.html`, `ui/<path>/index.html` или `ui/index.html` для одностраничного приложения.
Она работает в изолированном фрейме:

- у неё нет сети, так что ничего нельзя загрузить;
- она не достаёт ни до чего в Sovrel;
- её скрипты должны быть файлами, а не встроенными в страницу.

Она загружает мост через `<script src="/addon-ui/sovrel-addon.js"></script>`, который даёт
`window.Sovrel`:

- `await Sovrel.call(method, path, body)` вызывает API дополнения от имени пилота и возвращает
  `{ status, body }`;
- `await Sovrel.me()` даёт мейна пилота и то, какие разрешения дополнения у него есть;
- `await Sovrel.theme()` даёт `{ mode, accent }`, чтобы совпадать с цветами Sovrel;
- `Sovrel.navigate("/ops/timers")` открывает страницу Sovrel.

Фрейм сам подгоняет свою высоту под страницу. Файлы страниц отдаются без сессии, так что
держи данные за API, а не в файлах.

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

## Ограничения

| Что | Ограничение |
|---|---|
| Запрос | 5 секунд; 1 МБ на вход и на выход |
| Задача | 60 секунд |
| Память | 64 МБ |
| Одновременно | 4 запроса и задачи вместе, на один Sovrel |
| Сетевой вызов | 10 секунд и 5 МБ, и не дольше, чем осталось запросу или задаче; 600 вызовов в минуту |
| Вызовы к ESI | Отклоняются, пока осталось 50 или меньше из 100 ошибок ESI в минуту |
| Discord | 30 сообщений в минуту |
| Пакет | 20 МБ |

Вызов, нарушивший ограничение, останавливается: запрос получает 502 или 504, а задача — ошибку. Sovrel
и другие дополнения продолжают работать.

Лимит ошибок ESI считается на сервер, так что неудачные вызовы ESI дополнения засчитываются и против
самого Sovrel. Sovrel следит за заголовками ошибок в каждом ответе ESI, который получает дополнение. Пока бюджет
мал, `fetch` к `esi.evetech.net` возвращает ошибку с указанием, на сколько приостановлены вызовы ESI, а
остаток бюджета Sovrel оставляет себе.

Дополнение на TypeScript несёт с собой движок JavaScript, поэтому в упакованном виде оно весит около 4 МБ против десятков
килобайт для Rust, и Sovrel компилирует его при установке около секунды.
Запросы обрабатываются одинаково быстро.

## Публикация

1. Повышай `version` в `addon.toml` для каждого релиза; обновление должно быть новее
   установленной версии.
2. Выполни `sovrel-addon pack --key <key>`.
3. Положи файл `.sovrel-addon` туда, где у него будет https-адрес, например в релиз на GitHub.

Админы могут установить его из файла или по этому адресу (**Read from address** на странице Администрирование →
Дополнения). Перед установкой они видят:

- всё, что оно запрашивает;
- отпечаток его ключа подписи;
- при обновлении — что изменилось.

Пилотов спрашивают снова, когда обновление берёт взаймы новую категорию ESI.

## Примеры

- [`examples/addons/hello`](https://github.com/Thrainkrilleve/Sovrel/tree/main/examples/addons/hello): все вызовы хоста в одном маленьком дополнении.
- [`examples/addons/zkill-feed`](https://github.com/Thrainkrilleve/Sovrel/tree/main/examples/addons/zkill-feed): убийства организации из
  zKillboard, на странице и в Discord.
