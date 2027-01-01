# ataraxia compat — stable (Ethene + Rise)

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
- `ethene.py` — Ethene api=1: `ataraxia.api`, filters, Guard,
  config, emoji, `.atx` read/pack/install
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

Identity/semantics: `ataraxia.version.__version__ == "Ethene"`
(legacy codename `"Rise"` kept as `version.legacy_version`, with
`branch/commit/commit_full`), `ataraxia.main.BASE_DIR/BASE_PATH/
CONFIG_PATH` point at the RCUB data dir, `LATIN_MOCK` is the
upstream list. `security.sudo/support` are deprecated no-ops like
upstream, `security.ALL == (1 << 13) - 1` (excludes EVERYONE),
`security.BITMAP` has no SUDO/SUPPORT — scoped to the ataraxia
modules only, other frameworks keep the shared surface.
`types.ataraxiaReplyMarkup` is the upstream typing union,
`types.get_guest_handlers` mirrors the loader one.
`utils.is_up_to_date` is async and `utils.get_version_raw()`
returns `"Ethene"` on the ataraxia utils module.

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

Ethene (api=1, upstream HEAD 7f0b24b): `ataraxia.api` is complete —
all 19 names of upstream `api.__all__` (`Module/Config/Option/Role/
LoadError/Suspend/command/watcher/raw/inline_query/guest_command/
callback/bot_event/placeholder/loop/filters/emoji/utils/validators`).
Decorators really register and dispatch through the sidecar
registries: commands (aliases, filter, dangerous), watchers,
inline queries, callback prefixes (`prefix:...` button data),
guest commands, raw updates, bot events (inline_query/
callback_query/chosen_inline_result transports), placeholders
(shared placeholder registry), loops (autostart after on_load,
stopped on unload). Filters combine with `& | ~` and really
filter (out/private/group/channel/text/media/photo/video/audio/
document/sticker/forwarded/reply/mentioned/via_bot/command/
editable/chat/user/regex). `Module` gives `client/inline/account/
meta/store/modules/allclients/t()/data_dir()/spawn()/invoke()/
ask_join()` (ask_join returns False — no MTProto inline bot),
`strings = {lang: {key: text}}` with `{e.name}` premium emoji
rendering and `{value}` substitution, package `locales/*.yml|json`
for `.atx` modules. Config: `config: Settings` annotation,
`Option(default, doc, validator, on_change=, folder=)`, values
persist in db section `<module id>` key `__config__`, validation
errors keep the previous value, `on_change` fires on write,
`reset/reset_all/is_changed/names/options/getdoc` work.
`self.store` is the db section with `live()` pointer lists/dicts.
`ataraxia.emoji` carries the full upstream name table + aliases,
`render_text/plain`, `Emoji.render(premium)`.
`ataraxia.runtime.{specs,filters,config,module,guard,context,
source}` mirror the api objects.

Guard: grants table in db section `ataraxia.rights`
(`owners/groups/grants`, upstream row shape
`{who, what, chat, until}`), `allow/deny/add_owner/remove_owner/
set_group/add_to_group/remove_from_group/remove_group/personal/
allows`, handler keys `<module>.<command>` /
`<module>.callback.<prefix>` / `<module>.inline.<name>`,
`module.*` wildcards, chat-scoped and expiring grants, dangerous
commands accept only explicit user/group grants (never roles).
`access=[Role...]` is a request upstream (owner grants in the
`.access` screen, not ported); RCUB seeds the requested role
grants once per handler (marker in `ataraxia.rights.seeded`) so
modules work out of the box — `Guard.deny` then sticks across
restarts. Member/admin roles resolve from perms attached to the
event; without perms data they deny (fail closed).

`.atx` packages: `ataraxia.pack.read/pack/install` +
`runtime.source.read/pack/Meta/SourceError` implement the
upstream format (tar+zstd, `module.toml` + `__init__.py` in root
or single folder, api=1, id regex, unknown-field/bad-api/bad-id/
syntax/outside-import rejection, traversal/symlink/duplicate
refusal, 20 MiB archive/tree, 5 MiB file, 500 files limits).
Install unpacks to `modules_loaded/.ataraxia/<id>/` and writes a
generated `<id>.py` shim that loads the package (relative
imports and locales work) through the normal module loader.
zstd comes from `compression.zstd` (Python 3.14),
the `zstandard` package, or a `zstd` binary; without any of
them `.atx` reading raises an honest `bad_archive` SourceError.
Installing an `.atx` by replying to it with `.im` is not wired
in the Rust loader yet — `ataraxia.pack.install(data)` from a
module/eval is the entry point.

Architecturally impossible / not ported: encrypted sessions
(`ataraxia.key`), MTProto inline bot (RCUB inline is Bot API),
multi-account `Account` (one RCUB account; `clients/allclients`
return the single client), upstream `.atxbak` backup format,
the `.access`/security screens, `system-packages` in
module.toml (parsed, warned about, not installed; plain
`dependencies` DO install through the sidecar pip mechanism
before the package lands), Python 3.14
requirement (compat runs on the sidecar python).
