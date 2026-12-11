<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- translating.md 的简体中文译文（草稿，尚未经母语者审校）。修改 translating.md 时请同步更新此页。 -->

# 翻译 Sovrel

感谢你帮助翻译 Sovrel。这个页面也会在 Weblate 中显示给译者。语言功能的内部实现见[设计说明](https://github.com/Thrainkrilleve/Sovrel/blob/main/docs/design/i18n.md)。

## 提交翻译

- 在 [Weblate](https://weblate.thrainkrill.space/engage/sovrel/) 中翻译。你的工作会立即保存，不需要 Git。
- 每个字符串的“Automatic suggestions”下会显示来自 DeepL 和 LibreTranslate 的机器建议。把它们当作粗略的草稿：
  读一遍、改好，再保存。它们经常把 EVE 的用语译错，LibreTranslate 有时还会换成正式的“Sie”/“vous”。
- 保持语气简短、友好、随和，和英文一致。德语用“du”，法语在读起来自然的地方用“tu”。
- `{{placeholders}}` 必须原样保留，包括花括号。你可以在句子中移动它们的位置。缺少时 Weblate 会提醒你。
- 复数形式：填写 Weblate 为你的语言显示的每一种形式。例如俄语有 one、few、many 和 other。
- 不要翻译：
    - 游戏中的名称：舰船、建筑（Fortizar、Keepstar）、星系和星域
    - 像 `2026-12-10 14:30` 这样的 EVE 时间，以及像 `1d 4h 30m` 这样的输入
    - `@here`、`@everyone`，以及像 `org.lead` 这样的权限代码
- 对于 EVE 术语（reinforced、hull timer、cyno、SRP），使用你的语言的玩家在游戏和语音里真正说的叫法。
  把它们加入术语表，让大家用同样的词。
- Discord 的按钮和菜单，使用 Discord 在你的语言中的官方用词。

你也可以在 GitHub 上用拉取请求提交翻译：见
[Adding a language](https://github.com/Thrainkrilleve/Sovrel/blob/main/docs/design/i18n.md#adding-a-language)。

## 审校

- 每种语言出现在 Sovrel 的语言菜单之前，都由母语者审校。
- 标记为“Needs editing”的字符串在有人修正之前不会显示给飞行员。
- 审校者可能会修改你的措辞，让术语在整个应用中保持一致。这很正常，并不是对你的评价。

## 英文原文的问题

- 如果某个英文字符串不清楚、有错，或无法译好，请在 Weblate 中给它留言，并选择“Source string issue”。
- 较大的问题请在 [GitHub 上提交 issue](https://github.com/Thrainkrilleve/Sovrel/issues)。

## 测试和发布

- Weblate 会以拉取请求的形式把翻译发送到 Sovrel 仓库。合并后，它们会随下一个 Sovrel 版本发布。
- 当菜单、登录界面和计时板翻译并审校完成后，新语言就会加入语言菜单。
- 想在实际界面中查看你的译文，可以在 [Sovrel Discord](https://discord.gg/SpJGhxCha2) 里请人展示一个测试安装。
