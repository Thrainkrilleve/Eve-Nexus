<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Architecture.md 的简体中文译文（草稿，尚未经母语者审校）。修改 Architecture.md 时请同步更新此页。 -->

# 架构

Sovrel 是怎样组成的：有哪些部分、请求如何流经它们、数据存放在哪里。同一幅图景的安全视角，见 GitHub 上的
[威胁模型](https://github.com/Thrainkrilleve/Sovrel/blob/main/docs/security/threat-model.md)。

## 组成部分

```
 Browser ──HTTPS──► edge (Caddy / Cloudflare Tunnel / your proxy) ────────HTTP──► core-api
                                                                                     │
                     ┌───────────────────────────────────────────────────────────────┤
                     ▼                    ▼                     ▼                     ▼
                PostgreSQL 18     EVE SSO, ESI, SDE        Discord API      telemetry receiver
                                  (CCP)                    (optional)       (opt-in, off by default)
```

| 部分 | 说明 |
|---|---|
| `core-api` | 一个 Rust 程序（基于 Tokio 的 Axum）。它提供 `/api/v1` 下的 JSON API、`/sso` 和 `/discord` 下的登录流程、OIDC 提供方，以及网页应用本身。它也运行后台工作进程。 |
| 网页应用 | React 19 + Vite + Tailwind 4，构建到 `web/dist`，并在编译时嵌入 `core-api` 二进制文件。没有单独的 Web 服务器。 |
| PostgreSQL | 唯一保存状态的地方。表结构变更是 `migrations/` 中的 SQLx 迁移，启动时自动应用。 |
| `esi-engine` crate | ESI 客户端（ETag 缓存、速率限制、错误预算）、任务队列、静态数据（SDE）导入器和名称解析。 |
| `shared-models` crate | 各 crate 之间共享的类型。 |
| `cloudflared` | 只凭连接器令牌运行 Cloudflare Tunnel 连接器的 Compose 服务。它位于边缘网络，无法访问 PostgreSQL。系统管理 → 隧道 可以在 Cloudflare 上创建隧道，但不会启动或停止这个容器。 |
| `caddy` | 可选的 Compose 服务（`--profile caddy`），负责获取证书并把 HTTPS 转发给 `core-api`。 |
| `backup` | 每天转储数据库、检查每份转储并清理旧转储的 Compose 服务。 |

## 一个请求的流程

1. 边缘终止 TLS 并转发给 `core-api`。只有来自 `TRUSTED_PROXIES` 中所列对端（或在 `TRUST_CLOUDFLARE_IPS=true`
   时来自 Cloudflare 的 IP 范围）的转发头才会被信任。
2. 中间件添加安全头（CSP、HTTPS 下的 HSTS、禁止嵌入框架），执行维护模式拦截，并对登录进行限速。
3. 会话提取器读取 `sovrel_session` cookie，查找其令牌的 SHA-256，并加载账户及其权限。API 路由默认拒绝：
   每个处理函数都要求一个具名权限（`account.require("…")`），危险的管理操作还要求新近的第二因素确认（step-up）。
4. 处理函数通过 SQLx 访问 PostgreSQL（只用参数化查询），凡是改变访问权限的操作，都在同一个事务中写入一条审计记录。

## 登录与访问

- 飞行员通过 EVE SSO（带 PKCE 的 OAuth 2.0）登录。返回的 JWT 用 CCP 公布的密钥验证。关联的小号会加入服务器端会话中的账户。
- 刷新令牌用 `VAULT_MASTER_KEYS` 下的 AES-256-GCM 加密（带版本号，所以密钥可以轮换），并与对应角色绑定。
- **状态引擎**根据按优先级排序的规则（军团、联盟、声望等）决定每个账户的 State（成员、盟友、访客……）。
  群组和 Discord 角色随之而定。
- Sovrel 也是一个 **OIDC 提供方**，因此联盟的其他工具可以使用“用 Sovrel 登录”，而不必各自持有 EVE 应用。

## 后台工作

`core-api` 在 Web 服务器旁边运行三个循环，全部在同一个进程中：

- **调度器**，每隔几分钟把周期性扫描（归属检查、令牌刷新、联系人、军团和钱包数据、Discord 同步）放入队列；
- **工作进程**，按优先级从 `background_jobs` 表中领取任务，失败后退避重试，最后一次尝试失败后把任务移入死信；
- **清理器**，释放工作进程已崩溃的任务，并删除旧的死信。

队列存放在 PostgreSQL 中，所以不需要运行消息代理。目前还不支持让多个 `core-api` 连接同一个数据库（速率限制和缓存状态是按进程保存的）。

## 数据

| 数据 | 位置 | 说明 |
|---|---|---|
| 账户、角色、States、群组 | PostgreSQL | |
| ESI 刷新令牌和其他机密 | PostgreSQL，已加密封存 | AES-256-GCM；CHECK 约束拒绝未加密的机密 |
| 会话 | PostgreSQL | 只保存每个令牌的 SHA-256 |
| 角色摘要和军团数据 | PostgreSQL | 由后台扫描刷新 |
| 审计日志 | PostgreSQL | 对 API 使用的数据库角色只允许追加 |
| 在界面中修改的设置 | `system_config` 表 | 其余由环境变量设置（[配置](Configuration.md)） |

## 外部服务

| 服务 | 用途 | 是否必需 |
|---|---|---|
| EVE SSO、ESI、SDE、图片服务器（CCP） | 登录和所有 EVE 数据 | 是 |
| Discord | 角色和昵称同步 | 否 |
| Cloudflare | 内置隧道 | 否 |
| 遥测接收端 | 需主动开启的每日使用报告（[遥测](Telemetry.md)） | 否，默认关闭 |

## 延伸阅读

- 代码结构和构建方法：[开发](Development.md)。
- 各功能的设计说明：GitHub 上的 [`docs/design/`](https://github.com/Thrainkrilleve/Sovrel/tree/main/docs/design)。
- 安全边界、cookie 和已知的不足：[威胁模型](https://github.com/Thrainkrilleve/Sovrel/blob/main/docs/security/threat-model.md)。
