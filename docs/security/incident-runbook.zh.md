<!-- incident-runbook.md 的简体中文译文（草稿，尚未经母语者审校）。修改 incident-runbook.md 时请同步更新此页。 -->

# 事件处理手册

当保险库密钥、数据库或某个管理员会话可能已被复制时该怎么做。Sovrel 保存着每个飞行员的 EVE SSO 刷新令牌。
数据库、`VAULT_MASTER_KEYS` 或一个有效的管理员会话，三者中任何一个就足以读取邮件、钱包和位置，直到在 CCP 处撤销授权为止。

这是针对 ESI 令牌泄露的紧急控制手段。在控制住泄露之后，它不能代替轮换 `VAULT_MASTER_KEYS` 和数据库密码。

## 紧急开关做什么

**系统管理 → 紧急**，或 `POST /api/v1/admin/emergency`。调用者需要 `admin.emergency.revoke`。超级管理员无需授予即拥有。
请求必须同源，请求体必须准确包含确认短语：

```json
{ "confirm": "REVOKE ALL ESI GRANTS", "maintenance": true }
```

`maintenance` 的意思是“CCP 处理完成后保持维护模式开启”。撤销所有飞行员时，整个 CCP 循环期间无论如何都会开启维护模式，
这样新的登录就无法生成一个清除时已经漏掉的令牌。未勾选时，循环结束后维护模式会关闭。

依次执行：

1. 每个已存储的刷新令牌被解密到内存中。此时还不会向 CCP 发送任何内容。
2. 一个数据库事务：开启维护模式（撤销所有飞行员时）、把每段密文替换为一个零字节、删除会话、撤销 OIDC 访问令牌和刷新令牌，
   并写入汇总审计记录。清除操作作为最后一条语句再执行一次，所以在事务打开期间提交的登录也会被清除。如果审计记录插入失败，
   会写入日志，紧急开关仍然提交：不能因为审计表拒绝了一行就让会话继续存活。
3. 处理函数返回 202。页面显示任务进度（`total`、`done`、`failed`）。
4. 一个后台任务把内存中的每个令牌发送给 CCP（`EVE_REVOKE_URL`，默认 `https://login.eveonline.com/v2/oauth/revoke`），
   间隔发送并重试，每个角色写入一条 `emergency.character_revoked` 审计记录。撤销任意一个刷新令牌，
   都会终止该角色对这个 EVE 应用的全部授权。

在 CCP 处撤销失败后无法重试。密文已经没有了，Sovrel 不再持有可发送的刷新令牌。请在 <https://developers.eveonline.com>
重置或轮换 EVE 应用的密钥。在真实事件中无论如何都要这样做：它会终止本操作未能撤销的授权，包括已签发的访问令牌
（否则这些令牌还能继续使用约 20 分钟）。如果任务处于 `running` 时进程重启，任务会被标记为 `interrupted`，
出于同样的原因，剩余的调用不会继续。

如果为背景审查警报配置了 Discord webhook，本地紧急开关提交时会发布一条消息。提及功能关闭。没有 webhook 不会导致操作失败。

CCP 已签发的访问令牌会一直有效到过期，约 20 分钟。撤销不会缩短这段时间。

## 单个飞行员

`POST /api/v1/admin/users/<account id>/revoke-esi`，请求体 `{ "confirm": "REVOKE ESI GRANTS" }`。
相同的权限和同源检查。其他飞行员不受影响。

封禁飞行员时会先解密，把封禁与清除、删除会话和撤销 OIDC 一起提交，然后从内存通知 CCP。请在删除账户**之前**这样做。
`DELETE FROM accounts` 会销毁密文，之后就无法再通知 CCP 了。

## 维护模式

`PUT /api/v1/admin/emergency/maintenance`，请求体 `{ "enabled": true, "confirm": "ENABLE MAINTENANCE" }`
或 `DISABLE MAINTENANCE`。开启期间，飞行员访问 API 会得到 503。回调地址仍然可以访问，以便有人登录后关闭维护模式，
但只有超级管理员或持有 `admin.emergency.revoke` 的人才能完成这次登录。其他人会被拒绝，Sovrel 不会为他们保存任何令牌或会话。

该标志保存在 `system_config`（`maintenance`）中。重启后它仍然开启，直到有人关闭它。

## 在 CCP 处撤销失败时

任务的 `failed` 计数是 CCP 没有接受的角色。这些授权在 CCP 处可能仍然有效。它们无法从 Sovrel 重试：
本地副本在调用之前就被有意清除了，这样即使请求中断，令牌也不会留在数据库中。

请在 <https://developers.eveonline.com> 重置或轮换 EVE 应用的密钥。在真实事件中，即使每一行都成功了也要这样做。
更新 `EVE_CLIENT_ID` 和 `EVE_CLIENT_SECRET`，并把回调设置为 `PUBLIC_URL/sso/callback`。飞行员重新登录，
从而产生新的授权。这次登录只请求身份和军团角色；其他类别由飞行员从需要它们的页面重新分享。

维护模式开启期间，只有超级管理员或拥有 `admin.emergency.revoke` 的人才能完成登录。其他所有人的回调都会被拒绝，
不保存任何令牌或会话。

如果 `EVE_CLIENT_ID` 为空，批量撤销会拒绝清除任何东西，以便设置好 client id 后还能撤销这些令牌。

## 撤销之后

1. 把 `VAULT_MASTER_KEYS` 视为已泄露。生成一个新密钥，把它放在旧密钥前面（`2:<hex>,1:<old hex>`），
   使未被清除的现有密文仍能打开，等所有剩余的机密都重新加密封存后，再删除旧密钥。已清除的 ESI 令牌不需要旧密钥。
2. 轮换 `POSTGRES_PASSWORD`、`POSTGRES_APP_PASSWORD` 和 Discord 机器人令牌。PostgreSQL 保留创建时的密码，
   所以要在数据库中修改每个角色的密码（`docker compose exec postgres psql -U sovrel_owner -d sovrel`，然后
   `ALTER ROLE sovrel_owner PASSWORD '…';` 和 `ALTER ROLE sovrel_app PASSWORD '…';`），同时修改 `.env`，
   然后运行 `docker compose up -d`。Sovrel 用保险库密钥加密封存 Cloudflare API 令牌，所以要把它视为已被复制：
   在 Cloudflare 重新生成，并在 系统管理 → 隧道（**Change**）中粘贴新令牌。连接器令牌不会被保存；
   如果它可能已被复制，请替换 `CLOUDFLARE_TUNNEL_TOKEN`。
3. 确认审计日志中有 `emergency.revoke`，并且每个角色都有一条 `emergency.character_revoked`。
4. 通知飞行员重新登录。告诉他们之前的 EVE 授权已被撤销。
5. 登录恢复正常后关闭维护模式。

## 隧道连接器

`cloudflared` 是一个独立的容器。它有 `CLOUDFLARE_TUNNEL_TOKEN`，没有保险库密钥。连接器出现故障也无法读取
`VAULT_MASTER_KEYS` 或 `DATABASE_URL`。用 `docker compose restart cloudflared` 重启它。公共主机名的服务是 `http://sovrel:8080`。

如果升级的安装仍保留着位于 `172.31.250.0/24` 上的旧 `<project>_sovrel` 网络，`docker compose up` 会失败并报
`Pool overlaps with other one on this address space`。边缘网络使用这个子网。运行 `docker compose down`，然后
`docker network rm <project>_sovrel`（按 compose 文件中的项目名称是 `sovrel_sovrel`），再运行 `docker compose up -d`。
