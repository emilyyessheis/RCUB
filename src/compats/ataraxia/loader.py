# ------------------------------------------------------------------
# loader extras: Placeholder / stop_placeholder / get_module_hash
# ------------------------------------------------------------------

class _AtaraxiaPlaceholder:
    """ataraxia.loader.Placeholder (upstream: bare marker class)."""


async def _ataraxia_stop_placeholder():
    return True


def _ataraxia_get_module_hash(module):
    mod_hash = getattr(module, "__module_hash__", None)
    if mod_hash:
        return mod_hash
    source = getattr(module, "__source__", None)
    if not source:
        source = getattr(type(module), "__source__", None)
    if source:
        import hashlib
        return hashlib.sha256(
            str(source).encode("utf-8", errors="ignore")).hexdigest()
    return None
