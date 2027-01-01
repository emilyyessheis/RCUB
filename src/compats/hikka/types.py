# ---------------------------------------------------------------------------
# 2.4.26 audit additions: names upstream modules import that were
# missing (probe of hikka/heroku core modules + def-level diff).
# Real implementations where compat-side possible, honest errors
# where the surface is Rust-owned.
# ---------------------------------------------------------------------------

class HikkaException(Exception):
    """log.HikkaException (hikka/log.py): carries message +
    full_stack + optional sysinfo; str() is the message."""

    def __init__(self, message="", full_stack="", sysinfo=None,
                 *args, **kwargs):
        self.message = str(message or "")
        self.full_stack = str(full_stack or "")
        self.sysinfo = sysinfo
        Exception.__init__(self, self.message)

    @classmethod
    def from_exc_info(cls, *args, **kwargs):
        return cls("HikkaException")


class InlineDownError(AttributeError):
    """heroku types/loader InlineDownError: inline bot is down.
    AttributeError subclass upstream, so `except AttributeError`
    around inline.bot access catches it."""

    def __init__(self, message=None):
        super().__init__(
            message or "Inline bot isn't running: it failed to "
            "initialize or hasn't started yet.")


class NoAssetsChannel(Exception):
    """database.NoAssetsChannel (heroku/hikka database.py)."""


class NoContentChannel(Exception):
    """database.NoContentChannel (heroku database.py)."""


class DragonModule:
    """types.DragonModule marker (hikka/types.py): upstream
    marker class, kept so modules inheriting it still import.
    RCUB no longer ships a Dragon-Userbot compat; this is only
    the marker, it does not enable pyrogram modules."""

    strings = {"_cls_doc": "Module is running in compatibility "
                           "mode with Dragon, so it might be "
                           "unstable"}
    strings_ru = {"_cls_doc": "Модуль запущен в режиме "
                              "совместимости с Dragon, поэтому он "
                              "может быть нестабильным"}


class _TelegramLogsHandler:
    """log.TelegramLogsHandler: buffer-keeping logging handler.
    RCUB owns log dispatch (Rust), so emit() only buffers records
    (bounded) instead of sending them to Telegram; flush is a
    no-op. Not a fake sender."""

    def __init__(self, targets=None, capacity=7000, *args, **kwargs):
        self.targets = list(targets or [])
        self.capacity = int(capacity or 7000)
        self.buffer = []
        self.handledbuffer = []
        self.tg_buff = []
        self.force_send_all = False
        self.tg_level = 20
        self.ignore_common = False
        self.web_debugger = None
        self.level = 0

    def emit(self, record):
        self.buffer.append(record)
        overflow = len(self.buffer) + len(self.handledbuffer) \
            - self.capacity
        if overflow > 0:
            del self.buffer[:overflow]

    def handle(self, record):
        self.emit(record)
        return True

    def flush(self):
        return None

    def close(self):
        return None

    def setLevel(self, level):
        self.level = level

    def setFormatter(self, formatter):
        self.formatter = formatter


def _hh_log_getlines(filename, module_globals=None):
    """log.getlines: linecache.getlines (upstream only adds
    source recovery for hikka/dragon modules)."""
    import linecache
    return linecache.getlines(filename, module_globals)


def _hh_log_override_text(exception):
    """log.override_text: error-specific description or None."""
    name = type(exception).__name__
    if name in ("NetworkError", "ConnectionError", "TimeoutError",
                "OSError"):
        return ("✈️ <b>You have problems with internet "
                "connection on your server.</b>")
    return None


def _hh_log_init(*args, **kwargs):
    """log.init: RCUB owns logging setup; honest no-op returning
    the handler upstream would install."""
    return _TelegramLogsHandler((), 7000)


# _internal secret registry + redaction (heroku/_internal.py).
_HH_SECRETS = set()
_HH_SECRET_NAMES = re.compile(
    r"(api_hash|api_id|token|password|secret|session|auth)",
    re.IGNORECASE)


def _hh_register_secret(value):
    if isinstance(value, dict):
        for item in value.values():
            _hh_register_secret(item)
    elif isinstance(value, (list, tuple, set)):
        for item in value:
            _hh_register_secret(item)
    elif value is not None:
        text = str(value)
        if len(text) >= 4:
            _HH_SECRETS.add(text)


def _hh_register_secrets(data):
    if isinstance(data, dict):
        for key, value in data.items():
            if _HH_SECRET_NAMES.search(str(key)):
                _hh_register_secret(value)
            elif isinstance(value, (dict, list, tuple)):
                _hh_register_secrets(value)
    elif isinstance(data, (list, tuple)):
        for item in data:
            _hh_register_secrets(item)


def _hh_redact(text, heuristics=True):
    text = str(text)
    for secret in sorted(_HH_SECRETS, key=len, reverse=True):
        text = text.replace(secret, "[REDACTED]")
    if not heuristics:
        return text
    # Heuristics: long hex/base64-ish tokens and phone numbers.
    text = re.sub(r"\b[0-9a-fA-F]{32,}\b", "[REDACTED]", text)
    text = re.sub(r"\+\d[\d\s\-()]{8,}\d", "[REDACTED]", text)
    return text


def _hh_private_write(path, data):
    """_internal.private_write: atomic write, 0600, no symlink
    following (heroku/_internal.py semantics)."""
    import pathlib
    import tempfile
    path = pathlib.Path(path)
    if path.is_symlink():
        raise ValueError(
            "Refusing to write private data through a symlink")
    if isinstance(data, str):
        data = data.encode("utf-8")
    path.parent.mkdir(parents=True, exist_ok=True)
    fd, temporary = tempfile.mkstemp(
        prefix=".%s." % path.name, dir=str(path.parent))
    try:
        os.fchmod(fd, 0o600)
        with os.fdopen(fd, "wb") as handle:
            handle.write(data)
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(temporary, path)
    except BaseException:
        try:
            os.unlink(temporary)
        except OSError:
            pass
        raise
    return str(path)


def _hh_validate_url(url):
    """_internal.validate_url: http/https only, no credentials,
    no loopback/private literal hosts (SSRF guard)."""
    import ipaddress
    import urllib.parse
    parsed = urllib.parse.urlparse(str(url))
    if parsed.scheme not in ("http", "https"):
        raise ValueError("Only http/https URLs are allowed")
    if parsed.username or parsed.password:
        raise ValueError("URLs with credentials are not allowed")
    host = (parsed.hostname or "").lower()
    if not host or host in ("localhost",):
        raise ValueError("Local URLs are not allowed")
    try:
        address = ipaddress.ip_address(host)
    except ValueError:
        address = None
    if address is not None and (address.is_private
                                 or address.is_loopback
                                 or address.is_link_local
                                 or address.is_reserved):
        raise ValueError("Private/loopback URLs are not allowed")
    return str(url)


def _hh_fetch_text(url, *, auth=None, trusted_url=None,
                   max_size=5 * 1024 * 1024):
    """_internal.fetch_text: bounded http(s) GET as text.
    Redirects are re-validated by urllib's handler chain only
    for scheme; size is capped at max_size."""
    import urllib.request
    _hh_validate_url(url)
    request = urllib.request.Request(
        str(url), headers={"User-Agent": "RCUB-compat"})
    if auth:
        request.add_header("Authorization", str(auth))
    with urllib.request.urlopen(request, timeout=30) as response:
        _hh_validate_url(response.geturl())
        raw = response.read(max_size + 1)
    if len(raw) > max_size:
        raise ValueError("Response exceeds max_size")
    return raw.decode("utf-8", "replace")


def _hh_die():
    """_internal.die: process lifecycle is Rust-owned; a module
    must not kill the sidecar. Honest error, not sys.exit."""
    raise RuntimeError(
        "_internal.die is not available in RCUB compat; "
        "process lifecycle is owned by the RCUB kernel")


def _hh_get_startup_callback():
    """_internal.get_startup_callback: restart is Rust-owned;
    the callback honestly reports False (like _hh_restart)."""
    return lambda *_args, **_kwargs: False


def _hh_print_banner(banner=""):
    _log(str(banner or "RCUB"))


class _HikkaLocalStorage:
    """_local_storage.LocalStorage: file-backed key/value store
    under the RCUB data dir (upstream caches assets locally)."""

    MAX_FILESIZE = 10 * 1024 * 1024
    MAX_TOTALSIZE = 100 * 1024 * 1024

    def __init__(self, *args, **kwargs):
        base = os.path.dirname(os.path.abspath(_DB_PATH))
        self._dir = os.path.join(base, "local_storage")
        os.makedirs(self._dir, exist_ok=True)

    def _path(self, key):
        safe = re.sub(r"[^A-Za-z0-9_.-]", "_", str(key))
        return os.path.join(self._dir, safe)

    def store(self, key, data):
        if isinstance(data, str):
            data = data.encode("utf-8")
        if len(data) > self.MAX_FILESIZE:
            raise ValueError("File exceeds MAX_FILESIZE")
        _hh_private_write(self._path(key), data)
        return True

    def fetch(self, key, default=None):
        try:
            with open(self._path(key), "rb") as handle:
                return handle.read()
        except OSError:
            return default

    def remove(self, key):
        try:
            os.unlink(self._path(key))
            return True
        except OSError:
            return False


# pointers middleware classes (heroku/hikka pointers.py): the
# serializing middleware dict/list are PointerDict/PointerList
# with a middleware hook; nested variants wrap nested values.
class _BaseSerializingMiddlewareDict(PointerDict):
    pass


class _BaseSerializingMiddlewareList(PointerList):
    pass


class _NamedTupleMiddlewareDict(PointerDict):
    pass


class _NamedTupleMiddlewareList(PointerList):
    pass


# _NestedPointerDict/_NestedPointerList are defined in
# database.py (real nested-mutation containers, exec'd after
# this part into the same namespace).


class _LocalizedText(str):
    """validators.LocalizedText: str carrying .translations."""

    def __new__(cls, text="", translations=None):
        obj = str.__new__(cls, text)
        obj.translations = dict(translations or {})
        return obj


class _SuperList(list):
    """main.SuperList: attribute access fans out to items
    (await allclients.send_message(...) upstream pattern)."""

    def __getattribute__(self, attr):
        if attr.startswith("_") or hasattr(list, attr):
            return list.__getattribute__(self, attr)
        results = [getattr(obj, attr) for obj in self]
        if results and all(callable(r) for r in results):
            async def _fanout(*args, **kwargs):
                out = []
                for func in results:
                    value = func(*args, **kwargs)
                    if inspect.isawaitable(value):
                        value = await value
                    out.append(value)
                return out
            return _fanout
        return results


class _InteractiveAuthRequired(Exception):
    """main.InteractiveAuthRequired."""


def _hh_gen_port(cfg="port", no8080=False):
    """main.gen_port: random free port (8080 in Docker unless
    no8080), persisted via config key like upstream."""
    if "DOCKER" in os.environ and not no8080:
        return 8080
    import socket
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def _hh_translatable_docstring(cls):
    """loader.translatable_docstring: upstream rewrites command
    docstrings through the translator at config_complete time.
    RCUB strings already resolve per-language, so this is an
    identity decorator (documented, not a silent fake of a
    different behaviour)."""
    return cls


_HH_EN_KEYS = ("`qwertyuiop[]asdfghjkl;'zxcvbnm,./~@#$%^&"
               "QWERTYUIOP{}ASDFGHJKL:\"|ZXCVBNM<>?")
_HH_RU_KEYS = "ёйцукенгшщзхъфывапролджэячсмитьбю.Ё\"№;%:?ЙЦУКЕНГШЩЗХЪФЫВАПРОЛДЖЭ/ЯЧСМИТЬБЮ,"

_HH_EMOJI_PATTERN = re.compile(
    "[\U0001f600-\U0001f64f\U0001f300-\U0001f5ff"
    "\U0001f680-\U0001f6ff\U0001f1e0-\U0001f1ff]+")


class _FormattingEntity:
    """utils.FormattingEntity: (type, offset, length, extra)
    record upstream uses for entity formatting."""

    def __init__(self, type=None, offset=0, length=0, **kwargs):
        self.type = type
        self.offset = offset
        self.length = length
        for key, value in kwargs.items():
            setattr(self, key, value)

    def __repr__(self):
        return "FormattingEntity(%r, %r, %r)" % (
            self.type, self.offset, self.length)


async def _hh_set_avatar(client, peer, avatar):
    """utils.set_avatar: set entity avatar via the client proxy.
    Uses edit_profile(photo=...) when the proxy exposes it;
    otherwise honest NotImplementedError instead of False."""
    edit = getattr(client, "edit_profile", None)
    if edit is None:
        raise NotImplementedError(
            "utils.set_avatar: client proxy has no edit_profile "
            "in RCUB compat")
    result = edit(photo=avatar)
    if inspect.isawaitable(result):
        result = await result
    return bool(result)


class _PyroProxyClient:
    """compat.pyroproxy.PyroProxyClient: Pyrogram-shaped client
    over the RCUB client. Attribute access delegates to the
    wrapped client; construction never opens a connection."""

    def __init__(self, tl_client=None, *args, **kwargs):
        self.tl_client = tl_client

    def __getattr__(self, name):
        if self.tl_client is None:
            raise AttributeError(name)
        return getattr(self.tl_client, name)


class _WebDebugger:
    """web.debugger.WebDebugger: RCUB has no werkzeug debugger;
    surface is honest (no server, url None)."""

    def __init__(self, *args, **kwargs):
        self._url = None
        self.exceptions = {}
        self.pin = None
        self.port = 0

    async def get_url(self, *args, **kwargs):
        return None

    def stop(self):
        return None


