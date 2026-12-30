# mcub compat — stable

Status: **stable** (v2.4.23). Class + functional module styles,
Register introspection/invoke/watcher gating, ModuleConfig UI items
(positional args, Group nesting, show_if, owner-resolved callables),
validator parity with the original, callback arity
(on_change/on_click/custom_handler), inline_form/fields,
register_inline/callback handlers, kernel config-key API,
handle_error/log_error/is_sudo/is_allow signatures and
raw_text/format_with_html entity unparse are covered by the
`mcub_compat_full_surface` host test. Honest residuals: unimplemented
upstream areas still raise ImportError instead of stubbing (see P0-1),
and device behaviour is verified by the owner, not host tests.

MCUB compat: core.* / core_inline.* / mcub_utils.* + relative-import root.

Loaded by the sidecar from `compats/mcub/compat.py` (written by Rust from `src/compats/mcub/`).

Audit `audit_full/07-mcub-compat.md` P0 status:

- P0-1 honest imports: `core.lib.*` / `core_inline.*` / `mcub_utils.*`
  are not stubbed. Every public MCUB module is registered explicitly:
  implemented (`module_base`, `decorators`, `module_config`, `register`,
  `security`, `kernel_proxy`, `loader.inline`, `types` incl.
  `Kernel/Client/Register`, `rich_buttons`, `utils.exceptions`,
  `time.cache.TTLCache`, `langpacks`, `core_inline.handlers`
  form lookup) or honest-missing (attribute access raises
  `ImportError` naming the API: `core_inline.api.*`, loader
  dispatcher/repository/archive, `core.lib.base.*`, `core.web.*`, …).
- P0-2 isolation: modules get per-module kernel/client/db/register/
  config/allmodules proxies, never the shared objects. Protected
  kernel registries, private names, cross-module db/config access
  and dangerous client methods raise `CallInsecure`. Deviations:
  `client.on/add_event_handler/parse_mode` stay (RCUB watcher path),
  shared loader namespaces (`heroku.forums`, security lists, loader
  prefixes) are read-only.
- P0-3 kernel facade: `kernel.config` is a live view of
  `config.json` (sensitive keys hidden from modules), writes are
  module-scoped until `kernel.save_config()` merges them into the
  fresh file; `bot_client` is a bot proxy when
  `inline_bot_username` is configured (identity + inline edits;
  bot sending raises `NotImplementedError`), else `None` with
  `is_bot_available()`; `system_modules_view` lists the Rust system
  modules.
- P0-4 db/config writes are atomic (tmp + fsync + rename + dir
  fsync) with `0600` permissions.
