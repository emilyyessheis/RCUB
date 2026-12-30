# Guest / bot команды: все фреймворки, семантика guest

Примеры рядом: `mcub_`, `hikka_`, `heroku_`, `ataraxia_`, `elys_`,
`pixelazer_`, `hotaru_guest_bot.py`. Положить в `modules_loaded/`
(или `.iload` ответом на файл) — каждый даёт три команды трёх каналов.

## Три канала, три реестра

| Канал | Триггер | Реестр оригинала | Кто может |
|---|---|---|---|
| owner (`command`) | `.ping args` (префикс) | `command_handlers` | владелец; admin/sudo — через копию + `is_allow("userbot:<cmd>")` |
| guest (`guest_command`) | `@bot ping args` в любом чате, где бота нет | `guest_handler` | `is_allow("guest:<cmd>")`: owner/sudo/admin или явный грант tsec/группы; `--block` сильнее гранта |
| bot (`bot_command`) | `/start args` в чате с inline-ботом | `bot_command_handlers` | все (оригинал `process_bot_command` без `is_allow`); решает хендлер и его security-флаги, плюс чёрный список чатов |

Каналы изолированы: guest/bot-only хендлер не запускается префиксом
владельца (`.mcubhello` ничего не даст), owner-команда не запускается
через `@bot mcubping` или `/mcubping`. Одно имя может жить во всех
трёх каналах с разными хендлерами.

Регистрация одинакова везде: MCUB — `@guest_command`/`@bot_command`
из `core.lib.loader.module_base` (или `kernel.register.guest_command`);
Hikka/Heroku/Elys/Pixelazer/Ataraxia/Hotaru — `@loader.guest_command` /
`@loader.bot_command` (расширение RCUB: в апстримах Hikka/Heroku/Elys/
Pixelazer guest-режима нет, inline там — `inline_handler`). Hotaru
`.hmod`: имена в манифесте `guest_commands`/`bot_commands`, хендлеры —
`@hotaru_sdk.guest_command(...)` на Cog или функции
`guest_command_<имя>`/`bot_command_<имя>`. Алиасы: `alias="hi"` или
`alias=["hi"]`, свой реестр алиасов на канал.

## Семантика guest

- Бот должен быть включён в guest mode в @BotFather; запрос приходит
  как Bot API `guest_message` с `guest_query_id`, отвечать можно
  ровно один раз (`answerGuestQuery`), дальше — правки по
  `inline_message_id`.
- Из текста вырезается только упоминание самого бота `@username`
  (где бы оно ни стояло); упоминания внутри аргументов и пробелы/
  переносы в аргументах сохраняются как есть.
- Первое слово после упоминания — имя команды: регистронезависимо,
  префикс владельца можно писать (`@bot .man` = `@bot man`), алиасы
  разрешаются. Остаток — `args` дословно.
- Хендлер видит `event.text == "<cmd> <args>"`, `event.guest_command`
  (вызванное имя, алиас как написан), `event.guest_args`,
  `event.guest_argv`, `event.channel == "guest"`, `event.is_guest`,
  `event.outgoing == False`, отправитель — вызвавший пользователь.
- `event.reply(...)`/`event.edit(...)` — это и есть guest-ответ
  (оригинал: `reply()` = `setBotGuestChatResult`); кнопки едут с
  ответом и дальше работают правками inline-сообщения. Форма
  (`inline_form`) отвечает своим текстом и клавиатурой.
- Нет такой команды или нет доступа — тишина: guest-запрос просто
  не отвечается (как в оригинале), а не «🚫 Нет доступа» в чужой чат.
  Базовых guest-команд нет: даже системные `man`/`t` требуют
  owner/sudo/admin или гранта `guest:man`/`guest:t` (t — шелл!).
  Грант: `.tsec <id> guest:<cmd> [--chat|--pm] [--block] [--temp h1]`,
  грант на основное имя не покрывает алиас (`guest:hi` отдельно).
- Follow-up: ответ (reply) на guest-ответ или на сам триггер
  пере-запускает ту же команду, весь текст ответа становится args,
  права проверяются заново (TTL карты — час).
- Inline-вариант: `@bot man args` как inline-запрос (не guest mode)
  даёт статью `executive: man args` с кнопкой «Выполнить»; кнопка
  только для владельца, права перепроверяются, владелец постит
  `@bot man args` в чат — дальше обычный guest-поток.
- Системные guest-команды: `man` (rich-список/детали, пагинация) и
  `t` (терминал со слотами, стриминг правками guest-сообщения);
  вызываются также `.iman`/`.iterm` у владельца.

## Семантика bot

- `/cmd@bot args`: суффикс чужого бота отбрасывается, имя
  регистронезависимо; хендлер видит `event.text == "/<cmd> <args>"`,
  `event.bot_command`, `event.channel == "bot"`.
- Системные `/start` `/profile` `/ping` `/init` (только владелец,
  личка) `/delete_mcub_bot` (группа + admin/sudo/owner) занимают свои
  имена; модульная команда с тем же именем не перебьёт системную.
- Ответы хендлера уходят сообщениями бота в тот же чат, формы —
  обычными inline-формами.

## Requires: pip-зависимости, фреймворки — не в pip

В каждом примере первая строка — `# requires: <фреймворк>`. Это
специально: `pixelazer`, `hikka`, `heroku`, `elys`, `ataraxia`,
`hotaru` (и `mcub`, `*tl`-форки) — не pip-пакеты, их даёт
compat-слой RCUB. Такие имена из заголовка фильтруются и в pip
не уходят — чужой модуль с `# requires: pixelazer` не потянет
одноимённый пакет с PyPI и не отравит кэш неудач.

Настоящие зависимости пишутся тем же заголовком и ставятся до
загрузки модуля:

```python
# requires: speedtest-cli aiohttp>=3
# requires: requests, pillow  # запятые и комментарий в конце ок
# scope: pip yt-dlp
```

Работают также классовый `dependencies = ["speedtest-cli"]`,
`name >= 1.0`, `name>=1.0, <2`, extras `requests[security,socks]`,
несколько строк заголовка, заголовок после длинного баннера.
Флаги pip и URL (`--index-url …`, `git+https://…`) в заголовке
игнорируются с записью в лог, а не передаются в pip.

Если заголовка нет, а импорт падает, RCUB доустанавливает пакет
по имени импорта (до 4 штук на модуль) с картой расхождений:
`import speedtest` → `speedtest-cli`, `PIL` → `Pillow`,
`cv2` → `opencv-python`, `yaml` → `PyYAML` и т.д.

Установка пробует стратегии по очереди: вне venv сначала
`--break-system-packages` (нужен на externally-managed Python —
Alpine/NoWeight, Debian), потом обычную, потом `--user`, а если
модуля `pip` нет — бинарники `pip3`/`pip`. Один битый пакет в
батче не блокирует остальные: после неудачи батча пакеты
ставятся по одному. Неудача кэшируется на час в
`.rcub_deps.json` рядом с БД (сброс — удалить файл), повторная
загрузка модулей пробует снова, рестарт не нужен.
`RCUB_NO_PIP=1` полностью отключает установки.
