<div align="center">

<img src="assets/logo.png" alt="RCUB logo" width="180"/>

# RCUB

**MCUB, Built in Rust**

Author: **@buthot**

[![Version](https://img.shields.io/badge/version-2.4.35-blue)](https://github.com/emilyyessheis/RCUB/releases)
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

## What's new in 2.4.35

- Channel form: literal \n in langpack strings now renders
  as a newline, premium emoji in the form header uses
  <tg-emoji> so it actually renders via the inline bot.

## What's new in 2.4.34

- Channel form fixes: langpack strings merge over the
  embedded pack (no raw keys with an old pack file), the
  Stable/Fast buttons stay after picking (switch in place),
  no GitHub link preview inside forms, `.man updates` lists
  updatecfg and system modules have descriptions.

## What's new in 2.4.33

- **Update channels: Stable / Fast.** First `.update` asks
  with an inline form (colored buttons, langpack text);
  `.updatecfg` switches anytime.
- **Hotfixes without a core restart**: Python-side fixes
  (compats/sidecar) ship from the `hotfixes` branch with a
  hashed manifest, apply on `.update` with sidecar-only
  restart and automatic rollback. Fast gets them instantly,
  Stable after promotion. See HOTFIXES.md.
- **Fast core updates**: pre-release builds install on the
  Fast channel, prefetched in the background so `.update`
  only applies and restarts. Stable stays on latest.

## What's new in 2.4.32

- **Terminal rich mode no longer sends two forms**: a
  delivered (or possibly delivered) rich form is never
  followed by a plain one; the inline id binds in the
  background when chosen_inline_result arrives late, and
  BOT_RESPONSE_TIMEOUT on the query retries instead of
  dropping straight to plain.
- **Faster module loading**: pip checks and module code
  prefetch run in parallel with compat loading, versioned
  dependency specs hit the dist cache, cache prune moved
  after ready, and the [boot] line always shows the phase
  breakdown (deps/exec/lifecycle/hotaru).
- **Faster inline fallback**: form answers are spawned,
  rich/plain budgets fit the query window, Bot API answer
  calls get a 5s curl budget.

## What's new in 2.4.31

- **Terminal module updated to the latest MCUB terminal.py**:
  langpack strings for all locales, config default semantics,
  piped mode (`t` in pipelines returns raw output),
  update_interval/min_edit_interval honored in the update
  loop, elapsed stops at process exit, busy redelivery stays
  silent, background notify/output_file reply links, output
  file embedded into the rich card, premium emoji downgrade
  with plain fallback, iterm reply_to + iterm_no_bot edit.

## What's new in 2.4.30

- **TETKO and Pixelazer compats removed** (like Dragon
  before them): their modules fail with an honest import
  error, pip still refuses their packages. `.compats` now
  lists 6 frameworks.
- **Compats are real multi-file packages**: every framework
  folder under `src/compats/` is split by area (loader,
  utils, inline, security, register, ...) behind a thin
  `compat.py` entry, instead of one giant file.
- **Startup terminal is MCUB-style** (as before): `[booting]`
  lines and the gradient ASCII RCUB banner.
- **Review fixes**: `src/mirror` stub tree deleted (~900
  fewer build warnings), Docker runtime PATH fixed
  (`groupadd: not found`), inline bot token no longer
  visible in `ps` (curl config via stdin), config/langpack
  caches keyed by content (no more missed same-tick edits),
  Rust 1.89+ documented and pinned via `rust-version`.

## What's new in 2.4.29

- **MCUB-fork `testing` ported**: `call.form` metadata on inline
  button callbacks, one safe retry of `answerInlineQuery` on
  pre-send connection failure, tg-emoji preserved in forms,
  BotFather limit/prompt gates during inline-bot provisioning,
  repository fetches refuse redirects, zip backup restore gets
  quotas + symlink/traversal refusal, web panel security
  headers, optional auto-generated panel token
  (`RCUB_AUTO_GENERATE_TOKEN=1`), constant-time digest compares.
- **Restart even faster**: langpacks cached (no YAML re-parse per
  string lookup), restart-success edit and log-chat send moved
  off the boot path, update restart delay 1.2s -> 400ms,
  `[boot] rust:` timing line next to the Python one.

## What's new in 2.4.28

- **Full optimization patch**: module lifecycle (`on_load` etc.)
  runs in parallel with a per-module timeout
  (`RCUB_LIFECYCLE_PARALLEL`/`RCUB_LIFECYCLE_TIMEOUT`), sidecar
  spawns with `python3 -S` (`RCUB_PYTHON_S=0` disables), lazy
  heavy sidecar imports, inline-bot provisioning deferred past
  boot, no-op `refresh_meta`, restart delay 3s -> 1.2s, `[boot]`
  line now includes `lifecycle=…ms`.
- **Ataraxia compat completed**: 874/875 public upstream names,
  `utils.output`, `inline.list.Pages`, Bot API file_id codec,
  token obtainment constants/checks, security masks, loader
  native/patched imports; honest errors where RCUB cannot.
- **MCUB/Hikka/Heroku compats completed**: MCUB core imports
  287/335 with 0 missing (48 honest kernel-internal), public
  defs 139/139; Hikka defs 278/278; Heroku imports 68/68,
  defs 398/398. MCUB inline callback registry and
  `wait_inline_id` are wired into the sidecar dispatcher.
- Update success emoji is now 🎉, `.compats` emoji refreshed.

## What's new in 2.4.27

- **Dragon-Userbot compat removed.** Pyrogram-style modules no
  longer load (honest import error; pip still refuses to install
  real Pyrogram silently). `hikka.compat.dragon` stays importable
  and honest-errors on access.
- **Faster restart/loading**: lazy compats (only the frameworks
  your installed modules use load at boot, the rest on first
  import; `RCUB_LAZY_COMPATS=0` restores eager loading),
  bytecode caches for sidecar/compats/modules, module metadata
  cache, pip fast-path for already-verified deps, and a one-line
  `[boot]` timing summary in the log.
- **New `.update` design**: one message, one stage line —
  🔎 Checking for updates… → ⏳ Update found! Downloading and
  installing.. → ❗️ Restarting.. → ☁️ Update to vX.Y.Z
  successful! (version links to the release), href premium
  emoji everywhere.

## What's new in 2.4.26

- **Compats completed against upstream**: ataraxia/elys package
  trees and identity, dragon `utils.*`/admin/raw bridge (all 24
  upstream core modules import), hotaru enforcement + SDK
  dispatcher semantics + whole-package assets, shared
  allmodules/SecurityManager/database-assets, silent stubs replaced
  by real implementations or honest errors, one broken compat no
  longer kills the sidecar. Details and honest remainders:
  [`PARITY.md`](PARITY.md).
- **`.im` reply** installs modules whose file names contain `-`,
  spaces, dots, parentheses etc. (sanitized stem) instead of
  failing with "Reply to a .py file".
- **Open inline form** like the original MCUB: a localized
  "Open inline form..." placeholder while the form opens, removed
  on delivery, edited into the error text on failure
  (`RCUB_OPEN_INLINE_FORM=0` disables it).

## Install

### Termux (Android, arm64) — prebuilt binary

Download `RCUB-arm64.tar.gz` from
[Releases](https://github.com/emilyyessheis/RCUB/releases), then unpack
it into `~/rcub` and start `./run.sh` from that folder. Updating is the
same unpack over the existing folder: your `config.json`, session and
installed modules are kept. Or run `.update` inside RCUB — it downloads
the latest release, verifies its digest and restarts.

### Docker (VDS, amd64 + arm64)

```bash
mkdir -p ~/rcub && cd ~/rcub
curl -LO https://raw.githubusercontent.com/emilyyessheis/RCUB/main/compose.yaml
docker compose pull
docker compose up -d
docker compose logs -f
```

The image is `ghcr.io/emilyyessheis/rcub:latest`, built by GitHub
Actions for `linux/amd64` and `linux/arm64` on every push to `main`
and every `v*` tag. First run opens the setup wizard on port 8080;
compose binds it to localhost only, so reach it through an SSH tunnel
(`ssh -L 8080:127.0.0.1:8080 user@your-vds`, then
<http://127.0.0.1:8080/>). Everything persistent — `config.json`, the
session, `modules_loaded/`, the Python venv with module pip deps —
lives in `./data` and survives updates:
`docker compose pull && docker compose up -d`. `.update` inside the
container points at those commands instead of replacing the binary.

### Linux x86_64 (VDS, prebuilt static binary)

```bash
sudo apt update && sudo apt install -y python3 python3-venv curl git tar
mkdir -p ~/rcub && cd ~/rcub
curl -L -o RCUB-linux-x86_64.tar.gz https://github.com/emilyyessheis/RCUB/releases/latest/download/RCUB-linux-x86_64.tar.gz
tar -xzf RCUB-linux-x86_64.tar.gz
./install.sh && ./run.sh
```

`.update` downloads the asset for your CPU automatically
(`RCUB-arm64.tar.gz` on aarch64, `RCUB-linux-x86_64.tar.gz` on x86_64)
and verifies its SHA256 digest.

### From source

Clone this repository, build with Cargo (`cargo build --release`), put
the binary next to `run.sh`, fill `config.json` (see
`config.example.json`) and start `./run.sh`. Requirements: **Rust
1.89 or newer** (older toolchains, e.g. Debian's 1.85, cannot build
the locked dependencies), Python 3 for Python modules, `curl` for the
Bot API transport.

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
| `src/compats/mcub` | MCUB native modules | 🟢 stable |
| `src/compats/hikka` | Hikka | 🟢 stable |
| `src/compats/heroku` | Heroku | 🟢 stable |
| `src/compats/ataraxia` | Ataraxia | 🟡 beta |
| `src/compats/elys` | Elys | 🟡 beta |
| `src/compats/hotaru` | Hotaru (`.hmod` / `.hkernel` / `.hbk`, via `.im` / `.um`) | 🟡 beta |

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
