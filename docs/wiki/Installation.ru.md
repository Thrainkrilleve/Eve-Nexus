<!-- Перевод Installation.md (черновик, ещё не проверен носителем языка). При изменении Installation.md обнови и эту страницу. -->

# Установка

Sovrel работает через Docker Compose: `docker-compose.yml` из репозитория запускает Sovrel, PostgreSQL
18 и ежедневное резервное копирование, а по желанию — Caddy или коннектор Cloudflare Tunnel для HTTPS.
Это единственный поддерживаемый способ установки. В первый раз закладывай около часа и сначала проверь
[Требования](Requirements.md).

1. [Зарегистрируй приложение EVE](#1-register-an-eve-application)
2. [Получи Sovrel и проверь образ](#2-get-sovrel-and-check-the-image)
3. [Заполни настройки](#3-fill-in-the-settings)
4. [Первый запуск](#4-first-start)
5. [Войди и сделай себя суперадмином](#5-sign-in-and-make-yourself-superadmin)
6. [Спрячь за HTTPS](#6-put-it-behind-https)
7. [Финальные проверки](#7-final-checks)

## 1. Зарегистрируй приложение EVE

1. Зайди на <https://developers.eveonline.com>, войди, открой **Applications** и выбери **Create new application**.
2. **Connection type:** *Authentication & API Access*.
3. **Permissions (scopes):** добавь все скоупы, которые Sovrel может запросить. Вход запрашивает identity и
   роли в корпорации; остальными категориями пилоты делятся позже, и EVE отклоняет любой запрос, который
   приложение не разрешает. Категории, которые ты выключишь на странице **Администрирование → Организация → What Sovrel
   asks pilots for**, никогда не запрашиваются. Полный список (на той странице видно точный используемый набор):

    ```text
    publicData esi-characters.read_corporation_roles.v1 esi-skills.read_skills.v1 esi-skills.read_skillqueue.v1 esi-clones.read_clones.v1 esi-clones.read_implants.v1 esi-universe.read_structures.v1 esi-location.read_location.v1 esi-location.read_ship_type.v1 esi-location.read_online.v1 esi-characters.read_contacts.v1 esi-characters.read_standings.v1 esi-killmails.read_killmails.v1 esi-corporations.read_contacts.v1 esi-alliances.read_contacts.v1 esi-wallet.read_character_wallet.v1 esi-assets.read_assets.v1 esi-contracts.read_character_contracts.v1 esi-search.search_structures.v1 esi-mail.read_mail.v1 esi-markets.read_character_orders.v1 esi-characters.read_notifications.v1 esi-fleets.read_fleet.v1 esi-fittings.read_fittings.v1 esi-fittings.write_fittings.v1
    ```

    Также добавь `esi-wallet.read_corporation_wallets.v1`, если лидеры будут подключать кошельки корпораций
    (Управление → Кошельки корпорации), и `esi-corporations.read_structures.v1`, если они будут подключать
    структуры (Операции → Структуры). Их запрашивают только эти входы для подключения.

    Добавить скоупы можно и позже; пилоты получат новые при следующем входе.

4. **Callback URL:** твой публичный адрес плюс `/sso/callback`. Он должен в точности совпадать с `PUBLIC_URL`,
   включая `https://` и без слеша в конце:
    - Рабочая установка: `https://auth.example.com/sso/callback`
    - Локальное тестирование: `http://localhost:8080/sso/callback`
5. Сохрани. Скопируй **Client ID** и **Secret Key**.

**Secret Key** — это **секрет**. Храни его в менеджере паролей. Если он утечёт, сгенерируй новый на той же
странице и обнови `EVE_CLIENT_SECRET`.

## 2. Получи Sovrel и проверь образ

Клонируй репозиторий и переключись на релиз, который хочешь запустить, чтобы compose-файл совпадал
с образом:

```bash
git clone https://github.com/Thrainkrilleve/Sovrel.git
cd Sovrel
git checkout v0.4.0
```

Теги релизов защищены, их нельзя переместить или удалить. Они перечислены на
[странице релизов](https://github.com/Thrainkrilleve/Sovrel/releases).

Sovrel запускается из подписанного релизного образа: Compose скачивает его, и на твоём сервере ничего не собирается,
кроме маленького образа коннектора `cloudflared` (из `docker/cloudflared/Dockerfile`).
Каждый релиз публикует образ в `ghcr.io/thrainkrilleve/sovrel` для `linux/amd64` и
`linux/arm64` с тегом версии (например, `v0.4.0`). Процесс релиза подписывает его
через [cosign](https://docs.sigstore.dev/) с OIDC-идентичностью GitHub, так что скачивать ключ не нужно:
подпись доказывает, что образ собран процессом релиза этого репозитория из тега
`v*`. Проверь его перед запуском:

```bash
cosign verify ghcr.io/thrainkrilleve/sovrel:v0.4.0 \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \
  --certificate-identity-regexp '^https://github.com/Thrainkrilleve/Sovrel/\.github/workflows/release\.yml@refs/tags/v'
```

Хороший результат показывает подпись и сообщает, что claims проверены. Любая ошибка значит, что образ
собран не процессом релиза: не запускай его. В выводе есть `docker-manifest-digest`
образа (`sha256:…`), который также указан в описании релиза. Каждый образ также
несёт SBOM и аттестацию происхождения сборки
(`docker buildx imagetools inspect <image> --format '{{ json .Provenance }}'`).

Закрепи этот дайджест в `.env` (следующий шаг), чтобы запускался именно тот образ, который ты проверил, даже если
тег когда-нибудь запушат снова:

```ini
SOVREL_IMAGE=ghcr.io/thrainkrilleve/sovrel@sha256:<digest from cosign verify>
```

Без `SOVREL_IMAGE` Compose запускает релизный тег, указанный в `docker-compose.yml`.

**v0.4.0 и старше:** их `docker-compose.yml` собирает образ на сервере, и в нём нет
`SOVREL_IMAGE`. Чтобы запускать там подписанный образ, создай рядом `docker-compose.override.yml`
(Compose читает его автоматически; для `!reset` нужен Compose 2.24 или новее):

```yaml
services:
  sovrel:
    build: !reset null
    image: ghcr.io/thrainkrilleve/sovrel@sha256:<digest from cosign verify>
```

## 3. Заполни настройки

Скопируй шаблон:

```bash
cp .env.example .env
```

Сгенерируй ключ хранилища, которым шифруется токен ESI каждого пилота:

```bash
python3 -c "import secrets;print('1:'+secrets.token_hex(32))"
```

В Windows без Python используй PowerShell (криптографически стойко):

```powershell
$b = New-Object byte[] 32; [Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($b); '1:' + -join ($b | % { $_.ToString('x2') })
```

В `.env` задай как минимум:

| Настройка | Значение |
|---|---|
| `POSTGRES_PASSWORD` | Длинный случайный пароль, только буквы и цифры. Владелец схемы. |
| `POSTGRES_APP_PASSWORD` | Другой длинный случайный пароль, только буквы и цифры. Роль, под которой работает Sovrel. |
| `VAULT_MASTER_KEYS` | `1:`, а за ним 64 hex-символа, которые ты только что сгенерировал. **Сделай резервную копию.** |
| `EVE_CLIENT_ID`, `EVE_CLIENT_SECRET` | Из шага 1 |
| `PUBLIC_URL` | Адрес, которым пользуются пилоты, например `https://auth.example.com` (`http://localhost:8080` для локального тестирования) |
| `SOVREL_IMAGE` | Рекомендуется: `ghcr.io/thrainkrilleve/sovrel@sha256:…`, дайджест, который ты проверил на шаге 2 |

Compose не запускается, пока любая из первых шести пуста, и называет недостающую.

`docker-compose.yml` собирает `DATABASE_URL` и `DATABASE_MIGRATE_URL` из двух паролей
и сам задаёт `BIND_ADDR`, `TRUSTED_PROXIES` и `CF_HEADER_PEERS`. Все настройки
описаны в [Настройке](Configuration.md).

**Сделай резервную копию `VAULT_MASTER_KEYS` прямо сейчас** где-нибудь не на сервере (в менеджере паролей). Если
ты его потеряешь, все сохранённые токены станут нечитаемыми и каждому пилоту придётся войти снова. Весь файл `.env`
— **секрет**: ограничь доступ к нему учётной записью, от которой запускается Docker (`chmod 600 .env` в Linux).

## 4. Первый запуск

```bash
docker compose up -d
docker compose logs -f sovrel
```

Compose скачивает образы. Затем Sovrel ждёт, пока PostgreSQL сообщит, что он здоров, и создаёт свои
таблицы. Удачный первый запуск пишет в лог по порядку:

```text
EVE SSO configured client_id=…
PostgreSQL connected and migrations verified
Sovrel core-api listening bind=0.0.0.0:8080 public_url=https://auth.example.com
New CCP SDE release detected; importing …
SDE import committed release=… types=… systems=…
```

Импорт статических данных занимает 10–60 секунд. Пока он не закончится, предметы и системы показываются числами.
Теперь Sovrel доступен на `http://localhost:8080`, только с этой машины.

Если вместо этого он остановился с ошибкой, найди её в [Устранении неполадок](Troubleshooting.md#server-wont-start).

## 5. Войди и сделай себя суперадмином

1. Открой `PUBLIC_URL` в браузере. EVE возвращает тебя на `PUBLIC_URL/sso/callback`, так что это
   работает, когда этот адрес доходит до Sovrel: на тестовой установке с `http://localhost:8080` или
   после [шага 6](#6-put-it-behind-https). Чтобы создать туннель Cloudflare из Sovrel до этого
   (шаг 6, вариант A), войди на сервере через
   [локальную учётную запись админа](Operations.md#local-admin-account).
2. Выбери **Sign in with EVE Online** и войди своим основным персонажем.
3. Новые аккаунты начинают как **Guest** без прав админа. Повысь свой аккаунт один раз, через
   базу данных (замени `Your Main Name`):

```bash
docker compose exec postgres psql -U sovrel_owner -d sovrel -c \
 "WITH promoted AS (
    UPDATE accounts SET is_superadmin = TRUE
    WHERE id = (
      SELECT account_id FROM characters
      WHERE character_name = 'Your Main Name' AND is_main
    )
    RETURNING id
  )
  INSERT INTO audit_logs (actor_account_id, action, target_type, target_id, metadata)
  SELECT id, 'account.superadmin_granted', 'account', id::text, '{\"via\":\"install\"}'::jsonb
  FROM promoted;"
```

Вывод должен быть `INSERT 0 1`. Обнови страницу, и в меню появится раздел **Администрирование**.
Делай это только для тех, у кого должен быть полный контроль. Суперадмин обходит все проверки разрешений.
Условие `is_main` значит, что переименованного твинка недостаточно. Затем открой **Безопасность** и добавь ключ доступа
или ключ безопасности: выдача суперадмина кому-либо ещё через веб требует его
([MFA для админов](Operations.md#admin-mfa-passkeys-and-authenticator-app)).

## 6. Спрячь за HTTPS

Sovrel говорит на обычном HTTP, и Compose публикует его только на `127.0.0.1`. Что-то перед
ним должно обеспечивать HTTPS. Выбери **один** вариант.

### Вариант A: Cloudflare Tunnel (без открытых портов)

`cloudflared` работает как отдельная служба Compose, только с токеном коннектора: без ключа хранилища, без
пароля базы данных и без маршрута к PostgreSQL. Sovrel может сам создать туннель, его публичное
имя хоста и DNS-запись. Тебе нужен домен в Cloudflare.

1. Создай API-токен Cloudflare на <https://dash.cloudflare.com/profile/api-tokens>
   (**Create Token → Create Custom Token**) с этими тремя разрешениями и ограничь
   **Zone Resources** доменом, который будет использовать Sovrel:
    - Account › **Cloudflare Tunnel** › Edit
    - Zone › **DNS** › Edit
    - Zone › **Zone** › Read
2. В `.env` задай адрес, которым будут пользоваться пилоты, затем выполни `docker compose up -d`:

    ```ini
    PUBLIC_URL=https://auth.example.com
    TRUST_CLOUDFLARE_IPS=true
    ```

    Compose уже доверяет адресу коннектора; `TRUSTED_PROXIES` задавать не нужно.

3. На сервере открой `http://localhost:8080`, войди как суперадмин (или через
   [локальную учётную запись админа](Operations.md#local-admin-account) на `/admin-login`) и открой
   **Администрирование → Туннель**.
   Введи имя хоста (`auth.example.com`), вставь API-токен и нажми **Create the tunnel**.
   Если для этого имени уже есть DNS-запись, Sovrel остановится и сообщит об этом; выбирай **Replace the record**,
   только если старую запись можно убрать (например, она указывала на старый туннель).
4. Страница показывает токен коннектора **один раз** и не сохраняет его. Впиши его в
   `CLOUDFLARE_TUNNEL_TOKEN` в `.env` и выполни `docker compose up -d`. Служба публичного имени хоста —
   `http://sovrel:8080`. Открой `https://auth.example.com` и дальше входи уже там.

Sovrel хранит API-токен Cloudflare зашифрованным ключом хранилища, так что для смены имени хоста
или удаления туннеля он больше не нужен; чтобы заменить его, вставь новый там же. При смене ключа хранилища он
переходит на новый ключ. Sovrel не запускает и не останавливает `cloudflared`. **Remove** удаляет туннель
и его DNS-запись в Cloudflare. Если
Cloudflare сообщает, что соединение ещё есть, останови коннектор командой `docker compose stop cloudflared`.

Пока `PUBLIC_URL` указывает на туннель, `http://localhost:8080` по-прежнему работает для админов на
самом сервере, так что ты не запрёшь себя снаружи, если туннель упадёт.

**Туннель уже есть?** Задай в `CLOUDFLARE_TUNNEL_TOKEN` его токен коннектора: длинную
строку `eyJ...` из команды установки в панели, а не ID туннеля. В панели Cloudflare укажи службой публичного
имени хоста `http://sovrel:8080`. Профиля compose для туннеля нет; при пустом токене коннектор
простаивает. Тогда Администрирование → Туннель остаётся
только для чтения.

**Обновление установки, где cloudflared работал внутри контейнера sovrel.** Раньше службой публичного имени хоста
был `http://127.0.0.1:8080` — процесс API в том же контейнере.
Теперь коннектор — другой контейнер, так что этот адрес — его собственный loopback, и туннель
не дойдёт до Sovrel. В панели Cloudflare укажи службой публичного имени хоста
`http://sovrel:8080`, оставь `CLOUDFLARE_TUNNEL_TOKEN` в `.env` и выполни `docker compose up -d`.
У туннеля, созданного на странице Администрирование → Туннель до этого изменения, в Cloudflare всё ещё старый origin;
открой Администрирование → Туннель, сохрани имя хоста ещё раз (это перезапишет origin), скопируй новый токен
коннектора в `CLOUDFLARE_TUNNEL_TOKEN` и пересоздай контейнеры.

Этот `docker compose up` падает с `Pool overlaps with other one on this address space`, пока
существует старая сеть `<project>_sovrel` на `172.31.250.0/24`, потому что новая пограничная
сеть использует ту же подсеть. Выполни `docker compose down`, затем
`docker network rm <project>_sovrel`, затем `docker compose up -d`. Этот compose-файл задаёт
имя проекта `sovrel`, так что сеть называется `sovrel_sovrel`, если имя проекта не было
переопределено.

### Вариант B: Caddy (встроенный, автоматические сертификаты)

В compose-файле есть профиль `caddy`, который получает сертификат для твоего домена и перенаправляет на
Sovrel. Направь DNS домена на этот сервер и открой к нему порты 80 и 443, затем в `.env`:

```ini
PUBLIC_URL=https://auth.example.com
SOVREL_DOMAIN=auth.example.com
```

```bash
docker compose --profile caddy up -d
```

Compose уже доверяет адресу Caddy; `TRUSTED_PROXIES` задавать не нужно. Продолжай использовать
`--profile caddy` при каждом следующем `docker compose up` или задай `COMPOSE_PROFILES=caddy` в `.env`.

### Вариант C: обратный прокси, который у тебя уже есть

Прокси на том же сервере (nginx, твой собственный Caddy, Traefik) может перенаправлять на
`http://127.0.0.1:8080` (`SOVREL_PORT` в `.env` меняет порт). Он должен передавать
`X-Forwarded-For` и `X-Forwarded-Proto`, например в nginx:

```nginx
location / {
    proxy_pass http://127.0.0.1:8080;
    proxy_set_header Host $host;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    proxy_set_header X-Forwarded-Proto $scheme;
}
```

Соединения с опубликованным портом приходят в Sovrel со шлюза сети Docker, которому
Compose по умолчанию не доверяет, так что Sovrel игнорирует эти заголовки, пока ты его не перечислишь. Войди
и открой **Администрирование → Состояние системы**: там этот адрес показан как «Connecting peer». Впиши его в
`.env` и выполни `docker compose up -d`:

```ini
TRUSTED_PROXIES_EXTRA=<connecting peer>
```

Вариант B обходится без этого шага.

**Что бы ты ни выбрал:** `PUBLIC_URL` должен быть ровно тем адресом, который набирают пилоты, а callback
приложения EVE должен быть `PUBLIC_URL/sso/callback`. После переключения открой
**Администрирование → Состояние системы**. Там должно быть `Detected protocol: https` и никаких предупреждений.

## 7. Финальные проверки

- [ ] `https://auth.example.com` открывается, и **Sign in with EVE Online** работает с телефона через мобильный интернет (вне твоей сети).
- [ ] **Администрирование → Состояние системы** показывает Status `ok`, Database `connected`, релиз SDE, протокол `https` и никаких предупреждений.
- [ ] Привязка твинка работает: **Персонажи и токены → + Link Alt Character**.
- [ ] `VAULT_MASTER_KEYS` и секрет EVE лежат в твоём менеджере паролей.
- [ ] Служба `backup` записала первую резервную копию, и папка с копиями копируется за пределы сервера ([Эксплуатация → Резервные копии](Operations.md#backups)).
- [ ] Sovrel поднимается после перезагрузки. У каждой службы `restart: unless-stopped`, так что нужно только, чтобы сам Docker стартовал при загрузке (в Docker Desktop включи запуск при входе в систему).

Готово. Теперь пилоты могут входить по твоему публичному адресу.
