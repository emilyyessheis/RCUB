# Elys compat registration (loaded last).

def register_elys_compat(shared):
    _register_top_package("elys", shared)
    loader_mod = shared["elys.loader"]
    utils_mod = shared["elys.utils"]
    inline_mod = shared["elys.inline"]
    package = sys.modules["elys"]

    # --- pointers / database ---
    pointers = _pointer_classes()
    pointers_mod = _make_module("elys.pointers", **pointers)
    no_assets, no_content = _attach_db_asset_methods()
    elys_db = _elys_database_class()
    database_mod = _make_module(
        "elys.database", Database=elys_db,
        PointerDict=PointerDict, PointerList=PointerList,
        PointerTuple=pointers["PointerTuple"],
        NestedPointerDict=pointers["NestedPointerDict"],
        NestedPointerList=pointers["NestedPointerList"],
        BaseSerializingMiddlewareDict=pointers[
            "BaseSerializingMiddlewareDict"],
        BaseSerializingMiddlewareList=pointers[
            "BaseSerializingMiddlewareList"],
        NamedTupleMiddlewareDict=pointers[
            "NamedTupleMiddlewareDict"],
        NamedTupleMiddlewareList=pointers[
            "NamedTupleMiddlewareList"],
        NoAssetsChannel=no_assets, NoContentChannel=no_content,
        db=_DB)
    loader_mod.Database = elys_db

    # --- inline subpackages: real mixin surface, not stubs ---
    (Form, Gallery, List, QueryGallery, Events, InlineUtils,
     BotPM, TokenObtainment, ListGalleryHelper,
     InlineManager) = _elys_inline_classes()
    inline_types = _make_module(
        "elys.inline.types",
        InlineCall=InlineCall, InlineMessage=InlineMessage,
        BotMessage=BotMessage, BotInlineCall=BotInlineCall,
        BotInlineMessage=BotInlineMessage,
        InlineQuery=InlineQuery, InlineUnit=InlineUnit,
        InlineResults=InlineResults,
        ElysReplyMarkup=ElysReplyMarkup)
    inline_core = _make_module(
        "elys.inline.core", InlineManager=InlineManager,
        BotUpdateType=BOT_UPDATE_TYPES, Form=Form, Gallery=Gallery,
        List=List, Events=Events, Utils=InlineUtils, BotPM=BotPM,
        TokenObtainment=TokenObtainment,
        register_bot_update_handler=_register_bot_update_handler,
        unregister_bot_update_handler=_unregister_bot_update_handler)
    inline_form = _make_module(
        "elys.inline.form", Form=Form, InlineMessage=InlineMessage,
        InlineUnit=InlineUnit, ElysReplyMarkup=ElysReplyMarkup)
    inline_gallery = _make_module(
        "elys.inline.gallery", Gallery=Gallery,
        ListGalleryHelper=ListGalleryHelper,
        InlineMessage=InlineMessage,
        InlineUnit=InlineUnit, ElysReplyMarkup=ElysReplyMarkup)
    inline_list = _make_module(
        "elys.inline.list", List=List, InlineMessage=InlineMessage,
        InlineUnit=InlineUnit, ElysReplyMarkup=ElysReplyMarkup)
    inline_events = _make_module(
        "elys.inline.events", Events=Events, InlineCall=InlineCall,
        BotInlineCall=BotInlineCall, InlineQuery=InlineQuery,
        InlineUnit=InlineUnit)
    inline_query_gallery = _make_module(
        "elys.inline.query_gallery", QueryGallery=QueryGallery,
        Gallery=Gallery)
    inline_utils = _make_module(
        "elys.inline.utils", **{**_UTILS_ATTRS,
        "Utils": InlineUtils,
        "generate_markup": _INLINE.generate_markup,
        "process_buttons": _INLINE.generate_markup,
        "sanitise_text": _INLINE.sanitise_text,
        "build_pagination": _INLINE.build_pagination,
        "check_inline_security": _INLINE.check_inline_security,
        "InlineCall": InlineCall, "InlineUnit": InlineUnit,
        "ElysReplyMarkup": ElysReplyMarkup})
    inline_bot_pm = _make_module(
        "elys.inline.bot_pm", BotPM=BotPM, InlineUnit=InlineUnit)
    inline_token = _make_module(
        "elys.inline.token_obtainment",
        TokenObtainment=TokenObtainment, InlineUnit=InlineUnit)
    inline_tl = _make_module(
        "elys.inline.tl", **_inline_tl_attrs())
    inline_screens = _make_module(
        "elys.inline.screens", Screen=Screen,
        InlineCall=InlineCall, InlineMessage=InlineMessage)
    inline_manager = _make_module(
        "elys.inline.manager", InlineManager=InlineManager,
        Form=Form, Gallery=Gallery, List=List, Events=Events,
        Utils=InlineUtils, BotPM=BotPM)
    for name, mod in (("types", inline_types), ("core", inline_core),
                      ("form", inline_form),
                      ("gallery", inline_gallery),
                      ("list", inline_list), ("events", inline_events),
                      ("query_gallery", inline_query_gallery),
                      ("utils", inline_utils),
                      ("bot_pm", inline_bot_pm),
                      ("token_obtainment", inline_token),
                      ("tl", inline_tl), ("screens", inline_screens),
                      ("manager", inline_manager)):
        setattr(inline_mod, name, mod)
    inline_mod.InlineManager = InlineManager
    inline_mod.Form = Form
    inline_mod.Gallery = Gallery
    inline_mod.List = List
    inline_mod.Events = Events
    inline_mod.BotPM = BotPM
    inline_mod.register_bot_update_handler = \
        _register_bot_update_handler
    inline_mod.unregister_bot_update_handler = \
        _unregister_bot_update_handler
    loader_mod.InlineManager = InlineManager

    # --- utils submodules (elys/utils/*.py __all__ subsets) ---
    utils_sub = {}
    for sub, names in _UTILS_SUBMODULES.items():
        attrs = {n: _UTILS_ATTRS[n] for n in names
                 if n in _UTILS_ATTRS}
        if sub == "elys":
            attrs["version"] = ELYS_VERSION
            attrs["get_version_raw"] = lambda: ".".join(
                map(str, ELYS_VERSION))
        if sub == "rich":
            attrs["rich_message_to_html"] = _rich_message_to_html
            attrs["install_rich_message_support"] = \
                lambda *a, **k: True
        mod = _make_module("elys.utils." + sub, **attrs)
        utils_sub[sub] = mod
        setattr(utils_mod, sub, mod)
    utils_mod.rich_message_to_html = _rich_message_to_html
    utils_mod.get_version_raw = lambda: ".".join(map(str, ELYS_VERSION))

    # --- emojis / log / libraries / modules ---
    emojis_attrs = _elys_emojis_attrs()
    emojis_mod = _make_module("elys.emojis", **emojis_attrs)
    log_mod = _make_module(
        "elys.log", ElysException=_ElysException,
        TelegramLogsHandler=_ElysTelegramLogsHandler,
        getlines=_elys_getlines, override_text=_elys_override_text,
        init=_elys_log_init,
        logger=logging.getLogger("elys.log"))
    libraries_mod = _make_module("elys.libraries", package=True)
    modules_mod = _make_module(
        "elys.modules", package=True, allmodules=_ALLMODULES,
        modules=_ALLMODULES.modules, lookup=_ALLMODULES.lookup)

    # --- known tree: real facades / honest raisers ---
    internal_mod = _make_module(
        "elys._internal", **_internal_attrs())
    LocalStorage, RemoteStorage = _local_storage_classes()
    local_storage_mod = _make_module(
        "elys._local_storage", LocalStorage=LocalStorage,
        RemoteStorage=RemoteStorage,
        MAX_FILESIZE=LocalStorage.MAX_FILESIZE,
        MAX_TOTALSIZE=LocalStorage.MAX_TOTALSIZE)
    client_cls, hashable = _tl_cache_classes()
    tl_cache_mod = _make_module(
        "elys.tl_cache", CustomTelegramClient=client_cls,
        hashable=hashable, client=_CLIENT)
    dispatcher_mod = _make_module(
        "elys.dispatcher", CommandDispatcher=_dispatcher_class())
    configurator_mod = _make_module(
        "elys.configurator", **_configurator_attrs())
    qr_mod = _make_module("elys.qr", **_qr_attrs())
    secure_mod = _make_module("elys.secure", package=True)
    secure_customtl = _make_module(
        "elys.secure.customtl",
        MTProtoState=_honest_raiser(
            "elys.secure.customtl.MTProtoState",
            "MTProto transport is Rust-owned"),
        ConnectionTcpFull=_honest_raiser(
            "elys.secure.customtl.ConnectionTcpFull",
            "MTProto transport is Rust-owned"))
    secure_patcher = _make_module(
        "elys.secure.patcher",
        patch=_honest_raiser(
            "elys.secure.patcher.patch",
            "MTProto transport is Rust-owned"))
    secure_mod.customtl = secure_customtl
    secure_mod.patcher = secure_patcher
    mcub_compat_mod = _make_module(
        "elys.mcub_compat", package=True, **_mcub_compat_attrs())
    types_mod = sys.modules["elys.types"]
    _types_mod = _make_module(
        "elys._types",
        **{key: value for key, value in vars(types_mod).items()
           if not key.startswith("__")})
    langpacks_mod = _make_module("elys.langpacks", package=True)

    # --- translations identity (upstream aliases/fmt) ---
    translations_mod = sys.modules["elys.translations"]
    translations_mod.SUPPORTED_LANGUAGES = {
        "en": "🇬🇧 English", "ru": "🇷🇺 Русский",
        "uk": "🇺🇦 Український", "de": "🇩🇪 Deutsch",
        "ja": "🇯🇵 日本語"}
    translations_mod.LANGUAGE_ALIASES = {"ua": "uk", "jp": "ja"}
    translations_mod.LANGUAGE_COMPAT_ALIASES = {
        "uk": ("ua",), "ja": ("jp",)}
    translations_mod.MEME_LANGUAGES = {
        "leet": "🏴‍☠️ 1337", "uwu": "🏴‍☠️ UwU",
        "tiktok": "🏴‍☠️ TikTokKid", "neofit": "🏴‍☠️ Neofit",
        "lust": "🫠 Похоть"}

    def _normalize_language_elys(language):
        return translations_mod.LANGUAGE_ALIASES.get(
            language, language)

    def _normalize_language_token(language):
        return language if _UTILS_ATTRS["check_url"](language) \
            else _normalize_language_elys(language)

    def _iter_language_codes(language):
        if _UTILS_ATTRS["check_url"](language):
            yield language
            return
        language = _normalize_language_elys(language)
        yield language
        yield from translations_mod.LANGUAGE_COMPAT_ALIASES.get(
            language, ())

    def _get_language_pack_path(language):
        base = pathlib.Path(os.path.dirname(
            os.path.abspath(_DB_PATH))) / "langpacks"
        for code in _iter_language_codes(language):
            for suffix in (".json", ".yml"):
                path = base / (code + suffix)
                if path.exists():
                    return path
        return None

    def _fmt(text, kwargs=None, **extra):
        values = dict(kwargs or {})
        values.update(extra)
        result = str(text)
        for key, value in values.items():
            if "{%s}" % key in result:
                result = result.replace(
                    "{%s}" % key, str(value))
        return emojis_attrs["render_emojis"](result)

    translations_mod.normalize_language = _normalize_language_elys
    translations_mod.normalize_language_token = \
        _normalize_language_token
    translations_mod.iter_language_codes = _iter_language_codes
    translations_mod.get_language_pack_path = \
        _get_language_pack_path
    translations_mod.fmt = _fmt

    # --- version / main identity ---
    version_mod = sys.modules["elys.version"]
    version_mod.__version__ = ELYS_VERSION
    version_mod.version = ELYS_VERSION
    version_mod.branch = "master"
    version_mod.get_branch = lambda: "master"
    version_mod.NO_GIT = True
    main_mod = sys.modules["elys.main"]
    base_dir = os.path.dirname(os.path.abspath(_DB_PATH))
    main_mod.BASE_DIR = base_dir
    main_mod.BASE_PATH = pathlib.Path(base_dir)
    main_mod.CONFIG_PATH = pathlib.Path(base_dir) / "config.json"
    main_mod.SESSIONS_DIR = os.path.join(base_dir, "sessions")
    main_mod.LATIN_MOCK = [
        "Amor", "Arbor", "Astra", "Aurum", "Bellum", "Caelum",
        "Calor", "Candor", "Carpe", "Celer", "Certo", "Cibus",
        "Civis", "Clemens", "Coetus", "Cogito", "Conexus",
        "Consilium", "Cresco", "Cura", "Cursus", "Decus",
        "Deus", "Dies", "Digitus", "Discipulus", "Dominus",
        "Donum", "Dulcis", "Durus", "Elementum", "Emendo",
        "Ensis", "Equus", "Espero", "Fidelis", "Fides",
        "Finis", "Flamma", "Flos", "Fortis", "Frater", "Fuga",
        "Fulgeo", "Genius", "Gloria", "Gratia", "Gravis",
        "Habitus", "Honor", "Hora", "Ignis", "Imago",
        "Imperium", "Inceptum", "Infinitus", "Ingenium",
        "Initium", "Intra", "Iunctus", "Iustitia", "Labor",
        "Laurus", "Lectus", "Legio", "Liberi", "Libertas",
        "Lumen", "Lux", "Magister", "Magnus", "Manus",
        "Memoria", "Mens", "Mors", "Mundo", "Natura",
        "Nexus", "Nobilis", "Nomen", "Novus", "Nox",
        "Oculus", "Omnis", "Opus", "Orbis", "Ordo", "Os",
        "Pax", "Perpetuus", "Persona", "Petra", "Pietas",
    ]
    main_mod.__version__ = ELYS_VERSION

    class SuperList(list):
        pass

    class InteractiveAuthRequired(Exception):
        pass

    main_mod.SuperList = SuperList
    main_mod.InteractiveAuthRequired = InteractiveAuthRequired
    main_mod.parse_arguments = lambda: {}
    main_mod.arguments = {}
    main_mod.clients = [_CLIENT]
    main_mod.sessions = []
    elys_ns = getattr(main_mod, "elys", None)
    if elys_ns is not None:
        elys_ns.clients = [_CLIENT]
        elys_ns.sessions = []
        if not hasattr(elys_ns, "arguments"):
            elys_ns.arguments = {}
    package.__version__ = ELYS_VERSION
    for name, mod in (("database", database_mod),
                      ("emojis", emojis_mod),
                      ("pointers", pointers_mod), ("log", log_mod),
                      ("libraries", libraries_mod),
                      ("modules", modules_mod),
                      ("_internal", internal_mod),
                      ("_local_storage", local_storage_mod),
                      ("_types", _types_mod),
                      ("tl_cache", tl_cache_mod),
                      ("dispatcher", dispatcher_mod),
                      ("configurator", configurator_mod),
                      ("qr", qr_mod), ("secure", secure_mod),
                      ("mcub_compat", mcub_compat_mod),
                      ("langpacks", langpacks_mod)):
        setattr(package, name, mod)

    # --- relative-import mirrors: rcub_modules.* is where
    # `from .. import X` / `from ..inline.form import Form` land.
    # mcub compat (loaded after elys) re-registers the generic
    # loader/utils/security/validators/types/inline/translations/
    # main/version names, so only mirror the elys-only ones it
    # does not overwrite. Same module objects, not copies. ---
    mirrors = {
        "rcub_modules.database": database_mod,
        "rcub_modules.emojis": emojis_mod,
        "rcub_modules.pointers": pointers_mod,
        "rcub_modules.log": log_mod,
        "rcub_modules.libraries": libraries_mod,
        "rcub_modules.modules": modules_mod,
        "rcub_modules._internal": internal_mod,
        "rcub_modules._local_storage": local_storage_mod,
        "rcub_modules._types": _types_mod,
        "rcub_modules.tl_cache": tl_cache_mod,
        "rcub_modules.dispatcher": dispatcher_mod,
        "rcub_modules.configurator": configurator_mod,
        "rcub_modules.qr": qr_mod,
        "rcub_modules.secure": secure_mod,
        "rcub_modules.secure.customtl": secure_customtl,
        "rcub_modules.secure.patcher": secure_patcher,
        "rcub_modules.mcub_compat": mcub_compat_mod,
        "rcub_modules.langpacks": langpacks_mod,
        "rcub_modules.inline.core": inline_core,
        "rcub_modules.inline.form": inline_form,
        "rcub_modules.inline.gallery": inline_gallery,
        "rcub_modules.inline.list": inline_list,
        "rcub_modules.inline.events": inline_events,
        "rcub_modules.inline.query_gallery": inline_query_gallery,
        "rcub_modules.inline.utils": inline_utils,
        "rcub_modules.inline.bot_pm": inline_bot_pm,
        "rcub_modules.inline.token_obtainment": inline_token,
        "rcub_modules.inline.tl": inline_tl,
        "rcub_modules.inline.screens": inline_screens,
        "rcub_modules.inline.manager": inline_manager,
    }
    for sub, mod in utils_sub.items():
        mirrors["rcub_modules.utils." + sub] = mod
    for name, mod in mirrors.items():
        sys.modules[name] = mod
        parent_name, _, child = name.rpartition(".")
        parent = sys.modules.get(parent_name)
        if parent is not None:
            setattr(parent, child, mod)
    shared["elys.database"] = database_mod
    shared["elys.inline.types"] = inline_types
    shared["elys.emojis"] = emojis_mod
    shared["elys.pointers"] = pointers_mod
    shared["elys.log"] = log_mod
    _elys_surface_fill()
