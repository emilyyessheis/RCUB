# Dragon-Userbot примеры: pyrogram/modules_help

Канонический class-less Dragon-модуль. Положить в
`modules_loaded/` (или `.iload` ответом на файл):

- `dragon_example.py` — `from pyrogram import Client, filters`,
  `utils.misc.modules_help/prefix`, `utils.scripts.import_library/
  format_exc`, `utils.db.db`. Команды: `.example_edit [text]`
  (edit + счётчик в db), `.example_send`
  (`client.get_me`/`send_message` + `message.reply`),
  `.example_reply` (ответом на сообщение — показывает цитируемый
  текст). Префикс — текущий префикс RCUB.

Модуль без класса попадает в man как `example` (framework
`dragon`), доки команд — из `modules_help`. Поверхность компата и
известные ограничения: `src/compats/dragon/README.md`.
