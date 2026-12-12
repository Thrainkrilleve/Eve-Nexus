<!-- Troubleshooting.md 的简体中文译文（草稿，尚未经母语者审校）。修改 Troubleshooting.md 时请同步更新此页。 -->

# 故障排除

找到你遇到的症状，然后按修复方法操作。错误信息完全按照 Sovrel 或 CCP 显示的原文引用，所以可以在本页搜索（Ctrl+F）。
还是解决不了？见[获取帮助](Getting-Help.md)。

**首先，每次都要**：查看服务器日志（`docker compose logs --since 15m sovrel`）中的 `WARN`/`ERROR` 行，
如果能登录，打开**系统管理 → IT 运维**。

- [服务器无法启动](#server-wont-start)
- [登录问题](#sign-in-problems)
- [已登录，但……](#signed-in-but)
- [名称和数据](#names-and-data)
- [IT 运维警告](#it-page-warnings)

---

## 服务器无法启动

`docker compose ps` 显示 `sovrel` 在不断重启，且 `docker compose logs sovrel` 的最后一行以 `Error:` 开头。

### `required variable POSTGRES_PASSWORD is missing a value: Set POSTGRES_PASSWORD in .env …`
Compose 在启动任何东西之前就停止了：`.env` 中某个每个安装都需要的设置为空或拼写错误。消息会指出是哪一个。
请在存放 `.env` 和 `docker-compose.yml` 的文件夹中运行 `docker compose`。`POSTGRES_APP_PASSWORD`、`VAULT_MASTER_KEYS`、
`EVE_CLIENT_ID`、`EVE_CLIENT_SECRET` 和 `PUBLIC_URL` 也是如此。

### `VAULT_MASTER_KEYS is missing or malformed`
值必须是 `<version>:<64 hex characters>`，例如 `1:3fa9…`（一个密钥共 66 个字符）。常见原因：缺少 `1:`、复制进了空格或引号、
密钥太短，或同一个版本号用了两次。生成一个新密钥（[安装，第 3 步](Installation.md#3-fill-in-the-settings)），
除非飞行员已经存储了令牌：这种情况下请从备份中恢复原来的密钥。

### `error communicating with database` / `Connection refused` / `password authentication failed`
- PostgreSQL 是否在运行且健康？`docker compose ps postgres`，然后 `docker compose logs postgres`。
- `POSTGRES_PASSWORD` 和 `POSTGRES_APP_PASSWORD` 只能包含字母和数字：Compose 会把它们放进连接 URL。
- 首次启动后在 `.env` 中改过密码？PostgreSQL 会保留创建时的密码；`.env` 中的值只对新的数据库卷生效。
  把旧密码改回去，或者也在数据库中修改
  （`docker compose exec postgres psql -U sovrel_owner -d sovrel -c "ALTER ROLE sovrel_app PASSWORD '…'"`）。

### `migration … was previously applied but has been modified`
镜像中的某个迁移与已应用的副本不同。已签名的发布镜像从不修改已应用的迁移，所以这意味着镜像不是发布镜像
（检查 `SOVREL_IMAGE`），或者数据库被修改过的构建迁移过。回到你之前运行的那个版本的签名镜像。
绝不要通过编辑 `_sqlx_migrations` 表来“修复”。

### `Bind for 127.0.0.1:8080 failed: port is already allocated`
本机上有别的程序占用了 8080 端口，通常是 Sovrel 的第二个副本。停止它，或在 `.env` 中把 `SOVREL_PORT` 设为一个空闲端口
（并让你的代理指向那里）。使用 Caddy 时，80 和 443 端口也必须空闲。

### `jsonwebtoken has no crypto backend`
镜像是用修改过的依赖构建的。请使用已签名的发布镜像。

### 网站只显示“Sovrel Core API is running. Build web/dist…”
镜像在构建时没有包含网页界面，而发布镜像从来不会这样。请使用已签名的发布镜像（检查 `SOVREL_IMAGE`）。

---

## 登录问题

### CCP 的页面说 redirect/callback 无效
在 developers.eveonline.com 上注册的回调必须**完全**等于 `PUBLIC_URL` + `/sso/callback`：同样的 `http`/`https`、
同样的主机、同样的端口，末尾没有斜杠。IT 运维会显示 Sovrel 正在使用的回调地址。

### `EVE SSO rejected the sign-in`
CCP 拒绝了登录码。通常是 `EVE_CLIENT_ID` 或 `EVE_CLIENT_SECRET` 错误，或者在 CCP 网站上重新生成了密钥却没有更新 `.env`。
重新复制两者，运行 `docker compose up -d`，再试一次。

### `Client credentials should only be provided once`
已在当前版本中修复。请[升级](Operations.md#upgrading)。

### `EVE SSO token was issued to a different application`
`EVE_CLIENT_ID` 与签发这次登录的应用不一致。检查是否有第二个名字相似的 EVE 应用。

### `Sign-in session expired; please try again`
浏览器从 CCP 返回时没有带上短期的登录 cookie，或者带的 cookie Sovrel 已经无法读取。原因按常见程度排列：
- 你从 `http://127.0.0.1:8080` 开始，但 `PUBLIC_URL` 是 `http://localhost:8080`（或反过来），于是 CCP 把你送回了另一个网站。
  始终使用与 `PUBLIC_URL` 完全一致的地址。
- 从点击登录到从 CCP 返回之间超过了 10 分钟。
- 登录过程中 `VAULT_MASTER_KEYS` 改变了，或 Sovrel 用不同的密钥重启了。
- 浏览器屏蔽了该网站的 cookie。

### `Sign-in session invalid; please try again`
登录 cookie 可以读取，但已损坏。很少见。清除该网站的 cookie 后重试。

### `SSO state mismatch (CSRF check failed)`
在不同的标签页中启动了两次登录，或者重复使用了某个链接。关闭多余的标签页，从 Sovrel 页面重新开始。

### 页面显示 `?sso_error=cancelled`
飞行员在 CCP 页面上点了取消，或者 CCP 的登录出了问题。再试一次。如果反复出现，查看 <https://status.eveonline.com>。

### `Could not reach EVE SSO`
服务器无法访问 `login.eveonline.com`。检查出站 HTTPS、DNS 和防火墙规则（[要求 → 网络](Requirements.md#network)）。

### `Character is already linked to another account`
这个角色属于另一个 Sovrel 账户。这是有意为之：一个角色不能被认领两次。它只在*关联*时出现（**+ Link Alt Character** 按钮）；
用这个角色普通地**登录**则会切换到它自己的账户。飞行员应该用这个角色原来的账户登录，再从那里关联。
如果所有者确实变了（角色被出售），需要管理员在数据库中迁移或删除它。

### `You were signed out during alt linking; please sign in and try again`
关联小号时会话结束了（在另一个标签页中登出，或会话过期）。用主号登录，然后重新关联小号。

### `Sign-in from this address only accepts publicData`
有人打开了一个旧的登录链接，它直接请求邮件、钱包、资产或合同。请使用 Sovrel 首页上的按钮登录（或 **Link Alt Character**）：
它会显示将分享什么，并先记录飞行员的同意。

### EVE 的登录页面说权限范围无效
EVE 应用不允许 Sovrel 请求的某个权限范围。打开**系统管理 → 组织 → What Sovrel asks pilots for**，选择
**Show the … scopes your EVE application must allow**，然后在 developers.eveonline.com 上把它们全部添加到应用中
（或取消勾选你不需要的类别）。

### `What Sovrel asks for has changed; please review it again and continue`
说明界面打开期间 `CONSENT_POLICY_VERSION` 发生了变化。关闭它，重新登录。

---

## 已登录，但……

### 登录后马上又被送回登录页面
会话 cookie 没有被保留：
- `PUBLIC_URL` 以 `https://` 开头，但你通过普通 `http://` 访问。安全 cookie 在 HTTP 下会被丢弃。请通过 HTTPS 访问，
  或在本地测试时修正 `PUBLIC_URL`。
- 代理去掉了 `Set-Cookie` 头，或者使用了与 `PUBLIC_URL` 不同的主机名。

### 登出或授予同意时出现 `Cross-origin request rejected`
浏览器的地址与 `PUBLIC_URL` 不一致（协议、主机或端口不同）。常见情况：端口 5173 上的开发服务器，或用 IP 访问服务器。
请使用 `PUBLIC_URL` 的地址；使用 Vite 开发服务器时设置 `PUBLIC_URL=http://localhost:5173`。

### `The consent policy has changed; please review the current version and try again`
同意界面打开期间，管理员提高了 `CONSENT_POLICY_VERSION`。重新加载页面并再次授予同意。

### 我看不到系统管理菜单
该账户不是超级管理员，也没有管理权限。见[安装，第 5 步](Installation.md#5-sign-in-and-make-yourself-superadmin)。

### `Missing required permission`
页面或 API 需要该账户没有的权限。对普通飞行员来说这是正常的。

---

## 名称和数据

### 物品、星系或星域显示为数字（`#30000142`）
CCP 的静态数据还没有导入。IT 运维显示“not imported yet”。查看日志：
- `SDE import committed` 表示导入成功；重新加载页面。
- `SDE sync failed; will retry at the next interval` 表示服务器无法访问 `sde.evetech.net`，或数据库拒绝了导入。
  错误文字会说明是哪一种。每 6 小时或下次重启时会重试。

### 军团或联盟显示为数字，或显示“syncing…”
- **数字**：加载页面时 ESI 无法访问。下次加载页面时会重试。
- **“syncing…”**：登录时军团查询失败，而重试工作进程还没有运行（[已知限制](Operations.md#background-behaviour)）。
  用该角色重新登录即可解决。

### 玩家建筑（城堡、Fortizar……）没有名称
建筑名称需要该角色拥有 `esi-universe.read_structures.v1`，并且该角色必须被允许停靠。用该角色重新登录，并在页面提示时授予。
角色无法停靠的建筑会显示为星系名称加“structure”。NPC 空间站无需该权限即可从 ESI 获取名称。

### 日志中出现 `ESI /universe/names failed; showing raw IDs`
ESI 暂时故障或触发了速率限制。页面会退回显示 ID，稍后重试。如果持续出现，查看 <https://status.eveonline.com>，
并检查到 `esi.evetech.net` 的出站访问。

---

## IT 运维警告

### "PUBLIC_URL uses HTTPS but no trusted proxy reported X-Forwarded-Proto: https…"
Sovrel 无法确认连接是 HTTPS。要么代理没有发送 `X-Forwarded-Proto`（在 nginx 中添加 `proxy_set_header X-Forwarded-Proto $scheme;`），
要么代理的 IP 不在 `TRUSTED_PROXIES` 中。对比 IT 运维页面上的“Connecting peer”和 `TRUSTED_PROXIES`。
Compose 只信任它自己的 Caddy 和 `cloudflared`；你自己的代理要写入 `TRUSTED_PROXIES_EXTRA`
（[安装，方案 C](Installation.md#option-c-a-reverse-proxy-you-already-run)）。

### "Cloudflare traffic detected (CF-Ray present) while TRUST_CLOUDFLARE_IPS=false…"
流量经过 Cloudflare，但 Sovrel 记录的是 Cloudflare 的 IP 而不是飞行员的 IP。在 `.env` 中设置 `TRUST_CLOUDFLARE_IPS=true`，
然后运行 `docker compose up -d`。

### "X-Forwarded-For was sent by an untrusted peer and ignored…"
Sovrel 前面的某个东西发送了转发头，但它的地址不在 `TRUSTED_PROXIES` 中。如果那是你的代理，按照
[安装，方案 C](Installation.md#option-c-a-reverse-proxy-you-already-run)添加它的 IP（显示为“Connecting peer”）。
如果你没有代理，那就是有人试图伪造自己的 IP，Sovrel 正确地忽略了它。

### "EVE_CLIENT_ID is not set; EVE SSO login will fail."
在 `.env` 中添加 `EVE_CLIENT_ID`，然后运行 `docker compose up -d`。

### "The EVE static data (SDE) has not been imported yet…"
见[物品、星系或星域显示为数字](#items-systems-or-regions-show-as-numbers-30000142)。
