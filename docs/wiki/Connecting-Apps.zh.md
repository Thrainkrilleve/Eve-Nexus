<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Connecting-Apps.md 的简体中文译文（草稿，尚未经母语者审校）。修改 Connecting-Apps.md 时请同步更新此页。 -->

# 连接应用

如何让另一个应用（维基、论坛、星图工具、机器人）用 Sovrel 让飞行员登录、读取他们分享的内容，并替他们借用 EVE 访问权限。
Sovrel 是一个 OpenID Connect 提供方，所以任何 OIDC 库都可以用。应用由管理员注册；注册方法见
[运维 → OIDC 客户端](Operations.md#oidc-clients-sign-in-with-sovrel)。

示例中，Sovrel 运行在 `https://auth.example.com`（它的 `PUBLIC_URL`），应用运行在 `https://app.example.com`。

## 你从管理员那里得到什么

| 设置 | 值 |
|---|---|
| Issuer | `https://auth.example.com` |
| Client id | `svc_…` |
| Client secret | `svs_…`，只显示一次。公共客户端（仅 PKCE）没有 |
| Redirect URI | 与管理员注册的完全一致，例如 `https://app.example.com/callback`。只允许 `https`，开发时的 `http://localhost` 和 `http://127.0.0.1` 除外 |
| Scopes | 客户端可以请求的范围。`openid` 始终允许 |

其他一切都来自发现文档：

```sh
curl -s https://auth.example.com/.well-known/openid-configuration
```

它列出 authorize、token、userinfo、JWKS、revocation 和 end-session 的地址。Sovrel 只支持带 PKCE（S256）的授权码流程。

## 权限范围和声明

| 范围 | 应用得到什么 |
|---|---|
| `openid` | `sub`：Sovrel 账户 ID（UUID），绝不是角色 ID |
| `profile` | `name`（主号）、`preferred_username`、主号的角色、军团和联盟的 ID 与名称，以及 `character_id` / `character_name` |
| `groups` | `groups`（群组的 slug）和 `state`（State 的 slug） |
| `eve` | 一个 `eve` 对象，包含主号的角色、军团和联盟 |
| `characters` | 账户上的所有角色（包括小号），来自 userinfo 和读取 API |
| `offline_access` | 刷新令牌，前提是管理员开启了刷新令牌 |

Userinfo 还带有 `app_access: true`。只有在应用的访问规则允许该飞行员时 Sovrel 才会应答，所以需要“可以使用此应用”声明的应用可以指向它。

## 让飞行员登录

### 1. 把飞行员送到 Sovrel

生成 PKCE verifier 和 challenge、一个 `state` 和一个 `nonce`，保存在飞行员的会话中，然后把浏览器重定向到 authorize 地址。用 Python：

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

使用系统浏览器，不要用内嵌的 web view。飞行员需要时会用 EVE 登录，并在第一次或应用请求更多权限时看到同意界面。

`prompt=login` 或 `max_age` 会让飞行员重新用 EVE 登录。`prompt=none` 从不显示界面，而是返回 `login_required` 或 `consent_required`。

### 2. 交换授权码

Sovrel 会重定向到 `https://app.example.com/callback?code=…&state=…`。检查 `state`，然后在 60 秒内交换授权码。每个授权码只能用一次。

示例从 `$CLIENT_ID` 和 `$CLIENT_SECRET` 读取 client id 和 secret；不要把 secret 写进代码或留在 shell 历史中。

```sh
curl -s https://auth.example.com/oauth/token \
  -u "$CLIENT_ID:$CLIENT_SECRET" \
  -d grant_type=authorization_code \
  -d code="$CODE" \
  -d redirect_uri=https://app.example.com/callback \
  -d code_verifier="$VERIFIER"
```

公共客户端不使用 `-u`，而是发送 `-d client_id=$CLIENT_ID`。机密客户端也可以在请求体中发送 `client_id` 和 `client_secret`。返回：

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

只有在使用 `offline_access` 且开启了刷新令牌时，才会有 `refresh_token`。

### 3. 确认身份

要么用 `https://auth.example.com/oauth/jwks` 验证 ID 令牌（ES256）：`iss` 是 issuer，`aud` 是你的 client id，`nonce` 是你发送的那个。要么调用 userinfo：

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

每次登录时都把 `state` 和 `groups` 映射到你应用的角色。失去 State 或群组、或被列入黑名单的飞行员无法获得新令牌。

### 4. 保持登录

访问令牌和 ID 令牌有效期 10 分钟。使用刷新令牌：

```sh
curl -s https://auth.example.com/oauth/token \
  -u "$CLIENT_ID:$CLIENT_SECRET" \
  -d grant_type=refresh_token \
  -d refresh_token="$REFRESH_TOKEN"
```

每次刷新都会返回一个新的刷新令牌；保存新的，丢弃旧的。刷新令牌有效期 30 天。再次提交已用过的刷新令牌会撤销整个登录，
30 秒内的一次重试除外。

### 5. 登出

如果也要结束飞行员在 Sovrel 的会话，把浏览器送到 end-session 地址：

```text
https://auth.example.com/oauth/end_session?id_token_hint=<id token>&post_logout_redirect_uri=https://app.example.com/callback&state=<state>
```

飞行员确认后会返回 `post_logout_redirect_uri`，它必须是客户端已注册的 redirect URI 之一。如果只想作废你应用的令牌：

```sh
curl -s https://auth.example.com/oauth/revoke \
  -u "$CLIENT_ID:$CLIENT_SECRET" \
  -d token="$REFRESH_TOKEN" \
  -d token_type_hint=refresh_token
```

## 读取飞行员分享的内容

读取 API 使用同一个访问令牌。把它放在 `Authorization` 头中发送；放在查询字符串中的令牌会被拒绝。

| 路由 | 范围 | 返回 |
|---|---|---|
| `GET /ext/v1/me` | `openid` | `account_id`、已授予的 `scopes`、主号（需 `profile` 或 `eve`）、`state` 和 `groups`（需 `groups`） |
| `GET /ext/v1/me/groups` | `groups` | `state`（`{slug, name}` 或 `null`）和 `groups`（`[{slug, name}]`） |
| `GET /ext/v1/me/characters` | `characters` | 账户上的所有角色，主号在前 |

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

Sovrel 不知道时，`corporation` 和 `alliance` 为 `null`。错误的格式是 `{"error": "...", "error_description": "..."}`：

| 状态码 | `error` | 何时 |
|---|---|---|
| 400 | `invalid_request` | 令牌放在了查询字符串中 |
| 401 | `invalid_token` | 没有令牌，或令牌未知、已过期、已撤销或不再被允许 |
| 403 | `insufficient_scope` | 令牌缺少该路由所需的范围 |
| 429 | | 请求过多 |
| 503 | | Sovrel 正在维护 |

要检查令牌是否仍然有效，调用 `/ext/v1/me`。

## 借用 EVE 访问权限

机密应用可以为飞行员的某个角色借用一个短期的 ESI 访问令牌，因此不需要自己的 EVE 应用。管理员在客户端上勾选应用可以借用的类别，
飞行员在同意界面上同意，并且该角色必须在**角色与令牌**上分享这个类别。请从你的服务器调用，绝不要从浏览器调用：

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

然后用它调用 ESI，在 `expires_in` 到期之前一直保留：

```sh
curl -s https://esi.evetech.net/characters/2112345678/location \
  -H "Authorization: Bearer $ESI_TOKEN" \
  -H "X-Compatibility-Date: 2025-08-26"
```

你永远不会拿到刷新令牌，而且令牌只覆盖借出的范围。某个角色被拒绝借用的任何原因（未知、未同意、不允许、没有可借的）都返回同样的
`404 no_token`，所以应用无法探测哪些角色存在。其他返回：`401 invalid_client`（id 或 secret 错误）、`403 unauthorized_client`
（应用是公共的、已禁用或什么都不借用）、`429` 和 `503 temporarily_unavailable`（EVE SSO 故障；请重试）。
飞行员可以在**已连接服务**上看到每一次借用。

## 让管理员一步添加你的应用

在 `https://app.example.com/.well-known/sovrel-app.json` 提供一个清单，管理员只需在**系统管理 → OIDC 客户端 → Add an app**上输入你应用的地址：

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

`url` 是成员从 Sovrel 的**应用**菜单打开应用的地址。`setup_uri` 是可选的：有了它，管理员会得到一个 **Finish setup** 按钮，打开
`https://app.example.com/sovrel/setup?issuer=https://auth.example.com&code=svsu_…`。确认 `issuer` 是你预期的 Sovrel，
然后领取凭据（授权码只能用一次，有效期 15 分钟）：

```sh
curl -s https://auth.example.com/ext/v1/app-setup \
  -H "Content-Type: application/json" \
  -d '{"code": "svsu_…"}'
```

```json
{ "client_id": "svc_…", "client_secret": "svs_…", "issuer": "https://auth.example.com" }
```

把两者都保存好，其他一切从发现文档读取。

## 为 Alliance Auth 编写的应用

Userinfo 带有为 Alliance Auth 编写的星图类应用会读取的声明：主号的 `character_id` 和 `character_name`（需 `profile`），
一个扁平的 `characters` 列表，包含 `character_id`、`character_name`、`is_main`、`corporation_id`、`corporation_name`、
`alliance_id` 和 `alliance_name`（需 `characters`），以及 `app_access`。把这类应用的 issuer 指向 Sovrel，并把它的权限声明设为 `app_access`。
