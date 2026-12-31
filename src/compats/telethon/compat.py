# Telethon compat entry point. The implementation is split into
# the fixed surface and registration; the TL constructor registry
# remains the separately loaded tl_registry.py shim.
_exec_compat_parts([
    "telethon/surface.py",
    "telethon/register.py",
])
