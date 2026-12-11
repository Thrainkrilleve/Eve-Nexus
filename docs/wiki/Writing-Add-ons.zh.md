<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Writing-Add-ons.md 的简体中文译文（草稿，尚未经母语者审校）。修改 Writing-Add-ons.md 时请同步更新此页。 -->

# 编写插件

插件在不修改 Sovrel 的前提下为它增加功能。任何管理员都可以在**系统管理 → 插件**中安装插件，任何人都可以编写插件。
插件是一个在沙箱中运行的 WebAssembly 组件：它只能访问其包所请求且经管理员批准的内容，绝不能访问 Sovrel 自己的数据、文件或机密。

插件可以拥有：

- **自己的 API**，位于 `/api/v1/addons/<slug>/`，供已登录的飞行员使用；
- Sovrel 菜单中的**页面**；
- **存储**，一个私有的键值存储；
- 按计划运行的**后台任务**；
- 对其列出的主机的**网络访问**；
- **从 Sovrel 读取**：成员列表、飞行员同意借出的 ESI 令牌，以及一个 Discord 频道。

插件的安装和运行见[运维](Operations.md#add-ons)。本页面向作者。

## 工具包

`sovrel-addon` 用于创建、构建、打包、签名和测试安装插件。用 Rust 安装它：

```sh
cargo install --git https://github.com/Thrainkrilleve/Sovrel sovrel-addon
```

然后根据你使用的语言：

- **Rust**：`rustup target add wasm32-wasip2`。
- **TypeScript**：Node.js 20 或更新版本。模板自带的 `package.json` 会引入
  [jco](https://github.com/bytecodealliance/jco)，它把 TypeScript 转换为组件。

Sovrel 镜像中也有同样的命令（`docker compose exec sovrel core-api addon <command>`），但没有 Rust 或 Node.js，
文件系统也是只读的，所以请在你自己的机器上构建和打包。

## 新建一个

```sh
sovrel-addon new my-addon          # Rust
sovrel-addon new my-addon --ts     # TypeScript
```

文件夹的名字会成为插件的 slug。两个模板都是可运行的插件：一个页面、一个 API 路由、一个后台任务和存储，并附带自己的 `README.md`。

| 文件 | 说明 |
|---|---|
| `addon.toml` | 插件是什么、请求什么。管理员会批准其中的全部内容。 |
| `src/lib.rs` 或 `src/addon.ts` | 插件本身：响应请求并运行任务。 |
| `ui/` | 它的页面。 |
| `wit/sovrel-addon.wit` | 与 Sovrel 之间的接口。`sovrel-addon wit` 会更新它。 |

## 构建、打包和签名

```sh
sovrel-addon keygen ../my-addon.key        # once
sovrel-addon pack --key ../my-addon.key    # writes my-addon-0.1.0.sovrel-addon
```

`pack` 会先构建（`--no-build` 跳过构建），然后把 `addon.toml`、`addon.wasm` 和 `ui/` 打成 zip 并签名。
也可以用 `SOVREL_ADDON_KEY` 指定密钥，代替 `--key`。

**妥善保管密钥并保留一份副本**。插件第一次安装时，Sovrel 会信任该密钥。用其他密钥签名的更新需要管理员先接受新密钥，
而未签名的包需要管理员勾选一个框，表示仍然信任它。

## 在本地 Sovrel 上试用

```sh
export SOVREL_SESSION=...    # the sovrel_session cookie of a signed-in admin tab
sovrel-addon dev --server http://localhost:8080 --key ../my-addon.key
```

`dev` 会在你每次保存文件时构建并安装插件，并随时打印它的日志。它安装时不经过审查界面，所以除非你加上 `--remote`，
它只与你本机上的 Sovrel 通信。如果 Sovrel 在安装前要求通行密钥，请在浏览器中的 系统管理 → 插件 页面确认，然后再保存一次文件重试。

## addon.toml

```toml
slug = "zkill-feed"            # 3–40 lowercase letters, digits and dashes
name = "Kill feed"
version = "0.1.0"              # semver; each update must be newer
description = "One sentence."  # optional
author = "Your corporation"    # optional
homepage = "https://…"         # optional, https
sovrel_version = ">=0.5"       # optional: the Sovrel versions it runs on

[[pages]]                      # any number
path = "feed"                  # opens at /addons/zkill-feed/feed
title = "Kill feed"
section = "apps"               # personal, operations, management, apps or admin
permission = "view"            # optional: one of its own permissions

[permissions]                  # its own, as addon.zkill-feed.<code> in Access Control
settings = "Change what the kill feed posts"

[[jobs]]                       # any number
name = "poll"
every = "10m"                  # 1m to 30d, in m, h or d

[storage]
quota_mb = 20                  # 10 when left out

[network]
hosts = ["zkillboard.com"]     # exact host names, https only

[sovrel]
members = true                 # read the member list
esi_categories = ["killmails"] # borrow ESI tokens, for pilots who agree
discord = true                 # post to a Discord channel an admin picks
```

未知的键会被拒绝，所以拼写错误不会被悄悄放过。ESI 类别就是 系统管理 → 组织 上的那些：`core`、`skills`、`location`、`contacts`、
`killmails`、`corp_contacts`、`wallet`、`assets`、`contracts`、`market`、`notifications`、`mail`、`fleets`、`fittings`、`places`。

## 请求

Sovrel 先检查会话，然后调用 `handle-request`，传入：

- 请求方法；
- slug 之后的路径，以 `/` 开头；
- 不带 `?` 的查询字符串；
- 字节形式的请求体。

插件返回一个状态码和响应体，Sovrel 将其作为 JSON 发送。访客和未登录的访问者永远到达不了插件。

`get-caller()` 告诉你是谁在调用：

- 其账户 ID、主号和 State；
- 其拥有插件自身的哪些权限，不带 `addon.<slug>.` 前缀。

在执行某个权限所保护的操作之前，先检查该权限。Rust 示例：

```rust
wit_bindgen::generate!({ path: "wit", world: "addon-with-jobs" });

use serde_json::json;
use sovrel::addon::host::{get_caller, log, Level};
use sovrel::addon::kv;

struct Addon;

fn answer(status: u16, body: serde_json::Value) -> Response {
    Response { status, body: body.to_string().into_bytes() }
}

fn route(req: &Request) -> Result<Response, String> {
    let caller = get_caller().ok_or("no caller")?;
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/notes") => {
            let note = kv::get(&format!("note/{}", caller.account_id))?;
            let text = note.map(|v| String::from_utf8_lossy(&v).into_owned());
            Ok(answer(200, json!({ "note": text })))
        }
        ("DELETE", "/notes") => {
            if !caller.permissions.iter().any(|p| p == "settings") {
                return Ok(answer(403, json!({ "error": "Not allowed" })));
            }
            let keys = kv::list_keys("note/", None, 1000)?;
            kv::batch(&keys.into_iter().map(kv::Op::Delete).collect::<Vec<_>>())?;
            Ok(answer(200, json!({ "deleted": true })))
        }
        _ => Ok(answer(404, json!({ "error": "Not found" }))),
    }
}

impl Guest for Addon {
    fn handle_request(req: Request) -> Response {
        route(&req).unwrap_or_else(|e| {
            log(Level::Error, &e);
            answer(500, json!({ "error": "Something went wrong" }))
        })
    }

    fn run_job(_name: String) -> Result<(), String> {
        Ok(())
    }
}

export!(Addon);
```

同样的逻辑用 TypeScript：

```ts
import { getCaller, log } from "sovrel:addon/host@0.1.2";
import * as kv from "sovrel:addon/kv@0.1.2";
import type { Request, Response } from "sovrel:addon/types@0.1.2";

const enc = new TextEncoder();
const dec = new TextDecoder();
const answer = (status: number, body: unknown): Response => ({
  status,
  body: enc.encode(JSON.stringify(body)),
});

export function handleRequest(req: Request): Response {
  try {
    const caller = getCaller();
    if (!caller) throw new Error("no caller");
    if (req.method === "GET" && req.path === "/notes") {
      const v = kv.get(`note/${caller.accountId}`);
      return answer(200, { note: v ? dec.decode(v) : null });
    }
    return answer(404, { error: "Not found" });
  } catch (e) {
    log("error", String(e));
    return answer(500, { error: "Something went wrong" });
  }
}

export function runJob(_name: string): void {}
```

导入名称中的版本号（`@0.1.2`）是你 `wit/` 文件夹中的 WIT 版本；`sovrel-addon new` 会写入正确的版本。

## 宿主调用

插件在自身代码之外能做的一切都通过这些调用完成。在 Rust 中它们是由 WIT 生成的模块（`sovrel::addon::kv::get`）。在 TypeScript 中它们是导入：

```ts
import * as kv from "sovrel:addon/kv@0.1.2";
```

调用失败时，Rust 中返回 `Err`，TypeScript 中抛出错误信息。

| 调用 | 作用 |
|---|---|
| `host.get-caller()` | 发起请求的飞行员；在任务中没有。 |
| `host.log(level, line)` | 在插件日志（显示在其卡片上）中写一行。 |
| `kv.get`、`set`、`delete` | 它的存储。键最多 512 字节，值最多 1 MB。 |
| `kv.list-keys(prefix, after, limit)` | 按顺序列出键，每次最多 1,000 个。 |
| `kv.batch(ops)` | 多个 set 和 delete，要么全部成功，要么全部不执行。 |
| `net.fetch(request)` | 对列出的主机发起 https 调用。返回状态码、响应头和响应体。3xx 原样返回。 |
| `org.characters(account)` | 一个账户的角色，主号在前。调用者自己的始终可读；其他人的需要 `members`。 |
| `org.members()` | 所有成员：Guest State 之外的活跃账户，各自带有主号、State 和群组。需要 `members`。 |
| `org.groups()`、`org.states()` | slug 和名称。需要 `members`。 |
| `org.esi-token(character)` | 某个角色的访问令牌。需要 `esi_categories`；详见下文。 |
| `org.discord-send(text)` | 向插件的 Discord 频道发送最多 2,000 个字符，提及功能关闭。需要 `discord`。 |

**调用列出的主机**。`fetch` 接收方法、完整的 https URL、请求头和请求体，返回状态码、响应头和响应体。非 2xx 的响应不算错误；请检查状态码：

```rust
use sovrel::addon::net::{fetch, HttpRequest};

let resp = fetch(&HttpRequest {
    method: "GET".into(),
    url: "https://esi.evetech.net/status".into(),
    headers: vec![("x-compatibility-date".into(), "2025-08-26".into())],
    body: vec![],
})?;
if resp.status != 200 {
    return Err(format!("ESI answered {}", resp.status));
}
let status: serde_json::Value = serde_json::from_slice(&resp.body).map_err(|e| e.to_string())?;
```

**借用飞行员的 ESI 访问权限**，这里为调用者的主号借用：

```rust
use sovrel::addon::org;

let main = get_caller().and_then(|c| c.main_character_id).ok_or("no main")?;
let token = org::esi_token(main)?; // fails the same way for every refusal
let resp = fetch(&HttpRequest {
    method: "GET".into(),
    url: format!("https://esi.evetech.net/characters/{main}/location"),
    headers: vec![
        ("authorization".into(), format!("Bearer {}", token.access_token)),
        ("x-compatibility-date".into(), "2025-08-26".into()),
    ],
    body: vec![],
})?;
```

**读取成员并发送到 Discord：**

```rust
let members = org::members()?;
let in_fc = members.iter().filter(|m| m.groups.iter().any(|g| g == "fc")).count();
org::discord_send(&format!("{in_fc} FCs are registered."))?;
```

`esi-token` 只对那些飞行员同意把相应类别借给该插件的角色有效。飞行员第一次打开插件的某个页面时，Sovrel 会征求同意，
之后他可以在“已连接服务”上撤回。你会得到：

- **范围**：收窄到该角色当前分享的内容；
- **有效期**：约 20 分钟；绝不提供刷新令牌；
- **记录**：每次借用都会被记录；
- **拒绝**：所有拒绝都返回同样的错误，所以插件无法得知谁存在、谁同意了。

它在任务中同样可用。

## 任务

在 `addon.toml` 中列出每个任务。针对 `addon-with-jobs` world 构建，它会增加 `run-job` 导出；两个模板都已这样做。
Sovrel 按计划调用 `run-job(name)`，此时没有调用者。

要记为一次失败，返回错误（Rust）或抛出异常（TypeScript）。连续失败五次会暂停该任务，直到管理员按下 **Run now**。
如果到了下一次运行时间上一次仍在运行，这一次会被跳过。

```toml
[[jobs]]
name = "poll"
every = "10m"
```

```rust
fn run_job(name: String) -> Result<(), String> {
    match name.as_str() {
        "poll" => {
            let resp = fetch(&HttpRequest {
                method: "GET".into(),
                url: "https://zkillboard.com/api/kills/allianceID/99000001/".into(),
                headers: vec![("accept".into(), "application/json".into())],
                body: vec![],
            })?;
            kv::set("last-poll", &resp.body)?;
            Ok(())
        }
        _ => Err(format!("no job named {name}")),
    }
}
```

## 页面

页面是 `ui/<path>.html`、`ui/<path>/index.html`，单页应用则是 `ui/index.html`。它在沙箱框架中运行：

- 它没有网络，所以无法获取任何内容；
- 它接触不到 Sovrel 的任何东西；
- 它的脚本必须是文件，不能内联。

它用 `<script src="/addon-ui/sovrel-addon.js"></script>` 加载桥接脚本，从而获得 `window.Sovrel`：

- `await Sovrel.call(method, path, body)` 以飞行员身份调用插件的 API，返回 `{ status, body }`；
- `await Sovrel.me()` 返回飞行员的主号，以及他拥有插件的哪些权限；
- `await Sovrel.theme()` 返回 `{ mode, accent }`，用于匹配 Sovrel 的配色；
- `Sovrel.navigate("/ops/timers")` 打开 Sovrel 的某个页面。

框架会自动根据页面调整高度。页面文件在没有会话的情况下提供，所以请把数据放在 API 后面，而不是放在文件里。

`ui/notes.html`：

```html
<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8" />
    <title>Notes</title>
    <script src="/addon-ui/sovrel-addon.js"></script>
    <script src="notes.js" defer></script>
  </head>
  <body>
    <h2 id="hello">Notes</h2>
    <p id="note"></p>
  </body>
</html>
```

`ui/notes.js`：

```js
(async function () {
  const theme = await Sovrel.theme();
  document.documentElement.style.setProperty("--accent", theme.accent);

  const me = await Sovrel.me();
  document.getElementById("hello").textContent = `Notes for ${me.character_name ?? "you"}`;

  // Calls GET /api/v1/addons/<slug>/notes as the pilot.
  const r = await Sovrel.call("GET", "/notes");
  document.getElementById("note").textContent =
    r.status === 200 ? r.body.note ?? "No note yet." : r.body.error;
})();
```

## 限制

| 项目 | 限制 |
|---|---|
| 请求 | 5 秒；输入和输出各 1 MB |
| 任务 | 60 秒 |
| 内存 | 64 MB |
| 同时运行 | 每个 Sovrel 合计 4 个请求和任务 |
| 网络调用 | 10 秒和 5 MB，且不超过请求或任务剩余的时间；每分钟 600 次 |
| 调用 ESI | 当 ESI 每分钟 100 次错误额度只剩 50 次或更少时拒绝 |
| Discord | 每分钟 30 条 |
| 包 | 20 MB |

超出限制的调用会被停止：请求得到 502 或 504，任务得到一个错误。Sovrel 和其他插件继续运行。

ESI 的错误限制按服务器计算，所以插件失败的 ESI 调用也会计入 Sovrel 自己的额度。Sovrel 会检查插件收到的每个 ESI 响应中的错误头。
额度偏低时，对 `esi.evetech.net` 的 `fetch` 会返回一个错误，说明 ESI 调用暂停多久，Sovrel 把剩余额度留给自己使用。

TypeScript 插件自带 JavaScript 引擎，因此打包后约 4 MB，而 Rust 插件只有几十 KB；安装时 Sovrel 编译它大约需要一秒。
两种插件处理请求的速度一样快。

## 发布

1. 每次发布都提高 `addon.toml` 中的 `version`；更新必须比已安装的版本新。
2. 运行 `sovrel-addon pack --key <key>`。
3. 把 `.sovrel-addon` 文件放到有 https 地址的地方，例如 GitHub release。

管理员可以从文件或该地址安装它（在 系统管理 → 插件 上使用 **Read from address**）。安装前，他们会看到：

- 它请求的一切；
- 其签名密钥的指纹；
- 如果是更新，有哪些变化。

当更新借用新的 ESI 类别时，会再次征求飞行员的同意。

## 示例

- [`examples/addons/hello`](https://github.com/Thrainkrilleve/Sovrel/tree/main/examples/addons/hello)：在一个小插件中演示所有宿主调用。
- [`examples/addons/zkill-feed`](https://github.com/Thrainkrilleve/Sovrel/tree/main/examples/addons/zkill-feed)：把组织在
  zKillboard 上的击杀显示在页面和 Discord 中。
