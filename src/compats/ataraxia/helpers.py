# ------------------------------------------------------------------
# completeness pass: upstream names/semantics the shared surface
# and the tree above do not provide yet. Real implementations
# where RCUB has the transport; honest errors where it does not
# (BotFather token obtainment, process restart, widget queries).
# ------------------------------------------------------------------

def _honest_async(name, why):
    async def raiser(*args, **kwargs):
        raise NotImplementedError(
            "ataraxia.%s is not implemented in RCUB compat (%s)"
            % (name, why))
    return raiser


def _honest_sync(name, why):
    def raiser(*args, **kwargs):
        raise NotImplementedError(
            "ataraxia.%s is not implemented in RCUB compat (%s)"
            % (name, why))
    return raiser


def _tl_type(name):
    for mod_name in ("ataraxiatl.tl.types", "ataraxiatl.tl",
                     "ataraxiatl.types", "ataraxiatl"):
        mod = sys.modules.get(mod_name)
        if mod is not None and hasattr(mod, name):
            return getattr(mod, name)
    return None
