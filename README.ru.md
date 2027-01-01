[English](README.md) · **Русский** · [Українська](README.uk.md)

<div align="center">

<img src="assets/logo.png" alt="RCUB logo" width="180"/>

# RCUB

**MCUB, Built in Rust**

Автор: **@buthot**

[![Version](https://img.shields.io/badge/version-2.4.38-blue)](https://github.com/emilyyessheis/RCUB/releases)
[![License](https://img.shields.io/badge/license-MIT-green)](LICENSE)
[![Releases](https://img.shields.io/github/v/release/emilyyessheis/RCUB)](https://github.com/emilyyessheis/RCUB/releases)
[![Stars](https://img.shields.io/github/stars/emilyyessheis/RCUB)](https://github.com/emilyyessheis/RCUB/stargazers)

</div>

RCUB — Telegram-юзербот: дизайн, команды и формат `config.json` от
MCUB-fork, а ядро переписано с нуля на Rust (grammers MTProto).
Python-модули продолжают работать — они крутятся в сайдкаре за
компат-слоями под каждый фреймворк, поэтому модули от MCUB, Hikka,
Heroku и других ставятся одинаково: ответом `.im` на файл.

> ⚠️ **Бета:** RCUB — бета-софт. Сделай бэкап сессии и конфига, жди
> багов и присылай их с логами. Запускай ровно **одну** копию на
> аккаунт / инлайн-бота — второй поллер крадёт инлайн-апдейты и ломает
> формы (`409 Conflict`).

## Почему RCUB

- 🦀 **Ядро на Rust** — MTProto, диспетчер, инлайн-формы и веб-панель
  в одном нативном бинарнике (grammers), Python не в горячем пути.
- ⚡ **Быстрый рестарт** — ленивые компаты, кэши байткода и метаданных,
  параллельный lifecycle модулей; строка `[boot]` показывает, куда
  ушла каждая миллисекунда.
- 🧩 **Компаты модулей** — MCUB, Hikka и Heroku стабильны; Ataraxia,
  Elys и Hotaru (`.hmod` / `.hkernel` / `.hbk`) в бете. Каждый компат —
  настоящий многофайловый пакет в `src/compats/`.
- 🔃 **Каналы обновлений** — Stable или Fast, выбор инлайн-формой.
  Хотфиксы Python-части едут с ветки `hotfixes` и применяются **без
  рестарта ядра**; Fast ещё и получает pre-release сборки ядра,
  скачанные заранее в фоне.
- 🪟 **Инлайн-формы** — формы в стиле MCUB: цветные кнопки, премиум-
  эмодзи и плейсхолдер «Открываю инлайн форму...».
- 🌐 **Веб-панель** — мастер настройки и настройки на порту 8080,
  только localhost и под токеном.
- 💻 **Терминал** — модуль terminal из MCUB, синхронизирован с
  последним апстримом: rich-карточки, слоты, piped-режим,
  background-уведомления.
- 📱 **Работает везде** — Termux (arm64), статический бинарник Linux
  x86_64, Docker (amd64 + arm64).

## RCUB vs MCUB-fork vs Hikka

| | RCUB | MCUB-fork | Hikka |
|---|---|---|---|
| Ядро | Rust (grammers MTProto) | Python (Telethon) | Python (Telethon) |
| Язык модулей | Python (сайдкар) | Python | Python |
| Свои модули | нативные MCUB | нативные MCUB | нативные Hikka |
| Чужие модули | компаты Hikka, Heroku, Ataraxia, Elys, Hotaru | компат Hikka | — |
| Обновления | каналы Stable/Fast, хотфиксы без рестарта ядра, проверка digest | git / релиз | git |
| Платформы | Termux arm64, Linux x86_64, Docker | Linux, Termux, Docker | Linux, Termux, Docker |
| Формат конфига | `config.json` от MCUB | `config.json` от MCUB | свой |

RCUB сохраняет внешний вид, команды и конфиг MCUB, поэтому переезд —
это скопировать `config.json`, сессию и модули. Честный остаток по
компатам — в [`PARITY.md`](PARITY.md), сравнение дизайна — в
[`DESIGN-COMPARE.md`](DESIGN-COMPARE.md).

## Установка

### Termux (Android, arm64)

```bash
pkg install -y python curl tar && mkdir -p ~/rcub && cd ~/rcub && curl -L -o RCUB-arm64.tar.gz https://github.com/emilyyessheis/RCUB/releases/latest/download/RCUB-arm64.tar.gz && tar -xzf RCUB-arm64.tar.gz && ./install.sh && ./run.sh
```

Обновление — та же распаковка поверх существующей папки, `config.json`,
сессия и модули сохраняются, — или просто `.update` внутри RCUB.

### Linux x86_64

```bash
sudo apt update && sudo apt install -y python3 python3-venv curl git tar
mkdir -p ~/rcub && cd ~/rcub
curl -L -o RCUB-linux-x86_64.tar.gz https://github.com/emilyyessheis/RCUB/releases/latest/download/RCUB-linux-x86_64.tar.gz
tar -xzf RCUB-linux-x86_64.tar.gz
./install.sh && ./run.sh
```

### Docker (VDS, amd64 + arm64)

```bash
mkdir -p ~/rcub && cd ~/rcub
curl -LO https://raw.githubusercontent.com/emilyyessheis/RCUB/main/compose.yaml
docker compose pull
docker compose up -d
docker compose logs -f
```

Образ — `ghcr.io/emilyyessheis/rcub:latest`. Первый запуск открывает
мастер настройки на порту 8080, только на localhost — заходи через
SSH-туннель (`ssh -L 8080:127.0.0.1:8080 user@your-vds`, затем
<http://127.0.0.1:8080/>). Всё постоянное лежит в `./data`;
обновление — `docker compose pull && docker compose up -d`.

### Из исходников

Требования: **Rust 1.89 или новее** (старые тулчейны, например Debian
1.85, не соберут зафиксированные зависимости), Python 3 для
Python-модулей, `curl` для Bot API транспорта.

```bash
git clone https://github.com/emilyyessheis/RCUB
cd RCUB
cargo build --release
cp target/release/rcub ./rcub
./install.sh && ./run.sh
```

## Первый запуск

1. Получи `api_id` / `api_hash` на <https://my.telegram.org>.
2. Создай инлайн-бота у [@BotFather](https://t.me/BotFather):
   `/newbot`, затем `/setinline` для этого бота. Формам он нужен.
3. Заполни `config.json` (см. `config.example.json`): `api_id`,
   `api_hash`, `phone`, `inline_bot_token`, `inline_bot_username`.
4. `./run.sh` — код входа (и пароль 2FA, если включён) спросит в
   терминале. Сессия сохраняется рядом с бинарником.

Базовый префикс команд — `.`, попробуй `.ping`, `.man`, `.cfg`,
`.compats`. Меняется в любой момент через `.setprefix`.

## Команды

| Команда | Что делает |
|---|---|
| `.help` / `.man` | все модули и команды |
| `.im` | установить модуль — ответом на файл или `.im <url>` |
| `.um <name>` | выгрузить модуль |
| `.cfg` / `.fcfg` | настройки |
| `.compats` | установленные компаты фреймворков |
| `.update` | обновить RCUB (с учётом канала) |
| `.updatecfg` | переключить канал Stable / Fast |
| `.restart` | перезапустить юзербот |

Модули ставятся одинаково, под какой бы фреймворк ни были написаны:
`.py`, `.hmod`, `.hkernel`, `.hbk` и архивы через `.im`, репозитории
через `.addrepo <url>` / `.dlm`. Установленные модули видны в `.man` и
`.cfg` с настоящим типом фреймворка, автором и версией.

## Компаты

| Компат | Фреймворк | Статус |
|---|---|---|
| `src/compats/mcub` | нативные модули MCUB | 🟢 stable |
| `src/compats/hikka` | Hikka | 🟢 stable |
| `src/compats/heroku` | Heroku | 🟢 stable |
| `src/compats/ataraxia` | Ataraxia | 🟡 beta |
| `src/compats/elys` | Elys | 🟡 beta |
| `src/compats/hotaru` | Hotaru (`.hmod` / `.hkernel` / `.hbk`, через `.im` / `.um`) | 🟡 beta |

Каждый компат лежит в своей папке со своим README.

## Обновления

Первый `.update` спросит канал инлайн-формой с цветными кнопками;
`.updatecfg` переключает в любой момент.

- **Stable** — релизы и хотфиксы после проверки.
- **Fast** — хотфиксы и pre-release сборки ядра сразу, как готовы;
  ассеты ядра скачиваются в фоне заранее, поэтому `.update` только
  применяет и перезапускает.

Фиксы Python-части (компаты, сайдкар) едут **хотфиксами** с ветки
`hotfixes`: манифест с хэшами, проверка SHA256, рестарт только
сайдкара и автоматический откат — ядро ради них не перезапускается.
Формат и процесс продвижения: [`HOTFIXES.md`](HOTFIXES.md).
Обновления ядра качают ассет под твой CPU и проверяют его SHA256
digest.

## Что нового

- **2.4.38** — форма канала: настоящие переводы строки в лангпаках,
  премиум-эмодзи рендерится в заголовке формы.
- **2.4.34** — фиксы формы канала: кнопки остаются после выбора, нет
  превью ссылок в формах, `.man updates` показывает `updatecfg`.
- **2.4.33** — каналы обновлений Stable/Fast, хотфиксы без рестарта
  ядра, Fast pre-release с фоновым скачиванием.

Полная история: [Releases](https://github.com/emilyyessheis/RCUB/releases).

## Поддержка

- [Чат поддержки в Telegram](https://t.me/+kwehq1TcgnVhZjcy)
- [Issues](https://github.com/emilyyessheis/RCUB/issues) — баг-репорты
  с логами приветствуются.

## Благодарности

- MCUB-fork от [@hairpin01](https://github.com/hairpin01/MCUB-fork) —
  оригинальный дизайн, команды и тексты.
- Автор RCUB: @buthot.

Лицензия MIT, см. [`LICENSE`](LICENSE).
