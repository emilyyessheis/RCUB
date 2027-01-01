# elys compat entry point. The sidecar helper execs these
# parts in order into the shared sidecar globals; parts do
# not import each other.
_exec_compat_parts([
    "database.py",
    "pointers.py",
    "emojis.py",
    "log.py",
    "inline.py",
    "internal.py",
    "storage.py",
    "dispatcher.py",
    "configurator.py",
    "inline_tl.py",
    "assets.py",
    "qr.py",
    "surface.py",
    "register.py",
])
