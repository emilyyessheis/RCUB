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
    _make_module("core.lib.loader.security", **shared["_attrs"][1])
    _make_module("core.lib.loader.kernel_proxy",
                 ModuleKernelProxy=_ModuleKernelProxy,
                 ModuleRegisterProxy=_ModuleRegisterProxy,
                 ClientProxy=_ModuleClientProxy,
                 DatabaseProxy=_ModuleDbProxy,
                 ConfigProxy=_ConfigProxy,
                 PROTECTED_KERNEL_NAMES=PROTECTED_KERNEL_NAMES,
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
    _make_module("core.lib.utils", package=True, **_UTILS_ATTRS)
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
    for _name in ("client", "config", "database", "permissions"):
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
    _make_module("core.version", honest=True, __version__=_VERSION)
    _make_module("core.kernel", package=True, honest=True)
    for _name in ("standard", "mini", "bot"):
        _make_module("core.kernel." + _name, honest=True)
    _make_module("core.web", package=True, honest=True)
    for _name in ("app", "auth", "routes"):
        _make_module("core.web." + _name, honest=True)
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
                 **_UTILS_ATTRS)
    _make_module("mcub_utils.utils.strings", Strings=Strings)
    _make_module("mcub_utils.utils.helpers", **_UTILS_ATTRS)
