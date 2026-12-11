<!-- Перевод Configuration.md (черновик, ещё не проверен носителем языка). При изменении Configuration.md обнови и эту страницу. -->

# Настройка

Sovrel читает настройки из переменных окружения. С Docker Compose их записывают в файл
`.env` рядом с `docker-compose.yml` и после любого изменения выполняют `docker compose up -d`.
Compose пересоздаёт контейнеры, у которых изменились настройки; `docker compose restart` изменённый `.env`
не подхватывает.

## Как Compose передаёт настройки

Контейнер `sovrel` сам `.env` не читает. Его читает Compose и передаёт настройки,
перечисленные в `sovrel: environment:` в `docker-compose.yml`. Поэтому:

- **Из `.env`:** `VAULT_MASTER_KEYS`, `EVE_CLIENT_ID`, `EVE_CLIENT_SECRET`, `PUBLIC_URL`,
  `SOURCE_URL`, `TRUST_CLOUDFLARE_IPS`, `HSTS_INCLUDE_SUBDOMAINS`, `CONSENT_POLICY_VERSION`,
  `AFFILIATION_INTERVAL_MINUTES`, пять настроек `DISCORD_*`, четыре лимита `OIDC_*_PER_MINUTE`,
  `TELEMETRY_URL`, `UPDATE_CHECK` и `RUST_LOG`.
- **Собираются или фиксируются compose-файлом:** `DATABASE_URL` и `DATABASE_MIGRATE_URL` (из
  `POSTGRES_APP_PASSWORD` и `POSTGRES_PASSWORD`), `BIND_ADDR`, `TRUSTED_PROXIES` (плюс
  `TRUSTED_PROXIES_EXTRA`), `CF_HEADER_PEERS`, `TUNNEL_ORIGIN` и `TUNNEL_CONNECTOR` (задаётся,
  когда задан `CLOUDFLARE_TUNNEL_TOKEN`). Значения для них в `.env` игнорируются.

Остальное в `.env` настраивает Compose и другие службы: `SOVREL_IMAGE`, пароли базы
данных, `SOVREL_DOMAIN` для Caddy, `CLOUDFLARE_TUNNEL_TOKEN` для коннектора,
`SOVREL_PORT` и настройки `BACKUP_*`.

## Справочник

| Переменная | Обязательна | По умолчанию | Что делает |
|---|---|---|---|
| `DATABASE_URL` | **да** | задаёт Compose | Строка подключения к PostgreSQL для роли API. Compose задаёт `postgres://sovrel_app:<POSTGRES_APP_PASSWORD>@postgres:5432/sovrel`. Эта роль не владеет таблицами. **Секрет** (содержит пароль). |
| `DATABASE_MIGRATE_URL` | **да** | задаёт Compose | Строка подключения для владельца схемы. Миграции выполняются под этой ролью при запуске; `DATABASE_URL` используется только после. Compose задаёт `postgres://sovrel_owner:<POSTGRES_PASSWORD>@postgres:5432/sovrel`. Без неё Sovrel не запустится (одна роль допустима только для базы разработки, см. [Разработка](Development.md#running-locally)). **Секрет.** |
| `VAULT_MASTER_KEYS` | **да** | — | Ключ(и) шифрования сохранённых токенов ESI, `1:<64 hex chars>`. Несколько ключей разделяются запятыми: `1:<hex>,2:<hex>`. Шифрует ключ с наибольшей версией; расшифровывать могут все перечисленные. Из него же выводится ключ для cookie входа. **Секрет. Сделай резервную копию.** |
| `EVE_CLIENT_ID` | **да** | пусто | Client ID твоего приложения EVE. Пока пусто, вход не работает (Состояние системы предупреждает). |
| `EVE_CLIENT_SECRET` | **да** | — | Secret Key твоего приложения EVE. Без него Sovrel не запустится. **Секрет.** |
| `PUBLIC_URL` | **да** | — | Точный адрес, которым пользуются пилоты (`http://localhost:8080` для локального тестирования), без слеша в конце. Определяет callback SSO (`PUBLIC_URL/sso/callback`), issuer OIDC, защищённые cookie (включены, если начинается с `https://`) и межсайтовую проверку при выходе и согласии. |
| `SOURCE_URL` | нет | `https://github.com/Thrainkrilleve/Sovrel` | Репозиторий, на который ссылается веб-интерфейс, чтобы пользователи этой установки могли получить её исходный код (раздел 13 AGPL). Должен быть URL `http` или `https` без имени пользователя и пароля. Иначе значение игнорируется. |
| `BIND_ADDR` | нет | задаёт Compose | Адрес и порт, которые Sovrel слушает внутри своего контейнера. Compose задаёт `0.0.0.0:8080` и публикует порт только на `127.0.0.1` (см. `SOVREL_PORT`). |
| `TRUSTED_PROXIES` | нет | задаёт Compose | Диапазоны IP (CIDR) через запятую, которым разрешено задавать `X-Forwarded-For` / `X-Forwarded-Proto`. Compose доверяет loopback, встроенному Caddy (`172.31.250.10`) и коннектору `cloudflared` (`172.31.250.11`), плюс `TRUSTED_PROXIES_EXTRA`. Записи могут быть голыми адресами (`10.0.0.5` значит `10.0.0.5/32`). |
| `TRUSTED_PROXIES_EXTRA` | нет | пусто | Docker Compose: адреса или диапазоны через запятую, добавляемые к `TRUSTED_PROXIES`, для твоего собственного прокси. См. [Установка, вариант C](Installation.md#option-c-a-reverse-proxy-you-already-run). |
| `TRUST_CLOUDFLARE_IPS` | нет | `false` | `true`, когда трафик приходит через Cloudflare. Тогда Sovrel доверяет `CF-Connecting-IP` как настоящему IP клиента и ежедневно обновляет опубликованные диапазоны Cloudflare. |
| `CF_HEADER_PEERS` | нет | задаёт Compose | Узлы, кроме loopback и собственных диапазонов Cloudflare, которым разрешено задавать `CF-Connecting-IP`. Compose задаёт адрес коннектора `cloudflared`. Caddy — доверенный прокси, но намеренно не указан, чтобы он не мог выбрать адрес клиента через этот заголовок. Используется только при `TRUST_CLOUDFLARE_IPS=true`. |
| `HSTS_INCLUDE_SUBDOMAINS` | нет | `false` | `true` добавляет `includeSubDomains` в заголовок HSTS, который Sovrel отправляет по HTTPS. Включай, только если все имена под родительским доменом работают по HTTPS. |
| `CLOUDFLARE_TUNNEL_TOKEN` | нет | не задано | Токен коннектора туннеля: длинная строка `eyJ...` из Администрирование → Туннель или из команды установки в панели Cloudflare, а не ID туннеля. Compose передаёт его только службе `cloudflared`, отдельному контейнеру; сам Sovrel его никогда не получает. Служба публичного имени хоста должна быть `http://sovrel:8080`. Пустое значение оставляет коннектор простаивать. Пока он задан, Администрирование → Туннель только для чтения. **Секрет.** |
| `CONSENT_POLICY_VERSION` | нет | `4` | Метка версии текста согласия, с которым пилоты соглашаются, прежде чем дать доступ к почте, кошельку, имуществу или контрактам. Текст по умолчанию включает проверки и HR-снимок. Повышай её, когда меняешь этот текст; тогда пилоты подтверждают заново. |
| `DISCORD_CLIENT_ID` | для Discord | не задано | Application ID твоего приложения Discord (Developer Portal → General Information). Синхронизация с Discord включена, только когда заданы все четыре настройки `DISCORD_*` ниже. |
| `DISCORD_CLIENT_SECRET` | для Discord | не задано | OAuth2 client secret этого приложения. **Секрет.** |
| `DISCORD_BOT_TOKEN` | для Discord | не задано | Токен бота приложения (Bot → Reset Token). **Секрет.** |
| `DISCORD_GUILD_ID` | для Discord | не задано | ID твоего сервера Discord (включи режим разработчика, правый клик по серверу → Копировать ID сервера). |
| `DISCORD_SET_NICKNAMES` | нет | `true` | `false` запрещает Sovrel менять ники участников на сервере на имя их основного персонажа. |
| `AFFILIATION_INTERVAL_MINUTES` | нет | `60` | Как часто перепроверяются корпорация и альянс каждого персонажа, от 60 до 1440. CCP кеширует эти данные на час, так что меньшие значения не помогут. Пилот, ушедший из корпорации, теряет доступ в пределах этого интервала плюс до часа (Состояние системы показывает худший случай). Повышай только для очень больших установок. |
| `OIDC_AUTHORIZE_PER_MINUTE` | нет | `30` | Сколько запросов `/oauth/authorize` один IP клиента может сделать за минуту. Отдельно от лимита входа через EVE. От 1 до 10000. |
| `OIDC_TOKEN_PER_MINUTE` | нет | `120` | Сколько запросов `/oauth/token` и `/oauth/revoke` один client id с одного IP может сделать за минуту. От 1 до 10000. |
| `OIDC_TOKEN_IP_PER_MINUTE` | нет | `60` | Сколько таких запросов один IP может сделать за минуту, какой бы client id он ни отправлял. Не даёт вызывающему перебирать id, чтобы заставлять хешировать пароль на каждой попытке. От 1 до 10000. |
| `OIDC_JWKS_PER_MINUTE` | нет | `60` | Сколько запросов `/oauth/jwks` один IP клиента может сделать за минуту. От 1 до 10000. |
| `TELEMETRY_URL` | нет | приёмник проекта | Куда уходит добровольный ежедневный отчёт об использовании. `off` отключает его для этой установки, что бы ни показывал переключатель в Состоянии системы. Любое другое значение должно быть URL `https://` без имени пользователя и пароля, иначе Sovrel не запустится. Ничего не отправляется, пока суперадмин не включит отчёт. См. [Телеметрия](Telemetry.md). |
| `UPDATE_CHECK` | нет | `on` | Раз в день Sovrel спрашивает у GitHub последний релиз Sovrel, и Состояние системы сообщает, если вышел более новый. Ничего об этой установке не отправляется. `off` отключает это. См. [Телеметрия → Проверка обновлений](Telemetry.md#update-check). |
| `BACKUP_DIR` | нет | `./backups` | Docker Compose: папка, куда служба `backup` пишет ежедневные резервные копии базы. Копируй её за пределы сервера. См. [Эксплуатация → Резервные копии](Operations.md#backups). |
| `BACKUP_HOUR` | нет | `3` | Docker Compose: час (UTC, от 0 до 23) ежедневного резервного копирования. |
| `BACKUP_KEEP_DAYS` | нет | `14` | Docker Compose: копии старше этого числа дней удаляются; три самые новые остаются всегда. |
| `RUST_LOG` | нет | `core_api=info,esi_engine=info,tower_http=info,sqlx=warn` | Подробность логов. См. [Эксплуатация → Логи](Operations.md#logs). |
| `SOVREL_IMAGE` | рекомендуется | релизный тег в `docker-compose.yml` | Docker Compose: образ Sovrel для запуска. Задай `ghcr.io/thrainkrilleve/sovrel@sha256:…`, дайджест, который ты проверил через cosign ([Установка, шаг 2](Installation.md#2-get-sovrel-and-check-the-image)). |
| `POSTGRES_PASSWORD` | **да** | — | Docker Compose: пароль владельца схемы (`sovrel_owner`) встроенного PostgreSQL. Только буквы и цифры. Действует только при первом создании тома базы данных. **Секрет.** |
| `POSTGRES_APP_PASSWORD` | **да** | — | Docker Compose: пароль роли, под которой работает Sovrel (`sovrel_app`). Только буквы и цифры. Действует только при первом создании тома базы данных. **Секрет.** |
| `SOVREL_PORT` | нет | `8080` | Docker Compose: порт на `127.0.0.1`, на котором Sovrel опубликован на этой машине. |
| `SOVREL_DOMAIN` | с Caddy | `localhost` | Docker Compose, `--profile caddy`: домен, для которого Caddy получает сертификат. Его DNS должен указывать на этот сервер. |

## Типовые конфигурации

Это добавляется в `.env` поверх настроек, нужных любой установке
([Установка, шаг 3](Installation.md#3-fill-in-the-settings)).

**Локальное тестирование на своём ПК**

```ini
PUBLIC_URL=http://localhost:8080
```

Всегда открывай `http://localhost:8080`, а не `http://127.0.0.1:8080`. Браузеры считают их
разными сайтами, так что если их смешивать, вход ломается.

**Встроенный Caddy** (`docker compose --profile caddy up -d`)

```ini
PUBLIC_URL=https://auth.example.com
SOVREL_DOMAIN=auth.example.com
TRUST_CLOUDFLARE_IPS=false
```

**Cloudflare Tunnel** (служба `cloudflared`)

```ini
PUBLIC_URL=https://auth.example.com
TRUST_CLOUDFLARE_IPS=true
CLOUDFLARE_TUNNEL_TOKEN=<connector token>
```

Compose уже доверяет Caddy и коннектору, так что ни тому, ни другому `TRUSTED_PROXIES` не нужен.

**Обратный прокси, который у тебя уже есть:** задай `PUBLIC_URL`, а адрес прокси — в
`TRUSTED_PROXIES_EXTRA`, как в
[Установка, вариант C](Installation.md#option-c-a-reverse-proxy-you-already-run).

## Discord

1. В [Discord Developer Portal](https://discord.com/developers/applications) создай
   приложение. В разделе **OAuth2 → Redirects** добавь `PUBLIC_URL/discord/callback`
   (например, `https://auth.example.com/discord/callback`).
2. В разделе **Bot** сбрось и скопируй токен. Привилегированные intents не нужны.
3. Впиши четыре настройки `DISCORD_*` в `.env` и выполни `docker compose up -d`.
4. Открой **Администрирование → Управление доступом**. Если бота ещё нет на твоём сервере, в баннере там есть
   ссылка **Invite the bot** с нужными разрешениями (Manage Roles, Manage Nicknames, Create
   Instant Invite).
5. В Discord, **Настройки сервера → Роли**: перетащи роль бота **выше** всех ролей, которые должен выдавать
   Sovrel. Роли выше неё показываются в Sovrel как «(above the bot's role)», и их нельзя выбрать.
6. В Управлении доступом выбери роль Discord для State или группы. Пилоты привязывают аккаунт на странице
   **Подключённые сервисы**.

Sovrel добавляет или снимает только те роли, которые ты сопоставил со State или группой; другие роли участников
не трогаются. Бот никогда не может изменить ник владельца сервера, так что владелец видит «Nickname
not set»; это безвредно.

## Вход через Sovrel (OIDC)

Отдельной настройки для этого нет. Issuer, который используют другие приложения, — это `PUBLIC_URL`. Ключи подписи
создаёт Sovrel и шифрует их `VAULT_MASTER_KEYS`; потеря этого ключа означает, что Sovrel больше не может
подписывать ID-токены, пока ты не сменишь ключ подписи на странице **Администрирование → OIDC-клиенты** (для чего нужен
ключ хранилища, который работает сейчас).

Каждое приложение регистрируется на странице **Администрирование → OIDC-клиенты**. Шаги и пример клиента — в
[Эксплуатация → OIDC-клиенты](Operations.md#oidc-clients-sign-in-with-sovrel).

## Проверка настроек

Войди как суперадмин и открой **Администрирование → Состояние системы**. Там видны публичный URL, callback,
который ожидает Sovrel, импортированный релиз статических данных и то, как Sovrel видит твоё соединение: IP клиента,
протокол и доверен ли твой прокси. Там же есть предупреждения о частых ошибках. Каждое предупреждение
объяснено в [Устранение неполадок → Предупреждения Состояния системы](Troubleshooting.md#system-health-warnings).

Лог сервера никогда не выводит секреты. При запуске он пишет client id EVE, но никогда не секрет.
