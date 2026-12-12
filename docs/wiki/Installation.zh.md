<!-- Installation.md 的简体中文译文（草稿，尚未经母语者审校）。修改 Installation.md 时请同步更新此页。 -->

# 安装

Sovrel 通过 Docker Compose 运行：仓库中的 `docker-compose.yml` 会启动 Sovrel、PostgreSQL 18 和每日备份服务，
并可选地启动 Caddy 或 Cloudflare Tunnel 连接器来提供 HTTPS。这是唯一受支持的安装方式。第一次安装预计需要一小时左右，
请先查看[要求](Requirements.md)。

1. [注册 EVE 应用](#1-register-an-eve-application)
2. [获取 Sovrel 并检查镜像](#2-get-sovrel-and-check-the-image)
3. [填写设置](#3-fill-in-the-settings)
4. [首次启动](#4-first-start)
5. [登录并把自己设为超级管理员](#5-sign-in-and-make-yourself-superadmin)
6. [放到 HTTPS 后面](#6-put-it-behind-https)
7. [最终检查](#7-final-checks)

## 1. 注册 EVE 应用

1. 打开 <https://developers.eveonline.com>，登录，进入 **Applications**，选择 **Create new application**。
2. **Connection type**：*Authentication & API Access*。
3. **Permissions (scopes)**：添加 Sovrel 可能请求的所有权限范围。登录只请求身份和军团角色；其他类别由飞行员之后分享，
   而 EVE 会拒绝应用未允许的任何请求。你在**系统管理 → 组织 → What Sovrel asks pilots for**中关闭的类别永远不会被请求。
   完整列表（那个页面会显示实际使用的确切集合）：

    ```text
    publicData esi-characters.read_corporation_roles.v1 esi-skills.read_skills.v1 esi-skills.read_skillqueue.v1 esi-clones.read_clones.v1 esi-clones.read_implants.v1 esi-universe.read_structures.v1 esi-location.read_location.v1 esi-location.read_ship_type.v1 esi-location.read_online.v1 esi-characters.read_contacts.v1 esi-characters.read_standings.v1 esi-killmails.read_killmails.v1 esi-corporations.read_contacts.v1 esi-alliances.read_contacts.v1 esi-wallet.read_character_wallet.v1 esi-assets.read_assets.v1 esi-contracts.read_character_contracts.v1 esi-search.search_structures.v1 esi-mail.read_mail.v1 esi-markets.read_character_orders.v1 esi-characters.read_notifications.v1 esi-fleets.read_fleet.v1 esi-fittings.read_fittings.v1 esi-fittings.write_fittings.v1
    ```

    如果领导要连接军团钱包（管理 → 军团钱包），还要添加 `esi-wallet.read_corporation_wallets.v1`；如果要连接建筑
    （行动 → 建筑），还要添加 `esi-corporations.read_structures.v1`。只有这些连接时的登录会请求它们。

    之后也可以再添加；飞行员下次登录时会获得新的权限范围。

4. **Callback URL**：你的公开地址加上 `/sso/callback`。它必须与 `PUBLIC_URL` 完全一致，包括 `https://`，且末尾没有斜杠：
    - 生产环境：`https://auth.example.com/sso/callback`
    - 本地测试：`http://localhost:8080/sso/callback`
5. 保存。复制 **Client ID** 和 **Secret Key**。

**Secret Key** 是**机密**。把它保存在密码管理器中。如果泄露，在同一页面重新生成，并更新 `EVE_CLIENT_SECRET`。

## 2. 获取 Sovrel 并检查镜像

克隆仓库并检出你要运行的版本，让 compose 文件与镜像一致：

```bash
git clone https://github.com/Thrainkrilleve/Sovrel.git
cd Sovrel
git checkout v0.5.0
```

版本标签受保护，不能移动或删除。[版本发布页面](https://github.com/Thrainkrilleve/Sovrel/releases)列出了所有标签。

Sovrel 从已签名的发布镜像运行：Compose 会拉取它，你的服务器上除了小小的 `cloudflared` 连接器镜像
（来自 `docker/cloudflared/Dockerfile`）之外不构建任何东西。每个版本都会把镜像发布到 `ghcr.io/thrainkrilleve/sovrel`，
支持 `linux/amd64` 和 `linux/arm64`，并以版本号作为标签（例如 `v0.5.0`）。发布工作流使用 GitHub 的 OIDC 身份，
通过 [cosign](https://docs.sigstore.dev/) 为它签名，所以无需下载任何密钥：签名证明镜像是由本仓库的发布工作流从 `v*` 标签构建的。
运行之前先检查：

```bash
cosign verify ghcr.io/thrainkrilleve/sovrel:v0.5.0 \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \
  --certificate-identity-regexp '^https://github.com/Thrainkrilleve/Sovrel/\.github/workflows/release\.yml@refs/tags/v'
```

结果正常时会列出签名，并说明声明已通过验证。任何错误都表示镜像不是由发布工作流构建的：不要运行它。
输出中包含镜像的 `docker-manifest-digest`（`sha256:…`），发布说明中也会给出。每个镜像还附带 SBOM 和构建来源证明
（`docker buildx imagetools inspect <image> --format '{{ json .Provenance }}'`）。

在 `.env` 中固定这个摘要（下一步），这样即使某个标签被重新推送，你运行的也正是你检查过的镜像：

```ini
SOVREL_IMAGE=ghcr.io/thrainkrilleve/sovrel@sha256:<digest from cosign verify>
```

不设置 `SOVREL_IMAGE` 时，Compose 运行 `docker-compose.yml` 中指定的版本标签。

**v0.4.0 及更早版本**：它们的 `docker-compose.yml` 会在服务器上构建镜像，并且没有 `SOVREL_IMAGE`。
要在这些版本上运行签名镜像，请在旁边创建 `docker-compose.override.yml`（Compose 会自动读取它；`!reset` 需要 Compose 2.24 或更新版本）：

```yaml
services:
  sovrel:
    build: !reset null
    image: ghcr.io/thrainkrilleve/sovrel@sha256:<digest from cosign verify>
```

## 3. 填写设置

复制模板：

```bash
cp .env.example .env
```

生成保险库密钥，它用于加密每个飞行员的 ESI 令牌：

```bash
python3 -c "import secrets;print('1:'+secrets.token_hex(32))"
```

在没有 Python 的 Windows 上，使用 PowerShell（密码学安全）：

```powershell
$b = New-Object byte[] 32; [Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($b); '1:' + -join ($b | % { $_.ToString('x2') })
```

在 `.env` 中至少设置：

| 设置 | 值 |
|---|---|
| `POSTGRES_PASSWORD` | 一个较长的随机密码，只含字母和数字。表结构所有者。 |
| `POSTGRES_APP_PASSWORD` | 另一个较长的随机密码，只含字母和数字。Sovrel 运行时使用的角色。 |
| `VAULT_MASTER_KEYS` | `1:` 后接你刚生成的 64 个十六进制字符。**务必备份。** |
| `EVE_CLIENT_ID`、`EVE_CLIENT_SECRET` | 来自第 1 步 |
| `PUBLIC_URL` | 飞行员使用的地址，例如 `https://auth.example.com`（本地测试用 `http://localhost:8080`） |
| `SOVREL_IMAGE` | 推荐：`ghcr.io/thrainkrilleve/sovrel@sha256:…`，即你在第 2 步检查过的摘要 |

前六项中任何一项为空时，Compose 都会拒绝启动，并指出缺少的是哪一项。

`docker-compose.yml` 会用这两个密码组合出 `DATABASE_URL` 和 `DATABASE_MIGRATE_URL`，并自行设置 `BIND_ADDR`、
`TRUSTED_PROXIES` 和 `CF_HEADER_PEERS`。每项设置都在[配置](Configuration.md)中有说明。

**现在就备份 `VAULT_MASTER_KEYS`**，放在服务器以外的地方（密码管理器）。如果丢失，所有已存储的令牌都将无法读取，
每个飞行员都必须重新登录。整个 `.env` 文件都是**机密**：只允许运行 Docker 的账户访问（Linux 上用 `chmod 600 .env`）。

## 4. 首次启动

```bash
docker compose up -d
docker compose logs -f sovrel
```

Compose 拉取镜像。然后 Sovrel 等待 PostgreSQL 报告健康，并创建它的数据表。正常的首次启动会依次记录：

```text
EVE SSO configured client_id=…
PostgreSQL connected and migrations verified
Sovrel core-api listening bind=0.0.0.0:8080 public_url=https://auth.example.com
New CCP SDE release detected; importing …
SDE import committed release=… types=… systems=…
```

静态数据导入需要 10–60 秒。完成之前，物品和星系会显示为数字。Sovrel 现在运行在 `http://localhost:8080`，只能从本机访问。

如果它反而报错停止了，请到[故障排除](Troubleshooting.md#server-wont-start)中查找。

## 5. 登录并把自己设为超级管理员

1. 在浏览器中打开 `PUBLIC_URL`。EVE 会把你送回 `PUBLIC_URL/sso/callback`，所以只有当这个地址能到达 Sovrel 时才可用：
   在使用 `http://localhost:8080` 的测试安装上，或在[第 6 步](#6-put-it-behind-https)之后。如果要在那之前从 Sovrel 创建
   Cloudflare 隧道（第 6 步，方案 A），请改用服务器上的[本地管理员账户](Operations.md#local-admin-account)登录。
2. 选择 **Sign in with EVE Online**，用你的主号登录。
3. 新账户的初始身份是 **Guest**，没有管理权限。在数据库中把你自己的账户提升一次（替换 `Your Main Name`）：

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

输出应为 `INSERT 0 1`。刷新页面，菜单中会出现**系统管理**分区。只对应该拥有完全控制权的人这样做。超级管理员会绕过所有权限检查。
`is_main` 条件意味着改了名的小号不行。然后打开**安全**，添加一个通行密钥或安全密钥：之后在网页上把超级管理员授予其他人时会要求它
（[管理员 MFA](Operations.md#admin-mfa-passkeys-and-authenticator-app)）。

## 6. 放到 HTTPS 后面

Sovrel 使用普通 HTTP，而 Compose 只在 `127.0.0.1` 上发布它。必须有东西在它前面提供 HTTPS。选择**一种**方案。

### 方案 A：Cloudflare Tunnel（无需开放端口）

`cloudflared` 作为独立的 Compose 服务运行，只持有连接器令牌：没有保险库密钥、没有数据库密码，也没有通往 PostgreSQL 的路由。
Sovrel 可以替你创建隧道、它的公共主机名和 DNS 记录。你需要一个托管在 Cloudflare 上的域名。

1. 在 <https://dash.cloudflare.com/profile/api-tokens> 创建一个 Cloudflare API 令牌（**Create Token → Create Custom Token**），
   授予以下三项权限，并把 **Zone Resources** 限制为 Sovrel 要使用的域名：
    - Account › **Cloudflare Tunnel** › Edit
    - Zone › **DNS** › Edit
    - Zone › **Zone** › Read
2. 在 `.env` 中设置飞行员将使用的地址，然后运行 `docker compose up -d`：

    ```ini
    PUBLIC_URL=https://auth.example.com
    TRUST_CLOUDFLARE_IPS=true
    ```

    Compose 已经信任连接器的地址；你不需要设置 `TRUSTED_PROXIES`。

3. 在服务器上打开 `http://localhost:8080`，以超级管理员身份登录（或在 `/admin-login` 使用
   [本地管理员账户](Operations.md#local-admin-account)），然后打开**系统管理 → 隧道**。
   输入主机名（`auth.example.com`），粘贴 API 令牌，然后点击 **Create the tunnel**。
   如果这个名字已经有 DNS 记录，Sovrel 会停下来并提示；只有在旧记录可以删除时（例如它指向一个旧隧道）才选择 **Replace the record**。
4. 页面会**只显示一次**连接器令牌，不会保存它。把它填入 `.env` 中的 `CLOUDFLARE_TUNNEL_TOKEN`，然后运行 `docker compose up -d`。
   公共主机名的服务是 `http://sovrel:8080`。打开 `https://auth.example.com`，从此在那里登录。

Sovrel 用保险库密钥加密保存 Cloudflare API 令牌，所以以后更改主机名或删除隧道时不需要再提供它；在同一处粘贴新令牌即可替换。
轮换保险库密钥时，它会转用新密钥。Sovrel 不会启动或停止 `cloudflared`。**Remove** 会在 Cloudflare 删除隧道及其 DNS 记录。
如果 Cloudflare 提示仍有连接，请用 `docker compose stop cloudflared` 停止连接器。

当 `PUBLIC_URL` 指向隧道时，服务器本机上的管理员仍可以使用 `http://localhost:8080`，所以即使隧道故障，你也不会把自己锁在外面。

**已经有隧道了**？把 `CLOUDFLARE_TUNNEL_TOKEN` 设为它的连接器令牌：即控制台安装命令中那串很长的 `eyJ...`，而不是隧道 ID。
在 Cloudflare 控制台中把公共主机名的服务设为 `http://sovrel:8080`。隧道没有对应的 compose profile；令牌为空时连接器处于空闲状态。
这时 系统管理 → 隧道 保持只读。

**升级曾在 sovrel 容器内运行 cloudflared 的安装**。公共主机名的服务以前是 `http://127.0.0.1:8080`，也就是同一容器中的 API 进程。
现在连接器是另一个容器，所以这个地址是它自己的回环地址，隧道将无法到达 Sovrel。在 Cloudflare 控制台中把公共主机名的服务设为
`http://sovrel:8080`，保留 `.env` 中的 `CLOUDFLARE_TUNNEL_TOKEN`，然后运行 `docker compose up -d`。在此变更之前通过
系统管理 → 隧道 创建的隧道，在 Cloudflare 上仍是旧的源地址；打开 系统管理 → 隧道，再保存一次主机名（这会重写源地址），
把新的连接器令牌复制到 `CLOUDFLARE_TUNNEL_TOKEN`，然后重新创建容器。

只要位于 `172.31.250.0/24` 上的旧 `<project>_sovrel` 网络还存在，这次 `docker compose up` 就会失败并报
`Pool overlaps with other one on this address space`，因为新的边缘网络使用同一个子网。运行 `docker compose down`，然后
`docker network rm <project>_sovrel`，再运行 `docker compose up -d`。这个 compose 文件把项目名设为 `sovrel`，
所以除非项目名被覆盖，网络名是 `sovrel_sovrel`。

### 方案 B：Caddy（内置，自动证书）

compose 文件有一个 `caddy` profile，它为你的域名获取证书并转发给 Sovrel。把域名的 DNS 指向这台服务器，向它开放 80 和 443 端口，
然后在 `.env` 中：

```ini
PUBLIC_URL=https://auth.example.com
SOVREL_DOMAIN=auth.example.com
```

```bash
docker compose --profile caddy up -d
```

Compose 已经信任 Caddy 的地址；你不需要设置 `TRUSTED_PROXIES`。以后每次运行 `docker compose up` 都要继续加上
`--profile caddy`，或在 `.env` 中设置 `COMPOSE_PROFILES=caddy`。

### 方案 C：你已有的反向代理

同一台服务器上的代理（nginx、你自己的 Caddy、Traefik）可以转发到 `http://127.0.0.1:8080`（`.env` 中的 `SOVREL_PORT` 可以改端口）。
它必须发送 `X-Forwarded-For` 和 `X-Forwarded-Proto`，例如在 nginx 中：

```nginx
location / {
    proxy_pass http://127.0.0.1:8080;
    proxy_set_header Host $host;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    proxy_set_header X-Forwarded-Proto $scheme;
}
```

到已发布端口的连接会从 Docker 网络的网关到达 Sovrel，而 Compose 默认不信任这个网关，所以在你把它列出来之前，
Sovrel 会忽略这些请求头。登录后打开**系统管理 → IT 运维**：它会把这个地址显示为“Connecting peer”。把它写入 `.env`，
然后运行 `docker compose up -d`：

```ini
TRUSTED_PROXIES_EXTRA=<connecting peer>
```

方案 B 不需要这一步。

**无论选择哪种方案**：`PUBLIC_URL` 必须是飞行员输入的确切地址，EVE 应用的回调必须是 `PUBLIC_URL/sso/callback`。
切换之后，打开**系统管理 → IT 运维**。它应该显示 `Detected protocol: https`，并且没有任何警告。

## 7. 最终检查

- [ ] `https://auth.example.com` 能打开，并且用手机移动数据（在你的网络之外）可以正常使用 **Sign in with EVE Online**。
- [ ] **系统管理 → IT 运维**显示 Status `ok`、Database `connected`、一个 SDE 版本、协议 `https`，并且没有警告。
- [ ] 关联小号正常：**角色与令牌 → + Link Alt Character**。
- [ ] `VAULT_MASTER_KEYS` 和 EVE 密钥已保存在你的密码管理器中。
- [ ] `backup` 服务已写入第一份备份，并且备份文件夹会被复制到服务器之外（[运维 → 备份](Operations.md#backups)）。
- [ ] 重启后 Sovrel 能自动恢复。每个服务都设置了 `restart: unless-stopped`，所以只需要 Docker 本身开机自启（在 Docker Desktop 中开启登录时启动）。

完成。飞行员现在可以在你的公开地址登录了。
