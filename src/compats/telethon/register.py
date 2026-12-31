def register_telethon_compat(shared):
    _install_telethon()
    # Only augment stub mode; with a real telethon installed the
    # lazy proxies delegate to the real package, which already
    # carries these names.
    top = sys.modules.get("telethon")
    if top is None or not getattr(top, "_rcub_stub", False):
        return
    for name in _TELETHON_TOPS:
        utils_mod = sys.modules.get(name + ".utils")
        if utils_mod is not None:
            utils_mod.get_username = _tl_get_username
            utils_mod.get_usernames = _tl_get_usernames
        extensions_mod = sys.modules.get(name + ".extensions")
        if extensions_mod is not None:
            extensions_mod.BinaryReader = _BinaryReader
        sessions_mod = sys.modules.get(name + ".sessions")
        if sessions_mod is not None:
            binary_session = type(
                "BinarySession", (_MemorySession,),
                {"__module__": name + ".sessions"})
            sessions_mod.BinarySession = binary_session
            sessions_mod.SessionDecryptError = _SessionDecryptError
            sessions_mod.SessionKeyMissingError = \
                _SessionKeyMissingError
            _make_module(name + ".sessions.binary", stub=True,
                         BinarySession=binary_session,
                         SessionDecryptError=_SessionDecryptError,
                         SessionKeyMissingError=
                         _SessionKeyMissingError)
            sessions_mod.binary = sys.modules[
                name + ".sessions.binary"]
        tl_mod = sys.modules.get(name + ".tl")
        types_mod = sys.modules.get(name + ".tl.types")
        if tl_mod is not None and types_mod is not None:
            tl_mod.alltlobjects = _AllTLObjects(types_mod)
        tlobject_mod = sys.modules.get(name + ".tl.tlobject")
        if tlobject_mod is not None:
            tlobject_mod.tl_vars = _tl_vars
        helpers_mod = _make_module(
            name + ".helpers", stub=True,
            generate_random_long=_generate_random_long,
            add_surrogate=_add_surrogate,
            del_surrogate=_del_surrogate,
            sanitize_parse_mode=_sanitize_parse_mode)
        package = sys.modules.get(name)
        if package is not None:
            package.helpers = helpers_mod
