<!-- Development.md 的简体中文译文（草稿，尚未经母语者审校）。修改 Development.md 时请同步更新此页。 -->

# 开发

写给参与开发 Sovrel 本身的人。这里的从源码构建仅用于开发：要安装和运行 Sovrel，请按照[安装](Installation.md)使用 Docker Compose。

## 目录结构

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

## 构建

Linux：

```bash
(cd web && npm install && npm run build)   # first: core-api embeds web/dist
cargo build --release -p core-api
```

Windows：

```powershell
cd web; npm install; npm run build; cd ..   # first: core-api embeds web/dist
cargo build --release -p core-api
```

通行密钥使用 `webauthn-rs`，它会链接 OpenSSL。在 Debian 或 Ubuntu 上安装 `pkg-config` 和 `libssl-dev`。
在 Windows 上安装 OpenSSL for Windows（完整的 Win64 包，不是“Light”），然后让构建指向它，并为测试把它的 DLL 加入 `PATH`：

```powershell
$env:OPENSSL_DIR = "C:\Program Files\OpenSSL-Win64"
$env:PATH = "C:\Program Files\OpenSSL-Win64;C:\Program Files\OpenSSL-Win64\bin;$env:PATH"
```

发布版二进制文件自己提供网页应用。它从环境变量读取设置，或从启动目录（或任一上级目录）中的 `.env` 文件读取。

## 本地镜像

要按运维人员运行 Sovrel 的方式试验某个改动，请构建镜像并让 Compose 使用它：

```bash
docker build -t sovrel:dev .
```

然后在 `.env` 中设置 `SOVREL_IMAGE=sovrel:dev` 并运行 `docker compose up -d`。正式发布从不这样做：
`.github/workflows/release.yml` 会从 `v*` 标签构建、签名并发布镜像。

## 测试

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

需要 PostgreSQL 的测试在未设置 `DATABASE_URL` 时会被跳过。请把它指向一个**一次性**数据库：测试会自行应用迁移，
队列测试会清空 `background_jobs`。`SDE_LIVE=1` 还会对 CCP 当前的 SDE 运行一次实际导入。

Linux：

```bash
docker run -d --name sovrel-pg -e POSTGRES_USER=sovrel_owner -e POSTGRES_PASSWORD=devpass -e POSTGRES_DB=sovrel -p 127.0.0.1:55432:5432 postgres:18-alpine
export DATABASE_URL=postgres://sovrel_owner:devpass@127.0.0.1:55432/sovrel
cargo test --workspace
```

Windows：

```powershell
docker run -d --name sovrel-pg -e POSTGRES_USER=sovrel_owner -e POSTGRES_PASSWORD=devpass -e POSTGRES_DB=sovrel -p 127.0.0.1:55432:5432 postgres:18-alpine
$env:DATABASE_URL = "postgres://sovrel_owner:devpass@127.0.0.1:55432/sovrel"
cargo test --workspace
```

## 本地运行

- **服务器**：在仓库目录中放一个 `.env`，运行 `cargo run -p core-api`。它监听 `:8080`。下面是一个最小配置，
  使用上面的测试数据库，以及回调地址为 `http://localhost:8080/sso/callback` 的 EVE 应用：

    ```ini
    DATABASE_URL=postgres://sovrel_owner:devpass@127.0.0.1:55432/sovrel
    SOVREL_DEV_SINGLE_ROLE=true
    VAULT_MASTER_KEYS=1:<64 hex characters, from: openssl rand -hex 32>
    EVE_CLIENT_ID=<your EVE application's client id>
    EVE_CLIENT_SECRET=<its secret key>
    PUBLIC_URL=http://localhost:8080
    ```

    没有 `DATABASE_MIGRATE_URL` 时 Sovrel 拒绝启动，除非 `SOVREL_DEV_SINGLE_ROLE=true` 表明同一个角色既可以迁移也可以提供服务。
    只在开发数据库上这样用。

- **带热重载的网页应用**：在 `web/` 中运行 `npm run dev`（端口 5173）。它会把 `/api`、`/sso`、`/discord`、`/.well-known`
  和 OIDC 端点（`/oauth/authorize`、`/token`、`/revoke`、`/jwks`、`/userinfo`、`/end_session`）代理到 `:8080`。
  `/oauth/consent` 和 `/oauth/logout` 是网页应用的页面，由 Vite 提供。
  - 这样做时请设置 `PUBLIC_URL=http://localhost:5173`。
  - 否则 SSO 回调会落到 8080，同源检查会拒绝从 5173 发出的更改。
- 请访问 `localhost`，不要用 `127.0.0.1`：浏览器把它们当作不同的网站。

## EVE 名称

ID 在服务器上转换成名称。

- **来自 CCP 的 SDE**：类型、分组、类别、星系、星座、星域和势力。启动时导入，之后每 6 小时检查一次。
  全新安装在首次导入完成前显示原始 ID，大约需要 10 秒。
- **来自 ESI `/universe/names`**：角色、军团、联盟。它们在 `eve_entity_names` 中缓存 7 天。
- **空间站**：`GET /universe/stations/{id}/`（公开）。同样方式缓存。
- **玩家建筑**：使用该角色的令牌调用 `GET /universe/structures/{id}/`。登录时会连同 Skills & clones 一起请求
  `esi-universe.read_structures.v1`。名称缓存 7 天。403（角色无法停靠）会为该角色缓存一天，如果知道所在星系，
  就显示为星系名称加“structure”。如果令牌没有这个权限范围，页面会请飞行员授予，而不会调用 ESI。
- **供网页应用使用**：已登录的客户端可以调用 `GET /api/v1/universe/names?ids=…` 和
  `GET /api/v1/universe/types?ids=…`，每次最多 1000 个 ID。

## 约定

- **页面**：新模块使用 `web/src/index.css` 中的设计令牌（`bg-surface`、`border-line`、`text-accent`…），
  绝不使用十六进制颜色。列表每页 50 条，页面绝不能显示示例数据。
- **服务器**：管理员或领导做出的每项更改都写入 `audit_logs`，每次写入都会检查请求的来源。
- **提交**：任何安装或行为上的改动，都要在同一个提交中更新维基。
- **CI**：每个拉取请求会运行什么，以及私有分叉如何使用自托管运行器，见
  [CI and branch protection](https://github.com/Thrainkrilleve/Sovrel/blob/main/docs/security/ci.md)。
