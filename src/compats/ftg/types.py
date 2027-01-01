# FTG (Friendly Telegram) compat -- shared helpers, exceptions,
# typing aliases. Parts exec in order into the sidecar globals
# (one shared namespace, no imports between parts), so every
# top-level name here is _ftg_/_FTG prefixed: a bare `Module` or
# `utils` would clobber sidecar globals other compats rely on.
#
# Upstream reference: friendly-telegram/friendly-telegram
# (loader.py, utils.py, database/, configurator.py, compat/,
# translations/core.py, main.py). That tree has no inline.py /
# security.py / types.py: those surfaces are the later FTG
# dialect modules in the wild import (FTG is Hikka's ancestor),
# provided here over the same sidecar mechanisms Hikka uses.


def _ftg_g(name, default=None):
    """Sidecar global by name, or default when the compat runs
    standalone (harness / FTG loaded before hikka/mcub)."""
    return globals().get(name, default)


def _ftg_log(message):
    log = _ftg_g("_log")
    if callable(log):
        try:
            log(message)
            return
        except Exception:
            pass
    try:
        logging.getLogger("ftg").warning("%s", message)
    except Exception:
        pass


def _ftg_logger(name):
    try:
        return logging.getLogger("ftg." + str(name))
    except Exception:
        return logging.getLogger("ftg")


async def _ftg_maybe_await(value):
    maybe = _ftg_g("_maybe_await")
    if callable(maybe):
        return await maybe(value)
    import inspect as _inspect
    if _inspect.isawaitable(value):
        return await value
    return value


def _ftg_call_with_arity(func, *args):
    """Call func with as many of args as it accepts (FTG hooks
    vary: config_complete(), client_ready(client, db), doc())."""
    helper = _ftg_g("_call_with_arity")
    if callable(helper):
        return helper(func, *args)
    import inspect as _inspect
    try:
        params = list(_inspect.signature(func).parameters.values())
    except (TypeError, ValueError):
        return func(*args)
    if any(p.kind == _inspect.Parameter.VAR_POSITIONAL
           for p in params):
        return func(*args)
    positional = [p for p in params if p.kind in (
        _inspect.Parameter.POSITIONAL_ONLY,
        _inspect.Parameter.POSITIONAL_OR_KEYWORD)]
    return func(*args[:len(positional)])


def _ftg_version_tuple():
    version = _ftg_g("_VERSION")
    if isinstance(version, str):
        parts = []
        for chunk in version.split("."):
            digits = "".join(c for c in chunk if c.isdigit())
            parts.append(int(digits) if digits else 0)
        if parts:
            return tuple(parts)
    return (1, 0, 0)


# Exceptions: reuse the sidecar classes when present so identity
# holds across dialects (the lifecycle catches SelfUnload etc.
# by class); define honest local ones standalone.
class _FTGException(Exception):
    """Friendly Telegram compat error."""


def _ftg_exception(name, bases=(Exception,)):
    existing = _ftg_g(name)
    if isinstance(existing, type) and issubclass(existing,
                                                 BaseException):
        return existing
    return type(name, bases, {
        "__doc__": "FTG %s (standalone fallback)." % name})


_FTGLoadError = _ftg_exception("LoadError", (_FTGException,))
_FTGCoreOverwriteError = _ftg_exception(
    "CoreOverwriteError", (_FTGLoadError,))
_FTGCoreUnloadError = _ftg_exception("CoreUnloadError")
_FTGSelfUnload = _ftg_exception("SelfUnload")
_FTGSelfSuspend = _ftg_exception("SelfSuspend")
_FTGStopLoop = _ftg_exception("StopLoop")
_FTGInlineDownError = _ftg_exception(
    "InlineDownError", (AttributeError,))
_FTGCallInsecure = _ftg_exception("CallInsecure")


class _FTGCacheRecord:
    """loader.CacheRecord* fallback (hikka compat classes are
    reused when that compat already loaded)."""

    _fields = ("id",)

    def __init__(self, *args, **kwargs):
        for index, field in enumerate(self._fields):
            value = args[index] if index < len(args) else \
                kwargs.get(field)
            setattr(self, field, value)
        for key, value in kwargs.items():
            if key not in self._fields:
                setattr(self, key, value)

    def __repr__(self):
        inner = ", ".join(
            "%s=%r" % (f, getattr(self, f, None))
            for f in self._fields)
        return "%s(%s)" % (type(self).__name__, inner)


def _ftg_cache_record(name, fields):
    existing = _ftg_g(name)
    if isinstance(existing, type):
        return existing
    return type(name, (_FTGCacheRecord,), {"_fields": fields})


_FTGCacheRecordEntity = _ftg_cache_record(
    "CacheRecordEntity", ("id", "entity"))
_FTGCacheRecordPerms = _ftg_cache_record(
    "CacheRecordPerms", ("id", "perms"))
_FTGCacheRecordFullChannel = _ftg_cache_record(
    "CacheRecordFullChannel", ("id", "channel"))
_FTGCacheRecordFullUser = _ftg_cache_record(
    "CacheRecordFullUser", ("id", "user"))


async def _ftg_wrap(func):
    """types.wrap: await func(), suppress any exception."""
    try:
        return await _ftg_maybe_await(func())
    except Exception:
        return None


def _ftg_syncwrap(func):
    """types.syncwrap: call func(), suppress any exception."""
    try:
        return func()
    except Exception:
        return None


def _ftg_types_attrs():
    attrs = {
        "FTGException": _FTGException,
        "FriendlyTelegramException": _FTGException,
        "LoadError": _FTGLoadError,
        "CoreOverwriteError": _FTGCoreOverwriteError,
        "CoreUnloadError": _FTGCoreUnloadError,
        "SelfUnload": _FTGSelfUnload,
        "SelfSuspend": _FTGSelfSuspend,
        "StopLoop": _FTGStopLoop,
        "InlineDownError": _FTGInlineDownError,
        "CallInsecure": _FTGCallInsecure,
        "CacheRecord": _FTGCacheRecordEntity,
        "CacheRecordEntity": _FTGCacheRecordEntity,
        "CacheRecordPerms": _FTGCacheRecordPerms,
        "CacheRecordFullChannel": _FTGCacheRecordFullChannel,
        "CacheRecordFullUser": _FTGCacheRecordFullUser,
        "JSONSerializable": (str, int, float, bool, list, dict,
                             type(None)),
        "ListLike": (list, set, tuple),
        "Command": types.FunctionType,
        "wrap": _ftg_wrap,
        "syncwrap": _ftg_syncwrap,
        "logger": _ftg_logger("types"),
    }
    # Filled by later parts; resolved at register time.
    for name, global_name in (
            ("Module", "_FTGModule"),
            ("Library", "_FTGLibrary"),
            ("ModuleConfig", "_FTGModuleConfig"),
            ("LibraryConfig", "_FTGModuleConfig"),
            ("ConfigValue", "_FTGConfigValue"),
            ("ConfigCategory", "_FTGConfigCategory"),
            ("Strings", "_FTGStrings"),
            ("Database", "_FTGDatabase"),
            ("InlineManager", "_FTGInlineManager"),
            ("SecurityGroup", "_FTGSecurityGroup"),
            ("SecurityChecker", "_FTGSecurityChecker"),
            ("Translator", "_FTGTranslator"),
            ("PointerList", "_FTGPointerList"),
            ("PointerDict", "_FTGPointerDict")):
        value = _ftg_g(global_name)
        if value is not None:
            attrs[name] = value
    for name in ("InlineMessage", "InlineCall", "BotMessage",
                 "BotInlineCall", "BotInlineMessage",
                 "InlineQuery", "InlineUnit", "InlineResults"):
        value = _ftg_g(name) or _ftg_g("_FTG" + name)
        if value is not None:
            attrs[name] = value
    return attrs
