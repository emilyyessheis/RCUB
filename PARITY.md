# RCUB — карта паритета MCUB-fork (Python) → Rust

Источник: `~/workspace/rcub/original` (MCUB-fork 2.4.8, `version.txt`/`pyproject.toml`).
Метод: только чтение (`find`/`wc -l`/`grep` по заголовкам, классам и описаниям), код не запускался.
Статус этапа 2 (RCUB 2.4.8, автор @buthot): ядро, вход, диспетчер владельца,
guest/bot, pipeline, реестр всех 80 команд и обработчики системных модулей
работают в Rust (src/main.rs + src/system.rs); rich/inline-бот — src/inline.rs
(Bot API, формы, сессии, колбэки); web-панель — src/web.rs (wizard, auth,
api_extender, telegram_api); Python-модули MCUB/Hikka/Heroku — src/pymodules.rs
(sidecar-шим: ModuleBase, декораторы, ModuleConfig, fake-пакеты hikka/heroku,
db, watcher, client-прокси действиями). Client actions исполняются Rust
(RPC sidecar→main: send/edit/delete/pin/forward/медиа/get_entity/
iter_messages/dialogs/participants, raw TL CheckUsername/ResolveUsername/
CreateChannel/UpdateUsername/GetDiscussionMessage/GetFullChannel),
кнопки модулей — rich tg-button ряды + Bot-API клавиатура форм с
callback-токенами обратно в модуль, pip-зависимости (`# requires:` /
`# scope: pip` / классовый `dependencies`, токенайзер-парсер как в
оригинале, фреймворки pixelazer/hikka/heroku/elys/ataraxia/hotaru
в pip не уходят — их даёт compat, стратегии pip с
`--break-system-packages`/`--user`/бинарником, ретрай до 4
отсутствующих импортов, Hotaru manifest `requires` ставится при
установке) ставятся, import_lib
качает https-библиотеки. Проверено на Compliments/UsernameChecker/
firstcomment (загрузка, команды, форма с кнопками, callback, raw-проверки). Каждый из 182 файлов отражён в
src/mirror/. 91 unit-тест зелёный (`cargo test`, 2026-12-29). Честный остаток — в конце файла.

## Итоги

| Область | .py файлов | Строк |
|---|---:|---:|
| `core/` | 107 | 64 853 |
| `core_inline/` | 9 | 5 519 |
| `doc/examples/` | 7 | 1 038 |
| `scripts/` | 1 | 121 |
| `tests/` | 57 | 21 559 |
| `setup.py` | 1 | 25 |
| **Всего** | **182** | **93 115** |

Самые тяжёлые файлы (риск/трудоёмкость переноса): `core/modules/config.py` (4 555),
`core/lib/loader/hikka_compat/runtime.py` (4 100), `core/modules/loader.py` (3 516),
`core_inline/handlers.py` (2 977), `core/lib/loader/hikka_compat/fake_package.py` (2 851),
`core/modules/terminal.py` (2 289), `core/lib/loader/inline.py` (2 134).

## Предлагаемая структура Rust-workspace

| Крейт | Что забирает из Python |
|---|---|
| `rcub` (bin) | `core/__main__.py`, выбор ядра, CLI/bootloader |
| `rcub-core` | ядро и миксины ядра, config/db/permissions, scheduler/cache, i18n, utils, типы |
| `rcub-telegram` | клиент юзербота (MTProto вместо Telethon-MCUB), backend/сессии, типы сообщений/событий |
| `rcub-module-api` | `ModuleBase`-trait, декораторы→атрибуты, module config/validators, rich-кнопки |
| `rcub-macros` | proc-macro замена декораторов регистрации команд/инлайна/колбэков |
| `rcub-loader` | загрузка/выгрузка модулей, dispatcher, register, репозитории, архивы, защита, kernel proxy |
| `rcub-compat` | Hikka/Heroku-совместимость (`hikka_compat/*`) |
| `rcub-inline` | `core_inline/*` — inline-бот (Bot API вместо aiogram) |
| `rcub-web` | `core/web/*` — веб-панель/setup (axum вместо aiohttp) |
| `rcub-system` | встроенные системные модули `core/modules/*` (по модулю на файл, feature-флаги) |
| `xtask` | `scripts/*`, хэши системных модулей, релизные задачи |

### Ключевое архитектурное решение (до кода)

Python-модули пользователей (MCUB/Hikka/Heroku `.py`) нельзя «перевести в Rust» построчно:
загрузчик, `hikka_compat/fake_package.py`+`runtime.py` (6 951 строка) и evaluator существуют именно
для исполнения чужого Python. Варианты: (1) встраиваемый Python (PyO3) внутри `rcub-compat`/`rcub-loader` —
сохраняет совместимость с существующими модулями; (2) только нативные Rust/WASM-плагины — ломает
совместимость со всем каталогом модулей. Карта ниже исходит из варианта (1) для compat-слоя и
нативного Rust для ядра/системных модулей; финальный выбор — за владельцем проекта.

Не-Python активы (не в таблице, переносятся как есть/встраиваются): `core/langpacks/*.yaml`
(ru/en/uk/linux/rofl + icons/material), `core/system_modules.json`, `core/web/static|templates|img`,
`doc/**` (кроме examples), `config.example.json`, `mcub.pub`, Dockerfile/compose, CI workflows.

## 1. Точка входа, ядра, версия, языковые пакеты

| Файл | Строк | Роль | Rust: модуль/крейт | Статус |
|---|---:|---|---|---|
| `core/__init__.py` | 14 | Инициализация пакета core, legacy-алиас `utils` | `rcub-core::lib` (re-export) | planned |
| `core/__main__.py` | 496 | Bootloader: запуск, выбор ядра/режима | `rcub::main` | planned |
| `core/kernel/__init__.py` | 51 | Реестр/экспорт вариантов ядра, fallback | `rcub-core::kernel::mod` | planned |
| `core/kernel/bot.py` | 438 | Bot-ядро (режим бота поверх standard) | `rcub-core::kernel::bot` | planned |
| `core/kernel/mini.py` | 252 | Mini-ядро, облегчённая сборка поверх standard | `rcub-core::kernel::mini` (feature `mini`) | planned |
| `core/kernel/standard.py` | 35 | Главный класс Kernel (сборка миксинов) | `rcub-core::kernel::standard::Kernel` | planned |
| `core/langpacks/__init__.py` | 252 | Загрузка/кэш языковых пакетов YAML | sidecar `pymodules.rs` читает `core/langpacks/*.yaml`+`icons/` из релиза (`RCUB_LANGPACKS_DIR`), `py.set_language` из setlang/reloadlang | done (системные тексты Rust — ru/en) |
| `core/version.py` | 301 | Версия ядра, VersionManager, проверка обновлений версии | `rcub-core::version` (`env!("CARGO_PKG_VERSION")`) | planned |

## 2. База (`core/lib/base`) и миксины ядра (`core/lib/kernel_*`)

| Файл | Строк | Роль | Rust: модуль/крейт | Статус |
|---|---:|---|---|---|
| `core/lib/__init__.py` | 0 | Пустой пакетный маркер | — (структура крейтов) | planned |
| `core/lib/base/__init__.py` | 0 | Пустой пакетный маркер | — (структура крейтов) | planned |
| `core/lib/base/client.py` | 460 | ClientManager: Telegram-клиент юзербота, сессия | `rcub-telegram::client` | planned |
| `core/lib/base/config.py` | 657 | ConfigManager: конфиг ядра (JSON), чтение/запись ключей | `rcub-core::config` (serde_json) | planned |
| `core/lib/base/database.py` | 484 | DatabaseManager: SQLite KV-база юзербота | `rcub-core::db` (rusqlite/sqlx) | planned |
| `core/lib/base/permissions.py` | 283 | CallbackPermissionManager: права на колбэки | `rcub-core::permissions` | planned |
| `core/lib/base/telegram_backend.py` | 36 | Выбор сессии/ключей тестового backend Telegram | `rcub-telegram::backend` | planned |
| `core/lib/kernel_core.py` | 1 264 | Миксин ядра: инициализация, конфиг, реестры | `rcub-core::kernel::core` | planned |
| `core/lib/kernel_handlers.py` | 515 | Миксин ядра: регистрация хендлеров, middleware, модули | `rcub-core::kernel::handlers` | planned |
| `core/lib/kernel_lifecycle.py` | 845 | Миксин ядра: run/shutdown/restart, обработка команд | `rcub-core::kernel::lifecycle` | planned |
| `core/lib/kernel_pipeline.py` | 488 | Миксин ядра: pipeline-выполнение и скриптовый движок команд | `rcub-core::kernel::pipeline` | planned |

## 3. Загрузчик модулей (`core/lib/loader`, без hikka_compat)

| Файл | Строк | Роль | Rust: модуль/крейт | Статус |
|---|---:|---|---|---|
| `core/lib/loader/__init__.py` | 0 | Пустой пакетный маркер | — (структура крейтов) | planned |
| `core/lib/loader/archive.py` | 442 | ArchiveManager: архивы модулей, pyproject-мета, безопасная распаковка | `rcub-loader::archive` | planned |
| `core/lib/loader/base.py` | 1 701 | ModuleBase (ABC): база модуля, логгер, рантайм API модуля | `rcub-module-api::base` (trait `Module`) | planned |
| `core/lib/loader/compat.py` | 171 | ModuleCompatChecker: проверка совместимости модуля | `rcub-loader::compat_check` | planned |
| `core/lib/loader/decorators.py` | 525 | Декораторы command/inline/callback и др. | `rcub-macros` (proc-macro атрибуты) | planned |
| `core/lib/loader/dispatcher.py` | 790 | CommandDispatcher: маршрутизация сообщений и команд | `rcub-loader::dispatcher` | planned |
| `core/lib/loader/inline.py` | 2 134 | InlineManager/InlineMessage: inline-формы, rich-блоки, сессии | `rcub-loader::inline` + `rcub-inline` | planned |
| `core/lib/loader/kernel_proxy.py` | 1 078 | ModuleKernelProxy: ограниченный доступ модуля к ядру/клиенту | `rcub-loader::kernel_proxy` (capability-обёртка) | planned |
| `core/lib/loader/loader.py` | 33 | ModuleLoader: сборка загрузчика из миксинов | `rcub-loader::ModuleLoader` | planned |
| `core/lib/loader/module_base.py` | 51 | Тонкая обёртка совместимости (алиасы base/decorators) | `rcub-module-api` re-export | planned |
| `core/lib/loader/module_config.py` | 1 561 | Конфиг модуля: UI-значения, видимость, рендер настроек | `rcub-module-api::config` | planned |
| `core/lib/loader/protection.py` | 193 | ModuleProtectionPolicy: защита путей/имён модулей | `rcub-loader::protection` | planned |
| `core/lib/loader/register.py` | 1 860 | Register: регистрация команд/вотчеров/гостевых команд, префиксы | `rcub-loader::register` | planned |
| `core/lib/loader/repository.py` | 374 | RepositoryManager: репозитории модулей, списки, URL-валидация | `rcub-loader::repository` | planned |
| `core/lib/loader/security.py` | 986 | SecurityGroup/декораторы прав (owner и др.), проверка доступа | `rcub-loader::security` | planned |

## 4. Hikka/Heroku-совместимость (`core/lib/loader/hikka_compat`)

| Файл | Строк | Роль | Rust: модуль/крейт | Статус |
|---|---:|---|---|---|
| `core/lib/loader/hikka_compat/__init__.py` | 157 | Экспорт compat-слоя | `rcub-compat::lib` | planned |
| `core/lib/loader/hikka_compat/client/__init__.py` | 160 | FakeClient: подменный клиент для Hikka-модулей | `rcub-compat::client` (PyO3-объект) | planned |
| `core/lib/loader/hikka_compat/config.py` | 224 | ConfigValue/ModuleConfig в стиле Hikka | `rcub-compat::config` | planned |
| `core/lib/loader/hikka_compat/decorators.py` | 329 | Hikka-декораторы: tds/tag/command/inline_handler и др. | `rcub-compat::decorators` (Python-шим поверх PyO3) | planned |
| `core/lib/loader/hikka_compat/dependencies.py` | 47 | Парсинг `# requires:`/`# scope: pip` зависимостей | `rcub-compat::dependencies` | planned |
| `core/lib/loader/hikka_compat/fake_package.py` | 2 851 | Фейковые пакеты `heroku`/`hikka` в sys.modules для чужих модулей | `rcub-compat::fake_package` (PyO3 + Python-шим) | planned |
| `core/lib/loader/hikka_compat/geek.py` | 59 | `compat(code)`: текстовые правки кода модуля | `rcub-compat::geek` | planned |
| `core/lib/loader/hikka_compat/inline_types.py` | 931 | Типы inline-сообщений/колбэков Hikka, нормализация markup | `rcub-compat::inline_types` | planned |
| `core/lib/loader/hikka_compat/inline_utils.py` | 564 | Утилиты inline-кнопок/markup Hikka | `rcub-compat::inline_utils` | planned |
| `core/lib/loader/hikka_compat/loader.py` | 71 | Точка входа compat-загрузчика | `rcub-compat::loader` | planned |
| `core/lib/loader/hikka_compat/proxies.py` | 370 | SafeClientProxy, PointerList/Dict — безопасные прокси Heroku API | `rcub-compat::proxies` | planned |
| `core/lib/loader/hikka_compat/runtime.py` | 4 100 | Рантайм compat: прокси клиента/ядра, исполнение Hikka-модулей | `rcub-compat::runtime` (ядро PyO3-моста) | planned |
| `core/lib/loader/hikka_compat/security.py` | 352 | Hikka-декораторы безопасности (owner/group_owner и др.) | `rcub-compat::security` | planned |
| `core/lib/loader/hikka_compat/translat.py` | 170 | Translator/strings-шим локализации Hikka | `rcub-compat::translat` | planned |
| `core/lib/loader/hikka_compat/types.py` | 268 | StringLoader, LoadError и др. типы загрузки | `rcub-compat::types` | planned |
| `core/lib/loader/hikka_compat/utils.py` | 950 | `_Utils`: утилиты Hikka (HTML, разбивка текста и др.) | `rcub-compat::utils` | planned |
| `core/lib/loader/hikka_compat/validators.py` | 319 | Валидаторы конфига Hikka (Boolean/Integer и др.) | `rcub-compat::validators` → общие с `rcub-module-api::config` | planned |

## 5. Миксины загрузчика, время, типы, утилиты

| Файл | Строк | Роль | Rust: модуль/крейт | Статус |
|---|---:|---|---|---|
| `core/lib/mixin/__init__.py` | 0 | Пустой пакетный маркер | — (структура крейтов) | planned |
| `core/lib/mixin/dependency_manager_mixin.py` | 532 | Установка зависимостей модулей (pip) | `rcub-loader::deps` | planned |
| `core/lib/mixin/module_detector_mixin.py` | 509 | Определение типа модуля (MCUB/Hikka/Heroku/архив) | `rcub-loader::detector` | planned |
| `core/lib/mixin/module_loader_mixin.py` | 1 355 | Основная загрузка модулей, изоляция, ошибки | `rcub-loader::module_loader` | planned |
| `core/lib/mixin/module_unloader_mixin.py` | 294 | Выгрузка модулей, снятие хендлеров | `rcub-loader::module_unloader` | planned |
| `core/lib/mixin/module_utils.py` | 279 | Утилиты модулей: scop-флаги, пути, поиск без учёта регистра | `rcub-loader::module_utils` | planned |
| `core/lib/mixin/system_loader_mixin.py` | 262 | Загрузка системных модулей по манифесту/хэшам | `rcub-loader::system_loader` | planned |
| `core/lib/mixin/user_loader_mixin.py` | 531 | Параллельная загрузка пользовательских модулей, memory guard | `rcub-loader::user_loader` (tokio tasks) | planned |
| `core/lib/rich_buttons.py` | 166 | Rich page-кнопки: спецификации, валидация, HTML-рендер | `rcub-module-api::rich_buttons` | planned |
| `core/lib/time/__init__.py` | 0 | Пустой пакетный маркер | — (структура крейтов) | planned |
| `core/lib/time/cache.py` | 222 | TTL-кэш с LRU-вытеснением | `rcub-core::cache` | planned |
| `core/lib/time/scheduler.py` | 309 | TaskScheduler: периодические/отложенные задачи | `rcub-core::scheduler` (tokio) | planned |
| `core/lib/types/__init__.py` | 30 | Экспорт протоколов типов | `rcub-core::types::mod` | planned |
| `core/lib/types/client.py` | 77 | Protocol клиента | `rcub-telegram::types::Client` (trait) | planned |
| `core/lib/types/event.py` | 72 | Protocol события | `rcub-telegram::types::Event` | planned |
| `core/lib/types/inline_message.py` | 748 | Inline message id: кодирование/декодирование Bot API id | `rcub-inline::message_id` | planned |
| `core/lib/types/kernel.py` | 155 | Protocol ядра | `rcub-core::types::Kernel` (trait) | planned |
| `core/lib/types/message.py` | 40 | Protocol сообщения | `rcub-telegram::types::Message` | planned |
| `core/lib/types/register.py` | 88 | Protocol регистратора | `rcub-loader::types::Register` (trait) | planned |
| `core/lib/utils/__init__.py` | 3 | Экспорт утилит | `rcub-core::utils::mod` | planned |
| `core/lib/utils/cache_purger.py` | 218 | Каскадная чистка кэшей ядра | `rcub-core::utils::cache_purger` | planned |
| `core/lib/utils/case_insensitive.py` | 60 | CaseInsensitiveDict | `rcub-core::utils::case_insensitive` | planned |
| `core/lib/utils/colors.py` | 428 | Терминальные ANSI-цвета/стили | `rcub-core::utils::colors` (или крейт `anstyle`) | planned |
| `core/lib/utils/event_helpers.py` | 118 | Хелперы событий: edit-с-фолбэком, синтетические события | `rcub-core::utils::event_helpers` | planned |
| `core/lib/utils/exceptions.py` | 33 | Кастомные исключения ядра (CommandConflictError и др.) | `rcub-core::error` (thiserror) | planned |
| `core/lib/utils/key_guard.py` | 237 | Проверка/пиннинг OpenSSH-ключей (KeyPin/KeyCheck) | `rcub-core::utils::key_guard` | planned |
| `core/lib/utils/logger.py` | 1 231 | Логгер: форматирование, маскирование, Telegram log handler | `rcub-core::logger` (tracing + свой sink) | planned |
| `core/lib/utils/profiler.py` | 135 | Профайлер, глобальный синглтон | `rcub-core::utils::profiler` | planned |

## 6. Системные модули (`core/modules`)

| Файл | Строк | Роль | Rust: модуль/крейт | Статус |
|---|---:|---|---|---|
| `core/modules/__init__.py` | 0 | Пустой пакетный маркер | — (структура крейтов) | planned |
| `core/modules/MCUB_info.py` | 721 | Модуль информации о юзерботе/версии/ветке | `rcub-system::info` | planned |
| `core/modules/api_protection.py` | 1 327 | Защита API: аналитика запросов, лимиты | `rcub-system::api_protection` | planned |
| `core/modules/command.py` | 384 | Командный модуль (inline, no_unlm) | `rcub-system::command` | planned |
| `core/modules/config.py` | 4 555 | Управление конфигами модулей (fcfg UI) — самый большой файл | `rcub-system::config` | planned |
| `core/modules/evaluator.py` | 857 | Eval: исполнение Python-кода из чата | `rcub-system::evaluator` (PyO3; без Python — только свой DSL) | planned |
| `core/modules/installation.py` | 321 | Установка модулей (inline) | `rcub-system::installation` | planned |
| `core/modules/loader.py` | 3 516 | Пользовательский модуль загрузчика: load/unload/list модулей | `rcub-system::loader` | planned |
| `core/modules/log_bot.py` | 908 | LogBot: логирование в бот/чат | `rcub-system::log_bot` | planned |
| `core/modules/man.py` | 1 485 | Man: справка по командам/модулям, пагинация | `rcub-system::man` | planned |
| `core/modules/security_module.py` | 1 886 | Модуль безопасности: доступы, чёрные/белые списки чатов | `rcub-system::security` | planned |
| `core/modules/settings.py` | 618 | Настройки юзербота (в т.ч. Heroku-алиасы import/export) | `rcub-system::settings` | planned |
| `core/modules/switch_inline.py` | 121 | Переключение inline-режима | `rcub-system::switch_inline` | planned |
| `core/modules/terminal.py` | 2 289 | Терминал: команды со стримингом вывода, слотами, stdin, кнопками | `rcub-system::terminal` (tokio::process) | planned |
| `core/modules/tester.py` | 1 506 | Тестер/диагностика юзербота, фейковые события | `rcub-system::tester` | planned |
| `core/modules/tr.py` | 204 | Tr: перевод/язык интерфейса | `rcub-system::tr` | planned |
| `core/modules/translations.py` | 366 | Модуль переводов/языковых пакетов | `rcub-system::translations` | planned |
| `core/modules/updates.py` | 554 | Проверка и установка обновлений модулей/ядра | `rcub-system::updates` | planned |
| `core/modules/userbot-backup.py` | 1 290 | Бэкап юзербота: шифрование (Fernet), sha256, экспорт/импорт | `rcub-system::backup` (совместимость формата — отдельно) | planned |

## 7. Веб-панель (`core/web`)

| Файл | Строк | Роль | Rust: модуль/крейт | Статус |
|---|---:|---|---|---|
| `core/web/__init__.py` | 13 | Экспорт веб-пакета | `rcub-web::lib` | planned |
| `core/web/app.py` | 79 | create_app/start_web_panel (aiohttp) | `rcub-web::app` (axum) | planned |
| `core/web/app_keys.py` | 17 | Ключи состояния приложения (AppKey) | `rcub-web::state` | planned |
| `core/web/auth.py` | 171 | Токены, хэширование, auth-middleware | `rcub-web::auth` | planned |
| `core/web/plugin_manager.py` | 103 | PluginManager веб-плагинов | `rcub-web::plugin_manager` | planned |
| `core/web/plugins/__init__.py` | 0 | Пустой пакетный маркер | — (структура крейтов) | planned |
| `core/web/plugins/api_extender/__init__.py` | 736 | API-extender плагин: расширяемый REST API, коды ошибок | `rcub-web::plugins::api_extender` | planned |
| `core/web/plugins/telegram_api/__init__.py` | 912 | Telegram API веб-плагин: сериализация сообщений, эндпоинты | `rcub-web::plugins::telegram_api` | planned |
| `core/web/routes.py` | 1 090 | Setup wizard API: маршруты первичной настройки | `rcub-web::routes` (+ static/templates как есть) | planned |

## 8. Inline-бот (`core_inline`)

| Файл | Строк | Роль | Rust: модуль/крейт | Статус |
|---|---:|---|---|---|
| `core_inline/__init__.py` | 15 | Экспорт inline-пакета | `rcub-inline::lib` | planned |
| `core_inline/api/__init__.py` | 42 | Экспорт inline API | `rcub-inline::api::mod` | planned |
| `core_inline/api/core.py` | 431 | Билдеры inline-результатов (text/photo/video/document) | `rcub-inline::api::results` | planned |
| `core_inline/api/inline.py` | 626 | InlineButton/InlineKeyboard, премиум-эмодзи кнопок | `rcub-inline::api::keyboard` | planned |
| `core_inline/bot.py` | 1 152 | InlineBot: провижининг бота, фильтры запросов/колбэков | `rcub-inline::bot` | planned |
| `core_inline/handlers.py` | 2 977 | Хендлеры inline-форм/колбэков, ожидание inline id | `rcub-inline::handlers` | planned |
| `core_inline/lib/__init__.py` | 6 | Экспорт InlineManager | `rcub-inline::manager` re-export | planned |
| `core_inline/lib/manager.py` | 262 | InlineManager со стороны бота | `rcub-inline::manager` | planned |
| `core_inline/strings.py` | 8 | Получение строк локализации для inline | `rcub-inline::strings` → `rcub-core::i18n` | planned |

## 9. Примеры, скрипты, упаковка

| Файл | Строк | Роль | Rust: модуль/крейт | Статус |
|---|---:|---|---|---|
| `doc/examples/bot_module.py` | 65 | Пример bot-модуля | `examples/bot_module.rs` (+ .py при PyO3) | planned |
| `doc/examples/echo_module.py` | 83 | Пример echo-модуля | `examples/echo_module.rs` (+ .py при PyO3) | planned |
| `doc/examples/greeting_module.py` | 73 | Пример greeting-модуля | `examples/greeting_module.rs` (+ .py при PyO3) | planned |
| `doc/examples/search_module.py` | 114 | Пример search-модуля | `examples/search_module.rs` (+ .py при PyO3) | planned |
| `doc/examples/test_module.py` | 493 | Большой пример/тестовый модуль со всеми возможностями API | `examples/test_module.rs` (+ .py при PyO3) | planned |
| `doc/examples/todo_module.py` | 127 | Пример todo-модуля | `examples/todo_module.rs` (+ .py при PyO3) | planned |
| `doc/examples/welcome_module.py` | 83 | Пример welcome-модуля | `examples/welcome_module.rs` (+ .py при PyO3) | planned |
| `scripts/update_system_module_hashes.py` | 121 | Обновление SHA-256 в `core/system_modules.json` | `xtask::update_hashes` | planned |
| `setup.py` | 25 | Упаковка Python-пакета | `Cargo.toml` workspace | planned |

## 10. Тесты (`tests`) → Rust-тесты соответствующего крейта

| Файл | Строк | Роль | Rust: модуль/крейт | Статус |
|---|---:|---|---|---|
| `tests/__init__.py` | 0 | Пустой пакетный маркер | — | planned |
| `tests/conftest.py` | 128 | Фикстуры pytest, mock-клиент | `tests/common/` + dev-dependencies | planned |
| `tests/mocks/telegram_client.py` | 61 | MockTelegramClient | `rcub-telegram` mock (`tests/common/mock_client.rs`) | planned |
| `tests/run_tests.py` | 62 | Запуск тестов с паттерном/coverage | `cargo test` (+ CI) | planned |
| `tests/test_alias_args.py` | 266 | Алиасы команд и аргументы | `rcub-loader/tests/alias_args.rs` | planned |
| `tests/test_api_extender.py` | 861 | Веб API-extender | `rcub-web/tests/api_extender.rs` | planned |
| `tests/test_api_protection.py` | 296 | Модуль api_protection | `rcub-system/tests/api_protection.rs` | planned |
| `tests/test_archive_manager.py` | 98 | ArchiveManager, zip-traversal | `rcub-loader/tests/archive.rs` | planned |
| `tests/test_arg_parser.py` | 459 | Парсер аргументов и pipeline | `rcub-core/tests/arg_parser.rs` | planned |
| `tests/test_cache.py` | 235 | TTL/LRU кэш | `rcub-core::cache` `#[cfg(test)]` | planned |
| `tests/test_callback_permissions.py` | 277 | Права колбэков, фабрика inline-кнопок | `rcub-core/tests/callback_permissions.rs` | planned |
| `tests/test_code_inline_api.py` | 306 | Inline API кнопок (рендер в dict) | `rcub-inline/tests/api.rs` | planned |
| `tests/test_commands.py` | 329 | Регистрация и исполнение команд | `rcub-loader/tests/commands.rs` | planned |
| `tests/test_database_manager_hard.py` | 237 | DatabaseManager, жёсткие случаи | `rcub-core/tests/db_hard.rs` | planned |
| `tests/test_db.py` | 339 | Операции БД | `rcub-core/tests/db.rs` | planned |
| `tests/test_debug_logging.py` | 136 | Debug-лог конфига, python-literal конфиги модулей | `rcub-core/tests/config_logging.rs` | planned |
| `tests/test_dependency_manager.py` | 81 | Установка зависимостей батчами | `rcub-loader/tests/deps.rs` | planned |
| `tests/test_emoji_parser.py` | 66 | Парсер эмодзи, UTF-16 длины | `rcub-core/tests/emoji.rs` | planned |
| `tests/test_evaluator.py` | 40 | Eval: возврат последнего выражения | `rcub-system/tests/evaluator.rs` | planned |
| `tests/test_events.py` | 348 | Middleware-цепочка, регистрация событий | `rcub-core/tests/events.rs` | planned |
| `tests/test_git_verify.py` | 366 | Верификация git-обновлений | `rcub-system/tests/git_verify.rs` | planned |
| `tests/test_group_ping.py` | 95 | Групповой ping, доступы security | `rcub-system/tests/group_ping.rs` | planned |
| `tests/test_guest_dispatcher.py` | 353 | Гостевые команды: register + dispatcher | `rcub-loader/tests/guest_dispatcher.rs` | planned |
| `tests/test_helpers.py` | 433 | Хелперы форматирования времени/дат и др. | `rcub-core/tests/helpers.rs` | planned |
| `tests/test_heroku_migration_compat.py` | 74 | Heroku-алиасы loader/settings/config | `rcub-compat/tests/heroku_migration.rs` | planned |
| `tests/test_heroku_module_compat.py` | 311 | Загрузка реальных Heroku-модулей через compat | `rcub-compat/tests/heroku_modules.rs` | planned |
| `tests/test_hikka_compat.py` | 1 842 | Hikka compat: импорты, security, checker | `rcub-compat/tests/hikka_compat.rs` | planned |
| `tests/test_hikka_detect_module_type.py` | 72 | Детект типа Hikka-модуля/библиотеки | `rcub-loader/tests/detect.rs` | planned |
| `tests/test_hikka_strings_shim.py` | 48 | Strings-шим Hikka | `rcub-compat/tests/strings_shim.rs` | planned |
| `tests/test_inline.py` | 1 918 | Inline-формы, rich inline | `rcub-inline/tests/inline.rs` | planned |
| `tests/test_inline_bot_provision.py` | 99 | Провижининг inline-бота | `rcub-inline/tests/provision.rs` | planned |
| `tests/test_integration.py` | 90 | Интеграционный тест ядра | `tests/integration.rs` (workspace) | planned |
| `tests/test_kernel.py` | 734 | Ядро, scheduler ядра | `rcub-core/tests/kernel.rs` | planned |
| `tests/test_kernel_pipeline_syntax.py` | 317 | Синтаксис pipeline ядра | `rcub-core/tests/pipeline.rs` | planned |
| `tests/test_key_guard.py` | 303 | Key guard (OpenSSH ключи) | `rcub-core/tests/key_guard.rs` | planned |
| `tests/test_langpacks.py` | 235 | Языковые пакеты YAML | `rcub-core/tests/langpacks.rs` | planned |
| `tests/test_logger.py` | 685 | Логгер, Telegram log handler | `rcub-core/tests/logger.rs` | planned |
| `tests/test_man_module.py` | 421 | Man-модуль, ремонт конфига, баннер | `rcub-system/tests/man.rs` | planned |
| `tests/test_message_helpers_utils.py` | 132 | HTML-очистка, обрезка с entities | `rcub-core/tests/message_helpers.rs` | planned |
| `tests/test_module_base_runtime.py` | 494 | Рантайм ModuleBase | `rcub-module-api/tests/base_runtime.rs` | planned |
| `tests/test_module_config.py` | 1 239 | Конфиг модуля, валидаторы | `rcub-module-api/tests/config.rs` | planned |
| `tests/test_module_group.py` | 331 | Группы модулей, владение командами | `rcub-loader/tests/module_group.rs` | planned |
| `tests/test_module_isolation.py` | 653 | Изоляция модулей, kernel/client proxy | `rcub-loader/tests/isolation.rs` | planned |
| `tests/test_module_loader.py` | 1 963 | Загрузчик модулей, trust protection | `rcub-loader/tests/module_loader.rs` | planned |
| `tests/test_modules.py` | 555 | Системные модули loader/command | `rcub-system/tests/modules.rs` | planned |
| `tests/test_permissions.py` | 297 | Permission manager, конкурентность | `rcub-core/tests/permissions.rs` | planned |
| `tests/test_platform_utils.py` | 48 | Детект платформы, шорткаты | `rcub-core/tests/platform.rs` | planned |
| `tests/test_register.py` | 699 | Register, префиксы аккаунтов | `rcub-loader/tests/register.rs` | planned |
| `tests/test_repository_manager.py` | 155 | RepositoryManager | `rcub-loader/tests/repository.rs` | planned |
| `tests/test_restart_utils.py` | 127 | Безопасный рестарт | `rcub-core/tests/restart.rs` | planned |
| `tests/test_scheduler.py` | 390 | Scheduler | `rcub-core/tests/scheduler.rs` | planned |
| `tests/test_security_chats.py` | 395 | Security: чёрные списки/игнор чатов | `rcub-system/tests/security_chats.rs` | planned |
| `tests/test_security_paths.py` | 65 | Пути сессий/безопасности | `rcub-telegram/tests/security_paths.rs` | planned |
| `tests/test_stress.py` | 460 | Стресс/производительность scheduler | `rcub-core/tests/stress.rs` (ignored/bench) | planned |
| `tests/test_terminal_buttons.py` | 242 | Кнопки терминала (stdin/exit/next) | `rcub-system/tests/terminal_buttons.rs` | planned |
| `tests/test_tg_emoji_downgrade.py` | 149 | `<tg-emoji>` → tg://emoji для не-Premium | `rcub-telegram/tests/emoji_downgrade.rs` | planned |
| `tests/test_web_auth.py` | 144 | Веб-auth middleware | `rcub-web/tests/auth.rs` | planned |

## Порядок переноса (предложение)

1. `rcub-core` база: config/db/cache/scheduler/logger/i18n + типы — без Telegram.
2. `rcub-telegram`: клиент/сессии/типы сообщений (замена Telethon-MCUB — главный внешний риск).
3. `rcub-module-api` + `rcub-macros` + `rcub-loader` (register/dispatcher/proxy/protection).
4. `rcub-inline` и `rcub-web` (Bot API / axum — независимы от MTProto-части).
5. `rcub-system`: системные модули по одному, начиная с мелких (`switch_inline`, `tr`, `installation`).
6. `rcub-compat`: Hikka/Heroku поверх PyO3 — последним, после решения по встраиваемому Python.
7. Тесты переносятся вместе со своим крейтом, а не отдельным этапом в конце.


## Этап 3 — остаток закрыт

- BotFather-провижининг: auto reuse/createBot/BotFather dialog, /setinline и /setinlinefeedback точными шагами; подключён в main при отсутствии токена.
- Нативные MTProto rich PageBlock, rich files upload, send/edit/get rich, inline rich result.
- Python-модули: client actions исполняются Rust, кнопки/формы/callback, pip # requires, import_lib. Raw TL: известные конструкторы оригинала; неизвестный raw — честный RCUB_UNSUPPORTED_RAW.
- Web telegram_api/setup реальны поверх сессии; bot verify/start/auto_create.
- .enc Fernet совместим, cloud/scheduled backup, update apply с подписью, @username resolve.
- Живой тест на устройстве не проводился — нужен тест Эми: .ping/.man, её модули, inline-форма.

## Финальная интеграция (2026-12-29, вечер)

- Команды Python-модулей: `dispatch_full_extra` с полным `message_json`
  (media/entities/sender/chat/reply_to/fwd/action/rich) в owner-,
  pipeline- и admin/sudo-copy путях main; guest-query — без сообщения.
- События модулей из апдейтов user-клиента: `messageedited` (параллельно
  диспетчеру), `messagedeleted` (+raw-блок `UpdateDelete[Channel]Messages`),
  service → `chataction` через watcher (один раз), raw TL → `raw`
  (Telethon-имя `__type__`, типизированные поля частых вариантов, debug
  для остальных), read → `messageread`, typing/status/name →
  `userupdate`, join-request → `joinrequest`. Доставка только если модуль
  зарегистрировал тип (`event_types`), выводы рендерятся (detached —
  по chat_id). Album-событие и middleware не подключены.
- `setlang`/`reloadlang` → `py.set_language` (owner, pipeline,
  admin/sudo-copy, /init-колбэк): langpack YAML перечитывается,
  `self.strings` и `on_language_change` обновляются.
- Релиз arm64: `rcub` + `run.sh` + `config.example.json` + README +
  PARITY + DESIGN-COMPARE + `modules_loaded/` + `core/langpacks/*.yaml`
  и `core/langpacks/icons/material.yaml` из оригинала.
- Проверка: `cargo test` 91 passed; arm64-бинарь собран
  `aarch64-linux-android`. Живой тест на устройстве/аккаунте не проводился.

## Round 2026-12-29 night: restart/cfg/log_bot/forms/Ataraxia/Hotaru
- Restart/stop text: RCUB (was MCUB wordmark). Loaded message =
  original kernel_lifecycle design: "Your RCUB is fully loaded!" +
  Kernel: Xs. Modules: Ys. (errors variant with module list).
- Forms persist to .rcub_forms.json across restart: old cfg/form
  buttons keep working after .restart.
- Terminal quiet: no inline ready/chosen/callback/bot-message logs,
  no curl/409 inline errors, no MESSAGE_NOT_MODIFIED, sidecar
  info/loaded chatter filtered. Errors/tracebacks still print.
- core_inline package stubbed (EmyShotGPT warning gone).
- log_bot: startup message original design (RCUB 2.4.8 started,
  commit/branch/update status/prefix), chat id from
  module_configs.log_bot.chat_id, 60s update-check loop with
  commit list + update hint. Banner media/placeholders/auto-update
  click still not ported.
- Ataraxia modules (git.break.wtf/xenside/ataraxia, Hikka API):
  ataraxia.loader/utils/security/validators/types/inline/geek/
  translations (shared top-package surface: sudo/support/
  guest_command/bot_command/get_guest_handlers/full validators,
  loader.security is ataraxia.security), inline.screens.Screen
  (table/row/keyboard/footer-close/tap+input args+kwargs/toast/
  premium, HTML escaping, form security defaults govern taps,
  module-owned tap tokens), inline.form Screen positional/
  rich_html/text/reply_markup, inline.show inherits form
  security, edit_rich(html=Screen), relative
  `..inline.screens` mirror, unknown ataraxia.* = ImportError,
  ataraxiatl alias (incl. bots.CheckUsername raw arm). Guest
  dispatch keeps RCUB semantics (owner/sudo/admin or tsec grant
  guest:<cmd>) - documented incompatibility, not guest-for-all.
  Examples: examples/guest-bot/ataraxia_guest_bot.py,
  examples/ataraxia-screen/ataraxia_screen.py; integration test
  ataraxia_screen_guest_compat. UsernameChecker original loads:
  un/uchk, usage OK host-side. Gaps: icon/fallback/t/premium
  render, table(keys=True) semantics unverified, raw errors
  untyped.
- Hotaru: builtin HotaruMCUB module auto-installed to
  modules_loaded (RCUB_NO_HOTARU=1 opts out); .iload reply
  .hmod/.hkernel -> ld, .hbk -> hbackup; hotaru_sdk/hotaru
  packages in sidecar (Cog/Module/command/listener/task(seconds)/
  screen/subscribe/...); manifest banner/after/inline_commands/
  bot_commands/template_fields/extensions; SDK hotaru.toml
  [package]/[permissions]/[config]; capabilities +inline/modules/
  assets/forum/logs/fetch; ctx.state synchronous KV + pointer;
  .hkernel JSON (order/children) parsed. Upstream gaps remain:
  namespace sandbox, HBK2/3/4, kernel graph routes/wasm, Ed25519
  .sig, ctx ui/screens/rich/ext/tools full surface.

## Elys modules (ZavozDevs/Elys, upstream elys v0.1.1)
- Сверено с upstream `elys/loader.py` __all__, `elys/inline/*`,
  `elys/utils/*` __all__ и импортами `elys/modules/*.py`
  (audit_full/12 закрыт по P0/P1, кроме транспорта ниже).
- Пакеты настоящие, не stub: elys.loader/utils(+args/entity/
  messages/other/platform/git/network/placeholders/rich/elys)/
  security/validators/types/inline(.types/.core/.form/.gallery/
  .list/.events/.utils/.query_gallery)/database/emojis/pointers/
  log/libraries/modules/translations/main/version. Относительные
  `from .. import loader, utils, main, security, translations,
  version, emojis`, `from ..inline.types import InlineCall`,
  `from ..database import Database`, `from ..inline.form import
  Form`, `from ..utils.rich import rich_message_to_html`
  разрешаются в те же объекты (зеркала rcub_modules.*).
  Неизвестный `elys.<xyz>`/`..xyz` — честный ImportError.
- elys.database.Database(client) — фасад на персистентный
  sidecar-db (get/set/pointer), не пустышка. elys.version
  __version__ = (0, 1, 1); относительный ..version/main —
  кортеж версии RCUB. translations: Strings/Translator/
  SUPPORTED_LANGUAGES/translator; main.elys.ready — set Event.
- loader: need_update — bot-update handler (inline_query/
  callback_query/chosen_inline_result реально диспатчатся,
  остальные BotUpdateType только регистрируются), ratelimit
  голая и с аргументами, guest/bot_command, group_admin_*,
  ConfigCategory(name, *values, doc=) в ModuleConfig, Command/
  StringLoader/Modules/Database/Strings/Translator/
  InlineManager, VALID_PIP/APT_PACKAGES (#requires/#packages),
  LOADED_MODULES_DIR/PATH, loader.security/utils/types.
- inline: InlineCall/BotInlineCall/BotInlineMessage/BotMessage/
  InlineQuery(e400..e500, builder)/InlineUnit — отдельные
  классы; form(text, message, reply_markup), gallery(message=,
  next_handler=[url]|callable, caption=str|list|callable),
  list(message, strings, custom_buttons=), generate_markup
  (markup_obj=, action/input/style/emoji_id, токены живые),
  build_pagination (1-based), sanitise_text, check_inline_
  security, query_gallery, article, bot_id (env/.rcub_inline_
  offset), bot.send_document/photo/file, _units/_custom_map.
- utils: настоящие validate_html/remove_emoji/mime_type/
  get_topic(+id)/get_lang_flag/escape_quotes/escape_non_html/
  get_kwargs/get_args_bool(on/off)/iter_attrs/check_url,
  placeholders-реестр, uptime/ram, format_file_size и прочие
  имена upstream __all__; дубли ключей убраны.
- elystl алиас telethon (tl.custom/hints/sessions/extensions.
  html/errors.rpcerrorlist импортируются); форк-добавки ElysTL
  поверх telethon не воспроизведены, raw TL — потолок известных
  Rust arm'ов, ошибки raw не типизированы elystl.errors.
- Тест: `elys_compat_loads_upstream_module_surface` (синтетика
  по upstream-паттернам: импорты, database persist, form+
  callback press, gallery/list, utils, inline article) +
  host smoke через протокол sidecar. Живой upstream-модуль
  целиком и устройство не тестировались.

## Round 2026-12-29 late: Hotaru compat in loader, installed commands
- HotaruMCUB user module removed: no auto-install to modules_loaded,
  legacy file deleted on start and skipped by sidecar loader.
  Hotaru logic is internal loader compat (.rcub_hotaru_compat.py
  next to sidecar); .im reply/URL .hmod/.hkernel/.hbk/archives and
  Classic HOTARU={} .py go through it directly, bypassing registry.
- Installed module commands fixed: py commands dispatch before
  system/builtin handlers (except core loader/config/man/restart),
  duplicate command registration is last-wins, bot/guest channel
  commands no longer block owner commands of the same name.
- setprefix: plain `.setprefix !` no longer fails with
  "Owner target is invalid" (owner id passed from main, persisted
  to config, env fallback; reply and @username targets resolved).
- All installed modules from all compats are user modules in
  man/cfg: sidecar module names + command meta synced into system,
  Hotaru .hmod commands registered in main registry with manifest
  name, cfg lists every user module, module config defaults are
  published to config.json module_configs and cfg edits merge back
  into sidecar config.

## Round 2026-12-29 audit: installed-module commands, second pass
- Per-file isolation in sidecar load_all: bind/register/module-level/
  pending/lifecycle errors are recorded per file and no longer kill
  every later module; on_load/client_ready errors reach load_errors.
- .im/.dlm install check is honest: sidecar missing, new load errors
  (diff vs before reload) or a declared command owned by another
  module all roll back; command list comes from the registry
  (stem-matched command_meta), not source-text guessing.
- Duplicate commands: modules load oldest-first by mtime, so the
  just-installed module wins; stale aliases of a replaced command
  are dropped; conflicts are reported in ready/conflicts.
- Hotaru compat no longer overwrites user commands (ld/ht/hotaru/
  hmods/...): compat registration skips names a user module owns;
  .im package install still bypasses the registry. Installed .hmod
  commands replace compat only, not user .py commands. aiohttp is
  installed via the compat requires header before it loads.
- Dispatch protocol carries found/denied: py-first has no
  command-name cache gate (regex/guest/bot/runtime commands work),
  denied does not fall through to the system namesake, and the same
  rule applies in pipelines and admin/sudo copies.
- register.command() from on_load/client_ready is drained after
  lifecycle; module-level Hikka/Heroku/Elys/Ataraxia foocmd and
  hello_cmd register (hello, not hello_); bare @command/@bot_command/
  @guest_command/@inline derive the name from the function;
  Register.bot_command/guest_command keep their channel and aliases.
- Dead sidecar: request retries once after respawn+reload when
  nothing was sent; reload respawns and retries once on failure;
  failed load_all clears the stale command/module cache.
- Watcher dispatch is skipped when no watchers and no
  newmessage/chataction handlers exist; client-action RPC is bound
  by the request deadline.
- .im <url>.py installs directly (dlm path); .PY files accepted,
  non-.py replies rejected; Classic Hotaru sniff requires
  HOTARU = { so ordinary HOTARU_* variables stay normal modules.
- Tests: 104 passed, incl. installed_module_commands_audit_cases.
  Device test still needed.

## Round 2026-12-29 night: forms after restart + hard startup optimization
Forms after .restart:
- Root cause 1: Bot API transport is a curl subprocess; the
  getUpdates long-poll curl orphaned by exit(42) kept holding the
  bot update stream (~40 s), new process got 409 + 15 s backoff.
  Curl pids are tracked and killed before restart/stop/pool-death
  exit; kill_on_drop set; 409 retry is 1 s.
- Root cause 2: module-form callback/input-temp handler tokens
  lived only in sidecar memory. Resolvable descriptors (bound
  method/module function + JSON args) persist to
  .rcub_callbacks.json and rebind after load_all; closures/lambdas
  and non-JSON args keep old behavior.
- Inline bot polling + MTProto bot client start in parallel with
  auth/modules (persisted forms answer during load), not after
  modules+web+provisioning.
Startup (device was Kernel 1.35 s / Modules 3.91 s, MCUB 0.94/1.22):
- Modules load in parallel with connect/auth (was sequential).
- get_me first, is_authorized only on login path (one roundtrip
  saved); get_me action cached at boot for module on_load calls;
  Hotaru compat no longer does its own get_me RPC.
- Sidecar launched via importlib so __pycache__ bytecode is reused
  (host: 0.34 s -> 0.14 s sidecar start); lazy imports
  (importlib.metadata/urllib/shlex/pprint/subprocess).
- Config sync batched: one config.json rewrite per load_all
  instead of per module bind; kernel config mtime-cached;
  db saves deferred during load; deps positive-cache on disk.
- Langpacks: only current+fallback locales parsed, not all packs.
- Web panel bind deferred to a task.
- Tests: 105 passed incl. form_callback_survives_sidecar_restart.
  Device timing/forms retest needed; modules untouched.
- Each compat is its own folder: src/compats/{telethon,hikka,
  heroku,elys,mcub,ataraxia,hotaru}/compat.py (+ hotaru/loader.py),
  mirrored at runtime to compats/<name>/ next to the sidecar and
  loaded from there; no compat code in modules_loaded.
- Audit follow-ups: poll_ready gate (form sends wait up to 20 s for
  first successful getUpdates after restart), FormStore persist
  serialized with unique tmp + load-error log, fresh getMe username
  wins over stale config, web panel no longer starts a second bot
  poller, langpack CSafeLoader + get_available_locales from
  filenames. Not done: concurrent lifecycle, lazy Hotaru.
- Restart forms still dead on device (quiet log): the curl kill
  used an external `kill` binary (shell builtin only in
  Termux/Alpine -> silent failure, orphan held getUpdates ~40 s
  in suppressed 409s); now kill(2) syscall + bounded death wait.
  Poll loop could also hang forever on an unbounded MTProto rich
  answer (wedged bot session) and block on the bounded 64-event
  channel before the receiver started; rich/Bot API answers are
  timeout-bounded with plain fallback, the event channel is
  unbounded, getUpdates offset persists per bot_id
  (.rcub_inline_offset, no replayed batch), webhook-409 retries
  deleteWebhook, bot session open/auth are timeout-bounded, and
  the log now prints `inline bot ready` on first successful
  getUpdates plus throttled 409/curl errors instead of silence.
  Tests: 109 passed. Device retest needed.

## Round 2026-12-29 night: Telethon stub/TLObject (audit_full/06)
- TL registry generated from grammers-tl-types 0.12 api.tl
  (layer 233, 2605 constructors: id + fields in Telethon
  __init__ order) in src/compats/telethon/tl_registry.py,
  mirrored next to the sidecar, loaded lazily on stub install.
- One canonical class per constructor across telethon/herokutl/
  hikkatl/ataraxiatl/elystl/pixelazertl and types/tl.types;
  tl.types.* are TLObject, tl.functions.* are TLRequest with
  positional fields mapped (InviteToChannelRequest("chan", [..])
  .channel/.users work). Explicit Message=Event, User/Chat/
  Channel, Peer*, InputPeer*, MessageEntity*, Photo/Document,
  rights are TLObject subclasses with real CONSTRUCTOR_ID,
  to_dict/stringify/eq/hash; TL positional constructors fixed
  (User(5, 999, "Ann"), Message(id, peer, date, text),
  Document(id, access_hash, ...)). Unknown attributes/names in
  utils/custom/events/... raise AttributeError, no truthy stubs.
- events.*.Event on all 12 builders; StopPropagation stops the
  chain; incoming/outgoing=False, chats/from_users accept
  entity/peer/username, bytes patterns. Raw handlers get the TL
  update object (isinstance types.UpdateNewMessage) and see new/
  edited messages via synthesized updates. date/edit_date are
  timezone-aware datetimes; sender/chat fallbacks are
  User/Chat/Channel; reply_to/fwd_from and media
  attributes/thumbs are TL objects, file_reference is bytes.
- custom is a real module (Message/Dialog/Draft/Button/
  RichBuilder), sessions/hints/__version__ present, utils honest
  minimum (parse_phone/sanitize_parse_mode/is_list_like/
  get_extension/split_text/surrogates), extensions.html/markdown
  parse+unparse produce MessageEntity* with UTF-16 offsets.
- Test: sidecar_telethon_stub_tlobject_and_events (probe module:
  annotation events.NewMessage.Event, tl.functions identity,
  filters/StopPropagation/raw) + host protocol harness run.
  Not done: real-telethon mode still gives real types (two
  universes, audit step 1), Album/InlineQuery/CallbackQuery/
  GuestMessage delivery (Rust), binary TL __bytes__ (core only),
  event.reply() returning sent message, entity access_hash from
  Rust. Cargo test blocked by parallel main.rs WIP errors.

## Guest/bot команды всех фреймворков (2026-12-30)
- Каналы изолированы в sidecar (`channel` в запросе): owner-префикс не
  запускает guest/bot-only хендлеры, guest/bot не запускают owner.
  `PyModules::dispatch_channel("guest"|"bot"|"command", ...)`.
- Bot: модульные `@bot_command` реально диспатчатся из BotCommand
  (раньше только системные start/profile/ping/init/delete_mcub_bot,
  остальные молча терялись); семантика оригинала — без is_allow,
  только chat blacklist + security-флаги хендлера.
- Guest: `is_allow("guest:<cmd>")` как в оригинале — базовых guest
  команд нет (даже man/t требуют owner/sudo/admin или грант, t=шелл),
  miss/denied = тишина; парсинг упоминания только своего бота, args
  дословно; префикс `@bot .man`; follow-up reply на guest-ответ
  (карта trigger/ответ via_bot, TTL 1ч, права перепроверяются);
  inline-статья `executive: <cmd>` + Execute (owner, постит
  `@bot <cmd>`); event.guest_command/guest_args/guest_argv/channel.
- Регистрация во всех фреймворках: MCUB нативно, Hikka/Heroku/Elys/
  Pixelazer/Ataraxia `@loader.guest_command/@loader.bot_command`,
  Hotaru + hotaru_sdk и манифест .hmod `guest_commands`/`bot_commands`
  (+ маркеры Cog). Register.get_guest_commands/get_bot_commands/
  get_module_guest_commands/unregister_* как в оригинале.
- Примеры: `examples/guest-bot/` (7 фреймворков + README семантики),
  тест `guest_bot_examples_all_frameworks`; sidecar host-прогон всех
  примеров: owner/guest+alias/bot + изоляция каналов — OK. Живой
  guest mode на устройстве не проверялся (нужен BotFather guest mode).

## Round 2026-12-30: Modules 5.8 s speed + compat P0
- Speed (module code untouched): compat files load via
  SourceFileLoader bytecode cache instead of compile(source)
  every boot; requires scan skips tokenize when no
  requires/scope/dependencies substring; one read fills deps +
  framework cache; all declared deps install in ONE pass before
  exec (was per-module serial); dist-cache writes batched;
  pip recent-failure is respected even on missing-import force
  (a failing ntgcalls/py-tgcalls pip run no longer taxes every
  restart; manual installs are seen via import visibility).
- Dragon: on_callback_query/on_inline_query routing,
  CallbackQuery/InlineQuery answer/edit, send_media_group,
  copy_message/copy_media_group, handlers classes.
- P0 audit fixes: inline-temp fail-closed (empty allow =
  owner-only), callback restore strict (stem|name)+class with
  ambiguity refusal, entity_json_peer carries access_hash,
  telethon client send_album/safe_send_message.
- Tests: cargo test 152/152 before this round's P0/dragon
  additions; rerun after. Device timing retest needed
  (second restart: bytecode caches warm).

## Round 2026-12-30: installation guides + Pixelazer stable
- Installation guides (Termux/Arch/Debian) and support link point at
  emilyyessheis/RCUB and https://t.me/+kwehq1TcgnVhZjcy everywhere:
  hardcoded guide in main.rs, support_text, and all five langpacks
  (stale MCUB-fork clone/pip guides removed from langpacks too).
- Pixelazer compat is stable (100% of its surface, beta label
  removed in README): honest known import tree
  (_StubFinder._PIXELAZER_KNOWN, unknown pixelazer.* = ImportError),
  pixelazer.libraries is a real package with import_lib/Library.
  Proven on real UsernameColor + pixelazer_compat_full_surface
  (all submodules, watcher, inline handler, config facade).
- Version 2.4.10. Tests: 155/155.

## Round 2026-12-30: .update process in one message (2.4.13)
- `.update` edits the SAME message through every real stage
  (checking release -> downloading -> verifying SHA256 -> unpacking
  -> installing -> restarting) as a visible checklist; the blocking
  handler emits progress events, main.rs applies the edits. The
  git/url update paths emit their real stages too.
- Header is a masked link (RCUB vX.Y.Z -> github.com/emilyyessheis/RCUB,
  no raw URL text); premium emoji are href form
  (`tg://emoji?id=`, existing IDs only), degrading to plain without
  Premium. `.checkupdate` masked/href too.
- After the restart the same message keeps the checklist and ends
  with "Restart successful! Current version: v2.4.13" (restart.tmp
  `update` marker + saved checklist), never the generic
  fully-loaded text. Plain `.restart` unchanged.
- Version 2.4.13. Tests: 157/157. Device test pending.

## Round 2026-12-31: compats completeness + Open inline form (2.4.26)
- All compats audited statically against upstream clones and fixed
  toward completeness: shared sidecar (SecurityManager rules +
  client.dispatcher.security, allmodules register/unregister/
  dispatch/aliases/reload_translations/send_config_one/
  send_ready_one, database asset channel + legacy owner fallback,
  real censor/relocate_entities/find_caller/platform/git utils,
  async signatures, framework-aware relative version/main identity,
  per-compat load isolation so one broken compat no longer kills
  the sidecar, inline.bot facade + answer_guest kwargs forwarding).
- Ataraxia/Elys: full package trees, loader.Database/
  get_module_hash/Placeholder, screen helpers, "Rise"/(0,1,1)
  identity, scoped sudo/support no-op semantics, real emojis
  registry, ElysException, pointers middleware, inline mixins,
  known-tree silent stubs replaced by real facades or honest
  ImportError.
- Dragon: utils.* completed, admin client methods, ChatType
  str-Enum, errors/types/submodule tree, pyrogram.raw bridge via
  Rust raw arms (incl. new GetAuthorizations/ResetAuthorization/
  ReportSpam/DeleteParticipantHistory/ReadMentions/ReadReactions/
  EditChatDefaultBannedRights), ContinuePropagation, async
  filters.create; all 24 upstream core modules import and register
  in the harness (was ~9/23).
- Hotaru: enforcement closed (no ctx.client/kernel, capability
  checks everywhere, shell env/cwd confined, unknown capabilities
  rejected, wider AST check, honest consent), SDK dispatcher
  semantics (checks/cooldown/concurrency/hooks/groups/subcommands/
  service/subscribe/screen-inline-callback routing, typed args),
  whole-package preservation (assets/locales/migrations/wheels,
  ctx.asset), cap() inline/modules/forum, lifecycle unload hooks,
  upstream .hbk/.hkernel detected and rejected honestly instead of
  silently mapped. Still impossible in this architecture: real
  namespace/seccomp sandbox, raw MTProto cap, upstream .hbk
  restore, microkernel graph execution, Ed25519 verification.
- Stable/internal: mcub kernel_proxy/EventProxy, hikka/heroku
  log/_internal/LocalStorage/inline mixins (relative-import probes
  22 fail -> 0), tetko honest dispatcher, pixelazer full tree,
  telethon stub gaps closed (11 fail -> 0). False "100%" claims
  removed from tetko/pixelazer READMEs.
- Open inline form like the original MCUB: while a form's inline
  query/click is in flight, a localized placeholder
  (langpack kernel.open_inline_form, original custom emoji) sits
  in the chat, is deleted when the form lands, and is edited into
  kernel.open_inline_form_error on outright failure.
  RCUB_OPEN_INLINE_FORM=0 disables it.
- Version 2.4.26.
- .im reply fix: module files whose names contain -, spaces, dots,
  parentheses, Cyrillic etc. install under a sanitized stem
  (loader::sanitize_stem) instead of "Reply to a .py file";
  dlm/url installs and canonical module names sanitize the same way.

## Round 2026-12-31: dragon removal + boot speed + update design (2.4.27)

- Dragon-Userbot compat deleted (compat.py 5201 lines, examples,
  detection, hooks, tests). pyrogram/dragon stay pip-blocked;
  hikka.compat.dragon honest-errors; DragonModule marker kept.
- Lazy compats: boot loads telethon + frameworks detected in
  installed modules; _LazyCompatFinder loads the rest on first
  import (.im/eval/runtime). RCUB_LAZY_COMPATS=0 = eager.
  Bytecode caches (sidecar/compats/TL registry/modules),
  scan-cache v2 with header metadata, pip fast-path, [boot]
  timing summary line.
- .update redesign: single stage line, href premium emoji,
  Checking -> Update found -> Restarting -> Update to vX.Y.Z
  successful with release link.
- Version 2.4.27.

## Round 2026-12-31: full optimization + ataraxia/mcub/hikka/heroku completion (2.4.28)

- Parallel lifecycle (semaphore 8, 15s timeout, ContextVar state),
  python3 -S sidecar, lazy heavy imports, deferred inline
  provisioning, refresh_meta fingerprint no-op, restart 3s->1.2s.
- Ataraxia: 442/875 -> 874/875 public names; utils.output,
  Pages, file_id codec, token_obtainment, security masks.
- MCUB core imports 103/335 -> 287/335 (0 missing, 48 honest),
  defs 139/139; Hikka defs 258/278 -> 278/278; Heroku imports
  62/68 -> 68/68, defs 331/398 -> 398/398.
- Sidecar integration: ataraxia known-tree, validators on all
  tops, MCUB inline callback dispatch + wait_inline_id resolver,
  heroku clone identity normalization.
- Update success 🎉, .compats emoji refreshed. Version 2.4.28.

## Round 2027-01-01: MCUB testing port + restart speed (2.4.29)

- Ported from MCUB-fork testing (21 commits): call.form snapshot
  on InlineCall, answerInlineQuery pre-send connect retry
  (curl exit 6/7 only), tg-emoji preservation pinned, BotFather
  limit/prompt gates, repository no-redirect fetch, zip restore
  quotas/symlink refusal, web X-Frame-Options/Referrer-Policy,
  RCUB_AUTO_GENERATE_TOKEN, constant-time sha compares.
  Not applicable: aiogram removal, CI, upstream tests.
- Restart: langpack section cache, restart edit/log send off
  boot path (spawn), update restart grace 1.2s -> 400ms,
  [boot] rust timing line, run.sh chmod only when needed.
- Honest remainder: native mcub modules still pull hikka compat
  (mcub compat reads shared hikka objects at load).
- Version 2.4.29.

## Round 2027-01-01: TETKO compat removal (2.4.30)

- Deleted src/compats/tetko (1370 lines) + examples/tetko,
  detection, lazy deps, .compats entry (now 6). core.tetko
  honest-errors; tetko stays pip-blocked.
- Version 2.4.30.

## Round 2027-01-01b: multi-file compats + review fixes (2.4.30)

- Pixelazer compat removed (pip-blocked, honest import
  failure); .compats lists 6.
- Every compat split into per-area part files behind a thin
  compat.py entry (_exec_compat_parts, shared globals,
  bytecode-cached); equivalence checked by AST name sets.
  Hotaru loader and TL registry are shims over part files.
- Terminal redesign: banner + phase lines, tty-only color.
- External review fixes: src/mirror deleted, Docker PATH,
  bot token out of curl argv (stdin config), config and
  langpack caches keyed by content, rust-version 1.89.

## Round 2027-01-01c: terminal module sync (2.4.31)

- Startup terminal reverted to MCUB style ([booting] lines,
  gradient RCUB banner); compact design dropped.
- Terminal system module synced to latest MCUB terminal.py
  (2289 lines): langpack strings, config defaults, piped
  mode, update loop intervals, elapsed, busy silence,
  notify/output_file replies, rich-card file embed, premium
  emoji downgrade, iterm reply_to.

## Round 2027-01-01d: terminal double form + boot speed (2.4.32)

- Rich terminal sent both rich and plain forms: rich form
  delivered but inline id wait timed out at 5s, caller then
  opened plain. FormDelivery states now forbid duplicate
  fallback; late chosen_inline_result binds in background.
- Module load: pip checks + code prefetch parallel with
  compats, versioned specs dist-cached, prune after ready,
  [boot] phase breakdown always.
- Inline: spawned form answers, 4s+4s rich/plain budgets,
  5s curl budget for answer calls.

## Round 2027-01-01e: update channels (2.4.33)

- Stable/Fast channels: first .update inline form, .updatecfg,
  langpack strings, colored buttons.
- Hotfixes from hotfixes branch: manifest + sha256 + min core,
  sidecar-only restart, rollback, promotion for Stable.
- Fast core: prerelease installs, background prefetch cache.
