**English** · [Русский](README.ru.md) · [Українська](README.uk.md)

<div align="center">

<img src="assets/logo.png" alt="RCUB logo" width="180"/>

# RCUB

**MCUB, Built in Rust**

Author: **@buthot**

[![Version](https://img.shields.io/badge/version-2.4.41-blue)](https://github.com/emilyyessheis/RCUB/releases)
[![License](https://img.shields.io/badge/license-MIT-green)](LICENSE)
[![Releases](https://img.shields.io/github/v/release/emilyyessheis/RCUB)](https://github.com/emilyyessheis/RCUB/releases)
[![Stars](https://img.shields.io/github/stars/emilyyessheis/RCUB)](https://github.com/emilyyessheis/RCUB/stargazers)

</div>

RCUB is a Telegram userbot: the MCUB-fork design, commands and
`config.json` format, with the kernel rewritten from scratch in Rust
(grammers MTProto). Your Python modules keep working — they run in a
sidecar behind per-framework compat layers, so modules written for
MCUB, Hikka, Heroku and more install the same way: reply with `.im`.

> ⚠️ **Beta warning:** RCUB is beta software. Back up your session and
> config, expect bugs, and report them with logs. Run exactly **one**
> copy per account / inline bot — a second poller steals inline updates
> and breaks forms (`409 Conflict`).

## Why RCUB

- 🦀 **Rust kernel** — MTProto, dispatch, inline forms and the web
  panel run in a single native binary (grammers), no Python in the
  hot path.
- ⚡ **Fast restart** — lazy compats, bytecode and metadata caches,
  parallel module lifecycle; a one-line `[boot]` summary shows where
  every millisecond went.
- 🧩 **Module compats** — MCUB, Hikka, Heroku, FTG and
  Ataraxia (Ethene and Rise) modules are all stable.
  Each compat is a real multi-file package under `src/compats/`.
- 🔃 **Update channels** — Stable or Fast, picked in an inline form.
  Python-side hotfixes ship from the `hotfixes` branch and apply
  **without restarting the core**; Fast also gets pre-release core
  builds, prefetched in the background.
- 🪟 **Inline forms** — MCUB-style forms with colored buttons,
  premium emoji and the "Open inline form..." placeholder.
- 🌐 **Web panel** — setup wizard and settings on port 8080,
  localhost-bound and token-protected.
- 💻 **Terminal** — the MCUB terminal module, synced to the latest
  upstream: rich cards, slots, piped mode, background notify.
- 📱 **Runs anywhere** — Termux (arm64), Linux x86_64 static binary,
  Docker (amd64 + arm64).

## RCUB vs MCUB-fork vs Hikka

| | RCUB | MCUB-fork | Hikka |
|---|---|---|---|
| Kernel | Rust (grammers MTProto) | Python (Telethon) | Python (Telethon) |
| Module language | Python (sidecar) | Python | Python |
| Own modules | MCUB native | MCUB native | Hikka native |
| Foreign modules | Hikka, Heroku, FTG, Ataraxia compats | Hikka compat | — |
| Updates | Stable/Fast channels, hotfixes without core restart, digest-verified | git / release update | git update |
| Platforms | Termux arm64, Linux x86_64, Docker | Linux, Termux, Docker | Linux, Termux, Docker |
| Config format | MCUB `config.json` | MCUB `config.json` | own |

RCUB keeps the MCUB look, commands and config, so moving over is
copying your `config.json`, session and modules. The honest compat
remainder is tracked in [`PARITY.md`](PARITY.md), the design
comparison in [`DESIGN-COMPARE.md`](DESIGN-COMPARE.md).

## Install

### Termux (Android, arm64)

```bash
pkg install -y python curl tar && mkdir -p ~/rcub && cd ~/rcub && curl -L -o RCUB-arm64.tar.gz https://github.com/emilyyessheis/RCUB/releases/latest/download/RCUB-arm64.tar.gz && tar -xzf RCUB-arm64.tar.gz && ./install.sh && ./run.sh
```

Updating is the same unpack over the existing folder — `config.json`,
session and modules are kept — or just run `.update` inside RCUB.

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

The image is `ghcr.io/emilyyessheis/rcub:latest`. First run opens the
setup wizard on port 8080, bound to localhost only — reach it through
an SSH tunnel (`ssh -L 8080:127.0.0.1:8080 user@your-vds`, then
<http://127.0.0.1:8080/>). Everything persistent lives in `./data`;
update with `docker compose pull && docker compose up -d`.

### From source

Requirements: **Rust 1.89 or newer** (older toolchains, e.g. Debian's
1.85, cannot build the locked dependencies), Python 3 for Python
modules, `curl` for the Bot API transport.

```bash
git clone https://github.com/emilyyessheis/RCUB
cd RCUB
cargo build --release
cp target/release/rcub ./rcub
./install.sh && ./run.sh
```

## First run

1. Get `api_id` / `api_hash` at <https://my.telegram.org>.
2. Create an inline bot with [@BotFather](https://t.me/BotFather):
   `/newbot`, then `/setinline` for that bot. Forms need it.
3. Fill `config.json` (see `config.example.json`): `api_id`,
   `api_hash`, `phone`, `inline_bot_token`, `inline_bot_username`.
4. `./run.sh` — the login code (and 2FA password, if enabled) is asked
   in the terminal. The session is saved next to the binary.

Base command prefix is `.` — try `.ping`, `.man`, `.cfg`, `.compats`.
Change it any time with `.setprefix`.

## Commands

| Command | What it does |
|---|---|
| `.help` / `.man` | all modules and commands |
| `.im` | install a module — reply to a file or `.im <url>` |
| `.um <name>` | unload a module |
| `.cfg` / `.fcfg` | settings |
| `.compats` | installed framework compats |
| `.update` | update RCUB (channel-aware) |
| `.updatecfg` | switch Stable / Fast channel |
| `.restart` | restart the userbot |

Modules install the same way whatever framework they were written
for: `.py` and Ataraxia `.atx` packages via `.im`,
repositories via `.addrepo <url>` / `.dlm`. Installed modules appear
in `.man` and `.cfg` with their real framework type, author and
version.

## Compats

| Compat | Framework | Status |
|---|---|---|
| `src/compats/mcub` | MCUB native modules | 🟢 stable |
| `src/compats/hikka` | Hikka | 🟢 stable |
| `src/compats/heroku` | Heroku | 🟢 stable |
| `src/compats/ftg` | FTG (Friendly Telegram) | 🟢 stable |
| `src/compats/ataraxia` | Ataraxia Ethene + Rise | 🟢 stable |

Each compat lives in its own folder with its own README.

## Updates

First `.update` asks which channel you want, in an inline form with
colored buttons; `.updatecfg` switches any time.

- **Stable** — releases and hotfixes after they have been checked.
- **Fast** — hotfixes and pre-release core builds as soon as they are
  ready; core assets are prefetched in the background, so `.update`
  only applies and restarts.

Python-side fixes (compats, sidecar) ship as **hotfixes** from the
`hotfixes` branch: a hashed manifest, SHA256 verification, sidecar-only
restart and automatic rollback — the core never restarts for them.
Format and promotion process: [`HOTFIXES.md`](HOTFIXES.md). Core
updates download the asset for your CPU and verify its SHA256 digest.

## What's new in 2.4.46

- Live rich forms: a bot rich form now edits in place while the module handler is still running (inline_message_id tracked from the chosen inline result), so streaming answers and the final edit land in the same form instead of sticking on the loading text.
- Rust compat (opt-in, `RCUB_RUST_COMPAT=1`): embedded CPython via PyO3 with MCUB, Hikka/Heroku, FTG and Ataraxia Rise/Ethene surfaces defined in Rust; the sidecar remains the default.

## What's new in 2.4.45

- New FTG (Friendly Telegram) compat, stable: full multi-file
  package, `friendly_telegram.*` / `ftg.*` imports, loader,
  config, db, inline forms, security.
- Ataraxia Ethene and Ataraxia Rise are both stable now.
- Hotaru compat removed.

## What's new in 2.4.44

- Ready in about a second: lifecycle ceiling 0.3s, module
  top-level imports pre-imported in parallel.

## What's new in 2.4.43

- Inline forms fixed: bot username no longer wiped at boot,
  Open inline form placeholder and forms are back.

## What's new in 2.4.42

- Faster ready: lifecycle grace is a ceiling, not a fixed
  wait; heavy module dependencies pre-import in background.

## What's new in 2.4.41

- Evaluator: `r.html_text` renders as HTML (blockquote,
  premium emoji, code) instead of plain text.
- Default `.info`/`.ping` design with video banner for
  everyone who did not customize tester/MCUB_info.
## What's new in 2.4.40

- Faster ready: module lifecycle gets a 2s grace, slow
  on_load finishes in background; [boot] names the
  slowest modules. Hotfix overlay no longer invalidates
  bytecode caches on every restart.

## What's new in 2.4.39

- Ported MCUB-fork testing 2027-01-01 (PR #68/#69/#70):
  inline form edits inherit security allow-list and TTL,
  Hikka role/pointer/lifecycle fixes, rich article fixes,
  read-only allmodules proxies, evaluator function store.

## What's new in 2.4.38

- Ataraxia Ethene naming in `.compats`/`.man`, `.atx`
  install shows progress, `module.toml` dependencies
  are installed via pip before the package lands.

## What's new in 2.4.37

- `.im` replying to an `.atx` file (or `.im`/`.dlm` with
  an `.atx` URL) installs the Ataraxia package.
- Elys compat is now stable: full public surface
  (853/853 names, 292/292 methods), real QR encoder.

## What's new in 2.4.36

- Ataraxia compat: full Ethene support — `ataraxia.api`
  (decorators, filters, config, Guard rights), `.atx`
  packages; old Rise modules keep working.

## What's new

- **2.4.35** — channel form: real newlines in langpack strings,
  premium emoji renders in the form header.
- **2.4.34** — channel form fixes: buttons stay after picking, no
  link preview in forms, `.man updates` lists `updatecfg`.
- **2.4.33** — Stable/Fast update channels, hotfixes without a core
  restart, Fast pre-releases with background prefetch.

Full history: [Releases](https://github.com/emilyyessheis/RCUB/releases).

## Support

- [Telegram support chat](https://t.me/+kwehq1TcgnVhZjcy)
- [Issues](https://github.com/emilyyessheis/RCUB/issues) — bug reports
  with logs are welcome.

## Credits

- MCUB-fork by [@hairpin01](https://github.com/hairpin01/MCUB-fork) —
  the original design, commands and texts.
- RCUB author: @buthot.

MIT license, see [`LICENSE`](LICENSE).
