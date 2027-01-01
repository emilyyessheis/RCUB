# FTG registration: friendly_telegram.* / friendly-telegram.*
# / ftg.* tops + additive rcub_modules.* relative mirrors.
#
# Non-clobbering rules (FTG loads next to hikka/heroku/elys):
#   * a sys.modules entry that already exists is never
#     replaced; only missing attributes are added to it;
#   * `ftg` currently aliases herokutl (telethon fork) when
#     hikka loaded first -- that alias and ftg.tl.* stay
#     untouched, FTG submodules (ftg.loader, ftg.utils, ...)
#     are added next to them, so both `import ftg.tl` and
#     `from ftg import loader` work;
#   * rcub_modules.loader.Module etc. keep whichever compat
#     registered them first (usually hikka); FTG's own Module
#     class lives under the FTG tops and subclasses the same
#     sidecar base, so instances are kernel-compatible either
#     way;
#   * shared["_attrs"]/_UTILS_ATTRS are never mutated.

_FTG_PACKAGE_SUBMODULES = frozenset((
    "inline", "database", "translations", "compat", "modules",
    "libraries"))


def _ftg_submodule_tree():
    """{suffix: attrs} for every FTG submodule."""
    tree = {
        "loader": _ftg_loader_attrs(),
        "utils": _ftg_utils_attrs(),
        "security": _ftg_security_attrs(),
        "validators": _ftg_validators_attrs(),
        "types": _ftg_types_attrs(),
        "inline": _ftg_inline_attrs(),
        "inline.types": _ftg_inline_types_attrs(),
        "inline.utils": _ftg_inline_utils_attrs(),
        "inline.core": dict(
            _ftg_inline_types_attrs(),
            InlineManager=_FTGInlineManager),
        "inline.form": {
            "Form": _FTGInlineFormUnit,
            "InlineUnit": _FTGInlineUnit,
            "logger": _ftg_logger("inline.form")},
        "inline.gallery": {
            "Gallery": _FTGInlineGalleryUnit,
            "InlineUnit": _FTGInlineUnit,
            "logger": _ftg_logger("inline.gallery")},
        "inline.list": {
            "List": _FTGInlineListUnit,
            "InlineUnit": _FTGInlineUnit,
            "logger": _ftg_logger("inline.list")},
        "inline.query_gallery": {
            "QueryGallery": _FTGInlineQueryGalleryUnit,
            "InlineUnit": _FTGInlineUnit,
            "logger": _ftg_logger("inline.query_gallery")},
        "inline.events": {
            "Events": _FTGInlineEventsUnit,
            "InlineUnit": _FTGInlineUnit,
            "logger": _ftg_logger("inline.events")},
        "inline.bot_pm": {
            "BotPM": _FTGInlineBotPMUnit,
            "InlineUnit": _FTGInlineUnit,
            "logger": _ftg_logger("inline.bot_pm")},
        "inline.token_obtainment": {
            "TokenObtainment": _FTGInlineTokenObtainmentUnit,
            "InlineUnit": _FTGInlineUnit,
            "logger": _ftg_logger("inline.token_obtainment")},
        "strings": {
            "Strings": _FTGStrings,
            "logger": _ftg_logger("strings")},
        "database": _ftg_database_attrs(),
        "database.frontend": {
            "Database": _FTGDatabase,
            "NotifyingFuture": _FTGNotifyingFuture,
            "logger": _ftg_logger("database.frontend")},
        "database.backend": {
            "CloudBackend": _FTGCloudBackend,
            "logger": _ftg_logger("database.backend")},
        "database.local_backend": {
            "LocalBackend": _FTGLocalBackend,
            "logger": _ftg_logger("database.local_backend")},
        "translations": _ftg_translations_attrs(),
        "translations.core": {
            "Translator": _FTGTranslator,
            "MAGIC": _FTG_TRANSLATION_MAGIC,
            "logger": _ftg_logger("translations.core")},
        "main": _ftg_main_attrs(),
        "version": _ftg_version_attrs(),
        "configurator": _ftg_configurator_attrs(),
        "heroku": _ftg_heroku_deploy_attrs(),
        "modules": {"logger": _ftg_logger("modules")},
        "libraries": {"logger": _ftg_logger("libraries")},
        "log": {
            "FTGException": _FTGException,
            "FriendlyTelegramException": _FTGException,
            "logger": _ftg_logger("log")},
    }
    tree.update(_ftg_compat_layer_attrs())
    # loader.main/inline/translations/validators/utils/security
    # are real submodule objects upstream; wired after the
    # modules exist (see _ftg_wire_loader_children).
    return tree


def _ftg_make_module(name, package=False, **attrs):
    make = _ftg_g("_make_module")
    if callable(make):
        return make(name, package=package, **attrs)
    module = types.ModuleType(name)
    module.__file__ = "<rcub_sidecar %s>" % name
    module.__package__ = name if package else \
        name.rpartition(".")[0]
    try:
        import importlib.util as _ilu
        module.__spec__ = _ilu.spec_from_loader(
            name, loader=None, is_package=package)
        module.__spec__.submodule_search_locations = \
            [] if package else None
    except Exception:
        module.__spec__ = None
    if package:
        module.__path__ = []
    for key, value in attrs.items():
        setattr(module, key, value)
    sys.modules[name] = module
    parent_name, _, child = name.rpartition(".")
    parent = sys.modules.get(parent_name)
    if parent is not None and not hasattr(parent, child):
        setattr(parent, child, module)
    return module


def _ftg_ensure_module(name, attrs=None, package=False):
    """Existing module: add missing attrs only. Missing:
    create. Never replaces a sys.modules entry."""
    existing = sys.modules.get(name)
    if existing is not None:
        for key, value in (attrs or {}).items():
            if not hasattr(existing, key):
                try:
                    setattr(existing, key, value)
                except Exception:
                    pass
        return existing
    return _ftg_make_module(name, package=package,
                            **(attrs or {}))


def _ftg_register_top(top, tree, shared, canonical=None):
    package = _ftg_ensure_module(top, {
        "__version__": _ftg_version_tuple(),
        "_rcub_ftg": True,
        "logger": _ftg_logger(top),
    }, package=True)
    modules = {}
    for suffix, attrs in tree.items():
        name = top + "." + suffix
        if canonical is not None and suffix in canonical \
                and name not in sys.modules:
            # Same module object under every FTG top (identity
            # like hikka/heroku); an existing entry -- e.g. a
            # herokutl-owned ftg.* name -- is never replaced.
            module = canonical[suffix]
            sys.modules[name] = module
        else:
            module = _ftg_ensure_module(
                name, attrs,
                package=suffix in _FTG_PACKAGE_SUBMODULES)
        modules[suffix] = module
        if shared is not None:
            shared.setdefault(name, module)
    # Parent attributes: `from .. import loader` and
    # `from friendly_telegram import loader` read the parent
    # attribute, not sys.modules. Only fill missing ones --
    # for the ftg/herokutl alias this preserves tl & friends.
    for suffix, module in modules.items():
        if "." in suffix:
            parent_name, _, child = suffix.rpartition(".")
            parent = modules.get(parent_name) or \
                sys.modules.get(top + "." + parent_name)
            if parent is not None and not hasattr(parent, child):
                setattr(parent, child, module)
        elif not hasattr(package, suffix):
            setattr(package, suffix, module)
    _ftg_wire_loader_children(top, modules)
    if shared is not None:
        shared.setdefault(top, package)
    return package


def _ftg_wire_loader_children(top, modules):
    loader_mod = modules.get("loader") or sys.modules.get(
        top + ".loader")
    if loader_mod is None:
        return
    for child in ("main", "inline", "translations",
                  "validators", "utils", "security", "types",
                  "database", "strings"):
        module = modules.get(child) or sys.modules.get(
            top + "." + child)
        if module is not None and not hasattr(loader_mod, child):
            setattr(loader_mod, child, module)


def _ftg_register_relative(tree, shared):
    """rcub_modules.* mirrors for `from .. import loader`:
    additive only, existing dialect surfaces win."""
    package = sys.modules.get("rcub_modules")
    if package is None:
        return
    for suffix, attrs in tree.items():
        if suffix == "modules":
            continue
        name = "rcub_modules." + suffix
        if name in sys.modules:
            module = _ftg_ensure_module(name, attrs)
        elif suffix in ("database.frontend",
                        "database.backend",
                        "database.local_backend",
                        "translations.core", "configurator",
                        "heroku", "compat.dbhelper",
                        "compat.util", "compat.uniborg",
                        "compat.raphielgang"):
            # FTG-only relative paths other compats do not own.
            module = _ftg_ensure_module(
                name, attrs,
                package=suffix in _FTG_PACKAGE_SUBMODULES)
        else:
            continue
        if "." not in suffix and not hasattr(package, suffix):
            setattr(package, suffix, module)
        if shared is not None:
            shared.setdefault(name, module)


def _ftg_patch_allmodules():
    """Additive FTG registry methods on the sidecar
    allmodules classes (only where missing)."""
    proxy_cls = _ftg_g("_ModuleAllModulesProxy")
    if proxy_cls is not None:
        def add_alias(self, alias, cmd, args=None):
            allmodules = _ftg_g("_ALLMODULES")
            if allmodules is not None:
                return allmodules.add_alias(alias, cmd, args)
            return _ftg_allmodules.add_alias(alias, cmd)

        def remove_alias(self, alias):
            allmodules = _ftg_g("_ALLMODULES")
            if allmodules is not None:
                return allmodules.remove_alias(alias)
            return _ftg_allmodules.remove_alias(alias)

        def get_classname(self, name):
            return _ftg_allmodules.get_classname(name)

        def dispatch(self, command):
            return _ftg_allmodules.dispatch(command)

        for name, func in (("add_alias", add_alias),
                           ("remove_alias", remove_alias),
                           ("get_classname", get_classname),
                           ("dispatch", dispatch)):
            if not hasattr(proxy_cls, name):
                setattr(proxy_cls, name, func)
    allmodules_cls = _ftg_g("_AllModules")
    if allmodules_cls is not None:
        def register_watcher(self, instance):
            return _ftg_allmodules.register_watcher(instance)

        def complete_registration(self, instance):
            return _ftg_allmodules.complete_registration(
                instance)

        def register_logger(self, logger):
            return _ftg_allmodules.register_logger(logger)

        for name, func in (
                ("register_watcher", register_watcher),
                ("complete_registration", complete_registration),
                ("register_logger", register_logger)):
            if not hasattr(allmodules_cls, name):
                setattr(allmodules_cls, name, func)


def _ftg_patch_stub_finder(known):
    """Unknown friendly_telegram.* -> ImportError instead of a
    stub-finder invention (same policy as hikka/heroku). The
    ftg.* tree is herokutl's and is not restricted here."""
    finder_cls = _ftg_g("_StubFinder")
    if finder_cls is None or getattr(
            finder_cls, "_ftg_patched", False):
        return
    finder_cls._ftg_patched = True
    original = finder_cls.find_spec

    def find_spec(self, fullname, path=None, target=None):
        for top in ("friendly_telegram.",
                    "friendly-telegram."):
            if fullname.startswith(top):
                rest = fullname[len(top):]
                if rest in known or rest.startswith(
                        "libraries."):
                    return original(self, fullname, path,
                                    target)
                return None
        return original(self, fullname, path, target)

    finder_cls.find_spec = find_spec


def register_ftg_compat(shared):
    """Entry point called by the sidecar _load_compat("ftg").

    Registers friendly_telegram (canonical), friendly-telegram
    (upstream package name, importable via importlib) and ftg
    (additive next to the herokutl alias) tops, plus additive
    rcub_modules relative mirrors. Idempotent."""
    if shared is None:
        shared = {}
    tree = _ftg_submodule_tree()
    packages = {}
    canonical = {}
    packages["friendly_telegram"] = _ftg_register_top(
        "friendly_telegram", tree, shared)
    for suffix in tree:
        module = sys.modules.get("friendly_telegram." + suffix)
        if module is not None:
            canonical[suffix] = module
    for top in ("friendly-telegram", "ftg"):
        packages[top] = _ftg_register_top(
            top, tree, shared, canonical=canonical)
    _ftg_register_relative(tree, shared)
    _ftg_patch_allmodules()
    _ftg_patch_stub_finder(frozenset(tree))
    shared["_ftg_registered"] = True
    shared.setdefault("ftg.allmodules", _ftg_allmodules)
    return packages["friendly_telegram"]
