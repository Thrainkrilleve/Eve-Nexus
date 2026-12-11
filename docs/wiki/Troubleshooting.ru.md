<!-- Перевод Troubleshooting.md (черновик, ещё не проверен носителем языка). При изменении Troubleshooting.md обнови и эту страницу. -->

# Устранение неполадок

Найди свой симптом и следуй исправлению. Сообщения об ошибках приведены ровно так, как их показывает Sovrel или CCP,
поэтому их можно искать на этой странице (Ctrl+F). Всё ещё не получается? См. [Помощь](Getting-Help.md).

**Сначала, всегда:** посмотри лог сервера (`docker compose logs --since 15m sovrel`) на строки
`WARN`/`ERROR` и, если можешь войти, открой **Администрирование → Состояние системы**.

- [Сервер не запускается](#server-wont-start)
- [Проблемы со входом](#sign-in-problems)
- [Вошёл, но…](#signed-in-but)
- [Названия и данные](#names-and-data)
- [Предупреждения Состояния системы](#system-health-warnings)

---

## Сервер не запускается

`docker compose ps` показывает, что `sovrel` перезапускается, а последняя строка
`docker compose logs sovrel` начинается с `Error:`.

### `required variable POSTGRES_PASSWORD is missing a value: Set POSTGRES_PASSWORD in .env …`
Compose остановился, ничего не запустив: настройка, нужная любой установке, пуста или написана с ошибкой
в `.env`. Сообщение называет её. Запускай `docker compose` из папки, где лежат `.env` и
`docker-compose.yml`. То же относится к `POSTGRES_APP_PASSWORD`, `VAULT_MASTER_KEYS`,
`EVE_CLIENT_ID`, `EVE_CLIENT_SECRET` и `PUBLIC_URL`.

### `VAULT_MASTER_KEYS is missing or malformed`
Значение должно быть `<version>:<64 hex characters>`, например `1:3fa9…` (всего 66 символов для
одного ключа). Частые причины: нет `1:`, скопировался пробел или кавычка, ключ слишком короткий или один и тот же
номер версии использован дважды. Сгенерируй новый ключ ([Установка, шаг 3](Installation.md#3-fill-in-the-settings)),
если только у пилотов ещё нет сохранённых токенов: в этом случае восстанови исходный ключ из резервной копии.

### `error communicating with database` / `Connection refused` / `password authentication failed`
- Работает ли PostgreSQL и здоров ли он? `docker compose ps postgres`, затем
  `docker compose logs postgres`.
- `POSTGRES_PASSWORD` и `POSTGRES_APP_PASSWORD` должны состоять только из букв и цифр: Compose вставляет
  их в URL подключения.
- Менял пароль в `.env` после первого запуска? PostgreSQL хранит пароли, с которыми был
  создан; значения из `.env` действуют только на новом томе базы данных. Верни старые
  пароли или смени их и в базе тоже
  (`docker compose exec postgres psql -U sovrel_owner -d sovrel -c "ALTER ROLE sovrel_app PASSWORD '…'"`).

### `migration … was previously applied but has been modified`
Миграция в образе отличается от уже применённой копии. Подписанные релизные образы
никогда не меняют применённую миграцию, так что это значит, что образ не релизный (проверь
`SOVREL_IMAGE`) или база была мигрирована изменённой сборкой. Вернись к подписанному образу
релиза, который у тебя работал до этого. Никогда не «чини» это правкой таблицы `_sqlx_migrations`.

### `Bind for 127.0.0.1:8080 failed: port is already allocated`
Порт 8080 на этой машине занят чем-то другим, часто второй копией Sovrel. Останови её или задай
в `.env` свободный порт в `SOVREL_PORT` (и направь туда свой прокси). С Caddy порты 80 и
443 тоже должны быть свободны.

### `jsonwebtoken has no crypto backend`
Образ собран с изменёнными зависимостями. Используй подписанный релизный образ.

### Сайт показывает только «Sovrel Core API is running. Build web/dist…»
Образ собран без веб-интерфейса, а релизные образы такими никогда не бывают. Используй
подписанный релизный образ (проверь `SOVREL_IMAGE`).

---

## Проблемы со входом

### Страница CCP говорит, что redirect/callback неверный
Callback, зарегистрированный на developers.eveonline.com, должен **в точности** совпадать с `PUBLIC_URL` + `/sso/callback`:
тот же `http`/`https`, тот же хост, тот же порт, без слеша в конце. Состояние системы показывает
callback, который использует Sovrel.

### `EVE SSO rejected the sign-in`
CCP отклонил код входа. Обычно это неверный `EVE_CLIENT_ID` или `EVE_CLIENT_SECRET`, либо
секрет перегенерировали на сайте CCP, не обновив `.env`. Скопируй оба заново, выполни
`docker compose up -d` и попробуй снова.

### `Client credentials should only be provided once`
Исправлено в текущих версиях. [Обновись](Operations.md#upgrading).

### `EVE SSO token was issued to a different application`
`EVE_CLIENT_ID` не совпадает с приложением, которое выдало вход. Проверь, нет ли второго приложения EVE
с похожим названием.

### `Sign-in session expired; please try again`
Браузер вернулся от CCP без короткоживущей cookie входа или с cookie, которую Sovrel больше не
может прочитать. Причины, от самых частых:
- Ты начал на `http://127.0.0.1:8080`, а `PUBLIC_URL` — `http://localhost:8080` (или
  наоборот), и CCP вернул тебя на другой сайт. Всегда используй ровно адрес из `PUBLIC_URL`.
- Между нажатием кнопки входа и возвращением от CCP прошло больше 10 минут.
- Посреди входа изменился `VAULT_MASTER_KEYS` или Sovrel перезапустился с другим ключом.
- Браузер блокирует cookie для этого сайта.

### `Sign-in session invalid; please try again`
Cookie входа удалось прочитать, но она повреждена. Редко. Очисти cookie сайта и попробуй снова.

### `SSO state mismatch (CSRF check failed)`
В разных вкладках начато два входа, или ссылка использована повторно. Закрой лишние вкладки и начни
снова со страницы Sovrel.

### Страница показывает `?sso_error=cancelled`
Пилот нажал «отмена» на странице CCP, или у входа CCP возникла проблема. Попробуй снова. Если повторяется,
проверь <https://status.eveonline.com>.

### `Could not reach EVE SSO`
Сервер не может достучаться до `login.eveonline.com`. Проверь исходящий HTTPS, DNS и правила файрвола
([Требования → Сеть](Requirements.md#network)).

### `Character is already linked to another account`
Этот персонаж принадлежит другому аккаунту Sovrel. Так задумано: одного персонажа нельзя
присвоить дважды. Ошибка появляется только при *привязке* (кнопка **+ Link Alt Character**); обычный
**вход** этим персонажем вместо этого переключает на его собственный аккаунт. Пилоту нужно войти
исходным аккаунтом этого персонажа и привязывать оттуда. Если владелец действительно сменился (персонажа
продали), админ должен перенести или удалить его в базе данных.

### `You were signed out during alt linking; please sign in and try again`
Сессия завершилась во время привязки твинка (выход в другой вкладке или истёк срок). Войди
основным персонажем, затем привяжи твинка снова.

### `Sign-in from this address only accepts publicData`
Кто-то открыл старую ссылку входа, которая напрямую запрашивает почту, кошелёк, имущество или контракты.
Входи кнопкой на главной странице Sovrel (или **Link Alt Character**): она показывает, чем
делишься, и сначала записывает согласие пилота.

### Страница входа EVE говорит, что скоуп неверный
Приложение EVE не разрешает скоуп, который запрашивает Sovrel. Открой **Администрирование → Организация → What
Sovrel asks pilots for**, выбери **Show the … scopes your EVE application must allow** и добавь их все в приложение на
developers.eveonline.com (или сними галочки с ненужных категорий).

### `What Sovrel asks for has changed; please review it again and continue`
`CONSENT_POLICY_VERSION` изменился, пока был открыт экран раскрытия информации. Закрой его и войди снова.

---

## Вошёл, но…

### Сразу после входа меня отправляет обратно на страницу входа
Cookie сессии не сохраняется:
- `PUBLIC_URL` начинается с `https://`, а ты открываешь сайт по обычному `http://`. Защищённые cookie
  по HTTP отбрасываются. Открывай через HTTPS или исправь `PUBLIC_URL` для локального тестирования.
- Прокси вырезает заголовок `Set-Cookie` или отдаёт другое имя хоста, чем `PUBLIC_URL`.

### `Cross-origin request rejected` при выходе или выдаче согласия
Адрес в браузере не совпадает с `PUBLIC_URL` (другая схема, хост или порт). Частые случаи:
dev-сервер на порту 5173 или обращение к серверу по IP. Используй адрес из `PUBLIC_URL`, а для
dev-сервера Vite задай `PUBLIC_URL=http://localhost:5173`.

### `The consent policy has changed; please review the current version and try again`
Админ повысил `CONSENT_POLICY_VERSION`, пока был открыт экран согласия. Перезагрузи страницу и
дай согласие снова.

### Я не вижу меню администрирования
Аккаунт не суперадмин и не имеет разрешений админа. См.
[Установка, шаг 5](Installation.md#5-sign-in-and-make-yourself-superadmin).

### `Missing required permission`
Странице или API нужно разрешение, которого у аккаунта нет. Для обычных пилотов это ожидаемо.

---

## Названия и данные

### Предметы, системы или регионы показываются числами (`#30000142`)
Статические данные CCP не импортированы. Состояние системы показывает «not imported yet». Проверь лог:
- `SDE import committed` значит, что всё получилось; перезагрузи страницу.
- `SDE sync failed; will retry at the next interval` значит, что сервер не может достучаться до `sde.evetech.net`
  или база отклонила импорт. Текст ошибки говорит, что именно. Повтор каждые 6 часов или при
  следующем перезапуске.

### Корпорация или альянс показываются числом или как «syncing…»
- **Число:** ESI был недоступен при загрузке страницы. Повтор при следующей загрузке страницы.
- **«syncing…»:** запрос корпорации при входе не удался, а обработчик повторов ещё не запущен
  ([известное ограничение](Operations.md#background-behaviour)). Повторный вход этим персонажем это исправляет.

### У структур игроков (цитадели, Fortizar…) нет названий
Для названий структур нужен `esi-universe.read_structures.v1` у этого персонажа, и персонажу
должно быть разрешено стыковаться. Войди этим персонажем снова и выдай скоуп, когда страница
попросит. Структура, к которой персонаж не может пристыковаться, показывается как название солнечной системы плюс
«structure». Станции NPC получают названия из ESI без этого разрешения.

### `ESI /universe/names failed; showing raw IDs` в логе
ESI на мгновение лёг или упёрся в лимит запросов. Страницы откатываются к ID и повторяют позже. Если это
не проходит, проверь <https://status.eveonline.com> и исходящий доступ к `esi.evetech.net`.

---

## Предупреждения Состояния системы

### "PUBLIC_URL uses HTTPS but no trusted proxy reported X-Forwarded-Proto: https…"
Sovrel не может подтвердить, что соединение идёт по HTTPS. Либо прокси не отправляет `X-Forwarded-Proto`
(добавь `proxy_set_header X-Forwarded-Proto $scheme;` в nginx), либо IP прокси нет в
`TRUSTED_PROXIES`. Сравни «Connecting peer» на странице Состояния системы с `TRUSTED_PROXIES`.
Compose доверяет только своему Caddy и `cloudflared`; собственный прокси добавляется в
`TRUSTED_PROXIES_EXTRA` ([Установка, вариант C](Installation.md#option-c-a-reverse-proxy-you-already-run)).

### "Cloudflare traffic detected (CF-Ray present) while TRUST_CLOUDFLARE_IPS=false…"
Трафик идёт через Cloudflare, но Sovrel записывает IP Cloudflare вместо IP пилота. Задай
`TRUST_CLOUDFLARE_IPS=true` в `.env` и выполни `docker compose up -d`.

### "X-Forwarded-For was sent by an untrusted peer and ignored…"
Что-то перед Sovrel отправляет заголовки пересылки, но его адреса нет в `TRUSTED_PROXIES`.
Если это твой прокси, добавь его IP (показан как «Connecting peer»), как в
[Установка, вариант C](Installation.md#option-c-a-reverse-proxy-you-already-run). Если прокси у тебя нет, кто-то
пытается подделать свой IP, и Sovrel правильно это проигнорировал.

### "EVE_CLIENT_ID is not set; EVE SSO login will fail."
Добавь `EVE_CLIENT_ID` в `.env` и выполни `docker compose up -d`.

### "The EVE static data (SDE) has not been imported yet…"
См. [Предметы, системы или регионы показываются числами](#items-systems-or-regions-show-as-numbers-30000142).
