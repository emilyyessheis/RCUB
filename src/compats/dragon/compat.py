# Dragon-Userbot (Pyrogram) compat: canonical Dragon modules are
# class-less files --
#   from pyrogram import Client, filters
#   from pyrogram.types import Message
#   from utils.misc import modules_help, prefix
#   @Client.on_message(filters.command("example_edit", prefix)
#                      & filters.me)
#   async def handler(client, message):
#       await message.edit(...)
#   modules_help["example"] = {"example_edit": "..."}
# This file is exec'd in the sidecar namespace (see _load_compat)
# and registers fake `pyrogram` / `pyrogram.types|filters|enums|
# errors|handlers` and Dragon's top-level `utils.misc|scripts|db`
# packages. Pyrogram is NOT a pip package here: the adapter below
# rides the RCUB client-action RPC / collector, and unknown
# pyrogram.* / utils.* names are honest ImportErrors, never stubs
# and never a pip install of the real pyrogram.
#
# Routing: a handler whose filter is a command filter (and does
# not require incoming messages) is registered in the normal RCUB
# command registry, so man/prefix/aliases behave like every other
# framework; every other on_message handler rides the newmessage
# event channel, on_edited_message the messageedited channel.
# modules_help gives the module its man entry: _dragon_collect_
# module (called from _load_all) builds a synthetic _BaseModule
# instance for a class-less file, named after the modules_help
# key, framework="dragon", command docs from modules_help values.
import enum as _enum
import shlex as _shlex


class _DragonHonestModule(types.ModuleType):
    """Fake package with a fixed surface: touching an unimplemented
    public name raises ImportError naming it (audit P0-1 style),
    instead of inventing a stub class/function."""

    def __getattr__(self, name):
        # AttributeError, not ImportError: hasattr/getattr(default)
        # feature-detection must work; the import system converts
        # it to ImportError for `from x import y` itself.
        raise AttributeError(
            "%s.%s is not implemented in RCUB (dragon compat subset)"
            % (self.__name__, name))


def _dragon_make_module(name, package=False, **attrs):
    module = _DragonHonestModule(name)
    module.__file__ = "<rcub_sidecar %s>" % name
    module.__package__ = name if package else name.rpartition(".")[0]
    try:
        module.__spec__ = importlib.util.spec_from_loader(
            name, loader=None, is_package=package)
        module.__spec__.submodule_search_locations = \
            [] if package else None
    except Exception:
        module.__spec__ = None
    if package:
        module.__path__ = []
    for key, value in attrs.items():
        setattr(module, key, value)
    sys.modules[name] = module
    if "." in name:
        parent_name, _, child = name.rpartition(".")
        parent = sys.modules.get(parent_name)
        if parent is not None:
            setattr(parent, child, module)
    return module


# ------------------------------------------------------------------
# enums (pyrogram.enums)
# ------------------------------------------------------------------

class _PyroParseMode(_enum.Enum):
    DEFAULT = "default"
    MARKDOWN = "markdown"
    HTML = "html"
    DISABLED = "disabled"


class _PyroChatType(_enum.Enum):
    PRIVATE = "private"
    BOT = "bot"
    GROUP = "group"
    SUPERGROUP = "supergroup"
    CHANNEL = "channel"


class _PyroMessageEntityType(_enum.Enum):
    MENTION = "mention"
    HASHTAG = "hashtag"
    CASHTAG = "cashtag"
    BOT_COMMAND = "bot_command"
    URL = "url"
    EMAIL = "email"
    PHONE_NUMBER = "phone_number"
    BOLD = "bold"
    ITALIC = "italic"
    UNDERLINE = "underline"
    STRIKETHROUGH = "strikethrough"
    SPOILER = "spoiler"
    CODE = "code"
    PRE = "pre"
    BLOCKQUOTE = "blockquote"
    TEXT_LINK = "text_link"
    TEXT_MENTION = "text_mention"
    CUSTOM_EMOJI = "custom_emoji"
    BANK_CARD = "bank_card"
    UNKNOWN = "unknown"


class _PyroMessageMediaType(_enum.Enum):
    PHOTO = "photo"
    VIDEO = "video"
    AUDIO = "audio"
    DOCUMENT = "document"
    STICKER = "sticker"
    ANIMATION = "animation"
    VOICE = "voice"
    VIDEO_NOTE = "video_note"
    CONTACT = "contact"
    LOCATION = "location"
    VENUE = "venue"
    POLL = "poll"
    DICE = "dice"
    GAME = "game"
    WEB_PAGE = "web_page"
    UNKNOWN = "unknown"


class _PyroChatMemberStatus(_enum.Enum):
    OWNER = "creator"
    ADMINISTRATOR = "administrator"
    MEMBER = "member"
    RESTRICTED = "restricted"
    LEFT = "left"
    BANNED = "kicked"


class _PyroUserStatus(_enum.Enum):
    ONLINE = "online"
    OFFLINE = "offline"
    RECENTLY = "recently"
    LAST_WEEK = "within_week"
    LAST_MONTH = "within_month"
    LONG_AGO = "long_ago"


_ENTITY_TYPE_TO_PYRO = {
    "mention": _PyroMessageEntityType.MENTION,
    "hashtag": _PyroMessageEntityType.HASHTAG,
    "cashtag": _PyroMessageEntityType.CASHTAG,
    "bot_command": _PyroMessageEntityType.BOT_COMMAND,
    "url": _PyroMessageEntityType.URL,
    "email": _PyroMessageEntityType.EMAIL,
    "phone": _PyroMessageEntityType.PHONE_NUMBER,
    "phone_number": _PyroMessageEntityType.PHONE_NUMBER,
    "bold": _PyroMessageEntityType.BOLD,
    "italic": _PyroMessageEntityType.ITALIC,
    "underline": _PyroMessageEntityType.UNDERLINE,
    "strike": _PyroMessageEntityType.STRIKETHROUGH,
    "strikethrough": _PyroMessageEntityType.STRIKETHROUGH,
    "spoiler": _PyroMessageEntityType.SPOILER,
    "code": _PyroMessageEntityType.CODE,
    "pre": _PyroMessageEntityType.PRE,
    "blockquote": _PyroMessageEntityType.BLOCKQUOTE,
    "text_url": _PyroMessageEntityType.TEXT_LINK,
    "text_link": _PyroMessageEntityType.TEXT_LINK,
    "mention_name": _PyroMessageEntityType.TEXT_MENTION,
    "text_mention": _PyroMessageEntityType.TEXT_MENTION,
    "custom_emoji": _PyroMessageEntityType.CUSTOM_EMOJI,
    "bank_card": _PyroMessageEntityType.BANK_CARD,
}
_PYRO_ENTITY_TYPE_TO_RCUB = {
    v: k for k, v in (
        ("mention", _PyroMessageEntityType.MENTION),
        ("hashtag", _PyroMessageEntityType.HASHTAG),
        ("cashtag", _PyroMessageEntityType.CASHTAG),
        ("bot_command", _PyroMessageEntityType.BOT_COMMAND),
        ("url", _PyroMessageEntityType.URL),
        ("email", _PyroMessageEntityType.EMAIL),
        ("phone", _PyroMessageEntityType.PHONE_NUMBER),
        ("bold", _PyroMessageEntityType.BOLD),
        ("italic", _PyroMessageEntityType.ITALIC),
        ("underline", _PyroMessageEntityType.UNDERLINE),
        ("strike", _PyroMessageEntityType.STRIKETHROUGH),
        ("spoiler", _PyroMessageEntityType.SPOILER),
        ("code", _PyroMessageEntityType.CODE),
        ("pre", _PyroMessageEntityType.PRE),
        ("blockquote", _PyroMessageEntityType.BLOCKQUOTE),
        ("text_url", _PyroMessageEntityType.TEXT_LINK),
        ("mention_name", _PyroMessageEntityType.TEXT_MENTION),
        ("custom_emoji", _PyroMessageEntityType.CUSTOM_EMOJI),
        ("bank_card", _PyroMessageEntityType.BANK_CARD),
    )}


# ------------------------------------------------------------------
# types (pyrogram.types): User / Chat / media / Message adapters
# over the sidecar Entity / _Media / Event objects.
# ------------------------------------------------------------------

class _PyroUser:
    """pyrogram.types.User over a sidecar Entity."""

    def __init__(self, entity=None, **fields):
        if entity is None:
            entity = Entity(
                fields.get("id") or 0,
                username=fields.get("username"),
                first_name=fields.get("first_name"),
                kind="user",
                last_name=fields.get("last_name"),
                bot=fields.get("is_bot"),
                premium=fields.get("is_premium"),
                verified=fields.get("is_verified"),
                deleted=fields.get("is_deleted"),
                scam=fields.get("is_scam"),
                fake=fields.get("is_fake"),
                restricted=fields.get("is_restricted"),
                contact=fields.get("is_contact"),
                mutual_contact=fields.get("is_mutual_contact"),
                phone=fields.get("phone_number"),
                lang_code=fields.get("language_code"))
        self._entity = entity
        self.id = entity.id
        self.is_self = bool(entity.is_self) or bool(
            _STATE.owner_id and entity.id == _STATE.owner_id)
        self.is_contact = bool(entity.contact)
        self.is_mutual_contact = bool(entity.mutual_contact)
        self.is_deleted = bool(entity.deleted)
        self.is_bot = bool(entity.bot)
        self.is_verified = bool(entity.verified)
        self.is_restricted = bool(entity.restricted)
        self.is_scam = bool(entity.scam)
        self.is_fake = bool(entity.fake)
        self.is_premium = bool(entity.premium)
        self.first_name = entity.first_name or None
        self.last_name = entity.last_name or None
        self.username = entity.username
        self.language_code = entity.lang_code
        self.phone_number = entity.phone
        self.dc_id = getattr(entity, "dc_id", None)
        self.photo = getattr(entity, "photo", None)
        self.status = None
        self.emoji_status = None

    @property
    def mention(self):
        return self._entity.mention

    @property
    def full_name(self):
        return " ".join(p for p in (self.first_name, self.last_name)
                        if p) or self.username or str(self.id)

    def __getattr__(self, name):
        entity = self.__dict__.get("_entity")
        if entity is not None and hasattr(entity, name):
            return getattr(entity, name)
        raise AttributeError(name)

    def __bool__(self):
        return bool(self.id)

    def __repr__(self):
        return "User(id=%r, username=%r, first_name=%r)" % (
            self.id, self.username, self.first_name)


class _PyroChat:
    """pyrogram.types.Chat over a sidecar Entity. id is the marked
    (Bot-API) dialog id, like Pyrogram: -100... supergroup/channel,
    negative group, positive private."""

    def __init__(self, entity=None, chat_type=None, **fields):
        if entity is None:
            chat_id = fields.get("id") or 0
            entity = Entity(
                username=fields.get("username"),
                title=fields.get("title"),
                first_name=fields.get("first_name"),
                chat_id=chat_id,
                last_name=fields.get("last_name"),
                verified=fields.get("is_verified"),
                scam=fields.get("is_scam"),
                fake=fields.get("is_fake"),
                restricted=fields.get("is_restricted"),
                participants_count=fields.get("members_count"),
                about=fields.get("description"))
        self._entity = entity
        self.id = entity.chat_id
        if chat_type is not None:
            self.type = chat_type
        elif entity.kind == "user":
            self.type = (_PyroChatType.BOT if entity.bot
                         else _PyroChatType.PRIVATE)
        elif entity.kind == "chat":
            self.type = _PyroChatType.GROUP
        elif entity.megagroup:
            self.type = _PyroChatType.SUPERGROUP
        else:
            self.type = _PyroChatType.CHANNEL
        self.is_verified = bool(entity.verified)
        self.is_restricted = bool(entity.restricted)
        self.is_scam = bool(entity.scam)
        self.is_fake = bool(entity.fake)
        self.is_creator = bool(entity.creator)
        self.title = entity.title or None
        self.username = entity.username
        self.first_name = entity.first_name or None
        self.last_name = entity.last_name or None
        self.photo = getattr(entity, "photo", None)
        self.description = getattr(entity, "about", None)
        self.members_count = entity.participants_count
        self.dc_id = getattr(entity, "dc_id", None)
        self.has_protected_content = None

    @property
    def mention(self):
        return self._entity.mention

    def __getattr__(self, name):
        entity = self.__dict__.get("_entity")
        if entity is not None and hasattr(entity, name):
            return getattr(entity, name)
        raise AttributeError(name)

    def __bool__(self):
        return bool(self.id)

    def __repr__(self):
        return "Chat(id=%r, type=%r, title=%r, username=%r)" % (
            self.id, self.type, self.title, self.username)


class _PyroMedia:
    """pyrogram.types Photo/Document/Video/... over _Media.
    file_id is an RCUB handle ("rcub:<chat>:<msg>:<kind>:<id>")
    when the owning message is known, so
    client.download_media(message.photo.file_id) round-trips;
    it is not a real Pyrogram file_id and does not leave RCUB."""

    _kind = "media"

    def __init__(self, media=None, chat_id=None, message_id=None,
                 **fields):
        if media is None:
            data = dict(fields)
            data.setdefault("kind", self._kind)
            media = _media_from_value(data)
        self._media = media
        self._chat_id = chat_id
        self._message_id = message_id
        if chat_id and message_id:
            self.file_id = "rcub:%s:%s:%s:%s" % (
                chat_id, message_id, media.kind, media.id)
        else:
            self.file_id = str(media.id or "")
        self.file_unique_id = str(media.id or "")
        self.width = media.width
        self.height = media.height
        self.file_size = media.size
        self.mime_type = media.mime_type
        self.file_name = media.name
        self.duration = media.duration
        self.date = media.date
        self.thumbs = media.thumbs or None
        self.title = media.title
        self.performer = media.performer
        self.is_animated = bool(media.animated)
        self.is_video = media.kind == "video"
        self.emoji = media.alt
        self.set_name = getattr(media, "set_name", None)
        self.waveform = getattr(media, "waveform", None)

    def __getattr__(self, name):
        media = self.__dict__.get("_media")
        if media is not None and hasattr(media, name):
            return getattr(media, name)
        raise AttributeError(name)

    def __bool__(self):
        return True

    def __repr__(self):
        return "%s(file_id=%r, file_name=%r)" % (
            type(self).__name__, self.file_id, self.file_name)


class _PyroPhoto(_PyroMedia):
    _kind = "photo"


class _PyroDocument(_PyroMedia):
    _kind = "document"


class _PyroVideo(_PyroMedia):
    _kind = "video"


class _PyroAudio(_PyroMedia):
    _kind = "audio"


class _PyroVoice(_PyroMedia):
    _kind = "voice"


class _PyroSticker(_PyroMedia):
    _kind = "sticker"


class _PyroAnimation(_PyroMedia):
    _kind = "animation"


class _PyroVideoNote(_PyroMedia):
    _kind = "video_note"


_PYRO_MEDIA_CLASSES = {
    "photo": _PyroPhoto, "document": _PyroDocument,
    "video": _PyroVideo, "audio": _PyroAudio, "voice": _PyroVoice,
    "sticker": _PyroSticker, "animation": _PyroAnimation,
    "gif": _PyroAnimation, "video_note": _PyroVideoNote,
}


def _pyro_media(media, chat_id=None, message_id=None):
    if media is None:
        return None
    cls = _PYRO_MEDIA_CLASSES.get(media.kind, _PyroMedia)
    return cls(media, chat_id=chat_id, message_id=message_id)


class _PyroMessageEntity:
    """pyrogram.types.MessageEntity."""

    def __init__(self, type=None, offset=0, length=0, url=None,
                 user=None, language=None, custom_emoji_id=None,
                 **fields):
        if isinstance(type, str):
            type = _ENTITY_TYPE_TO_PYRO.get(
                _entity_type_name(type),
                _PyroMessageEntityType.UNKNOWN)
        self.type = type or _PyroMessageEntityType.UNKNOWN
        self.offset = int(offset or 0)
        self.length = int(length or 0)
        self.url = url or fields.get("url")
        self.user = user
        self.language = language or fields.get("language")
        self.custom_emoji_id = custom_emoji_id or fields.get(
            "custom_emoji_id") or fields.get("document_id")
        self._user_id = fields.get("user_id") or getattr(
            user, "id", None)

    @classmethod
    def _from_rcub(cls, entity):
        return cls(
            type=_ENTITY_TYPE_TO_PYRO.get(
                entity.type, _PyroMessageEntityType.UNKNOWN),
            offset=entity.offset, length=entity.length,
            url=getattr(entity, "url", None),
            language=getattr(entity, "language", None),
            custom_emoji_id=getattr(entity, "document_id", None),
            user_id=getattr(entity, "user_id", None))

    def _to_rcub(self):
        out = {"type": _PYRO_ENTITY_TYPE_TO_RCUB.get(
                   self.type, "unknown"),
               "offset": self.offset, "length": self.length}
        if self.url:
            out["url"] = self.url
        if self.language:
            out["language"] = self.language
        if self.custom_emoji_id:
            out["document_id"] = self.custom_emoji_id
        if self._user_id:
            out["user_id"] = self._user_id
        return out

    def __repr__(self):
        return "MessageEntity(type=%r, offset=%r, length=%r)" % (
            self.type, self.offset, self.length)


class _PyroInlineKeyboardButton:
    """pyrogram.types.InlineKeyboardButton. Aliases (.data/.query)
    feed the sidecar button normalizer."""

    def __init__(self, text, callback_data=None, url=None,
                 web_app=None, login_url=None,
                 switch_inline_query=None,
                 switch_inline_query_current_chat=None,
                 callback_game=None, copy_text=None, **fields):
        self.text = str(text)
        self.callback_data = callback_data
        self.url = url or getattr(web_app, "url", None) \
            or (web_app if isinstance(web_app, str) else None)
        self.web_app = web_app
        self.login_url = login_url
        self.switch_inline_query = switch_inline_query
        self.switch_inline_query_current_chat = \
            switch_inline_query_current_chat
        self.callback_game = callback_game
        self.copy_text = copy_text
        self.data = callback_data
        self.query = switch_inline_query_current_chat \
            if switch_inline_query_current_chat is not None \
            else switch_inline_query
        self.switch_inline = self.query
        self.same_peer = switch_inline_query_current_chat is not None

    def __repr__(self):
        return "InlineKeyboardButton(text=%r, callback_data=%r, " \
            "url=%r)" % (self.text, self.callback_data, self.url)


class _PyroInlineKeyboardMarkup:
    def __init__(self, inline_keyboard=None, **fields):
        self.inline_keyboard = [
            list(row) if isinstance(row, (list, tuple)) else [row]
            for row in (inline_keyboard or [])]

    def __repr__(self):
        return "InlineKeyboardMarkup(inline_keyboard=%r)" % (
            self.inline_keyboard,)


class _PyroKeyboardButton:
    def __init__(self, text, request_contact=False,
                 request_location=False, **fields):
        self.text = str(text)
        self.request_contact = bool(request_contact)
        self.request_location = bool(request_location)
        self.request_phone = bool(request_contact)
        self.location = bool(request_location)


class _PyroReplyKeyboardMarkup:
    def __init__(self, keyboard=None, resize_keyboard=None,
                 one_time_keyboard=None, selective=None, **fields):
        self.keyboard = [
            list(row) if isinstance(row, (list, tuple)) else [row]
            for row in (keyboard or [])]
        self.resize_keyboard = resize_keyboard
        self.one_time_keyboard = one_time_keyboard
        self.selective = selective


class _PyroReplyKeyboardRemove:
    def __init__(self, selective=None, **fields):
        self.selective = selective


class _PyroForceReply:
    def __init__(self, selective=None, **fields):
        self.selective = selective


class _PyroWebAppInfo:
    def __init__(self, url=None, **fields):
        self.url = url


class _PyroLoginUrl:
    def __init__(self, url=None, **fields):
        self.url = url


class _PyroCallbackGame:
    pass


class _PyroLinkPreviewOptions:
    def __init__(self, is_disabled=None, url=None,
                 prefer_small_media=None, prefer_large_media=None,
                 show_above_text=None, **fields):
        self.is_disabled = is_disabled
        self.url = url
        self.prefer_small_media = prefer_small_media
        self.prefer_large_media = prefer_large_media
        self.show_above_text = show_above_text


class _PyroReplyParameters:
    def __init__(self, message_id=None, chat_id=None, quote=None,
                 quote_parse_mode=None, quote_entities=None,
                 quote_position=None, **fields):
        self.message_id = message_id
        self.chat_id = chat_id
        self.quote = quote
        self.quote_position = quote_position


def _pyro_kwargs(kwargs):
    """Pyrogram send/edit kwargs -> sidecar kwargs."""
    out = {}
    for key, value in dict(kwargs or {}).items():
        if key == "parse_mode":
            if value is None or value is _PyroParseMode.DISABLED:
                out["parse_mode"] = None
            elif value is _PyroParseMode.DEFAULT:
                out["parse_mode"] = "auto"
            elif isinstance(value, _enum.Enum):
                out["parse_mode"] = value.value
            else:
                out["parse_mode"] = value
        elif key == "disable_web_page_preview":
            out["link_preview"] = not value
        elif key == "link_preview_options":
            disabled = getattr(value, "is_disabled", None)
            if disabled is not None:
                out["link_preview"] = not disabled
        elif key == "disable_notification":
            out["silent"] = bool(value)
        elif key == "protect_content":
            out["noforwards"] = bool(value)
        elif key == "schedule_date":
            out["schedule"] = value
        elif key == "reply_to_message_id":
            if value:
                out["reply_to"] = value
        elif key == "reply_parameters":
            msg_id = getattr(value, "message_id", None)
            if msg_id:
                out["reply_to"] = msg_id
            if getattr(value, "quote", None):
                out["quote"] = value.quote
            if getattr(value, "quote_position", None) is not None:
                out["quote_offset"] = value.quote_position
        elif key == "entities" or key == "caption_entities":
            out["entities"] = [
                e._to_rcub() if isinstance(e, _PyroMessageEntity)
                else e for e in (value or [])]
        elif key in ("reply_markup", "buttons"):
            out["buttons"] = value
        elif key in ("has_media_spoiler", "show_caption_above_media",
                     "business_connection_id", "message_effect_id",
                     "allow_paid_broadcast", "paid_message_star_count",
                     "suggested_post_parameters", "checklist",
                     "direct_messages_topic_id"):
            raise NotImplementedError(
                "pyrogram kwarg %r is not implemented in RCUB "
                "dragon compat" % key)
        else:
            out[key] = value
    # Pyrogram default parses markdown+HTML; core html default
    # would leave **bold** literal and parse literal <...>.
    out.setdefault("parse_mode", "auto")
    return out


class _PyroMessage:
    """pyrogram.types.Message adapter over a sidecar Event.

    edit/reply go through the handler collector (Rust renders the
    output, like every other framework); delete/pin/react/download
    and the reply_* media sends execute immediately via RPC.
    reply_to_message is prefetched by the handler wrapper when the
    message is a reply, so .text/.photo of the quoted message are
    real; without prefetch it is an id-only placeholder whose
    edit/delete/download still target the right message."""

    def __init__(self, event=None, **fields):
        if event is None:
            chat = fields.get("chat")
            from_user = fields.get("from_user")
            event = Event(
                text=fields.get("text") or fields.get("caption")
                or "",
                chat_id=getattr(chat, "id", None)
                or fields.get("chat_id") or 0,
                sender_id=getattr(from_user, "id", None)
                or fields.get("sender_id") or 0,
                outgoing=bool(fields.get("outgoing", True)),
                message_id=fields.get("id") or 0,
                extra={k: v for k, v in fields.items()
                       if k not in ("chat", "from_user", "text",
                                    "caption", "id", "outgoing")})
        self._event = event
        self._reply = None
        self._reply_output_index = None
        self.command = None
        self.matches = None
        self.id = event.id
        self.date = event.date
        self.edit_date = event.edit_date
        self.outgoing = bool(event.outgoing)
        self.mentioned = bool(event.mentioned)
        self.empty = False
        self.scheduled = False
        self.from_scheduled = False
        self.author_signature = getattr(event, "post_author", None)
        self.views = event.views
        self.forwards = event.forwards
        self.has_media_spoiler = bool(
            getattr(event.media, "spoiler", False)) \
            if event.media is not None else False
        self.has_protected_content = bool(event.noforwards) \
            if hasattr(event, "noforwards") else None
        self.media_group_id = str(event.grouped_id) \
            if event.grouped_id else None
        self.reply_to_top_message_id = event.reply_to_top_id
        # chat / from_user
        chat_entity = event.chat
        if event.is_private:
            chat_type = _PyroChatType.BOT \
                if getattr(chat_entity, "bot", False) \
                else _PyroChatType.PRIVATE
        elif event.is_group:
            chat_type = _PyroChatType.GROUP
        elif event.is_channel:
            chat_type = _PyroChatType.CHANNEL
        else:
            chat_type = None
        self.chat = _PyroChat(chat_entity, chat_type=chat_type)
        sender = event.sender
        if event.is_channel and not event.is_group \
                and not event.outgoing:
            self.from_user = None
            self.sender_chat = self.chat
        else:
            self.from_user = _PyroUser(sender) \
                if sender is not None and sender.id else None
            self.sender_chat = None
        # text / caption / entities
        raw = event.text or ""
        _caption_kinds = ("photo", "document", "video", "audio",
                          "voice", "animation", "gif", "video_note")
        if event.media is not None and event.media.kind in \
                _caption_kinds:
            self.text = None
            self.caption = raw or None
        else:
            self.text = raw or None
            self.caption = None
        entities = [_PyroMessageEntity._from_rcub(e)
                    for e in (event.entities or [])] or None
        self.entities = entities if self.text else None
        self.caption_entities = entities if self.caption else None
        # media slots
        for slot in ("photo", "document", "video", "audio", "voice",
                     "sticker", "animation"):
            media = None
            if event.media is not None:
                kind = event.media.kind
                if slot == kind or (slot == "animation"
                                    and kind == "gif"):
                    media = event.media
                elif slot == "document" and kind not in (
                        "photo", "video", "audio", "voice",
                        "sticker", "animation", "gif",
                        "video_note", "webpage", "poll", "geo",
                        "contact", "dice", "game"):
                    media = event.media
            setattr(self, slot, _pyro_media(
                media, chat_id=event.chat_id, message_id=event.id))
        self.video_note = _pyro_media(event.media, event.chat_id,
                                      event.id) \
            if event.media is not None and event.media.round else None
        self.contact = None
        self.location = None
        self.venue = None
        self.poll = None
        self.dice = None
        self.game = None
        self.web_page = None
        if event.media is not None:
            _mk = event.media.kind
            if _mk == "webpage":
                self.web_page = event.media
            elif _mk == "poll":
                self.poll = event.media
            elif _mk in ("geo", "location"):
                self.location = event.media
            elif _mk == "contact":
                self.contact = event.media
            elif _mk == "dice":
                self.dice = event.media
        self.service = None
        self.new_chat_members = None
        self.left_chat_member = None
        self.new_chat_title = event.new_title
        self.new_chat_photo = None
        self.pinned_message = None
        self.migrate_to_chat_id = None
        self.migrate_from_chat_id = None
        if event.action is not None:
            self.service = str(event.action)
        self.media = None
        if event.media is not None:
            self.media = {
                "photo": _PyroMessageMediaType.PHOTO,
                "video": _PyroMessageMediaType.VIDEO,
                "audio": _PyroMessageMediaType.AUDIO,
                "document": _PyroMessageMediaType.DOCUMENT,
                "sticker": _PyroMessageMediaType.STICKER,
                "animation": _PyroMessageMediaType.ANIMATION,
                "gif": _PyroMessageMediaType.ANIMATION,
                "voice": _PyroMessageMediaType.VOICE,
            }.get(event.media.kind,
                  _PyroMessageMediaType.UNKNOWN)
            if event.media.round:
                self.media = _PyroMessageMediaType.VIDEO_NOTE
        self._client = None  # set to the dragon client below

    @classmethod
    def _from_event(cls, event):
        cached = getattr(event, "_dragon_msg", None)
        if cached is not None:
            return cached
        msg = cls(event)
        msg._client = _DRAGON_CLIENT
        try:
            event._dragon_msg = msg
        except Exception:
            pass
        return msg

    @property
    def client(self):
        return self._client or _DRAGON_CLIENT

    @property
    def reply_to_message(self):
        if self._reply is not None:
            return self._reply
        reply_id = self._event.reply_to_msg_id
        if not reply_id:
            return None
        placeholder = _PyroMessage(Event(
            text="", chat_id=self._event.chat_id,
            sender_id=0, outgoing=False,
            collector=self._event._collector,
            message_id=int(reply_id)))
        placeholder._client = _DRAGON_CLIENT
        self._reply = placeholder
        return placeholder

    @reply_to_message.setter
    def reply_to_message(self, value):
        self._reply = value

    @property
    def link(self):
        if self.chat.username:
            return "https://t.me/%s/%s" % (self.chat.username,
                                           self.id)
        bare = _bare_from_marked(self._event.chat_id)[0]
        return "https://t.me/c/%s/%s" % (bare, self.id)

    async def _prefetch_reply(self):
        if self._reply is not None \
                or not self._event.reply_to_msg_id:
            return
        try:
            reply_event = await self._event.get_reply_message()
        except Exception:
            reply_event = None
        if reply_event is not None:
            self._reply = _PyroMessage._from_event(reply_event)

    async def edit(self, text=None, **kwargs):
        if text is None:
            text = kwargs.pop("caption", None)
        spec = _pyro_kwargs(kwargs)
        if self._reply_output_index is not None:
            buttons = spec.pop("buttons", None)
            if buttons is None:
                buttons = spec.pop("reply_markup", None)
            self._event._collector.replace(
                self._reply_output_index, text or "", buttons,
                **spec)
            self.text = text
            return self
        await self._event.edit(text, **spec)
        if self._event.media is not None:
            self.caption = text
        else:
            self.text = text
        return self

    edit_text = edit
    edit_caption = edit

    async def reply(self, text, quote=None, **kwargs):
        spec = _pyro_kwargs(kwargs)
        if quote is None:
            quote = not self._event.is_private
        if quote and "reply_to" not in spec:
            spec["reply_to"] = self.id
        elif not quote:
            spec.setdefault("reply_to", None)
        collector = self._event._collector
        before = len(collector.outputs)
        await self._event.reply(text, **spec)
        sent = _PyroMessage(Event(
            text=str(text), chat_id=self._event.chat_id,
            sender_id=_STATE.owner_id or 0, outgoing=True,
            collector=collector))
        sent._client = _DRAGON_CLIENT
        if len(collector.outputs) > before:
            sent._reply_output_index = len(collector.outputs) - 1
        return sent

    reply_text = reply

    async def _reply_media(self, kind, file, caption=None,
                           quote=None, **kwargs):
        spec = _pyro_kwargs(kwargs)
        if quote is None:
            quote = not self._event.is_private
        if quote:
            spec.setdefault("reply_to", self.id)
        sender = getattr(_CLIENT, "send_" + kind)
        sent_event = await sender(
            self._event.chat_id, file, caption=caption or "",
            **spec)
        return _PyroMessage._from_event(sent_event)

    async def reply_photo(self, photo, caption=None, quote=None,
                          **kwargs):
        return await self._reply_media(
            "photo", photo, caption, quote, **kwargs)

    async def reply_document(self, document, caption=None,
                             quote=None, **kwargs):
        return await self._reply_media(
            "document", document, caption, quote, **kwargs)

    async def reply_video(self, video, caption=None, quote=None,
                          **kwargs):
        return await self._reply_media(
            "video", video, caption, quote, **kwargs)

    async def reply_audio(self, audio, caption=None, quote=None,
                          **kwargs):
        return await self._reply_media(
            "audio", audio, caption, quote, **kwargs)

    async def reply_voice(self, voice, caption=None, quote=None,
                          **kwargs):
        return await self._reply_media(
            "voice", voice, caption, quote, **kwargs)

    async def reply_animation(self, animation, caption=None,
                              quote=None, **kwargs):
        return await self._reply_media(
            "animation", animation, caption, quote, **kwargs)

    async def reply_video_note(self, video_note, quote=None,
                               **kwargs):
        kwargs.setdefault("video_note", True)
        return await self._reply_media(
            "video", video_note, None, quote, **kwargs)

    async def reply_sticker(self, sticker, quote=None, **kwargs):
        return await self._reply_media(
            "sticker", sticker, None, quote, **kwargs)

    async def delete(self, revoke=True, **kwargs):
        return bool(await self._event.delete(revoke=revoke))

    async def pin(self, disable_notification=False,
                  both_sides=False, **kwargs):
        return bool(await self._event.pin(
            notify=not disable_notification,
            pm_oneside=both_sides))

    async def unpin(self, **kwargs):
        return bool(await self._event.unpin())

    async def react(self, emoji=None, big=False, **kwargs):
        reaction = emoji if emoji is not None \
            else kwargs.get("reaction")
        return bool(await self._event.react(reaction, big=big))

    async def download(self, file_name=None, block=True,
                       progress=None, **kwargs):
        if progress is not None:
            raise NotImplementedError(
                "Message.download(progress=...) is not implemented "
                "in RCUB dragon compat")
        return await _DRAGON_CLIENT.download_media(
            self, file_name=file_name, **kwargs)

    async def forward(self, chat_id, disable_notification=False,
                      **kwargs):
        sent = await _CLIENT.forward_messages(
            chat_id, [self.id], from_peer=self._event.chat_id,
            silent=disable_notification)
        if isinstance(sent, list):
            sent = sent[0] if sent else None
        return _PyroMessage._from_event(sent) if sent else None

    async def mark_read(self, **kwargs):
        return bool(await self._event.mark_read())

    def __getattr__(self, name):
        event = self.__dict__.get("_event")
        if event is not None and hasattr(event, name):
            return getattr(event, name)
        raise AttributeError(
            "Message object has no attribute %r (RCUB dragon "
            "compat)" % name)

    def __bool__(self):
        return True

    def __repr__(self):
        return "Message(id=%r, chat=%r, text=%r)" % (
            self.id, self.chat.id,
            (self.text or self.caption or "")[:40])


class _PyroCallbackQuery:
    """pyrogram.types.CallbackQuery; routed via
    Client.on_callback_query through the sidecar callback registry."""

    def __init__(self, id=None, from_user=None, message=None,
                 data=None, inline_message_id=None, **fields):
        self.id = id
        self.from_user = from_user
        self.message = message
        self.data = data
        self.text = data if isinstance(data, str) else ""
        self.caption = None
        self.outgoing = False
        self.inline_message_id = inline_message_id
        self.chat_instance = fields.get("chat_instance")
        self.game_short_name = fields.get("game_short_name")
        self._event = fields.get("_event")
        self.matches = None
        # filters.chat/private/media/... read these on query
        self.chat = getattr(message, "chat", None)
        self.media = getattr(message, "media", None)
        self.photo = getattr(message, "photo", None)
        self.document = getattr(message, "document", None)
        self.video = getattr(message, "video", None)
        self.reply_to_message = getattr(
            message, "reply_to_message", None)
        _ev = self._event
        self._is_private = bool(getattr(_ev, "is_private", False))
        self._is_group = bool(getattr(_ev, "is_group", False))
        self._is_channel = bool(getattr(_ev, "is_channel", False))

    async def answer(self, text=None, show_alert=False, **kwargs):
        event = self._event
        if event is not None and hasattr(event, "answer"):
            return await event.answer(text or "", alert=show_alert)
        return True

    async def edit_message_text(self, text, **kwargs):
        if self.message is not None:
            return await self.message.edit(text, **kwargs)
        raise NotImplementedError(
            "CallbackQuery.edit_message_text without a message "
            "is not available in RCUB dragon compat")

    edit_message_caption = edit_message_text


class _PyroInlineQuery:
    def __init__(self, id=None, from_user=None, query="",
                 offset="", **fields):
        self.id = id
        self.from_user = from_user
        self.query = query
        self.text = query
        self.caption = None
        self.outgoing = False
        self.offset = offset
        self.chat_type = fields.get("chat_type")
        self.location = fields.get("location")
        self._event = fields.get("_event")
        self.matches = None

    async def answer(self, results, cache_time=300, **kwargs):
        event = self._event
        if event is None:
            return False
        articles = []
        for item in results or []:
            if isinstance(item, dict):
                articles.append(item)
            else:
                _cls = type(item).__name__
                _kind = ("photo" if "Photo" in _cls else
                         "document" if "Document" in _cls else
                         "video" if "Video" in _cls else
                         "audio" if "Audio" in _cls else
                         "voice" if "Voice" in _cls else
                         "sticker" if "Sticker" in _cls else
                         "gif" if "Gif" in _cls else "article")
                _url = (getattr(item, "photo_url", None)
                        or getattr(item, "document_url", None)
                        or getattr(item, "video_url", None)
                        or getattr(item, "audio_url", None)
                        or getattr(item, "voice_url", None)
                        or getattr(item, "sticker_file_id", None)
                        or getattr(item, "gif_url", None)
                        or getattr(item, "url", None))
                articles.append({
                    "title": str(getattr(item, "title", "") or ""),
                    "description": str(
                        getattr(item, "description", "") or ""),
                    "text": str(getattr(
                        getattr(item, "input_message_content", None),
                        "message_text", "") or getattr(
                            item, "caption", "") or getattr(
                            item, "title", "") or ""),
                    "caption": str(getattr(item, "caption", "")
                                   or ""),
                    "type": _kind,
                    "media_kind": _kind if _kind != "article"
                    else None,
                    "file_url": _url,
                    "thumb_url": getattr(item, "thumb_url", None)
                    or getattr(item, "thumbnail_url", None),
                    "buttons": getattr(item, "reply_markup", None),
                    "id": str(getattr(item, "id", "") or "")})
        return await event.answer(articles, cache_time=cache_time)


class _PyroChatMember:
    def __init__(self, user=None, status=None, **fields):
        self.user = user
        self.status = status
        for key, value in fields.items():
            setattr(self, key, value)


class _PyroDialog:
    def __init__(self, chat=None, top_message=None, **fields):
        self.chat = chat
        self.top_message = top_message
        self.unread_messages_count = fields.get(
            "unread_messages_count", 0)
        self.unread_mentions_count = fields.get(
            "unread_mentions_count", 0)


# ------------------------------------------------------------------
# filters (pyrogram.filters)
# ------------------------------------------------------------------

class _PyroFilter:
    """Composable filter: & | ~ like Pyrogram. `commands` /
    `requires_me` metadata drives routing in _dragon_collect_
    module (command registry vs event channel)."""

    def __init__(self, check, name="filter", commands=None,
                 requires_me=None, children=(), op=None):
        self._check_func = check
        self.name = name
        self._commands = tuple(commands) if commands else None
        self._requires_me = requires_me
        self._children = children
        self._op = op

    def _check(self, message):
        return bool(self._check_func(message))

    def __call__(self, client, message=None):
        # Pyrogram filter protocol: filter(client, message).
        if message is None:
            message = client
        return self._check(message)

    def commands(self):
        """Command names this filter can match, or None when it can
        also match non-command messages (then it must ride the
        event channel, not the command registry)."""
        if self._op == "and":
            found = []
            for child in self._children:
                child_commands = child._own_commands()
                if child_commands:
                    found.extend(child_commands)
            return tuple(dict.fromkeys(found)) or None
        if self._op == "or":
            found = []
            for child in self._children:
                child_commands = child.commands()
                if not child_commands:
                    return None
                found.extend(child_commands)
            return tuple(dict.fromkeys(found)) or None
        if self._op == "not":
            return None
        return self._commands

    def _own_commands(self):
        if self._op == "and":
            found = []
            for child in self._children:
                found.extend(child._own_commands())
            return found
        if self._op == "or":
            # (command a | command b) & me still only matches
            # commands; a branch that can match plain text makes
            # commands() None and the handler rides events.
            return list(self.commands() or ())
        if self._op is None:
            return list(self._commands or ())
        return []

    @property
    def requires_me(self):
        """True: only own messages; False: only others'; None:
        either. Only a plain conjunction propagates certainty."""
        if self._op == "and":
            values = [c.requires_me for c in self._children]
            if False in values:
                return False
            if True in values:
                return True
            return None
        if self._op == "not":
            inner = self._children[0].requires_me
            return None if inner is None else not inner
        if self._op == "or":
            return None
        return self._requires_me

    def __and__(self, other):
        other = _as_pyro_filter(other)
        return _PyroFilter(
            lambda m: self._check(m) and other._check(m),
            name="(%s & %s)" % (self.name, other.name),
            children=(self, other), op="and")

    def __or__(self, other):
        other = _as_pyro_filter(other)
        return _PyroFilter(
            lambda m: self._check(m) or other._check(m),
            name="(%s | %s)" % (self.name, other.name),
            children=(self, other), op="or")

    def __invert__(self):
        return _PyroFilter(
            lambda m: not self._check(m),
            name="~%s" % self.name,
            children=(self,), op="not")

    def __repr__(self):
        return "filters.%s" % self.name


def _as_pyro_filter(value):
    if isinstance(value, _PyroFilter):
        return value
    if callable(value):
        return _pyro_filter_create(value)
    raise TypeError("not a pyrogram filter: %r" % (value,))


def _pyro_filter_create(func, name=None, **kwargs):
    """filters.create(func): func(filter, client, message) in
    Pyrogram; a one-argument func(message) is accepted too."""
    try:
        params = [p for p in inspect.signature(func).parameters
                  .values()
                  if p.kind in (p.POSITIONAL_ONLY,
                                p.POSITIONAL_OR_KEYWORD)]
        arity = len(params)
    except (TypeError, ValueError):
        arity = 3
    holder = {}

    def check(message, _func=func, _arity=arity):
        if _arity >= 3:
            return _func(holder["filter"], _DRAGON_CLIENT, message)
        if _arity == 2:
            return _func(_DRAGON_CLIENT, message)
        return _func(message)

    filt = _PyroFilter(check, name=name or getattr(
        func, "__name__", "custom"))
    holder["filter"] = filt
    for key, value in kwargs.items():
        setattr(filt, key, value)
    return filt


def _pyro_command_filter(commands, prefixes=None,
                         case_sensitive=False):
    if isinstance(commands, (str, bytes)):
        commands = [commands]
    commands = [str(c).lstrip("/") for c in commands]
    if prefixes is None:
        prefixes = ["/"]
    elif isinstance(prefixes, (str, bytes)):
        prefixes = [prefixes]
    prefixes = [str(p) for p in prefixes if str(p)]

    def check(message):
        raw = message.text or message.caption or ""
        # The RCUB prefix is always accepted in addition to the
        # declared ones: utils.misc.prefix is bound at import time
        # and goes stale when the user changes the prefix without
        # reloading, while Rust dispatch already used the current
        # one. Declared prefixes still match on the event channel.
        accepted = sorted(set(prefixes) | {_PREFIX},
                          key=len, reverse=True)
        for prefix in accepted:
            if not raw.startswith(prefix):
                continue
            rest = raw[len(prefix):]
            if not rest or rest[0].isspace():
                continue
            _parts = rest.split(None, 1)
            token = _parts[0] if _parts else ""
            args = _parts[1] if len(_parts) > 1 else ""
            token = token.split("@", 1)[0]
            wanted = token if case_sensitive else token.lower()
            names = commands if case_sensitive else [
                c.lower() for c in commands]
            if wanted not in names:
                continue
            try:
                argv = _shlex.split(args)
            except ValueError:
                argv = args.split()
            message.command = [token] + argv
            return True
        return False

    return _PyroFilter(
        check, name="command(%r)" % (commands,),
        commands=tuple(c.lower() for c in commands))


def _pyro_regex_filter(pattern, flags=0):
    compiled = re.compile(pattern, flags) \
        if isinstance(pattern, (str, bytes)) else pattern

    def check(message):
        raw = message.text or message.caption or ""
        match = compiled.search(raw)
        if match:
            message.matches = [match]
            return True
        return False

    return _PyroFilter(check, name="regex(%r)" % (pattern,))


def _pyro_user_filter(users):
    if isinstance(users, (int, str)):
        users = [users]
    wanted = list(users or [])

    def check(message):
        user = message.from_user
        for item in wanted:
            if item in ("me", "self"):
                if message.outgoing or (user is not None
                                        and user.is_self):
                    return True
            elif isinstance(item, int):
                if user is not None and user.id == item:
                    return True
            elif user is not None and user.username and \
                    str(item).lstrip("@").lower() == \
                    user.username.lower():
                return True
        return False

    return _PyroFilter(check, name="user(%r)" % (wanted,))


def _pyro_chat_filter(chats):
    if isinstance(chats, (int, str)):
        chats = [chats]
    wanted = list(chats or [])

    def check(message):
        for item in wanted:
            if isinstance(item, int):
                if message.chat.id == item or \
                        _bare_from_marked(message.chat.id)[0] == \
                        abs(item):
                    return True
            elif message.chat.username and \
                    str(item).lstrip("@").lower() == \
                    message.chat.username.lower():
                return True
        return False

    return _PyroFilter(check, name="chat(%r)" % (wanted,))


def _simple_filter(name, check, requires_me=None):
    return _PyroFilter(check, name=name, requires_me=requires_me)


_PYRO_FILTERS = {
    "command": _pyro_command_filter,
    "regex": _pyro_regex_filter,
    "user": _pyro_user_filter,
    "chat": _pyro_chat_filter,
    "create": _pyro_filter_create,
    "me": _simple_filter(
        "me",
        lambda m: bool(m.outgoing) or bool(
            m.from_user is not None and m.from_user.is_self),
        requires_me=True),
    "text": _simple_filter("text", lambda m: bool(m.text)),
    "caption": _simple_filter(
        "caption", lambda m: bool(m.caption)),
    "reply": _simple_filter(
        "reply", lambda m: bool(m._event.reply_to_msg_id)),
    "private": _simple_filter(
        "private", lambda m: bool(m._event.is_private)),
    "group": _simple_filter(
        "group", lambda m: bool(m._event.is_group)),
    "channel": _simple_filter(
        "channel",
        lambda m: bool(m._event.is_channel
                       and not m._event.is_group)),
    "incoming": _simple_filter(
        "incoming", lambda m: not m.outgoing, requires_me=False),
    "outgoing": _simple_filter(
        "outgoing", lambda m: bool(m.outgoing), requires_me=True),
    "bot": _simple_filter(
        "bot",
        lambda m: bool(m.from_user is not None
                       and m.from_user.is_bot)),
    "forwarded": _simple_filter(
        "forwarded", lambda m: m._event.fwd_from is not None),
    "mentioned": _simple_filter(
        "mentioned", lambda m: bool(m.mentioned)),
    "media": _simple_filter(
        "media", lambda m: m.media is not None),
    "photo": _simple_filter("photo", lambda m: m.photo is not None),
    "document": _simple_filter(
        "document", lambda m: m.document is not None),
    "video": _simple_filter("video", lambda m: m.video is not None),
    "audio": _simple_filter("audio", lambda m: m.audio is not None),
    "voice": _simple_filter("voice", lambda m: m.voice is not None),
    "sticker": _simple_filter(
        "sticker", lambda m: m.sticker is not None),
    "animation": _simple_filter(
        "animation", lambda m: m.animation is not None),
    "video_note": _simple_filter(
        "video_note",
        lambda m: getattr(m, "video_note", None) is not None),
    "service": _simple_filter(
        "service", lambda m: m.service is not None),
    "all": _simple_filter("all", lambda m: True),
    "none": _simple_filter("none", lambda m: False),
}


# ------------------------------------------------------------------
# Client (pyrogram.Client): decorator registration + adapter over
# the sidecar _CLIENT RPC proxy. One shared instance is handed to
# handlers; constructing Client(...) in a module is accepted (the
# session arguments are meaningless under RCUB) and its methods
# delegate to the same adapter.
# ------------------------------------------------------------------

_DRAGON_PENDING = []
_DRAGON_COLLECTED = {}
_DRAGON_SEQ = [0]


def _dragon_stem_of(func):
    stem = _STATE.current_module
    if stem:
        return stem
    module_name = getattr(func, "__module__", "") or ""
    if module_name.startswith("rcub_modules.loaded."):
        return module_name.rpartition(".")[2]
    return "dragon"


def _dragon_decorator(edited, filt, group, kind="message"):
    def decorator(func):
        _DRAGON_SEQ[0] += 1
        _DRAGON_PENDING.append({
            "stem": _dragon_stem_of(func),
            "func": func,
            "filter": _as_pyro_filter(filt) if filt is not None
            else _PYRO_FILTERS["all"],
            "edited": bool(edited),
            "kind": kind,
            "group": group or 0,
            "seq": _DRAGON_SEQ[0],
        })
        return func
    return decorator


class _PyroClient:
    """pyrogram.Client adapter."""

    def __init__(self, name=None, *args, **kwargs):
        self.name = name or "rcub-dragon"
        self._session_name = name

    # -- handler registration (class or instance, Dragon style) --
    @classmethod
    def on_message(cls, filters=None, group=0):
        return _dragon_decorator(False, filters, group)

    @classmethod
    def on_edited_message(cls, filters=None, group=0):
        return _dragon_decorator(True, filters, group)

    @classmethod
    def on_callback_query(cls, filters=None, group=0):
        return _dragon_decorator(False, filters, group,
                                 kind="callback")

    @classmethod
    def on_inline_query(cls, filters=None, group=0):
        return _dragon_decorator(False, filters, group,
                                 kind="inline")

    def add_handler(self, handler, group=0):
        callback = getattr(handler, "callback", None)
        if callback is None:
            raise TypeError(
                "add_handler expects a pyrogram.handlers handler "
                "with .callback, got %r" % (handler,))
        edited = type(handler).__name__ == "EditedMessageHandler"
        kind = {"CallbackQueryHandler": "callback",
                "InlineQueryHandler": "inline"}.get(
                    type(handler).__name__, "message")
        return _dragon_decorator(
            edited, getattr(handler, "filters", None),
            group, kind=kind)(callback)

    # -- lifecycle: RCUB owns the loop/session --
    async def start(self):
        return self

    async def stop(self, *args, **kwargs):
        return self

    async def __aenter__(self):
        return self

    async def __aexit__(self, *exc):
        return False

    def run(self, *args, **kwargs):
        raise NotImplementedError(
            "Client.run() is not available in RCUB dragon compat: "
            "RCUB owns the client loop, register handlers with "
            "@Client.on_message instead")

    @property
    def is_connected(self):
        return True

    @property
    def me(self):
        if _STATE.owner_id:
            return _PyroUser(Entity(
                _STATE.owner_id, first_name="me", kind="user"))
        return None

    # -- adapter methods --
    async def get_me(self):
        return _PyroUser(await _CLIENT.get_me())

    async def send_message(self, chat_id, text, **kwargs):
        sent = await _CLIENT.send_message(
            chat_id, text, **_pyro_kwargs(kwargs))
        return _PyroMessage._from_event(sent)

    async def edit_message_text(self, chat_id, message_id, text,
                                **kwargs):
        sent = await _CLIENT.edit_message(
            chat_id, message_id, text, **_pyro_kwargs(kwargs))
        return _PyroMessage._from_event(sent)

    edit_message_caption = edit_message_text

    async def delete_messages(self, chat_id, message_ids,
                              revoke=True, **kwargs):
        if isinstance(message_ids, (int, _PyroMessage)):
            message_ids = [message_ids]
        ids = [m.id if isinstance(m, _PyroMessage) else int(m)
               for m in message_ids]
        await _CLIENT.delete_messages(chat_id, ids, revoke=revoke)
        return True

    async def get_chat(self, chat_id, **kwargs):
        return _PyroChat(await _CLIENT.get_entity(chat_id))

    async def get_users(self, user_ids, **kwargs):
        single = isinstance(user_ids, (int, str))
        ids = [user_ids] if single else list(user_ids)
        users = [_PyroUser(await _CLIENT.get_entity(item))
                 for item in ids]
        return users[0] if single else users

    async def get_messages(self, chat_id, message_ids=None,
                           **kwargs):
        single = isinstance(message_ids, int)
        result = await _CLIENT.get_messages(
            chat_id, ids=message_ids, **kwargs)
        if single:
            return _PyroMessage._from_event(result) \
                if result is not None else None
        return [_PyroMessage._from_event(m) for m in (result or [])]

    async def get_chat_history(self, chat_id, limit=0, **kwargs):
        async for event in _CLIENT.iter_messages(
                chat_id, limit=limit, **kwargs):
            yield _PyroMessage._from_event(event)

    async def _send_media(self, kind, chat_id, file, caption=None,
                          **kwargs):
        sender = getattr(_CLIENT, "send_" + kind)
        sent = await sender(chat_id, file, caption=caption or "",
                            **_pyro_kwargs(kwargs))
        if isinstance(sent, list):
            return [_PyroMessage._from_event(m) for m in sent]
        return _PyroMessage._from_event(sent)

    async def send_photo(self, chat_id, photo, caption=None,
                         **kwargs):
        return await self._send_media(
            "photo", chat_id, photo, caption, **kwargs)

    async def send_document(self, chat_id, document, caption=None,
                            **kwargs):
        return await self._send_media(
            "document", chat_id, document, caption, **kwargs)

    async def send_video(self, chat_id, video, caption=None,
                         **kwargs):
        return await self._send_media(
            "video", chat_id, video, caption, **kwargs)

    async def send_audio(self, chat_id, audio, caption=None,
                         **kwargs):
        return await self._send_media(
            "audio", chat_id, audio, caption, **kwargs)

    async def send_voice(self, chat_id, voice, caption=None,
                         **kwargs):
        return await self._send_media(
            "voice", chat_id, voice, caption, **kwargs)

    async def send_animation(self, chat_id, animation,
                             caption=None, **kwargs):
        return await self._send_media(
            "animation", chat_id, animation, caption, **kwargs)

    async def send_video_note(self, chat_id, video_note,
                              **kwargs):
        kwargs.setdefault("video_note", True)
        return await self._send_media(
            "video", chat_id, video_note, None, **kwargs)

    async def send_sticker(self, chat_id, sticker, **kwargs):
        return await self._send_media(
            "sticker", chat_id, sticker, None, **kwargs)

    async def download_media(self, message, file_name=None,
                             block=True, progress=None, **kwargs):
        if progress is not None:
            raise NotImplementedError(
                "download_media(progress=...) is not implemented "
                "in RCUB dragon compat")
        if isinstance(message, _PyroMessage):
            return await _CLIENT.download_media(
                message._event, file_name, **kwargs)
        if isinstance(message, _PyroMedia):
            return await _CLIENT.download_media(
                message._media, file_name,
                chat_id=message._chat_id,
                message_id=message._message_id, **kwargs)
        if isinstance(message, str) and \
                message.startswith("rcub:"):
            parts = message.split(":")
            if len(parts) == 5:
                return await _CLIENT.download_media(
                    int(parts[2]), file_name,
                    chat_id=int(parts[1]), **kwargs)
        return await _CLIENT.download_media(
            message, file_name, **kwargs)

    async def pin_chat_message(self, chat_id, message_id,
                               disable_notification=False,
                               both_sides=False, **kwargs):
        return bool(await _CLIENT.pin_message(
            chat_id, message_id,
            notify=not disable_notification,
            pm_oneside=both_sides))

    async def unpin_chat_message(self, chat_id, message_id,
                                 **kwargs):
        return bool(await _CLIENT.unpin_message(chat_id, message_id))

    async def send_reaction(self, chat_id, message_id,
                            reaction=None, big=False, **kwargs):
        emoji = reaction if reaction is not None \
            else kwargs.get("emoji")
        return bool(await _CLIENT.send_reaction(
            chat_id, message_id, emoji, big=big))

    async def forward_messages(self, chat_id, from_chat_id,
                               message_ids, **kwargs):
        single = isinstance(message_ids, int)
        sent = await _CLIENT.forward_messages(
            chat_id, message_ids, from_peer=from_chat_id,
            silent=bool(kwargs.get("disable_notification")))
        if single:
            return _PyroMessage._from_event(sent) \
                if sent is not None else None
        return [_PyroMessage._from_event(m) for m in (sent or [])]

    async def send_media_group(self, chat_id, media, **kwargs):
        items = []
        captions = []
        caption = kwargs.pop("caption", None)
        for item in media or []:
            file = getattr(item, "media", item)
            items.append(file)
            captions.append(getattr(item, "caption", None) or "")
            # per-item spoiler/thumb/entities ride in kwargs list
            if getattr(item, "has_spoiler", None):
                kwargs.setdefault("spoiler", True)
        if caption is None and any(captions):
            caption = captions
        sent = await _CLIENT.send_file(
            chat_id, items,
            caption=caption if caption is not None else "",
            **_pyro_kwargs(kwargs))
        if isinstance(sent, list):
            return [_PyroMessage._from_event(m) for m in sent]
        return [_PyroMessage._from_event(sent)]

    async def copy_message(self, chat_id, from_chat_id,
                           message_id, **kwargs):
        source = await self.get_messages(from_chat_id, message_id)
        if source is None:
            raise ValueError("copy_message: source not found")
        caption = kwargs.pop("caption", None)
        _spec = _pyro_kwargs(kwargs)
        if caption is None:
            # preserve entities, plain text (no HTML reparse)
            _ents = source.caption_entities or source.entities
            if _ents and "entities" not in _spec:
                _spec["entities"] = [
                    e._to_rcub() if isinstance(
                        e, _PyroMessageEntity) else e
                    for e in _ents]
            _spec["parse_mode"] = None
        if source.media is not None:
            sent = await _CLIENT.send_file(
                chat_id, source._event,
                caption=caption if caption is not None
                else (source.caption or ""), **_spec)
            return _PyroMessage._from_event(sent)
        sent = await _CLIENT.send_message(
            chat_id, caption if caption is not None
            else (source.text or ""), **_spec)
        return _PyroMessage._from_event(sent)

    async def copy_media_group(self, chat_id, from_chat_id,
                               message_id, **kwargs):
        return [await self.copy_message(
            chat_id, from_chat_id, message_id, **kwargs)]

    async def read_chat_history(self, chat_id, max_id=0, **kwargs):
        return bool(await _CLIENT.mark_read(
            chat_id, max_id=max_id or None))

    async def send_chat_action(self, chat_id, action, **kwargs):
        action_name = getattr(action, "value", action)
        return bool(await _rpc({
            "kind": "send_typing", **_peer_ref_fields(chat_id),
            "action": str(action_name)}))

    def __getattr__(self, name):
        if name.startswith("_"):
            raise AttributeError(name)
        raise AttributeError(
            "Client.%s is not implemented in RCUB dragon compat "
            "(see src/compats/dragon/README.md for the supported "
            "surface)" % name)

    def __repr__(self):
        return "Client(name=%r)" % (self.name,)


_DRAGON_CLIENT = _PyroClient()


class _PyroInputMedia:
    _kind = "document"
    def __init__(self, media, caption=None, parse_mode=None,
                 caption_entities=None, has_spoiler=None,
                 thumb=None, **kwargs):
        self.media = media
        self.caption = caption
        self.parse_mode = parse_mode
        self.caption_entities = caption_entities
        self.has_spoiler = has_spoiler
        self.thumb = thumb
        for k, v in kwargs.items():
            setattr(self, k, v)

class _PyroInputMediaPhoto(_PyroInputMedia):
    _kind = "photo"
class _PyroInputMediaDocument(_PyroInputMedia):
    _kind = "document"
class _PyroInputMediaVideo(_PyroInputMedia):
    _kind = "video"
class _PyroInputMediaAudio(_PyroInputMedia):
    _kind = "audio"
class _PyroInputMediaAnimation(_PyroInputMedia):
    _kind = "animation"


class _PyroContinuePropagation(Exception):
    pass


async def _pyro_idle():
    raise NotImplementedError(
        "pyrogram.idle() is not available in RCUB dragon compat: "
        "RCUB owns the client loop")


class _PyroMessageHandler:
    def __init__(self, callback, filters=None):
        self.callback = callback
        self.filters = filters


class _PyroEditedMessageHandler(_PyroMessageHandler):
    pass


class _PyroCallbackQueryHandler(_PyroMessageHandler):
    pass


class _PyroInlineQueryHandler(_PyroMessageHandler):
    pass


# ------------------------------------------------------------------
# utils.misc / utils.scripts / utils.db (Dragon's own utils)
# ------------------------------------------------------------------

_DRAGON_HELP_OWNERS = {}


class _ModulesHelp(dict):
    """utils.misc.modules_help: {module: {command: doc}}. The
    owner stem is remembered per key so _load_all can attribute
    the entry (and its man instance) to the file that set it and
    drop it again on a failed/repeated exec of that file."""

    def __setitem__(self, key, value):
        super().__setitem__(key, value)
        _DRAGON_HELP_OWNERS[str(key)] = _STATE.current_module

    def update(self, *args, **kwargs):
        for key, value in dict(*args, **kwargs).items():
            self[key] = value

    def setdefault(self, key, default=None):
        if key not in self:
            self[key] = default
        return self[key]

    def __ior__(self, other):
        self.update(other)
        return self

    def __delitem__(self, key):
        super().__delitem__(key)
        _DRAGON_HELP_OWNERS.pop(str(key), None)

    def pop(self, key, *args):
        _DRAGON_HELP_OWNERS.pop(str(key), None)
        return super().pop(key, *args)

    def clear(self):
        _DRAGON_HELP_OWNERS.clear()
        super().clear()


_DRAGON_MODULES_HELP = _ModulesHelp()


class _DragonMiscModule(_DragonHonestModule):
    """utils.misc with a live `prefix`: `from utils.misc import
    prefix` binds the RCUB prefix at module import time, so a
    prefix change + reload gives the new value."""

    def __getattr__(self, name):
        if name == "prefix":
            return _PREFIX
        return super().__getattr__(name)


def _dragon_import_library(name, package=None, **kwargs):
    """utils.scripts.import_library(name, package=None): import,
    pip-installing `package` (default: name) on ImportError, like
    Dragon. Framework names (pyrogram/utils/...) resolve to the
    compat packages and never reach pip."""
    top = str(name).split(".")[0]
    if top in ("pyrogram", "utils") or _is_framework_package(top):
        return importlib.import_module(name)
    try:
        return importlib.import_module(name)
    except ImportError:
        spec = package or name
        if not _pip_install([str(spec)]):
            raise
        importlib.invalidate_caches()
        return importlib.import_module(name)


def _dragon_format_exc(error=None):
    """utils.scripts.format_exc(e): traceback text for an
    exception (or the current one)."""
    if error is None:
        return traceback.format_exc()
    return "".join(traceback.format_exception(
        type(error), error, error.__traceback__))


class _DragonDb:
    """utils.db.db facade over the sidecar Database:
    db.get(owner, key, default) / db.set(owner, key, value) /
    db.remove(owner, key), db[owner] bucket. A single-argument
    get/set uses the "dragon" bucket. Values persist in the same
    .rcub_db.json as every other framework."""

    def get(self, owner, key=None, default=None):
        if key is None:
            return _DB.get("dragon", owner, default)
        return _DB.get(owner, key, default)

    def set(self, owner, key, value=object()):
        if isinstance(value, object) and type(value) is object:
            return _DB.set("dragon", owner, key)
        return _DB.set(owner, key, value)

    def remove(self, owner, key=None):
        if key is None:
            return _DB.delete("dragon", owner)
        return _DB.delete(owner, key)

    delete = remove

    def pointer(self, owner, key, default=None, item_type=None):
        return _DB.pointer(owner, key, default, item_type)

    def __getitem__(self, owner):
        return _DB[owner]

    def __setitem__(self, owner, value):
        _DB[owner] = value

    def keys(self):
        return _DB.keys()

    def save(self):
        return _DB.save()


_DRAGON_DB = _DragonDb()


def _dragon_database_class():
    class Database(_DragonDb):
        def __new__(cls, *args, **kwargs):
            return _DRAGON_DB
    return Database


# ------------------------------------------------------------------
# Collection: pending decorators + modules_help -> registrations
# and a synthetic man instance. Called from _load_all (hooks are
# looked up by name so the sidecar still loads without this file
# during development of other compats).
# ------------------------------------------------------------------

class _DragonModule(_BaseModule):
    name = "DragonModule"
    description = ""


def _dragon_reset():
    """_load_all start: a removed/renamed Dragon module must not
    leave a stale modules_help entry or pending handler behind."""
    _DRAGON_PENDING.clear()
    _DRAGON_COLLECTED.clear()
    _DRAGON_MODULES_HELP.clear()


def _dragon_discard(stem):
    """Drop everything a stem registered during an exec attempt
    (missing-import retries re-exec the file; a failed exec must
    not leak handlers/help into the next module)."""
    _DRAGON_PENDING[:] = [
        e for e in _DRAGON_PENDING if e["stem"] != stem]
    for key, owner in list(_DRAGON_HELP_OWNERS.items()):
        if owner == stem:
            _DRAGON_MODULES_HELP.pop(key, None)


def _dragon_begin_module(stem):
    _dragon_discard(stem)


def _dragon_help_docs(stem):
    """({command: doc}, display_name or None) from modules_help
    entries this stem set. Keys may carry argument hints:
    "ll [reply on photo]*" -> command "ll"."""
    docs = {}
    display = None
    for key, owner in list(_DRAGON_HELP_OWNERS.items()):
        if owner != stem:
            continue
        if display is None:
            display = key
        value = _DRAGON_MODULES_HELP.get(key)
        if isinstance(value, dict):
            for cmd_key, doc in value.items():
                token = str(cmd_key).strip().split()
                if token:
                    docs[token[0].lower()] = str(doc or "")
    return docs, display


def _dragon_wrapper(entry):
    func = entry["func"]
    filt = entry["filter"]

    async def handler(event, _func=func, _filter=filt):
        message = _PyroMessage._from_event(event)
        await message._prefetch_reply()
        if not _filter._check(message):
            return
        await _maybe_await(_func(_DRAGON_CLIENT, message))

    handler.__name__ = getattr(func, "__name__", "handler")
    return handler


def _dragon_collect_module(module, stem):
    """Register this stem's pending Dragon handlers and return its
    synthetic instance (man entry), or None when the file is not
    a Dragon module. Idempotent within one load: a second call
    after lifecycle registers handlers decorated in on_load into
    the same instance."""
    entries = [e for e in _DRAGON_PENDING if e["stem"] == stem]
    _DRAGON_PENDING[:] = [
        e for e in _DRAGON_PENDING if e["stem"] != stem]
    docs, display = _dragon_help_docs(stem)
    instance = _DRAGON_COLLECTED.get(stem)
    if instance is None:
        if not entries and display is None:
            return None
        display = display or stem
        cls = type(display, (_DragonModule,), {
            "name": display,
            "description": "",
            "__module__": getattr(module, "__name__", stem),
        })
        instance = cls()
        instance.name = display
        instance._rcub_stem = stem
        instance._rcub_framework = "dragon"
        instance.description = ""
        author = getattr(module, "__author__", None)
        if isinstance(author, str) and author:
            instance.author = author
        version = getattr(module, "__version__", None)
        if isinstance(version, (str, int, float)):
            instance.version = str(version)
        instance._dragon_help = dict(docs)
        _DRAGON_COLLECTED[stem] = instance
    else:
        display = instance.name
        instance._dragon_help.update(docs)
    for entry in sorted(entries,
                        key=lambda e: (e["group"], e["seq"])):
        if entry.get("kind") == "callback":
            func, filt = entry["func"], entry["filter"]

            async def _cb(event, data=None, _func=func,
                          _filter=filt):
                query = _PyroCallbackQuery(
                    from_user=_PyroUser(Entity(
                        event.sender_id, kind="user"))
                    if event.sender_id else None,
                    message=_PyroMessage._from_event(event),
                    data=data if data is not None
                    else getattr(event, "data", None),
                    inline_message_id=getattr(
                        event, "inline_message_id", None),
                    _event=event)
                if not _filter._check(query):
                    return
                await _maybe_await(_func(_DRAGON_CLIENT, query))

            _STATE.callback_handlers.append({
                "handler": _cb, "module": display,
                "pattern": None,
                "name": getattr(func, "__name__", "callback"),
                "security": 0})
            continue
        if entry.get("kind") == "inline":
            func, filt = entry["func"], entry["filter"]

            async def _iq(event, _func=func, _filter=filt):
                query = _PyroInlineQuery(
                    from_user=_PyroUser(Entity(
                        event.sender_id, kind="user"))
                    if event.sender_id else None,
                    query=event.text or "", _event=event)
                if not _filter._check(query):
                    return
                await _maybe_await(_func(_DRAGON_CLIENT, query))

            existing = _STATE.inline_handlers.get("")
            if existing is not None:
                prev = existing["handler"]

                async def _chained(event, _prev=prev, _iq=_iq):
                    await _prev(event)
                    await _iq(event)

                existing["handler"] = _chained
            else:
                _STATE.inline_handlers[""] = {
                    "handler": _iq, "module": display,
                    "name": getattr(func, "__name__", "inline"),
                    "security": 0}
            continue
        wrapper = _dragon_wrapper(entry)
        filt = entry["filter"]
        commands = filt.commands()
        if commands and not entry["edited"] \
                and filt.requires_me is not False:
            for command in commands:
                doc = docs.get(command, "")
                meta = {"doc": doc, "doc_ru": doc, "doc_en": doc} \
                    if doc else {}
                _register_command(command, wrapper, display, meta,
                                  stem=stem)
        else:
            def check(event, _filter=filt):
                return _filter._check(
                    _PyroMessage._from_event(event))

            _register_event_handler(
                wrapper,
                "messageedited" if entry["edited"]
                else "newmessage",
                {"func": check}, display,
                "%s#%d" % (getattr(entry["func"], "__name__",
                                   "handler"), entry["seq"]))
    return instance


# ------------------------------------------------------------------
# Registration
# ------------------------------------------------------------------

def register_dragon_compat(shared):
    # pyrogram.errors: aliases of the sidecar RPC error classes,
    # so `except FloodWait` catches what the RPC layer raises.
    if not hasattr(FloodWaitError, "value"):
        FloodWaitError.value = property(
            lambda self: getattr(self, "seconds", 0))
    errors = {
        "RPCError": RPCError,
        "FloodWait": FloodWaitError,
        "SlowmodeWait": _rpc_error_class("SlowModeWaitError"),
        "MessageNotModified": _rpc_error_class(
            "MessageNotModifiedError"),
        "MessageIdInvalid": _rpc_error_class(
            "MessageIdInvalidError"),
        "PeerIdInvalid": _rpc_error_class("PeerIdInvalidError"),
        "ChatIdInvalid": _rpc_error_class("ChatIdInvalidError"),
        "UserIdInvalid": _rpc_error_class("UserIdInvalidError"),
        "ChatWriteForbidden": _rpc_error_class(
            "ChatWriteForbiddenError"),
        "ChannelPrivate": _rpc_error_class("ChannelPrivateError"),
        "UserNotParticipant": _rpc_error_class(
            "UserNotParticipantError"),
        "ChatAdminRequired": _rpc_error_class(
            "ChatAdminRequiredError"),
        "UsernameNotOccupied": _rpc_error_class(
            "UsernameNotOccupiedError"),
        "UsernameInvalid": _rpc_error_class(
            "UsernameInvalidError"),
        "UsernameOccupied": _rpc_error_class(
            "UsernameOccupiedError"),
        "BotMethodInvalid": _rpc_error_class(
            "BotMethodInvalidError"),
        "FileReferenceExpired": _rpc_error_class(
            "FileReferenceExpiredError"),
        "MediaEmpty": _rpc_error_class("MediaEmptyError"),
    }

    types_mod = _dragon_make_module(
        "pyrogram.types", package=True,
        Message=_PyroMessage, User=_PyroUser, Chat=_PyroChat,
        Photo=_PyroPhoto, Document=_PyroDocument, Video=_PyroVideo,
        Audio=_PyroAudio, Voice=_PyroVoice, Sticker=_PyroSticker,
        Animation=_PyroAnimation, VideoNote=_PyroVideoNote,
        MessageEntity=_PyroMessageEntity,
        InlineKeyboardButton=_PyroInlineKeyboardButton,
        InlineKeyboardMarkup=_PyroInlineKeyboardMarkup,
        KeyboardButton=_PyroKeyboardButton,
        ReplyKeyboardMarkup=_PyroReplyKeyboardMarkup,
        ReplyKeyboardRemove=_PyroReplyKeyboardRemove,
        ForceReply=_PyroForceReply, WebAppInfo=_PyroWebAppInfo,
        LoginUrl=_PyroLoginUrl, CallbackGame=_PyroCallbackGame,
        LinkPreviewOptions=_PyroLinkPreviewOptions,
        ReplyParameters=_PyroReplyParameters,
        InputMediaPhoto=_PyroInputMediaPhoto,
        InputMediaDocument=_PyroInputMediaDocument,
        InputMediaVideo=_PyroInputMediaVideo,
        InputMediaAudio=_PyroInputMediaAudio,
        InputMediaAnimation=_PyroInputMediaAnimation,
        InputMedia=_PyroInputMedia,
        CallbackQuery=_PyroCallbackQuery,
        InlineQuery=_PyroInlineQuery, ChatMember=_PyroChatMember,
        Dialog=_PyroDialog)
    filters_mod = _dragon_make_module(
        "pyrogram.filters", **_PYRO_FILTERS)
    enums_mod = _dragon_make_module(
        "pyrogram.enums",
        ParseMode=_PyroParseMode, ChatType=_PyroChatType,
        MessageEntityType=_PyroMessageEntityType,
        MessageMediaType=_PyroMessageMediaType,
        ChatMemberStatus=_PyroChatMemberStatus,
        UserStatus=_PyroUserStatus)
    errors_mod = _dragon_make_module("pyrogram.errors", **errors)
    handlers_mod = _dragon_make_module(
        "pyrogram.handlers",
        MessageHandler=_PyroMessageHandler,
        EditedMessageHandler=_PyroEditedMessageHandler,
        CallbackQueryHandler=_PyroCallbackQueryHandler,
        InlineQueryHandler=_PyroInlineQueryHandler)
    _dragon_make_module(
        "pyrogram", package=True,
        Client=_PyroClient, filters=filters_mod, types=types_mod,
        enums=enums_mod, errors=errors_mod, handlers=handlers_mod,
        idle=_pyro_idle, StopPropagation=StopPropagation,
        ContinuePropagation=_PyroContinuePropagation,
        __version__="2.0.106+rcub-dragon-compat")

    # Dragon's own utils package (top-level, as in Dragon-Userbot).
    _dragon_make_module("utils", package=True)
    misc_mod = _DragonMiscModule("utils.misc")
    misc_mod.__file__ = "<rcub_sidecar utils.misc>"
    misc_mod.__package__ = "utils"
    misc_mod.modules_help = _DRAGON_MODULES_HELP
    sys.modules["utils.misc"] = misc_mod
    sys.modules["utils"].misc = misc_mod
    _dragon_make_module(
        "utils.scripts",
        import_library=_dragon_import_library,
        format_exc=_dragon_format_exc)
    _dragon_make_module(
        "utils.db", db=_DRAGON_DB,
        Database=_dragon_database_class())

    shared["dragon.client"] = _DRAGON_CLIENT
    shared["dragon.modules_help"] = _DRAGON_MODULES_HELP
