# mcub compat — stable

Status: **stable** (v2.4.43). Class + functional module styles,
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

Structure: `compat.py` is a thin entry point; the sidecar execs
the implementation parts in order into the shared globals (no
imports between parts): `loader.py` (kernel-proxy/event surface),
`security.py` (loader.security records), `version.py`
(core.version + cache purge + removed-TETKO honest module),
`inline.py` (core_inline builders/callbacks/results),
`utils.py` (mcub_utils pure helpers), `register.py`
(`register_mcub_compat` + surface completion, last).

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

2.4.26 audit (vs mcub-fork clone): `kernel_proxy` gained
`get_module_kernel/client/config/db/register`, `EventProxy` +
`wrap_event_for_module` (event.client is the per-module proxy);
`loader.security` gained the record types
(`EventSecurityMeta/SecurityChatRules/SecurityChatDecision/
SecurityChats/SecurityHandler/SecurityId/VALID_PERMISSIONS`);
`core.kernel.Kernel` is the real kernel type;
`hikka_compat.client` resolves; the honest tree is complete
(`core.modules.*` system modules, `core.web.plugins.*`,
`core.lib.base.telegram_backend`); `mcub_utils.utils.strings`
gained `reload_packs/get_available_locales`,
`mcub_utils.utils.get_lang` is real, and
`mcub_utils.utils.{security,arg_parser,tg_emoji}` are
honest-missing. `core.version` carries `parse/InvalidVersion`
(merged back if another compat re-registers it). `core.tetko` honest-errors: the TETKO compat was removed.
Residuals: system-module internals, `core_inline.api.*` /
bot/manager, scheduler and repository/archive remain
honest-missing (Rust-owned); `get_module_*` never returns the
raw kernel/client even for `is_system=True` (P0-2 isolation).

Completion pass (2.4.27): probe vs mcub-fork clone — public defs
139/139, upstream core imports 287/335 with 0 missing and 48
honest (kernel internals only: core.kernel.standard/test_kernel,
core.lib.base.*, kernel_* mixins, loader
dispatcher/repository/archive/protection/loader, mixin.*,
time.scheduler, web.app/auth, core_inline.bot, lib.script —
Rust-owned). Implemented for real: `core_inline.api(.core/.inline)`
result/button builders, InlineButton/InlineKeyboard/CodeInline,
inline callback registry, handlers inline-id waiters,
`core_inline.lib(.manager).InlineManager`, `core_inline.strings`,
`core.lib.loader.hikka_compat.*` mapped onto the live hikka
compat objects (config/decorators/types/inline_types/
inline_utils/proxies/runtime/geek/translat/dependencies/
fake_package detection; load/unload honest), `loader.validators`,
pure `core.lib.utils.{colors,case_insensitive,event_helpers,
logger,key_guard,profiler,cache_purger}`, and mcub_utils pure
submodules `platform/html_parser/message_helpers/emoji_parser/
custom_placeholders/security/arg_parser/tg_emoji/restart`
(restart_kernel/git_verify honest: kernel-owned).

hairpin01 testing port (72e36b0/5436089): `kernel_proxy` gained
`get_allmodules_proxy` + `_ModuleObjectProxy`/`_AllModulesProxy`
(read-only module-object facades: private names and writes raise
`CallInsecure`; `kernel/client/db/register/allmodules` resolve to
the caller's facades, stricter than upstream's target-identity
re-proxy on the allmodules path), and the evaluator persistent
`function` store (`_McubEvalFunctionStore`, config key
`evaluator_functions`) is implemented in `loader.py`. Residuals
owned by pymodules.rs: `ModuleBase.allmodules`/`kernel.allmodules`
already exist there with the RCUB shape, but
`lookup_module/get_loaded_module/allmodules.lookup/
loaded_modules_view` still return raw instances until they wrap
via `_mcub_wrap_module_object`, and `_handle_eval` must add
`function = await _mcub_eval_function_store(local_vars)` to the
eval locals. `_loader`/`loader` stay in `PROTECTED_KERNEL_NAMES`
here: upstream removed them (dbbab62) but native `kernel._loader`
still raises via the underscore rule and `kernel.loader` does not
exist upstream either; the real `_loader` access fix is
hikka_compat-side (226ba82/fb9bb30, compat loader proxy with
system trust forced off), not native MCUB.
