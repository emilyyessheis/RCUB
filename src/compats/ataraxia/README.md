# ataraxia compat

Ataraxia (git.break.wtf/xenside/ataraxia, Hikka API) compat:
`ataraxia.loader/utils/security/validators/types/inline/geek/
translations/main/version/libraries` + the ataraxia-only tree
`ataraxia.database/log/pointers/client/dispatcher`,
`ataraxia.inline.{bot,botapi,convert,errors,events,form,guest,
list,utils,screens,manager,core}`, `ataraxia.utils.*` submodules,
`ataraxiatl` alias.

Loaded by the sidecar from `compats/ataraxia/compat.py`
(written by Rust from `src/compats/ataraxia/`). The entry file is
thin: `_exec_compat_parts([...])` execs the parts below in order
into the shared sidecar globals. Parts do not import each other;
definition order is the original single-file order, with
registration last.

Folder structure:

- `compat.py` — entry point / ordered part list
- `core.py` — identity constants
- `screens.py` — Screen text/keyboard helpers
- `loader.py` — Placeholder/hash loader extras
- `database.py` — Database facade and asset-channel methods
- `log.py` — exception/log handler helpers
- `inline_botapi.py` — Bot API object classes
- `inline_convert.py` — inline errors and conversion helpers
- `inline_bot.py` — inline bot facade and guest-answer patch
- `client.py` — client/dispatcher/inline-manager facades
- `utils.py` — duration/network/entity/platform/git helpers
- `helpers.py` — honest-error and TL-type helpers
- `inline_output.py` — output/pages/file-id surface
- `tree.py` — upstream tree completion builder
- `surface.py` — import-leak/re-export surface completion
- `register.py` — `register_ataraxia_compat` (loaded last)

Loader surface is the shared `_register_top_package` one (same as
hikka/heroku/elys): `Module/Library/tds/command/watcher/
inline_handler/callback_handler/loop/tag/on/raw_handler/
debug_method/placeholder/ModuleConfig/ConfigValue/ConfigCategory/
Command/InlineMessage/InlineCall/validators/need_update/ratelimit/
owner/group_*/pm/unrestricted/inline_everyone/
guest_command/bot_command/get_commands/get_inline_handlers/
get_callback_handlers/get_watchers/get_guest_handlers/
get_bot_handlers/CoreOverwriteError/CoreUnloadError/
VALID_PIP_PACKAGES/USER_INSTALL/import_lib`, plus ataraxia-only
`Database/Placeholder/stop_placeholder/get_module_hash/Screen/
InlineManager`. `loader.security is ataraxia.security`. Validators
are the full set (`MultiChoice/EntityLike/Union/RandomLink/
Secret/...`). Unknown `ataraxia.<xyz>` is an honest `ImportError`,
not a stub.

Identity/semantics: `ataraxia.version.__version__ == "Rise"` (with
`branch/commit/commit_full`), `ataraxia.main.BASE_DIR/BASE_PATH/
CONFIG_PATH` point at the RCUB data dir, `LATIN_MOCK` is the
upstream list. `security.sudo/support` are deprecated no-ops like
upstream, `security.ALL == (1 << 13) - 1` (excludes EVERYONE),
`security.BITMAP` has no SUDO/SUPPORT — scoped to the ataraxia
modules only, other frameworks keep the shared surface.
`types.ataraxiaReplyMarkup` is the upstream typing union,
`types.get_guest_handlers` mirrors the loader one.
`utils.is_up_to_date` is async and `utils.get_version_raw()`
returns `"Rise"` on the ataraxia utils module.

Database/log/client/dispatcher: `database.Database(client)` and
`client.CustomTelegramClient(...)` return the sidecar singletons;
`db.store_asset/fetch_asset/ensure_content_channel/flush/update`
work over the `ataraxia.forums` content channel recorded in the
db (honest `NoAssetsChannel/NoContentChannel` without one).
`log.ataraxiaException.from_exc_info`, `TelegramLogsHandler`
(buffering, `dumps()`), `getlines/override_text/init` are real;
`init()` attaches to the ataraxia logger only. `dispatcher.
CommandDispatcher` exposes the shared `SecurityChecker` as
`.security`.

Inline bot: `self.inline.bot` is a Bot-API-shaped facade
(`invoke/send_message/send_photo/.../edit_message_*/
delete_message(s)/forward_message/copy_message/pin_chat_message/
get_me/get_chat/get_chat_member/ban/unban/restrict_chat_member/
set_my_commands/...`) routing through the sidecar client;
`answer_callback_query/answer_inline_query/answer_guest_query/
answer_web_app_query/get_file` raise `NotImplementedError` (no
Bot API transport). `inline.botapi` objects are real attribute
holders with upstream fields. `inline.convert` implements the
inline-message-id codecs and `markup_from_tl`; TL-shaped helpers
raise honestly. `answer_guest` forwards photo/gif/video/ttl/
on_unload/force_me/always_allow/disable_security to `form()`.

Screen (`ataraxia.inline.screens.Screen`, also
`ataraxia.inline.Screen` / `from ..inline.screens import Screen`):
`add/table/row/keyboard/footer/tap/copy/badge/details/quote/image/
key/button/input/copy_button/label/back/close/pager/page/plain/
html/body/markup/source/warn/icon/fallback/t`, `toast`, `premium`,
plus module helpers `escape/attr/plural/to_rich/strip_tags/
to_plain/fit_keyboard` and `COPY_LIMIT/ROW_LIMIT/KEYBOARD_LIMIT/
STYLES`. Labels/values/cells/attrs are HTML-escaped (rich bodies
of `details/quote/add` are module-composed HTML and pass through).
`tap(..., *args, kwargs={...}, force_me=, always_allow=,
allow_user=)` and `input(..., *args, kwargs={...})` deliver
args/kwargs to the handler. `footer()` appends a working Close
row (sets the keyboard when none). Screen is accepted by
`inline.form` as `rich_html=/rich_text=/text=/reply_markup=` or
positionally, by `inline.show(call, screen)` (inherits the form's
security defaults, toast after the edit) and by
`call.edit_rich(html=Screen)`. Form `force_me/always_allow`
govern tap buttons too; taps belong to the owning module
(unload cleans them).

Guest: `guest_command`/`bot_command` register in the guest/bot
channels, but guest dispatch keeps RCUB semantics — owner/sudo/
admin or an explicit tsec grant `guest:<cmd>`, silence otherwise
(see `examples/guest-bot/README.md`). That is a documented
incompatibility with upstream "guest for everyone", not parity.
Examples: `examples/guest-bot/ataraxia_guest_bot.py`,
`examples/ataraxia-screen/ataraxia_screen.py`.

Relative imports share one `rcub_modules.*` namespace across
frameworks: ataraxia-only names (`client`, `inline.screens/
manager/bot/botapi/convert/errors/guest/core`) mirror there;
`database/log/pointers/dispatcher` and `inline.list/utils/events/
form` relative imports land on the elys-owned mirrors (same
proxy-backed surface, `ataraxiaException`/`flush_all` added).
Absolute `ataraxia.*` imports always get ataraxia objects.

Known gaps: `table(keys=True)` marks the first cell of each row
(upstream semantics unverified), raw TL is limited to the Rust
match arms (incl. `bots.CheckUsernameRequest`), raw errors arrive
as strings, not typed `ataraxiatl.errors.*` classes, `utils.
set_avatar` raises `NotImplementedError`, `inline.bot` is `None`
until the inline bot username is known to the sidecar.

Completeness pass (2.4.27): def-level probe against the upstream
clone covers 874/875 public names across `ataraxia.*` (the one
miss is `utils.__all__`-style `*`), including import-leak names
(TL types/errors, botapi objects, stdlib re-exports, sibling
modules). Added for real: `utils.output` Block/Output/deliver/
pages/rich_pages/send_file, `inline.list.Pages`, Bot API file_id
encode/decode + DOCUMENT_TYPES, `inline.token_obtainment`
(constants, check_bot_username via bots.CheckUsernameRequest),
`_cache` read/write, `_internal` (uv_path/fw_protect real;
restart/die honest NotImplementedError — kernel-owned), loader
UNSUPPORTED_PACKAGES/drop_unsupported/unsupported_import/
pip_install/native_import/patched_import/set_data_root/uv_path,
security mask_key/get_mask/set_mask/resolve_id/PUBLIC_PERMISSIONS,
Module.ataraxia_* handler properties, client force_get_entity/
get_perms_cached/get_fullchannel/get_fulluser + cache dicts,
main device-profile generation, types wrap/syncwrap/StringLoader.
Honest errors, not silent fakes: TokenObtainment.obtain
(BotFather conversation not run; kernel provisions the inline
bot), InlineManager.stop, inline.bot widget methods,
_reference_finder.replace_all_refs, main.save_app/raise_auth.
