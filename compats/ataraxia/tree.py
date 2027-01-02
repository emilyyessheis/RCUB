# Ataraxia upstream tree completion (single builder, kept intact).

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

    # InlineBot widget methods: honest, no widget transport.
    # Guarded: InlineBot may be an immutable type (e.g. the
    # sidecar SimpleNamespace bot); a failed patch must not
    # take the whole compat down.
    for name in ("send_widget", "answer_widget_query",
                 "edit_widget_data", "edit_message_widget_data"):
        if not hasattr(InlineBot, name):
            try:
                setattr(InlineBot, name, _honest_async(
                    "inline.bot." + name, "no widget transport"))
            except Exception:
                pass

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
