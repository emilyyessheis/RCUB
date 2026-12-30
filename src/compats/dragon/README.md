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

## What is provided

- Fake `pyrogram` package — **not** pip Pyrogram. `pyrogram` and
  `dragon`/`dragon-userbot` are framework packages in the requires
  parser (`_FRAMEWORK_PACKAGES` / `is_framework_package`), so
  `# requires: pyrogram` never reaches pip, and a missing
  `pyrogram.*` / `utils.*` import never triggers a pip install of
  the real packages. Unknown `pyrogram.*` / `utils.*` names raise
  an honest `ImportError` naming the missing API; unknown
  `Client.<method>` raises `AttributeError`. No stub fallback.
- `pyrogram.Client`: `on_message` / `on_edited_message`
  decorators (class or instance, `group=` ordering),
  `add_handler(MessageHandler/EditedMessageHandler)`, adapter
  methods `send_message`, `edit_message_text`/`_caption`,
  `delete_messages`, `get_me`, `get_chat`, `get_users`,
  `get_messages`, `get_chat_history`, `send_photo/document/video/
  audio/voice/animation/sticker`, `download_media`,
  `pin_chat_message`, `unpin_chat_message`, `send_reaction`,
  `forward_messages`, `read_chat_history`, `send_chat_action`,
  `me`, `is_connected`, `start`/`stop`. `Client(...)` construction
  is accepted (session args ignored); `run()`/`idle()` raise
  `NotImplementedError` — RCUB owns the loop.
- `pyrogram.filters`: `command(commands, prefixes, case_sensitive)`,
  `me`, `text`, `caption`, `reply`, `private`, `group`, `channel`,
  `incoming`, `outgoing`, `bot`, `forwarded`, `mentioned`, `media`,
  `photo`, `document`, `video`, `audio`, `voice`, `sticker`,
  `animation`, `service`, `regex`, `user`, `chat`, `create`, `all`,
  `none`, combined with `&` / `|` / `~`.
- `pyrogram.types`: `Message`, `User`, `Chat`, `Photo`, `Document`,
  `Video`, `Audio`, `Voice`, `Sticker`, `Animation`, `VideoNote`,
  `MessageEntity`, `InlineKeyboardButton/Markup`,
  `KeyboardButton`, `ReplyKeyboardMarkup/Remove`, `ForceReply`,
  `WebAppInfo`, `LoginUrl`, `CallbackGame`, `LinkPreviewOptions`,
  `ReplyParameters`, `CallbackQuery`, `InlineQuery`, `ChatMember`,
  `Dialog` (containers; callback/inline routing is not registered
  through `Client.on_callback_query` — that raises honestly).
- `pyrogram.enums`: `ParseMode`, `ChatType`, `MessageEntityType`,
  `MessageMediaType`, `ChatMemberStatus`, `UserStatus`.
- `pyrogram.errors`: `RPCError`, `FloodWait` (`.value` = seconds),
  `SlowmodeWait`, `MessageNotModified`, `MessageIdInvalid`,
  `PeerIdInvalid`, `ChatIdInvalid`, `UserIdInvalid`,
  `ChatWriteForbidden`, `ChannelPrivate`, `UserNotParticipant`,
  `ChatAdminRequired`, `UsernameNotOccupied`, `UsernameInvalid`,
  `UsernameOccupied`, `BotMethodInvalid`, `FileReferenceExpired`,
  `MediaEmpty` — aliases of the sidecar RPC error classes, so
  `except FloodWait` catches what the RPC layer raises.
- Dragon's own top-level `utils` package: `utils.misc`
  (`modules_help`, live `prefix` — bound at module import, so a
  prefix change takes effect on reload), `utils.scripts`
  (`import_library(name, package=None)` with pip install on
  `ImportError`, framework names never pip; `format_exc(e)`),
  `utils.db` (`db.get/set/remove(owner, key, ...)`, `db[owner]`
  bucket, `Database` singleton — persisted in `.rcub_db.json`).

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
  channel, `on_edited_message` the `messageedited` channel, with
  the full filter checked per message.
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

`text`/`caption` (caption when media is present), `command`
(`[name, *args]`, shlex-split), `matches` (regex filter), `chat`
(marked id, `ChatType`), `from_user`, `sender_chat`,
`reply_to_message` (prefetched before the handler runs, so its
text/media are real; id-only placeholder if the fetch fails),
`entities`/`caption_entities`, media slots (`photo`... with
`file_id` handles that round-trip through
`client.download_media(file_id)` inside RCUB only), `media`,
`media_group_id`, `outgoing`, `mentioned`, `views`, `forwards`,
`date`/`edit_date`, `link`. Methods: `edit`/`edit_text`/
`edit_caption`, `reply`/`reply_text` (quote defaults: quoted in
groups/channels, not in private; the returned message edits its
own reply output in place — it has no real message id until Rust
sends it), `reply_photo/document/video/audio/voice/animation/
sticker`, `delete`, `pin`, `unpin`, `react(emoji, big=)`,
`download(file_name=)`, `forward`, `mark_read`. Pyrogram kwargs
`parse_mode` (enum), `disable_web_page_preview`,
`link_preview_options`, `disable_notification`, `protect_content`,
`schedule_date`, `reply_to_message_id`, `reply_parameters`,
`entities`, `reply_markup` are converted; unsupported kwargs
(`has_media_spoiler`, `progress=`, ...) raise `NotImplementedError`
instead of being silently dropped.

`on_callback_query`/`on_inline_query` route through the sidecar
callback/inline registries (filters checked on data/query),
`send_media_group` sends an album, `copy_message` resends
text/media without a forward header. Known gaps: media `file_id` is an RCUB
handle not a Pyrogram file_id, `message.reply()` result id is 0
(collector output), top-level `utils` is Dragon's package (a pip
package named `utils` cannot be imported by other modules while
this compat is registered).
