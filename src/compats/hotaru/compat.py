# Hotaru compat entry point: SDK surface + registration.
# The .hmod/.hkernel/.hbk loader remains a separately loaded
# module (loader.py shim below), as before the split.
_exec_compat_parts([
    "hotaru/sdk.py",
    "hotaru/register.py",
])
