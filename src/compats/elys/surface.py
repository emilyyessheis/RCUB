# Elys surface completion: import-leak names, class methods and
# periphery semantics so the elys.* tree matches upstream
# (ZavozDevs/Elys v0.1.1) name for name. Real facades over the
# sidecar where possible; honest NotImplementedError only where
# the transport/kernel is Rust-owned. Called at the end of
# register_elys_compat, after every elys module exists.

import bisect as _bisect
import collections as _collections
import copy as _copy
import dataclasses as _dataclasses
import datetime as _datetime
import functools as _functools
import gc as _gc
import getpass as _getpass
import linecache as _linecache
import platform as _platform
import typing as _typing
import urllib.parse as _urlparse_mod
import uuid as _uuid


def _elys_tl(name):
    """TL type/function class from the telethon stub registry."""
    try:
        return _tl_type_class(name)
    except Exception:
        return type(name, (), {
            "__init__": lambda self, *a, **k: setattr(
                self, "args", a) or setattr(self, "kwargs", k)})


def _elys_error(name):
    errors = sys.modules.get("telethon.errors")
    cls = getattr(errors, name, None) if errors else None
    if cls is None:
        cls = type(name, (Exception,), {})
    return cls


def _elys_set(mod, name, value):
    if not hasattr(mod, name):
        setattr(mod, name, value)
    return getattr(mod, name)


def _elys_replace_all_refs(replace_from, replace_to):
    """elys._reference_finder.replace_all_refs: gc-based best
    effort reference replacement (upstream semantics)."""
    _gc.collect()
    for referrer in _gc.get_referrers(replace_from):
        if isinstance(referrer, dict):
            for key, value in list(referrer.items()):
                if value is replace_from:
                    referrer[key] = replace_to
        elif isinstance(referrer, list):
            for index, value in enumerate(referrer):
                if value is replace_from:
                    referrer[index] = replace_to
    return replace_from


def _elys_surface_fill():
    package = sys.modules["elys"]
    loader = sys.modules["elys.loader"]
    utils = sys.modules["elys.utils"]
    main_mod = sys.modules["elys.main"]
    security = sys.modules["elys.security"]
    types_mod = sys.modules["elys.types"]
    translations = sys.modules["elys.translations"]
    validators = sys.modules["elys.validators"]
    database_mod = sys.modules["elys.database"]
    inline_mod = sys.modules["elys.inline"]
    base_dir = os.path.dirname(os.path.abspath(_DB_PATH))

    elystl = sys.modules.get("elystl")
    tl_utils = sys.modules.get("elystl.utils")
    html_parser = sys.modules.get("elystl.extensions.html")
    hints = sys.modules.get("elystl.hints")
    events_mod = sys.modules.get("telethon.events")
    sessions_mod = sys.modules.get("telethon.sessions")
    parser = None
    if tl_utils is not None and hasattr(
            tl_utils, "sanitize_parse_mode"):
        parser = tl_utils.sanitize_parse_mode("html")

    client_cls = sys.modules["elys.tl_cache"].CustomTelegramClient
    db_cls = database_mod.Database
    module_cls = loader.Module

    # --- generic import-leak fill for every elys.* module ---
    generic = {
        "utils": utils, "main": main_mod, "security": security,
        "loader": loader, "database": database_mod,
        "translations": translations, "validators": validators,
        "types": types_mod, "events": events_mod,
        "Callable": _typing.Callable, "Coroutine": _typing.Coroutine,
        "Literal": _typing.Literal, "NamedTuple": _typing.NamedTuple,
        "Path": pathlib.Path, "urlparse": _urlparse_mod.urlparse,
        "deepcopy": _copy.deepcopy, "getpass": _getpass,
        "timedelta": _datetime.timedelta,
        "dataclass": _dataclasses.dataclass,
        "field": _dataclasses.field,
        "FunctionType": types.FunctionType,
        "wraps": _functools.wraps, "uuid4": _uuid.uuid4,
        "CustomTelegramClient": client_cls, "Database": db_cls,
        "Module": module_cls, "Modules": loader.Modules,
        "Command": loader.Command,
        "JSONSerializable": getattr(loader, "JSONSerializable",
                                    _typing.Any),
        "EntityLike": getattr(hints, "EntityLike", _typing.Any),
        "ListLike": getattr(types_mod, "ListLike", _typing.Any),
        "parser": parser, "hints": hints,
        "html_parser": html_parser, "tl_utils": tl_utils,
        "fw_protect": _UTILS_ATTRS.get("fw_protect"),
        "run_sync": _UTILS_ATTRS.get("run_sync"),
        "invite_inline_bot": _UTILS_ATTRS.get("invite_inline_bot"),
        "get_display_name": getattr(tl_utils, "get_display_name",
                                    None),
        "is_list_like": getattr(tl_utils, "is_list_like", None),
        "escape_html": _UTILS_ATTRS.get("escape_html"),
        "relocate_entities": _UTILS_ATTRS.get("relocate_entities"),
        "emoji_pattern": _UTILS_ATTRS.get("emoji_pattern"),
        "get_chat_id": _UTILS_ATTRS.get("get_chat_id"),
        "FormattingEntity": _UTILS_ATTRS.get("FormattingEntity"),
    }
    elys_modules = {
        name: mod for name, mod in list(sys.modules.items())
        if name == "elys" or name.startswith("elys.")}
    for name, mod in elys_modules.items():
        _elys_set(mod, "logger", logging.getLogger(name))
        for key, value in generic.items():
            if value is not None:
                _elys_set(mod, key, value)

    # TL / error leaks: any CamelCase name upstream imported
    # from elystl resolves through the stub registry.
    tl_leaks = (
        "Message User Channel Chat ChannelForbidden ChannelFull "
        "UserFull DialogFilter InputPeerUser InputGeoPoint "
        "InputDocument InputReplyToMessage MessageMediaDocument "
        "MessageMediaPhoto MessageMediaWebPage MessageReplyHeader "
        "ChatParticipantAdmin ChatParticipantCreator ForumTopic "
        "ForumTopicDeleted PeerUser PeerChat PeerChannel "
        "InputPeerNotifySettings ChatAdminRights TLObject "
        "TLRequest DocumentAttributeAudio Button "
        "MessageEntityBankCard MessageEntityBlockquote "
        "MessageEntityBold MessageEntityBotCommand "
        "MessageEntityCashtag MessageEntityCode "
        "MessageEntityEmail MessageEntityHashtag "
        "MessageEntityItalic MessageEntityMention "
        "MessageEntityMentionName MessageEntityPhone "
        "MessageEntityPre MessageEntitySpoiler "
        "MessageEntityStrike MessageEntityTextUrl "
        "MessageEntityUnderline MessageEntityUnknown "
        "MessageEntityUrl UpdateBotChatBoost "
        "UpdateBotChatInviteRequester UpdateBotInlineSend "
        "UpdateBotMessageReaction UpdateBotMessageReactions "
        "UpdateBotPrecheckoutQuery UpdateBotShippingQuery "
        "UpdateChannelParticipant UpdateChatParticipant "
        "UpdateMessagePoll UpdateMessagePollVote "
        "UpdateNewChannelMessage Updates UpdatesCombined "
        "UpdateShort InputRichMessage InputRichMessageHTML "
        "InputRichMessageMarkdown "
        "InputSendMessageRichMessageDraftAction "
        "SendMessageTypingAction").split()
    request_leaks = (
        "GetDialogFiltersRequest UpdateDialogFilterRequest "
        "SetTypingRequest UnblockRequest GetFullChatRequest "
        "GetFullChannelRequest GetFullUserRequest "
        "CheckPasswordRequest GetPasswordRequest "
        "UpdateNotifySettingsRequest CreateChannelRequest "
        "CreateForumTopicRequest EditForumTopicRequest "
        "EditPhotoRequest GetForumTopicsRequest "
        "GetForumTopicsByIDRequest SetHistoryTTLRequest "
        "ToggleForumRequest EditAdminRequest "
        "InviteToChannelRequest EditInlineBotMessageRequest "
        "EditMessageRequest SendMessageRequest "
        "SetInlineBotResultsRequest").split()
    error_leaks = (
        "FloodWaitError RPCError ChatSendInlineForbiddenError "
        "MediaPrevInvalidError MessageIdInvalidError "
        "MessageNotModifiedError AccessTokenExpiredError "
        "AccessTokenInvalidError AuthKeyUnregisteredError "
        "AuthKeyDuplicatedError InputUserDeactivatedError "
        "UserIsBlockedError YouBlockedUserError "
        "ApiIdInvalidError PasswordHashInvalidError "
        "PhoneNumberInvalidError SessionPasswordNeededError "
        "ServerError PersistentTimestampOutdatedError "
        "TopicDeletedError").split()
    leak_targets = {
        "elys.database": ("Message", "User"),
        "elys.dispatcher": ("FloodWaitError", "Message",
                            "RPCError"),
        "elys.inline.core": tuple(
            n for n in tl_leaks + request_leaks + error_leaks),
        "elys.inline.events": ("UpdateBotInlineSend",),
        "elys.inline.form": ("ChatSendInlineForbiddenError",
                             "InputGeoPoint", "Message"),
        "elys.inline.gallery": ("ChatSendInlineForbiddenError",
                                "FloodWaitError",
                                "MediaPrevInvalidError", "Message",
                                "MessageIdInvalidError"),
        "elys.inline.list": ("ChatSendInlineForbiddenError",
                             "FloodWaitError", "Message"),
        "elys.inline.tl": ("Button", "DocumentAttributeAudio",
                           "EditInlineBotMessageRequest",
                           "EditMessageRequest",
                           "InputReplyToMessage",
                           "InputRichMessageHTML",
                           "InputRichMessageMarkdown",
                           "SendMessageRequest",
                           "SetInlineBotResultsRequest",
                           "TLObject"),
        "elys.inline.token_obtainment": ("UnblockRequest",
                                         "YouBlockedUserError"),
        "elys.inline.utils": ("FloodWaitError",
                              "MediaPrevInvalidError",
                              "MessageNotModifiedError",
                              "RPCError"),
        "elys.loader": ("TLObject",),
        "elys.log": ("FloodWaitError",
                     "PersistentTimestampOutdatedError",
                     "RPCError", "ServerError"),
        "elys.main": ("ApiIdInvalidError",
                      "AuthKeyDuplicatedError",
                      "AuthKeyUnregisteredError",
                      "CheckPasswordRequest", "FloodWaitError",
                      "GetPasswordRequest",
                      "PasswordHashInvalidError",
                      "PhoneNumberInvalidError",
                      "SessionPasswordNeededError",
                      "UnblockRequest", "YouBlockedUserError"),
        "elys.security": ("ChatParticipantAdmin",
                          "ChatParticipantCreator",
                          "GetFullChatRequest", "Message"),
        "elys.tl_cache": ("ChannelFull", "GetFullChannelRequest",
                          "GetFullUserRequest",
                          "InputReplyToMessage",
                          "InputRichMessage",
                          "InputRichMessageHTML",
                          "InputRichMessageMarkdown",
                          "InputSendMessageRichMessageDraftAction",
                          "Message", "TLRequest", "TopicDeletedError",
                          "UpdateShort", "Updates",
                          "UpdatesCombined", "User", "UserFull"),
        "elys.types": ("Channel", "ChannelForbidden",
                       "ChannelFull", "InputPeerNotifySettings",
                       "Message", "UpdateNotifySettingsRequest",
                       "UserFull"),
        "elys.utils.args": ("Message",),
        "elys.utils.entity": tuple(
            n for n in tl_leaks + request_leaks),
        "elys.utils.messages": (
            "Channel", "Chat", "InputDocument",
            "InputReplyToMessage", "Message",
            "MessageMediaDocument", "MessageMediaPhoto",
            "MessageMediaWebPage", "MessageReplyHeader"),
        "elys.utils.other": ("ChatAdminRights", "EditAdminRequest",
                             "InviteToChannelRequest"),
    }
    for mod_name, names in leak_targets.items():
        mod = sys.modules.get(mod_name)
        if mod is None:
            continue
        for name in names:
            if name in error_leaks:
                _elys_set(mod, name, _elys_error(name))
            else:
                _elys_set(mod, name, _elys_tl(name))

    # --- loader: native/patched import, mcub_compat attr ---
    def _native_import(name, *args, **kwargs):
        return importlib.import_module(name)

    def _patched_import(name, *args, **kwargs):
        # Upstream patches module globals on import; in RCUB the
        # fake packages are already installed, so a plain import
        # is the patched one.
        return importlib.import_module(name)

    _elys_set(loader, "native_import", _native_import)
    _elys_set(loader, "patched_import", _patched_import)
    _elys_set(loader, "mcub_compat",
              sys.modules.get("elys.mcub_compat"))

    # --- Module elys_* handler properties ---
    def _handler_property(getter_name):
        def getter(self):
            getter = getattr(loader, getter_name, None)
            if getter is None:
                return {}
            try:
                return getter(self)
            except Exception:
                return {}
        return property(getter, lambda self, value: None)

    for attr, getter_name in (
            ("elys_commands", "get_commands"),
            ("elys_inline_handlers", "get_inline_handlers"),
            ("elys_callback_handlers", "get_callback_handlers"),
            ("elys_watchers", "get_watchers")):
        if not hasattr(module_cls, attr):
            setattr(module_cls, attr,
                    _handler_property(getter_name))

    # --- ModuleConfig grouped_options/get_category ---
    config_cls = loader.ModuleConfig
    if not hasattr(config_cls, "grouped_options"):
        def _grouped_options(self):
            result = _collections.OrderedDict()
            groups = getattr(self, "_group_items", {}) or {}
            grouped = {}
            for group_name, items in groups.items():
                for item in items or ():
                    key = getattr(item, "option", None) or \
                        getattr(item, "key", None) or item
                    grouped[key] = group_name
            for option in self:
                result.setdefault(
                    grouped.get(option), []).append(option)
            return result

        def _get_category(self, key):
            groups = getattr(self, "_group_items", {}) or {}
            for group_name, items in groups.items():
                for item in items or ():
                    item_key = getattr(item, "option", None) or \
                        getattr(item, "key", None) or item
                    if item_key == key:
                        return group_name
            return None

        config_cls.grouped_options = _grouped_options
        config_cls.get_category = _get_category

    # --- PointerDict/List todict/tolist ---
    if not hasattr(PointerDict, "todict"):
        PointerDict.todict = lambda self: dict(self.data)
    if not hasattr(PointerList, "tolist"):
        PointerList.tolist = lambda self: list(self.data)

    # --- Database: redis/migrate/read/remote_force_save ---
    def _db_migrate_data(items):
        if not isinstance(items, dict):
            return items
        renames = {
            "HerokuInfoMod": "ElysInfoMod",
            "HerokuConfigMod": "ElysConfigMod",
            "HerokuSecurityMod": "ElysSecurityMod",
            "HikkaInfoMod": "ElysInfoMod",
            "HikkaConfigMod": "ElysConfigMod",
            "HikkaSecurityMod": "ElysSecurityMod",
        }
        migrated = {}
        for key, value in items.items():
            migrated[renames.get(key, key)] = value
        return migrated

    async def _db_remote_force_save(self=None):
        return False

    async def _db_redis_init(self=None):
        # No redis transport in RCUB; database is local JSON.
        return False

    def _db_read(self=None):
        # Local JSON database is already in memory; upstream
        # read() re-reads redis/file into self.
        return _DB

    for name, func in (("migrate_data",
                        staticmethod(_db_migrate_data)),
                       ("remote_force_save", _db_remote_force_save),
                       ("redis_init", _db_redis_init),
                       ("read", _db_read)):
        if not hasattr(Database, name):
            setattr(Database, name, func)
    if not hasattr(_DB, "_redis"):
        _DB._redis = None

    # --- Database asset semantics for elys callers: upstream
    # raises NoContentChannel instead of auto-creating one ---
    if not getattr(Database, "_rcub_elys_asset_patched", False):
        _orig_fetch_asset = Database.fetch_asset
        _orig_store_asset = Database.store_asset
        no_content = database_mod.NoContentChannel

        async def _fetch_asset(self, asset_id, *args, **kwargs):
            if _caller_framework() == "elys" and not _DB.get(
                    "elys.forums", "channel_id", None):
                raise no_content(
                    "Tried to fetch asset with non-existing "
                    "content channel.")
            return await _orig_fetch_asset(
                self, asset_id, *args, **kwargs)

        async def _store_asset(self, message, *args, **kwargs):
            if _caller_framework() == "elys" and not _DB.get(
                    "elys.forums", "channel_id", None):
                raise no_content(
                    "Tried to save asset with non-existing "
                    "content channel.")
            return await _orig_store_asset(
                self, message, *args, **kwargs)

        Database.fetch_asset = _fetch_asset
        Database.store_asset = _store_asset
        Database._rcub_elys_asset_patched = True

    # --- allmodules (loader.Modules) management gaps ---
    async def _get_approved_channel(self=None, *args, **kwargs):
        channel_id = _DB.get("elys.forums", "channel_id", None)
        if not channel_id:
            return None
        try:
            return await _CLIENT.get_entity(channel_id)
        except Exception:
            return None

    def _complete_registration(self=None, *args, **kwargs):
        return True

    async def _send_ready_one_wrapper(self=None, *args, **kwargs):
        send = getattr(_ALLMODULES, "send_ready_one", None)
        if callable(send):
            result = send(*args, **kwargs)
            if hasattr(result, "__await__"):
                return await result
            return result
        return None

    def _unregister_loops(self=None, module=None, *args, **kwargs):
        loops = getattr(_STATE, "loops", None)
        if isinstance(loops, dict) and module is not None:
            name = getattr(module, "__class__", type(module)) \
                .__name__
            for key in [k for k in loops
                        if str(k).startswith(name)]:
                task = loops.pop(key, None)
                cancel = getattr(task, "cancel", None)
                if callable(cancel):
                    cancel()
        return None

    for name, func in (
            ("get_approved_channel", _get_approved_channel),
            ("complete_registration", _complete_registration),
            ("send_ready_one_wrapper", _send_ready_one_wrapper),
            ("unregister_loops", _unregister_loops)):
        if not hasattr(_ALLMODULES, name):
            setattr(_ALLMODULES, name,
                    types.MethodType(func, _ALLMODULES))
    if not hasattr(_ALLMODULES, "log"):
        _ALLMODULES.log = logging.getLogger("elys.loader")
    allmodules_cls = type(_ALLMODULES)
    for name, func in (
            ("get_approved_channel", _get_approved_channel),
            ("complete_registration", _complete_registration),
            ("send_ready_one_wrapper", _send_ready_one_wrapper),
            ("unregister_loops", _unregister_loops)):
        if not hasattr(allmodules_cls, name):
            setattr(allmodules_cls, name, func)
    if not hasattr(allmodules_cls, "log"):
        allmodules_cls.log = logging.getLogger("elys.loader")

    # --- dispatcher ALL_TAGS + exc handlers ---
    dispatcher_mod = sys.modules["elys.dispatcher"]
    _elys_set(dispatcher_mod, "ALL_TAGS", [
        "no_commands", "only_commands", "out", "in",
        "only_messages", "editable", "no_media", "only_media",
        "only_photos", "only_videos", "only_audios", "only_docs",
        "only_stickers", "only_inline", "only_channels",
        "only_groups", "only_pm", "no_pm", "no_channels",
        "no_groups", "no_inline", "no_stickers", "no_docs",
        "no_audios", "no_videos", "no_photos", "no_forwards",
        "no_reply", "no_mention", "mention", "only_reply",
        "only_forwards", "startswith", "endswith", "contains",
        "regex", "filter", "from_id", "chat_id",
    ])
    dispatcher_cls = dispatcher_mod.CommandDispatcher
    if not hasattr(dispatcher_cls, "command_exc"):
        async def _command_exc(self, message, exception,
                               *args, **kwargs):
            logging.getLogger("elys.dispatcher").exception(
                "Command failed: %s", exception)
            return None

        async def _watcher_exc(self, message, exception,
                               *args, **kwargs):
            logging.getLogger("elys.dispatcher").exception(
                "Watcher failed: %s", exception)
            return None

        def _future_dispatcher(self, *args, **kwargs):
            return self

        dispatcher_cls.command_exc = _command_exc
        dispatcher_cls.watcher_exc = _watcher_exc
        dispatcher_cls.future_dispatcher = _future_dispatcher
    # client.dispatcher is a namespace in the sidecar; give it
    # the elys dispatcher surface modules poke at.
    client_dispatcher = getattr(_CLIENT, "dispatcher", None)
    if client_dispatcher is not None:
        for attr in ("handle_command", "handle_incoming",
                     "handle_raw", "command_exc", "watcher_exc"):
            if not hasattr(client_dispatcher, attr):
                setattr(client_dispatcher, attr,
                        _honest_raiser(
                            "elys.dispatcher." + attr,
                            "dispatch is sidecar-owned; use "
                            "@loader.command/@loader.watcher"))

    # --- inline core/form/gallery/list/utils/token ---
    inline_core = sys.modules["elys.inline.core"]
    _elys_set(inline_core, "QueryGallery",
              sys.modules["elys.inline.query_gallery"].QueryGallery)
    _elys_set(inline_core, "TelethonBot",
              sys.modules["elys.inline.tl"].TelethonBot)
    _elys_set(inline_core, "Translator", loader.Translator)
    _elys_set(inline_core, "web_document",
              sys.modules["elys.inline.tl"].web_document)
    if sessions_mod is not None:
        _elys_set(inline_core, "SQLiteSession",
                  sessions_mod.SQLiteSession)
        _elys_set(main_mod, "SQLiteSession",
                  sessions_mod.SQLiteSession)
        _elys_set(main_mod, "MemorySession",
                  sessions_mod.MemorySession)
    _elys_set(inline_core, "TelegramClient", client_cls)

    inline_form = sys.modules["elys.inline.form"]
    _elys_set(inline_form, "Placeholder", loader.Placeholder)
    _elys_set(inline_form, "fmt", translations.fmt)
    _elys_set(inline_form, "VERIFICATION_EMOJIES", list(
        "👨‍🏫👩‍🏫👨‍🎤🧑‍🎤👩‍🎤👨‍🎓👩‍🎓👩‍🍳👩‍🌾👩‍⚕️🕵️‍♀️💂‍♀️👷‍♂️👮‍♂️👴🧑‍🦳👩‍🦳👱‍♀️👩‍🦰👨‍🦱👩‍⚖️🧙‍♂️🧝‍♀️🧛‍♀️"
        "🎅🧚‍♂️🙆‍♀️🙍‍♂️👩‍👦🧶🪢🪡🧵🩲👖👕👚🦺👗👙🩱👘🥻🩴🥿🧦🥾👟👞"))
    for sub in ("gallery", "list"):
        _elys_set(sys.modules["elys.inline." + sub], "fmt",
                  translations.fmt)
    inline_events = sys.modules["elys.inline.events"]
    _elys_set(inline_events, "Event",
              getattr(events_mod, "NewMessage", object)
              if events_mod else object)
    _elys_set(inline_form, "Event",
              getattr(events_mod, "NewMessage", object)
              if events_mod else object)
    inline_utils = sys.modules["elys.inline.utils"]
    _elys_set(inline_utils, "TG_EMOJI_RE", re.compile(
        r"<tg-emoji\b[^>]*\bemoji-id\s*=\s*['\"]?\d+['\"]?[^>]*>"
        r"(.*?)</tg-emoji>", flags=re.IGNORECASE | re.DOTALL))
    _elys_set(inline_utils, "make_button",
              sys.modules["elys.inline.tl"].make_button)
    inline_query_gallery = sys.modules["elys.inline.query_gallery"]
    _elys_set(inline_query_gallery, "InlineUnit", InlineUnit)
    inline_types = sys.modules["elys.inline.types"]
    _elys_set(inline_types, "types", types_mod)

    token_mod = sys.modules["elys.inline.token_obtainment"]
    _elys_set(token_mod, "BOT_BASE_PATTERN",
              re.compile(r"(\w*)_[0-9a-zA-Z]{6}_bot"))

    def _get_bot_avatar_path():
        for name in ("bot_pic.png", "elys.png",
                     "elys_banner_base.png"):
            path = pathlib.Path(base_dir) / "assets" / name
            if path.exists():
                return path
        return ("https://raw.githubusercontent.com/ZavozDevs/"
                "assets/main/elys_userbot/elys.png")

    _elys_set(token_mod, "get_bot_avatar_path",
              _get_bot_avatar_path)

    # BotUpdateType UPPER_SNAKE aliases (upstream is a Literal
    # of strings; hikka-style modules use enum members).
    for member in list(BOT_UPDATE_TYPES):
        alias = re.sub(r"(?<!^)(?=[A-Z])", "_", member.name) \
            .upper()
        if not hasattr(BOT_UPDATE_TYPES, alias):
            try:
                setattr(BOT_UPDATE_TYPES, alias, member)
            except Exception:
                pass

    # InlineManager.register_manager (upstream classmethod shape)
    manager_cls = inline_core.InlineManager
    if not hasattr(manager_cls, "register_manager"):
        manager_cls.register_manager = classmethod(
            lambda cls, *a, **k: _INLINE)

    # --- log periphery ---
    log_mod = sys.modules["elys.log"]
    _elys_set(log_mod, "BotInlineCall", BotInlineCall)
    _elys_set(log_mod, "CoreOverwriteError",
              loader.CoreOverwriteError)
    _elys_set(log_mod, "INTERNET_ERRORS", (
        TimeoutError, asyncio.TimeoutError,
        _elys_error("ServerError"),
        _elys_error("PersistentTimestampOutdatedError")))
    _elys_set(log_mod, "old", _linecache.getlines)
    _elys_set(log_mod, "TimeoutError", TimeoutError)
    import logging.handlers as _log_handlers
    _elys_set(log_mod, "RotatingFileHandler",
              _log_handlers.RotatingFileHandler)
    if not hasattr(log_mod, "rotating_handler"):
        try:
            handler = _log_handlers.RotatingFileHandler(
                os.path.join(base_dir, "elys.log"),
                maxBytes=1024 * 1024, backupCount=3)
        except Exception:
            handler = logging.NullHandler()
        log_mod.rotating_handler = handler
    handler_cls = log_mod.TelegramLogsHandler
    if not hasattr(handler_cls, "dump"):
        handler_cls.dump = handler_cls.dumps

    # --- main identity/periphery ---
    _elys_set(main_mod, "CommandDispatcher",
              dispatcher_mod.CommandDispatcher)
    _elys_set(main_mod, "Translator", loader.Translator)
    _elys_set(main_mod, "QRCode",
              sys.modules["elys.qr"].QRCode)
    _elys_set(main_mod, "version",
              sys.modules["elys.version"])
    _elys_set(main_mod, "patcher",
              sys.modules["elys.secure.patcher"])
    _elys_set(main_mod, "print_banner",
              sys.modules["elys._internal"].print_banner)
    _elys_set(main_mod, "restart", _honest_raiser(
        "elys.main.restart",
        "kernel restart is Rust-owned; use .restart"))
    _elys_set(main_mod, "run_config", _honest_raiser(
        "elys.main.run_config",
        "kernel config is Rust-owned"))

    def _raise_auth():
        raise main_mod.InteractiveAuthRequired()

    _elys_set(main_mod, "raise_auth", _raise_auth)
    _elys_set(main_mod, "compute_check", _honest_raiser(
        "elys.main.compute_check",
        "SRP auth is Rust-owned"))
    for conn_name in ("ConnectionTcpFull",
                      "ConnectionTcpMTProxyRandomizedIntermediate"):
        _elys_set(main_mod, conn_name, _honest_raiser(
            "elys.main." + conn_name,
            "MTProto transport is Rust-owned"))

    def _generate_random_system_version():
        systems = ("Windows 10.0", "Windows 11.0",
                   "Ubuntu 22.04", "Ubuntu 24.04",
                   "Debian 12", "macOS 14")
        return "%s.%d.%d" % (
            random.choice(systems),
            random.randint(10000, 30000),
            random.randint(1, 9999))

    _elys_set(main_mod, "generate_random_system_version",
              _generate_random_system_version)
    if not hasattr(main_mod, "generate_app_name"):
        main_mod.generate_app_name = lambda: " ".join(
            random.choices(main_mod.LATIN_MOCK, k=3))
    if not hasattr(main_mod, "get_app_name"):
        def _get_app_name():
            name = main_mod.get_config_key("app_name")
            if not name:
                name = main_mod.generate_app_name()
                main_mod.save_config_key("app_name", name)
            return name
        main_mod.get_app_name = _get_app_name

    class _ElysMain:
        """Upstream elys.main.Elys kernel class: construction is
        honest-raising, the kernel is Rust-owned."""

        def __init__(self, *args, **kwargs):
            raise NotImplementedError(
                "elys.main.Elys is not implemented in RCUB "
                "compat (kernel is Rust-owned)")

        @staticmethod
        def save_client_session(*args, **kwargs):
            return True

        async def amain_wrapper(self, *args, **kwargs):
            raise NotImplementedError(
                "elys.main.Elys.amain_wrapper is not implemented "
                "in RCUB compat (kernel is Rust-owned)")

        async def amain(self, *args, **kwargs):
            raise NotImplementedError(
                "elys.main.Elys.amain is not implemented in "
                "RCUB compat (kernel is Rust-owned)")

        def main(self, *args, **kwargs):
            raise NotImplementedError(
                "elys.main.Elys.main is not implemented in "
                "RCUB compat (kernel is Rust-owned)")

    _ElysMain.__name__ = "Elys"
    _ElysMain.__qualname__ = "Elys"
    _elys_set(main_mod, "Elys", _ElysMain)

    # --- secure periphery: honest transport raisers ---
    customtl = sys.modules["elys.secure.customtl"]
    for name in ("BadMsgNotification", "BadServerSalt",
                 "BinaryReader", "ConnectionTcpFullOrig",
                 "InvalidBufferError", "MTProtoStateOrig",
                 "SecurityError", "TLMessage"):
        _elys_set(customtl, name, _honest_raiser(
            "elys.secure.customtl." + name,
            "MTProto transport is Rust-owned"))

    def _transport_class(qualified, methods):
        def __init__(self, *args, **kwargs):
            raise NotImplementedError(
                "%s is not implemented in RCUB compat "
                "(MTProto transport is Rust-owned)" % qualified)
        attrs = {"__init__": __init__}
        for method in methods:
            attrs[method] = _honest_raiser(
                qualified + "." + method,
                "MTProto transport is Rust-owned")
        cls = type(qualified.rpartition(".")[2], (), attrs)
        return cls

    # register.py put plain raiser functions here; replace with
    # honest classes so method surface exists too.
    customtl.MTProtoState = _transport_class(
        "elys.secure.customtl.MTProtoState",
        ("encrypt_message_data", "decrypt_message_data"))
    customtl.ConnectionTcpFull = _transport_class(
        "elys.secure.customtl.ConnectionTcpFull",
        ("set_unix_socket",))
    _elys_set(customtl, "MSG_TOO_NEW_DELTA", 30)
    _elys_set(customtl, "MSG_TOO_OLD_DELTA", 300)
    patcher = sys.modules["elys.secure.patcher"]
    patcher.ConnectionTcpFull = _transport_class(
        "elys.secure.patcher.ConnectionTcpFull",
        ("set_unix_socket",))
    patcher.MTProtoState = _transport_class(
        "elys.secure.patcher.MTProtoState",
        ("encrypt_message_data", "decrypt_message_data"))
    if sessions_mod is not None:
        _elys_set(patcher, "SQLiteSession",
                  sessions_mod.SQLiteSession)

    # --- tl_cache periphery + client cache surface ---
    tl_cache = sys.modules["elys.tl_cache"]
    for name in ("CacheRecordEntity", "CacheRecordFullChannel",
                 "CacheRecordFullUser", "CacheRecordPerms"):
        _elys_set(tl_cache, name, getattr(types_mod, name, None)
                  or getattr(loader, name, None))
    _elys_set(tl_cache, "LAYER", 233)
    _elys_set(tl_cache, "TelegramClient", client_cls)
    _elys_set(tl_cache, "functions",
              sys.modules.get("telethon.tl.functions"))
    _elys_set(tl_cache, "helpers",
              sys.modules.get("telethon.helpers")
              or sys.modules.get("elystl.helpers"))
    for name in ("ChannelState", "Entity", "EntityType",
                 "SessionState", "MTProtoSender"):
        _elys_set(tl_cache, name, _honest_raiser(
            "elys.tl_cache." + name,
            "MTProto transport is Rust-owned"))

    # client cache methods (elys CustomTelegramClient surface)
    client = _CLIENT

    def _client_has(name):
        return name in vars(client) or hasattr(type(client), name)

    for attr, cache_name in (
            ("elys_entity_cache", "_elys_entity_cache"),
            ("elys_perms_cache", "_elys_perms_cache"),
            ("elys_fullchannel_cache", "_elys_fullchannel_cache"),
            ("elys_fulluser_cache", "_elys_fulluser_cache")):
        if cache_name not in vars(client):
            setattr(client, cache_name, {})
        if not _client_has(attr):
            setattr(client, attr, getattr(client, cache_name))
    if not _client_has("forbidden_constructors"):
        client.forbidden_constructors = set()

    def _forbid_constructor(constructor):
        client.forbidden_constructors.add(constructor)
        return constructor

    def _forbid_constructors(constructors):
        for constructor in constructors or ():
            _forbid_constructor(constructor)
        return client.forbidden_constructors

    async def _force_get_entity(entity, *args, **kwargs):
        return await client.get_entity(entity)

    async def _get_perms_cached(chat, user=None, *args, **kwargs):
        get_permissions = getattr(client, "get_permissions", None)
        if callable(get_permissions):
            return await get_permissions(chat, user)
        return None

    async def _get_fullchannel(channel, *args, **kwargs):
        return await client.get_entity(channel)

    async def _get_fulluser(user, *args, **kwargs):
        return await client.get_entity(user)

    async def _client_start(*args, **kwargs):
        return client

    for name, func in (
            ("forbid_constructor", _forbid_constructor),
            ("forbid_constructors", _forbid_constructors),
            ("force_get_entity", _force_get_entity),
            ("get_perms_cached", _get_perms_cached),
            ("get_fullchannel", _get_fullchannel),
            ("get_fulluser", _get_fulluser),
            ("start", _client_start)):
        if not _client_has(name):
            setattr(client, name, func)
    for name in ("translate_rich_message",
                 "compose_rich_message", "save_rich_draft",
                 "send_rich_typing", "send_rich_ephemeral",
                 "raw_updates_processor"):
        if not _client_has(name):
            setattr(client, name, _honest_raiser(
                "elys.tl_cache.CustomTelegramClient." + name,
                "rich/ephemeral MTProto surface is Rust-owned"))

    for name in ("forbid_constructor", "forbid_constructors",
                 "force_get_entity", "get_perms_cached",
                 "get_fullchannel", "get_fulluser", "start",
                 "translate_rich_message",
                 "compose_rich_message", "save_rich_draft",
                 "send_rich_typing", "send_rich_ephemeral",
                 "raw_updates_processor",
                 "elys_entity_cache", "elys_perms_cache",
                 "elys_fullchannel_cache",
                 "elys_fulluser_cache",
                 "forbidden_constructors"):
        if name not in vars(client_cls):
            setattr(client_cls, name, getattr(client, name))

    # --- translations PACKS / render_emojis / yaml ---
    translations.PACKS = pathlib.Path(base_dir) / "langpacks"
    _elys_set(translations, "render_emojis",
              sys.modules["elys.emojis"].render_emojis)
    try:
        import yaml as _yaml
    except Exception:
        _yaml = None
    if _yaml is not None:
        _elys_set(translations, "yaml", _yaml)
        _elys_set(translations, "YAML", _yaml.YAML
                  if hasattr(_yaml, "YAML") else _yaml)
    else:
        _elys_set(translations, "yaml", _honest_raiser(
            "elys.translations.yaml",
            "no yaml library in the sidecar environment"))
        _elys_set(translations, "YAML", _honest_raiser(
            "elys.translations.YAML",
            "no yaml library in the sidecar environment"))

    # --- emojis periphery ---
    emojis_mod = sys.modules["elys.emojis"]
    _elys_set(emojis_mod, "EMOJI_YML_PATH",
              pathlib.Path(base_dir) / "emojis.yml")
    if _yaml is not None:
        _elys_set(emojis_mod, "YAML",
                  _yaml.YAML if hasattr(_yaml, "YAML") else _yaml)
    else:
        _elys_set(emojis_mod, "YAML", _honest_raiser(
            "elys.emojis.YAML",
            "no yaml library in the sidecar environment"))

    # --- types: wrap/syncwrap/replace_all_refs/SourceLoader ---
    async def _wrap(func):
        try:
            return await func()
        except Exception:
            return None

    def _syncwrap(func):
        try:
            return func()
        except Exception:
            return None

    _elys_set(types_mod, "wrap", _wrap)
    _elys_set(types_mod, "syncwrap", _syncwrap)
    _elys_set(types_mod, "replace_all_refs",
              _elys_replace_all_refs)
    _elys_set(types_mod, "version",
              sys.modules["elys.version"])
    import importlib.abc as _importlib_abc
    _elys_set(types_mod, "SourceLoader",
              _importlib_abc.SourceLoader)

    # --- _reference_finder module ---
    reference_finder = _make_module(
        "elys._reference_finder",
        replace_all_refs=_elys_replace_all_refs,
        proxy0=_honest_raiser(
            "elys._reference_finder.proxy0",
            "reference proxying is not implemented in RCUB "
            "compat"),
        logger=logging.getLogger("elys._reference_finder"))
    package._reference_finder = reference_finder
    sys.modules["rcub_modules._reference_finder"] = \
        reference_finder

    # --- utils submodules periphery ---
    entity_mod = sys.modules.get("elys.utils.entity")
    if entity_mod is not None:
        _elys_set(entity_mod, "TAG_RE", re.compile(
            r"</?([a-zA-Z][a-zA-Z0-9\-]*)(?:\s[^<>]*)?>"))
        _elys_set(entity_mod, "TELEGRAM_HTML_TAGS", {
            "strong", "b", "em", "i", "tg-spoiler", "u", "del",
            "s", "blockquote", "code", "pre", "a", "tg-emoji",
            "emoji"})
    messages_mod = sys.modules.get("elys.utils.messages")
    if messages_mod is not None:
        _elys_set(messages_mod, "BotInlineCall", BotInlineCall)
        _elys_set(messages_mod, "BotInlineMessage",
                  BotInlineMessage)
        _elys_set(messages_mod, "ElysReplyMarkup",
                  ElysReplyMarkup)
        _elys_set(messages_mod, "InlineCall", InlineCall)
        _elys_set(messages_mod, "InlineMessage", InlineMessage)
    placeholders_mod = sys.modules.get("elys.utils.placeholders")
    if placeholders_mod is not None:
        _elys_set(placeholders_mod, "LOADING_EMOJI_PREMIUM",
                  "<tg-emoji emoji-id=5345778951031658558>"
                  "😭</tg-emoji>")
        _elys_set(placeholders_mod, "LOADING_EMOJI_PLAIN", ">_<")
        # Upstream custom_placeholders is the live registry
        # dict; share the sidecar's own registry object.
        placeholders_mod.custom_placeholders = _PLACEHOLDERS
    other_mod = sys.modules.get("elys.utils.other")
    if other_mod is not None and placeholders_mod is not None:
        _elys_set(other_mod, "custom_placeholders",
                  placeholders_mod.custom_placeholders)
    platform_mod = sys.modules.get("elys.utils.platform")
    if platform_mod is not None:
        environ = os.environ
        _elys_set(platform_mod, "IS_DOCKER",
                  "DOCKER" in environ)
        _elys_set(platform_mod, "IS_HIKKAHOST",
                  "HIKKAHOST" in environ)
        _elys_set(platform_mod, "IS_RNHOST",
                  "RNHOST" in environ or "RN_HOST" in environ)
        _elys_set(platform_mod, "IS_MACOS",
                  "com.apple" in environ.get("PATH", "")
                  or sys.platform == "darwin")
        _elys_set(platform_mod, "IS_USERLAND",
                  "userland" in environ.get("USER", ""))
        _elys_set(platform_mod, "IS_TERMUX",
                  "com.termux" in environ.get("PREFIX", "")
                  or os.path.isdir(
                      "/data/data/com.termux/files/usr"))
        _elys_set(platform_mod, "IS_WSL",
                  "microsoft" in _platform.release().lower())
        _elys_set(platform_mod, "IS_WINDOWS",
                  sys.platform.startswith("win"))
        for name in ("get_platform_name", "init_ts"):
            if name in _UTILS_ATTRS:
                _elys_set(platform_mod, name, _UTILS_ATTRS[name])
    git_mod = sys.modules.get("elys.utils.git")
    if git_mod is not None:
        _elys_set(git_mod, "version",
                  sys.modules["elys.version"])

    # --- validators periphery ---
    _elys_set(validators, "SUPPORTED_LANGUAGES",
              translations.SUPPORTED_LANGUAGES)
    _elys_set(validators, "translator",
              getattr(translations, "translator", None))

    # --- geek: upstream has no geek tree in v0.1.1; keep the
    # known-name honest instead of a silent stub package ---
    if True:  # replace stub-finder geek package too
        class _GeekModule(types.ModuleType):
            def __getattr__(self, name):
                raise NotImplementedError(
                    "elys.geek.%s is not implemented in RCUB "
                    "compat (no geek tree in upstream elys "
                    "v0.1.1)" % name)

        geek_mod = _GeekModule("elys.geek")
        geek_mod.__path__ = []
        sys.modules["elys.geek"] = geek_mod
        package.geek = geek_mod

    # --- relative-import mirror parent attributes ---
    # register.py mirrors elys-only modules into rcub_modules.*,
    # but mcub compat loads after elys and may recreate the
    # parent package, dropping attributes like
    # rcub_modules.emojis that `from .. import emojis` needs.
    for name, mod in list(sys.modules.items()):
        if name.startswith("rcub_modules.") and \
                name.count(".") >= 1:
            parent_name, _, child = name.rpartition(".")
            parent = sys.modules.get(parent_name)
            if parent is not None and not hasattr(parent, child):
                setattr(parent, child, mod)

    # --- utils.other._copy_tl (private cross-import upstream) ---
    if other_mod is not None and not hasattr(other_mod, "_copy_tl"):
        other_mod._copy_tl = lambda value: _copy.deepcopy(value)

    # --- elys.mcub_compat subtree ---
    # MCUB modules are native in RCUB, but the upstream tree must
    # import cleanly: detect/helpers/buttons/watchers/events/db/
    # inline/module_base are real over the sidecar, kernel/host/
    # scop/adapter/virtualpkg/bridge_api are honest facades.
    mcub_compat = sys.modules["elys.mcub_compat"]

    def _mcub_sub(name, **attrs):
        full = "elys.mcub_compat." + name
        mod = sys.modules.get(full)
        if mod is None:
            mod = _make_module(full, **attrs)
        else:
            for key, value in attrs.items():
                _elys_set(mod, key, value)
        setattr(mcub_compat, name.rpartition(".")[2], mod)
        sys.modules["rcub_modules.mcub_compat." + name] = mod
        return mod

    def _parse_header(code):
        meta = {}
        patterns = {
            "name": r"^\s*#\s*name\s*:\s*(.+)$",
            "author": r"^\s*#\s*author\s*:\s*(.+)$",
            "version": r"^\s*#\s*version\s*:\s*(.+)$",
            "description":
                r"^\s*#\s*description\s*:\s*(.+)$",
            "banner_url": r"^\s*#\s*banner_url\s*:\s*(.+)$",
            "meta_name": r"^\s*#\s*meta name\s*:\s*(.+)$",
            "meta_developer":
                r"^\s*#\s*meta developer\s*:\s*(.+)$",
            "meta_banner":
                r"^\s*#\s*meta banner\s*:\s*(.+)$",
        }
        if isinstance(code, bytes):
            code = code.decode("utf-8", errors="ignore")
        for key, pattern in patterns.items():
            match = re.search(pattern, code or "",
                              re.MULTILINE | re.IGNORECASE)
            if match:
                meta[key] = match.group(1).strip()
        return meta

    def _parse_requires(code):
        if isinstance(code, bytes):
            code = code.decode("utf-8", errors="ignore")
        if not isinstance(code, str):
            return []
        found = []
        for match in re.finditer(
                r"^\s*#\s*requires\s*:\s*(.*)$", code,
                re.MULTILINE | re.IGNORECASE):
            for token in re.split(r"[,\s]+",
                                  match.group(1).strip()):
                if token and token not in found:
                    found.append(token)
        match = re.search(
            r"^dependencies\s*=\s*\[(.*?)\]", code,
            re.MULTILINE | re.DOTALL)
        if match:
            for token in re.findall(r"['\"]([^'\"]+)['\"]",
                                    match.group(1)):
                if token not in found:
                    found.append(token)
        return found

    def _detect_style(code):
        if isinstance(code, bytes):
            code = code.decode("utf-8", errors="ignore")
        if not isinstance(code, str):
            return "unknown"
        if re.search(r"(?m)^def register\(kernel\)", code):
            return "mcub_kernel"
        if "core.lib" in code or "ModuleBase" in code:
            return "mcub_class"
        if re.search(r"(?m)^\s*(?:from|import)\s+elys\b",
                     code) or "loader.Module" in code:
            return "elys"
        if _parse_header(code).get("name"):
            return "mcub_class"
        return "unknown"

    _mcub_sub(
        "detect", MCUB_CLASS="mcub_class",
        MCUB_KERNEL="mcub_kernel",
        MCUB_LEGACY_CLIENT="mcub_client", ELYS="elys",
        AMBIGUOUS="ambiguous", UNKNOWN="unknown",
        MCUB_STYLES=frozenset(
            {"mcub_class", "mcub_kernel", "mcub_client"}),
        parse_header=_parse_header,
        parse_requires=_parse_requires,
        detect_style=_detect_style,
        is_mcub_module=lambda code: _detect_style(code) in (
            "mcub_class", "mcub_kernel", "mcub_client"),
        logger=logging.getLogger("elys.mcub_compat.detect"))
    _mcub_sub(
        "helpers",
        get_args_raw=_UTILS_ATTRS.get("get_args_raw"),
        get_args_html=_UTILS_ATTRS.get("get_args_html"),
        get_args=_UTILS_ATTRS.get("get_args"),
        answer=_UTILS_ATTRS.get("answer"),
        escape_html=_UTILS_ATTRS.get("escape_html"),
        unregister_scope=lambda *a, **k: None,
        logger=logging.getLogger("elys.mcub_compat.helpers"))

    class _CallbackRegistry(dict):
        pass

    def _make_callback_button(text, callback=None, *args,
                              **kwargs):
        button = {"text": text}
        if callback is not None:
            button["callback"] = callback
        if args:
            button["args"] = args
        button.update(kwargs)
        return button

    def _to_elys_markup(buttons):
        if not buttons:
            return []
        if isinstance(buttons, dict):
            return [[buttons]]
        rows = []
        for row in buttons:
            if isinstance(row, dict):
                rows.append([row])
            else:
                rows.append(list(row))
        return rows

    _mcub_sub(
        "buttons", DEFAULT_TTL=900,
        registry=_CallbackRegistry(),
        make_callback_button=_make_callback_button,
        to_elys_markup=_to_elys_markup,
        logger=logging.getLogger("elys.mcub_compat.buttons"))

    def _passes_filters(event, tags):
        if not tags:
            return True
        checker = globals().get("_watcher_passes")
        if callable(checker):
            try:
                return bool(checker(event, tags))
            except Exception:
                return True
        return True

    _mcub_sub(
        "watchers", passes_filters=_passes_filters,
        logger=logging.getLogger("elys.mcub_compat.watchers"))
    _mcub_sub(
        "events", MCUBEvent=Event, MCUBCallbackEvent=InlineCall,
        MCUBInlineQuery=InlineQuery,
        to_html=lambda text, *a, **k: text,
        to_message_entities=lambda *a, **k: [],
        logger=logging.getLogger("elys.mcub_compat.events"))
    _mcub_sub("db", MCUBDatabase=db_cls,
              logger=logging.getLogger("elys.mcub_compat.db"))
    _mcub_sub(
        "inline",
        MCUBInlineManager=sys.modules["elys.inline.core"]
        .InlineManager,
        logger=logging.getLogger("elys.mcub_compat.inline"))
    _mcub_sub(
        "module_base", ModuleBase=module_cls,
        command=loader.command, watcher=loader.watcher,
        logger=logging.getLogger(
            "elys.mcub_compat.module_base"))
    for sub in ("kernel", "host", "scop", "adapter",
                "virtualpkg", "bridge_api"):
        _mcub_sub(
            sub, package=True,
            logger=logging.getLogger("elys.mcub_compat." + sub))
    kernel_mod = sys.modules["elys.mcub_compat.kernel"]
    for name in ("KernelProxy", "Registrations", "RegisterProxy",
                 "Register"):
        _elys_set(kernel_mod, name, _honest_raiser(
            "elys.mcub_compat.kernel." + name,
            "MCUB modules load natively in RCUB"))
    _elys_set(kernel_mod, "EVENT_TYPE_ALIASES", {})
    _elys_set(kernel_mod, "InfiniteLoop", loader.InfiniteLoop)
    host_mod = sys.modules["elys.mcub_compat.host"]
    _elys_set(host_mod, "get_host", lambda *a, **k: None)
    _elys_set(host_mod, "peek_host", lambda *a, **k: None)
    _elys_set(host_mod, "_module_name_of",
              lambda module: getattr(
                  module, "__name__", str(module)))
    vendor = _mcub_sub(
        "_vendor", package=True, MCUB_VERSION="1.4.6.1",
        MCUB_BRANCH="main",
        MCUB_UPSTREAM="https://github.com/hairpin01/MCUB-fork",
        logger=logging.getLogger("elys.mcub_compat._vendor"))
    for sub in ("arg_parser", "cache", "colors", "decorators",
                "emoji_parser", "html_parser", "langpacks",
                "module_config", "permissions", "rich_buttons",
                "strings"):
        mod = _make_module(
            "elys.mcub_compat._vendor." + sub, package=True,
            logger=logging.getLogger(
                "elys.mcub_compat._vendor." + sub))
        setattr(vendor, sub, mod)
        sys.modules["rcub_modules.mcub_compat._vendor."
                    + sub] = mod
    vendor_strings = sys.modules[
        "elys.mcub_compat._vendor.strings"]
    _elys_set(vendor_strings, "Strings", loader.Strings)
    vendor_arg = sys.modules[
        "elys.mcub_compat._vendor.arg_parser"]
    _elys_set(vendor_arg, "parse_arguments",
              _UTILS_ATTRS.get("parse_arguments"))
    vendor_rich = sys.modules[
        "elys.mcub_compat._vendor.rich_buttons"]
    for name in ("RichPageButton", "RichButtonRow",
                 "RichCallbackButton", "render_rich_button",
                 "render_rich_page_button",
                 "validate_rich_button",
                 "validate_rich_page_button",
                 "append_rich_buttons"):
        _elys_set(vendor_rich, name, _honest_raiser(
            "elys.mcub_compat._vendor.rich_buttons." + name,
            "MCUB modules load natively in RCUB"))
    vendor_perms = sys.modules[
        "elys.mcub_compat._vendor.permissions"]
    _elys_set(vendor_perms, "CallbackPermissionManager",
              _honest_raiser(
                  "elys.mcub_compat._vendor.permissions."
                  "CallbackPermissionManager",
                  "MCUB modules load natively in RCUB"))

    vendor_decorators = sys.modules[
        "elys.mcub_compat._vendor.decorators"]
    _elys_set(vendor_decorators, "command", loader.command)
    _elys_set(vendor_decorators, "watcher", loader.watcher)

    # mcub_compat internal name fill (upstream tree): real
    # alias when loader/utils/validators carry the name,
    # honest raiser otherwise (MCUB is native in RCUB).
    _mcub_names = {
        'elys.mcub_compat': 'AMBIGUOUS ELYS KernelProxy MCUBAdapterMixin MCUBContext MCUB_BRANCH MCUB_CLASS MCUB_KERNEL MCUB_LEGACY_CLIENT MCUB_STYLES MCUB_UPSTREAM MCUB_VERSION ModuleBase Registrations UNKNOWN build_adapter_class detect detect_style diagnostics finalize get_adapter_base get_host handle_chosen_inline is_mcub_module parse_header peek_host prepare virtualpkg',
        'elys.mcub_compat._vendor': 'MCUB_BRANCH MCUB_UPSTREAM MCUB_VERSION',
        'elys.mcub_compat._vendor.arg_parser': 'Any ArgumentParser ArgumentValidator PipelineParser PipelineSegment dataclass extract_command parse_arguments parse_kwargs parse_pipeline split_args',
        'elys.mcub_compat._vendor.cache': 'Any CacheType OrderedDict TTLCache',
        'elys.mcub_compat._vendor.colors': 'Colors',
        'elys.mcub_compat._vendor.decorators': 'Any Callable bot_command callback command error_handler event inline inline_temp loop method on_install on_uninstall owner owner_only permission permissions uninstall watcher',
        'elys.mcub_compat._vendor.emoji_parser': 'EmojiParser MessageEntityCustomEmoji emoji_parser',
        'elys.mcub_compat._vendor.html_parser': 'HTMLDecorator HTMLParser MessageEntityBlockquote MessageEntityBold MessageEntityCode MessageEntityCustomEmoji MessageEntityEmail MessageEntityItalic MessageEntityPre MessageEntitySpoiler MessageEntityStrike MessageEntityTextUrl MessageEntityUnderline TelegramHTMLParser deque format_message parse_html telegram_to_html',
        'elys.mcub_compat._vendor.langpacks': 'Any LANGPACKS Path clear_langpacks_cache get_all_module_strings get_available_locales get_kernel_strings get_langpacks get_module_strings',
        'elys.mcub_compat._vendor.module_config': 'Answer Any Boolean Buttons Callable Callback Choice ConfigValue DictType Divider Emoji EntityLike Float Group Hidden Integer Iterable Link List ModuleConfig MultiChoice NoneType Notice Placeholders RegExp Row Secret Status String TelegramID Union Url ValidationError Validator urlparse',
        'elys.mcub_compat._vendor.permissions': 'CallbackPermissionManager Pattern defaultdict',
        'elys.mcub_compat._vendor.rich_buttons': 'Any Mapping RichButtonRow RichCallbackButton RichPageButton Sequence append_rich_buttons dataclass html_escape normalize_rich_buttons render_rich_button render_rich_buttons render_rich_page_button validate_rich_button validate_rich_page_button',
        'elys.mcub_compat._vendor.strings': 'Any Strings StringsGroup StringsGroupValue get_available_locales reload_packs',
        'elys.mcub_compat.adapter': 'MCUBAdapterMixin MCUBEvent build_adapter_class get_adapter_base passes_filters',
        'elys.mcub_compat.bridge_api': 'CallInsecure CodeInline CommandConflictError ErrorFormatter InlineBot InlineButton InlineHandlers InlineKeyboard McubTelethonError ScamModuleDetected Scheduler SecurityChats VersionManager get_module_client get_module_config get_module_db get_module_kernel get_module_register is_hikka_module load_hikka_module make_cb_button register_inline_callback unload_hikka_module urlparse validate_remote_url virtual_module_sources wrap_event_for_module',
        'elys.mcub_compat.buttons': 'CallbackRegistry DEFAULT_TTL VALID_STYLES entry_allows_user invoke_by_signature invoke_callback make_callback_button registry to_elys_markup',
        'elys.mcub_compat.db': 'MCUBDatabase OWNER_PREFIX',
        'elys.mcub_compat.detect': 'AMBIGUOUS ELYS MCUB_CLASS MCUB_KERNEL MCUB_LEGACY_CLIENT MCUB_STYLES UNKNOWN detect_style has_hikka_meta is_mcub_module parse_header parse_localized_description parse_requires',
        'elys.mcub_compat.events': 'MCUBCallbackEvent MCUBEvent MCUBInlineQuery to_html to_message_entities urlparse utils wrap_event',
        'elys.mcub_compat.helpers': 'ArgumentParser Strings answer answer_file check_trust clean_html_fallback config_placeholders edit_with_html elys_utils escape_html escape_quotes extract_command format_date format_message format_placeholders format_relative_time format_time get_admins get_args get_args_html get_args_raw get_chat_id get_db_path get_lang get_platform get_prefix get_sender_info get_thread_id is_termux is_wsl list_placeholder_keys make_button make_buttons parse_arguments parse_html parse_kwargs register_decorated_placeholders register_placeholder relocate_entities reply_with_html resolve_peer resolve_placeholders restart_kernel safe_extract_archive safe_extract_zip send_file_with_html send_with_html split_args telegram_to_html unregister_placeholder unregister_scope',
        'elys.mcub_compat.host': 'CallbackPermissionManager MCUBDatabase MCUBHost MCUBInlineManager Strings TTLCache entry_allows_user get_host invoke_by_signature invoke_callback peek_host registry utils',
        'elys.mcub_compat.inline': 'DEFAULT_TTL MAX_GALLERY_ROWS MCUBCallbackEvent MCUBInlineManager to_html',
        'elys.mcub_compat.kernel': 'BOT_ONLY_EVENTS BoundInline CallbackPermissionManager Colors EVENT_TYPE_ALIASES IMPORT_TO_PIP InfiniteLoop KernelProxy MappingProxyType ModuleLoggerAdapter Register RegisterProxy Registrations make_permissions utils',
        'elys.mcub_compat.module_base': 'ABC Callable DEFAULT_TTL Mapping ModuleBase RichButtonRow RichCallbackButton RichPageButton Strings bot_command callback callback_registry command error_handler event inline inline_temp loop make_callback_button method on_install on_uninstall owner owner_only permission permissions render_rich_button render_rich_page_button tl_types uninstall validate_rich_button validate_rich_page_button watcher',
        'elys.mcub_compat.scop': 'KNOWN_SCOPES MCUB_VERSION check_compatibility compare_versions parse_scop_directives',
        'elys.mcub_compat.virtualpkg': 'ALIAS_ROOTS ELYSTL_ROOT TELETHON_ROOT build_module_namespace get_virtual_module install make_import_hook uninstall',
        'elys.mcub_compat.watchers': 'passes_filters',
    }
    for _mod_name, _names in _mcub_names.items():
        _mod = sys.modules.get(_mod_name)
        if _mod is None:
            continue
        for _name in _names.split():
            if hasattr(_mod, _name):
                continue
            _value = None
            for _src in (loader, utils, validators, types_mod):
                if hasattr(_src, _name):
                    _value = getattr(_src, _name)
                    break
            if _value is None and _name in _UTILS_ATTRS:
                _value = _UTILS_ATTRS[_name]
            if _value is None:
                _value = _honest_raiser(
                    _mod_name + "." + _name,
                    "MCUB modules load natively in RCUB")
            setattr(_mod, _name, _value)
    # elys.api_token leak (upstream __init__ re-export shape)
    if not hasattr(package, "api_token"):
        package.api_token = None

    _adapter = sys.modules.get("elys.mcub_compat.adapter")
    if _adapter is not None and not hasattr(
            _adapter, "_inline_everyone"):
        _adapter._inline_everyone = loader.inline_everyone
