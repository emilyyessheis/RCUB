# Hotaru compat: hotaru/hotaru_sdk packages; loader.py is the .hmod/.hkernel/.hbk loader.
#
# The decorators here tag handlers with the same __hotaru_sdk__ /
# __hotaru_rules__ metadata the loader's own shim uses, so SDK
# semantics (group/subcommand, checks, cooldown, concurrency,
# before/after/error, service/subscribe, screen/inline routing,
# typed arguments) apply to modules loaded through the loader.
# Command/watcher registration still rides the shared Hikka
# surface for modules installed as regular RCUB modules.
import threading as _threading


class _SDKError(RuntimeError):
    pass


class _ArgumentError(_SDKError, ValueError):
    pass


class _CheckFailed(_SDKError, PermissionError):
    pass


def _tag(func, kind, name=None, args=(), opts=None):
    func.__hotaru_sdk__ = (kind, name or func.__name__,
                           tuple(args), dict(opts or {}))
    return func


def _named(kind):
    def factory(*args, **kwargs):
        name = kwargs.pop("name", None)
        if args and isinstance(args[0], str) and kind != "subscribe":
            if kind != "subcommand" and name is None:
                name, args = args[0], args[1:]
        if args and callable(args[0]) and len(args) == 1:
            func = args[0]
            setattr(func, "__hotaru_%s__" % kind, func.__name__)
            return _tag(func, kind, func.__name__, opts=kwargs)
        def deco(func):
            setattr(func, "__hotaru_%s__" % kind, name or func.__name__)
            return _tag(func, kind, name or func.__name__,
                        args=args, opts=kwargs)
        return deco
    return factory


def _rule(kind, value):
    def deco(func):
        func.__hotaru_rules__ = [
            *getattr(func, "__hotaru_rules__", []), (kind, value)]
        return func
    return deco


def _cooldown(rate, *, seconds):
    if rate < 1 or seconds <= 0:
        raise ValueError("Positive cooldown required")
    return _rule("cooldown", (int(rate), float(seconds)))


def _concurrency(limit):
    if limit < 1:
        raise ValueError("Positive concurrency required")
    return _rule("concurrency", _threading.BoundedSemaphore(int(limit)))


def _check(predicate):
    return _rule("check", predicate)


def _field(*, default=None, **kwargs):
    return default


class _SdkConfig:
    """hotaru_sdk Config: typed fields filled from ctx.config."""
    def __init__(self, ctx):
        try:
            from typing import get_type_hints
            hints = get_type_hints(type(self))
        except Exception:
            hints = {}
        config = ctx.config if ctx is not None else {}
        for key in hints:
            setattr(self, key,
                    config.get(key, getattr(type(self), key, None)))


class _Extension:
    def __init__(self, proxy, name):
        self._proxy, self.name = proxy, name

    async def call(self, method, value=""):
        return await self._proxy.call(self.name, method, value)


class _Extensions:
    def __init__(self, proxy):
        self._proxy = proxy

    def get(self, name):
        if not self._proxy.has(name):
            raise _SDKError(f"Missing service {name}")
        return _Extension(self._proxy, name)

    def __getattr__(self, name):
        return getattr(self._proxy, name)


class _UiAction:
    def __init__(self, label, style=None, row=0, callback=None):
        self.label, self.style = label, style
        self.row, self.callback = row, callback


class _UiView:
    def __init__(self, *actions):
        self.actions = list(actions)

    def add(self, action):
        self.actions.append(action)
        return self

    def bind(self, raw=None):
        return [[{"text": a.label, "callback": a.callback or a.label}]
                for a in self.actions]


def register_hotaru_compat(shared):
    # hotaru / hotaru_sdk (Hotaru framework): Cog + decorators +
    # ctx surface; the loader Hotaru compat provides the
    # .hmod/.hkernel/.hbk loader, consent and kernels.
    def command(name=None, aliases=(), **kwargs):
        deco = hikka_command(name, aliases=aliases, **kwargs) \
            if not callable(name) else None
        if callable(name):
            func = hikka_command(name)
            return _tag(func, "command", func.__name__,
                        opts={"aliases": tuple(aliases)})
        def wrap(func):
            func = deco(func)
            return _tag(func, "command",
                        name or kwargs.get("name") or func.__name__,
                        opts={"aliases": tuple(aliases), **kwargs})
        return wrap

    def watcher(name=None, **kwargs):
        if callable(name):
            func = hikka_watcher(name)
            return _tag(func, "watcher", func.__name__,
                        args=(kwargs.get("event", "message"),))
        deco = hikka_watcher(name, **kwargs)
        def wrap(func):
            func = deco(func)
            return _tag(func, "watcher", name or func.__name__,
                        args=(kwargs.get("event", "message"),))
        return wrap

    def listener(event="message", name=None):
        def deco(func):
            func = hikka_watcher(func)
            func.__hotaru_listener_event__ = event
            return _tag(func, "watcher", name or func.__name__,
                        args=(event,))
        return deco

    def task(interval=60.0, seconds=None, name=None, **kwargs):
        secs = float(seconds if seconds is not None else interval) \
            if not callable(interval) else 60.0
        if callable(interval):
            func = hikka_loop(interval)
            return _tag(func, "task", func.__name__,
                        opts={"seconds": secs})
        deco = hikka_loop(secs)
        def wrap(func):
            func = deco(func)
            return _tag(func, "task", name or func.__name__,
                        opts={"seconds": secs})
        return wrap

    ui = _make_module(
        "hotaru_sdk.ui",
        button=lambda *, label, style=None, row=0, callback=None:
            _UiAction(label, style, row, callback),
        Action=_UiAction, View=_UiView, Pagination=_UiView,
        Confirmation=_UiView, Toggle=_UiView, Progress=_UiView)
    sdk_attrs = dict(
        __version__="1.0.0",
        Cog=HikkaModule, Module=HikkaModule,
        Config=_SdkConfig, field=_field,
        Extension=_Extension, Extensions=_Extensions,
        command=command, watcher=watcher, listener=listener,
        task=task, schedule=task, loop=task,
        group=_named("group"), subcommand=_named("subcommand"),
        screen=_named("screen"), subscribe=_named("subscribe"),
        inline=_named("inline"), service=_named("service"),
        error=_named("error"), before_invoke=_named("before_invoke"),
        after_invoke=_named("after_invoke"),
        cooldown=_cooldown, concurrency=_concurrency, check=_check,
        owner_only=lambda: _rule(
            "check", lambda ctx: ctx.is_owner),
        private_only=lambda: _rule(
            "check", lambda ctx: (ctx.chat_id or 0) > 0),
        group_only=lambda: _rule(
            "check", lambda ctx: (ctx.chat_id or 0) < 0),
        guest_command=mcub_guest_command,
        bot_command=mcub_bot_command,
        inline_handler=hikka_inline_handler,
        callback_handler=hikka_callback_handler,
        ModuleConfig=ModuleConfig, ConfigValue=ConfigValue,
        validators=validators, Screen=Screen,
        InlineCall=InlineMessage, ui=ui,
        SDKError=_SDKError, ArgumentError=_ArgumentError,
        CheckFailed=_CheckFailed)
    hotaru_sdk = _make_module("hotaru_sdk", **sdk_attrs)
    _make_module("hotaru", package=True, sdk=hotaru_sdk, ui=ui,
                 Cog=HikkaModule, Module=HikkaModule,
                 Config=_SdkConfig, field=_field,
                 command=command, watcher=watcher,
                 listener=listener,
                 group=sdk_attrs["group"],
                 subcommand=sdk_attrs["subcommand"],
                 screen=sdk_attrs["screen"],
                 subscribe=sdk_attrs["subscribe"],
                 service=sdk_attrs["service"],
                 cooldown=_cooldown, concurrency=_concurrency,
                 check=_check,
                 owner_only=sdk_attrs["owner_only"],
                 private_only=sdk_attrs["private_only"],
                 group_only=sdk_attrs["group_only"],
                 guest_command=mcub_guest_command,
                 bot_command=mcub_bot_command,
                 loop=task, task=task, Screen=Screen,
                 InlineCall=InlineMessage,
                 utils=shared["ataraxia.utils"],
                 loader=shared["ataraxia.loader"])
    _make_module("hotaru.sdk", **sdk_attrs)
    _make_module("hotaru.inline", package=True, Screen=Screen,
                 InlineCall=InlineMessage)
    _make_module("hotaru.inline.screens", Screen=Screen)
    _make_module("hotaru.inline.types", InlineCall=InlineMessage)
