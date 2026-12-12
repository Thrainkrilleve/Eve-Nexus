<!-- Configuration.md 的简体中文译文（草稿，尚未经母语者审校）。修改 Configuration.md 时请同步更新此页。 -->

# 配置

Sovrel 从环境变量读取设置。使用 Docker Compose 时，把它们写在 `docker-compose.yml` 旁边的 `.env` 文件中，
每次修改后运行 `docker compose up -d`。Compose 会重新创建设置有变化的容器；`docker compose restart` 不会读取修改后的 `.env`。

## Compose 如何传递设置

`sovrel` 容器本身不读取 `.env`。由 Compose 读取它，并传递 `docker-compose.yml` 中 `sovrel: environment:` 下列出的设置。因此：

- **来自 `.env`**：`VAULT_MASTER_KEYS`、`EVE_CLIENT_ID`、`EVE_CLIENT_SECRET`、`PUBLIC_URL`、`SOURCE_URL`、
  `TRUST_CLOUDFLARE_IPS`、`HSTS_INCLUDE_SUBDOMAINS`、`CONSENT_POLICY_VERSION`、`AFFILIATION_INTERVAL_MINUTES`、
  五个 `DISCORD_*` 设置、四个 `OIDC_*_PER_MINUTE` 限制、`TELEMETRY_URL`、`UPDATE_CHECK` 和 `RUST_LOG`。
- **由 compose 文件生成或固定**：`DATABASE_URL` 和 `DATABASE_MIGRATE_URL`（由 `POSTGRES_APP_PASSWORD` 和 `POSTGRES_PASSWORD` 生成）、
  `BIND_ADDR`、`TRUSTED_PROXIES`（加上 `TRUSTED_PROXIES_EXTRA`）、`CF_HEADER_PEERS`、`TUNNEL_ORIGIN`，以及
  `TUNNEL_CONNECTOR`（设置了 `CLOUDFLARE_TUNNEL_TOKEN` 时设置）。在 `.env` 中为它们设置的值会被忽略。

`.env` 中的其余设置用于配置 Compose 和其他服务：`SOVREL_IMAGE`、数据库密码、供 Caddy 使用的 `SOVREL_DOMAIN`、
供连接器使用的 `CLOUDFLARE_TUNNEL_TOKEN`、`SOVREL_PORT`，以及 `BACKUP_*` 设置。

## 参考

| 变量 | 必需 | 默认值 | 作用 |
|---|---|---|---|
| `DATABASE_URL` | **是** | 由 Compose 设置 | API 角色的 PostgreSQL 连接字符串。Compose 设为 `postgres://sovrel_app:<POSTGRES_APP_PASSWORD>@postgres:5432/sovrel`。该角色不拥有数据表。**机密**（包含密码）。 |
| `DATABASE_MIGRATE_URL` | **是** | 由 Compose 设置 | 表结构所有者的连接字符串。启动时以该角色运行迁移；之后只使用 `DATABASE_URL`。Compose 设为 `postgres://sovrel_owner:<POSTGRES_PASSWORD>@postgres:5432/sovrel`。没有它 Sovrel 不会启动（只有开发数据库可以只用一个角色，见[开发](Development.md#running-locally)）。**机密。** |
| `VAULT_MASTER_KEYS` | **是** | — | 已存储 ESI 令牌的加密密钥，格式 `1:<64 hex chars>`。多个密钥用逗号分隔：`1:<hex>,2:<hex>`。版本号最高的用于加密；列出的所有版本都可用于解密。登录 cookie 的密钥也由它派生。**机密。务必备份。** |
| `EVE_CLIENT_ID` | **是** | 空 | 你的 EVE 应用的 Client ID。为空时无法登录（IT 运维会发出警告）。 |
| `EVE_CLIENT_SECRET` | **是** | — | 你的 EVE 应用的 Secret Key。没有它 Sovrel 不会启动。**机密。** |
| `PUBLIC_URL` | **是** | — | 飞行员使用的确切地址（本地测试用 `http://localhost:8080`），末尾不带斜杠。它决定 SSO 回调（`PUBLIC_URL/sso/callback`）、OIDC issuer、安全 cookie（以 `https://` 开头时开启），以及登出和同意时的跨站检查。 |
| `SOURCE_URL` | 否 | `https://github.com/Thrainkrilleve/Sovrel` | 网页界面中链接的仓库，让使用这个安装的人可以获取其源代码（AGPL 第 13 条）。必须是不含用户名和密码的 `http` 或 `https` URL。否则该值会被忽略。 |
| `BIND_ADDR` | 否 | 由 Compose 设置 | Sovrel 在容器内监听的地址和端口。Compose 设为 `0.0.0.0:8080`，并只在 `127.0.0.1` 上发布端口（见 `SOVREL_PORT`）。 |
| `TRUSTED_PROXIES` | 否 | 由 Compose 设置 | 允许设置 `X-Forwarded-For` / `X-Forwarded-Proto` 的 IP 范围（CIDR），用逗号分隔。Compose 信任回环地址、内置的 Caddy（`172.31.250.10`）和 `cloudflared` 连接器（`172.31.250.11`），再加上 `TRUSTED_PROXIES_EXTRA`。条目可以是单个地址（`10.0.0.5` 表示 `10.0.0.5/32`）。 |
| `TRUSTED_PROXIES_EXTRA` | 否 | 空 | Docker Compose：为你自己的代理添加到 `TRUSTED_PROXIES` 的地址或范围，用逗号分隔。见[安装，方案 C](Installation.md#option-c-a-reverse-proxy-you-already-run)。 |
| `TRUST_CLOUDFLARE_IPS` | 否 | `false` | 流量经由 Cloudflare 到达时设为 `true`。这样 Sovrel 会信任 `CF-Connecting-IP` 作为真实的客户端 IP，并每天更新 Cloudflare 公布的 IP 范围。 |
| `CF_HEADER_PEERS` | 否 | 由 Compose 设置 | 除回环地址和 Cloudflare 自己的 IP 范围外，允许设置 `CF-Connecting-IP` 的对端。Compose 设为 `cloudflared` 连接器的地址。Caddy 是受信任的代理，但有意不列入，这样它就不能通过这个头选择客户端地址。只在 `TRUST_CLOUDFLARE_IPS=true` 时使用。 |
| `HSTS_INCLUDE_SUBDOMAINS` | 否 | `false` | 设为 `true` 时，Sovrel 通过 HTTPS 发送的 HSTS 头会加上 `includeSubDomains`。只有在上级域名下的所有名称都使用 HTTPS 时才设置。 |
| `CLOUDFLARE_TUNNEL_TOKEN` | 否 | 未设置 | 隧道的连接器令牌：来自 系统管理 → 隧道 或 Cloudflare 控制台安装命令中那串很长的 `eyJ...`，而不是隧道 ID。Compose 只把它传给 `cloudflared` 服务（一个独立的容器）；Sovrel 本身永远拿不到它。公共主机名的服务必须是 `http://sovrel:8080`。为空时连接器处于空闲状态。设置后，系统管理 → 隧道 变为只读。**机密。** |
| `CONSENT_POLICY_VERSION` | 否 | `4` | 飞行员在授予邮件、钱包、资产或合同访问权限之前所同意的条款文本的版本标签。默认文本包括背景审查和 HR 快照。修改该文本时请提高版本号；飞行员随后需要重新确认。 |
| `DISCORD_CLIENT_ID` | Discord 需要 | 未设置 | 你的 Discord 应用的 Application ID（Developer Portal → General Information）。只有下面四个 `DISCORD_*` 设置全部设置后，Discord 同步才会开启。 |
| `DISCORD_CLIENT_SECRET` | Discord 需要 | 未设置 | 该应用的 OAuth2 client secret。**机密。** |
| `DISCORD_BOT_TOKEN` | Discord 需要 | 未设置 | 该应用的机器人令牌（Bot → Reset Token）。**机密。** |
| `DISCORD_GUILD_ID` | Discord 需要 | 未设置 | 你的 Discord 服务器的 ID（开启开发者模式，右键点击服务器 → 复制服务器 ID）。 |
| `DISCORD_SET_NICKNAMES` | 否 | `true` | 设为 `false` 时，Sovrel 不再把成员的服务器昵称设为其主号的名字。 |
| `AFFILIATION_INTERVAL_MINUTES` | 否 | `60` | 多久重新检查一次每个角色的军团和联盟，60 到 1440。CCP 会把这些数据缓存一小时，所以设得更低没有用。离开军团的飞行员会在这个间隔再加最多一小时内失去访问权限（IT 运维会显示最坏情况）。只有非常大的安装才需要调高。 |
| `OIDC_AUTHORIZE_PER_MINUTE` | 否 | `30` | 每个客户端 IP 每分钟可以发起多少次 `/oauth/authorize` 请求。与 EVE 登录限制分开。1 到 10000。 |
| `OIDC_TOKEN_PER_MINUTE` | 否 | `120` | 同一 IP 上的同一个 client id 每分钟可以发起多少次 `/oauth/token` 和 `/oauth/revoke` 请求。1 到 10000。 |
| `OIDC_TOKEN_IP_PER_MINUTE` | 否 | `60` | 无论发送哪个 client id，一个 IP 每分钟可以发起多少次这类请求。防止调用者轮换 id，迫使每次尝试都做一次密码哈希。1 到 10000。 |
| `OIDC_JWKS_PER_MINUTE` | 否 | `60` | 每个客户端 IP 每分钟可以发起多少次 `/oauth/jwks` 请求。1 到 10000。 |
| `TELEMETRY_URL` | 否 | 项目的接收端 | 需主动开启的每日使用报告发往哪里。`off` 会为这个安装禁用它，无论 IT 运维上的开关如何。其他任何值都必须是不含用户名和密码的 `https://` URL，否则 Sovrel 不会启动。在超级管理员开启报告之前不会发送任何内容。见[遥测](Telemetry.md)。 |
| `UPDATE_CHECK` | 否 | `on` | Sovrel 每天向 GitHub 查询一次最新的 Sovrel 版本，有更新版本时 IT 运维会提示。不会发送关于这个安装的任何信息。`off` 关闭此功能。见[遥测 → 更新检查](Telemetry.md#update-check)。 |
| `BACKUP_DIR` | 否 | `./backups` | Docker Compose：`backup` 服务写入每日数据库备份的文件夹。把它复制到服务器之外。见[运维 → 备份](Operations.md#backups)。 |
| `BACKUP_HOUR` | 否 | `3` | Docker Compose：每日备份的时间（UTC 小时，0 到 23）。 |
| `BACKUP_KEEP_DAYS` | 否 | `14` | Docker Compose：超过这么多天的备份会被删除；最新的三份始终保留。 |
| `RUST_LOG` | 否 | `core_api=info,esi_engine=info,tower_http=info,sqlx=warn` | 日志详细程度。见[运维 → 日志](Operations.md#logs)。 |
| `SOVREL_IMAGE` | 推荐 | `docker-compose.yml` 中的版本标签 | Docker Compose：要运行的 Sovrel 镜像。设为 `ghcr.io/thrainkrilleve/sovrel@sha256:…`，即你用 cosign 检查过的摘要（[安装，第 2 步](Installation.md#2-get-sovrel-and-check-the-image)）。 |
| `POSTGRES_PASSWORD` | **是** | — | Docker Compose：内置 PostgreSQL 的表结构所有者（`sovrel_owner`）的密码。只含字母和数字。只在首次创建数据库卷时生效。**机密。** |
| `POSTGRES_APP_PASSWORD` | **是** | — | Docker Compose：Sovrel 运行时所用角色（`sovrel_app`）的密码。只含字母和数字。只在首次创建数据库卷时生效。**机密。** |
| `SOVREL_PORT` | 否 | `8080` | Docker Compose：Sovrel 在本机 `127.0.0.1` 上发布的端口。 |
| `SOVREL_DOMAIN` | 使用 Caddy 时 | `localhost` | Docker Compose，`--profile caddy`：Caddy 为其获取证书的域名。它的 DNS 必须指向这台服务器。 |

## 常见配置

这些写在 `.env` 中，在每个安装都需要的设置之上（[安装，第 3 步](Installation.md#3-fill-in-the-settings)）。

**在你自己的电脑上本地测试**

```ini
PUBLIC_URL=http://localhost:8080
```

始终访问 `http://localhost:8080`，不要用 `http://127.0.0.1:8080`。浏览器把它们当作不同的网站，混用会导致登录失败。

**内置 Caddy**（`docker compose --profile caddy up -d`）

```ini
PUBLIC_URL=https://auth.example.com
SOVREL_DOMAIN=auth.example.com
TRUST_CLOUDFLARE_IPS=false
```

**Cloudflare Tunnel**（`cloudflared` 服务）

```ini
PUBLIC_URL=https://auth.example.com
TRUST_CLOUDFLARE_IPS=true
CLOUDFLARE_TUNNEL_TOKEN=<connector token>
```

Compose 已经信任 Caddy 和连接器，所以两者都不需要 `TRUSTED_PROXIES`。

**你已有的反向代理**：设置 `PUBLIC_URL`，并把代理的地址写入 `TRUSTED_PROXIES_EXTRA`，做法同
[安装，方案 C](Installation.md#option-c-a-reverse-proxy-you-already-run)。

## Discord

1. 在 [Discord Developer Portal](https://discord.com/developers/applications) 中创建一个应用。在 **OAuth2 → Redirects** 下添加
   `PUBLIC_URL/discord/callback`（例如 `https://auth.example.com/discord/callback`）。
2. 在 **Bot** 下重置并复制令牌。不需要任何特权 intents。
3. 把四个 `DISCORD_*` 设置写入 `.env`，然后运行 `docker compose up -d`。
4. 打开**系统管理 → 访问控制**。如果机器人还不在你的服务器中，那里的横幅上有一个带正确权限（Manage Roles、Manage Nicknames、
   Create Instant Invite）的 **Invite the bot** 链接。
5. 在 Discord 的**服务器设置 → 身份组**中：把机器人的身份组拖到 Sovrel 要分配的所有身份组**之上**。位于它之上的身份组在
   Sovrel 中显示为“(above the bot's role)”，无法选择。
6. 在访问控制中，为某个 State 或群组选择一个 Discord 身份组。飞行员在**已连接服务**上关联他们的账户。

Sovrel 只会添加或移除你映射到 State 或群组的身份组；成员的其他身份组不受影响。机器人永远无法修改服务器所有者的昵称，
所以所有者会看到“Nickname not set”；这没有影响。

## 用 Sovrel 登录（OIDC）

这不需要额外的设置。其他应用使用的 issuer 就是 `PUBLIC_URL`。签名密钥由 Sovrel 创建，并用 `VAULT_MASTER_KEYS` 加密封存；
丢失这个密钥意味着 Sovrel 无法再签发 ID 令牌，直到你在**系统管理 → OIDC 客户端**上轮换签名密钥（这需要当前正在使用的保险库密钥）。

在**系统管理 → OIDC 客户端**上注册每个应用。步骤和示例客户端见[运维 → OIDC 客户端](Operations.md#oidc-clients-sign-in-with-sovrel)。

## 检查你的设置

以超级管理员身份登录，打开**系统管理 → IT 运维**。它会显示公开 URL、Sovrel 期望的回调地址、已导入的静态数据版本，
以及它如何看待你的连接：客户端 IP、协议，以及你的代理是否受信任。它还会对常见错误发出警告。每条警告都在
[故障排除 → IT 运维警告](Troubleshooting.md#it-page-warnings)中有解释。

服务器日志从不打印机密。启动时它会记录 EVE client id，但绝不会记录 secret。
