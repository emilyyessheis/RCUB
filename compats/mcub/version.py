# hotfix test 2027-01-01: applied via hotfixes branch
class _McubVersionParseError(Exception):
    """core.version.InvalidVersion stand-in when packaging is
    unavailable."""


def _mcub_version_parse(value):
    try:
        from packaging.version import parse as _parse
        return _parse(str(value))
    except Exception:
        parts = []
        for part in str(value).split("."):
            num = part.split("-")[0]
            if not num.isdigit():
                raise _McubVersionParseError(str(value))
            parts.append(int(num))
        return tuple(parts)


def _mcub_purge_caches(*args, **kwargs):
    """core.lib.utils.purge_caches: clears the langpack cache
    (the cache compat owns); returns True."""
    try:
        clear_langpacks_cache()
    except Exception:
        pass
    return True


# MCUB compat: core.* / core_inline.* / mcub_utils.* + relative-import root.
# Audit P0-1: every public MCUB module is registered explicitly -
# implemented ones with real objects, unimplemented ones as honest
# modules whose attribute access raises ImportError naming the
# missing API. No stub fallback for core.lib.*/core_inline.*/
# mcub_utils.* (removed from _StubFinder prefixes).
class _TetkoCompatRemoved(types.ModuleType):
    """core.tetko after TETKO compat removal: import works, any
    public attribute raises ImportError saying so."""

    def __getattr__(self, name):
        if name.startswith("_"):
            raise AttributeError(name)
        raise ImportError(
            "TETKO compat was removed from RCUB: "
            "core.tetko.%s is not available" % name)
