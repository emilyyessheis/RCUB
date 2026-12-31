# 2.4.26 audit additions (upstream def-level diff + import
# probe): kernel_proxy get_module_* helpers + EventProxy,
# loader.security record types, core.kernel.Kernel type,
# complete honest tree (core.modules.*, core.web.plugins.*,
# telegram_backend, hikka_compat.client), mcub_utils.utils
# submodules (security/arg_parser/tg_emoji honest, strings
# reload_packs/get_available_locales real).


class _McubEventProxy:
    """kernel_proxy.EventProxy: pass-through wrapper whose
    .client/._client is the per-module client proxy, never the
    raw client (upstream kernel_proxy.py semantics)."""

    def __init__(self, event, module_name=None, kernel=None):
        object.__setattr__(self, "_event", event)
        object.__setattr__(self, "_module_name", module_name)
        object.__setattr__(
            self, "_client_proxy",
            _ModuleClientProxy(module_name or "module"))

    def __getattribute__(self, name):
        if name in ("_event", "_module_name", "_client_proxy",
                    "__class__"):
            return object.__getattribute__(self, name)
        if name in ("client", "_client"):
            return object.__getattribute__(self, "_client_proxy")
        return getattr(object.__getattribute__(self, "_event"),
                       name)

    def __setattr__(self, name, value):
        if name in ("client", "_client"):
            raise CallInsecure(name, self._module_name)
        setattr(object.__getattribute__(self, "_event"),
                name, value)

    def __repr__(self):
        return repr(object.__getattribute__(self, "_event"))


def _mcub_wrap_event(event, module_name=None, kernel=None):
    if hasattr(event, "_client") or hasattr(event, "client"):
        return _McubEventProxy(event, module_name, kernel)
    return event


def _mcub_get_module_kernel(kernel, module_name, is_system=False):
    # RCUB never hands the raw kernel to module code, system or
    # not: the proxy is the documented surface (P0-2).
    return _ModuleKernelProxy(module_name)


def _mcub_get_module_client(kernel, module_name, is_system=False):
    return _ModuleClientProxy(module_name)


def _mcub_get_module_config(kernel, module_name, is_system=False):
    return _ConfigProxy(module_name)


def _mcub_get_module_db(kernel, module_name, is_system=False):
    return _ModuleDbProxy(module_name)


def _mcub_get_module_register(kernel, module_name,
                              is_system=False):
    return _ModuleRegisterProxy(module_name)


class _SecurityRecord:
    """loader.security record types (EventSecurityMeta /
    SecurityChatRules / SecurityChatDecision / SecurityChats /
    SecurityHandler): plain attribute records with upstream
    field defaults where known."""

    _fields = ()

    def __init__(self, *args, **kwargs):
        for index, field in enumerate(self._fields):
            if index < len(args):
                setattr(self, field, args[index])
            elif field in kwargs:
                setattr(self, field, kwargs.pop(field))
            else:
                setattr(self, field, None)
        for key, value in kwargs.items():
            setattr(self, key, value)

    def __repr__(self):
        inner = ", ".join(
            "%s=%r" % (f, getattr(self, f, None))
            for f in self._fields)
        return "%s(%s)" % (type(self).__name__, inner)


class _EventSecurityMeta(_SecurityRecord):
    _fields = ("chat_id", "user_id", "raw_text", "message_id")

    def __init__(self, *args, **kwargs):
        _SecurityRecord.__init__(self, *args, **kwargs)
        if self.raw_text is None:
            self.raw_text = ""


class _SecurityChatRules(_SecurityRecord):
    _fields = ("chat_id", "rules", "enabled")


class _SecurityChatDecision(_SecurityRecord):
    _fields = ("allowed", "reason", "chat_id", "user_id")


class _SecurityChats(_SecurityRecord):
    _fields = ("chats",)


class _SecurityHandler(_SecurityRecord):
    _fields = ("handler", "permissions")


class _McubVersionParseError(Exception):
    """core.version.InvalidVersion stand-in when packaging is
    unavailable."""


def _mcub_version_parse(value):
    try:
        from packaging.version import parse as _parse
        return _parse(str(value))
    except Exception:
        parts = []
        for part in str(value).split("."):
            num = part.split("-")[0]
            if not num.isdigit():
                raise _McubVersionParseError(str(value))
            parts.append(int(num))
        return tuple(parts)


def _mcub_purge_caches(*args, **kwargs):
    """core.lib.utils.purge_caches: clears the langpack cache
    (the cache compat owns); returns True."""
    try:
        clear_langpacks_cache()
    except Exception:
        pass
    return True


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
    # tetko compat (loaded later) re-registers core.version with
    # the TETKO kernel version; keep the MCUB version helpers
    # merged in instead of silently dropping them.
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
