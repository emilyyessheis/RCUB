# ---------------------------------------------------------------------------
# Shared patch + per-top registration
# ---------------------------------------------------------------------------

_HH_KNOWN_SUBMODULES = frozenset(
    "loader utils security validators types inline inline.types "
    "inline.utils inline.core inline.form inline.gallery "
    "inline.list inline.query_gallery inline.events "
    "inline.bot_pm inline.token_obtainment geek compat "
    "compat.geek compat.dragon compat.pyroproxy "
    "translations strings main version libraries log _internal "
    "_local_storage tl_cache web web.core web.debugger client "
    "database pointers dispatcher".split())


def _hh_patch_stub_finder():
    """Unknown hikka.*/heroku.* -> ImportError (audit 10 P0-4:
    the stub finder masked missing submodules as working
    classes). Known tree + libraries.<uuid> still resolve."""
    finder_cls = globals().get("_StubFinder")
    if finder_cls is None or getattr(finder_cls, "_hh_patched",
                                     False):
        return
    finder_cls._hh_patched = True
    original = finder_cls.find_spec

    def find_spec(self, fullname, path=None, target=None):
        for top in ("hikka.", "heroku."):
            if fullname.startswith(top):
                rest = fullname[len(top):]
                if rest in _HH_KNOWN_SUBMODULES \
                        or rest.startswith("libraries."):
                    return original(self, fullname, path, target)
                return None
        return original(self, fullname, path, target)

    finder_cls.find_spec = find_spec
    # Relative imports resolve to rcub_modules.*: allow the
    # Hikka/Heroku-only submodules there too.
    known = getattr(finder_cls, "_RCUB_KNOWN", frozenset())
    finder_cls._RCUB_KNOWN = known | _HH_KNOWN_SUBMODULES


def _hh_patch_lifecycle():
    """Hikka lifecycle over the shim loader:

    * client_ready raising (incl. LoadError) rolls the module
      back: unloaded, commands gone, load reported failed -
      the shim logged and kept a half-initialized module live.
    * inline_ready() fires once after a successful lifecycle
      when the inline bot is already up.
    * unload cancels Module.create_task tasks and unregisters
      utils.atexit handlers owned by the instance before
      on_unload runs.
    * watcher tags only_messages/only_bots/no_bots, editable
      (fwd/sticker/via-bot excluded) and only_out/no_out/in_
      aliases are honored by dispatch."""
    if globals().get("_hh_lifecycle_patched"):
        return
    globals()["_hh_lifecycle_patched"] = True
    original_lifecycle = globals().get("_run_lifecycle")
    original_unload = globals().get("_unload_instance")
    original_watcher = globals().get("_watcher_passes")

    if original_unload is not None:
        async def unload_instance(instance, suspend=False):
            if instance is not None and not getattr(
                    instance, "_rcub_unloading", False):
                instance._unloading = True
                tasks = getattr(instance, "_managed_tasks",
                                None)
                if isinstance(tasks, set) and tasks:
                    current = asyncio.current_task()
                    pending = [t for t in list(tasks)
                               if t is not current
                               and not t.done()]
                    for task in pending:
                        task.cancel()
                    if pending:
                        await asyncio.wait(pending, timeout=5.0)
                    tasks.clear()
                _hh_unregister_atexit(instance)
            return await original_unload(
                instance, suspend=suspend)

        globals()["_unload_instance"] = unload_instance

    if original_lifecycle is not None:
        async def run_lifecycle(instance, stem, errors=None):
            own_errors = []
            try:
                result = await original_lifecycle(
                    instance, stem, own_errors)
            except asyncio.CancelledError:
                # Hotfix restart cancels lifecycle mid-RPC:
                # not a client_ready failure, keep the module.
                _log("[%s] lifecycle cancelled "
                     "(restart/timeout), module kept"
                     % getattr(instance, "name", stem))
                return True
            if errors is not None:
                errors.extend(own_errors)
            client_ready_failed = any(
                ": client_ready: " in entry
                for entry in own_errors)
            if client_ready_failed and result \
                    and isinstance(instance, HikkaModule):
                await globals()["_unload_instance"](instance)
                return False
            if result and not getattr(
                    instance, "_inline_ready_called", False):
                inline_ready = _subclass_method(
                    instance, "inline_ready")
                inline = getattr(instance, "inline", None)
                if inline_ready is not None and (
                        getattr(inline, "init_complete", False)
                        or getattr(_INLINE, "bot_username", None)
                        or getattr(_INLINE, "bot_id", None)):
                    instance._inline_ready_called = True
                    try:
                        await _maybe_await(inline_ready())
                    except Exception:
                        _log("[%s] inline_ready failed:\n%s" % (
                            getattr(instance, "name", stem),
                            traceback.format_exc()))
            return result

        globals()["_run_lifecycle"] = run_lifecycle

    if original_watcher is not None:
        def watcher_passes(event, tags):
            tags = dict(tags or {})
            if tags.pop("only_out", None):
                tags["out"] = True
            if tags.pop("no_out", None):
                tags["incoming"] = True
            if tags.pop("in_", None):
                tags["incoming"] = True
            if tags.get("only_messages") and getattr(
                    event, "action", None) is not None:
                return False
            sender = getattr(event, "sender", None)
            sender_is_bot = bool(getattr(sender, "bot", False))
            if tags.get("only_bots") and not sender_is_bot:
                return False
            if tags.get("no_bots") and sender_is_bot:
                return False
            if tags.get("editable") and (
                    getattr(event, "fwd_from", None)
                    or getattr(event, "sticker", None)
                    or getattr(event, "via_bot_id", None)):
                return False
            return original_watcher(event, tags)

        globals()["_watcher_passes"] = watcher_passes


def _hh_patch_shared(shared):
    if shared.get("_hh_patched"):
        return
    shared["_hh_patched"] = True
    _hh_patch_validator_base()
    _hh_patch_validator_docs()
    _hh_patch_exceptions()
    _hh_patch_infinite_loop()
    _hh_patch_database()
    _hh_patch_security()
    _hh_patch_client_proxy()
    _hh_patch_lifecycle()
    _hh_patch_inline_types()
    _hh_patch_inline_proxy()
    _hh_patch_main_translations()
    # SecurityChecker.groups resolves SecurityGroup from shim
    # globals at call time: point it at the NamedTuple facade.
    globals()["SecurityGroup"] = _HikkaSecurityGroup
    _hh_patch_utils_attrs()
    _hh_patch_module_class(HikkaModule)
    _hh_patch_module_class(Library)
    _hh_patch_strings()
    _hh_patch_build_strings()
    _hh_patch_allmodules(_AllModules)
    proxy_cls = globals().get("_ModuleAllModulesProxy")
    if proxy_cls is not None:
        _hh_patch_allmodules(proxy_cls, restrict_aliases=True)
    _hh_patch_stub_finder()
    # Later compats re-register rcub_modules.inline.utils
    # (relative imports); restore the dual-shape Hikka one there
    # so relative `from ..inline.utils import process_buttons`
    # works for every dialect.
    if not getattr(_make_module, "_hh_wrapped", False):
        original_make = _make_module

        def make_module(name, *args, **kwargs):
            module = original_make(name, *args, **kwargs)
            if name.endswith("._internal"):
                # Later compats re-register rcub_modules._internal
                # after hikka; relative `from .._internal import
                # redact/private_write/...` must keep working.
                for _key, _value in (
                        ("redact", _hh_redact),
                        ("register_secret", _hh_register_secret),
                        ("register_secrets", _hh_register_secrets),
                        ("private_write", _hh_private_write),
                        ("validate_url", _hh_validate_url),
                        ("fetch_text", _hh_fetch_text),
                        ("die", _hh_die),
                        ("get_startup_callback",
                         _hh_get_startup_callback),
                        ("print_banner", _hh_print_banner),
                        ("fw_protect", _hh_fw_protect),
                        ("restart", _hh_restart)):
                    if not hasattr(module, _key):
                        setattr(module, _key, _value)
            if name == "rcub_modules":
                _log_mod = sys.modules.get("rcub_modules.log")
                if _log_mod is not None:
                    module.log = _log_mod
            if name.endswith(".log") or name == "rcub_modules.log":
                # Later compats re-register rcub_modules.log;
                # relative `from ..log import HerokuException`
                # must keep working for every dialect.
                if not hasattr(module, "HerokuException"):
                    module.HerokuException = HerokuException
                if not hasattr(module, "HikkaException"):
                    module.HikkaException = HikkaException
                _parent = sys.modules.get(
                    name.rpartition(".")[0])
                if _parent is not None:
                    _parent.log = module
            if name == "rcub_modules.inline.utils":
                module.process_buttons = _hh_process_buttons
                module.generate_markup = _hh_generate_markup
                module.InlineMarkupBuilder = \
                    _InlineMarkupBuilder
                module.VALID_BUTTON_STYLES = {
                    "danger", "primary", "success"}
                module.sanitise_text = _hh_sanitise_text
                module.sanitize_text = _hh_sanitise_text
            return module

        make_module._hh_wrapped = True
        globals()["_make_module"] = make_module
    validators.RegExp = _HikkaRegExp
    validators.Series = _HikkaSeries
    validators.EntityLike = _HikkaEntityLike
    validators.Boolean = _HikkaBoolean
    validators.String = _HikkaString
    validators.MultiChoice = _HikkaMultiChoice
    validators.Hidden = _HikkaHidden
    validators.TelegramID = _HikkaTelegramID
    validators.Integer = _HikkaInteger
    validators.Float = _HikkaFloat
    validators.Choice = _HikkaChoice
    validators.Emoji = _HikkaEmoji
    globals()["EntityLike"] = _HikkaEntityLike
    globals()["Boolean"] = _HikkaBoolean
    globals()["String"] = _HikkaString
    globals()["MultiChoice"] = _HikkaMultiChoice
    globals()["Hidden"] = _HikkaHidden
    globals()["TelegramID"] = _HikkaTelegramID
    globals()["Integer"] = _HikkaInteger
    globals()["Float"] = _HikkaFloat
    globals()["Choice"] = _HikkaChoice
    globals()["Emoji"] = _HikkaEmoji
    # _register_top_package hardcodes the global RegExp into
    # every <top>.validators module; point it at the facade so
    # hikka/heroku/rcub_modules all get the Hikka signature.
    globals()["RegExp"] = _HikkaRegExp
    globals()["Series"] = _HikkaSeries

    loader_attrs, security_attrs, types_attrs = shared["_attrs"]
    loader_attrs.update({
        "ModuleConfig": _HikkaModuleConfig,
        "LibraryConfig": _HikkaLibraryConfig,
        "ConfigValue": _HikkaConfigValue,
        "SafeAllModulesProxy": SafeAllModulesProxy,
        "SafeClientProxy": SafeClientProxy,
        "SafeDatabaseProxy": SafeDatabaseProxy,
        "SafeInlineProxy": SafeInlineProxy,
        "Placeholder": _HikkaPlaceholder,
        "HerokuReplyMarkup": HerokuReplyMarkup,
        "load_module": _hh_load_module,
        "register_module": _hh_register_module,
        "get_module_hash": _hh_get_module_hash,
        "set_session_access_hashes": _hh_set_session_access_hashes,
        "command": _hh_wrap_decorator(hikka_command, "command"),
        "inline_handler": _hh_wrap_decorator(
            hikka_inline_handler, "inline_handler"),
        "callback_handler": _hh_wrap_decorator(
            hikka_callback_handler, "callback_handler"),
        "debug_method": _hh_wrap_decorator(
            hikka_debug_method, "debug_method"),
        "watcher": _hh_wrap_watcher(hikka_watcher),
        "placeholder": _hh_placeholder,
        # Upstream loader.__all__ surface that was missing:
        "Database": Database,
        "InlineManager": _InlineProxy,
        "SecurityGroup": _HikkaSecurityGroup,
        "InlineResults": InlineResults,
        "CacheRecordEntity": CacheRecordEntity,
        "CacheRecordPerms": CacheRecordPerms,
        "CacheRecordFullChannel": CacheRecordFullChannel,
        "CacheRecordFullUser": CacheRecordFullUser,
        "IMPORT_PIP_ALIASES": {
            "sklearn": "scikit-learn", "pil": "Pillow",
            "herokutl": "Heroku-TL-New",
            "markdown_it": "markdown-it-py"},
        "USER_INSTALL": "PIP_TARGET" not in os.environ
        and "VIRTUAL_ENV" not in os.environ,
        "VALID_APT_PACKAGES": re.compile(
            r"^\s*# ?(?:packages:|scope: apt)(?: ?)"
            r"((?:\S+ )*(?:\S+))\s*$", re.MULTILINE),
        "stop_placeholder": _hh_stop_placeholder,
        "JSONSerializable": _HH_TYPING["JSONSerializable"],
        "ListLike": _HH_TYPING["ListLike"],
        "Command": _HH_TYPING["Command"],
        # 2.4.26 audit additions.
        "HikkaReplyMarkup": HerokuReplyMarkup,
        "DragonModule": DragonModule,
        "InlineDownError": InlineDownError,
        "translatable_docstring": _hh_translatable_docstring,
        "en_keys": _HH_EN_KEYS,
        "ru_keys": _HH_RU_KEYS,
        "logger": _HikkaLogger("loader"),
        "MODULES_LANGPACKS_DIR": os.path.join(
            os.path.dirname(os.path.abspath(_DB_PATH)),
            "langpacks"),
        "MODULES_LANGPACKS_PATH": os.path.join(
            os.path.dirname(os.path.abspath(_DB_PATH)),
            "langpacks"),
    })
    security_attrs.update(_hh_security_module_attrs())
    security_attrs.setdefault("logger", _HikkaLogger("security"))
    for name in ("OWNER", "SUDO", "SUPPORT", "GROUP_OWNER",
                 "GROUP_ADMIN", "GROUP_MEMBER", "PM", "EVERYONE",
                 "ALL", "BITMAP", "DEFAULT_PERMISSIONS",
                 "PUBLIC_PERMISSIONS", "GROUP_ADMIN_ANY",
                 "GROUP_ADMIN_ADD_ADMINS",
                 "GROUP_ADMIN_CHANGE_INFO",
                 "GROUP_ADMIN_BAN_USERS",
                 "GROUP_ADMIN_DELETE_MESSAGES",
                 "GROUP_ADMIN_PIN_MESSAGES",
                 "GROUP_ADMIN_INVITE_USERS"):
        if name in security_attrs:
            loader_attrs[name] = security_attrs[name]
    types_attrs.update({
        "ModuleConfig": _HikkaModuleConfig,
        "LibraryConfig": _HikkaLibraryConfig,
        "ConfigValue": _HikkaConfigValue,
        "SafeAllModulesProxy": SafeAllModulesProxy,
        "SafeClientProxy": SafeClientProxy,
        "SafeDatabaseProxy": SafeDatabaseProxy,
        "SafeInlineProxy": SafeInlineProxy,
        "InlineProxy": SafeInlineProxy,
        "DbProxy": SafeDatabaseProxy,
        "HerokuReplyMarkup": HerokuReplyMarkup,
        "CacheRecord": CacheRecordEntity,
        "CacheRecordEntity": CacheRecordEntity,
        "CacheRecordPerms": CacheRecordPerms,
        "CacheRecordFullChannel": CacheRecordFullChannel,
        "CacheRecordFullUser": CacheRecordFullUser,
        "InlineResults": InlineResults,
        "SecurityGroup": _HikkaSecurityGroup,
        "JSONSerializable": _HH_TYPING["JSONSerializable"],
        "ListLike": _HH_TYPING["ListLike"],
        "Command": _HH_TYPING["Command"],
        "Database": Database,
        "Strings": _HikkaStrings,
        "HikkaReplyMarkup": HerokuReplyMarkup,
        "DragonModule": DragonModule,
        "InlineDownError": InlineDownError,
        "NestedPointerList": _NestedPointerList,
        "NestedPointerDict": _NestedPointerDict,
        "logger": _HikkaLogger("types"),
    })
    # validators surface additions (heroku/hikka validators.py).
    validators.ALLOWED_EMOJIS = set()
    validators.ConfigAllowedTypes = (tuple, list, str, int,
                                     bool, type(None))
    validators.LocalizedText = _LocalizedText
    validators.logger = _HikkaLogger("validators")


def _hh_inline_utils_attrs():
    return {
        "generate_markup": _hh_generate_markup,
        "process_buttons": _hh_process_buttons,
        "InlineMarkupBuilder": _InlineMarkupBuilder,
        "sanitise_text": _hh_sanitise_text,
        "sanitize_text": _hh_sanitise_text,
        "build_pagination": _INLINE.build_pagination,
        "check_inline_security": _INLINE.check_inline_security,
        "InlineUnit": InlineUnit,
        "VALID_BUTTON_STYLES": {"danger", "primary", "success"},
        "Utils": _InlineUtilsUnit,
        "HerokuReplyMarkup": HerokuReplyMarkup,
        "HikkaReplyMarkup": HerokuReplyMarkup,
        "TG_EMOJI_RE": re.compile(
            r"<emoji document_id=\d+>.*?</emoji>", re.DOTALL),
        "logger": _HikkaLogger("inline.utils"),
    }


class _DragonCompatRemoved(types.ModuleType):
    """hikka.compat.dragon after Dragon compat removal: import
    works (upstream tree), touching anything raises ImportError
    saying why, instead of a fake pyrogram surface."""

    def __getattr__(self, name):
        if name.startswith("_"):
            raise AttributeError(name)
        raise ImportError(
            "Dragon-Userbot compat was removed from RCUB: "
            "pyrogram modules no longer load (%s.%s)"
            % (self.__name__, name))


def _hh_register_extra_submodules(top, shared):
    """Honest submodules for one top (also mirrored under
    rcub_modules for relative imports)."""
    for prefix in (top, "rcub_modules"):
        if prefix == "rcub_modules" and top != "hikka":
            continue
        _make_module(prefix + ".libraries", package=True)
        _make_module(
            prefix + ".log",
            HerokuException=HerokuException,
            HikkaException=HikkaException,
            TelegramLogsHandler=_TelegramLogsHandler,
            getlines=_hh_log_getlines,
            override_text=_hh_log_override_text,
            init=_hh_log_init,
            old=_hh_log_getlines,
            COMMON_ERRORS=(),
            INTERNET_ERRORS=(),
            logger=_HikkaLogger(top))
        _make_module(prefix + ".strings", Strings=_HikkaStrings)
        _make_module(prefix + ".compat", package=True)
        _make_module(prefix + ".compat.geek",
                     compat=_hh_geek_compat)
        _make_module(prefix + ".geek", compat=_hh_geek_compat)
        _make_module(prefix + ".inline.utils",
                     **_hh_inline_utils_attrs())
        _make_module(
            prefix + ".inline.core",
            InlineManager=_InlineProxy,
            BotUpdateType=globals().get("BotUpdateType"),
            InlineMessage=InlineMessage, InlineCall=InlineCall,
            BotMessage=BotMessage,
            BotInlineCall=BotInlineCall,
            BotInlineMessage=BotInlineMessage,
            InlineQuery=InlineQuery, InlineUnit=InlineUnit,
            InlineResults=InlineResults)
        _make_module(
            prefix + ".database", Database=Database,
            PointerList=PointerList, PointerDict=PointerDict,
            NoAssetsChannel=NoAssetsChannel,
            NoContentChannel=NoContentChannel,
            BaseSerializingMiddlewareDict=
            _BaseSerializingMiddlewareDict,
            BaseSerializingMiddlewareList=
            _BaseSerializingMiddlewareList,
            NamedTupleMiddlewareDict=_NamedTupleMiddlewareDict,
            NamedTupleMiddlewareList=_NamedTupleMiddlewareList,
            NestedPointerDict=_NestedPointerDict,
            NestedPointerList=_NestedPointerList,
            logger=_HikkaLogger("database"))
        _make_module(
            prefix + ".dispatcher",
            SecurityManager=SecurityChecker,
            SecurityChecker=SecurityChecker)
        _make_module(
            prefix + ".pointers",
            PointerList=PointerList, PointerDict=PointerDict,
            BaseSerializingMiddlewareDict=
            _BaseSerializingMiddlewareDict,
            BaseSerializingMiddlewareList=
            _BaseSerializingMiddlewareList,
            NamedTupleMiddlewareDict=_NamedTupleMiddlewareDict,
            NamedTupleMiddlewareList=_NamedTupleMiddlewareList,
            NestedPointerDict=_NestedPointerDict,
            NestedPointerList=_NestedPointerList)
        _make_module(prefix + ".client",
                     CustomTelegramClient=SafeClientProxy,
                     TelegramClient=SafeClientProxy)
        _make_module(
            prefix + "._internal", package=True,
            fw_protect=_hh_fw_protect, restart=_hh_restart,
            redact=_hh_redact,
            register_secret=_hh_register_secret,
            register_secrets=_hh_register_secrets,
            private_write=_hh_private_write,
            validate_url=_hh_validate_url,
            fetch_text=_hh_fetch_text,
            die=_hh_die,
            get_startup_callback=_hh_get_startup_callback,
            print_banner=_hh_print_banner)
        _make_module(
            prefix + "._local_storage", package=True,
            RemoteStorage=_HikkaRemoteStorage,
            LocalStorage=_HikkaLocalStorage,
            MAX_FILESIZE=_HikkaLocalStorage.MAX_FILESIZE,
            MAX_TOTALSIZE=_HikkaLocalStorage.MAX_TOTALSIZE,
            logger=_HikkaLogger("_local_storage"))
        _make_module(prefix + ".tl_cache", package=True,
                     CustomTelegramClient=SafeClientProxy)
        _make_module(prefix + ".web", package=True,
                     Web=_HikkaWeb)
        _make_module(prefix + ".web.core", Web=_HikkaWeb)
        _make_module(prefix + ".web.debugger",
                     WebDebugger=_WebDebugger)
        # Dragon-Userbot compat was removed from RCUB: keep the
        # upstream module path importable, but any attribute
        # access fails honestly instead of faking a pyrogram
        # surface that is not there.
        _dragon_mod = _DragonCompatRemoved(prefix + ".compat.dragon")
        _dragon_mod.__file__ = "<rcub_sidecar %s>" % _dragon_mod.__name__
        _dragon_mod.__package__ = prefix + ".compat"
        sys.modules[_dragon_mod.__name__] = _dragon_mod
        _compat_pkg = sys.modules.get(prefix + ".compat")
        if _compat_pkg is not None:
            _compat_pkg.dragon = _dragon_mod
        _make_module(prefix + ".compat.pyroproxy",
                     PyroProxyClient=_PyroProxyClient)
        _make_module(prefix + ".inline.form",
                     Form=_InlineFormUnit, InlineUnit=InlineUnit,
                     logger=_HikkaLogger("inline.form"))
        _make_module(prefix + ".inline.gallery",
                     Gallery=_InlineGalleryUnit,
                     InlineUnit=InlineUnit,
                     logger=_HikkaLogger("inline.gallery"))
        _make_module(prefix + ".inline.list",
                     List=_InlineListUnit, InlineUnit=InlineUnit,
                     logger=_HikkaLogger("inline.list"))
        _make_module(prefix + ".inline.query_gallery",
                     QueryGallery=_InlineQueryGalleryUnit,
                     InlineUnit=InlineUnit,
                     logger=_HikkaLogger("inline.query_gallery"))
        _make_module(prefix + ".inline.events",
                     Events=_InlineEventsUnit,
                     InlineUnit=InlineUnit,
                     logger=_HikkaLogger("inline.events"))
        _make_module(prefix + ".inline.bot_pm",
                     BotPM=_InlineBotPMUnit,
                     InlineUnit=InlineUnit,
                     logger=_HikkaLogger("inline.bot_pm"))
        _make_module(
            prefix + ".inline.token_obtainment",
            TokenObtainment=_InlineTokenObtainmentUnit,
            InlineUnit=InlineUnit,
            logger=_HikkaLogger("inline.token_obtainment"))
        version_mod = sys.modules.get(prefix + ".version")
        if version_mod is not None:
            if not hasattr(version_mod, "NO_GIT"):
                version_mod.NO_GIT = True
            if not hasattr(version_mod, "check_branch"):
                async def _check_branch(*args, **kwargs):
                    return None
                version_mod.check_branch = _check_branch
        inline_types = sys.modules.get(prefix + ".inline.types")
        if inline_types is not None:
            inline_types.HerokuReplyMarkup = HerokuReplyMarkup
            inline_types.HikkaReplyMarkup = HerokuReplyMarkup
        main_mod = sys.modules.get(prefix + ".main")
        if main_mod is None:
            main_mod = _make_module(prefix + ".main",
                                    **_main_attrs(prefix))
        # _main_attrs wrapper already carries heroku/hikka/ready;
        # keep the same state object across tops.
        state = getattr(main_mod, "heroku", None)
        if state is not None:
            main_mod.hikka = state
            main_mod.ready = state.ready
    package = sys.modules.get(top)
    if package is not None:
        package.__version__ = _VERSION_TUPLE
        for child in ("libraries", "log", "strings", "compat",
                      "geek", "database", "pointers", "client",
                      "_internal", "_local_storage", "tl_cache",
                      "web"):
            setattr(package, child,
                    sys.modules.get("%s.%s" % (top, child)))
    inline_mod = sys.modules.get(top + ".inline")
    if inline_mod is not None:
        inline_mod.utils = sys.modules.get(top + ".inline.utils")
        inline_mod.core = sys.modules.get(top + ".inline.core")
        inline_mod.types = sys.modules.get(top + ".inline.types")
        for child in ("form", "gallery", "list", "query_gallery",
                      "events", "bot_pm", "token_obtainment"):
            setattr(inline_mod, child,
                    sys.modules.get("%s.inline.%s" % (top, child)))
        compat_mod = sys.modules.get(top + ".compat")
        if compat_mod is not None:
            compat_mod.dragon = sys.modules.get(
                top + ".compat.dragon")
            compat_mod.pyroproxy = sys.modules.get(
                top + ".compat.pyroproxy")
    loader_mod = sys.modules.get(top + ".loader")
    if loader_mod is not None:
        # loader.main/inline/translations/validators are real
        # module objects upstream, not namespaces.
        for child in ("main", "inline", "translations",
                      "validators"):
            module = sys.modules.get("%s.%s" % (top, child))
            if module is not None:
                setattr(loader_mod, child, module)
        # Later tops (rcub_modules relative imports) inherit
        # these through shared loader_attrs.
        loader_attrs = shared["_attrs"][0]
        for child in ("main", "inline", "translations",
                      "validators"):
            module = sys.modules.get("%s.%s" % (top, child))
            if module is not None:
                loader_attrs[child] = module


def _hh_alias_ftg():
    """ftg/tgcalls -> herokutl (original fake_package aliases)."""
    for alias in ("ftg", "tgcalls"):
        if alias in sys.modules:
            continue
        target = sys.modules.get("herokutl")
        if target is not None:
            sys.modules[alias] = target
        for name, module in list(sys.modules.items()):
            if name.startswith("herokutl."):
                sys.modules.setdefault(
                    alias + name[len("herokutl"):], module)


def register_hikka_compat(shared):
    _hh_patch_shared(shared)
    _register_top_package("hikka", shared)
    _hh_register_extra_submodules("hikka", shared)
    _hh_finish_surface("hikka")
    _hh_finish_surface("rcub_modules")
    _hh_alias_ftg()


# ---------------------------------------------------------------------------
# Completion pass: module-level names upstream core/public modules
# import that only existed on facade classes or not at all.
# validators.ALLOWED_EMOJIS/ConfigAllowedTypes/LocalizedText were
# set on the `validators` facade class, but upstream they live on
# the validators *module* (`from ..validators import ...`), so the
# import failed. Same class of gap for types.wrap/syncwrap,
# utils.parser, translations.yaml, log.rotating_handler,
# main.raise_auth/run_config, tl_cache.hashable/logger,
# inline.form.Placeholder/VERIFICATION_EMOJIES,
# inline.gallery.ListGalleryHelper, inline.core/types.logger and
# compat.pyroproxy.PROXY/PYRO_ERRORS/REVERSED_PROXY/logger.
# ---------------------------------------------------------------------------

class _FormPlaceholder:
    """inline.form.Placeholder marker (upstream empty class)."""


_VERIFICATION_EMOJIES = list(
    "👨‍🏫👩‍🏫👨‍🎤🧑‍🎤👩‍🎤👨‍🎓👩‍🎓👩‍🍳👩‍🌾👩‍⚕️🕵️‍♀️💂‍♀️👷‍♂️👮‍♂️👴🧑‍🦳👩‍🦳👱‍♀️👩‍🦰👨‍🦱👩‍⚖️🧙‍♂️🧝‍♀️🧛‍♀️"
    "🎅🧚‍♂️🙆‍♀️🙍‍♂️👩‍👦🧶🪢🪡🧵🩲👖👕👚🦺👗👙🩱👘🥻🩴🥿🧦🥾👟👞"
    "👢👡👠🪖👑💍👝👛👜💼🌂🥽🕶👓🧳🎒🐶🐱🐭🐹🐰🦊🐻🐷🐮"
    "🦁🐯🐨🐻‍❄️🐼🐽🐸🐵🙈🙉🙊🐒🦆🐥🐣🐤🐦🐧🐔🦅🦉🦇🐺🐗🐴"
    "🦄🐜🐞🐌🦋🐛🪱🐝🪰🪲🪳🦟🦗🕷🕸🐙🦕🦖🦎🐍🐢🦂🦑🦐🦞"
    "🦀🐡🐠🐟🐅🐊🦭🦈🐋🐳🐬🐆🦓🦍🦧🦣🐘🦛🐃🦬🦘🦒🐫🐪🦏"
    "🐂🐄🐎🐖🐏🐑🦙🐈🐕‍🦺🦮🐩🐕🦌🐐🐈‍⬛🪶🐓🦃🦤🦚🦜🦡🦨🦝🐇"
    "🕊🦩🦢🦫🦦🦥🐁🐀🐿🦔🌳🌲🌵🐲🐉🐾🎋🍂🍁🍄🐚🌾🪨💐🌷"
    "🥀🌺🌸🌻🌞🌜🌘🌗🌎🪐💫⭐️✨⚡️☄️💥☀️🌪🔥🌈🌤⛅️❄️⛄️🌊"
    "☂️🍏🍎🍐🍊🍋🍌🍉🥭🍑🍒🍈🫐🍓🍇🍍🥥🥝🍅🥑🥦🧔‍♂️"
)


class _ListGalleryHelper:
    """inline.gallery.ListGalleryHelper: cyclic list callable."""

    def __init__(self, lst):
        self.lst = lst
        self._current_index = -1

    def __call__(self):
        self._current_index += 1
        return self.lst[self._current_index % len(self.lst)]

    def by_index(self, index):
        return self.lst[index % len(self.lst)]


async def _hh_types_wrap(func):
    """types.wrap: await func(), suppress any exception -> None."""
    try:
        return await func()
    except Exception:
        return None


def _hh_types_syncwrap(func):
    """types.syncwrap: call func(), suppress any exception."""
    try:
        return func()
    except Exception:
        return None


def _hh_hashable(value):
    try:
        hash(value)
    except TypeError:
        return False
    return True


def _hh_raise_auth():
    """main.raise_auth: upstream raises InteractiveAuthRequired."""
    raise _InteractiveAuthRequired()


def _hh_run_config():
    """main.run_config: configurator is Rust-owned in RCUB."""
    raise NotImplementedError(
        "main.run_config: the configurator is owned by the RCUB "
        "kernel; edit config.json / use the web panel instead")


def _hh_allowed_emojis():
    """validators.ALLOWED_EMOJIS: upstream builds it from the
    emoji unicode dict; approximate with the verification set
    plus common emoji ranges present in module configs. The
    Emoji validator itself does not consult this set in RCUB."""
    return set(_VERIFICATION_EMOJIES)


def _hh_finish_surface(prefix):
    """Attach the completion-pass names to one registered top
    (hikka / rcub_modules; heroku aliases the same objects)."""
    def _set(mod_name, **attrs):
        mod = sys.modules.get(mod_name)
        if mod is None:
            return
        for key, value in attrs.items():
            if not hasattr(mod, key):
                setattr(mod, key, value)

    _set(prefix + ".validators",
         ALLOWED_EMOJIS=_hh_allowed_emojis(),
         ConfigAllowedTypes=(tuple, list, str, int, bool,
                             type(None)),
         LocalizedText=_LocalizedText,
         logger=_HikkaLogger("validators"))
    _set(prefix + ".types", wrap=_hh_types_wrap,
         syncwrap=_hh_types_syncwrap,
         logger=_HikkaLogger("types"))
    _set(prefix + ".utils", parser="html",
         logger=_HikkaLogger("utils"))
    # translations.yaml upstream is the yaml module re-export.
    try:
        import yaml as _yaml
    except Exception:
        _yaml = None
    if _yaml is not None:
        _set(prefix + ".translations", yaml=_yaml)
    _set(prefix + ".log", rotating_handler=None)
    _set(prefix + ".main", raise_auth=_hh_raise_auth,
         run_config=_hh_run_config)
    _set(prefix + ".tl_cache", hashable=_hh_hashable,
         logger=_HikkaLogger("tl_cache"))
    _set(prefix + ".inline.form", Placeholder=_FormPlaceholder,
         VERIFICATION_EMOJIES=list(_VERIFICATION_EMOJIES))
    _set(prefix + ".inline.gallery",
         ListGalleryHelper=_ListGalleryHelper)
    _set(prefix + ".inline.core", logger=_HikkaLogger("inline.core"))
    _set(prefix + ".inline.types",
         logger=_HikkaLogger("inline.types"))
    # pyroproxy maps are empty: RCUB has no pyrogram raw layer
    # (Dragon compat removed); PyroProxyClient stays the honest
    # entry point and raises on use.
    _set(prefix + ".compat.pyroproxy", PROXY={}, REVERSED_PROXY={},
         PYRO_ERRORS={}, logger=_HikkaLogger("compat.pyroproxy"))
