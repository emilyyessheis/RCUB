# elys compat

Elys compat (ZavozDevs/Elys, upstream elys v0.1.1): elys.*
packages, inline manager surface, database facade and
relative-import mirrors (rcub_modules.*). Loaded by the sidecar
from `compats/elys/compat.py` (written by Rust from
`src/compats/elys/`); shared loader/utils/inline semantics live
in `src/pymodules.rs`. Surface and limits: PARITY.md,
"Elys modules" section.

The entry file is thin: `_exec_compat_parts([...])` execs the
parts below in order into the shared sidecar globals. Parts do
not import each other; definition order is the original
single-file order, with registration last.

Folder structure:

- `compat.py` — entry point / ordered part list
- `database.py` — Database facade
- `pointers.py` — nested pointer and middleware classes
- `emojis.py` — emoji registry and conversion surface
- `log.py` — exception/log handler helpers
- `inline.py` — inline mixins, bot-update handlers, FSM surface
- `internal.py` — honest raisers and `_internal` facade
- `storage.py` — local/remote storage and `tl_cache` facades
- `dispatcher.py` — dispatcher facade
- `configurator.py` — configurator/qr/mcub_compat facades
- `inline_tl.py` — `inline.tl` surface
- `assets.py` — database asset-channel methods
- `register.py` — `register_elys_compat` (loaded last)

Tree: `elys.loader/utils/security/validators/types/inline/geek/
translations/main/version/database/emojis/pointers/log/libraries/
modules` plus the known periphery `_internal/_local_storage/
_types/tl_cache/dispatcher/configurator/qr/secure/mcub_compat/
langpacks` and `inline.{core,form,gallery,list,events,utils,
query_gallery,bot_pm,token_obtainment,tl,screens,manager,types}`.
Every known name is a real facade or raises `NotImplementedError`
naming the missing transport — no silent stub modules inventing
classes. Relative imports mirror the same objects under
`rcub_modules.*`.

Highlights:

- `_internal.restart/die` raise honestly (kernel lifecycle is
  Rust-owned; use `.restart`); `fw_protect/print_banner` work.
- `_local_storage.LocalStorage/RemoteStorage` are real: module
  source cache under `<data dir>/.elys/modules_cache` (upstream:
  `~/.elys`), remote fetch over HTTPS with local fallback.
- `tl_cache.CustomTelegramClient(...)` returns the sidecar client
  singleton. `dispatcher.CommandDispatcher.security` is the shared
  `SecurityChecker` (same object as `client.dispatcher.security`).
- `configurator.tty_print/tty_input` work; `api_config` raises
  (kernel config is Rust-owned). `qr.QRCode` raises (QR login is
  Rust-owned). `secure.customtl/patcher` raise (MTProto transport
  is Rust-owned). `mcub_compat` is inert — MCUB modules load
  natively in RCUB (`prepare()` declines, `diagnostics()` says so).
- Inline mixins (`Form/Gallery/List/QueryGallery/Events/Utils/
  BotPM/TokenObtainment`) subclass `InlineUnit` and bind to the
  inline proxy; `InlineManager(...)` returns the proxy.
  `register_bot_update_handler(handler_id, update_type, handler)`
  / `unregister_bot_update_handler(handler_id)` work on
  `self.inline` and the mixins; handlers fire for
  `inline_query/callback_query/chosen_inline_result`, other types
  stay registered-only. FSM (`set_fsm_state/get_fsm_state/ss/gs`,
  `self.inline.fsm`) follows upstream BotPM semantics.
  `inline.tl.TelethonBot` delegates to the client proxy;
  `web_document/make_button` build plain button/document dicts.
- `emojis` carries the full upstream registry (190 entries):
  `render_emojis` expands `{e:name}`/`{emoji:name}`,
  `clean_emojis/get_emoji/format_custom_emoji/
  convert_to_alt_emoji/convert_to_tg_emoji/set_alt_emoji_format/
  is_alt_emoji_format` and the `E`/`emoji`/`emojis` accessor
  follow upstream semantics (unknown alias stays `{e:name}` /
  raises `AttributeError` on the accessor).
- `log.ElysException` is the real container class with
  `from_exc_info`; `TelegramLogsHandler` buffers for `dumps()`;
  `getlines/override_text/init` are real (`init()` attaches to
  the elys logger only).
- `pointers` has real `NestedPointerDict/List`, `PointerTuple`
  and serializing/NamedTuple middleware classes; `database`
  re-exports them. `db.store_asset/fetch_asset/
  ensure_content_channel/flush/update/init` work over the
  `elys.forums` content channel (honest
  `NoAssetsChannel/NoContentChannel` without one).
- Identity: `elys.version.__version__ == (0, 1, 1)`,
  `branch == "master"`, `NO_GIT`; `elys.main.BASE_PATH/
  CONFIG_PATH/SESSIONS_DIR/LATIN_MOCK` (list) point at the RCUB
  data dir, `SuperList/InteractiveAuthRequired/parse_arguments/
  clients/sessions` present. `translations` uses upstream
  `LANGUAGE_ALIASES={ua: uk, jp: ja}`, `LANGUAGE_COMPAT_ALIASES`,
  `MEME_LANGUAGES`, `iter_language_codes(language)`,
  `get_language_pack_path`, and `fmt(text, kwargs)` with emoji
  rendering.

Known gaps: relative `..version/..main/..translations` imports
land on the shared mcub-owned `rcub_modules.*` modules (absolute
`elys.*` imports get elys identity); raw TL/elystl fork additions
are limited to the Rust match arms; `utils.set_avatar` and
similar profile RPCs are sidecar-side.
