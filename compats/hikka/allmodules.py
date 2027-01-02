# ---------------------------------------------------------------------------
# allmodules: aliases/dispatch/register_*/load_module/...
# ---------------------------------------------------------------------------

async def _hh_load_source_module(source, stem, origin=""):
    """Exec module source as rcub_modules.loaded.<stem>,
    instantiate, register and run lifecycle (the _load_all
    per-file path, minus pip deps). Returns the instance(s)."""
    stem = re.sub(r"[^0-9A-Za-z_]+", "_", str(stem)).strip("_") \
        or "extmod"
    mod_name = "rcub_modules.loaded." + stem
    module = types.ModuleType(mod_name)
    module.__package__ = "rcub_modules.loaded"
    module.__file__ = origin or ("<%s>" % stem)
    module.__spec__ = importlib.util.spec_from_loader(
        mod_name, loader=None, origin=module.__file__)
    sys.modules[mod_name] = module
    previous_module = _STATE.current_module
    _STATE.current_module = stem
    _STATE.pending_registrations = []
    instances = []
    try:
        exec(compile(source, module.__file__, "exec"),
             module.__dict__)
        for obj in list(vars(module).values()):
            if not inspect.isclass(obj) \
                    or getattr(obj, "__module__", None) != mod_name \
                    or not issubclass(obj, _BaseModule) \
                    or obj in (_BaseModule, ModuleBase, HikkaModule,
                               Library):
                continue
            if issubclass(obj, Library):
                lib = obj()
                if not getattr(lib, "_rcub_setup", False):
                    _BaseModule.__init__(lib)
                try:
                    object.__setattr__(
                        lib, "__origin__",
                        origin or _rcub_ensure_origin(lib, stem))
                except Exception:
                    pass
                lib.internal_init()
                if lib not in _LIBRARIES:
                    _LIBRARIES.append(lib)
                instances.append(lib)
                continue
            try:
                instance = obj()
            except TypeError:
                instance = obj(_KERNEL, _CLIENT, _REGISTER)
            if not getattr(instance, "_rcub_setup", False):
                _BaseModule.__init__(instance)
            instance._rcub_stem = stem
            try:
                object.__setattr__(
                    instance, "__origin__",
                    origin or _rcub_ensure_origin(instance, stem))
            except Exception:
                pass
            instance._bind_config()
            # Reloading the same stem replaces the old instance.
            for old in [i for i in _STATE.instances
                        if getattr(i, "_rcub_stem", None) == stem
                        and i is not instance]:
                await _unload_instance(old)
            _STATE.instances.append(instance)
            _register_instance(instance)
            instances.append(instance)
        if "_register_module_level_functions" in globals():
            _register_module_level_functions(module, stem)
        lifecycle = _apply_pending(stem) \
            if "_apply_pending" in globals() else []
        errors = []
        for instance in instances:
            if not isinstance(instance, Library):
                await _run_lifecycle(instance, stem, errors)
        for _round in range(4):
            if not _STATE.pending_registrations:
                break
            lifecycle.extend(_apply_pending(stem))
        if errors:
            _log("register_module %s: %s" % (stem, errors))
    finally:
        _STATE.pending_registrations = []
        _STATE.current_module = previous_module
    return instances


async def _hh_register_module(spec=None, *args, **kwargs):
    """allmodules.register_module(spec): spec is a module spec
    (loader.get_source/get_data), a source string, a path, or
    None with origin=... Returns the instance or None."""
    origin = kwargs.get("origin") or getattr(spec, "origin", "") \
        or ""
    source = kwargs.get("source")
    if isinstance(spec, str):
        if "\n" in spec or "class " in spec:
            source = spec
        else:
            origin = origin or spec
    if source is None and spec is not None \
            and not isinstance(spec, str):
        loader_obj = getattr(spec, "loader", None)
        for getter, arg in (
                ("get_source", getattr(spec, "name", None)),
                ("get_data", getattr(spec, "origin", None)
                 or getattr(spec, "name", ""))):
            fn = getattr(loader_obj, getter, None)
            if fn is None:
                continue
            try:
                source = fn(arg)
            except Exception:
                source = None
            if source:
                break
    if isinstance(source, bytes):
        source = source.decode("utf-8", "replace")
    if not source and origin and os.path.isfile(origin):
        with open(origin, encoding="utf-8") as f:
            source = f.read()
    if not source:
        return _ALLMODULES.lookup(
            os.path.splitext(os.path.basename(origin))[0]) \
            if origin else None
    stem = kwargs.get("module_name") \
        or getattr(spec, "name", "") \
        or os.path.splitext(os.path.basename(origin))[0] \
        or "extmod"
    stem = str(stem).split(".")[-1]
    instances = await _hh_load_source_module(source, stem, origin)
    return instances[0] if instances else None


async def _hh_load_module(path=None, module_name=None, *args,
                          **kwargs):
    """allmodules.load_module(path, module_name): load a .py
    file (or source string) and return True/instance."""
    source = kwargs.get("source")
    origin = str(kwargs.get("origin") or "")
    if isinstance(path, bytes):
        source = path.decode("utf-8", "replace")
    elif isinstance(path, str) and ("\n" in path or "class " in path):
        source = path
    elif path:
        origin = origin or str(path)
    if isinstance(source, bytes):
        source = source.decode("utf-8", "replace")
    if source is None and origin:
        if not os.path.isfile(origin):
            candidate = os.path.join(_MODULES_DIR, origin)
            origin = candidate if os.path.isfile(candidate) \
                else origin
        if not os.path.isfile(origin):
            return False
        with open(origin, encoding="utf-8") as f:
            source = f.read()
    if not source:
        return False
    stem = module_name or kwargs.get("module_name") or \
        os.path.splitext(os.path.basename(
            origin.split("?")[0].rstrip("/")))[0] or "extmod"
    instances = await _hh_load_source_module(source, stem, origin)
    return instances[0] if instances else False


def _hh_commands_with_aliases():
    result = {name: entry["handler"]
              for name, entry in _STATE.commands.items()}
    for alias, target in _STATE.aliases.items():
        entry = _STATE.commands.get(target)
        if entry is not None:
            result.setdefault(alias, entry["handler"])
    return result


def _hh_patch_allmodules(cls, restrict_aliases=False):
    if getattr(cls, "_hh_patched", False):
        return
    cls._hh_patched = True
    cls.commands = property(lambda self: _hh_commands_with_aliases())
    cls.aliases = property(lambda self: dict(_STATE.aliases))
    cls.translator = property(
        lambda self: globals().get("_translator"))
    cls.bot_client = property(
        lambda self: getattr(_KERNEL, "bot_client", None))
    cls.secure_boot = False
    if "allclients" not in cls.__dict__:
        cls.allclients = property(lambda self: [])
    if "inline_handlers" not in cls.__dict__:
        cls.inline_handlers = property(
            lambda self: dict(_STATE.inline_handlers))
    if "callback_handlers" not in cls.__dict__:
        cls.callback_handlers = property(lambda self: {
            entry["name"]: entry["handler"]
            for entry in _STATE.callback_handlers})
    if "watchers" not in cls.__dict__:
        cls.watchers = property(lambda self: list(_STATE.watchers))
    if "libraries" not in cls.__dict__:
        cls.libraries = property(lambda self: list(_LIBRARIES))

    def _own_command(self, command):
        if not restrict_aliases:
            return True
        entry = _STATE.commands.get(str(command).lower())
        owner = object.__getattribute__(self, "_instance") \
            if hasattr(self, "_instance") else None
        return entry is not None and owner is not None \
            and entry.get("module") == getattr(owner, "name", None)

    def add_alias(self, alias, command, *args):
        alias = str(alias).strip().lower().lstrip(".")
        command = str(command).strip().lower().lstrip(".")
        if not alias or not command:
            return False
        if command not in _STATE.commands:
            return False
        if not _own_command(self, command):
            return False
        _STATE.aliases[alias] = command
        return True

    def add_aliases(self, aliases):
        return sum(int(self.add_alias(alias, command))
                   for alias, command in (aliases or {}).items())

    def remove_alias(self, alias):
        alias = str(alias).strip().lower().lstrip(".")
        if alias not in _STATE.aliases:
            return False
        if restrict_aliases and not _own_command(
                self, _STATE.aliases[alias]):
            return False
        del _STATE.aliases[alias]
        return True

    def get_classname(self, module):
        if isinstance(module, str):
            found = _ALLMODULES.lookup(module)
            return type(found).__name__ if found else module
        return type(module).__name__

    def dispatch(self, command):
        command = str(command).strip().lower().lstrip(".")
        commands = _hh_commands_with_aliases()
        if command in commands:
            target = _STATE.aliases.get(command, command)
            return target, commands[command]
        return command, None

    async def register_all(self, no_external=False):
        del no_external
        return list(_STATE.instances)

    def register_commands(self, instance):
        count = 0
        for name, method in _hh_get_members(
                instance, "cmd", "is_command").items():
            _register_command(name, method,
                              getattr(instance, "name", "module"),
                              {}, getattr(method, "security", 0))
            count += 1
        return count

    def unregister_commands(self, instance, *args):
        removed = 0
        for name in list(_STATE.commands):
            if _STATE.commands[name].get("module") == getattr(
                    instance, "name", None):
                del _STATE.commands[name]
                removed += 1
        return removed

    def register_inline_stuff(self, instance):
        count = 0
        for name, method in _hh_get_members(
                instance, "_inline_handler",
                "is_inline_handler").items():
            _STATE.inline_handlers[name] = {
                "handler": method,
                "module": getattr(instance, "name", "module"),
                "name": name,
                "security": getattr(method, "security", 0)}
            count += 1
        return count

    def unregister_inline_stuff(self, instance, *args):
        removed = 0
        for name in list(_STATE.inline_handlers):
            if _STATE.inline_handlers[name].get("module") == \
                    getattr(instance, "name", None):
                del _STATE.inline_handlers[name]
                removed += 1
        return removed

    def register_watchers(self, instance):
        return len(_hh_get_members(instance, "watcher",
                                   "is_watcher", strict=True))

    def unregister_watchers(self, instance, *args):
        before = len(_STATE.watchers)
        _STATE.watchers = [
            w for w in _STATE.watchers
            if w.get("module") != getattr(instance, "name", None)]
        return before - len(_STATE.watchers)

    def register_raw_handlers(self, instance):
        return sum(
            1 for name in dir(instance)
            if callable(getattr(instance, name, None))
            and getattr(getattr(instance, name),
                        "is_raw_handler", False))

    def unregister_raw_handlers(self, instance, *args):
        return True

    def send_config_one(self, instance):
        config = getattr(instance, "config", None)
        if not config:
            return False
        saved = {}
        for owner in (getattr(instance, "name", None),
                      type(instance).__name__):
            if not owner:
                continue
            try:
                data = _DB.get(owner, "__config__", {}) or {}
            except Exception:
                data = {}
            if isinstance(data, dict):
                saved.update(data)
        for option in list(getattr(config, "_values", {}) or {}):
            env_key = "%s.%s" % (type(instance).__name__, option)
            if env_key in os.environ:
                saved[option] = os.environ[env_key]
        for option, value in saved.items():
            try:
                config.set_no_raise(option, value)
            except Exception:
                continue
        return True

    async def send_ready_one(self, instance, *args, **kwargs):
        try:
            await _maybe_await(_call_with_arity(
                instance.client_ready, _CLIENT, _DB))
        except Exception:
            return False
        return True

    async def check_security(self, message, func):
        checker = SecurityChecker(_CLIENT, _DB)
        return bool(await checker.check(func, message))

    async def reload_translations(self):
        try:
            clear_langpacks_cache()
        except Exception:
            pass
        return True

    cls.add_alias = add_alias
    cls.add_aliases = add_aliases
    cls.remove_alias = remove_alias
    cls.get_classname = get_classname
    cls.dispatch = dispatch
    cls.register_module = staticmethod(_hh_register_module)
    cls.load_module = staticmethod(_hh_load_module)
    cls.register_all = register_all
    cls.register_commands = register_commands
    cls.unregister_commands = unregister_commands
    cls.register_inline_stuff = register_inline_stuff
    cls.unregister_inline_stuff = unregister_inline_stuff
    cls.register_watchers = register_watchers
    cls.unregister_watchers = unregister_watchers
    cls.register_raw_handlers = register_raw_handlers
    cls.unregister_raw_handlers = unregister_raw_handlers
    cls.send_config_one = send_config_one
    cls.send_ready_one = send_ready_one
    cls.check_security = check_security
    cls.reload_translations = reload_translations

    def record_module_error(self, module, kind, error):
        entry = {"module": str(module), "kind": str(kind),
                 "error": str(error)}
        errors = getattr(_ALLMODULES, "_module_errors", None)
        if errors is None:
            errors = []
            _ALLMODULES._module_errors = errors
        errors.append(entry)
        del errors[:-50]
        _log("module error %s/%s: %s" % (module, kind, error))
        return False

    async def install_packages(self, packages):
        packages = [str(p) for p in (packages or []) if str(p)]
        if not packages:
            return True
        try:
            loop = asyncio.get_running_loop()
            return bool(await loop.run_in_executor(
                None, _pip_install, packages))
        except Exception:
            return False

    def update_modules_in_db(self):
        # The registry lives in the sidecar/Rust; there is no
        # separate modules table to sync from compat.
        return True

    cls.record_module_error = record_module_error
    cls.install_packages = install_packages
    cls.update_modules_in_db = update_modules_in_db


