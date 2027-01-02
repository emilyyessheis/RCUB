# Rust compat layer (PyO3 embedded CPython)

Status: architectural increment, not a release. Version unchanged.

## What exists

`src/rust_compat.rs`, behind the `rust-compat` Cargo feature and
`RCUB_RUST_COMPAT=1`. The compat surface Python modules import is
defined as Rust classes/functions via PyO3 and registered into
`sys.modules` under every framework's import paths:

- `rcub_modules.loader/utils/security/inline` (relative imports
  `from .. import loader, utils`; modules load as
  `rcub_modules.loaded.<name>`)
- MCUB: `core.lib.loader`, `core.lib.loader.module_base`
  (`ModuleBase`, `command`, `watcher`, `loop`),
  `core.lib.loader.module_config` (`ModuleConfig`, `ConfigValue`,
  validators), `core.lib.types`
- Hikka/Heroku (one merged compat, both `hikka.*` and
  `heroku.*` imports, same Rust objects) / FTG
  (`friendly_telegram`, `ftg`): `<top>.loader/utils/security/inline`
- Ataraxia: `ataraxia.api`

Rust-defined surface: `Module`/`ModuleBase` base class
(subclassable from Python), `command`/`watcher`/`loop`/`tds`/
`ratelimit`/`unrestricted` decorators, `ModuleConfig` +
`ConfigValue` + validators (Boolean/String/Secret/Link/Integer/
Float/Choice/Series/MultiChoice) with Rust-side validation,
`Database` get/set, `InlineManager` form/rich_form/gallery/list/
query_gallery (records forms; rendering still kernel-side),
`SecurityManager` + permission flags, utils
(`get_args_raw`, `get_args`, `answer`, `escape_html`,
`get_chat_id`, `get_sender_id`, `censor`).

`RustCompat::load_source/load_file` execs a module, instantiates
Module subclasses, collects commands (`@loader.command` tags and
the `*cmd` convention) and watchers, wires db/inline, and
`dispatch()` drives the handler coroutine on an asyncio loop.

Verified by tests (`cargo test --features rust-compat
rust_compat`, 5 tests): synthetic module load+dispatch+config
validation, framework import-path identity (hikka.loader is
heroku.loader), every framework dialect (MCUB ModuleBase,
Hikka/Heroku/FTG/Ataraxia Rise `..loader`, Ataraxia Ethene
`ataraxia.api` + filters + declarative Config), and real
third-party modules: `cluetest.py` (Hikka, 951 lines,
`.provider`/`.models`/`.glm`), Heroku TagWatcher (`.tw`), FTG
AntiPM (`.notifoff`), Ataraxia Ethene reg_date (`.regd` batch),
MCUB terminal.py register(kernel) + `.tkill` dispatch
through KernelProxy/ClientProxy, Ataraxia Rise Uploader
(`.uplhosts`). Real-module fixtures live in
`tests/fixtures/rust_compat/`.
aiohttp import stubbed in the cluetest harness only; no network.

Compats list (`.compats`): MCUB, Hikka/Heroku, FTG, Ataraxia
Ethene, Ataraxia Rise — all stable. Elys and Hotaru removed.

## What does not exist yet

- The sidecar (`src/pymodules.rs`) is still the default and only
  production path. `RCUB_RUST_COMPAT=1` only registers the Rust
  surface at startup; module loading/dispatch in the kernel does
  not route through it yet.
- Client/kernel proxies exist (MessageProxy, ClientProxy,
  KernelProxy, dispatch_text returning edits/replies,
  load_dir) but the kernel command flow does not route through
  them yet; inline forms are recorded, not rendered/sent.
- The deep framework surfaces (telethon TL registry, inline
  units, pointers, Ethene filters/Guard, FTG database frontend,
  surface/tree import-leak names) are not ported. The full map is
  ~26.5k lines of Python compats plus the SIDECAR_PY core; this
  increment is the core surface, not parity.

## Platforms

- x86_64 glibc: builds and runs with system libpython
  (dynamic link; the binary needs libpython3.12 at runtime).
- x86_64 musl static (current release asset): libpython is a
  glibc shared library; a static musl binary cannot link it.
  Rust-compat builds need a glibc dynamic binary or a musl-built
  CPython.
- aarch64 Android/Termux: needs Termux's Python/libpython at
  build time (`PYO3_CROSS_LIB_DIR` pointing at the Termux
  prefix) and at runtime; the current NDK-only build has no
  libpython to link.

Default builds (no feature) are unchanged: musl + android
release assets keep working exactly as before.

## Status 2027-01-02 (routing + builds)

- Parity: `src/rust_compat.rs` 13837+ lines — TL registry (2605), inline
  units, pointers/middleware, FTG database, Ethene Guard/.atx, surface
  trees. Tests: `cargo test --features rust-compat` 211 (210+1 flaky
  parallel TL test, green alone).
- Kernel routing: `PyModules::request` intercepts
  load_all/command/watcher/callback/ping/meta/set_* when
  `feature=rust-compat && RCUB_RUST_COMPAT=1`, runs embedded via
  spawn_blocking, forms drained to inline_form/rich_form outputs.
  Unsupported request types (event/eval/inline/chosen/atx) fall back
  to sidecar. Sidecar remains default without the flag.
- Android/Termux: staging `build-staging/android-python/`
  (libpython3.14.so from device, Python 3.14.11).
  `PYO3_CROSS_LIB_DIR=$PWD/build-staging/android-python
  PYO3_CROSS_PYTHON_VERSION=3.14` + NDK linker + RPATH
  `/data/data/com.termux/files/usr/lib` builds
  aarch64-linux-android release; readelf NEEDED libpython3.14.so,
  RUNPATH Termux prefix. Python version pinned to device 3.14.
- x86_64: glibc dynamic release builds, `--version` OK,
  ldd libpython3.12.so.1.0. musl static still impossible without a
  custom musl CPython build (non-PIC glibc libpython, no dlopen for
  pip C wheels) — glibc dynamic is the honest x86_64 variant.

## Status 2027-01-02 (client RPC + routing + TL/zstd)

- Client RPC: embedded ClientProxy methods (generic __getattr__
  -> kind, explicit send_message/edit_message/get_me, __call__
  raw) go through a synchronous bridge to the kernel
  ActionHandler (grammers), same action kinds/JSON as sidecar;
  modules get self.client/self.bot_client wired at load.
  Result JSON becomes attribute objects.
- Routing: embedded_request now handles load_all/command/
  watcher/callback/event/eval/inline/chosen/atx_install/ping/
  meta/set_prefix/set_language without sidecar fallback.
- TL bytes(): generic serialization constructor id + present
  fields in registry order, value-inferred types; exact for
  unflagged constructors, flagged types lack flags word.
- .atx zstd in-process via zstd crate, no system binary.
- Tests: rust_compat 14/14 incl. client RPC + routes with fake
  ActionHandler; cargo test --locked 198/198; full
  rust-compat suite 210/212 with 2 lifecycle timing flakes
  under parallel musl CPython build load.

## Status 2027-01-02 (live rich form, verified)

- Live rich form in kernel: `live_rich_form` action creates the
  bot form mid-handler, sends the inline result, waits for the
  chosen `inline_message_id` (15s), initial rich render in place,
  returns the id to the module. `live_edit_rich` /
  `edit_rich_message(inline_message_id=...)` edit the same form
  while the handler keeps running (streaming status, tool log,
  final answer). Sidecar `rich_form` uses this path first and
  falls back to collector output on error.
- Verified 2027-01-02 after interrupted work: `cargo test
  --locked` 199/199 (one stale test updated to assert the
  live_rich_form RPC action instead of collector output),
  `cargo test --features rust-compat rust_compat` 14/14.
- Remaining honest gaps: musl static x86_64 impossible without
  custom musl CPython (glibc dynamic is the variant); TL
  flagged-constructor bytes() lacks flags word; some surface
  names are honest NotImplemented stubs; live on-device run
  (Termux, RCUB_RUST_COMPAT=1) not yet verified. Version in
  tree is 2.4.46, not released/pushed.
