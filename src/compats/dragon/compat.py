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
# event channel, on_edited_message the messageedited channel,
# on_raw_update the raw channel. modules_help gives the module
# its man entry: _dragon_collect_module (called from _load_all)
# builds a synthetic _BaseModule instance for a class-less file,
# named after the modules_help key, framework="dragon", command
# docs from modules_help values.
#
# Raw MTProto: pyrogram.raw.functions.* objects are forwarded to
# the Rust raw-action RPC (kind="raw", request="<Name>Request"),
# the same channel Telethon-shaped raw requests use. Functions
# with no Rust arm raise NotImplementedError naming the function
# instead of faking a result. See README.md for the exact limits.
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

class _PyroParseMode(str, _enum.Enum):
    DEFAULT = "default"
    MARKDOWN = "markdown"
    HTML = "html"
    DISABLED = "disabled"


class _PyroChatType(str, _enum.Enum):
    PRIVATE = "private"
    BOT = "bot"
    GROUP = "group"
    SUPERGROUP = "supergroup"
    CHANNEL = "channel"


class _PyroMessageEntityType(str, _enum.Enum):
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


class _PyroMessageMediaType(str, _enum.Enum):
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


class _PyroChatMemberStatus(str, _enum.Enum):
    OWNER = "creator"
    ADMINISTRATOR = "administrator"
    MEMBER = "member"
    RESTRICTED = "restricted"
    LEFT = "left"
    BANNED = "kicked"


class _PyroUserStatus(str, _enum.Enum):
    ONLINE = "online"
    OFFLINE = "offline"
    RECENTLY = "recently"
    LAST_WEEK = "within_week"
    LAST_MONTH = "within_month"
    LONG_AGO = "long_ago"


class _PyroChatMembersFilter(str, _enum.Enum):
    SEARCH = "search"
    ADMINISTRATORS = "administrators"
    BOTS = "bots"
    BANNED = "banned"
    RESTRICTED = "restricted"
    MENTIONS = "mentions"


class _PyroMessagesFilter(str, _enum.Enum):
    EMPTY = "empty"
    PHOTO = "photos"
    VIDEO = "video"
    PHOTO_VIDEO = "photo_video"
    DOCUMENT = "document"
    URL = "url"
    GIF = "gif"
    VOICE = "voice"
    MUSIC = "music"
    CHAT_PHOTO = "chat_photos"
    PHONE_CALL = "phone_calls"
    ROUNDED = "round_video"
    ROUNDED_VIDEO = "round_video"
    MENTION = "mentions"
    GEO = "geo"
    CONTACT = "contacts"
    PINNED = "pinned"


class _PyroChatAction(str, _enum.Enum):
    TYPING = "typing"
    UPLOAD_PHOTO = "upload_photo"
    RECORD_VIDEO = "record_video"
    UPLOAD_VIDEO = "upload_video"
    RECORD_AUDIO = "record_audio"
    UPLOAD_AUDIO = "upload_audio"
    UPLOAD_DOCUMENT = "upload_document"
    FIND_LOCATION = "geo"
    RECORD_VIDEO_NOTE = "record_round"
    UPLOAD_VIDEO_NOTE = "upload_round"
    CHOOSE_CONTACT = "choose_contact"
    PLAYING = "play_game"
    SPEAKING = "speaking"
    CHOOSE_STICKER = "choose_sticker"
    CANCEL = "cancel"


class _PyroStr(str):
    """pyrogram.types.Str: message text/caption with .markdown /
    .html renderings. The renderings come from the sidecar event
    (markdown_text/html_text) when present; otherwise they fall
    back to the plain text instead of inventing markup."""

    def __new__(cls, value="", markdown=None, html=None):
        obj = super().__new__(cls, value or "")
        obj._markdown = markdown
        obj._html = html
        return obj

    @property
    def markdown(self):
        return self._markdown if self._markdown is not None \
            else str(self)

    @property
    def html(self):
        return self._html if self._html is not None else str(self)


class _PyroObject:
    """pyrogram.types.object.Object base."""

    def __init__(self, client=None):
        self._client = client

    def __repr__(self):
        fields = ", ".join(
            "%s=%r" % (k, v) for k, v in vars(self).items()
            if not k.startswith("_"))
        return "%s(%s)" % (type(self).__name__, fields)

    __str__ = __repr__


class _PyroList(list):
    """pyrogram.types.List."""

    def __str__(self):
        return "[%s]" % ", ".join(repr(item) for item in self)


def _banned_rights_value(rights, *names):
    """Read one banned-right flag from a ChatBannedRights-like
    object/dict (sidecar class, raw type or plain dict)."""
    if rights is None:
        return None
    for name in names:
        if isinstance(rights, dict):
            if name in rights and rights[name] is not None:
                return bool(rights[name])
        else:
            value = getattr(rights, name, None)
            if value is not None:
                return bool(value)
    return None


class _PyroChatPermissions(_PyroObject):
    """pyrogram.types.ChatPermissions (allowed-flags form)."""

    _fields = ("can_send_messages", "can_send_media_messages",
               "can_send_other_messages", "can_send_polls",
               "can_add_web_page_previews", "can_change_info",
               "can_invite_users", "can_pin_messages")

    def __init__(self, can_send_messages=None,
                 can_send_media_messages=None,
                 can_send_other_messages=None,
                 can_send_polls=None,
                 can_add_web_page_previews=None,
                 can_change_info=None, can_invite_users=None,
                 can_pin_messages=None, **fields):
        super().__init__(fields.get("client"))
        self.can_send_messages = can_send_messages
        self.can_send_media_messages = can_send_media_messages
        self.can_send_other_messages = can_send_other_messages
        self.can_send_polls = can_send_polls
        self.can_add_web_page_previews = can_add_web_page_previews
        self.can_change_info = can_change_info
        self.can_invite_users = can_invite_users
        self.can_pin_messages = can_pin_messages

    @classmethod
    def _parse(cls, banned_rights):
        """ChatBannedRights (raw/sidecar/dict) -> ChatPermissions,
        like pyrogram's _parse. None in -> None out."""
        if banned_rights is None:
            return None
        if isinstance(banned_rights, cls):
            return banned_rights

        def allowed(*names):
            banned = _banned_rights_value(banned_rights, *names)
            return None if banned is None else not banned

        return cls(
            can_send_messages=allowed("send_messages", "send_plain"),
            can_send_media_messages=allowed(
                "send_media", "send_photos", "send_videos",
                "send_docs", "send_audios", "send_voices",
                "send_roundvideos"),
            can_send_other_messages=allowed(
                "send_stickers", "send_gifs", "send_games",
                "send_inline"),
            can_send_polls=allowed("send_polls"),
            can_add_web_page_previews=allowed("embed_links"),
            can_change_info=allowed("change_info"),
            can_invite_users=allowed("invite_users"),
            can_pin_messages=allowed("pin_messages"))

    def _allowed_flags(self):
        """Telethon-style allowed flags for _CLIENT.edit_permissions
        (banned_rights keys; the sidecar inverts booleans)."""
        media = self.can_send_media_messages
        other = self.can_send_other_messages
        return {
            "send_messages": bool(self.can_send_messages),
            "send_plain": bool(self.can_send_messages),
            "send_media": bool(media),
            "send_photos": bool(media),
            "send_videos": bool(media),
            "send_roundvideos": bool(media),
            "send_audios": bool(media),
            "send_voices": bool(media),
            "send_docs": bool(media),
            "send_stickers": bool(other),
            "send_gifs": bool(other),
            "send_games": bool(other),
            "send_inline": bool(other),
            "send_polls": bool(self.can_send_polls),
            "embed_links": bool(self.can_add_web_page_previews),
            "change_info": bool(self.can_change_info),
            "invite_users": bool(self.can_invite_users),
            "pin_messages": bool(self.can_pin_messages),
            "send_reactions": bool(self.can_send_messages),
        }

    def _banned_rights_dict(self):
        return {key: not value
                for key, value in self._allowed_flags().items()}


class _PyroChatPrivileges(_PyroObject):
    """pyrogram.types.ChatPrivileges (admin rights)."""

    _fields = ("is_anonymous", "can_manage_chat",
               "can_delete_messages", "can_manage_video_chats",
               "can_restrict_members", "can_promote_members",
               "can_change_info", "can_invite_users",
               "can_post_messages", "can_edit_messages",
               "can_pin_messages", "can_manage_topics",
               "can_post_stories", "can_edit_stories",
               "can_delete_stories")

    def __init__(self, is_anonymous=None, can_manage_chat=None,
                 can_delete_messages=None,
                 can_manage_video_chats=None,
                 can_restrict_members=None,
                 can_promote_members=None, can_change_info=None,
                 can_invite_users=None, can_post_messages=None,
                 can_edit_messages=None, can_pin_messages=None,
                 can_manage_topics=None, can_post_stories=None,
                 can_edit_stories=None, can_delete_stories=None,
                 **fields):
        super().__init__(fields.get("client"))
        self.is_anonymous = is_anonymous
        self.can_manage_chat = can_manage_chat
        self.can_delete_messages = can_delete_messages
        self.can_manage_video_chats = can_manage_video_chats
        self.can_restrict_members = can_restrict_members
        self.can_promote_members = can_promote_members
        self.can_change_info = can_change_info
        self.can_invite_users = can_invite_users
        self.can_post_messages = can_post_messages
        self.can_edit_messages = can_edit_messages
        self.can_pin_messages = can_pin_messages
        self.can_manage_topics = can_manage_topics
        self.can_post_stories = can_post_stories
        self.can_edit_stories = can_edit_stories
        self.can_delete_stories = can_delete_stories

    @classmethod
    def _parse(cls, admin_rights):
        if admin_rights is None:
            return None
        if isinstance(admin_rights, cls):
            return admin_rights

        def flag(*names):
            return _banned_rights_value(admin_rights, *names)

        return cls(
            is_anonymous=flag("anonymous"),
            can_manage_chat=flag("other"),
            can_delete_messages=flag("delete_messages"),
            can_manage_video_chats=flag("manage_call"),
            can_restrict_members=flag("ban_users"),
            can_promote_members=flag("add_admins"),
            can_change_info=flag("change_info"),
            can_invite_users=flag("invite_users"),
            can_post_messages=flag("post_messages"),
            can_edit_messages=flag("edit_messages"),
            can_pin_messages=flag("pin_messages"),
            can_manage_topics=flag("manage_topics"),
            can_post_stories=flag("post_stories"),
            can_edit_stories=flag("edit_stories"),
            can_delete_stories=flag("delete_stories"))

    def _admin_rights_dict(self):
        return {
            "anonymous": bool(self.is_anonymous),
            "other": bool(self.can_manage_chat),
            "delete_messages": bool(self.can_delete_messages),
            "manage_call": bool(self.can_manage_video_chats),
            "ban_users": bool(self.can_restrict_members),
            "add_admins": bool(self.can_promote_members),
            "change_info": bool(self.can_change_info),
            "invite_users": bool(self.can_invite_users),
            "post_messages": bool(self.can_post_messages),
            "edit_messages": bool(self.can_edit_messages),
            "pin_messages": bool(self.can_pin_messages),
            "manage_topics": bool(self.can_manage_topics),
            "post_stories": bool(self.can_post_stories),
            "edit_stories": bool(self.can_edit_stories),
            "delete_stories": bool(self.can_delete_stories),
        }

    def _any(self):
        return any(getattr(self, field)
                   for field in self._fields)


class _PyroChatPhoto(_PyroObject):
    """pyrogram.types.ChatPhoto."""

    def __init__(self, small_file_id=None, big_file_id=None,
                 small_photo_unique_id=None,
                 big_photo_unique_id=None, **fields):
        super().__init__(fields.get("client"))
        self.small_file_id = small_file_id
        self.big_file_id = big_file_id
        self.small_photo_unique_id = small_photo_unique_id
        self.big_photo_unique_id = big_photo_unique_id
        self.dc_id = fields.get("dc_id")

    @classmethod
    def _parse(cls, client, photo, peer_id=None, access_hash=0):
        if not photo:
            return None
        if isinstance(photo, cls):
            return photo
        if isinstance(photo, dict):
            return cls(
                small_file_id=photo.get("small_file_id")
                or photo.get("photo_id") or photo.get("id"),
                big_file_id=photo.get("big_file_id")
                or photo.get("photo_id") or photo.get("id"),
                dc_id=photo.get("dc_id"))
        photo_id = getattr(photo, "photo_id", None) \
            or getattr(photo, "id", None)
        return cls(small_file_id=photo_id, big_file_id=photo_id,
                   dc_id=getattr(photo, "dc_id", None))


class _PyroRestriction(_PyroObject):
    """pyrogram.types.Restriction."""

    def __init__(self, platform=None, reason=None, text=None,
                 **fields):
        super().__init__(fields.get("client"))
        self.platform = platform
        self.reason = reason
        self.text = text

    @classmethod
    def _parse(cls, restriction):
        if restriction is None:
            return None
        if isinstance(restriction, cls):
            return restriction
        if isinstance(restriction, dict):
            return cls(platform=restriction.get("platform"),
                       reason=restriction.get("reason"),
                       text=restriction.get("text"))
        return cls(
            platform=getattr(restriction, "platform", None),
            reason=getattr(restriction, "reason", None),
            text=getattr(restriction, "text", None))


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
        self.photo = _PyroChatPhoto._parse(
            None, getattr(entity, "photo", None), entity.id,
            getattr(entity, "access_hash", 0))
        self.status = None
        self.emoji_status = None
        self.is_support = bool(getattr(entity, "support", False))
        self.access_hash = getattr(entity, "access_hash", None)
        self.restrictions = _PyroList(
            _PyroRestriction._parse(item)
            for item in (getattr(entity, "restriction_reason", None)
                         or [])) or None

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
        self.is_support = bool(getattr(entity, "support", False))
        self.title = entity.title or None
        self.username = entity.username
        self.first_name = entity.first_name or None
        self.last_name = entity.last_name or None
        self.photo = _PyroChatPhoto._parse(
            None, getattr(entity, "photo", None), entity.chat_id,
            getattr(entity, "access_hash", 0))
        self.description = getattr(entity, "about", None)
        self.bio = self.description
        self.members_count = entity.participants_count
        self.dc_id = getattr(entity, "dc_id", None)
        self.has_protected_content = getattr(
            entity, "noforwards", None)
        self.access_hash = getattr(entity, "access_hash", None)
        self.invite_link = getattr(entity, "invite_link", None)
        self.pinned_message = None
        self.sticker_set_name = getattr(
            entity, "sticker_set_name", None)
        self.can_set_sticker_set = getattr(
            entity, "can_set_sticker_set", None)
        self.restrictions = _PyroList(
            _PyroRestriction._parse(item)
            for item in (getattr(entity, "restriction_reason", None)
                         or [])) or None
        self.distance = None
        self.send_as_chat = None
        self.available_reactions = None
        self.is_admin = bool(getattr(entity, "admin_rights", None)) \
            or self.is_creator
        self.deactivated = bool(getattr(entity, "deactivated", False))
        self._permissions = fields.get("permissions")

    @property
    def mention(self):
        return self._entity.mention

    @property
    def permissions(self):
        """ChatPermissions from the entity's default_banned_rights
        when Rust provided them; otherwise Telegram's usual
        defaults for a group (the entity JSON does not carry
        default rights for message chats, so this is a documented
        approximation, not a fetched value)."""
        if self._permissions is not None:
            return self._permissions
        parsed = _PyroChatPermissions._parse(
            getattr(self._entity, "default_banned_rights", None))
        if parsed is not None:
            return parsed
        if self.type in (_PyroChatType.GROUP,
                         _PyroChatType.SUPERGROUP):
            return _PyroChatPermissions(
                can_send_messages=True,
                can_send_media_messages=True,
                can_send_other_messages=True,
                can_send_polls=True,
                can_add_web_page_previews=True,
                can_change_info=False, can_invite_users=True,
                can_pin_messages=False)
        return None

    @permissions.setter
    def permissions(self, value):
        self._permissions = value

    @property
    def linked_chat(self):
        linked_id = getattr(self._entity, "linked_chat_id", None) \
            or getattr(self._entity, "linked_chat", None)
        if not linked_id:
            return None
        if isinstance(linked_id, _PyroChat):
            return linked_id
        return _PyroChat(chat_type=_PyroChatType.CHANNEL,
                         id=int(linked_id))

    async def ban_member(self, user_id, until_date=None,
                         revoke_messages=False):
        return await _DRAGON_CLIENT.ban_chat_member(
            self.id, user_id, until_date=until_date,
            revoke_messages=revoke_messages)

    async def unban_member(self, user_id, only_if_banned=False):
        return await _DRAGON_CLIENT.unban_chat_member(
            self.id, user_id, only_if_banned=only_if_banned)

    async def restrict_member(self, user_id, permissions=None,
                              until_date=None):
        return await _DRAGON_CLIENT.restrict_chat_member(
            self.id, user_id, permissions, until_date=until_date)

    async def promote_member(self, user_id, privileges=None,
                             **kwargs):
        return await _DRAGON_CLIENT.promote_chat_member(
            self.id, user_id, privileges=privileges, **kwargs)

    async def get_member(self, user_id):
        return await _DRAGON_CLIENT.get_chat_member(self.id, user_id)

    async def get_members(self, limit=0, filter=None, query=""):
        async for member in _DRAGON_CLIENT.get_chat_members(
                self.id, limit=limit, filter=filter, query=query):
            yield member

    async def set_permissions(self, permissions):
        return await _DRAGON_CLIENT.set_chat_permissions(
            self.id, permissions)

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
        elif getattr(chat_entity, "megagroup", False) or (
                event.is_group
                and getattr(chat_entity, "kind", None) == "channel"):
            chat_type = _PyroChatType.SUPERGROUP
        elif event.is_group:
            chat_type = _PyroChatType.GROUP
        elif event.is_channel:
            chat_type = _PyroChatType.CHANNEL
        else:
            chat_type = None
        self.chat = _PyroChat(chat_entity, chat_type=chat_type)
        sender = event.sender
        sender_kind = getattr(sender, "kind", None)
        if sender_kind in ("channel", "chat") and sender is not None \
                and sender.id:
            # Sent as a chat: channel post, anonymous admin or
            # linked-channel message (pyrogram sender_chat).
            self.from_user = None
            self.sender_chat = self.chat \
                if sender.chat_id == event.chat_id \
                else _PyroChat(sender)
        elif event.is_channel and not event.is_group \
                and not event.outgoing:
            self.from_user = None
            self.sender_chat = self.chat
        else:
            self.from_user = _PyroUser(sender) \
                if sender is not None and sender.id else None
            self.sender_chat = None
        # text / caption / entities
        raw = event.text or ""
        wrapped = _PyroStr(
            raw, markdown=getattr(event, "markdown_text", None),
            html=getattr(event, "html_text", None)) if raw else None
        _caption_kinds = ("photo", "document", "video", "audio",
                          "voice", "animation", "gif", "video_note")
        if event.media is not None and event.media.kind in \
                _caption_kinds:
            self.text = None
            self.caption = wrapped
        else:
            self.text = wrapped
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
                _poll_media = event.media
                self.poll = _PyroPoll(
                    id=getattr(_poll_media, "id", None),
                    question=getattr(_poll_media, "question", None)
                    or getattr(_poll_media, "title", None) or "",
                    options=getattr(_poll_media, "options", None)
                    or [],
                    total_voter_count=getattr(
                        _poll_media, "total_voter_count", 0) or 0,
                    is_closed=bool(getattr(
                        _poll_media, "is_closed", False)),
                    is_anonymous=bool(getattr(
                        _poll_media, "is_anonymous", True)),
                    type=getattr(_poll_media, "poll_type", None)
                    or getattr(_poll_media, "type", None))
            elif _mk in ("geo", "location"):
                self.location = event.media
            elif _mk == "contact":
                self.contact = event.media
            elif _mk == "dice":
                self.dice = event.media
        self.service = None
        self.new_chat_members = None
        self.left_chat_member = None
        _action_users = []
        for _item in (getattr(event, "users", None) or []):
            if isinstance(_item, int):
                _action_users.append(_PyroUser(Entity(
                    _item, kind="user")))
            elif getattr(_item, "id", None):
                _action_users.append(_PyroUser(_item))
        if getattr(event, "user_joined", False) and _action_users:
            self.new_chat_members = _action_users
        if getattr(event, "user_left", False) and _action_users:
            self.left_chat_member = _action_users[0]
        self.new_chat_title = event.new_title
        self.new_chat_photo = None
        self.pinned_message = None
        self.via_bot = _PyroUser(Entity(
            event.via_bot_id, kind="user", bot=True)) \
            if getattr(event, "via_bot_id", None) else None
        self.forward_from = None
        self.forward_from_chat = None
        self.forward_date = None
        _fwd = getattr(event, "fwd_from", None)
        if _fwd is not None:
            self.forward_date = getattr(_fwd, "date", None)
            _fwd_from_id = getattr(_fwd, "from_id", None)
            _fwd_id = getattr(_fwd_from_id, "user_id", None) \
                or getattr(_fwd_from_id, "channel_id", None)
            if _fwd_id:
                if getattr(_fwd_from_id, "channel_id", None):
                    self.forward_from_chat = _PyroChat(
                        chat_type=_PyroChatType.CHANNEL,
                        id=-1000000000000 - int(_fwd_id))
                else:
                    self.forward_from = _PyroUser(Entity(
                        int(_fwd_id), kind="user"))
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
    def reply_to_message_id(self):
        return self._event.reply_to_msg_id or None

    def continue_propagation(self):
        raise _PyroContinuePropagation()

    def stop_propagation(self):
        raise StopPropagation()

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


class _PyroChatMember(_PyroObject):
    def __init__(self, user=None, status=None, **fields):
        super().__init__(fields.pop("client", None))
        self.user = user
        self.status = status or _PyroChatMemberStatus.MEMBER
        self.custom_title = fields.pop("custom_title", None)
        self.until_date = fields.pop("until_date", None)
        self.joined_date = fields.pop("joined_date", None)
        self.invited_by = fields.pop("invited_by", None)
        self.promoted_by = fields.pop("promoted_by", None)
        self.restricted_by = fields.pop("restricted_by", None)
        self.is_member = fields.pop("is_member", None)
        self.privileges = fields.pop("privileges", None)
        self.permissions = fields.pop("permissions", None)
        for key, value in fields.items():
            setattr(self, key, value)


class _PyroDialog(_PyroObject):
    def __init__(self, chat=None, top_message=None, **fields):
        super().__init__(fields.pop("client", None))
        self.chat = chat
        self.top_message = top_message
        self.unread_messages_count = fields.get(
            "unread_messages_count", 0)
        self.unread_mentions_count = fields.get(
            "unread_mentions_count", 0)
        self.unread_reactions_count = fields.get(
            "unread_reactions_count", 0)
        self.unread_mark = fields.get("unread_mark", False)
        self.is_pinned = fields.get("is_pinned", False)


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
        """Sync check for the sidecar event pre-filter. An async
        leaf (filters.create with an async func) cannot be awaited
        here, so it passes the pre-filter and the handler wrapper
        re-checks with _check_async before running user code."""
        if self._op == "and":
            return all(child._check(message)
                       for child in self._children)
        if self._op == "or":
            return any(child._check(message)
                       for child in self._children)
        if self._op == "not":
            child = self._children[0]
            if child._has_async_leaf():
                return True
            return not child._check(message)
        result = self._check_func(message)
        if inspect.isawaitable(result):
            result.close() if hasattr(result, "close") else None
            return True
        return bool(result)

    def _has_async_leaf(self):
        if self._op in ("and", "or", "not"):
            return any(child._has_async_leaf()
                       for child in self._children)
        return bool(getattr(self, "_is_async", False))

    async def _check_async(self, message):
        if self._op == "and":
            for child in self._children:
                if not await child._check_async(message):
                    return False
            return True
        if self._op == "or":
            for child in self._children:
                if await child._check_async(message):
                    return True
            return False
        if self._op == "not":
            return not await self._children[0]._check_async(message)
        result = self._check_func(message)
        if inspect.isawaitable(result):
            result = await result
        return bool(result)

    def __call__(self, client, message=None):
        # Pyrogram filter protocol: filter(client, message).
        # Async filters return a coroutine, like pyrogram.
        if message is None:
            message = client
        if self._has_async_leaf():
            return self._check_async(message)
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
    filt._is_async = inspect.iscoroutinefunction(func)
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
    "new_chat_members": _simple_filter(
        "new_chat_members",
        lambda m: bool(getattr(m, "new_chat_members", None))),
    "left_chat_member": _simple_filter(
        "left_chat_member",
        lambda m: getattr(m, "left_chat_member", None) is not None),
    "pinned_message": _simple_filter(
        "pinned_message",
        lambda m: getattr(m, "pinned_message", None) is not None
        or bool(getattr(m._event, "pinned", False))),
    "via_bot": _simple_filter(
        "via_bot",
        lambda m: getattr(m, "via_bot", None) is not None),
    "sender_chat": _simple_filter(
        "sender_chat",
        lambda m: getattr(m, "sender_chat", None) is not None),
    "forwarded_from": _simple_filter(
        "forwarded_from",
        lambda m: getattr(m, "forward_from", None) is not None
        or getattr(m, "forward_from_chat", None) is not None),
    "all": _simple_filter("all", lambda m: True),
    "none": _simple_filter("none", lambda m: False),
}


# ------------------------------------------------------------------
# Raw MTProto (pyrogram.raw): function objects are forwarded to
# the Rust raw-action RPC (kind="raw"), the same channel the
# Telethon-shaped raw requests use. Result dicts come back via
# the sidecar _raw_result and are re-shaped into pyrogram raw
# types below. Functions without a Rust arm raise
# NotImplementedError naming the function (see Client.invoke).
# ------------------------------------------------------------------

class _PyroRawObject:
    """pyrogram.raw.types.* base: field kwargs as attributes,
    dict-style access (sessionkiller does auth["hash"])."""

    _fields = ()
    _tl_name = "RawObject"

    def __init__(self, *args, **kwargs):
        provided = {}
        for index, field in enumerate(self._fields):
            if index < len(args):
                provided[field] = args[index]
        provided.update(kwargs)
        self._provided = provided
        for field in self._fields:
            setattr(self, field, provided.get(field))
        for key, value in provided.items():
            if key not in self._fields:
                setattr(self, key, value)

    def __getitem__(self, key):
        return getattr(self, key)

    def __setitem__(self, key, value):
        setattr(self, key, value)
        self._provided[key] = value

    def __eq__(self, other):
        return type(self) is type(other) \
            and self._provided == other._provided

    def __repr__(self):
        fields = ", ".join(
            "%s=%r" % (k, v) for k, v in self._provided.items())
        return "%s(%s)" % (self._tl_name, fields)


class _PyroRawPeerUser(_PyroRawObject):
    _fields = ("user_id",)
    _tl_name = "PeerUser"


class _PyroRawPeerChat(_PyroRawObject):
    _fields = ("chat_id",)
    _tl_name = "PeerChat"


class _PyroRawPeerChannel(_PyroRawObject):
    _fields = ("channel_id",)
    _tl_name = "PeerChannel"


class _PyroRawInputPeerUser(_PyroRawObject):
    _fields = ("user_id", "access_hash")
    _tl_name = "InputPeerUser"
    _kind = "user"

    def _marked_id(self):
        return int(self.user_id or 0)


class _PyroRawInputPeerChat(_PyroRawObject):
    _fields = ("chat_id",)
    _tl_name = "InputPeerChat"
    _kind = "chat"
    access_hash = 0

    def _marked_id(self):
        return -abs(int(self.chat_id or 0))


class _PyroRawInputPeerChannel(_PyroRawObject):
    _fields = ("channel_id", "access_hash")
    _tl_name = "InputPeerChannel"
    _kind = "channel"

    def _marked_id(self):
        return -1000000000000 - abs(int(self.channel_id or 0))


class _PyroRawInputUser(_PyroRawInputPeerUser):
    _tl_name = "InputUser"


class _PyroRawInputChannel(_PyroRawInputPeerChannel):
    _tl_name = "InputChannel"


class _PyroRawInputPeerSelf(_PyroRawObject):
    _tl_name = "InputPeerSelf"
    _kind = "user"
    access_hash = 0

    @property
    def user_id(self):
        return _STATE.owner_id or 0

    def _marked_id(self):
        return _STATE.owner_id or 0


class _PyroRawInputUserSelf(_PyroRawInputPeerSelf):
    _tl_name = "InputUserSelf"


class _PyroRawInputPeerEmpty(_PyroRawObject):
    _tl_name = "InputPeerEmpty"
    _kind = None
    access_hash = 0

    def _marked_id(self):
        return 0


class _PyroRawInputUserEmpty(_PyroRawInputPeerEmpty):
    _tl_name = "InputUserEmpty"


class _PyroRawInputChannelEmpty(_PyroRawInputPeerEmpty):
    _tl_name = "InputChannelEmpty"


class _PyroRawUser(_PyroRawObject):
    _fields = ("id", "access_hash", "first_name", "last_name",
               "username", "phone", "bot", "verified", "premium",
               "scam", "fake", "restricted", "deleted", "contact",
               "mutual_contact", "support", "lang_code", "photo",
               "status", "restriction_reason", "emoji_status",
               "usernames", "stories_max_id", "color",
               "profile_color")
    _tl_name = "User"


class _PyroRawChat(_PyroRawObject):
    _fields = ("id", "title", "photo", "participants_count",
               "date", "version", "migrated_to", "admin_rights",
               "default_banned_rights", "creator", "left",
               "deactivated", "noforwards", "call_active",
               "call_not_empty", "ttl_period")
    _tl_name = "Chat"


class _PyroRawChannel(_PyroRawObject):
    _fields = ("id", "access_hash", "title", "username", "photo",
               "megagroup", "broadcast", "verified", "scam",
               "fake", "restricted", "creator", "left",
               "participants_count", "admin_rights",
               "banned_rights", "default_banned_rights",
               "restriction_reason", "noforwards", "forum",
               "gigagroup", "signatures", "min", "has_link",
               "has_geo", "slowmode_enabled", "call_active",
               "call_not_empty", "ttl_period", "usernames",
               "stories_max_id", "color", "profile_color",
               "emoji_status", "level", "subscription_until_date")
    _tl_name = "Channel"


class _PyroRawMessage(_PyroRawObject):
    _fields = ("id", "peer_id", "from_id", "date", "message",
               "out", "mentioned", "media_unread", "silent",
               "post", "from_scheduled", "legacy", "edit_hide",
               "pinned", "noforwards", "invert_media", "views",
               "forwards", "replies", "edit_date", "post_author",
               "grouped_id", "reactions", "restriction_reason",
               "ttl_period", "quick_reply_shortcut_id", "media",
               "reply_markup", "entities", "reply_to", "via_bot_id",
               "fwd_from", "saved_peer_id")
    _tl_name = "Message"


class _PyroRawMessageService(_PyroRawMessage):
    _tl_name = "MessageService"
    _fields = _PyroRawMessage._fields + ("action",)


class _PyroRawMessageEmpty(_PyroRawObject):
    _fields = ("id", "peer_id")
    _tl_name = "MessageEmpty"


class _PyroRawDialog(_PyroRawObject):
    _fields = ("peer", "top_message", "read_inbox_max_id",
               "read_outbox_max_id", "unread_count",
               "unread_mentions_count", "unread_reactions_count",
               "pinned", "unread_mark", "folder_id", "pts",
               "ttl_period", "notify_settings", "draft",
               "view_forum_as_messages")
    _tl_name = "Dialog"


class _PyroRawUserFull(_PyroRawObject):
    _fields = ("id", "about", "blocked", "common_chats_count",
               "pinned_msg_id", "folder_id", "ttl_period",
               "phone_calls_available", "phone_calls_private",
               "can_pin_message", "has_scheduled",
               "video_calls_available", "voice_messages_forbidden",
               "personal_channel_id", "personal_channel_message",
               "profile_photo", "notify_settings", "bot_info",
               "premium_gifts", "wallpaper", "stories",
               "business_work_hours", "business_location",
               "business_greeting_message",
               "business_away_message", "business_intro",
               "birthday", "personal_channel", "stargifts_count")
    _tl_name = "UserFull"


class _PyroRawChatBannedRights(_PyroRawObject):
    _fields = ("until_date", "view_messages", "send_messages",
               "send_media", "send_stickers", "send_gifs",
               "send_games", "send_inline", "embed_links",
               "send_polls", "change_info", "invite_users",
               "pin_messages", "manage_topics", "send_photos",
               "send_videos", "send_roundvideos", "send_audios",
               "send_voices", "send_docs", "send_plain",
               "edit_rank", "send_reactions",
               "manage_linked_peers")
    _tl_name = "ChatBannedRights"


class _PyroRawChatAdminRights(_PyroRawObject):
    _fields = ("change_info", "post_messages", "edit_messages",
               "delete_messages", "ban_users", "invite_users",
               "pin_messages", "add_admins", "anonymous",
               "manage_call", "other", "manage_topics",
               "post_stories", "edit_stories", "delete_stories",
               "manage_direct_messages", "manage_ranks",
               "manage_linked_peers", "manage_welcome_messages")
    _tl_name = "ChatAdminRights"


class _PyroRawUpdateServiceNotification(_PyroRawObject):
    _fields = ("popup", "inbox_date", "type", "message", "media",
               "entities")
    _tl_name = "UpdateServiceNotification"


class _PyroRawAuthorization(_PyroRawObject):
    _fields = ("hash", "current", "official_app", "password_pending",
               "encrypted_requests_disabled", "call_requests_disabled",
               "unconfirmed", "device_model", "platform",
               "system_version", "api_id", "app_name",
               "app_version", "date_created", "date_active", "ip",
               "country", "region")
    _tl_name = "Authorization"


_PYRO_RAW_TYPE_CLASSES = {
    "PeerUser": _PyroRawPeerUser,
    "PeerChat": _PyroRawPeerChat,
    "PeerChannel": _PyroRawPeerChannel,
    "InputPeerUser": _PyroRawInputPeerUser,
    "InputPeerChat": _PyroRawInputPeerChat,
    "InputPeerChannel": _PyroRawInputPeerChannel,
    "InputUser": _PyroRawInputUser,
    "InputChannel": _PyroRawInputChannel,
    "InputPeerSelf": _PyroRawInputPeerSelf,
    "InputUserSelf": _PyroRawInputUserSelf,
    "InputPeerEmpty": _PyroRawInputPeerEmpty,
    "InputUserEmpty": _PyroRawInputUserEmpty,
    "InputChannelEmpty": _PyroRawInputChannelEmpty,
    "User": _PyroRawUser,
    "Chat": _PyroRawChat,
    "Channel": _PyroRawChannel,
    "Message": _PyroRawMessage,
    "MessageService": _PyroRawMessageService,
    "MessageEmpty": _PyroRawMessageEmpty,
    "Dialog": _PyroRawDialog,
    "UserFull": _PyroRawUserFull,
    "ChatBannedRights": _PyroRawChatBannedRights,
    "ChatAdminRights": _PyroRawChatAdminRights,
    "UpdateServiceNotification": _PyroRawUpdateServiceNotification,
    "Authorization": _PyroRawAuthorization,
}


def _pyro_raw_type_class(name):
    cls = _PYRO_RAW_TYPE_CLASSES.get(name)
    if cls is None:
        cls = type(name, (_PyroRawObject,), {"_tl_name": name})
        _PYRO_RAW_TYPE_CLASSES[name] = cls
    return cls


# Positional field order for the raw functions Dragon core (and
# typical custom modules) actually call; kwargs always work.
_PYRO_RAW_FUNCTION_FIELDS = {
    ("messages", "GetDialogs"): (
        "exclude_pinned", "folder_id", "offset_date", "offset_id",
        "offset_peer", "limit", "hash"),
    ("messages", "GetHistory"): (
        "peer", "offset_id", "offset_date", "add_offset", "limit",
        "max_id", "min_id", "hash"),
    ("messages", "ReportSpam"): ("peer",),
    ("messages", "ReadMentions"): ("peer", "top_msg_id"),
    ("messages", "ReadReactions"): ("peer", "top_msg_id"),
    ("messages", "GetAllChats"): ("except_ids",),
    ("messages", "DeleteHistory"): (
        "just_clear", "revoke", "peer", "max_id", "min_date",
        "max_date"),
    ("messages", "EditChatDefaultBannedRights"): (
        "peer", "banned_rights"),
    ("messages", "CreateChat"): ("users", "title", "ttl_period"),
    ("channels", "ReportSpam"): ("channel", "participant", "id"),
    ("channels", "DeleteParticipantHistory"): (
        "channel", "participant"),
    ("channels", "GetChannels"): ("id",),
    ("channels", "CreateChannel"): (
        "broadcast", "megagroup", "for_import", "forum", "title",
        "about", "geo_point", "address", "ttl_period"),
    ("contacts", "Block"): ("my_stories_from", "id"),
    ("contacts", "Unblock"): ("my_stories_from", "id"),
    ("users", "GetFullUser"): ("id",),
    ("users", "GetUsers"): ("id",),
    ("account", "GetAuthorizations"): (),
    ("account", "ResetAuthorization"): ("hash",),
}


class _PyroRawFunction:
    """pyrogram.raw.functions.<ns>.<Name> request object."""

    _namespace = ""
    _name = ""

    def __init__(self, *args, **kwargs):
        self._args = args
        self._kwargs = dict(kwargs)

    def _fields_dict(self):
        fields = _PYRO_RAW_FUNCTION_FIELDS.get(
            (self._namespace, self._name), ())
        out = {}
        for index, field in enumerate(fields):
            if index < len(self._args):
                out[field] = self._args[index]
        out.update(self._kwargs)
        if len(self._args) > len(fields):
            # Unknown positional fields cannot be mapped; keep them
            # visible so invoke() fails honestly instead of
            # silently dropping arguments.
            out["_extra_args"] = list(self._args[len(fields):])
        return out

    def __repr__(self):
        return "%s.%s(%r)" % (
            self._namespace, self._name, self._fields_dict())


_PYRO_RAW_FUNCTION_CLASSES = {}


def _pyro_raw_function_class(namespace, name):
    key = (namespace, name)
    cls = _PYRO_RAW_FUNCTION_CLASSES.get(key)
    if cls is None:
        cls = type(name, (_PyroRawFunction,), {
            "_namespace": namespace, "_name": name,
            "__module__": "pyrogram.raw.functions." + namespace})
        _PYRO_RAW_FUNCTION_CLASSES[key] = cls
    return cls


def _dragon_raw_value(value):
    """Python value -> JSON shape the Rust raw decoder expects
    (same shapes _raw_value produces for Telethon stubs)."""
    if value is None or isinstance(value, (bool, int, float, str)):
        return value
    if isinstance(value, (bytes, bytearray)):
        return {"__bytes_b64__":
                base64.b64encode(bytes(value)).decode()}
    if isinstance(value, (datetime.datetime, datetime.date)):
        return int(value.timestamp()) \
            if isinstance(value, datetime.datetime) else \
            value.isoformat()
    if isinstance(value, (list, tuple, set)):
        return [_dragon_raw_value(item) for item in value]
    if isinstance(value, dict):
        return {str(k): _dragon_raw_value(v)
                for k, v in value.items()}
    if isinstance(value, _PyroRawInputPeerEmpty):
        return {"__stub__": value._tl_name, "fields": {}}
    if isinstance(value, (_PyroRawInputPeerUser,
                          _PyroRawInputPeerChat,
                          _PyroRawInputPeerChannel,
                          _PyroRawInputPeerSelf)):
        return {"__entity__": value._marked_id(),
                "access_hash": getattr(value, "access_hash", 0) or 0,
                "kind": value._kind,
                "__stub__": value._tl_name,
                "fields": {k: _dragon_raw_value(v)
                           for k, v in value._provided.items()}}
    if isinstance(value, (_PyroRawPeerUser, _PyroRawPeerChat,
                          _PyroRawPeerChannel)):
        bare = value.user_id if isinstance(value, _PyroRawPeerUser) \
            else value.chat_id \
            if isinstance(value, _PyroRawPeerChat) \
            else value.channel_id
        kind = "user" if isinstance(value, _PyroRawPeerUser) \
            else "chat" if isinstance(value, _PyroRawPeerChat) \
            else "channel"
        marked = int(bare or 0) if kind == "user" else \
            -abs(int(bare or 0)) if kind == "chat" else \
            -1000000000000 - abs(int(bare or 0))
        return {"__entity__": marked, "kind": kind,
                "__stub__": value._tl_name,
                "fields": {k: _dragon_raw_value(v)
                           for k, v in value._provided.items()}}
    if isinstance(value, _PyroChatPermissions):
        return {"__stub__": "ChatBannedRights",
                "fields": value._banned_rights_dict()}
    if isinstance(value, _PyroChatPrivileges):
        return {"__stub__": "ChatAdminRights",
                "fields": value._admin_rights_dict()}
    if isinstance(value, _PyroRawObject):
        return {"__stub__": value._tl_name,
                "fields": {k: _dragon_raw_value(v)
                           for k, v in value._provided.items()
                           if v is not None}}
    if isinstance(value, Entity):
        return {"__entity__": value.chat_id,
                "access_hash": value.access_hash or 0,
                "kind": value.kind}
    if isinstance(value, (_PyroChat, _PyroUser)):
        return {"__entity__": value.id,
                "access_hash": getattr(value, "access_hash", 0) or 0,
                "kind": "user" if isinstance(value, _PyroUser)
                else "channel" if value.id <= -1000000000000
                else "chat" if value.id < 0 else "user"}
    if isinstance(value, _PyroMessage):
        return {"__message__": value.id,
                "chat_id": value._event.chat_id}
    # Sidecar TL stubs / rights objects carry _args/_kwargs or
    # to_dict(); reuse the sidecar serializer for those.
    return _raw_value(value)


class _PyroRawResult:
    """Raw invoke result: attribute + dict-style access."""

    def __init__(self, fields=None):
        self.__dict__.update(fields or {})

    def __getitem__(self, key):
        return getattr(self, key)

    def __contains__(self, key):
        return key in self.__dict__

    def get(self, key, default=None):
        return self.__dict__.get(key, default)

    def __repr__(self):
        return "RawResult(%r)" % (self.__dict__,)


def _pyro_raw_peer_from_entity(entity):
    if entity.kind == "user":
        return _PyroRawPeerUser(user_id=entity.id)
    if entity.kind == "chat":
        return _PyroRawPeerChat(chat_id=entity.id)
    return _PyroRawPeerChannel(channel_id=entity.id)


def _pyro_raw_from_entity(entity):
    """Sidecar Entity -> pyrogram raw User/Chat/Channel. Fields
    the Rust entity JSON does not carry (creator/admin_rights/
    default_banned_rights/participants_count/support/photo)
    stay None unless invoke() enriches them."""
    if entity.kind == "user":
        return _PyroRawUser(
            id=entity.id, access_hash=entity.access_hash,
            first_name=entity.first_name or None,
            last_name=entity.last_name or None,
            username=entity.username, phone=entity.phone,
            bot=bool(entity.bot), verified=bool(entity.verified),
            premium=bool(entity.premium), scam=bool(entity.scam),
            fake=bool(entity.fake),
            restricted=bool(entity.restricted),
            deleted=bool(entity.deleted),
            contact=bool(entity.contact),
            mutual_contact=bool(entity.mutual_contact),
            support=bool(getattr(entity, "support", False)),
            lang_code=entity.lang_code,
            photo=getattr(entity, "photo", None),
            restriction_reason=list(
                getattr(entity, "restriction_reason", None) or []))
    if entity.kind == "chat":
        return _PyroRawChat(
            id=entity.id, title=entity.title or None,
            photo=getattr(entity, "photo", None),
            participants_count=entity.participants_count,
            admin_rights=getattr(entity, "admin_rights", None),
            default_banned_rights=getattr(
                entity, "default_banned_rights", None),
            creator=bool(entity.creator),
            left=bool(entity.left),
            deactivated=bool(getattr(entity, "deactivated", False)),
            noforwards=getattr(entity, "noforwards", None))
    return _PyroRawChannel(
        id=entity.id, access_hash=entity.access_hash,
        title=entity.title or None, username=entity.username,
        photo=getattr(entity, "photo", None),
        megagroup=bool(entity.megagroup),
        broadcast=bool(entity.broadcast),
        verified=bool(entity.verified), scam=bool(entity.scam),
        fake=bool(entity.fake),
        restricted=bool(entity.restricted),
        creator=bool(entity.creator), left=bool(entity.left),
        participants_count=entity.participants_count,
        admin_rights=getattr(entity, "admin_rights", None),
        banned_rights=getattr(entity, "banned_rights", None),
        default_banned_rights=getattr(
            entity, "default_banned_rights", None),
        restriction_reason=list(
            getattr(entity, "restriction_reason", None) or []),
        noforwards=getattr(entity, "noforwards", None),
        forum=bool(entity.forum), gigagroup=bool(entity.gigagroup))


def _pyro_raw_from_event(event):
    peer = _pyro_raw_peer_from_entity(event.chat) \
        if getattr(event, "chat", None) is not None else None
    sender = getattr(event, "sender", None)
    from_id = _pyro_raw_peer_from_entity(sender) \
        if sender is not None and sender.id else None
    date = event.date
    timestamp = int(date.timestamp()) \
        if isinstance(date, datetime.datetime) else date
    edit_date = event.edit_date
    return _PyroRawMessage(
        id=event.id, peer_id=peer, from_id=from_id,
        date=timestamp, message=event.text or "",
        out=bool(event.outgoing), mentioned=bool(event.mentioned),
        silent=bool(getattr(event, "silent", False)),
        post=bool(getattr(event, "post", False)),
        views=event.views, forwards=event.forwards,
        edit_date=int(edit_date.timestamp())
        if isinstance(edit_date, datetime.datetime) else edit_date,
        grouped_id=event.grouped_id,
        via_bot_id=getattr(event, "via_bot_id", None),
        entities=[], media=None)


def _dragon_raw_convert(value, key=None):
    """_raw_result output -> pyrogram raw shapes."""
    if isinstance(value, list):
        return [_dragon_raw_convert(item, key) for item in value]
    if isinstance(value, Entity):
        return _pyro_raw_from_entity(value)
    if isinstance(value, Event):
        return _pyro_raw_from_event(value)
    if isinstance(value, (PeerUser, PeerChat, PeerChannel)):
        bare = _chat_id_from_ref(value)
        if isinstance(value, PeerUser):
            return _PyroRawPeerUser(user_id=abs(bare or 0))
        if isinstance(value, PeerChat):
            return _PyroRawPeerChat(chat_id=abs(bare or 0))
        return _PyroRawPeerChannel(channel_id=abs(
            (bare or 0) + 1000000000000) if bare else 0)
    if isinstance(value, types.SimpleNamespace) \
            or hasattr(value, "__dict__") and not isinstance(
                value, (str, int, float, bool)):
        fields = {}
        for field_key, field_value in vars(value).items():
            if field_key == "__tl_type__":
                continue
            fields[field_key] = _dragon_raw_convert(
                field_value, field_key)
        type_name = getattr(value, "__tl_type__", None)
        if key == "full_user":
            return _PyroRawUserFull(**fields)
        if key == "dialogs" or type_name == "Dialog":
            peer = fields.get("peer")
            if isinstance(peer, int):
                peer = _PyroRawPeerUser(user_id=peer) if peer > 0 \
                    else _PyroRawPeerChat(chat_id=-peer) \
                    if peer > -1000000000000 else \
                    _PyroRawPeerChannel(
                        channel_id=-1000000000000 - peer)
                fields["peer"] = peer
            return _PyroRawDialog(**fields)
        if type_name:
            return _pyro_raw_type_class(str(type_name))(**fields)
        return _PyroRawResult(fields)
    return value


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
# func -> [registration records] for remove_handler/unload:
# {"kind": "command"|"event"|"callback"|"inline", "name": ...,
#  "entry": registry entry or None, "stem": stem}
_DRAGON_REGISTRATIONS = {}
_DRAGON_ME_CACHE = [None]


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


class _PyroDispatcherGroupList(list):
    """dispatcher.groups[g] list: append/remove actually
    register/unregister the handler on the sidecar event
    channel, so utils.conv.Conversation (which pokes
    groups[-999] directly, like upstream) really receives
    messages."""

    def __init__(self, dispatcher, group, items=()):
        super().__init__(items)
        self._dispatcher = dispatcher
        self._group = group

    def append(self, handler):
        super().append(handler)
        self._dispatcher._register(handler, self._group)

    def extend(self, handlers):
        for handler in handlers:
            self.append(handler)

    def insert(self, index, handler):
        super().insert(index, handler)
        self._dispatcher._register(handler, self._group)

    def remove(self, handler):
        super().remove(handler)
        self._dispatcher._unregister(handler)

    def pop(self, index=-1):
        handler = super().pop(index)
        self._dispatcher._unregister(handler)
        return handler

    def clear(self):
        for handler in list(self):
            self._dispatcher._unregister(handler)
        super().clear()

    def __delitem__(self, index):
        handlers = self[index] if isinstance(index, slice) \
            else [self[index]]
        super().__delitem__(index)
        for handler in handlers:
            self._dispatcher._unregister(handler)


class _PyroDispatcherGroups(dict):
    def __init__(self, dispatcher, mapping=()):
        super().__init__()
        self._dispatcher = dispatcher
        for group, handlers in dict(mapping).items():
            self[group] = handlers

    def __setitem__(self, group, handlers):
        if isinstance(handlers, _PyroDispatcherGroupList) \
                and handlers._dispatcher is self._dispatcher:
            handlers._group = group
            super().__setitem__(group, handlers)
            return
        wrapped = _PyroDispatcherGroupList(
            self._dispatcher, group)
        super().__setitem__(group, wrapped)
        for handler in handlers or []:
            wrapped.append(handler)


class _PyroDispatcher:
    """pyrogram Client.dispatcher facade. Groups are ordered
    registration buckets; handlers appended to any group ride
    the newmessage channel (group only affects ordering among
    dragon handlers, RCUB dispatch itself is flat)."""

    def __init__(self, client):
        self._client = client
        self._groups = _PyroDispatcherGroups(self)
        self._entries = {}  # id(handler) -> event_handlers entry

    @property
    def groups(self):
        return self._groups

    @groups.setter
    def groups(self, mapping):
        # Conversation reassigns an OrderedDict(sorted(...));
        # re-wrap so appends keep registering.
        old = self._groups
        new = _PyroDispatcherGroups(self)
        for group, handlers in dict(mapping).items():
            if isinstance(handlers, _PyroDispatcherGroupList) \
                    and handlers._dispatcher is self:
                handlers._group = group
                dict.__setitem__(new, group, handlers)
            else:
                new[group] = handlers
        self._groups = new
        del old

    def _register(self, handler, group):
        if id(handler) in self._entries:
            return
        callback = getattr(handler, "callback", handler)
        filt = getattr(handler, "filters", None)
        filt = _as_pyro_filter(filt) if filt is not None \
            else _PYRO_FILTERS["all"]
        edited = type(handler).__name__ == "EditedMessageHandler"
        kind = {"CallbackQueryHandler": "callback",
                "InlineQueryHandler": "inline",
                "RawUpdateHandler": "raw",
                "DeletedMessagesHandler": "deleted",
                "UserStatusHandler": "user_status"}.get(
                    type(handler).__name__, "message")
        entry = _dragon_register_entry({
            "stem": _STATE.current_module or "dragon-runtime",
            "func": callback, "filter": filt, "edited": edited,
            "kind": kind, "group": group or 0,
            "seq": _next_dragon_seq(),
        }, display="dragon-runtime")
        self._entries[id(handler)] = entry

    def _unregister(self, handler):
        entry = self._entries.pop(id(handler), None)
        if entry is not None:
            _dragon_unregister_record(entry)

    def add_handler(self, handler, group=0):
        self.groups.setdefault(group, []).append(handler)
        return handler

    def remove_handler(self, handler, group=0):
        handlers = self._groups.get(group)
        if handlers is not None and handler in handlers:
            handlers.remove(handler)
            return True
        for handlers in list(self._groups.values()):
            if handler in handlers:
                handlers.remove(handler)
                return True
        return _dragon_remove_handler(handler)


def _next_dragon_seq():
    _DRAGON_SEQ[0] += 1
    return _DRAGON_SEQ[0]


class _PyroClient:
    """pyrogram.Client adapter."""

    def __init__(self, name=None, *args, **kwargs):
        self.name = name or "rcub-dragon"
        self._session_name = name
        self._dispatcher = None

    @property
    def dispatcher(self):
        # One shared dispatcher for every Client(...) instance:
        # handlers must land on the single RCUB event channel.
        return _DRAGON_CLIENT._dispatcher_obj()

    def _dispatcher_obj(self):
        if self._dispatcher is None:
            self._dispatcher = _PyroDispatcher(self)
        return self._dispatcher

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

    @classmethod
    def on_raw_update(cls, group=0):
        return _dragon_decorator(False, None, group, kind="raw")

    @classmethod
    def on_deleted_messages(cls, filters=None, group=0):
        return _dragon_decorator(False, filters, group,
                                 kind="deleted")

    @classmethod
    def on_user_status(cls, filters=None, group=0):
        return _dragon_decorator(False, filters, group,
                                 kind="user_status")

    def add_handler(self, handler, group=0):
        """Register immediately (runtime load_module path) and
        record it as pending so module collection still builds
        the synthetic man instance for a file that only uses
        add_handler. Collection skips already-registered
        entries, so there is no double registration."""
        callback = getattr(handler, "callback", None)
        if callback is None:
            raise TypeError(
                "add_handler expects a pyrogram.handlers handler "
                "with .callback, got %r" % (handler,))
        edited = type(handler).__name__ == "EditedMessageHandler"
        kind = {"CallbackQueryHandler": "callback",
                "InlineQueryHandler": "inline",
                "RawUpdateHandler": "raw",
                "DeletedMessagesHandler": "deleted",
                "UserStatusHandler": "user_status"}.get(
                    type(handler).__name__, "message")
        filt = getattr(handler, "filters", None)
        entry = {
            "stem": _dragon_stem_of(callback),
            "func": callback,
            "filter": _as_pyro_filter(filt) if filt is not None
            else _PYRO_FILTERS["all"],
            "edited": edited, "kind": kind, "group": group or 0,
            "seq": _next_dragon_seq(), "handler_obj": handler,
        }
        entry["record"] = _dragon_register_entry(
            entry, display=entry["stem"])
        entry["registered"] = True
        _DRAGON_PENDING.append(entry)
        return handler

    def remove_handler(self, handler, group=0):
        return self.dispatcher.remove_handler(handler, group)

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
        """Cached real account user once get_me()/resolve_peer()
        ran; before that only the owner id is known sync, so a
        placeholder with id/is_self and no username is returned
        (documented in README)."""
        if _DRAGON_ME_CACHE[0] is not None:
            return _PyroUser(_DRAGON_ME_CACHE[0])
        if _STATE.owner_id:
            return _PyroUser(Entity(
                _STATE.owner_id, kind="user"))
        return None

    # -- adapter methods --
    async def get_me(self):
        entity = await _CLIENT.get_me()
        _DRAGON_ME_CACHE[0] = entity
        return _PyroUser(entity)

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

    # -- admin / members (edit_admin/edit_permissions/kick RPC) --
    async def restrict_chat_member(self, chat_id, user_id,
                                   permissions=None,
                                   until_date=None, **kwargs):
        if permissions is None:
            permissions = _PyroChatPermissions()
        elif isinstance(permissions, dict):
            permissions = _PyroChatPermissions(**permissions)
        until = _dragon_until_timestamp(until_date)
        return bool(await _CLIENT.edit_permissions(
            chat_id, _dragon_user_ref(user_id), until_date=until,
            **permissions._allowed_flags()))

    async def ban_chat_member(self, chat_id, user_id,
                              until_date=None,
                              revoke_messages=False, **kwargs):
        # Pyrogram ban = EditBanned with view_messages banned.
        until = _dragon_until_timestamp(until_date)
        flags = _PyroChatPermissions()._allowed_flags()
        flags["view_messages"] = False
        result = bool(await _CLIENT.edit_permissions(
            chat_id, _dragon_user_ref(user_id), until_date=until,
            **flags))
        if revoke_messages:
            # No delete-participant-history RPC; surface that
            # instead of pretending the history was revoked.
            raise NotImplementedError(
                "ban_chat_member(revoke_messages=True): deleting "
                "participant history is not available in RCUB "
                "dragon compat (no channels.DeleteParticipantHistory "
                "raw arm); the ban itself was applied")
        return result

    async def unban_chat_member(self, chat_id, user_id,
                                only_if_banned=False, **kwargs):
        if only_if_banned:
            member = await self.get_chat_member(chat_id, user_id)
            if member.status != _PyroChatMemberStatus.BANNED:
                return True
        flags = {key: True for key in
                 _PyroChatPermissions()._allowed_flags()}
        flags["view_messages"] = True
        return bool(await _CLIENT.edit_permissions(
            chat_id, _dragon_user_ref(user_id), **flags))

    async def promote_chat_member(self, chat_id, user_id,
                                  privileges=None, **kwargs):
        if privileges is None:
            privileges = _PyroChatPrivileges(**{
                key: value for key, value in kwargs.items()
                if key in _PyroChatPrivileges._fields})
        elif isinstance(privileges, dict):
            privileges = _PyroChatPrivileges(**privileges)
        title = kwargs.get("title")
        return bool(await _CLIENT.edit_admin(
            chat_id, _dragon_user_ref(user_id),
            is_admin=privileges._any(), title=title,
            admin_rights=privileges._admin_rights_dict()))

    async def set_administrator_title(self, chat_id, user_id,
                                      title, **kwargs):
        # Preserve current rights: edit_admin replaces them.
        perms = await _CLIENT.get_permissions(
            chat_id, _dragon_user_ref(user_id))
        rights = perms.admin_rights.to_dict() \
            if getattr(perms, "admin_rights", None) is not None \
            else {}
        return bool(await _CLIENT.edit_admin(
            chat_id, _dragon_user_ref(user_id), is_admin=True,
            title=title, admin_rights=rights))

    async def set_chat_permissions(self, chat_id, permissions,
                                   **kwargs):
        """Default banned rights for the whole chat. Goes through
        raw messages.EditChatDefaultBannedRights; until Rust grows
        that arm this raises NotImplementedError naming it."""
        if isinstance(permissions, dict):
            permissions = _PyroChatPermissions(**permissions)
        peer = await self.resolve_peer(chat_id)
        banned = _PyroRawChatBannedRights(
            **permissions._banned_rights_dict())
        await self.invoke(_pyro_raw_function_class(
            "messages", "EditChatDefaultBannedRights")(
                peer=peer, banned_rights=banned))
        return True

    async def get_chat_member(self, chat_id, user_id, **kwargs):
        perms = await _CLIENT.get_permissions(
            chat_id, _dragon_user_ref(user_id))
        user = await self.get_users(user_id) \
            if not isinstance(user_id, _PyroUser) else user_id
        if perms.is_creator:
            status = _PyroChatMemberStatus.OWNER
        elif perms.is_admin:
            status = _PyroChatMemberStatus.ADMINISTRATOR
        elif getattr(perms, "is_banned", False):
            status = _PyroChatMemberStatus.BANNED
        elif getattr(perms, "has_left", False):
            status = _PyroChatMemberStatus.LEFT
        else:
            status = _PyroChatMemberStatus.MEMBER
        return _PyroChatMember(
            user=user, status=status,
            custom_title=getattr(perms, "rank", None),
            privileges=_PyroChatPrivileges._parse(
                getattr(perms, "admin_rights", None)),
            permissions=_PyroChatPermissions._parse(
                getattr(perms, "banned_rights", None)),
            is_member=status not in (
                _PyroChatMemberStatus.LEFT,
                _PyroChatMemberStatus.BANNED))

    async def get_chat_members(self, chat_id, limit=0, filter=None,
                               query="", **kwargs):
        """Async generator of ChatMember. The Rust
        iter_participants RPC returns user entities only (no
        per-member status, filter/search ignored, limit clamped
        to 1000), so status is MEMBER unless the entity itself
        says otherwise; query is applied client-side."""
        wanted = int(limit or 0)
        participants = await _CLIENT.get_participants(
            chat_id, limit=wanted or 1000)
        count = 0
        for entity in participants:
            user = _PyroUser(entity)
            if query and query.lower() not in (
                    (user.first_name or "") + " "
                    + (user.username or "")).lower():
                continue
            status = _PyroChatMemberStatus.OWNER \
                if getattr(entity, "is_creator", False) else \
                _PyroChatMemberStatus.ADMINISTRATOR \
                if getattr(entity, "is_admin", False) else \
                _PyroChatMemberStatus.MEMBER
            yield _PyroChatMember(user=user, status=status)
            count += 1
            if wanted and count >= wanted:
                return

    async def get_media_group(self, chat_id, message_id, **kwargs):
        """Album messages around message_id. Fetches the id
        window [id-10, id+10] and keeps the same grouped_id;
        albums are at most 10 messages with near-contiguous ids."""
        message_id = int(message_id)
        ids = list(range(max(1, message_id - 10),
                         message_id + 11))
        events = await _CLIENT.get_messages(chat_id, ids=ids)
        events = [event for event in (events or [])
                  if event is not None]
        anchor = next((e for e in events if e.id == message_id),
                      None)
        if anchor is None:
            raise ValueError(
                "get_media_group: message %s not found in %s"
                % (message_id, chat_id))
        if not anchor.grouped_id:
            return [_PyroMessage._from_event(anchor)]
        group = [e for e in events
                 if e.grouped_id == anchor.grouped_id]
        group.sort(key=lambda e: e.id)
        return [_PyroMessage._from_event(e) for e in group]

    async def search_messages(self, chat_id, query="", limit=0,
                              filter=None, from_user=None,
                              **kwargs):
        """Async generator; server-side search via iter_messages
        RPC (messages.search in Rust)."""
        filter_name = getattr(filter, "value", filter)
        events = await _CLIENT.get_messages(
            chat_id, limit=int(limit) if limit else 1000,
            search=query or None,
            filter=str(filter_name) if filter_name else None,
            from_user=_dragon_user_ref(from_user)
            if from_user is not None else None,
            offset_id=int(kwargs.get("offset_id") or 0),
            min_id=int(kwargs.get("min_id") or 0),
            max_id=int(kwargs.get("max_id") or 0))
        for event in events or []:
            if event is not None:
                yield _PyroMessage._from_event(event)

    async def get_chat_history_count(self, chat_id, **kwargs):
        result = await _CLIENT.get_messages(chat_id, limit=0)
        return int(getattr(result, "total", 0) or 0)

    async def get_dialogs(self, limit=0, **kwargs):
        dialogs = await _CLIENT.get_dialogs(
            limit=int(limit) if limit else 1000)
        for dialog in dialogs or []:
            entity = getattr(dialog, "entity", None)
            chat = _PyroChat(entity) if entity is not None else None
            top = getattr(dialog, "message", None)
            yield _PyroDialog(
                chat=chat,
                top_message=_PyroMessage._from_event(top)
                if top is not None else None,
                unread_messages_count=getattr(
                    dialog, "unread_count", 0),
                unread_mentions_count=getattr(
                    dialog, "unread_mentions_count", 0),
                is_pinned=bool(getattr(dialog, "pinned", False)))

    async def create_supergroup(self, title, description="",
                                **kwargs):
        result = await self.invoke(_pyro_raw_function_class(
            "channels", "CreateChannel")(
                title=title, about=description or "",
                megagroup=True, broadcast=False))
        return _dragon_chat_from_raw_result(result, title)

    async def create_channel(self, title, description="",
                             **kwargs):
        result = await self.invoke(_pyro_raw_function_class(
            "channels", "CreateChannel")(
                title=title, about=description or "",
                megagroup=False, broadcast=True))
        return _dragon_chat_from_raw_result(result, title)

    async def create_group(self, title, users, **kwargs):
        peers = [await self.resolve_peer(user) for user in users]
        result = await self.invoke(_pyro_raw_function_class(
            "messages", "CreateChat")(users=peers, title=title))
        return _dragon_chat_from_raw_result(result, title)

    async def block_user(self, user_id, **kwargs):
        peer = await self.resolve_peer(user_id)
        await self.invoke(_pyro_raw_function_class(
            "contacts", "Block")(id=peer))
        return True

    async def unblock_user(self, user_id, **kwargs):
        peer = await self.resolve_peer(user_id)
        await self.invoke(_pyro_raw_function_class(
            "contacts", "Unblock")(id=peer))
        return True

    async def join_chat(self, chat_id, **kwargs):
        peer = await self.resolve_peer(chat_id)
        await self.invoke(_pyro_raw_function_class(
            "channels", "JoinChannel")(channel=peer))
        return await self.get_chat(chat_id)

    async def leave_chat(self, chat_id, delete=False, **kwargs):
        peer = await self.resolve_peer(chat_id)
        await self.invoke(_pyro_raw_function_class(
            "channels", "LeaveChannel")(channel=peer))
        return True

    # -- raw MTProto --
    async def resolve_peer(self, peer_id, **kwargs):
        """Marked id / username / "me" -> raw InputPeer* with the
        real access_hash from get_entity."""
        if isinstance(peer_id, (_PyroRawInputPeerUser,
                                _PyroRawInputPeerChat,
                                _PyroRawInputPeerChannel,
                                _PyroRawInputPeerSelf)):
            return peer_id
        if isinstance(peer_id, (_PyroChat, _PyroUser)):
            peer_id = peer_id.id
        if isinstance(peer_id, str) and peer_id.lower() in (
                "me", "self"):
            entity = _DRAGON_ME_CACHE[0]
            if entity is None:
                entity = await _CLIENT.get_me()
                _DRAGON_ME_CACHE[0] = entity
            return _PyroRawInputPeerUser(
                user_id=entity.id,
                access_hash=entity.access_hash or 0)
        entity = await _CLIENT.get_entity(peer_id)
        if entity.kind == "user":
            if entity.is_self:
                _DRAGON_ME_CACHE[0] = entity
            return _PyroRawInputPeerUser(
                user_id=entity.id,
                access_hash=entity.access_hash or 0)
        if entity.kind == "chat":
            return _PyroRawInputPeerChat(chat_id=entity.id)
        return _PyroRawInputPeerChannel(
            channel_id=entity.id,
            access_hash=entity.access_hash or 0)

    async def invoke(self, query, retries=3, sleep_threshold=10,
                     **kwargs):
        """pyrogram Client.invoke(raw function): forwarded to the
        Rust raw-action RPC. Emulated locally where another RPC
        covers it exactly (channels.GetChannels,
        messages.GetAllChats); functions with no Rust arm raise
        NotImplementedError naming the function."""
        if not isinstance(query, _PyroRawFunction):
            raise TypeError(
                "Client.invoke expects a pyrogram.raw.functions "
                "object, got %r" % (query,))
        namespace, name = query._namespace, query._name
        fields = query._fields_dict()
        if "_extra_args" in fields:
            raise NotImplementedError(
                "raw %s.%s: positional arguments beyond the known "
                "field order are not supported in RCUB dragon "
                "compat; pass them as kwargs" % (namespace, name))
        if (namespace, name) == ("channels", "GetChannels"):
            chats = []
            for item in fields.get("id") or []:
                marked = item._marked_id() \
                    if hasattr(item, "_marked_id") else item
                entity = await _CLIENT.get_entity(marked)
                chats.append(_pyro_raw_from_entity(entity))
            return _PyroRawResult({"chats": chats, "users": []})
        if (namespace, name) == ("messages", "GetAllChats"):
            except_ids = set(fields.get("except_ids") or [])
            dialogs = await _CLIENT.get_dialogs(limit=1000)
            chats = []
            for dialog in dialogs or []:
                entity = getattr(dialog, "entity", None)
                if entity is None or entity.kind == "user":
                    continue
                if entity.id in except_ids:
                    continue
                chats.append(_pyro_raw_from_entity(entity))
            return _PyroRawResult({"chats": chats})
        action = {
            "kind": "raw",
            "request": name + "Request",
            "namespace": namespace,
            "module": "pyrogram.raw.functions." + namespace,
            "args": [],
            "kwargs": {key: _dragon_raw_value(value)
                       for key, value in fields.items()
                       if value is not None},
            "fields": list(fields),
        }
        try:
            result = await _rpc(action)
        except Exception as error:
            if type(error).__name__ == "RcubUnsupportedRawError" \
                    or "RCUB_UNSUPPORTED_RAW" in str(error):
                raise NotImplementedError(
                    "raw %s.%s is not implemented in RCUB (no Rust "
                    "raw arm for %s.%sRequest); dragon compat "
                    "cannot fake its result"
                    % (namespace, name, namespace, name)) from None
            raise
        converted = _dragon_raw_convert(_raw_result(result))
        if (namespace, name) == ("messages", "GetDialogs"):
            await _dragon_enrich_dialog_chats(converted)
        return converted

    def __getattr__(self, name):
        if name.startswith("_"):
            raise AttributeError(name)
        raise AttributeError(
            "Client.%s is not implemented in RCUB dragon compat "
            "(see src/compats/dragon/README.md for the supported "
            "surface)" % name)

    def __repr__(self):
        return "Client(name=%r)" % (self.name,)


def _dragon_until_timestamp(until_date):
    if until_date is None:
        return None
    if isinstance(until_date, datetime.datetime):
        return int(until_date.timestamp())
    if isinstance(until_date, datetime.timedelta):
        return int((datetime.datetime.now()
                    + until_date).timestamp())
    return int(until_date)


def _dragon_user_ref(user_id):
    """User reference in the shape _CLIENT admin methods accept
    (int marked id, username, or entity-like)."""
    if isinstance(user_id, (_PyroUser, _PyroChat)):
        return user_id.id
    if hasattr(user_id, "_marked_id"):
        return user_id._marked_id()
    return user_id


def _dragon_chat_from_raw_result(result, title=None):
    chats = getattr(result, "chats", None) or []
    if chats:
        raw_chat = chats[0]
        if isinstance(raw_chat, _PyroRawChannel):
            return _PyroChat(
                chat_type=_PyroChatType.SUPERGROUP
                if raw_chat.megagroup else _PyroChatType.CHANNEL,
                id=-1000000000000 - abs(int(raw_chat.id or 0)),
                title=raw_chat.title or title,
                username=raw_chat.username)
        if isinstance(raw_chat, _PyroRawChat):
            return _PyroChat(
                chat_type=_PyroChatType.GROUP,
                id=-abs(int(raw_chat.id or 0)),
                title=raw_chat.title or title)
    chat = getattr(result, "chat", None) \
        or getattr(result, "channel", None)
    if chat is not None:
        return _dragon_chat_from_raw_result(
            _PyroRawResult({"chats": [chat]}), title)
    raise RPCError(
        "create chat: raw result carried no chat (title=%r)"
        % (title,))


async def _dragon_enrich_dialog_chats(result):
    """GetDialogs raw chats carry no creator/admin_rights in the
    Rust entity JSON; fill them from get_permissions so admlist
    counts are real. Best-effort per chat: a flood/error leaves
    the flags as they were instead of failing the whole call."""
    chats = getattr(result, "chats", None) or []
    targets = [chat for chat in chats
               if isinstance(chat, (_PyroRawChannel, _PyroRawChat))]
    if not targets:
        return
    semaphore = asyncio.Semaphore(8)

    async def enrich(chat):
        marked = -1000000000000 - abs(int(chat.id or 0)) \
            if isinstance(chat, _PyroRawChannel) \
            else -abs(int(chat.id or 0))
        async with semaphore:
            try:
                perms = await _CLIENT.get_permissions(
                    marked, _STATE.owner_id or "me")
            except Exception:
                return
        chat.creator = bool(perms.is_creator)
        if perms.is_admin or perms.is_creator:
            rights = perms.admin_rights.to_dict() \
                if getattr(perms, "admin_rights", None) is not None \
                else {}
            chat.admin_rights = _PyroRawChatAdminRights(**rights)

    await asyncio.gather(*(enrich(chat) for chat in targets))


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


class _PyroRawUpdateHandler(_PyroMessageHandler):
    pass


class _PyroDeletedMessagesHandler(_PyroMessageHandler):
    pass


class _PyroUserStatusHandler(_PyroMessageHandler):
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



_DRAGON_REQUIREMENTS_LIST = []
_DRAGON_INTERACT_TO_DELETE = []


class _DragonGitRepo:
    """utils.misc.gitrepo facade. There is no Dragon git checkout
    under RCUB, so this carries the upstream identity support.py
    prints (remote/branch) and an explicit placeholder commit
    instead of pretending to be a real GitPython Repo."""

    class _Remote:
        urls = ["https://github.com/Dragon-Userbot/Dragon-Userbot"]

    class _Author:
        name = "Dragon Userbot Organization"

    class _Commit:
        hexsha = "0" * 40
        committed_date = 0
        author = None

    class _Head:
        commit = None

    def __init__(self):
        self.active_branch = "master"
        self.head = self._Head()
        self.head.commit = self._Commit()
        self.head.commit.author = self._Author()
        self.tags = []

    def remote(self, name="origin"):
        return self._Remote()

    def iter_commits(self, *args, **kwargs):
        return iter(())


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
    spec = package or name
    if str(spec) not in _DRAGON_REQUIREMENTS_LIST:
        _DRAGON_REQUIREMENTS_LIST.append(str(spec))
    top = str(name).split(".")[0]
    if top in ("pyrogram", "utils") or _is_framework_package(top):
        return importlib.import_module(name)
    try:
        return importlib.import_module(name)
    except ImportError:
        if not _pip_install([str(spec)]):
            raise
        importlib.invalidate_caches()
        return importlib.import_module(name)


def _dragon_format_exc(error=None, suffix=""):
    """utils.scripts.format_exc(e, suffix=""): upstream format —
    a short Telegram HTML error block, traceback to the log."""
    if error is None:
        error = sys.exc_info()[1]
        if error is None:
            return "<b>Error!</b>\n<code>no active exception</code>" \
                + ("\n\n<b>%s</b>" % suffix if suffix else "")
    traceback.print_exception(
        type(error), error, error.__traceback__)
    if isinstance(error, RPCError):
        code = getattr(error, "CODE", None) or 400
        name = getattr(error, "ID", None) \
            or getattr(error, "NAME", None) \
            or type(error).__name__.removesuffix("Error")
        message = getattr(error, "MESSAGE", None) \
            or str(error) or name
        try:
            message = message.format(
                value=getattr(error, "value", ""))
        except Exception:
            pass
        return ("<b>Telegram API error!</b>\n"
                "<code>[%s %s] — %s</code>\n\n<b>%s</b>"
                % (code, name, message, suffix))
    return ("<b>Error!</b>\n<code>%s: %s</code>\n\n<b>%s</b>"
            % (type(error).__name__, error, suffix))


def _dragon_text(message):
    """utils.scripts.text(message): text or caption."""
    return message.text if message.text else message.caption


def _dragon_with_reply(func):
    """utils.scripts.with_reply decorator."""
    async def wrapped(client, message):
        if not message.reply_to_message:
            await message.edit(
                "<b>Reply to message is required</b>")
        else:
            return await func(client, message)

    wrapped.__name__ = getattr(func, "__name__", "wrapped")
    wrapped.__wrapped__ = func
    return wrapped


async def _dragon_interact_with(message):
    """utils.scripts.interact_with(message): wait for the bot's
    reply in the same chat (history poll, like upstream)."""
    chat_id = message.chat.id
    sent_id = message.id
    for _attempt in range(6):
        await asyncio.sleep(1)
        history = [msg async for msg in
                   _DRAGON_CLIENT.get_chat_history(
                       chat_id, limit=5)]
        for candidate in history:
            if candidate.id and sent_id \
                    and candidate.id <= sent_id:
                continue
            if candidate.outgoing:
                continue
            if candidate.from_user is not None \
                    and candidate.from_user.is_self:
                continue
            _DRAGON_INTERACT_TO_DELETE.append(sent_id)
            _DRAGON_INTERACT_TO_DELETE.append(candidate.id)
            return candidate
    raise RuntimeError("bot didn't answer in 5 seconds")


def _dragon_format_module_help(module_name, full=True):
    commands = _DRAGON_MODULES_HELP[module_name]
    help_text = (
        "<b>Help for |%s|\n\nUsage:</b>\n" % module_name
        if full else "<b>Usage:</b>\n")
    for command, desc in commands.items():
        cmd = str(command).split(maxsplit=1)
        args = " <code>" + cmd[1] + "</code>" if len(cmd) > 1 else ""
        help_text += "<code>%s%s</code>%s — <i>%s</i>\n" % (
            _PREFIX, cmd[0], args, desc)
    return help_text


def _dragon_format_small_module_help(module_name, full=True):
    commands = _DRAGON_MODULES_HELP[module_name]
    help_text = (
        "<b>Help for |%s|\n\nCommands list:\n" % module_name
        if full else "<b>Commands list:\n")
    for command in commands:
        cmd = str(command).split(maxsplit=1)
        args = " <code>" + cmd[1] + "</code>" if len(cmd) > 1 else ""
        help_text += "<code>%s%s</code>%s\n" % (
            _PREFIX, cmd[0], args)
    help_text += "\nGet full usage: <code>%shelp %s</code></b>" % (
        _PREFIX, module_name)
    return help_text


def _dragon_resize_image(input_img, output=None, img_type="PNG",
                         size=512, size2=None):
    """utils.scripts.resize_image: PIL resize, one side exactly
    `size` (upstream algorithm)."""
    try:
        from PIL import Image
    except ImportError:
        if not _pip_install(["Pillow"]):
            raise
        importlib.invalidate_caches()
        from PIL import Image
    if output is None:
        output = io.BytesIO()
        output.name = "sticker.%s" % img_type.lower()
    with Image.open(input_img) as img:
        if size2 is not None:
            target = (size, size2)
        elif img.width == img.height:
            target = (size, size)
        elif img.width < img.height:
            target = (max(size * img.width // img.height, 1), size)
        else:
            target = (size, max(size * img.height // img.width, 1))
        img.resize(target).save(output, img_type)
    if hasattr(output, "seek"):
        output.seek(0)
    return output


def _dragon_restart():
    """utils.scripts.restart(): process restart is Rust-owned;
    from compat this reloads all Python modules (the part of an
    upstream restart Dragon modules actually rely on: re-exec
    with new files/prefix state) and reports True. It does not
    restart the RCUB process or the Telegram session."""
    async def _reload_later():
        await asyncio.sleep(0.5)
        load_all = globals().get("_load_all")
        if load_all is not None:
            await load_all()

    try:
        asyncio.get_running_loop()
    except RuntimeError:
        return False
    asyncio.ensure_future(_reload_later())
    return True


_DRAGON_META_COMMENTS = re.compile(
    r"^ *# *meta +(\S+) *: *(.*?)\s*$", re.MULTILINE)


def _dragon_parse_meta_comments(code):
    match = _DRAGON_META_COMMENTS.search(code)
    if not match:
        return {}
    groups = match.groups()
    return {groups[i]: groups[i + 1]
            for i in range(0, len(groups), 2)}


async def _dragon_load_module(module_name, client=None,
                              message=None, core=False):
    """utils.scripts.load_module(name, client, message): exec a
    Dragon module file and register its handlers immediately.
    Search order: modules/custom_modules/<name>.py and
    modules/<name>.py (upstream layout, where loader.py
    downloads to), then the RCUB modules dir. The file is also
    copied into the RCUB modules dir so it survives restart.
    Note: the Rust-side command list refreshes on the next
    module reload/restart; sidecar registration is immediate."""
    module_name = str(module_name).strip().lower()
    if module_name in _DRAGON_MODULES_HELP and not core:
        await _dragon_unload_module(module_name, client)
    candidates = []
    if core:
        candidates.append(os.path.join(
            "modules", module_name + ".py"))
    else:
        candidates.append(os.path.join(
            "modules", "custom_modules", module_name + ".py"))
        candidates.append(os.path.join(
            "modules", module_name + ".py"))
    modules_dir = globals().get("_MODULES_DIR") or "modules_loaded"
    candidates.append(os.path.join(
        modules_dir, module_name + ".py"))
    path = next((p for p in candidates if os.path.isfile(p)), None)
    if path is None:
        raise FileNotFoundError(
            "load_module: %s.py not found in %s"
            % (module_name, ", ".join(candidates)))
    with open(path, encoding="utf-8") as file:
        code = file.read()
    meta = _dragon_parse_meta_comments(code)
    packages = [pkg for pkg in meta.get("requires", "").split()
                if not _is_framework_package(
                    pkg.split("=")[0].split("<")[0].split(">")[0]
                    .strip())]
    for pkg in packages:
        if pkg not in _DRAGON_REQUIREMENTS_LIST:
            _DRAGON_REQUIREMENTS_LIST.append(pkg)
    if packages:
        if message is not None:
            await message.edit(
                "<b>Installing requirements: %s</b>"
                % " ".join(packages))
        installed = await asyncio.to_thread(
            _pip_install, packages)
        if not installed:
            raise RuntimeError(
                "failed to install requirements: %s"
                % " ".join(packages))
        importlib.invalidate_caches()
    # Persist into the RCUB modules dir (restart survival).
    try:
        os.makedirs(modules_dir, exist_ok=True)
        target = os.path.join(modules_dir, module_name + ".py")
        if os.path.abspath(target) != os.path.abspath(path):
            with open(target, "w", encoding="utf-8") as file:
                file.write(code)
    except Exception as error:
        _log("dragon load_module persist failed: %s" % error)
    mod_name = "rcub_modules.loaded." + module_name
    module = types.ModuleType(mod_name)
    module.__package__ = "rcub_modules.loaded"
    module.__file__ = os.path.abspath(path)
    module.__spec__ = importlib.util.spec_from_loader(
        mod_name, loader=None, origin=module.__file__)
    previous = sys.modules.get(mod_name)
    sys.modules[mod_name] = module
    previous_module = _STATE.current_module
    _STATE.current_module = module_name
    _dragon_discard(module_name)
    try:
        exec(compile(code, module.__file__, "exec"),
             module.__dict__)
    except Exception:
        _dragon_discard(module_name)
        if previous is not None:
            sys.modules[mod_name] = previous
        else:
            sys.modules.pop(mod_name, None)
        raise
    finally:
        _STATE.current_module = previous_module
    instance = _dragon_collect_module(module, module_name)
    if instance is not None \
            and instance not in _STATE.instances:
        _STATE.instances.append(instance)
    module.__meta__ = meta
    return module


async def _dragon_unload_module(module_name, client=None):
    """utils.scripts.unload_module(name, client): drop handlers,
    commands, modules_help and the synthetic instance. The file
    in the RCUB modules dir is removed too, so a restart does
    not resurrect it (upstream loader.py removes its download
    itself; removing both copies keeps RCUB consistent)."""
    module_name = str(module_name).strip().lower()
    instance = _DRAGON_COLLECTED.pop(module_name, None)
    removed = False
    if instance is not None:
        unload = globals().get("_unload_instance")
        if unload is not None:
            await unload(instance)
        elif instance in _STATE.instances:
            _STATE.instances.remove(instance)
        removed = True
    # Registrations not owned by the instance name (runtime
    # add_handler, dispatcher) go by stem.
    for func, records in list(_DRAGON_REGISTRATIONS.items()):
        keep = []
        for record in records:
            if record.get("stem") == module_name:
                _dragon_unregister_record(record)
                removed = True
            else:
                keep.append(record)
        if keep:
            _DRAGON_REGISTRATIONS[func] = keep
        else:
            _DRAGON_REGISTRATIONS.pop(func, None)
    _dragon_discard(module_name)
    if module_name in _DRAGON_MODULES_HELP:
        _DRAGON_MODULES_HELP.pop(module_name, None)
        removed = True
    sys.modules.pop("rcub_modules.loaded." + module_name, None)
    sys.modules.pop("modules.custom_modules." + module_name, None)
    modules_dir = globals().get("_MODULES_DIR") or "modules_loaded"
    target = os.path.join(modules_dir, module_name + ".py")
    try:
        if os.path.isfile(target):
            os.remove(target)
    except Exception as error:
        _log("dragon unload_module file remove failed: %s" % error)
    return removed


class _DragonDb:
    """utils.db.db facade over the sidecar Database:
    db.get(owner, key, default) / db.set(owner, key, value) /
    db.remove(owner, key), db.get_collection(owner), db.close(),
    db[owner] bucket. A single-argument get/set uses the
    "dragon" bucket. Values persist in the same .rcub_db.json
    as every other framework."""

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

    def get_collection(self, module):
        """Whole bucket as a plain dict copy (upstream
        admintool caches and mutates its own copy)."""
        bucket = _DB.get(module, None, {})
        return dict(bucket) if isinstance(bucket, dict) else {}

    def close(self):
        """Flush to disk. The sidecar Database stays open for
        every other framework; closing it here would break them,
        so this is a save, not a teardown."""
        return _DB.save()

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


class _DragonConversation:
    """utils.conv.Conversation: upstream implementation riding
    the dispatcher groups[-999] registration, which really
    registers on the RCUB event channel in this compat."""

    _locks = {}

    def __init__(self, client, chat, timeout=5,
                 delete_at_end=True, exclusive=True):
        self.client = client or _DRAGON_CLIENT
        self.chat = chat
        self.timeout = timeout
        self.delete_at_end = delete_at_end
        self.exclusive = exclusive
        self._chat_id = 0
        self._message_ids = []
        self._handler_object = None
        self._chat_unique_lock = None
        self._waiters = {}
        self._responses = {}
        self._pending_updates = []

    async def __aenter__(self):
        self._chat_id = (await self.client.get_chat(self.chat)).id
        lock = self._locks.get(self._chat_id)
        if lock is None:
            lock = self._locks[self._chat_id] = asyncio.Lock()
        self._chat_unique_lock = lock
        if self.exclusive:
            await lock.acquire()
        self._handler_object = _PyroMessageHandler(
            self._handler, _pyro_chat_filter(self._chat_id))
        dispatcher = self.client.dispatcher
        if -999 not in dispatcher.groups:
            dispatcher.groups[-999] = []
            dispatcher.groups = dict(
                sorted(dispatcher.groups.items()))
        dispatcher.groups[-999].append(self._handler_object)
        await asyncio.sleep(0)
        return self

    async def __aexit__(self, exc_type, exc_val, exc_tb):
        try:
            self.client.dispatcher.groups[-999].remove(
                self._handler_object)
        except Exception:
            pass
        if self.delete_at_end and self._message_ids:
            try:
                await self.client.delete_messages(
                    self._chat_id, self._message_ids)
            except Exception:
                pass
        if self.exclusive and self._chat_unique_lock is not None \
                and self._chat_unique_lock.locked():
            self._chat_unique_lock.release()
        return False

    async def _handler(self, _client, message):
        for event, message_filter in list(self._waiters.items()):
            if await _maybe_await(message_filter(self.client, message)):
                self._responses[event] = message
                event.set()
                break
        else:
            self._pending_updates.append(message)
        message.continue_propagation()

    async def get_response(self, message_filter=None, timeout=None):
        if timeout is None:
            timeout = self.timeout
        if message_filter is None:
            message_filter = _PYRO_FILTERS["all"]
        else:
            message_filter = _as_pyro_filter(message_filter)
        for message in list(self._pending_updates):
            if await _maybe_await(message_filter(self.client, message)):
                self._pending_updates.remove(message)
                break
        else:
            message = await self._wait_message(
                message_filter, timeout)
        self._message_ids.append(message.id)
        return message

    async def _wait_message(self, message_filter, timeout):
        event = asyncio.Event()
        self._waiters[event] = message_filter
        try:
            await asyncio.wait_for(event.wait(), timeout=timeout)
        except asyncio.TimeoutError as error:
            raise TimeoutError from error
        finally:
            self._waiters.pop(event, None)
        return self._responses.pop(event)

    async def send_message(self, text, parse_mode=None,
                           entities=None,
                           disable_web_page_preview=None,
                           disable_notification=None,
                           reply_to_message_id=None,
                           schedule_date=None, **kwargs):
        if parse_mode is not None:
            kwargs["parse_mode"] = parse_mode
        sent = await self.client.send_message(
            chat_id=self._chat_id, text=text, entities=entities,
            disable_web_page_preview=disable_web_page_preview,
            disable_notification=disable_notification,
            reply_to_message_id=reply_to_message_id,
            schedule_date=schedule_date, **kwargs)
        self._message_ids.append(sent.id)
        return sent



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
    leave a stale modules_help entry or pending handler behind.
    Registry entries themselves are cleared by _load_all."""
    _DRAGON_PENDING.clear()
    _DRAGON_COLLECTED.clear()
    _DRAGON_MODULES_HELP.clear()
    _DRAGON_REGISTRATIONS.clear()
    _DRAGON_INTERACT_TO_DELETE.clear()
    dispatcher = _DRAGON_CLIENT._dispatcher
    if dispatcher is not None:
        dispatcher._entries.clear()
        for handlers in dispatcher._groups.values():
            list.clear(handlers)


def _dragon_discard(stem):
    """Drop everything a stem registered during an exec attempt
    (missing-import retries re-exec the file; a failed exec must
    not leak handlers/help into the next module). Runtime
    add_handler registrations made during the attempt are
    unregistered too."""
    for entry in list(_DRAGON_PENDING):
        if entry["stem"] == stem and entry.get("registered") \
                and entry.get("record") is not None:
            _dragon_unregister_record(entry["record"])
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


async def _dragon_call(func, *args):
    """Call a Dragon handler with pyrogram propagation
    semantics: ContinuePropagation = pass to the next handler
    (normal return here; RCUB dispatch continues the chain),
    StopPropagation propagates to stop the chain."""
    try:
        await _maybe_await(func(*args))
    except _PyroContinuePropagation:
        return


def _dragon_wrapper(entry):
    func = entry["func"]
    filt = entry["filter"]

    async def handler(event, _func=func, _filter=filt):
        message = _PyroMessage._from_event(event)
        await message._prefetch_reply()
        if not await _filter._check_async(message):
            return
        await _dragon_call(_func, _DRAGON_CLIENT, message)

    handler.__name__ = getattr(func, "__name__", "handler")
    return handler


def _dragon_raw_update_from_event(event):
    """Sidecar raw event -> pyrogram raw update object. Rust
    serializes most updates as type name + debug string plus a
    few typed fields; UpdateServiceNotification's type/message
    are recovered from the debug text when present."""
    raw = getattr(event, "raw", None)
    type_name = getattr(event, "raw_type", None) \
        or getattr(raw, "__tl_type__", None) or "Update"
    fields = {}
    if raw is not None:
        for key, value in vars(raw).items():
            if not key.startswith("_") and key != "debug":
                fields[key] = value
    debug = getattr(raw, "debug", "") or ""
    if type_name == "UpdateServiceNotification":
        type_match = re.search(r'type:\s*"([^"]*)"', debug)
        message_match = re.search(
            r'message:\s*"((?:[^"\\]|\\.)*)"', debug)
        fields.setdefault("type", type_match.group(1)
                          if type_match else "")
        fields.setdefault("message", message_match.group(1)
                          if message_match else "")
        fields.setdefault("popup", "popup: true" in debug)
        return _PyroRawUpdateServiceNotification(**fields)
    return _pyro_raw_type_class(str(type_name))(**fields)


def _dragon_register_entry(entry, display, docs=None):
    """Register one pending/runtime entry in the sidecar
    registries; returns a record for remove_handler/unload."""
    docs = docs or {}
    func, filt = entry["func"], entry["filter"]
    kind = entry.get("kind", "message")
    record = {"kind": kind, "stem": entry.get("stem"),
              "func": func, "entries": [], "commands": []}
    if kind == "callback":
        async def _cb(event, data=None, _func=func, _filter=filt):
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
            if not await _filter._check_async(query):
                return
            await _dragon_call(_func, _DRAGON_CLIENT, query)

        registry_entry = {
            "handler": _cb, "module": display, "pattern": None,
            "name": getattr(func, "__name__", "callback"),
            "security": 0}
        _STATE.callback_handlers.append(registry_entry)
        record["entries"].append(
            ("callback_handlers", registry_entry))
    elif kind == "inline":
        async def _iq(event, _func=func, _filter=filt):
            query = _PyroInlineQuery(
                from_user=_PyroUser(Entity(
                    event.sender_id, kind="user"))
                if event.sender_id else None,
                query=event.text or "", _event=event)
            if not await _filter._check_async(query):
                return
            await _dragon_call(_func, _DRAGON_CLIENT, query)

        existing = _STATE.inline_handlers.get("")
        if existing is not None:
            prev = existing["handler"]

            async def _chained(event, _prev=prev, _iq=_iq):
                await _prev(event)
                await _iq(event)

            existing["handler"] = _chained
            record["entries"].append(("inline_chain", existing))
        else:
            registry_entry = {
                "handler": _iq, "module": display,
                "name": getattr(func, "__name__", "inline"),
                "security": 0}
            _STATE.inline_handlers[""] = registry_entry
            record["entries"].append(
                ("inline_handlers", registry_entry))
    elif kind == "raw":
        async def _raw(event, _func=func):
            update = _dragon_raw_update_from_event(event)
            await _dragon_call(
                _func, _DRAGON_CLIENT, update, {}, {})

        registry_entry = _register_event_handler(
            _raw, "raw", {}, display,
            "%s#%d" % (getattr(func, "__name__", "raw"),
                       entry["seq"]))
        record["entries"].append(("event_handlers", registry_entry))
    elif kind == "deleted":
        async def _deleted(event, _func=func, _filter=filt):
            messages = []
            for message_id in (getattr(event, "deleted_ids", None)
                               or []):
                message = _PyroMessage(Event(
                    text="", chat_id=event.chat_id, sender_id=0,
                    outgoing=False, message_id=int(message_id)))
                message._client = _DRAGON_CLIENT
                messages.append(message)
            if messages and not await _filter._check_async(
                    messages[0]):
                return
            await _dragon_call(_func, _DRAGON_CLIENT, messages)

        registry_entry = _register_event_handler(
            _deleted, "messagedeleted", {}, display,
            "%s#%d" % (getattr(func, "__name__", "deleted"),
                       entry["seq"]))
        record["entries"].append(("event_handlers", registry_entry))
    elif kind == "user_status":
        async def _status(event, _func=func, _filter=filt):
            user = _PyroUser(Entity(
                getattr(event, "user_id", None)
                or event.sender_id or 0, kind="user"))
            if not await _filter._check_async(
                    _PyroMessage._from_event(event)):
                return
            await _dragon_call(_func, _DRAGON_CLIENT, user)

        registry_entry = _register_event_handler(
            _status, "userupdate", {}, display,
            "%s#%d" % (getattr(func, "__name__", "user_status"),
                       entry["seq"]))
        record["entries"].append(("event_handlers", registry_entry))
    else:
        wrapper = _dragon_wrapper(entry)
        commands = filt.commands()
        if commands and not entry["edited"] \
                and filt.requires_me is not False:
            for command in commands:
                doc = docs.get(command, "")
                meta = {"doc": doc, "doc_ru": doc, "doc_en": doc} \
                    if doc else {}
                _register_command(command, wrapper, display, meta,
                                  stem=entry.get("stem"))
                record["commands"].append(command)
        else:
            def check(event, _filter=filt):
                return _filter._check(
                    _PyroMessage._from_event(event))

            registry_entry = _register_event_handler(
                wrapper,
                "messageedited" if entry["edited"]
                else "newmessage",
                {"func": check}, display,
                "%s#%d" % (getattr(func, "__name__", "handler"),
                           entry["seq"]))
            record["entries"].append(
                ("event_handlers", registry_entry))
    _DRAGON_REGISTRATIONS.setdefault(func, []).append(record)
    return record


def _dragon_unregister_record(record):
    if not record:
        return False
    removed = False
    for registry_name, registry_entry in record.get("entries", []):
        if registry_name == "event_handlers":
            if registry_entry in _STATE.event_handlers:
                _STATE.event_handlers.remove(registry_entry)
                removed = True
        elif registry_name == "callback_handlers":
            if registry_entry in _STATE.callback_handlers:
                _STATE.callback_handlers.remove(registry_entry)
                removed = True
        elif registry_name == "inline_handlers":
            if _STATE.inline_handlers.get("") is registry_entry:
                _STATE.inline_handlers.pop("", None)
                removed = True
        # inline_chain: a chained handler cannot be unchained
        # safely; it stays until the next module reload.
    for command in record.get("commands", []):
        entry = _STATE.commands.get(command)
        if entry is not None and entry.get("stem") == \
                record.get("stem"):
            _STATE.commands.pop(command, None)
            removed = True
    func = record.get("func")
    records = _DRAGON_REGISTRATIONS.get(func)
    if records and record in records:
        records.remove(record)
        if not records:
            _DRAGON_REGISTRATIONS.pop(func, None)
    return removed


def _dragon_remove_handler(handler):
    """Client.remove_handler: by handler object or callback."""
    callback = getattr(handler, "callback", handler)
    records = list(_DRAGON_REGISTRATIONS.get(callback) or [])
    removed = False
    for record in records:
        removed = _dragon_unregister_record(record) or removed
    return removed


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
        if entry.get("registered"):
            continue
        entry["record"] = _dragon_register_entry(
            entry, display, docs)
        entry["registered"] = True
    return instance



# ------------------------------------------------------------------
class _PyroPollType(str, _enum.Enum):
    REGULAR = "regular"
    QUIZ = "quiz"


class _PyroPollOption(_PyroObject):
    def __init__(self, text=None, voter_count=0, data=None,
                 **fields):
        super().__init__(fields.pop("client", None))
        self.text = text
        self.voter_count = voter_count or 0
        self.data = data


class _PyroPoll(_PyroObject):
    """pyrogram.types.Poll container."""

    def __init__(self, id=None, question=None, options=None,
                 total_voter_count=0, is_closed=False,
                 is_anonymous=True, type=None, **fields):
        super().__init__(fields.pop("client", None))
        self.id = id
        self.question = question or ""
        self.options = [
            option if isinstance(option, _PyroPollOption)
            else _PyroPollOption(
                text=getattr(option, "text", None)
                or (option.get("text") if isinstance(option, dict)
                    else str(option)),
                voter_count=getattr(option, "voter_count", None)
                or (option.get("voter_count")
                    if isinstance(option, dict) else 0))
            for option in (options or [])]
        self.total_voter_count = total_voter_count or 0
        self.is_closed = bool(is_closed)
        self.is_anonymous = bool(is_anonymous)
        self.type = type or _PyroPollType.REGULAR
        self.allows_multiple_answers = fields.get(
            "allows_multiple_answers")
        self.correct_option_id = fields.get("correct_option_id")
        self.explanation = fields.get("explanation")
        self.open_period = fields.get("open_period")
        self.close_date = fields.get("close_date")


class _PyroContainer(_PyroObject):
    """Generic pyrogram.types container (Contact/Location/...):
    kwargs become attributes."""

    def __init__(self, **fields):
        super().__init__(fields.pop("client", None))
        for key, value in fields.items():
            setattr(self, key, value)


class _PyroContact(_PyroContainer):
    pass


class _PyroLocation(_PyroContainer):
    pass


class _PyroVenue(_PyroContainer):
    pass


class _PyroDice(_PyroContainer):
    pass


class _PyroGame(_PyroContainer):
    pass


class _PyroWebPage(_PyroContainer):
    pass


class _PyroChatReactions(_PyroContainer):
    pass


class _PyroReaction(_PyroContainer):
    pass


class _PyroMessageReactions(_PyroContainer):
    pass


# Registration
# ------------------------------------------------------------------

class _PyroRawFunctionsNamespaceModule(_DragonHonestModule):
    """pyrogram.raw.functions.<ns>: any PascalCase name is a raw
    function class; invoke() decides support honestly."""

    def __getattr__(self, name):
        if name[:1].isupper():
            cls = _pyro_raw_function_class(
                self.__name__.rpartition(".")[2], name)
            setattr(self, name, cls)
            return cls
        return super().__getattr__(name)


class _PyroRawTypesModule(_DragonHonestModule):
    """pyrogram.raw.types: any PascalCase name is a raw type."""

    def __getattr__(self, name):
        if name[:1].isupper():
            cls = _pyro_raw_type_class(name)
            setattr(self, name, cls)
            return cls
        return super().__getattr__(name)


# pyrogram.utils basics (peer id arithmetic + timestamps).
_PYRO_MIN_USER_ID = 0
_PYRO_MAX_USER_ID = 999999999999
_PYRO_MIN_CHAT_ID = -999999999999
_PYRO_MAX_CHAT_ID = -1
_PYRO_MIN_CHANNEL_ID = -1999999999999
_PYRO_MAX_CHANNEL_ID = -1000000000000


def _pyro_get_channel_id(peer_id):
    peer_id = int(peer_id)
    return _PYRO_MAX_CHANNEL_ID - peer_id if peer_id < 0 \
        else peer_id


def _pyro_get_peer_id(peer):
    """Raw peer -> marked (Bot-API) id."""
    if isinstance(peer, int):
        return peer
    if isinstance(peer, _PyroRawPeerUser):
        return int(peer.user_id or 0)
    if isinstance(peer, _PyroRawPeerChat):
        return -abs(int(peer.chat_id or 0))
    if isinstance(peer, _PyroRawPeerChannel):
        return -1000000000000 - abs(int(peer.channel_id or 0))
    if hasattr(peer, "_marked_id"):
        return peer._marked_id()
    return _chat_id_from_ref(peer)


def _pyro_get_raw_peer_id(peer):
    """Raw peer -> bare id (admlist dict keys)."""
    if isinstance(peer, int):
        marked = peer
        if marked <= -1000000000000:
            return -1000000000000 - marked
        return abs(marked)
    for attr in ("user_id", "chat_id", "channel_id"):
        value = getattr(peer, attr, None)
        if value is not None:
            return abs(int(value))
    return abs(_pyro_get_peer_id(peer) or 0)


def _pyro_get_peer_type(peer_id):
    peer_id = int(peer_id)
    if peer_id > 0:
        return "user"
    if peer_id <= _PYRO_MAX_CHANNEL_ID:
        return "channel"
    return "chat"


def _pyro_datetime_to_timestamp(value):
    if value is None:
        return None
    if isinstance(value, (int, float)):
        return int(value)
    return int(value.timestamp())


def _pyro_timestamp_to_datetime(value):
    if value is None:
        return None
    return datetime.datetime.fromtimestamp(
        int(value), datetime.timezone.utc)


def register_dragon_compat(shared):
    # pyrogram.errors: aliases of the sidecar RPC error classes,
    # so `except FloodWait` catches what the RPC layer raises.
    # The sidecar names classes after the Telegram error code
    # (CHAT_FORWARDS_RESTRICTED -> ChatForwardsRestrictedError),
    # so the pyrogram name maps to that class.
    if not hasattr(FloodWaitError, "value"):
        FloodWaitError.value = property(
            lambda self: getattr(self, "seconds", 0))

    def err(pyrogram_name, code=None, http_code=400):
        cls = _rpc_error_class(
            (code or pyrogram_name) + "Error")
        if not hasattr(cls, "CODE"):
            cls.CODE = http_code
            cls.NAME = pyrogram_name
            cls.ID = pyrogram_name
            cls.MESSAGE = pyrogram_name
        return cls

    errors = {
        "RPCError": RPCError,
        "FloodWait": FloodWaitError,
        "FloodPremiumWait": _rpc_error_class(
            "FloodPremiumWaitError"),
        "SlowmodeWait": _rpc_error_class("SlowModeWaitError"),
        "MessageNotModified": err("MessageNotModified"),
        "MessageIdInvalid": err("MessageIdInvalid"),
        "MsgIdInvalid": err("MessageIdInvalid", "MsgIdInvalid"),
        "PeerIdInvalid": err("PeerIdInvalid"),
        "ChatIdInvalid": err("ChatIdInvalid"),
        "UserIdInvalid": err("UserIdInvalid"),
        "ChatWriteForbidden": err("ChatWriteForbidden", http_code=403),
        "ChannelPrivate": err("ChannelPrivate", http_code=400),
        "ChannelInvalid": err("ChannelInvalid"),
        "UserNotParticipant": err("UserNotParticipant"),
        "ChatAdminRequired": err("ChatAdminRequired", http_code=403),
        "UserAdminInvalid": err("UserAdminInvalid", http_code=403),
        "ChatForwardsRestricted": err(
            "ChatForwardsRestricted", http_code=403),
        "UsernameNotOccupied": err("UsernameNotOccupied"),
        "UsernameInvalid": err("UsernameInvalid"),
        "UsernameOccupied": err("UsernameOccupied"),
        "BotMethodInvalid": err("BotMethodInvalid"),
        "FileReferenceExpired": err("FileReferenceExpired"),
        "MediaEmpty": err("MediaEmpty"),
        "Unauthorized": err("Unauthorized", http_code=401),
        "AuthKeyUnregistered": err(
            "AuthKeyUnregistered", http_code=401),
        "SessionRevoked": err("SessionRevoked", http_code=401),
        "SessionExpired": err("SessionExpired", http_code=401),
        "UserDeactivated": err("UserDeactivated", http_code=401),
        "UserDeactivatedBan": err(
            "UserDeactivatedBan", http_code=401),
        "PhoneNumberInvalid": err("PhoneNumberInvalid"),
        "PhoneCodeInvalid": err("PhoneCodeInvalid"),
        "PhoneCodeExpired": err("PhoneCodeExpired"),
        "PasswordHashInvalid": err("PasswordHashInvalid"),
        "NotAcceptable": err("NotAcceptable", http_code=406),
        "BadRequest": err("BadRequest"),
        "Forbidden": err("Forbidden", http_code=403),
        "NotFound": err("NotFound", http_code=404),
        "InternalServerError": err(
            "InternalServerError", http_code=500),
        "SeeOther": err("SeeOther", http_code=303),
        "ChatRestricted": err("ChatRestricted", http_code=403),
        "UserBannedInChannel": err(
            "UserBannedInChannel", http_code=403),
        "UserBlocked": err("UserBlocked", http_code=403),
        "InputUserDeactivated": err("InputUserDeactivated"),
        "MessageDeleteForbidden": err(
            "MessageDeleteForbidden", http_code=403),
        "MessageAuthorRequired": err(
            "MessageAuthorRequired", http_code=403),
        "ChatSendMediaForbidden": err(
            "ChatSendMediaForbidden", http_code=403),
        "MediaCaptionTooLong": err("MediaCaptionTooLong"),
        "InviteHashExpired": err("InviteHashExpired"),
        "InviteHashInvalid": err("InviteHashInvalid"),
        "UsersTooMuch": err("UsersTooMuch"),
        "ChannelsTooMuch": err("ChannelsTooMuch"),
        "AdminsTooMuch": err("AdminsTooMuch"),
        "BotsTooMuch": err("BotsTooMuch"),
        "MessageTooLong": err("MessageTooLong"),
        "EntitiesTooLong": err("EntitiesTooLong"),
        "PhotoInvalidDimensions": err("PhotoInvalidDimensions"),
        "FilePartInvalid": err("FilePartInvalid"),
        "FilePartMissing": err("FilePartMissing"),
        "SearchQueryEmpty": err("SearchQueryEmpty"),
        "ChatNotModified": err("ChatNotModified"),
        "UserAlreadyParticipant": err("UserAlreadyParticipant"),
        "UserKicked": err("UserKicked", http_code=403),
        "UserCreator": err("UserCreator", http_code=403),
        "ChatCreatorRequired": err(
            "ChatCreatorRequired", http_code=403),
        "RightForbidden": err("RightForbidden", http_code=403),
        "PrivacyRestricted": err("PrivacyRestricted", http_code=403),
        "UserPrivacyRestricted": err(
            "UserPrivacyRestricted", http_code=403),
        "BotGroupsBlocked": err("BotGroupsBlocked", http_code=403),
        "BotInlineDisabled": err("BotInlineDisabled"),
        "MessageEmpty": err("MessageEmpty"),
        "QueryIdInvalid": err("QueryIdInvalid"),
        "DataInvalid": err("DataInvalid"),
        "TypeInvalid": err("TypeInvalid"),
        "UrlInvalid": err("UrlInvalid"),
        "ButtonDataInvalid": err("ButtonDataInvalid"),
        "ButtonUrlInvalid": err("ButtonUrlInvalid"),
        "ReplyMarkupInvalid": err("ReplyMarkupInvalid"),
        "InlineResultExpired": err("InlineResultExpired"),
        "MediaInvalid": err("MediaInvalid"),
        "PhotoInvalid": err("PhotoInvalid"),
        "VideoInvalid": err("VideoInvalid"),
        "DocumentInvalid": err("DocumentInvalid"),
        "AudioInvalid": err("AudioInvalid"),
        "VoiceInvalid": err("VoiceInvalid"),
        "StickerInvalid": err("StickerInvalid"),
        "GifInvalid": err("GifInvalid"),
        "WebpageCurlFailed": err("WebpageCurlFailed"),
        "WebpageMediaEmpty": err("WebpageMediaEmpty"),
        "Timeout": err("Timeout", http_code=500),
        "TimedOut": err("TimedOut", http_code=500),
        "ServerError": err("ServerError", http_code=500),
        "NetworkMigrate": err("NetworkMigrate", http_code=303),
        "PhoneMigrate": err("PhoneMigrate", http_code=303),
        "UserMigrate": err("UserMigrate", http_code=303),
        "FileMigrate": err("FileMigrate", http_code=303),
        "StatsMigrate": err("StatsMigrate", http_code=303),
    }
    if not hasattr(RPCError, "CODE"):
        RPCError.CODE = 400
        RPCError.NAME = "RPCError"
        RPCError.ID = "RPCError"
        RPCError.MESSAGE = "RPCError"
    FloodWaitError.CODE = 420
    FloodWaitError.NAME = "FloodWait"
    FloodWaitError.ID = "FLOOD_WAIT_X"
    FloodWaitError.MESSAGE = \
        "A wait of {value} seconds is required"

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
        Dialog=_PyroDialog, ChatPermissions=_PyroChatPermissions,
        ChatPrivileges=_PyroChatPrivileges,
        ChatPhoto=_PyroChatPhoto, Restriction=_PyroRestriction,
        Object=_PyroObject, List=_PyroList, Str=_PyroStr,
        Poll=_PyroPoll, PollOption=_PyroPollOption,
        Contact=_PyroContact, Location=_PyroLocation,
        Venue=_PyroVenue, Dice=_PyroDice, Game=_PyroGame,
        WebPage=_PyroWebPage, ChatReactions=_PyroChatReactions,
        Reaction=_PyroReaction,
        MessageReactions=_PyroMessageReactions)
    for _name, _cls in list(vars(types_mod).items()):
        if isinstance(_cls, type) and _cls.__name__.startswith(
                "_Pyro"):
            _cls.__name__ = _name
            _cls.__qualname__ = _name
    for _name, _cls in _PYRO_RAW_TYPE_CLASSES.items():
        _cls.__name__ = _name
        _cls.__qualname__ = _name
    _dragon_make_module(
        "pyrogram.types.object", Object=_PyroObject)
    filters_mod = _dragon_make_module(
        "pyrogram.filters", **_PYRO_FILTERS)
    enums_mod = _dragon_make_module(
        "pyrogram.enums", package=True,
        ParseMode=_PyroParseMode, ChatType=_PyroChatType,
        MessageEntityType=_PyroMessageEntityType,
        MessageMediaType=_PyroMessageMediaType,
        ChatMemberStatus=_PyroChatMemberStatus,
        UserStatus=_PyroUserStatus,
        ChatMembersFilter=_PyroChatMembersFilter,
        MessagesFilter=_PyroMessagesFilter,
        ChatAction=_PyroChatAction, PollType=_PyroPollType)
    for submodule, attr, value in (
            ("parse_mode", "ParseMode", _PyroParseMode),
            ("chat_type", "ChatType", _PyroChatType),
            ("message_entity_type", "MessageEntityType",
             _PyroMessageEntityType),
            ("message_media_type", "MessageMediaType",
             _PyroMessageMediaType),
            ("chat_member_status", "ChatMemberStatus",
             _PyroChatMemberStatus),
            ("user_status", "UserStatus", _PyroUserStatus),
            ("chat_members_filter", "ChatMembersFilter",
             _PyroChatMembersFilter),
            ("messages_filter", "MessagesFilter",
             _PyroMessagesFilter),
            ("chat_action", "ChatAction", _PyroChatAction)):
        _dragon_make_module(
            "pyrogram.enums." + submodule, **{attr: value})
    errors_mod = _dragon_make_module(
        "pyrogram.errors", package=True, **errors)
    _dragon_make_module("pyrogram.errors.exceptions",
                        package=True)
    for submodule, names in (
            ("bad_request_400", (
                "BadRequest", "PeerIdInvalid", "ChatIdInvalid",
                "UserIdInvalid", "MessageIdInvalid",
                "UsernameInvalid", "UsernameNotOccupied",
                "UsernameOccupied", "PhoneNumberInvalid",
                "PhoneCodeInvalid", "PhoneCodeExpired",
                "PasswordHashInvalid", "BotMethodInvalid",
                "MediaEmpty", "ChannelPrivate", "ChannelInvalid",
                "UserNotParticipant", "InviteHashExpired",
                "InviteHashInvalid", "MessageTooLong",
                "SearchQueryEmpty", "ChatNotModified",
                "UserAlreadyParticipant", "DataInvalid",
                "TypeInvalid", "UrlInvalid", "ButtonDataInvalid",
                "ButtonUrlInvalid", "ReplyMarkupInvalid",
                "MediaInvalid", "PhotoInvalid", "VideoInvalid",
                "DocumentInvalid", "AudioInvalid", "VoiceInvalid",
                "StickerInvalid", "GifInvalid", "MessageEmpty",
                "QueryIdInvalid", "InlineResultExpired",
                "FileReferenceExpired", "InputUserDeactivated",
                "MessageNotModified", "EntitiesTooLong",
                "PhotoInvalidDimensions", "FilePartInvalid",
                "FilePartMissing", "UsersTooMuch",
                "ChannelsTooMuch", "AdminsTooMuch", "BotsTooMuch",
                "WebpageCurlFailed", "WebpageMediaEmpty",
                "BotInlineDisabled", "MediaCaptionTooLong")),
            ("unauthorized_401", (
                "Unauthorized", "AuthKeyUnregistered",
                "SessionRevoked", "SessionExpired",
                "UserDeactivated", "UserDeactivatedBan")),
            ("forbidden_403", (
                "Forbidden", "ChatWriteForbidden",
                "ChatAdminRequired", "UserAdminInvalid",
                "ChatForwardsRestricted", "ChatRestricted",
                "UserBannedInChannel", "UserBlocked",
                "MessageDeleteForbidden", "MessageAuthorRequired",
                "ChatSendMediaForbidden", "UserKicked",
                "UserCreator", "ChatCreatorRequired",
                "RightForbidden", "PrivacyRestricted",
                "UserPrivacyRestricted", "BotGroupsBlocked")),
            ("not_found_404", ("NotFound",)),
            ("not_acceptable_406", ("NotAcceptable",)),
            ("flood_420", ("FloodWait", "FloodPremiumWait",
                           "SlowmodeWait")),
            ("internal_server_error_500", (
                "InternalServerError", "Timeout", "TimedOut",
                "ServerError")),
            ("see_other_303", (
                "SeeOther", "NetworkMigrate", "PhoneMigrate",
                "UserMigrate", "FileMigrate", "StatsMigrate"))):
        _dragon_make_module(
            "pyrogram.errors.exceptions." + submodule,
            **{name: errors[name] for name in names
               if name in errors})
    handlers_mod = _dragon_make_module(
        "pyrogram.handlers",
        MessageHandler=_PyroMessageHandler,
        EditedMessageHandler=_PyroEditedMessageHandler,
        CallbackQueryHandler=_PyroCallbackQueryHandler,
        InlineQueryHandler=_PyroInlineQueryHandler,
        RawUpdateHandler=_PyroRawUpdateHandler,
        DeletedMessagesHandler=_PyroDeletedMessagesHandler,
        UserStatusHandler=_PyroUserStatusHandler)

    # pyrogram.raw: functions.<ns> / types, dynamically shaped.
    raw_types_mod = _PyroRawTypesModule("pyrogram.raw.types")
    raw_types_mod.__file__ = "<rcub_sidecar pyrogram.raw.types>"
    raw_types_mod.__package__ = "pyrogram.raw"
    raw_types_mod.__path__ = []
    sys.modules["pyrogram.raw.types"] = raw_types_mod
    functions_mod = _dragon_make_module(
        "pyrogram.raw.functions", package=True)
    for namespace in (
            "account", "auth", "bots", "channels", "contacts",
            "folders", "help", "messages", "payments", "photos",
            "stories", "updates", "upload", "users", "langpack",
            "phone", "stats", "stickers", "premium", "smsjobs",
            "fragment", "aicompose", "business"):
        module = _PyroRawFunctionsNamespaceModule(
            "pyrogram.raw.functions." + namespace)
        module.__file__ = \
            "<rcub_sidecar pyrogram.raw.functions.%s>" % namespace
        module.__package__ = "pyrogram.raw.functions"
        sys.modules[module.__name__] = module
        setattr(functions_mod, namespace, module)
    raw_mod = _dragon_make_module(
        "pyrogram.raw", package=True,
        functions=functions_mod, types=raw_types_mod)
    sys.modules["pyrogram.raw.types"] = raw_types_mod
    raw_mod.types = raw_types_mod

    utils_mod = _dragon_make_module(
        "pyrogram.utils",
        MIN_USER_ID=_PYRO_MIN_USER_ID,
        MAX_USER_ID=_PYRO_MAX_USER_ID,
        MIN_CHAT_ID=_PYRO_MIN_CHAT_ID,
        MAX_CHAT_ID=_PYRO_MAX_CHAT_ID,
        MIN_CHANNEL_ID=_PYRO_MIN_CHANNEL_ID,
        MAX_CHANNEL_ID=_PYRO_MAX_CHANNEL_ID,
        get_channel_id=_pyro_get_channel_id,
        get_peer_id=_pyro_get_peer_id,
        get_raw_peer_id=_pyro_get_raw_peer_id,
        get_peer_type=_pyro_get_peer_type,
        datetime_to_timestamp=_pyro_datetime_to_timestamp,
        timestamp_to_datetime=_pyro_timestamp_to_datetime)
    _dragon_make_module(
        "pyrogram", package=True,
        Client=_PyroClient, filters=filters_mod, types=types_mod,
        enums=enums_mod, errors=errors_mod, handlers=handlers_mod,
        raw=raw_mod, utils=utils_mod,
        idle=_pyro_idle, StopPropagation=StopPropagation,
        ContinuePropagation=_PyroContinuePropagation,
        __version__="2.0.106+rcub-dragon-compat")

    # Dragon's own utils package (top-level, as in Dragon-Userbot).
    _dragon_make_module("utils", package=True)
    misc_mod = _DragonMiscModule("utils.misc")
    misc_mod.__file__ = "<rcub_sidecar utils.misc>"
    misc_mod.__package__ = "utils"
    misc_mod.modules_help = _DRAGON_MODULES_HELP
    misc_mod.requirements_list = _DRAGON_REQUIREMENTS_LIST
    misc_mod.python_version = "%d.%d.%d" % sys.version_info[:3]
    misc_mod.userbot_version = "4.0.0"
    misc_mod.gitrepo = _DragonGitRepo()
    sys.modules["utils.misc"] = misc_mod
    sys.modules["utils"].misc = misc_mod
    _dragon_make_module(
        "utils.scripts",
        import_library=_dragon_import_library,
        format_exc=_dragon_format_exc,
        text=_dragon_text,
        with_reply=_dragon_with_reply,
        interact_with=_dragon_interact_with,
        interact_with_to_delete=_DRAGON_INTERACT_TO_DELETE,
        format_module_help=_dragon_format_module_help,
        format_small_module_help=_dragon_format_small_module_help,
        resize_image=_dragon_resize_image,
        restart=_dragon_restart,
        load_module=_dragon_load_module,
        unload_module=_dragon_unload_module,
        parse_meta_comments=_dragon_parse_meta_comments)
    _dragon_make_module(
        "utils.db", db=_DRAGON_DB,
        Database=_dragon_database_class())
    # utils.config: only the non-secret surface. api_id/api_hash
    # stay honest AttributeErrors instead of fake credentials.
    _dragon_make_module(
        "utils.config",
        modules_repo_branch=os.environ.get(
            "MODULES_REPO_BRANCH", "master"),
        db_type="sqlite", db_url="", db_name="",
        test_server=False)
    _dragon_make_module(
        "utils.conv", Conversation=_DragonConversation)

    shared["dragon.client"] = _DRAGON_CLIENT
    shared["dragon.modules_help"] = _DRAGON_MODULES_HELP
