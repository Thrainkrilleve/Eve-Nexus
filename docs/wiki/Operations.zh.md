<!-- Operations.md 的简体中文译文（草稿，尚未经母语者审校）。修改 Operations.md 时请同步更新此页。 -->

# 运维

日常运行：升级、备份、密钥、日志和健康状态。

## 升级

每次升级之前：

1. 阅读[版本发布页面](https://github.com/Thrainkrilleve/Sovrel/releases)上的发布说明，留意新的设置。
2. 备份数据库：`docker compose exec backup backup.sh now`。

然后检出新版本，让 compose 文件与镜像一致：

```bash
cd Sovrel
git fetch --tags
git checkout v0.5.0          # the release you're moving to
```

按照[安装，第 2 步](Installation.md#2-get-sovrel-and-check-the-image)用 `cosign verify` 验证新标签，把新的摘要写入
`.env` 中的 `SOVREL_IMAGE`，然后：

```bash
docker compose pull
docker compose up -d
```

如果使用内置的 Caddy，两条命令都要加上 `--profile caddy`。当 `cloudflared` 的版本变化时，`docker compose up -d`
也会重新构建这个小镜像。

新版本启动时会自动应用数据库变更（`docker compose logs sovrel` 中出现“migrations verified”）。

要回滚，恢复升级前做的备份，并回到之前的版本（它的标签，以及 `SOVREL_IMAGE` 中它的摘要）。较新的数据库变更不会被自动撤销，
所以备份是唯一的回退途径。

把 `cloudflared` 放在独立容器中运行的那个版本，为边缘网络使用 `172.31.250.0/24`。如果某个安装仍保留着该子网上的旧
`<project>_sovrel` 网络，`docker compose up` 会失败并报 `Pool overlaps with other one on this address space`。运行
`docker compose down`，然后 `docker network rm <project>_sovrel`，再运行 `docker compose up -d`。按这个 compose 文件中的项目名，
该网络是 `sovrel_sovrel`。公共主机名的服务必须是 `http://sovrel:8080`；见
[安装，方案 A](Installation.md#option-a-cloudflare-tunnel-no-open-ports)。

> **绝不要编辑 `migrations/` 中的文件**。Sovrel 会逐字节地把每个文件与已经应用的内容比对。发布镜像自带一份副本，
> 所以只有用修改过的代码构建的镜像才会遇到这个问题。见
> [故障排除 → migration was modified](Troubleshooting.md#migration--was-previously-applied-but-has-been-modified)。

### 升级 PostgreSQL

PostgreSQL 的小版本（从 18.7 到 18.8）随 Sovrel 版本一起提供，你无需做任何事。新的大版本（从 17 到 18）无法读取旧大版本的数据，
所以切换到新大版本的那个 Sovrel 版本会在发布说明中注明，并且必须在启动整个服务栈之前用 `scripts/upgrade-postgres.sh` 迁移数据库。
这个脚本会用旧大版本转储数据库，把旧数据保留在同一个卷中，恢复到新大版本，检查每张表的行数是否一致，启动 Sovrel，并做第一份备份。
它可以在 Linux 上运行，在 Windows 上则从 WSL shell 中运行（Docker Desktop 本来就使用 WSL 2）。

1. 检出新版本并设置它的 `SOVREL_IMAGE`，同上。**先不要运行 `docker compose up`。**
2. 查看脚本将要做什么。这一步不会改动任何东西：

    ```bash
    scripts/upgrade-postgres.sh check
    ```

3. 运行它。整个过程中 Sovrel 都不可用，对大多数联盟来说只需一两分钟。它需要相当于数据库两倍大小的可用磁盘空间，空间不够时会拒绝开始：

    ```bash
    scripts/upgrade-postgres.sh run
    ```

    如果在 Sovrel 启动并健康之前出现任何失败，脚本会把旧数据放回原处并告诉你。检出你之前的版本，运行 `docker compose up -d`，即可照旧继续。

4. 启动服务栈的其余部分：`docker compose up -d`（如果使用 Caddy，加上 `--profile caddy`）。

如果你的用户不加 `sudo` 就无法运行 `docker`，请在命令前加上 `sudo`。

如果你在运行脚本之前就启动了新版本，`postgres` 容器会不断重启，并报 `Error: in 18+, these Docker images are configured to store database data in
a format which is compatible with "pg_ctlcluster"`。这是镜像拒绝在旧数据上启动，没有任何数据丢失。运行脚本即可。

**回滚**。旧数据会一直保留在卷中，直到你删除它。要回退：

```bash
scripts/upgrade-postgres.sh rollback --yes
git checkout v0.4.0             # the release you came from, and its SOVREL_IMAGE
docker compose up -d
```

回滚会丢失升级之后写入的所有内容。脚本会先把那个数据库作为转储保存在备份文件夹中（`sovrel-pg18-before-rollback-….dump`），
但较新大版本的转储不能直接加载到旧版本中。

**释放空间**。当 Sovrel 在新大版本上运行良好一段时间后，用 `scripts/upgrade-postgres.sh forget-old --yes` 删除旧数据。
此后唯一的回退方式就是从转储中恢复。

## 备份

有两样东西必须备份，而且要**分开**备份：

| 内容 | 频率 | 存放位置 |
|---|---|---|
| PostgreSQL 数据库 | 每天，以及每次升级前 | 服务器之外 |
| `VAULT_MASTER_KEYS`（以及 `.env` 的其余内容） | 一次，之后每次变更时 | 密码管理器 |

没有保险库密钥的数据库备份无法解密已存储的令牌。把两者分开存放，意味着单独被盗的备份对攻击者毫无用处。
备份中仍然包含飞行员分享的内容（钱包、联系人、邮件头），所以请妥善保管这些副本。

**自动备份（Docker Compose）**。`backup` 服务每天 03:00 UTC 把数据库备份到服务器上的 `./backups`，并且在启动时如果没有一天以内的备份，
会立即备份一次。每份备份都要读回检查通过才算数。超过 14 天的备份会在一次成功运行后删除，但最新的三份始终保留，
所以连续失败也不会删掉最后的好副本。失败的备份每小时重试一次。用 `.env` 中的 `BACKUP_DIR`、`BACKUP_HOUR` 和
`BACKUP_KEEP_DAYS` 修改文件夹、时间和天数。

- **IT 运维**会显示最近一次成功的备份，并在最近一次运行失败或 36 小时内没有成功备份时发出警告。详细信息见该服务的日志：
  `docker compose logs backup`。
- **备份和数据库在同一台服务器上**。还要把这个文件夹复制到别处，例如在 03:00 之后用每晚的 `rsync` 或 `rclone`。这些文件只有 root 能读取。
- **升级之前**，手动做一份：`docker compose exec backup backup.sh now`。

升级现有安装时，`docker compose up -d` 会启动新服务；第一次备份会在一分钟内运行。

**手动备份：**

```bash
docker compose exec -T postgres pg_dump -U sovrel_owner -Fc sovrel > sovrel-$(date +%F).dump
```

**恢复**到一个空数据库，恢复时 Sovrel 需停止（`docker compose stop sovrel`）：

```bash
docker compose exec -T postgres pg_restore -U sovrel_owner -d sovrel --clean --if-exists < sovrel-2026-12-03.dump
```

恢复某份自动备份的方法相同：`< backups/sovrel-2026-12-03T030000Z.dump`（以 root 身份，因为文件属于 root）。

至少在一个备用数据库上测试一次恢复。

## 轮换保险库密钥

在持有密钥的人离开时，或按计划轮换。

1. 生成一个新密钥（[安装，第 3 步](Installation.md#3-fill-in-the-settings)）。
2. 以更高的版本号**添加**它，同时保留旧密钥：`VAULT_MASTER_KEYS=1:<old>,2:<new>`。
3. 运行 `docker compose up -d`（Compose 会用新值重新创建 `sovrel`）。新的和刷新过的令牌用密钥 2 加密。现有令牌仍用密钥 1 解密。
4. 在令牌迁移期间保留密钥 1。令牌每次刷新时都会用密钥 2 重新加密，而每日刷新扫描会刷新所有可用的令牌，所以一两天之内
   所有可用令牌都会转到密钥 2。用这条语句检查：
   `SELECT key_version, count(*) FROM esi_tokens WHERE status IN ('valid','missing_scopes') GROUP BY 1;`
   当结果只剩版本 2 时，就可以移除密钥 1。已撤销的令牌可能仍停留在密钥 1 上；反正它们已经不可用。

另外请注意：
- Sovrel 的 OIDC 签名密钥会在 Sovrel 启动时转用新密钥。
- 已存储的 Cloudflare API 令牌（系统管理 → 隧道）会在 Sovrel 启动时转用新密钥。连接器令牌从不存储，所以隧道会继续运行。
- 重启时正在登录过程中的人需要重新开始（他们的登录 cookie 受旧密钥保护）。现有会话不受影响。
- **密钥彻底丢失了**？设置一个新的 `1:<new>` 密钥。所有已存储的令牌都会失效，飞行员必须重新登录并重新关联小号。他们的账户和角色会保留。

## 轮换 EVE 密钥

1. 在 developers.eveonline.com 上打开你的应用，重新生成 Secret Key。
2. 更新 `.env` 中的 `EVE_CLIENT_SECRET`，然后运行 `docker compose up -d`。重启之前开始的登录可能会失败一次。

## 日志

每个服务都把日志写到标准输出，由 Docker 保存：

```bash
docker compose logs -f sovrel                    # Sovrel itself
docker compose logs --since 15m sovrel           # the last 15 minutes
docker compose logs backup                       # the daily backups
docker compose logs cloudflared                  # the tunnel connector
docker compose logs postgres                     # the database
```

| 级别 | 含义 |
|---|---|
| `INFO` | 正常事件：启动、静态数据导入、Cloudflare IP 范围刷新 |
| `WARN` | 某些功能降级但 Sovrel 继续运行：ESI 无法访问、导入重试、查询失败 |
| `ERROR` | 请求因服务器端问题（通常是数据库）而失败 |

为求助提供更多细节：

```ini
RUST_LOG=core_api=debug,esi_engine=debug,tower_http=debug,sqlx=warn
```

把它写入 `.env` 并运行 `docker compose up -d`。之后再改回来；调试日志很大。日志中从不包含机密或令牌，但包含角色 ID 和 IP 地址。
在公开场合发布日志时请去掉它们（[获取帮助](Getting-Help.md#sharing-logs-safely)）。

## 健康检查

| 检查 | 谁能看到 | 用途 |
|---|---|---|
| `GET /api/v1/health` | 任何人 | 可用性监控和负载均衡器。数据库可访问时返回 `200 {"status":"ok"}`，否则返回 `503`。不泄露任何其他信息。 |
| **系统管理 → IT 运维** | 超级管理员和 `admin.system.view` | 数据库、静态数据版本、公开 URL 和回调、代理/IP 检测以及配置警告、备份、后台任务 |

把可用性监控（UptimeRobot、Uptime Kuma、Healthchecks…）指向 `https://auth.example.com/api/v1/health`。

### IT 运维页面

**系统管理 → IT 运维**显示这个安装的运行情况。它只读；恢复、备份拷贝和更新都在服务器上用本指南中的命令完成，
从不通过网页。它的 **Host commands** 部分列出了常用命令，可以直接复制。

- **Background jobs：**每个队列中有多少任务在等待、在失败后重试、正在运行和已失败。失败的任务会再试，
  每次等待更久。用完尝试次数的任务会连同最后的错误列在 **Failed jobs** 下，一周后删除。
- **Server：**数据库架构（最新应用的迁移）、EVE 静态数据最近一次检查的时间，以及维护模式。

页面上保留了少数几个操作。每个都有自己的权限，所以可以只授予其中一个；超级管理员拥有全部。每次使用都会记入审计日志。

| 操作 | 权限 | 作用 |
|---|---|---|
| 对失败任务点 **Retry** | `it.retry_job` | 归还任务的尝试次数并立即运行 |
| **Check static data now** | `it.trigger_sde_import` | 现在就查找新的 SDE 版本并导入，而不是等下一次每六小时的检查 |
| **Re-check Discord roles** | `it.trigger_discord_sync` | 为每个已关联 Discord 的飞行员排队检查角色。只有设置了 Discord 才会显示 |
| **Turn maintenance on / off** | `it.maintenance_mode` | 维护模式，与系统管理 → Emergency 中的相同，用确认代替输入短语 |

维护模式开启时，IT 运维页面和它的维护开关仍可访问，这样你可以再把它关掉。其他操作要等维护模式关闭后才能用。

## 后台行为

Sovrel 自己会做的事，免得你在日志中看到时感到意外：

| 任务 | 时间 |
|---|---|
| 导入 CCP 的静态数据（SDE）：名称、分组、星图，以及每种物品所需的技能 | 启动时，之后如果 CCP 发布了新版本则每 6 小时一次；导入失败后 15 分钟重试 |
| 删除过期会话 | 每小时（会话有效期 14 天） |
| 刷新 Cloudflare IP 范围 | 每天，仅当 `TRUST_CLOUDFLARE_IPS=true` |
| 查询角色名、军团、联盟 | 页面需要时，缓存 7 天 |
| 重新检查每个角色的军团/联盟，并更新账户的 State | 每个角色每 `AFFILIATION_INTERVAL_MINUTES` 一次（默认 60；每 5 分钟扫描一次，每次 ESI 调用 1000 个角色）。CCP 会把这些数据缓存一小时，所以离开军团的飞行员会在这个间隔再加最多一小时内失去访问权限，而不是立即失去。IT 运维会显示最坏情况。 |
| 刷新 ESI 令牌 | 每个令牌每天一次，每次扫描最多 100 个，这也会把它转到最新的保险库密钥。访问令牌在过期前一分钟之内都保留在内存中，这样任务就不会在每次 ESI 调用时都刷新令牌。被 CCP 拒绝的令牌会被标记为 **revoked**；已转让角色的令牌会被标记为 **owner changed**（两者都会写入审计日志）。飞行员用该角色重新登录即可修复。 |
| 为基于声望的 State 读取联系人列表 | 对 `standing_min` 规则中提到的每个军团/联盟，每 30 分钟一次 |
| 重试登录时失败的军团查询 | 几秒之内，带退避 |
| 重新检查每个飞行员的 State | 管理员修改 State 的规则或优先级、或删除某个 State 后几秒内 |
| 同步 Discord 身份组和昵称 | 已关联飞行员的 State 或群组变化、或管理员修改身份组映射后几秒内；每个已关联账户每小时重新检查一次（仅在设置了 Discord 时） |
| 读取每个角色的页面数据（技能、位置、钱包、资产、合同、邮件、击杀、联系人、公开履历） | 每个部分有各自的间隔：位置每 15 分钟，技能/钱包/合同/邮件/击杀每小时，资产和联系人每 6 小时，公开履历每天。只针对令牌授予了该类别的角色；每次扫描（每 5 分钟）每个部分最多 25 个角色。类别被关闭或令牌丢失的部分会在下次扫描时删除。 |
| 读取已连接的军团钱包（七个部门的余额及其日志） | 每个已连接的军团每小时一次，每次扫描（每 5 分钟）最多 20 个。如果军团的连接角色已离开该军团、失去游戏内角色权限或登录失效，就会被跳过，原因显示在军团钱包页面上。日志条目保留 180 天 |
| 背景审查（见[背景审查](#background-checks-reports-and-hr)） | 每 30 分钟检查所有账户，只读取上次运行以来存储的行；系统管理 → 背景审查 → **Run now** 会立即开始一次。外部角色的公开数据（军团、履历）每 5 分钟分小批查询。联盟黑名单表格每天读取一次（失败后每小时重试）。如果设置了，Discord 摘要每天或每周发送一次 |
| 为组织树读取 CEO、联盟执行官和董事角色 | 每个单位每小时一次（每 5 分钟扫描一次）；管理员添加联盟后立即加入队列 |
| 清理任务队列 | 每分钟：释放工作进程已崩溃的任务；7 天后删除失败的任务 |

这些都作为任务运行在 `background_jobs` 表中。一直失败的任务最终会设置 `failed_at`，原因写在 `last_error` 中：

```sql
SELECT queue, attempts, failed_at, last_error FROM background_jobs ORDER BY id DESC LIMIT 20;
```

**基于声望的 State 需要联系人权限范围**。军团的联系人列表用任一授予了 `esi-corporations.read_contacts.v1` 的成员的令牌读取
（联盟则为 `esi-alliances.read_contacts.v1`）。在 系统管理 → 组织 中开启 **Corp & alliance contacts**，或让一名成员授予它。
在此之前该规则无法匹配，`contact_sync_status.last_error` 会说明原因。

## 登录速率限制

每个客户端 IP 每分钟可以向 `/sso/*`、`/discord/*` 以及 OIDC 的 authorize、token 和 revocation 端点发起 30 次请求（一次登录需要两次）。
超出的请求在这一分钟剩余时间内会得到 `429 Too Many Requests`，日志中会写“Sign-in rate limit hit”。无论 Sovrel 前面是什么，
这个限制始终有效。在代理后面时，只有 `TRUSTED_PROXIES` 设置正确，限制才会按飞行员分别生效：否则所有飞行员看起来都来自代理的地址，
共用一个额度。

## 同意与飞行员数据

- **登录请求什么**。登录只向 EVE 请求 *Identity & corporation roles*，之前会有一个说明界面。其他每个类别都按角色分享，
  从需要它的部分（或从角色页面）发起：先是一个说明要分享什么的简短界面，然后是 EVE 的页面，飞行员必须在那里选择同一个角色
  （选择其他角色会被忽略）。请求会保留该角色已经分享的内容。
- **一次分享多个**。在**角色与令牌**上，飞行员为某个角色勾选想要的所有类别，然后点击 **Share N with one EVE sign-in**：
  一个界面列出全部类别，一次 EVE 登录请求全部权限（`POST /sso/start`，带 `grant=skills,wallet`）。**Turn all on**
  对组织没有关闭的所有类别执行同样操作，**Turn all off** 关闭除身份以外的所有类别。有多个未分享部分的角色页面也会提供
  **Share all**。如果 EVE 只授予了其中一部分，已授予的会保留，页面会说明缺少哪些。**I agree** 会记录同意
  （权限范围、条款版本、时间、IP，存入 `scope_consents`）。HR 申请会一次请求所有类别。
- **级别**。在 系统管理 → 组织 → **What Sovrel asks pilots for** 上，每个类别可以是 **Off**（从不请求，相关部分隐藏）、
  **Optional**（默认：飞行员可以分享）或 **Requested**（还会提醒飞行员）。**Set every category to** Off、Optional 或
  Requested 可一次修改全部（保存后生效）。权限范围不按 State 设置。飞行员可以在某个部分回答 **Not now**；领导会看到“chose not to share”。
- **对 Requested 类别的提醒**。首页和角色页面会显示一张卡片，按角色列出它尚未分享的每个 Requested 类别，带有
  **Share**（一次 EVE 登录分享全部）和 **Not now**。令牌丢失的角色不会列出；它需要先登录。每个类别都已分享或拒绝后，卡片就会消失。
  拒绝的飞行员不会失去任何东西：没有“Required”级别。
- **领导能看到什么**。成员与合规页面为每个 Requested 类别设一列：*Granted*（所有角色都已分享）、*No answer*、*Declined*、
  *Switched off* 或 *No token*，显示最需要关注的那一个。打开某个飞行员可以看到每个角色的回答，以及拒绝的日期。
  每个类别都有 **No answer** 筛选器，用来找出谁还没回答，CSV 导出也有同样的列。
- **之后的登录会保留已分享的内容**。如果某个角色已存储的令牌仍然有效，且比新登录授予的更多，Sovrel 会保留它（先向 EVE 确认）。
- **事后限制**。在**角色与令牌**上，每个角色的每个类别都有一个开关（Identity & corporation roles 始终开启）。关闭某个类别会写入一行
  `scope_restrictions`（时间、IP），并在审计日志中写入 `consent.category_restricted`；Sovrel 会立即停止使用这些权限范围，
  并删除已存储的行。已经根据该类别得出的背景审查发现会作为记录保留，直到保留期满将其删除（见下文）。领导不再能看到数据本身。
  即使 EVE 自己的授权仍列出该权限范围（`esi_tokens.ccp_scopes`），之后登录时它也保持关闭。重新开启时，如果 EVE 仍授予该权限，
  会立即恢复；否则飞行员需要再登录一次。领导可以在自己主页的成员列表中看到每个成员关闭了哪些类别。关闭类别不会使令牌失效。
  角色页面会列出 EVE 尚未授予、需要再次登录的登录权限范围。飞行员可以在 CCP 的第三方应用页面上彻底移除 Sovrel。
- **保存什么**。角色页面保存摘要，而不是副本：总计、数量和最近的几项（邮件：最新 5 封的主题和发件人，从不保存正文；
  资产：数量和最大的 5 个地点；钱包：只有余额），每个角色每个部分在 `character_snapshots` 中占一行。
- **保留期**。类别被关闭时，对应部分会立即删除；令牌丢失或权限范围消失后，会在下次扫描（5 分钟内）删除。已经根据该部分得出的发现会保留，
  直到保留期满将其删除。删除账户或角色会删除所有这些数据。离开的飞行员只对其主号当前所在单位的领导可见，因为可见性跟随主号；
  对于已离开但仍保留令牌的飞行员的数据，目前还没有时限。
- **删除请求**。在执行 SQL 删除之前，先撤销该飞行员的 ESI 授权（**系统管理 → 紧急**，或带确认短语调用
  `POST /api/v1/admin/users/<account id>/revoke-esi`）。删除会销毁密文，之后就无法再通知 CCP。封禁飞行员会在清除本地令牌之前执行同样的撤销。
  删除账户会移除它的角色、令牌、会话、同意记录和群组成员关系（`DELETE FROM accounts WHERE id = '<account id>';`）。
  审计日志只能追加，不会被删除：其条目与账户的关联会被清除，但条目保留它们所涉及的 ID，有些在详情中还保留名字（例如被加入群组的角色）。
  这是既定策略：审计条目会被保留并假名化，而不是删除，因为它们记录了谁曾有权访问什么。请把这一点告诉飞行员。

## 组织（联合体、联盟、军团）

**系统管理 → 组织**（需要 `admin.org.manage`）一次性设定网站的形态：一个联合体、一个联盟或一个军团。之后可以按确切名称为联合体添加成员联盟。
只要**主号**在成员联盟中的飞行员登录或被重新检查，军团页面就会自动创建；如果军团更换联盟，页面也会随之移动。

| 谁 | 能看到 | 领导 |
|---|---|---|
| 飞行员 | 其主号所在的军团、该军团的联盟和联合体主页 | 无 |
| 军团 CEO 和董事 | 同上 | 自己的军团页面及其成员 |
| 执行军团的 CEO 和董事 | 同上 | 自己的联盟及其中每个军团 |
| 某页面领导群组的成员 | 同上 | 该页面及其下的所有内容 |
| 超级管理员 | 全部 | 全部 |

飞行员永远看不到其他联盟或军团的页面；服务器对他们返回 404。CEO 和执行官每小时从 EVE 的公开数据中读取（或通过 **Refresh from EVE**）。
只有授予了 `esi-characters.read_corporation_roles.v1` 的飞行员才会被识别为董事；角色超过 26 小时未重新读取的董事不再算数。
页面上的每项更改都会写入审计日志（`org.*`）。

**模块**。同一页面上有建筑与计时、舰队与 PAP、配置方案、SRP 和 Buyback 的开关。关闭会隐藏该模块的页面，其 API 返回 404；
数据会保留，重新开启后就会回来。所有模块初始都是开启的。

**What Sovrel asks pilots for**。每个 EVE 权限范围类别都是 **Automatic**，除非你手动选择级别。Automatic 的意思是：
当某个已开启的模块或借用该类别的已启用应用需要它时为 *Requested*，否则为 *Optional*；页面会说明是谁需要它。
你手动选择的级别（Off、Optional 或 Requested）会一直保持，直到你把它改回 Automatic。

### 账户概览

每个账户都有一个概览（`/account/<account id>`）。指向某个角色的链接（`/pilot/<character id>`，来自**角色与令牌**、成员列表或
**系统管理 → 用户**）会打开概览并选中该角色。顶部：主号，以及整个账户的总计（技能点、钱包、估计资产价值、舰船）。
下面是角色切换器（“All characters”或单个角色）和这些标签页：

| 标签页 | 显示 |
|---|---|
| Overview | 所有角色的一张表（SP、钱包、资产、舰船、位置、最后登录），或单个角色的页面（见下文） |
| Skills | 总 SP 和未分配 SP、SP 曲线（每天一个点）、训练队列，以及 SP 分布图（已训练或仍在队列中），每个技能分组是一条可以展开的条形。选择一个技能可以看到它需要什么、通往哪些技能、哪些舰船需要它，并标明该飞行员是否已经能训练或驾驶 |
| Clones | 母港空间站、最近一次克隆跳跃、当前植入体、跳跃克隆及其植入体 |
| Assets | 按地点的价值；打开一个地点，再打开其中的任何舰船或容器。可按物品、名称或分组搜索；**Ships only** 列出所有舰船 |
| Wallet | 每个角色的余额和 30 天收支；ISK 收支的 **Breakdown**（默认），按天和按条目类型，可选 7、30、90 天或全部保存的数据，并列出每种类型最大的交易对象；日志（搜索、按条目类型筛选）；市场交易；**Who ISK moved to and from**，标出账户自己的角色 |
| Market | 当前的买单和卖单（含卖单价值和买单托管中的金额），以及最近 90 天已完成的订单 |
| Contracts | 发出或收到的合同（EVE 大约提供最近 30 天）：类型、标题、谁发给谁、价格或报酬、状态。可筛选未完成或已完成，按标题搜索 |
| Mail | 邮件头（发件人、主题、收件人）。打开邮件时会即时从 EVE 读取正文；正文从不保存。**领导或超级管理员打开的每封邮件都会写入审计日志**（`account.mail_read`） |
| Notifications | 游戏内通知（建筑警报、宣战、军团申请等），按类型筛选，附带 EVE 发送的详情 |
| Contacts | 联系人列表及声望、关注和屏蔽标记，以及 NPC 声望（势力、NPC 军团、代理人） |
| Kills | 击杀和损失，包含舰船、受害者、星系和估计价值（CCP 平均价格），并有总计 |
| History | 每个角色的军团履历、角色年龄和安全等级（公开数据，每天读取） |

列表每页 50 条。资产价值使用 CCP 的平均市场价格，每天刷新：这是估计值，不是物品实际能卖出的价格。蓝图拷贝计为零。

**收集什么、保留多久**。角色扫描按各自的间隔读取每个已分享的类别，并保存：

- 技能、队列、跳跃克隆和资产：每次读取时替换（资产每 6 小时）；
- 钱包日志、市场交易和每天的 SP 点：追加，**180 天**后删除。EVE 本身只返回最近 30 天的日志，所以历史从飞行员分享钱包的那天起逐渐积累。
- 邮件头和通知：追加，**180 天**后删除。邮件正文从不保存；
- 合同和市场订单：每次读取时更新；已完成的在 **180 天**后删除；
- 联系人和 NPC 声望：每次读取时替换；
- 击杀邮件：每个角色参与了哪些（随类别一起删除），以及击杀邮件本身，它们是公开的并会保留。每次运行每个角色最多读取 25 封新的击杀邮件。

飞行员关闭某个类别时，其数据行会立即删除。令牌丢失或不再授予相应权限范围时，会在下次扫描（约 5 分钟内）删除。

**谁能看到**：所有者；所有者主号所属单位或其上任一单位的领导；超级管理员。其他人都得到 404。领导或超级管理员打开的每个标签页都会以
`account.viewed`（附带标签页）写入审计日志，每个标签页每 10 分钟最多记录一次。他们打开的每封邮件则每次都单独记录为 `account.mail_read`：

```sql
SELECT created_at, actor_account_id, target_id, metadata->>'tab', metadata->>'as_leader_of'
FROM audit_logs WHERE action = 'account.viewed' ORDER BY id DESC LIMIT 20;
```

### 角色页面

每个角色还有一个页面，在账户概览的 Overview 标签页中选中该角色时显示：头像、军团和联盟、年龄、安全等级、军团履历，
以及每个类别一张卡片，说明它是什么、谁能看到。类别被关闭的卡片会说明这一点并且不显示任何内容，即使之前收集过数据。
飞行员可以点击 **Refresh now**（最多每分钟一次）。

飞行员**主号**所属单位或其上任一单位的领导，可以以只读方式打开该飞行员任一角色的同一页面：这就是背景审查。
每次查看都会以 `character.profile_viewed` 写入审计日志，并记录领导代表哪个单位操作。其他人都得到 404。

```sql
SELECT created_at, actor_account_id, target_id, metadata->>'as_leader_of'
FROM audit_logs WHERE action = 'character.profile_viewed' ORDER BY id DESC LIMIT 20;
```

### 成员与合规

**成员**（在管理分区下）对所有领导某个页面的人可见。选择一个你领导的页面，就能看到主号在该页面或其下的每个飞行员，
每个飞行员一行，其角色折叠在下面。每行列出它的检查项：

| 检查 | 类型 | 含义 |
|---|---|---|
| No working token | 问题 | 某个角色的令牌已被撤销、更换了所有者，或从未存在 |
| Missing scopes | — | 不由 State 决定。权限范围就是 系统管理 → 组织 上的类别。令牌会一直有效，除非 EVE 撤销它或角色更换所有者。角色页面会列出 EVE 尚未授予的组织权限范围。 |
| Not a member State | 问题 | 飞行员没有 State，或只有默认 State |
| Characters outside | 提示 | 有小号在组织之外的军团/联盟中 |
| Switched off data | 提示 | 飞行员关闭了某些类别（列出是哪些） |
| Inactive 30+ days | 提示 | 30 天内没有任何角色登录（需要位置类别） |
| Discord | 提示 | 没有关联 Discord，或飞行员已离开服务器（仅在设置了 Discord 时） |

**Registration by corporation** 把在 Sovrel 中注册的角色与军团在游戏中的成员人数（EVE 公开数据，每小时读取）进行比较。

**Export CSV** 下载列表；每次导出都会以 `leadership.members_exported` 写入审计日志。每个页面最多列出 5,000 名飞行员；
更大的群体请选择更下层的页面。平级联盟或军团的领导无法打开彼此的列表（404）。

**筛选**。列表上方的筛选标签可以把列表缩小到有问题、有提示、有未处理报告条目或有黑名单标记的飞行员。行上的红色盾牌表示其背景审查报告中有
High 或 Medium 条目；点击即可打开报告。

### 背景审查、报告和 HR

Sovrel 在后台读取成员分享的内容（钱包、合同、联系人、邮件头、击杀、军团履历），并为每个账户用平实的句子写一份**报告**，
例如某个飞行员很可能是未注册的小号，或与敌对军团有过交易。每个条目都会说明应该问飞行员什么，以及什么情况可以排除嫌疑。
报告在账户页面的 **Report** 标签页上。

- **谁能看到报告**：超级管理员、持有 `hr.audit.view` 的人，以及飞行员所在页面的领导，除非该飞行员的职位比他们高。
  非超级管理员无法打开超级管理员的报告。飞行员本人永远看不到（与账户不存在时相同的 404）。每次查看都会写入审计日志。
  报告中提到的其他账户会被隐藏，除非查看者本来就能打开那个账户的报告。
- **严重程度**：High 条目是“likely”或“very likely”，Medium 是“possibly”。较弱的信号留在底部的 **Raw findings** 中。
  HR 或超级管理员可以把条目标记为 **Expected**（已知的小号、约定好的交易）或 **Dismiss**；这个状态是全局的，之前的状态和备注会记录在审计日志中。
  可以从 Raw findings 中恢复。申请人会对所有数据进行检查；成员则只检查最近的时间窗口，从 1 到 365 天。
- **邮件**：只看谁在何时给谁写过信。审查从不读取主题和正文。
- **保留期**：基于飞行员仍在分享的数据得出的发现，会在最后一次出现之后保留 Thresholds 中设定的天数（默认 180，最多 365），然后删除，
  同时删除不再被任何内容引用的查询和警报记录。关闭某个类别或令牌丢失，会停止对这些数据的新检查，但已经得出的发现会作为记录保留，
  并以同样方式过期，从各自最后一次出现时算起。

**系统管理 → 背景审查**（`reporter.manage`）：立即运行；测试；针对 Medium 条目和新注册的警报；每日或每周摘要；手动维护的敌对和友好列表
（声望、我们自己的单位和两个黑名单会自动加入）；阈值；以及报告规则（关闭某条规则或修改其分值）。覆盖了黑名单命中的友好条目会在列表页面上特别标出。
Discord webhook 和联盟表格链接只有超级管理员可以设置。警报只发布飞行员的名字和链接，不发布发现内容：证据、黑名单原因、邮件和结论都留在 Sovrel 中。
发现在最后一次出现后保留 7 到 365 天（默认 180 天）。

**黑名单**（`blacklist.manage`）：把账户列入黑名单，或把角色加入 Sovrel 黑名单，会阻止该角色登录、结束该账户的会话、撤销其 ESI 令牌，
并把账户降为默认 State。军团条目、联盟条目和联盟表格不会阻止登录；它们会出现在报告中。你不能把职位不低于你的领导列入黑名单。
从成员的 Report 标签页把他列入黑名单，或在**系统管理 → 黑名单**上按名称添加任何角色、军团或联盟。原因可以限制为
`blacklist.view_restricted` 或 `blacklist.view_ultra_restricted` 可见，高于你级别的条目你无法修改或删除。来自联盟表格的条目在 Sovrel 中是只读的。

**HR → HR 审核队列**（`hr.applications.act`）：所有已登录但还不在成员 State 中的人。报告列还需要 `hr.audit.view`。认领一个申请人；
只有认领者才能批准、拒绝或释放，第二次认领会被拒绝。备注作为历史保留，不会被覆盖。这里记录的是决定；成员资格本身仍然遵循 State 规则。
每个操作以及每次查看队列都会写入审计日志。

### 招募与申请

每个军团都可以有一个公开的**招募页面**。军团领导打开**管理 → 申请**，在 *Recruiting pages* 下选择军团，填写标题、*About us*、
要求，以及最多 30 个问题（短文本、长文本或选择题）。勾选 *Open* 后，它会列在 `/join` 和登录页面上；页面链接显示在复选框旁边。
控股军团和联盟页面不能招募。

- **招募人员**：为军团选择一个招募群组。其成员、军团领导（按通常的职级规则）、持有 `hr.audit.view` 或 `hr.applications.act` 的人，
  以及超级管理员都能看到该军团的申请。只有 `hr.audit.view` 的 HR 可以阅读，但不能做决定。
- **申请**：飞行员通过该页面登录（它会请求组织使用的所有类别），选择一个角色并回答问题。每个军团只能有一份未完成的申请。
  未分享的类别会在申请中列出。
- **审核**：认领、释放、批准或拒绝，并可写一条飞行员永远看不到的备注。申请处于开放状态时，审核人可以打开申请人的账户、报告和 HR 快照，
  即使飞行员还不在该军团中；审计日志会写 *Application to …*。批准只记录决定：在游戏中邀请飞行员，他加入后成员资格会遵循 State 规则。
- **HR 快照**：如果申请人关闭了某个类别，Sovrel 持有的数据会在删除前复制到一份只读快照中（每张表最多 5,000 行），
  在账户的 **HR snapshot** 标签页上显示给所有可以查看该账户的人，但从不显示给飞行员本人。该类别重新分享后，或超过 *Thresholds* 中的报告保留期后，快照会被删除。
- **审计日志**：`recruitment.page_saved`、`application.*` 和 `hr.snapshot_frozen`。

### 军团钱包

**军团钱包**（在管理分区下）对所有领导某个页面的人可见。军团页面显示它自己的钱包；联盟或联合体页面（EVE 中联盟没有钱包）会汇总其下所有已连接的军团，
你也可以选择单个军团查看。视图：ISK 收支的 **Breakdown**（按天和按条目类型）、**Journal**（按部门、搜索、条目类型）和 **Who ISK moved to and from**。

**连接钱包**。军团（或其上级页面）的领导点击 **Connect wallet**，用该军团中拥有 **Accountant**、**Junior Accountant** 或 **Director**
角色的角色登录一次 EVE。这次登录会额外请求一个权限范围 `esi-wallet.read_corporation_wallets.v1`；普通飞行员永远不会被请求这个权限。
如果该角色还不在领导的账户中，会被添加进去，之后该账户的登录会继续请求这个权限范围，以免丢失。**你的 EVE 应用必须允许这个权限范围**
（见[安装](Installation.md)），否则 EVE 会拒绝这次连接登录。

- 只有该军团及其上级页面的领导能看到它的钱包（其他人得到 404），与成员页面相同。
- 连接会替换该军团之前的任何角色。**Disconnect** 会停止读取，并删除已存储的余额和日志。两者都会写入审计日志
  （`corp_wallet.connected`、`corp_wallet.disconnected`）。
- 如果该角色失去了角色权限、离开了军团，或登录失效，军团卡片会说明。请用另一个角色重新连接。

### 建筑

**建筑**（在行动分区下）与军团钱包一样，对所有领导某个页面的人可见。它列出已连接军团的 Upwell 建筑，包括状态、增强计时
（EVE 时间）、剩余燃料和服务，以及最近 90 天的建筑通知。

**连接**。军团（或其上级页面）的领导点击 **Connect structures**，用该军团中拥有 **Station Manager** 或 **Director** 角色权限的角色
（或 CEO）登录一次 EVE。这次登录会请求 `esi-corporations.read_structures.v1` 和 `esi-characters.read_notifications.v1`。
**你的 EVE 应用必须同时允许这两项**（见[安装](Installation.md)）。之后 Sovrel 会读取：

- 每小时读取建筑列表（EVE 的缓存时间也是这么长）；
- 每 10 分钟读取该角色的 EVE 通知，只保留与建筑相关的：遭受攻击、护盾和装甲被打掉、被摧毁、低能量、燃料、服务离线、锚定和解锚，
  以及天钩、主权、海关办公室和控制塔的警报。

读取通知使用的权限范围与 **Notifications** 类别相同，所以进行连接的角色也会像任何分享该类别的飞行员一样分享自己的通知。
连接界面会说明这一点。如果飞行员之后关闭了这个类别，卡片会提示无法看到攻击。

**Discord 警报**。在已连接的军团上，**Add Discord alerts** 接收一个 webhook 链接（频道设置 → 整合 → Webhooks）；**Send a test** 用于检查。
Sovrel 会发布新的建筑通知，以及燃料少于 7 天、3 天和 1 天的提醒（每种在加油前只发一次）。超过 6 小时的内容不会发送，所以连接或添加 webhook
不会重放旧警报。webhook 用保险库密钥加密保存。警报中的攻击者名字是其他玩家的文字，会被转义。

- 只有该军团及其上级页面的领导能看到（其他人得到 404）。
- **Disconnect** 会停止读取，并删除已存储的建筑、通知和 webhook。审计日志：`structures.connected`、`structures.disconnected`、
  `structures.webhook_set`、`structures.webhook_removed`。
- 天钩和主权枢纽不在 EVE 的建筑列表中，所以只能通过它们的通知显示出来。

### 计时板

**计时板**（在行动分区下）对每个飞行员开放。它列出为其军团、联盟和联合体发布的建筑和主权计时，显示 EVE 时间和倒计时，
并保留已过去的计时 48 小时。

**范围**。每个计时都是为一个页面发布的。该页面及其下级页面的成员能看到它，其上级的领导也能看到。为某个军团发布的计时只留在该军团内部。

**添加计时**。通过群组或 State（系统管理 → 访问控制）给 FC 授予 `ops.timers.manage` 权限。他们为自己的军团、联盟或联合体添加计时；
领导为自己领导的页面添加。**Add timer** 需要填写页面、建筑属于谁（我方、敌方、第三方）、类型、星系、建筑、所有者、备注，以及何时出增强：
可以填 EVE 中显示的剩余时间（`1d 4h 30m`），也可以填 EVE 时间（`2026.12.10 14:30`）。同样的人可以编辑和删除它们。

**我方建筑**在[建筑](#structures)中连接后会自动添加计时：当某个建筑进入装甲或结构增强、锚定或解锚时，在每小时读取建筑之后，
它的计时会立即出现在该军团所属联盟的计时板上。修复后计时会被移除。天钩、主权枢纽、海关办公室和佣兵巢穴不在那个列表中，
所以改由它们的增强通知添加计时。领导可以把这些游戏计时移到另一个页面并添加备注，但不能删除。

**Discord**。领导在计时板底部可以看到 **Discord reminders**：他们领导的每个页面各一个 webhook，带有 **Send a test**。计时只发送到其发布页面的 webhook，
所以联盟频道永远不会收到仅限军团的计时。设置好 webhook 后，为它选择：

- **Post new timers as they're added**（默认开启）。
- **Reminders before the timer**：24 小时、6 小时、3 小时、1 小时、30 分钟、15 分钟和 5 分钟中的任意几项（默认 1 小时）。
  保存时已经错过的提醒不会发送。
- **Ping**：无、`@here`、`@everyone` 或某个身份组。连接了 [Discord](Configuration.md#discord) 时，从服务器的列表中选择身份组；
  否则输入它的 ID（在 Discord 中开启开发者模式，右键点击身份组并选择**复制身份组 ID**）。提醒会带上 ping，如果勾选，新计时也会带上。
  如果该身份组不可被提及，Sovrel 会发出警告：开启**允许任何人 @提及此身份组**（服务器设置 → 身份组），ping 才会发出通知。

webhook 用保险库密钥加密保存；备注和名称会被转义，除了所选的 ping 之外，没有任何内容能提及任何人。

- 审计日志：`timers.created`、`timers.updated`、`timers.deleted`、`timers.webhook_set`、`timers.webhook_settings`、`timers.webhook_removed`。
- 控制塔暂时还不会读取；请手动添加它们的计时。

### 舰队与 PAP

**行动 → 舰队与 PAP** 记录谁参加了舰队。

- **谁可以创建舰队**：拥有 `ops.fleets.manage` 的飞行员（在**系统管理 → 访问控制**上把它授予某个 FC 群组）为自己的军团、联盟或联合体创建；
  领导为自己领导的页面创建。舰队对其页面及所有下级页面的成员可见。创建者和该页面的领导可以看到谁参加了；只有领导可以删除舰队。
- **通过 EVE 跟踪**：选择 FC 角色并勾选 **Track with EVE**。该角色需要从舰队页面分享一次 **Fleet command**（`esi-fleets.read_fleet.v1`），
  并且必须是游戏中的舰队指挥官。Sovrel 每 5 分钟读取一次舰队，最长 12 小时；**Record now** 立即读取。把 `esi-fleets.read_fleet.v1`
  添加到 EVE 应用的权限范围中。
- **PAP 链接**：开启一个有效期 15 分钟到 4 小时的链接，粘贴到舰队频道中。能看到该舰队的飞行员勾选自己的哪些角色参加了。FC 可以删除错误的 PAP。
- **My PAPs** 列出飞行员自己的 PAP。**Statistics**（领导）按飞行员、军团和舰队类型显示 30、90 或 365 天的数据，并提供会写入审计日志的 CSV 导出。
- 舰队和 PAP 保留一年。创建、结束和删除舰队、链接、被删除的 PAP 和导出都会写入审计日志。

### 配置方案与装配

**行动 → 配置方案**列出你们各群组驾驶的舰船和装配。

- **谁来管理**：拥有 `ops.doctrines.manage`（*Create and edit doctrines*，在**系统管理 → 访问控制**上授予某个装配或 FC 群组）的飞行员
  为自己的军团、联盟或联合体管理；领导为自己领导的页面管理。页面及其所有下级页面的成员都能看到它的配置方案。
- **添加装配**：以 EFT 格式粘贴（在 EVE 的装配窗口中点击 **Copy to clipboard**），或从游戏中加载你保存的某个装配。每件物品都必须与 EVE 的数据匹配；
  拼写错误的行会被列出，并且不会保存任何内容。
- **使用装配**：**Copy EFT** 用于粘贴到 EVE，**Save** 用于保存到你某个角色在游戏中的装配。加载和保存装配需要 **Fittings** 类别
  （`esi-fittings.read_fittings.v1`、`esi-fittings.write_fittings.v1`），从页面上分享；把这两个权限范围添加到 EVE 应用中。
- **我能开吗**？每个装配都会根据 *Skills & clones* 类别显示你的哪些角色能驾驶它，以及每个角色还缺哪些技能。页面的领导还能在成员中看到
  **Who can fly it**。
- **舰船数据**：每个装配都会显示 DPS 和齐射伤害、EHP 和抗性、电容、速度和起跳时间、锁定距离和锁定时间，以及装配资源占用，
  由 EVEShip.fit 的 dogma 引擎计算。选择 *All skills V* 或你的某个角色，即可查看该角色技能下的装配；他装不上的部分（CPU、能量栅格、槽位）会以琥珀色显示。
  在 *Modules, ammo and drones* 中，你可以把每个模块设为关闭、在线、运行或超载，选择每个模块中的弹药或脚本，并选择放出多少无人机或铁骑舰载机中队，
  就像 EVE 自己的模拟一样；数据会随之变化，*Reset* 可以恢复。坦克部分还会以 HP/s 显示护盾回充、装甲和结构维修以及被动护盾回充。
  从游戏中读取的装配会装上其货柜中的弹药。不考虑植入体、加成和舰队加成。服务器会随 SDE 一起从 npm 注册表获取引擎的数据；
  第一次获取完成之前，该部分会说明这一点。
- 创建、修改和删除配置方案和装配都会写入审计日志。

### 舰船损失补偿（SRP）

**我的 SRP** 和**管理 → SRP 发放**。

- **申请**：飞行员可以为自己角色最近 30 天的损失提交申请。分享了 *Kills* 的角色的损失会被列出；其他任何损失可以粘贴其 ESI 击毁报告链接来申请
  （游戏中：*Copy External Kill Link*）。关联损失发生时所在的舰队，或选择应该付款的军团、联盟或联合体。
- **批准**：申请所属页面的领导，以及该页面中拥有 `ops.srp.approve` 的成员（在**系统管理 → 访问控制**上把它授予某个 SRP 群组），
  可以填写金额批准（会建议击毁报告的价值；输入 `50m` 或 `1.2b`），或填写飞行员能看到的原因予以拒绝。任何人都不能处理自己的申请。
  队列会显示该角色在关联舰队中是否有 PAP。
- **付款**：在游戏中付款，然后勾选已批准的申请并点击 **Mark paid**。Approved 标签页上的 **Export CSV** 就是付款清单。
- 申请、决定、付款和导出都会写入审计日志。
### Buyback

**行动 → Buyback** 以 Jita 价格的一定比例向飞行员收购物品。收购计划在 **管理 → 回购计划** 中运营。

- **谁能运营计划**：只有拥有 `ops.buyback.manage`（*Run buyback programs*）的人，且只针对自己所属或领导的页面。
  仅仅是页面的领导还不够：请通过群组授予这项权限（超级管理员始终拥有）。
- **开启计划**：在 **回购计划** 的 **Start a program** 中选择一个页面，然后设置：
  - 飞行员向其发合同的 **buyback 角色**（你自己的某个角色，需分享 *Contracts*）；
  - 合同在哪里签订。可以直接输入名称，也可以搜索：buyback 角色分享了 *Find stations and structures* 后，
    搜索按钮会列出空间站以及它能停靠的建筑；
  - 按 Jita 收购价支付的比例；
  - 报价有效多久。
- **计划页面**：点击一个计划，查看它的数据（最近 30 天和累计收购的 ISK、未完成的报价、问题、每日 ISK、
  热门物品和主要卖家）、它的报价以及设置。
- **出售**：飞行员粘贴物品（EVE 的库存复制内容，或 `Tritanium x 1000` 这样的行），每件物品按计划比例乘以 Jita 4-4 最高买单定价。
  物品较多时，部分物品可能还在等待价格：点击 **Price it again** 即可。
  接受后会得到一个代码。然后飞行员向 buyback 角色发起一份物品交换合同，要价正好等于总额，并在描述中写上代码。
- **核对**：Sovrel 每 5 分钟读取一次 buyback 角色的合同，把每份报价标记为 **matched**，或标记为 **problem** 并附原因
  （价格不对、缺少或多出物品、提交太晚）。计划页面上的 **Check contracts now** 会立即读取。像平常一样在游戏中接受合同。
- 计划的修改、报价、取消和核对都会写入审计日志。

### 控股军团

一个军团可以在联盟之外保留控股军团，用来存放建筑、资产或 ISK。它的 CEO、董事或领导群组在**主页**中该军团页面的 **Holding corps** 下添加它们：
按名称找到军团并选择即可。不需要管理员批准；每项更改都会记录在审计日志中（`org.holding_added`、`org.holding_removed`）。

- 只有该军团的领导（以及控股军团自己的 CEO 和董事）能看到控股军团。联盟和联合体的领导看不到，联盟页面、成员人数和汇总也不包括它。
  超级管理员能看到一切。
- 它的页面与任何军团的页面一样：在**军团钱包**下连接它的钱包，在**建筑**下连接它的建筑。它的建筑产生的计时会进入该军团的计时板，永远不会进入联盟的。
- 待在控股军团中不会带来任何访问权限：飞行员归属于其主号所在的地方。在成员页面上，控股军团中的小号不算“在组织之外”。
- 成员联盟中的军团，或已经有页面的军团，不能作为控股军团。移除控股军团会删除它的页面，以及它的钱包和建筑连接。

### 主页

**主页**以标签页形式向每个飞行员展示其军团、联盟和联合体。每个页面都有一段介绍文字和一个动态流（置顶的在前，然后是最新的）。
页面或其上级任一页面的领导能看到 **New update**，可以编辑、置顶和删除动态，以及编辑介绍文字；领导还能看到其下级页面和成员列表。
动态使用一小部分 Markdown（粗体、斜体、链接、列表、标题、引用、代码）；原始 HTML 永远不会被渲染，链接只能指向 `http(s)`、`mailto` 或本站。
每项更改都会写入审计日志（`home.*`）。

## 从 Alliance Auth 导入

**系统管理 → 导入**（超级管理员）把一个 Alliance Auth 安装迁移到 Sovrel。请先备份。

1. 在 AA 服务器上**导出**，可以用 `aa-sovrel-export` 应用（AA 菜单中的 **Export to Sovrel**，或 `python manage.py sovrel_export export.json.gz`），
   也可以不安装任何东西（见 `integrations/allianceauth/README.md`）。导出只读取数据，不包含 ESI 令牌、密码或机密。
   但它包含角色名、所有者哈希和 Discord ID：请妥善保管。
2. **上传**它。此时还不会有任何改变。
3. **阅读预览**：新的账户和角色、已在别处或已易主的角色（会被跳过）、AA 的 States 以及它们会移除哪些 Sovrel States、群组，
   以及正在使用的 AA 权限。为每个权限勾选对应的 Sovrel 权限；未勾选的不会授予。
4. **应用**或放弃。应用时如果你设置了第二因素会要求确认，整个过程在一个事务中运行，并按新的 States 安置每个账户。

Alliance Auth 的 Secure Groups 会作为智能群组规则迁移过来（见下文）；Sovrel 没有对应规则的筛选条件会在预览中列出并被略去。

**目前能迁移的内容**：账户、角色、States、群组、成员关系、待处理的群组申请、Discord 关联和智能群组。Alliance Auth 其他应用的数据
（黑名单、舰队与 PAP、装配、SRP、计时、HR 申请、buyback、BigBrother、CorpTools 历史）暂时还不能迁移；导出文件头会把这些应用列为已跳过。
请手动设置它们。

飞行员像以前一样用 EVE 登录，并进入他们被导入的账户。他们在 Sovrel 中还没有 ESI 令牌，所以需要重新分享各个类别。
列出单个角色的 AA States（通常是 *Blacklist* State）在 Sovrel 中没有对应物：请手动把这些角色加入黑名单。之后再导入更新的导出文件，
会添加新增的内容，其余保持不变。审计日志：`import.uploaded`、`import.applied`、`import.discarded`。

## 访客

处于默认 State（Guest，或还没有 State）的飞行员只能看到自己的页面和招募：**指挥概览、角色、服务、安全和招募**。其他所有页面都被隐藏，
服务器会以“Not available to guests”（403）拒绝其余的 API。这是出于行动保密：组织外的人看不到群组、计时、舰队、配置方案、SRP、buyback 或动态流，
也不能申请加入群组。

- 访客**没有任何权限**，即使来自他们所在的群组也没有。
- 超级管理员永远不会被当作访客。
- 用 Sovrel 登录（OIDC 应用）不受影响：由每个应用的 State 规则决定。
- 一旦飞行员的 State 变为成员 State，下一个请求就能看到其 State 和群组所允许的一切。

## 智能群组

群组可以遵循规则（**访问控制 → 群组 → Rules**）：角色在某个军团、联盟或势力中，所有角色都已完全分享，在或不在另一个群组中，处于某个 State，
最近几天的 PAP 数量，或已关联 Discord。选择 *all of* 或 *any of*，并可对任何条件使用 *must not*。**Preview** 会在保存前显示谁会被加入、移除或获得宽限期。

- **自动**群组（“How pilots join” → Automatic）：Sovrel 会加入每个符合规则且 State 有资格的飞行员，并移除不再符合的人。没有人能主动加入或申请。
- 带规则的**开放、可申请和隐藏**群组：飞行员必须符合规则才能加入或获批，不再符合时会被移除。
- **宽限期**（0 到 30 天）：不再符合规则的成员会在群组页面上看到提示，宽限期结束后离开群组。
- 管理者**手动添加**的成员无论规则如何都会保留；成员列表会标记他们。

规则会在你保存时、飞行员的 State 被重新检查时（登录、归属或权限范围变化）以及每个群组大约每小时检查一次。变更会以
`group.member_added`、`group.member_removed` 和 `group.rules_grace_started`（原因为 `rules`）写入审计日志，规则编辑记录为 `group.rules_updated`。

## OIDC 客户端（用 Sovrel 登录）

另一个应用（维基、论坛、星图工具）可以把飞行员送到这里登录，而不必运行自己的 EVE 应用。你需要 `admin.oidc.manage`（超级管理员拥有）。
打开**系统管理 → OIDC 客户端**。

**添加带清单的应用（简便方法）**。点击 **Add an app** 并输入应用的地址。Sovrel 会从那里读取 `/.well-known/sovrel-app.json`，
并填入名称、回调 URL、权限范围、刷新令牌以及它借用的 EVE 类别。选择谁可以登录，然后
保存。如果清单指定了设置页面，你会得到一个 **Finish setup in …** 按钮：它会打开一次该应用，并把 client id 和 secret 交给它，
所以无需手动复制任何东西（链接只能用一次，有效期 15 分钟）。客户端上的 **Update from app** 会重新读取清单，并在保存前显示有哪些变化。
只会读取公开的 `https` 地址。

应用作者：如何编写清单和设置页面，见[连接应用](Connecting-Apps.md#let-admins-add-your-app-in-one-step)。

**应用菜单**。每个已启用的应用都会出现在成员菜单的**应用**分区中，只对其访问规则允许登录的飞行员显示（超级管理员能看到所有应用）。
它会在新标签页中打开，地址是应用自己的地址；如果没有设置，则是它第一个重定向 URI 所在的网站（`https://map.example.com/`）。
访客看不到任何应用。对于成员不应直接打开的应用（例如机器人或后台服务），取消勾选 **Show in members' Apps menu**；它仍然可以登录。

**安排菜单**。在 系统管理 → 组织 上，**Default menu** 设定每个飞行员的初始菜单：分区和页面的顺序、某个页面或应用在哪个分区、隐藏的页面，
以及置顶的收藏。每个飞行员都可以用菜单底部的 **Customize menu** 修改自己的菜单，并用 **Use the default menu** 恢复为你设定的菜单。
布局从不改变访问权限：飞行员无权打开的页面，无论放在哪里都不会显示。

**手动添加应用：**

1. **New client by hand**。给它起个名字，选择机密客户端（有 secret）或公共客户端（仅 PKCE）。
2. 粘贴应用的重定向 URL，每行一个。必须完全匹配。只允许 `https`，开发机上的 `http://localhost` 和 `http://127.0.0.1` 除外。不支持通配符。
3. 勾选应用可以请求的权限范围。`openid` 始终开启。刷新令牌默认关闭，除非你开启它并包含 `offline_access`。
4. 选择哪些 States 或群组可以登录。如果都不选，只有超级管理员可以登录。这是默认设置，免得新客户端对所有人开放。
5. 保存。复制 client id，机密客户端还要复制 secret。secret 只显示一次。轮换它会立即替换旧的，并让飞行员从该应用登出，除非你勾选
   **Keep current sign-ins**。
6. 飞行员第一次以及应用请求更多权限时会看到同意界面。他们可以在**已连接服务**上撤销某个应用。
7. 可选，仅限机密客户端：勾选 **ESI token loan** 类别。这样应用就可以为飞行员的角色借用短期的 EVE 访问权限（用它的 client id 和 secret 调用
   `POST /ext/v1/esi-token`），限于这些类别、每个飞行员在同意界面上同意的内容，以及每个角色分享的内容。飞行员可以在**已连接服务**上看到哪些应用借用了什么。
   见[借用 EVE 访问权限](Connecting-Apps.md#borrow-eve-access)。

**示例：Wormies**（虫洞星图工具，位于 `https://map.example.com`）：一个机密客户端，重定向地址为 `https://map.example.com/auth/allianceauth/callback`，
权限范围为 `openid profile groups characters offline_access`，开启刷新令牌，选择可以使用星图工具的群组，以及 **Location** 借用类别。
Wormies 从 userinfo 读取 `character_id`、`character_name`、`characters`、`groups` 和 `state`；把它的权限声明设为 `app_access`。

其他应用使用的 issuer 是你的 `PUBLIC_URL`。应用如何让飞行员登录、读取读取 API 和借用 ESI，并附代码，见[连接应用](Connecting-Apps.md)。

## 插件

**系统管理 → 插件**（`admin.addons.manage`）用于安装插件：任何人都可以编写、在 Sovrel 内部沙箱中运行的功能。插件是一个 WebAssembly 组件。
它只能访问它声明过且经你批准的内容：没有文件、没有环境变量、除你批准的主机外没有网络，也不能访问 Sovrel 自己的任何数据表。

插件可以拥有**自己的 API、存储、页面、后台任务以及对你批准的主机的网络访问**，并且在其包请求且你批准的情况下，可以**读取 Sovrel 的成员**、
为同意的飞行员**借用 ESI**，以及**向你选择的 Discord 频道发帖**。

### 安装

1. **上传**一个 `.sovrel-addon` 包，或粘贴指向它的 `https://` 地址（只限公开地址，不跟随重定向，最大 20 MB）。此时还不会安装任何东西。
2. **阅读审查信息**：名称、作者、版本和签名密钥的指纹，然后用平实的语言列出它请求的一切，以及任何问题。签名与文件不符，
   或代码不是 Sovrel 插件的包无法安装。
3. **安装**。它会要求你的通行密钥。未签名的包需要勾选“I trust this package without a signature”。

第一次安装会记住签名密钥。用不同密钥签名的更新会以红色显示，并需要勾选“Accept the new signing key”；只有作者告诉过你他换了密钥时才接受。
更新会列出它请求了哪些已安装版本没有请求的内容。

### 运行

- 飞行员通过 `/api/v1/addons/<slug>/...` 访问插件。Sovrel 会先检查会话：访客和未登录的访问者永远到达不了插件。插件会得知是谁在调用
  （账户、主号、State），以及调用者拥有它自己的哪些权限。
- 它的权限（`addon.<slug>.<code>`）会像其他权限一样出现在**访问控制**中；把它们授予 States 或群组。
- **页面**出现在插件指定的菜单分区中（未指定时在应用分区），只对拥有该页面权限的飞行员显示，并且可以像其他页面一样用 **Customize menu** 移动。
  页面在 Sovrel 内部的 `/addons/<slug>/<page>` 打开，位于沙箱框架中：它无法读取 Sovrel 的 cookie 或页面，也没有自己的网络。
- **任务**按插件 `[[jobs]]` 中的计划运行（最短每分钟一次），只在插件开启时运行。它的卡片会列出每个任务上次和下次运行的时间。
  连续失败五次的任务会被**暂停**并显示最后的错误；**Resume**（或 **Run now**）会立即运行它。安装更新会恢复已暂停的任务。
- **成员**：读取成员的插件（“Reads every member's main…”）能看到每个成员的主号、军团、联盟、State 和群组，以及他们的角色。
  成员是 Guest State 之外的活跃账户。没有这项权限时，插件只能看到调用它的飞行员。
- **ESI**：借用某个类别的插件（“Borrows Location & ship access…”）只能为同意的飞行员获得短期令牌。飞行员第一次打开它的某个页面时，
  Sovrel 会征求同意；他可以回答“Not now”，之后也可以在**已连接服务**上撤回，那里还会显示插件借用了多少次。令牌只覆盖该角色当前分享的内容
  （角色与令牌），从不包括访客的角色，每次借用都会被记录（审计日志 `esi.token_lent`）。它借用的类别会在 系统管理 → 组织 上的自动权限级别中被视为需要。
- **Discord**：向 Discord 发帖的插件在其卡片上有一个 **Discord channel** 字段：粘贴该频道 整合 → Webhooks 中的 webhook。在此之前它的帖子会被拒绝。
  帖子以插件的名义发送，提及功能关闭，每分钟最多 30 条，并会写入审计日志（`addon.discord_posted`）。
- **网络**：插件只能通过 https 访问其卡片上列出的主机（“Talks to …”），只限公开地址，并且从不跟随重定向。其他一切都会被拒绝。
- **限制**：每个请求 5 秒，每个任务 60 秒，64 MB 内存，同时最多 4 个调用（请求和任务合计；其他请求会等待，然后得到 503，任务则跳过直到下一次），
  每个请求和响应 1 MB，存储不超过包的 `storage.quota_mb`，每次网络调用 10 秒和 5 MB，每分钟 600 次调用。超出限制的调用会被停止
  （请求返回 504 或 502，任务返回错误）；Sovrel 和其他插件继续运行。
- **日志**：插件自己的日志行和每个被停止的请求，最近 1,000 条，在其卡片的 **Log** 下。
- **Turn off** 会让它的 API 返回 404，并保留一切。**Remove** 会删除它的代码和权限（连同所有授予），并把它的数据保留 30 天，
  所以重新安装会恢复数据；勾选“Delete its data now”可立即删除。

它的数据保存在 Sovrel 的数据库中，所以每份备份都包含它们。审计日志：`addon.installed`、`addon.updated`、`addon.enabled`、`addon.disabled`、
`addon.uninstalled`、`addon.job_run`、`addon.discord_set`、`addon.discord_posted`、`addon.consent_given`、`addon.consent_withdrawn`。

### 自己编写

[编写插件](Writing-Add-ons.md)介绍了 `sovrel-addon` 工具包、Rust 和 TypeScript 模板、每个宿主调用、各项限制以及如何发布。
Sovrel 镜像中也有工具包的命令（`docker compose exec sovrel core-api addon ...`），但没有 Rust 或 Node.js，文件系统也是只读的，
所以请在另一台机器上构建和打包插件。

## 访问控制

States 及其规则和权限，以及群组，都在**系统管理 → 访问控制**上管理（需要 `admin.states.manage`）。向飞行员请求哪些 ESI 类别在
**系统管理 → 组织**上设置（每个类别的级别），而不是在 State 上设置。规则目标按其确切的游戏内名称查找（例如 `Example Alliance.`，带句点）。
每项更改都会连同操作者及其 IP 写入审计日志，飞行员会在几秒内转到新的 State。

飞行员在**群组与 SIG**上加入群组：

| 类型 | 飞行员如何加入 |
|---|---|
| 开放 | 直接加入，前提是 State 有资格 |
| 需申请 | 提出申请；群组管理者在 **Manage** 中批准或拒绝 |
| 仅限邀请 | 对非成员隐藏；管理者按角色名添加飞行员 |

只有管理员（`admin.states.manage`）可以任命或撤销群组管理者。`groups.members.manage` 可以在任何群组中添加和移除成员；
群组管理者可以对自己的群组这样做。两者都不能授予带有自己没有的权限的群组。只有超级管理员可以更改超级管理员的成员关系，
或更改授予 `admin.states.manage` 的群组的成员关系。

**成员 State** 有军团或联盟规则。Guest（默认）和 Blue（规则只有声望或势力的 State）是非成员 State。

成员关系遵循三条规则：

- **手动添加**（从 Manage 或从账户面板，包括飞行员 State 没有资格时的“add anyway”）在飞行员从一个成员 State 转到另一个成员 State 时，
  以及有人修改群组允许的 States 时都会保留。当飞行员从成员 State 降到非成员 State 时会被移除。每次这样的移除都会以原因
  `left organization` 写入审计日志，并在同一次变更中把 Discord 身份组同步加入队列。
- **自动**成员关系（开放加入、申请获批，或手动成员关系出现之前的记录）会在飞行员的 State 不再有资格时被移除。这次移除会以原因
  `state_not_eligible` 写入审计日志。
- **手动移除**会阻止飞行员再次加入或申请获批，直到管理者把他加回来。离开组织不会写入这种阻止。

`states.members.manage`（以及 `admin.states.manage`）可以强制设定飞行员的 State，可附原因和到期时间。归属重新检查会保留这个 State。
如果归属本身降到非成员 State，非成员的强制设定会被提前清除，并以原因 `left organization` 记入审计。强制设定为成员 State 的会被保留，
并有一条审计记录标明它在飞行员离开后仍保留着他。清除强制设定或让它到期，飞行员会回到自动评估。
同样的授予规则适用：你不能强制设定带有你没有的权限的 State，只有超级管理员可以强制设定授予 `admin.states.manage` 的 State，
或更改超级管理员的 State。强制设定的 State 会显示在 State 页面和账户面板上。

- **超级管理员**绕过一切。只给两三个可信的人。超级管理员在**系统管理 → 用户**上任命或撤销其他超级管理员；没有人能在那里撤销自己的超级管理员身份。
- 第一个超级管理员必须在数据库中创建：
  `UPDATE accounts SET is_superadmin = TRUE WHERE id = (SELECT account_id FROM characters WHERE character_name = '<name>');`
- 每次状态变更都会写入 `audit_logs` 表。数据库触发器会阻止编辑和删除已有的行，所以日志只会增长。在**系统管理 → 审计日志**上查看。

## 用户

**系统管理 → 用户**列出所有账户，可以按其任一角色（包括小号）搜索，并可按 State、群组、令牌问题、默认 State、未关联 Discord 和超级管理员筛选。
每页 50 个账户。

| 权限 | 授予 |
|---|---|
| `admin.users.view` | 用户目录和每个账户面板，只读 |
| `admin.users.manage` | 下列操作（以及查看） |
| `admin.audit.view` | **系统管理 → 审计日志** |
| `groups.members.manage` | 在任何群组中添加和移除成员 |
| `states.members.manage` | 强制设定或清除飞行员的 State |

账户面板显示：
- 它的角色，包括令牌状态、EVE 尚未授予的组织权限范围，以及已关闭的类别
- 它的 State 以及给出该 State 的规则
- 它的群组和待处理的申请
- 它的 Discord 关联和最近一次同步错误
- 活跃会话和最近一次登录
- 审计日志中关于它的历史

**操作**，每项都会连同操作者写入审计日志：
- 更改主号（State、群组和主页随之变化）
- 加入或移出群组（只能是其 State 可以加入的群组；之后 State 变化时，手动添加会保留）
- 当操作的账户同时拥有 `states.members.manage` 或 `admin.states.manage` 时，强制设定 State 或清除这种设定
- 立即重新检查 State
- 重新同步 Discord
- 在所有地方登出

飞行员也可以在**角色 → Make main** 上自己更改主号。

黑名单在**系统管理 → 黑名单**上：被列入黑名单的角色无法登录。

## 审计日志

**系统管理 → 审计日志**显示所有条目，最新的在前，每页 50 条。可按操作（或某一类的所有操作，例如所有群组操作）、日期、ID 和详情中的文字，
或账户筛选。在账户面板中，**Full history** 会打开按该账户筛选的日志。这个筛选包括对它做了什么、它做了什么、它的角色，以及与它有关的群组变更。
操作者显示为“Sovrel”的条目是 Sovrel 自己做的，或是由一个后来已被删除的账户做的。

## 管理员 MFA（通行密钥和身份验证器应用）

**安全**（在个人分区下）让任何人都可以为自己的账户添加第二因素：

- **通行密钥和安全密钥**：YubiKey 或其他密钥、Windows Hello、Touch ID，或手机或密码管理器中的通行密钥。需要 Sovrel 通过 https 访问
  （`PUBLIC_URL`）；开发时普通的 `http://localhost` 也可以。
- **身份验证器应用**：6 位数字验证码（Aegis、Google Authenticator、1Password 等）。密钥用保险库密钥加密封存，和 ESI 令牌一样。

在执行危险更改之前，Sovrel 会要求当事人用一个因素确认，确认在该浏览器会话中有效 5 分钟。检查在服务器上进行：API 返回
`401 step_up_required:<level>:<action>`，网页应用显示“Confirm it's you”对话框。

| 需要通行密钥或安全密钥 | 需要任意因素 |
|---|---|
| 授予或撤销超级管理员 | 列入和移出黑名单（账户和条目） |
| 设置和删除隧道 | Discord webhook 和联盟表格链接 |
| 轮换 OIDC 签名密钥和 client secret | 删除 OIDC 客户端 |
| 紧急撤销所有 ESI 授权 | 组织的权限范围类别 |
| 开启或关闭 **Require MFA for admin actions** | 添加或删除自己的因素（在你已有一个之后；在你已有通行密钥之后则需要通行密钥） |

**第一个因素**需要最近的一次 EVE 登录：如果上一次登录是在 10 分钟以前，请登出、重新登录，然后立即添加。这可以防止持有复制会话的人添加自己的因素。

**推行**。一开始，没有因素的人不会被拦下；超级管理员会看到一条提醒横幅。这个阶段要尽量短：在开关打开之前，任何没有因素的人的复制会话都能执行这些
需要再次确认的操作。当每个管理员都添加了因素（超级管理员添加了通行密钥）后，由一名超级管理员开启**安全 → Require MFA for admin actions**
（保存为 `admin_mfa_required`）。从此以后，任何没有相应因素的人都会被拒绝执行这些操作，包括黑名单管理者和 OIDC 管理员，
而且超级管理员无法删除自己的最后一个因素。

**15 分钟内输错五次验证码或密钥**，会把该账户的确认锁定 15 分钟（审计日志中的 `mfa.locked`）。锁定会自动解除。

**所有密钥都丢了**？在服务器上，按主号名称删除该账户的因素：

```bash
docker compose exec sovrel core-api mfa-reset "Main Character Name"
```

它会在审计日志中写入 `mfa.reset`。之后当事人用 EVE 重新登录，并添加新的因素。运行之前请核实是谁在请求：这是绕过该账户 MFA 的途径。

审计日志条目：`mfa.enrolled`、`mfa.removed`、`mfa.step_up`（附带所针对的操作）、`mfa.locked`、`mfa.counter_regressed`
（安全密钥的计数器倒退了：可能是被克隆的密钥；请删除该密钥）、`mfa.required_changed` 和 `mfa.reset`。

## 本地管理员账户

一个可选的、不通过 EVE 登录的超级管理员，用于 EVE 登录故障或没有任何 EVE 超级管理员能登录的情况。在你创建之前它并不存在。
它没有角色，不能关联 Discord，不能登录外部应用，也不会出现在用户列表中。它可以打开所有管理页面，它执行的每个操作都会以其用户名记录在审计日志中。

在服务器上创建它（每个安装一个）：

```bash
docker compose exec sovrel core-api admin init
```

它会要求输入用户名和密码（至少 15 个字符），显示一个供身份验证器应用扫描的二维码，校验应用中的一个验证码，然后打印十个恢复码。
把恢复码离线保存，与密码分开：它们只显示一次。`PUBLIC_URL` 必须是 `https`（测试安装可以是回环地址）。

在 `/admin-login` 用用户名、密码和应用中的验证码登录。恢复码可以代替应用验证码，每个只能用一次；这样的会话在添加新的通行密钥或身份验证器之前，
只能在**安全**下做这件事。会话最长 8 小时，空闲 15 分钟后结束。每个要求第二因素的管理操作也会要求本地账户提供，没有宽限期。
**安全**还可以生成新的恢复码（旧的随即失效）。

15 分钟内同一用户名登录失败五次，或同一地址失败二十次，会锁定登录 15 分钟。两种情况下页面显示的信息相同。

在服务器上：

| 命令 | 作用 |
|---|---|
| `core-api admin status` | 显示该账户、它的因素和未使用的恢复码 |
| `core-api admin disable` | 禁止登录并结束它的会话 |
| `core-api admin enable` | 重新启用；要求输入其身份验证器应用中的验证码 |
| `core-api admin password` | 设置新密码并结束它的会话 |
| `core-api admin reset-mfa` | 删除它的通行密钥和身份验证器，生成新的身份验证器和新的恢复码 |
| `core-api admin recovery-codes` | 打印新的恢复码；旧的随即失效 |

用 `docker compose exec sovrel …` 运行它们。任何能运行这些命令的人都能接管这个安装，和任何有数据库访问权限的人一样。审计日志条目：
`local_admin.created`、`.enabled`、`.disabled`、`.login`、`.recovery_used`、`.locked`、`.password_changed`、`.mfa_reset` 和 `.recovery_codes`。
来自服务器命令的记录，操作者显示为“the server command line”。

## 隧道

**系统管理 → 隧道**（仅限超级管理员）创建 Cloudflare 隧道及其 DNS 记录；见[安装，方案 A](Installation.md#option-a-cloudflare-tunnel-no-open-ports)。
`cloudflared` 是一个独立的容器。这个页面不会启动它，也不显示连接器的日志。

- **Create** 会保存 Cloudflare API 令牌（用保险库密钥加密封存），并只显示一次连接器令牌，不保存它。把连接器令牌填入
  `CLOUDFLARE_TUNNEL_TOKEN`，然后运行 `docker compose up -d`。公共主机名的服务是 `http://sovrel:8080`。
- **Change** 把隧道迁移到另一个主机名。令牌留空则使用已保存的令牌，粘贴新令牌则替换它（例如在 Cloudflare 重新生成令牌之后）。
  把新的连接器令牌复制到 `CLOUDFLARE_TUNNEL_TOKEN`。
- **Remove** 用已保存的令牌在 Cloudflare 删除隧道及其 DNS 记录，并删除已保存的令牌。如果 Cloudflare 拒绝了其中一部分（仍有连接，或令牌已被撤销），
  页面会列出还需要手动删除的内容。请先用 `docker compose stop cloudflared` 停止连接器。Sovrel 内部没有关闭连接器的按钮。
- **轮换保险库密钥**时，已保存的 API 令牌会在 Sovrel 启动时转用新密钥（日志中出现“Cloudflare API token re-sealed with the new vault key”）。
  如果加密它的那个密钥被先移除了，页面会再次要求提供令牌。
- 用 `docker compose restart cloudflared` 重启连接器。

每项更改都会记录在审计日志中（`tunnel.*`）。设置了 `CLOUDFLARE_TUNNEL_TOKEN`（连接器令牌，即那串很长的 `eyJ...`，而不是隧道 ID）时，
页面保持只读；请改在 Cloudflare 控制台中修改隧道。公共主机名的服务必须是 `http://sovrel:8080`。

## 紧急撤销

**系统管理 → 紧急**（权限 `admin.emergency.revoke`；超级管理员无需授予即拥有）会在 CCP 处撤销 ESI 刷新令牌、清除已存储的密文、
结束所有 Sovrel 会话以及所有 OIDC 访问令牌和刷新令牌，并可开启维护模式。确认短语在页面上。也可以在同一页面撤销单个飞行员，
封禁飞行员会在清除本地令牌之前撤销该飞行员的授权。见[事件处理手册](../security/incident-runbook.md)。CCP 已签发的访问令牌还会继续有效约 20 分钟。
在 CCP 处撤销失败的行在这里仍会被清除，因此无法重试；如果这些授权必须失效，请重置 EVE 应用。

**已连接但网站显示错误**：检查 `PUBLIC_URL` 是否为隧道的地址（如果不是，页面会警告），以及你的 Cloudflare 账户中是否有其他隧道在服务同一个主机名。
