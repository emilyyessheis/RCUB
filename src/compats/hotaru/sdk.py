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
