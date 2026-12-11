<!-- Перевод Development.md (черновик, ещё не проверен носителем языка). При изменении Development.md обнови и эту страницу. -->

# Разработка

Для тех, кто работает над самим Sovrel. Сборка из исходников здесь нужна только для разработки: чтобы
установить и запустить Sovrel, используй Docker Compose, как в [Установке](Installation.md).

## Структура

```
crates/
  core-api/       Axum server: SSO, sessions, state engine, vault, admin and leader APIs,
                  account overview, Discord, Cloudflare tunnel setup (Admin → Tunnel),
                  add-on host, embedded web app
  esi-engine/     ESI client (ETag cache, rate limits, error budget), job queue, SDE importer,
                  name resolution
  shared-models/  Shared SQLx / serde types
  addon-kit/      The sovrel-addon kit: templates, build, pack, sign, dev
migrations/       SQLx migrations, applied automatically at startup
web/              React 19 + Vite + Tailwind 4 (built into core-api)
examples/addons/  Example add-ons (hello, zkill-feed)
integrations/     The Alliance Auth exporter (MIT)
docs/             The docs site (wiki/), plus the roadmap, design notes, decisions and threat
                  model, which are kept on GitHub and not published on the site
```

## Сборка

Linux:

```bash
(cd web && npm install && npm run build)   # first: core-api embeds web/dist
cargo build --release -p core-api
```

Windows:

```powershell
cd web; npm install; npm run build; cd ..   # first: core-api embeds web/dist
cargo build --release -p core-api
```

Ключи доступа используют `webauthn-rs`, который линкуется с OpenSSL. В Debian или Ubuntu установи `pkg-config` и
`libssl-dev`. В Windows установи OpenSSL for Windows (полный пакет Win64, не «Light»), затем
укажи его сборке и добавь его DLL в `PATH` для тестов:

```powershell
$env:OPENSSL_DIR = "C:\Program Files\OpenSSL-Win64"
$env:PATH = "C:\Program Files\OpenSSL-Win64;C:\Program Files\OpenSSL-Win64\bin;$env:PATH"
```

Релизный бинарник сам отдаёт веб-приложение. Настройки он читает из окружения или
из файла `.env` в папке, из которой запущен (или в любой родительской папке).

## Локальный образ

Чтобы проверить изменение так, как Sovrel запускают операторы, собери образ и укажи его Compose:

```bash
docker build -t sovrel:dev .
```

Затем задай `SOVREL_IMAGE=sovrel:dev` в `.env` и выполни `docker compose up -d`. Релизы так никогда не
делаются: `.github/workflows/release.yml` собирает, подписывает и публикует образ из тега `v*`.

## Тесты

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Тесты, которым нужен PostgreSQL, пропускаются, если не задан `DATABASE_URL`. Направь его на
**одноразовую** базу: тесты сами применяют миграции, а тест очереди очищает
`background_jobs`. `SDE_LIVE=1` дополнительно запускает живой импорт текущего SDE от CCP.

Linux:

```bash
docker run -d --name sovrel-pg -e POSTGRES_USER=sovrel_owner -e POSTGRES_PASSWORD=devpass -e POSTGRES_DB=sovrel -p 127.0.0.1:55432:5432 postgres:18-alpine
export DATABASE_URL=postgres://sovrel_owner:devpass@127.0.0.1:55432/sovrel
cargo test --workspace
```

Windows:

```powershell
docker run -d --name sovrel-pg -e POSTGRES_USER=sovrel_owner -e POSTGRES_PASSWORD=devpass -e POSTGRES_DB=sovrel -p 127.0.0.1:55432:5432 postgres:18-alpine
$env:DATABASE_URL = "postgres://sovrel_owner:devpass@127.0.0.1:55432/sovrel"
cargo test --workspace
```

## Локальный запуск

- **Сервер:** `cargo run -p core-api` с `.env` в папке репозитория. Он слушает
  `:8080`. Минимальный вариант с тестовой базой выше и приложением EVE, у которого callback
  `http://localhost:8080/sso/callback`:

    ```ini
    DATABASE_URL=postgres://sovrel_owner:devpass@127.0.0.1:55432/sovrel
    SOVREL_DEV_SINGLE_ROLE=true
    VAULT_MASTER_KEYS=1:<64 hex characters, from: openssl rand -hex 32>
    EVE_CLIENT_ID=<your EVE application's client id>
    EVE_CLIENT_SECRET=<its secret key>
    PUBLIC_URL=http://localhost:8080
    ```

    Sovrel не запустится без `DATABASE_MIGRATE_URL`, если только `SOVREL_DEV_SINGLE_ROLE=true`
    не говорит, что одна роль может и мигрировать, и обслуживать. Используй это только на базе для разработки.

- **Веб-приложение с горячей перезагрузкой:** запусти `npm run dev` в `web/` (порт 5173). Он проксирует `/api`,
  `/sso`, `/discord`, `/.well-known` и конечные точки OIDC (`/oauth/authorize`, `/token`,
  `/revoke`, `/jwks`, `/userinfo`, `/end_session`) на `:8080`. `/oauth/consent` и
  `/oauth/logout` — страницы веб-приложения, их отдаёт Vite.
  - На это время задай `PUBLIC_URL=http://localhost:5173`.
  - Иначе callback SSO попадёт на 8080, а проверка same-origin отклонит изменения, сделанные
    с 5173.
- Открывай `localhost`, а не `127.0.0.1`: браузеры считают их разными сайтами.

## Названия EVE

ID превращаются в названия на сервере.

- **Из SDE от CCP:** типы, группы, категории, системы, созвездия, регионы и фракции.
  SDE импортируется при запуске и перепроверяется каждые 6 часов. Новая установка показывает голые ID, пока
  не закончится первый импорт; это занимает около 10 секунд.
- **Из ESI `/universe/names`:** персонажи, корпорации, альянсы. Они кешируются в
  `eve_entity_names` на 7 дней.
- **Станции:** `GET /universe/stations/{id}/` (публично). Кешируются так же.
- **Структуры игроков:** `GET /universe/structures/{id}/` с токеном этого персонажа. Вход
  запрашивает `esi-universe.read_structures.v1` вместе с Skills & clones. Название
  кешируется на 7 дней. Ответ 403 (персонаж не может пристыковаться) кешируется для этого персонажа на сутки
  и показывается как название солнечной системы плюс «structure», если система известна. Если у токена
  нет этого скоупа, страница просит пилота выдать его и не обращается к ESI.
- **Для веб-приложения:** вошедшие клиенты могут вызывать `GET /api/v1/universe/names?ids=…` и
  `GET /api/v1/universe/types?ids=…`, до 1000 ID за раз.

## Соглашения

- **Страницы:** новые модули используют токены дизайна из `web/src/index.css` (`bg-surface`,
  `border-line`, `text-accent`…), никогда не hex-цвета. Списки разбиты на страницы по 50, и страница
  никогда не должна показывать демонстрационные данные.
- **Сервер:** каждое изменение, сделанное админом или лидером, записывается в `audit_logs`, и каждая запись
  проверяет origin запроса.
- **Коммиты:** вики меняется в том же коммите, что и любое изменение установки или поведения.
- **CI:** что запускается на каждом пулл-реквесте и как приватный форк может использовать self-hosted
  runner, описано в
  [CI and branch protection](https://github.com/Thrainkrilleve/Sovrel/blob/main/docs/security/ci.md).
