<div align="center">

<img src="assets/logo.png" alt="RCUB logo" width="180"/>

# RCUB

**MCUB, Built in Rust**

Author: **@buthot**

[![Version](https://img.shields.io/badge/version-2.4.20-blue)](https://github.com/emilyyessheis/RCUB/releases)
[![License](https://img.shields.io/badge/license-MIT-green)](LICENSE)

</div>

RCUB is a Telegram userbot: the MCUB-fork (`testing`) design, commands
and `config.json` format, with the kernel rewritten from scratch in Rust
(grammers MTProto). Python modules keep working through a sidecar and
per-framework compat layers.

> ⚠️ **Beta warning:** RCUB is beta software. Back up your session and
> config, expect bugs, and report them with logs. Run exactly **one**
> copy per account / inline bot — a second poller steals inline updates
> and breaks forms (`409 Conflict`).

## Install

### Termux (Android, arm64) — prebuilt binary

Download `RCUB-arm64.tar.gz` from
[Releases](https://github.com/emilyyessheis/RCUB/releases), then unpack
it into `~/rcub` and start `./run.sh` from that folder. Updating is the
same unpack over the existing folder: your `config.json`, session and
installed modules are kept. Or run `.update` inside RCUB — it downloads
the latest release, verifies its digest and restarts.

### From source

Clone this repository, build with Cargo (`cargo build --release`), put
the binary next to `run.sh`, fill `config.json` (see
`config.example.json`) and start `./run.sh`. Requirements: Python 3 for
Python modules, `curl` for the Bot API transport.

## First run

1. Get `api_id` / `api_hash` at <https://my.telegram.org>.
2. Create an inline bot with [@BotFather](https://t.me/BotFather):
   `/newbot`, then `/setinline` for that bot. Forms need it.
3. Fill `config.json`: `api_id`, `api_hash`, `phone`,
   `inline_bot_token`, `inline_bot_username`.
4. `./run.sh` — the login code (and 2FA password, if enabled) is asked
   in the terminal. The session is saved next to the binary.

Base command prefix is `.` — try `.ping`, `.man`, `.cfg`, `.compats`.
Change it any time with `.setprefix`; sudo users keep their own
personal prefix.

## Modules

Install any module the same way, whatever framework it was written for:

- `.im` — reply to a module file (`.py`, `.hmod`, `.hkernel`, `.hbk`,
  archives) or `.im <url>`
- `.um <name>` — unload a module
- `.man` — all modules and commands, `.cfg` / `.fcfg` — settings
- `.addrepo <url>` / `.dlm` — module repositories

Installed modules from every compat appear as **user modules** in `.man`
and `.cfg` with their real framework type, author, version and command
descriptions. A compat has no extra commands of its own.

## Compats

| Compat | Framework | Status |
|---|---|---|
| `src/compats/mcub` | MCUB native modules | 🟡 beta |
| `src/compats/hikka` | Hikka | 🟢 stable |
| `src/compats/heroku` | Heroku | 🟢 stable |
| `src/compats/ataraxia` | Ataraxia | 🟡 beta |
| `src/compats/elys` | Elys | 🟡 beta |
| `src/compats/hotaru` | Hotaru (`.hmod` / `.hkernel` / `.hbk`, via `.im` / `.um`) | 🟡 beta |
| `src/compats/dragon` | Dragon-Userbot (Pyrogram style) | 🟡 beta |
| `src/compats/pixelazer` | Pixelazer | 🟢 stable |
| `src/compats/tetko` | TETKO-UserBot | 🟢 stable |
| `src/compats/telethon` | Telethon / raw TL surface | 🟡 beta |

Each compat lives in its own folder with its own README. The honest
remainder for the beta compats is in [`PARITY.md`](PARITY.md), the
design comparison in [`DESIGN-COMPARE.md`](DESIGN-COMPARE.md).

`.compats` in the tester module lists the current compats from the core.

## Support

[Telegram support chat](https://t.me/+kwehq1TcgnVhZjcy)

## Credits

- MCUB-fork by [@hairpin01](https://github.com/hairpin01/MCUB-fork) —
  the original design, commands and texts.
- RCUB author: @buthot. MIT license, see [`LICENSE`](LICENSE).
