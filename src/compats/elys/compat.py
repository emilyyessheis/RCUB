# Elys compat (ZavozDevs/Elys, elys v0.1.1): elys.* packages,
# inline manager surface and relative-import mirrors.
# Upstream module patterns (elys/modules/*.py):
#   from .. import loader, utils[, main, security, translations,
#                     version, emojis]
#   from ..inline.types import InlineCall / BotInlineCall /
#                     BotInlineMessage / InlineMessage
#   from ..types import ElysReplyMarkup
#   from ..security import DEFAULT_PERMISSIONS, SecurityGroup, ...
#   from ..loader import LOADED_MODULES_PATH
#   from ..version import __version__
#   from ..utils.rich import rich_message_to_html
#   import elystl / from elystl.tl.types import Message
# Relative imports resolve to rcub_modules.* (sidecar loads user
# modules as rcub_modules.loaded.<stem>), so every elys-only
# submodule is mirrored there as the SAME module object.


def _elys_database_class():
    """elys.database.Database(client) upstream is a dict subclass
    with get(owner, key, default)/set(owner, key, value)/
    pointer(owner, key, default) over the userbot db. The sidecar
    Database already has exactly that API over the persisted
    .rcub_db.json; constructing elys Database must return that
    singleton, never a throwaway stub (silent data loss)."""
    class ElysDatabase(Database):
        def __new__(cls, *args, **kwargs):
            return _DB

    ElysDatabase.__name__ = "Database"
    ElysDatabase.__qualname__ = "Database"
    return ElysDatabase


def _elys_inline_classes():
    """elys.inline.{core,form,gallery,list,events,utils} upstream
    are mixin classes of InlineManager (Form/Gallery/List/Events/
    Utils), not standalone senders: the real surface is
    self.inline.form/gallery/list/generate_markup/... on the
    _InlineProxy singleton. Export those mixins bound to it so
    `from elys.inline.form import Form` gives working methods
    instead of a stub class whose calls silently do nothing."""
    proxy = _INLINE

    class Form:
        form = staticmethod(proxy.form)

    class Gallery:
        gallery = staticmethod(proxy.gallery)

    class List:
        list = staticmethod(proxy.list)

    class QueryGallery:
        query_gallery = staticmethod(proxy.query_gallery)
        gallery = staticmethod(proxy.gallery)

    class Events:
        pass

    class Utils:
        generate_markup = staticmethod(proxy.generate_markup)
        sanitise_text = staticmethod(proxy.sanitise_text)
        sanitize_text = staticmethod(proxy.sanitise_text)
        build_pagination = staticmethod(proxy.build_pagination)
        check_inline_security = staticmethod(
            proxy.check_inline_security)

    class InlineManager:
        """Upstream InlineManager(client, db, allmodules); here the
        singleton proxy is the manager, construction returns it."""
        def __new__(cls, *args, **kwargs):
            return proxy

    return Form, Gallery, List, QueryGallery, Events, Utils, \
        InlineManager


def _elys_emojis_attrs():
    """elys.emojis: render_emojis expands :name: placeholders from
    a registry RCUB does not ship; identity + emoji-tag strip is
    the honest subset (sanitise_text relies on the strip)."""
    def render_emojis(text, *args, **kwargs):
        return re.sub(r"</?emoji[^>]*>", "", str(text))

    def clean_emojis(text, *args, **kwargs):
        return _utils_remove_emoji(render_emojis(text))

    def get_emoji(name, *args, **kwargs):
        return ""

    def format_custom_emoji(emoji_id, text="", *args, **kwargs):
        return '<tg-emoji emoji-id="%s">%s</tg-emoji>' % (
            emoji_id, text or "🙂")

    class _EmojiAccessor:
        def __getattr__(self, name):
            return ""

        def __getitem__(self, name):
            return ""

    return {
        "render_emojis": render_emojis,
        "clean_emojis": clean_emojis,
        "get_emoji": get_emoji,
        "format_custom_emoji": format_custom_emoji,
        "convert_to_alt_emoji": lambda t, *a, **k: str(t),
        "convert_to_tg_emoji": lambda t, *a, **k: str(t),
        "set_alt_emoji_format": lambda enabled=True: None,
        "is_alt_emoji_format": lambda: False,
        "emoji": _EmojiAccessor(),
        "emojis": _EmojiAccessor(),
    }


def register_elys_compat(shared):
    _register_top_package("elys", shared)
    loader_mod = shared["elys.loader"]
    utils_mod = shared["elys.utils"]
    inline_mod = shared["elys.inline"]

    # --- database: real facade over the persisted sidecar db ---
    elys_db = _elys_database_class()
    database_mod = _make_module(
        "elys.database", Database=elys_db,
        PointerDict=PointerDict, PointerList=PointerList,
        BaseSerializingMiddlewareDict=PointerDict,
        BaseSerializingMiddlewareList=PointerList,
        NamedTupleMiddlewareDict=PointerDict,
        NamedTupleMiddlewareList=PointerList,
        NoAssetsChannel=type("NoAssetsChannel", (Exception,), {}),
        NoContentChannel=type("NoContentChannel", (Exception,), {}),
        db=_DB)
    loader_mod.Database = elys_db

    # --- inline subpackages: real mixin surface, not stubs ---
    Form, Gallery, List, QueryGallery, Events, InlineUtils, \
        InlineManager = _elys_inline_classes()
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
        List=List, Events=Events, Utils=InlineUtils)
    inline_form = _make_module(
        "elys.inline.form", Form=Form, InlineMessage=InlineMessage,
        InlineUnit=InlineUnit, ElysReplyMarkup=ElysReplyMarkup)
    inline_gallery = _make_module(
        "elys.inline.gallery", Gallery=Gallery,
        ListGalleryHelper=Gallery, InlineMessage=InlineMessage,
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
    for name, mod in (("types", inline_types), ("core", inline_core),
                      ("form", inline_form),
                      ("gallery", inline_gallery),
                      ("list", inline_list), ("events", inline_events),
                      ("query_gallery", inline_query_gallery),
                      ("utils", inline_utils)):
        setattr(inline_mod, name, mod)
    inline_mod.InlineManager = InlineManager
    inline_mod.Form = Form
    inline_mod.Gallery = Gallery
    inline_mod.List = List
    loader_mod.InlineManager = InlineManager

    # --- utils submodules (elys/utils/*.py __all__ subsets) ---
    utils_sub = {}
    for sub, names in _UTILS_SUBMODULES.items():
        attrs = {n: _UTILS_ATTRS[n] for n in names
                 if n in _UTILS_ATTRS}
        if sub == "elys":
            attrs["version"] = ELYS_VERSION
        if sub == "rich":
            attrs["rich_message_to_html"] = _rich_message_to_html
            attrs["install_rich_message_support"] = \
                lambda *a, **k: True
        mod = _make_module("elys.utils." + sub, **attrs)
        utils_sub[sub] = mod
        setattr(utils_mod, sub, mod)
    utils_mod.rich_message_to_html = _rich_message_to_html

    # --- emojis / pointers / log / libraries / modules ---
    emojis_mod = _make_module("elys.emojis", **_elys_emojis_attrs())
    pointers_mod = _make_module(
        "elys.pointers", PointerDict=PointerDict,
        PointerList=PointerList)
    log_mod = _make_module(
        "elys.log", ElysException=Exception,
        logger=logging.getLogger("elys"))
    libraries_mod = _make_module("elys.libraries", package=True)
    modules_mod = _make_module(
        "elys.modules", package=True, allmodules=_ALLMODULES,
        modules=_ALLMODULES.modules, lookup=_ALLMODULES.lookup)

    # --- version: upstream __version__ is the (0, 1, 1) tuple ---
    version_mod = sys.modules["elys.version"]
    version_mod.__version__ = ELYS_VERSION
    version_mod.version = ELYS_VERSION
    version_mod.branch = "main"
    version_mod.get_branch = lambda: "main"
    version_mod.NO_GIT = True

    package = sys.modules["elys"]
    package.__version__ = ELYS_VERSION
    for name, mod in (("database", database_mod),
                      ("emojis", emojis_mod),
                      ("pointers", pointers_mod), ("log", log_mod),
                      ("libraries", libraries_mod),
                      ("modules", modules_mod)):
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
        "rcub_modules.inline.core": inline_core,
        "rcub_modules.inline.form": inline_form,
        "rcub_modules.inline.gallery": inline_gallery,
        "rcub_modules.inline.list": inline_list,
        "rcub_modules.inline.events": inline_events,
        "rcub_modules.inline.query_gallery": inline_query_gallery,
        "rcub_modules.inline.utils": inline_utils,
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
