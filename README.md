<div align="center">

<img src="assets/logo.png" alt="RCUB logo" width="180"/>

# RCUB

**MCUB-fork (`testing`, 2.4.11) rewritten from scratch in Rust — same design, same commands, faster kernel.**

Author: **@buthot**

[![Rust](https://img.shields.io/badge/Rust-kernel-orange)](https://www.rust-lang.org/)
[![Version](https://img.shields.io/badge/version-2.4.11-blue)](https://github.com/emilyyessheis/RCUB/releases)
[![License](https://img.shields.io/badge/license-MIT-green)](LICENSE)
[![Compats](https://img.shields.io/badge/compats-beta-yellow)](#compats)

</div>

RCUB is a Telegram userbot. The kernel is native Rust (grammers MTProto),
the design, command names, `config.json` format and texts follow the
original MCUB-fork. Python modules keep working through a sidecar and
per-framework compat layers — Pixelazer and TETKO are **stable**, the rest are **beta** (see the table below).

> ⚠️ **Beta warning:** RCUB is beta software; the Pixelazer and TETKO compats are stable, the other compats are beta.
> Back up your session and config, expect bugs, and report them with logs.
> Run exactly **one** copy per account / inline bot — a second poller
> steals inline updates and breaks forms (`409 Conflict`).

## Quick install

### Termux (Android, arm64) — prebuilt binary

Download `RCUB-arm64.tar.gz` from Releases, then:

```bash
mkdir -p ~/rcub && tar -xzf ~/storage/downloads/RCUB-arm64.tar.gz -C ~/rcub && cd ~/rcub && ./install.sh && ./run.sh
```

Updating is the same command unpacked over the existing folder: your
`config.json`, session and installed modules are kept. Or just run
`.update` inside RCUB — it downloads the latest release from
[emilyyessheis/RCUB](https://github.com/emilyyessheis/RCUB/releases),
verifies its digest and restarts. `.update check` only checks.

### From source (Linux / Termux)

```bash
git clone https://github.com/emilyyessheis/RCUB.git
cd RCUB
./install.sh   # builds with cargo if no binary is present, creates config.json
./run.sh
```

Requirements: Rust (only for building), Python 3 (for Python modules),
`curl` (Bot API transport).

## First run

1. Get `api_id` / `api_hash` at <https://my.telegram.org>.
2. Create an inline bot with [@BotFather](https://t.me/BotFather):
   `/newbot`, then `/setinline` for that bot. Forms need it.
3. Fill `config.json` (created from `config.example.json` by `install.sh`):
   `api_id`, `api_hash`, `phone`, `inline_bot_token`, `inline_bot_username`.
4. `./run.sh` — the login code (and 2FA password, if enabled) is asked
   right in the terminal. The session is saved next to the binary.

Base command prefix is `.` — try `.ping`, `.man`, `.cfg`.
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
| `src/compats/hikka` | Hikka | 🟡 beta |
| `src/compats/heroku` | Heroku | 🟡 beta |
| `src/compats/ataraxia` | Ataraxia (`loader`, `Screen`) | 🟡 beta |
| `src/compats/elys` | Elys | 🟡 beta |
| `src/compats/hotaru` | Hotaru (`.hmod` / `.hkernel` / `.hbk`, via `.im` / `.um`) | 🟡 beta |
| `src/compats/dragon` | Dragon-Userbot (Pyrogram style) | 🟡 beta |
| `src/compats/pixelazer` | Pixelazer | 🟢 stable |
| `src/compats/tetko` | TETKO-UserBot (tetko-compat 0.9.1) | 🟢 stable |
| `src/compats/telethon` | Telethon / raw TL surface | 🟡 beta |

Each compat lives in its own folder with its own README. Complex real
modules are used as test fixtures; Pixelazer and TETKO parity are 100% on their
surfaces (real UsernameColor module + full-surface regression tests),
the honest remainder for the beta compats is in [`PARITY.md`](PARITY.md) and the design
comparison in [`DESIGN-COMPARE.md`](DESIGN-COMPARE.md).

## Support

[Telegram support chat](https://t.me/+kwehq1TcgnVhZjcy)

## Features

- Rust MTProto kernel (grammers): phone + 2FA login, update stream,
  owner commands, sudo/admin with personal prefixes.
- Original MCUB design: `.man`, `.cfg`, `.info` (`Kernel: rust`),
  rich inline forms, install logs, restart / fully-loaded messages
  with kernel and module load times.
- Inline bot (Bot API) forms that survive `.restart`, premium emoji
  degrading to plain emoji without Telegram Premium.
- Python sidecar: module commands, watchers, events, inline/rich forms,
  callback buttons, `# requires:` pip dependencies, guest/bot commands.
- Web panel with setup wizard, proxy support, language packs
  (`core/langpacks/*.yaml`), `.setlang`.
- Security: sudo/admin groups and rules, api protection, lockdown,
  fail-closed form callbacks, SSRF-guarded downloads, secrets redacted
  in the web API, config written with `0600` permissions.

## Configuration

`config.json` (see `config.example.json`): `api_id`, `api_hash`,
`phone`, `command_prefix`, `aliases`, `language`, `proxy`,
`inline_bot_token`, `inline_bot_username`, `web_panel_token`.
Never commit `config.json` or `*.session` — they are in `.gitignore`
for a reason. Anyone with your session owns your account.

## Development

```bash
cargo test --offline     # host test suite
cargo build --release    # native binary
```

The arm64 Android binary is cross-compiled and shipped in Releases as
`RCUB-arm64.tar.gz` with `run.sh`.

## Credits

- Original: [MCUB-fork](https://github.com/hairpin01/MCUB-fork) by
  @hairpin01 (`testing` branch) — design, commands and texts.
- RCUB rewrite and compat layers: @buthot.

## License

[MIT](LICENSE)
