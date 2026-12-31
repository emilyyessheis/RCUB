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
# The known elys tree (_internal/_local_storage/tl_cache/
# dispatcher/configurator/secure/mcub_compat/qr/inline.{bot_pm,
# tl,token_obtainment,screens,manager}) is registered with real
# facades or honest NotImplementedError raisers - never silent
# stub modules that invent classes.


def _elys_database_class():
    """elys.database.Database(client): construction returns the
    sidecar _DB singleton, never a throwaway stub (silent data
    loss)."""
    class ElysDatabase(Database):
        def __new__(cls, *args, **kwargs):
            return _DB

    ElysDatabase.__name__ = "Database"
    ElysDatabase.__qualname__ = "Database"
    return ElysDatabase
