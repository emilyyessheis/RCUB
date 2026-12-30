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
