# ataraxia compat entry point. The sidecar helper execs these
# parts in order into the shared sidecar globals; parts do
# not import each other.
_exec_compat_parts([
    "core.py",
    "screens.py",
    "loader.py",
    "database.py",
    "log.py",
    "inline_botapi.py",
    "inline_convert.py",
    "inline_bot.py",
    "client.py",
    "utils.py",
    "helpers.py",
    "inline_output.py",
    "tree.py",
    "surface.py",
    "ethene.py",
    "register.py",
])
