<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Translating Sovrel

Thanks for helping translate Sovrel. This page is also shown to translators in Weblate. How
languages work under the hood is in the [design note](https://github.com/Thrainkrilleve/Sovrel/blob/main/docs/design/i18n.md).

## Submitting translations

- Translate in [Weblate](https://weblate.thrainkrill.space/engage/sovrel/). Your work is saved
  straight away; you don't need Git.
- Each string shows machine suggestions from DeepL and LibreTranslate under "Automatic
  suggestions". Treat them as rough drafts: read one, fix it, then save. They often get EVE words
  wrong, and LibreTranslate sometimes switches to the formal "Sie"/"vous".
- Keep the tone short, friendly and informal, like the English. In German use "du", in French
  "tu" where it reads naturally.
- Keep `{{placeholders}}` exactly as they are, including the braces. You can move them within the
  sentence. Weblate warns you if one is missing.
- Plural forms: fill in every form Weblate shows for your language. Russian, for example, has
  one, few, many and other.
- Don't translate:
    - game names: ships, structures (Fortizar, Keepstar), systems and regions
    - EVE times like `2026-12-10 14:30` and inputs like `1d 4h 30m`
    - `@here`, `@everyone`, and permission codes like `org.lead`
- For EVE terms (reinforced, hull timer, cyno, SRP), use what players in your language actually
  say in game and on comms. Add them to the glossary so everyone uses the same words.
- For Discord buttons and menus, use Discord's own wording in your language.

You can also send translations as a pull request on GitHub: see
[Adding a language](https://github.com/Thrainkrilleve/Sovrel/blob/main/docs/design/i18n.md#adding-a-language).

## Review

- A native speaker reviews each language before it appears in Sovrel's language menu.
- Strings marked "Needs editing" aren't shown to pilots until someone fixes them.
- Reviewers may change your wording to keep terms consistent across the app. That's normal, not a
  judgement.

## Problems with the English text

- If an English string is unclear, wrong or impossible to translate well, leave a comment on it in
  Weblate and choose "Source string issue".
- For bigger problems, open an [issue on GitHub](https://github.com/Thrainkrilleve/Sovrel/issues).

## Testing and releases

- Weblate sends translations to the Sovrel repository as a pull request. They ship in the next
  Sovrel release once that pull request is merged.
- A new language joins the language menu once the menus, the sign-in screen and the timer board
  are translated and reviewed.
- To see your text in context, ask in the [Sovrel Discord](https://discord.gg/SpJGhxCha2) for a
  look at a test install.
