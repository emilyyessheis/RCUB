# Ataraxia compat registration (loaded last).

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
    # Pointer middleware classes come from the hikka compat
    # (ataraxia depends on it); same objects rcub_modules.pointers
    # exposes, so identity holds across relative/absolute imports.
    middleware_dict = globals().get(
        "_BaseSerializingMiddlewareDict", PointerDict)
    middleware_list = globals().get(
        "_BaseSerializingMiddlewareList", PointerList)
    namedtuple_dict = globals().get(
        "_NamedTupleMiddlewareDict", middleware_dict)
    namedtuple_list = globals().get(
        "_NamedTupleMiddlewareList", middleware_list)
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
    # async upstream, get_version_raw returns "Rise".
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
    _state_ns = getattr(main_mod, "ataraxia", None)
    main_mod.ataraxia = types.SimpleNamespace(
        ready=getattr(_state_ns, "ready", None))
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
    # hikka already mirrors (database/log/pointers/dispatcher,
    # inline.list/utils/events/form) stay hikka-owned in the shared
    # relative namespace; absolute ataraxia.* imports always get
    # the ataraxia objects above. ---
    # inline.core/manager are shared relative names: keep any
    # attrs earlier compats put there (BotPM/TokenObtainment/
    # bot-update registry) on the ataraxia modules that take
    # over the mirror.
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
    # Relative ..log/..database stay hikka-owned mirrors; add the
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
    # --- Ethene (api=1): ataraxia.api + runtime + pack + emoji ---
    if not hasattr(utils_mod, "split_args"):
        utils_mod.split_args = _ethene_split_args
    validators_mod = sys.modules["ataraxia.validators"]
    api_ns = _ethene_api_namespace(utils_mod, validators_mod)
    api_mod = _make_module(
        "ataraxia.api", **{name: getattr(api_ns, name)
                           for name in api_ns.__all__})
    api_mod.__all__ = list(api_ns.__all__)
    emoji_mod = _make_module(
        "ataraxia.emoji", Emoji=_EtheneEmoji,
        render_text=_ETHENE_EMOJI.render_text,
        plain=_ETHENE_EMOJI.plain,
        **{name: getattr(_ETHENE_EMOJI, name)
           for name in _ETHENE_EMOJI_TABLE},
        **{alias: getattr(_ETHENE_EMOJI, alias)
           for alias in _ETHENE_EMOJI_ALIASES})
    emoji_mod.platform_logo = _ETHENE_EMOJI.platform_logo
    emoji_mod.logo = _ETHENE_EMOJI.logo
    runtime_mod = _make_module("ataraxia.runtime", package=True)
    runtime_specs = _make_module(
        "ataraxia.runtime.specs", Role=_EtheneRole,
        command=_ethene_command, watcher=_ethene_watcher,
        raw=_ethene_raw, inline_query=_ethene_inline_query,
        guest_command=_ethene_guest_command,
        callback=_ethene_callback, bot_event=_ethene_bot_event,
        placeholder=_ethene_placeholder, Spec=_EtheneSpec)
    runtime_filters = _make_module(
        "ataraxia.runtime.filters", Filter=_EtheneFilter,
        **{name: getattr(_ETHENE_FILTERS, name)
           for name in ("out", "private", "group", "channel",
                        "text", "media", "photo", "video", "audio",
                        "document", "sticker", "forwarded", "reply",
                        "mentioned", "via_bot", "command", "editable",
                        "chat", "user", "regex")})
    runtime_config = _make_module(
        "ataraxia.runtime.config", Config=_EtheneConfig,
        Option=_EtheneOption)
    runtime_module = _make_module(
        "ataraxia.runtime.module", Module=_EtheneModule,
        LoadError=_EtheneLoadError, Suspend=_EtheneSuspend,
        loop=_EtheneLoop, Section=_EtheneSection,
        Modules=_EtheneModules)
    runtime_guard = _make_module(
        "ataraxia.runtime.guard", Guard=_EtheneGuard,
        Grant=_EtheneGrant, Place=_EthenePlace)
    runtime_context = _make_module(
        "ataraxia.runtime.context", Account=_EtheneAccount)
    runtime_source = _make_module(
        "ataraxia.runtime.source", Meta=_EtheneMeta,
        SourceError=_EtheneSourceError, read=_ethene_read_atx,
        pack=_ethene_pack_atx, API=_ETHENE_ATX_API,
        MAX_ARCHIVE=_ETHENE_ATX_MAX_ARCHIVE)
    pack_mod = _make_module(
        "ataraxia.pack", read=_ethene_read_atx,
        pack=_ethene_pack_atx, install=_ethene_install_atx,
        SourceError=_EtheneSourceError, Meta=_EtheneMeta)
    for name, mod in (("specs", runtime_specs),
                      ("filters", runtime_filters),
                      ("config", runtime_config),
                      ("module", runtime_module),
                      ("guard", runtime_guard),
                      ("context", runtime_context),
                      ("source", runtime_source)):
        setattr(runtime_mod, name, mod)
    package.api = api_mod
    package.emoji = emoji_mod
    package.runtime = runtime_mod
    package.pack = pack_mod
    package.__version__ = _ETHENE_VERSION
    version_mod.__version__ = _ETHENE_VERSION
    version_mod.version = _ETHENE_VERSION
    version_mod.legacy_version = _ETHENE_LEGACY_VERSION
    shared["ataraxia.api"] = api_mod
    shared["ataraxia.emoji"] = emoji_mod
    shared["ataraxia.runtime"] = runtime_mod
    shared["ataraxia.pack"] = pack_mod
    globals()["_ataraxia_install_atx"] = _ethene_install_atx
    globals()["_ataraxia_read_atx"] = _ethene_read_atx

    _complete_ataraxia(locals())
    _complete_ataraxia_leaks(locals())
