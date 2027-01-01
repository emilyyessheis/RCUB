

# MCUB compat: core.* / core_inline.* / mcub_utils.* + relative-import root.
# Audit P0-1: every public MCUB module is registered explicitly -
# implemented ones with real objects, unimplemented ones as honest
# modules whose attribute access raises ImportError naming the
# missing API. No stub fallback for core.lib.*/core_inline.*/
# mcub_utils.* (removed from _StubFinder prefixes).
def register_mcub_compat(shared):
    _register_top_package("rcub_modules", shared)
    _make_module("rcub_modules.loaded", package=True)
    _make_module("rcub_modules.libraries", package=True, stub=True)
    # Functional-style register: per-module proxy, owner resolved
    # from the module currently loading (P0-2).
    register_proxy = _ModuleRegisterProxy(
        lambda: _STATE.current_module)
    # MCUB core.* packages
    _make_module("core", package=True)
    _make_module("core.lib", package=True)
    _make_module("core.lib.loader", package=True,
                 ModuleBase=ModuleBase, command=mcub_command,
                 watcher=mcub_watcher, inline=mcub_inline,
                 callback=mcub_callback, loop=mcub_loop,
                 ModuleConfig=ModuleConfig, ConfigValue=ConfigValue,
                 Register=Register, register=register_proxy)
    _make_module("core.lib.loader.module_base",
                 ModuleBase=ModuleBase,
                 _ModuleLoggerAdapter=_ModuleLogger,
                 command=mcub_command, bot_command=mcub_bot_command,
                 guest_command=mcub_guest_command, inline=mcub_inline,
                 inline_temp=mcub_inline_temp, callback=mcub_callback,
                 watcher=mcub_watcher, loop=mcub_loop, event=mcub_event,
                 method=mcub_method, on_install=mcub_on_install,
                 on_uninstall=mcub_on_uninstall,
                 uninstall=mcub_on_uninstall,
                 owner_only=mcub_owner_only, owner=mcub_owner_only,
                 permissions=mcub_permissions,
                 permission=mcub_permissions,
                 error_handler=mcub_error_handler,
                 register=register_proxy, Register=Register,
                 InfiniteLoop=InfiniteLoop)
    _make_module("core.lib.loader.decorators",
                 command=mcub_command, bot_command=mcub_bot_command,
                 guest_command=mcub_guest_command, inline=mcub_inline,
                 inline_temp=mcub_inline_temp, callback=mcub_callback,
                 watcher=mcub_watcher, loop=mcub_loop, event=mcub_event,
                 method=mcub_method, on_install=mcub_on_install,
                 on_uninstall=mcub_on_uninstall,
                 owner_only=mcub_owner_only,
                 permissions=mcub_permissions,
                 permission=mcub_permissions,
                 error_handler=mcub_error_handler)
    _make_module("core.lib.loader.base", ModuleBase=ModuleBase,
                 _ModuleLoggerAdapter=_ModuleLogger)
    _make_module("core.lib.loader.module_config",
                 ModuleConfig=ModuleConfig, LibraryConfig=ModuleConfig,
                 ConfigValue=ConfigValue, ValidationError=ValidationError,
                 Validator=Validator, Boolean=McubBoolean, Integer=Integer,
                 Float=Float, String=McubString, Placeholders=Placeholders,
                 Link=McubLink, RegExp=McubRegExp, TelegramID=McubTelegramID,
                 NoneType=NoneType, Emoji=Emoji, EntityLike=McubEntityLike,
                 Choice=Choice, MultiChoice=McubMultiChoice, Series=Series,
                 Union=Union, Secret=Secret, Hidden=McubHidden, List=List,
                 DictType=DictType, Buttons=Buttons, Row=Row,
                 Divider=Divider, Url=Url, Callback=Callback,
                 Status=Status, Notice=Notice, Answer=Answer, Group=Group)
    _make_module("core.lib.loader.register", Register=Register,
                 register=register_proxy, InfiniteLoop=InfiniteLoop)
    _security_attrs = dict(shared["_attrs"][1])
    _security_attrs.update({
        "EventSecurityMeta": _EventSecurityMeta,
        "SecurityChatRules": _SecurityChatRules,
        "SecurityChatDecision": _SecurityChatDecision,
        "SecurityChats": _SecurityChats,
        "SecurityHandler": _SecurityHandler,
        "SecurityId": int,
        "VALID_PERMISSIONS": (
            _security_attrs.get("ALL", 0)
            | _security_attrs.get("EVERYONE", 0)),
    })
    if "Security" not in _security_attrs:
        _security_attrs["Security"] = _security_attrs.get(
            "SecurityChecker")
    _make_module("core.lib.loader.security", **_security_attrs)
    _make_module("core.lib.loader.kernel_proxy",
                 ModuleKernelProxy=_ModuleKernelProxy,
                 ModuleRegisterProxy=_ModuleRegisterProxy,
                 ClientProxy=_ModuleClientProxy,
                 DatabaseProxy=_ModuleDbProxy,
                 ConfigProxy=_ConfigProxy,
                 EventProxy=_McubEventProxy,
                 _ModuleObjectProxy=_McubModuleObjectProxy,
                 _AllModulesProxy=_McubAllModulesProxy,
                 get_allmodules_proxy=_mcub_get_allmodules_proxy,
                 wrap_event_for_module=_mcub_wrap_event,
                 get_module_kernel=_mcub_get_module_kernel,
                 get_module_client=_mcub_get_module_client,
                 get_module_config=_mcub_get_module_config,
                 get_module_db=_mcub_get_module_db,
                 get_module_register=_mcub_get_module_register,
                 PROTECTED_KERNEL_NAMES=PROTECTED_KERNEL_NAMES,
                 PROTECTED_REGISTER_NAMES=frozenset(),
                 CallInsecure=CallInsecure)
    _make_module("core.lib.loader.inline",
                 InlineManager=_InlineProxy,
                 InlineMessage=InlineMessage)
    for _name in ("dispatcher", "compat", "repository", "archive",
                  "protection", "loader"):
        _make_module("core.lib.loader." + _name, honest=True)
    _make_module("core.lib.loader.hikka_compat", package=True,
                 Module=HikkaModule, Library=Library,
                 ModuleConfig=ModuleConfig, ConfigValue=ConfigValue,
                 validators=validators, loader=shared["hikka.loader"],
                 utils=shared["hikka.utils"],
                 security=shared["hikka.security"])
    _make_module("core.lib.loader.hikka_compat.validators",
                 **{k: getattr(validators, k) for k in dir(validators)
                    if not k.startswith("_")})
    _make_module("core.lib.loader.hikka_compat.loader",
                 **{k: getattr(shared["hikka.loader"], k)
                    for k in dir(shared["hikka.loader"])
                    if not k.startswith("_")})
    _make_module("core.lib.loader.hikka_compat.utils",
                 **{k: getattr(shared["hikka.utils"], k)
                    for k in dir(shared["hikka.utils"])
                    if not k.startswith("_")})
    _make_module("core.lib.loader.hikka_compat.security",
                 **{k: getattr(shared["hikka.security"], k)
                    for k in dir(shared["hikka.security"])
                    if not k.startswith("_")})
    _make_module(
        "core.lib.loader.hikka_compat.client",
        CustomTelegramClient=globals().get(
            "SafeClientProxy", _ModuleClientProxy),
        TelegramClient=globals().get(
            "SafeClientProxy", _ModuleClientProxy))
    for _name in ("config", "decorators", "dependencies",
                  "fake_package", "geek", "inline_types",
                  "inline_utils", "proxies", "runtime", "translat",
                  "types"):
        _make_module("core.lib.loader.hikka_compat." + _name,
                     honest=True)
    _make_module("core.lib.types", package=True, Event=Event,
                 Message=Message, InlineMessage=InlineMessage,
                 Kernel=_KernelType, Client=_ClientType,
                 Register=_RegisterType)
    _make_module("core.lib.types.event", Event=Event, Message=Message)
    _make_module("core.lib.types.message", Event=Event, Message=Message)
    _make_module("core.lib.types.inline_message",
                 InlineMessage=InlineMessage,
                 _normalize_inline_message_id=
                 _normalize_inline_message_id,
                 _serialize_inline_message_id=
                 _serialize_inline_message_id,
                 is_inline_message_id=is_inline_message_id)
    _make_module("core.lib.types.kernel", Kernel=_KernelType)
    _make_module("core.lib.types.client", Client=_ClientType)
    _make_module("core.lib.types.register", Register=_RegisterType)
    _make_module("core.lib.rich_buttons",
                 RichCallbackButton=RichCallbackButton,
                 RichPageButton=RichPageButton,
                 RichButtonRow=RichButtonRow,
                 validate_rich_button=validate_rich_button,
                 render_rich_button=render_rich_button,
                 validate_rich_page_button=validate_rich_page_button,
                 render_rich_page_button=render_rich_page_button,
                 normalize_rich_buttons=normalize_rich_buttons,
                 render_rich_buttons=render_rich_buttons,
                 append_rich_buttons=append_rich_buttons)
    _make_module("core.lib.utils", package=True,
                 purge_caches=_mcub_purge_caches, **_UTILS_ATTRS)
    _make_module("core.lib.utils.exceptions",
                 CallInsecure=CallInsecure,
                 CommandConflictError=CommandConflictError,
                 McubTelethonError=McubTelethonError)
    for _name in ("colors", "logger", "event_helpers",
                  "case_insensitive", "key_guard", "profiler",
                  "cache_purger"):
        _make_module("core.lib.utils." + _name, honest=True)
    _make_module("core.lib.time", package=True)
    _make_module("core.lib.time.cache", TTLCache=TTLCache)
    _make_module("core.lib.time.scheduler", honest=True)
    _make_module("core.lib.base", package=True)
    for _name in ("client", "config", "database", "permissions",
                  "telegram_backend"):
        _make_module("core.lib.base." + _name, honest=True)
    _make_module("core.lib.mixin", package=True)
    for _name in ("dependency_manager_mixin", "module_detector_mixin",
                  "module_loader_mixin", "module_unloader_mixin",
                  "module_utils", "system_loader_mixin",
                  "user_loader_mixin"):
        _make_module("core.lib.mixin." + _name, honest=True)
    for _name in ("kernel_core", "kernel_handlers",
                  "kernel_lifecycle", "kernel_pipeline"):
        _make_module("core.lib." + _name, honest=True)
    _make_module("core.version", honest=True, __version__=_VERSION,
                 VERSION=_VERSION, parse=_mcub_version_parse,
                 InvalidVersion=_McubVersionParseError)
    # Keep the MCUB version helpers merged in if another compat
    # re-registers core.version instead of silently dropping them.
    if not getattr(_make_module, "_mcub_wrapped", False):
        _orig_make = _make_module

        def _make_module_merged(name, *args, **kwargs):
            module = _orig_make(name, *args, **kwargs)
            if name == "core.version":
                if not hasattr(module, "parse"):
                    module.parse = _mcub_version_parse
                if not hasattr(module, "InvalidVersion"):
                    module.InvalidVersion = _McubVersionParseError
            return module

        _make_module_merged._mcub_wrapped = True
        globals()["_make_module"] = _make_module_merged
    # TETKO compat was removed: core.tetko stays importable but
    # any attribute access honest-errors, like hikka.compat.dragon.
    _tetko_removed = _TetkoCompatRemoved("core.tetko")
    _tetko_removed.__file__ = "<rcub_sidecar core.tetko>"
    _tetko_removed.__package__ = "core"
    _tetko_removed.__path__ = []
    sys.modules["core.tetko"] = _tetko_removed
    _core_pkg = sys.modules.get("core")
    if _core_pkg is not None:
        _core_pkg.tetko = _tetko_removed
    _make_module("core.kernel", package=True, Kernel=_KernelType)
    for _name in ("standard", "mini", "bot"):
        _make_module("core.kernel." + _name, honest=True)
    _make_module("core.web", package=True, honest=True)
    for _name in ("app", "auth", "routes", "app_keys",
                  "plugin_manager"):
        _make_module("core.web." + _name, honest=True)
    _make_module("core.web.plugins", package=True, honest=True)
    for _name in ("api_extender", "telegram_api"):
        _make_module("core.web.plugins." + _name, honest=True)
    # System modules are Rust-owned in RCUB; the package tree is
    # honest-missing so `import core.modules.man` names the
    # missing API instead of ModuleNotFoundError.
    _make_module("core.modules", package=True, honest=True)
    for _name in ("MCUB_info", "api_protection", "command",
                  "config", "evaluator", "installation", "loader",
                  "log_bot", "man", "security_module", "settings",
                  "switch_inline", "terminal", "tester", "tr",
                  "translations", "updates", "userbot-backup"):
        _make_module("core.modules." + _name, honest=True)
    get_langpacks()
    _make_module(
        "core.langpacks", package=True,
        get_langpacks=get_langpacks,
        get_module_strings=get_module_strings,
        get_kernel_strings=get_kernel_strings,
        get_all_module_strings=get_all_module_strings,
        get_available_locales=get_available_locales,
        clear_langpacks_cache=clear_langpacks_cache,
        LANGPACKS=_LANGPACKS,
        CUSTOM_LANGPACKS_DIR=os.path.join(
            _LANGPACKS_DIR or "core/langpacks", "custom"))
    # core_inline.* (MCUB inline bot package): form lookup is real
    # (InlineHandlers.get_inline_form via kernel.cache, the rich-edit
    # path); builders/bot/manager are honest-missing, not stubs.
    _make_module("core_inline", package=True)
    _make_module("core_inline.handlers",
                 InlineHandlers=InlineHandlers,
                 InlineHandler=InlineHandlers)
    _make_module("core_inline.bot", honest=True)
    _make_module("core_inline.api", package=True)
    _make_module("core_inline.api.inline", honest=True)
    _make_module("core_inline.api.core", honest=True)
    _make_module("core_inline.lib", package=True)
    _make_module("core_inline.lib.manager", honest=True)
    _make_module("core_inline.strings", honest=True)
    _make_module("mcub_utils", package=True)
    _make_module("mcub_utils.utils", package=True, Strings=Strings,
                 get_lang=lambda: _LANG, **_UTILS_ATTRS)
    _make_module("mcub_utils.utils.strings", Strings=Strings,
                 reload_packs=clear_langpacks_cache,
                 get_available_locales=get_available_locales,
                 get_langpacks=get_langpacks)
    _make_module("mcub_utils.utils.helpers", **_UTILS_ATTRS)
    # mcub_utils is a separate upstream package; its security /
    # arg_parser / tg_emoji submodules are honest-missing here
    # rather than ModuleNotFoundError.
    for _name in ("security", "arg_parser", "tg_emoji"):
        _make_module("mcub_utils.utils." + _name, honest=True)
    _mcub_finish_surface(shared)
    _mcub_finish_private_aliases(shared)


def _mcub_finish_surface(shared):
    loader_mod = shared.get("hikka.loader") or sys.modules.get(
        "hikka.loader")
    types_mod = sys.modules.get("hikka.types")
    inline_types_mod = sys.modules.get("hikka.inline.types")
    inline_utils_mod = sys.modules.get("hikka.inline.utils")

    def _attrs(mod):
        if mod is None:
            return {}
        return {k: getattr(mod, k) for k in dir(mod)
                if not k.startswith("__")}

    # hikka_compat.* real mapping (was honest-missing)
    _make_module(
        "core.lib.loader.hikka_compat.config",
        ModuleConfig=getattr(loader_mod, "ModuleConfig", ModuleConfig),
        ConfigValue=getattr(loader_mod, "ConfigValue", ConfigValue),
        LibraryConfig=getattr(loader_mod, "ModuleConfig", ModuleConfig))
    _dec = {}
    for _name in ("command", "inline_handler", "callback_handler",
                  "watcher", "loop", "tag", "tds", "on",
                  "debug_method", "raw_handler", "placeholder",
                  "InfiniteLoop", "Placeholder"):
        if loader_mod is not None and hasattr(loader_mod, _name):
            _dec[_name] = getattr(loader_mod, _name)
    _dec.setdefault("tds", lambda cls: cls)
    _dec.setdefault("tag", lambda *a, **k: (lambda f: f))
    _make_module("core.lib.loader.hikka_compat.decorators", **_dec)
    _make_module("core.lib.loader.hikka_compat.types",
                 **_attrs(types_mod))
    _make_module("core.lib.loader.hikka_compat.inline_types",
                 **_attrs(inline_types_mod))
    _make_module("core.lib.loader.hikka_compat.inline_utils",
                 **_attrs(inline_utils_mod))
    _proxies = {}
    for _name in ("SafeClientProxy", "SafeDatabaseProxy",
                  "SafeInlineProxy", "SafeAllModulesProxy",
                  "PointerDict", "PointerList"):
        obj = globals().get(_name) or (
            getattr(types_mod, _name, None) if types_mod else None)
        if obj is not None:
            _proxies[_name] = obj
    _make_module("core.lib.loader.hikka_compat.proxies", **_proxies)
    _make_module(
        "core.lib.loader.hikka_compat.runtime",
        Module=HikkaModule, Library=Library,
        DbProxy=globals().get("SafeDatabaseProxy"),
        InlineProxy=globals().get("SafeInlineProxy", _InlineProxy),
        AllModules=globals().get("_AllModules"))
    _make_module(
        "core.lib.loader.hikka_compat.geek",
        compat=globals().get("_hh_geek_compat"))
    _make_module(
        "core.lib.loader.hikka_compat.translat",
        Strings=Strings,
        get_strings=lambda kernel=None: Strings())
    _make_module(
        "core.lib.loader.hikka_compat.dependencies",
        parse_pip_requirements=_mcub_parse_pip_requirements,
        is_safe_pip_requirement=_mcub_is_safe_pip_requirement,
        VALID_PIP_PACKAGES=frozenset())
    _make_module(
        "core.lib.loader.hikka_compat.fake_package",
        is_hikka_module=_mcub_is_hikka_module,
        _detect_module_type=_mcub_detect_module_type,
        load_hikka_module=_mcub_load_hikka_honest,
        unload_hikka_module=_mcub_load_hikka_honest,
        mark_hikka_inline_handler=lambda handler: handler)
    _hc = sys.modules.get("core.lib.loader.hikka_compat")
    if _hc is not None:
        _hc.is_hikka_module = _mcub_is_hikka_module
        _hc._detect_module_type = _mcub_detect_module_type
        _hc.load_hikka_module = _mcub_load_hikka_honest
        _hc.unload_hikka_module = _mcub_load_hikka_honest
    # loader.validators submodule + register/security helpers
    _make_module(
        "core.lib.loader.validators",
        **{k: getattr(validators, k) for k in dir(validators)
           if not k.startswith("_")})
    _reg = sys.modules.get("core.lib.loader.register")
    if _reg is not None:
        _reg._watcher_passes_filters = _mcub_watcher_passes_filters
    _sec = sys.modules.get("core.lib.loader.security")
    if _sec is not None and not hasattr(_sec, "_sync_module_group"):
        _sec._sync_module_group = lambda *a, **k: None
    _im = sys.modules.get("core.lib.types.inline_message")
    if _im is not None and not hasattr(
            _im, "build_inline_edit_request"):
        def _build_inline_edit_request(message_id, text=None,
                                       **kwargs):
            return {"inline_message_id": message_id, "text": text,
                    **kwargs}
        _im.build_inline_edit_request = _build_inline_edit_request
    # core.lib.utils pure submodules (were honest)
    _make_module("core.lib.utils.colors", Colors=_McubColors)
    _make_module("core.lib.utils.case_insensitive",
                 CaseInsensitiveDict=_CaseInsensitiveDict)
    _make_module(
        "core.lib.utils.event_helpers",
        edit_with_send_fallback=_mcub_edit_with_send_fallback,
        make_simple_event=_mcub_make_simple_event,
        run_and_capture=_mcub_run_and_capture)
    _make_module(
        "core.lib.utils.logger",
        mask_sensitive_data=_mcub_mask_sensitive_data,
        strip_html=_mcub_strip_html,
        override_text=_mcub_override_text,
        setup_logging=_mcub_setup_logging,
        setup_telegram_logging=_mcub_setup_telegram_logging,
        KernelLogger=_McubKernelLogger,
        ErrorFormatter=_McubErrorFormatter,
        _flush_log_queue=_mcub_flush_log_queue)
    _make_module(
        "core.lib.utils.key_guard",
        KeyPin=_KeyPin, KeyCheck=_KeyCheck,
        KeyIntegrityError=_KeyIntegrityError,
        default_key_path=_mcub_default_key_path,
        ssh_fingerprint=_mcub_ssh_fingerprint,
        parse_open_ssh_keys=_mcub_parse_open_ssh_keys,
        check_key=_mcub_check_key, verify_key=_mcub_verify_key)
    _make_module(
        "core.lib.utils.profiler", Profiler=_McubProfiler,
        get_profiler=_mcub_get_profiler,
        enable_profiler=_mcub_enable_profiler)
    _make_module("core.lib.utils.cache_purger",
                 purge_caches=_mcub_purge_caches_full)
    _cache_mod = sys.modules.get("core.lib.time.cache")
    if _cache_mod is not None:
        if not hasattr(_cache_mod, "CacheType"):
            _cache_mod.CacheType = TTLCache
        if not hasattr(_cache_mod, "logger"):
            _cache_mod.logger = globals().get(
                "_HikkaLogger", lambda n: None)("time.cache")
    # core_inline.api real builders (were honest)
    _api_inline_attrs = {
        "InlineButton": _McubInlineButton,
        "InlineKeyboard": _McubInlineKeyboard,
        "CodeInline": _McubCodeInline,
        "code_inline": _mcub_code_inline,
        "build_inline_button": _mcub_build_inline_button,
        "build_inline_keyboard": _mcub_build_inline_keyboard,
        "build_inline_keyboard_row": _mcub_build_inline_keyboard_row,
        "build_button_callback": _mcub_build_button_callback,
        "build_button_url": _mcub_build_button_url,
        "build_button_copy": _mcub_build_button_copy,
        "build_button_switch": _mcub_build_button_switch,
        "build_button_phone": _mcub_build_button_phone,
        "build_button_location": _mcub_build_button_location,
        "build_button_game": _mcub_build_button_game,
        "build_input_message_content":
            _mcub_build_input_message_content,
        "add_inline_keyboard_to_result":
            _mcub_add_inline_keyboard_to_result,
        "register_inline_callback": _mcub_register_inline_callback,
        "cleanup_inline_callback_map":
            _mcub_cleanup_inline_callback_map,
        "make_cb_button": _mcub_make_cb_button,
        "cb_make_button": _mcub_make_cb_button,
        "get_button_emoji": _mcub_get_button_emoji,
    }
    _api_core_attrs = {
        "build_inline_result_text": _mcub_build_result_text,
        "build_inline_result_photo": _mcub_build_result_photo,
        "build_inline_result_video": _mcub_build_result_video,
        "build_inline_result_document": _mcub_build_result_document,
        "build_inline_result_gif": _mcub_build_result_gif,
        "build_inline_result_media": _mcub_build_result_media,
        "build_inline_result_poll": _mcub_build_result_poll,
        "build_inline_result_location": _mcub_build_result_location,
        "build_inline_result_venue": _mcub_build_result_venue,
        "build_inline_result_contact": _mcub_build_result_contact,
        "build_inline_result_audio": _mcub_build_result_audio,
        "build_inline_result_voice": _mcub_build_result_voice,
        "build_inline_result_sticker": _mcub_build_result_sticker,
        "build_inline_result_game": _mcub_build_result_game,
        "build_inline_result_article": _mcub_build_result_article,
        "cb_make_button": _mcub_make_cb_button,
    }
    _make_module("core_inline.api.inline", **_api_inline_attrs)
    _make_module("core_inline.api.core", **_api_core_attrs)
    _make_module("core_inline.api", package=True,
                 **{**_api_core_attrs, **_api_inline_attrs})
    _handlers = sys.modules.get("core_inline.handlers")
    if _handlers is not None:
        _handlers.register_inline_id_waiter = \
            _mcub_register_inline_id_waiter
        _handlers.resolve_inline_id_waiter = \
            _mcub_resolve_inline_id_waiter
        _handlers.wait_inline_id = _mcub_wait_inline_id
    _make_module("core_inline.lib", package=True,
                 InlineManager=_InlineProxy)
    _make_module("core_inline.lib.manager",
                 InlineManager=_InlineProxy)
    _make_module("core_inline.strings",
                 get_strings=lambda kernel=None: Strings())
    # mcub_utils pure submodules (were absent/honest)
    _make_module(
        "mcub_utils.utils.platform",
        PlatformDetector=_PlatformDetector,
        get_platform=_mcub_get_platform,
        get_platform_name=_mcub_get_platform_name,
        is_termux=_mcub_is_termux,
        is_wsl=lambda: _PlatformDetector.is_wsl())
    _make_module(
        "mcub_utils.utils.html_parser",
        parse_html=_mcub_parse_html,
        telegram_to_html=_mcub_telegram_to_html,
        HTML_PARSER_AVAILABLE=True)
    _make_module(
        "mcub_utils.utils.message_helpers",
        send_with_html=_mcub_send_with_html,
        edit_with_html=_mcub_edit_with_html,
        reply_with_html=_mcub_reply_with_html,
        send_file_with_html=_mcub_send_file_with_html)
    _make_module("mcub_utils.utils.emoji_parser",
                 emoji_parser=_mcub_emoji_parser)
    _make_module(
        "mcub_utils.utils.custom_placeholders",
        register_placeholder=_mcub_register_placeholder,
        register_decorated_placeholders=
        _mcub_register_decorated_placeholders,
        unregister_scope=_mcub_unregister_scope,
        resolve_placeholders=_mcub_resolve_placeholders)
    _make_module(
        "mcub_utils.utils.security",
        get_mcub_dir=_mcub_get_mcub_dir,
        get_sessions_dir=_mcub_get_sessions_dir,
        get_db_path=_mcub_get_db_path,
        session_exists=_mcub_session_exists,
        ensure_locked_after_write=_mcub_ensure_locked_after_write,
        migrate_sessions_and_db=_mcub_migrate_sessions_and_db,
        safe_extract_archive=_mcub_safe_extract_archive,
        safe_extract_zip=_mcub_safe_extract_zip)
    _make_module("mcub_utils.utils.arg_parser",
                 PipelineParser=_PipelineParser)
    _make_module(
        "mcub_utils.utils.tg_emoji",
        tg_emoji_to_link=_mcub_tg_emoji_to_link,
        downgrade_tg_emoji=_mcub_downgrade_tg_emoji,
        account_has_premium=_mcub_account_has_premium)
    _make_module(
        "mcub_utils.utils.restart",
        read_restart_context=_mcub_read_restart_context,
        restart_kernel=_mcub_restart_kernel_honest)
    _utils_pkg = sys.modules.get("mcub_utils.utils")
    if _utils_pkg is not None:
        _utils_pkg.restart_kernel = _mcub_restart_kernel_honest
        _utils_pkg.git_verify = _mcub_git_verify_honest
    # test/script trees: honest, not ModuleNotFoundError
    _make_module("core.kernel.test_kernel", honest=True)
    _make_module("core.lib.script", package=True, honest=True)
    _make_module("core.lib.script.engine", honest=True)


def _mcub_finish_private_aliases(shared):
    """Private hikka_compat internals upstream core imports:
    map to the real RCUB equivalents instead of missing."""
    fake = sys.modules.get("core.lib.loader.hikka_compat.fake_package")
    if fake is not None:
        fake._ensure_fake_package = lambda: "hikka"
        fake._inject_module_alias = lambda *a, **k: False
        fake._install_import_alias_hook = lambda *a, **k: None
    itypes = sys.modules.get("core.lib.loader.hikka_compat.inline_types")
    if itypes is not None:
        if not hasattr(itypes, "CompatMessage"):
            itypes.CompatMessage = Message
        itypes._unwrap_original_event = lambda event: event
    iutils = sys.modules.get("core.lib.loader.hikka_compat.inline_utils")
    if iutils is not None:
        iutils._normalize_markup = lambda markup, *a, **k: markup
        iutils._register_input_button = lambda *a, **k: None
    runtime = sys.modules.get("core.lib.loader.hikka_compat.runtime")
    if runtime is not None:
        runtime._AllModulesStub = globals().get("_AllModules")
        runtime._InlineProxy = _InlineProxy
        runtime._CallableStringsDict = dict
        runtime._StringsShim = Strings
        runtime._instance_owner_names = lambda instance: [
            getattr(instance, "name", type(instance).__name__)]
        runtime._register_library_object = lambda *a, **k: None
        runtime._translator_stub = lambda *a, **k: Strings()
    utils_mod = sys.modules.get("core.lib.loader.hikka_compat.utils")
    if utils_mod is not None and not hasattr(utils_mod, "_Utils"):
        utils_mod._Utils = type("Utils", (), dict(_UTILS_ATTRS))
    vals = sys.modules.get("core.lib.loader.hikka_compat.validators")
    if vals is not None and not hasattr(vals, "validators"):
        vals.validators = validators
