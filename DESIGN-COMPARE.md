# RCUB vs MCUB-fork — сравнение дизайна после правок

Дата: 2026-12-29, обновлено после финальной интеграции (тот же день, вечер).
Эталон: `original/` (MCUB-fork testing 2.4.8).
RCUB: текущий `src/` (`main.rs` 9884, `system.rs` 7189, `inline.rs` 7676,
`pymodules.rs` 11345, `web.rs` 4798, `registry.rs` 82 строк; всего 40 974)
+ `core/langpacks/*.yaml` и `core/langpacks/icons/material.yaml` из
оригинала в релизе. `cargo test`: 91 passed, 0 failed.
Метод: прочитаны все 20 отчётов `audit20/*.md` (10 модульных + 10 telethon)
и текущий `src`; строки ниже, помеченные «было ⚪», перепроверены grep'ом
по собранному пути `main.rs`. Живой аккаунт/устройство не тестировались —
выводы по коду и unit-тестам, не по устройству.

Обозначения: ✅ совпадает · 🟡 minor (текст/эмодзи/локаль) · 🟠 major
(другой UX/семантика) · 🔴 critical (нет/небезопасно/ломает модули) ·
⚪ есть в библиотеке (`inline.rs`/`web.rs`/`system.rs` form-data), но не
подключено в собранный путь (`main.rs`) — пользователь этого не видит.

## Итог одной фразой

После финальной интеграции собранный путь `main.rs` реально использует
form/rich/web-слои, которые раньше были ⚪: формы man/api_protection/clear/
cfg/sec/installation (`*_form_cmd` в main), rich send/edit через
`build_rich` + `mtproto_edit_rich_message`, web setup-wizard до auth,
`SenderPool::with_configuration` с proxy `connection_params`, terminal-
стриминг per-(chat,slot), `.py` в sidecar с локалами (`eval_py`).
Команды Python-модулей получают полный `message_json`
(`dispatch_full_extra`: owner, pipeline, admin/sudo-copy), события модулей
подключены из апдейтов: edited → `messageedited`, deleted →
`messagedeleted` (+raw-блок), service → `chataction` через watcher
(один раз, без дубля), raw TL → `raw` с Telethon-именем типа и
типизированными полями, read/typing/status → `messageread`/`userupdate`,
join-request → `joinrequest`. `setlang`/`reloadlang` (owner, pipeline,
admin/sudo-copy, /init-колбэк) дёргают `py.set_language`: langpack YAML
перечитывается из `core/langpacks` релиза, строки модулей и
`on_language_change` обновляются. Остаток — в конце файла; паритет по
живому аккаунту по-прежнему не заявлен.

## Сквозные расхождения (корень большинства строк ниже)

| Область | Оригинал MCUB | RCUB сейчас | Severity |
|---|---|---|---|
| Реестр команд | 80 регистраций, doc_ru/en/uk | 79 в `registry.rs` (`mitrich` убран — верно, в оригинале закомментирован), doc_ru/en дословно, **doc_uk нет как поля**; лишние имена в диспетчере: `sh, terminal, loader, modules, modinfo, log_bot, updates, checkupdate, langs, languages`; `mitrich` достижим owner-префиксом через `SYSTEM_COMMANDS` | 🟡 |
| Языки | langpack YAML ru/en/uk/linux/rofl + custom + icons, fallback, `Strings` модулей | `core/langpacks/*.yaml` + `icons/material.yaml` из оригинала лежат в релизе, sidecar читает их (`RCUB_LANGPACKS_DIR`), `setlang`/`reloadlang` → `py.set_language` (reload YAML, `Strings`, `on_language_change`); системные тексты Rust по-прежнему в основном ru/en (`tr2`, uk/linux/rofl → en, uk-строки в ping); омоглифы оригинала в doc_ru сохранены, в текстах — нет | 🟡 |
| Premium emoji | `<tg-emoji emoji-id>` везде, downgrade без Premium, href `tg://emoji` в части мест | tg-emoji добавлены во многие финалы (info/ping/man/loader/evaluator/tr), но не везде (restart/stop, terminal, logs, switch_inline, security-дампы — plain); проверки Premium нет: info/mcub wordmark всегда premium-форма, downgrade нет | 🟠 |
| Формы/кнопки системных команд | inline-формы бота: cfg, sec, security, setlang, installation, logs, api_protection, clear*, man rich, backup/restore, update sig | Формы подключены в main: man rich, api_protection, clear* confirm, cfg, sec, installation (`*_form_cmd` + callback-роутинг); setlang/logs/backup/restore/update — по-прежнему текстовые экраны | 🟠 |
| Rich | rich_form/edit_rich/PageBlock, rich-нотификации, rich man/config/security/terminal/evaluator | Собранный путь: `build_rich` + MTProto rich send/edit (`mtproto_edit_rich_message`), `inline_form`/`rich_form` выводы модулей рендерятся формами (`send_form`), man rich; rich-нотификаций и полного rich у config/security/terminal/evaluator нет | 🟠 |
| Прогресс-edit'ы | loading-фаза → финал (info, ping, tr, loader, backup, update, terminal-стриминг) | info/ping/iload/reload/freezing — да; tr/backup/update/terminal — нет (один синхронный вызов, `handle_system` блокирует async-обработчик, `spawn_blocking` нет) | 🟠 |
| Reply-контекст | reply/quote резолвится везде (tr, sec, id, addsudo, iload, restore, setprefix) | Только iload (и частично unlm); `handle_system` сообщение не получает: tr reply ⚪, sec/id/rules/addsudo reply нет, restore reply нет | 🔴 |
| Хранилище | SQLite db (security, man hidden, module configs, api stats) | `config.json` + `.rcub_api_protection.json` + `.rcub_db.json` + `.rcub_ping_stats.json`; миграции из MCUB db нет | 🟠 |
| Дедуп/edited | dedup 300 c, MessageEdited в диспетчер, watcher параллельно | ✅ реализовано: `dedup_mark` 300 c/2048, edited диспатчится, watcher на каждое сообщение incl. команды и via_bot; via_bot в команды не попадает | ✅ |
| Guest/admin/sudo | is_allow + tsec в диспетчере, guest через `updateBotGuestChatQuery` | P0 закрыта: чужой `.t` shell не получает; admin/sudo — через owner-copy + `is_allow`+chat gate; guest-query: man всем, `t`/модули только privileged или явный tsec-grant; но guest man — plain `man_text`, не rich_reply с downgrade | 🟠 |
| Pipeline | операторы `\| && \|\| & \|>`, pipe_input, сырые ответы, алиасы в сегментах | `piped` проверяется, операторы частично (`&&`/`\|\|` по пустоте вывода), алиасы с `$args`/цепочками ✅; pipe_input в сегменты не пробрасывается, builtin main в сегментах не диспатчатся, `&`/`\|>` как обычные | 🟠 |

## По модулям и командам

### MCUB_info + api_protection (audit modules-01)

| Команда | Оригинал | RCUB | Severity |
|---|---|---|---|
| `info` | premium-🏓 start-edit → ping → 3 blockquote, wordmark по Premium/USER_EMOJI, branch/commit, 7 конфигов, custom_text, rich-режим, баннер, error-тексты | Start-edit и 3 blockquote с premium-id повторены (`main.rs:437`), wordmark/branch/distro/platform/CPU/RAM есть; нет: проверки Premium (всегда premium), 7 конфигов, custom_text, rich, баннера, update-статуса (хардкод «No update needed»), алиасы `mcub/mcubinfo` убраны из info (mcub/mcubinfo — отдельные карточки settings) | 🟠 |
| `api_protection` без арг. | форма Are you sure? Yes success/No danger → выбор режима primary×4, удаление команды | Текст формы + подсказка `api_protection yes/no/<mode>`; form-data ⚪ (`system.rs:5821,5832,5867`) не подключены, кнопок/удаления нет | 🟠 |
| `api_protection on/off/<param> <value>` | 20 ключей, типизация, валидация join/limit | 20 ключей и типизация в основном есть, тексты ближе к langpack; битые ключи оригинала не повторены (осознанно) | 🟡 |
| `api_reset` / `api_suspend` / `lockdown` | точные строки, suspend isdigit, lockdown toggle; перехватчик `client._call`, окна/лимиты/уведомления в лог-чат с CSV | Команды и состояние есть, `api_record_request` реализован, но вызывается только из resolve username — MTProto-запросы main/модулей не перехватываются, уведомлений/аналитики нет; статистика честно пустая | 🔴 |

### command (bot) + config (audit modules-02)

| Команда | Оригинал | RCUB | Severity |
|---|---|---|---|
| `/start` | видео + HTML + 3 URL-кнопки | ✅ почти: видео ZXNS.mp4 (fallback текст), premium-❤️, 3 URL-кнопки в той же раскладке (`main.rs:2527`) | 🟡 |
| `/profile` | фото профиля + имя/префикс/версия + URL-кнопка | Текст имя/префикс/версия + кнопка, **фото нет** | 🟠 |
| `/init` | owner-only, видео + RU/EN primary → backup-мастер | ✅ близко: owner+private gate, видео, RU/EN primary, callback-мастер языка и авто-бэкапа (интервалы 2/4/6/12/24, skip) | 🟡 |
| `/delete_mcub_bot` | group/channel + admin → goodbye + delete_dialog | Gate и goodbye с premium есть, вместо delete_dialog — Bot API `leaveChat` (семантика близкая, не та же) | 🟡 |
| `/ping` (bot) | blockquote + premium ☺️ `6010179991944305029` Pong! | ✅ дословно | ✅ |
| `/mitrich` | закомментирован, команды нет | В bot-диспетчере игнорируется ✅, но достижим как owner `.mitrich` через system — лишняя команда | 🟡 |
| `cfg`/`config` | inline-форма: меню → ядро/модули → ключи, пагинация, фильтры, 16 callback-префиксов, `@bot cfg …` | Текстовое меню/страницы/просмотр ключа с маскированием sensitive и type-emoji; формы, кнопок, callback-ов и inline `@bot cfg` нет | 🔴 |
| `fcfg`/`fconfig` | set/del/add/dict/list, `-k/-m`, валидация по типу, protected-ключи | В основном портировано (действия, typed parse, protected, маскирование); тексты ru/en свои, premium частично | 🟡 |

### evaluator + installation (audit modules-03)

| Команда | Оригинал | RCUB | Severity |
|---|---|---|---|
| `py` | исполнение в процессе с локалами/await, stdout+return секции, pprint, traceback с 👉, файл >4600, пустой код без usage, rich-карточка | `python3 -c` через shell, дизайн `🐍 <code>…</code>` + expandable — другой; локалов/await/секций/файла/rich нет. Самая далёкая команда модуля | 🔴 |
| `js`/`rb` | temp-файл, общий форматтер, usage по локали, timeout 30 c, `[done]`, not_installed, файл >4000 | Через `evaluator_cmd` system (temp-файл, 30 c, premium LANG-emoji, `[done]`, not_installed); файла-результата и rich нет, тексты не дословны | 🟠 |
| `go`/`rs` | полная программа, тот же форматтер | Как js/rb, плюс обёртка сниппетов `fn main(){…}` и фенсы — осознанное отклонение, в оригинале сниппет упадёт | 🟠 |
| `installation` | inline-форма: loading+клик+delete, категории/платформы, back, allow_user=all, ttl, гайды из langpack | Одна строка `📚 RCUB installation ./rcub…` | 🔴 |
| `support`/`source` | точные строки с premium, link_preview=False | Свои строки (`💬 author: @buthot`, ссылка на MCUB-fork), без premium и отключения превью | 🟠 |

### loader (audit modules-04)

| Команда | Оригинал | RCUB | Severity |
|---|---|---|---|
| `iload` (+`im/loadmod/lm`) | reply на .py/архив, прогресс-edit'ы, deps, баннер, финал module_loaded с командами/алиасами/guest/inline, системное имя → отказ | ✅ ядро закрыто: reply-документ скачивается, системные имена (tester!) отклоняются точным текстом, откат при ошибке загрузки, финал с premium/описанием/автором/командами; нет: архивов (честный отказ), installing_deps-edit и install-log с таймстампами, баннера, updating_version, guest/inline в финале | 🟠 |
| `dlm` URL | SSRF-валидация, deps, баннер, source_link | https-only + блок localhost/127., скачивание+reload+откат, source_link есть; полной SSRF-валидации (private-IP/redirect), deps-edit, баннера нет | 🟠 |
| `dlm <имя>` / без арг. | default+user репозитории, modules.ini/full.txt/name.ini, форма выбора при >1, каталог с пагинацией/поиском | По имени из репозиториев не ставит: без URL печатает список репозиториев; каталога/формы выбора нет. `-list` показывает локальные модули, не репозиторий | 🔴 |
| `dlm -send` | файл с подписью, не ставит | Нет | 🟠 |
| `um` | удаление файла+reload, `-f` wipe data, запятые, case-insensitive, защита системных | ✅ в основном: запятые, case-insensitive, системные в failed, reload; `-f` только текст «данные очищены» — данные реально не чистятся | 🟠 |
| `unlm` | файл с подписью `{prefix}im`, scop no_unlm отказ | ✅ близко: upload+caption+scop-проверка; fallback при ошибке edit шлёт голое имя файла | 🟡 |
| `reload [name]` | один/все, дизайн и счётчики, per-module честность | Дизайн финалов близкий, но sidecar перезагружает всё сразу; счётчики/ошибки по имени приблизительные | 🟡 |
| `addrepo`/`delrepo` | валидация RepositoryManager, проверка modules.ini, английские хардкоды, delrepo 1-based user-only, Invalid index | ✅ близко: https, проверка modules.ini/full.txt, дубль, 1-based, Invalid index; default-репозиторий в список не входит | 🟡 |

### log_bot + man (audit modules-05)

| Команда | Оригинал | RCUB | Severity |
|---|---|---|---|
| `log_setup` | поиск/создание лог-чата, бот+admin, аватар, edit title→✅ ID; startup-сообщение с баннером; update-цикл 60 c с кнопкой и signature force/skip | Статус-экран + ручной ввод `log_chat_id`; чат не создаётся, startup/update-цикла нет | 🔴 |
| `man` список | rich-форма: details System/User, счётчики, пагинация user по 10, кнопки `< • n >`+Close danger, ttl 900 | Plain-текст с теми же секциями/счётчиками/пагинацией и premium, страницы — текстом `man page N`; rich-HTML/кнопки/callback ⚪ (`system.rs:2505,2515,2558`) не подключены, формы нет | 🟠 |
| `man <имя>`/поиск | pills, описание/тип/конфиг/автор, 4 секции команд, copy 🎭, substring, Open, баннер | Деталь и substring-поиск с Open-текстом есть в plain; секций inline/guest/bot, баннера, copy-кнопок в чате нет (rich-вариант ⚪) | 🟠 |
| `iman` | отправка `@bot man`, delete команды, not-configured | Печатает текст `@bot man …` в edit, не отправляет и не удаляет; not-configured текст есть | 🟠 |
| guest `man` | rich_reply детали, downgrade premium, условная пагинация | Plain `man_text` (старый список реестра, не новый man_list), без downgrade | 🟠 |
| `manhide`/`manunhide` | db JSON, `-f`, eye_off, usage/ошибки/substring | Substring-резолв, already/not-hidden, usage есть; хранение в config.json, тексты свои | 🟡 |
| `help` | алиас man | ✅ алиас (но самого rich-man нет, см. выше) | 🟡 |

### security_module (audit modules-06)

| Команда | Оригинал | RCUB | Severity |
|---|---|---|---|
| Энфорсмент | is_allow в диспетчере, роли owner/sudo/admin/guest, chat gate | ✅ подключён для admin/sudo входящих и guest-query; owner-путь без проверок (как оригинал); `parse_rule`/`is_allow` — почти точный порт, включая порядок block>grant | ✅ |
| `sec` | owner-only inline-меню 11 категорий + per-cmd + inline, ttl 600 | Текстовый дамп роль/группы/правила (=rules) | 🔴 |
| `security` | rich-форма, 7 вкладок, удаление+undo | Текстовый дамп + whitelist/blacklist/ignored | 🟠 |
| `id` | `uid=… group=… prefix=…`, reply/@/ID | Формат близкий, @username резолвится (кэш+grammers), reply нет; main-версия id (chat/sender/message) недостижима — system перехватывает | 🟠 |
| `rules` | granted-rules отчёт, по себе без аргумента, admin/sudo синтез, blocked, by | Отчёт с синтезом и blocked-аннотациями есть; без аргумента/по reply — нет, авторы (by) нет | 🟠 |
| `addsudo/unsudo/addadmin/unadmin` | confirm-форма + выбор группы + авторы + already/not-in | Мгновенно, без confirm/группы/авторов; reply нет | 🟠 |
| `tsec`/`utsec` | парсер правил, валидация target по реестру | Парсер точный, target не валидируется по реестру, reply нет | 🟡 |
| `sgroup` | create/delete confirm-кнопка/add/remove reply+ошибки/grant/deny | Всё текстом, delete — `confirm`-токен, add/remove только ID/@, молчаливый успех | 🟡 |
| Хранилище/локали | БД security, trusted_*, 5 локалей, 103 ключа, 8 premium-id | config.json, trusted нет, ru/en хардкод, premium почти нет | 🟠 |

### settings + switch_inline (audit modules-07)

| Команда | Оригинал | RCUB | Severity |
|---|---|---|---|
| `setprefix` | цель id/@/reply, owner_prefixes, лимит 1 символ + settings_any_prefix, usage/old→new premium | Лимит и any_prefix есть в обеих реализациях, но достижима system-версия; персонального префикса по отправителю в диспетчере нет, reply-цели нет, тексты свои | 🟠 |
| `addalias`/`delalias`/`aliases` | валидация цели, not-found, сортировка, expandable-формат с префиксом, pipeline-сырой вид | Валидация/not-found/сортировка/формат в main есть, но достижима system-версия (близкая); диспетчер алиасов ✅ цепочки+$args+аргументы цели; регистр цели сохраняется, имя lowercased | 🟡 |
| `iloadalias` (+`ila/loadaliases/la`) | URL/reply-файл/reply-текст/JSON-аргумент, форматы `{aliases:{}}` и список, timeout 10 | Алиасы команд добавлены; в основном URL-импорт, reply/форматы частично, ошибки свои | 🟠 |
| `unla` (+`aliasload/al`) | файл aliases.json, uploading/caption, обёртка `{aliases:…}` | Текст-объект в blockquote, файла нет — экспорт нельзя скормить оригиналу как есть | 🟠 |
| `cleardb`/`clearmodules`/`clearcache` | danger-форма Confirm danger/Cancel primary, count/path/missing/error | Опасная регрессия закрыта: без подтверждения не удаляет; но форма ⚪, в чате — второй `… confirm` за 120 c; clearcache чистит `.cache`+dedup, не in-memory кэш ядра; достижима system-версия, main `clear_cmd` мёртв | 🟠 |
| `mcubinfo` | 🔜-edit + длинный локализованный expandable-текст с premium | 🔜 premium + expandable есть, текст свой короткий ru/en | 🟡 |
| `piped` | тоггл любого аргумента, флаг реально выключает pipeline | Флаг проверяется ✅; семантика on/off вместо тоггла — отклонение; тексты свои | 🟡 |
| `mcub` | баннер-webpage invert_media, версия/commit/branch/Telethon/путь, premium-мапа | Карточка с wordmark/commit/branch/путём, grammers вместо Telethon, баннера нет | 🟠 |
| `set_inline_bot` | создание бота через BotFather, creating→applied/error, premium, «перезапусти» | Только валидация+запись username; `provision_bot` вызывается лишь на буте при отсутствии токена, смена username при живом токене ни на что не влияет | 🔴 |
| `set_inline_token` | валидация формы, premium-success, «перезапусти» | Валидация эквивалентна, токен не эхоится; дизайн plain 🎉, перезапуска не требует/не делает | 🟡 |

### terminal + tester (audit modules-08)

| Команда | Оригинал | RCUB | Severity |
|---|---|---|---|
| `ping` | premium ✏️ в обеих фазах, статистика+diff, raw MTProto N/A, langpack-лейблы, фаза ошибки, config start_emoji/custom/баннеры | ✅ ядро повторено (`main.rs:280`): premium, diff из статистики (файл), raw Ping, N/A, error-фаза, ru/uk/en лейблы; config/баннеров нет | 🟡 |
| `t` | per-(chat,slot), отказ при занятом, асинхронный стриминг edit'ов plain-дизайна (хвост 2000, exit code, footer), кнопки stdin/exit/next admin-only ttl 3600, rich-карточка, 25+ конфигов | Слоты глобальные (не per-chat), занятый слот убивается и заменяется, синхронное ожидание до 20 c в обработчике, один финальный edit `🎛…⏱`, стриминга/кнопок/rich/конфигов нет; guest-фаза 🤔+downgrade нет | 🔴 |
| `tkill`/`ti` | точные тексты, SIGTERM→SIGKILL группе | Работают по слотам, тексты свои, kill без группы/градации | 🟠 |
| `iterm` (+`it`) | реальная отправка `@bot t …` + удаление команды | Текст-подсказка, отправки/удаления нет | 🟠 |
| guest `t` | guest-фаза, premium-downgrade | Тот же terminal_cmd, только privileged/grant (безопаснее оригинала по доступу, дизайн другой) | 🟠 |
| `logs` | inline-выбор уровня, предупреждение debug/all, файл с подписью, tail | Текст хвоста `logs/kernel.log` (файла в RCUB обычно нет — честный текст), фильтр подстрокой, формы/файла нет | 🟠 |
| `freezing` | аргумент 1..60, disconnect/connect, тексты | Аргумент/usage/range и premium-тексты есть; disconnect нет — gate на команды + sleep, остальные задачи живут | 🟠 |
| `teaser` | proxy-лог, секции system/command/event/permissions/db/kernel, файл-отчёт, is_allow | Только system-команды рекурсивно с реальными побочными эффектами, время+длина+ответ; отчёта/секций нет, себя запрещает | 🟠 |

### tr + translations (audit modules-09)

| Команда | Оригинал | RCUB | Severity |
|---|---|---|---|
| `tr` | reply/quote, 2-буквенная эвристика языка, loading 🏓premium+`<b>`, финал только перевод, Telethon-перевод при use_telethon, ошибки langpack | gtx-эндпоинт/параметры/UA те же, `tr_with_reply` и loading-текст ⚪ — в чате reply/quote и loading-фазы нет, синхронный curl блокирует обработчик; разбор языка свой список из 20; Telethon-перевода нет | 🔴 |
| `setlang` без арг. | inline-форма ✨premium, primary по 2 в ряд en/ru/uk, «Другие языки», input-установка пакета по URL, ttl 900 | Текстовый список языков из реальных `core/langpacks/*.yaml` релиза; формы/кнопок/установки пакета по URL нет; лишние `langs/languages/list` | 🟠 |
| `setlang <lang>` | lang_changed premium на новом языке, невалидный — plain-список | Смена языка есть + `py.set_language` в sidecar (строки модулей/`on_language_change` на новом языке); системные тексты свои ru/en, uk/linux/rofl дают en-тексты | 🟡 |
| `reloadlang` | premium ✅ + `<b>…</b>`, настоящий reload пакетов и строк модулей | Настоящий reload: `py.set_language(текущий)` перечитывает `core/langpacks/*.yaml` с диска и обновляет строки модулей; текст-ответ свой | 🟡 |

### updates + userbot-backup (audit modules-10)

| Команда | Оригинал | RCUB | Severity |
|---|---|---|---|
| `restart` | premium-текст, thread, пост-рестарт edit с таймингами | `🔄 Restarting...` + `exit(42)` (run.sh перезапускает), контекста/таймингов нет | 🟠 |
| `stop` | premium+kaomoji, shutdown_flag, sleep 1, graceful shutdown | `🛑 Stopping...` + `exit(0)` | 🟠 |
| `update` | ❄️→fetch точного коммита→verify подписи→merge→2 edit+webpage→restart; sig-mismatch форма danger/primary, force по точному sha; watchdog модулей/Telethon + rich-нотификация + auto_update | Git ff-only+cargo build+замена бинаря или update_url с sha; progress-тексты ⚪ частично в финале, одного edit'а мало; sig-форма заменена `update force`; watchdog/rich-нотификации нет; fetch-ошибка больше не игнорируется (P0 аудита закрыта в коде apply) | 🟠 |
| `backup` | архив→Telegram-чат бэкапов (бот, кнопка Restore, caption SHA256), cloud, имя `MCUB_backup[_comp]_…`, 14 конфигов, авто-бэкап при загрузке | Локальный `backups/rcub-backup-*.tar.gz` (+cloud yadisk/gdrive), в TG не шлётся, кнопки/caption нет; авто-бэкап ленивый при первой system-команде; сессия в архив не кладётся (безопаснее) | 🟠 |
| `restore`/`restore_with` | reply на файл / inline-форма списка, `restore_with <пароль>`+reply, сразу apply+авто-restart | Reply не обрабатывается, список текстом, apply только `--apply` без restart, сигнатура `restore_with <file.enc> <пароль>` другая; Fernet-формат ✅ совместим (PBKDF2 390k, salt\|token, тест-вектор), sha sidecar и проверка plain — шире оригинала | 🟠 |

## Telethon-слой (audit telethon-01…10)

| Слой | Оригинал | RCUB сейчас | Severity |
|---|---|---|---|
| 01 client/auth/session | web-wizard — основной первый вход, proxy, случайные device-параметры, app_version=версия, импорт сессии, env-override, chmod, повторы входа | Web setup-wizard до auth при placeholder-конфиге/без сессии (`RCUB_NO_WEB=1` — выход), консольный phone+code+2FA как fallback; `SenderPool::with_configuration` + proxy `connection_params` подключены в main; импорта Telethon-сессии нет; test-backend/bot/mini-ядер нет; пароль 2FA с эхом, повторов нет | 🟠 |
| 02 updates/events | NewMessage+Edited+Deleted+ChatAction+Callback+Inline+Raw, watcher+диспетчер параллельно, guest-событие бота, middleware | NewMessage/Edited диспатчатся, watcher параллельно ✅, dedup ✅, guest-shell P0 закрыта; модулям доставляются: edited→`messageedited`, deleted→`messagedeleted`+raw, service→`chataction` (через watcher, один раз), raw TL→`raw`/`messageread`/`userupdate`/`joinrequest` с типизированными полями (только если модуль слушает); InlineSend→chosen; Callback/Inline/Guest на user-клиенте — лог (формы — через inline-бота Bot API long-poll с shared-state и гейтами); middleware-цепочки оригинала нет | 🟡 |
| 03 messages | настоящий Telethon через прокси, parse_mode html/markdown/None, entities, premium две формы+downgrade, все kwargs send/edit/forward/pin/react | RPC-действия: send/edit/delete/pin/forward/react/mark_read/get/iter есть; `input_html` учитывает только reply_to/silent/link_preview, остальное (schedule, spoiler, ttl, send_as, noforwards, formatting_entities, markdown/none из PyOutput) в main теряется; premium в html проходит как есть без downgrade | 🟠 |
| 04 entities/dialogs/participants | get_entity любой формы, полные TL-поля, dialogs/participants с правами, permissions, создание чатов | entity_json урезан (id/chat_id/kind/username/имя/title/bot/verified/megagroup/broadcast; premium/phone/access_hash/статус/фото нет); iter_dialogs/participants есть без прав/ролей; permissions (get/edit/kick) RPC нет; создание канала — только raw CreateChannel | 🟠 |
| 05 inline forms | subinline.form: form_id→inline query→click→InlineMessage, rich_form, media forms, switch_pm нет, TTL 200/3600/900/300/100, allow_user 4 механизма | FormStore/form_query_answer/allow в inline ⚪ и polling их учитывает, но собранный путь: шим кладёт output с form-метаданными, main шлёт обычное сообщение юзербота с rich-кнопками, form_id в shared не регистрируется, click/inline_message_id не ждётся; media/ttl/allow_user формы в main игнорируются (allow кнопок — в sidecar) | 🔴 |
| 06 buttons/callbacks | все диалекты: MCUB Button, rich, input, dict×3, прямой Telethon, стили+icon, callback edit/toast/alert/url | Модель inline ⚪ почти полная; шим нормализует в плоский PyButton, input/close в шиме починены (temp-реестр, сигнатура), allow_user в sidecar есть; но web_app/action/request_*/game/text и часть dict-диалектов по-прежнему noop/теряются, rich ButtonFactory неполон, callback url/message= нет, ошибка handler молчит | 🟠 |
| 07 rich | PageBlock/InputRichMessageHTML/Markdown, send/edit/get, rich files, Button.rich, лимиты | Библиотека ⚪ самая сильная часть порта (DOM→PageBlock, таблицы/details/math/media/tg-button/tg-pill/tg-emoji, MTProto примитивы, тесты); в собранном пути ни одна функция не вызывается из main — rich-сообщения модулей превращаются в plain HTML с сырыми tg-button тегами | 🔴 |
| 08 media | send_file/photo/video/audio/voice/sticker/animation со всеми kwargs, upload handle, download семантика, входящие media-объекты | send_file/upload/download/profile_photo RPC есть, materialize path/b64/URL; upload_file возвращает `{uploaded,path}`, не handle; тип только photo-vs-document по расширению, attributes/thumb/mime/voice/video_note/streaming/spoiler/ttl/invert/альбомы теряются; входящие media в message_json — строки `"media"/"photo"/"document"`, полей файла нет | 🔴 |
| 09 raw TL | любой TLRequest модулям, реальные классы types/functions, api_protection blocklist 38, SafeClientProxy whitelist 7 | Ровно 8 match-arm'ов (CheckUsername×2, ResolveUsername, CreateChannel, UpdateUsername×2, GetDiscussionMessage, GetFullChannel) под UsernameChecker/firstcomment; остальное честный `RCUB_UNSUPPORTED_RAW`; stub-модули импортируют любое имя (опечатка всплывает при вызове); blocklist/whitelist не воспроизведены | 🟠 |
| 10 errors/flood/net | flood_sleep_threshold=30, request_retries=3, call_failed в чат, handle_error в лог-чат с дедупом/mute/кнопками, reconnect бесконечный, DC-migration внутри _call, proxy | Reconnect-цикла нет: ошибка updates — retry через 5 c в том же stream (лучше аудита, но не пересоздание клиента); proxy в main игнорируется (см. 01); AutoSleep дефолт grammers 60 c×1, `connection_params` с 30 c×3 ⚪ не подключён; FloodWait seconds в шиме теперь парсится несколькими regex (включая `wait of N seconds`), SlowModeWaitError имя исправлено; call_failed/handle_error в чат/лог нет — traceback только в stderr sidecar; healthcheck_interval мёртв в обоих ✅, мониторов соединения/памяти нет, web /health есть | 🔴 |

## Что правки реально закрыли (было в аудитах — стало)

- Guest-shell P0 (telethon-02): чужой `.t` больше не выполняется; admin/sudo
  только через is_allow+chat gate, guest-query `t` только privileged/grant.
- Дедуп команд 300 c + MessageEdited + watcher параллельно (loader-04,
  telethon-02); via_bot отсекается от диспетчера.
- info/ping дизайн: premium start-edit, blockquote-карточки, diff/raw/N/A.
- iload по-настоящему: reply-документ, системные имена, откат, финал;
  um/unlm/reload/addrepo/delrepo близко к оригиналу.
- Bot-команды: /start видео+кнопки, /init мастер с backup-callback'ами,
  /ping дословно, /mitrich из реестра и bot-диспетчера убран.
- fcfg действия/protected/typed parse; security parse_rule/is_allow подключён.
- clear* больше не удаляют без подтверждения; piped реально проверяется;
  алиасы: цепочки, `$args`, аргументы цели, валидация/not-found.
- FloodWait seconds/SlowMode имя в шиме; Button.input/close в шиме;
  allow_user кнопок в sidecar; form/rich-метаданные в протоколе PyOutput.
- proxy feature включена, `connection_params`/wizard в web написаны (⚪).

## Остаток по приоритету (после финальной интеграции)

Закрыто этой интеграцией: wiring форм man/api_protection/clear/cfg/sec/
installation и rich send/edit в main; web-wizard до auth; proxy
`connection_params` в SenderPool; terminal-стриминг; `.py` в sidecar;
`dispatch_full_extra` с полным `message_json` (owner/pipeline/copy);
события модулей edited/deleted/service(chataction)/raw/read/typing/
joinrequest; `py.set_language` в setlang/reloadlang (+pipeline/copy/init);
`core/langpacks/*.yaml`+icons в релизе.

1. **P0 проверка живым аккаунтом**: всё выше — по коду и 91 unit-тесту,
   на устройстве Эми не проверялось (вход, формы, её модули, события).
2. **P1 дизайн**: setlang-форма и установка пакета по URL, logs/backup/
   restore/update формы, doc_uk, premium везде, progress-edit'ы
   backup/update, reply-резолв sec/id/restore, support/source дословно.
3. **P1 модульный API**: media-типы/attributes/upload handle, entity-поля,
   permissions RPC, raw TL шире известных конструкторов
   (`RCUB_UNSUPPORTED_RAW`), кнопки web_app/action/request_*,
   call_failed/handle_error в чат и лог, album-событие.
4. **P1 клиент**: импорт Telethon-сессии, device-параметры/app_version,
   reconnect с пересозданием клиента, api_protection перехватчик всех
   MTProto-запросов.
5. **P2**: restart/stop дизайн и пост-рестарт контекст, backup в TG-чат с
   кнопкой, update watchdog/rich-нотификация, teaser-отчёт, logs-форма+файл,
   freezing disconnect, man guest rich_reply, mcub баннер.

Честный статус: собранный путь больше не «⚪-библиотеки без wiring» —
формы/rich/web/события/langpacks подключены; паритет дизайна по-прежнему
нельзя заявлять без живого теста на аккаунте и устройстве.

## Fix round 2026-12-29 evening (her live log)

- `get_inline_temp_id` implemented on ModuleBase (original base.py
  semantics) + `inline_temp()` method; temp ids stored per instance.
- `kernel.cache` is a real TTL cache object (get/set/delete), not a dict.
- Form not found: inline form query retries when another poller of the
  same bot answers with a "Form not found" article; `.cfg`/`.man`
  delete the command message only when the form actually sent, else
  plain text fallback. Old MCUB must still be stopped: same account +
  same inline bot steals form queries.
- iload/man command descriptions: sidecar `command_meta` (doc/doc_ru/
  doc_en/doc-dict/docstring fallback, aliases, channel) reaches Rust;
  iload rows are the original `{crystal} <code>.cmd</code> - <b>desc</b>`
  with `(Aliases: ...)` tail and no-description row; guest/bot/inline
  rows render `@bot cmd`. man user-module descriptions come from the
  same meta; man plain fallback is the original system design.
- Premium emoji href form everywhere in userbot edits; `edit()` runs
  premium conversion (CustomEmoji with Premium, href downgrade
  without, exteraGram renders href as premium); bot forms convert
  href back to `<tg-emoji>`.
- Base prefix is `.` (MCUB import no longer overrides it; explicit
  `.setprefix` respected via marker). Dynamic prefix fixed end to end:
  stale `RCUB_PREFIX` env no longer resurrects the old prefix on config
  reload, system `.setprefix` writes the marker, the Python sidecar
  prefix switches live (`set_prefix`), aliases with an old prefix in
  key/target (`?p -> ?ping`) resolve, and editing `?ping` into `.ping`
  is not eaten by command dedup.
- 92 unit tests pass on host, incl. EmyShotGPT load + `.gptrole`
  dispatch (no get_inline_temp_id error) and alias-prefix resolution.
  Live device test still pending.

## Раунд 2026-12-29 вечер: man/cfg/prefix (скрин Эми)

Прочитаны все модули оригинала четырьмя аудиторами
(man+config, settings+tester+terminal+evaluator,
loader+security+command+MCUB_info+api_protection,
installation+log_bot+switch_inline+tr+translations+updates+backup+inline).

Исправлено в этом раунде:
- Префикс вернулся `?`: одноразовая миграция `prefix_base_v2` в
  `load_config` форсит базовый `.` (оригинал config.example.json)
  и чистит stale `prefix_set_by_user`/`owner_prefixes["?"]`;
  дальше меняет только явный `.setprefix`.
- Имена модулей пустые в man plain: standalone `<tg-button>`
  (имя модуля, copy-бейдж) вырезался `parse_rich_form` в клавиатуру;
  теперь label остаётся в тексте, в клавиатуру идёт только
  `<tg-button-row>`, как TextButton оригинала.
- Сырой href/code/blockquote в plain fallback: guard в
  `spec_from_json` и `html_input` — если после парсинга остались
  известные теги, rich HTML конвертируется и перепарсивается,
  в крайнем случае strip в plain; tg-button/tg-pill в plain — `<b>`.
- Man-кнопки: пагинация `< • >` всегда, как оригинал.
- Cfg: `Kernel Config`/`Modules Config` капитализация langpack.
- Clear-форма удаляет командное сообщение после отправки, как оригинал.
- Тексты: aliases en `No aliases found.`, piped en, js usage `(Node.js)`.

Остаток (честно, не 1-в-1): per-sender префиксы и reply-цель
setprefix, logs/teaser формы и файлы, rich-режимы terminal/evaluator,
конфиг ping, uk/linux/rofl в системных текстах Rust, guest man rich.

## Round 2026-12-29 evening: man.py + all system modules 1-в-1
- man: rich always (list/detail/search), details System/User, tg-button names, pagination, detail pills/expandable/author, guest rich.
- config/cfg/fcfg: any args dispatch, menu/kernel/modules lists with filter+pagination, key views rich, toggle/edit/reveal/reset, fcfg confirm articles.
- terminal: 25 config keys, plain+rich render, filters, slots/flags, tkill/ti/iterm, rich card stop button, output_file.
- evaluator: rich card, py/js/rb/go/rs, usage/elapsed/file thresholds.
- tester: ping config/banner/stats/custom_text, logs levels/warning/file, freezing, teaser report.
- settings: setprefix/addalias/delalias/aliases/iloadalias/unla/clear confirm, piped, mcub/mcubinfo.
- loader/security/command/MCUB_info/api_protection/installation/log_bot/switch_inline/tr/translations/updates/userbot-backup: texts/forms per original (setlang form, sec categories, profile photo, info placeholders, restart/stop, etc).
- rich/inline: MTProto bot client answers rich forms (Bot API cannot), edit_rich from bot, rich_buttons page rows, href premium.
- Tests: cargo test 101/101. Arm64 release built. Device test pending.
- Honest gaps: man banner photo, system descriptions empty, cfg plain fallback, info rich banner/update-check, security rich tabs/confirm, backup TG chat, uk/rofl/linux system texts en fallback, freezing disconnect, teaser main-only capture.

## Round 2026-12-29 night: man+rich copy, .info RCUB/rust
- man vs man.py _get_paginated_data: per_page default 60 (clamp 50) not 10;
  command aliases shown `[.a, .b (+N)]` like original; eye mark only when
  show_hidden; user commands in registration order from sidecar meta.
- rich vs core/lib/types/inline_message.py: Bot API inline_message_id
  ID64 form (24 bytes "<iiqq") now parsed like Telethon
  resolve_inline_message_id (was rejected -> rich edit fell back plain).
- .info vs MCUB_info.py: title RCUB (was Mitrich UserBot), Kernel: rust
  (was standard), {core_name}=rust, ping py-float format, branch line
  always with sha7, placeholders {prefix}/{user}/{hostname}/{kernel}/
  {now_*} added.
- Tests: cargo test 101/101. Device test pending.
- Honest gaps unchanged from previous round (man banner photo, info
  rich banner/update-check, uk/rofl/linux en fallback, etc).

## Night round compare
- Restart text RCUB not MCUB; loaded time block matches original
  kernel_lifecycle (Kernel/Modules seconds, errors variant).
- log_bot startup matches original log_bot.py text design with
  RCUB branding; banner photo still missing.
- Terminal: only banner + real errors, like original.
