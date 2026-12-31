# dragon compat

Dragon-Userbot (Pyrogram) compat: class-less modules of the form

```python
from pyrogram import Client, filters
from pyrogram.types import Message
from utils.misc import modules_help, prefix

@Client.on_message(filters.command("example_edit", prefix) & filters.me)
async def handler(client, message):
    await message.edit("...")

modules_help["example"] = {"example_edit": "..."}
```

Loaded by the sidecar from `compats/dragon/compat.py` (written by
Rust from `src/compats/dragon/`), registered last in
`_install_fake_packages`. Example: `examples/dragon/`.

All 24 upstream Dragon core modules import and register under
this compat (verified statically with a fake-sidecar harness);
the runtime limits below are where behaviour still differs.

## What is provided

- Fake `pyrogram` package — **not** pip Pyrogram. `pyrogram` and
  `dragon`/`dragon-userbot` are framework packages in the requires
  parser (`_FRAMEWORK_PACKAGES` / `is_framework_package`), so
  `# requires: pyrogram` never reaches pip, and a missing
  `pyrogram.*` / `utils.*` import never triggers a pip install of
  the real packages. Unknown `pyrogram.*` / `utils.*` names raise
  an honest `ImportError` naming the missing API; unknown
  `Client.<method>` raises `AttributeError`. No stub fallback.
- `pyrogram.Client`: `on_message` / `on_edited_message` /
  `on_callback_query` / `on_inline_query` / `on_raw_update` /
  `on_deleted_messages` / `on_user_status` decorators (class or
  instance, `group=` ordering), `add_handler` (registers
  immediately, runtime `load_module` path), `remove_handler`,
  and a functional `dispatcher` facade: appending a handler to
  `client.dispatcher.groups[g]` really registers it on the
  sidecar event channel and removing unregisters it, so
  `utils.conv.Conversation` works unmodified.
- Client adapter methods: `send_message`,
  `edit_message_text`/`_caption`, `delete_messages`, `get_me`,
  `get_chat`, `get_users`, `get_messages`, `get_chat_history`,
  `get_chat_history_count`, `search_messages` (async generator,
  server-side search), `get_media_group`, `get_dialogs`,
  `send_photo/document/video/audio/voice/animation/sticker`,
  `send_media_group`, `copy_message`, `copy_media_group`,
  `download_media`, `pin_chat_message`, `unpin_chat_message`,
  `send_reaction`, `forward_messages`, `read_chat_history`,
  `send_chat_action`, `me`, `is_connected`, `start`/`stop`.
  `Client(...)` construction is accepted (session args ignored);
  `run()`/`idle()` raise `NotImplementedError` — RCUB owns the
  loop. `Client.me` is the real account user once
  `get_me()`/`resolve_peer()` ran; before that only the owner id
  is known synchronously, so `me` is a placeholder with
  `id`/`is_self` and no username.
- Admin methods over the sidecar `edit_admin` /
  `edit_permissions` / `kick_participant` / `get_permissions` /
  `iter_participants` RPCs: `restrict_chat_member`,
  `ban_chat_member`, `unban_chat_member`,
  `promote_chat_member` (incl. demote via all-False
  `ChatPrivileges`), `set_administrator_title` (preserves
  current rights), `get_chat_member`, `get_chat_members`
  (async generator), `create_supergroup`, `create_channel`,
  `create_group`, `block_user`, `unblock_user`, `join_chat`,
  `leave_chat`. `set_chat_permissions` goes through raw
  `messages.EditChatDefaultBannedRights`; until Rust grows that
  arm it raises `NotImplementedError` naming the function
  (admintool `ro`/`unro` therefore fail honestly, they do not
  pretend). `ban_chat_member(revoke_messages=True)` applies the
  ban, then raises `NotImplementedError` for the history
  deletion part. Admin RPCs are channel/supergroup-shaped in
  Rust; basic groups may error from the RPC layer.
  `get_chat_members` status is `MEMBER` unless the entity says
  otherwise: the Rust `iter_participants` RPC returns user
  entities only (no per-member status, server filter/search
  ignored, limit clamped to 1000); `query=` is applied
  client-side.
- `pyrogram.filters`: `command(commands, prefixes,
  case_sensitive)`, `me`, `text`, `caption`, `reply`, `private`,
  `group`, `channel`, `incoming`, `outgoing`, `bot`,
  `forwarded`, `forwarded_from`, `mentioned`, `media`, `photo`,
  `document`, `video`, `audio`, `voice`, `sticker`,
  `animation`, `video_note`, `service`, `new_chat_members`,
  `left_chat_member`, `pinned_message`, `via_bot`,
  `sender_chat`, `regex`, `user`, `chat`, `create`, `all`,
  `none`, combined with `&` / `|` / `~`. `filters.create`
  accepts sync and async functions (pyrogram protocol
  `func(filter, client, message)`); async leaves pass the
  sidecar sync pre-filter and are awaited in the handler
  wrapper, so they never degrade to "always True".
- `pyrogram.types`: `Message`, `User`, `Chat`, `Photo`,
  `Document`, `Video`, `Audio`, `Voice`, `Sticker`,
  `Animation`, `VideoNote`, `MessageEntity`,
  `InlineKeyboardButton/Markup`, `KeyboardButton`,
  `ReplyKeyboardMarkup/Remove`, `ForceReply`, `WebAppInfo`,
  `LoginUrl`, `CallbackGame`, `LinkPreviewOptions`,
  `ReplyParameters`, `InputMedia*`, `CallbackQuery`,
  `InlineQuery`, `ChatMember`, `Dialog`, `ChatPermissions`
  (with `_parse`), `ChatPrivileges` (with `_parse`),
  `ChatPhoto` (with `_parse`), `Restriction` (with `_parse`),
  `Poll`/`PollOption`, `Contact`, `Location`, `Venue`, `Dice`,
  `Game`, `WebPage`, `ChatReactions`, `Reaction`,
  `MessageReactions`, `Object` (also
  `pyrogram.types.object.Object`), `List`, `Str`.
  `Chat` carries `is_support`, `permissions`, `linked_chat`,
  `restrictions`, `is_admin`, `deactivated` and bound
  `ban_member`/`unban_member`/`restrict_member`/
  `promote_member`/`get_member`/`get_members`/`set_permissions`.
  `Chat.permissions` comes from `default_banned_rights` when
  Rust provided them; the entity JSON does not carry default
  rights for message chats, so otherwise Telegram's usual group
  defaults are returned (documented approximation).
- `pyrogram.enums`: `ParseMode`, `ChatType`,
  `MessageEntityType`, `MessageMediaType`, `ChatMemberStatus`,
  `UserStatus`, `ChatMembersFilter`, `MessagesFilter`,
  `ChatAction`, `PollType`, each also as its submodule
  (`pyrogram.enums.parse_mode.ParseMode`, ...). All are
  `str`-enums, so `message.chat.type == "supergroup"` and
  `chat.type in ["private", "channel"]` work like upstream.
  Message chats that are megagroups report `SUPERGROUP`, not
  `GROUP`.
- `pyrogram.errors`: `RPCError`, `FloodWait` (`.value` =
  seconds, `.CODE`/`.ID`/`.MESSAGE` set), `FloodPremiumWait`,
  `SlowmodeWait`, `ChatForwardsRestricted`, `UserAdminInvalid`,
  `Unauthorized`, `NotAcceptable`, `AuthKeyUnregistered`,
  `SessionRevoked`, `ChatAdminRequired`, `PeerIdInvalid`,
  `UsernameInvalid`, and the rest of the common pyrogram error
  names — aliases of the sidecar RPC error classes (named after
  the Telegram error code), so `except ChatForwardsRestricted`
  catches what the RPC layer raises. Submodule tree included:
  `pyrogram.errors.exceptions.flood_420.FloodWait`,
  `bad_request_400`, `unauthorized_401`, `forbidden_403`,
  `not_found_404`, `not_acceptable_406`,
  `internal_server_error_500`, `see_other_303`.
- `pyrogram.utils`: `MIN/MAX_USER_ID`, `MIN/MAX_CHAT_ID`,
  `MIN/MAX_CHANNEL_ID`, `get_channel_id`, `get_peer_id`,
  `get_raw_peer_id`, `get_peer_type`, `datetime_to_timestamp`,
  `timestamp_to_datetime`.
- `pyrogram.handlers`: `MessageHandler`,
  `EditedMessageHandler`, `CallbackQueryHandler`,
  `InlineQueryHandler`, `RawUpdateHandler`,
  `DeletedMessagesHandler`, `UserStatusHandler`.
- Dragon's own top-level `utils` package:
  - `utils.misc`: `modules_help`, live `prefix` (bound at module
    import, so a prefix change takes effect on reload),
    `requirements_list`, `python_version`, `userbot_version`
    (`"4.0.0"`), `gitrepo` facade (upstream remote/branch,
    placeholder commit — there is no Dragon git checkout under
    RCUB).
  - `utils.scripts`: `text`, `with_reply`, `interact_with` +
    `interact_with_to_delete`, `format_module_help`,
    `format_small_module_help`, `resize_image` (PIL, upstream
    algorithm), `restart`, `load_module`, `unload_module`,
    `parse_meta_comments`, `import_library(name, package=None)`
    with pip install on `ImportError` (framework names never
    pip, appends to `requirements_list`), `format_exc(e,
    suffix="")` in upstream HTML format.
  - `utils.db`: `db.get/set/remove(owner, key, ...)`,
    `db.get_collection(owner)` (plain dict copy), `db.close()`
    (flush/save; the shared sidecar Database stays open),
    `db[owner]` bucket, `Database` singleton — persisted in
    `.rcub_db.json`.
  - `utils.config`: `modules_repo_branch` (env
    `MODULES_REPO_BRANCH`, default `"master"`), `db_type`,
    `db_url`, `db_name`, `test_server`. `api_id`/`api_hash`
    deliberately raise `AttributeError` instead of fake
    credentials.
  - `utils.conv`: `Conversation` (upstream implementation over
    the dispatcher facade).

## Raw MTProto (`pyrogram.raw` + `client.invoke`)

`client.resolve_peer(id_or_username_or_"me")` returns a raw
`InputPeerUser/Chat/Channel` with the real `access_hash` from
`get_entity`. `client.invoke(functions.<ns>.<Name>(...))`
forwards to the Rust raw-action RPC (`kind="raw"`,
`request="<Name>Request"`) — the same channel Telethon-shaped
raw requests use — and re-shapes the result into pyrogram raw
types (`raw.types.User/Chat/Channel/Message/Dialog/UserFull`,
dict-style access included). Any PascalCase name under
`pyrogram.raw.functions.<ns>` / `pyrogram.raw.types` resolves;
support is decided by Rust, not by a compat-side whitelist, so
new Rust arms light up automatically.

Working today (Rust arm exists): `users.GetFullUser` (user_info),
`messages.GetDialogs` (admlist; chats are enriched with
`creator`/`admin_rights` via `get_permissions`, best-effort per
chat), `contacts.Block`/`Unblock` (antipm block, stickers),
`messages.DeleteHistory` (antipm), `channels.CreateChannel`
(notes/filters supergroup), plus the rest of the Rust
`RAW_SUPPORTED` set. Emulated exactly over other RPCs:
`channels.GetChannels` (admintool tmute list),
`messages.GetAllChats` (clear_notifs chat list).

Honest `NotImplementedError` (no Rust arm yet, result is never
faked): `account.GetAuthorizations` /
`account.ResetAuthorization` (sessionkiller cannot list or kill
sessions), `messages.ReportSpam` and `channels.ReportSpam`,
`channels.DeleteParticipantHistory` (admintool
`delete_history`/`report_spam` commands and the ban options),
`messages.ReadMentions` / `messages.ReadReactions`
(clear_notifs commands; the chat list part works, the read
itself does not), `messages.EditChatDefaultBannedRights`
(`set_chat_permissions`).

`on_raw_update` rides the sidecar raw event channel; the update
object is shaped from the Rust raw JSON (type name + typed
fields; `UpdateServiceNotification.type/message` recovered from
the debug text). `users`/`chats` dicts are empty — Rust does not
serialize them for raw updates.

## Routing and man

- A handler whose filter is a command filter and does not require
  incoming messages (`filters.command(...) & filters.me`, plain
  `filters.command(...)`, `(command a | command b) & filters.me`)
  is registered in the normal RCUB command registry under each
  command name, so prefix dispatch, man and conflicts behave like
  every other framework. Extra filter constraints
  (`& filters.private`, `& filters.reply`, ...) are re-checked in
  the wrapper. The current RCUB prefix is always accepted by the
  command filter in addition to the declared prefixes (the
  imported `prefix` string goes stale on a prefix change without
  reload; Rust dispatch already used the current one).
- Every other `on_message` handler rides the `newmessage` event
  channel, `on_edited_message` the `messageedited` channel,
  `on_raw_update` the `raw` channel, `on_deleted_messages` the
  `messagedeleted` channel, `on_user_status` the `userupdate`
  channel, with the full filter checked per message.
  `ContinuePropagation` (raised directly or via
  `message.continue_propagation()`) passes to the next handler;
  `StopPropagation` stops the chain. Pyrogram's
  one-handler-per-group rule is not reproduced: RCUB dispatch is
  flat, every matching handler runs in group/registration order
  unless propagation is stopped.
- A class-less file still lands in man/modules: collection builds
  a synthetic module instance named after the `modules_help` key
  (file stem when there is no `modules_help`), framework `dragon`,
  command docs from `modules_help` values (keys may carry argument
  hints: `"ll [reply on photo]*"` documents command `ll`).
  `detect_framework` (sidecar + `loader.rs`) returns `dragon` for
  `pyrogram` / `utils.misc|scripts|db` imports, before `hikka`;
  `loader.rs` `module_metadata` also reads the name/docs from
  `modules_help` for install-time display.
- Reload is clean: `modules_help`, pending decorators and the
  synthetic instance are rebuilt per load; a failed or retried
  exec (missing-import install) does not leak handlers.

## Message adapter

`text`/`caption` (caption when media is present; both are
`Str` with `.markdown`/`.html` from the sidecar event when
available), `command` (`[name, *args]`, shlex-split), `matches`
(regex filter), `chat` (marked id, `ChatType`), `from_user`,
`sender_chat` (channel posts, anonymous admins, linked-channel
messages), `reply_to_message` (prefetched before the handler
runs, so its text/media are real; id-only placeholder if the
fetch fails), `reply_to_message_id`, `entities`/
`caption_entities`, media slots (`photo`... with `file_id`
handles that round-trip through `client.download_media(file_id)`
inside RCUB only), `media`, `media_group_id`, `outgoing`,
`mentioned`, `views`, `forwards`, `date`/`edit_date`, `link`,
`new_chat_members`, `left_chat_member`, `via_bot`,
`forward_from`/`forward_from_chat`/`forward_date`, `poll`.
Methods: `edit`/`edit_text`/`edit_caption`, `reply`/`reply_text`
(quote defaults: quoted in groups/channels, not in private; the
returned message edits its own reply output in place — it has
no real message id until Rust sends it),
`reply_photo/document/video/audio/voice/animation/sticker`,
`delete`, `pin`, `unpin`, `react(emoji, big=)`,
`download(file_name=)`, `forward`, `mark_read`,
`continue_propagation`, `stop_propagation`. Pyrogram kwargs
`parse_mode` (enum), `disable_web_page_preview`,
`link_preview_options`, `disable_notification`,
`protect_content`, `schedule_date`, `reply_to_message_id`,
`reply_parameters`, `entities`, `reply_markup` are converted;
unsupported kwargs (`has_media_spoiler`, `progress=`, ...) raise
`NotImplementedError` instead of being silently dropped.

`on_callback_query`/`on_inline_query` route through the sidecar
callback/inline registries (filters checked on data/query).

## load_module / unload_module / restart

`utils.scripts.load_module(name, client, message)` execs
`modules/custom_modules/<name>.py` (or `modules/<name>.py`, or
the RCUB modules dir), installs `# meta requires:` packages,
registers handlers immediately and copies the file into the
RCUB modules dir so it survives restart. The Rust-side command
list refreshes on the next module reload/restart; sidecar
registration is immediate. `unload_module` drops handlers,
commands, `modules_help`, the synthetic instance and the
persisted file. `restart()` reloads all Python modules;
process/session restart is Rust-owned and is not faked.

Known gaps: media `file_id` is an RCUB handle not a Pyrogram
file_id, `message.reply()` result id is 0 (collector output),
top-level `utils` is Dragon's package (a pip package named
`utils` cannot be imported by other modules while this compat
is registered), raw result chats/users carry only the fields
the Rust entity JSON has (no photo/support/restriction data),
`Chat.permissions` defaults as documented above.
