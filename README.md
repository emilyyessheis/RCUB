# RCUB

MCUB-fork (ветка `testing`, 2.4.8) переписанный с нуля на Rust.
Дизайн, имена команд, формат `config.json` и тексты — как в оригинале.
Автор: @buthot
Версия: 2.4.17

## Запуск

```bash
tar -xzf RCUB-arm64.tar.gz -C ~/rcub && cd ~/rcub
cp config.example.json config.json   # заполнить api_id, api_hash, phone
./run.sh
```

Первый запуск: код из Telegram, при включённой 2FA — пароль.
Сессия: `rcub.session` рядом с бинарём. Базовый префикс команд — точка
(`.ping`, `.man`, `.cfg`); импорт конфига MCUB префикс не меняет,
меняется только явно командой `.setprefix`.

## Что внутри

- Ядро на grammers (MTProto): вход по телефону + 2FA, стрим апдейтов,
  owner-команды при `outgoing` ИЛИ `sender = owner`, via_bot отсекается.
- Реестр всех 80 регистраций команд оригинала (`--commands`), doc_en/doc_ru
  как в исходниках.
- Рабочие обработчики: ping (точный дизайн оригинала), man/help, info/mcub,
  t, py/js/rb, id, setprefix, addalias/delalias/aliases, setlang,
  installation/support/source, addrepo/delrepo, cfg/fcfg, dlm, um/unlm,
  reload, logs, freezing, restart/stop/update, backup, clearcache/
  clearmodules, security/rules, api_protection, lockdown, manhide/manunhide.
- Зеркало всех 182 файлов оригинала в `src/mirror/` (классы и функции
  каждого файла), карта паритета по файлам — `PARITY.md`,
  разбор дизайна — `design-core.md`, `design-modules.md`.

## Что ещё внутри

- Python-модули MCUB/Hikka/Heroku (sidecar-шим, `modules_loaded/`):
  команды с полным объектом сообщения, watcher, события
  edited/deleted/service/raw/read/typing/join-request, inline-формы и
  rich, callback-кнопки, client actions через Rust, pip-зависимости.
- Inline-бот (Bot API): формы системных команд и модулей, guest-запросы.
- Guest/bot команды модулей всех фреймворков (MCUB/Hikka/Heroku/
  Ataraxia/Elys/Pixelazer/Hotaru): примеры и семантика —
  `examples/guest-bot/README.md`.
- Web-панель и setup-wizard первого запуска, proxy из конфига.
- Языковые пакеты оригинала: `core/langpacks/*.yaml` (+ `icons/`),
  `setlang`/`reloadlang` обновляют и строки модулей.

## Честный статус паритета

Не 100% паритет: часть дизайна системных команд (setlang/logs/backup
формы), raw TL шире известных конструкторов, album-событие, импорт
Telethon-сессии и ряд мелочей — остаток в `PARITY.md` и
`DESIGN-COMPARE.md`. Сборка проверена `cargo test` (157 тестов), живой тест
на устройстве нужен отдельно.

## Ataraxia и Hotaru модули
- Ataraxia-модули (from ataraxia import loader, utils; Screen)
  грузятся как обычные .py в modules_loaded или через .iload.
- Hotaru — компат внутри loader, не модуль: установка .im ответом
  на .hmod/.hkernel/.hbk или .im <url>, команды .ld/.hmods/.hdash/
  .hkernel/.hbackup. HotaruMCUB.py в modules_loaded не создаётся и
  не грузится, старый файл удаляется при старте.
- Все установленные модули всех компатов (MCUB/Hikka/Heroku/
  Ataraxia/Elys/Hotaru .hmod) видны как user-модули в .man и .cfg.
- Формы переживают .restart (.rcub_forms.json).

## TETKO модули
- TETKO-модули (tetko-compat 0.9.1, `from core.tetko import Module,
  command`) грузятся как обычные .py через .im: команды с args и
  алиасами, watcher, callback, loop, rate_limit, cfg через .cfg,
  db_*, inline make_button/form/edit. Компат — `src/compats/tetko/`,
  пример — `examples/tetko/tetko_example.py`, дизайн TETKO не
  копируется, man/cfg остаются в дизайне RCUB.
