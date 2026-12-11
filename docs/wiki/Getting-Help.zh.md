<!-- Getting-Help.md 的简体中文译文（草稿，尚未经母语者审校）。修改 Getting-Help.md 时请同步更新此页。 -->

# 获取帮助

## 提问之前

1. 在[故障排除](Troubleshooting.md)中搜索确切的错误文字。
2. 搜索 Discord 求助论坛和 [GitHub issues](https://github.com/Thrainkrilleve/Sovrel/issues?q=is%3Aissue)。可能已经有人解决过。
3. 查看 <https://status.eveonline.com>。如果 CCP 的 SSO 或 ESI 出了故障，Sovrel 无法修复。

## 在 Discord 上提问

在 **#sovrel-help** 论坛发帖，**每个问题一个帖子**，使用这个模板：

```
**What I was doing:**
(e.g. "first install, signing in for the first time")

**What happened:**
(exact error text or a screenshot — see "Never share" below)

**What I expected:**

**Setup:**
- Sovrel version: (shown on Admin → System Health, or the release tag you checked out)
- Image: (the `SOVREL_IMAGE` digest, if set)
- OS and Docker: (e.g. Ubuntu 24.04 with Docker Engine, Windows 11 with Docker Desktop)
- In front of Sovrel: (Cloudflare Tunnel / built-in Caddy / my own proxy / nothing)

**System Health:** (screenshot of Admin → System Health, if you can sign in)

**Log:** (the 20–30 lines around the error, see "Sharing logs safely")

**What I've tried:**
```

选择合适的标签（见[论坛标签](#discord-help-section-setup)）。问题解决后，回复说明是怎么解决的，并加上
**solved** 标签，方便下一个人找到答案。

## 在 GitHub 上提交 issue

报告 bug 或提出功能请求，请在 [GitHub](https://github.com/Thrainkrilleve/Sovrel/issues/new/choose) 上提交 issue。
填写与上面 Discord 模板相同的信息。issue 是公开的，所以下面的“绝不要分享”清单同样适用。

发现了安全漏洞？不要提交 issue。请按照[安全策略](https://github.com/Thrainkrilleve/Sovrel/security/policy)中的说明私下报告。

## 绝不要分享

这些是**机密**。任何持有它们的人都能冒充你们联盟的应用，或读取飞行员的数据：

- `.env` 文件，或其中的任何一行
- `VAULT_MASTER_KEYS`
- `EVE_CLIENT_SECRET`
- `POSTGRES_PASSWORD` 和 `POSTGRES_APP_PASSWORD`
- `CLOUDFLARE_TUNNEL_TOKEN`、Cloudflare API 令牌，以及 `DISCORD_*` 机密
- Cookie（`sovrel_session`），或从浏览器开发者工具中复制的任何内容
- 数据库转储或 `esi_tokens` 表中的行

你的 **Client ID** 和**公开 URL** 可以分享。

不小心贴出了机密？删除那条消息，然后轮换机密：在 developers.eveonline.com 上重新生成 EVE Secret Key、
修改数据库密码，或轮换保险库密钥（[运维](Operations.md#rotating-the-vault-key)）。

## 安全地分享日志

Sovrel 从不把机密或令牌写入日志，但会写入**角色 ID** 和 **IP 地址**。在公开频道中，请把 IP 替换为 `x.x.x.x`。

```bash
docker compose logs --no-color --since 15m sovrel | sed -E 's/[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+/x.x.x.x/g' > sovrel-log.txt
```

在 Windows（PowerShell）上：

```powershell
docker compose logs --no-color --since 15m sovrel | ForEach-Object { $_ -replace '\d+\.\d+\.\d+\.\d+','x.x.x.x' } | Set-Content sovrel-log.txt
```

如需更多细节，先开启调试日志（[运维 → 日志](Operations.md#logs)），重现问题，再收集日志。

## 这是 bug 吗？

| 如果……多半是**配置**问题 | 如果……多半是 **bug** |
|---|---|
| 在这次安装上从来没正常过 | 原来正常，升级后（没改配置）坏了 |
| 系统状态显示警告 | 日志中出现带数据库消息的 `ERROR`，或者崩溃/panic |
| 故障排除中列出了这个错误 | 在全新的测试安装上同样的步骤也失败 |

用 **bug-report** 标签报告 bug，或在 Sovrel 仓库提交 GitHub issue，使用同一个模板。崩溃或 panic
信息是最有用的单项内容。

## 回复预期

帮助来自志愿者。模板填写完整、描述清楚的帖子会最先得到回复。紧急情况（“联盟里谁都登录不了”）请在标题中注明，
并加上 **urgent** 标签。

---

## Discord 求助区设置

给搭建求助区的服务器管理员。建议的布局：

**分类：SOVREL SUPPORT**

| 频道 | 类型 | 谁可以发帖 | 用途 |
|---|---|---|---|
| `#sovrel-announcements` | 公告 | IT 负责人 | 版本发布、计划停机、不兼容的变更 |
| `#sovrel-wiki` | 文字，只读 | IT 负责人 | 置顶本维基各页面的链接 |
| `#sovrel-help` | **论坛** | 所有人 | 每个问题一个帖子，使用上面的模板 |
| `#sovrel-it` | 文字，私密 | IT 团队 | 协调工作，以及任何涉及机密的事 |

**`#sovrel-help` 的论坛标签**（论坛设置 → 标签，并要求新帖必须选标签）：

`install` · `sign-in` · `names-data` · `proxy-network` · `upgrade` · `bug-report` · `question` · `urgent` · `solved`

**论坛设置：**
- *发帖指南*：粘贴模板和“绝不要分享”清单。
- *默认布局*：列表视图；*排序*：最近活动。
- *自动归档*：1 周无活动后。

**在 `#sovrel-wiki` 中置顶**：[首页](Home.md)、[安装](Installation.md)、[故障排除](Troubleshooting.md)和本页的链接。
维基发布后（GitHub Wiki 或 Sovrel 网站），改为置顶发布后的网址，而不是仓库中的文件。

**角色**：让 `@Sovrel IT` 每天整理 `#sovrel-help`、加上 `solved` 标签，并把反复出现的问题写成新的故障排除条目。
