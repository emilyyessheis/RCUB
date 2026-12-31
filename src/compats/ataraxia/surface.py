# Ataraxia import-leak / re-export surface completion.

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
