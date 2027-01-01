# ftg compat — stable

FTG (Friendly Telegram) compat: `friendly_telegram.loader/
utils/database/translations/main/configurator/compat` from
the upstream tree (friendly-telegram/friendly-telegram),
plus the later-FTG dialect surface modules in the wild import
(`@loader.command/watcher/ratelimit/unrestricted`, `security`
OWNER/SUDO/..., `self.inline.form/gallery/list/query_gallery`,
`InlineManager`, validators, inline types/units) over the
same sidecar mechanisms Hikka uses. FTG is Hikka's ancestor;
the 2019 upstream tree itself has no inline/security/types
modules.

Tops registered by `register_ftg_compat(shared)`:

- `friendly_telegram.*` — canonical package;
- `friendly-telegram.*` — upstream package name (same module
  objects; importable via importlib / relative imports);
- `ftg.*` — same module objects, registered **additively**:
  when hikka loaded first, `ftg` is the herokutl alias and
  `ftg.tl.*` stays untouched, FTG submodules are added next
  to it, so both `import ftg.tl...` and
  `from ftg import loader` work;
- `rcub_modules.*` — additive relative-import mirrors only:
  existing entries (usually hikka's `loader.Module`, utils
  semantics) are never overwritten, only missing FTG names
  are filled in. Relative-import FTG modules therefore keep
  the semantics of whichever compat registered
  `rcub_modules.*` first; absolute FTG imports get exact FTG
  semantics (`utils.get_args` → `False` on empty text,
  `utils.answer` → list, `get_chat_id` strips `-100`,
  `ModuleConfig` triples with `getdoc/getdef`).

`loader.Module` is its own class subclassing the sidecar
`HikkaModule`/`_BaseModule` when present (kernel loader,
dispatch, per-module db/client facades and the
`config_complete → client_ready(client, db)` lifecycle —
upstream FTG's own order — recognize FTG instances), and a
standalone base otherwise. Registering FTG never replaces
`hikka.loader.Module` or mutates `shared["_attrs"]` /
`_UTILS_ATTRS`.

Honest remainders: `main.main/amain/run_config`,
`configurator.run/*_config`, `heroku.publish/get_app` raise
`NotImplementedError` (process lifecycle, configuration and
deploy are kernel-owned); `database.CloudBackend` delegates
to the sidecar db instead of a private channel;
`compat.raphielgang` MONGO/REDIS are `None`;
inline `form/gallery/...` raise `InlineDownError` when no
inline bot exists in the runtime.

Status: stable (synthetic FTG module harness: relative +
absolute imports, `@loader.tds`, triples + `ConfigValue`
config, `*cmd` + `@loader.command`, watcher, strings,
`db.get/set`, `utils.answer`, inline form, security flags,
`Modules` dispatch/aliases, herokutl-alias non-clobbering).

## File layout

Multi-file compat: `compat.py` is a thin entry that execs
the parts below in order into the sidecar globals (one
shared namespace, no imports between parts — same code,
split by domain; every top-level name is `_ftg_`/`_FTG`
prefixed so nothing clobbers sidecar globals):

- `types.py` — helpers, exceptions, cache records, typing
- `config.py` — ModuleConfig/ConfigValue/categories, validators
- `strings.py` — Strings (dict + locale tables, unknown marker)
- `security.py` — OWNER/SUDO/... flags, decorators, checker
- `database.py` — frontend Database, backends, pointers
- `utils.py` — upstream utils semantics + later helpers
- `inline.py` — InlineManager, inline types/units, markup
- `module.py` — Module/Library, Modules registry
- `loader.py` — tds, decorators, safe proxies, loader attrs
- `translations.py` — Translator, main, version, configurator
- `compat_layers.py` — compat.dbhelper/uniborg/raphielgang/
  util, BotCompat finder, geek
- `register.py` — tops + relative mirrors, non-clobbering
