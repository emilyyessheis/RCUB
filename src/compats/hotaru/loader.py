# Hotaru loader entry shim.
#
# The sidecar loads this file separately by name as the internal
# .hmod/.hkernel/.hbk loader module. The implementation lives in
# the part files below and is exec'd in the original order into
# this module's namespace; do not import between parts.
_HOTARU_LOADER_PARTS = [
    "hotaru/packages.py",
    "hotaru/loader_sdk.py",
    "hotaru/state.py",
    "hotaru/context.py",
    "hotaru/gateway.py",
    "hotaru/dispatch.py",
]
try:
    _exec_compat_parts(_HOTARU_LOADER_PARTS)
except NameError:
    _exec_compat_parts = None
if "Hotaru" not in globals():
    # Fallback for direct module loading (and for a helper that
    # execs into the sidecar globals rather than the caller's):
    # exec the synced part files next to this shim.
    import os as _os
    _here = _os.path.dirname(_os.path.abspath(__file__))
    for _part in _HOTARU_LOADER_PARTS:
        _path = _os.path.join(_here, _os.path.basename(_part))
        with open(_path, encoding="utf-8") as _fh:
            exec(compile(_fh.read(), _path, "exec"), globals())
    del _os, _here, _part, _path, _fh
del _HOTARU_LOADER_PARTS
