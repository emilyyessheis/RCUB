# Heroku compat: heroku.loader/utils/security/validators/types/inline.
#
# Audit: audit_full/10-heroku.md (+ 08-hikka-loader.md). In the
# original MCUB there is ONE compat layer: the canonical fake
# package is `heroku`, `hikka` is an alias of the same module
# objects. RCUB registers hikka first (compats/hikka/compat.py
# carries the shared implementation: config/validators facades,
# loader surface, utils semantics, allmodules, honest
# submodules), so here heroku.* aliases those SAME objects:
# sys.modules["heroku.loader"] is sys.modules["hikka.loader"],
# monkeypatching/identity behave like the original. Heroku-only
# names (HerokuReplyMarkup, heroku.libraries, main.heroku,
# log.HerokuException, ftg/tgcalls) are registered by the hikka
# compat under both tops.


def register_heroku_compat(shared):
    if "hikka.loader" not in sys.modules:
        # Standalone load without hikka first: fall back to the
        # shared registration, then alias below still applies
        # for whatever exists.
        _hh_patch_shared(shared)
        _register_top_package("heroku", shared)
        _hh_register_extra_submodules("heroku", shared)
        _hh_alias_ftg()
        _heroku_register_own_tree()
        return
    for name, module in list(sys.modules.items()):
        if name == "hikka" or name.startswith("hikka."):
            sys.modules["heroku" + name[len("hikka"):]] = module
    for key in list(shared):
        if key.startswith("hikka."):
            shared["heroku" + key[len("hikka"):]] = shared[key]
    package = sys.modules.get("heroku")
    if package is not None:
        for child in ("loader", "utils", "security", "validators",
                      "types", "inline", "translations", "main",
                      "version", "geek", "libraries", "log",
                      "strings", "compat"):
            module = sys.modules.get("heroku." + child)
            if module is not None:
                setattr(package, child, module)
    _heroku_register_own_tree()


# 2.4.26 audit: heroku-only tree that hikka does not have.
# heroku.utils is a package upstream (utils/args.py etc.), so
# `from heroku.utils.args import get_args` must resolve; each
# submodule carries the shared utils surface (superset of the
# upstream split, same objects). Internal-only modules
# (dispatcher/configurator/qr/_reference_finder/_types) are
# honest-missing instead of ModuleNotFoundError/stub inventions.
_HEROKU_UTILS_SUBMODULES = (
    "args", "entity", "git", "grep", "heroku", "messages",
    "network", "other", "placeholders", "platform", "rich")

_HEROKU_ALL_TAGS = [
    "no_commands", "only_commands", "out", "in", "only_messages",
    "editable", "no_media", "only_media", "only_photos",
    "only_videos", "only_audios", "only_docs", "only_stickers",
    "only_inline", "only_channels", "only_groups", "only_pm",
    "no_pm", "no_channels", "no_groups", "no_inline",
    "no_stickers", "no_docs", "no_audios", "no_videos",
    "no_photos", "no_forwards", "no_reply", "no_mention",
    "mention", "only_reply", "only_forwards", "startswith",
    "endswith", "contains", "regex", "filter", "from_id",
    "chat_id", "thumb_url", "alias", "aliases",
]


def _heroku_register_own_tree():
    for sub in _HEROKU_UTILS_SUBMODULES:
        _make_module("heroku.utils." + sub, **_UTILS_ATTRS)
    utils_mod = sys.modules.get("heroku.utils")
    if utils_mod is not None:
        for sub in _HEROKU_UTILS_SUBMODULES:
            setattr(utils_mod, sub,
                    sys.modules.get("heroku.utils." + sub))
    _make_module("heroku._event_filters",
                 ALL_TAGS=list(_HEROKU_ALL_TAGS))
    _make_module("heroku.inline.tl", honest=True)
    for name in ("dispatcher", "configurator", "qr",
                 "_reference_finder", "_types"):
        _make_module("heroku." + name, honest=True)
    package = sys.modules.get("heroku")
    if package is not None:
        for child in ("_internal", "_local_storage", "tl_cache",
                      "web", "database", "pointers", "client",
                      "_event_filters"):
            module = sys.modules.get("heroku." + child)
            if module is not None:
                setattr(package, child, module)
