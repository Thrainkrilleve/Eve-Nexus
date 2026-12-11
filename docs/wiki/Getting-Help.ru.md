<!-- Перевод Getting-Help.md (черновик, ещё не проверен носителем языка). При изменении Getting-Help.md обнови и эту страницу. -->

# Помощь

## Прежде чем спрашивать

1. Поищи точный текст ошибки в [Устранении неполадок](Troubleshooting.md).
2. Поищи на форуме помощи в Discord и в [issues на GitHub](https://github.com/Thrainkrilleve/Sovrel/issues?q=is%3Aissue). Возможно, кто-то уже решил эту проблему.
3. Проверь <https://status.eveonline.com>. Если SSO или ESI у CCP лежат, Sovrel тут ничего не исправит.

## Спросить в Discord

Пиши на форуме **#sovrel-help**, **одна тема на одну проблему**, по этому шаблону:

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

Выбери подходящий тег (см. [теги форума](#discord-help-section-setup)). Когда проблема решится, ответь,
что помогло, и добавь тег **solved**, чтобы следующий человек нашёл ответ.

## Открыть issue на GitHub

Об ошибке или с предложением новой функции открой issue на
[GitHub](https://github.com/Thrainkrilleve/Sovrel/issues/new/choose). Заполни те же данные, что и в
шаблоне для Discord выше. Issues публичны, так что список «Никогда не публикуй» ниже действует и здесь.

Нашёл уязвимость? Не открывай issue. Сообщи о ней приватно, как описано в
[политике безопасности](https://github.com/Thrainkrilleve/Sovrel/security/policy).

## Никогда не публикуй

Это **секреты**. Любой, у кого они есть, может выдать себя за приложение твоего альянса или читать
данные пилотов:

- Файл `.env` или любую строку из него
- `VAULT_MASTER_KEYS`
- `EVE_CLIENT_SECRET`
- `POSTGRES_PASSWORD` и `POSTGRES_APP_PASSWORD`
- `CLOUDFLARE_TUNNEL_TOKEN`, API-токен Cloudflare и секреты `DISCORD_*`
- Cookie (`sovrel_session`) или что-либо, скопированное из инструментов разработчика в браузере
- Дампы базы данных или строки `esi_tokens`

**Client ID** и **публичный URL** публиковать можно.

Случайно вставил секрет? Удали сообщение, затем смени секрет: сгенерируй новый Secret Key EVE
на developers.eveonline.com, смени пароль базы данных или смени ключ хранилища
([Эксплуатация](Operations.md#rotating-the-vault-key)).

## Как безопасно делиться логами

Sovrel никогда не пишет в лог секреты или токены. Но он пишет **ID персонажей** и **IP-адреса**.
Для публичного канала замени IP на `x.x.x.x`.

```bash
docker compose logs --no-color --since 15m sovrel | sed -E 's/[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+/x.x.x.x/g' > sovrel-log.txt
```

В Windows (PowerShell):

```powershell
docker compose logs --no-color --since 15m sovrel | ForEach-Object { $_ -replace '\d+\.\d+\.\d+\.\d+','x.x.x.x' } | Set-Content sovrel-log.txt
```

Для подробностей сначала включи отладочные логи ([Эксплуатация → Логи](Operations.md#logs)), воспроизведи
проблему, затем собери лог.

## Это ошибка в Sovrel?

| Скорее всего, дело в **настройке**, если… | Скорее всего, это **ошибка**, если… |
|---|---|
| На этой установке это никогда не работало | Работало, а после обновления без изменений настроек сломалось |
| Состояние системы показывает предупреждение | В логе `ERROR` с сообщением от базы данных или crash/panic |
| Ошибка есть в Устранении неполадок | Те же шаги не работают на чистой тестовой установке |

Сообщай об ошибках с тегом **bug-report** или через issue в репозитории Sovrel на GitHub, по тому же
шаблону. Сообщение о crash или panic — самое полезное, что можно приложить.

## Чего ждать от ответа

Помогают добровольцы. Понятный пост с заполненным шаблоном получает ответ первым. Если дело срочное
(«никто в альянсе не может войти»), напиши это в заголовке и поставь тег **urgent**.

---

## Настройка раздела помощи в Discord

Для админов сервера, которые настраивают раздел помощи. Предлагаемая структура:

**Категория: SOVREL SUPPORT**

| Канал | Тип | Кто может писать | Назначение |
|---|---|---|---|
| `#sovrel-announcements` | Объявления | IT-лиды | Релизы, плановые простои, несовместимые изменения |
| `#sovrel-wiki` | Текстовый, только чтение | IT-лиды | Закреплённые ссылки на страницы этой вики |
| `#sovrel-help` | **Форум** | Все | Одна тема на проблему, по шаблону выше |
| `#sovrel-it` | Текстовый, приватный | IT-команда | Координация и всё, что связано с секретами |

**Теги форума для `#sovrel-help`** (Настройки форума → Теги; сделай тег обязательным для новых тем):

`install` · `sign-in` · `names-data` · `proxy-network` · `upgrade` · `bug-report` · `question` · `urgent` · `solved`

**Настройки форума:**
- *Правила публикации:* вставь шаблон и список «Никогда не публикуй».
- *Вид по умолчанию:* список; *сортировка:* по последней активности.
- *Автоархивация:* после 1 недели без активности.

**Закреплено в `#sovrel-wiki`:** ссылки на [Главную](Home.md), [Установку](Installation.md),
[Устранение неполадок](Troubleshooting.md) и эту страницу. Когда вики будет опубликована (GitHub Wiki или
сайт Sovrel), закрепи опубликованные адреса вместо файлов репозитория.

**Роли:** поручи `@Sovrel IT` ежедневно разбирать `#sovrel-help`, ставить `solved` и превращать
повторяющиеся вопросы в новые записи в Устранении неполадок.
