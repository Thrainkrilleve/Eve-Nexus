<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- index.md 的简体中文译文。修改 index.md 时请同步更新此页。 -->

# Sovrel

一个管理你的 EVE Online 军团、联盟或联合体的地方。飞行员通过 EVE Online 登录；领导可以看到自己的成员；
管理员在清晰的页面上决定谁能进入、能做什么。你可以在任何装有 Docker 的机器上自行运行它。
它免费且开源。

![Sovrel 主页](screenshots/home-page.png)

## 你能得到什么

**飞行员**

- 通过 EVE Online 登录。Sovrel 永远看不到你的 EVE 密码。
- 关联你的小号，在一个地方查看它们，数据自动更新。
- 你可以按角色决定分享哪些内容，并随时关闭。

**领导**

- 查看谁在你的军团或联盟中，以及谁还没有设置好。
- 查看你的成员能飞什么、拥有什么，以及他们的 ISK 流向哪里。
- 领导只能看到自己的成员，每次查看都会被记录。

**管理员**

- 在清晰的页面上（而不是在管理面板里）决定谁能进入、能做什么，以及群组、Discord 身份组和已连接的应用。
- Discord 身份组和昵称会自动更新。离开的人会自动失去访问权限。
- 你的其他工具（维基、舰队统计）可以用 Sovrel 登录，并通过[读取 API](wiki/Connecting-Apps.md#read-what-the-pilot-shares) 获取飞行员的角色和群组。

**为安全而设计**

- EVE 登录凭据加密存储。
- 管理员权限可以要求第二步验证：通行密钥、安全密钥或身份验证器应用。
- 出现问题时，紧急开关可以锁定一切。
- 发布版本经过签名。参见[威胁模型](https://github.com/Thrainkrilleve/Sovrel/blob/main/docs/security/threat-model.md)。

## 从哪里开始

| 我想… | 阅读 |
|---|---|
| 安装 Sovrel | [安装](wiki/Installation.md)（先查看[要求](wiki/Requirements.md)） |
| 运行、更新或备份 Sovrel | [运维](wiki/Operations.md) |
| 了解飞行员、领导和管理员能做什么 | [使用 Sovrel](wiki/Using-Sovrel.md) |
| 修复问题 | [故障排除](wiki/Troubleshooting.md)，然后[获取帮助](wiki/Getting-Help.md) |
| 将其他应用连接到 Sovrel | [连接应用](wiki/Connecting-Apps.md) |
| 编写插件 | [编写插件](wiki/Writing-Add-ons.md) |
| 了解 Sovrel 如何保护数据 | [威胁模型](https://github.com/Thrainkrilleve/Sovrel/blob/main/docs/security/threat-model.md) |

源代码和发布版本在 [GitHub](https://github.com/Thrainkrilleve/Sovrel) 上。
Sovrel 采用 GNU Affero 通用公共许可证 v3.0。
