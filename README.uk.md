[English](README.md) · [Русский](README.ru.md) · **Українська**

<div align="center">

<img src="assets/logo.png" alt="RCUB logo" width="180"/>

# RCUB

**MCUB, Built in Rust**

Автор: **@buthot**

[![Version](https://img.shields.io/badge/version-2.4.41-blue)](https://github.com/emilyyessheis/RCUB/releases)
[![License](https://img.shields.io/badge/license-MIT-green)](LICENSE)
[![Releases](https://img.shields.io/github/v/release/emilyyessheis/RCUB)](https://github.com/emilyyessheis/RCUB/releases)
[![Stars](https://img.shields.io/github/stars/emilyyessheis/RCUB)](https://github.com/emilyyessheis/RCUB/stargazers)

</div>

RCUB — Telegram-юзербот: дизайн, команди та формат `config.json` від
MCUB-fork, а ядро переписане з нуля на Rust (grammers MTProto).
Python-модулі далі працюють — вони крутяться в сайдкарі за
компат-шарами під кожен фреймворк, тож модулі від MCUB, Hikka, Heroku
та інших ставляться однаково: відповіддю `.im` на файл.

> ⚠️ **Бета:** RCUB — бета-софт. Зроби бекап сесії та конфіга, чекай
> багів і надсилай їх із логами. Запускай рівно **одну** копію на
> акаунт / інлайн-бота — другий поллер краде інлайн-апдейти і ламає
> форми (`409 Conflict`).

## Чому RCUB

- 🦀 **Ядро на Rust** — MTProto, диспетчер, інлайн-форми та веб-панель
  в одному нативному бінарнику (grammers), Python не в гарячому шляху.
- ⚡ **Швидкий рестарт** — ліниві компати, кеші байткоду та метаданих,
  паралельний lifecycle модулів; рядок `[boot]` показує, куди пішла
  кожна мілісекунда.
- 🧩 **Компати модулів** — MCUB, Hikka та Heroku стабільні; Ataraxia,
  Elys та Hotaru (`.hmod` / `.hkernel` / `.hbk`) у беті. Кожен компат —
  справжній багатофайловий пакет у `src/compats/`.
- 🔃 **Канали оновлень** — Stable або Fast, вибір інлайн-формою.
  Хотфікси Python-частини їдуть із гілки `hotfixes` і застосовуються
  **без рестарту ядра**; Fast ще й отримує pre-release збірки ядра,
  завантажені заздалегідь у фоні.
- 🪟 **Інлайн-форми** — форми у стилі MCUB: кольорові кнопки,
  преміум-емодзі та плейсхолдер «Відкриваю інлайн форму...».
- 🌐 **Веб-панель** — майстер налаштування та налаштування на порту
  8080, лише localhost і під токеном.
- 💻 **Термінал** — модуль terminal із MCUB, синхронізований з
  останнім апстримом: rich-картки, слоти, piped-режим,
  background-сповіщення.
- 📱 **Працює всюди** — Termux (arm64), статичний бінарник Linux
  x86_64, Docker (amd64 + arm64).

## RCUB vs MCUB-fork vs Hikka

| | RCUB | MCUB-fork | Hikka |
|---|---|---|---|
| Ядро | Rust (grammers MTProto) | Python (Telethon) | Python (Telethon) |
| Мова модулів | Python (сайдкар) | Python | Python |
| Свої модулі | нативні MCUB | нативні MCUB | нативні Hikka |
| Чужі модулі | компати Hikka, Heroku, Ataraxia, Elys, Hotaru | компат Hikka | — |
| Оновлення | канали Stable/Fast, хотфікси без рестарту ядра, перевірка digest | git / реліз | git |
| Платформи | Termux arm64, Linux x86_64, Docker | Linux, Termux, Docker | Linux, Termux, Docker |
| Формат конфіга | `config.json` від MCUB | `config.json` від MCUB | свій |

RCUB зберігає зовнішній вигляд, команди та конфіг MCUB, тож переїзд —
це скопіювати `config.json`, сесію та модулі. Чесний залишок щодо
компатів — у [`PARITY.md`](PARITY.md), порівняння дизайну — у
[`DESIGN-COMPARE.md`](DESIGN-COMPARE.md).

## Встановлення

### Termux (Android, arm64)

```bash
pkg install -y python curl tar && mkdir -p ~/rcub && cd ~/rcub && curl -L -o RCUB-arm64.tar.gz https://github.com/emilyyessheis/RCUB/releases/latest/download/RCUB-arm64.tar.gz && tar -xzf RCUB-arm64.tar.gz && ./install.sh && ./run.sh
```

Оновлення — те саме розпакування поверх наявної теки, `config.json`,
сесія та модулі зберігаються, — або просто `.update` всередині RCUB.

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

Образ — `ghcr.io/emilyyessheis/rcub:latest`. Перший запуск відкриває
майстер налаштування на порту 8080, лише на localhost — заходь через
SSH-тунель (`ssh -L 8080:127.0.0.1:8080 user@your-vds`, далі
<http://127.0.0.1:8080/>). Усе постійне лежить у `./data`; оновлення —
`docker compose pull && docker compose up -d`.

### Із вихідників

Вимоги: **Rust 1.89 або новіший** (старі тулчейни, наприклад Debian
1.85, не зберуть зафіксовані залежності), Python 3 для Python-модулів,
`curl` для Bot API транспорту.

```bash
git clone https://github.com/emilyyessheis/RCUB
cd RCUB
cargo build --release
cp target/release/rcub ./rcub
./install.sh && ./run.sh
```

## Перший запуск

1. Отримай `api_id` / `api_hash` на <https://my.telegram.org>.
2. Створи інлайн-бота у [@BotFather](https://t.me/BotFather):
   `/newbot`, далі `/setinline` для цього бота. Формам він потрібен.
3. Заповни `config.json` (див. `config.example.json`): `api_id`,
   `api_hash`, `phone`, `inline_bot_token`, `inline_bot_username`.
4. `./run.sh` — код входу (і пароль 2FA, якщо увімкнено) запитає в
   терміналі. Сесія зберігається поруч із бінарником.

Базовий префікс команд — `.`, спробуй `.ping`, `.man`, `.cfg`,
`.compats`. Змінюється будь-коли через `.setprefix`.

## Команди

| Команда | Що робить |
|---|---|
| `.help` / `.man` | усі модулі та команди |
| `.im` | встановити модуль — відповіддю на файл або `.im <url>` |
| `.um <name>` | вивантажити модуль |
| `.cfg` / `.fcfg` | налаштування |
| `.compats` | встановлені компати фреймворків |
| `.update` | оновити RCUB (з урахуванням каналу) |
| `.updatecfg` | перемкнути канал Stable / Fast |
| `.restart` | перезапустити юзербот |

Модулі ставляться однаково, під який би фреймворк не були написані:
`.py`, `.hmod`, `.hkernel`, `.hbk` та архіви через `.im`, репозиторії
через `.addrepo <url>` / `.dlm`. Встановлені модулі видно в `.man` та
`.cfg` зі справжнім типом фреймворка, автором і версією.

## Компати

| Компат | Фреймворк | Статус |
|---|---|---|
| `src/compats/mcub` | нативні модулі MCUB | 🟢 stable |
| `src/compats/hikka` | Hikka | 🟢 stable |
| `src/compats/heroku` | Heroku | 🟢 stable |
| `src/compats/ataraxia` | Ataraxia | 🟡 beta |
| `src/compats/elys` | Elys | 🟡 beta |
| `src/compats/hotaru` | Hotaru (`.hmod` / `.hkernel` / `.hbk`, через `.im` / `.um`) | 🟡 beta |

Кожен компат лежить у своїй теці зі своїм README.

## Оновлення

Перший `.update` запитає канал інлайн-формою з кольоровими кнопками;
`.updatecfg` перемикає будь-коли.

- **Stable** — релізи та хотфікси після перевірки.
- **Fast** — хотфікси та pre-release збірки ядра одразу, як готові;
  асети ядра завантажуються у фоні заздалегідь, тож `.update` лише
  застосовує і перезапускає.

Фікси Python-частини (компати, сайдкар) їдуть **хотфіксами** з гілки
`hotfixes`: маніфест із хешами, перевірка SHA256, рестарт лише
сайдкара та автоматичний відкат — ядро заради них не перезапускається.
Формат і процес просування: [`HOTFIXES.md`](HOTFIXES.md). Оновлення
ядра завантажують асет під твій CPU і перевіряють його SHA256 digest.

## Що нового

- **2.4.35** — форма каналу: справжні переведення рядка в ленгпаках,
  преміум-емодзі рендериться в заголовку форми.
- **2.4.34** — фікси форми каналу: кнопки залишаються після вибору,
  немає прев'ю посилань у формах, `.man updates` показує `updatecfg`.
- **2.4.33** — канали оновлень Stable/Fast, хотфікси без рестарту
  ядра, Fast pre-release із фоновим завантаженням.

Повна історія: [Releases](https://github.com/emilyyessheis/RCUB/releases).

## Підтримка

- [Чат підтримки в Telegram](https://t.me/+kwehq1TcgnVhZjcy)
- [Issues](https://github.com/emilyyessheis/RCUB/issues) — баг-репорти
  з логами вітаються.

## Подяки

- MCUB-fork від [@hairpin01](https://github.com/hairpin01/MCUB-fork) —
  оригінальний дизайн, команди та тексти.
- Автор RCUB: @buthot.

Ліцензія MIT, див. [`LICENSE`](LICENSE).
