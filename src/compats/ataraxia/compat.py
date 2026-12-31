# Ataraxia compat (git.break.wtf/xenside/ataraxia, Hikka API):
# ataraxia.loader/utils/security/validators/types/inline + Screen.
# The loader core comes from the shared _register_top_package
# surface; this file adds the ataraxia-only tree on top:
# database/log/pointers/client/dispatcher, inline.{bot,botapi,
# convert,errors,events,form,guest,list,utils,screens,manager},
# utils.* submodules, Screen helpers, version/main identity and
# ataraxia security semantics (sudo/support deprecated no-op,
# ALL/BITMAP upstream values) scoped to the ataraxia modules so
# other frameworks keep the shared surface.
# Guest semantics stay RCUB's, not upstream's: guest_command is
# registered in the guest channel, but dispatch requires
# owner/sudo/admin or an explicit tsec grant guest:<cmd> (see
# examples/guest-bot/README.md) - documented incompatibility,
# not "guest for everyone".

import typing as _typing

_ATARAXIA_VERSION = "Rise"
_ATARAXIA_LATIN_MOCK = [
    "Amor", "Arbor", "Astra", "Aurum", "Bellum", "Caelum",
    "Calor", "Candor", "Carpe", "Celer", "Certo", "Cibus",
    "Vita", "Vox", "Vultus", "Zephyrus", "Bimbalas", "Nywuctuu",
    "Anyone", "Draher", "Hackimo", "Silvyr",
]


# ------------------------------------------------------------------
# Screen helpers (ataraxia.inline.screens module-level surface)
# ------------------------------------------------------------------

def _screen_escape(value):
    return _html.escape(str(value), quote=False)


def _screen_attr(value):
    return _html.escape(str(value), quote=True)


def _screen_plural(count, forms):
    """forms: `one|few|many` (ru) or `one|many` (en), each with {}"""
    variants = str(forms).split("|")
    n = abs(int(count))
    if len(variants) >= 3:
        if n % 100 in range(11, 15):
            index = 2
        elif n % 10 == 1:
            index = 0
        else:
            index = 1 if n % 10 in (2, 3, 4) else 2
    else:
        index = 0 if n == 1 else len(variants) - 1
    return variants[index].format(count)


_SCREEN_BLOCK_RE = re.compile(
    r"(?:(?<!\n)\n+)?(</?(?:details|summary|table|tr|th|td|"
    r"blockquote|tg-button-row|img|h[1-6]|hr|pre|ul|ol|li)\b[^>]*>)\n*",
    re.IGNORECASE)
_SCREEN_PRE_RE = re.compile(r"(<pre\b[^>]*>.*?</pre>)",
                            re.IGNORECASE | re.DOTALL)
_SCREEN_TAG_RE = re.compile(r"<[^>]+>")


def _screen_to_rich(source):
    parts = _SCREEN_PRE_RE.split(
        _SCREEN_BLOCK_RE.sub(r"\1", str(source).strip("\n")))
    return "".join(
        part if index % 2 else part.replace("\n", "<br>")
        for index, part in enumerate(parts))


def _screen_strip_tags(text):
    return _html.unescape(_SCREEN_TAG_RE.sub("", str(text))).strip()


def _screen_to_plain(source, taps=None):
    """Readable Telegram HTML out of a rich screen: (text, keyboard
    rows built from the in-text tap buttons)."""
    text = _SCREEN_BLOCK_RE.sub(r"\n\1\n", str(source))
    text = re.sub(r"<br\s*/?>", "\n", text, flags=re.IGNORECASE)
    text = _html.unescape(_SCREEN_TAG_RE.sub("", text))
    text = re.sub(r"\n{3,}", "\n\n", text).strip()
    rows = []
    for data, btn in (taps or {}).items():
        if not isinstance(btn, dict):
            continue
        rows.append([{
            "text": btn.get("text", ""),
            "callback": btn.get("callback"),
            "args": btn.get("args") or (),
            "kwargs": btn.get("kwargs") or {},
            "data": data,
        }])
    return text, rows


def _screen_fit_keyboard(rows, markup):
    """Puts `rows` above `markup`, dropping what Telegram would
    not accept (100 buttons total)."""
    room = 100 - sum(len(row) for row in markup or [])
    fitted = []
    for row in rows or []:
        row = list(row)[:max(room, 0)]
        room -= len(row)
        if row:
            fitted.append(row)
    return fitted + list(markup or [])


# ------------------------------------------------------------------
# loader extras: Placeholder / stop_placeholder / get_module_hash
# ------------------------------------------------------------------

class _AtaraxiaPlaceholder:
    """ataraxia.loader.Placeholder (upstream: bare marker class)."""


async def _ataraxia_stop_placeholder():
    return True


def _ataraxia_get_module_hash(module):
    mod_hash = getattr(module, "__module_hash__", None)
    if mod_hash:
        return mod_hash
    source = getattr(module, "__source__", None)
    if not source:
        source = getattr(type(module), "__source__", None)
    if source:
        import hashlib
        return hashlib.sha256(
            str(source).encode("utf-8", errors="ignore")).hexdigest()
    return None


# ------------------------------------------------------------------
# database: facade over the persisted sidecar db + asset channel
# ------------------------------------------------------------------

def _ataraxia_database_class():
    """ataraxia.database.Database(client): construction returns the
    sidecar _DB singleton, never a throwaway stub."""
    class AtaraxiaDatabase(Database):
        def __new__(cls, *args, **kwargs):
            return _DB

    AtaraxiaDatabase.__name__ = "Database"
    AtaraxiaDatabase.__qualname__ = "Database"
    return AtaraxiaDatabase


def _attach_db_asset_methods(owner_key):
    """store_asset/fetch_asset/ensure_content_channel/flush/update
    on the shared _DB instance (only where the sidecar does not
    already provide them). Assets live in the content channel
    recorded under <owner_key>.forums, upstream-style; without it
    the honest NoAssetsChannel/NoContentChannel is raised."""
    elys_db_mod = sys.modules.get("elys.database")
    no_assets = getattr(elys_db_mod, "NoAssetsChannel", None) or \
        type("NoAssetsChannel", (Exception,), {})
    no_content = getattr(elys_db_mod, "NoContentChannel", None) or \
        type("NoContentChannel", (Exception,), {})

    def _channel_and_topic():
        channel_id = _DB.get(owner_key + ".forums", "channel_id", None)
        if not channel_id:
            raise no_content(
                "Tried to save asset with non-existing content "
                "channel.")
        try:
            topic_id = _DB.get(
                owner_key + ".forums", "forums_cache", {})[
                    owner_key + "-userbot"]["Assets"]
        except (TypeError, KeyError):
            raise no_assets(
                "Tried to save asset to non-existing asset topic.")
        return channel_id, topic_id

    async def store_asset(message):
        channel_id, topic_id = _channel_and_topic()
        if isinstance(message, Event):
            sent = await _CLIENT.send_message(
                channel_id, message, reply_to=topic_id)
        else:
            sent = await _CLIENT.send_message(
                channel_id, file=message, force_document=True,
                message_thread_id=topic_id)
        return sent.id

    async def fetch_asset(asset_id):
        channel_id, topic_id = _channel_and_topic()
        asset = await _CLIENT.get_messages(
            channel_id, reply_to=topic_id, ids=[asset_id])
        if isinstance(asset, (list, tuple)):
            return asset[0] if asset else None
        return asset

    async def ensure_content_channel():
        channel_id = _DB.get(owner_key + ".forums", "channel_id", None)
        if channel_id:
            try:
                return await _CLIENT.get_entity(channel_id)
            except Exception:
                pass
        peer, _created = await _asset_channel(
            _CLIENT, owner_key + "-userbot", channel=True, forum=True)
        peer_id = getattr(peer, "id", None) or peer
        _DB.set(owner_key + ".forums", "channel_id", peer_id)
        return peer

    async def init():
        return None

    def flush():
        save = getattr(_DB, "save", None)
        return save() if callable(save) else True

    def update(*args, **kwargs):
        items = dict(*args, **kwargs)
        for owner, values in items.items():
            if isinstance(values, dict):
                for key, value in values.items():
                    _DB.set(owner, key, value)
            else:
                _DB.set(owner, values)

    for name, func in (("store_asset", store_asset),
                       ("fetch_asset", fetch_asset),
                       ("ensure_content_channel",
                        ensure_content_channel),
                       ("init", init), ("flush", flush),
                       ("update", update)):
        if not hasattr(_DB, name):
            setattr(_DB, name, func)
    return no_assets, no_content


# ------------------------------------------------------------------
# log: ataraxiaException / TelegramLogsHandler / helpers
# ------------------------------------------------------------------

def _log_override_text(exception):
    if isinstance(exception, (TimeoutError, asyncio.TimeoutError)):
        return ("✈️ <b>You have problems with internet connection "
                "on your server.</b>")
    if isinstance(exception, ModuleNotFoundError):
        text = "".join(traceback.format_exception_only(
            type(exception), exception))
        return "📦 %s" % text.split(":", 1)[-1].strip()
    if type(exception).__name__ == "CoreOverwriteError":
        return "⚠️ %s" % exception
    if "TRANSLATION_TIMEOUT" in str(exception):
        return ("🕓 <b>Telegram translation service timed out. "
                "Please try again later.</b>")
    seconds = getattr(exception, "seconds", None)
    if type(exception).__name__ in ("FloodWaitError", "FloodWait") \
            and seconds is not None:
        return ("✋ <b>Bot is hitting limits and got %s seconds "
                "floodwait</b>" % seconds)
    return None


def _log_exception_class(name):
    class _FrameworkException:
        """Upstream log exception container (not an Exception
        subclass): message + full_stack + sysinfo, built via
        from_exc_info(*sys.exc_info())."""

        def __init__(self, message, full_stack, sysinfo=None):
            self.message = message
            self.full_stack = full_stack
            self.sysinfo = sysinfo
            self.debug_url = None

        @classmethod
        def from_exc_info(cls, exc_type, exc_value, tb, stack=None,
                          comment=None):
            full_traceback = "".join(traceback.format_exception(
                exc_type, exc_value, tb)).replace(
                    "Traceback (most recent call last):\n", "")
            line_regex = re.compile(
                r'  File "(.*?)", line ([0-9]+), in (.+)')

            def format_line(line):
                filename_, lineno_, name_ = \
                    line_regex.search(line).groups()
                return (
                    "👉 <code>%s:%s</code> <b>in</b> <code>%s</code>"
                    % (_screen_escape(filename_), lineno_,
                       _screen_escape(name_)))

            filename = lineno = func_name = None
            for line in reversed(full_traceback.splitlines()):
                match = line_regex.search(line)
                if match:
                    filename, lineno, func_name = match.groups()
                    break
            formatted = "\n".join(
                format_line(line) if line_regex.search(line)
                else "<code>%s</code>" % _screen_escape(line)
                for line in full_traceback.splitlines())
            message = _log_override_text(exc_value) or (
                "<b>🎯 Source:</b> <code>%s:%s</code><b> in</b> "
                "<code>%s</code>\n<b>❓ Error:</b> "
                "<pre><code class=\"language-python\">%s</code></pre>%s"
                % (_screen_escape(filename), lineno,
                   _screen_escape(func_name),
                   _screen_escape("".join(
                       traceback.format_exception_only(
                           exc_type, exc_value)).strip()),
                   ("\n💭 <b>Message:</b> <code>%s</code>"
                    % _screen_escape(comment)) if comment else ""))
            return cls(message=message, full_stack=formatted,
                       sysinfo=(exc_type, exc_value, tb))

    _FrameworkException.__name__ = name
    _FrameworkException.__qualname__ = name
    return _FrameworkException


def _log_getlines(filename, module_globals=None):
    import linecache
    try:
        if filename.startswith("<") and filename.endswith(">"):
            module = filename[1:-1].split(maxsplit=1)[-1]
            mod = sys.modules.get(module)
            loader = getattr(mod, "__loader__", None)
            if loader is not None and hasattr(loader, "get_source"):
                source = loader.get_source(module)
                if source:
                    return [line + "\n"
                            for line in source.splitlines()]
    except Exception:
        pass
    return linecache.getlines(filename, module_globals)


class _TelegramLogsHandler(logging.Handler):
    """Buffering log handler (upstream TelegramLogsHandler shape).
    RCUB has no TG log chat of its own, so records are buffered
    for dumps() and forwarded to target handlers; sender()/
    queue_poller() are honest no-ops."""

    def __init__(self, targets=(), capacity=7000):
        super().__init__(0)
        self.buffer = []
        self.handledbuffer = []
        self._queue = []
        self._mods = {}
        self.tg_buff = []
        self.force_send_all = False
        self.tg_level = 20
        self.ignore_common = False
        self.targets = tuple(targets or ())
        self.capacity = capacity
        self.lvl = logging.NOTSET
        self._task = None

    def emit(self, record):
        if not hasattr(record, "ataraxia_caller"):
            record.ataraxia_caller = None
        if not hasattr(record, "elys_caller"):
            record.elys_caller = None
        self.buffer.append(record)
        overflow = len(self.buffer) + len(self.handledbuffer) \
            - self.capacity
        if overflow > 0:
            del self.handledbuffer[:overflow]
            overflow = len(self.buffer) - self.capacity
            if overflow > 0:
                del self.buffer[:overflow]
        for target in self.targets:
            try:
                if record.levelno >= target.level:
                    target.handle(record)
            except Exception:
                pass

    def dumps(self, lvl=0, client_id=None):
        formatter = self.targets[0].formatter if self.targets \
            and self.targets[0].formatter else logging.Formatter(
                "%(levelname)s %(name)s: %(message)s")
        return [
            formatter.format(record)
            for record in (self.buffer + self.handledbuffer)
            if record.levelno >= lvl
            and (not getattr(record, "ataraxia_caller", None)
                 or client_id == record.ataraxia_caller)
        ]

    def install_tg_log(self, mod):
        self._mods[getattr(mod, "tg_id", None)] = mod

    def get_logid_by_client(self, client_id):
        return self._mods[client_id].logchat

    async def get_logs_topic_id_by_client(self, client_id):
        mod = self._mods[client_id]
        return await _UTILS_ATTRS["get_topic_id"](mod.db, "Logs")

    async def queue_poller(self):
        return None

    async def sender(self):
        self.tg_buff = []
        return None

    def setLevel(self, level):
        self.lvl = level
        super().setLevel(level)


def _log_init(logger_name):
    """Attach a TelegramLogsHandler to the framework logger only;
    upstream init() hijacks the root logger, which would fight
    the sidecar protocol streams."""
    logger = logging.getLogger(logger_name)
    for handler in logger.handlers:
        if isinstance(handler, _TelegramLogsHandler):
            return handler
    handler = _TelegramLogsHandler((), 7000)
    logger.addHandler(handler)
    return handler


# ------------------------------------------------------------------
# inline.botapi objects
# ------------------------------------------------------------------

def _botapi_classes():
    class BotApiObject:
        _fields = ()
        _defaults = {}

        def __init_subclass__(cls, fields="", **kwargs):
            super().__init_subclass__(**kwargs)
            inherited = tuple(
                name for base in reversed(cls.__mro__[1:])
                for name in base.__dict__.get("_fields", ()))
            cls._fields = tuple(dict.fromkeys(
                (*inherited, *fields.split())))

        def __init__(self, **kwargs):
            for name in self._fields:
                setattr(self, name,
                        kwargs.pop(name, self._defaults.get(name)))
            for name, value in kwargs.items():
                setattr(self, name, value)
            self._bot = None

        @property
        def bot(self):
            if self._bot is None:
                raise RuntimeError(
                    "This object is not bound to a bot instance, "
                    "use `.as_(bot)`")
            return self._bot

        def as_(self, bot):
            self._bot = bot
            return self

        def __repr__(self):
            return "%s(%s)" % (type(self).__name__, ", ".join(
                "%s=%r" % (name, getattr(self, name))
                for name in self._fields
                if getattr(self, name, None) is not None))

    class User(BotApiObject, fields=(
            "id is_bot first_name last_name username language_code "
            "is_premium added_to_attachment_menu can_join_groups "
            "can_read_all_group_messages supports_inline_queries")):
        @property
        def full_name(self):
            return " ".join(filter(
                None, (self.first_name, self.last_name)))

        @property
        def url(self):
            return "tg://user?id=%s" % self.id

        def mention_html(self, name=None):
            return '<a href="%s">%s</a>' % (
                self.url, _screen_escape(name or self.full_name))

    class Chat(BotApiObject, fields=(
            "id type title username first_name last_name is_forum")):
        @property
        def full_name(self):
            if self.type == "private":
                return " ".join(filter(
                    None, (self.first_name, self.last_name)))
            return self.title or ""

    class ChatFullInfo(Chat, fields=(
            "description bio invite_link linked_chat_id "
            "has_protected_content accent_color_id "
            "max_reaction_count")):
        pass

    class ChatMember(BotApiObject, fields=(
            "status user until_date is_anonymous custom_title")):
        pass

    def _member(name, status):
        return type(name, (ChatMember,),
                    {"_defaults": {"status": status}})

    class MessageEntity(BotApiObject, fields=(
            "type offset length url user language custom_emoji_id "
            "unix_time date_time_format")):
        def extract_from(self, text):
            encoded = text.encode("utf-16-le")
            return encoded[self.offset * 2:
                           (self.offset + self.length) * 2].decode(
                               "utf-16-le")

    def _simple(name, fields, base=BotApiObject, defaults=None):
        attrs = {}
        if defaults:
            attrs["_defaults"] = defaults
        return type(name, (base,), attrs, fields=fields)

    Document = _simple(
        "Document",
        "file_id file_unique_id thumbnail file_name mime_type "
        "file_size")
    InputMedia = _simple(
        "InputMedia",
        "type media caption parse_mode caption_entities "
        "show_caption_above_media has_spoiler thumbnail")
    InlineQueryResult = _simple(
        "InlineQueryResult",
        "type id reply_markup input_message_content title "
        "description caption parse_mode caption_entities "
        "show_caption_above_media thumbnail_url thumbnail_width "
        "thumbnail_height")

    class Message(BotApiObject, fields=(
            "message_id message_thread_id from_user sender_chat date "
            "chat forward_origin is_topic_message reply_to_message "
            "via_bot edit_date media_group_id author_signature text "
            "entities caption caption_entities link_preview_options "
            "show_caption_above_media has_media_spoiler photo "
            "animation audio document sticker video video_note voice "
            "contact dice poll venue location new_chat_members "
            "left_chat_member reply_markup business_connection_id "
            "guest_query_id guest_bot_caller_user "
            "guest_bot_caller_chat")):
        _tl_entities = None

        @property
        def content_type(self):
            for name in ("text", "animation", "audio", "document",
                         "photo", "sticker", "video", "video_note",
                         "voice", "contact", "dice", "poll", "venue",
                         "location"):
                if getattr(self, name, None):
                    return name
            return "text"

        @property
        def html_text(self):
            return self.text or self.caption or ""

        @property
        def md_text(self):
            return self.text or self.caption or ""

        async def answer(self, text, **kwargs):
            return await self.bot.send_message(
                self.chat.id, text, **kwargs)

        async def reply(self, text, **kwargs):
            kwargs.setdefault("reply_to_message_id", self.message_id)
            return await self.bot.send_message(
                self.chat.id, text, **kwargs)

        async def edit_text(self, text, **kwargs):
            return await self.bot.edit_message_text(
                text, chat_id=self.chat.id,
                message_id=self.message_id, **kwargs)

        async def edit_caption(self, caption=None, **kwargs):
            return await self.bot.edit_message_caption(
                chat_id=self.chat.id, message_id=self.message_id,
                caption=caption, **kwargs)

        async def edit_reply_markup(self, reply_markup=None, **kwargs):
            return await self.bot.edit_message_reply_markup(
                chat_id=self.chat.id, message_id=self.message_id,
                reply_markup=reply_markup, **kwargs)

        async def delete(self, **_):
            return await self.bot.delete_message(
                self.chat.id, self.message_id)

        async def forward(self, chat_id, **kwargs):
            return await self.bot.forward_message(
                chat_id, self.chat.id, self.message_id, **kwargs)

        async def pin(self, disable_notification=None, **_):
            return await self.bot.pin_chat_message(
                self.chat.id, self.message_id,
                disable_notification=disable_notification)

        async def unpin(self, **_):
            return await self.bot.unpin_chat_message(
                self.chat.id, self.message_id)

    class CallbackQuery(BotApiObject, fields=(
            "id from_user message inline_message_id chat_instance "
            "data game_short_name")):
        async def answer(self, text=None, show_alert=None, url=None,
                         cache_time=None, **_):
            return await self.bot.answer_callback_query(
                self.id, text=text, show_alert=show_alert, url=url,
                cache_time=cache_time)

    class InlineQuery(BotApiObject, fields=(
            "id from_user query offset chat_type location")):
        async def answer(self, results, **kwargs):
            return await self.bot.answer_inline_query(
                self.id, results, **kwargs)

    class InlineKeyboardMarkup(BotApiObject,
                               fields="inline_keyboard"):
        def __init__(self, **kwargs):
            super().__init__(**kwargs)
            if self.inline_keyboard is None:
                self.inline_keyboard = []

    class BufferedInputFile:
        def __init__(self, file, filename):
            self.data = file
            self.filename = filename

    class FSInputFile:
        def __init__(self, path, filename=None):
            self.path = path
            self.filename = filename or os.path.basename(path)

    classes = {
        "BotApiObject": BotApiObject, "User": User, "Chat": Chat,
        "ChatFullInfo": ChatFullInfo, "ChatMember": ChatMember,
        "ChatMemberOwner": _member("ChatMemberOwner", "creator"),
        "ChatMemberAdministrator": _member(
            "ChatMemberAdministrator", "administrator"),
        "ChatMemberMember": _member("ChatMemberMember", "member"),
        "ChatMemberRestricted": _member(
            "ChatMemberRestricted", "restricted"),
        "ChatMemberLeft": _member("ChatMemberLeft", "left"),
        "ChatMemberBanned": _member("ChatMemberBanned", "kicked"),
        "MessageEntity": MessageEntity,
        "PhotoSize": _simple(
            "PhotoSize",
            "file_id file_unique_id width height file_size"),
        "Document": Document,
        "Video": _simple("Video",
                         "width height duration cover "
                         "start_timestamp", base=Document),
        "Animation": _simple("Animation", "width height duration",
                             base=Document),
        "Audio": _simple("Audio", "duration performer title",
                         base=Document),
        "Voice": _simple(
            "Voice",
            "file_id file_unique_id duration mime_type file_size"),
        "VideoNote": _simple(
            "VideoNote",
            "file_id file_unique_id length duration thumbnail "
            "file_size"),
        "File": _simple(
            "File", "file_id file_unique_id file_size file_path"),
        "Sticker": _simple(
            "Sticker",
            "file_id file_unique_id type width height is_animated "
            "is_video thumbnail emoji set_name custom_emoji_id "
            "file_size"),
        "Location": _simple(
            "Location",
            "latitude longitude horizontal_accuracy live_period "
            "heading proximity_alert_radius"),
        "Venue": _simple(
            "Venue",
            "location title address foursquare_id foursquare_type "
            "google_place_id google_place_type"),
        "Contact": _simple(
            "Contact",
            "phone_number first_name last_name user_id vcard"),
        "Dice": _simple("Dice", "emoji value"),
        "LinkPreviewOptions": _simple(
            "LinkPreviewOptions",
            "is_disabled url prefer_small_media prefer_large_media "
            "show_above_text"),
        "Message": Message,
        "MessageId": _simple("MessageId", "message_id"),
        "SentGuestMessage": _simple("SentGuestMessage",
                                    "inline_message_id"),
        "SentWebAppMessage": _simple("SentWebAppMessage",
                                     "inline_message_id"),
        "CallbackQuery": CallbackQuery,
        "InlineQuery": InlineQuery,
        "ChosenInlineResult": _simple(
            "ChosenInlineResult",
            "result_id from_user location inline_message_id query"),
        "WebAppInfo": _simple("WebAppInfo", "url"),
        "CopyTextButton": _simple("CopyTextButton", "text"),
        "DisabledButton": _simple("DisabledButton", ""),
        "CallbackGame": _simple("CallbackGame", ""),
        "SwitchInlineQueryChosenChat": _simple(
            "SwitchInlineQueryChosenChat",
            "query allow_user_chats allow_bot_chats "
            "allow_group_chats allow_channel_chats"),
        "InlineKeyboardButton": _simple(
            "InlineKeyboardButton",
            "text url callback_data web_app login_url "
            "switch_inline_query switch_inline_query_current_chat "
            "switch_inline_query_chosen_chat copy_text "
            "callback_game pay style icon_custom_emoji_id disabled"),
        "InlineKeyboardMarkup": InlineKeyboardMarkup,
        "KeyboardButton": _simple(
            "KeyboardButton",
            "text request_contact request_location request_poll "
            "web_app style icon_custom_emoji_id"),
        "ReplyKeyboardMarkup": _simple(
            "ReplyKeyboardMarkup",
            "keyboard is_persistent resize_keyboard "
            "one_time_keyboard input_field_placeholder selective"),
        "BotCommand": _simple("BotCommand", "command description"),
        "BufferedInputFile": BufferedInputFile,
        "FSInputFile": FSInputFile,
        "InputMedia": InputMedia,
        "InputMediaPhoto": _simple(
            "InputMediaPhoto", "", base=InputMedia,
            defaults={"type": "photo"}),
        "InputMediaVideo": _simple(
            "InputMediaVideo",
            "width height duration supports_streaming cover "
            "start_timestamp", base=InputMedia,
            defaults={"type": "video"}),
        "InputMediaAnimation": _simple(
            "InputMediaAnimation", "width height duration",
            base=InputMedia, defaults={"type": "animation"}),
        "InputMediaAudio": _simple(
            "InputMediaAudio", "duration performer title",
            base=InputMedia, defaults={"type": "audio"}),
        "InputMediaDocument": _simple(
            "InputMediaDocument",
            "disable_content_type_detection", base=InputMedia,
            defaults={"type": "document"}),
        "InputMessageContent": _simple("InputMessageContent", ""),
        "InputRichMessage": _simple(
            "InputRichMessage",
            "html markdown is_rtl skip_entity_detection blocks media"),
        "InlineQueryResult": InlineQueryResult,
    }
    classes["InputTextMessageContent"] = _simple(
        "InputTextMessageContent",
        "message_text parse_mode entities link_preview_options "
        "disable_web_page_preview",
        base=classes["InputMessageContent"])
    classes["InputRichMessageContent"] = _simple(
        "InputRichMessageContent", "rich_message",
        base=classes["InputMessageContent"])
    for name, fields, kind in (
            ("InlineQueryResultArticle", "url hide_url", "article"),
            ("InlineQueryResultPhoto",
             "photo_url photo_width photo_height", "photo"),
            ("InlineQueryResultGif",
             "gif_url gif_width gif_height gif_duration "
             "thumbnail_mime_type", "gif"),
            ("InlineQueryResultVideo",
             "video_url mime_type video_width video_height "
             "video_duration", "video"),
            ("InlineQueryResultAudio",
             "audio_url performer audio_duration", "audio"),
            ("InlineQueryResultDocument",
             "document_url mime_type", "document"),
            ("InlineQueryResultLocation",
             "latitude longitude horizontal_accuracy live_period "
             "heading proximity_alert_radius", "location")):
        classes[name] = _simple(name, fields, base=InlineQueryResult,
                                defaults={"type": kind})
    return classes


# ------------------------------------------------------------------
# inline.errors / inline.convert (pure-python parts)
# ------------------------------------------------------------------

def _inline_error_classes():
    class TelegramAPIError(Exception):
        def __init__(self, method=None, message=""):
            super().__init__(message)
            self.method = method
            self.message = message

        def __str__(self):
            return self.message or super().__str__()

    class TelegramRetryAfter(TelegramAPIError):
        def __init__(self, method=None, message="", retry_after=0):
            super().__init__(method, message)
            self.retry_after = retry_after

    classes = {"TelegramAPIError": TelegramAPIError,
               "TelegramRetryAfter": TelegramRetryAfter}
    for name in ("TelegramNetworkError", "TelegramBadRequest",
                 "TelegramNotFound", "TelegramUnauthorizedError",
                 "TelegramForbiddenError", "TelegramServerError"):
        classes[name] = type(name, (TelegramAPIError,), {})
    return classes


def _convert_attrs(botapi):
    """ataraxia.inline.convert: inline-message-id codecs and markup
    conversion that does not need TL objects; TL-shaped helpers
    raise honestly instead of inventing results."""
    import base64 as _b64mod
    import struct as _struct

    def _b64(data):
        return _b64mod.urlsafe_b64encode(data).decode().rstrip("=")

    def _unb64(data):
        return _b64mod.urlsafe_b64decode(
            data + "=" * (-len(data) % 4))

    def encode_inline_message_id(msg_id):
        dc_id = getattr(msg_id, "dc_id", 0)
        message_id = getattr(msg_id, "id", 0)
        access_hash = getattr(msg_id, "access_hash", 0)
        owner_id = getattr(msg_id, "owner_id", None)
        if owner_id is not None:
            raw = _struct.pack("<iiiq", dc_id, message_id, owner_id,
                               access_hash)
        else:
            raw = _struct.pack("<iiq", dc_id, message_id, access_hash)
        return _b64(raw)

    def decode_inline_message_id(value):
        try:
            raw = _unb64(str(value))
        except Exception:
            return None
        if len(raw) == 20:
            dc_id, message_id, owner_id, access_hash = \
                _struct.unpack("<iiiq", raw)
            return types.SimpleNamespace(
                dc_id=dc_id, id=message_id, owner_id=owner_id,
                access_hash=access_hash)
        if len(raw) == 16:
            dc_id, message_id, access_hash = _struct.unpack(
                "<iiq", raw)
            return types.SimpleNamespace(
                dc_id=dc_id, id=message_id, access_hash=access_hash)
        return None

    def markup_from_tl(markup):
        rows = getattr(markup, "rows", None)
        if rows is None:
            return markup
        out = []
        for row in rows:
            buttons = []
            for button in getattr(row, "buttons", row) or []:
                item = {"text": getattr(button, "text", "")}
                url = getattr(button, "url", None)
                data = getattr(button, "data", None)
                if url:
                    item["url"] = url
                elif data is not None:
                    item["data"] = data.decode(
                        "utf-8", "ignore") if isinstance(
                            data, (bytes, bytearray)) else data
                buttons.append(item)
            out.append(buttons)
        return out

    def _honest(name):
        def raiser(*args, **kwargs):
            raise NotImplementedError(
                "ataraxia.inline.convert.%s needs TL objects and "
                "is not implemented in RCUB compat" % name)
        return raiser

    attrs = {
        "encode_inline_message_id": encode_inline_message_id,
        "decode_inline_message_id": decode_inline_message_id,
        "markup_from_tl": markup_from_tl,
        "WEB_LOCATION_FLAG": 1 << 24,
        "FILE_REFERENCE_FLAG": 1 << 25,
        "PERSISTENT_ID_VERSION": 4,
        "PERSISTENT_ID_SUB_VERSION": 54,
        "FILE_THUMBNAIL": 0, "FILE_PHOTO": 2, "FILE_VOICE": 3,
        "FILE_VIDEO": 4, "FILE_DOCUMENT": 5, "FILE_STICKER": 8,
        "FILE_AUDIO": 9, "FILE_ANIMATION": 10,
        "FILE_VIDEO_NOTE": 13, "FILE_DOCUMENT_AS_FILE": 17,
    }
    for name in ("encode_file_id", "encode_file_unique_id",
                 "decode_file_id", "decode_file_location",
                 "user_from_tl", "chat_from_tl", "entities_from_tl",
                 "entities_to_tl", "button_style_to_tl",
                 "inline_button_to_tl", "markup_to_tl",
                 "message_from_tl", "map_error"):
        attrs[name] = _honest(name)
    return attrs


# ------------------------------------------------------------------
# inline.bot facade (self.inline.bot) + answer_guest forwarding
# ------------------------------------------------------------------

def _bot_facade_class(botapi):
    class InlineBot:
        """Bot-API-shaped facade over the sidecar client proxy.
        Methods route through _CLIENT (Rust RPC); ones with no
        transport raise NotImplementedError naming the method."""

        parse_mode = "HTML"

        def __init__(self, inline_proxy):
            self._inline = inline_proxy
            self.username = inline_proxy.bot_username
            self._commands = []

        @property
        def id(self):
            return self._inline.bot_id

        @property
        def token(self):
            return os.environ.get("RCUB_INLINE_BOT_TOKEN", "")

        def __repr__(self):
            return "<InlineBot @%s (%s)>" % (self.username, self.id)

        @classmethod
        def create(cls, manager, client, token, me):
            return cls(_INLINE)

        def _kwargs(self, kwargs):
            kwargs = dict(kwargs)
            if kwargs.get("reply_markup") is not None:
                markup = kwargs.pop("reply_markup")
                rows = getattr(markup, "inline_keyboard", markup)
                kwargs.setdefault("buttons", rows)
            else:
                kwargs.pop("reply_markup", None)
            if kwargs.get("reply_to_message_id") is not None:
                kwargs.setdefault(
                    "reply_to", kwargs.pop("reply_to_message_id"))
            else:
                kwargs.pop("reply_to_message_id", None)
            if kwargs.get("disable_notification") is not None:
                kwargs.setdefault(
                    "silent", kwargs.pop("disable_notification"))
            else:
                kwargs.pop("disable_notification", None)
            if kwargs.get("protect_content") is not None:
                kwargs.setdefault(
                    "noforwards", kwargs.pop("protect_content"))
            else:
                kwargs.pop("protect_content", None)
            for key in ("business_connection_id", "message_thread_id",
                        "reply_parameters", "message_effect_id"):
                kwargs.pop(key, None)
            return kwargs

        async def invoke(self, request,
                         business_connection_id=None):
            return await _CLIENT(request)

        async def send_message(self, chat_id, text="", **kwargs):
            return await _CLIENT.send_message(
                chat_id, text, **self._kwargs(kwargs))

        async def send_rich_message(self, chat_id, html=None,
                                    **kwargs):
            return await _CLIENT.send_rich_message(
                chat_id, html=html, **self._kwargs(kwargs))

        async def edit_rich_message(self, chat_id, message_id=None,
                                    html=None, **kwargs):
            return await _CLIENT.edit_rich_message(
                chat_id, message_id, html=html,
                **self._kwargs(kwargs))

        async def get_rich_message(self, chat_id, message_id=None,
                                   **kwargs):
            return await _CLIENT.get_rich_message(
                chat_id, message_id, **kwargs)

        async def send_media_group(self, chat_id, media, **kwargs):
            files = [getattr(item, "media", item) for item in media]
            return await _CLIENT.send_album(
                chat_id, files, **self._kwargs(kwargs))

        async def get_file(self, file_id, **_):
            raise NotImplementedError(
                "inline.bot.get_file is not implemented in RCUB "
                "compat (no Bot API file transport)")

        async def download_file(self, file_path, destination=None,
                                **kwargs):
            return await _CLIENT.download_media(
                file_path, destination, **kwargs)

        async def download(self, file, destination=None, **kwargs):
            return await _CLIENT.download_media(
                file, destination, **kwargs)

        async def _send_media(self, kind, chat_id, file, **kwargs):
            sender = getattr(_CLIENT, "send_" + kind, None) or \
                _CLIENT.send_file
            caption = kwargs.pop("caption", None)
            if caption is not None:
                kwargs.setdefault("caption", caption)
            return await sender(chat_id, file,
                                **self._kwargs(kwargs))

        async def send_photo(self, chat_id, photo, **kwargs):
            return await self._send_media(
                "photo", chat_id, photo, **kwargs)

        async def send_document(self, chat_id, document, **kwargs):
            return await self._send_media(
                "document", chat_id, document, **kwargs)

        async def send_video(self, chat_id, video, **kwargs):
            return await self._send_media(
                "video", chat_id, video, **kwargs)

        async def send_animation(self, chat_id, animation, **kwargs):
            return await self._send_media(
                "animation", chat_id, animation, **kwargs)

        async def send_audio(self, chat_id, audio, **kwargs):
            return await self._send_media(
                "audio", chat_id, audio, **kwargs)

        async def send_voice(self, chat_id, voice, **kwargs):
            return await self._send_media(
                "voice", chat_id, voice, **kwargs)

        async def send_video_note(self, chat_id, video_note,
                                  **kwargs):
            return await self._send_media(
                "file", chat_id, video_note, **kwargs)

        async def send_sticker(self, chat_id, sticker, **kwargs):
            return await self._send_media(
                "sticker", chat_id, sticker, **kwargs)

        async def edit_message_text(self, text, chat_id=None,
                                    message_id=None,
                                    inline_message_id=None, **kwargs):
            return await _CLIENT.edit_message(
                chat_id, message_id or inline_message_id, text,
                **self._kwargs(kwargs))

        async def edit_message_caption(self, chat_id=None,
                                       message_id=None,
                                       inline_message_id=None,
                                       caption=None, **kwargs):
            return await _CLIENT.edit_message(
                chat_id, message_id or inline_message_id, caption,
                **self._kwargs(kwargs))

        async def edit_message_reply_markup(
                self, chat_id=None, message_id=None,
                inline_message_id=None, reply_markup=None, **kwargs):
            kwargs["reply_markup"] = reply_markup
            return await _CLIENT.edit_message(
                chat_id, message_id or inline_message_id, None,
                **self._kwargs(kwargs))

        async def edit_message_media(self, chat_id=None,
                                     message_id=None,
                                     inline_message_id=None,
                                     media=None, **kwargs):
            file = getattr(media, "media", media)
            return await _CLIENT.edit_message(
                chat_id, message_id or inline_message_id,
                kwargs.pop("caption", None), file=file,
                **self._kwargs(kwargs))

        async def delete_message(self, chat_id, message_id, **_):
            await _CLIENT.delete_messages(chat_id, [message_id])
            return True

        async def delete_messages(self, chat_id, message_ids, **_):
            await _CLIENT.delete_messages(chat_id, list(message_ids))
            return True

        async def forward_message(self, chat_id, from_chat_id,
                                  message_id, **kwargs):
            return await _CLIENT.forward_messages(
                chat_id, [message_id], from_peer=from_chat_id,
                **self._kwargs(kwargs))

        async def copy_message(self, chat_id, from_chat_id,
                               message_id, **kwargs):
            return await _CLIENT.forward_messages(
                chat_id, [message_id], from_peer=from_chat_id,
                drop_author=True, **self._kwargs(kwargs))

        async def send_chat_action(self, chat_id, action, **kwargs):
            async with _CLIENT.action(chat_id, action):
                pass
            return True

        async def pin_chat_message(self, chat_id, message_id,
                                   **kwargs):
            await _CLIENT.pin_message(chat_id, message_id)
            return True

        async def unpin_chat_message(self, chat_id,
                                     message_id=None, **kwargs):
            await _CLIENT.unpin_message(chat_id, message_id)
            return True

        def _honest(self, name):
            raise NotImplementedError(
                "inline.bot.%s is not implemented in RCUB compat "
                "(no Bot API transport for it)" % name)

        async def answer_callback_query(self, callback_query_id,
                                        **kwargs):
            self._honest("answer_callback_query")

        async def answer_inline_query(self, inline_query_id,
                                      results, **kwargs):
            self._honest("answer_inline_query")

        async def answer_guest_query(self, guest_query_id, result,
                                     **kwargs):
            self._honest("answer_guest_query")

        async def answer_web_app_query(self, web_app_query_id,
                                       result, **kwargs):
            self._honest("answer_web_app_query")

        async def set_my_commands(self, commands, **kwargs):
            self._commands = list(commands or [])
            return True

        async def get_my_commands(self, **kwargs):
            return list(self._commands)

        async def delete_my_commands(self, **kwargs):
            self._commands = []
            return True

        async def get_me(self, **_):
            me = await _CLIENT.get_me()
            return botapi["User"](
                id=getattr(me, "id", self.id), is_bot=True,
                first_name=getattr(me, "first_name", None),
                last_name=getattr(me, "last_name", None),
                username=getattr(me, "username", None)
                or self.username)

        async def me(self):
            return await self.get_me()

        async def get_chat(self, chat_id, **_):
            entity = await _CLIENT.get_entity(chat_id)
            return botapi["ChatFullInfo"](
                id=getattr(entity, "id", chat_id),
                type=getattr(entity, "type", None),
                title=getattr(entity, "title", None),
                username=getattr(entity, "username", None),
                first_name=getattr(entity, "first_name", None),
                last_name=getattr(entity, "last_name", None))

        async def get_chat_member(self, chat_id, user_id, **_):
            perms = await _CLIENT.get_permissions(chat_id, user_id)
            status = getattr(perms, "status", None) or "member"
            return botapi["ChatMember"](
                status=status,
                user=botapi["User"](id=user_id))

        async def ban_chat_member(self, chat_id, user_id, **kwargs):
            await _CLIENT.kick_participant(chat_id, user_id)
            return True

        async def unban_chat_member(self, chat_id, user_id,
                                    **kwargs):
            await _CLIENT.edit_permissions(
                chat_id, user_id, view_messages=True)
            return True

        async def restrict_chat_member(self, chat_id, user_id,
                                       permissions=None, **kwargs):
            await _CLIENT.edit_permissions(
                chat_id, user_id, **(permissions or {}))
            return True

        async def leave_chat(self, chat_id, **_):
            await _CLIENT.delete_dialog(chat_id)
            return True

    return InlineBot


def _patch_inline_bot(botapi):
    """Expand _INLINE.bot to the full facade (guarded: if the
    sidecar already ships an expanded bot, leave it alone)."""
    probe = _INLINE.bot if _INLINE.bot_username else None
    if probe is not None and hasattr(probe, "answer_callback_query") \
            and hasattr(probe, "send_photo"):
        return type(probe)
    InlineBot = _bot_facade_class(botapi)
    cache = {}

    def bot_property(self):
        if not self.bot_username:
            return None
        facade = cache.get("bot")
        if facade is None or facade.username != self.bot_username:
            facade = InlineBot(self)
            cache["bot"] = facade
        return facade

    type(_INLINE).bot = property(bot_property)
    return InlineBot


def _patch_answer_guest():
    """answer_guest(message, text, reply_markup, photo=/gif=/video=/
    title=/description=/ttl=/on_unload=/force_me=/always_allow=/
    disable_security=/show_caption_above_media=/
    disable_web_page_preview=): forward every kwarg to form()
    instead of dropping media/security/ttl."""
    if getattr(_INLINE, "_rcub_answer_guest_patched", False):
        return

    async def answer_guest(message, text=None, reply_markup=None,
                           **kwargs):
        if [kwargs.get(k) for k in ("photo", "gif", "video")].count(
                None) < 2:
            return False
        if text is None and not any(
                kwargs.get(k) for k in ("photo", "gif", "video")):
            return False
        if kwargs.get("disable_security") is None:
            kwargs["disable_security"] = not (
                kwargs.get("force_me") or kwargs.get("always_allow"))
        if kwargs.pop("disable_web_page_preview", True):
            kwargs.setdefault("link_preview", False)
        kwargs.pop("title", None)
        kwargs.pop("description", None)
        kwargs.pop("show_caption_above_media", None)
        return await _INLINE.form(
            text or "", message=message,
            reply_markup=reply_markup, **kwargs)

    _INLINE.answer_guest = answer_guest
    _INLINE._rcub_answer_guest_patched = True


# ------------------------------------------------------------------
# client / dispatcher facades
# ------------------------------------------------------------------

def _client_classes():
    class Record(_typing.NamedTuple):
        value: _typing.Any
        ts: float
        expires: float

        def stale(self, now):
            return max(self.expires, self.ts + 3600) < now

    class CustomTelegramClient(type(_CLIENT)):
        """Construction returns the sidecar client singleton."""
        def __new__(cls, *args, **kwargs):
            return _CLIENT

    return Record, CustomTelegramClient


def _dispatcher_class():
    class CommandDispatcher:
        """Facade over the sidecar dispatcher state: security is
        the shared SecurityChecker (same object the client
        exposes), dispatch/handle_* delegate to allmodules."""

        def __init__(self, modules=None, client=None, db=None):
            self._modules = modules or _ALLMODULES
            self._client = client or _CLIENT
            self.client = self._client
            self._db = db or _DB
            dispatcher = getattr(self._client, "dispatcher", None)
            security = getattr(dispatcher, "security", None)
            self.security = security or SecurityChecker(
                self._client, self._db)
            self.check_security = self.security.check
            self.raw_handlers = []
            self._ratelimit_storage_user = {}
            self._ratelimit_storage_chat = {}

        async def handle_command(self, message, *args, **kwargs):
            dispatch = getattr(self._modules, "dispatch", None)
            if dispatch is None:
                raise NotImplementedError(
                    "dispatcher.handle_command is not implemented "
                    "in RCUB compat")
            return dispatch(message)

        async def handle_incoming(self, message, *args, **kwargs):
            return await self.handle_command(message, *args, **kwargs)

        async def handle_raw(self, event, *args, **kwargs):
            raise NotImplementedError(
                "dispatcher.handle_raw is not implemented in RCUB "
                "compat (raw updates go through @loader.raw_handler)")

    return CommandDispatcher


def _ataraxia_inline_manager_class():
    """ataraxia.inline.manager.InlineManager: construction returns
    the sidecar _InlineProxy singleton."""
    class InlineManager:
        def __new__(cls, *args, **kwargs):
            return _INLINE

    return InlineManager


def _deprecated_decorator(name):
    def decorator(func):
        logging.getLogger("ataraxia.security").debug(
            "Using deprecated decorator `%s`, which will have no "
            "effect", name)
        return func

    return decorator


def _duration(seconds):
    seconds = int(seconds or 0)
    days, seconds = divmod(seconds, 86400)
    hours, seconds = divmod(seconds, 3600)
    minutes, seconds = divmod(seconds, 60)
    parts = []
    if days:
        parts.append("%dd" % days)
    if hours:
        parts.append("%dh" % hours)
    if minutes:
        parts.append("%dm" % minutes)
    if seconds or not parts:
        parts.append("%ds" % seconds)
    return " ".join(parts)


def _network_attrs():
    """ataraxia.utils.network fetch_bytes/fetch_text over urllib
    with a size cap (upstream ResponseTooLargeError)."""
    class ResponseTooLargeError(Exception):
        pass

    def _fetch(url, limit, timeout, headers):
        import urllib.request
        request = urllib.request.Request(
            str(url), headers=headers or {"User-Agent": "RCUB"})
        with urllib.request.urlopen(request,
                                    timeout=timeout) as response:
            data = response.read(limit + 1)
        if len(data) > limit:
            raise ResponseTooLargeError(
                "response from %s exceeds %d bytes" % (url, limit))
        return data

    async def fetch_bytes(url, limit=10 * 1024 * 1024, timeout=30,
                          headers=None, **kwargs):
        return await asyncio.to_thread(
            _fetch, url, limit, timeout, headers)

    async def fetch_text(url, limit=10 * 1024 * 1024, timeout=30,
                         headers=None, encoding="utf-8", **kwargs):
        data = await fetch_bytes(url, limit, timeout, headers)
        return data.decode(encoding, "replace")

    return {"fetch_bytes": fetch_bytes, "fetch_text": fetch_text,
            "ResponseTooLargeError": ResponseTooLargeError}


def _entity_extra_attrs():
    async def bot_is_admin(client, chat_id, **kwargs):
        try:
            perms = await _CLIENT.get_permissions(
                chat_id, _INLINE.bot_id)
        except Exception:
            return False
        return bool(getattr(perms, "is_admin", None)
                    or getattr(perms, "admin", None)
                    or getattr(perms, "status", "") in (
                        "administrator", "creator"))

    async def wait_for_content_channel(db=None, timeout=30,
                                       **kwargs):
        deadline = time.time() + timeout
        while time.time() < deadline:
            channel_id = _DB.get(
                "ataraxia.forums", "channel_id", None) or _DB.get(
                    "elys.forums", "channel_id", None)
            if channel_id:
                return channel_id
            await asyncio.sleep(0.5)
        return None

    async def set_avatar(client, photo, **kwargs):
        raise NotImplementedError(
            "utils.set_avatar is not implemented in RCUB compat "
            "(no profile-photo RPC)")

    return {"bot_is_admin": bot_is_admin,
            "wait_for_content_channel": wait_for_content_channel,
            "set_avatar": set_avatar}


def _platform_extra_attrs():
    def env_flag(name, default=False):
        value = os.environ.get(str(name))
        if value is None:
            return default
        return value.strip().lower() in ("1", "true", "yes", "on")

    return {"env_flag": env_flag,
            "can_add_account": lambda *a, **k: False,
            "IS_DOCKER": os.path.exists("/.dockerenv")}


def _git_extra_attrs():
    async def is_up_to_date(*args, **kwargs):
        return True

    return {"get_branch": lambda: "main",
            "forget_up_to_date": lambda: None,
            "is_up_to_date_async": is_up_to_date}



def register_ataraxia_compat(shared):
    _register_top_package("ataraxia", shared)
    loader_mod = shared["ataraxia.loader"]
    inline_mod = shared["ataraxia.inline"]
    types_mod = shared["ataraxia.types"]
    utils_mod = shared["ataraxia.utils"]
    security_mod = shared["ataraxia.security"]
    package = sys.modules["ataraxia"]

    # --- security semantics: sudo/support are deprecated no-ops
    # upstream, ALL excludes EVERYONE, BITMAP has no SUDO/SUPPORT.
    # Scoped to ataraxia.security / ataraxia.loader only. ---
    sudo_noop = _deprecated_decorator("sudo")
    support_noop = _deprecated_decorator("support")
    security_mod.sudo = sudo_noop
    security_mod.support = support_noop
    loader_mod.sudo = sudo_noop
    loader_mod.support = support_noop
    security_mod.ALL = (1 << 13) - 1
    security_mod.BITMAP = {
        name: value for name, value in BITMAP.items()
        if name not in ("SUDO", "SUPPORT")}
    security_mod.SecurityManager = SecurityChecker

    # --- database / pointers ---
    no_assets, no_content = _attach_db_asset_methods("ataraxia")
    elys_pointers = sys.modules.get("elys.pointers")
    middleware_dict = getattr(
        elys_pointers, "BaseSerializingMiddlewareDict", PointerDict)
    middleware_list = getattr(
        elys_pointers, "BaseSerializingMiddlewareList", PointerList)
    namedtuple_dict = getattr(
        elys_pointers, "NamedTupleMiddlewareDict", middleware_dict)
    namedtuple_list = getattr(
        elys_pointers, "NamedTupleMiddlewareList", middleware_list)
    database_cls = _ataraxia_database_class()
    database_mod = _make_module(
        "ataraxia.database", Database=database_cls,
        PointerDict=PointerDict, PointerList=PointerList,
        BaseSerializingMiddlewareDict=middleware_dict,
        BaseSerializingMiddlewareList=middleware_list,
        NamedTupleMiddlewareDict=namedtuple_dict,
        NamedTupleMiddlewareList=namedtuple_list,
        NoAssetsChannel=no_assets, NoContentChannel=no_content,
        flush_all=lambda: _DB.flush() if hasattr(_DB, "flush")
        else True,
        db=_DB)
    pointers_mod = _make_module(
        "ataraxia.pointers", PointerDict=PointerDict,
        PointerList=PointerList,
        BaseSerializingMiddlewareDict=middleware_dict,
        BaseSerializingMiddlewareList=middleware_list,
        NamedTupleMiddlewareDict=namedtuple_dict,
        NamedTupleMiddlewareList=namedtuple_list)
    loader_mod.Database = database_cls
    loader_mod.Placeholder = _AtaraxiaPlaceholder
    loader_mod.stop_placeholder = _ataraxia_stop_placeholder
    loader_mod.get_module_hash = _ataraxia_get_module_hash

    # --- log ---
    ataraxia_exception = _log_exception_class("ataraxiaException")
    log_mod = _make_module(
        "ataraxia.log", ataraxiaException=ataraxia_exception,
        TelegramLogsHandler=_TelegramLogsHandler,
        getlines=_log_getlines, override_text=_log_override_text,
        init=lambda: _log_init("ataraxia"),
        logger=logging.getLogger("ataraxia.log"))

    # --- client / dispatcher ---
    record_cls, client_cls = _client_classes()
    client_mod = _make_module(
        "ataraxia.client", CustomTelegramClient=client_cls,
        Record=record_cls, CACHE_MAX_AGE=3600,
        CACHE_PURGE_INTERVAL=300, client=_CLIENT)
    dispatcher_cls = _dispatcher_class()
    dispatcher_mod = _make_module(
        "ataraxia.dispatcher", CommandDispatcher=dispatcher_cls)

    # --- types: ataraxiaReplyMarkup / get_guest_handlers ---
    reply_markup = _typing.Union[
        _typing.List[_typing.List[dict]], _typing.List[dict], dict]
    types_mod.ataraxiaReplyMarkup = reply_markup
    types_mod.get_guest_handlers = loader_mod.get_guest_handlers
    types_mod.PointerDict = PointerDict
    types_mod.PointerList = PointerList

    # --- inline tree ---
    botapi = _botapi_classes()
    InlineBot = _patch_inline_bot(botapi)
    _patch_answer_guest()
    inline_types = sys.modules["ataraxia.inline.types"]
    inline_types.ataraxiaReplyMarkup = reply_markup
    inline_types.Screen = Screen
    bot_mod = _make_module(
        "ataraxia.inline.bot", InlineBot=InlineBot,
        DEFAULT=object())
    botapi_mod = _make_module("ataraxia.inline.botapi", **botapi)
    convert_mod = _make_module(
        "ataraxia.inline.convert", **_convert_attrs(botapi))
    errors_mod = _make_module(
        "ataraxia.inline.errors", **_inline_error_classes())

    class _Events(InlineUnit):
        pass

    class _Form(InlineUnit):
        form = staticmethod(_INLINE.form)

    class _Guest(InlineUnit):
        answer_guest = staticmethod(_INLINE.answer_guest)

    class _List(InlineUnit):
        list = staticmethod(_INLINE.list)

    class _InlineUtils(InlineUnit):
        generate_markup = staticmethod(_INLINE.generate_markup)
        sanitise_text = staticmethod(_INLINE.sanitise_text)
        sanitize_text = staticmethod(_INLINE.sanitise_text)
        build_pagination = staticmethod(_INLINE.build_pagination)
        check_inline_security = staticmethod(
            _INLINE.check_inline_security)

    class _Screens(InlineUnit):
        screen = staticmethod(_INLINE.screen)
        show = staticmethod(_INLINE.show)

    events_mod = _make_module(
        "ataraxia.inline.events", Events=_Events,
        InlineCall=InlineCall, BotInlineCall=BotInlineCall,
        InlineQuery=InlineQuery, InlineUnit=InlineUnit)
    form_mod = _make_module(
        "ataraxia.inline.form", Form=_Form,
        Placeholder=_AtaraxiaPlaceholder,
        InlineMessage=InlineMessage, InlineUnit=InlineUnit,
        ataraxiaReplyMarkup=reply_markup)
    guest_mod = _make_module(
        "ataraxia.inline.guest", Guest=_Guest,
        InlineMessage=InlineMessage, InlineUnit=InlineUnit,
        ataraxiaReplyMarkup=reply_markup)
    list_mod = _make_module(
        "ataraxia.inline.list", List=_List, MAX_PAGES=50,
        InlineMessage=InlineMessage, InlineUnit=InlineUnit,
        ataraxiaReplyMarkup=reply_markup)
    inline_utils_mod = _make_module(
        "ataraxia.inline.utils", Utils=_InlineUtils,
        generate_markup=_INLINE.generate_markup,
        sanitise_text=_INLINE.sanitise_text,
        build_pagination=_INLINE.build_pagination,
        check_inline_security=_INLINE.check_inline_security,
        InlineCall=InlineCall, InlineUnit=InlineUnit,
        ataraxiaReplyMarkup=reply_markup,
        VALID_BUTTON_STYLES={"danger", "primary", "success", "link"},
        MEDIA_KEYS=("photo", "gif", "video", "file", "location",
                    "audio"))
    screens_mod = _make_module(
        "ataraxia.inline.screens", Screen=Screen, Screens=_Screens,
        InlineCall=InlineCall, InlineMessage=InlineMessage,
        escape=_screen_escape, attr=_screen_attr,
        plural=_screen_plural, to_rich=_screen_to_rich,
        strip_tags=_screen_strip_tags, to_plain=_screen_to_plain,
        fit_keyboard=_screen_fit_keyboard,
        COPY_LIMIT=256, ROW_LIMIT=8, KEYBOARD_LIMIT=100,
        STYLES={"primary", "success", "danger", "link"})
    InlineManager = _ataraxia_inline_manager_class()
    manager_mod = _make_module(
        "ataraxia.inline.manager", InlineManager=InlineManager,
        Screen=Screen, InlineCall=InlineCall,
        InlineMessage=InlineMessage)
    core_mod = _make_module(
        "ataraxia.inline.core", InlineManager=InlineManager,
        InlineBot=InlineBot, Form=_Form, Guest=_Guest, List=_List,
        Events=_Events, Utils=_InlineUtils, Screens=_Screens)
    inline_mod.Screen = Screen
    types_mod.Screen = Screen
    loader_mod.Screen = Screen
    inline_mod.InlineManager = InlineManager
    loader_mod.InlineManager = InlineManager
    inline_mod.ataraxiaReplyMarkup = reply_markup
    for name, mod in (("bot", bot_mod), ("botapi", botapi_mod),
                      ("convert", convert_mod),
                      ("errors", errors_mod), ("events", events_mod),
                      ("form", form_mod), ("guest", guest_mod),
                      ("list", list_mod), ("utils", inline_utils_mod),
                      ("screens", screens_mod),
                      ("types", inline_types),
                      ("manager", manager_mod), ("core", core_mod)):
        setattr(inline_mod, name, mod)

    # --- utils submodules (ataraxia/utils/*.py public names) ---
    utils_sub_names = {
        "args": ("iter_attrs", "validate_html", "get_kwargs",
                 "get_args", "get_args_raw", "get_args_html",
                 "get_args_split_by", "get_args_int", "get_args_bool"),
        "ataraxia": ("get_version_raw", "get_base_dir", "get_dir"),
        "entity": ("get_lang_flag", "get_entity_url", "remove_emoji",
                   "remove_html", "check_url", "get_link",
                   "asset_channel", "asset_forum_topic",
                   "get_topic_id", "get_target", "get_user",
                   "get_chat_id", "get_entity_id", "escape_html",
                   "escape_non_html", "escape_quotes",
                   "relocate_entities", "find_caller", "dnd",
                   "ascii_face"),
        "git": ("get_git_info", "get_git_hash", "get_commit_url",
                "get_git_status", "get_last_commit_message",
                "get_commit_count", "is_up_to_date"),
        "messages": ("get_topic", "mime_type", "get_message_link",
                     "smart_split", "array_sum", "answer",
                     "answer_file", "censor", "is_serializable",
                     "extract_urls", "has_media"),
        "network": (),
        "other": ("rand", "invite_inline_bot", "run_sync",
                  "run_async", "merge", "chunks", "atexit",
                  "format_file_size", "is_url", "get_iso_time",
                  "safe_getattr"),
        "output": ("escape",),
        "placeholders": ("register_placeholder", "get_placeholder",
                         "get_placeholders",
                         "unregister_placeholders",
                         "config_placeholders", "help_placeholders",
                         "debug_placeholders"),
        "platform": ("get_named_platform", "get_platform_emoji",
                     "uptime", "formatted_uptime", "get_ram_usage",
                     "get_cpu_usage"),
    }
    utils_sub = {}
    for sub, names in utils_sub_names.items():
        attrs = {n: _UTILS_ATTRS[n] for n in names
                 if n in _UTILS_ATTRS}
        if sub == "ataraxia":
            attrs["version"] = _ATARAXIA_VERSION
            attrs["get_version_raw"] = lambda: _ATARAXIA_VERSION
        if sub == "output":
            attrs["escape"] = _screen_escape
        if sub == "network":
            attrs = _network_attrs()
        if sub == "entity":
            attrs.update(_entity_extra_attrs())
        if sub == "other":
            attrs["duration"] = _duration
        if sub == "platform":
            attrs.update(_platform_extra_attrs())
        if sub == "git":
            attrs.update(_git_extra_attrs())
        mod = _make_module("ataraxia.utils." + sub, **attrs)
        utils_sub[sub] = mod
        setattr(utils_mod, sub, mod)
    # Flat utils surface gains the ataraxia-only names too.
    for extra in (_network_attrs(), _entity_extra_attrs(),
                  _platform_extra_attrs(), _git_extra_attrs()):
        for key, value in extra.items():
            if not hasattr(utils_mod, key):
                setattr(utils_mod, key, value)
    if not hasattr(utils_mod, "duration"):
        utils_mod.duration = _duration
    # Ataraxia identity on the flat surface: is_up_to_date is
    # async upstream (elys keeps the sync shared one on its own
    # utils module), get_version_raw returns "Rise".
    utils_mod.is_up_to_date = _git_extra_attrs()["is_up_to_date_async"]
    utils_mod.get_version_raw = lambda: _ATARAXIA_VERSION
    utils_mod.version = utils_mod.get_version_raw
    utils_sub["git"].is_up_to_date = utils_mod.is_up_to_date

    _make_module("ataraxia.libraries", package=True, stub=True)

    # --- version / main identity ---
    version_mod = sys.modules["ataraxia.version"]
    version_mod.__version__ = _ATARAXIA_VERSION
    version_mod.version = _ATARAXIA_VERSION
    version_mod.branch = "main"
    version_mod.commit = "unknown"
    version_mod.commit_full = ""
    version_mod.get_branch = lambda: "main"
    main_mod = sys.modules["ataraxia.main"]
    base_dir = os.path.dirname(os.path.abspath(_DB_PATH))
    main_mod.BASE_DIR = base_dir
    main_mod.BASE_PATH = pathlib.Path(base_dir)
    main_mod.CONFIG_PATH = pathlib.Path(base_dir) / "config.json"
    main_mod.LATIN_MOCK = list(_ATARAXIA_LATIN_MOCK)
    main_mod.__version__ = _ATARAXIA_VERSION
    main_mod.ataraxia = types.SimpleNamespace(
        ready=getattr(getattr(main_mod, "elys", None), "ready", None))
    package.Screen = Screen
    package.__version__ = _ATARAXIA_VERSION
    for name, mod in (("database", database_mod),
                      ("log", log_mod), ("pointers", pointers_mod),
                      ("client", client_mod),
                      ("dispatcher", dispatcher_mod)):
        setattr(package, name, mod)

    # --- relative-import mirrors: user modules load as
    # rcub_modules.loaded.<stem>, so `from ..inline.screens import
    # Screen` lands on rcub_modules.inline.screens. Mirror the
    # ataraxia-only submodules there as the SAME objects. Names
    # elys already mirrors (database/log/pointers/dispatcher,
    # inline.list/utils/events/form) stay elys-owned in the shared
    # relative namespace; absolute ataraxia.* imports always get
    # the ataraxia objects above. ---
    # inline.core/manager are shared relative names: keep the
    # elys-only attrs (BotPM/TokenObtainment/bot-update registry)
    # on the ataraxia modules that take over the mirror.
    for shared_name, mod in (
            ("rcub_modules.inline.core", core_mod),
            ("rcub_modules.inline.manager", manager_mod)):
        previous = sys.modules.get(shared_name)
        if previous is not None and previous is not mod:
            for key, value in vars(previous).items():
                if not key.startswith("__") and not hasattr(mod, key):
                    setattr(mod, key, value)
    mirrors = {
        "rcub_modules.client": client_mod,
        "rcub_modules.inline.screens": screens_mod,
        "rcub_modules.inline.manager": manager_mod,
        "rcub_modules.inline.bot": bot_mod,
        "rcub_modules.inline.botapi": botapi_mod,
        "rcub_modules.inline.convert": convert_mod,
        "rcub_modules.inline.errors": errors_mod,
        "rcub_modules.inline.guest": guest_mod,
        "rcub_modules.inline.core": core_mod,
    }
    for name, mod in mirrors.items():
        sys.modules[name] = mod
        parent_name, _, child = name.rpartition(".")
        parent = sys.modules.get(parent_name)
        if parent is not None:
            setattr(parent, child, mod)
    rcub_inline_types = sys.modules.get("rcub_modules.inline.types")
    if rcub_inline_types is not None:
        rcub_inline_types.Screen = Screen
        rcub_inline_types.ataraxiaReplyMarkup = reply_markup
    rcub_inline = sys.modules.get("rcub_modules.inline")
    if rcub_inline is not None:
        rcub_inline.Screen = Screen
    # Relative ..log/..database stay elys-owned mirrors; add the
    # ataraxia-only names there so `from ..log import
    # ataraxiaException` resolves in the shared namespace too.
    rcub_log = sys.modules.get("rcub_modules.log")
    if rcub_log is not None and not hasattr(
            rcub_log, "ataraxiaException"):
        rcub_log.ataraxiaException = ataraxia_exception
    rcub_database = sys.modules.get("rcub_modules.database")
    if rcub_database is not None and not hasattr(
            rcub_database, "flush_all"):
        rcub_database.flush_all = database_mod.flush_all
    rcub_types = sys.modules.get("rcub_modules.types")
    if rcub_types is not None and not hasattr(
            rcub_types, "ataraxiaReplyMarkup"):
        rcub_types.ataraxiaReplyMarkup = reply_markup

    shared["ataraxia.database"] = database_mod
    shared["ataraxia.log"] = log_mod
    shared["ataraxia.pointers"] = pointers_mod
    shared["ataraxia.client"] = client_mod
    shared["ataraxia.dispatcher"] = dispatcher_mod
    shared["ataraxia.inline.screens"] = screens_mod
    shared["ataraxia.inline.manager"] = manager_mod
    shared["ataraxia.inline.bot"] = bot_mod
    shared["ataraxia.inline.botapi"] = botapi_mod
