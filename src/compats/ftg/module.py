# FTG Module + Modules registry.
#
# loader.Module subclasses the sidecar HikkaModule/_BaseModule
# when present, so FTG instances are recognized by the kernel
# loader/dispatch exactly like Hikka ones (isinstance checks,
# per-module db/client facades, config persistence, lifecycle
# config_complete -> client_ready(client, db) -- which is
# upstream FTG's own order). It is still its own class: FTG
# name/strings/commands semantics live here and registering
# FTG never replaces hikka.loader.Module. Standalone (no
# sidecar base) a minimal real base provides the same attrs.

_ftg_ModuleBase = _ftg_g("HikkaModule") or _ftg_g("_BaseModule") \
    or object


def _ftg_class_methods(mod):
    """{name: raw} callables from class dicts only. Scanning
    dir()+getattr would invoke the commands/watchers
    properties themselves (infinite recursion) and other
    descriptors with side effects."""
    result = {}
    for klass in type(mod).__mro__:
        for name, raw in klass.__dict__.items():
            if name not in result and callable(raw):
                result[name] = raw
    return result


def _ftg_bound(mod, name, raw):
    try:
        return getattr(mod, name)
    except Exception:
        return raw


def _ftg_get_commands(mod):
    """Upstream loader.get_commands: {name: bound} for every
    callable *cmd method, name without the cmd suffix."""
    return {name[:-3]: _ftg_bound(mod, name, raw)
            for name, raw in _ftg_class_methods(mod).items()
            if name.endswith("cmd") and len(name) > 3}


def _ftg_get_watchers(mod):
    return {name: _ftg_bound(mod, name, raw)
            for name, raw in _ftg_class_methods(mod).items()
            if name == "watcher"
            or getattr(raw, "is_watcher", False)}


def _ftg_get_handlers(mod, flag, ending):
    return {name: _ftg_bound(mod, name, raw)
            for name, raw in _ftg_class_methods(mod).items()
            if getattr(raw, flag, False)
            or name.endswith(ending)}


class _FTGModule(_ftg_ModuleBase):
    """There is no help for this module (upstream docstring)."""

    strings = {"name": "Unknown"}
    strings_ru = {}
    strings_en = {}
    _ftg_module = True

    def __init__(self, *args, **kwargs):
        if _ftg_ModuleBase is object:
            self._ftg_standalone_init()
        else:
            try:
                super().__init__(*args, **kwargs)
            except TypeError:
                super().__init__()
        # Upstream attrs modules touch unconditionally.
        if not hasattr(self, "babel"):
            self.babel = None
        if not hasattr(self, "allloaders"):
            self.allloaders = [_ftg_allmodules]
        if getattr(self, "name", None) in (None, "Unnamed",
                                           "UnknownHikkaModule"):
            try:
                self.name = self.strings["name"]
            except Exception:
                self.name = type(self).__name__
            if self.name == "Unknown":
                self.name = type(self).__name__

    def _ftg_standalone_init(self):
        # Fill only missing attrs: FTG modules set self.config
        # in __init__ without super().__init__(), and lazy
        # setup (via __getattr__) must not clobber it.
        cls = type(self)
        raw_strings = {}
        for klass in cls.__mro__:
            if "strings" in klass.__dict__:
                raw_strings = klass.__dict__["strings"]
                break
        if "name" not in self.__dict__:
            self.name = (raw_strings.get("name")
                         if isinstance(raw_strings, dict)
                         else None) or cls.__name__
            if self.name == "Unknown":
                self.name = cls.__name__
        if "strings" not in self.__dict__:
            self.strings = _ftg_build_strings(self)
        if "config" not in self.__dict__:
            raw_config = None
            for klass in cls.__mro__:
                if "config" in klass.__dict__:
                    raw_config = klass.__dict__["config"]
                    break
            self.config = raw_config
        defaults = {
            "db": _FTGDatabase(),
            "client": _ftg_g("_CLIENT"),
            "inline": _FTGInlineManager(),
            "allmodules": _ftg_allmodules,
            "_loops": [],
            "_managed_tasks": set(),
        }
        for key, value in defaults.items():
            if key not in self.__dict__:
                self.__dict__[key] = value
        self.__dict__.setdefault("_db", self.__dict__["db"])
        self.__dict__.setdefault(
            "_client", self.__dict__["client"])
        self.__dict__.setdefault(
            "subinline", self.__dict__["inline"])
        if "security" not in self.__dict__:
            self.security = _FTGSecurityChecker(
                self.__dict__["client"], self.__dict__["db"])
        if "log" not in self.__dict__:
            self.log = _ftg_logger(
                self.__dict__.get("name", cls.__name__))
            self.logger = self.log
        self.__dict__["_ftg_setup"] = True

    if _ftg_ModuleBase is object:
        def __getattribute__(self, name):
            # Class-level strings dict must become _FTGStrings
            # on first instance access (sidecar base does this
            # via its own __getattribute__).
            if name == "strings":
                state = object.__getattribute__(self, "__dict__")
                if "strings" not in state:
                    object.__getattribute__(
                        self, "_ftg_standalone_init")()
            return object.__getattribute__(self, name)

        def __getattr__(self, name):
            # Upstream FTG modules never call
            # super().__init__(): set up on first access,
            # mirroring _BaseModule.__getattr__.
            if name in ("db", "_db", "client", "_client",
                        "inline", "subinline", "allmodules",
                        "security", "log", "logger", "config",
                        "strings", "name", "_loops",
                        "_managed_tasks"):
                if not self.__dict__.get("_ftg_setup"):
                    self._ftg_standalone_init()
                if name in self.__dict__:
                    return self.__dict__[name]
            raise AttributeError(name)

    if _ftg_ModuleBase is not object:
        def _build_strings(self):
            return _ftg_build_strings(self)

    # -- upstream lifecycle -----------------------------------
    def config_complete(self):
        """Will be called when module.config is populated."""

    async def client_ready(self, client=None, db=None):
        """Will be called after client is ready. The default
        deliberately does not overwrite self.client/self.db:
        the sidecar facades are per-module isolated, the
        lifecycle arguments are the shared objects."""

    async def _client_ready2(self, client=None, db=None):
        return None

    async def inline_ready(self):
        return None

    async def async_init(self):
        return None

    async def request_join(self, *args, **kwargs):
        return True

    # -- commands/watchers dicts (upstream instance attrs) ----
    @property
    def commands(self):
        override = self.__dict__.get("_ftg_commands")
        if override is not None:
            return override
        result = _ftg_get_commands(self)
        # Later-FTG @loader.command methods need not end in
        # "cmd"; loader.get_commands stays upstream-exact.
        for method_name, raw in _ftg_class_methods(
                self).items():
            if getattr(raw, "is_command", False):
                name = getattr(raw, "__explicit_name__",
                               None) or method_name
                if name.endswith("cmd") and len(name) > 3:
                    name = name[:-3]
                result.setdefault(
                    name.lower(),
                    _ftg_bound(self, method_name, raw))
        return result

    @commands.setter
    def commands(self, value):
        self.__dict__["_ftg_commands"] = value

    @property
    def watchers(self):
        override = self.__dict__.get("_ftg_watchers")
        return override if override is not None \
            else _ftg_get_watchers(self)

    @watchers.setter
    def watchers(self, value):
        self.__dict__["_ftg_watchers"] = value

    @property
    def inline_handlers(self):
        override = self.__dict__.get("_ftg_inline_handlers")
        return override if override is not None \
            else _ftg_get_handlers(
                self, "is_inline_handler", "_inline_handler")

    @inline_handlers.setter
    def inline_handlers(self, value):
        self.__dict__["_ftg_inline_handlers"] = value

    @property
    def callback_handlers(self):
        override = self.__dict__.get("_ftg_callback_handlers")
        return override if override is not None \
            else _ftg_get_handlers(
                self, "is_callback_handler",
                "_callback_handler")

    @callback_handlers.setter
    def callback_handlers(self, value):
        self.__dict__["_ftg_callback_handlers"] = value

    @property
    def translator(self):
        return self.__dict__.get("_ftg_translator") \
            or _ftg_g("_translator")

    @translator.setter
    def translator(self, value):
        self.__dict__["_ftg_translator"] = value

    @property
    def allclients(self):
        stored = self.__dict__.get("_ftg_allclients")
        if stored:
            return stored
        ref = self.__dict__.get("allmodules")
        clients = getattr(ref, "allclients", None)
        if clients:
            return clients
        client = self.__dict__.get("client")
        return [client] if client is not None else []

    @allclients.setter
    def allclients(self, value):
        self.__dict__["_ftg_allclients"] = value

    # -- helpers (only where the sidecar base lacks them) -----
    if _ftg_ModuleBase is object:
        def get_string(self, key, *args, **kwargs):
            default = kwargs.pop("default", None)
            value = self.strings.get(key)
            if value is None:
                return default if default is not None else key
            if args or kwargs:
                try:
                    return str(value).format(*args, **kwargs)
                except Exception:
                    return str(value)
            return value

        def get_prefix(self, event=None):
            return _ftg_get_prefix()

        def get_prefixes(self, event=None):
            return [_ftg_get_prefix()]

        def lookup_module(self, module_name, all_loaded=False):
            return _ftg_allmodules.lookup(module_name)

        lookup = lookup_module

        def require_module(self, module_name, all_loaded=False):
            module = self.lookup_module(module_name)
            if module is None:
                raise LookupError(
                    "Module %s is not loaded" % module_name)
            return module

        def get(self, key, default=None):
            return self.db.get(self.name, key, default)

        def set(self, key, value):
            return self.db.set(self.name, key, value)

        def create_task(self, coroutine, *, name=None):
            task = asyncio.ensure_future(coroutine)
            if name is not None:
                try:
                    task.set_name(name)
                except Exception:
                    pass
            self._managed_tasks.add(task)
            task.add_done_callback(self._managed_tasks.discard)
            return task

        async def on_unload(self):
            for task in list(self._managed_tasks):
                task.cancel()
            self._managed_tasks.clear()


_ftg_LibraryBase = _ftg_g("Library")
if _ftg_LibraryBase is not None:
    _FTGLibrary = _ftg_LibraryBase
else:
    class _FTGLibrary(_FTGModule):
        """loader.Library: name is the class name."""

        strings = {"name": "UnknownLibrary"}

        def internal_init(self):
            self.name = type(self).__name__
            return self

        async def init(self):
            return None


class _FTGModules:
    """loader.Modules: registry of FTG module instances.

    Own storage for standalone use; when the sidecar registry
    exists, registration forwards to it and the views merge
    both, so dispatch/aliases stay kernel-consistent."""

    instances = []

    def __init__(self):
        self._modules = []
        self._commands = {}
        self._aliases = {}
        self._watchers = []
        self._compat_layer = None
        self._log_handlers = []
        self.client = _ftg_g("_CLIENT")
        _FTGModules.instances.append(self)

    # -- views -------------------------------------------------
    @property
    def modules(self):
        result = list(self._modules)
        state = _ftg_g("_STATE")
        for instance in getattr(state, "instances", []) or []:
            if instance not in result:
                result.append(instance)
        return result

    @property
    def commands(self):
        result = dict(self._commands)
        state = _ftg_g("_STATE")
        for name, entry in (getattr(state, "commands", {})
                            or {}).items():
            handler = entry.get("handler") \
                if isinstance(entry, dict) else entry
            result.setdefault(name, handler)
        return result

    @property
    def aliases(self):
        result = dict(self._aliases)
        state = _ftg_g("_STATE")
        for alias, cmd in (getattr(state, "aliases", {})
                           or {}).items():
            result.setdefault(alias, cmd)
        return result

    @property
    def watchers(self):
        result = list(self._watchers)
        state = _ftg_g("_STATE")
        for watcher in getattr(state, "watchers", []) or []:
            handler = watcher.get("handler") \
                if isinstance(watcher, dict) else watcher
            if handler not in result:
                result.append(handler)
        return result

    @property
    def allclients(self):
        return [self.client] if self.client is not None else []

    @property
    def translator(self):
        return _ftg_g("_translator")

    @property
    def security(self):
        return _ftg_checker()

    def lookup(self, name):
        lowered = str(name or "").lower()
        for module in self.modules:
            candidates = [getattr(module, "name", None),
                          type(module).__name__,
                          getattr(module, "_rcub_stem", None)]
            if any(isinstance(c, str) and c.lower() == lowered
                   for c in candidates):
                return module
        allmodules = _ftg_g("_ALLMODULES")
        if allmodules is not None and hasattr(
                allmodules, "lookup"):
            return allmodules.lookup(name)
        return None

    def get_prefix(self):
        return _ftg_get_prefix()

    def get_prefixes(self, event=None):
        return [_ftg_get_prefix()]

    # -- registration (upstream names) -------------------------
    def register_all(self, babelfish=None):
        """Upstream loads modules/ from disk; in RCUB the
        kernel loader owns discovery, so this registers every
        already-loaded instance and returns them."""
        for instance in list(
                getattr(_ftg_g("_STATE"), "instances", [])
                or []):
            if instance not in self._modules:
                self.complete_registration(instance)
        return self.modules

    def register_module(self, instance):
        if not isinstance(instance, _FTGModule):
            _ftg_log("ftg register_module: not an FTG Module: "
                     "%r" % (instance,))
        self.complete_registration(instance)
        self.register_commands(instance)
        self.register_watcher(instance)
        allmodules = _ftg_g("_ALLMODULES")
        state = _ftg_g("_STATE")
        if allmodules is not None and instance not in (
                getattr(state, "instances", []) or []):
            try:
                allmodules.register_module(instance)
            except Exception as exc:
                _ftg_log("ftg register_module forward failed: "
                         "%s" % exc)
        return instance

    def register_commands(self, instance):
        for command, handler in _ftg_get_commands(
                instance).items():
            if command.lower() in self._commands:
                _ftg_log("ftg duplicate command %s" % command)
            self._commands[command.lower()] = handler

    def register_watcher(self, instance):
        watcher = getattr(instance, "watcher", None)
        if callable(watcher):
            self._watchers = [
                w for w in self._watchers
                if getattr(w, "__self__", None) is not instance]
            self._watchers.append(watcher)

    def complete_registration(self, instance):
        instance.allmodules = getattr(
            instance, "allmodules", None) or self
        if not hasattr(instance, "allloaders"):
            instance.allloaders = _FTGModules.instances
        if not hasattr(instance, "log"):
            instance.log = self.log
        self._modules = [
            m for m in self._modules
            if type(m).__name__ != type(instance).__name__]
        self._modules.append(instance)

    def dispatch(self, command):
        lowered = str(command or "").lower()
        commands = self.commands
        if lowered in commands:
            return lowered, commands[lowered]
        alias = self.aliases.get(lowered)
        if alias and alias.lower() in commands:
            return alias.lower(), commands[alias.lower()]
        allmodules = _ftg_g("_ALLMODULES")
        if allmodules is not None and hasattr(
                allmodules, "dispatch"):
            try:
                return allmodules.dispatch(command)
            except Exception:
                pass
        return command, None

    # -- config / ready (upstream semantics) -------------------
    def send_config(self, db=None, babel=None, skip_hook=False):
        for mod in self.modules:
            self.send_config_one(mod, db, babel, skip_hook)

    def send_config_one(self, mod, db=None, babel=None,
                        skip_hook=False):
        if db is None:
            db = getattr(mod, "db", None) or _FTGDatabase()
        config = getattr(mod, "config", None)
        if config is not None:
            try:
                saved = db.get(mod.__module__, "__config__", {}) \
                    or {}
            except Exception:
                saved = {}
            for key in list(config.keys()):
                if key in saved:
                    config[key] = saved[key]
                else:
                    env_key = "%s.%s" % (mod.__module__, key)
                    if env_key in os.environ:
                        config[key] = os.environ[env_key]
                    elif hasattr(config, "getdef"):
                        try:
                            config[key] = config.getdef(key)
                        except Exception:
                            pass
        strings = getattr(mod, "strings", None)
        if babel is not None and strings is not None and \
                hasattr(babel, "getkey"):
            try:
                copied = strings.copy()
                for key in list(copied.keys()):
                    translated = babel.getkey(
                        "%s.%s" % (mod.__module__, key))
                    if translated is not False and \
                            translated is not None:
                        copied[key] = translated
                mod.strings = copied
            except Exception as exc:
                _ftg_log("ftg strings translation failed: %s"
                         % exc)
        if skip_hook:
            return True
        mod.babel = babel
        hook = getattr(mod, "config_complete", None)
        if callable(hook):
            try:
                hook()
            except Exception as exc:
                _ftg_log("ftg config_complete failed: %s" % exc)
                return False
        return True

    async def send_ready(self, client=None, db=None,
                         allclients=None):
        if client is not None:
            self.client = client
        results = await asyncio.gather(*[
            self.send_ready_one(mod, client, db, allclients)
            for mod in self.modules], return_exceptions=True)
        return all(result is True for result in results)

    async def send_ready_one(self, mod, client=None, db=None,
                             allclients=None, core=False):
        if allclients is not None:
            try:
                mod.allclients = allclients
            except Exception:
                pass
        hook = getattr(mod, "client_ready", None)
        if callable(hook):
            try:
                await _ftg_maybe_await(_ftg_call_with_arity(
                    hook, client or self.client,
                    db or getattr(mod, "db", None)))
            except Exception as exc:
                _ftg_log("ftg client_ready failed for %r: %s"
                         % (mod, exc))
                return False
        self.register_commands(mod)
        self.register_watcher(mod)
        return True

    def get_classname(self, name):
        for module in reversed(self.modules):
            if name in (getattr(module, "name", None),
                        type(module).__module__):
                return type(module).__module__
        return name

    def unload_module(self, classname):
        worked, to_remove = [], []
        for module in list(self._modules):
            if classname in (getattr(module, "name", None),
                             type(module).__name__):
                worked.append(type(module).__module__)
                self._modules.remove(module)
                to_remove.extend(
                    _ftg_get_commands(module).values())
                watcher = getattr(module, "watcher", None)
                if callable(watcher):
                    to_remove.append(watcher)
        self._watchers = [w for w in self._watchers
                          if w not in to_remove]
        removed = []
        for name, command in list(self._commands.items()):
            if command in to_remove:
                del self._commands[name]
                removed.append(name)
        for alias, command in list(self._aliases.items()):
            if command in removed:
                del self._aliases[alias]
        return worked

    def add_alias(self, alias, cmd):
        if cmd not in self.commands:
            allmodules = _ftg_g("_ALLMODULES")
            if allmodules is not None and hasattr(
                    allmodules, "add_alias"):
                try:
                    return bool(allmodules.add_alias(alias, cmd))
                except Exception:
                    return False
            return False
        self._aliases[alias.lower().strip()] = cmd
        return True

    def remove_alias(self, alias):
        key = alias.lower().strip()
        if key in self._aliases:
            del self._aliases[key]
            return True
        allmodules = _ftg_g("_ALLMODULES")
        if allmodules is not None and hasattr(
                allmodules, "remove_alias"):
            try:
                return bool(allmodules.remove_alias(alias))
            except Exception:
                return False
        return False

    async def log(self, type, *, group=None, affected_uids=None,
                  data=None):
        if not self._log_handlers:
            _ftg_log("ftg log %s group=%r uids=%r data=%r"
                     % (type, group, affected_uids, data))
            return []
        return await asyncio.gather(*[
            _ftg_maybe_await(
                handler(type, group, affected_uids, data))
            for handler in self._log_handlers])

    def register_logger(self, logger):
        self._log_handlers.append(logger)
        return logger


_ftg_allmodules = _FTGModules()
