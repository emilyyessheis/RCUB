# TETKO-UserBot compat (tetko-compat 0.9.1, kernel 0.0.10.0):
# canonical TETKO modules are class-style files --
#   from core.tetko import Module, command, watcher, callback, loop
#   class Hello(Module):
#       name = "Hello"; __compat__ = "0.9.1"; version = "1.0.0"
#       author = "@username"; description = {"ru": "...", "en": "..."}
#       config = {"greeting": "hi"}
#       @command(name="hello", aliases=["hi"], description="Say hi")
#       async def hello_cmd(self, event, args): ...
# This file is exec'd in the sidecar namespace (see _load_compat)
# and registers the fake `core.tetko` package tree on top of the
# MCUB `core` package (registered by compats/mcub, loaded before
# this one). Only the module API is compat surface: TETKO's own
# design (shell prompt wrap, terminal UI, ping banner) is NOT
# copied -- shell.wrap/ui render in RCUB's plain style, man/cfg
# keep the RCUB design, framework line says TETKO.
#
# Routing: @command -> normal RCUB command registry (prefix,
# aliases, man docs, only_for="owner" -> owner_only, rate_limit
# enforced in the wrapper), @watcher -> watcher channel,
# @callback -> patternless callback handlers (raw-data buttons;
# make_button token handlers keep priority, like TETKO's
# dispatcher), @loop -> InfiniteLoop. cfg is backed by the RCUB
# module-config store, so .cfg edits reach the module and cfg.set
# shows up in .cfg. db_* rides the sidecar Database under a
# "tetko:" namespace. kernel.inline.make_button/form/edit map to
# the RCUB inline form machinery; switch_current/switch dict
# buttons pass through the button normalizer.

_TETKO_COMPAT_VERSION = "0.9.1"
_TETKO_KERNEL_VERSION = "0.0.10.0"
_TETKO_RATE_LIMITS = {}


def _tetko_prefix():
    return globals().get("_PREFIX") or "."


def _tetko_lang():
    try:
        lang = _KERNEL.config.get("language")
    except Exception:
        lang = None
    return str(lang or globals().get("_LANG") or "ru").lower()


def _tetko_owner_id():
    owner = getattr(_STATE, "owner_id", None)
    if owner:
        return int(owner)
    try:
        value = _KERNEL.config.get("admin_id") \
            or _KERNEL.config.get("owner_id")
        return int(value) if value else None
    except Exception:
        return None


def _tetko_doc_text(doc):
    if isinstance(doc, dict):
        return {str(k): str(v) for k, v in doc.items()}
    return str(doc or "")


def _tetko_args(event):
    raw = getattr(event, "args", "") or ""
    if isinstance(raw, (list, tuple)):
        return [str(a) for a in raw]
    return str(raw).split() if str(raw).strip() else []


def _tetko_rate_ok(cmd_name, sender_id, spec):
    if not spec:
        return True
    if spec.get("ignore_owner", True) \
            and sender_id and sender_id == _tetko_owner_id():
        return True
    now = time.time()
    key = (cmd_name, int(sender_id or 0))
    stamps = _TETKO_RATE_LIMITS.setdefault(key, [])
    cutoff = now - float(spec.get("seconds", 60.0))
    stamps[:] = [ts for ts in stamps if ts > cutoff]
    if len(stamps) >= int(spec.get("count", 3)):
        return False
    stamps.append(now)
    return True


def _tetko_wrap_command(func, meta):
    """(self, event[, args]) -> sidecar handler (self, event)."""
    params = [p for p in inspect.signature(func).parameters.values()
              if p.kind in (p.POSITIONAL_ONLY, p.POSITIONAL_OR_KEYWORD)]
    wants_args = len(params) >= 3 or any(
        p.kind == p.VAR_POSITIONAL for p in params)

    async def wrapper(self, event):
        # @rate_limit may sit above @command (patched onto this
        # wrapper) or below it (on the original function).
        spec = getattr(wrapper, "__tetko_rate_limit__", None) \
            or getattr(func, "__tetko_rate_limit__", None)
        if spec and not _tetko_rate_ok(
                meta["name"], getattr(event, "sender_id", 0), spec):
            try:
                await event.edit("◌ Слишком часто. Подожди немного.")
            except Exception:
                pass
            return None
        if wants_args:
            return await _maybe_await(func(self, event,
                                           _tetko_args(event)))
        return await _maybe_await(func(self, event))

    wrapper.__name__ = func.__name__
    wrapper.__doc__ = func.__doc__
    wrapper.__tetko_command__ = meta
    if getattr(func, "__tetko_rate_limit__", None):
        wrapper.__tetko_rate_limit__ = func.__tetko_rate_limit__
    doc = _tetko_doc_text(meta.get("doc"))
    cmd_meta = {"alias": list(meta.get("aliases") or [])}
    if isinstance(doc, dict):
        cmd_meta["doc"] = doc.get("en") or doc.get("ru") or ""
        cmd_meta["doc_ru"] = doc.get("ru") or cmd_meta["doc"]
        cmd_meta["doc_en"] = doc.get("en") or cmd_meta["doc"]
    elif doc:
        cmd_meta.update({"doc": doc, "doc_ru": doc, "doc_en": doc})
    wrapper._mcub_commands = [(meta["name"], cmd_meta)]
    if meta.get("only_for") == "owner":
        wrapper._mcub_owner = [{"only_admin": False}]
    return wrapper


def tetko_command(name=None, *, aliases=None, doc="", description=None,
                  only_for=None, **kwargs):
    def decorator(func):
        cmd_name = name or func.__name__.replace("cmd_", "")
        meta = {
            "name": str(cmd_name).lower(),
            "aliases": [str(a).lower() for a in (aliases or [])],
            "doc": description if description is not None else doc,
            "only_for": only_for,
            "rate_limit": getattr(func, "__tetko_rate_limit__", None),
            "kwargs": kwargs,
        }
        return _tetko_wrap_command(func, meta)
    if callable(name):
        func, name = name, None
        return decorator(func)
    return decorator


def tetko_rate_limit(count=3, seconds=60.0, ignore_owner=True):
    def decorator(func):
        func.__tetko_rate_limit__ = {
            "count": int(count),
            "seconds": float(seconds),
            "ignore_owner": bool(ignore_owner),
        }
        # @command on top reads it from func; @rate_limit on top of
        # @command must patch the already-built wrapper instead.
        meta = getattr(func, "__tetko_command__", None)
        if meta is not None:
            meta["rate_limit"] = func.__tetko_rate_limit__
        return func
    if callable(count):
        func, count = count, 3
        return decorator(func)
    return decorator


def tetko_watcher(*args, **kwargs):
    if args and isinstance(args[0], dict):
        kwargs = {**args[0], **kwargs}
        args = args[1:]
    def decorator(func):
        async def wrapper(self, event):
            return await _maybe_await(func(self, event))
        wrapper.__name__ = func.__name__
        wrapper.__doc__ = func.__doc__
        wrapper.__tetko_watcher__ = {"kwargs": kwargs}
        wrapper._mcub_watchers = [{
            "bot_client": bool(kwargs.pop("bot_client", False)),
            "tags": dict(kwargs)}]
        return wrapper
    if args and callable(args[0]):
        return decorator(args[0])
    return decorator


def tetko_callback(*args, **kwargs):
    if args and isinstance(args[0], str):
        kwargs.setdefault("pattern", args[0])
        args = args[1:]
    def decorator(func):
        async def wrapper(self, event):
            return await _maybe_await(func(self, event))
        wrapper.__name__ = func.__name__
        wrapper.__doc__ = func.__doc__
        wrapper.__tetko_callback__ = {"kwargs": kwargs}
        wrapper.is_callback_handler = True
        pattern = kwargs.get("pattern") or kwargs.get("data") \
            or kwargs.get("prefix")
        if pattern:
            wrapper.pattern = pattern
            wrapper.callback_pattern = pattern
        return wrapper
    if args and callable(args[0]):
        return decorator(args[0])
    return decorator


def tetko_loop(*args, **kwargs):
    if args and isinstance(args[0], (int, float)):
        kwargs.setdefault("interval", args[0])
        args = args[1:]
    def decorator(func):
        async def wrapper(self):
            return await _maybe_await(func(self))
        wrapper.__name__ = func.__name__
        wrapper.__doc__ = func.__doc__
        interval = kwargs.get("interval", 60)
        wrapper.__tetko_loop__ = {"interval": interval,
                                  "kwargs": kwargs}
        wrapper._mcub_loops = [{
            "interval": interval,
            "autostart": bool(kwargs.get("autostart", True)),
            "wait_before": bool(kwargs.get("wait_before", False)),
        }]
        return wrapper
    if args and callable(args[0]):
        return decorator(args[0])
    return decorator


class TetkoModuleConfig:
    """core.tetko.config.ModuleConfig over the RCUB config store:
    defaults from the class `config` dict, values persisted in
    module_configs (what .cfg edits), fresh read on every get."""

    def __init__(self, module_name, defaults=None, base_dir=None):
        self.module_name = module_name
        self.defaults = dict(defaults or {})
        self.base_dir = base_dir
        self.path = None
        stored = _DB.get_config(module_name) or {}
        merged = dict(self.defaults)
        merged.update(stored)
        if merged != stored:
            _DB.set_config(module_name, merged)

    def _data(self):
        stored = dict(_DB.get_config(self.module_name) or {})
        deleted = stored.pop("__tetko_deleted__", []) or []
        merged = dict(self.defaults)
        merged.update(stored)
        for key in deleted:
            merged.pop(key, None)
        return merged

    def _store(self, data, deleted=None):
        stored = dict(data)
        if deleted:
            stored["__tetko_deleted__"] = list(deleted)
        _DB.set_config(self.module_name, stored)

    def get(self, key, default=None):
        data = self._data()
        if key in data:
            return data[key]
        return default

    def set(self, key, value):
        data = self._data()
        data[key] = value
        stored = dict(_DB.get_config(self.module_name) or {})
        deleted = [k for k in (stored.get("__tetko_deleted__") or [])
                   if k != key]
        self._store(data, deleted)

    def delete(self, key):
        data = self._data()
        stored = dict(_DB.get_config(self.module_name) or {})
        deleted = list(stored.get("__tetko_deleted__") or [])
        if key in data:
            del data[key]
        if key not in deleted:
            deleted.append(key)
        self._store(data, deleted)

    def all(self):
        return self._data()

    def __getitem__(self, key):
        return self._data()[key]

    def __setitem__(self, key, value):
        self.set(key, value)

    def __contains__(self, key):
        return key in self._data()

    def __delitem__(self, key):
        self.delete(key)

    def __iter__(self):
        return iter(self._data())

    def __len__(self):
        return len(self._data())

    def keys(self):
        return list(self._data())

    def values(self):
        return list(self._data().values())

    def items(self):
        return list(self._data().items())

    def update(self, *a, **k):
        for key, value in dict(*a, **k).items():
            self.set(key, value)

    def pop(self, key, default=None):
        data = self._data()
        if key in data:
            value = data[key]
            self.delete(key)
            return value
        return default

    def __repr__(self):
        return "<ModuleConfig %s keys=%s>" % (
            self.module_name, list(self._data().keys()))


def _tetko_db_ns(namespace):
    return "tetko:" + str(namespace)


def tetko_db_get(namespace, key, default=None):
    return _DB.get(_tetko_db_ns(namespace), key, default)


def tetko_db_set(namespace, key, value):
    _DB.set(_tetko_db_ns(namespace), key, value)


def tetko_db_del(namespace, key):
    bucket = _DB.get(_tetko_db_ns(namespace)) or {}
    existed = key in bucket
    _DB.delete(_tetko_db_ns(namespace), key)
    return existed


def tetko_db_list(namespace):
    data = _DB.get(_tetko_db_ns(namespace))
    return dict(data) if isinstance(data, dict) else {}


def tetko_db_clear(namespace):
    _DB.delete(_tetko_db_ns(namespace))


class TetkoStorage:
    """core.tetko.db.Storage facade (namespace -> {key: value})."""

    def __init__(self, base_dir=None):
        self.base_dir = base_dir

    def get(self, namespace, key, default=None):
        return tetko_db_get(namespace, key, default)

    def set(self, namespace, key, value):
        tetko_db_set(namespace, key, value)

    def delete(self, namespace, key):
        return tetko_db_del(namespace, key)

    def list(self, namespace):
        return tetko_db_list(namespace)

    def clear(self, namespace):
        tetko_db_clear(namespace)


class TetkoContext:
    """core.tetko.context.Context: admin_id/prefix/language live."""

    def __init__(self, admin_id=None, prefix=None, language=None,
                 config=None):
        self._admin_id = admin_id
        self._prefix = prefix
        self._language = language
        self._config = config
        self.user_premium = False
        self.user_username = None
        self._error_handler = None

    @property
    def admin_id(self):
        return self._admin_id if self._admin_id is not None \
            else _tetko_owner_id()

    @admin_id.setter
    def admin_id(self, value):
        self._admin_id = value

    @property
    def prefix(self):
        return self._prefix or _tetko_prefix()

    @prefix.setter
    def prefix(self, value):
        self._prefix = value

    @property
    def language(self):
        return self._language or _tetko_lang()

    @language.setter
    def language(self, value):
        self._language = value

    @property
    def config(self):
        if self._config is not None:
            return self._config
        try:
            return dict(_KERNEL.config)
        except Exception:
            return {}

    @config.setter
    def config(self, value):
        self._config = value

    def is_owner(self, user_id):
        if user_id is None or self.admin_id is None:
            return False
        return int(user_id) == int(self.admin_id)

    def set_error_handler(self, handler):
        self._error_handler = handler

    async def handle_error(self, event=None, exc=None, message=""):
        _log("[tetko] handle_error %s %r" % (message, exc))
        if self._error_handler is not None:
            try:
                await _maybe_await(self._error_handler(event, exc))
                return
            except Exception as e:
                _log("[tetko] error_handler failed: %r" % (e,))
        if event is not None and exc is not None:
            try:
                await event.edit("✕ Ошибка: `%s`" % (exc,))
            except Exception:
                pass

    def get(self, key, default=None):
        return self.config.get(key, default)

    def __repr__(self):
        return "<Context admin_id=%s prefix=%r language=%r>" % (
            self.admin_id, self.prefix, self.language)


class TetkoRegistry:
    """core.tetko.registry.Registry view over live RCUB state."""

    def __init__(self, kernel=None):
        self.kernel = kernel

    @property
    def _modules(self):
        return {i.name: i for i in _STATE.instances
                if not getattr(i, "_rcub_compat", False)}

    @property
    def _commands(self):
        return {name: TetkoCommand(
                    name, entry.get("handler"),
                    _ALLMODULES.lookup(entry.get("module")),
                    aliases=[a for a, target in _STATE.aliases.items()
                             if target == name],
                    doc=(entry.get("meta") or {}).get("doc", ""))
                for name, entry in _STATE.commands.items()}

    @property
    def _aliases(self):
        return dict(_STATE.aliases)

    def register_module(self, module):
        if module.name in self._modules:
            raise TetkoModuleRegistrationError(
                "Модуль %r уже зарегистрирован" % (module.name,))
        _STATE.instances.append(module)

    def unregister_module(self, name):
        for instance in list(_STATE.instances):
            if instance.name == name:
                _STATE.instances.remove(instance)
                return instance
        return None

    def get_module(self, name):
        return self._modules.get(name)

    def list_modules(self):
        return {name: str(getattr(m, "version", "") or "")
                for name, m in self._modules.items()}

    def register_command(self, cmd):
        if cmd.name.lower() in _STATE.commands:
            raise TetkoCommandRegistrationError(
                "Команда .%s уже зарегистрирована" % cmd.name.lower())
        _register_command(
            cmd.name, cmd.func,
            getattr(cmd.module, "name", "tetko"),
            {"alias": list(cmd.aliases),
             "doc": _tetko_doc_text(cmd.doc)
             if not isinstance(cmd.doc, dict) else
             (cmd.doc.get("en") or cmd.doc.get("ru") or "")})

    def find_command(self, name):
        key = str(name).lower()
        target = _STATE.aliases.get(key, key)
        entry = _STATE.commands.get(target)
        if entry is None:
            return None
        return TetkoCommand(
            target, entry.get("handler"),
            _ALLMODULES.lookup(entry.get("module")),
            aliases=[a for a, t in _STATE.aliases.items()
                     if t == target],
            doc=(entry.get("meta") or {}).get("doc", ""))

    def list_commands(self):
        return {name: entry.get("module")
                for name, entry in _STATE.commands.items()}

    def register_watcher(self, module, func):
        _register_watcher(func, {}, getattr(module, "name", "tetko"),
                          getattr(func, "__name__", "watcher"))

    def register_callback(self, module, func):
        _STATE.callback_handlers.append({
            "handler": func, "module": getattr(module, "name", "tetko"),
            "pattern": None,
            "name": getattr(func, "__name__", "callback"),
            "security": 0})

    def register_loop(self, module, func, interval):
        loop = InfiniteLoop(lambda inst, _f=func: _f(), interval, True,
                            False)
        loop.module_instance = module
        loop.start()

    def list_watchers(self):
        return [( _ALLMODULES.lookup(w.get("module")), w.get("handler"))
                for w in _STATE.watchers]

    def list_callbacks(self):
        return [(_ALLMODULES.lookup(c.get("module")), c.get("handler"))
                for c in _STATE.callback_handlers]

    def list_loops(self):
        return [(i, loop.func, loop.interval)
                for i in _STATE.instances
                for loop in getattr(i, "_loops", []) or []]

    def clear(self):
        pass

    @property
    def modules_count(self):
        return len(self._modules)

    @property
    def commands_count(self):
        return len(_STATE.commands)

    def __repr__(self):
        return "<Registry modules=%d commands=%d>" % (
            self.modules_count, self.commands_count)


class TetkoCommand:
    """core.tetko.registry.Command."""

    def __init__(self, name, func, module, aliases=None, doc="",
                 only_for=None, rate_limit=None, **kwargs):
        self.name = name
        self.func = func
        self.module = module
        self.aliases = list(aliases or [])
        self.doc = doc
        self.only_for = only_for
        self.rate_limit = rate_limit
        self.kwargs = kwargs

    async def call(self, client, event, args):
        params = [p for p in inspect.signature(self.func).parameters
                  .values()
                  if p.kind in (p.POSITIONAL_ONLY,
                                p.POSITIONAL_OR_KEYWORD)]
        if len(params) == 0:
            return await _maybe_await(self.func())
        if len(params) == 1:
            return await _maybe_await(self.func(event))
        return await _maybe_await(self.func(event, args))

    def __repr__(self):
        return "<Command .%s (%s)>" % (
            self.name, getattr(self.module, "name", "?"))


class TetkoInline:
    """core.tetko.inline.Inline over the RCUB inline machinery.
    make_button returns a normalizer dict (callback callable), so
    token handlers keep priority over @callback like in TETKO."""

    def __init__(self, kernel=None):
        self.kernel = kernel
        self._handlers = {}

    def register_handler(self, func, args=None, ttl=600):
        token = "tetko:" + uuid.uuid4().hex[:24]
        self._handlers[token] = {
            "func": func, "args": list(args or []), "ttl": ttl,
            "created": time.time()}
        return token

    def get_handler(self, token):
        handler = self._handlers.get(token)
        if not handler:
            return None
        if time.time() - handler["created"] > handler["ttl"]:
            del self._handlers[token]
            return None
        return handler

    def is_owner(self, user_id):
        return user_id is not None and int(user_id) == \
            (_tetko_owner_id() or -1)

    def cleanup(self):
        now = time.time()
        expired = [t for t, h in self._handlers.items()
                   if now - h["created"] > h["ttl"]]
        for token in expired:
            del self._handlers[token]
        return len(expired)

    def make_button(self, label, func, args=None, ttl=600,
                    style="primary"):
        token = self.register_handler(func, args=args, ttl=ttl)

        _func, _args = func, list(args or [])

        async def _call(event):
            return await _maybe_await(_func(event, *_args))

        return {"label": label, "text": label, "token": token,
                "callback": _call, "style": style, "ttl": ttl}

    async def form(self, chat_id, text, buttons, reply_to=None,
                   parse_mode="html"):
        return await _INLINE.form(
            chat_id, text, buttons=buttons, reply_to=reply_to,
            parse_mode=parse_mode)

    async def edit(self, event, text, buttons=None):
        if buttons is None:
            try:
                return await event.edit(text, parse_mode="html")
            except Exception:
                return None
        try:
            return await event.edit(text, buttons=buttons,
                                    parse_mode="html")
        except Exception as e:
            if "not modified" in str(e).lower():
                return None
            try:
                return await event.edit(text, parse_mode="html")
            except Exception:
                return None

    async def answer(self, event, text="", alert=False):
        try:
            await event.answer(text, alert=alert)
        except Exception:
            pass


class TetkoInlineManager:
    """core.tetko.inline_manager.InlineManager (db namespace
    inline_perm, same keys/semantics as TETKO)."""

    NS = "inline_perm"

    def __init__(self, kernel=None, *args, **kwargs):
        self.kernel = kernel

    async def _get(self, key, default):
        data = tetko_db_get(self.NS, key)
        if data is None:
            return default
        if isinstance(data, str):
            try:
                return json.loads(data)
            except Exception:
                return default
        return data

    async def _set(self, key, value):
        tetko_db_set(self.NS, key, json.dumps(value))

    async def allow_user(self, user_id, command=None):
        if command:
            cmds = await self._get("allowed_cmds", {})
            cmds.setdefault(command, [])
            if user_id not in cmds[command]:
                cmds[command].append(user_id)
            await self._set("allowed_cmds", cmds)
            denied = await self._get("denied_cmds", {})
            if command in denied and user_id in denied[command]:
                denied[command].remove(user_id)
                await self._set("denied_cmds", denied)
        else:
            users = await self._get("allowed_users", [])
            if user_id not in users:
                users.append(user_id)
            await self._set("allowed_users", users)
            denied = await self._get("denied_users", [])
            if user_id in denied:
                denied.remove(user_id)
                await self._set("denied_users", denied)

    async def deny_user(self, user_id, command=None):
        if command:
            cmds = await self._get("denied_cmds", {})
            cmds.setdefault(command, [])
            if user_id not in cmds[command]:
                cmds[command].append(user_id)
            await self._set("denied_cmds", cmds)
            allowed = await self._get("allowed_cmds", {})
            if command in allowed and user_id in allowed[command]:
                allowed[command].remove(user_id)
                await self._set("allowed_cmds", allowed)
        else:
            users = await self._get("denied_users", [])
            if user_id not in users:
                users.append(user_id)
            await self._set("denied_users", users)
            allowed = await self._get("allowed_users", [])
            if user_id in allowed:
                allowed.remove(user_id)
                await self._set("allowed_users", allowed)

    async def is_allowed(self, user_id, command=None, context=None):
        if user_id is not None and int(user_id) == \
                (_tetko_owner_id() or -1):
            return True
        if command:
            denied = await self._get("denied_cmds", {})
            if user_id in denied.get(command, []):
                return False
            allowed = await self._get("allowed_cmds", {})
            if user_id in allowed.get(command, []):
                return True
        if user_id in await self._get("denied_users", []):
            return False
        if user_id in await self._get("allowed_users", []):
            return True
        return await self.get_everyone_mode() is not None

    async def get_allowed_users(self, command=None):
        if command:
            cmds = await self._get("allowed_cmds", {})
            return list(cmds.get(command, []))
        return list(await self._get("allowed_users", []))

    async def allow_everyone(self, mode="all"):
        await self._set("everyone_mode", mode)

    async def deny_everyone(self):
        await self._set("everyone_mode", None)

    async def get_everyone_mode(self):
        return await self._get("everyone_mode", None)


class TetkoError(Exception):
    pass


class TetkoModuleError(TetkoError):
    pass


class TetkoModuleLoadError(TetkoModuleError):
    pass


class TetkoModuleValidationError(TetkoModuleError):
    pass


class TetkoModuleRegistrationError(TetkoModuleError):
    pass


class TetkoModuleNotFoundError(TetkoModuleError):
    pass


class TetkoCommandError(TetkoError):
    pass


class TetkoCommandNotFoundError(TetkoCommandError):
    pass


class TetkoCommandRegistrationError(TetkoCommandError):
    pass


class TetkoConfigError(TetkoError):
    pass


def _tetko_parse_version(version_str):
    parts = []
    for part in str(version_str).split("."):
        try:
            parts.append(int(part.split("-")[0]))
        except ValueError:
            parts.append(0)
    return tuple(parts)


def _tetko_compare_versions(v1, v2):
    t1, t2 = _tetko_parse_version(v1), _tetko_parse_version(v2)
    return -1 if t1 < t2 else 1 if t1 > t2 else 0


def _tetko_check_compat(required, provided):
    return _tetko_compare_versions(required, provided) <= 0


class TetkoVersionManager:
    """core.version.VersionManager surface modules may touch via
    kernel.version_manager; update checks stay RCUB's (.update),
    never TETKO's repo."""

    def __init__(self, kernel=None):
        self.kernel = kernel
        self.logger = _ModuleLogger("tetko.version")
        self._latest_version_cache = None

    _parse_version = staticmethod(_tetko_parse_version)
    compare_versions = staticmethod(_tetko_compare_versions)

    async def detect_branch(self):
        return "main"

    async def get_commit_sha(self, short=True):
        return "unknown"

    async def get_github_commit_url(self):
        return "https://github.com/emilyyessheis/RCUB"

    def get_update_base_url(self):
        return "https://github.com/emilyyessheis/RCUB"

    async def get_latest_kernel_version(self):
        return _TETKO_KERNEL_VERSION

    async def check_module_compatibility(self, code):
        return True, ""


class TetkoDispatcher:
    """core.tetko.dispatcher.EventDispatcher view."""

    def __init__(self, registry=None, prefix=None, context=None):
        self.registry = registry or TetkoRegistry()
        self.context = context or TetkoContext()
        self._prefix = prefix

    @property
    def prefix(self):
        return self._prefix or _tetko_prefix()

    @prefix.setter
    def prefix(self, value):
        self._prefix = value

    async def handle_message(self, client, event):
        # Dispatch is owned by the RCUB kernel/sidecar; a silent
        # no-op would fake successful handling.
        raise NotImplementedError(
            "core.tetko.dispatcher: message dispatch is owned "
            "by RCUB, not callable from modules")

    async def handle_callback(self, client, event):
        raise NotImplementedError(
            "core.tetko.dispatcher: callback dispatch is owned "
            "by RCUB, not callable from modules")


class TetkoModuleLoader:
    """core.tetko.loader.ModuleLoader view (RCUB loader does the
    real work via .im/.um; load/unload by name map to instances)."""

    def __init__(self, registry=None, kernel=None):
        self.registry = registry or TetkoRegistry()
        self.kernel = kernel
        self.modules_dir = pathlib.Path("modules_loaded")
        self.custom_dir = self.modules_dir

    async def load_module_from_file(self, file_path):
        raise TetkoModuleLoadError(
            "TETKO modules install via .im in RCUB")

    async def unload_module(self, name):
        instance = self.registry.get_module(name)
        if instance is None:
            return False
        await _unload_instance(instance)
        return True

    async def load_all(self):
        return self.registry.modules_count


class TetkoKernel:
    """self.kernel for TETKO modules: config/context/registry/
    loader/dispatcher/inline/inline_manager/bot_client/
    version_manager/log_chat_id/client, live RCUB values."""

    def __init__(self, instance=None):
        self._instance = instance
        self.context = TetkoContext()
        self.registry = TetkoRegistry(self)
        self.loader = TetkoModuleLoader(self.registry, self)
        self.dispatcher = TetkoDispatcher(self.registry,
                                          context=self.context)
        self.inline = TetkoInline(self)
        self.inline_manager = TetkoInlineManager(self)
        self.version_manager = TetkoVersionManager(self)
        self.VERSION = _TETKO_KERNEL_VERSION
        self.UPDATE_REPO = "https://github.com/emilyyessheis/RCUB"
        self.logger = _ModuleLogger("tetko.kernel")
        self.start_time = time.time()
        self._rate_limits = {}

    @property
    def config(self):
        return _KERNEL.config

    @property
    def client(self):
        if self._instance is not None:
            return self._instance.client
        return _CLIENT

    @property
    def prefix(self):
        return _tetko_prefix()

    @property
    def bot_client(self):
        return _KERNEL.bot_client

    @property
    def log_chat_id(self):
        try:
            return _KERNEL.config.get("log_chat_id") or None
        except Exception:
            return None

    @property
    def premium_user(self):
        return bool(getattr(self.context, "user_premium", False))

    user_premium = premium_user

    def get_prefix_for_sender(self, uid=None):
        return _tetko_prefix()

    def check_rate_limit(self, cmd_name, user_id, count, seconds):
        return _tetko_rate_ok(cmd_name, user_id, {
            "count": count, "seconds": seconds,
            "ignore_owner": False})

    async def log_to_chat(self, text):
        if not self.log_chat_id:
            return
        await self.client.send_message(self.log_chat_id, text,
                                       parse_mode="html")

    def start(self, *args, **kwargs):
        raise RuntimeError(
            "core.tetko.kernel.start: lifecycle is owned by "
            "the RCUB kernel")

    def stop(self, *args, **kwargs):
        raise RuntimeError(
            "core.tetko.kernel.stop: lifecycle is owned by "
            "the RCUB kernel")

    def setup_mcub_inline(self, *args, **kwargs):
        raise NotImplementedError(
            "core.tetko.kernel.setup_mcub_inline is not "
            "available in RCUB compat")

    def __getattr__(self, name):
        # Anything else TETKO kernel-shaped falls through to the
        # RCUB kernel (modules, aliases, cache, save_config...).
        return getattr(_KERNEL, name)


class TetkoModule(_BaseModule):
    """core.tetko.module.Module on the RCUB module base, so the
    loader/man/cfg/lifecycle machinery treats it as a user module
    with framework="tetko"."""

    name = "Unnamed"
    version = "0.0.0"
    author = "unknown"
    description = {}
    config = {}

    def __init__(self, kernel=None):
        _BaseModule.__init__(self)
        defaults = _class_attr(type(self), "config")
        self._tetko_cfg = TetkoModuleConfig(
            self.name, defaults if isinstance(defaults, dict) else {})
        object.__setattr__(self, "kernel", TetkoKernel(self))
        self._loaded = False

    def __getattribute__(self, name):
        if name == "config":
            # Live config view: mutations persist, .cfg edits show.
            return object.__getattribute__(self, "cfg")
        if name == "strings":
            return self._tetko_strings()
        return object.__getattribute__(self, name)

    def __setattr__(self, name, value):
        if name == "config":
            if isinstance(value, dict):
                cfg = object.__getattribute__(self, "cfg")
                cfg.defaults = dict(value)
                cfg.update(value)
            else:
                object.__setattr__(self, "_config", value)
            return
        if name == "strings":
            object.__setattr__(self, "_" + name, value)
            return
        object.__setattr__(self, name, value)

    @property
    def cfg(self):
        cfg = self.__dict__.get("_tetko_cfg")
        if cfg is None:
            defaults = _class_attr(type(self), "config")
            cfg = TetkoModuleConfig(
                self.name,
                defaults if isinstance(defaults, dict) else {})
            object.__setattr__(self, "_tetko_cfg", cfg)
        return cfg

    def _get_lang(self):
        return _tetko_lang()

    def _tetko_strings(self):
        merged = {}
        try:
            section = get_module_strings(self.name.lower(),
                                         self._get_lang())
            if isinstance(section, dict):
                merged.update(section)
        except Exception:
            pass
        own = _class_attr(type(self), "strings")
        if isinstance(own, dict):
            merged.update(own)
        return merged

    def _t(self, _key, **kwargs):
        value = self._tetko_strings().get(_key, _key)
        if kwargs and isinstance(value, str):
            try:
                return value.format(**kwargs)
            except (KeyError, IndexError, ValueError):
                return value
        return value

    def get_description(self, lang="ru"):
        description = _class_attr(type(self), "description")
        if isinstance(description, dict):
            return (description.get(lang) or description.get("en")
                    or description.get("ru") or "")
        return str(description or "")

    def __repr__(self):
        return "<Module %s v%s by %s>" % (
            self.name, self.version, self.author)


# shell/ui: API-compatible, RCUB design (no TETKO terminal look).
class _TetkoShell:
    FALLBACK_USER = "user"
    FALLBACK_HOST = "rcub"
    _KERNEL = None

    @staticmethod
    def set_kernel(kernel):
        _TetkoShell._KERNEL = kernel

    @staticmethod
    def get_prompt():
        return "rcub:~$"

    @staticmethod
    def esc(text):
        if text is None:
            return "-"
        return str(text).replace("&", "&amp;") \
            .replace("<", "&lt;").replace(">", "&gt;")

    @staticmethod
    def wrap(lines, cmd=None, running=False, trailing=True,
             lang="shell"):
        out = []
        if cmd is not None:
            out.append(str(cmd))
            out.append("")
        for line in lines:
            text = str(line)
            out.append(text[2:] if text.startswith("$ ") else text)
        if running:
            out.append("  running...")
        body = _TetkoShell.esc("\n".join(out))
        return '<pre><code class="language-%s">%s</code></pre>' % (
            lang, body)

    @staticmethod
    def set_username(username=None):
        return None


class _TetkoPromptProxy:
    def __str__(self):
        return _TetkoShell.get_prompt()

    def __format__(self, spec):
        return format(_TetkoShell.get_prompt(), spec)

    def __add__(self, other):
        return _TetkoShell.get_prompt() + str(other)

    def __radd__(self, other):
        return str(other) + _TetkoShell.get_prompt()

    def __repr__(self):
        return _TetkoShell.get_prompt()


_TetkoShell.PROMPT = _TetkoPromptProxy()


class _TetkoUi:
    RESET = BOLD = DIM = GREEN = CYAN = YELLOW = RED = GRAY = ""

    @staticmethod
    def header(version):
        _log("RCUB %s" % (version,))

    @staticmethod
    def collect(msg):
        _log(str(msg))

    @staticmethod
    def item(msg, status="ok"):
        _log("  " + str(msg))

    @staticmethod
    def sub(msg):
        _log("    " + str(msg))

    @staticmethod
    def done(msg):
        _log(str(msg))

    @staticmethod
    def warn(msg):
        _log(str(msg))

    @staticmethod
    def err(msg):
        _log(str(msg))



def _tetko_is_mcub_module(code):
    """loader.is_mcub_module (mcub_compat/detector.py): tetko
    markers win, then mcub imports, then ModuleBase subclass."""
    if not code:
        return False
    text = str(code)
    if "core.tetko" in text:
        return False
    if ("core.lib.loader" in text or "mcub_utils" in text
            or "core_inline" in text):
        return True
    return "ModuleBase" in text


async def _tetko_load_mcub_module(*args, **kwargs):
    raise NotImplementedError(
        "core.tetko.loader.load_mcub_module: install modules "
        "via .im in RCUB")


def _tetko_bump_version(version=None):
    """core.version.bump_version: build+1, carry at 20."""
    if version is None:
        version = _TETKO_KERNEL_VERSION
    parts = [int(x) for x in str(version).split(".")]
    while len(parts) < 4:
        parts.append(0)
    parts[3] += 1
    for index in range(3, 0, -1):
        if parts[index] >= 20:
            parts[index] = 0
            parts[index - 1] += 1
    return ".".join(str(part) for part in parts)


def register_tetko_compat(shared):
    shell_mod = _make_module(
        "core.tetko.shell", FALLBACK_USER="user",
        FALLBACK_HOST="rcub", _KERNEL=None,
        set_kernel=_TetkoShell.set_kernel,
        get_prompt=_TetkoShell.get_prompt, esc=_TetkoShell.esc,
        wrap=_TetkoShell.wrap, PROMPT=_TetkoShell.PROMPT,
        set_username=_TetkoShell.set_username)
    ui_mod = _make_module(
        "core.tetko.ui", RESET="", BOLD="", DIM="", GREEN="",
        CYAN="", YELLOW="", RED="", GRAY="",
        header=_TetkoUi.header, collect=_TetkoUi.collect,
        item=_TetkoUi.item, sub=_TetkoUi.sub, done=_TetkoUi.done,
        warn=_TetkoUi.warn, err=_TetkoUi.err)
    exceptions = {
        "TetkoError": TetkoError,
        "ModuleError": TetkoModuleError,
        "ModuleLoadError": TetkoModuleLoadError,
        "ModuleValidationError": TetkoModuleValidationError,
        "ModuleRegistrationError": TetkoModuleRegistrationError,
        "ModuleNotFoundError": TetkoModuleNotFoundError,
        "CommandError": TetkoCommandError,
        "CommandNotFoundError": TetkoCommandNotFoundError,
        "CommandRegistrationError": TetkoCommandRegistrationError,
        "ConfigError": TetkoConfigError,
    }
    package = _make_module(
        "core.tetko", package=True,
        __compat__=_TETKO_COMPAT_VERSION,
        __compat_style__="tetko-compat",
        Module=TetkoModule, command=tetko_command,
        watcher=tetko_watcher, callback=tetko_callback,
        loop=tetko_loop, rate_limit=tetko_rate_limit,
        ModuleConfig=TetkoModuleConfig, Registry=TetkoRegistry,
        Command=TetkoCommand, ModuleLoader=TetkoModuleLoader,
        EventDispatcher=TetkoDispatcher, Kernel=TetkoKernel,
        Context=TetkoContext, Inline=TetkoInline,
        InlineManager=TetkoInlineManager,
        db_get=tetko_db_get, db_set=tetko_db_set,
        db_del=tetko_db_del, db_list=tetko_db_list,
        db_clear=tetko_db_clear, shell=shell_mod, ui=ui_mod,
        **exceptions)
    _make_module("core.tetko.module", Module=TetkoModule,
                 ModuleConfig=TetkoModuleConfig)
    _make_module(
        "core.tetko.decorators", command=tetko_command,
        watcher=tetko_watcher, callback=tetko_callback,
        loop=tetko_loop, rate_limit=tetko_rate_limit)
    _make_module("core.tetko.config",
                 ModuleConfig=TetkoModuleConfig)
    _make_module(
        "core.tetko.db", Storage=TetkoStorage,
        DEFAULT_DB_DIR=pathlib.Path("data/tetko_db"),
        db_get=tetko_db_get, db_set=tetko_db_set,
        db_del=tetko_db_del, db_list=tetko_db_list,
        db_clear=tetko_db_clear)
    _make_module("core.tetko.context", Context=TetkoContext)
    _make_module(
        "core.tetko.registry", Registry=TetkoRegistry,
        Command=TetkoCommand,
        CommandRegistrationError=TetkoCommandRegistrationError,
        ModuleRegistrationError=TetkoModuleRegistrationError)
    _make_module(
        "core.tetko.loader", ModuleLoader=TetkoModuleLoader,
        Module=TetkoModule, Command=TetkoCommand,
        Registry=TetkoRegistry,
        ModuleLoadError=TetkoModuleLoadError,
        ModuleNotFoundError=TetkoModuleNotFoundError,
        ModuleValidationError=TetkoModuleValidationError,
        is_mcub_module=_tetko_is_mcub_module,
        load_mcub_module=_tetko_load_mcub_module)
    _make_module("core.tetko.dispatcher",
                 EventDispatcher=TetkoDispatcher,
                 Context=TetkoContext, Registry=TetkoRegistry)
    _make_module(
        "core.tetko.kernel", Kernel=TetkoKernel,
        Context=TetkoContext, Registry=TetkoRegistry,
        EventDispatcher=TetkoDispatcher,
        ModuleLoader=TetkoModuleLoader)
    _make_module(
        "core.tetko.inline", Inline=TetkoInline,
        KeyboardButtonCallback=globals().get(
            "_tl_type_class", lambda name: None)(
                "KeyboardButtonCallback"),
        KeyboardButtonSwitchInline=globals().get(
            "_tl_type_class", lambda name: None)(
                "KeyboardButtonSwitchInline"))
    _make_module("core.tetko.inline_manager",
                 InlineManager=TetkoInlineManager)
    _make_module("core.tetko.exceptions", **exceptions)
    _make_module(
        "core.tetko.version_utils",
        parse_version=_tetko_parse_version,
        compare_versions=_tetko_compare_versions,
        check_compat=_tetko_check_compat)
    _make_module("core.tetko.log_handler", honest=True)
    _make_module("core.tetko.bot", honest=True)
    # Upstream mcub_compat subpackage: honest-missing tree
    # (RCUB's own mcub compat is the implementation), except
    # detector.is_mcub_module which is real above.
    _make_module("core.tetko.mcub_compat", package=True,
                 honest=True)
    _make_module("core.tetko.mcub_compat.detector",
                 is_mcub_module=_tetko_is_mcub_module)
    for _name in ("callback_dispatch", "config_ui",
                  "fake_package", "inline_shim", "kernel_proxy",
                  "loader", "module_base", "module_config",
                  "register_shim"):
        _make_module("core.tetko.mcub_compat." + _name,
                     honest=True)
    # core.version: TETKO kernel version surface (MCUB registered
    # it honest with RCUB __version__; TETKO modules read the
    # tetko kernel version here).
    _make_module(
        "core.version", __version__=_TETKO_KERNEL_VERSION,
        VERSION=_TETKO_KERNEL_VERSION,
        VersionManager=TetkoVersionManager,
        bump_version=_tetko_bump_version)
    # Top-level alias some forks use.
    _make_module("tetko", package=True, Module=TetkoModule,
                 command=tetko_command, watcher=tetko_watcher,
                 callback=tetko_callback, loop=tetko_loop,
                 rate_limit=tetko_rate_limit,
                 __compat__=_TETKO_COMPAT_VERSION)
    shared["tetko"] = package
