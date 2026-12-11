<!-- Home.md 的简体中文译文（草稿，尚未经母语者审校）。修改 Home.md 时请同步更新此页。 -->

# Sovrel IT 维基

写给为联盟或军团安装和运行 Sovrel 的人。飞行员不需要看这些内容，他们只需用 EVE Online 登录。

## 从这里开始

| 我想… | 阅读 |
|---|---|
| 确认我的服务器能否运行 Sovrel | [要求](Requirements.md) |
| 第一次安装 Sovrel | [安装](Installation.md) |
| 查找某项设置 | [配置](Configuration.md) |
| 升级、备份、轮换密钥、查看日志 | [运维](Operations.md) |
| 修复出了问题的地方 | [故障排除](Troubleshooting.md) |
| 在 Discord 或 GitHub 上求助 | [获取帮助](Getting-Help.md) |
| 了解飞行员、领导和管理员能做什么 | [使用 Sovrel](Using-Sovrel.md) |
| 应对泄露或登录被盗 | [事件处理手册](../security/incident-runbook.md) |
| 了解各部分如何配合 | [架构](Architecture.md) |
| 构建 Sovrel 或修改它的代码 | [开发](Development.md) |
| 连接其他应用（登录、读取 API、ESI） | [连接应用](Connecting-Apps.md) |
| 编写插件 | [编写插件](Writing-Add-ons.md) |
| 查看可选的使用报告会发送什么 | [遥测](Telemetry.md) |

## 一段话说明 Sovrel

Sovrel 是一个服务器程序（`core-api`）加一个 PostgreSQL 数据库，用 Docker Compose 一起运行。飞行员通过
EVE Online 的 SSO 登录。Sovrel 保存他们的角色和加密的 ESI 令牌，计算每个账户能访问什么，并由同一个程序
提供网页界面，所以没有单独的 Web 服务器或后台工作进程。Compose 还会运行每日备份服务，并可选地运行
Caddy 或 Cloudflare Tunnel 连接器来提供 HTTPS。Sovrel 与 CCP 的四项服务通信：EVE SSO、ESI、静态数据导出
（SDE）和图片服务器。Discord 和 Cloudflare Tunnel 是可选的。

```text
 Pilots' browsers ──HTTPS──> [ Caddy / Cloudflare Tunnel / your proxy ] ──HTTP──> sovrel :8080 ──> postgres
                                                                                     │
                                            login.eveonline.com, esi.evetech.net, sde.evetech.net
```

## 哪个版本

这些页面跟随 `main` 分支。每个版本改了什么、如何升级到该版本，见
[更新日志](https://github.com/Thrainkrilleve/Sovrel/blob/main/CHANGELOG.md)。

## 本站约定

- 当 **Linux**（bash）和 **Windows**（PowerShell）的命令不同时，两者都会列出。
- `<like-this>` 表示“替换成你自己的值”。
- 标为 **Secret** 的内容绝不能粘贴到 Discord、工单或截图中。
