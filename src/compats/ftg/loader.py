# FTG loader surface: Module/ModuleConfig/tds/get_commands/
# Modules (upstream) + command/watcher/ratelimit/unrestricted
# and friends (later FTG dialect). Decorators reuse the
# sidecar hikka_* marking functions when present so dispatch
# sees identical flags; standalone they set the same attrs.

import functools as _ftg_functools
import inspect as _ftg_inspect


def _ftg_translateable_docstring(cls):
    """Upstream @loader.tds: command/class docstrings become
    translatable strings (_cmd_doc_<name>, _cls_doc) applied
    in config_complete."""
    if not isinstance(cls.__dict__.get("strings"), dict):
        inherited = getattr(cls, "strings", None)
        cls.strings = dict(inherited) \
            if isinstance(inherited, dict) else {}
    commands = {}
    for method_name in dir(cls):
        if not method_name.endswith("cmd") \
                or len(method_name) <= 3:
            continue
        method = cls.__dict__.get(method_name)
        if method is None:
            for klass in cls.__mro__:
                if method_name in klass.__dict__:
                    method = klass.__dict__[method_name]
                    break
        if callable(method):
            commands[method_name[:-3]] = method
    for command, func in commands.items():
        cls.strings["_cmd_doc_" + command] = \
            _ftg_inspect.getdoc(func)
    cls.strings["_cls_doc"] = _ftg_inspect.getdoc(cls)
    original = cls.config_complete

    @_ftg_functools.wraps(original)
    def config_complete(self, *args, **kwargs):
        for command, func in commands.items():
            doc = None
            try:
                doc = self.strings["_cmd_doc_" + command]
            except Exception:
                doc = None
            if doc and not str(doc).startswith(
                    "Unknown strings:"):
                bound = getattr(self, command + "cmd", None)
                if bound is not None:
                    try:
                        bound.__func__.__doc__ = doc
                    except Exception:
                        pass
        try:
            cls_doc = self.strings["_cls_doc"]
        except Exception:
            cls_doc = None
        if cls_doc and not str(cls_doc).startswith(
                "Unknown strings:"):
            self.__doc__ = cls_doc
        return original(self, *args, **kwargs)

    config_complete._old_ = original
    cls.config_complete = config_complete
    cls.__ftg_module__ = True
    cls.__hikka_module__ = True
    return cls


_ftg_tds = _ftg_translateable_docstring


def _ftg_decorator(global_name, attr, flag, kind):
    """command/inline_handler/callback_handler/debug_method
    factory: bare, @deco, @deco("name"), @deco(ru_doc=...)."""
    original = _ftg_g(global_name)

    def factory(*args, **kwargs):
        def decorator(func):
            if callable(original):
                result = original(*args, **kwargs)(func) \
                    if args or kwargs else original(func)
                func = result if callable(result) else func
            else:
                setattr(func, attr, True)
                setattr(func, flag, True)
                if args and isinstance(args[0], str):
                    func.__explicit_name__ = args[0]
            setattr(func, "__%s_kwargs__" % kind, dict(kwargs))
            setattr(func, "__ftg_%s__" % kind, True)
            if "ru_doc" in kwargs:
                func.__doc_ru__ = kwargs["ru_doc"]
                func.doc_ru = kwargs["ru_doc"]
            if "en_doc" in kwargs:
                func.doc_en = kwargs["en_doc"]
                if not func.__doc__:
                    func.__doc__ = kwargs["en_doc"]
            for key in ("alias", "aliases"):
                if key in kwargs:
                    setattr(func, key, kwargs[key])
            return func

        if args and callable(args[0]) and not kwargs:
            return decorator(args[0])
        return decorator

    factory.__name__ = kind
    return factory


_ftg_command = _ftg_decorator(
    "hikka_command", "__hikka_command__", "is_command",
    "command")
_ftg_inline_handler = _ftg_decorator(
    "hikka_inline_handler", "__hikka_inline_handler__",
    "is_inline_handler", "inline_handler")
_ftg_callback_handler = _ftg_decorator(
    "hikka_callback_handler", "__hikka_callback_handler__",
    "is_callback_handler", "callback_handler")
_ftg_debug_method = _ftg_decorator(
    "hikka_debug_method", "__hikka_debug_method__",
    "is_debug_method", "debug_method")


def _ftg_watcher(*args, **kwargs):
    """@loader.watcher / @loader.watcher("only_pm", regex=..)"""
    original = _ftg_g("hikka_watcher")

    def decorator(func):
        if callable(original):
            result = original(*args, **kwargs)(func) \
                if args or kwargs else original(func)
            func = result if callable(result) else func
        else:
            func.__hikka_watcher__ = True
            func.is_watcher = True
            merged = dict(kwargs)
            for arg in args:
                if isinstance(arg, str):
                    merged.setdefault(arg, True)
            func.__watcher_kwargs__ = merged
            for key, value in merged.items():
                try:
                    setattr(func, key, value)
                except (AttributeError, TypeError):
                    pass
        func.__watcher_tags__ = tuple(
            arg for arg in args if isinstance(arg, str))
        func.__ftg_watcher__ = True
        return func

    if args and callable(args[0]) and not kwargs:
        return decorator(args[0])
    return decorator


def _ftg_tag(*tags, **kwarg_tags):
    original = _ftg_g("tag")
    if callable(original):
        return original(*tags, **kwarg_tags)

    def inner(func):
        for name in tags:
            setattr(func, name, True)
        for name, value in kwarg_tags.items():
            setattr(func, name, value)
        return func

    return inner


def _ftg_ratelimit(func=None, *args, **kwargs):
    """@loader.ratelimit / @loader.ratelimit(5): marks the
    command; dispatch enforces owner-only regardless."""
    original = _ftg_g("_ratelimit")
    if callable(original):
        return original(func, *args, **kwargs)

    def mark(target):
        target.ratelimit = True
        if args:
            target.ratelimit_seconds = args[0]
        if kwargs:
            target.ratelimit_kwargs = kwargs
        return target

    return mark(func) if callable(func) else mark


def _ftg_loop(interval=5, autostart=False, wait_before=False,
              stop_clause=None):
    original = _ftg_g("hikka_loop")
    if callable(original):
        return original(interval, autostart, wait_before,
                        stop_clause)

    def wrapped(func):
        return _FTGInfiniteLoop(
            func, interval, autostart, wait_before, stop_clause)

    return wrapped


class _FTGInfiniteLoopFallback:
    def __init__(self, func, interval=5, autostart=False,
                 wait_before=False, stop_clause=None):
        self.func = func
        self.interval = max(0.1, float(interval or 5))
        self.autostart = autostart
        self._wait_before = wait_before
        self._stop_clause = stop_clause
        self.module_instance = None
        self.status = False
        self._task = None

    @property
    def is_running(self):
        return bool(self._task and not self._task.done()
                    and self.status)

    def start(self, *args, **kwargs):
        if self._task is None or self._task.done():
            self._task = asyncio.ensure_future(
                self.actual_loop(*args, **kwargs))

    def stop(self, *args, **kwargs):
        self.status = False
        if self._task is not None:
            self._task.cancel()
            self._task = None

    restart = start

    async def actual_loop(self, *args, **kwargs):
        while self.module_instance is None:
            await asyncio.sleep(0.1)
        self.status = True
        while self.status:
            if self._wait_before:
                await asyncio.sleep(self.interval)
            try:
                await _ftg_maybe_await(
                    self.func(self.module_instance,
                              *args, **kwargs))
            except asyncio.CancelledError:
                break
            except Exception as exc:
                if type(exc).__name__ == "StopLoop":
                    break
                _ftg_log("ftg loop %s failed: %s" % (
                    getattr(self.func, "__name__", "?"), exc))
            if not self._wait_before:
                await asyncio.sleep(self.interval)
        self.status = False


_FTGInfiniteLoop = _ftg_g("InfiniteLoop") \
    or _FTGInfiniteLoopFallback


class _FTGPlaceholderFallback:
    """@loader.placeholder: method name becomes {name}."""

    def __call__(self, func=None, description=None):
        if func is None or isinstance(func, str):
            desc = func if isinstance(func, str) else description

            def decorator(fn):
                return self._register(fn, desc)

            return decorator
        return self._register(func, description)

    def _register(self, func, description=None):
        meta = list(getattr(func, "__custom_placeholders__", []))
        meta.append({"key": func.__name__,
                     "description": description})
        func.__custom_placeholders__ = meta
        func.is_placeholder = True
        registry = _ftg_g("_PLACEHOLDERS")
        if isinstance(registry, dict):
            async def callback(data=None, _func=func):
                state = _ftg_g("_STATE")
                for instance in list(
                        getattr(state, "instances", []) or []):
                    bound = getattr(
                        instance, _func.__name__, None)
                    if bound is not None and getattr(
                            bound, "__func__", None) is _func:
                        try:
                            return await _ftg_maybe_await(
                                bound(data))
                        except TypeError:
                            return await _ftg_maybe_await(bound())
                return ""

            callback.__name__ = func.__name__
            registry[func.__name__] = {
                "module_name": None, "callback": callback,
                "description": description}
        return func


_ftg_placeholder = _ftg_g("hikka_placeholder") \
    or _FTGPlaceholderFallback()
_FTGPlaceholder = type(_ftg_placeholder)


def _ftg_on(event_type):
    original = _ftg_g("hikka_on")
    if callable(original):
        return original(event_type)

    def decorator(func):
        func.__hikka_on_event__ = event_type
        return func

    return decorator


def _ftg_raw_handler(*updates):
    original = _ftg_g("hikka_raw_handler")
    if callable(original):
        return original(*updates)

    def decorator(func):
        func.is_raw_handler = True
        func.__raw_handler__ = True
        func.updates = updates
        return func

    return decorator


def _ftg_need_update(*update_types, **kwargs):
    original = _ftg_g("_need_update")
    if callable(original):
        return original(*update_types, **kwargs)
    import uuid

    def mark(func, types_):
        func.is_bot_update_handler = True
        func.bot_update_types = list(types_)
        func.id = uuid.uuid4().hex
        return func

    if len(update_types) == 1 and callable(update_types[0]):
        return mark(update_types[0], [])

    def inner(func):
        return mark(func, update_types)

    return inner


def _ftg_safe_proxy(name, target_getter):
    existing = _ftg_g(name)
    if isinstance(existing, type):
        return existing

    class _Proxy:
        def __init__(self, target=None, *args, **kwargs):
            object.__setattr__(
                self, "_ftg_target",
                target if target is not None
                else target_getter())

        def __getattr__(self, attr):
            if attr.startswith("_"):
                raise AttributeError(attr)
            target = object.__getattribute__(
                self, "_ftg_target")
            if target is None:
                raise AttributeError(attr)
            return getattr(target, attr)

        def __setattr__(self, attr, value):
            target = object.__getattribute__(
                self, "_ftg_target")
            if target is not None and \
                    not attr.startswith("_ftg_"):
                setattr(target, attr, value)
            else:
                object.__setattr__(self, attr, value)

    _Proxy.__name__ = name
    _Proxy.__qualname__ = name
    return _Proxy


_FTGSafeClientProxy = _ftg_safe_proxy(
    "SafeClientProxy", lambda: _ftg_g("_CLIENT"))
_FTGSafeDatabaseProxy = _ftg_safe_proxy(
    "SafeDatabaseProxy", lambda: _FTGDatabase())
_FTGSafeInlineProxy = _ftg_safe_proxy(
    "SafeInlineProxy", lambda: _FTGInlineManager())
_FTGSafeAllModulesProxy = _ftg_safe_proxy(
    "SafeAllModulesProxy", lambda: _ftg_allmodules)


async def _ftg_import_lib(url, name=None, suspend_on_error=False,
                          **kwargs):
    original = _ftg_g("_import_lib")
    if callable(original):
        return await _ftg_maybe_await(original(
            url, name, suspend_on_error=suspend_on_error,
            **kwargs))
    raise NotImplementedError(
        "loader.import_lib: library loading is kernel-owned "
        "in RCUB and unavailable standalone")


def _ftg_get_module_hash(module):
    original = _ftg_g("_hh_get_module_hash")
    if callable(original):
        return original(module)
    import hashlib
    source = ""
    path = getattr(module, "__file__", None)
    if path and os.path.isfile(path):
        with open(path, "rb") as handle:
            return hashlib.sha256(handle.read()).hexdigest()
    source = repr(module)
    return hashlib.sha256(source.encode()).hexdigest()


def _ftg_set_session_access_hashes(values):
    original = _ftg_g("_hh_set_session_access_hashes")
    if callable(original):
        return original(values)
    state = _ftg_g("_STATE")
    if state is not None:
        state.session_access_hashes = values
    return values


def _ftg_loader_attrs():
    attrs = {
        "MODULES_NAME": "modules",
        "Module": _FTGModule,
        "Library": _FTGLibrary,
        "ModuleConfig": _FTGModuleConfig,
        "LibraryConfig": _FTGModuleConfig,
        "ConfigValue": _FTGConfigValue,
        "ConfigCategory": _FTGConfigCategory,
        "translateable_docstring": _ftg_translateable_docstring,
        "translatable_docstring": _ftg_translateable_docstring,
        "tds": _ftg_tds,
        "get_commands": _ftg_get_commands,
        "get_watchers": _ftg_get_watchers,
        "get_inline_handlers": lambda mod: _ftg_get_handlers(
            mod, "is_inline_handler", "_inline_handler"),
        "get_callback_handlers": lambda mod: _ftg_get_handlers(
            mod, "is_callback_handler", "_callback_handler"),
        "Modules": _FTGModules,
        "allmodules": _ftg_allmodules,
        "command": _ftg_command,
        "watcher": _ftg_watcher,
        "inline_handler": _ftg_inline_handler,
        "callback_handler": _ftg_callback_handler,
        "debug_method": _ftg_debug_method,
        "loop": _ftg_loop,
        "tag": _ftg_tag,
        "on": _ftg_on,
        "raw_handler": _ftg_raw_handler,
        "need_update": _ftg_need_update,
        "placeholder": _ftg_placeholder,
        "Placeholder": _FTGPlaceholder,
        "ratelimit": _ftg_ratelimit,
        "owner": _ftg_owner,
        "sudo": _ftg_sudo,
        "support": _ftg_support,
        "group_owner": _ftg_group_owner,
        "group_admin": _ftg_group_admin,
        "group_member": _ftg_group_member,
        "pm": _ftg_pm,
        "unrestricted": _ftg_unrestricted,
        "inline_everyone": _ftg_inline_everyone,
        "validators": _ftg_validators,
        "InfiniteLoop": _FTGInfiniteLoop,
        "Database": _FTGDatabase,
        "InlineManager": _FTGInlineManager,
        "Strings": _FTGStrings,
        "SecurityGroup": _FTGSecurityGroup,
        "SecurityChecker": _FTGSecurityChecker,
        "SafeClientProxy": _FTGSafeClientProxy,
        "SafeDatabaseProxy": _FTGSafeDatabaseProxy,
        "SafeInlineProxy": _FTGSafeInlineProxy,
        "SafeAllModulesProxy": _FTGSafeAllModulesProxy,
        "LoadError": _FTGLoadError,
        "CoreOverwriteError": _FTGCoreOverwriteError,
        "CoreUnloadError": _FTGCoreUnloadError,
        "SelfUnload": _FTGSelfUnload,
        "SelfSuspend": _FTGSelfSuspend,
        "StopLoop": _FTGStopLoop,
        "InlineDownError": _FTGInlineDownError,
        "CacheRecordEntity": _FTGCacheRecordEntity,
        "CacheRecordPerms": _FTGCacheRecordPerms,
        "CacheRecordFullChannel": _FTGCacheRecordFullChannel,
        "CacheRecordFullUser": _FTGCacheRecordFullUser,
        "InlineMessage": _FTGInlineMessage,
        "InlineCall": _FTGInlineCall,
        "InlineResults": _FTGInlineResults,
        "ReplyMarkup": _FTGReplyMarkup,
        "HerokuReplyMarkup": _FTGReplyMarkup,
        "JSONSerializable": (str, int, float, bool, list, dict,
                             type(None)),
        "ListLike": (list, set, tuple),
        "Command": types.FunctionType,
        "import_lib": _ftg_import_lib,
        "get_module_hash": _ftg_get_module_hash,
        "set_session_access_hashes":
            _ftg_set_session_access_hashes,
        "register_module": _ftg_allmodules.register_module,
        "VALID_PIP_PACKAGES": re.compile(
            r"^\s*# ?requires:(?: ?)((?:\S+ )*(?:\S+))\s*$",
            re.MULTILINE),
        "VALID_APT_PACKAGES": re.compile(
            r"^\s*# ?(?:packages:|scope: apt)(?: ?)"
            r"((?:\S+ )*(?:\S+))\s*$", re.MULTILINE),
        "IMPORT_PIP_ALIASES": {
            "sklearn": "scikit-learn", "pil": "Pillow",
            "PIL": "Pillow", "cv2": "opencv-python",
            "bs4": "beautifulsoup4", "yaml": "PyYAML",
            "herokutl": "Heroku-TL-New",
            "markdown_it": "markdown-it-py"},
        "IMPORT_TO_PIP": {
            "PIL": "Pillow", "cv2": "opencv-python",
            "sklearn": "scikit-learn", "bs4": "beautifulsoup4",
            "yaml": "PyYAML", "dotenv": "python-dotenv"},
        "USER_INSTALL": "PIP_TARGET" not in os.environ
        and "VIRTUAL_ENV" not in os.environ,
        "BASE_DIR": _ftg_get_base_dir(),
        "LOADED_MODULES_DIR": os.path.abspath(
            _ftg_g("_MODULES_DIR") or "modules_loaded"),
        "MODULES_LANGPACKS_DIR": os.path.join(
            _ftg_get_base_dir(), "langpacks"),
        "logger": _ftg_logger("loader"),
    }
    attrs.update(_FTG_SECURITY_CONSTANTS)
    attrs["GROUP_ADMIN_ANY"] = _FTG_GROUP_ADMIN_ANY
    attrs["DEFAULT_PERMISSIONS"] = _FTG_DEFAULT_PERMISSIONS
    attrs["PUBLIC_PERMISSIONS"] = _FTG_PUBLIC_PERMISSIONS
    attrs["ALL"] = _FTG_ALL_PERMISSIONS
    attrs["BITMAP"] = dict(_FTG_BITMAP)
    translator = _ftg_g("_FTGTranslator")
    if translator is not None:
        attrs["Translator"] = translator
    try:
        import pathlib as _pathlib
        attrs["LOADED_MODULES_PATH"] = _pathlib.Path(
            attrs["LOADED_MODULES_DIR"])
        attrs["MODULES_LANGPACKS_PATH"] = _pathlib.Path(
            attrs["MODULES_LANGPACKS_DIR"])
    except Exception:
        pass
    return attrs
