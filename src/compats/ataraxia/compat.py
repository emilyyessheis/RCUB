# Ataraxia compat (git.break.wtf/xenside/ataraxia, Hikka API):
# ataraxia.loader/utils/security/validators/types/inline + Screen.
# Audit audit_full/11 P1-4: the loader is NOT hand-assembled any
# more - it comes from the shared _register_top_package surface
# (sudo/support/debug_method/placeholder/Core*Error/ConfigCategory/
# Command/InlineMessage/get_watchers/guest_command/bot_command/
# get_guest_handlers/get_bot_handlers, full validators incl.
# MultiChoice/EntityLike/Union/RandomLink/Secret, geek/translations,
# loader.security IS ataraxia.security). Ataraxia-only additions on
# top: inline Screen (ataraxia.inline.screens.Screen), inline
# manager facade, relative-import mirrors for Screen modules.
# Guest semantics are RCUB's, not upstream's: guest_command is
# registered in the guest channel, but dispatch requires
# owner/sudo/admin or an explicit tsec grant guest:<cmd> (see
# examples/guest-bot/README.md) - documented incompatibility,
# audit_full/11 P0-3, not "guest for everyone".


def _ataraxia_inline_manager_class():
    """ataraxia.inline.manager.InlineManager: upstream manager
    object; here construction returns the sidecar _InlineProxy
    singleton (form/show/screen/...), never a stub whose calls
    silently do nothing."""

    class InlineManager:
        def __new__(cls, *args, **kwargs):
            return _INLINE

    return InlineManager


def register_ataraxia_compat(shared):
    _register_top_package("ataraxia", shared)
    loader_mod = shared["ataraxia.loader"]
    inline_mod = shared["ataraxia.inline"]
    types_mod = shared["ataraxia.types"]

    # --- Screen: the Ataraxia-only surface ---
    inline_mod.Screen = Screen
    types_mod.Screen = Screen
    loader_mod.Screen = Screen
    screens_mod = _make_module(
        "ataraxia.inline.screens", Screen=Screen,
        InlineCall=InlineCall, InlineMessage=InlineMessage)
    inline_types = sys.modules["ataraxia.inline.types"]
    inline_types.Screen = Screen
    InlineManager = _ataraxia_inline_manager_class()
    manager_mod = _make_module(
        "ataraxia.inline.manager", InlineManager=InlineManager,
        Screen=Screen, InlineCall=InlineCall,
        InlineMessage=InlineMessage)
    inline_mod.InlineManager = InlineManager
    loader_mod.InlineManager = InlineManager
    for name, mod in (("screens", screens_mod),
                      ("types", inline_types),
                      ("manager", manager_mod)):
        setattr(inline_mod, name, mod)

    _make_module("ataraxia.libraries", package=True, stub=True)

    # Version stays the string the previous compat shipped
    # (UsernameChecker-era modules may compare it as text);
    # _register_top_package would otherwise install the tuple.
    version_mod = sys.modules["ataraxia.version"]
    version_mod.__version__ = _VERSION
    version_mod.version = _VERSION

    package = sys.modules["ataraxia"]
    package.Screen = Screen
    package.__version__ = _VERSION

    # --- relative-import mirrors: user modules load as
    # rcub_modules.loaded.<stem>, so `from ..inline.screens import
    # Screen` lands on rcub_modules.inline.screens. Mirror the
    # Ataraxia-only submodules there as the SAME objects (mcub
    # compat, loaded before ataraxia, owns the generic
    # loader/utils/security/... names; those carry the same
    # surface as ataraxia.loader now, Screen included via
    # rcub_modules.inline.types below). ---
    mirrors = {
        "rcub_modules.inline.screens": screens_mod,
        "rcub_modules.inline.manager": manager_mod,
    }
    for name, mod in mirrors.items():
        sys.modules[name] = mod
        parent_name, _, child = name.rpartition(".")
        parent = sys.modules.get(parent_name)
        if parent is not None:
            setattr(parent, child, mod)
    rcub_inline_types = sys.modules.get("rcub_modules.inline.types")
    if rcub_inline_types is not None:
        rcub_inline_types.Screen = Screen
    rcub_inline = sys.modules.get("rcub_modules.inline")
    if rcub_inline is not None:
        rcub_inline.Screen = Screen

    shared["ataraxia.inline.screens"] = screens_mod
    shared["ataraxia.inline.manager"] = manager_mod
