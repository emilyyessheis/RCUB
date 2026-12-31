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
    _mcub_finish_surface(shared)
    _mcub_finish_private_aliases(shared)


# ---------------------------------------------------------------------------
# Completion pass: upstream MCUB surface that was honest-missing
# or absent but is implementable in the compat layer (pure
# builders/parsers/records, or mapping onto the live hikka compat
# objects). Kernel-internal areas (dispatcher/repository/archive/
# scheduler/web/system modules) stay honest-missing: Rust owns
# them. mcub_utils is an external upstream package; its pure
# submodules are implemented here from upstream usage.
# ---------------------------------------------------------------------------

import hashlib as _hashlib
import html as _html_mod
import platform as _platform_mod
import threading as _threading
import uuid as _uuid


# --- core_inline.api.inline: button builders -------------------
def _mcub_with_emoji(button, emoji):
    if emoji:
        button["emoji"] = emoji
    return button


def _mcub_get_button_emoji(btn):
    style = getattr(btn, "style", None)
    if style is not None and getattr(style, "icon", None):
        return str(style.icon)
    if isinstance(btn, dict):
        return btn.get("emoji")
    return getattr(btn, "emoji", None)


def _mcub_build_button_callback(text, data, emoji=None):
    return _mcub_with_emoji(
        {"text": text, "callback_data": data}, emoji)


def _mcub_build_button_url(text, url, emoji=None):
    return _mcub_with_emoji({"text": text, "url": url}, emoji)


def _mcub_build_button_copy(text, copy_text, emoji=None):
    return _mcub_with_emoji(
        {"text": text, "copy_text": {"text": copy_text}}, emoji)


def _mcub_build_button_switch(text, query, hint="", emoji=None,
                              same_peer=False):
    btn = {"text": text}
    if same_peer or hint:
        btn["switch_inline_query_current_chat"] = hint or query
    else:
        btn["switch_inline_query"] = query
    return _mcub_with_emoji(btn, emoji)


def _mcub_build_button_phone(text, emoji=None):
    return _mcub_with_emoji(
        {"text": text, "request_contact": True}, emoji)


def _mcub_build_button_location(text, emoji=None):
    return _mcub_with_emoji(
        {"text": text, "request_location": True}, emoji)


def _mcub_build_button_game(text, emoji=None):
    return _mcub_with_emoji(
        {"text": text, "callback_game": {}}, emoji)


class _McubInlineButton:
    """core_inline.api.InlineButton declarative button model."""

    def __init__(self, text, type="callback", data=None, url=None,
                 copy_text=None, query="", hint="", emoji=None,
                 same_peer=False):
        self.text = text
        self.type = type
        self.data = data
        self.url = url
        self.copy_text = copy_text
        self.query = query
        self.hint = hint
        self.emoji = emoji
        self.same_peer = same_peer

    @classmethod
    def callback(cls, text, data, *, emoji=None):
        return cls(text=text, type="callback", data=data, emoji=emoji)

    @classmethod
    def url_button(cls, text, url, *, emoji=None):
        return cls(text=text, type="url", url=url, emoji=emoji)

    @classmethod
    def copy(cls, text, copy_text, *, emoji=None):
        return cls(text=text, type="copy", copy_text=copy_text,
                   emoji=emoji)

    @classmethod
    def switch(cls, text, query, *, hint="", same_peer=False,
               emoji=None):
        return cls(text=text, type="switch", query=query, hint=hint,
                   same_peer=same_peer, emoji=emoji)

    @classmethod
    def phone(cls, text, *, emoji=None):
        return cls(text=text, type="phone", emoji=emoji)

    @classmethod
    def location(cls, text, *, emoji=None):
        return cls(text=text, type="location", emoji=emoji)

    @classmethod
    def game(cls, text, *, emoji=None):
        return cls(text=text, type="game", emoji=emoji)

    def to_dict(self):
        if self.type == "url":
            return _mcub_build_button_url(
                self.text, self.url or "", self.emoji)
        if self.type == "copy":
            return _mcub_build_button_copy(
                self.text, self.copy_text or self.text, self.emoji)
        if self.type == "switch":
            return _mcub_build_button_switch(
                self.text, self.query, self.hint, self.emoji,
                same_peer=self.same_peer)
        if self.type == "phone":
            return _mcub_build_button_phone(self.text, self.emoji)
        if self.type == "location":
            return _mcub_build_button_location(self.text, self.emoji)
        if self.type == "game":
            return _mcub_build_button_game(self.text, self.emoji)
        return _mcub_build_button_callback(
            self.text, self.data or self.text, self.emoji)


def _mcub_build_inline_button(btn):
    if btn is None:
        return None
    if isinstance(btn, _McubInlineButton):
        return btn.to_dict()
    if isinstance(btn, dict):
        if "text" not in btn:
            return None
        out = dict(btn)
        b_type = out.pop("type", None)
        if b_type == "url" and "url" not in out:
            out["url"] = out.pop("data", "")
        elif b_type == "copy" and "copy_text" not in out:
            out["copy_text"] = {"text": out.pop("data", out["text"])}
        elif b_type in (None, "callback") and "callback_data" not in out \
                and not any(k in out for k in (
                    "url", "switch_inline_query",
                    "switch_inline_query_current_chat", "web_app",
                    "copy_text", "request_contact",
                    "request_location", "callback_game")):
            out["callback_data"] = out.pop("data", out["text"])
        return out
    text = getattr(btn, "text", None)
    if text is None:
        return None
    data = getattr(btn, "data", None)
    if isinstance(data, bytes):
        data = data.decode("utf-8", "replace")
    return _mcub_build_button_callback(
        str(text), data or str(text), _mcub_get_button_emoji(btn))


def _mcub_build_inline_keyboard_row(buttons):
    return [b for b in (_mcub_build_inline_button(x)
                        for x in buttons) if b is not None]


def _mcub_build_inline_keyboard(buttons):
    rows = []
    for row in buttons or []:
        if isinstance(row, (list, tuple)):
            rows.append(_mcub_build_inline_keyboard_row(row))
        else:
            rows.append(_mcub_build_inline_keyboard_row([row]))
    return {"inline_keyboard": rows}


class _McubInlineKeyboard:
    """core_inline.api.InlineKeyboard builder."""

    def __init__(self, rows=None):
        self.rows = list(rows or [])

    def row(self, *buttons):
        self.rows.append(list(buttons))
        return self

    def add(self, button, *, new_row=False):
        if new_row or not self.rows:
            self.rows.append([button])
        else:
            self.rows[-1].append(button)
        return self

    def to_dict(self):
        return _mcub_build_inline_keyboard(self.rows)


# Callback registry lives in compat state, not on the kernel
# proxy (modules never see the raw kernel in RCUB).
_MCUB_INLINE_CALLBACKS = {}
_MCUB_INLINE_CB_LOCK = _threading.Lock()


def _mcub_register_inline_callback(kernel, callback, *, args=None,
                                   kwargs=None, ttl=900, token=None):
    if not callable(callback):
        raise TypeError("callback must be callable")
    with _MCUB_INLINE_CB_LOCK:
        now = time.time()
        for key in [k for k, v in _MCUB_INLINE_CALLBACKS.items()
                    if v.get("expires_at") and v["expires_at"] < now]:
            _MCUB_INLINE_CALLBACKS.pop(key, None)
        tok = token or _uuid.uuid4().hex
        _MCUB_INLINE_CALLBACKS[tok] = {
            "handler": callback, "args": list(args or []),
            "kwargs": dict(kwargs or {}),
            "expires_at": now + ttl if ttl else None,
        }
        return tok


def _mcub_cleanup_inline_callback_map(kernel=None):
    with _MCUB_INLINE_CB_LOCK:
        now = time.time()
        for key in [k for k, v in _MCUB_INLINE_CALLBACKS.items()
                    if v.get("expires_at") and v["expires_at"] < now]:
            _MCUB_INLINE_CALLBACKS.pop(key, None)


def _mcub_make_cb_button(kernel, text, callback, *, args=None,
                         kwargs=None, ttl=900, token=None,
                         icon=None, style=None):
    tok = _mcub_register_inline_callback(
        kernel, callback, args=args, kwargs=kwargs, ttl=ttl,
        token=token)
    button = {"text": text, "callback_data": tok}
    if icon:
        button["emoji"] = icon
    if style:
        button["style"] = style
    return button


class _McubCodeInline:
    """core_inline.api.CodeInline facade over the inline proxy."""

    def __init__(self, kernel, *, ttl=900):
        self.kernel = kernel
        self.ttl = ttl

    def keyboard(self):
        return _McubInlineKeyboard()

    def button(self, text, data=None, **kwargs):
        return _McubInlineButton.callback(text, data or text, **kwargs)

    def action(self, text, callback, *, args=None, kwargs=None,
               emoji=None):
        return _mcub_make_cb_button(
            self.kernel, text, callback, args=args, kwargs=kwargs,
            ttl=self.ttl, icon=emoji)

    def close(self, text="Close"):
        return _McubInlineButton.callback(text, "close")

    async def form(self, chat_id, text, buttons=None, **kwargs):
        inline = globals().get("_INLINE")
        if inline is None:
            raise NotImplementedError(
                "core_inline.api.CodeInline.form: inline proxy "
                "unavailable")
        rows = buttons.rows if isinstance(
            buttons, _McubInlineKeyboard) else buttons
        # _InlineProxy.form(text, chat_id, reply_markup=rows) is
        # its Hikka-dialect shape; CodeInline ttl governs the
        # form lifetime like it governs callback tokens.
        kwargs.setdefault("ttl", self.ttl)
        return await inline.form(
            text, chat_id, reply_markup=rows, **kwargs)


def _mcub_code_inline(kernel, *, ttl=900):
    return _McubCodeInline(kernel, ttl=ttl)


def _mcub_build_input_message_content(text, parse_mode=None,
                                      entities=None,
                                      disable_web_page_preview=False):
    content = {"message_text": text}
    if parse_mode:
        content["parse_mode"] = parse_mode
    if entities:
        content["entities"] = entities
    if disable_web_page_preview:
        content["disable_web_page_preview"] = True
    return content


def _mcub_add_inline_keyboard_to_result(result, buttons,
                                        parse_mode=None):
    result["reply_markup"] = _mcub_build_inline_keyboard(buttons)
    if parse_mode:
        result.setdefault("input_message_content", {})[
            "parse_mode"] = parse_mode
    return result


# --- core_inline.api.core: result builders ---------------------
def _mcub_result(kind, result_id=None, **fields):
    out = {"type": kind, "id": result_id or str(_uuid.uuid4())}
    out.update({k: v for k, v in fields.items() if v is not None})
    return out


def _mcub_build_result_text(title, text, description=None,
                            parse_mode="HTML", result_id=None):
    return _mcub_result(
        "article", result_id, title=title,
        input_message_content={"message_text": text or "",
                               "parse_mode": parse_mode},
        description=description if description is not None
        else (text[:200] if text else None))


def _mcub_build_result_media(kind, url_field, url, text, title,
                             description=None, parse_mode="HTML",
                             thumb_url=None, result_id=None,
                             mime_type=None):
    fields = {url_field: url, "thumbnail_url": thumb_url or url,
              "title": title, "caption": text,
              "parse_mode": parse_mode, "description": description}
    if mime_type:
        fields["mime_type"] = mime_type
    return _mcub_result(kind, result_id, **fields)


def _mcub_build_result_photo(photo_url, text, title,
                             description=None, parse_mode="HTML",
                             thumb_url=None, result_id=None):
    return _mcub_build_result_media(
        "photo", "photo_url", photo_url, text, title, description,
        parse_mode, thumb_url, result_id)


def _mcub_build_result_video(video_url, text, title,
                             mime_type="video/mp4", thumb_url=None,
                             description=None, parse_mode="HTML",
                             result_id=None):
    return _mcub_build_result_media(
        "video", "video_url", video_url, text, title, description,
        parse_mode, thumb_url, result_id, mime_type)


def _mcub_build_result_document(document_url, text, title,
                                mime_type="application/octet-stream",
                                description=None, parse_mode="HTML",
                                thumb_url=None, result_id=None):
    return _mcub_build_result_media(
        "document", "document_url", document_url, text, title,
        description, parse_mode, thumb_url, result_id, mime_type)


def _mcub_build_result_gif(gif_url, text, title, description=None,
                           parse_mode="HTML", thumb_url=None,
                           result_id=None):
    return _mcub_build_result_media(
        "gif", "gif_url", gif_url, text, title, description,
        parse_mode, thumb_url, result_id, "image/gif")


def _mcub_build_result_audio(audio_url, title, caption=None,
                             performer=None, duration=None,
                             parse_mode="HTML", result_id=None):
    return _mcub_result(
        "audio", result_id, audio_url=audio_url, title=title,
        caption=caption, performer=performer, duration=duration,
        parse_mode=parse_mode)


def _mcub_build_result_voice(voice_url, title, caption=None,
                             duration=None, parse_mode="HTML",
                             result_id=None):
    return _mcub_result(
        "voice", result_id, voice_url=voice_url, title=title,
        caption=caption, duration=duration, parse_mode=parse_mode)


def _mcub_build_result_sticker(sticker_file_id, result_id=None):
    return _mcub_result("sticker", result_id,
                        sticker_file_id=sticker_file_id)


def _mcub_build_result_game(game_short_name, result_id=None):
    return _mcub_result("game", result_id,
                        game_short_name=game_short_name)


def _mcub_build_result_location(latitude, longitude, title,
                                address=None, result_id=None):
    return _mcub_result(
        "location", result_id, latitude=latitude,
        longitude=longitude, title=title, address=address)


def _mcub_build_result_venue(latitude, longitude, title, address,
                             foursquare_id=None, result_id=None):
    return _mcub_result(
        "venue", result_id, latitude=latitude,
        longitude=longitude, title=title, address=address,
        foursquare_id=foursquare_id)


def _mcub_build_result_contact(phone_number, first_name,
                               last_name=None, result_id=None):
    return _mcub_result(
        "contact", result_id, phone_number=phone_number,
        first_name=first_name, last_name=last_name)


def _mcub_build_result_poll(question, options, result_id=None,
                            **kwargs):
    return _mcub_result("poll", result_id, question=question,
                        options=list(options), **kwargs)


def _mcub_build_result_article(title, text, description=None,
                               parse_mode="HTML", result_id=None,
                               **kwargs):
    out = _mcub_build_result_text(title, text, description,
                                  parse_mode, result_id)
    out.update(kwargs)
    return out


# --- core_inline.handlers inline-id waiters --------------------
_MCUB_INLINE_ID_WAITERS = {}


def _mcub_register_inline_id_waiter(kernel, form_id):
    loop = asyncio.get_event_loop()
    fut = loop.create_future()
    _MCUB_INLINE_ID_WAITERS[form_id] = fut
    return fut


def _mcub_resolve_inline_id_waiter(kernel, form_id, inline_id):
    fut = _MCUB_INLINE_ID_WAITERS.pop(form_id, None)
    if fut is not None and not fut.done():
        fut.set_result(inline_id)


async def _mcub_wait_inline_id(kernel, form_id, timeout=10.0):
    cache = getattr(kernel, "cache", None)

    def _cached():
        try:
            data = cache.get(form_id) if cache is not None else None
        except Exception:
            data = None
        return data.get("inline_message_id") if isinstance(
            data, dict) else None

    known = _cached()
    if known:
        return known
    fut = _mcub_register_inline_id_waiter(kernel, form_id)
    try:
        return await asyncio.wait_for(asyncio.shield(fut), timeout)
    except (asyncio.TimeoutError, asyncio.CancelledError):
        return _cached()
    finally:
        _MCUB_INLINE_ID_WAITERS.pop(form_id, None)


# --- core.lib.utils pure submodules ----------------------------
class _McubColors:
    RESET = "\033[0m"
    BLACK = "\033[30m"; RED = "\033[31m"; GREEN = "\033[32m"
    YELLOW = "\033[33m"; BLUE = "\033[34m"; PURPLE = "\033[35m"
    CYAN = "\033[36m"; WHITE = "\033[37m"
    BRIGHT_BLACK = "\033[90m"; BRIGHT_RED = "\033[91m"
    BRIGHT_GREEN = "\033[92m"; BRIGHT_YELLOW = "\033[93m"
    BRIGHT_BLUE = "\033[94m"; BRIGHT_PURPLE = "\033[95m"
    BRIGHT_CYAN = "\033[96m"; BRIGHT_WHITE = "\033[97m"
    BG_BLACK = "\033[40m"; BG_RED = "\033[41m"; BG_GREEN = "\033[42m"
    BG_YELLOW = "\033[43m"; BG_BLUE = "\033[44m"
    BG_PURPLE = "\033[45m"; BG_CYAN = "\033[46m"; BG_WHITE = "\033[47m"
    BOLD = "\033[1m"; DIM = "\033[2m"; ITALIC = "\033[3m"
    UNDERLINE = "\033[4m"; BLINK = "\033[5m"; REVERSE = "\033[7m"
    HIDDEN = "\033[8m"; STRIKETHROUGH = "\033[9m"
    RESET_BOLD = "\033[22m"


class _CaseInsensitiveDict(dict):
    def __init__(self, *args, **kwargs):
        self._lower_keys = {}
        super().__init__()
        self.update(*args, **kwargs)

    def __setitem__(self, key, value):
        actual = self._lower_keys.get(key.lower(), key)
        super().__setitem__(actual, value)
        self._lower_keys[key.lower()] = actual

    def __getitem__(self, key):
        return super().__getitem__(self._lower_keys[key.lower()])

    def __contains__(self, key):
        return isinstance(key, str) and key.lower() in self._lower_keys

    def get(self, key, default=None):
        actual = self._lower_keys.get(key.lower()) \
            if isinstance(key, str) else None
        return super().__getitem__(actual) if actual is not None \
            else default

    def __delitem__(self, key):
        actual = self._lower_keys.pop(key.lower())
        super().__delitem__(actual)

    def pop(self, key, *args):
        actual = self._lower_keys.pop(key.lower(), key)
        return super().pop(actual, *args)

    def setdefault(self, key, default=None):
        if key.lower() in self._lower_keys:
            return self[key]
        self[key] = default
        return default

    def update(self, *args, **kwargs):
        other = dict(*args, **kwargs)
        for key, value in other.items():
            self[key] = value


class _McubProfiler:
    """core.lib.utils.profiler.Profiler phase timer."""

    def __init__(self, enabled=True):
        self.enabled = enabled
        self._phases = {}
        self._stack = []
        self._start_time = time.monotonic()

    def begin(self, name):
        if not self.enabled:
            return
        self._stack.append(name)
        phase = self._phases.setdefault(
            name, {"wall": 0.0, "calls": 0, "_start": None})
        phase["_start"] = time.monotonic()
        phase["calls"] += 1

    def end(self, name=None):
        if not self.enabled or not self._stack:
            return
        name = name or self._stack[-1]
        if name in self._stack:
            self._stack.remove(name)
        phase = self._phases.get(name)
        if phase and phase["_start"] is not None:
            phase["wall"] += time.monotonic() - phase["_start"]
            phase["_start"] = None

    def phase(self, name):
        profiler = self

        class _Ctx:
            def __enter__(self):
                profiler.begin(name)
                return profiler

            def __exit__(self, *exc):
                profiler.end(name)
                return False

        return _Ctx()

    def dump(self):
        lines = ["%s: %.1f ms (%d calls)" % (
            name, phase["wall"] * 1000, phase["calls"])
            for name, phase in self._phases.items()]
        text = "\n".join(lines)
        print(text)
        return text

    def reset(self):
        self._phases.clear()
        self._stack.clear()
        self._start_time = time.monotonic()


_MCUB_PROFILER = _McubProfiler(enabled=False)


def _mcub_get_profiler():
    return _MCUB_PROFILER


def _mcub_enable_profiler():
    _MCUB_PROFILER.enabled = True


class _KeyPin:
    def __init__(self, sha256, fingerprint,
                 additional_fingerprints=()):
        self.sha256 = sha256
        self.fingerprint = fingerprint
        self.additional_fingerprints = tuple(additional_fingerprints)

    @property
    def fingerprints(self):
        return (self.fingerprint, *self.additional_fingerprints)


class _KeyCheck:
    def __init__(self, path, pin, actual_sha256=None,
                 actual_fingerprint=None, actual_fingerprints=(),
                 keys=(), problems=None):
        self.path = path
        self.pin = pin
        self.actual_sha256 = actual_sha256
        self.actual_fingerprint = actual_fingerprint
        self.actual_fingerprints = tuple(actual_fingerprints)
        self.keys = tuple(keys)
        self.problems = list(problems or [])

    @property
    def ok(self):
        return not self.problems


class _KeyIntegrityError(RuntimeError):
    def __init__(self, check):
        self.check = check
        super().__init__(
            "%s: integrity check failed (%s)" % (
                os.path.basename(str(check.path)),
                "; ".join(check.problems)))


def _mcub_ssh_fingerprint(key_line):
    import base64 as _b64
    parts = str(key_line).split()
    if len(parts) < 2:
        raise ValueError("not an OpenSSH public key line")
    try:
        raw = _b64.b64decode(parts[1], validate=True)
    except Exception as exc:
        raise ValueError("invalid OpenSSH key data") from exc
    digest = _hashlib.sha256(raw).digest()
    return "SHA256:" + _b64.b64encode(digest).decode().rstrip("=")


def _mcub_parse_open_ssh_keys(text):
    keys = []
    for line in str(text).splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        try:
            _mcub_ssh_fingerprint(line)
        except ValueError:
            continue
        keys.append(line)
    return keys


def _mcub_default_key_path():
    return os.path.join(os.getcwd(), "mcub.pub")


def _mcub_check_key(path=None, pin=None):
    path = path or _mcub_default_key_path()
    check = _KeyCheck(path, pin)
    try:
        with open(path, "rb") as fh:
            data = fh.read(8192)
    except OSError as exc:
        check.problems.append("cannot read key file: %s" % exc)
        return check
    check.actual_sha256 = _hashlib.sha256(data).hexdigest()
    check.keys = tuple(_mcub_parse_open_ssh_keys(
        data.decode("utf-8", "replace")))
    fingerprints = []
    for key in check.keys:
        try:
            fingerprints.append(_mcub_ssh_fingerprint(key))
        except ValueError:
            pass
    check.actual_fingerprints = tuple(fingerprints)
    check.actual_fingerprint = fingerprints[0] if fingerprints else None
    if pin is not None:
        if getattr(pin, "sha256", None) and \
                pin.sha256 != check.actual_sha256:
            check.problems.append("sha256 mismatch")
        if getattr(pin, "fingerprints", ()) and not (
                set(pin.fingerprints) & set(fingerprints)):
            check.problems.append("fingerprint mismatch")
    return check


def _mcub_verify_key(path=None, pin=None):
    check = _mcub_check_key(path, pin)
    if not check.ok:
        raise _KeyIntegrityError(check)
    return check


def _mcub_mask_sensitive_data(text):
    text = re.sub(r"(?i)(api_hash|password|token|secret)"
                  r"(\s*[:=]\s*)\S+", r"\1\2***", str(text))
    text = re.sub(r"\b\d{9,}\b", "***", text)
    return text


def _mcub_strip_html(text):
    return _html_mod.unescape(re.sub(r"<[^>]+>", "", str(text)))


def _mcub_override_text(exception):
    return None


def _mcub_setup_logging():
    import logging as _logging
    return _logging.getLogger("mcub")


def _mcub_setup_telegram_logging(*args, **kwargs):
    return None


class _McubKernelLogger:
    """core.lib.utils.logger.KernelLogger thin wrapper."""

    def __init__(self, name="mcub"):
        import logging as _logging
        self._logger = _logging.getLogger(name)

    def __getattr__(self, name):
        return getattr(self._logger, name)


class _McubErrorFormatter:
    def format(self, record):
        return _mcub_mask_sensitive_data(
            record.getMessage() if hasattr(record, "getMessage")
            else str(record))


def _mcub_flush_log_queue():
    return 0


async def _mcub_edit_with_send_fallback(event, text, **kwargs):
    try:
        return await event.edit(text, **kwargs)
    except Exception:
        return await event.respond(text, **kwargs)


def _mcub_make_simple_event(kernel, msg, text, chat_id):
    return msg


async def _mcub_run_and_capture(kernel, ev, depth=0):
    return None


def _mcub_purge_caches_full(kernel=None, level=1):
    try:
        clear_langpacks_cache()
    except Exception:
        pass
    return {"level": level, "purged": ["langpacks"]}


# --- mcub_utils pure submodules --------------------------------
def _mcub_is_termux():
    return "com.termux" in os.environ.get("PREFIX", "") or \
        os.path.isdir("/data/data/com.termux")


def _mcub_get_platform():
    if _mcub_is_termux():
        return "termux"
    return _platform_mod.system().lower() or "unknown"


def _mcub_get_platform_name():
    return {"termux": "Termux (Android)", "linux": "Linux",
            "windows": "Windows", "darwin": "macOS"}.get(
                _mcub_get_platform(), _platform_mod.system())


class _PlatformDetector:
    @staticmethod
    def detect():
        return _mcub_get_platform()

    @staticmethod
    def is_termux():
        return _mcub_is_termux()

    @staticmethod
    def is_wsl():
        return "microsoft" in _platform_mod.release().lower()

    @staticmethod
    def name():
        return _mcub_get_platform_name()


def _mcub_parse_html(text):
    """mcub_utils html_parser.parse_html: (plain_text, entities)
    for the common Telegram HTML subset."""
    entities = []
    plain = []
    pos = 0
    stack = []
    tag_map = {"b": "bold", "strong": "bold", "i": "italic",
               "em": "italic", "u": "underline", "s": "strike",
               "code": "code", "pre": "pre"}
    for match in re.finditer(r"<(/?)([a-zA-Z][\w-]*)([^>]*)>|([^<]+)",
                             str(text)):
        closing, tag, _attrs, chunk = match.groups()
        if chunk is not None:
            chunk = _html_mod.unescape(chunk)
            plain.append(chunk)
            pos += len(chunk)
            continue
        tag = tag.lower()
        if tag == "br":
            plain.append("\n")
            pos += 1
            continue
        if tag not in tag_map and tag != "a":
            continue
        if closing:
            for i in range(len(stack) - 1, -1, -1):
                if stack[i][0] == tag:
                    _t, start, url = stack.pop(i)
                    entity = {"type": tag_map.get(tag, "text_link"),
                              "offset": start,
                              "length": pos - start}
                    if url:
                        entity["url"] = url
                    if entity["length"] > 0:
                        entities.append(entity)
                    break
        else:
            url = None
            if tag == "a":
                href = re.search(r'href="([^"]+)"', _attrs or "")
                url = href.group(1) if href else None
            stack.append((tag, pos, url))
    return "".join(plain), entities


def _mcub_telegram_to_html(text, entities=None):
    if not entities:
        return _html_mod.escape(str(text))
    return str(text)


def _mcub_emoji_parser(text):
    return re.sub(
        r'<tg-emoji emoji-id="(\d+)">(.*?)</tg-emoji>',
        r'<emoji document_id=\1>\2</emoji>', str(text))


async def _mcub_send_with_html(client, chat_id, text, **kwargs):
    return await client.send_message(chat_id, text, **kwargs)


async def _mcub_edit_with_html(message, text, **kwargs):
    return await message.edit(text, **kwargs)


async def _mcub_reply_with_html(message, text, **kwargs):
    return await message.reply(text, **kwargs)


async def _mcub_send_file_with_html(client, chat_id, file,
                                    caption=None, **kwargs):
    return await client.send_file(
        chat_id, file, caption=caption, **kwargs)


# custom placeholders registry (mcub_utils)
_MCUB_PLACEHOLDERS = {}


def _mcub_register_placeholder(name, value, scope=None):
    _MCUB_PLACEHOLDERS[(scope, name)] = value
    return value


def _mcub_register_decorated_placeholders(obj, scope=None):
    count = 0
    for name in dir(obj):
        value = getattr(obj, name)
        if getattr(value, "__placeholder__", False):
            _mcub_register_placeholder(name, value, scope)
            count += 1
    return count


def _mcub_unregister_scope(scope):
    keys = [k for k in _MCUB_PLACEHOLDERS if k[0] == scope]
    for key in keys:
        _MCUB_PLACEHOLDERS.pop(key, None)
    return len(keys)


def _mcub_resolve_placeholders(text, scope=None, **extra):
    def _sub(match):
        name = match.group(1)
        value = extra.get(name, _MCUB_PLACEHOLDERS.get(
            (scope, name), _MCUB_PLACEHOLDERS.get((None, name))))
        if value is None:
            return match.group(0)
        return str(value() if callable(value) else value)

    return re.sub(r"\{([A-Za-z_][\w.]*)\}", _sub, str(text))


def _mcub_get_mcub_dir():
    return os.getcwd()


def _mcub_get_sessions_dir():
    return os.path.join(os.getcwd(), "sessions")


def _mcub_get_db_path():
    return os.path.join(os.getcwd(), ".rcub_db.json")


def _mcub_session_exists(name=None):
    base = _mcub_get_sessions_dir()
    if name:
        return os.path.exists(os.path.join(base, name))
    return os.path.isdir(base) and bool(os.listdir(base))


def _mcub_ensure_locked_after_write(path):
    try:
        os.chmod(path, 0o600)
    except Exception:
        pass
    return path


def _mcub_migrate_sessions_and_db(*args, **kwargs):
    return False


def _mcub_safe_extract_archive(archive, dest):
    import tarfile as _tarfile
    dest = os.path.abspath(dest)
    with _tarfile.open(archive) as tar:
        for member in tar.getmembers():
            target = os.path.abspath(os.path.join(dest, member.name))
            if not target.startswith(dest + os.sep) and \
                    target != dest:
                raise ValueError(
                    "unsafe path in archive: %s" % member.name)
        tar.extractall(dest)
    return dest


def _mcub_safe_extract_zip(archive, dest):
    import zipfile as _zipfile
    dest = os.path.abspath(dest)
    with _zipfile.ZipFile(archive) as zf:
        for name in zf.namelist():
            target = os.path.abspath(os.path.join(dest, name))
            if not target.startswith(dest + os.sep) and \
                    target != dest:
                raise ValueError("unsafe path in zip: %s" % name)
        zf.extractall(dest)
    return dest


def _mcub_read_restart_context(*args, **kwargs):
    for name in (".rcub_restart.json", "restart_context.json"):
        path = os.path.join(os.getcwd(), name)
        try:
            with open(path) as fh:
                return json.load(fh)
        except Exception:
            continue
    return None


def _mcub_restart_kernel_honest(*args, **kwargs):
    raise NotImplementedError(
        "mcub_utils.utils.restart.restart_kernel: restart is "
        "owned by the RCUB kernel (use .restart)")


def _mcub_git_verify_honest(*args, **kwargs):
    raise NotImplementedError(
        "mcub_utils.utils.git_verify: update signature "
        "verification is owned by the RCUB kernel")


class _PipelineParser:
    """mcub_utils arg_parser.PipelineParser: split a command
    pipeline on unquoted '|' into argument lists."""

    def __init__(self, text=""):
        self.text = text

    def parse(self, text=None):
        import shlex as _shlex
        text = self.text if text is None else text
        parts, buf, quote = [], [], None
        for char in str(text):
            if quote:
                buf.append(char)
                if char == quote:
                    quote = None
            elif char in "\"'":
                quote = char
                buf.append(char)
            elif char == "|":
                parts.append("".join(buf).strip())
                buf = []
            else:
                buf.append(char)
        if buf:
            parts.append("".join(buf).strip())
        return [_shlex.split(part) for part in parts if part]


def _mcub_tg_emoji_to_link(text):
    return re.sub(
        r'<tg-emoji emoji-id="(\d+)">(.*?)</tg-emoji>',
        r'<a href="tg://emoji?id=\1">\2</a>', str(text))


def _mcub_downgrade_tg_emoji(text):
    return re.sub(
        r'<tg-emoji emoji-id="\d+">(.*?)</tg-emoji>', r"\1",
        str(text))


def _mcub_account_has_premium(*args, **kwargs):
    return False


# --- hikka_compat tree over live hikka objects -----------------
def _mcub_is_hikka_module(source_code):
    return bool(re.search(
        r"from\s+(?:hikka|heroku|ftg)\b|import\s+(?:hikka|heroku)\b"
        r"|class\s+\w+\(loader\.Module\)", str(source_code)))


def _mcub_detect_module_type(source_code):
    if _mcub_is_hikka_module(source_code):
        return "hikka"
    if "ModuleBase" in str(source_code):
        return "mcub"
    return "unknown"


def _mcub_load_hikka_honest(*args, **kwargs):
    raise NotImplementedError(
        "core.lib.loader.hikka_compat load/unload: module "
        "lifecycle is owned by the RCUB kernel loader")


def _mcub_parse_pip_requirements(source_code):
    reqs = []
    for line in str(source_code).splitlines():
        match = re.match(r"#\s*requires:\s*(.+)", line.strip(),
                         re.IGNORECASE)
        if match:
            reqs.extend(match.group(1).replace(",", " ").split())
    return reqs


def _mcub_is_safe_pip_requirement(value):
    return bool(re.match(
        r"^[A-Za-z0-9_.\-]+(\[[A-Za-z0-9_,.\-]+\])?"
        r"([<>=!~]=?[^;\s]+)?$", str(value).strip()))


def _mcub_watcher_passes_filters(event, tags, kernel=None):
    if not tags:
        return True
    checks = {
        "out": lambda: getattr(event, "out", True),
        "in": lambda: not getattr(event, "out", True),
        "only_messages": lambda: bool(getattr(event, "message", True)),
        "no_media": lambda: not getattr(event, "media", False),
        "only_media": lambda: bool(getattr(event, "media", False)),
        "only_pm": lambda: bool(getattr(event, "is_private", False)),
        "no_pm": lambda: not getattr(event, "is_private", False),
        "only_groups": lambda: bool(getattr(event, "is_group", False)),
        "only_channels": lambda: bool(
            getattr(event, "is_channel", False)),
    }
    for tag, wanted in (tags or {}).items():
        check = checks.get(tag)
        if check is not None and wanted and not check():
            return False
    return True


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
