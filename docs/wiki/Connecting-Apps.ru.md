<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Перевод Connecting-Apps.md (черновик, ещё не проверен носителем языка). При изменении Connecting-Apps.md обнови и эту страницу. -->

# Подключение приложений

Как сделать так, чтобы другое приложение (вики, форум, маппер, бот) пускало пилотов через Sovrel, читало
то, чем они делятся, и брало для них взаймы доступ к EVE. Sovrel — провайдер OpenID Connect, так что подойдёт любая
библиотека OIDC. Приложение регистрирует админ; регистрация описана в
[Эксплуатация → OIDC-клиенты](Operations.md#oidc-clients-sign-in-with-sovrel).

В примерах Sovrel работает по адресу `https://auth.example.com` (его `PUBLIC_URL`), а приложение — по
`https://app.example.com`.

## Что ты получаешь от админа

| Параметр | Значение |
|---|---|
| Issuer | `https://auth.example.com` |
| Client id | `svc_…` |
| Client secret | `svs_…`, показывается один раз. У публичных клиентов (только PKCE) его нет |
| Redirect URI | Ровно то, что зарегистрировал админ, например `https://app.example.com/callback`. Только `https`, кроме `http://localhost` и `http://127.0.0.1` для разработки |
| Scopes | Что клиент может запрашивать. `openid` разрешён всегда |

Всё остальное берётся из discovery:

```sh
curl -s https://auth.example.com/.well-known/openid-configuration
```

Там перечислены адреса authorize, token, userinfo, JWKS, revocation и end-session. Sovrel
поддерживает только authorization code flow с PKCE (S256).

## Скоупы и claims

| Скоуп | Что получает приложение |
|---|---|
| `openid` | `sub`: ID аккаунта Sovrel (UUID), никогда не ID персонажа |
| `profile` | `name` (основной персонаж), `preferred_username`, ID и названия персонажа, корпорации и альянса мейна, а также `character_id` / `character_name` |
| `groups` | `groups` (slug-и групп) и `state` (slug State) |
| `eve` | один объект `eve` с персонажем, корпорацией и альянсом мейна |
| `characters` | все персонажи аккаунта, включая твинков, из userinfo и API чтения |
| `offline_access` | refresh-токен, если админ включил refresh-токены |

Userinfo также содержит `app_access: true`. Sovrel отвечает, только пока правила доступа приложения пускают
пилота, так что приложение, которому нужен claim «может пользоваться этим приложением», может опираться на него.

## Вход пилота

### 1. Отправь пилота в Sovrel

Создай PKCE verifier и challenge, `state` и `nonce`, сохрани их в сессии пилота
и перенаправь браузер на адрес authorize. На Python:

```python
import base64, hashlib, secrets
from urllib.parse import urlencode

verifier = secrets.token_urlsafe(64)
challenge = base64.urlsafe_b64encode(
    hashlib.sha256(verifier.encode()).digest()
).rstrip(b"=").decode()
state, nonce = secrets.token_urlsafe(16), secrets.token_urlsafe(16)

url = "https://auth.example.com/oauth/authorize?" + urlencode({
    "response_type": "code",
    "client_id": "svc_…",
    "redirect_uri": "https://app.example.com/callback",
    "scope": "openid profile groups",
    "state": state,
    "nonce": nonce,
    "code_challenge": challenge,
    "code_challenge_method": "S256",
})
```

Используй системный браузер, а не встроенный web view. Пилот при необходимости входит через EVE
и в первый раз, или когда приложение просит больше, видит экран согласия.

`prompt=login` или `max_age` заставляет пилота снова войти через EVE. `prompt=none` никогда не показывает
экран и вместо этого отвечает `login_required` или `consent_required`.

### 2. Обменяй код

Sovrel перенаправляет на `https://app.example.com/callback?code=…&state=…`. Проверь `state`, затем
обменяй код в течение 60 секунд. Код работает один раз.

Примеры читают client id и secret из `$CLIENT_ID` и `$CLIENT_SECRET`; не держи
секрет в коде и в истории оболочки.

```sh
curl -s https://auth.example.com/oauth/token \
  -u "$CLIENT_ID:$CLIENT_SECRET" \
  -d grant_type=authorization_code \
  -d code="$CODE" \
  -d redirect_uri=https://app.example.com/callback \
  -d code_verifier="$VERIFIER"
```

Публичный клиент не передаёт `-u`, а вместо этого отправляет `-d client_id=$CLIENT_ID`. Конфиденциальный
клиент может также отправить `client_id` и `client_secret` в теле запроса. Ответ:

```json
{
  "access_token": "…",
  "token_type": "Bearer",
  "expires_in": 600,
  "id_token": "eyJ…",
  "refresh_token": "…",
  "scope": "openid profile groups"
}
```

`refresh_token` есть только с `offline_access` и включёнными refresh-токенами.

### 3. Проверь, кто это

Либо проверь ID-токен (ES256) по `https://auth.example.com/oauth/jwks`: `iss` — это
issuer, `aud` — твой client id, `nonce` — тот, что ты отправил. Либо вызови userinfo:

```sh
curl -s https://auth.example.com/oauth/userinfo \
  -H "Authorization: Bearer $ACCESS_TOKEN"
```

```json
{
  "sub": "5f0c…",
  "name": "Pilot Name",
  "character_id": 2112345678,
  "character_name": "Pilot Name",
  "groups": ["capitals", "fc"],
  "state": "member",
  "app_access": true
}
```

При каждом входе сопоставляй `state` и `groups` с ролями своего приложения. Пилот, потерявший State
или группу или попавший в чёрный список, не может получить новый токен.

### 4. Поддерживай вход

Access- и ID-токены живут 10 минут. С refresh-токеном:

```sh
curl -s https://auth.example.com/oauth/token \
  -u "$CLIENT_ID:$CLIENT_SECRET" \
  -d grant_type=refresh_token \
  -d refresh_token="$REFRESH_TOKEN"
```

Каждое обновление возвращает новый refresh-токен; сохрани его, а старый выброси. Refresh-токены живут
30 дней. Повторное предъявление уже использованного отзывает весь вход, кроме одного повтора в течение
30 секунд.

### 5. Выход

Чтобы завершить и сессию пилота в Sovrel, отправь браузер на адрес end-session:

```text
https://auth.example.com/oauth/end_session?id_token_hint=<id token>&post_logout_redirect_uri=https://app.example.com/callback&state=<state>
```

Пилот подтверждает и возвращается на `post_logout_redirect_uri`, который должен быть одним из
зарегистрированных redirect URI клиента. Чтобы сбросить только токены своего приложения:

```sh
curl -s https://auth.example.com/oauth/revoke \
  -u "$CLIENT_ID:$CLIENT_SECRET" \
  -d token="$REFRESH_TOKEN" \
  -d token_type_hint=refresh_token
```

## Читай то, чем делится пилот

API чтения принимает тот же access-токен. Передавай его в заголовке `Authorization`; токен в
строке запроса отклоняется.

| Маршрут | Скоуп | Возвращает |
|---|---|---|
| `GET /ext/v1/me` | `openid` | `account_id`, выданные `scopes`, мейна (с `profile` или `eve`), `state` и `groups` (с `groups`) |
| `GET /ext/v1/me/groups` | `groups` | `state` (`{slug, name}` или `null`) и `groups` (`[{slug, name}]`) |
| `GET /ext/v1/me/characters` | `characters` | Все персонажи аккаунта, мейн первым |

```sh
curl -s https://auth.example.com/ext/v1/me/characters \
  -H "Authorization: Bearer $ACCESS_TOKEN"
```

```json
{
  "characters": [
    {
      "character_id": 2112345678,
      "name": "Pilot Name",
      "is_main": true,
      "corporation": { "id": 98000001, "name": "Corp Name" },
      "alliance": { "id": 99000001, "name": "Alliance Name" }
    }
  ]
}
```

`corporation` и `alliance` равны `null`, когда Sovrel их не знает. Ошибки выглядят так:
`{"error": "...", "error_description": "..."}`:

| Статус | `error` | Когда |
|---|---|---|
| 400 | `invalid_request` | Токен был в строке запроса |
| 401 | `invalid_token` | Токена нет, или он неизвестен, истёк, отозван или больше не разрешён |
| 403 | `insufficient_scope` | У токена нет скоупа этого маршрута |
| 429 | | Слишком много запросов |
| 503 | | Sovrel на обслуживании |

Чтобы проверить, что токен ещё действителен, вызови `/ext/v1/me`.

## Взять доступ к EVE взаймы

Конфиденциальное приложение может взять взаймы короткоживущий access-токен ESI для одного из персонажей пилота,
и тогда ему не нужно собственное приложение EVE. Админ отмечает у клиента категории, которые приложение может брать
взаймы, пилот соглашается на экране согласия, а персонаж должен делиться этой
категорией на странице **Персонажи и токены**. Вызывай это со своего сервера, никогда из браузера:

```sh
curl -s https://auth.example.com/ext/v1/esi-token \
  -u "$CLIENT_ID:$CLIENT_SECRET" \
  -H "Content-Type: application/json" \
  -d '{"character_id": 2112345678}'
```

```json
{
  "access_token": "eyJ…",
  "token_type": "Bearer",
  "expires_in": 1140,
  "scopes": ["esi-location.read_location.v1", "esi-location.read_online.v1"],
  "character_id": 2112345678
}
```

Затем обращайся с ним к ESI и храни его, пока не истечёт `expires_in`:

```sh
curl -s https://esi.evetech.net/characters/2112345678/location \
  -H "Authorization: Bearer $ESI_TOKEN" \
  -H "X-Compatibility-Date: 2025-08-26"
```

Refresh-токен ты никогда не получаешь, а токен покрывает только одолженные скоупы. Любая причина, по которой
для персонажа могут отказать (неизвестен, нет согласия, не разрешено, нечего одолжить), даёт один и тот же
ответ `404 no_token`, так что приложение не может выяснить, какие персонажи существуют. Другие ответы: `401
invalid_client` (неверный id или secret), `403 unauthorized_client` (приложение публичное, отключено или
ничего не берёт взаймы), `429` и `503 temporarily_unavailable` (EVE SSO недоступен; попробуй ещё раз).
Пилот видит каждую выдачу на странице **Подключённые сервисы**.

## Пусть админы добавляют твоё приложение за один шаг

Отдавай манифест по адресу `https://app.example.com/.well-known/sovrel-app.json`, и админу останется только
ввести адрес приложения на странице **Администрирование → OIDC-клиенты → Add an app**:

```json
{
  "name": "Wormhole mapper",
  "client_type": "confidential",
  "redirect_uris": ["https://app.example.com/callback"],
  "scopes": ["openid", "profile", "characters", "groups", "offline_access"],
  "refresh_tokens": true,
  "esi_categories": ["location"],
  "setup_uri": "https://app.example.com/sovrel/setup",
  "url": "https://app.example.com/"
}
```

`url` — это адрес, по которому участники открывают приложение из меню **Приложения** в Sovrel. `setup_uri` необязателен: с
ним админ получает кнопку **Finish setup**, которая открывает
`https://app.example.com/sovrel/setup?issuer=https://auth.example.com&code=svsu_…`. Проверь,
что `issuer` — ожидаемый тобой Sovrel, затем забери учётные данные (код работает один раз, 15
минут):

```sh
curl -s https://auth.example.com/ext/v1/app-setup \
  -H "Content-Type: application/json" \
  -d '{"code": "svsu_…"}'
```

```json
{ "client_id": "svc_…", "client_secret": "svs_…", "issuer": "https://auth.example.com" }
```

Сохрани оба значения, а всё остальное читай из discovery.

## Приложения, написанные для Alliance Auth

Userinfo содержит claims, которые читают приложения в стиле мапперов, написанные для Alliance Auth:
`character_id` и `character_name` для мейна (с `profile`), плоский список `characters`
с `character_id`, `character_name`, `is_main`, `corporation_id`, `corporation_name`,
`alliance_id` и `alliance_name` (с `characters`), а также `app_access`. Укажи issuer такого приложения
на Sovrel, а его claim разрешения — на `app_access`.
