<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Telemetry.md 的简体中文译文（草稿，尚未经母语者审校）。修改 Telemetry.md 时请同步更新此页。 -->

# 遥测：Sovrel 会发送什么

Sovrel 可以每天向项目发送一份小小的匿名报告。它帮助我们了解有多少个安装在运行、运行的是哪些版本，以及是否遇到错误。

**在你开启之前它是关闭的**。开启前什么都不会发送。

## 开启或关闭

IT 运维 → **Anonymous usage report** → **Send the daily report**。只有超级管理员可以更改，Sovrel 会先要求你的第二因素，
并把这次更改写入审计日志。同一张卡片会原样显示下一份将要发送的报告。

如果要确保某个安装无论开关如何都绝不发送，请设置 `TELEMETRY_URL=off`（见[配置](Configuration.md)）。

## 报告包含什么

```json
{
  "schema": 1,
  "install_id": "5f0c6c1e-8a43-4f61-9d3c-2a7b9b4f2c11",
  "version": "0.4.0",
  "counts": {
    "server_errors": 0,
    "job_failures": 3,
    "jobs_dead_lettered": 0
  }
}
```

| 字段 | 含义 |
|---|---|
| `install_id` | 首次开启报告时生成的随机 ID，不基于你安装的任何信息。 |
| `version` | 你运行的 Sovrel 版本。 |
| `server_errors` | 自上次报告以来，因服务器错误而失败的请求数。 |
| `job_failures` | 自上次报告以来，失败的后台任务尝试次数。 |
| `jobs_dead_lettered` | 过去 24 小时内用尽所有重试后放弃的后台任务数。 |

就这些。没有域名、联盟、军团、角色或成员数据，也没有错误文字。请求的 User-Agent 是 `Sovrel-telemetry`，而不是你的 `PUBLIC_URL`。

## 发送到哪里

发送到项目的接收端 `https://telemetry.thrainkrill.space/v1/report`，这是一个小型 Cloudflare Worker，代码就在本仓库中（`telemetry/worker/`）。
它每个安装每天只保留一行，从不保存 IP 地址。超过一年的报告会被删除。

## 更新检查

与报告分开，默认开启：Sovrel 每天询问一次 GitHub，最新的 Sovrel 版本是哪个（`api.github.com/repos/Thrainkrilleve/Sovrel/releases/latest`）。
IT 运维会显示本服务器的版本，如果有更新的版本，还会显示它和发布说明的链接。

这个请求不会发送任何关于你安装的信息：没有 ID、版本、域名或成员数据。它的 User-Agent 是 `Sovrel-update-check`。
和任何下载一样，GitHub 能看到你服务器的 IP 地址。答复只保存在内存中。设置 `UPDATE_CHECK=off` 即可停止。
