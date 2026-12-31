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



# ------------------------------------------------------------------
# completeness pass: upstream names/semantics the shared surface
# and the tree above do not provide yet. Real implementations
# where RCUB has the transport; honest errors where it does not
# (BotFather token obtainment, process restart, widget queries).
# ------------------------------------------------------------------

def _honest_async(name, why):
    async def raiser(*args, **kwargs):
        raise NotImplementedError(
            "ataraxia.%s is not implemented in RCUB compat (%s)"
            % (name, why))
    return raiser


def _honest_sync(name, why):
    def raiser(*args, **kwargs):
        raise NotImplementedError(
            "ataraxia.%s is not implemented in RCUB compat (%s)"
            % (name, why))
    return raiser


def _tl_type(name):
    for mod_name in ("ataraxiatl.tl.types", "ataraxiatl.tl",
                     "ataraxiatl.types", "ataraxiatl"):
        mod = sys.modules.get(mod_name)
        if mod is not None and hasattr(mod, name):
            return getattr(mod, name)
    return None


def _output_classes():
    """ataraxia.utils.output Block/Output + deliver (executor and
    user modules render command output through these)."""
    import dataclasses as _dc
    import io as _io

    TEXT_LIMIT = 4096
    CAPTION_LIMIT = 1024
    PAGE_ROOM = 3900
    RICH_ROOM = 32000
    MIN_PAGE = 1000
    HEAD_LIMIT = 1500
    FILENAME = "command_result.txt"

    def length(text):
        return len(_screen_strip_tags(text))

    def fits(text, limit=TEXT_LIMIT):
        return length(text) < limit

    def utf16(text):
        return len(str(text).encode("utf-16-le")) // 2

    def rich_cost(text):
        return utf16(_screen_escape(text))

    def _cut(line, size, cost):
        start = 0
        while start < len(line):
            end = min(len(line), start + size)
            while (weight := cost(line[start:end])) > size \
                    and end - start > 1:
                end = start + max(1, (end - start) * size // weight)
            yield line[start:end], weight
            start = end

    @_dc.dataclass
    class Block:
        title: str
        text: str
        lang: str = ""
        emoji: tuple = (None, "")

    @_dc.dataclass
    class Output:
        plain: str
        head: list = _dc.field(default_factory=list)
        body: list = _dc.field(default_factory=list)
        footer: list = _dc.field(default_factory=list)

        def pages(self, size, cost=len):
            pages, page, room = [], [], size
            for block in self.body:
                buf, used = "", 0
                for line in block.text.splitlines(keepends=True):
                    for part, weight in _cut(line, size, cost):
                        if used + weight > room:
                            if buf:
                                page.append((block, buf.rstrip("\n")))
                            pages.append(page)
                            page, room, buf, used = [], size, "", 0
                        buf += part
                        used += weight
                if buf or not block.text:
                    page.append((block, buf.rstrip("\n")))
                    room -= used
            if page or not pages:
                pages.append(page)
            return pages

        def file_text(self, head=False):
            blocks = (self.head if head else []) + self.body
            if len(blocks) == 1:
                return blocks[0].text
            return "\n\n".join(
                "── %s ──\n%s" % (b.title, b.text) for b in blocks)

        @staticmethod
        def emoji(emoji, premium):
            emoji_id, char = emoji
            if premium and emoji_id:
                return ('<tg-emoji emoji-id="%s">%s</tg-emoji>'
                        % (emoji_id, char))
            return char

        def block(self, block, text, premium):
            title = " ".join(filter(None, [
                self.emoji(block.emoji, premium),
                "<b>%s</b>" % _screen_escape(block.title)]))
            cls = (' class="language-%s"' % _screen_escape(block.lang)
                   if block.lang else "")
            return "%s\n<pre><code%s>%s</code></pre>" % (
                title, cls, _screen_escape(text))

        def render(self, segments=None, *, premium=False,
                   head_limit=None, extra=""):
            parts = []
            for block in self.head:
                text = block.text
                if head_limit and len(text) > head_limit:
                    text = text[:head_limit] + "…"
                parts.append(self.block(block, text, premium))
            for block, text in (segments if segments is not None
                                else [(b, b.text) for b in self.body]):
                parts.append(self.block(block, text, premium))
            footer = "\n".join(
                "%s <b>%s:</b> <code>%s</code>" % (
                    self.emoji(emoji, premium),
                    _screen_escape(label), _screen_escape(value))
                for emoji, label, value in self.footer)
            if footer:
                parts.append(footer)
            if extra:
                parts.append(extra)
            return "\n".join(parts)

        def caption(self, premium):
            text = Output(self.plain, self.head, [],
                          self.footer).render(premium=premium)
            return text if fits(text, CAPTION_LIMIT) else None

    def is_premium(message):
        me = getattr(getattr(message, "client", None),
                     "ataraxia_me", None)
        if me is None:
            me = getattr(_CLIENT, "ataraxia_me", None)
        return bool(getattr(me, "premium", False))

    def pages(out, premium):
        fixed = length(out.render(
            [(b, "") for b in out.body[:1]], head_limit=HEAD_LIMIT))
        return [out.render(segments, premium=premium,
                           head_limit=HEAD_LIMIT)
                for segments in out.pages(
                    max(MIN_PAGE, PAGE_ROOM - fixed))]

    def rich_pages(out, premium):
        def page(segments):
            return _screen_to_rich(out.render(
                segments, premium=premium, head_limit=HEAD_LIMIT))
        fixed = utf16(page([(b, "") for b in out.body]))
        return [page(segments) for segments in out.pages(
            max(MIN_PAGE, RICH_ROOM - fixed), rich_cost)]

    async def send_file(message, out):
        caption = out.caption(is_premium(message))
        data = out.file_text(head=caption is None).encode("utf-8")
        buf = _io.BytesIO(data)
        buf.name = FILENAME
        sender = getattr(_CLIENT, "send_file", None)
        if sender is None:
            raise NotImplementedError(
                "ataraxia.utils.output.send_file: no file transport "
                "in RCUB compat")
        result = await sender(
            getattr(message, "peer_id", None)
            or getattr(message, "chat_id", None),
            buf, caption=caption,
            reply_to=getattr(message, "id", None)
            if not getattr(message, "out", True) else None)
        if getattr(message, "out", False):
            try:
                await message.delete()
            except Exception:
                pass
        return result

    async def _paged(inline, message, texts, **kwargs):
        if len(texts) > 50:
            return False
        try:
            return await inline.list(
                message, texts, quiet=True, **kwargs)
        except Exception:
            logging.getLogger("ataraxia.utils.output").exception(
                "Can't send output pages")
            return False

    async def deliver(message, out, inline):
        if getattr(message, "ataraxia_grepped", False) \
                or fits(out.plain):
            return await _UTILS_ATTRS["answer"](message, out.plain)
        if getattr(inline, "init_complete", False):
            premium = is_premium(message)
            form = await _paged(
                inline, message, rich_pages(out, premium),
                rich_html=True) or await _paged(
                    inline, message, pages(out, premium))
            if form:
                return form
        return await send_file(message, out)

    return {
        "Block": Block, "Output": Output, "deliver": deliver,
        "send_file": send_file, "pages": pages,
        "rich_pages": rich_pages, "fits": fits, "length": length,
        "utf16": utf16, "rich_cost": rich_cost,
        "is_premium": is_premium, "escape": _screen_escape,
        "to_rich": _screen_to_rich,
        "TEXT_LIMIT": TEXT_LIMIT, "CAPTION_LIMIT": CAPTION_LIMIT,
        "PAGE_ROOM": PAGE_ROOM, "RICH_ROOM": RICH_ROOM,
        "MIN_PAGE": MIN_PAGE, "HEAD_LIMIT": HEAD_LIMIT,
        "FILENAME": FILENAME,
    }


def _pages_class():
    """ataraxia.inline.list.Pages (upstream verbatim semantics)."""
    import contextlib as _ctx

    class Pages:
        def __init__(self, pages, *, markdown=False,
                     rich_html=False, buttons=None):
            self.pages, self.buttons = pages, buttons or []
            self.key = ("markdown" if markdown else
                        "rich_html" if rich_html else "text")

        def content(self, page):
            return {self.key: self.pages[page]}

        def markup(self, page):
            def move(label, target):
                if 0 <= target < len(self.pages):
                    return {"text": label, "callback": self.show,
                            "kwargs": {"page": target}}
                return {"text": "·", "disabled": True}
            nav = [move("‹", page - 1),
                   {"text": "%d / %d" % (page + 1, len(self.pages)),
                    "disabled": True},
                   move("›", page + 1)]
            return [*self.buttons,
                    *([nav] if len(self.pages) > 1 else []),
                    [{"text": "✕", "action": "close"}]]

        async def show(self, call, page=0):
            page = max(0, min(page, len(self.pages) - 1))
            await call.edit(**self.content(page),
                            reply_markup=self.markup(page))
            with _ctx.suppress(Exception):
                await call.answer()

    return Pages


def _file_id_codecs():
    """Bot API file_id encode/decode (upstream convert.py, pure
    python over the TL stub types)."""
    import base64 as _b64mod
    import struct as _struct

    WEB = 1 << 24
    REF = 1 << 25
    FILE_PHOTO = 2
    DOCUMENT_TYPES = {5, 8, 9, 10, 13, 17, 4, 3}

    def _b64(data):
        return _b64mod.urlsafe_b64encode(data).decode().rstrip("=")

    def _unb64(data):
        return _b64mod.urlsafe_b64decode(data + "=" * (-len(data) % 4))

    def _rle_encode(data):
        result, zeros = bytearray(), 0
        for byte in data:
            if not byte:
                zeros += 1
                if zeros == 255:
                    result += b"\0\xff"
                    zeros = 0
                continue
            if zeros:
                result += bytes((0, zeros))
                zeros = 0
            result.append(byte)
        if zeros:
            result += bytes((0, zeros))
        return bytes(result)

    def _rle_decode(data):
        result, i = bytearray(), 0
        while i < len(data):
            if data[i] == 0:
                if i + 1 >= len(data):
                    raise ValueError("bad rle")
                result += b"\0" * data[i + 1]
                i += 2
            else:
                result.append(data[i])
                i += 1
        return bytes(result)

    def _serialize_bytes(raw):
        raw = raw or b""
        if len(raw) < 254:
            head = bytes((len(raw),))
            pad = (-(len(head) + len(raw))) % 4
        else:
            head = b"\xfe" + len(raw).to_bytes(3, "little")
            pad = (-(len(head) + len(raw))) % 4
        return head + raw + b"\0" * pad

    def _read_bytes(data, offset):
        first = data[offset]
        if first == 254:
            size = int.from_bytes(data[offset + 1:offset + 4],
                                  "little")
            start = offset + 4
        else:
            size, start = first, offset + 1
        end = start + size
        pad = (-(start - offset + size)) % 4
        return data[start:end], end + pad

    def encode_file_id(media, file_type, thumb_size="x"):
        data = (_struct.pack(
                    "<ii", file_type | REF,
                    getattr(media, "dc_id", 0) or 0)
                + _serialize_bytes(
                    getattr(media, "file_reference", b"") or b"")
                + _struct.pack("<qq", media.id, media.access_hash))
        if file_type == FILE_PHOTO:
            data += _struct.pack(
                "<iii", 1, FILE_PHOTO,
                ord((thumb_size or "x")[:1]))
        return _b64(_rle_encode(data + bytes((54, 4))))

    def encode_file_unique_id(media_id):
        return _b64(_rle_encode(_struct.pack("<iq", 2, media_id)))

    def _parse(file_id):
        if not isinstance(file_id, str) \
                or not re.fullmatch(r"[\w-]{10,}", file_id):
            return None
        try:
            data = _rle_decode(_unb64(file_id))
        except Exception:
            return None
        if not data or data[-1] < 4:
            return None
        try:
            body = data[:-2]
            file_type, dc_id = _struct.unpack_from("<ii", body)
            offset = 8
            if file_type & WEB:
                return None
            reference = b""
            if file_type & REF:
                reference, offset = _read_bytes(body, offset)
            file_type &= ~(WEB | REF)
            media_id, access_hash = _struct.unpack_from(
                "<qq", body, offset)
            offset += 16
            thumb = "x"
            if offset + 12 <= len(body):
                kind, _ft, letter = _struct.unpack_from(
                    "<iii", body, offset)
                if kind == 1:
                    thumb = chr(letter)
        except Exception:
            return None
        return file_type, dc_id, reference, media_id, access_hash, \
            thumb

    def decode_file_id(file_id):
        parsed = _parse(file_id)
        if parsed is None:
            return None
        file_type, _dc, reference, media_id, access_hash, _t = parsed
        if file_type == FILE_PHOTO:
            cls = _tl_type("InputPhoto")
            media = cls(media_id, access_hash, reference) \
                if cls else types.SimpleNamespace(
                    id=media_id, access_hash=access_hash,
                    file_reference=reference)
            return media, file_type
        if file_type in DOCUMENT_TYPES:
            cls = _tl_type("InputDocument")
            media = cls(media_id, access_hash, reference) \
                if cls else types.SimpleNamespace(
                    id=media_id, access_hash=access_hash,
                    file_reference=reference)
            return media, file_type
        return None

    def decode_file_location(file_id):
        parsed = _parse(file_id)
        if parsed is None:
            return None
        file_type, dc_id, reference, media_id, access_hash, \
            thumb = parsed
        if file_type == FILE_PHOTO:
            cls = _tl_type("InputPhotoFileLocation")
            location = cls(media_id, access_hash, reference, thumb) \
                if cls else types.SimpleNamespace(
                    id=media_id, access_hash=access_hash,
                    file_reference=reference, thumb_size=thumb)
        elif file_type in DOCUMENT_TYPES:
            cls = _tl_type("InputDocumentFileLocation")
            location = cls(media_id, access_hash, reference, "") \
                if cls else types.SimpleNamespace(
                    id=media_id, access_hash=access_hash,
                    file_reference=reference, thumb_size="")
        else:
            return None
        return location, dc_id

    return {"encode_file_id": encode_file_id,
            "encode_file_unique_id": encode_file_unique_id,
            "decode_file_id": decode_file_id,
            "decode_file_location": decode_file_location,
            "DOCUMENT_TYPES": DOCUMENT_TYPES}


def _complete_ataraxia(env):
    """Fill every remaining upstream name with a real object or an
    honest error. `env` is register_ataraxia_compat's locals."""
    loader_mod = env["loader_mod"]
    inline_mod = env["inline_mod"]
    types_mod = env["types_mod"]
    utils_mod = env["utils_mod"]
    security_mod = env["security_mod"]
    package = env["package"]
    botapi = env["botapi"]
    database_mod = env["database_mod"]
    log_mod = env["log_mod"]
    client_mod = env["client_mod"]
    dispatcher_mod = env["dispatcher_mod"]
    screens_mod = env["screens_mod"]
    list_mod = env["list_mod"]
    inline_utils_mod = env["inline_utils_mod"]
    convert_mod = env["convert_mod"]
    events_mod = env["events_mod"]
    form_mod = env["form_mod"]
    guest_mod = env["guest_mod"]
    utils_sub = env["utils_sub"]
    InlineBot = env["InlineBot"]
    base_dir = env["base_dir"]

    def put(mod, name, value, force=False):
        if force or not hasattr(mod, name):
            setattr(mod, name, value)

    # --- Module ataraxia_* handler properties (upstream types.py)
    module_cls = getattr(loader_mod, "Module", None)
    if module_cls is not None:
        for prop, getter in (
                ("ataraxia_commands", "get_commands"),
                ("ataraxia_inline_handlers", "get_inline_handlers"),
                ("ataraxia_callback_handlers",
                 "get_callback_handlers"),
                ("guest_handlers", "get_guest_handlers"),
                ("ataraxia_guest_handlers", "get_guest_handlers"),
                ("ataraxia_watchers", "get_watchers")):
            if not hasattr(module_cls, prop):
                fn = getattr(loader_mod, getter, None)
                if fn is not None:
                    setattr(module_cls, prop, property(
                        lambda self, _fn=fn: _fn(self),
                        lambda self, _v: None))

    # --- loader extras
    put(loader_mod, "UNSUPPORTED_PACKAGES",
        {"aiogram": "aiogram is not supported, use self.inline"})
    put(loader_mod, "PIP_TIMEOUT", 5 * 60)
    put(loader_mod, "MODULES_NAME", "modules")
    put(loader_mod, "BASE_DIR", base_dir)
    loaded_dir = os.path.join(base_dir, "loaded_modules")
    put(loader_mod, "LOADED_MODULES_DIR", loaded_dir)
    put(loader_mod, "LOADED_MODULES_PATH", pathlib.Path(loaded_dir))
    put(loader_mod, "VALID_APT_PACKAGES", re.compile(
        r"^\s*# ?packages:(?: ?)((?:{url} )*(?:{url}))\s*$".format(
            url=r"-[\[\]_.~:/?#@!$&'()*+,;%<=>a-zA-Z0-9]+"),
        re.MULTILINE))

    def unsupported_import(error):
        name = (getattr(error, "name", None) or "").lower()
        return loader_mod.UNSUPPORTED_PACKAGES.get(
            name.split(".")[0])

    def drop_unsupported(requirements):
        result = []
        for requirement in requirements:
            name = re.split(r"[\[<>=!~;@\s]",
                            requirement.strip(), maxsplit=1)[0]
            if name.lower() in loader_mod.UNSUPPORTED_PACKAGES:
                logging.getLogger("ataraxia.loader").warning(
                    "Not installing %s: %s", requirement,
                    loader_mod.UNSUPPORTED_PACKAGES[name.lower()])
                continue
            result.append(requirement)
        return result

    async def pip_install(requirements):
        reqs = drop_unsupported(list(requirements or []))
        if not reqs:
            return True
        installer = globals().get("_install_packages")
        if installer is not None:
            try:
                missing = await installer(reqs)
                return not missing
            except Exception:
                logging.getLogger("ataraxia.loader").exception(
                    "pip_install failed")
                return False
        raise NotImplementedError(
            "ataraxia.loader.pip_install: sidecar installer "
            "unavailable")

    import builtins as _builtins
    native_import = _builtins.__import__

    def patched_import(name, *args, **kwargs):
        for prefix in ("telethon", "herokutl"):
            if name == prefix or name.startswith(prefix + "."):
                return native_import(
                    "ataraxiatl" + name[len(prefix):],
                    *args, **kwargs)
        return native_import(name, *args, **kwargs)

    def set_data_root(new_base):
        loader_mod.BASE_DIR = new_base
        loader_mod.LOADED_MODULES_DIR = os.path.join(
            new_base, "loaded_modules")
        loader_mod.LOADED_MODULES_PATH = pathlib.Path(
            loader_mod.LOADED_MODULES_DIR)
        loader_mod.LOADED_MODULES_PATH.mkdir(
            parents=True, exist_ok=True)

    def uv_path():
        import shutil as _shutil
        return os.environ.get("UV") or _shutil.which("uv") or "uv"

    for name, value in (
            ("unsupported_import", unsupported_import),
            ("drop_unsupported", drop_unsupported),
            ("pip_install", pip_install),
            ("native_import", native_import),
            ("patched_import", patched_import),
            ("set_data_root", set_data_root),
            ("uv_path", uv_path)):
        put(loader_mod, name, value)

    # Modules (allmodules) missing management names
    modules_cls = getattr(loader_mod, "Modules", None)
    allmodules = _ALLMODULES
    if modules_cls is not None:
        if not hasattr(modules_cls, "complete_registration"):
            async def complete_registration(self, *a, **k):
                refresh = getattr(self, "refresh_meta", None)
                return refresh() if callable(refresh) else None
            modules_cls.complete_registration = \
                complete_registration
        if not hasattr(modules_cls, "unregister_loops"):
            def unregister_loops(self, module=None, *a, **k):
                loops = getattr(self, "loops", None)
                if isinstance(loops, dict) and module is not None:
                    loops.pop(getattr(module, "name", module), None)
                return None
            modules_cls.unregister_loops = unregister_loops
        if not hasattr(modules_cls, "send_ready_one_wrapper"):
            def send_ready_one_wrapper(self, *a, **k):
                target = getattr(self, "send_ready_one", None)
                return target(*a, **k) if callable(target) else None
            modules_cls.send_ready_one_wrapper = \
                send_ready_one_wrapper
        if not hasattr(modules_cls, "log"):
            modules_cls.log = logging.getLogger("ataraxia.loader")
    put(allmodules, "log", logging.getLogger("ataraxia.loader"))

    # --- types extras
    async def wrap(func):
        try:
            return await func()
        except Exception:
            return None

    def syncwrap(func):
        try:
            return func()
        except Exception:
            return None

    for name, value in (("wrap", wrap), ("syncwrap", syncwrap)):
        put(types_mod, name, value)
        put(loader_mod, name, value)
    for name in ("LoadError", "SelfUnload", "SelfSuspend"):
        if not hasattr(types_mod, name):
            setattr(types_mod, name, type(name, (Exception,), {}))
    put(types_mod, "LibraryConfig",
        getattr(loader_mod, "ModuleConfig", None))
    if not hasattr(types_mod, "StringLoader"):
        import importlib.abc as _abc
        class StringLoader(_abc.SourceLoader):
            def __init__(self, data, origin):
                self.data, self.origin = data, origin

            def get_source(self, fullname):
                return self.data

            def get_filename(self, fullname):
                return self.origin

            def get_data(self, path):
                return self.data.encode("utf-8")
        types_mod.StringLoader = StringLoader
    for name in ("Channel", "ChannelForbidden", "Message",
                 "EntityLike", "InputPeerNotifySettings",
                 "UpdateNotifySettingsRequest", "CodeType"):
        value = _tl_type(name)
        if value is not None:
            put(types_mod, name, value)

    # --- security extras
    def _legacy_mask_key(func):
        return "%s.%s" % (getattr(func, "__module__", ""),
                          getattr(func, "__name__", ""))

    def mask_key(func):
        owner = getattr(func, "__self__", None)
        if owner is None:
            return _legacy_mask_key(func)
        return "%s.%s" % (type(owner).__name__,
                          getattr(func, "__name__", ""))

    def get_mask(masks, func, default):
        for key in (mask_key(func), _legacy_mask_key(func)):
            if key in masks:
                return masks[key]
        return default

    def set_mask(masks, func, mask):
        masks.pop(_legacy_mask_key(func), None)
        masks[mask_key(func)] = mask

    def resolve_id(peer_id):
        peer_id = int(peer_id)
        if peer_id >= 0:
            return peer_id, _tl_type("PeerUser")
        raw = -peer_id
        if str(raw).startswith("100"):
            return int(str(raw)[3:]), _tl_type("PeerChannel")
        return raw, _tl_type("PeerChat")

    bitmap = security_mod.BITMAP
    put(security_mod, "GROUP_ADMIN_ANY",
        bitmap.get("GROUP_ADMIN_ADD_ADMINS", 0)
        | bitmap.get("GROUP_ADMIN_CHANGE_INFO", 0)
        | bitmap.get("GROUP_ADMIN_BAN_USERS", 0)
        | bitmap.get("GROUP_ADMIN_DELETE_MESSAGES", 0)
        | bitmap.get("GROUP_ADMIN_INVITE_USERS", 0)
        | bitmap.get("GROUP_ADMIN_PIN_MESSAGES", 0)
        | bitmap.get("GROUP_ADMIN", 0))
    put(security_mod, "PUBLIC_PERMISSIONS",
        bitmap.get("GROUP_OWNER", 0)
        | security_mod.GROUP_ADMIN_ANY
        | bitmap.get("GROUP_MEMBER", 0) | bitmap.get("PM", 0))
    put(security_mod, "DEFAULT_PERMISSIONS", bitmap.get("OWNER", 1))
    for name, value in (("mask_key", mask_key),
                        ("get_mask", get_mask),
                        ("set_mask", set_mask),
                        ("resolve_id", resolve_id)):
        put(security_mod, name, value)
    checker = getattr(security_mod, "SecurityManager", None)
    if checker is not None and not hasattr(
            checker, "get_channel_editor"):
        async def get_channel_editor(self, message):
            chat_id = getattr(message, "chat_id", None)
            if chat_id is None:
                return None
            try:
                perms = await _CLIENT.get_permissions(
                    chat_id, getattr(_CLIENT, "tg_id", None))
            except Exception:
                return None
            return chat_id if getattr(perms, "is_admin", False) \
                or getattr(perms, "admin", False) else None
        checker.get_channel_editor = get_channel_editor

    # --- database flush/read on the class too
    db_cls = database_mod.Database
    if not hasattr(db_cls, "flush"):
        db_cls.flush = staticmethod(
            lambda: _DB.flush() if hasattr(_DB, "flush") else True)
    if not hasattr(db_cls, "read"):
        db_cls.read = staticmethod(
            lambda: _DB.read() if hasattr(_DB, "read") else None)
    put(database_mod, "flush_all",
        lambda: _DB.flush() if hasattr(_DB, "flush") else True)

    # --- client cache surface (upstream client.py) on _CLIENT
    for cache_name in ("ataraxia_entity_cache",
                       "ataraxia_perms_cache",
                       "ataraxia_fullchannel_cache",
                       "ataraxia_fulluser_cache"):
        if cache_name not in vars(type(_CLIENT)):
            try:
                setattr(type(_CLIENT), cache_name, {})
            except Exception:
                pass
    if "force_get_entity" not in vars(type(_CLIENT)):
        async def force_get_entity(entity, *a, **k):
            k["force"] = True
            return await _CLIENT.get_entity(entity, *a, **k) \
                if "force" in _CLIENT.get_entity.__code__.co_varnames \
                else await _CLIENT.get_entity(entity)
        try:
            type(_CLIENT).force_get_entity = force_get_entity
        except Exception:
            pass
    if "get_perms_cached" not in vars(type(_CLIENT)):
        async def get_perms_cached(entity, user=None, exp=300,
                                   force=False):
            return await _CLIENT.get_permissions(entity, user)
        try:
            type(_CLIENT).get_perms_cached = get_perms_cached
        except Exception:
            pass
    for meth, req_name in (("get_fullchannel",
                            "GetFullChannelRequest"),
                           ("get_fulluser", "GetFullUserRequest")):
        if meth not in vars(type(_CLIENT)):
            async def _full(entity, exp=300, force=False,
                            _req=req_name):
                req_cls = None
                for mod_name in (
                        "ataraxiatl.tl.functions.channels",
                        "ataraxiatl.tl.functions.users",
                        "ataraxiatl.tl.functions"):
                    mod = sys.modules.get(mod_name)
                    if mod is not None and hasattr(mod, _req):
                        req_cls = getattr(mod, _req)
                        break
                if req_cls is None:
                    raise NotImplementedError(
                        "client.%s: %s unavailable in RCUB compat"
                        % (meth, _req))
                return await _CLIENT(req_cls(entity))
            try:
                setattr(type(_CLIENT), meth, _full)
            except Exception:
                pass
    for _meth in ("force_get_entity", "get_perms_cached",
                  "get_fullchannel", "get_fulluser"):
        _fn = vars(type(_CLIENT)).get(_meth)
        if _fn is not None and not hasattr(
                client_mod.CustomTelegramClient, _meth):
            setattr(client_mod.CustomTelegramClient, _meth, _fn)
    put(client_mod, "logger", logging.getLogger("ataraxia.client"))
    for name in ("EntityLike",):
        value = _tl_type(name)
        if value is not None:
            put(client_mod, name, value)

    # --- dispatcher extras
    disp_cls = dispatcher_mod.CommandDispatcher
    for name, value in (
            ("command_exc", None), ("watcher_exc", None),
            ("future_dispatcher", None)):
        if not hasattr(disp_cls, name):
            setattr(disp_cls, name, value)
    put(dispatcher_mod, "logger",
        logging.getLogger("ataraxia.dispatcher"))

    # --- log extras
    put(log_mod, "TG_BUFF_LIMIT", 1000)
    put(log_mod, "INTERNET_ERRORS",
        (ConnectionError, TimeoutError, asyncio.TimeoutError))
    put(log_mod, "logger", logging.getLogger("ataraxia.log"))
    put(log_mod, "rotating_handler", None)
    put(log_mod, "old", None)

    # --- validators / translations extras
    validators_mod = sys.modules.get("ataraxia.validators")
    supported = {"en", "ru", "uk", "de", "es", "fr", "it", "pt",
                 "tr", "uz", "kk", "ja", "zh", "ar", "fa", "hi"}
    translations_mod = sys.modules.get("ataraxia.translations")
    if translations_mod is not None:
        existing = getattr(translations_mod,
                           "SUPPORTED_LANGUAGES", None)
        if existing:
            supported = set(existing)
        put(translations_mod, "SUPPORTED_LANGUAGES", supported)
        put(translations_mod, "PACKS",
            pathlib.Path(base_dir) / "langpacks")
        if not hasattr(translations_mod, "fmt"):
            def fmt(text, kwargs):
                try:
                    return str(text).format(**(kwargs or {}))
                except Exception:
                    return str(text)
            translations_mod.fmt = fmt
        put(translations_mod, "logger",
            logging.getLogger("ataraxia.translations"))
    if validators_mod is not None:
        put(validators_mod, "SUPPORTED_LANGUAGES", supported)
        put(validators_mod, "ConfigAllowedTypes",
            (str, int, float, bool, list, dict, type(None)))
        put(validators_mod, "logger",
            logging.getLogger("ataraxia.validators"))
        if translations_mod is not None:
            put(validators_mod, "translator",
                getattr(translations_mod, "translator", None))

    # --- utils.output full surface
    output_attrs = _output_classes()
    output_mod = utils_sub.get("output")
    if output_mod is not None:
        for name, value in output_attrs.items():
            setattr(output_mod, name, value)
        output_mod.logger = logging.getLogger(
            "ataraxia.utils.output")
        output_mod.utils = utils_mod
    for name in ("Output", "Block"):
        put(utils_mod, name, output_attrs[name])

    # --- utils submodule constants / leaks / re-exports
    def sub(name):
        return utils_sub.get(name)

    entity = sub("entity")
    if entity is not None:
        put(entity, "CHANNELS_CACHE_TTL", 5 * 60)
        put(entity, "MAX_AVATAR_SIZE", 10 * 1024 * 1024)
        put(entity, "TAG_RE", re.compile(
            r"</?([a-zA-Z][a-zA-Z0-9\-]*)(?:\s[^<>]*)?>"))
        put(entity, "TELEGRAM_HTML_TAGS", {
            "b", "strong", "i", "em", "u", "ins", "s", "strike",
            "del", "code", "pre", "a", "tg-emoji", "emoji",
            "blockquote", "tg-spoiler", "span"})
        for name in ("Channel", "User", "PeerUser", "PeerChat",
                     "PeerChannel", "Message", "ForumTopic",
                     "MessageEntityBold", "MessageEntityItalic",
                     "MessageEntityCode", "MessageEntityPre",
                     "MessageEntityTextUrl", "MessageEntityMention",
                     "MessageEntityMentionName",
                     "MessageEntityHashtag", "MessageEntityCashtag",
                     "MessageEntityBotCommand", "MessageEntityUrl",
                     "MessageEntityEmail", "MessageEntityPhone",
                     "MessageEntityUnderline",
                     "MessageEntityStrike", "MessageEntitySpoiler",
                     "MessageEntityBlockquote",
                     "MessageEntityCustomEmoji"):
            value = _tl_type(name)
            if value is not None:
                put(entity, name, value)
    messages = sub("messages")
    if messages is not None:
        put(messages, "emoji_pattern", re.compile(
            "[\U0001F300-\U0001FAFF\u2600-\u27BF]"))
        put(messages, "ataraxiaReplyMarkup",
            types_mod.ataraxiaReplyMarkup)
        for name in ("InlineCall", "InlineMessage", "BotInlineCall"):
            value = getattr(inline_mod, name, None) \
                or getattr(loader_mod, name, None)
            if value is not None:
                put(messages, name, value)
    git_mod = sub("git")
    if git_mod is not None:
        put(git_mod, "REPO_URL",
            "https://git.break.wtf/xenside/ataraxia")
        put(git_mod, "TL_REPO_URL",
            "https://git.break.wtf/xenside/ataraxia-tl")
        put(git_mod, "REPO_DIR", base_dir)
        put(git_mod, "UP_TO_DATE_TTL", 3600)
    network = sub("network")
    if network is not None:
        put(network, "MAX_RESPONSE_SIZE", 5 * 1024 * 1024)
    ata_sub = sub("ataraxia")
    if ata_sub is not None:
        put(ata_sub, "BANNER_URL",
            "https://git.break.wtf/xenside/ataraxia/raw/branch/"
            "main/assets/ataraxia.png")
    platform_mod = sub("platform")
    if platform_mod is not None:
        put(platform_mod, "IS_HYSTERIA",
            os.environ.get("HYSTERIA", "").lower()
            in ("1", "true", "yes"))
        put(platform_mod, "PLATFORM",
            getattr(utils_mod, "get_named_platform",
                    lambda: "unknown")())
        put(platform_mod, "get_platform_name",
            getattr(utils_mod, "get_named_platform",
                    lambda: "unknown"))
        put(platform_mod, "CHASSIS_TYPES", {})
        put(platform_mod, "HYPERVISOR_VENDORS", ())
        put(platform_mod, "started", time.time())
    placeholders = sub("placeholders")
    other = sub("other")
    custom_placeholders = {}
    if placeholders is not None:
        existing = getattr(placeholders, "custom_placeholders",
                           None)
        if isinstance(existing, dict):
            custom_placeholders = existing
        else:
            placeholders.custom_placeholders = custom_placeholders
    if other is not None:
        other.custom_placeholders = custom_placeholders
    args_mod = sub("args")
    if args_mod is not None:
        put(args_mod, "add_surrogate",
            lambda text: str(text).encode(
                "utf-16-le", "surrogatepass").decode(
                    "utf-16-le", "surrogatepass"))
        put(args_mod, "del_surrogate",
            lambda text: str(text).encode(
                "utf-8", "surrogatepass").decode(
                    "utf-8", "ignore"))
        for name in ("escape_html", "relocate_entities"):
            value = _UTILS_ATTRS.get(name)
            if value is not None:
                put(args_mod, name, value)
    for name, mod in utils_sub.items():
        put(mod, "logger",
            logging.getLogger("ataraxia.utils." + name))
        put(mod, "utils", utils_mod)
    put(utils_mod, "REPO_URL",
        "https://git.break.wtf/xenside/ataraxia")
    put(utils_mod, "TL_REPO_URL",
        "https://git.break.wtf/xenside/ataraxia-tl")
    put(utils_mod, "custom_placeholders", custom_placeholders)
    put(utils_mod, "logger", logging.getLogger("ataraxia.utils"))

    # --- inline constants / leaks / re-exports
    put(events_mod, "CALLBACK_MESSAGE_TIMEOUT", 5)
    put(events_mod, "HELP_THUMB",
        "https://img.icons8.com/fluency/50/000000/"
        "info-squared.png")
    raw_events = {}
    for tl_name, event_name in (
            ("UpdateBotMessageReaction", "message_reaction"),
            ("UpdateMessagePoll", "poll"),
            ("UpdateMessagePollVote", "poll_answer"),
            ("UpdateBotChatJoinRequest", "chat_join_request")):
        cls = _tl_type(tl_name)
        if cls is not None:
            raw_events[cls] = event_name
    put(events_mod, "RAW_EVENTS", raw_events)
    put(events_mod, "HANDLED_UPDATES", tuple(raw_events))
    put(events_mod, "INLINE_PEER_TYPES", {})
    for name in ("CallbackQuery", "ChosenInlineResult", "Location"):
        if name in botapi:
            put(events_mod, name, botapi[name])
    put(form_mod, "FORM_THUMB",
        "https://img.icons8.com/cotton/452/moon-satellite.png")
    put(form_mod, "Screen", Screen)
    if not hasattr(form_mod, "verification_emojis"):
        form_mod.verification_emojis = lambda: list(
            "👨‍🏫👩‍🏫👨‍🎤🧑‍🎤👩‍🎤👨‍🎓👩‍🎓👩‍🍳👩‍🌾👩‍⚕️🎅🧚‍♂️🙆‍♀️🙍‍♂️👩‍👦"
            "🧶🪢🪡🧵🩲👖👕👚🦺👗👙🩱👘🥻🩴🥿🧦🥾👟👞👢👡👠")
    put(screens_mod, "InlineUnit", InlineUnit)
    put(screens_mod, "ICONS", {})
    put(screens_mod, "CUSTOM_EMOJIS", {})
    put(list_mod, "Pages", _pages_class())
    put(inline_utils_mod, "BUTTON_KEYS", (
        "url", "callback", "input", "data", "action", "copy",
        "web_app", "switch_inline_query",
        "switch_inline_query_current_chat",
        "switch_inline_query_chosen_chat"))
    put(inline_utils_mod, "CHOSEN_RESULT_TIMEOUT", 15)
    put(inline_utils_mod, "BOT_EDIT_RETRIES", 3)
    put(inline_utils_mod, "BOT_EDIT_MAX_WAIT", 30)
    put(inline_utils_mod, "Screen", Screen)
    for name, cls in botapi.items():
        put(inline_utils_mod, name, cls)
    if not hasattr(inline_utils_mod, "text_content"):
        def text_content(text, disable_preview=True):
            cls = botapi.get("InputTextMessageContent")
            if cls is None:
                return {"message_text": text, "parse_mode": "HTML"}
            return cls(message_text=text, parse_mode="HTML")
        inline_utils_mod.text_content = text_content
    if not hasattr(inline_utils_mod, "inline_result"):
        def inline_result(item, *, content=None, markup=None,
                          title="ataraxia", **kwargs):
            cls = botapi.get("InlineQueryResultArticle")
            result = cls(id=str(item.get("id", title)),
                         title=item.get("title", title)) \
                if cls else dict(item)
            if content is not None:
                result.input_message_content = content
            if markup is not None:
                result.reply_markup = markup
            return result
        inline_utils_mod.inline_result = inline_result
    for name, value in _file_id_codecs().items():
        setattr(convert_mod, name, value)
    for mod, logger_name in (
            (events_mod, "ataraxia.inline.events"),
            (form_mod, "ataraxia.inline.form"),
            (guest_mod, "ataraxia.inline.guest"),
            (list_mod, "ataraxia.inline.list"),
            (screens_mod, "ataraxia.inline.screens"),
            (inline_utils_mod, "ataraxia.inline.utils"),
            (convert_mod, "ataraxia.inline.convert")):
        put(mod, "logger", logging.getLogger(logger_name))
        put(mod, "utils", utils_mod)
    inline_types = sys.modules.get("ataraxia.inline.types")
    if inline_types is not None:
        for name in ("CallbackQuery", "InlineQueryResultArticle",
                     "InputTextMessageContent"):
            if name in botapi:
                put(inline_types, name, botapi[name])
        put(inline_types, "botapi",
            sys.modules.get("ataraxia.inline.botapi"))
        put(inline_types, "logger",
            logging.getLogger("ataraxia.inline.types"))

    # InlineBot widget methods: honest, no widget transport
    for name in ("send_widget", "answer_widget_query",
                 "edit_widget_data", "edit_message_widget_data"):
        if not hasattr(InlineBot, name):
            setattr(InlineBot, name, _honest_async(
                "inline.bot." + name, "no widget transport"))

    # InlineManager register/stop on the singleton type
    inline_type = type(_INLINE)
    if "register_manager" not in vars(inline_type):
        async def register_manager(self, *a, **k):
            return self
        try:
            inline_type.register_manager = register_manager
        except Exception:
            pass
    if "stop" not in vars(inline_type):
        async def stop(self, *a, **k):
            raise NotImplementedError(
                "ataraxia.inline.manager.InlineManager.stop: the "
                "inline bot is owned by the RCUB kernel")
        try:
            inline_type.stop = stop
        except Exception:
            pass

    # --- token_obtainment module (upstream inline/token_obtainment)
    class TokenObtainment(InlineUnit):
        obtain = _honest_async(
            "inline.token_obtainment.TokenObtainment.obtain",
            "BotFather conversation is not run by RCUB; the inline "
            "bot is provisioned by the kernel")
        __call__ = obtain

    async def check_bot_username(client, username):
        req_cls = None
        for mod_name in ("ataraxiatl.tl.functions.bots",
                         "ataraxiatl.tl.functions"):
            mod = sys.modules.get(mod_name)
            if mod is not None and hasattr(
                    mod, "CheckUsernameRequest"):
                req_cls = getattr(mod, "CheckUsernameRequest")
                break
        if req_cls is None:
            raise NotImplementedError(
                "ataraxia.inline.token_obtainment."
                "check_bot_username: bots.CheckUsernameRequest "
                "unavailable")
        result = await _CLIENT(req_cls(str(username).lstrip("@")))
        return bool(result)

    token_mod = _make_module(
        "ataraxia.inline.token_obtainment",
        TokenObtainment=TokenObtainment,
        check_bot_username=check_bot_username,
        TOKEN_PATTERN=re.compile(r"\d+:[A-Za-z0-9_-]{35}"),
        GENERATED_USERNAME_PATTERN=re.compile(
            r"@\w+_[0-9a-zA-Z]{6}_bot"),
        BOT_LIMIT_PATTERN=re.compile(
            r"that i cannot do|more than \d+ bots", re.I),
        CONV_TIMEOUT=20, BF_DELAY=(2, 5), SETTLE_DELAY=(10, 20),
        MAX_REVOCATIONS=3,
        USERPIC_PATH=os.path.join(base_dir, "assets",
                                  "ataraxia.png"),
        InlineUnit=InlineUnit,
        logger=logging.getLogger(
            "ataraxia.inline.token_obtainment"),
        utils=utils_mod)
    setattr(inline_mod, "token_obtainment", token_mod)
    sys.modules["rcub_modules.inline.token_obtainment"] = token_mod

    # --- _internal module (core modules import restart/uv_path)
    async def fw_protect():
        import random as _random
        await asyncio.sleep(_random.randint(1000, 2000) / 1000)

    internal_mod = _make_module(
        "ataraxia._internal",
        restart=_honest_sync(
            "_internal.restart",
            "process restart is owned by the RCUB kernel; "
            "use .restart"),
        die=_honest_sync(
            "_internal.die",
            "process lifecycle is owned by the RCUB kernel"),
        uv_path=uv_path, fw_protect=fw_protect,
        get_startup_callback=_honest_sync(
            "_internal.get_startup_callback",
            "process restart is owned by the RCUB kernel"),
        logger=logging.getLogger("ataraxia._internal"))
    setattr(package, "_internal", internal_mod)
    sys.modules["rcub_modules._internal"] = internal_mod

    # --- main extras
    main_mod = sys.modules["ataraxia.main"]
    put(main_mod, "SESSION_KEY_FILENAME", "ataraxia.key")
    put(main_mod, "PLATFORMS", {})
    put(main_mod, "restart", internal_mod.restart)
    put(main_mod, "die", internal_mod.die)
    put(main_mod, "utils", utils_mod)
    put(main_mod, "loader", loader_mod)
    put(main_mod, "database", database_mod)
    put(main_mod, "version",
        sys.modules.get("ataraxia.version"))
    put(main_mod, "logger", logging.getLogger("ataraxia.main"))
    if not hasattr(main_mod, "parse_phone"):
        def parse_phone(phone):
            digits = re.sub(r"\D", "", str(phone))
            return "+" + digits if digits else str(phone)
        main_mod.parse_phone = parse_phone
    for name in ("generate_device_profile", "get_device_profile",
                 "get_device_kwargs"):
        put(main_mod, name, _honest_sync(
            "main." + name,
            "device profile is owned by the RCUB kernel session"))
    put(main_mod, "valid_app", lambda api_id, api_hash: bool(
        str(api_id).isdigit() and len(str(api_hash)) >= 16))
    put(main_mod, "save_app", _honest_sync(
        "main.save_app", "api credentials live in RCUB config.json"))

    # package-level leaks user modules occasionally import
    put(package, "utils", utils_mod)
    put(package, "loader", loader_mod)
    put(package, "security", security_mod)
    put(package, "types", types_mod)
    put(package, "inline", inline_mod)
    put(package, "logger", logging.getLogger("ataraxia"))
    env["shared"]["ataraxia.inline.token_obtainment"] = token_mod
    env["shared"]["ataraxia._internal"] = internal_mod


def _complete_ataraxia_leaks(env):
    """Import-leak names upstream modules expose (tl types, error
    classes, botapi objects, stdlib re-exports, sibling modules):
    user modules do `from ..inline.form import CUSTOM_EMOJIS`
    style imports, so these resolve to the real shared objects."""
    loader_mod = env["loader_mod"]
    inline_mod = env["inline_mod"]
    types_mod = env["types_mod"]
    utils_mod = env["utils_mod"]
    security_mod = env["security_mod"]
    package = env["package"]
    botapi = env["botapi"]
    base_dir = env["base_dir"]
    utils_sub = env["utils_sub"]

    def put(mod, name, value):
        if mod is not None and value is not None \
                and not hasattr(mod, name):
            setattr(mod, name, value)

    def tl_any(name):
        for mod_name in (
                "ataraxiatl.tl.types", "ataraxiatl.tl.functions",
                "ataraxiatl.tl.functions.channels",
                "ataraxiatl.tl.functions.messages",
                "ataraxiatl.tl.functions.users",
                "ataraxiatl.tl.functions.bots",
                "ataraxiatl.tl.functions.contacts",
                "ataraxiatl.tl", "ataraxiatl.types",
                "ataraxiatl.errors", "ataraxiatl.errors.rpcerrorlist",
                "ataraxiatl.sessions", "ataraxiatl.extensions",
                "ataraxiatl.utils", "ataraxiatl.hints",
                "ataraxiatl"):
            mod = sys.modules.get(mod_name)
            if mod is not None and hasattr(mod, name):
                return getattr(mod, name)
        return None

    main_mod = sys.modules.get("ataraxia.main")
    database_mod = env["database_mod"]
    dispatcher_mod = env["dispatcher_mod"]
    client_mod = env["client_mod"]
    log_mod = env["log_mod"]
    translations_mod = sys.modules.get("ataraxia.translations")
    validators_mod = sys.modules.get("ataraxia.validators")
    bot_mod = sys.modules.get("ataraxia.inline.bot")
    convert_mod = env["convert_mod"]
    core_mod = sys.modules.get("ataraxia.inline.core")
    events_mod = env["events_mod"]
    form_mod = env["form_mod"]
    guest_mod = env["guest_mod"]
    list_mod = env["list_mod"]
    screens_mod = env["screens_mod"]
    inline_utils_mod = env["inline_utils_mod"]
    token_mod = sys.modules.get("ataraxia.inline.token_obtainment")
    errors_mod = sys.modules.get("ataraxia.inline.errors")
    botapi_mod = sys.modules.get("ataraxia.inline.botapi")

    put(package, "started", time.time())

    # _cache: on-disk parse cache, upstream semantics
    cache_root = pathlib.Path(base_dir) / "__pycache__" / "ataraxia"

    def cache_read(kind, key):
        path = cache_root / str(kind) / str(key)
        try:
            data = path.read_bytes()
        except OSError:
            return None
        try:
            os.utime(path)
        except OSError:
            pass
        return data

    def cache_write(kind, key, data):
        directory = cache_root / str(kind)
        try:
            directory.mkdir(parents=True, exist_ok=True)
            tmp = directory / (".tmp-%d" % os.getpid())
            tmp.write_bytes(data)
            os.replace(tmp, directory / str(key))
        except OSError:
            return
        limit = time.time() - 30 * 24 * 3600
        try:
            for entry in os.scandir(directory):
                try:
                    if entry.stat().st_mtime < limit:
                        os.unlink(entry.path)
                except OSError:
                    pass
        except OSError:
            pass

    cache_mod = _make_module(
        "ataraxia._cache", ROOT=cache_root, KEEP=30 * 24 * 3600,
        read=cache_read, write=cache_write, Path=pathlib.Path)
    setattr(package, "_cache", cache_mod)
    sys.modules["rcub_modules._cache"] = cache_mod

    ref_mod = _make_module(
        "ataraxia._reference_finder",
        replace_all_refs=_honest_sync(
            "_reference_finder.replace_all_refs",
            "gc reference rewriting is not done in RCUB compat"),
        proxy0=None,
        logger=logging.getLogger("ataraxia._reference_finder"))
    setattr(package, "_reference_finder", ref_mod)
    put(types_mod, "replace_all_refs", ref_mod.replace_all_refs)

    # generic leak fill per module: name -> resolver
    import collections as _collections
    import dataclasses as _dc
    import functools as _functools
    import getpass as _getpass
    import html.parser as _html_parser
    import logging.handlers as _log_handlers
    import urllib.parse as _urlparse
    import uuid as _uuid

    custom_emojis = None
    html_ext = sys.modules.get("ataraxiatl.extensions.html")
    if html_ext is not None:
        custom_emojis = getattr(html_ext, "CUSTOM_EMOJIS", None)
    if custom_emojis is None:
        custom_emojis = {}

    common = {
        "utils": utils_mod, "main": main_mod, "loader": loader_mod,
        "security": security_mod, "database": database_mod,
        "Database": database_mod.Database,
        "CustomTelegramClient": client_mod.CustomTelegramClient,
        "Modules": getattr(loader_mod, "Modules", None),
        "Module": getattr(loader_mod, "Module", None),
        "Command": getattr(loader_mod, "Command", None),
        "Translator": getattr(translations_mod, "Translator", None),
        "TokenObtainment": getattr(token_mod, "TokenObtainment",
                                   None),
        "botapi": botapi_mod, "convert": convert_mod,
        "events": events_mod, "unit_utils": inline_utils_mod,
        "inline_result": getattr(inline_utils_mod, "inline_result",
                                 None),
        "text_content": getattr(inline_utils_mod, "text_content",
                                None),
        "CUSTOM_EMOJIS": custom_emojis,
        "Path": pathlib.Path, "PurePosixPath": pathlib.PurePosixPath,
        "urlparse": _urlparse.urlparse,
        "getpass": _getpass.getpass,
        "HTMLParser": _html_parser.HTMLParser,
        "RotatingFileHandler": _log_handlers.RotatingFileHandler,
        "dataclass": _dc.dataclass, "field": _dc.field,
        "wraps": _functools.wraps, "uuid4": _uuid.uuid4,
        "FunctionType": types.FunctionType,
        "Coroutine": _typing.Coroutine,
        "JSONSerializable": _typing.Any,
        "ListLike": _typing.Union[list, tuple],
        "parser": None, "hints": sys.modules.get("ataraxiatl.hints"),
        "tl": sys.modules.get("ataraxiatl.tl"),
        "tl_utils": sys.modules.get("ataraxiatl.utils"),
        "bt": botapi_mod, "exc": errors_mod, "errors": errors_mod,
        "functions": sys.modules.get("ataraxiatl.tl.functions"),
        "fetch_bytes": getattr(utils_sub.get("network"),
                               "fetch_bytes", None),
        "fw_protect": getattr(
            sys.modules.get("ataraxia._internal"), "fw_protect",
            None),
        "invite_inline_bot": _UTILS_ATTRS.get("invite_inline_bot"),
        "get_chat_id": _UTILS_ATTRS.get("get_chat_id"),
        "add_surrogate": getattr(utils_sub.get("args"),
                                 "add_surrogate", None),
    }
    for name in ("Message", "Channel", "User", "PeerUser",
                 "PeerChat", "PeerChannel", "Chat", "TLObject",
                 "TelegramClient", "BinarySession", "MemorySession",
                 "ConnectionTcpFull",
                 "ConnectionTcpMTProxyRandomizedIntermediate",
                 "FloodWaitError", "RPCError", "ServerError",
                 "TelegramNetworkError", "TelegramRetryAfter",
                 "ApiIdInvalidError", "AuthKeyDuplicatedError",
                 "PasswordHashInvalidError", "PhoneCodeExpiredError",
                 "PhoneCodeInvalidError", "PhoneNumberInvalidError",
                 "SessionPasswordNeededError",
                 "SentCodePaymentRequired", "SessionDecryptError",
                 "SessionKeyMissingError", "AccessTokenExpiredError",
                 "AccessTokenInvalidError", "InputUserDeactivatedError",
                 "UnauthorizedError", "YouBlockedUserError",
                 "PersistentTimestampOutdatedError",
                 "ChatSendInlineForbiddenError", "GetPasswordRequest",
                 "GetFullChannelRequest", "GetFullUserRequest",
                 "GetFullChatRequest", "UnblockRequest",
                 "CreateChannelRequest", "CreateForumTopicRequest",
                 "EditForumTopicRequest", "EditPhotoRequest",
                 "GetDialogFiltersRequest", "GetForumTopicsRequest",
                 "GetForumTopicsByIDRequest", "SetHistoryTTLRequest",
                 "UpdateDialogFilterRequest",
                 "UpdateNotifySettingsRequest",
                 "UpdateNewChannelMessage", "EditAdminRequest",
                 "ChatAdminRights", "ChatParticipantAdmin",
                 "ChatParticipantCreator", "EntityLike",
                 "FormattingEntity", "InputDocument",
                 "MessageMediaDocument", "MessageMediaPhoto",
                 "MessageMediaWebPage", "InputRichMessage",
                 "InputRichMessageContent", "BinaryReader",
                 "get_username", "get_usernames", "get_display_name",
                 "alltlobjects", "tl_vars"):
        value = tl_any(name)
        if value is not None:
            common[name] = value
    common.setdefault("TLUser", common.get("User"))
    common.setdefault("Event", getattr(loader_mod, "Event", None)
                      or common.get("Message"))
    for name in ("InlineQuery", "BotCommand", "CallbackQuery"):
        if name in botapi:
            common[name] = botapi[name]

    targets = [client_mod, database_mod, dispatcher_mod, bot_mod,
               convert_mod, core_mod, events_mod, form_mod,
               guest_mod, list_mod, screens_mod, inline_utils_mod,
               token_mod, log_mod, main_mod, security_mod,
               translations_mod, types_mod, validators_mod,
               loader_mod]
    targets += list(utils_sub.values())
    for mod in targets:
        if mod is None:
            continue
        for name, value in common.items():
            put(mod, name, value)
        put(mod, "logger", logging.getLogger(mod.__name__))

    # specific values
    put(dispatcher_mod, "ALL_TAGS", [
        "no_commands", "only_commands", "out", "in",
        "only_messages", "editable", "no_media", "only_media",
        "only_photos", "only_videos", "only_audios", "only_docs",
        "only_stickers", "only_inline", "only_channels",
        "only_groups", "only_pm", "no_pm", "no_channels",
        "no_groups", "no_inline", "no_stickers", "no_docs",
        "no_audios"])
    put(database_mod, "SAVE_DELAY", 0.5)
    put(client_mod, "resolve_id", security_mod.resolve_id)
    output_mod = utils_sub.get("output")
    put(output_mod, "tl_html",
        sys.modules.get("ataraxiatl.extensions.html"))
    platform_mod = utils_sub.get("platform")
    put(platform_mod, "init_ts", time.time())
    import datetime as _dt
    put(platform_mod, "timedelta", _dt.timedelta)
    if main_mod is not None:
        put(main_mod, "ApiToken", _collections.namedtuple(
            "api_token", ("ID", "HASH")))
        put(main_mod, "duration", _duration)
        put(main_mod, "raise_auth", _honest_sync(
            "main.raise_auth",
            "auth is owned by the RCUB kernel session"))
        if not hasattr(main_mod, "Terminal"):
            class Terminal:
                """Login prompts (upstream shape); RCUB auth is
                kernel-owned, prompts raise honestly."""

                def __init__(self, color=False):
                    self.color = color

                def __getattr__(self, name):
                    raise NotImplementedError(
                        "ataraxia.main.Terminal.%s: auth is owned "
                        "by the RCUB kernel" % name)
            main_mod.Terminal = Terminal
        # device profile: pure-python upstream, implement for real
        if getattr(main_mod, "PLATFORMS", None) == {}:
            main_mod.PLATFORMS = {
                "windows": {
                    "title": "Windows",
                    "devices": ["Desktop", "PC 64bit"],
                    "systems": ["Windows 10", "Windows 10 x64",
                                "Windows 11", "Windows 11 x64"]},
                "arch": {
                    "title": "Arch Linux",
                    "devices": ["Desktop", "PC 64bit"],
                    "systems": ["Arch Linux", "Arch Linux x64"]}}
        import random as _random

        def generate_device_profile():
            platform = _random.choice(list(main_mod.PLATFORMS))
            info = main_mod.PLATFORMS[platform]
            return {"platform": platform,
                    "device_model": _random.choice(info["devices"]),
                    "system_version": _random.choice(info["systems"]),
                    "app_version": _ATARAXIA_VERSION}

        def get_device_profile():
            profile = _DB.get("ataraxia.main", "device_profile",
                              None)
            if not isinstance(profile, dict) or not all(
                    profile.get(key) for key in (
                        "platform", "device_model",
                        "system_version", "app_version")):
                profile = generate_device_profile()
                _DB.set("ataraxia.main", "device_profile", profile)
            return profile

        def get_device_kwargs():
            profile = get_device_profile()
            return {"device_model": profile["device_model"],
                    "system_version": profile["system_version"],
                    "app_version": profile["app_version"],
                    "lang_code": "en",
                    "system_lang_code": "en-US"}

        main_mod.generate_device_profile = generate_device_profile
        main_mod.get_device_profile = get_device_profile
        main_mod.get_device_kwargs = get_device_kwargs
    put(inline_utils_mod, "TelegramAPIError",
        getattr(errors_mod, "TelegramAPIError", None))
    put(inline_utils_mod, "TelegramBadRequest",
        getattr(errors_mod, "TelegramBadRequest", None))
    put(log_mod, "BotInlineCall",
        getattr(inline_mod, "BotInlineCall", None)
        or getattr(loader_mod, "BotInlineCall", None))
    put(main_mod, "CommandDispatcher",
        dispatcher_mod.CommandDispatcher)
    import importlib.abc as _abc2
    put(types_mod, "SourceLoader", _abc2.SourceLoader)
    parser_obj = sys.modules.get("ataraxiatl.extensions.html")
    for mod in utils_sub.values():
        put(mod, "parser", parser_obj)
    entity_mod = utils_sub.get("entity")
    for name in ("InputPeerNotifySettings", "MessageEntityBankCard",
                 "MessageEntityUnknown"):
        if entity_mod is not None and not hasattr(entity_mod, name):
            base = tl_any("TLObject") or object
            setattr(entity_mod, name, type(name, (base,), {}))
    env["shared"]["ataraxia._cache"] = cache_mod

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
    _complete_ataraxia(locals())
    _complete_ataraxia_leaks(locals())
