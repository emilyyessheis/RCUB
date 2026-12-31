# tetko compat

Status: **stable** — no beta label. Not literal 100%: see
known limits below (2.4.26 audit vs TETKO-UserBot clone).

TETKO-UserBot (https://github.com/anhedonuya/TETKO-UserBot)
tetko-compat 0.9.1 modules: `from core.tetko import Module,
command, watcher, callback, loop, db_get, db_set`. Only the
module API is compat surface; TETKO's design (shell prompt,
terminal UI, banners) is not copied — `shell.wrap`/`ui` render in
RCUB's plain style and man/cfg keep the RCUB design with a
"Mодуль TETKO, работает через TETKO compat" type line.

Surface: `core.tetko` + submodules `module`, `decorators`
(command/watcher/callback/loop/rate_limit), `config`
(ModuleConfig over the RCUB module-config store, so `.cfg` edits
reach the module), `db` (db_get/db_set/db_del/db_list/db_clear +
Storage), `context`, `registry` (Registry/Command over live
state), `loader`, `dispatcher`, `kernel` (config/context/
registry/loader/dispatcher/inline/inline_manager/bot_client/
version_manager/log_chat_id/client), `inline`
(make_button/form/edit/answer + switch dict buttons),
`inline_manager`, `exceptions`, `version_utils`, `shell`, `ui`;
`core.version` carries the TETKO kernel version 0.0.10.0.
Unknown `core.tetko.*` submodules are an honest ImportError.
`tetko` is never a pip package.

Routing: `@command` (aliases, doc dict/str, only_for="owner",
rate_limit in both decorator orders, `(event)` and
`(event, args)` signatures) goes to the normal RCUB command
registry; `@watcher` to the watcher channel; `@callback` to
patternless callback handlers (make_button token handlers keep
priority, like TETKO's dispatcher); `@loop` to InfiniteLoop.
Lifecycle on_load/on_unload, `self.cfg/log/client/kernel/strings/
_t`, description dict in man.

Proven by `examples/tetko/tetko_example.py` and the regression
test `tetko_compat_full_surface`.

Loaded by the sidecar from `compats/tetko/compat.py` (written by
Rust from `src/compats/tetko/`).

2.4.26 audit: submodule re-exports completed
(`module.ModuleConfig`, registry/loader error classes,
`loader.is_mcub_module` real detector, kernel/dispatcher
`Context/Registry/...`, inline `KeyboardButton*` TL types),
`core.version.bump_version` real, `core.tetko.mcub_compat.*`
honest tree with real `detector.is_mcub_module`.
Known limits: `core.tetko.bot` (BotClient) and
`core.tetko.log_handler` (TelegramLogHandler) are
honest-missing; `mcub_compat` internals other than the
detector are honest-missing (RCUB's own mcub compat is the
implementation); `dispatcher.handle_message/handle_callback`
and `kernel.start/stop/setup_mcub_inline` honestly raise
(dispatch/lifecycle are RCUB-owned) instead of silently
no-oping; `load_mcub_module` raises (install via `.im`).
`core.version` is the TETKO kernel version, so MCUB modules
reading `core.version.__version__` see the TETKO value
(helpers `parse/InvalidVersion` are merged back).
