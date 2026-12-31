# Telethon/HikkaTL/HerokuTL/ElysTL/AtaraxiaTL/PixelazerTL compat.
#
# The stub universe itself lives in the sidecar
# (_install_telethon_stubs, tl_registry.py). This file adds the
# fixed-surface names that upstream modules in the cloned
# userbots actually import but the stub modules lacked
# (2.4.26 audit probe over hikka/heroku/mcub/tetko/elys/
# ataraxia module imports: 11 missing names, all below).
# Real implementations where possible; session classes are
# honest in-memory stand-ins like MemorySession/StringSession.


class _BinaryReader:
    """telethon.extensions.BinaryReader: little-endian reader
    over bytes (read_int/read_long/read_float/read_double/
    read_large_int/tgread_bytes/tgread_string)."""

    def __init__(self, data=b""):
        if isinstance(data, str):
            data = data.encode("utf-8")
        self._data = bytes(data or b"")
        self._pos = 0

    def read(self, length=-1):
        if length is None or length < 0:
            chunk = self._data[self._pos:]
            self._pos = len(self._data)
            return chunk
        chunk = self._data[self._pos:self._pos + length]
        self._pos += len(chunk)
        return chunk

    def _read_exact(self, length):
        chunk = self.read(length)
        if len(chunk) < length:
            raise EOFError("BinaryReader: unexpected end of data")
        return chunk

    def read_int(self, signed=True):
        return int.from_bytes(self._read_exact(4), "little",
                              signed=signed)

    def read_long(self, signed=True):
        return int.from_bytes(self._read_exact(8), "little",
                              signed=signed)

    def read_float(self):
        import struct
        return struct.unpack("<f", self._read_exact(4))[0]

    def read_double(self):
        import struct
        return struct.unpack("<d", self._read_exact(8))[0]

    def read_large_int(self, bits, signed=True):
        return int.from_bytes(self._read_exact(bits // 8),
                              "little", signed=signed)

    def tgread_bytes(self):
        first = self._read_exact(1)[0]
        if first == 254:
            length = int.from_bytes(self._read_exact(3), "little")
            padding = (-length) % 4
        else:
            length = first
            padding = (-(length + 1)) % 4
        data = self._read_exact(length)
        if padding:
            self._read_exact(padding)
        return data

    def tgread_string(self):
        return self.tgread_bytes().decode("utf-8", "replace")

    def tell(self):
        return self._pos

    def seek(self, position):
        self._pos = max(0, min(int(position), len(self._data)))
        return self._pos

    def get_bytes(self):
        return self._data

    def close(self):
        return None


def _tl_get_username(entity):
    """telethon.utils.get_username: username or None."""
    username = getattr(entity, "username", None)
    if username:
        return str(username)
    usernames = getattr(entity, "usernames", None) or []
    for item in usernames:
        name = getattr(item, "username", None) or (
            item if isinstance(item, str) else None)
        if name:
            return str(name)
    return None


def _tl_get_usernames(entity):
    """telethon.utils.get_usernames: all usernames as a list."""
    names = []
    primary = getattr(entity, "username", None)
    if primary:
        names.append(str(primary))
    for item in getattr(entity, "usernames", None) or []:
        name = getattr(item, "username", None) or (
            item if isinstance(item, str) else None)
        if name and str(name) not in names:
            names.append(str(name))
    return names


def _tl_vars(obj):
    """telethon.tl.tlobject.tl_vars: field dict of a TL object."""
    if obj is None:
        return {}
    values = getattr(obj, "__dict__", None)
    if isinstance(values, dict):
        return {k: v for k, v in values.items()
                if not k.startswith("_")}
    return {}


class _AllTLObjects(dict):
    """telethon.tl.alltlobjects: lazy name -> TL class mapping
    resolved through tl.types (registry-backed), so importing
    it does not materialise thousands of classes."""

    def __init__(self, types_module):
        dict.__init__(self)
        self._types = types_module

    def __getitem__(self, name):
        try:
            return dict.__getitem__(self, name)
        except KeyError:
            cls = getattr(self._types, name)  # may raise honestly
            dict.__setitem__(self, name, cls)
            return cls

    def __contains__(self, name):
        if dict.__contains__(self, name):
            return True
        return name in (getattr(self._types, "__all__", [])
                        or [])


class _SessionDecryptError(Exception):
    """sessions.SessionDecryptError."""


class _SessionKeyMissingError(Exception):
    """sessions.SessionKeyMissingError."""


def _generate_random_long(signed=True):
    import secrets
    value = secrets.randbits(63)
    if signed and secrets.randbits(1):
        value = -value
    return value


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
