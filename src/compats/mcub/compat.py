# MCUB compat entry point. The implementation is split by domain;
# the sidecar execs these parts in order into the shared globals.
_exec_compat_parts([
    "mcub/loader.py",
    "mcub/security.py",
    "mcub/version.py",
    "mcub/inline.py",
    "mcub/utils.py",
    "mcub/register.py",
])
