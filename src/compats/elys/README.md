# elys compat

Elys compat (ZavozDevs/Elys, upstream elys v0.1.1): elys.*
packages, inline manager surface, database facade and
relative-import mirrors (rcub_modules.*). Loaded by the sidecar
from `compats/elys/compat.py` (written by Rust from
`src/compats/elys/`); shared loader/utils/inline semantics live
in `src/pymodules.rs`. Surface and limits: PARITY.md,
"Elys modules" section.

Status: **stable-ready** (2027-01-01 completion pass).
Def-level probe against upstream HEAD 5be7c23: 853/853 real
public names across the elys.* tree (excluding upstream core
modules themselves; the only probe misses are two `*`
star-import artifacts), 292/292 public class methods, and
823/823 imports that upstream code makes from elys.* /
relative `..` paths. No silent stub modules inventing classes:
every known name is a real facade over the sidecar or raises
`NotImplementedError` naming the missing transport.

The entry file is thin: `_exec_compat_parts([...])` execs the
parts below in order into the shared sidecar globals. Parts do
not import each other; registration runs last and finishes with
the surface fill.

Folder structure:

- `compat.py` — entry point / ordered part list
- `database.py` — Database facade (singleton, never a stub)
- `pointers.py` — nested pointer and middleware classes
- `emojis.py` — emoji registry (190 entries) and conversion
- `log.py` — ElysException, TelegramLogsHandler, helpers
- `inline.py` — inline mixins, bot-update handlers, FSM
- `internal.py` — honest raisers and `_internal` facade
- `storage.py` — local/remote storage and `tl_cache` facades
- `dispatcher.py` — dispatcher facade (ALL_TAGS, exc handlers)
- `configurator.py` — configurator/mcub_compat facades
- `inline_tl.py` — `inline.tl` surface
- `assets.py` — database asset-channel methods
- `qr.py` — real QR encoder (byte/alpha/numeric, versions
  1-10, all EC levels) with the upstream elys.qr API
- `surface.py` — surface completion: import-leak names, class
  methods (Module elys_* properties, ModuleConfig grouping,
  Database redis/migrate/read, allmodules management, client
  entity/perms/full caches), main/secure/tl_cache periphery,
  `_reference_finder`, utils submodules, mcub_compat subtree
- `register.py` — `register_elys_compat` (loaded last)

Tree: `elys.loader/utils/security/validators/types/inline/
translations/main/version/database/emojis/pointers/log/
libraries/modules` plus the known periphery `_internal/
_local_storage/_reference_finder/_types/tl_cache/dispatcher/
configurator/qr/secure{,.customtl,.patcher}/mcub_compat/
langpacks` and `inline.{core,form,gallery,list,events,utils,
query_gallery,bot_pm,token_obtainment,tl,screens,manager,
types}`. Relative imports mirror the same objects under
`rcub_modules.*`, and `..version`/`..main` report the elys
identity ((0, 1, 1)) for elys modules via the sidecar
framework-identity wrapper.

Highlights:

- `_internal.restart/die` and `main.restart/run_config/Elys`
  raise honestly (kernel lifecycle is Rust-owned; use
  `.restart`); `fw_protect/print_banner` work.
  `main.generate_app_name/get_app_name/
  generate_random_system_version/raise_auth` are real.
- `_local_storage.LocalStorage/RemoteStorage` are real: module
  source cache under `<data dir>/.elys/modules_cache` (upstream:
  `~/.elys`), remote fetch over HTTPS with local fallback.
- `tl_cache.CustomTelegramClient(...)` returns the sidecar
  client singleton, with elys entity/perms/full caches,
  `force_get_entity/get_perms_cached/get_fullchannel/
  get_fulluser`, `forbid_constructor(s)`.
  `dispatcher.CommandDispatcher.security` is the shared
  `SecurityChecker` (same object as `client.dispatcher.security`).
- `configurator.tty_print/tty_input` work; `api_config` raises
  (kernel config is Rust-owned). `secure.customtl/patcher`
  raise (MTProto transport is Rust-owned). `mcub_compat` is
  inert — MCUB modules load natively in RCUB (`prepare()`
  declines, `diagnostics()` says so) — but its whole subtree
  imports cleanly, and `detect.parse_requires/parse_header/
  detect_style` are real.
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
  `getlines/override_text/init/rotating_handler/INTERNET_ERRORS`
  are real (`init()` attaches to the elys logger only).
- `pointers` has real `NestedPointerDict/List`, `PointerTuple`
  and serializing/NamedTuple middleware classes; `database`
  re-exports them. `db.store_asset/fetch_asset/
  ensure_content_channel/flush/update/init` work over the
  content channel; for elys callers a missing channel raises
  honest `NoContentChannel` (upstream semantics) instead of
  auto-creating one. `db.migrate_data/read` are real;
  `redis_init/remote_force_save` return False (no redis
  transport in RCUB, database is local JSON).
- `qr.QRCode` really encodes: add_data/make/get_matrix/
  print_ascii, mask selection by penalty score, RS error
  correction verified by syndrome checks in the harness.
  Versions above 10 and kanji mode raise honestly.
- Identity: `elys.version.__version__ == (0, 1, 1)`,
  `branch == "master"`, `NO_GIT`; `elys.main.BASE_PATH/
  CONFIG_PATH/SESSIONS_DIR/LATIN_MOCK` (list) point at the RCUB
  data dir, `SuperList/InteractiveAuthRequired/parse_arguments/
  clients/sessions` present. `translations` uses upstream
  `LANGUAGE_ALIASES={ua: uk, jp: ja}`, `LANGUAGE_COMPAT_ALIASES`,
  `MEME_LANGUAGES`, `iter_language_codes(language)`,
  `get_language_pack_path`, `PACKS`, and `fmt(text, kwargs)`
  with emoji rendering.

Honest limits (architectural, not missing surface): MTProto
transport (`secure.*`, raw TL beyond the Rust match arms,
elystl fork additions), kernel lifecycle/config/auth
(`main.Elys/restart/run_config/compute_check`, QR login),
redis database transport, rich/ephemeral client methods
(`translate_rich_message` etc.), QR versions >10 / kanji mode,
`elys.geek` (no geek tree in upstream v0.1.1), and bot-update
types other than inline_query/callback_query/
chosen_inline_result stay registered-only.
