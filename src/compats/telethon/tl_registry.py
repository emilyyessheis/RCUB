# TL constructor registry entry shim.
#
# Loaded lazily by the sidecar stub installer by this name. The
# generated constructor data is split by category into the part
# files below; TL_REGISTRY is their concatenation (constructor
# ids/names are unique, so category grouping does not change the
# registry the stub installer builds).
_TL_REGISTRY_PARTS = [
    "telethon/tl_types.py",
    "telethon/tl_namespaced.py",
    "telethon/tl_functions.py",
]
try:
    _exec_compat_parts(_TL_REGISTRY_PARTS)
except NameError:
    _exec_compat_parts = None
if "TL_REGISTRY_TYPES" not in globals():
    # Fallback for direct module loading (and for a helper that
    # execs into the sidecar globals rather than the caller's).
    import os as _os
    _here = _os.path.dirname(_os.path.abspath(__file__))
    for _part in _TL_REGISTRY_PARTS:
        _path = _os.path.join(_here, _os.path.basename(_part))
        with open(_path, encoding="utf-8") as _fh:
            exec(compile(_fh.read(), _path, "exec"), globals())
    del _os, _here, _part, _path, _fh
TL_REGISTRY = (
    TL_REGISTRY_TYPES + TL_REGISTRY_NAMESPACED
    + TL_REGISTRY_FUNCTIONS)
del _TL_REGISTRY_PARTS
