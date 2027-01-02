import time as _boot_time
_BOOT_T0 = _boot_time.perf_counter()
# RCUB python sidecar shim (author: @buthot)
# Implements the MCUB loader API (core/lib/loader: base, decorators,
# module_config, register) and hikka_compat surface (fake hikka/heroku
# packages) so user modules from modules_loaded run under RCUB.
# Protocol: JSON-lines on stdin/stdout. Module prints become log lines.
import asyncio
import contextvars
import datetime
import importlib
import importlib.util
import io
import json
import os
import re
import sys
import time
import types


class _LazyModule:
    """Import-on-first-attribute proxy for heavy stdlib modules
    (inspect/logging/ast/...): sidecar definition time no longer
    pays ~70ms of imports most boots only need later, if at all.
    Attribute access imports the real module and replaces the
    global, so steady-state cost is zero."""
    __slots__ = ("_name", "_mod")

    def __init__(self, name):
        object.__setattr__(self, "_name", name)
        object.__setattr__(self, "_mod", None)

    def _load(self):
        mod = self._mod
        if mod is None:
            mod = importlib.import_module(self._name)
            object.__setattr__(self, "_mod", mod)
            globals()[self._name.split(".")[0]] = mod
            if self._name == "html":
                globals()["_html"] = mod
        return mod

    def __getattr__(self, item):
        return getattr(self._load(), item)

    def __repr__(self):
        return repr(self._mod) if self._mod else \
            "<lazy module %r>" % self._name


ast = _LazyModule("ast")
base64 = _LazyModule("base64")
contextlib = _LazyModule("contextlib")
random = _LazyModule("random")
_html = _LazyModule("html")
inspect = _LazyModule("inspect")
logging = _LazyModule("logging")
pathlib = _LazyModule("pathlib")
tempfile = _LazyModule("tempfile")
traceback = _LazyModule("traceback")
unicodedata = _LazyModule("unicodedata")
uuid = _LazyModule("uuid")


def urlparse(*args, **kwargs):
    # urllib.parse is ~14ms; only URL handling needs it.
    from urllib.parse import urlparse as _real_urlparse
    globals()["urlparse"] = _real_urlparse
    return _real_urlparse(*args, **kwargs)

_PROTO = sys.stdout
_MODULES_DIR = sys.argv[1] if len(sys.argv) > 1 else "modules_loaded"
_DB_PATH = sys.argv[2] if len(sys.argv) > 2 else ".rcub_db.json"
_PREFIX = os.environ.get("RCUB_PREFIX") or "."
_LANG = (os.environ.get("RCUB_LANG") or "ru").lower()
try:
    _HANDLER_TIMEOUT = float(os.environ.get("RCUB_PY_TIMEOUT_SEC") or 170)
except ValueError:
    _HANDLER_TIMEOUT = 170.0
_VERSION = "2.4.46"
_VERSION_TUPLE = (2, 4, 25)
_BOOT_TIMING = bool(os.environ.get("RCUB_BOOT_TIMING"))
_UNSET = object()


def _send(obj):
    try:
        payload = json.dumps(obj, ensure_ascii=False,
                             default=lambda v: _jsonable(v))
    except Exception:
        try:
            payload = json.dumps(_jsonable(obj), ensure_ascii=False)
        except Exception as e:
            # Resolve pending RPC with error instead of hanging 120s
            if isinstance(obj, dict) and obj.get("type") == "action":
                _resolve_rpc({"id": obj.get("id"), "ok": False,
                              "error": "RCUB_SERIALIZE: %s" % e})
            return
    try:
        _PROTO.write(payload + "\n")
        _PROTO.flush()
    except Exception:
        pass


def _log(text):
    _send({"type": "log", "text": str(text)})


def _refresh_sys_path():
    """Make already-installed packages visible to this interpreter.

    RCUB is a Rust binary: the sidecar is a bare `python3` from
    PATH, not the venv python MCUB ran under. A package installed
    into that venv (`pip install py-tgcalls` with .venv active,
    ntgcalls included), into --user site (invisible when
    PYTHONNOUSERSITE turns the user site off), or beside the
    modules therefore existed on disk while `import ntgcalls`
    raised ModuleNotFoundError. Append (never prepend: system
    packages keep winning, these only fill gaps) the user site
    and the version-matched site-packages of $VIRTUAL_ENV and of
    .venv/venv beside the modules dir, the db, the cwd and home
    (the MCUB install tip puts the venv in ~/.venv). Idempotent;
    called at startup and again before a missing-import pip
    retry, so a venv created or filled after startup counts too.
    """
    roots = []
    venv_env = os.environ.get("VIRTUAL_ENV")
    if venv_env:
        roots.append(venv_env)
    bases = [_MODULES_DIR,
             os.path.dirname(os.path.abspath(_MODULES_DIR)),
             os.path.dirname(os.path.abspath(_DB_PATH)),
             os.getcwd(), os.path.expanduser("~")]
    for base in bases:
        for name in (".venv", "venv"):
            roots.append(os.path.join(base, name))
    ver = "python%d.%d" % sys.version_info[:2]
    candidates = []
    try:
        import site
        candidates.append(site.getusersitepackages())
        # Under `python3 -S` site never ran, so the interpreter's
        # own site-packages (venv/system dist-packages where pip
        # put module deps) are missing from sys.path: add them
        # explicitly or every third-party import breaks.
        candidates.extend(site.getsitepackages())
    except Exception:
        pass
    try:
        import sysconfig
        _paths = sysconfig.get_paths()
        candidates.append(_paths.get("purelib"))
        candidates.append(_paths.get("platlib"))
    except Exception:
        pass
    candidates = [c for c in candidates if c]
    for root in roots:
        candidates.append(os.path.join(root, "lib", ver,
                                       "site-packages"))
        candidates.append(os.path.join(root, "lib64", ver,
                                       "site-packages"))
        candidates.append(os.path.join(root, "Lib", "site-packages"))
    have = {os.path.abspath(p) for p in sys.path if p}
    added = []
    for cand in candidates:
        try:
            cand = os.path.abspath(cand)
        except Exception:
            continue
        if cand in have or not os.path.isdir(cand):
            continue
        have.add(cand)
        sys.path.append(cand)
        added.append(cand)
    if added:
        # Full invalidate_caches() imports importlib.metadata
        # and rescans every finder (~40-70 ms on a phone) just
        # to notice the dirs appended above. Dropping those
        # dirs from path_importer_cache makes PathFinder rescan
        # exactly them on next import; other finders (zipimport
        # etc.) never served these paths.
        for cand in added:
            sys.path_importer_cache.pop(cand, None)
        _log("[deps] sys.path += %s (venv/user-site packages)"
             % ", ".join(added))
    return added


_refresh_sys_path()


class _LogStream(io.TextIOBase):
    """sys.stdout replacement: module prints become protocol log lines.

    Must look like a real text stream to arbitrary modules: some
    (e.g. speedtest-style code) call sys.stdout.fileno(), .buffer,
    .encoding or .isatty() at import/install time and crashed with
    AttributeError: '_LogStream' object has no attribute 'fileno'.
    fileno() returns the stderr fd, never the protocol stdout fd:
    a child process inheriting it writes to the terminal log
    instead of corrupting the JSON-lines protocol.
    """

    encoding = "utf-8"
    errors = "replace"
    name = "<stdout>"
    mode = "w"
    line_buffering = True

    def __init__(self):
        self._buf = ""
        self._buffer = _LogBuffer(self)

    @property
    def buffer(self):
        return self._buffer

    def write(self, data):
        if isinstance(data, (bytes, bytearray)):
            data = bytes(data).decode(self.encoding, self.errors)
        else:
            data = str(data)
        self._buf += data
        while "\n" in self._buf:
            line, self._buf = self._buf.split("\n", 1)
            if line.strip():
                _log(line)
        return len(data)

    def writelines(self, lines):
        for line in lines:
            self.write(line)

    def flush(self):
        if self._buf.strip():
            _log(self._buf)
        self._buf = ""

    def isatty(self):
        return False

    def fileno(self):
        try:
            return sys.stderr.fileno()
        except Exception:
            return 2

    def readable(self):
        return False

    def writable(self):
        return True

    def seekable(self):
        return False

    def close(self):
        # Modules must not close the shared log stream.
        self.flush()


class _LogBuffer(io.RawIOBase):
    """sys.stdout.buffer for modules writing bytes."""

    def __init__(self, parent):
        self._parent = parent

    def write(self, data):
        return self._parent.write(bytes(data))

    def flush(self):
        self._parent.flush()

    def fileno(self):
        return self._parent.fileno()

    def isatty(self):
        return False

    def readable(self):
        return False

    def writable(self):
        return True

    def seekable(self):
        return False


sys.stdout = _LogStream()
logging.basicConfig(level=logging.WARNING, stream=sys.stderr,
                    format="[py:%(name)s] %(message)s")


class _AwaitableNone:
    def __await__(self):
        yield from ()
        return None


class _ModuleLogger:
    """self.log: sync like logging, but also awaitable (some modules await it)."""

    def __init__(self, name):
        self._name = name

    def _emit(self, level, msg, args):
        try:
            text = str(msg) % args if args else str(msg)
        except Exception:
            text = str(msg)
        _log("[%s] %s: %s" % (self._name, level, text))
        return _AwaitableNone()

    def debug(self, msg, *a, **k):
        return self._emit("debug", msg, a)

    def info(self, msg, *a, **k):
        return self._emit("info", msg, a)

    def warning(self, msg, *a, **k):
        return self._emit("warning", msg, a)

    warn = warning

    def error(self, msg, *a, **k):
        return self._emit("error", msg, a)

    def critical(self, msg, *a, **k):
        return self._emit("critical", msg, a)

    def exception(self, msg, *a, **k):
        return self._emit("error", "%s\n%s" % (msg, traceback.format_exc()), a)


def _jsonable(value):
    if value is None or isinstance(value, (bool, int, float, str)):
        return value
    if isinstance(value, (list, tuple, set)):
        return [_jsonable(v) for v in value]
    if isinstance(value, dict):
        return {str(k): _jsonable(v) for k, v in value.items()}
    if isinstance(value, (bytes, bytearray)):
        return {"__bytes_b64__": base64.b64encode(bytes(value)).decode()}
    if isinstance(value, (datetime.datetime, datetime.date)):
        return value.isoformat()
    if isinstance(value, pathlib.PurePath):
        return str(value)
    if hasattr(value, "total_seconds"):
        return value.total_seconds()
    if isinstance(value, memoryview):
        return {"__bytes_b64__":
                base64.b64encode(value.tobytes()).decode()}
    if hasattr(value, "to_dict") and type(value).__name__ in (
            "_Media", "Photo", "Document", "Video", "Audio",
            "Voice", "Sticker", "Animation", "VideoNote"):
        return _jsonable(value.to_dict())
    return str(value)


def _dejsonable(value):
    if isinstance(value, dict):
        if set(value) == {"__bytes_b64__"}:
            try:
                return base64.b64decode(value["__bytes_b64__"])
            except Exception:
                return value
        return {k: _dejsonable(v) for k, v in value.items()}
    if isinstance(value, list):
        return [_dejsonable(v) for v in value]
    return value


_TAG_RE = re.compile(r"<[^>]+>")
_HTML_HINT_RE = re.compile(
    r"<(b|i|u|s|code|pre|a|blockquote|tg-emoji|emoji|spoiler|tg-spoiler|"
    r"strong|em|del|ins|h[1-6]|br|p|details|summary|tg-button)"
    r"(\s[^>]*)?/?>", re.I)


def _strip_html(text):
    return _html.unescape(_TAG_RE.sub("", _text_of(text)))


def _normalize_html(text):
    """Telethon-MCUB HTML dialect -> the html field Rust parses:
    <emoji document_id=X> becomes <tg-emoji emoji-id=X>, <spoiler>
    becomes <tg-spoiler>, <h1>..<h6> become bold blocks. The href
    premium form <a href="tg://emoji?id=X"> is left as is (it is in
    premium_emoji too); Rust decides tg-emoji vs downgrade."""
    text = re.sub(
        r"<emoji\s+[^>]*document_id=[\"']?(\d+)[\"']?[^>]*>",
        r'<tg-emoji emoji-id="\1">', text, flags=re.I)
    text = re.sub(r"</emoji\s*>", "</tg-emoji>", text, flags=re.I)
    text = re.sub(r"<spoiler(\s[^>]*)?>", r"<tg-spoiler\1>", text, flags=re.I)
    text = re.sub(r"</spoiler\s*>", "</tg-spoiler>", text, flags=re.I)
    text = re.sub(r"<h[1-6](\s[^>]*)?>", "<b>", text, flags=re.I)
    text = re.sub(r"</h[1-6]\s*>", "</b>\n", text, flags=re.I)
    return text


def _to_html(text):
    text = _text_of(text)
    if _HTML_HINT_RE.search(text):
        return _normalize_html(text)
    return _html.escape(text, quote=False)


def _escape_html(text):
    return _html.escape(_text_of(text), quote=False)


def _entities_to_html(text, entities):
    """Telegram entities (offset/length in UTF-16 units) -> HTML,
    Telethon unparse subset: bold/italic/underline/strike/code/
    pre/link/mention/custom emoji/blockquote/spoiler."""
    units = text.encode("utf-16-le")
    def slice_units(start, length):
        return units[start * 2:(start + length) * 2].decode(
            "utf-16-le", "replace")
    spans = []
    for ent in entities or []:
        offset = getattr(ent, "offset", None)
        length = getattr(ent, "length", None)
        if isinstance(ent, dict):
            offset, length = ent.get("offset"), ent.get("length")
        if offset is None or length is None:
            continue
        spans.append((int(offset), int(length), ent))
    if not spans:
        return _escape_html(text)
    tags = {
        "MessageEntityBold": ("<b>", "</b>"),
        "MessageEntityItalic": ("<i>", "</i>"),
        "MessageEntityUnderline": ("<u>", "</u>"),
        "MessageEntityStrike": ("<s>", "</s>"),
        "MessageEntityCode": ("<code>", "</code>"),
        "MessageEntitySpoiler": ("<tg-spoiler>", "</tg-spoiler>"),
        "MessageEntityBlockquote": ("<blockquote>", "</blockquote>"),
    }
    opens, closes = {}, {}
    total = len(units) // 2
    for offset, length, ent in sorted(
            spans, key=lambda x: (x[0], -x[1])):
        name = ent.get("type") if isinstance(ent, dict) \
            else type(ent).__name__
        if name in tags:
            open_tag, close_tag = tags[name]
        elif name == "MessageEntityPre":
            lang = getattr(ent, "language", "") or ""
            open_tag = '<pre><code class="language-%s">' % _html.escape(
                str(lang), quote=True) if lang else "<pre>"
            close_tag = "</code></pre>" if lang else "</pre>"
        elif name in ("MessageEntityTextUrl", "MessageEntityUrl"):
            url = getattr(ent, "url", None) or (
                ent.get("url") if isinstance(ent, dict) else None) \
                or slice_units(offset, length)
            open_tag = '<a href="%s">' % _html.escape(
                str(url), quote=True)
            close_tag = "</a>"
        elif name == "MessageEntityCustomEmoji":
            doc = getattr(ent, "document_id", None) or (
                ent.get("document_id") if isinstance(ent, dict)
                else None)
            open_tag = '<tg-emoji emoji-id="%s">' % doc
            close_tag = "</tg-emoji>"
        elif name in ("MessageEntityMentionName",
                      "InputMessageEntityMentionName"):
            uid = getattr(ent, "user_id", None)
            open_tag = '<a href="tg://user?id=%s">' % uid
            close_tag = "</a>"
        else:
            continue
        opens.setdefault(offset, []).append(open_tag)
        closes.setdefault(min(total, offset + length),
                          []).insert(0, close_tag)
    out = []
    for pos in range(total + 1):
        out.extend(closes.get(pos, []))
        out.extend(opens.get(pos, []))
        if pos < total:
            out.append(_escape_html(slice_units(pos, 1)))
    return "".join(out)


# --------------------------------------------------------------------------
# Message spec: one normalized shape for send/edit/reply/form/caption.
# The sidecar stops guessing: raw text + parse_mode + entities +
# premium_emoji + reply_to travel to Rust, which owns entity building.
# "html" stays as the back-compat pre-rendered field for html/auto.
# --------------------------------------------------------------------------

def _utf16_len(text):
    return len(str(text).encode("utf-16-le")) // 2


def _parse_mode_value(kwargs, default=None):
    """kwargs parse_mode -> html|markdown|none|auto. Not passed ->
    client default (html, MCUB ClientProxy); None -> none; () -> auto."""
    if "parse_mode" not in kwargs:
        if default is not None:
            return default
        return getattr(_STATE, "client_parse_mode", "html") or "html"
    value = kwargs.get("parse_mode")
    if value is None:
        return "none"
    if isinstance(value, (tuple, list)) and not value:
        return "auto"
    value = str(getattr(value, "value", value)).strip().lower()
    if value in ("md", "markdown", "markdownv2"):
        return "markdown"
    if value in ("html", "htm"):
        return "html"
    if value in ("none", "plain", "text", ""):
        return "none"
    if value == "auto":
        return "auto"
    return value


_PREMIUM_RE = re.compile(
    r"<tg-emoji\s+[^>]*emoji-id=[\"']?(\d+)[\"']?[^>]*>(.*?)</tg-emoji>"
    r"|<emoji\s+[^>]*document_id=[\"']?(\d+)[\"']?[^>]*>(.*?)</emoji>"
    r"|<a\s+[^>]*href=[\"']tg://emoji\?id=(\d+)[\"'][^>]*>(.*?)</a>",
    re.I | re.S)


def _premium_emoji(text):
    """Premium emoji in all three forms, offsets in UTF-16 units into
    the plain (tag-stripped) text, like Telegram entity offsets."""
    text = "" if text is None else str(text)
    found = []
    plain = []
    pos = 0
    for match in _PREMIUM_RE.finditer(text):
        plain.append(_strip_html(text[pos:match.start()]))
        doc_id = match.group(1) or match.group(3) or match.group(5)
        fallback = _strip_html(
            match.group(2) or match.group(4) or match.group(6) or "")
        offset = _utf16_len("".join(plain))
        found.append({"document_id": int(doc_id), "offset": offset,
                      "length": _utf16_len(fallback) or 2,
                      "fallback": fallback})
        plain.append(fallback)
        pos = match.end()
    return found


class _TLObject:
    """telethon.tl.tlobject.TLObject: base of every TL value the
    shim hands to modules (explicit Peer/User/Message/... classes
    and registry-created stub types alike), so
    isinstance(x, TLObject) holds in stub mode. CONSTRUCTOR_ID and
    _fields come from the generated TL registry
    (compats/telethon/tl_registry.py, layer 233) when it loads;
    unknown attributes are honest AttributeErrors, never invented
    truthy stubs. Binary TL serialization stays in the Rust core:
    __bytes__/_bytes raise instead of faking a payload."""

    CONSTRUCTOR_ID = 0
    SUBCLASS_OF_ID = 0
    _fields = ()

    def _tl_values(self):
        fields = type(self)._fields or ()
        values = {}
        for field in fields:
            if field in vars(self):
                values[field] = vars(self)[field]
            elif hasattr(type(self), field):
                values[field] = getattr(self, field)
        return values

    def to_dict(self):
        def conv(value):
            if isinstance(value, _TLObject):
                return value.to_dict()
            if isinstance(value, (list, tuple)):
                return [conv(v) for v in value]
            return value
        out = {"_": getattr(type(self), "_tl_name", type(self).__name__)}
        for field, value in self._tl_values().items():
            if value is not None:
                out[field] = conv(value)
        return out

    def stringify(self, indent=None):
        values = [(f, v) for f, v in self._tl_values().items()
                  if v is not None]
        if indent is None:
            return "%s(%s)" % (getattr(type(self), "_tl_name", type(self).__name__), ", ".join(
                "%s=%r" % item for item in values))
        pad = " " * indent
        lines = ["%s(" % getattr(type(self), "_tl_name", type(self).__name__)]
        lines.extend("%s%s=%r," % (pad, f, v) for f, v in values)
        lines.append(")")
        return "\n".join(lines)

    def __repr__(self):
        return self.stringify()

    def __eq__(self, other):
        if type(self) is not type(other):
            return NotImplemented
        if not type(self)._fields and not type(self).CONSTRUCTOR_ID:
            # Generic placeholder / unknown constructor: identity,
            # not "all empty objects are equal".
            return self is other
        return self._tl_values() == other._tl_values()

    def __hash__(self):
        if not type(self)._fields and not type(self).CONSTRUCTOR_ID:
            return object.__hash__(self)
        try:
            return hash((type(self).__name__,
                         tuple(sorted(self._tl_values().items()))))
        except TypeError:
            return object.__hash__(self)

    def __bytes__(self):
        raise NotImplementedError(
            "TL binary serialization is done by the RCUB core; "
            "pass the object to client(...) instead")

    _bytes = __bytes__


class _TLRequest(_TLObject):
    """telethon.tl.tlobject.TLRequest: base of tl.functions.*."""


TLObject = _TLObject
TLRequest = _TLRequest


def _tl_datetime(value):
    """Epoch int from Rust -> timezone-aware datetime (Telethon
    shape for Message.date/edit_date, Dialog.date, media date)."""
    if isinstance(value, (int, float)) and not isinstance(value, bool) \
            and value:
        return datetime.datetime.fromtimestamp(
            value, datetime.timezone.utc)
    return value


_ENTITY_FIELDS = {
    "MessageEntityCustomEmoji": ("offset", "length", "document_id"),
    "MessageEntityTextUrl": ("offset", "length", "url"),
    "MessageEntityMentionName": ("offset", "length", "user_id"),
    "InputMessageEntityMentionName": ("offset", "length", "user_id"),
    "MessageEntityPre": ("offset", "length", "language"),
    "MessageEntityBlockquote": ("offset", "length", "collapsed"),
    "MessageEntityBankCard": ("offset", "length"),
    "MessageEntityFormattedDate": (
        "offset", "length", "date", "relative", "short_time",
        "long_time", "short_date", "long_date", "day_of_week"),
    "MessageEntityDiffReplace": ("offset", "length", "old_text"),
    "MessageEntityDiffInsert": ("offset", "length"),
    "MessageEntityDiffDelete": ("offset", "length"),
    "MessageEntityTonAddress": ("offset", "length"),
}
_ENTITY_TYPE_NAMES = {
    "customemoji": "custom_emoji", "texturl": "text_url",
    "mentionname": "mention_name", "inputmentionname": "mention_name",
    "bankcard": "bank_card", "spoiler": "spoiler",
}


def _entity_type_name(name):
    raw = str(name or "")
    raw = re.sub(r"^MessageEntity", "", raw)
    raw = re.sub(r"^InputMessageEntity", "", raw)
    key = raw.replace("_", "").lower()
    if key in _ENTITY_TYPE_NAMES:
        return _ENTITY_TYPE_NAMES[key]
    return re.sub(r"(?<!^)(?=[A-Z])", "_", raw).lower()


class _MessageEntity(_TLObject):
    """Telethon MessageEntity* value (incoming and outgoing)."""

    _type = "unknown"
    _fields = ("offset", "length")

    def __init__(self, offset=0, length=0, *args, **fields):
        # Positional TL order: MessageEntityTextUrl(0, 5, url),
        # MessageEntityFormattedDate(0, 5, date), ...
        for field, value in zip(type(self)._fields[2:], args):
            fields.setdefault(field, value)
        self.offset = int(offset or 0)
        self.length = int(length or 0)
        self.document_id = fields.get("document_id")
        self.url = fields.get("url")
        self.user_id = fields.get("user_id")
        self.language = fields.get("language")
        self.collapsed = bool(fields.get("collapsed"))
        for key, value in fields.items():
            if not hasattr(self, key):
                setattr(self, key, value)
        for field in type(self)._fields:
            if field not in vars(self):
                setattr(self, field, None)

    @property
    def type(self):
        return self._type

    def to_dict(self):
        # Shim/Rust entity shape ({type, offset, length, ...}),
        # not the TLObject {"_": ...} shape: entity_json parsing
        # on the Rust side keys off "type".
        out = {"type": self._type, "offset": self.offset,
               "length": self.length}
        for key in ("document_id", "url", "user_id", "language",
                    "date", "old_text"):
            value = getattr(self, key, None)
            if value is not None:
                out[key] = value
        for key in ("collapsed", "relative", "short_time",
                    "long_time", "short_date", "long_date",
                    "day_of_week"):
            if getattr(self, key, None):
                out[key] = True
        return out


_ENTITY_CLASSES = {}


def _entity_class(type_name):
    cls_name = "MessageEntity" + "".join(
        part.capitalize() for part in str(type_name).split("_"))
    cls = _ENTITY_CLASSES.get(cls_name)
    if cls is None:
        cls = type(cls_name, (_MessageEntity,),
                   {"_type": _entity_type_name(type_name),
                    "_fields": _ENTITY_FIELDS.get(
                        cls_name, ("offset", "length")),
                    "__module__": "telethon.tl.types"})
        _ENTITY_CLASSES[cls_name] = cls
    return cls


for _ent_name in ("bold", "italic", "underline", "strike", "code", "pre",
                  "text_url", "url", "mention", "mention_name", "hashtag",
                  "cashtag", "bot_command", "email", "phone", "spoiler",
                  "custom_emoji", "blockquote", "bank_card", "unknown",
                  "formatted_date", "diff_insert", "diff_replace",
                  "diff_delete", "ton_address"):
    _entity_class(_ent_name)

# Input variant keeps its own class/identity (user_id is InputUser,
# not a bare long): isinstance checks must not see MentionName.
_ENTITY_CLASSES["InputMessageEntityMentionName"] = type(
    "InputMessageEntityMentionName", (_MessageEntity,),
    {"_type": "mention_name",
     "_fields": _ENTITY_FIELDS["InputMessageEntityMentionName"],
     "__module__": "telethon.tl.types"})


def _entity_from_dict(data):
    if isinstance(data, _MessageEntity):
        return data
    if not isinstance(data, dict):
        return None
    type_name = _entity_type_name(
        data.get("type") or data.get("__type__") or "unknown")
    fields = {k: v for k, v in data.items()
              if k not in ("type", "__type__", "offset", "length")}
    return _entity_class(type_name)(
        data.get("offset") or 0, data.get("length") or 0, **fields)


def _serialize_entity(entity):
    if entity is None:
        return None
    if isinstance(entity, _MessageEntity):
        return entity.to_dict()
    if isinstance(entity, dict):
        parsed = _entity_from_dict(entity)
        return parsed.to_dict() if parsed else None
    cls_name = type(entity).__name__
    fields = _ENTITY_FIELDS.get(cls_name, ("offset", "length"))
    values = {}
    args = getattr(entity, "_args", ()) or ()
    kwargs = getattr(entity, "_kwargs", {}) or {}
    for index, field in enumerate(fields):
        if field in kwargs:
            values[field] = kwargs[field]
        elif index < len(args):
            values[field] = args[index]
        else:
            values[field] = getattr(entity, field, None)
    out = {"type": _entity_type_name(
        getattr(entity, "_type", None) or cls_name),
        "offset": int(values.pop("offset") or 0),
        "length": int(values.pop("length") or 0)}
    for key, value in values.items():
        if value is not None:
            out[key] = _jsonable(value)
    return out


def _serialize_entities(entities):
    if not entities:
        return []
    return [e for e in (_serialize_entity(e) for e in entities) if e]


def _reply_to_spec(value, kwargs=None):
    """reply_to int|Message|header|dict + topic/quote kwargs ->
    {msg_id, top_id, quote, quote_offset} or None."""
    kwargs = kwargs or {}
    spec = {}
    if isinstance(value, dict):
        spec["msg_id"] = (value.get("msg_id") or value.get("reply_to_msg_id")
                          or value.get("id"))
        spec["top_id"] = (value.get("top_id")
                          or value.get("reply_to_top_id"))
        spec["quote"] = value.get("quote") or value.get("quote_text")
        spec["quote_offset"] = value.get("quote_offset")
    elif isinstance(value, int) and not isinstance(value, bool):
        spec["msg_id"] = value
    elif value is not None:
        msg_id = getattr(value, "reply_to_msg_id", None)
        if msg_id is None:
            msg_id = getattr(value, "id", None)
        spec["msg_id"] = msg_id
        spec["top_id"] = getattr(value, "reply_to_top_id", None)
        spec["quote"] = getattr(value, "quote_text", None)
        spec["quote_offset"] = getattr(value, "quote_offset", None)
        stub_kwargs = getattr(value, "_kwargs", None) or {}
        stub_args = getattr(value, "_args", None) or ()
        if stub_kwargs or stub_args:
            spec["msg_id"] = spec["msg_id"] or stub_kwargs.get(
                "reply_to_msg_id") or (stub_args[0] if stub_args else None)
            spec["top_id"] = spec["top_id"] or stub_kwargs.get(
                "reply_to_top_id")
            spec["quote"] = spec["quote"] or stub_kwargs.get("quote_text")
    if kwargs.get("reply_to_msg_id"):
        spec["msg_id"] = kwargs["reply_to_msg_id"]
    top = (kwargs.get("reply_to_top_id") or kwargs.get("top_id")
           or kwargs.get("comment_to") or kwargs.get("topic")
           or kwargs.get("message_thread_id"))
    if top:
        spec["top_id"] = top.id if hasattr(top, "id") else top
    if kwargs.get("quote"):
        spec["quote"] = kwargs["quote"]
    if kwargs.get("quote_offset") is not None:
        spec["quote_offset"] = kwargs["quote_offset"]
    spec = {k: v for k, v in spec.items() if v not in (None, 0, "")}
    for key in ("msg_id", "top_id", "quote_offset"):
        if key in spec:
            try:
                spec[key] = int(spec[key])
            except (TypeError, ValueError):
                spec.pop(key, None)
    return spec or None


def _schedule_value(value):
    if value is None:
        return None
    if isinstance(value, (int, float)):
        return int(value)
    if isinstance(value, datetime.timedelta):
        return int(time.time() + value.total_seconds())
    if isinstance(value, datetime.datetime):
        if value.tzinfo is None:
            value = value.replace(tzinfo=datetime.timezone.utc)
        return int(value.timestamp())
    return None


def _text_of(text):
    """Message-like -> its text. Modules pass the message object
    itself as caption/text (Telethon copies text+entities), or
    event.message (MCUB inner message); str() of the inner wrapper
    used to fall back to repr -> caption "Event(text=...)"."""
    if text is None or isinstance(text, str):
        return text or ""
    inner = getattr(text, "_event", None)
    if inner is not None and hasattr(inner, "text"):
        return inner.text or ""
    value = getattr(text, "text", None)
    if isinstance(value, str) and (
            hasattr(text, "chat_id") or hasattr(text, "sender_id")):
        return value
    value = getattr(text, "message", None)
    if isinstance(value, str) and hasattr(text, "chat_id"):
        return value
    if isinstance(text, (list, tuple)):
        return "\n".join(_text_of(item) for item in text if _text_of(item))
    return str(text)


def _msg_spec(text, kwargs=None, reply_default=None):
    """Normalized message fields shared by actions and outputs."""
    kwargs = kwargs or {}
    if not isinstance(text, (str, type(None))) and \
            not kwargs.get("formatting_entities") and \
            not kwargs.get("entities"):
        ents = getattr(getattr(text, "_event", text), "entities", None)
        if ents:
            kwargs = dict(kwargs, entities=ents)
    raw = _text_of(text)
    parse_mode = _parse_mode_value(kwargs)
    entities = _serialize_entities(
        kwargs.get("formatting_entities") or kwargs.get("entities"))
    if parse_mode in ("html", "auto"):
        rendered = _to_html(raw)
    else:
        rendered = _html.escape(raw, quote=False)
    reply_value = kwargs["reply_to"] if "reply_to" in kwargs else reply_default
    spec = {
        "text": _strip_html(raw) if parse_mode == "html" else raw,
        "raw_text": raw,
        "html": rendered,
        "parse_mode": parse_mode,
        "entities": entities,
        "premium_emoji": _premium_emoji(raw),
        "link_preview": kwargs.get("link_preview", True) is not False,
        "silent": bool(kwargs.get("silent")),
        "background": bool(kwargs.get("background")),
        "clear_draft": bool(kwargs.get("clear_draft")),
        "invert_media": bool(kwargs.get("invert_media")),
        "noforwards": bool(kwargs.get("noforwards")),
        "schedule": _schedule_value(kwargs.get("schedule")),
        "reply_to": _reply_to_spec(reply_value, kwargs),
        "reply_to_msg_id": (_reply_to_spec(reply_value, kwargs) or {})
        .get("msg_id"),
        "convert_emoji": kwargs.get(
            "convert_emoji", getattr(_STATE, "convert_emoji", None)),
    }
    if kwargs.get("send_as") is not None:
        spec["send_as"] = _peer_ref_fields(kwargs["send_as"])
    if kwargs.get("effect") is not None:
        spec["effect"] = _jsonable(kwargs["effect"])
    return spec


def _allow_spec(allow_user):
    """allow_user int|list|"all"|"owner"|None -> (allow_all, [ids]).
    "owner" is the force_me sentinel: only the owner may press, even
    before the owner id is known (-1 matches nobody, the owner check
    in _callback_allows lets the real owner through once learned)."""
    if allow_user == "all" or allow_user is True:
        return True, []
    if allow_user == "owner":
        return False, [getattr(_STATE, "owner_id", None) or -1]
    if allow_user is None or allow_user is False:
        return False, []
    if isinstance(allow_user, (list, tuple, set)):
        ids = []
        for item in allow_user:
            chat_id = _chat_id_from_ref(item)
            ids.append(abs(chat_id) if chat_id else item)
        return False, [int(i) for i in ids if isinstance(i, int)]
    chat_id = _chat_id_from_ref(allow_user)
    return False, [abs(chat_id)] if chat_id else []


def _allow_ids(value):
    """always_allow/allow_user value -> [ids], or None for "all"."""
    if value is True or value == "all":
        return None
    if value is None or value is False:
        return []
    _all, ids = _allow_spec(value)
    return None if _all else ids


_FORM_SECURITY_KEYS = ("force_me", "always_allow", "allow_user",
                       "manual_security", "disable_security")


def _resolve_allow_user(allow_user=None, always_allow=None,
                        disable_security=None, manual_security=None,
                        force_me=None, defaults=None):
    """Hikka inline security -> allow_user for the callback registry.

    force_me wins over everything: owner only, never "all".
    disable_security / always_allow=True: anyone.
    always_allow=[ids]: those ids in addition to allow_user/owner.
    manual_security: the module checks the presser itself, so the
    platform does not block anyone unless the button/form named an
    explicit allow_user. Form-level values arrive via `defaults`;
    an explicit button allow_user beats a form allow_user. The
    boolean flags use None as the not-named sentinel (PR#68): an
    explicit False on a button beats a True in the form defaults,
    where False-as-default used to OR the defaults back in."""
    defaults = defaults or {}

    def _flag(value, key):
        return value if value is not None else defaults.get(key)

    if _flag(force_me, "force_me"):
        return "owner"
    if _flag(disable_security, "disable_security"):
        return "all"
    extra = []
    for value in (always_allow, defaults.get("always_allow")):
        ids = _allow_ids(value)
        if ids is None:
            return "all"
        extra.extend(ids)
    base = allow_user if allow_user is not None \
        else defaults.get("allow_user")
    if _flag(manual_security, "manual_security"):
        if base is None:
            return "all"
    if base is None:
        return extra or None
    ids = _allow_ids(base)
    if ids is None:
        return "all"
    merged = list(dict.fromkeys(ids + extra))
    return merged or base


def _button_defaults_from(kwargs):
    """Security keys of inline.form/edit/reply -> defaults dict for
    every button of that form (None when the caller named none)."""
    keys = ("allow_user", "always_allow", "force_me",
            "manual_security", "disable_security", "on_unload")
    if not any(k in kwargs for k in keys):
        return None
    return {k: kwargs.get(k) for k in keys}


def _effective_form_security(form, kwargs, raw=None):
    """Unit form security + explicit edit overrides (PR#68).

    Returns (effective, explicit): `effective` is the full
    force_me/always_allow/allow_user/manual_security/
    disable_security state the edited form must run with;
    `explicit` is True when the edit itself named a security key
    with a non-None value (False/[] count, None is the not-named
    placeholder). `raw` is the unit's stored pre-resolution state
    when the form was created by this sidecar; without it the
    form dict's allow_user is already resolved ("all"/[ids]), so
    turning off the flag that produced that resolution must drop
    the stale resolved value instead of reopening the form."""
    form = form if isinstance(form, dict) else {}
    source = raw if isinstance(raw, dict) else form
    effective = {key: source.get(key) for key in _FORM_SECURITY_KEYS}
    explicit = False
    for key in _FORM_SECURITY_KEYS:
        if key in kwargs and kwargs[key] is not None:
            effective[key] = kwargs[key]
            explicit = True
    if explicit and not isinstance(raw, dict) \
            and kwargs.get("allow_user") is None:
        allow = effective.get("allow_user")
        if kwargs.get("disable_security") is False \
                and form.get("disable_security") and allow == "all":
            effective["allow_user"] = None
            allow = None
        if kwargs.get("manual_security") is False \
                and form.get("manual_security") and allow == "all":
            effective["allow_user"] = None
            allow = None
        if kwargs.get("manual_security") \
                and not effective.get("force_me") \
                and not effective.get("disable_security"):
            # Manual security opens the form to the module's own
            # check; a resolved allow list from the old state
            # would keep the platform gate shut.
            effective["allow_user"] = None
            allow = None
        if "always_allow" in kwargs \
                and kwargs["always_allow"] is not None:
            old_always = form.get("always_allow")
            if allow == "all" and (old_always is True
                                   or old_always == "all"):
                if not (kwargs["always_allow"] is True
                        or kwargs["always_allow"] == "all"):
                    effective["allow_user"] = None
            elif isinstance(allow, (list, tuple)):
                old_ids = set(_allow_ids(old_always) or [])
                if old_ids:
                    effective["allow_user"] = [
                        item for item in allow
                        if item not in old_ids]
    return effective, explicit


def _form_allow_value(resolved):
    """Resolved allow_user -> output form value: "all", [ids] or
    None (owner-only; the force_me owner sentinel -1 is dropped,
    the kernel gate always lets the owner through)."""
    allow_all, allow_ids = _allow_spec(resolved)
    if allow_all:
        return "all"
    return [i for i in allow_ids if i and i > 0] or None


_MEDIA_ATTRIBUTE_TYPES = {
    "imagesize": "DocumentAttributeImageSize",
    "animated": "DocumentAttributeAnimated",
    "sticker": "DocumentAttributeSticker",
    "video": "DocumentAttributeVideo",
    "audio": "DocumentAttributeAudio",
    "filename": "DocumentAttributeFilename",
    "hasstickers": "DocumentAttributeHasStickers",
    "custom_emoji": "DocumentAttributeCustomEmoji",
}


def _tl_instance(cls_name, fields):
    """Registry TL class instance from a field dict, or a plain
    namespace before the stub registry is installed."""
    factory = globals().get("_tl_type_class")
    if factory is None:
        return types.SimpleNamespace(**fields)
    cls = factory(cls_name)
    return cls(**{k: v for k, v in fields.items()
                  if k in cls._fields or not cls._fields})


def _media_attributes(value):
    result = []
    for item in value or []:
        if isinstance(item, dict):
            cls_name = _MEDIA_ATTRIBUTE_TYPES.get(
                str(item.get("type") or "").lower())
            if cls_name:
                result.append(_tl_instance(
                    cls_name,
                    {k: v for k, v in item.items() if k != "type"}))
                continue
        result.append(item)
    return result


def _media_sizes(value):
    result = []
    for item in value or []:
        if isinstance(item, dict) and ("w" in item or "h" in item):
            result.append(_tl_instance("PhotoSize", {
                "type": item.get("type") or "s",
                "w": item.get("w") or 0, "h": item.get("h") or 0,
                "size": item.get("size") or 0}))
        else:
            result.append(item)
    return result


class _Media(_TLObject):
    """Incoming media object (photo/document/video/...). Dict-backed:
    every field Rust sends is an attribute; kind flags drive watcher
    tags and event.photo/video/... slots. Photo/Document also accept
    the Telethon TL positional form Document(id, access_hash,
    file_reference, date, mime_type, size, dc_id, attributes)."""

    _kind = "media"
    _fields = ("id", "access_hash", "file_reference", "date")
    # Identity semantics: media objects are handles, not values.
    __eq__ = object.__eq__
    __hash__ = object.__hash__

    def __init__(self, data=None, kind=None, *args, **fields):
        if isinstance(data, int) and not isinstance(data, bool):
            # TL positional construction (types.Document(5, 999, ...)):
            # the second positional landed in `kind`.
            positional = (data,) + ((kind,) if kind is not None else ()) \
                + args
            data = dict(zip(type(self)._fields, positional))
            data.update(fields)
            kind = None
        elif fields:
            data = dict(data) if isinstance(data, dict) else {}
            data.update(fields)
        data = data if isinstance(data, dict) else {}
        self.kind = kind or data.get("kind") or self._kind
        self.id = data.get("id") or 0
        self.access_hash = data.get("access_hash")
        file_reference = data.get("file_reference")
        if isinstance(file_reference, str):
            # Rust sends base64; Telethon exposes bytes. _data keeps
            # the original string for the media_ref round-trip.
            try:
                file_reference = base64.b64decode(file_reference)
            except Exception:
                pass
        self.file_reference = file_reference
        self.date = _tl_datetime(data.get("date"))
        self.dc_id = data.get("dc_id")
        self.mime_type = data.get("mime_type")
        self.size = data.get("size")
        self.name = data.get("name") or data.get("file_name")
        self.duration = data.get("duration")
        self.width = data.get("width") or data.get("w")
        self.height = data.get("height") or data.get("h")
        self.attributes = _media_attributes(data.get("attributes"))
        self.thumbs = _media_sizes(data.get("thumbs"))
        self.sizes = _media_sizes(data.get("sizes")) or self.thumbs
        self.alt = data.get("alt") or (data.get("sticker") or {}).get("alt")
        self.animated = bool(data.get("animated") or data.get("gif")
                             or (data.get("sticker") or {}).get("animated"))
        self.voice = bool(data.get("voice"))
        self.round = bool(data.get("round") or data.get("video_note"))
        self.spoiler = bool(data.get("spoiler"))
        self.title = data.get("title")
        self.performer = data.get("performer")
        self.url = data.get("url")
        self._data = data
        for key, value in data.items():
            if not hasattr(self, key):
                setattr(self, key, value)

    def to_dict(self):
        out = dict(self._data)
        for key in ("kind", "id", "access_hash", "dc_id",
                    "mime_type", "size", "name", "duration",
                    "width", "height", "alt", "title", "performer",
                    "url", "spoiler", "voice", "round", "animated"):
            value = getattr(self, key, None)
            if value is not None:
                out[key] = value
        ref = getattr(self, "file_reference", None)
        if isinstance(ref, (bytes, bytearray)):
            out["file_reference"] = base64.b64encode(
                bytes(ref)).decode()
        elif ref is not None:
            out["file_reference"] = ref
        if getattr(self, "attributes", None):
            try:
                out["attributes"] = [_serialize_attribute(a)
                                     for a in self.attributes]
            except Exception:
                pass
        return out

    def __bool__(self):
        return True

    def __repr__(self):
        return "%s(id=%r, kind=%r, name=%r)" % (
            type(self).__name__, self.id, self.kind, self.name)


class Photo(_Media):
    _kind = "photo"
    _fields = ("id", "access_hash", "file_reference", "date", "sizes",
               "dc_id", "video_sizes", "has_stickers")


class Document(_Media):
    _kind = "document"
    _fields = ("id", "access_hash", "file_reference", "date",
               "mime_type", "size", "dc_id", "attributes", "thumbs",
               "video_thumbs")


class Sticker(_Media):
    _kind = "sticker"


class Video(_Media):
    _kind = "video"


class Audio(_Media):
    _kind = "audio"


class Voice(_Media):
    _kind = "voice"


class Gif(_Media):
    _kind = "gif"


_MEDIA_CLASSES = {"photo": Photo, "document": Document, "sticker": Sticker,
                  "video": Video, "audio": Audio, "voice": Voice,
                  "gif": Gif, "animation": Gif, "webpage": _Media,
                  "media": _Media}


def _media_from_value(value):
    """Rust media block (dict) or legacy placeholder string -> _Media."""
    if value is None or value is False:
        return None
    if isinstance(value, _Media):
        return value
    if isinstance(value, dict):
        if isinstance(value.get("photo"), dict) and \
                value.get("kind") in (None, "photo"):
            value = value["photo"]
        elif isinstance(value.get("document"), dict) and \
                value.get("kind") in (None, "document"):
            value = value["document"]
        kind = str(value.get("kind") or value.get("type") or "media")
        return _MEDIA_CLASSES.get(kind, _Media)(value, kind)
    if isinstance(value, str) and value:
        kind = value if value in _MEDIA_CLASSES else "media"
        return _MEDIA_CLASSES[kind]({}, kind)
    return _Media({}, "media")


def _attr_field(media, cls_name, field):
    for attr in getattr(media, "attributes", None) or ():
        if type(attr).__name__ == cls_name:
            value = getattr(attr, field, None)
            if value is not None:
                return value
    return None


class File:
    """ataraxiatl.tl.custom.file.File / Telethon custom File:
    File(photo|document|message_media) -> name/size/mime_type/ext/
    title/performer/duration/width/height/id/emoji from the media
    and its document attributes. Also event.file."""

    def __init__(self, media=None):
        inner = media
        # MessageMedia* wrapper / Event -> the photo/document inside.
        for slot in ("document", "photo"):
            candidate = getattr(inner, slot, None)
            if isinstance(candidate, _Media):
                inner = candidate
                break
        self.media = inner
        self.id = getattr(inner, "id", None)
        self.name = getattr(inner, "name", None) or _attr_field(
            inner, "DocumentAttributeFilename", "file_name")
        self.mime_type = getattr(inner, "mime_type", None)
        self.size = getattr(inner, "size", None)
        self.duration = getattr(inner, "duration", None) \
            or _attr_field(inner, "DocumentAttributeAudio", "duration") \
            or _attr_field(inner, "DocumentAttributeVideo", "duration")
        self.width = getattr(inner, "width", None) \
            or _attr_field(inner, "DocumentAttributeVideo", "w") \
            or _attr_field(inner, "DocumentAttributeImageSize", "w")
        self.height = getattr(inner, "height", None) \
            or _attr_field(inner, "DocumentAttributeVideo", "h") \
            or _attr_field(inner, "DocumentAttributeImageSize", "h")
        self.title = getattr(inner, "title", None) or _attr_field(
            inner, "DocumentAttributeAudio", "title")
        self.performer = getattr(inner, "performer", None) \
            or _attr_field(inner, "DocumentAttributeAudio", "performer")
        self.emoji = getattr(inner, "alt", None) or _attr_field(
            inner, "DocumentAttributeSticker", "alt") or _attr_field(
            inner, "DocumentAttributeCustomEmoji", "alt")
        self.animated = bool(getattr(inner, "animated", False))
        name = self.name or ""
        self.ext = ("." + name.rsplit(".", 1)[-1].lower()
                    if "." in name else
                    ".jpg" if isinstance(inner, Photo) else None)

    def __bool__(self):
        return self.media is not None

    def __repr__(self):
        return "File(name=%r, size=%r, mime_type=%r)" % (
            self.name, self.size, self.mime_type)


_FileInfo = File


class WebPage(_TLObject):
    """tl.types.WebPage: url/photo/document/attributes/title/..."""

    _fields = ("id", "url", "display_url", "type", "site_name",
               "title", "description", "photo", "embed_url",
               "embed_type", "embed_width", "embed_height",
               "duration", "author", "document", "cached_page",
               "attributes")

    def __init__(self, data=None, **fields):
        data = dict(data) if isinstance(data, dict) else {}
        data.update(fields)
        self.id = data.get("id") or 0
        self.url = data.get("url")
        self.display_url = data.get("display_url") or self.url
        self.type = data.get("type")
        self.site_name = data.get("site_name")
        self.title = data.get("title")
        self.description = data.get("description")
        self.photo = _media_from_value(data.get("photo")) \
            if data.get("photo") else None
        self.document = _media_from_value(data.get("document")) \
            if data.get("document") else None
        self.author = data.get("author")
        self.duration = data.get("duration")
        self.embed_url = data.get("embed_url")
        self.attributes = [
            _tl_value_from_dict(a) if isinstance(a, dict) else a
            for a in (data.get("attributes") or [])]
        self._data = data


class MessageMediaPhoto(Photo):
    """tl.types.MessageMediaPhoto: .photo (Photo), .video (live
    photo Document or None), .spoiler/.ttl_seconds. Inherits Photo
    so legacy media.id/kind/name access keeps working."""

    _fields = ("spoiler", "photo", "ttl_seconds", "live_photo",
               "video")

    def __init__(self, data=None, kind=None, *args, **fields):
        _photo_obj = fields.get("photo")
        if _photo_obj is not None and not isinstance(
                _photo_obj, dict):
            _inner = _photo_obj.to_dict() if hasattr(
                _photo_obj, "to_dict") else {}
            super().__init__(_inner, "photo")
            self.photo = _photo_obj
            self.video = fields.get("video")
            self.spoiler = bool(fields.get("spoiler"))
            self.ttl_seconds = fields.get("ttl_seconds")
            self.live_photo = bool(fields.get("live_photo"))
            self._data = _inner
        elif isinstance(data, dict) and isinstance(
                data.get("photo"), dict):
            inner = data["photo"]
            video = data.get("video")
            super().__init__(inner, "photo")
            self.photo = Photo(inner, "photo")
            self.video = _media_from_value(video) if video else None
            self.spoiler = bool(data.get("spoiler"))
            self.ttl_seconds = data.get("ttl_seconds")
            self.live_photo = bool(data.get("live_photo") or video)
            self._data = inner
        else:
            super().__init__(data, kind or "photo", *args, **fields)
            self.photo = Photo(self._data, "photo")
            self.video = _media_from_value(fields.get("video")) \
                if fields.get("video") else None
            self.spoiler = bool(fields.get("spoiler", self.spoiler))
            self.ttl_seconds = fields.get("ttl_seconds")
            self.live_photo = bool(fields.get("live_photo"))


class MessageMediaDocument(Document):
    """tl.types.MessageMediaDocument: .document (Document)."""

    _fields = ("nopremium", "spoiler", "video", "round", "voice",
               "document", "alt_documents", "video_cover",
               "video_timestamp", "ttl_seconds")

    def __init__(self, data=None, kind=None, *args, **fields):
        _doc_obj = fields.get("document")
        if _doc_obj is not None and not isinstance(_doc_obj, dict):
            _inner = _doc_obj.to_dict() if hasattr(
                _doc_obj, "to_dict") else {}
            super().__init__(_inner, _inner.get("kind") or kind
                             or "document")
            self.document = _doc_obj
            self._data = _inner
        elif isinstance(data, dict) and isinstance(
                data.get("document"), dict):
            inner = data["document"]
            super().__init__(inner, inner.get("kind") or kind
                             or "document")
            self.document = Document(
                inner, inner.get("kind") or "document")
            self._data = inner
        else:
            super().__init__(data, kind, *args, **fields)
            self.document = Document(self._data, self.kind)
        self.ttl_seconds = fields.get("ttl_seconds") \
            if fields else (data.get("ttl_seconds")
                            if isinstance(data, dict) else None)


class MessageMediaWebPage(_Media):
    """tl.types.MessageMediaWebPage: .webpage (WebPage)."""

    _fields = ("force_large_media", "force_small_media", "manual",
               "safe", "webpage")

    def __init__(self, data=None, kind=None, *args, **fields):
        data = dict(data) if isinstance(data, dict) else {}
        super().__init__(data, "webpage")
        page = data.get("webpage")
        self.webpage = page if isinstance(page, WebPage) else \
            WebPage(page if isinstance(page, dict) else data)
        self.url = self.webpage.url
        self.force_large_media = bool(data.get("force_large_media"))
        self.force_small_media = bool(data.get("force_small_media"))


class MessageMediaPaidMedia(_Media):
    """tl.types.MessageMediaPaidMedia: .extended_media items each
    carry .media (MessageMediaPhoto/Document or preview)."""

    _fields = ("stars_amount", "extended_media")

    def __init__(self, data=None, kind=None, *args, **fields):
        data = dict(data) if isinstance(data, dict) else {}
        super().__init__(data, "paid_media")
        self.stars_amount = data.get("stars_amount")
        self.extended_media = []
        for item in data.get("extended_media") or []:
            if isinstance(item, dict):
                media = _message_media_from_value(
                    item.get("media") or item)
                self.extended_media.append(types.SimpleNamespace(
                    media=media,
                    w=item.get("w"), h=item.get("h"),
                    duration=item.get("duration")))
            else:
                self.extended_media.append(item)


def _message_media_from_value(value):
    """Rust media dict -> Telethon MessageMedia* wrapper (isinstance
    checks in modules must hold), inner Photo/Document inside."""
    if value is None or value is False:
        return None
    if isinstance(value, (MessageMediaPhoto, MessageMediaDocument,
                          MessageMediaWebPage,
                          MessageMediaPaidMedia)):
        return value
    if isinstance(value, _Media):
        if isinstance(value, Photo):
            return MessageMediaPhoto(value._data, "photo")
        return MessageMediaDocument(value._data, value.kind)
    if isinstance(value, dict):
        kind = str(value.get("kind") or value.get("type") or "media")
        if kind == "photo":
            return MessageMediaPhoto(value, "photo")
        if kind == "webpage":
            return MessageMediaWebPage(value)
        if kind in ("paid_media", "paid"):
            return MessageMediaPaidMedia(value)
        if kind in ("document", "sticker", "video", "audio",
                    "voice", "gif", "animation"):
            return MessageMediaDocument(value, kind)
        return _media_from_value(value)
    return _media_from_value(value)


class InputPeerUser(_TLObject):
    _fields = ("user_id", "access_hash")

    def __init__(self, user_id=0, access_hash=0):
        self.user_id = int(user_id or 0)
        self.access_hash = access_hash or 0
        self.kind = "user"

    @property
    def chat_id(self):
        return self.user_id


class InputPeerChat(_TLObject):
    _fields = ("chat_id",)

    def __init__(self, chat_id=0):
        # TL field is the bare id; marked form is derived where
        # the shim needs a dialog id (_chat_id_from_ref).
        self.chat_id = abs(int(chat_id or 0))
        self.kind = "chat"


class InputPeerChannel(_TLObject):
    _fields = ("channel_id", "access_hash")

    def __init__(self, channel_id=0, access_hash=0):
        self.channel_id = abs(int(channel_id or 0))
        self.access_hash = access_hash or 0
        self.kind = "channel"

    @property
    def chat_id(self):
        return int("-100" + str(self.channel_id)) if self.channel_id else 0


class InputPeerSelf(InputPeerUser):
    _fields = ()

    def __init__(self):
        super().__init__(getattr(_STATE, "owner_id", None) or 0)


class TotalList(list):
    """Telethon TotalList: get_messages/get_dialogs/get_participants/
    get_profile_photos/get_stories results carry .total (the full
    count, which may exceed len() when limit cut the page)."""

    def __init__(self, items=(), total=None):
        super().__init__(items)
        self.total = int(total) if total is not None else len(self)


class _AsyncIter:
    """Telethon iter_* result: async iterator with .total (known
    after the first fetch; the sidecar fetches one page per RPC, so
    it is set as soon as iteration starts)."""

    def __init__(self, coro_factory):
        self._factory = coro_factory
        self._items = None
        self._index = 0
        self.total = None

    def __aiter__(self):
        return self

    async def __anext__(self):
        if self._items is None:
            result = await self._factory()
            if isinstance(result, TotalList):
                self.total = result.total
                self._items = list(result)
            else:
                self._items = list(result or [])
                self.total = len(self._items)
        if self._index >= len(self._items):
            raise StopAsyncIteration
        item = self._items[self._index]
        self._index += 1
        return item

    async def collect(self):
        return [item async for item in self]


class Dialog:
    """iter_dialogs item: id is the marked chat id, entity is inside."""

    def __init__(self, data):
        if isinstance(data, dict) and isinstance(data.get("entity"), dict):
            entity_data = data["entity"]
            meta = data
        elif isinstance(data, dict):
            entity_data = data
            meta = {}
        else:
            entity_data = {}
            meta = {}
        self.entity = Entity.from_dict(entity_data)
        self.id = self.entity.chat_id
        self.name = meta.get("name") or self.entity.title \
            or self.entity.first_name or ""
        self.title = self.entity.title or self.name
        self.unread_count = meta.get("unread_count") or 0
        self.unread_mentions_count = meta.get("unread_mentions_count") or 0
        self.pinned = bool(meta.get("pinned"))
        self.archived = bool(meta.get("archived"))
        self.draft = meta.get("draft")
        self.date = _tl_datetime(meta.get("date"))
        self.message = _event_from_dict(meta["last_message"]) \
            if isinstance(meta.get("last_message"), dict) else None
        self.is_user = self.entity.kind == "user"
        self.is_group = self.entity.kind == "chat" or bool(
            getattr(self.entity, "megagroup", False))
        self.is_channel = self.entity.kind == "channel" and not self.is_group

    @property
    def input_entity(self):
        return self.entity.input_entity

    def __repr__(self):
        return "Dialog(id=%r, name=%r)" % (self.id, self.name)


class _Rights(_TLObject):
    _fields = ()

    def __init__(self, *args, **kwargs):
        for index, field in enumerate(self._fields):
            if field in kwargs:
                value = kwargs[field]
            elif index < len(args):
                value = args[index]
            else:
                value = None
            setattr(self, field, value)

    def to_dict(self):
        return {f: getattr(self, f) for f in self._fields
                if getattr(self, f) is not None}

    @classmethod
    def from_value(cls, value):
        if isinstance(value, cls):
            return value
        if isinstance(value, dict):
            return cls(**{k: v for k, v in value.items()
                          if k in cls._fields})
        return cls()


class ChatAdminRights(_Rights):
    _fields = ("change_info", "post_messages", "edit_messages",
               "delete_messages", "ban_users", "invite_users",
               "pin_messages", "add_admins", "anonymous", "manage_call",
               "other", "manage_topics", "post_stories", "edit_stories",
               "delete_stories", "manage_direct_messages",
               "manage_ranks", "manage_linked_peers",
               "manage_welcome_messages")


class ChatBannedRights(_Rights):
    _fields = ("until_date", "view_messages", "send_messages",
               "send_media", "send_stickers", "send_gifs", "send_games",
               "send_inline", "embed_links", "send_polls",
               "change_info", "invite_users", "pin_messages",
               "manage_topics", "send_photos", "send_videos",
               "send_roundvideos", "send_audios", "send_voices",
               "send_docs", "send_plain", "edit_rank",
               "send_reactions", "manage_linked_peers")


class ParticipantPermissions:
    """get_permissions result: is_creator/is_admin + rights."""

    def __init__(self, data=None):
        data = data if isinstance(data, dict) else {}
        participant = data.get("participant") or data
        self.participant = types.SimpleNamespace(**participant) \
            if isinstance(participant, dict) else participant
        ptype = str(participant.get("type") or data.get("type") or "")
        self.is_creator = bool(data.get("is_creator")
                               or ptype == "creator")
        self.is_admin = bool(data.get("is_admin") or self.is_creator
                             or ptype == "admin")
        self.admin_rights = ChatAdminRights.from_value(
            participant.get("admin_rights") or data.get("admin_rights"))
        self.banned_rights = ChatBannedRights.from_value(
            participant.get("banned_rights") or data.get("banned_rights"))
        self.rank = participant.get("rank") or data.get("rank")
        self._data = data


class _UploadedFile:
    """upload_file handle: pass back into send_file/raw requests."""

    def __init__(self, result, name=None):
        result = result if isinstance(result, dict) else {}
        self.token = (result.get("uploaded_token") or result.get("token")
                      or result.get("handle"))
        self.id = result.get("id") or 0
        self.name = result.get("name") or result.get("file_name") or name
        self.size = result.get("size")
        self.path = result.get("path")
        self._result = result

    def to_dict(self):
        return {"uploaded_token": self.token, "id": self.id,
                "name": self.name, "size": self.size, "path": self.path}

    def __bool__(self):
        return bool(self.token or self.path or self.id)

    def __repr__(self):
        return "InputFile(name=%r, size=%r)" % (self.name, self.size)


async def _maybe_await(value):
    if inspect.isawaitable(value):
        return await value
    return value


def _call_with_arity(func, *candidates):
    """Call func with as many of candidates as its signature accepts."""
    try:
        sig = inspect.signature(func)
    except (TypeError, ValueError):
        return func(*candidates)
    params = list(sig.parameters.values())
    if any(p.kind == inspect.Parameter.VAR_POSITIONAL for p in params):
        return func(*candidates)
    positional = [p for p in params if p.kind in (
        inspect.Parameter.POSITIONAL_ONLY,
        inspect.Parameter.POSITIONAL_OR_KEYWORD)]
    return func(*candidates[:len(positional)])


def _call_callback(func, owner, *args):
    """MCUB callback convention: full arity gets (owner, *args),
    shorter signatures get the leading args without owner —
    on_change(old, new) / (key, old, new), on_click(event),
    custom_handler(event)."""
    try:
        sig = inspect.signature(func)
    except (TypeError, ValueError):
        return func(owner, *args)
    params = list(sig.parameters.values())
    if any(p.kind == inspect.Parameter.VAR_POSITIONAL for p in params):
        return func(owner, *args)
    positional = [p for p in params if p.kind in (
        inspect.Parameter.POSITIONAL_ONLY,
        inspect.Parameter.POSITIONAL_OR_KEYWORD)]
    n = len(positional)
    if n >= len(args) + 1:
        return func(owner, *args)
    return func(*args[:n])


def _resolve_ui_value(value, owner=None):
    if callable(value):
        try:
            return _call_with_arity(value, owner)
        except Exception:
            return None
    return value


def _ui_visible(show_if, owner=None):
    if callable(show_if):
        try:
            return bool(_call_with_arity(show_if, owner))
        except Exception:
            return True
    return bool(show_if)


# --------------------------------------------------------------------------
# Database: one JSON file {"db": {owner: {key: value}}, "config": {...},
# "installed": [module names]}. Hikka-style sync get/set returns native
# objects; MCUB-style async db_get returns str|None like the original
# (non-str values are JSON-dumped), db_set stores the native value.
# --------------------------------------------------------------------------

class PointerList(list):
    def __init__(self, setter, initial=None):
        super().__init__(initial or [])
        self._setter = setter

    def _save(self):
        self._setter(list(self))

    @property
    def data(self):
        return list(self)

    @data.setter
    def data(self, value):
        list.clear(self)
        list.extend(self, value or [])
        self._save()

    def append(self, v):
        list.append(self, v); self._save()

    def extend(self, v):
        list.extend(self, v); self._save()

    def insert(self, i, v):
        list.insert(self, i, v); self._save()

    def remove(self, v):
        list.remove(self, v); self._save()

    def pop(self, i=-1):
        v = list.pop(self, i); self._save(); return v

    def clear(self):
        list.clear(self); self._save()

    def __setitem__(self, i, v):
        list.__setitem__(self, i, v); self._save()

    def __delitem__(self, i):
        list.__delitem__(self, i); self._save()

    def __iadd__(self, other):
        list.__iadd__(self, other); self._save(); return self

    def sort(self, **kwargs):
        list.sort(self, **kwargs); self._save()

    def reverse(self):
        list.reverse(self); self._save()

    def __imul__(self, n):
        list.__imul__(self, n); self._save(); return self


class PointerDict(dict):
    def __init__(self, setter, initial=None):
        super().__init__(initial or {})
        self._setter = setter

    def _save(self):
        self._setter(dict(self))

    @property
    def data(self):
        return dict(self)

    @data.setter
    def data(self, value):
        dict.clear(self)
        dict.update(self, value or {})
        self._save()

    def __setitem__(self, k, v):
        dict.__setitem__(self, k, v); self._save()

    def __delitem__(self, k):
        dict.__delitem__(self, k); self._save()

    def update(self, *a, **k):
        dict.update(self, *a, **k); self._save()

    def setdefault(self, k, default=None):
        v = dict.setdefault(self, k, default); self._save(); return v

    def pop(self, k, default=None):
        v = dict.pop(self, k, default); self._save(); return v

    def clear(self):
        dict.clear(self); self._save()

    def popitem(self):
        item = dict.popitem(self); self._save(); return item


class _DbBucket(dict):
    def __init__(self, db, owner):
        super().__init__(db._data["db"].get(owner) or {})
        self._db = db
        self._owner = owner

    def __setitem__(self, k, v):
        dict.__setitem__(self, k, v)
        self._db.set(self._owner, k, v)

    def __delitem__(self, k):
        dict.__delitem__(self, k)
        self._db.delete(self._owner, k)

    def update(self, *a, **k):
        other = dict(*a, **k)
        for key, value in other.items():
            self[key] = value

    def pop(self, k, default=None):
        if k in self:
            value = dict.pop(self, k)
            self._db.delete(self._owner, k)
            return value
        return default

    def clear(self):
        for key in list(self.keys()):
            del self[key]

    def setdefault(self, k, default=None):
        if k not in self:
            self[k] = default
        return self[k]


def _atomic_write_json(path, data, indent=None):
    """Crash-safe JSON write: tmp file in the same directory, fsync,
    0600 (db/config hold module secrets), os.replace, dir fsync."""
    tmp = path + ".tmp"
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            json.dump(data, f, ensure_ascii=False, indent=indent)
            f.flush()
            os.fsync(f.fileno())
        os.chmod(tmp, 0o600)
        os.replace(tmp, path)
    except Exception:
        try:
            os.unlink(tmp)
        except Exception:
            pass
        raise
    try:
        dir_fd = os.open(os.path.dirname(os.path.abspath(path)),
                         os.O_RDONLY)
        try:
            os.fsync(dir_fd)
        finally:
            os.close(dir_fd)
    except Exception:
        pass


class Database:
    def __init__(self, path):
        self._path = path
        self._defer = 0
        self._dirty = False
        self._dirty_configs = {}
        self._kernel_cache = None
        self._data = {"db": {}, "config": {}, "installed": []}
        try:
            with open(path, "r", encoding="utf-8") as f:
                raw = json.load(f)
            if isinstance(raw, dict):
                for key in self._data:
                    if isinstance(raw.get(key), type(self._data[key])):
                        self._data[key] = raw[key]
        except Exception:
            pass

    def begin_defer(self):
        self._defer += 1

    def flush_deferred(self):
        self._defer = max(0, self._defer - 1)
        if self._defer:
            return
        if self._dirty:
            self._dirty = False
            self._save_now()
        if self._dirty_configs:
            configs = self._dirty_configs
            self._dirty_configs = {}
            self._write_kernel_configs(configs)

    def _save(self):
        if self._defer:
            self._dirty = True
            return
        self._save_now()

    def _save_now(self):
        try:
            _atomic_write_json(self._path, _jsonable(self._data))
        except Exception as e:
            _log("db save failed: %s" % e)

    # hikka-style sync API
    def _legacy_owners(self, owner):
        # Ataraxia Database._get_raw: ataraxia.* falls back to the
        # legacy elys./heroku./hikka./legacy./ftg. owners (and
        # AtaraxiaX -> ElysX/HerokuX/HikkaX) so migrated installs
        # keep their settings. The elys.* buckets are persisted
        # data only (tsec rules, content channel); the Elys compat
        # itself was removed and writes go to ataraxia.*.
        if isinstance(owner, str) and owner.startswith("ataraxia."):
            suffix = owner[9:]
            return [pfx + suffix for pfx in
                    ("elys.", "heroku.", "hikka.", "legacy.", "ftg.")]
        if isinstance(owner, str) and owner.startswith("Ataraxia"):
            return [pfx + owner[8:] for pfx in
                    ("Elys", "Heroku", "Hikka")]
        return []

    def get(self, owner, key=None, default=None):
        if key is None:
            if owner in self._data["db"]:
                return _dejsonable(self._data["db"].get(owner, default))
            for legacy in self._legacy_owners(owner):
                if legacy in self._data["db"]:
                    return _dejsonable(self._data["db"][legacy])
            return default
        for candidate in [owner] + self._legacy_owners(owner):
            bucket = self._data["db"].get(candidate) or {}
            if key in bucket:
                return _dejsonable(bucket[key])
            # After restart int keys came back as JSON strings.
            if str(key) in bucket:
                return _dejsonable(bucket[str(key)])
        return default

    def update(self, *args, **kwargs):
        """Ataraxia dict-style update({owner: {...}}) plus sidecar
        forms update(owner, {k: v}) / update(owner, key, value)."""
        if args and isinstance(args[0], str):
            owner = args[0]
            if len(args) >= 3:
                return self.set(owner, args[1], args[2])
            mapping = dict(args[1]) if len(args) > 1 else {}
            mapping.update(kwargs)
            for key, value in mapping.items():
                self.set(owner, key, value)
            return True
        items = dict(*args, **kwargs)
        for owner, value in items.items():
            if isinstance(value, dict):
                for key, item in value.items():
                    self.set(owner, key, item)
            else:
                self.set(owner, value)
        return True

    async def init(self, *args, **kwargs):
        """Ataraxia Database.init: no redis/file re-read in RCUB
        (the sidecar db is already loaded); report content-channel
        state without creating anything at import/init time."""
        return bool(self.get("ataraxia.forums", "channel_id", None)
                    or self.get("heroku.forums", "channel_id", None))

    def _content_channel_id(self):
        # elys.forums last: legacy bucket from before the Elys
        # compat was removed (read-only migration fallback).
        for owner in ("ataraxia.forums", "heroku.forums",
                      "hikka.forums", "elys.forums"):
            cid = self.get(owner, "channel_id", None)
            if cid:
                return cid
        return None

    async def ensure_content_channel(self, *args, **kwargs):
        """Existing content channel entity, creating the forum via
        utils.asset_channel when none is recorded.
        Returns the entity, or None when no client is available."""
        client = globals().get("_CLIENT")
        cid = self._content_channel_id()
        if cid:
            if client is None:
                return cid
            try:
                return await client.get_entity(cid)
            except Exception:
                pass
        asset_channel = globals().get("_asset_channel")
        if client is None or asset_channel is None:
            return None
        peer, _created = await asset_channel(
            client, kwargs.get("title") or "ataraxia-userbot",
            kwargs.get("description")
            or "Content related to Ataraxia will be here",
            silent=True, invite_bot=True, forum=True,
            hide_general=True)
        peer_id = getattr(peer, "id", None) or peer
        if peer_id:
            self.set("ataraxia.forums", "channel_id", int(peer_id))
            if not self.get("ataraxia.forums", "forums_cache", None):
                self.set("ataraxia.forums", "forums_cache",
                         {"ataraxia-userbot": {}})
        return peer

    async def _assets_topic_id(self, channel_id):
        # Legacy elys.forums cache included via _legacy_owners.
        cache = self.get("ataraxia.forums", "forums_cache", {}) or {}
        if isinstance(cache, dict):
            for topics in cache.values():
                if isinstance(topics, dict) and topics.get("Assets"):
                    return topics["Assets"]
        topic_fn = globals().get("_asset_forum_topic")
        client = globals().get("_CLIENT")
        if topic_fn is None or client is None:
            return None
        try:
            topic = await topic_fn(
                client, self, channel_id, "Assets",
                description="Assets stored by modules")
        except Exception as e:
            _log("database assets topic failed: %s" % e)
            return None
        topic_id = getattr(topic, "id", None)
        if topic_id:
            cache = cache if isinstance(cache, dict) else {}
            cache.setdefault("ataraxia-userbot", {})["Assets"] = \
                topic_id
            self.set("ataraxia.forums", "forums_cache", cache)
        return topic_id

    async def store_asset(self, message, *args, **kwargs):
        """Forward/copy a message (or file) into the Assets topic of
        the content channel; returns the stored message id."""
        client = globals().get("_CLIENT")
        if client is None:
            raise RuntimeError("store_asset: no client in sidecar")
        channel = await self.ensure_content_channel()
        channel_id = getattr(channel, "id", None) or channel \
            or self._content_channel_id()
        if not channel_id:
            raise RuntimeError(
                "store_asset: no content channel available")
        topic_id = await self._assets_topic_id(channel_id)
        event_cls = globals().get("Event")
        if event_cls is not None and isinstance(message, event_cls):
            sent = await client.send_message(
                channel_id, message, reply_to=topic_id)
        elif isinstance(message, str) and not os.path.exists(message) \
                and not message.startswith(("http://", "https://")):
            sent = await client.send_message(
                channel_id, message, reply_to=topic_id)
        else:
            sent = await client.send_message(
                channel_id, file=message, force_document=True,
                reply_to=topic_id)
        return getattr(sent, "id", None) or sent

    async def fetch_asset(self, asset_id, *args, **kwargs):
        """Message previously stored by store_asset, or None."""
        client = globals().get("_CLIENT")
        if client is None:
            raise RuntimeError("fetch_asset: no client in sidecar")
        channel_id = self._content_channel_id()
        if not channel_id:
            channel = await self.ensure_content_channel()
            channel_id = getattr(channel, "id", None) or channel
        if not channel_id:
            return None
        topic_id = await self._assets_topic_id(channel_id)
        try:
            asset = await client.get_messages(
                channel_id, reply_to=topic_id, ids=[asset_id])
        except TypeError:
            asset = await client.get_messages(
                channel_id, ids=[asset_id])
        if isinstance(asset, (list, tuple)):
            return asset[0] if asset else None
        return asset

    def set(self, owner, key, value=None):
        # Keep native objects in memory (int dict keys, bytes,
        # tuples); _jsonable only at file write.
        if value is None and isinstance(key, dict):
            self._data["db"][owner] = key
        else:
            self._data["db"].setdefault(owner, {})[key] = value
        self._save()
        return True

    def delete(self, owner, key=None):
        bucket = self._data["db"].get(owner) or {}
        if key is None:
            self._data["db"].pop(owner, None)
        else:
            bucket.pop(key, None)
        self._save()
        return True

    def pointer(self, owner, key, default=None, item_type=None):
        value = self.get(owner, key, default)
        setter = lambda v: self.set(owner, key, v)
        if isinstance(value, dict):
            return PointerDict(setter, value)
        if isinstance(value, list):
            return PointerList(setter, value)
        if isinstance(default, dict):
            return PointerDict(setter, default)
        return PointerList(setter, default if isinstance(default, list) else [])

    def __getitem__(self, owner):
        return _DbBucket(self, owner)

    def __setitem__(self, owner, value):
        self.set(owner, value)

    def setdefault(self, owner, default=None):
        if owner not in self._data["db"]:
            self._data["db"][owner] = _jsonable(default or {})
            self._save()
        return _DbBucket(self, owner)

    def keys(self):
        return list(self._data["db"].keys())

    def save(self):
        self._save()
        return True

    # MCUB-style async API (db_get returns str|None, like the original)
    async def db_get(self, module, key, default=None):
        value = self.get(module, key, _UNSET)
        if value is _UNSET:
            return default
        if value is None or isinstance(value, str):
            return value
        return json.dumps(value, ensure_ascii=False)

    async def db_set(self, module, key, value):
        self.set(module, key, value)

    async def db_delete(self, module, key):
        self.delete(module, key)

    async def db_get_module_keys(self, module):
        return list((self._data["db"].get(module) or {}).keys())

    async def async_get(self, module, key, default=None):
        return self.get(module, key, default)

    async def async_set(self, module, key, value):
        self.set(module, key, value)

    # config + installed bookkeeping
    def _kernel_config_path(self):
        # Next to the sidecar db (the RCUB dir on device), not cwd:
        # cwd may differ from the install dir and polluted tests.
        return os.environ.get("RCUB_CONFIG") or os.path.join(
            os.path.dirname(os.path.abspath(_DB_PATH)), "config.json")

    def _kernel_config(self):
        # Content-cached: get_config used to re-parse the whole
        # config.json for every module bind at startup. The key is
        # the raw file bytes, not mtime: a same-size edit landing
        # inside one mtime tick (coarse filesystem granularity)
        # used to be invisible to an mtime-only cache forever.
        # config.json is a few KB, so reading it per call is cheap;
        # the JSON parse is what the cache actually saves.
        path = self._kernel_config_path()
        try:
            with open(path, "rb") as f:
                raw = f.read()
        except Exception:
            return {}
        if self._kernel_cache and self._kernel_cache[0] == raw:
            return self._kernel_cache[1]
        try:
            kernel = json.loads(raw.decode("utf-8"))
            if not isinstance(kernel, dict):
                kernel = {}
        except Exception:
            kernel = {}
        self._kernel_cache = (raw, kernel)
        return kernel

    def _kernel_config_fresh(self):
        # Whole-file writers must merge into what is on disk NOW,
        # not the mtime cache: a stale cached snapshot resurrects
        # keys Rust already changed (command_prefix "w" came back
        # this way after the base-prefix migration reset it).
        path = self._kernel_config_path()
        try:
            with open(path, "rb") as f:
                raw = f.read()
            kernel = json.loads(raw.decode("utf-8"))
            if not isinstance(kernel, dict):
                kernel = {}
        except Exception:
            raw = None
            kernel = {}
        self._kernel_cache = (raw, kernel) if raw is not None else None
        return kernel

    def get_config(self, module):
        # Merge kernel config.json module_configs (what .cfg edits)
        # over the sidecar copy: they used to be separate stores, so
        # .cfg changes never reached modules.
        merged = dict(self._data["config"].get(module) or {})
        stored = ((self._kernel_config().get("module_configs") or {})
                  .get(module) or {})
        if isinstance(stored, dict):
            merged.update(stored)
        if module in self._dirty_configs:
            merged.update(self._dirty_configs[module])
        return merged

    def _write_kernel_configs(self, configs):
        try:
            path = self._kernel_config_path()
            kernel = dict(self._kernel_config_fresh())
            module_configs = dict(kernel.get("module_configs") or {})
            for module, data in configs.items():
                module_configs[module] = _jsonable(data)
            kernel["module_configs"] = module_configs
            _atomic_write_json(path, kernel, indent=2)
            self._kernel_cache = None
        except Exception:
            pass

    def set_config(self, module, data):
        data = _jsonable(data)
        # Steady-state restart: both stores already hold exactly
        # this data (every module bind republishes its config).
        # Skipping keeps flush_deferred from rewriting the whole
        # .rcub_db.json + config.json on every boot for nothing.
        kernel_stored = ((self._kernel_config()
                          .get("module_configs") or {}).get(module))
        sidecar_same = self._data["config"].get(module) == data
        kernel_same = kernel_stored == data
        if sidecar_same and kernel_same:
            return
        if not sidecar_same:
            self._data["config"][module] = data
            self._save()
        if kernel_same:
            return
        if self._defer:
            # Startup: one config.json rewrite for all modules at
            # flush, not one full read+write per module bind.
            self._dirty_configs[module] = data
        else:
            self._write_kernel_configs({module: data})

    def delete_config(self, module):
        existed = module in self._data["config"]
        self._data["config"].pop(module, None)
        self._dirty_configs.pop(module, None)
        try:
            path = self._kernel_config_path()
            kernel = dict(self._kernel_config_fresh())
            module_configs = dict(kernel.get("module_configs") or {})
            if module in module_configs:
                existed = True
                module_configs.pop(module, None)
                kernel["module_configs"] = module_configs
                _atomic_write_json(path, kernel, indent=2)
                self._kernel_cache = None
        except Exception:
            pass
        if existed:
            self._save()
        return existed

    def is_installed(self, module):
        return module in self._data["installed"]

    def mark_installed(self, module):
        if module not in self._data["installed"]:
            self._data["installed"].append(module)
            self._save()


_DB = Database(_DB_PATH)

# --------------------------------------------------------------------------
# Validators + ModuleConfig (module_config.py / hikka_compat validators)
# --------------------------------------------------------------------------

class ValidationError(Exception):
    pass


class Validator:
    internal_id = "Validator"
    secret = False

    def __init__(self, default=None, doc=None, internal_id=None):
        self.default = default
        self.doc = doc or {"en": ""}
        if internal_id:
            self.internal_id = internal_id

    def validate(self, value):
        return value

    def to_python(self, value):
        return self.validate(value)

    def to_storage(self, value):
        return _jsonable(value)

    @property
    def type_name(self):
        return getattr(self, "internal_id", type(self).__name__)


class Boolean(Validator):
    internal_id = "Boolean"

    def validate(self, value):
        if isinstance(value, bool):
            return value
        if isinstance(value, str):
            v = value.strip().lower()
            if v in ("true", "1", "yes", "on", "y"):
                return True
            if v in ("false", "0", "no", "off", "n"):
                return False
        if isinstance(value, (int, float)):
            return bool(value)
        raise ValidationError("Expected boolean, got %s" % type(value).__name__)


class Integer(Validator):
    internal_id = "Integer"

    def __init__(self, default=None, min=None, max=None, **kw):
        super().__init__(default, doc=kw.get("doc"))
        self.min = min if min is not None else kw.get("minimum")
        self.max = max if max is not None else kw.get("maximum")
        self.minimum = self.min
        self.maximum = self.max
        self.digits = kw.get("digits")

    def validate(self, value):
        if value is None:
            return None
        if isinstance(value, bool):
            raise ValidationError("Expected integer, got bool")
        if isinstance(value, float) and not value.is_integer():
            raise ValidationError("Expected integer, got non-integral float")
        try:
            val = int(value)
        except (TypeError, ValueError):
            raise ValidationError(
                "Expected integer, got %s" % type(value).__name__)
        if self.min is not None and val < self.min:
            raise ValidationError("Value must be >= %s" % self.min)
        if self.max is not None and val > self.max:
            raise ValidationError("Value must be <= %s" % self.max)
        if self.digits is not None and len(str(abs(val))) != self.digits:
            raise ValidationError(
                "Value must have exactly %s digits" % self.digits)
        return val


class Float(Validator):
    internal_id = "Float"

    def __init__(self, default=None, min=None, max=None, **kw):
        super().__init__(default, doc=kw.get("doc"))
        self.min = min if min is not None else kw.get("minimum")
        self.max = max if max is not None else kw.get("maximum")
        self.minimum = self.min
        self.maximum = self.max

    def validate(self, value):
        if value is None:
            return None
        if isinstance(value, bool):
            raise ValidationError("Expected float, got bool")
        try:
            val = float(value)
        except (TypeError, ValueError):
            raise ValidationError("Expected float, got %s" % type(value).__name__)
        if self.min is not None and val < self.min:
            raise ValidationError("Value must be >= %s" % self.min)
        if self.max is not None and val > self.max:
            raise ValidationError("Value must be <= %s" % self.max)
        return val


class String(Validator):
    internal_id = "String"

    def __init__(self, default="", min_len=None, max_len=None,
                 supports_placeholders=False, placeholder_scope=None, **kw):
        super().__init__(default, doc=kw.get("doc"))
        self.min_len = min_len
        self.max_len = max_len
        self.supports_placeholders = supports_placeholders
        self.placeholder_scope = placeholder_scope

    def validate(self, value):
        if value is None:
            return None
        val = str(value)
        if self.min_len is not None and len(val) < self.min_len:
            raise ValidationError("String length must be >= %s" % self.min_len)
        if self.max_len is not None and len(val) > self.max_len:
            raise ValidationError("String length must be <= %s" % self.max_len)
        return val


class Placeholders(String):
    internal_id = "Placeholders"

    def __init__(self, default="", min_len=None, max_len=None,
                 placeholder_scope="any", **kw):
        super().__init__(default, min_len, max_len, True, placeholder_scope)


class Link(String):
    internal_id = "Link"

    def __init__(self, default="", schemes=None,
                 require_netloc=True, **kw):
        super().__init__(default, **kw)
        self.schemes = tuple(s.lower() for s in schemes) \
            if schemes is not None else None
        self.require_netloc = require_netloc

    def validate(self, value):
        val = super().validate(value)
        if val is None:
            raise ValidationError("Expected URL, got None")
        val = val.strip()
        parsed = urlparse(val)
        if not parsed.scheme:
            raise ValidationError("Expected URL with scheme")
        if self.schemes and parsed.scheme.lower() not in self.schemes:
            raise ValidationError(
                "URL scheme must be one of: %s" % ", ".join(self.schemes))
        if self.require_netloc and not parsed.netloc:
            raise ValidationError("Expected URL with host")
        return val


class RegExp(String):
    internal_id = "RegExp"

    def __init__(self, pattern, default="", flags=0, fullmatch=True, **kw):
        if isinstance(default, int) and not isinstance(default, bool):
            # Hikka RegExp(pattern, flags): second positional is flags.
            flags, default = default, ""
        super().__init__(default, **kw)
        self.pattern = pattern.pattern if isinstance(pattern, re.Pattern) \
            else str(pattern)
        self.flags = pattern.flags if isinstance(pattern, re.Pattern) else flags
        self.fullmatch = fullmatch
        self.regex = pattern if isinstance(pattern, re.Pattern) \
            else re.compile(self.pattern, flags)

    def validate(self, value):
        val = super().validate(value)
        if val is None:
            raise ValidationError("Expected string, got None")
        ok = self.regex.fullmatch(val) if self.fullmatch \
            else self.regex.search(val)
        if not ok:
            raise ValidationError(
                "String must match regular expression: %s" % self.pattern)
        return val


class McubLink(Link):
    """MCUB module_config.Link: http/https only by default."""

    def __init__(self, default="", schemes=("http", "https"),
                 require_netloc=True, **kw):
        super().__init__(default, schemes=schemes,
                         require_netloc=require_netloc, **kw)


class McubRegExp(RegExp):
    """MCUB module_config.RegExp: fullmatch by default (the shared
    global RegExp is replaced by the Hikka facade, whose default
    is search)."""

    def __init__(self, pattern, default="", flags=0, fullmatch=True,
                 **kw):
        super().__init__(pattern, default, flags=flags,
                         fullmatch=fullmatch, **kw)


class TelegramID(Integer):
    internal_id = "TelegramID"

    def __init__(self, default=0, min=-(10 ** 15), max=10 ** 15,
                 allow_zero=False, **kw):
        self.allow_zero = bool(allow_zero) or default == 0
        super().__init__(default, min, max, **kw)

    def validate(self, value):
        val = super().validate(value)
        if val == 0 and not self.allow_zero:
            raise ValidationError("Telegram ID cannot be zero")
        return val


class NoneType(Validator):
    internal_id = "NoneType"

    def validate(self, value):
        if value is None:
            return None
        if isinstance(value, str) and value.strip().lower() in ("", "none", "null"):
            return None
        raise ValidationError("Expected None")


class Emoji(String):
    internal_id = "Emoji"

    def __init__(self, default="", min_count=1, max_count=None, **kw):
        super().__init__(default, **kw)
        self.min_count = min_count
        self.max_count = max_count
        self.length = kw.get("length")

    def validate(self, value):
        val = super().validate(value)
        if val is None:
            raise ValidationError("Expected emoji, got None")
        val = val.strip()
        if not val:
            raise ValidationError("Expected emoji, got empty string")
        modifiers = {0xFE0E, 0xFE0F} | set(range(0x1F3FB, 0x1F400))
        count = 0
        for char in val:
            if char.isspace():
                continue
            code = ord(char)
            if (0x1F000 <= code <= 0x1FAFF
                    or 0x2600 <= code <= 0x27BF
                    or 0x2300 <= code <= 0x23FF
                    or code in {0x00A9, 0x00AE, 0x203C, 0x2049,
                                0x2122, 0x2139, 0x3030, 0x303D}):
                if code not in modifiers:
                    count += 1
                continue
            if unicodedata.category(char) in {"Mn", "Me", "Cf"}:
                continue
            raise ValidationError("Expected emoji characters only")
        if self.length is not None and count != self.length:
            raise ValidationError(
                "Expected exactly %s emoji" % self.length)
        if self.min_count is not None and count < self.min_count:
            raise ValidationError(
                "Expected at least %s emoji" % self.min_count)
        if self.max_count is not None and count > self.max_count:
            raise ValidationError(
                "Expected at most %s emoji" % self.max_count)
        return val


class EntityLike(Validator):
    internal_id = "EntityLike"

    _username_re = re.compile(r"^@?[A-Za-z0-9_]{5,32}$")
    _invite_re = re.compile(
        r"^(?:https?://)?(?:t\.me|telegram\.me)/(?:joinchat/|\+)?"
        r"[A-Za-z0-9_+-]+/?$", re.I)

    def __init__(self, default="", **kw):
        super().__init__(default, doc=kw.get("doc"))
        self._telegram_id = TelegramID(default=None)
        self._url = Link(default="", schemes=("http", "https", "tg"),
                         require_netloc=False)

    def validate(self, value):
        if isinstance(value, bool):
            raise ValidationError(
                "Expected entity-like value, got bool")
        if isinstance(value, int):
            return self._telegram_id.validate(value)
        if value is None:
            raise ValidationError(
                "Expected entity-like value, got None")
        val = str(value).strip()
        if not val:
            raise ValidationError(
                "Expected entity-like value, got empty string")
        try:
            return self._telegram_id.validate(val)
        except ValidationError:
            pass
        if self._username_re.fullmatch(val) or \
                self._invite_re.fullmatch(val):
            return val
        try:
            return self._url.validate(val)
        except ValidationError:
            pass
        raise ValidationError(
            "Expected Telegram ID, @username, t.me link or URL")


McubEntityLike = EntityLike


class Choice(Validator):
    internal_id = "Choice"

    def __init__(self, choices=None, default=None, **kw):
        if choices is None:
            choices = kw.get("options") or []
        self.choices = list(choices)
        if not self.choices:
            raise ValueError("Choice requires at least one choice")
        self.possible_values = self.choices
        super().__init__(
            default if default is not None else self.choices[0],
            doc=kw.get("doc"))

        def _validate(value, _self=self):
            if value not in _self.choices:
                raise ValidationError("Value must be one of: %s"
                                      % ", ".join(map(str, _self.choices)))
            return value

        _validate.keywords = {"possible_values": self.possible_values}
        self.validate = _validate


class MultiChoice(Validator):
    internal_id = "MultiChoice"

    def __init__(self, choices=None, default=None, **kw):
        if choices is None:
            choices = kw.get("options") or kw.get("possible_values") or []
        self.choices = list(choices)
        self.possible_values = self.choices
        super().__init__(default or [], doc=kw.get("doc"))

        def _validate(value, _self=self):
            if not isinstance(value, (list, tuple, set)):
                raise ValidationError("Expected a list of choices")
            invalid = [v for v in value if v not in _self.choices]
            if invalid:
                raise ValidationError("Invalid choices: %s" % invalid)
            return value

        _validate.keywords = {"possible_values": self.possible_values}
        self.validate = _validate


class Series(Validator):
    internal_id = "Series"

    def __init__(self, validator=None, default=None, min_len=None,
                 max_len=None, separator=None, **kw):
        if isinstance(validator, str):
            # Hikka Series(separator=",", validator=...): the first
            # positional argument is the separator, not a validator.
            if separator is None:
                separator = validator
            validator = kw.pop("validator", None)
        if validator is None:
            validator = kw.pop("validator", None)
        self.validator = validator
        self.min_len = min_len
        self.max_len = max_len
        self.separator = "," if separator is None else separator
        super().__init__(default if default is not None else [],
                         doc=kw.get("doc"))

    def validate(self, value):
        if isinstance(value, str):
            value = [v.strip() for v in value.split(self.separator)
                     if v.strip()] if self.separator else [value]
        if isinstance(value, (set, frozenset)):
            value = list(value)
        if not isinstance(value, (list, tuple)):
            raise ValidationError("Expected a list")
        result = list(value)
        if self.validator is not None:
            result = [self.validator.validate(v) for v in result]
        if self.min_len is not None and len(result) < self.min_len:
            raise ValidationError("At least %s items required" % self.min_len)
        if self.max_len is not None and len(result) > self.max_len:
            raise ValidationError("At most %s items allowed" % self.max_len)
        return result


class Union(Validator):
    internal_id = "Union"

    def __init__(self, *validators, default=_UNSET, **kw):
        if not validators:
            raise ValueError("Union requires at least one validator")
        self.validators = validators
        super().__init__(validators[0].default if default is _UNSET else default)

    def validate(self, value):
        errors = []
        for v in self.validators:
            try:
                return v.validate(value)
            except ValidationError as e:
                errors.append(str(e))
        raise ValidationError("Value must match one of: %s. Errors: %s" % (
            ", ".join(v.type_name for v in self.validators), "; ".join(errors)))

    def to_python(self, value):
        return self.validate(value)

    def to_storage(self, value):
        validated = self.validate(value)
        for v in self.validators:
            try:
                v.validate(validated)
            except ValidationError:
                continue
            return v.to_storage(validated)
        return validated


class Secret(Validator):
    internal_id = "Secret"
    secret = True


class Hidden(Validator):
    internal_id = "Hidden"
    secret = True

    def __init__(self, validator=None, default=None, **kw):
        self.validator = validator or String(
            default if default is not None else "")
        super().__init__(
            self.validator.default if default is None else default,
            doc=kw.get("doc"))

    def validate(self, value):
        return self.validator.validate(value)

    def to_python(self, value):
        return self.validator.to_python(value)

    def to_storage(self, value):
        return self.validator.to_storage(value)


McubBoolean = Boolean
McubString = String
McubMultiChoice = MultiChoice
McubHidden = Hidden
McubTelegramID = TelegramID


class List(Validator):
    internal_id = "List"

    def __init__(self, default=None, item_type=None, **kw):
        super().__init__(default or [])
        self.item_type = item_type

    def validate(self, value):
        if not isinstance(value, list):
            raise ValidationError("Expected list")
        result = list(value)
        if isinstance(self.item_type, Validator):
            result = [self.item_type.validate(v) for v in result]
        elif self.item_type is not None:
            for v in result:
                if not isinstance(v, self.item_type):
                    raise ValidationError(
                        "List items must be of type %s" % self.item_type.__name__)
        return result


class DictType(Validator):
    internal_id = "DictType"

    def __init__(self, default=None, key_type=None, value_type=None, **kw):
        super().__init__(default or {})
        self.key_type = key_type
        self.value_type = value_type

    @staticmethod
    def _check(value, expected, label):
        if isinstance(expected, Validator):
            return expected.validate(value)
        if isinstance(value, expected):
            return value
        raise ValidationError(
            "Dictionary %ss must be of type %s"
            % (label, expected.__name__))

    def validate(self, value):
        if not isinstance(value, dict):
            raise ValidationError("Expected dictionary")
        result = {}
        for key, val in value.items():
            new_key = self._check(key, self.key_type, "key") \
                if self.key_type is not None else key
            new_val = self._check(val, self.value_type, "value") \
                if self.value_type is not None else val
            result[new_key] = new_val
        return result


class RandomLinkList(list):
    def random(self):
        return random.choice(self) if self else None


class RandomLink(Series):
    internal_id = "RandomLink"

    def __init__(self, default=None, **kw):
        super().__init__(validator=Link(), default=default, min_len=1)

    def validate(self, value):
        return RandomLinkList(super().validate(value))


class validators:
    ValidationError = ValidationError
    Validator = Validator
    Boolean = Boolean
    Integer = Integer
    Float = Float
    String = String
    Choice = Choice
    MultiChoice = MultiChoice
    Series = Series
    RegExp = RegExp
    Link = Link
    Hidden = Hidden
    TelegramID = TelegramID
    EntityLike = EntityLike
    NoneType = NoneType
    Union = Union
    Emoji = Emoji
    RandomLink = RandomLink
    RandomLinkList = RandomLinkList
    Secret = Secret
    List = List
    DictType = DictType
    Placeholders = Placeholders


class ConfigValue:
    """MCUB: ConfigValue(key, default, description=..., validator=...)
    Hikka: ConfigValue(option, default, doc, validator=...)"""

    def __init__(self, key=None, default=None, description=None,
                 validator=None, doc=None, hidden=False, on_change=None,
                 show_if=True, option=None, **kw):
        for typo in ("validater", "valdiator", "descripton", "onchange"):
            if typo in kw:
                raise TypeError(
                    "ConfigValue got unexpected keyword %r" % typo)
        if isinstance(description, Validator) and validator is None:
            validator, description = description, None
        if doc is not None and description is None:
            description = doc
        self.key = key if key is not None else option
        self.option = self.key
        if default is None and validator is not None:
            default = getattr(validator, "default", None)
        self._default = default
        self._description = description
        self.validator = validator or Validator(default)
        self.hidden = hidden
        self.on_change = on_change
        self._show_if = show_if
        self._value = _UNSET

    @property
    def default(self):
        return self._default() if callable(self._default) else self._default

    def get_description(self, owner=None):
        raw = self._description
        if callable(raw):
            try:
                raw = _call_with_arity(raw, owner)
            except Exception:
                raw = None
        return str(raw or "")

    @property
    def description(self):
        return self.get_description()

    @description.setter
    def description(self, value):
        self._description = value

    @property
    def doc(self):
        return self.get_description() or "No description"

    @doc.setter
    def doc(self, value):
        self._description = value

    @property
    def is_secret(self):
        return bool(getattr(self.validator, "secret", False))

    def is_visible(self, owner=None):
        raw = self._show_if
        if callable(raw):
            try:
                return bool(_call_with_arity(raw, owner))
            except Exception:
                return True
        return bool(raw)

    def set_value(self, value):
        self._value = self.validator.validate(value)

    def get_value(self):
        if self._value is _UNSET:
            default = self.default
            if isinstance(default, (list, dict)):
                import copy as _copy
                self._value = _copy.deepcopy(default)
                return self._value
            return default
        return self._value

    @property
    def value(self):
        return self.get_value()

    @value.setter
    def value(self, v):
        self.set_value(v)

    def set_no_raise(self, value, mark=True):
        try:
            self.set_value(value)
        except ValidationError:
            self._value = self.default

    def to_storage(self):
        return self.validator.to_storage(self.get_value())

    def from_storage(self, stored):
        self._value = self.validator.to_python(stored)


class _UiItem:
    ui_only = True
    ui_type = "ui"
    _fields = ()

    def __init__(self, *args, **kwargs):
        self.args = args
        self.kwargs = dict(kwargs)
        for i, name in enumerate(self._fields):
            if i < len(args) and name not in self.kwargs:
                self.kwargs[name] = args[i]
        key = self.kwargs.get("key")
        self.key = str(key).strip() if key is not None else None
        items = self.kwargs.get("items")
        self.items = list(items) if isinstance(items, (list, tuple)) else []
        self.on_click = self.kwargs.get("on_click") or self.kwargs.get("callback")
        self.alert = self.kwargs.get("alert", True)
        self._show_if = self.kwargs.get("show_if", True)

    def _raw(self, name, default=None):
        return self.kwargs.get(name, default)

    def _text(self, name, owner=None):
        raw = _resolve_ui_value(self.kwargs.get(name), owner)
        return str(raw or "")

    @property
    def button_text(self):
        return self.get_button_text()

    @property
    def title(self):
        return self.get_title()

    @property
    def description(self):
        return self.get_description()

    @property
    def text(self):
        return self.get_text()

    @property
    def url(self):
        return self.get_url()

    @property
    def value(self):
        return self.get_value()

    def get_button_text(self, owner=None):
        return (self._text("button_text", owner)
                or self._text("text", owner)
                or self._text("title", owner)
                or self.key or self.ui_type.title())

    def get_title(self, owner=None):
        return self._text("title", owner)

    def get_description(self, owner=None):
        return self._text("description", owner)

    def get_text(self, owner=None):
        return self._text("text", owner)

    def get_url(self, owner=None):
        return self._text("url", owner)

    def get_value(self, owner=None):
        return _resolve_ui_value(self.kwargs.get("value", ""), owner)

    def get_buttons(self, owner=None):
        buttons = _resolve_ui_value(self.kwargs.get("buttons"), owner)
        return buttons if isinstance(buttons, list) else []

    def is_visible(self, owner=None):
        return _ui_visible(self._show_if, owner)

    async def trigger_on_click(self, owner=None, event=None):
        if callable(self.on_click):
            await _maybe_await(_call_callback(self.on_click, owner, event))


class Buttons(_UiItem):
    ui_type = "buttons"
    _fields = ("title", "description", "button_text", "buttons")


class Row(_UiItem):
    ui_type = "row"


class Divider(_UiItem):
    ui_type = "divider"
    _fields = ("text", "show_if")

    def get_button_text(self, owner=None):
        return self._text("text", owner) or "────────"


class Url(_UiItem):
    ui_type = "url"
    _fields = ("button_text", "url", "show_if")

    def get_button_text(self, owner=None):
        return self._text("button_text", owner) or self.key or "Link"


class Callback(_UiItem):
    ui_type = "callback"
    _fields = ("button_text", "on_click", "show_if")

    def get_button_text(self, owner=None):
        return self._text("button_text", owner) or self.key or "Action"


class Status(_UiItem):
    ui_type = "status"
    _fields = ("title", "value", "show_if")

    def get_button_text(self, owner=None):
        return self._text("title", owner) or self.key or "Status"


class Notice(_UiItem):
    ui_type = "notice"
    _fields = ("text", "show_if")

    def get_button_text(self, owner=None):
        return self.get_text(owner) or self.key or "Notice"


class Answer(_UiItem):
    ui_type = "answer"
    _fields = ("button_text", "text")

    def get_button_text(self, owner=None):
        return self._text("button_text", owner) or self.key or "Info"


class Group(_UiItem):
    ui_type = "group"
    _fields = ("title", "items", "description")

    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        if not self.items:
            self.items = [a for a in args
                          if isinstance(a, (ConfigValue, _UiItem))]


class ModuleConfig(dict):
    """Dict-like config. Accepts ConfigValue/UI items, or the old Hikka
    triple form ModuleConfig("key", default, "doc", ...)."""

    def __init__(self, *items, on_change=None, version=None, migrate=None,
                 custom_handler=None, **kw):
        self._values = {}
        self._ui_items = {}
        self._group_items = {}
        self._order = []
        self._owner = None
        self._persist = None
        self._loading = False
        self.on_change = on_change
        self.version = version
        self.migrate = migrate
        self.custom_handler = custom_handler
        if items and not any(isinstance(i, (ConfigValue, _UiItem))
                             for i in items):
            triples = []
            for i in range(0, len(items) - 2, 3):
                triples.append(ConfigValue(items[i], items[i + 1],
                                           description=items[i + 2]))
            items = tuple(triples)
        for index, item in enumerate(items):
            self._register_item(item, index, self._order)
        dict.__init__(self)
        self._sync()

    def _register_item(self, item, index, order):
        if isinstance(item, _UiItem):
            key = item.key or "%s_%s" % (item.ui_type, index)
            item.key = key
            self._ui_items[key] = item
            order.append(key)
            if item.ui_type == "group":
                group_order = []
                self._group_items[key] = group_order
                for child_index, child in enumerate(item.items or []):
                    self._register_item(
                        child, "%s_%s" % (index, child_index), group_order)
            return
        if not isinstance(item, ConfigValue):
            raise TypeError("ModuleConfig accepts only ConfigValue or UI items")
        self._values[item.key] = item
        order.append(item.key)

    def _sync(self):
        dict.clear(self)
        for key, cv in self._values.items():
            dict.__setitem__(self, key, cv.get_value())

    def bind_owner(self, owner):
        self._owner = owner
        return self

    def set_custom_handler(self, callback):
        self.custom_handler = callback
        return self

    async def trigger_custom_handler(self, owner=None, event=None, data=None):
        if self.custom_handler is None:
            return None
        return await _maybe_await(
            _call_callback(self.custom_handler, owner, event, data))

    def set_on_change(self, key_or_callback, callback=None):
        if callback is None and (callable(key_or_callback)
                                 or key_or_callback is None):
            self.on_change = key_or_callback
            return self
        if key_or_callback not in self._values:
            raise KeyError("Unknown config key: %s" % key_or_callback)
        self._values[key_or_callback].on_change = callback
        return self

    def _refresh(self):
        # .cfg edits land in config.json (Rust); the live module
        # must see them without restart and must not clobber them
        # on its next write. Store read is mtime-cached in _DB.
        if self._loading or self._owner is None \
                or getattr(self, "_refreshing", False):
            return
        name = getattr(self._owner, "name", None)
        if not name:
            return
        try:
            stored = _DB.get_config(name)
        except Exception:
            return
        if not stored or stored == getattr(self, "_last_store", None):
            return
        self._refreshing = True
        try:
            self.from_dict(stored)
            self._last_store = dict(stored)
        except Exception:
            pass
        finally:
            self._refreshing = False

    def reset_to_defaults(self, *keys, trigger_on_change=True):
        for key in (keys or list(self._values)):
            if trigger_on_change:
                self[key] = self._values[key].default
            else:
                self._values[key].set_value(self._values[key].default)
        self._sync()
        if not trigger_on_change and self._persist is not None:
            try:
                self._persist(self.to_dict())
                self._last_store = self.to_dict()
            except Exception as e:
                _log("config persist failed: %s" % e)
        return self

    def _run_callbacks(self, key, old, new):
        cv = self._values[key]
        for callback, args in (
                (cv.on_change, (old, new)),
                (self.on_change, (key, old, new))):
            if not callable(callback):
                continue
            try:
                result = _call_callback(callback, self._owner, *args)
                if inspect.isawaitable(result):
                    try:
                        asyncio.get_running_loop().create_task(result)
                    except RuntimeError:
                        result.close()
            except Exception as e:
                _log("config on_change %s failed: %s" % (key, e))

    def __getitem__(self, key):
        if key not in self._values:
            raise KeyError("Unknown config key: %s" % key)
        self._refresh()
        value = self._values[key].get_value()
        if isinstance(value, list) and not isinstance(
                value, PointerList):
            return PointerList(
                lambda v, _k=key: self.__setitem__(_k, v), value)
        if isinstance(value, dict) and not isinstance(
                value, PointerDict):
            return PointerDict(
                lambda v, _k=key: self.__setitem__(_k, v), value)
        return value

    def __setitem__(self, key, value):
        if key not in self._values:
            raise KeyError("Unknown config key: %s" % key)
        self._refresh()
        cv = self._values[key]
        old = cv.get_value()
        cv.set_value(value)
        dict.__setitem__(self, key, cv.get_value())
        if not self._loading:
            if self._persist is not None:
                try:
                    self._persist(self.to_dict())
                    self._last_store = self.to_dict()
                except Exception as e:
                    _log("config persist failed: %s" % e)
            self._run_callbacks(key, old, cv.get_value())
            hook = getattr(self._owner, "on_config_update", None)
            if callable(hook) and type(self._owner).__dict__.get(
                    "on_config_update") is not None:
                try:
                    result = hook(key, old, cv.get_value())
                    if inspect.isawaitable(result):
                        asyncio.get_running_loop().create_task(result)
                except Exception:
                    pass

    def __contains__(self, key):
        return key in self._values

    def __iter__(self):
        return iter(list(self._values))

    def __len__(self):
        return len(self._values)

    def set_no_raise(self, key, value, mark=True):
        if key not in self._values:
            return False
        try:
            self._values[key].set_value(value)
        except ValidationError:
            self._values[key]._value = self._values[key].default
        self._sync()
        if self._persist is not None:
            try:
                self._persist(self.to_dict())
                self._last_store = self.to_dict()
            except Exception as e:
                _log("config persist failed: %s" % e)
        return True

    def get(self, key, default=None):
        return self[key] if key in self._values else default

    def items(self):
        return [(k, cv.get_value()) for k, cv in self._values.items()]

    def keys(self):
        return list(self._values)

    def values(self):
        return [cv.get_value() for cv in self._values.values()]

    def update(self, mapping=None, **kwargs):
        data = dict(mapping) if mapping else {}
        data.update(kwargs)
        for key, value in data.items():
            self[key] = value

    def pop(self, key, *args):
        if key not in self._values:
            if args:
                return args[0]
            raise KeyError(key)
        value = self[key]
        self[key] = self._values[key].default
        return value

    def __delitem__(self, key):
        if key not in self._values:
            raise KeyError(key)
        self[key] = self._values[key].default

    def setdefault(self, key, default=None):
        if key not in self._values:
            return default
        current = self[key]
        if current is None and default is not None:
            self[key] = default
            return self[key]
        return current

    def popitem(self):
        if not self._values:
            raise KeyError("popitem(): dictionary is empty")
        key = next(reversed(list(self._values)))
        return key, self.pop(key)

    def ui_items(self):
        return [(k, self._values[k].get_value() if k in self._values
                 else self._ui_items[k]) for k in self._order]

    def group_items(self, key):
        return [(k, self._values[k].get_value())
                for k in self._group_items.get(key, []) if k in self._values]

    def get_button(self, key):
        item = self._ui_items.get(key)
        return item if getattr(item, "ui_type", None) == "buttons" else None

    def button_keys(self):
        return [k for k, v in self._ui_items.items()
                if v.ui_type == "buttons"]

    def row_keys(self):
        return [k for k, v in self._ui_items.items() if v.ui_type == "row"]

    def get_ui_item(self, key, ui_type=None):
        item = self._ui_items.get(key)
        if item is None or (ui_type and item.ui_type != ui_type):
            return None
        return item

    def to_dict(self):
        data = {k: cv.to_storage() for k, cv in self._values.items()}
        data["__mcub_config__"] = True
        if self.version is not None:
            data["__mcub_config_version__"] = self.version
        return data

    def from_dict(self, data):
        data = dict(data or {})
        if callable(self.migrate):
            try:
                migrated = _call_with_arity(
                    self.migrate, data, data.get("__mcub_config_version__"))
                if migrated is not None:
                    data = dict(migrated)
            except Exception as e:
                _log("config migrate failed: %s" % e)
        self._loading = True
        try:
            for key, cv in self._values.items():
                if key in data:
                    try:
                        cv.from_storage(data[key])
                    except Exception as e:
                        _log("config %s: saved value rejected (%s), "
                             "keeping default" % (key, e))
        finally:
            self._loading = False
        self._sync()

    @property
    def schema(self):
        result = []
        for key in self._order:
            if key in self._values:
                cv = self._values[key]
                result.append({
                    "key": cv.key,
                    "type": cv.validator.type_name.lower(),
                    "default": _jsonable(cv.default),
                    "description": cv.get_description(self._owner),
                    "hidden": cv.hidden or cv.is_secret,
                    "choices": getattr(cv.validator, "choices", None),
                    "min": getattr(cv.validator, "min", None),
                    "max": getattr(cv.validator, "max", None),
                })
            elif key in self._ui_items:
                item = self._ui_items[key]
                result.append({"key": key, "type": item.ui_type,
                               "default": None,
                               "description": item.get_description(self._owner),
                               "hidden": not item.is_visible(self._owner),
                               "button_text": item.get_button_text(self._owner),
                               "title": item.get_title(self._owner),
                               "text": item.get_text(self._owner),
                               "url": item.get_url(self._owner),
                               "value": _jsonable(item.get_value(self._owner)),
                               "alert": bool(getattr(item, "alert", True))})
        return result


LibraryConfig = ModuleConfig

# --------------------------------------------------------------------------
# Langpacks (core/langpacks/*.yaml): system-module strings by section
# name (strings = {"name": "eval"}), __global__ groups (buttons/error/
# type_module/...) merged into every module, icons/material premium
# emoji. Loaded from RCUB_LANGPACKS_DIR or auto-detected near the
# modules dir / cwd; custom/ packs override bundled ones. PyYAML is
# used when importable, else a subset parser (nested maps, plain/
# quoted/block scalars — the langpack format) keeps it stdlib-only.
# --------------------------------------------------------------------------

_LANGPACKS = {}
_LANGPACKS_DIR = None
_PREMIUM_EMOJI_RE = re.compile(r"\[(\d+)\]\(([^()]*)\)")


def _langpacks_candidates():
    roots = []
    env_dir = os.environ.get("RCUB_LANGPACKS_DIR")
    if env_dir:
        roots.append(env_dir)
    here = os.path.dirname(os.path.abspath(__file__)) \
        if "__file__" in globals() else ""
    for base in (here, _MODULES_DIR,
                 os.path.dirname(os.path.abspath(_MODULES_DIR)),
                 os.path.dirname(os.path.abspath(_DB_PATH)), os.getcwd()):
        if base:
            roots.extend([os.path.join(base, "core", "langpacks"),
                          os.path.join(base, "original", "core",
                                       "langpacks"),
                          os.path.join(base, "langpacks"), base])
    seen = []
    for root in roots:
        if root and root not in seen:
            seen.append(root)
    return seen


def _yaml_scalar(value):
    value = value.strip()
    if len(value) >= 2 and value[0] == value[-1] == "'":
        return value[1:-1].replace("''", "'")
    if len(value) >= 2 and value[0] == value[-1] == '"':
        try:
            return json.loads(value)
        except Exception:
            return value[1:-1]
    if value in ("true", "True", "on", "yes"):
        return True
    if value in ("false", "False", "off", "no"):
        return False
    if value in ("null", "~", ""):
        return None
    try:
        return int(value)
    except ValueError:
        return value


def _parse_yaml_subset(text):
    """Nested string maps + block scalars; enough for langpacks."""
    root = {}
    stack = [(-1, root)]
    lines = text.splitlines()
    index = 0
    while index < len(lines):
        line = lines[index]
        index += 1
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        indent = len(line) - len(line.lstrip(" "))
        stripped = line.strip()
        match = re.match(r"^(?:'([^']+)'|\"([^\"]+)\"|([^:#][^:]*?))\s*:(?:\s+(.*))?$",
                         stripped)
        if not match:
            continue
        key = (match.group(1) or match.group(2)
               or match.group(3)).strip()
        value = match.group(4)
        while stack and indent <= stack[-1][0]:
            stack.pop()
        parent = stack[-1][1] if stack else root
        if value is None or value == "":
            child = {}
            parent[key] = child
            stack.append((indent, child))
        elif value[0] in "|>":
            block = []
            block_indent = None
            while index < len(lines):
                nxt = lines[index]
                if nxt.strip():
                    cur = len(nxt) - len(nxt.lstrip(" "))
                    if block_indent is None:
                        block_indent = cur
                    if cur < block_indent:
                        break
                    block.append(nxt[block_indent:])
                else:
                    block.append("")
                index += 1
            joined = ("\n" if value[0] == "|" else " ").join(
                block).rstrip("\n")
            parent[key] = joined if "-" in value else joined + "\n"
        else:
            # Quoted scalar may span lines until the closing quote;
            # plain scalar may continue on more-indented lines.
            parts = [value]
            quote = value[0] if value[:1] in ("'", '"') else None
            closed = quote is None or (
                len(value) >= 2 and value.endswith(quote))
            while index < len(lines):
                nxt = lines[index]
                if not closed:
                    parts.append(nxt.strip())
                    index += 1
                    if nxt.strip().endswith(quote):
                        closed = True
                        break
                    continue
                if not nxt.strip():
                    break
                cur = len(nxt) - len(nxt.lstrip(" "))
                if cur <= indent:
                    break
                parts.append(nxt.strip())
                index += 1
            parent[key] = _yaml_scalar(
                "\n".join(parts) if quote else " ".join(parts))
    return root


def _load_yaml_file(path, icon_syntax=False):
    try:
        with open(path, "r", encoding="utf-8-sig") as handle:
            text = handle.read()
    except Exception:
        return {}
    if icon_syntax:
        text = re.sub(
            r"^(\s*(?:[\w.-]+|'[^']+'|\"[^\"]+\")\s*:\s*)"
            r"((?:\[\d+\]\([^()\r\n]*\))+)(\s*(?:#.*)?)$",
            lambda m: m.group(1) + json.dumps(m.group(2),
                                              ensure_ascii=False)
            + m.group(3), text, flags=re.M)
    try:
        import yaml
        loader = getattr(yaml, "CSafeLoader", None) or yaml.SafeLoader
        data = yaml.load(text, Loader=loader) or {}
        return data if isinstance(data, dict) else {}
    except Exception:
        try:
            return _parse_yaml_subset(text)
        except Exception:
            return {}


def _render_premium_emoji(value):
    if isinstance(value, str):
        return _PREMIUM_EMOJI_RE.sub(
            lambda m: '<tg-emoji emoji-id="%s">%s</tg-emoji>'
            % (m.group(1), _html.escape(m.group(2))), value)
    if isinstance(value, dict):
        return {k: _render_premium_emoji(v) for k, v in value.items()}
    return value


def _is_global_marker(value):
    if isinstance(value, bool):
        return value
    if isinstance(value, str):
        return value.lower() in ("1", "true", "yes", "on")
    return value == 1


def _str_keys(value):
    if isinstance(value, dict):
        return {str(k).lower() if isinstance(k, bool) else str(k):
                _str_keys(v) for k, v in value.items()}
    if isinstance(value, list):
        return [_str_keys(v) for v in value]
    return value


def _merge_pack_data(locale_data, data):
    data = _str_keys(data or {})
    for module_name, strings in data.items():
        if isinstance(strings, dict):
            premium = _is_global_marker(strings.get("__premium_emoji__"))
            normalized = {
                k: _render_premium_emoji(v) if premium else v
                for k, v in strings.items() if k != "__premium_emoji__"}
            if _is_global_marker(normalized.get("__global__")):
                normalized.pop("__global__", None)
                globals_ = locale_data.setdefault("__global__", {})
                current = globals_.setdefault(module_name, {})
                if isinstance(current, dict):
                    current.update(normalized)
                else:
                    globals_[module_name] = normalized
                continue
            section = locale_data.setdefault(module_name, {})
            if not isinstance(section, dict):
                section = {}
                locale_data[module_name] = section
            for key, value in normalized.items():
                if isinstance(value, (str, dict)):
                    section[key] = value
        elif isinstance(strings, str):
            locale_data[module_name] = strings


def _langpack_files(directory):
    files = []
    try:
        names = sorted(os.listdir(directory))
    except Exception:
        return files
    for name in names:
        if name.endswith((".yaml", ".yml")):
            files.append(os.path.join(directory, name))
    custom = os.path.join(directory, "custom")
    try:
        for name in sorted(os.listdir(custom)):
            if name.endswith((".yaml", ".yml")):
                files.append(os.path.join(custom, name))
    except Exception:
        pass
    return files


def _langpack_cache_file(signature):
    # Parsed packs cached as JSON next to the sidecar db: YAML
    # parsing ru+en+uk+icons (~200 KB) on every restart cost far
    # more than one json.load. Signature (dir, locales, per-file
    # mtime_ns+size) is stored inside and verified, so an edited
    # or custom pack invalidates the cache by itself.
    digest = 0x811C9DC5
    for byte in json.dumps(signature, ensure_ascii=False).encode():
        digest = ((digest ^ byte) * 0x01000193) & 0xFFFFFFFF
    return os.path.join(
        os.path.dirname(os.path.abspath(_DB_PATH)),
        ".rcub_langpacks_%08x.json" % digest)


def _langpack_signature(directory, needed, paths):
    entries = []
    for path in paths:
        try:
            stat = os.stat(path)
            entries.append([path, stat.st_mtime_ns, stat.st_size])
        except Exception:
            entries.append([path, 0, 0])
    return [directory, sorted(needed), entries]


def _json_str_keys(value):
    if isinstance(value, dict):
        return all(isinstance(k, str) and _json_str_keys(v)
                   for k, v in value.items())
    if isinstance(value, list):
        return all(_json_str_keys(v) for v in value)
    return True


def get_langpacks(locale=None):
    global _LANGPACKS_DIR
    if not _LANGPACKS:
        for directory in _langpacks_candidates():
            files = _langpack_files(directory)
            if not files:
                continue
            # Only locales that can be read now: current + fallback
            # chain. Parsing all 5 packs (+icons per pack) at every
            # start was pure waste; set_language reloads its locale.
            needed = {_LANG, "ru", "en", "uk"}
            chosen = []
            for path in files:
                locale_name = os.path.splitext(
                    os.path.basename(path))[0]
                if locale_name not in needed \
                        and os.path.basename(
                            os.path.dirname(path)) != "custom":
                    continue
                chosen.append((locale_name, path))
            if not chosen:
                continue
            icon_files = []
            icons_dir = os.path.join(directory, "icons")
            try:
                for name in sorted(os.listdir(icons_dir)):
                    if name.endswith((".yaml", ".yml")):
                        icon_files.append(
                            os.path.join(icons_dir, name))
            except Exception:
                pass
            signature = _langpack_signature(
                directory, needed,
                icon_files + [path for _loc, path in chosen])
            cache_file = _langpack_cache_file(signature)
            try:
                with open(cache_file, encoding="utf-8") as handle:
                    cached = json.load(handle)
                if cached.get("sig") == signature \
                        and isinstance(cached.get("packs"), dict) \
                        and cached["packs"]:
                    _LANGPACKS.update(cached["packs"])
                    _LANGPACKS_DIR = directory
                    break
            except Exception:
                pass
            icon_packs = [_load_yaml_file(path, icon_syntax=True)
                          for path in icon_files]
            for locale_name, path in chosen:
                locale_data = _LANGPACKS.setdefault(locale_name, {})
                for icon_pack in icon_packs:
                    _merge_pack_data(locale_data, icon_pack)
                _merge_pack_data(locale_data, _load_yaml_file(path))
            if _LANGPACKS:
                _LANGPACKS_DIR = directory
                if _json_str_keys(_LANGPACKS):
                    try:
                        tmp = cache_file + ".tmp"
                        with open(tmp, "w", encoding="utf-8") as handle:
                            json.dump(
                                {"sig": signature,
                                 "packs": _LANGPACKS},
                                handle, ensure_ascii=False)
                        os.replace(tmp, cache_file)
                    except Exception:
                        pass
                break
    if locale and locale in _LANGPACKS:
        return {locale: _LANGPACKS[locale]}
    return _LANGPACKS


def clear_langpacks_cache():
    _LANGPACKS.clear()


def get_available_locales():
    # All locale names from filenames, not only the subset parsed
    # at boot (current + fallback).
    get_langpacks()
    names = set(_LANGPACKS)
    for directory in _langpacks_candidates():
        for path in _langpack_files(directory):
            names.add(os.path.splitext(os.path.basename(path))[0])
        if names:
            break
    return sorted(names)


def _merge_globals(locale_data, module_strings):
    global_strings = locale_data.get("__global__", {})
    if not isinstance(global_strings, dict):
        global_strings = {}
    if isinstance(module_strings, dict):
        result = dict(global_strings)
        for key, value in module_strings.items():
            global_value = result.get(key)
            if isinstance(global_value, dict):
                if isinstance(value, dict):
                    result[key] = {**global_value, **value}
                elif isinstance(value, str):
                    result[key] = {**global_value, "__value__": value}
                else:
                    result[key] = value
            else:
                result[key] = value
        return result
    return dict(global_strings)


def _langpack_section(packs, locale, module_name):
    """(locale_data, section) with base-lang + ru/en fallback."""
    locale_data = packs.get(locale, {})
    if module_name in locale_data:
        return locale_data, locale_data[module_name]
    lowered = str(module_name).lower()
    for key, value in locale_data.items():
        if str(key).lower() == lowered:
            return locale_data, value
    base_lang = locale_data.get("lang") or packs.get("ru", {}).get("lang")
    for candidate in (base_lang, "ru", "en"):
        if candidate and candidate != locale:
            data = packs.get(candidate, {})
            if module_name in data:
                return data, data[module_name]
            for key, value in data.items():
                if str(key).lower() == lowered:
                    return data, value
    return locale_data, None


def get_module_strings(module_name, locale="ru"):
    packs = get_langpacks()
    locale_data, section = _langpack_section(packs, locale, module_name)
    return _merge_globals(locale_data, section)


def get_kernel_strings(locale="ru"):
    return get_module_strings("kernel", locale)


def get_all_module_strings(module_name):
    packs = get_langpacks()
    result = {}
    for locale in get_available_locales():
        locale_data, section = _langpack_section(
            packs, locale, module_name)
        merged = _merge_globals(locale_data, section)
        if merged:
            result[locale] = merged
    return result

_LANGS = ("ru", "en", "uk", "linux", "rofl", "de", "es", "fr", "it",
          "pt", "tr", "uz", "kk")


class Strings(dict):
    """Module strings: own nested/flat tables over the langpack layer.

    ``strings = {"name": "eval"}`` pulls the ``eval`` section of the
    current langpack (plus ``__global__`` groups like ``buttons`` /
    ``error`` / ``type_module``) exactly like MCUB system modules;
    own keys always win. Groups are callable Strings themselves:
    ``self.strings("buttons")("back")``, ``self.strings["error"](
    "full_error", ...)``. Unknown keys return the key itself.
    Also accepts the original ``Strings(kernel, {...})`` call shape.
    """

    def __init__(self, raw=None, ui_texts=None, extra_locales=None,
                 name=None, lang=None, langpack=True):
        if raw is not None and not isinstance(raw, dict) \
                and isinstance(ui_texts, dict):
            # Strings(kernel, {...}) from mcub_utils.
            lang = lang or getattr(raw, "lang", None)
            raw, ui_texts = ui_texts, None
        self.locale = (lang or _LANG or "ru").lower()
        self._nested = {}
        self._flat = {}
        self._groups = {}
        self._name = name
        if not self._name and isinstance(raw, dict) \
                and isinstance(raw.get("name"), str):
            self._name = raw["name"]
        if langpack:
            self._absorb_langpack()
        self._absorb(raw)
        self._absorb(ui_texts)
        for locale, table in (extra_locales or {}).items():
            if isinstance(table, dict):
                self._absorb_table(locale, table)
        dict.__init__(self)
        self._sync()

    def _absorb_table(self, locale, table):
        nested = self._nested.setdefault(locale, {})
        for key, value in table.items():
            if isinstance(value, dict):
                group = self._groups.setdefault(locale, {}) \
                    .setdefault(key, {})
                group.update({k: str(v) for k, v in value.items()
                              if not isinstance(v, dict)})
            elif value is not None:
                nested[key] = str(value)

    def _absorb_langpack(self):
        if not self._name:
            return
        try:
            packs = get_langpacks()
        except Exception:
            return
        if not packs:
            return
        for locale, locale_data in packs.items():
            if not isinstance(locale_data, dict):
                continue
            _data, section = _langpack_section(
                {locale: locale_data}, locale, self._name)
            merged = _merge_globals(locale_data, section)
            if merged:
                self._absorb_table(locale, merged)

    def _absorb(self, source):
        if not isinstance(source, dict):
            return
        for key, value in source.items():
            if key in _LANGS and isinstance(value, dict):
                self._absorb_table(key, value)
            elif key == "name" and isinstance(value, str):
                self._name = value
                self._flat[key] = value
            elif isinstance(value, dict):
                # Flat group: locale-independent, stored under "".
                group = self._groups.setdefault("", {}).setdefault(key, {})
                group.update({k: str(v) for k, v in value.items()
                              if not isinstance(v, dict)})
            elif value is not None:
                self._flat[key] = str(value)

    def _fallback_locales(self):
        chain = []
        try:
            base = get_langpacks().get(self.locale, {}).get("lang")
        except Exception:
            base = None
        for locale in (base, "ru", "en", "uk"):
            if locale and locale != self.locale \
                    and locale not in chain:
                chain.append(locale)
        return chain

    def set_locale(self, lang):
        self.locale = (lang or "ru").lower()
        self._sync()
        return self

    @classmethod
    def validate(cls, strings_dict):
        problems = []
        if not isinstance(strings_dict, dict):
            return ["strings is not a dict"]
        for locale, table in strings_dict.items():
            if isinstance(table, dict):
                for key, value in table.items():
                    if not isinstance(value, (str, dict)):
                        problems.append(
                            "%s.%s is not a string" % (locale, key))
        return problems

    def _merged(self):
        merged = {}
        for locale in reversed(self._fallback_locales()):
            merged.update(self._nested.get(locale) or {})
        merged.update(self._flat)
        merged.update(self._nested.get(self.locale) or {})
        if self._name:
            merged.setdefault("name", self._name)
        return merged

    def _group_table(self, key):
        merged = {}
        for locale in reversed(self._fallback_locales()):
            merged.update((self._groups.get(locale) or {}).get(key)
                          or {})
        merged.update((self._groups.get("") or {}).get(key) or {})
        merged.update((self._groups.get(self.locale) or {}).get(key)
                      or {})
        return merged or None

    def _group(self, key):
        table = self._group_table(key)
        if table is None:
            return None
        group = Strings(name=self._name, lang=self.locale,
                        langpack=False)
        group._flat = dict(table)
        group._sync()
        return group

    def _sync(self):
        dict.clear(self)
        for locale, table in self._nested.items():
            if locale:
                dict.__setitem__(self, locale, table)
        for key, value in self._merged().items():
            if key not in self._nested:
                dict.__setitem__(self, key, value)
        for key in self._all_group_keys():
            if key not in self._merged():
                group = self._group(key)
                if group is not None:
                    dict.__setitem__(self, key, group)

    def _all_group_keys(self):
        keys = []
        for table in self._groups.values():
            for key in table:
                if key not in keys:
                    keys.append(key)
        return keys

    def _lookup(self, key):
        table = self._nested.get(self.locale) or {}
        if key in table:
            return table[key]
        if key in self._flat:
            return self._flat[key]
        for locale in self._fallback_locales():
            table = self._nested.get(locale) or {}
            if key in table:
                return table[key]
        if key == "name":
            return self._name
        return None

    def __getitem__(self, key):
        value = self._lookup(key)
        if value is not None:
            return value
        group = self._group(key)
        return group if group is not None else key

    def get(self, key, default=None):
        value = self._lookup(key)
        if value is not None:
            return value
        group = self._group(key)
        return group if group is not None else default

    def __call__(self, key, *args, **kwargs):
        raw = self._lookup(key)
        if raw is None:
            group = self._group(key)
            return group if group is not None else key
        if not args and not kwargs:
            return raw
        try:
            return raw.format(*args, **kwargs)
        except Exception:
            return raw

    def __contains__(self, key):
        return self._lookup(key) is not None \
            or self._group_table(key) is not None

    def __setitem__(self, key, value):
        self._flat[key] = str(value)
        dict.__setitem__(self, key, str(value))

    def keys(self):
        return list(self._merged())

    def items(self):
        return list(self._merged().items())

    @property
    def name(self):
        return self._name


# --------------------------------------------------------------------------
# Runtime state + output collector. edit/reply/send_message accumulate
# into the collector of the running handler; the result JSON carries the
# joined html/text plus the ordered actions list.
# --------------------------------------------------------------------------

_CURRENT_MODULE = contextvars.ContextVar(
    "rcub_current_module", default=None)
_PENDING_REGS = contextvars.ContextVar(
    "rcub_pending_registrations", default=None)


class _State:
    # current_module / pending_registrations are per-task
    # (ContextVar): lifecycle of different modules runs in
    # parallel tasks, and a decorator firing inside one module's
    # on_load must register against THAT module, not whichever
    # module a shared attribute last pointed at.
    @property
    def current_module(self):
        return _CURRENT_MODULE.get()

    @current_module.setter
    def current_module(self, value):
        _CURRENT_MODULE.set(value)

    @property
    def pending_registrations(self):
        pending = _PENDING_REGS.get()
        if pending is None:
            pending = []
            _PENDING_REGS.set(pending)
        return pending

    @pending_registrations.setter
    def pending_registrations(self, value):
        _PENDING_REGS.set(value)

    def __init__(self):
        self.instances = []
        self.commands = {}
        self.bot_commands = {}
        self.guest_commands = {}
        self.aliases = {}
        self.bot_aliases = {}
        self.guest_aliases = {}
        self.regex_commands = []
        self.watchers = []
        self.event_handlers = []
        self.inline_handlers = {}
        self.callbacks = {}
        self.callback_handlers = []
        self.bot_update_handlers = []
        self.inline_temps = {}
        self.entity_cache = {}
        self.asset_cache = {}
        self.client_parse_mode = "html"
        self.convert_emoji = None
        self.loop_tasks = []
        self.pending_actions = []
        self.pending_outputs = []
        self.config_schemas = {}
        self.disabled_watchers = set()
        self.registered_methods = {}
        self.functional_loops = []
        self.uninstall_funcs = []
        self.registration_conflicts = []
        self.registering_compat = False
        self.form_unload = {}
        self.suspended = []
        self.owner_id = None
        raw_owner = os.environ.get("RCUB_OWNER_ID")
        if raw_owner:
            try:
                self.owner_id = int(raw_owner)
            except ValueError:
                pass


_STATE = _State()
_CURRENT = contextvars.ContextVar("rcub_collector", default=None)
_BUTTON_DEFAULTS = contextvars.ContextVar(
    "rcub_button_defaults", default=None)

# --------------------------------------------------------------------------
# Client-action RPC: module code awaits _rpc({...}); Rust executes it on
# the real Telegram client and answers with an action_result line, which
# the stdin reader resolves into the waiting future. Errors surface as
# Telethon-shaped exceptions so module `except FloodWaitError` works.
# --------------------------------------------------------------------------

_RPC_SEQ = 0
_RPC_FUTURES = {}


class RPCError(Exception):
    def __init__(self, message="", seconds=0):
        super().__init__(message)
        self.message = str(message)
        self.seconds = seconds


class FloodWaitError(RPCError):
    pass


class FloodPremiumWaitError(FloodWaitError):
    pass


class SlowModeWaitError(FloodWaitError):
    pass


class RcubUnsupportedRawError(RPCError):
    pass


def _rpc_error_class(name):
    cls = _RPC_ERROR_CLASSES.get(name)
    if cls is None:
        cls = type(name, (RPCError,), {})
        _RPC_ERROR_CLASSES[name] = cls
    return cls


_RPC_ERROR_CLASSES = {"RPCError": RPCError, "FloodWaitError": FloodWaitError,
                      "FloodPremiumWaitError": FloodPremiumWaitError,
                      "SlowModeWaitError": SlowModeWaitError,
                      "RcubUnsupportedRawError": RcubUnsupportedRawError}
for _err_name in (
        "UsernameOccupiedError", "UsernameInvalidError",
        "UsernameNotOccupiedError", "UsernamePurchaseAvailableError",
        "ChannelsAdminPublicTooMuchError", "MessageIdInvalidError",
        "MsgIdInvalidError", "ChatWriteForbiddenError",
        "ChannelPrivateError", "UserBannedInChannelError",
        "ChatAdminRequiredError", "UserNotParticipantError",
        "MessageNotModifiedError", "PeerIdInvalidError",
        "ChatIdInvalidError", "UserIdInvalidError", "BotMethodInvalidError",
        "ChatSendMediaForbiddenError", "MediaCaptionTooLongError",
        "ServerError", "TimedOutError", "TimeoutError",
        "MediaEmptyError", "FileReferenceExpiredError"):
    _rpc_error_class(_err_name)


_FLOOD_SECONDS_RES = (
    re.compile(r"FLOOD_(?:PREMIUM_)?WAIT_(\d+)"),
    re.compile(r"SLOWMODE_WAIT_(\d+)"),
    re.compile(r"wait of (\d+) seconds", re.I),
    re.compile(r"retry_after[\"'=: ]+(\d+)", re.I),
    re.compile(r"seconds[\"'=: ]+(\d+)", re.I),
    re.compile(r"(?:flood|slow ?mode)[^0-9]{0,40}(\d+)\s*(?:s|sec)", re.I),
)


def _raise_rpc_error(error):
    text = str(error or "unknown RPC error")
    if "RCUB_UNSUPPORTED_RAW" in text:
        raise RcubUnsupportedRawError(text)
    if "RCUB_NO_CLIENT" in text:
        raise RPCError(text)
    upper = text.upper()
    if "FLOOD" in upper or "SLOWMODE" in upper or "SLOW_MODE" in upper \
            or "RETRY_AFTER" in upper or "WAIT OF" in upper:
        seconds = 0
        for pattern in _FLOOD_SECONDS_RES:
            match = pattern.search(text)
            if match:
                seconds = int(match.group(1))
                break
        if "SLOW" in upper:
            raise SlowModeWaitError(text, seconds=seconds)
        if "PREMIUM" in upper:
            raise FloodPremiumWaitError(text, seconds=seconds)
        raise FloodWaitError(text, seconds=seconds)
    code = re.search(r"\b([A-Z][A-Z0-9_]{3,})\b", text)
    if code:
        name = "".join(part.capitalize()
                       for part in code.group(1).split("_")) + "Error"
        raise _rpc_error_class(name)(text)
    raise RPCError(text)


async def _rpc(action):
    global _RPC_SEQ
    _RPC_SEQ += 1
    rpc_id = _RPC_SEQ
    future = asyncio.get_running_loop().create_future()
    _RPC_FUTURES[rpc_id] = future
    _send({"type": "action", "id": rpc_id, "action": action})
    try:
        reply = await asyncio.wait_for(future, timeout=120)
    finally:
        _RPC_FUTURES.pop(rpc_id, None)
    if not reply.get("ok"):
        _raise_rpc_error(reply.get("error"))
    return reply.get("result")


def _resolve_rpc(reply):
    future = _RPC_FUTURES.get(reply.get("id"))
    if future is not None and not future.done():
        future.set_result(reply)


_BUTTON_STYLES = ("primary", "success", "danger", "link")


def _button_style(value):
    if value is None:
        return None
    value = str(getattr(value, "value", value)).strip().lower()
    if value in _BUTTON_STYLES:
        return value
    if value:
        _log("button style %r is not valid, dropping it" % value)
    return None


def _button_icon(btn):
    for key in ("icon", "emoji_id", "icon_custom_emoji_id"):
        value = btn.get(key) if isinstance(btn, dict) \
            else getattr(btn, key, None)
        if value is not None:
            return str(getattr(value, "value", value))
    emoji = btn.get("emoji") if isinstance(btn, dict) \
        else getattr(btn, "emoji", None)
    if emoji is not None and str(emoji).isdigit():
        return str(emoji)
    return None



# --------------------------------------------------------------------------
# Callback / input-temp persistence across restart: form sessions are
# persisted by Rust (.rcub_forms.json), but button handler tokens lived
# only in sidecar memory, so every module-form button died on restart
# even though the form itself survived. Persist a resolvable handler
# descriptor (bound method / module function + JSON args) and rebind
# it to the fresh module instance after load_all. Closures/lambdas and
# non-JSON args cannot be persisted and keep the old behavior.
# --------------------------------------------------------------------------

_CALLBACK_STORE = None
_CALLBACK_DEFER = 0
_CALLBACK_DIRTY = False


def _callbacks_file():
    return os.path.join(os.path.dirname(os.path.abspath(_DB_PATH)),
                        ".rcub_callbacks.json")


def _callback_store():
    global _CALLBACK_STORE
    if _CALLBACK_STORE is None:
        _CALLBACK_STORE = {"callbacks": {}, "temps": {}}
        try:
            with open(_callbacks_file(), encoding="utf-8") as f:
                raw = json.load(f)
            if isinstance(raw, dict):
                for key in _CALLBACK_STORE:
                    if isinstance(raw.get(key), dict):
                        _CALLBACK_STORE[key] = raw[key]
        except Exception:
            pass
    return _CALLBACK_STORE


def _strict_jsonable(value):
    if value is None or isinstance(value, (str, int, float, bool)):
        return True
    if isinstance(value, (list, tuple)):
        return all(_strict_jsonable(v) for v in value)
    if isinstance(value, dict):
        return all(isinstance(k, str) and _strict_jsonable(v)
                   for k, v in value.items())
    return False


def _handler_descriptor(handler, module_name=""):
    func = getattr(handler, "__func__", handler)
    qual = getattr(func, "__qualname__", "") or ""
    if not qual or "<locals>" in qual or "<lambda>" in qual:
        return None
    self_obj = getattr(handler, "__self__", None)
    if self_obj is not None and hasattr(self_obj, "name"):
        return {"kind": "method", "module": module_name or "",
                "instance": getattr(self_obj, "name", ""),
                "stem": getattr(self_obj, "_rcub_stem", ""),
                "class": type(self_obj).__name__,
                "attr": qual.split(".")[-1]}
    return {"kind": "function", "module": module_name or "",
            "py_module": getattr(func, "__module__", ""),
            "qualname": qual}


def _resolve_handler(desc):
    if not isinstance(desc, dict):
        return None
    if desc.get("kind") == "method":
        candidates = list(_STATE.instances)
        # Strict identity: (stem|instance name) AND class. The old
        # or-chain matched any instance whose class was "Module"
        # (half the modules), so a restored button could invoke
        # another module's method after restart.
        matches = []
        for instance in candidates:
            stem_ok = bool(desc.get("stem")) and getattr(
                instance, "_rcub_stem", "") == desc.get("stem")
            name_ok = bool(desc.get("instance")) and getattr(
                instance, "name", "") == desc.get("instance")
            class_ok = not desc.get("class") or \
                type(instance).__name__ == desc.get("class")
            if (stem_ok or name_ok) and class_ok:
                handler = getattr(instance, desc.get("attr") or "",
                                  None)
                if callable(handler):
                    matches.append(handler)
        if len(matches) == 1:
            return matches[0]
        if len(matches) > 1:
            _log("callback restore ambiguous for %r, not restoring"
                 % (desc,))
        return None
    module = sys.modules.get(desc.get("py_module") or "")
    if module is None:
        return None
    obj = module
    for part in (desc.get("qualname") or "").split("."):
        obj = getattr(obj, part, None)
        if obj is None:
            return None
    return obj if callable(obj) else None


def _persist_callback(kind, token, entry, handler):
    desc = _handler_descriptor(handler, entry.get("module") or "")
    if desc is None:
        return
    args = list(entry.get("args") or ())
    kwargs = dict(entry.get("kwargs") or {})
    data = entry.get("data")
    if not (_strict_jsonable(args) and _strict_jsonable(kwargs)
            and _strict_jsonable(data)):
        return
    store = _callback_store()
    bucket = store.setdefault(kind, {})
    now = time.time()
    for old in [t for t, e in bucket.items()
                if e.get("expires_at") and e["expires_at"] < now]:
        bucket.pop(old, None)
    bucket[token] = {
        "handler": desc, "args": args, "kwargs": kwargs, "data": data,
        "module": entry.get("module") or "",
        "allow_all": bool(entry.get("allow_all")),
        "allow_users": list(entry.get("allow_users") or []),
        "allow_expires_at": entry.get("allow_expires_at"),
        "expires_at": entry.get("expires_at"),
        "form_id": entry.get("form_id"),
        "article": entry.get("article")
        if _strict_jsonable(entry.get("article")) else None,
    }
    if len(bucket) > 500:
        for old in sorted(bucket, key=lambda t: bucket[t].get(
                "expires_at") or 0)[:len(bucket) - 500]:
            bucket.pop(old, None)
    # During load_all every inline_temp registration rewrote the
    # whole store; defer to one write before "ready" (forms after
    # restart still see every persisted token).
    global _CALLBACK_DIRTY
    if _CALLBACK_DEFER:
        _CALLBACK_DIRTY = True
        return
    _write_callback_store()


def _write_callback_store():
    global _CALLBACK_DIRTY
    _CALLBACK_DIRTY = False
    try:
        path = _callbacks_file()
        tmp = path + ".tmp"
        with open(tmp, "w", encoding="utf-8") as f:
            json.dump(_callback_store(), f, ensure_ascii=False)
        os.replace(tmp, path)
    except Exception:
        pass


def _flush_callbacks():
    if _CALLBACK_DIRTY:
        _write_callback_store()


def _restore_callbacks():
    store = _callback_store()
    now = time.time()
    for kind, registry in (("callbacks", _STATE.callbacks),
                           ("temps", _STATE.inline_temps)):
        for token, saved in list((store.get(kind) or {}).items()):
            if token in registry:
                continue
            if saved.get("expires_at") and saved["expires_at"] < now:
                continue
            handler = _resolve_handler(saved.get("handler"))
            if handler is None:
                continue
            registry[token] = {
                "handler": handler,
                "args": tuple(saved.get("args") or ()),
                "kwargs": dict(saved.get("kwargs") or {}),
                "data": saved.get("data"),
                "module": saved.get("module") or "",
                "allow_all": bool(saved.get("allow_all")),
                "allow_users": list(saved.get("allow_users") or []),
                "allow_expires_at": saved.get("allow_expires_at"),
                "expires_at": saved.get("expires_at"),
                "on_unload": None, "form_id": saved.get("form_id"),
                "article": saved.get("article"),
            }

def _register_input_temp(handler, ttl=900, allow_user=None, allow_ttl=100,
                         article=None, data=None, module_name="",
                         on_unload=None, form_id=None, args=(),
                         kwargs=None):
    """Button.input / inline_temp registry: switch query is
    "<uuid> <placeholder>", the typed text comes back via chosen."""
    temp_id = uuid.uuid4().hex[:16]
    while temp_id in _STATE.inline_temps:
        temp_id = uuid.uuid4().hex[:16]
    allow_all, allow_ids = _allow_spec(allow_user)
    if not module_name:
        collector = _CURRENT.get()
        module_name = getattr(collector, "module_name", "") \
            or _STATE.current_module or ""
    _STATE.inline_temps[temp_id] = {
        "handler": handler, "article": article, "data": data,
        "args": tuple(args or ()), "kwargs": dict(kwargs or {}),
        "module": module_name, "allow_all": allow_all,
        "allow_users": allow_ids, "allow_ttl": allow_ttl,
        "expires_at": time.time() + ttl if ttl is not None else None,
        "on_unload": on_unload, "form_id": form_id,
    }
    _persist_callback("temps", temp_id, _STATE.inline_temps[temp_id],
                      handler)
    return temp_id


def _normalize_button(btn):
    """One button in any module dialect -> normalized dict with kind:
    callback|url|switch|copy|game|request_phone|request_location|
    request_poll|web_app|disabled|text|auth|buy|unknown, plus
    same_peer/style/icon/align. Callable callbacks and input handlers
    register tokens/temps with allow_user enforced at press time."""
    if btn is None:
        return None
    if isinstance(btn, str):
        return {"text": btn, "kind": "callback",
                "data": "noop:" + uuid.uuid4().hex[:16]}
    if isinstance(btn, (list, tuple)):
        # (text, type, data[, hint]) loader spec, or (text, handler)
        if len(btn) >= 2 and callable(btn[1]):
            return _normalize_button(
                {"text": btn[0], "callback": btn[1]})
        if len(btn) >= 3:
            spec = {"text": btn[0], "type": btn[1], "data": btn[2]}
            if len(btn) > 3:
                spec["hint"] = btn[3]
            return _normalize_button(spec)
        if len(btn) == 1:
            return _normalize_button(btn[0])
        return None
    if not isinstance(btn, dict):
        return _normalize_button_object(btn)
    text = btn.get("text") or btn.get("label") or ""
    if not str(text):
        return None
    out = {"text": str(text)}
    style = _button_style(btn.get("style"))
    if style:
        out["style"] = style
    icon = _button_icon(btn)
    if icon:
        out["icon"] = icon
    if btn.get("align"):
        out["align"] = str(btn["align"])
    if btn.get("rich"):
        out["rich"] = True
    btype = str(btn.get("type") or "").lower()
    action = str(btn.get("action") or "").lower()
    defaults = _BUTTON_DEFAULTS.get() or {}
    allow_user = _resolve_allow_user(
        btn.get("allow_user"), btn.get("always_allow"),
        btn.get("disable_security"), btn.get("manual_security"),
        btn.get("force_me"), defaults)
    on_unload = btn.get("on_unload") or defaults.get("on_unload")
    form_id = defaults.get("form_id")
    # is-not-None chain (PR#68): a unit ttl=0 means never expires
    # and must not fall through to the 900 default; the registry
    # spells never as expires_at=None, so 0 translates to None.
    ttl = btn.get("ttl")
    if ttl is None:
        ttl = defaults.get("ttl")
    if ttl is None:
        ttl = 900
    elif ttl == 0:
        ttl = None
    allow_ttl = btn.get("allow_ttl")
    if allow_ttl is None:
        allow_ttl = 0 if allow_user == "owner" else 100

    def callback_data():
        data = btn.get("data")
        if data is None:
            data = btn.get("callback_data")
        callback = btn.get("callback")
        if callback is None and callable(btn.get("handler")) \
                and btype in ("", "callback"):
            callback = btn["handler"]
        if callable(callback):
            return _register_callback(
                callback, tuple(btn.get("args") or ()),
                btn.get("kwargs"), data, ttl=ttl,
                allow_user=allow_user, allow_ttl=allow_ttl,
                on_unload=on_unload, form_id=form_id)
        if data is None and callback is not None:
            data = callback
        if isinstance(data, (bytes, bytearray)):
            try:
                return bytes(data).decode()
            except UnicodeDecodeError:
                return "b64:" + base64.b64encode(bytes(data)).decode()
        return None if data is None else str(data)

    # input: switch into inline mode, typed text -> handler
    hint = btn.get("input")
    if hint is None:
        hint = btn.get("hint")
    if btype == "input" or (hint is not None and callable(btn.get("handler"))):
        handler = btn.get("handler") or btn.get("callback")
        if callable(handler):
            temp_id = _register_input_temp(
                handler, ttl=ttl, allow_user=allow_user,
                allow_ttl=allow_ttl,
                article=btn.get("article"), data=btn.get("data"),
                on_unload=on_unload, form_id=form_id,
                args=tuple(btn.get("args") or ()),
                kwargs=dict(btn.get("kwargs") or {}))
            out.update({"kind": "switch", "same_peer": True,
                        "switch_inline": "%s %s" % (temp_id, hint or "")})
            return out
    if action in ("close", "unload"):
        out.update({"kind": "callback", "data": _register_callback(
            _close_form_handler, ttl=ttl, allow_user=allow_user,
            allow_ttl=allow_ttl, on_unload=on_unload,
            form_id=form_id)})
        return out
    if action == "answer":
        message = btn.get("message") or ""
        alert = bool(btn.get("alert"))

        async def answer_handler(call, _m=message, _a=alert):
            await call.answer(_m, alert=_a)

        out.update({"kind": "callback", "data": _register_callback(
            answer_handler, ttl=ttl, allow_user=allow_user,
            allow_ttl=allow_ttl, on_unload=on_unload,
            form_id=form_id)})
        return out
    url = btn.get("url")
    if btype == "url" or (url and btype in ("", "url_button")):
        out.update({"kind": "url", "url": str(url or "")})
        return out
    web_app = btn.get("web_app") or btn.get("webapp")
    if btype in ("web_app", "webapp") or web_app:
        web_url = web_app.get("url") if isinstance(web_app, dict) \
            else web_app
        out.update({"kind": "web_app", "web_app_url": str(web_url or ""),
                    "url": str(web_url or "")})
        return out
    switch_current = btn.get("switch_inline_query_current_chat")
    switch_query = btn.get("switch_inline_query")
    if switch_query is None:
        switch_query = btn.get("switch_inline")
    if switch_query is None and btype in ("switch", "switch_inline"):
        switch_query = btn.get("query") or ""
    if switch_query is None and btn.get("switch") is not None:
        switch_query = btn["switch"] if isinstance(btn["switch"], str) \
            else btn.get("query") or ""
    if switch_current is not None or switch_query is not None:
        same_peer = switch_current is not None or bool(
            btn.get("same_peer", True))
        query = switch_current if switch_current is not None \
            else switch_query
        if defaults and isinstance(query, str):
            _apply_defaults_to_temp(query.split(maxsplit=1)[0]
                                    if query else "", defaults)
        out.update({"kind": "switch", "switch_inline": str(query or ""),
                    "same_peer": same_peer})
        return out
    copy_text = btn.get("copy_text")
    if copy_text is None and btype == "copy":
        copy_text = btn.get("copy") or text
    if copy_text is None and btn.get("copy") is not None \
            and not callable(btn.get("copy")):
        copy_text = btn["copy"]
    if copy_text is not None:
        if isinstance(copy_text, dict):
            copy_text = copy_text.get("text") or ""
        out.update({"kind": "copy", "copy_text": str(copy_text)})
        return out
    if btype == "game" or btn.get("game"):
        out.update({"kind": "game", "data": callback_data()})
        return out
    if btype in ("phone", "request_phone") or btn.get("request_phone") \
            or btn.get("phone"):
        out.update({"kind": "request_phone",
                    "request_title": btn.get("request_title")})
        return out
    if btype in ("location", "request_location") \
            or btn.get("request_location") or btn.get("location"):
        out.update({"kind": "request_location",
                    "request_title": btn.get("request_title"),
                    "live_period": btn.get("live_period")})
        return out
    if btype in ("poll", "request_poll") or btn.get("request_poll"):
        out.update({"kind": "request_poll",
                    "request_title": btn.get("request_title"),
                    "quiz": bool(btn.get("quiz"))})
        return out
    if btype in ("disabled", "unknown") or btn.get("disabled"):
        out.update({"kind": "disabled"})
        return out
    if hint is not None:
        # input button without a handler: still open inline mode
        # with the hint instead of a dead noop callback.
        out.update({"kind": "switch", "same_peer": True,
                    "switch_inline": str(hint)})
        return out
    if btype == "text" or btn.get("resize") is not None \
            or btn.get("selective") is not None:
        if btn.get("data") is None and btn.get("callback") is None \
                and not callable(btn.get("handler")):
            out.update({"kind": "text",
                        "resize": btn.get("resize", True),
                        "selective": btn.get("selective", False)})
            return out
    data = callback_data()
    if defaults and isinstance(data, str):
        _apply_defaults_to_token(data, defaults)
    out.update({"kind": "callback",
                "data": data if data is not None
                else "noop:" + uuid.uuid4().hex[:16]})
    return out


def _normalize_button_object(btn):
    """Telethon layer-229 button / InlineButton / rich spec objects."""
    if hasattr(btn, "to_dict") and callable(btn.to_dict):
        try:
            as_dict = btn.to_dict()
        except Exception:
            as_dict = None
        if isinstance(as_dict, dict) and as_dict.get("text"):
            return _normalize_button(as_dict)
    text = getattr(btn, "text", None)
    if not isinstance(text, str) or not text:
        return None
    out = {"text": text}
    style_obj = getattr(btn, "style", None)
    style = None
    icon = None
    if style_obj is not None and not isinstance(style_obj, str):
        icon = getattr(style_obj, "icon", None)
        for flag, name in (("bg_primary", "primary"),
                           ("bg_success", "success"),
                           ("bg_danger", "danger")):
            if getattr(style_obj, flag, None):
                style = name
    else:
        style = _button_style(style_obj)
    if style:
        out["style"] = style
    icon = icon or _button_icon(btn)
    if icon:
        out["icon"] = str(icon)
    if getattr(btn, "align", None):
        out["align"] = str(btn.align)
    inner = getattr(btn, "type", None)
    src = inner if inner is not None and not isinstance(inner, str) else btn
    inner_name = type(src).__name__.lower() if src is not btn else ""
    data = getattr(src, "data", None)
    url = getattr(src, "url", None)
    query = getattr(src, "query", None)
    if query is None:
        query = getattr(src, "switch_inline", None)
    copy_text = getattr(src, "copy_text", None)
    if "webview" in inner_name or "webapp" in inner_name:
        out.update({"kind": "web_app", "web_app_url": str(url or ""),
                    "url": str(url or "")})
    elif url:
        out.update({"kind": "url", "url": str(url)})
    elif query is not None and ("switch" in inner_name or src is btn
                                and getattr(btn, "switch_inline", None)
                                is not None):
        out.update({"kind": "switch", "switch_inline": str(query),
                    "same_peer": bool(getattr(src, "same_peer", True))})
    elif copy_text is not None:
        out.update({"kind": "copy", "copy_text": str(copy_text)})
    elif "game" in inner_name or getattr(btn, "game", None):
        out.update({"kind": "game"})
    elif "phone" in inner_name or getattr(btn, "request_phone", None):
        out.update({"kind": "request_phone"})
    elif "location" in inner_name or getattr(btn, "request_location", None):
        out.update({"kind": "request_location",
                    "live_period": getattr(src, "live_period", None)})
    elif "poll" in inner_name or getattr(btn, "request_poll", None):
        out.update({"kind": "request_poll",
                    "quiz": bool(getattr(src, "quiz", False))})
    elif getattr(btn, "disabled", None) or "disabled" in inner_name:
        out.update({"kind": "disabled"})
    elif data is not None or callable(getattr(btn, "callback", None)) \
            or callable(getattr(btn, "handler", None)):
        return _normalize_button({
            "text": text, "data": data, "style": style, "icon": icon,
            "callback": getattr(btn, "callback", None),
            "handler": getattr(btn, "handler", None),
            "args": getattr(btn, "args", None),
            "kwargs": getattr(btn, "kwargs", None),
            "allow_user": getattr(btn, "allow_user", None),
            "always_allow": getattr(btn, "always_allow", None),
            "force_me": getattr(btn, "force_me", None),
            "manual_security": getattr(btn, "manual_security", None),
            "disable_security": getattr(btn, "disable_security", None),
            "on_unload": getattr(btn, "on_unload", None)})
    else:
        out.update({"kind": "text",
                    "resize": getattr(src, "resize", True),
                    "selective": getattr(src, "selective", False)})
    return out


async def _run_on_unload(form_id, call=None, func=None):
    """Fire a form's on_unload exactly once (close/delete/ttl)."""
    if func is None and form_id:
        func = _STATE.form_unload.pop(form_id, None)
    elif form_id:
        _STATE.form_unload.pop(form_id, None)
    if not callable(func):
        return
    try:
        await _maybe_await(_call_with_arity(func, call))
    except Exception:
        _log("form on_unload failed:\n%s" % traceback.format_exc())


async def _form_unload_timer(form_id, ttl, form_message):
    try:
        await asyncio.sleep(max(0.0, float(ttl)))
    except (TypeError, ValueError):
        return
    await _run_on_unload(form_id, form_message)


def _apply_defaults_to_token(token, defaults):
    """Button.inline pre-registers its token before the form exists;
    form-level force_me/always_allow/... must still govern it."""
    entry = _STATE.callbacks.get(token)
    if entry is None:
        return
    base = "all" if entry.get("allow_all") else (
        entry.get("allow_users") or None)
    resolved = _resolve_allow_user(base, defaults=defaults)
    allow_all, allow_ids = _allow_spec(resolved)
    entry["allow_all"] = allow_all
    entry["allow_users"] = allow_ids
    if resolved == "owner":
        entry["allow_expires_at"] = None
    if defaults.get("on_unload") and not entry.get("on_unload"):
        entry["on_unload"] = defaults["on_unload"]
    if defaults.get("form_id"):
        entry["form_id"] = defaults["form_id"]


def _apply_defaults_to_temp(temp_id, defaults):
    temp = _STATE.inline_temps.get(temp_id)
    if temp is None:
        return
    base = "all" if temp.get("allow_all") else (
        temp.get("allow_users") or None)
    resolved = _resolve_allow_user(base, defaults=defaults)
    allow_all, allow_ids = _allow_spec(resolved)
    temp["allow_all"] = allow_all
    temp["allow_users"] = allow_ids
    if defaults.get("on_unload") and not temp.get("on_unload"):
        temp["on_unload"] = defaults["on_unload"]
    if defaults.get("form_id"):
        temp["form_id"] = defaults["form_id"]


async def _close_form_handler(call):
    await call.delete()
    try:
        await call.answer()
    except Exception:
        pass


def _is_inline_message_id(value):
    """Bot API inline_message_id (b64url 20/24 bytes) or MCUB
    positional dc:owner:id:hash. FHeta passes it as the entity
    to inline.bot.edit_message, which used to die in the kernel
    with Cannot find any entity corresponding to "AgAAA..."."""
    if not isinstance(value, str) or not value:
        return False
    parts = value.split(":")
    if len(parts) in (3, 4) and all(
            part.lstrip("-").isdigit() for part in parts):
        return True
    if len(value) < 20 or any(c.isspace() for c in value) \
            or "@" in value or "/" in value or "." in value:
        return False
    try:
        import base64 as _b64
        raw = _b64.urlsafe_b64decode(
            value + "=" * (-len(value) % 4))
    except Exception:
        return False
    return len(raw) in (20, 24)


async def _edit_inline_message(inline_id, text, kwargs):
    """Edit an inline-bot message by inline_message_id through
    the kernel edit_rich_message RPC (plain edit_message has no
    inline route in Rust; rich path falls back to plain HTML)."""
    kwargs = dict(kwargs or {})
    buttons = kwargs.pop("buttons", None)
    if buttons is None:
        buttons = kwargs.pop("reply_markup", None)
    else:
        kwargs.pop("reply_markup", None)
    for key in ("chat_id", "message_id", "inline_message_id",
                "parse_mode", "disable_web_page_preview",
                "link_preview_options"):
        kwargs.pop(key, None)
    return await _CLIENT.edit_rich_message(
        0, None, html=_text_of(text) if text is not None else "",
        inline_message_id=str(inline_id), buttons=buttons,
        buttons_set=buttons is not None, **kwargs)



def _normalize_buttons(buttons):
    """Rows of buttons. A flat list is one button per row (original
    handlers/loader semantics); nested lists are rows; a rich row
    spec keeps its align. Callback data is capped at 64 bytes via
    the token registry (handler receives the original data)."""
    if not buttons:
        return []
    if isinstance(buttons, dict) and not buttons.get("text"):
        # reply_markup={"inline_keyboard": rows} / {"buttons": rows}
        for key in ("inline_keyboard", "buttons", "rows", "keyboard"):
            if buttons.get(key) is not None:
                buttons = buttons[key]
                break
    if not isinstance(buttons, (list, tuple, dict)):
        # Telethon markup object: .rows / .buttons / .inline_keyboard
        for attr in ("inline_keyboard", "rows", "buttons", "keyboard"):
            value = getattr(buttons, attr, None)
            if value is not None:
                buttons = value
                break
    if isinstance(buttons, dict) and buttons.get("__rich_row__"):
        buttons = [buttons]
    elif isinstance(buttons, dict) or not isinstance(buttons, (list, tuple)):
        buttons = [[buttons]]
    elif buttons and not isinstance(buttons[0], (list, tuple)) \
            and not (isinstance(buttons[0], dict)
                     and buttons[0].get("__rich_row__")):
        buttons = [[b] for b in buttons]
    # Raw TL ReplyInlineMarkup/KeyboardButtonRow unwrap
    def _unwrap_markup(value):
        if isinstance(value, (list, tuple)):
            return [_unwrap_markup(v) for v in value]
        rows_attr = getattr(value, "rows", None)
        if rows_attr is not None and type(value).__name__ in (
                "ReplyInlineMarkup", "ReplyKeyboardMarkup",
                "ReplyKeyboardHide", "ReplyKeyboardForceReply"):
            return _unwrap_markup(list(rows_attr))
        btns_attr = getattr(value, "buttons", None)
        if btns_attr is not None and type(value).__name__ == \
                "KeyboardButtonRow":
            return [_unwrap_markup(b) for b in btns_attr]
        return value
    buttons = _unwrap_markup(buttons)
    if buttons and not isinstance(buttons[0], (list, tuple)):
        buttons = [[b] for b in buttons]
    rows = []
    for row in buttons:
        align = None
        if isinstance(row, dict) and row.get("__rich_row__"):
            align = row.get("align")
            row = row.get("buttons") or []
        elif not isinstance(row, (list, tuple)):
            row = [row]
        normalized = [b for b in (_normalize_button(b) for b in row) if b]
        for btn in normalized:
            if align and not btn.get("align"):
                btn["align"] = align
            data = btn.get("data")
            if data and len(str(data).encode()) > 64:
                defaults = _BUTTON_DEFAULTS.get() or {}
                wrapped = _register_callback(
                    None, data=data, ttl=86400,
                    allow_user=_resolve_allow_user(
                        None, defaults=defaults)
                    if defaults else None,
                    on_unload=defaults.get("on_unload"),
                    form_id=defaults.get("form_id"))
                btn["data"] = wrapped
        if normalized:
            rows.append(normalized)
    return rows


def _normalize_buttons_with(buttons, defaults):
    if not defaults:
        return _normalize_buttons(buttons)
    token = _BUTTON_DEFAULTS.set(defaults)
    try:
        return _normalize_buttons(buttons)
    finally:
        _BUTTON_DEFAULTS.reset(token)


class Collector:
    def __init__(self):
        self.outputs = []
        self.actions = []
        self.closed = False
        self.module_name = ""

    def add(self, kind, text, chat_id=None, buttons=None, alert=False,
            **spec_kwargs):
        """spec_kwargs: parse_mode/entities/link_preview/silent/
        reply_to/message_id/file/rich/form/keep_text/url/cache_time.
        buttons=None means "not touched", [] means "remove buttons"."""
        defaults = spec_kwargs.pop("_button_defaults", None)
        spec = _msg_spec(text, spec_kwargs,
                         reply_default=spec_kwargs.get("_reply_default"))
        output = {
            "kind": kind,
            "chat_id": chat_id,
            "text": spec["text"],
            "raw_text": spec["raw_text"],
            "html": spec["html"],
            "parse_mode": spec["parse_mode"],
            "entities": spec["entities"],
            "premium_emoji": spec["premium_emoji"],
            "link_preview": spec["link_preview"],
            "silent": spec["silent"],
            "background": spec["background"],
            "clear_draft": spec["clear_draft"],
            "invert_media": spec["invert_media"],
            "noforwards": spec["noforwards"],
            "schedule": spec["schedule"],
            "reply_to": spec["reply_to"],
            "convert_emoji": spec["convert_emoji"],
            "buttons": _normalize_buttons_with(buttons, defaults),
            "buttons_set": buttons is not None,
            "alert": bool(alert),
            "message_id": spec_kwargs.get("message_id"),
            "file": spec_kwargs.get("file"),
            "rich": spec_kwargs.get("rich"),
            "form": spec_kwargs.get("form"),
            "keep_text": bool(spec_kwargs.get("keep_text")),
            "url": spec_kwargs.get("url"),
            "cache_time": spec_kwargs.get("cache_time"),
            "inline_message_id": spec_kwargs.get("inline_message_id"),
        }
        # PR#68: an edit that explicitly named security/ttl carries
        # the resolved override to the kernel as form={allow_user,
        # ttl}; inherited-only defaults emit nothing, so the kernel
        # session keeps (and restarts) its unit settings. The
        # marker is set by InlineMessage.edit/edit_rich, the only
        # paths that know what the edit itself named vs inherited.
        marker = defaults.get("_form_edit_explicit") \
            if isinstance(defaults, dict) else None
        if isinstance(marker, dict) and output["form"] is None:
            form_override = {}
            if marker.get("security") or marker.get("unit"):
                resolved = _resolve_allow_user(
                    defaults.get("allow_user"),
                    defaults.get("always_allow"),
                    defaults.get("disable_security"),
                    defaults.get("manual_security"),
                    defaults.get("force_me"))
                form_override["allow_user"] = \
                    _form_allow_value(resolved)
            if marker.get("security") or marker.get("ttl"):
                form_override["ttl"] = defaults.get("ttl")
            if form_override:
                output["form"] = form_override
        # rich_media/files passed straight to a collector output
        # (edit/form without an explicit rich= payload) must reach
        # the kernel as rich.files, or tg://photo?id=... refs in
        # the HTML dangle and the form dies in plain fallback.
        _rich_media = spec_kwargs.get("rich_media") \
            or spec_kwargs.get("files")
        if _rich_media:
            if isinstance(output.get("rich"), dict):
                _rich = dict(output["rich"])
                _have = {str(f.get("ref"))
                         for f in (_rich.get("files") or [])
                         if isinstance(f, dict)}
                _rich["files"] = list(_rich.get("files") or []) + [
                    f for f in _rich_files_payload(_rich_media)
                    if str(f.get("ref")) not in _have]
                _normalize_rich_files(_rich)
                output["rich"] = _rich
            else:
                output["rich"] = _rich_payload(
                    html=spec_kwargs.get("rich_html"),
                    text=text, kwargs=spec_kwargs)
        elif isinstance(output.get("rich"), dict):
            _rich = dict(output["rich"])
            _normalize_rich_files(_rich)
            output["rich"] = _rich
        if "send_as" in spec:
            output["send_as"] = spec["send_as"]
        for key, value in spec_kwargs.items():
            if key not in output and not key.startswith("_") \
                    and key not in ("buttons", "reply_markup",
                                    "parse_mode", "entities",
                                    "formatting_entities",
                                    "rich_message", "rich_html",
                                    "rich_markdown", "rich_text",
                                    "rich_buttons", "rich_parse_mode",
                                    "rtl", "noautolink", "fallback",
                                    "rich_media", "files", "file"):
                output[key] = _jsonable(value)
        if self.closed:
            # Background task writing after the result was sent:
            # queue for the next result instead of losing the output
            # (detached forms never reached Rust before).
            _STATE.pending_outputs.append(output)
            return len(_STATE.pending_outputs) - 1
        if spec_kwargs.get("_sealed"):
            output["_sealed"] = True
        if kind in ("edit", "live_edit") \
                and not spec_kwargs.get("new_output"):
            # Repeated edits of one message collapse in the result
            # (final text wins for pipeline/dispatch consumers);
            # live_edit markers are edits already executed via RPC
            # mid-handler, recorded only for that result shape and
            # skipped by the Rust renderers.
            for existing in self.outputs:
                if existing["kind"] == kind and \
                        not existing.get("_sealed") and \
                        existing.get("message_id") == output["message_id"]:
                    _keep_file = existing.get("file")
                    _keep_files = existing.get("files")
                    _keep_buttons = existing.get("buttons")
                    _keep_bset = existing.get("buttons_set")
                    _keep_form = existing.get("form")
                    existing.update(output)
                    if not output.get("form") and _keep_form:
                        # A later plain edit must not drop an
                        # earlier edit's explicit security/TTL
                        # override (PR#68 chain within one handler).
                        existing["form"] = _keep_form
                    if not output.get("file") and _keep_file:
                        existing["file"] = _keep_file
                    if not output.get("files") and _keep_files:
                        existing["files"] = _keep_files
                    if not output.get("buttons_set") and _keep_bset:
                        existing["buttons"] = _keep_buttons
                        existing["buttons_set"] = True
                    return self.outputs.index(existing)
        self.outputs.append(output)
        return len(self.outputs) - 1

    def replace(self, index, text, buttons=None, **spec_kwargs):
        if 0 <= index < len(self.outputs):
            spec = _msg_spec(text, spec_kwargs)
            output = self.outputs[index]
            output.update({
                "text": spec["text"], "raw_text": spec["raw_text"],
                "html": spec["html"], "parse_mode": spec["parse_mode"],
                "entities": spec["entities"],
                "premium_emoji": spec["premium_emoji"],
                "link_preview": spec["link_preview"],
            })
            if spec["reply_to"] is not None:
                output["reply_to"] = spec["reply_to"]
            if buttons is not None:
                output["buttons"] = _normalize_buttons_with(
                    buttons, spec_kwargs.pop("_button_defaults", None))
                output["buttons_set"] = True
            for key in ("file", "rich", "form", "message_id"):
                if spec_kwargs.get(key) is not None:
                    output[key] = spec_kwargs[key]

    def action(self, kind, **fields):
        entry = {"kind": kind}
        entry.update(_jsonable(fields))
        self.actions.append(entry)

    def result(self, found=True, denied=False):
        self.closed = True
        pending = _STATE.pending_actions
        _STATE.pending_actions = []
        queued = _STATE.pending_outputs
        _STATE.pending_outputs = []
        self.outputs = queued + self.outputs
        for output in self.outputs:
            output.pop("_sealed", None)
        return {
            "type": "result",
            "text": "\n\n".join(o["text"] for o in self.outputs),
            "html": "\n\n".join(o["html"] for o in self.outputs),
            "results": [o["html"] for o in self.outputs],
            "outputs": self.outputs,
            "buttons": self.outputs[-1]["buttons"] if self.outputs else [],
            "actions": self.actions + pending,
            "found": bool(found),
            "denied": bool(denied),
        }


def _empty_result(found=False, denied=False):
    return Collector().result(found=found, denied=denied)


class PeerUser(_TLObject):
    _fields = ("user_id",)

    def __init__(self, user_id=0):
        self.user_id = int(user_id or 0)


class PeerChat(_TLObject):
    _fields = ("chat_id",)

    def __init__(self, chat_id=0):
        self.chat_id = abs(int(chat_id or 0))


class PeerChannel(_TLObject):
    _fields = ("channel_id",)

    def __init__(self, channel_id=0):
        self.channel_id = abs(int(channel_id or 0))


def _marked_chat_id(bare_id, kind):
    bare_id = abs(int(bare_id or 0))
    if kind == "channel":
        return int("-100" + str(bare_id))
    if kind == "chat":
        return -bare_id
    return bare_id


def _bare_from_marked(chat_id):
    chat_id = int(chat_id or 0)
    if chat_id <= -1000000000000:
        return abs(chat_id) - 1000000000000, "channel"
    if chat_id < 0:
        return -chat_id, "chat"
    return chat_id, "user"


class Entity(_TLObject):
    """Telegram entity (user/chat/channel). Filled from Rust RPC results
    when available; bare-id construction keeps the old stub behavior.
    User/Chat/Channel accept the Telethon TL positional order
    (User(id, access_hash, first_name, ...), Channel(id, title,
    photo, date, access_hash, ...))."""

    _fields = ("id",)

    def __init__(self, entity_id=0, username=None, title=None,
                 first_name=None, chat_id=None, kind=None, **fields):
        if chat_id is not None and not entity_id:
            entity_id, kind = _bare_from_marked(chat_id)
        self.id = abs(int(entity_id or 0))
        self.username = username
        self.title = title or ""
        self.first_name = first_name or title or ""
        self.last_name = fields.get("last_name") or ""
        self.kind = kind or fields.get("kind") or (
            _bare_from_marked(chat_id)[1] if chat_id is not None else "user")
        self.chat_id = chat_id if chat_id is not None else _marked_chat_id(
            self.id, self.kind)
        self.access_hash = fields.get("access_hash")
        self.megagroup = bool(fields.get("megagroup")) or (
            self.kind == "channel" and fields.get("broadcast") is False
            and "megagroup" in fields)
        self.broadcast = bool(fields.get("broadcast"))
        self.gigagroup = bool(fields.get("gigagroup"))
        self.forum = bool(fields.get("forum"))
        self.bot = bool(fields.get("bot"))
        self.verified = bool(fields.get("verified"))
        self.premium = bool(fields.get("premium"))
        self.deleted = bool(fields.get("deleted"))
        self.participants_count = fields.get("participants_count")
        self.is_self = bool(fields.get("is_self")) or bool(
            _STATE.owner_id and self.id == _STATE.owner_id
            and self.kind == "user")
        self.phone = fields.get("phone")
        self.creator = bool(fields.get("creator"))
        self.scam = bool(fields.get("scam"))
        self.fake = bool(fields.get("fake"))
        self.restricted = bool(fields.get("restricted"))
        self.contact = bool(fields.get("contact"))
        self.mutual_contact = bool(fields.get("mutual_contact"))
        self.lang_code = fields.get("lang_code")
        self.usernames = fields.get("usernames") or []
        self.status = fields.get("status")
        self.about = fields.get("about")
        self.date = _tl_datetime(fields.get("date"))
        self.photo = fields.get("photo")
        self.left = bool(fields.get("left"))
        self.admin_rights = ChatAdminRights.from_value(
            fields.get("admin_rights")) \
            if fields.get("admin_rights") is not None else None
        self.banned_rights = ChatBannedRights.from_value(
            fields.get("banned_rights")) \
            if fields.get("banned_rights") is not None else None
        self.default_banned_rights = ChatBannedRights.from_value(
            fields.get("default_banned_rights")) \
            if fields.get("default_banned_rights") is not None else None
        self.participant = fields.get("participant")
        for key, value in fields.items():
            if not hasattr(self, key):
                setattr(self, key, value)
        if self.id:
            _STATE.entity_cache[self.chat_id] = self

    @classmethod
    def from_dict(cls, data):
        if isinstance(data, Entity):
            return data
        if not isinstance(data, dict):
            return _entity_from_ref(data)
        if isinstance(data.get("entity"), dict):
            data = data["entity"]
        cls = {"user": User, "chat": Chat,
               "channel": Channel}.get(data.get("kind"), cls)
        fields = {k: v for k, v in data.items() if k not in (
            "id", "username", "title", "first_name", "chat_id", "kind")}
        return cls(
            data.get("id") or 0, username=data.get("username"),
            title=data.get("title"), first_name=data.get("first_name"),
            chat_id=data.get("chat_id"), kind=data.get("kind"), **fields)

    @property
    def name(self):
        if self.kind == "user":
            return " ".join(p for p in (self.first_name, self.last_name)
                            if p) or self.username or str(self.id)
        return self.title or self.first_name or str(self.id)

    @property
    def peer_id(self):
        return {"user": PeerUser, "chat": PeerChat,
                "channel": PeerChannel}[self.kind](self.id)

    @property
    def input_entity(self):
        if self.kind == "channel":
            return InputPeerChannel(self.id, self.access_hash or 0)
        if self.kind == "chat":
            return InputPeerChat(self.id)
        return InputPeerUser(self.id, self.access_hash or 0)

    @property
    def mention(self):
        name = _escape_html(self.name)
        if self.kind == "user":
            return '<a href="tg://user?id=%s">%s</a>' % (self.id, name)
        if self.username:
            return '<a href="https://t.me/%s">%s</a>' % (
                self.username, name)
        return name

    def __eq__(self, other):
        return isinstance(other, Entity) and self.id == other.id \
            and self.kind == other.kind and self.id != 0

    def __hash__(self):
        return hash((self.kind, self.id))

    def __bool__(self):
        return self.id != 0

    def __str__(self):
        return self.name

    def __repr__(self):
        return "%s(id=%r, username=%r)" % (
            type(self).__name__, self.id, self.username)


def _entity_tl_init(entity, args, kwargs, kind):
    values = dict(zip(type(entity)._fields, args))
    values.update(kwargs)
    Entity.__init__(
        entity, values.pop("id", 0),
        username=values.pop("username", None),
        title=values.pop("title", None),
        first_name=values.pop("first_name", None),
        chat_id=values.pop("chat_id", None),
        kind=values.pop("kind", None) or kind, **values)


class User(Entity):
    _fields = (
        "id", "access_hash", "first_name", "last_name", "username",
        "phone", "photo", "status", "bot_info_version",
        "restriction_reason", "bot_inline_placeholder", "lang_code",
        "emoji_status", "usernames", "stories_max_id", "color",
        "profile_color", "bot_active_users", "bot_verification_icon",
        "send_paid_messages_stars", "linked_community_id", "self",
        "contact", "mutual_contact", "deleted", "bot",
        "bot_chat_history", "bot_nochats", "verified", "restricted",
        "min", "bot_inline_geo", "support", "scam", "apply_min_photo",
        "fake", "bot_attach_menu", "premium", "attach_menu_enabled",
        "bot_can_edit", "close_friend", "stories_hidden",
        "stories_unavailable", "contact_require_premium",
        "bot_business", "bot_has_main_app", "bot_forum_view",
        "bot_forum_can_manage_topics", "bot_can_manage_bots",
        "bot_guestchat", "bot_guard", "bot_forum_sidebar")

    def __init__(self, *args, **kwargs):
        _entity_tl_init(self, args, kwargs, "user")


class Chat(Entity):
    _fields = (
        "id", "title", "photo", "participants_count", "date",
        "version", "migrated_to", "admin_rights",
        "default_banned_rights", "creator", "left", "deactivated",
        "call_active", "call_not_empty", "noforwards")

    def __init__(self, *args, **kwargs):
        _entity_tl_init(self, args, kwargs, "chat")


class Channel(Entity):
    _fields = (
        "id", "title", "photo", "date", "access_hash", "username",
        "restriction_reason", "admin_rights", "banned_rights",
        "default_banned_rights", "participants_count", "usernames",
        "stories_max_id", "color", "profile_color", "emoji_status",
        "level", "subscription_until_date", "bot_verification_icon",
        "send_paid_messages_stars", "linked_monoforum_id",
        "linked_community_id", "pinned_msg_id", "creator", "left",
        "broadcast", "verified", "megagroup", "restricted",
        "signatures", "min", "scam", "has_link", "has_geo",
        "slowmode_enabled", "call_active", "call_not_empty", "fake",
        "gigagroup", "noforwards", "join_to_send", "join_request",
        "forum", "stories_hidden", "stories_hidden_min",
        "stories_unavailable", "signature_profiles", "autotranslation",
        "broadcast_messages_allowed", "monoforum", "forum_tabs",
        "in_news", "forum_sidebar")

    def __init__(self, *args, **kwargs):
        _entity_tl_init(self, args, kwargs, "channel")


def _stub_field(value, *names):
    kwargs = getattr(value, "_kwargs", None) or {}
    args = getattr(value, "_args", None) or ()
    for name in names:
        if kwargs.get(name) is not None:
            return kwargs[name]
        if getattr(value, name, None) is not None:
            return getattr(value, name)
    return args[0] if args else None


def _entity_from_ref(ref, chat_id=None):
    if isinstance(ref, Entity):
        return ref
    if isinstance(ref, Dialog):
        return ref.entity
    if isinstance(ref, dict):
        return Entity.from_dict(ref)
    if isinstance(ref, PeerUser):
        return User(ref.user_id, kind="user")
    if isinstance(ref, PeerChat):
        return Chat(ref.chat_id, kind="chat")
    if isinstance(ref, PeerChannel):
        return Channel(ref.channel_id, kind="channel")
    if isinstance(ref, (InputPeerUser, InputPeerChat, InputPeerChannel)):
        kind = ref.kind
        bare = _bare_from_marked(ref.chat_id)[0]
        cls = {"user": User, "chat": Chat, "channel": Channel}[kind]
        return cls(bare, kind=kind,
                   access_hash=getattr(ref, "access_hash", None))
    if isinstance(ref, int):
        return Entity(chat_id=chat_id if chat_id is not None else ref)
    if isinstance(ref, str):
        if ref in ("me", "self"):
            return Entity(_STATE.owner_id or 0, first_name="me")
        try:
            return Entity(chat_id=int(ref))
        except ValueError:
            return Entity(0, username=ref.lstrip("@"), title=ref)
    cls_name = type(ref).__name__
    if cls_name in ("InputPeerUser", "InputUser", "InputUserSelf",
                    "InputPeerSelf"):
        user_id = _STATE.owner_id if "Self" in cls_name else _stub_field(
            ref, "user_id", "id")
        return User(user_id or 0, kind="user",
                    access_hash=_stub_field(ref, "access_hash"))
    if cls_name in ("InputPeerChannel", "InputChannel"):
        return Channel(_stub_field(ref, "channel_id", "id") or 0,
                       kind="channel",
                       access_hash=_stub_field(ref, "access_hash"))
    if cls_name in ("InputPeerChat", "InputChat"):
        return Chat(_stub_field(ref, "chat_id", "id") or 0, kind="chat")
    entity_id = getattr(ref, "id", 0) or 0
    return Entity(entity_id,
                  username=getattr(ref, "username", None),
                  title=getattr(ref, "title", None),
                  first_name=getattr(ref, "first_name", None),
                  chat_id=chat_id if chat_id is not None
                  else getattr(ref, "chat_id", None),
                  kind=getattr(ref, "kind", None))


def _chat_id_from_ref(ref, default=None):
    """Marked (Bot-API dialog) chat id for a peer reference, or None
    when it is a username Rust must resolve."""
    if isinstance(ref, bool):
        return default
    if isinstance(ref, int):
        return ref
    if isinstance(ref, Entity):
        return ref.chat_id
    if isinstance(ref, Dialog):
        return ref.id
    if isinstance(ref, PeerUser):
        return ref.user_id
    if isinstance(ref, PeerChat):
        return -abs(ref.chat_id)
    if isinstance(ref, PeerChannel):
        return _marked_chat_id(ref.channel_id, "channel")
    if isinstance(ref, InputPeerChat):
        return -abs(ref.chat_id)
    if isinstance(ref, (InputPeerUser, InputPeerChannel)):
        return ref.chat_id
    if isinstance(ref, str):
        if ref in ("me", "self"):
            return _STATE.owner_id
        try:
            return int(ref)
        except ValueError:
            return default
    cls_name = type(ref).__name__
    if cls_name == "PeerUser":
        return _stub_field(ref, "user_id", "id") or default
    if cls_name == "PeerChat":
        chat_id = _stub_field(ref, "chat_id", "id")
        return -abs(chat_id) if chat_id else default
    if cls_name == "PeerChannel":
        channel_id = _stub_field(ref, "channel_id", "id")
        return _marked_chat_id(channel_id, "channel") \
            if channel_id else default
    if cls_name in ("InputUserSelf", "InputPeerSelf"):
        return _STATE.owner_id
    if cls_name in ("InputPeerUser", "InputUser"):
        return _stub_field(ref, "user_id", "id") or default
    if cls_name in ("InputPeerChannel", "InputChannel"):
        channel_id = _stub_field(ref, "channel_id", "id")
        return _marked_chat_id(channel_id, "channel") \
            if channel_id else default
    if cls_name in ("InputPeerChat", "InputChat"):
        chat_id = _stub_field(ref, "chat_id", "id")
        return -abs(chat_id) if chat_id else default
    chat_id = getattr(ref, "chat_id", None)
    if isinstance(chat_id, int) and chat_id:
        return chat_id
    entity_id = getattr(ref, "id", None)
    return entity_id if isinstance(entity_id, int) else default


_USERNAME_RE = re.compile(r"[A-Za-z][A-Za-z0-9_]{4,31}")


def _valid_username(raw):
    """Telethon username format after stripping @/t.me forms:
    [a-zA-Z][a-zA-Z0-9_]{4,31}, else None (no RPC may be spent)."""
    if not isinstance(raw, str):
        return None
    name = raw.strip()
    for prefix in ("https://t.me/", "http://t.me/",
                   "https://telegram.me/", "http://telegram.me/",
                   "t.me/", "telegram.me/"):
        if name.startswith(prefix):
            name = name[len(prefix):]
            break
    name = name.lstrip("@").split("/")[0].split("?")[0].split("#")[0]
    return name if _USERNAME_RE.fullmatch(name) else None


def _filter_name(value):
    """InputMessagesFilter* instance/class/str -> bare filter name
    Rust maps to the TL constructor (None = no filter)."""
    if value is None:
        return None
    name = value if isinstance(value, str) else type(value).__name__ \
        if not isinstance(value, type) else value.__name__
    name = name.removeprefix("InputMessagesFilter")
    return name or None


def _cannot_find(entity):
    return ValueError(
        'Cannot find any entity corresponding to "%s"' % (entity,))


def _peer_ref_fields(ref):
    """RPC peer selector: {"chat_id": marked} or {"username": name} or
    {"phone": ...} or {"invite_hash": ...}."""
    chat_id = _chat_id_from_ref(ref)
    if chat_id:
        fields = {"chat_id": chat_id}
        access_hash = getattr(ref, "access_hash", None)
        if access_hash:
            fields["access_hash"] = access_hash
        return fields
    if isinstance(ref, str) and ref.strip():
        text = ref.strip()
        invite = re.search(
            r"(?:t\.me/\+|t\.me/joinchat/|joinchat/)([A-Za-z0-9_-]+)", text)
        if invite:
            return {"invite_hash": invite.group(1)}
        if re.fullmatch(r"\+?\d[\d\s()-]{6,}\d", text):
            return {"phone": re.sub(r"[\s()-]", "", text)}
        username = _valid_username(text)
        if username:
            return {"username": username}
        # Not a username/phone/invite/id: Telethon raises locally,
        # never a contacts.resolveUsername RPC (USERNAME_INVALID).
        return {"invalid_entity": text}
    username = getattr(ref, "username", None)
    if username:
        valid = _valid_username(str(username))
        if valid:
            return {"username": valid}
        return {"invalid_entity": str(username)}
    return {"chat_id": chat_id or 0}


class _PatternMatch:
    """event.pattern_match: real re.Match when a pattern filter ran,
    else the command shape group(0)=text, group(1)=args."""

    def __init__(self, args, text, match=None):
        self._args = args
        self._text = text
        self._match = match

    def group(self, *index):
        if self._match is not None:
            return self._match.group(*(index or (0,)))
        if not index or index == (0,):
            return self._text
        if index == (1,):
            return self._args
        return None

    def groups(self):
        if self._match is not None:
            return self._match.groups()
        return (self._args,)

    def groupdict(self):
        return self._match.groupdict() if self._match else {}

    def span(self, index=0):
        return self._match.span(index) if self._match else (0, 0)

    def start(self, index=0):
        return self.span(index)[0]

    def end(self, index=0):
        return self.span(index)[1]


class _InnerMessage:
    """event.message in MCUB: the Message object; its .message is text."""

    def __init__(self, event):
        object.__setattr__(self, "_event", event)

    @property
    def message(self):
        return self._event.text

    def __getattr__(self, name):
        return getattr(object.__getattribute__(self, "_event"), name)

    def __setattr__(self, name, value):
        setattr(object.__getattribute__(self, "_event"), name, value)

    def __str__(self):
        return object.__getattribute__(self, "_event").text or ""

    def __repr__(self):
        return repr(object.__getattribute__(self, "_event"))


_ACTION_JOINED = ("ChatAddUser", "ChatJoinedByLink", "ChatJoinedByRequest",
                  "ChannelJoined", "joined", "user_joined", "add_user")
_ACTION_LEFT = ("ChatDeleteUser", "left", "user_left", "delete_user")
_ACTION_TITLE = ("ChatEditTitle", "title", "new_title")
_ACTION_PHOTO = ("ChatEditPhoto", "ChatDeletePhoto", "photo",
                 "new_photo")
_ACTION_PIN = ("PinMessage", "pin", "new_pin")


class _ChatAction:
    """Service-message action (Telethon ChatAction event fields):
    user_joined/user_left/new_title/new_photo/new_pin/added_by/
    kicked_by/users, truthy, str() is the action type name. Accepts
    a bare type string (grammers MessageAction debug name) or a dict
    from Rust with explicit fields."""

    def __init__(self, value):
        data = value if isinstance(value, dict) else {}
        self.type = str(data.get("type") or data.get("kind")
                        or (value if isinstance(value, str) else "")
                        or "unknown")
        self.users = data.get("users") or (
            [data["user_id"]] if data.get("user_id") else [])
        self.user_id = data.get("user_id") or (
            self.users[0] if self.users else None)
        self.added_by = data.get("added_by")
        self.kicked_by = data.get("kicked_by")
        self.new_title = data.get("new_title") or data.get("title")
        self.new_photo = data.get("new_photo") or data.get("photo")
        self.new_pin = data.get("new_pin") or data.get("pin")
        self.user_joined = bool(data.get("user_joined")) \
            or self.type in _ACTION_JOINED
        self.user_left = bool(data.get("user_left")) \
            or self.type in _ACTION_LEFT
        if self.type in _ACTION_TITLE and self.new_title is None:
            self.new_title = data.get("value") or ""
        if self.type in _ACTION_PHOTO and self.new_photo is None:
            self.new_photo = True
        if self.type in _ACTION_PIN and self.new_pin is None:
            self.new_pin = data.get("message_id") or True
        for key, item in data.items():
            if not hasattr(self, key):
                setattr(self, key, item)

    def __bool__(self):
        return True

    def __str__(self):
        return self.type

    def __repr__(self):
        return "ChatAction(%r)" % self.type


def _action_from_value(value):
    if value is None or value is False or value == "":
        return None
    if isinstance(value, _ChatAction):
        return value
    return _ChatAction(value)


def _namespace_from_dict(data):
    if isinstance(data, dict):
        return types.SimpleNamespace(
            **{k: _namespace_from_dict(v) for k, v in data.items()
               if k.isidentifier()})
    if isinstance(data, list):
        return [_namespace_from_dict(v) for v in data]
    return data


def _tl_value_from_dict(data):
    """Rust TL dict -> canonical TL object when it names a
    constructor (__type__/__stub__), Peer* for peer dicts, Event
    for message dicts, namespace otherwise."""
    if isinstance(data, list):
        return [_tl_value_from_dict(v) for v in data]
    if not isinstance(data, dict):
        return data
    type_name = data.get("__type__") or data.get("__stub__") \
        or data.get("type_name")
    peer_cls = {"PeerUser": PeerUser, "PeerChat": PeerChat,
                "PeerChannel": PeerChannel}.get(data.get("type"))
    if peer_cls is not None and "id" in data and not type_name:
        return peer_cls(data.get("id") or 0)
    if data.get("kind") in ("photo", "document", "sticker", "video",
                            "audio", "voice", "gif", "webpage",
                            "paid_media") and not (
            data.get("__type__") or data.get("__stub__")):
        return _message_media_from_value(data) \
            if data.get("kind") in ("webpage", "paid_media") \
            else _media_from_value(data)
    fields = {}
    for key, item in data.items():
        if key in ("__type__", "__stub__", "type_name", "__raw__"):
            continue
        if key == "fields" and isinstance(item, dict):
            for fkey, fvalue in item.items():
                fields[fkey] = _tl_value_from_dict(fvalue)
        elif key == "message" and isinstance(item, dict) \
                and ("text" in item or "chat_id" in item):
            fields[key] = _event_from_dict(item)
        elif key in ("document", "sticker", "music") \
                and isinstance(item, dict):
            fields[key] = Document(item, item.get("kind")
                                   or "document")
        elif key in ("photo", "video") and isinstance(item, dict):
            fields[key] = _media_from_value(item)
        elif key == "media" and isinstance(item, dict):
            fields[key] = _message_media_from_value(item)
        elif key == "webpage" and isinstance(item, dict):
            fields[key] = WebPage(item)
        elif key.isidentifier():
            fields[key] = _tl_value_from_dict(item)
    factory = globals().get("_tl_type_class")
    if type_name and factory is not None:
        cls = factory(str(type_name))
        if cls is Event:
            return _event_from_dict(data)
        obj = cls(**fields)
        obj.__tl_type__ = str(type_name)
        return obj
    return types.SimpleNamespace(**fields)


def _raw_update_from_value(value):
    """Raw TL update dict -> TL object of the named constructor
    (isinstance(update, types.UpdateNewMessage) holds), with
    __tl_type__ kept for shim consumers."""
    if not isinstance(value, dict):
        return value
    return _tl_value_from_dict(value)


class Event(_TLObject):
    """Message/event object handed to handlers (= types.Message and
    events.*.Event). edit of a real own message executes
    immediately via client-action RPC (intermediate edits are
    visible mid-handler, like Telethon); reply and edits that
    cannot go live accumulate into the handler result (rendered
    by Rust with buttons); delete/pin/forward/download execute
    immediately via client-action RPC. Also accepts the
    Telethon TL form Message(id, peer_id, date, message, ...) /
    Message(id=..., peer_id=..., message=..., out=...)."""

    _fields = (
        "id", "peer_id", "date", "message", "from_id",
        "from_boosts_applied", "from_rank", "saved_peer_id",
        "fwd_from", "via_bot_id", "via_business_bot_id",
        "guestchat_via_from", "reply_to", "media", "reply_markup",
        "entities", "views", "forwards", "replies", "edit_date",
        "post_author", "grouped_id", "reactions",
        "restriction_reason", "ttl_period", "quick_reply_shortcut_id",
        "effect", "factcheck", "report_delivery_until_date",
        "paid_message_stars", "suggested_post",
        "schedule_repeat_period", "summary_from_language",
        "rich_message", "out", "mentioned", "media_unread", "silent",
        "post", "from_scheduled", "legacy", "edit_hide", "pinned",
        "noforwards", "invert_media", "offline",
        "video_processing_pending", "paid_suggested_post_stars",
        "paid_suggested_post_ton")
    _tl_name = "Message"
    __eq__ = object.__eq__
    __hash__ = object.__hash__

    def __init__(self, text="", args="", chat_id=0, sender_id=0,
                 outgoing=True, collector=None, name="", message_id=0,
                 extra=None, **tl_kwargs):
        extra = dict(extra or {})
        if isinstance(text, int) and not isinstance(text, bool):
            # TL positional: Message(id, peer_id, date, message)
            tl_kwargs.setdefault("id", text)
            if args not in ("", None):
                tl_kwargs.setdefault("peer_id", args)
            if chat_id:
                tl_kwargs.setdefault("date", chat_id)
            if isinstance(sender_id, str) and sender_id:
                tl_kwargs.setdefault("message", sender_id)
            text, args, chat_id, sender_id = "", "", 0, 0
        if tl_kwargs:
            extra.update({k: v for k, v in tl_kwargs.items()
                          if k not in extra})
            if not text and isinstance(extra.get("message"), str):
                text = extra["message"]
            if not chat_id and extra.get("peer_id") is not None:
                chat_id = _chat_id_from_ref(extra["peer_id"]) or 0
            if not sender_id and extra.get("from_id") is not None:
                sender_id = _chat_id_from_ref(extra["from_id"]) or 0
            if "out" in extra:
                outgoing = bool(extra["out"])
            if not message_id and extra.get("id"):
                message_id = extra["id"]
        self.text = text or ""
        self.raw_text = extra.get("raw_text") or self.text
        self.args = args or ""
        self.chat_id = chat_id or extra.get("chat_id") or 0
        self.sender_id = sender_id or extra.get("sender_id") or 0
        self.from_id = PeerUser(self.sender_id) if self.sender_id else None
        self.out = bool(outgoing)
        self.outgoing = bool(outgoing)
        self.id = int(message_id or extra.get("message_id")
                      or extra.get("id") or 0)
        self.date = _tl_datetime(extra.get("date"))
        self.media = _message_media_from_value(extra.get("media"))
        self.noforwards = bool(extra.get("noforwards"))
        for slot in ("photo", "video", "document", "audio", "voice",
                     "sticker", "gif"):
            value = _media_from_value(extra.get(slot))
            if value is None and self.media is not None \
                    and self.media.kind == slot:
                value = self.media
            if value is None and self.media is not None:
                if slot == "document" and self.media.kind in (
                        "document", "sticker", "video", "audio", "voice",
                        "gif"):
                    value = self.media
                elif slot == "gif" and self.media.animated \
                        and self.media.kind in ("document", "gif"):
                    value = self.media
                elif slot == "voice" and self.media.voice:
                    value = self.media
            setattr(self, slot, value)
        if self.document is not None and not isinstance(
                self.document, Document):
            self.document = Document(self.document._data,
                                     self.document.kind)
        if self.photo is not None and not isinstance(self.photo, Photo):
            self.photo = Photo(self.photo._data, "photo")
        if self.media is None:
            for slot in ("photo", "video", "document", "audio", "voice",
                         "sticker", "gif"):
                if getattr(self, slot) is not None:
                    self.media = getattr(self, slot)
                    break
        self.file = File(self.media) if isinstance(
            self.media, (MessageMediaPhoto, MessageMediaDocument)) \
            else None
        self.action = _action_from_value(extra.get("action"))
        self.grouped_id = extra.get("grouped_id")
        fwd = extra.get("fwd_from")
        if isinstance(fwd, _TLObject):
            self.fwd_from = fwd
        elif isinstance(fwd, dict):
            self.fwd_from = _tl_instance("MessageFwdHeader", {
                "date": _tl_datetime(fwd.get("date")),
                "channel_post": fwd.get("channel_post"),
                "from_id": (PeerChannel(fwd["from_id"])
                            if fwd.get("from_kind") == "channel"
                            else PeerUser(fwd["from_id"]))
                if fwd.get("from_id") else None,
                "from_name": fwd.get("from_name")})
        else:
            self.fwd_from = None
        self.forward = self.fwd_from
        reply_obj = extra.get("reply_to") \
            if isinstance(extra.get("reply_to"), _TLObject) else None
        reply = extra.get("reply_to") if isinstance(
            extra.get("reply_to"), dict) else {}
        self.reply_to_msg_id = extra.get("reply_to_msg_id") \
            or reply.get("msg_id") or reply.get("reply_to_msg_id") \
            or getattr(reply_obj, "reply_to_msg_id", None)
        self.reply_to_top_id = extra.get("reply_to_top_id") \
            or reply.get("top_id") or reply.get("reply_to_top_id") \
            or getattr(reply_obj, "reply_to_top_id", None)
        self.reply_to = reply_obj or (
            _tl_instance("MessageReplyHeader", {
                "reply_to_msg_id": self.reply_to_msg_id,
                "reply_to_top_id": self.reply_to_top_id,
                "quote_text": reply.get("quote")
                or reply.get("quote_text"),
                "quote_offset": reply.get("quote_offset")})
            if self.reply_to_msg_id or self.reply_to_top_id else None)
        self.is_reply = bool(self.reply_to_msg_id)
        self.entities = [e for e in (
            _entity_from_dict(item)
            for item in (extra.get("entities") or [])) if e is not None]
        self.rich_message = _rich_from_value(extra.get("rich_message"))
        self.mentioned = bool(extra.get("mentioned"))
        self.via_bot_id = extra.get("via_bot_id")
        self.views = extra.get("views")
        self.forwards = extra.get("forwards")
        self.replies = extra.get("replies")
        self.reactions = extra.get("reactions")
        self.edit_date = _tl_datetime(extra.get("edit_date"))
        self.html_text = extra.get("html_text") \
            or extra.get("rich_html") \
            or _to_html(extra.get("text") or "")
        self.markdown_text = extra.get("markdown_text")
        self.pinned = bool(extra.get("pinned"))
        self.silent = bool(extra.get("silent"))
        self.post = bool(extra.get("post"))
        self.event_type = extra.get("event_type")
        self.deleted_ids = [int(i) for i in
                            (extra.get("deleted_ids") or [])
                            if isinstance(i, (int, float))]
        self.channel_id = extra.get("channel_id")
        self.user_id = extra.get("user_id") or self.sender_id or None
        self.query = extra.get("query")
        self.data = extra.get("data")
        self.inbox = extra.get("inbox")
        self.outbox = extra.get("outbox")
        self.max_id = extra.get("max_id")
        self.typing = bool(extra.get("typing"))
        self.status = _namespace_from_dict(extra.get("status"))
        raw_value = extra.get("raw") or extra.get("update") \
            or extra.get("original_update")
        self.raw = _raw_update_from_value(raw_value) \
            if raw_value is not None else None
        self.update = self.raw
        self.original_update = self.raw
        self.raw_type = extra.get("raw_type") or (
            getattr(self.raw, "__tl_type__", None)
            if self.raw is not None else None)
        album = extra.get("messages")
        self.messages = [_event_from_dict(m, collector)
                         for m in album if isinstance(m, dict)] \
            if isinstance(album, list) else []
        self.pattern_match = _PatternMatch(self.args, self.text)
        # EventProxy slice (P0-2): handlers never see the raw client.
        _proxy = globals().get("_ModuleClientProxy")
        self.client = _proxy("event") if _proxy is not None else _CLIENT
        self._client = self.client
        self._collector = collector if collector is not None else Collector()
        self._output_index = None
        self._name = name
        bare, kind = _bare_from_marked(self.chat_id)
        self.is_private = bool(extra["is_private"]) \
            if "is_private" in extra else kind == "user"
        self.is_channel = bool(extra.get("is_channel")) \
            or kind == "channel" or bool(self.channel_id)
        self.is_group = kind == "chat" or (
            kind == "channel" and bool(extra.get("is_group")))
        if self.is_group:
            self.is_channel = bool(extra.get("is_channel")) \
                and not extra.get("is_group")
        self.peer_id = {"user": PeerUser, "chat": PeerChat,
                        "channel": PeerChannel}[kind](bare)
        self.sender = Entity.from_dict(extra["sender"]) \
            if isinstance(extra.get("sender"), dict) \
            else User(self.sender_id, kind="user")
        self.chat = Entity.from_dict(extra["chat"]) \
            if isinstance(extra.get("chat"), dict) \
            else {"user": User, "chat": Chat,
                  "channel": Channel}[kind](chat_id=self.chat_id,
                                             kind=kind)
        action = self.action
        self.user_joined = bool(action and action.user_joined)
        self.user_left = bool(action and action.user_left)
        self.new_title = action.new_title if action else None
        self.new_photo = action.new_photo if action else None
        self.new_pin = action.new_pin if action else None
        self.added_by = action.added_by if action else None
        self.kicked_by = action.kicked_by if action else None
        self.users = action.users if action else []
        # Generic passthrough for event-specific fields Rust sends
        # (joinrequest/read/userupdate/...), never clobbering the
        # typed attributes above or protocol keys.
        for key, value in extra.items():
            if key in ("type", "name", "args", "text", "chat_id",
                       "sender_id", "message_id", "outgoing",
                       "event_type") or not key.isidentifier() \
                    or key.startswith("_") or hasattr(self, key):
                continue
            setattr(self, key, _namespace_from_dict(value))
        self.message = _InnerMessage(self)

    def no_owner(self):
        if _STATE.owner_id:
            return self.sender_id != _STATE.owner_id
        return not self.outgoing

    def get_entities_text(self, types_filter=None):
        """[(entity, substring)] with UTF-16 entity offsets."""
        wanted = None
        if types_filter is not None:
            if not isinstance(types_filter, (list, tuple, set)):
                types_filter = [types_filter]
            wanted = set()
            for item in types_filter:
                name = item if isinstance(item, str) \
                    else getattr(item, "__name__", str(item))
                wanted.add(_entity_type_name(name))
        encoded = self.text.encode("utf-16-le")
        result = []
        for entity in self.entities:
            if wanted is not None and entity.type not in wanted:
                continue
            start = entity.offset * 2
            end = start + entity.length * 2
            result.append((entity, encoded[start:end].decode(
                "utf-16-le", "replace")))
        return result

    def _output_kwargs(self, kwargs):
        kwargs = dict(kwargs)
        for collision in ("kind", "chat_id", "text", "alert"):
            kwargs.pop(collision, None)
        buttons = kwargs.pop("buttons", None)
        if buttons is None:
            buttons = kwargs.pop("reply_markup", None)
        else:
            kwargs.pop("reply_markup", None)
        if kwargs.pop("as_html", None):
            kwargs.setdefault("parse_mode", "html")
        defaults = _button_defaults_from(kwargs)
        if defaults is not None:
            for key in defaults:
                kwargs.pop(key, None)
        # ttl/form_id ride in the button defaults too (PR#68 unit
        # inheritance), but stay in kwargs: a plain message edit's
        # ttl still reaches the kernel as an output extra, and
        # InlineMessage.edit pops its inherited copies itself.
        for key in ("ttl", "form_id"):
            if key in kwargs:
                if defaults is None:
                    defaults = {}
                defaults[key] = kwargs[key]
        if defaults is not None:
            kwargs["_button_defaults"] = defaults
        rich_buttons = kwargs.pop("rich_buttons", None)
        if rich_buttons is not None and buttons is None:
            buttons = rich_buttons
        file = kwargs.pop("file", None)
        if isinstance(file, (list, tuple)):
            kwargs["files"] = [_media_payload(item, kwargs)
                               for item in file]
            kwargs["album"] = True
            if kwargs["files"]:
                kwargs["file"] = kwargs["files"][0]
        elif file is not None:
            kwargs["file"] = _media_payload(file, kwargs)
        return buttons, kwargs

    def _can_edit_live(self, spec):
        """True when edit() can execute on Telegram right now, the
        way Telethon/Hikka message.edit does. Collector outputs are
        only rendered after the handler returns and repeated edits
        collapse into one, so an intermediate edit (Speedtest
        strings["running"] before the long measurement) was never
        visible. Live edit is only for a real own message on the
        owner channel: guest/bot/incoming/synthetic messages keep
        the collector path their renderers expect, and a pending
        reply output (_output_index) is rewritten in place."""
        return bool(
            self.id and self.chat_id and self.outgoing
            and self._output_index is None
            and getattr(self, "channel", None) in (None, "command")
            and not spec.get("form") and not spec.get("rich")
            and not spec.get("keep_text")
            and not spec.get("inline_message_id"))

    async def _edit_live(self, text, buttons, spec):
        # Same action shape as Client.edit_message; Rust renders
        # buttons/media/premium exactly like the output path.
        action = {
            "kind": "edit_message", "chat_id": self.chat_id,
            "message_id": self.id, **_msg_spec(text, spec),
            "buttons": _normalize_buttons_with(
                buttons, spec.get("_button_defaults")),
            "buttons_set": buttons is not None,
        }
        if spec.get("file") is not None:
            action["file"] = spec["file"]
            action.update(spec["file"])
        for key, value in spec.items():
            if key not in action and not key.startswith("_") \
                    and key not in ("buttons", "reply_markup",
                                    "parse_mode", "entities",
                                    "formatting_entities"):
                action[key] = _jsonable(value)
        await _rpc(action)

    async def edit(self, text=None, *args, **kwargs):
        if args and text is None:
            text = args[0]
        buttons, spec = self._output_kwargs(kwargs)
        if text is None:
            # buttons/file-only edit: Telethon keeps text/caption
            text = kwargs.get("caption")
            if text is None:
                spec["keep_text"] = True
                text = self.text or ""
        spec.setdefault("message_id", self.id or None)
        if self._can_edit_live(spec):
            try:
                await self._edit_live(text, buttons, spec)
            except RPCError as e:
                if "RCUB_NO_CLIENT" not in str(e):
                    raise
                # No Telegram client wired (host tests/offline):
                # fall through to the collector output below.
            else:
                if not self._collector.closed:
                    # Already on Telegram; the marker only keeps
                    # the handler result/pipeline shape (final
                    # text, buttons) the collapsed edit output
                    # used to provide. Renderers skip it.
                    self._collector.add(
                        "live_edit", text, self.chat_id, buttons,
                        **spec)
                if not spec.get("keep_text"):
                    self.text = _text_of(text)
                    self.raw_text = _strip_html(self.text)
                return self
        if self._output_index is not None:
            self._collector.replace(
                self._output_index, text, buttons, **spec)
        else:
            self._output_index = self._collector.add(
                "edit", text, self.chat_id, buttons, **spec)
        if not spec.get("keep_text"):
            self.text = _text_of(text)
            self.raw_text = _strip_html(self.text)
        return self

    async def edit_rich(self, html=None, text=None, **kwargs):
        html = _screen_payload(html, kwargs)
        if isinstance(text, Screen):
            text = _screen_payload(text, kwargs)
            html = html or text
        buttons, spec = self._output_kwargs(kwargs)
        rich = _rich_payload(html=html, text=text, kwargs=kwargs)
        spec["rich"] = rich
        spec.setdefault("message_id", self.id or None)
        self._collector.add(
            "edit_rich", rich.get("rich_html") or rich.get("rich_markdown")
            or text or "", self.chat_id, buttons, **spec)
        return self

    async def reply(self, text="", *args, **kwargs):
        if args and not text:
            text = args[0]
        buttons, spec = self._output_kwargs(kwargs)
        if "reply_to" not in spec:
            spec["_reply_default"] = self.id or None
        if spec.get("file") is not None:
            spec["file"] = dict(spec["file"])
            spec["file"].setdefault("reply_to", _reply_to_spec(
                spec.get("reply_to") or self.id, spec))
        index = self._collector.add(
            "reply", text, self.chat_id, buttons, **spec)
        sent = Event(
            text=_text_of(text), chat_id=self.chat_id,
            sender_id=_STATE.owner_id or self.sender_id, outgoing=True,
            collector=self._collector)
        sent._output_index = index
        sent.reply_to_msg_id = self.id or None
        sent.is_reply = bool(self.id)
        return sent

    respond = reply

    async def answer(self, text="", *args, **kwargs):
        if self.outgoing:
            return await self.edit(text, *args, **kwargs)
        return await self.reply(text, *args, **kwargs)

    async def delete(self, *args, **kwargs):
        if getattr(self, "_output_index", None) is not None and not self.id:
            outputs = self._collector.outputs
            if 0 <= self._output_index < len(outputs):
                outputs[self._output_index]["kind"] = "delete_form"
                outputs[self._output_index]["text"] = ""
            return True
        if not self.id:
            return True
        return bool(await _rpc({
            "kind": "delete_messages", "chat_id": self.chat_id,
            "message_ids": [self.id],
            "revoke": kwargs.get("revoke", True) is not False}))

    async def pin(self, *args, **kwargs):
        return bool(await _rpc({
            "kind": "pin_message", "chat_id": self.chat_id,
            "message_id": self.id,
            "notify": bool(kwargs.get("notify")),
            "pm_oneside": bool(kwargs.get("pm_oneside"))}))

    async def unpin(self, *args, **kwargs):
        return bool(await _rpc({
            "kind": "unpin_message", "chat_id": self.chat_id,
            "message_id": self.id}))

    async def react(self, reaction=None, **kwargs):
        return await _CLIENT.send_reaction(
            self.chat_id, self.id, reaction, **kwargs)

    async def unreact(self, **kwargs):
        return await _CLIENT.send_reaction(self.chat_id, self.id, None)

    async def mark_read(self, **kwargs):
        return await _CLIENT.mark_read(
            self.chat_id, max_id=kwargs.get("max_id") or self.id)

    async def forward_to(self, entity, *args, **kwargs):
        result = await _rpc({
            "kind": "forward_messages",
            "from_chat_id": self.chat_id,
            "message_ids": [self.id],
            "drop_author": bool(kwargs.get("drop_author")),
            "drop_media_captions": bool(
                kwargs.get("drop_media_captions")),
            "silent": bool(kwargs.get("silent")),
            "background": bool(kwargs.get("background")),
            "schedule": _schedule_value(kwargs.get("schedule")),
            "noforwards": bool(kwargs.get("noforwards")),
            **_peer_ref_fields(entity)})
        messages = _messages_from_result(result, self._collector)
        return messages[0] if messages else self

    async def click(self, *args, **kwargs):
        self._collector.action(
            "click", chat_id=self.chat_id, message_id=self.id,
            index=args[0] if args else kwargs.get("index"),
            text=kwargs.get("text"), data=_jsonable(kwargs.get("data")))
        return None

    async def download_media(self, file=None, *args, **kwargs):
        return await _CLIENT.download_media(self, file, **kwargs)

    async def get_input_chat(self):
        chat = await self.get_chat()
        return chat.input_entity

    async def get_input_sender(self):
        sender = await self.get_sender()
        return sender.input_entity

    async def get_chat(self):
        try:
            return Entity.from_dict(await _rpc({
                "kind": "get_entity", "chat_id": self.chat_id}))
        except Exception:
            return self.chat

    async def get_sender(self):
        if not self.sender_id:
            return self.sender
        try:
            return Entity.from_dict(await _rpc({
                "kind": "get_entity", "chat_id": self.sender_id}))
        except Exception:
            return self.sender

    get_user = get_sender

    async def get_reply_message(self):
        if not self.reply_to_msg_id:
            return None
        result = await _rpc({
            "kind": "get_messages", "chat_id": self.chat_id,
            "message_ids": [self.reply_to_msg_id]})
        messages = _messages_from_result(result, self._collector)
        return messages[0] if messages else None

    async def get_buttons(self):
        return []

    def _tl_values(self):
        values = {}
        for field in type(self)._fields:
            if field == "message":
                values[field] = self.text
            elif field in vars(self):
                values[field] = vars(self)[field]
        return values

    def __getattr__(self, name):
        # Raw handlers get the Event wrapper; delegate update
        # fields (pts, pts_count, ...) to the TL update object.
        raw = vars(self).get("raw")
        if raw is not None and name in vars(raw):
            return vars(raw)[name]
        raise AttributeError(name)

    def __str__(self):
        return self.text or ""

    def __repr__(self):
        return "Event(text=%r, chat_id=%r, sender_id=%r)" % (
            self.text[:40], self.chat_id, self.sender_id)


Message = Event


def _event_from_dict(data, collector=None):
    if not isinstance(data, dict):
        return None
    event = Event(
        text=data.get("text") or "", chat_id=data.get("chat_id") or 0,
        sender_id=data.get("sender_id") or 0,
        outgoing=bool(data.get("outgoing")), collector=collector,
        message_id=data.get("id") or 0, extra=data)
    return event


def _messages_from_result(result, collector=None):
    if isinstance(result, dict):
        result = result.get("messages") or []
    return [e for e in (_event_from_dict(m, collector)
                        for m in (result or [])) if e is not None]


def _form_snapshot(units, unit_id, message_id=None):
    """Form metadata exposed identically on InlineMessage, BotMessage
    and InlineCall (MCUB-fork testing c3dbb75): a copy of the unit
    dict (text/buttons/chat/message_id/form/...) plus uid/id/message/
    top_msg_id defaults. Explicit uid in the unit wins; unknown or
    expired unit -> {} (never a half-filled dict). Mutating the
    snapshot does not touch the stored unit."""
    if not unit_id or not isinstance(units, dict) \
            or unit_id not in units:
        return {}
    unit = units.get(unit_id)
    if not isinstance(unit, dict):
        return {}
    # Private unit bookkeeping (raw pre-resolution security state
    # for PR#68 edit inheritance) is not part of the snapshot.
    form = {key: value for key, value in unit.items()
            if not str(key).startswith("_")}
    form.setdefault("uid", unit_id)
    form.setdefault("id", unit_id)
    if message_id is None:
        message_id = form.get("message_id")
    form.setdefault("message", message_id)
    if form.get("top_msg_id") is None:
        form["top_msg_id"] = message_id
    return form


class InlineMessage(Event):
    """Inline form / callback call. answer() is the callback toast,
    edit() edits the form in place, delete() removes it."""

    def __init__(self, *args, data=None, inline_message_id=None,
                 unit_id=None, **kwargs):
        super().__init__(*args, **kwargs)
        self.data = data
        self.query = self.args
        self.inline_message_id = inline_message_id
        self.unit_id = unit_id
        self.form_id = unit_id
        self.builder = _ArticleBuilder(self._collector)
        self.from_user = self.sender
        self._answered = False
        # Ataraxia InlineMessage surface: .form dict, ._units,
        # .inline_manager, .original_call on callback calls.
        # .form is the full unit snapshot (uid/id/message/top_msg_id
        # + text/chat/buttons/form) on messages AND callback calls
        # alike; InlineCall/BotInlineCall inherit this __init__.
        self._units = _INLINE._units if "_INLINE" in globals() else {}
        self.form = _form_snapshot(
            self._units, unit_id, self.id or None)
        self.inline_manager = globals().get("_INLINE")
        self._message = None

    async def click(self, *args, **kwargs):
        self._collector.action(
            "click", chat_id=self.chat_id, message_id=self.id,
            inline_message_id=self.inline_message_id,
            index=args[0] if args else kwargs.get("index"),
            text=kwargs.get("text"), data=_jsonable(kwargs.get("data")),
            buttons=_normalize_buttons(getattr(self, "buttons", None) or []))
        return None

    @classmethod
    def from_event(cls, event, kernel=None):
        return event if isinstance(event, cls) else cls(
            text=getattr(event, "text", ""), chat_id=getattr(
                event, "chat_id", 0),
            sender_id=getattr(event, "sender_id", 0),
            collector=getattr(event, "_collector", None),
            message_id=getattr(event, "id", 0),
            data=getattr(event, "data", None),
            inline_message_id=getattr(event, "inline_message_id", None))

    async def answer(self, text="", *args, **kwargs):
        if isinstance(text, (list, tuple)):
            for article in text:
                if isinstance(article, dict):
                    self._collector.add(
                        "inline", article.get("text")
                        or article.get("title") or "", self.chat_id,
                        article.get("buttons"),
                        form={"article": _jsonable(article)})
            return True
        message = kwargs.get("message")
        if message is not None and not text:
            text = message
        buttons = kwargs.get("buttons")
        if buttons is None:
            buttons = kwargs.get("reply_markup")
        if buttons is not None or (
                self.inline_message_id is None and not self.id
                and not self.unit_id):
            defaults = _button_defaults_from(kwargs)
            spec = {"_button_defaults": defaults} if defaults else {}
            self._collector.add("inline", text, self.chat_id,
                                buttons, **spec)
            return True
        self._collector.add(
            "callback_answer", text, self.chat_id,
            alert=bool(kwargs.get("alert") or kwargs.get("show_alert")),
            url=kwargs.get("url"), cache_time=kwargs.get("cache_time"),
            inline_message_id=self.inline_message_id)
        self._answered = True
        return True

    answer_callback = answer

    def _inherit_unit_form(self, kwargs):
        """PR#68: an edit inherits the unit's security/TTL.

        Mixes the unit form's force_me/always_allow/allow_user/
        manual_security/disable_security + ttl/form_id into the
        edit kwargs (button defaults); explicit edit values,
        including False/[], win per key and update the stored unit
        form dict, so a second edit inherits the new state instead
        of resurrecting the old one. Returns the explicit marker
        for Collector (None when the edit named no security/ttl:
        the kernel then inherits its session settings)."""
        unit_id = getattr(self, "unit_id", None)
        units = getattr(self, "_units", None)
        unit = units.get(unit_id) if isinstance(units, dict) else None
        if not isinstance(unit, dict):
            unit = None
        form = unit.get("form") if unit is not None else None
        has_unit = isinstance(form, dict)
        effective, explicit_security = _effective_form_security(
            form if has_unit else {}, kwargs,
            unit.get("_security") if unit is not None else None)
        explicit_ttl = kwargs.get("ttl") is not None
        if has_unit or explicit_security:
            for key in _FORM_SECURITY_KEYS:
                kwargs[key] = effective[key]
        if not explicit_ttl:
            if has_unit and form.get("ttl") is not None:
                kwargs["ttl"] = form["ttl"]
            elif kwargs.get("ttl") is None:
                kwargs.pop("ttl", None)
        form_id = (form.get("form_id") if has_unit else None) \
            or unit_id
        if form_id:
            kwargs["form_id"] = form_id
        if has_unit and (explicit_security or explicit_ttl):
            resolved = _resolve_allow_user(
                effective.get("allow_user"),
                effective.get("always_allow"),
                effective.get("disable_security"),
                effective.get("manual_security"),
                effective.get("force_me"))
            form.update({
                "force_me": bool(effective.get("force_me")),
                "always_allow": _jsonable(
                    effective.get("always_allow")),
                "allow_user": _form_allow_value(resolved),
                "manual_security": bool(
                    effective.get("manual_security")),
                "disable_security": bool(
                    effective.get("disable_security")),
            })
            if explicit_ttl:
                form["ttl"] = kwargs["ttl"]
            if form_id:
                form["form_id"] = form_id
            unit["_security"] = dict(effective)
            self.form = _form_snapshot(units, unit_id,
                                       self.id or None)
        if explicit_security or explicit_ttl:
            return {"security": explicit_security,
                    "ttl": explicit_ttl, "unit": has_unit}
        return None

    def _finish_form_edit_spec(self, spec, marker):
        # Inherited ttl/form_id live in the button defaults only;
        # as output extras they would read as explicit overrides.
        spec.pop("ttl", None)
        spec.pop("form_id", None)
        if marker:
            defaults = spec.get("_button_defaults") or {}
            defaults["_form_edit_explicit"] = marker
            spec["_button_defaults"] = defaults

    async def edit(self, text=None, *args, **kwargs):
        marker = self._inherit_unit_form(kwargs)
        buttons, spec = self._output_kwargs(kwargs)
        self._finish_form_edit_spec(spec, marker)
        spec.setdefault("message_id", self.id or None)
        spec["inline_message_id"] = self.inline_message_id
        if text is None:
            spec["keep_text"] = True
            text = self.text
        self._collector.add("edit", text, self.chat_id, buttons, **spec)
        return self

    async def edit_rich(self, html=None, text=None, **kwargs):
        if getattr(self, "_live_form", False) \
                and self.inline_message_id:
            marker = self._inherit_unit_form(kwargs)
            html = _screen_payload(html, kwargs)
            if isinstance(text, Screen):
                text = _screen_payload(text, kwargs)
                html = html or text
            buttons, spec = self._output_kwargs(kwargs)
            self._finish_form_edit_spec(spec, marker)
            rich = _rich_payload(html=html, text=text, kwargs=kwargs)
            try:
                await _rpc({
                    "kind": "live_edit_rich",
                    "inline_message_id": self.inline_message_id,
                    "chat_id": self.chat_id,
                    "text": rich.get("rich_html")
                        or rich.get("rich_markdown") or text or "",
                    "rich": rich,
                    "buttons": _normalize_buttons_with(
                        buttons, spec.get("_button_defaults")),
                    "buttons_set": buttons is not None,
                })
                self.text = rich.get("rich_html") or self.text
                return self
            except Exception:
                # Live edit failed: fall through to collector so
                # the final render still lands after the handler.
                self._live_form = False
        marker = self._inherit_unit_form(kwargs)
        html = _screen_payload(html, kwargs)
        if isinstance(text, Screen):
            text = _screen_payload(text, kwargs)
            html = html or text
        buttons, spec = self._output_kwargs(kwargs)
        self._finish_form_edit_spec(spec, marker)
        rich = _rich_payload(html=html, text=text, kwargs=kwargs)
        spec["rich"] = rich
        spec.setdefault("message_id", self.id or None)
        spec["inline_message_id"] = self.inline_message_id
        self._collector.add(
            "edit_rich", rich.get("rich_html")
            or rich.get("rich_markdown") or text or "",
            self.chat_id, buttons, **spec)
        return self

    async def reply(self, text="", *args, **kwargs):
        buttons, spec = self._output_kwargs(kwargs)
        self._collector.add(
            "reply", text, self.chat_id, buttons, new_output=True, **spec)
        return self

    async def delete(self, *args, **kwargs):
        self._collector.add(
            "delete_form", "", self.chat_id,
            message_id=self.id or None,
            inline_message_id=self.inline_message_id)
        await _run_on_unload(
            getattr(self, "unit_id", None)
            or getattr(self, "form_id", None), self,
            getattr(self, "_on_unload", None))
        return True

    async def unload(self, *args, **kwargs):
        return await self.delete(*args, **kwargs)


# Hikka/Ataraxia inline types: distinct classes, not one alias.
# InlineCall/BotInlineCall are callback calls (answer = toast),
# BotInlineMessage/BotMessage are bot-sent messages (answer =
# send), InlineQuery answers inline queries.
import enum as _enum_mod
class BotUpdateType(str, _enum_mod.Enum):
    Message = "message"
    EditedMessage = "edited_message"
    ChannelPost = "channel_post"
    EditedChannelPost = "edited_channel_post"
    InlineQuery = "inline_query"
    CallbackQuery = "callback_query"
    ChosenInlineResult = "chosen_inline_result"
    ShippingQuery = "shipping_query"
    PreCheckoutQuery = "pre_checkout_query"
    Poll = "poll"
    PollAnswer = "poll_answer"
    MyChatMember = "my_chat_member"
    ChatMember = "chat_member"
    ChatJoinRequest = "chat_join_request"
    MessageReaction = "message_reaction"
    MessageReactionCount = "message_reaction_count"
    ChatBoost = "chat_boost"
    RemovedChatBoost = "removed_chat_boost"
BOT_UPDATE_TYPES = BotUpdateType


class InlineUnit:
    """Base of upstream inline mixins (Form/Gallery/List/Utils)."""


class InlineCall(InlineMessage):
    """Callback query call: answer(text, show_alert=) is the toast,
    edit() edits the form, .data is the callback data."""


class BotInlineMessage(InlineMessage):
    """Message sent by the inline bot in a chat (not via inline
    query): answer() sends a new message, edit() edits it."""

    async def answer(self, text="", *args, **kwargs):
        buttons = kwargs.get("buttons")
        if buttons is None:
            buttons = kwargs.get("reply_markup")
        self._collector.add("reply", text, self.chat_id, buttons,
                            new_output=True)
        return True

    async def answer_photo(self, photo, caption=None, **kwargs):
        buttons = kwargs.get("buttons") or kwargs.get("reply_markup")
        self._collector.add(
            "reply", caption or "", self.chat_id, buttons,
            new_output=True,
            file=_media_payload(photo, kwargs, "photo"),
            media=_media_payload(photo, kwargs, "photo"),
            media_kind="photo")
        return True


class BotMessage(BotInlineMessage):
    """Plain bot message proxy (ataraxia BotMessage)."""


class BotInlineCall(BotInlineMessage):
    """Callback call on a bot-sent message: answer() is the toast."""

    async def answer(self, text="", *args, **kwargs):
        return await InlineMessage.answer(self, text, *args, **kwargs)


class InlineResults(list):
    """Inline query results container (builder.answer payload)."""


class InlineQuery(InlineMessage):
    """Inline query event: .query/.args text, .builder.article(),
    await .answer(results) / .e400()... error articles."""

    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        self.query = self.args or self.text or ""

    async def answer(self, results=None, cache_time=0, **kwargs):
        if results is None:
            results = kwargs.get("results") or []
        if isinstance(results, dict):
            results = [results]
        for article in results or []:
            if isinstance(article, dict):
                self._collector.add(
                    "inline", article.get("text")
                    or article.get("title") or "", self.chat_id,
                    article.get("buttons"),
                    form={"article": _jsonable(article),
                          "cache_time": cache_time})
        return True

    async def rich_article(self, title, html=None, **kwargs):
        article = self.builder.rich_article(
            title, html=html, text=kwargs.pop("markdown", None),
            description=kwargs.get("description"),
            buttons=kwargs.get("buttons"))
        return await self.answer([article])

    async def _error_article(self, code, title):
        return await self.answer([self.builder.article(
            title=title, text="<b>%s</b>" % title,
            description=str(code))])

    async def e400(self):
        return await self._error_article(400, "Bad request")

    async def e403(self):
        return await self._error_article(403, "Forbidden")

    async def e404(self):
        return await self._error_article(404, "Not found")

    async def e426(self):
        return await self._error_article(426, "Upgrade required")

    async def e500(self):
        return await self._error_article(500, "Internal error")


class _ArticleBuilder:
    def __init__(self, collector):
        self._collector = collector

    def article(self, title="", text="", description="", buttons=None,
                **kwargs):
        article = {"title": title, "text": text or title,
                   "description": description,
                   "buttons": buttons if buttons is not None
                   else kwargs.get("reply_markup"),
                   "url": kwargs.get("url"),
                   "thumb": _jsonable(kwargs.get("thumb")),
                   "parse_mode": _parse_mode_value(kwargs)}
        if any(k.startswith("rich") for k in kwargs):
            article["rich"] = _rich_payload(
                html=kwargs.get("rich_html") or kwargs.get("rich_text"),
                text=kwargs.get("rich_markdown"), kwargs=kwargs)
        return article

    def rich_article(self, title="", html=None, text=None,
                     description="", buttons=None, **kwargs):
        return {"title": title, "text": text or title,
                "description": description,
                "buttons": buttons if buttons is not None
                else kwargs.get("reply_markup"),
                "rich": _rich_payload(html=html, text=text, kwargs=kwargs)}

    def photo(self, *args, **kwargs):
        return {"title": kwargs.get("title", ""),
                "text": kwargs.get("text", ""),
                "media": _media_payload(
                    args[0] if args else kwargs.get("photo"), kwargs),
                "media_kind": "photo",
                "description": kwargs.get("description", ""),
                "buttons": kwargs.get("buttons")}

    def document(self, *args, **kwargs):
        result = self.photo(*args, **kwargs)
        result["media_kind"] = "document"
        return result

    def game(self, *args, **kwargs):
        return {"title": kwargs.get("title", ""),
                "text": kwargs.get("text", ""), "game": True,
                "description": kwargs.get("description", ""),
                "buttons": kwargs.get("buttons")}


_IMPORTED_LIBS = {}
_LIBRARIES = []
_IMPORT_LOCKS = {}


def _ssrf_check_url(url):
    """https-only fetch guard: no credentials, no localhost/private/
    loopback/link-local/reserved hosts (IP literal or DNS result).
    Raises ImportError; returns parsed URL. DNS is resolved here so
    redirects can be re-checked with the same function."""
    import ipaddress
    import socket
    parsed = urlparse(str(url))
    if parsed.scheme != "https" or not parsed.hostname:
        raise ImportError("import_lib requires an https URL: %s" % url)
    if parsed.username or parsed.password:
        raise ImportError("import_lib URL must not carry credentials")
    host = parsed.hostname.rstrip(".").lower()
    if host in ("localhost",) or host.endswith(
            (".localhost", ".local", ".internal", ".home", ".lan")):
        raise ImportError("import_lib refuses local host: %s" % host)

    def _check_ip(text):
        try:
            ip = ipaddress.ip_address(text)
        except ValueError:
            return False
        # 198.18.0.0/15 is benchmarking space, also the fake-IP
        # range proxy/VPN DNS returns for public names; blocking it
        # would break every import_lib behind such a VPN.
        if ip in ipaddress.ip_network("198.18.0.0/15"):
            return True
        if (ip.is_private or ip.is_loopback or ip.is_link_local
                or ip.is_multicast or ip.is_reserved
                or ip.is_unspecified):
            raise ImportError(
                "import_lib refuses non-public address: %s" % text)
        return True

    if _check_ip(host):
        return parsed
    if re.fullmatch(r"[0-9a-fx.]+", host) and any(
            c.isdigit() for c in host) and "." not in host.strip("0123456789"):
        # Decimal/hex encoded IP (2130706433, 0x7f000001): refuse
        # instead of letting the resolver reinterpret it.
        raise ImportError("import_lib refuses encoded IP host: %s" % host)
    try:
        infos = socket.getaddrinfo(host, 443, proto=socket.IPPROTO_TCP)
    except Exception:
        return parsed  # let the fetch itself report DNS failure
    for info in infos:
        _check_ip(info[4][0])
    return parsed


def _download_https(url, timeout=30, max_bytes=5 * 1024 * 1024):
    """GET https with SSRF re-check on every redirect and a size cap."""
    import urllib.request

    class _GuardedRedirect(urllib.request.HTTPRedirectHandler):
        def redirect_request(self, req, fp, code, msg, headers, newurl):
            _ssrf_check_url(newurl)
            return super().redirect_request(
                req, fp, code, msg, headers, newurl)

    _ssrf_check_url(url)
    opener = urllib.request.build_opener(_GuardedRedirect())
    request = urllib.request.Request(
        url, headers={"User-Agent": "RCUB/2.4.46"})
    with opener.open(request, timeout=timeout) as response:
        _ssrf_check_url(response.geturl())
        data = response.read(max_bytes + 1)
    if len(data) > max_bytes:
        raise ImportError("import_lib: library too large (>%s bytes)"
                          % max_bytes)
    return data.decode("utf-8")


async def _import_lib(url, name=None, suspend_on_error=False,
                      _did_requirements=False):
    """MCUB/Hikka import_lib: download a .py library over https
    (SSRF-guarded), exec it as heroku.libraries.<uuid5(url)> so
    relative imports (`from .. import loader`) resolve, and return
    an instantiated loader.Library subclass (internal_init + init
    called, config hydrated, registered in allmodules.libraries
    with version dedup). A plain module without a Library subclass
    is returned as a module (MCUB style). Cached by URL."""
    url = re.sub(
        r"(https://raw\.githubusercontent\.com/[^/]+/[^/]+)"
        r"/refs/heads/([^/]+)/", r"\1/\2/", str(url).strip())
    if url in _IMPORTED_LIBS:
        cached = _IMPORTED_LIBS[url]
        if suspend_on_error and isinstance(cached, types.ModuleType):
            raise SelfSuspend(
                "Required library is not available or is "
                "corrupted: %s" % url)
        return cached
    lock = _IMPORT_LOCKS.setdefault(url, asyncio.Lock())
    async with lock:
        if url in _IMPORTED_LIBS:
            return _IMPORTED_LIBS[url]
        try:
            return await _import_lib_locked(
                url, name, _did_requirements, suspend_on_error)
        except Exception as e:
            if suspend_on_error and not isinstance(e, SelfSuspend):
                raise SelfSuspend(
                    "Required library is not available or is "
                    "corrupted: %s" % url) from e
            raise


async def _import_lib_locked(url, name, _did_requirements,
                             suspend_on_error=False):
    # _download_https SSRF-checks (incl. DNS) in its thread; doing
    # it here too would block the event loop on getaddrinfo.
    code = await asyncio.to_thread(_download_https, url)
    # Library code does `from .. import loader` against
    # heroku.libraries: the heroku/hikka dialects must exist
    # even if no installed module uses them (lazy compats).
    _ensure_compats(["heroku", "hikka"])
    for pkg_name in ("heroku", "heroku.libraries",
                     "hikka", "hikka.libraries"):
        pkg = sys.modules.get(pkg_name)
        if pkg is None:
            pkg = types.ModuleType(pkg_name)
            sys.modules[pkg_name] = pkg
        if not hasattr(pkg, "__path__"):
            pkg.__path__ = []
        pkg.__package__ = pkg_name
        if getattr(pkg, "__spec__", None) is None:
            pkg.__spec__ = importlib.util.spec_from_loader(
                pkg_name, loader=None, is_package=True)
    sys.modules["heroku"].libraries = sys.modules["heroku.libraries"]
    sys.modules["hikka"].libraries = sys.modules["hikka.libraries"]
    module_name = "heroku.libraries." + uuid.uuid5(
        uuid.NAMESPACE_URL, url).hex
    module = types.ModuleType(module_name)
    module.__file__ = url
    module.__package__ = "heroku.libraries"
    module.__spec__ = importlib.util.spec_from_loader(
        module_name, loader=None, origin=url)
    sys.modules[module_name] = module
    setattr(sys.modules["heroku.libraries"],
            module_name.rpartition(".")[2], module)
    try:
        exec(compile(code, url, "exec"), module.__dict__)
    except ImportError as e:
        sys.modules.pop(module_name, None)
        if _did_requirements:
            raise
        # Shared requires parser: framework names (hikka/
        # hikka/heroku/ataraxia/ftg) are filtered inside
        # _pip_install, commas/versions/comments handled there.
        requirements = _parse_requires_text(code)
        if requirements:
            installed = await asyncio.to_thread(
                _pip_install, requirements)
        else:
            installed = await asyncio.to_thread(
                _install_for_missing_import, e)
        if not installed:
            raise
        return await _import_lib_locked(url, name, True)
    except Exception:
        sys.modules.pop(module_name, None)
        raise
    library_cls = None
    invalid_cls = None
    for value in list(vars(module).values()):
        if inspect.isclass(value) and issubclass(value, Library) \
                and value is not Library \
                and getattr(value, "__module__", None) == module_name:
            if value.__name__.endswith("Lib"):
                library_cls = value
                break
            invalid_cls = invalid_cls or value
    if library_cls is None and invalid_cls is not None:
        sys.modules.pop(module_name, None)
        raise ImportError(
            "Invalid library. Classname %s does not end with 'Lib'"
            % invalid_cls.__name__)
    if library_cls is None:
        if suspend_on_error:
            sys.modules.pop(module_name, None)
            raise ImportError(
                "Invalid library. No Library subclass found")
        _IMPORTED_LIBS[url] = module
        _log("import_lib: %s (plain module) from %s"
             % (module_name, url))
        return module
    lib = library_cls()
    if not getattr(lib, "_rcub_setup", False):
        _BaseModule.__init__(lib)
    lib.source_url = url
    try:
        object.__setattr__(lib, "__origin__", url)
    except Exception:
        pass
    try:
        lib.internal_init()
    except Exception:
        sys.modules.pop(module_name, None)
        raise
    # Legacy Hikka library config: db[classname]["__config__"] +
    # env "ClassName.option" overrides, on top of sidecar config.
    config = lib.__dict__.get("_config")
    if isinstance(config, ModuleConfig):
        try:
            saved = _DB.get(type(lib).__name__, "__config__") or {}
            if isinstance(saved, str):
                try:
                    saved = json.loads(saved)
                except Exception:
                    saved = {}
            if not isinstance(saved, dict):
                saved = {}
            if saved:
                config.from_dict(saved)
            for option in list(config.keys()):
                if option in saved:
                    continue
                env_value = os.environ.get(
                    "%s.%s" % (type(lib).__name__, option))
                if env_value is not None:
                    config.set_no_raise(option, env_value)
            if not getattr(config, "_rcub_lib_persist", False):
                _prev_persist = config._persist
                _lib_cls_name = type(lib).__name__

                def _lib_persist(data, _prev=_prev_persist,
                                 _name=_lib_cls_name):
                    if _prev is not None:
                        _prev(data)
                    _DB.set(_name, "__config__", {
                        k: v for k, v in dict(data).items()
                        if not k.startswith("__mcub_config")})

                config._persist = _lib_persist
                config._rcub_lib_persist = True
        except Exception as e:
            _log("import_lib config hydrate failed: %s" % e)
    existing = next((item for item in _LIBRARIES
                     if getattr(item, "name", None) == lib.name), None)
    if existing is not None:
        old_version = getattr(existing, "version", None)
        new_version = getattr(lib, "version", None)
        if (not isinstance(old_version, tuple)
                and not isinstance(new_version, tuple)) or (
                isinstance(old_version, tuple)
                and isinstance(new_version, tuple)
                and old_version >= new_version):
            sys.modules.pop(module_name, None)
            _IMPORTED_LIBS[url] = existing
            return existing
    init = getattr(lib, "init", None)
    if callable(init):
        try:
            await _maybe_await(init())
        except Exception as e:
            sys.modules.pop(module_name, None)
            raise RuntimeError("Library init() failed") from e
    if existing is not None:
        on_update = getattr(existing, "on_lib_update", None)
        if callable(on_update):
            await _maybe_await(on_update(lib))
        _LIBRARIES[_LIBRARIES.index(existing)] = lib
        for _cached_url, _cached in list(_IMPORTED_LIBS.items()):
            if _cached is existing:
                _IMPORTED_LIBS[_cached_url] = lib
        for holder in list(_STATE.instances) + list(_LIBRARIES):
            for attr_name, value in list(vars(holder).items()):
                if value is existing:
                    setattr(holder, attr_name, lib)
    else:
        _LIBRARIES.append(lib)
    _IMPORTED_LIBS[url] = lib
    _log("import_lib: %s (%s) from %s"
         % (type(lib).__name__, lib.name, url))
    return lib


def _register_callback(handler, args=(), kwargs=None, data=None,
                       module_name="", ttl=900, allow_user=None,
                       allow_ttl=100, on_unload=None, form_id=None):
    token = "cb:" + uuid.uuid4().hex
    allow_all, allow_ids = _allow_spec(allow_user)
    _STATE.callbacks[token] = {
        "handler": handler,
        "args": tuple(args or ()),
        "kwargs": dict(kwargs or {}),
        "data": data,
        "module": module_name,
        "allow_all": allow_all,
        "allow_users": allow_ids,
        "allow_expires_at": time.time() + allow_ttl
        if allow_ids and allow_ttl else None,
        "expires_at": time.time() + ttl if ttl is not None else None,
        "on_unload": on_unload, "form_id": form_id,
    }
    _persist_callback("callbacks", token, _STATE.callbacks[token],
                      handler)
    return token


def _callback_allows(entry, sender_id):
    if entry is None:
        return False
    if entry.get("allow_all"):
        return True
    if _STATE.owner_id and sender_id == _STATE.owner_id:
        return True
    if not _STATE.owner_id and not entry.get("allow_users"):
        return False  # fail-closed until owner is known
    expires = entry.get("allow_expires_at")
    if expires and expires < time.time():
        return False
    return sender_id in (entry.get("allow_users") or [])


def _tg_button_tag(text, type_, attrs, style=None):
    style_attr = ' style="%s"' % _html.escape(str(style), quote=True) \
        if style else ""
    attr_text = "".join(
        ' %s="%s"' % (key, _html.escape(str(value), quote=True))
        for key, value in attrs.items() if value is not None)
    return '<tg-button type="%s"%s%s>%s</tg-button>' % (
        type_, attr_text, style_attr,
        _html.escape(str(text), quote=True))


class _ButtonFactory:
    def __init__(self, owner=None):
        self._owner = owner

    @property
    def _module_name(self):
        return getattr(self._owner, "name", "") or ""

    def inline(self, text, handler=None, data=None, args=(), kwargs=None,
               ttl=900, style=None, icon=None, html_tag=False,
               allow_user=None, allow_ttl=100, **kw):
        if "callback" in kw and handler is None:
            handler = kw.pop("callback")
        allow_user = _resolve_allow_user(
            allow_user, kw.get("always_allow"),
            kw.get("disable_security"), kw.get("manual_security"),
            kw.get("force_me"))
        if allow_user == "owner":
            allow_ttl = 0
        token = None
        if callable(handler):
            token = _register_callback(
                handler, args, kwargs, data, self._module_name, ttl,
                allow_user=allow_user, allow_ttl=allow_ttl,
                on_unload=kw.get("on_unload"))
        elif handler is not None:
            token = str(handler)
        elif data is not None:
            token = data.decode() if isinstance(data, (bytes, bytearray)) \
                else str(data)
        if html_tag:
            return _tg_button_tag(
                text, "callback_data", {"data": token or ""},
                _button_style(style))
        return {"text": str(text), "kind": "callback", "data": token,
                "style": _button_style(style), "icon": icon}

    callback = inline
    callback_button = inline

    def url(self, text, url, style=None, icon=None, html_tag=False, **kw):
        if html_tag:
            return _tg_button_tag(text, "url", {"url": url},
                                  _button_style(style))
        return {"text": str(text), "kind": "url", "url": str(url),
                "style": _button_style(style), "icon": icon}

    def switch_inline(self, text, query="", same_peer=True, style=None,
                      icon=None, html_tag=False, **kw):
        if html_tag:
            type_ = "switch_inline_query_current_chat" if same_peer \
                else "switch_inline_query"
            return _tg_button_tag(text, type_, {"query": query},
                                  _button_style(style))
        return {"text": str(text), "kind": "switch",
                "switch_inline": str(query or ""),
                "same_peer": bool(same_peer),
                "style": _button_style(style), "icon": icon}

    switch = switch_inline

    def text(self, text, resize=True, selective=False, style=None,
             icon=None, **kw):
        return {"text": str(text), "kind": "text", "resize": resize,
                "selective": selective, "style": _button_style(style),
                "icon": icon}

    def copy(self, text="Copy", copy_text=None, style=None, icon=None,
             html_tag=False, **kw):
        if copy_text is None:
            copy_text = text
        if html_tag:
            return _tg_button_tag(text, "copy_text", {"text": copy_text},
                                  _button_style(style))
        return {"text": str(text), "kind": "copy",
                "copy_text": str(copy_text),
                "style": _button_style(style), "icon": icon}

    def game(self, text="Play Game", game=None, style=None, icon=None,
             **kw):
        return {"text": str(text), "kind": "game", "game": True,
                "style": _button_style(style), "icon": icon}

    def request_phone(self, text="Share phone", request_title=None,
                      style=None, icon=None, **kw):
        return {"text": str(text), "kind": "request_phone",
                "request_title": request_title,
                "style": _button_style(style), "icon": icon}

    def request_location(self, text="Share location", request_title=None,
                         live_period=None, style=None, icon=None, **kw):
        return {"text": str(text), "kind": "request_location",
                "request_title": request_title,
                "live_period": live_period,
                "style": _button_style(style), "icon": icon}

    def request_poll(self, text="Create Poll", request_title=None,
                     quiz=False, style=None, icon=None, **kw):
        return {"text": str(text), "kind": "request_poll",
                "request_title": request_title, "quiz": bool(quiz),
                "style": _button_style(style), "icon": icon}

    def unknown(self, data=None, text="Button", style=None, icon=None,
                **kw):
        if isinstance(data, str) and text == "Button" and kw.get("label"):
            text = kw["label"]
        return {"text": str(text), "kind": "disabled",
                "style": _button_style(style), "icon": icon}

    def auth(self, text, url=None, style=None, icon=None, **kw):
        return {"text": str(text), "kind": "auth", "url": url,
                "style": _button_style(style), "icon": icon}

    def buy(self, text="Buy", style=None, icon=None, **kw):
        return {"text": str(text), "kind": "buy",
                "style": _button_style(style), "icon": icon}

    def web_app(self, text, url, style=None, icon=None, **kw):
        return {"text": str(text), "kind": "web_app",
                "web_app_url": str(url), "url": str(url),
                "style": _button_style(style), "icon": icon}

    def input(self, text, handler=None, placeholder="", ttl=900,
              allow_user=None, allow_ttl=100, article=None, data=None,
              style=None, icon=None, **kw):
        """Switch-inline input: user types, handler(event, typed, data)
        runs when the offered result is chosen (see _handle_chosen)."""
        if not callable(handler):
            raise TypeError("Button.input handler must be callable")
        allow_user = _resolve_allow_user(
            allow_user, kw.get("always_allow"),
            kw.get("disable_security"), kw.get("manual_security"),
            kw.get("force_me"))
        temp_id = _register_input_temp(
            handler, ttl=ttl, allow_user=allow_user, allow_ttl=allow_ttl,
            article=article, data=data, module_name=self._module_name,
            on_unload=kw.get("on_unload"))
        query = "%s %s" % (temp_id, placeholder or "")
        return {"text": str(text), "kind": "switch",
                "switch_inline": query, "same_peer": True,
                "style": _button_style(style), "icon": icon}

    def close(self, event=None, text=None, handler=None, icon=None,
              style=None, allow_user=None, allow_ttl=100, **kw):
        """close(event, text=None, handler=None); the legacy
        close("Label") / close(handler=...) shapes still work."""
        if isinstance(event, str) and text is None:
            text, event = event, None
        if callable(event) and handler is None:
            handler, event = event, None
        label = text or kw.get("label") or "🙈 Close"
        if allow_user is None and event is not None:
            allow_user = getattr(event, "sender_id", None) or None
        return self.inline(
            label, handler or _close_form_handler, icon=icon, style=style,
            allow_user=allow_user, allow_ttl=allow_ttl, **kw)

    def with_icon(self, btn, icon):
        if isinstance(btn, dict):
            btn = dict(btn)
            btn["icon"] = icon
            return btn
        return btn

    def style(self, btn, style):
        if isinstance(btn, dict):
            btn = dict(btn)
            btn["style"] = _button_style(style)
            return btn
        return btn

    @property
    def rich(self):
        return _RichButtonFactory(self._owner)


class _RichButtonFactory:
    """Button.rich: page-button specs with original validation."""

    _STYLES = frozenset({"primary", "danger", "success", "link"})
    _ALIGNMENTS = frozenset({"left", "center", "right"})

    def __init__(self, owner=None):
        self._owner = owner
        self._plain = _ButtonFactory(owner)

    def _check(self, text, style, icon=None):
        if not isinstance(text, str) or not text:
            raise ValueError("rich button text must be a non-empty string")
        if icon is not None:
            raise ValueError("rich page buttons do not support icon")
        if style is not None and str(style).lower() not in self._STYLES:
            raise ValueError("rich button style must be one of %s"
                             % sorted(self._STYLES))
        return str(style).lower() if style else None

    def inline(self, text, handler=None, args=(), kwargs=None, ttl=900,
               allow_user=None, allow_ttl=100, data=None, icon=None,
               style=None, html_tag=False, **kw):
        style = self._check(text, style, icon)
        if not callable(handler):
            raise TypeError("handler must be callable")
        allow_user = _resolve_allow_user(
            allow_user, kw.get("always_allow"),
            kw.get("disable_security"), kw.get("manual_security"),
            kw.get("force_me"))
        if allow_user == "owner":
            allow_ttl = 0
        token = _register_callback(
            handler, args, kwargs, data,
            getattr(self._owner, "name", "") or "", ttl,
            allow_user=allow_user, allow_ttl=allow_ttl,
            on_unload=kw.get("on_unload"))
        if html_tag:
            return _tg_button_tag(text, "callback_data",
                                  {"data": token}, style)
        return {"text": text, "kind": "callback", "data": token,
                "style": style, "rich": True}

    callback = inline

    def _page(self, text, kind, style, html_tag, **fields):
        style = self._check(text, style)
        if html_tag:
            type_map = {"url": "url", "disabled": "disabled",
                        "copy": "copy_text", "game": "game",
                        "switch": "switch_inline_query_current_chat"
                        if fields.get("same_peer", True)
                        else "switch_inline_query"}
            attrs = {}
            if kind == "url":
                attrs["url"] = fields.get("url")
            elif kind == "copy":
                attrs["text"] = fields.get("copy_text")
            elif kind == "switch":
                attrs["query"] = fields.get("switch_inline")
            return _tg_button_tag(text, type_map.get(kind, kind),
                                  attrs, style)
        spec = {"text": text, "kind": kind, "style": style, "rich": True}
        spec.update(fields)
        return spec

    def url(self, text, url, style=None, html_tag=False, **kw):
        if not str(url).startswith(("https://", "tg://")):
            raise ValueError("rich url button needs https:// or tg:// url")
        return self._page(text, "url", style, html_tag, url=str(url))

    def text(self, text, resize=True, selective=False, style=None,
             html_tag=False, **kw):
        if resize is not True or selective is not False:
            raise ValueError(
                "rich text buttons are display-only; use normal "
                "buttons= for resize/selective")
        return self._page(text, "disabled", style, html_tag)

    def switch(self, text, query="", same_peer=True, style=None,
               html_tag=False, **kw):
        return self._page(text, "switch", style, html_tag,
                          switch_inline=str(query or ""),
                          same_peer=bool(same_peer))

    switch_inline = switch

    def copy(self, text="Copy", copy_text=None, style=None,
             html_tag=False, **kw):
        return self._page(
            text, "copy", style, html_tag,
            copy_text=str(text if copy_text is None else copy_text))

    def game(self, text="Play Game", style=None, html_tag=False, **kw):
        return self._page(text, "game", style, html_tag, game=True)

    def unknown(self, text="Unsupported", style=None, html_tag=False,
                **kw):
        return self._page(text, "disabled", style, html_tag)

    def input(self, text, handler=None, placeholder="", ttl=900,
              allow_user=None, allow_ttl=100, article=None, data=None,
              style=None, html_tag=False, **kw):
        button = self._plain.input(
            text, handler, placeholder=placeholder, ttl=ttl,
            allow_user=allow_user, allow_ttl=allow_ttl, article=article,
            data=data, style=style, **kw)
        return self.switch(text, button["switch_inline"], same_peer=True,
                           style=style, html_tag=html_tag)

    def close(self, event=None, text=None, handler=None, style=None,
              allow_user=None, allow_ttl=100, html_tag=False, **kw):
        if isinstance(event, str) and text is None:
            text, event = event, None
        if allow_user is None and event is not None:
            allow_user = getattr(event, "sender_id", None) or None
        return self.inline(
            text or "🙈 Close", handler or _close_form_handler,
            style=style, allow_user=allow_user, allow_ttl=allow_ttl,
            html_tag=html_tag, **kw)

    def row(self, *buttons, align="center"):
        if align not in self._ALIGNMENTS:
            raise ValueError(
                "rich button row align must be left, center or right")
        if not buttons:
            raise ValueError("rich button row cannot be empty")
        if len(buttons) > 8:
            raise ValueError("rich button rows support at most 8 buttons")
        return {"__rich_row__": True, "align": align,
                "buttons": list(buttons)}

    def request_phone(self, *args, **kwargs):
        raise NotImplementedError(
            "Rich PageButtons cannot request phone; use normal "
            "buttons=[self.Button.request_phone(...)]")

    def request_location(self, *args, **kwargs):
        raise NotImplementedError(
            "Rich PageButtons cannot request location; use normal "
            "buttons=[self.Button.request_location(...)]")

    def request_poll(self, *args, **kwargs):
        raise NotImplementedError(
            "Rich PageButtons cannot request polls; use normal "
            "buttons=[self.Button.request_poll(...)]")

    def with_icon(self, *args, **kwargs):
        raise NotImplementedError("Rich PageButtons do not support icons")

    def style(self, button, style):
        style = self._check(
            button.get("text") if isinstance(button, dict) else "x", style)
        if isinstance(button, dict):
            button = dict(button)
            button["style"] = style
            return button
        return button


class _RichBlock:
    """One incoming pageBlock*/richText* node: fields as attributes,
    nested dicts as _RichBlock, ``__tl_type__`` is the TL constructor."""

    def __init__(self, data):
        data = data if isinstance(data, dict) else {}
        fields = data.get("fields") if isinstance(
            data.get("fields"), dict) else data
        self.__tl_type__ = (data.get("__stub__") or data.get("__type__")
                            or data.get("type") or "PageBlockUnsupported")
        self._data = data
        for key, value in fields.items():
            if key in ("__stub__", "__type__", "type", "fields",
                       "args", "kwargs", "module"):
                continue
            setattr(self, key, _rich_node(value))

    def plain_text(self):
        return _rich_plain_text(self._data)

    def to_dict(self):
        """Telethon TLObject.to_dict form: {"_": "PageBlockPhoto",
        "photo_id": ...} recursively (modules walk it for refs)."""
        def convert(value):
            if isinstance(value, _RichBlock):
                return value.to_dict()
            if isinstance(value, dict):
                fields = value.get("fields") if isinstance(
                    value.get("fields"), dict) else value
                name = value.get("__stub__") or value.get("__type__") \
                    or value.get("type")
                out = {"_": name} if name else {}
                for k, v in fields.items():
                    if k not in ("__stub__", "__type__", "type",
                                 "fields", "args", "kwargs", "module"):
                        out[k] = convert(v)
                return out
            if isinstance(value, list):
                return [convert(v) for v in value]
            return value
        return convert(self._data)

    def __repr__(self):
        return "%s(%s)" % (self.__tl_type__,
                           ", ".join(sorted(vars(self))))


def _rich_node(value):
    if isinstance(value, dict):
        if value.get("__stub__") or value.get("__type__") \
                or str(value.get("type", "")).startswith(
                    ("PageBlock", "Text", "Page", "InputRich")):
            return _RichBlock(value)
        return types.SimpleNamespace(
            **{k: _rich_node(v) for k, v in value.items()})
    if isinstance(value, list):
        return [_rich_node(v) for v in value]
    return value


def _rich_plain_text(value):
    if value is None:
        return ""
    if isinstance(value, str):
        return value
    if isinstance(value, _RichBlock):
        return value.plain_text()
    if isinstance(value, list):
        return "".join(_rich_plain_text(v) for v in value)
    if isinstance(value, dict):
        fields = value.get("fields") if isinstance(
            value.get("fields"), dict) else value
        parts = []
        for key in ("text", "texts", "blocks", "items", "caption",
                    "title", "source", "alt", "author"):
            if key in fields:
                parts.append(_rich_plain_text(fields[key]))
        return "".join(parts)
    return str(getattr(value, "text", "") or "")


class _RichMessage:
    """Incoming rich_message: .blocks (list of _RichBlock), .photos/
    .documents/.users, .rtl/.noautolink, .html when the sender gave
    raw HTML, .present when Rust only flagged existence."""

    def __init__(self, data=None):
        self.present = data is not None and data is not False
        self.html = None
        self.markdown = None
        self.blocks = []
        self.photos = []
        self.documents = []
        self.users = []
        self.rtl = False
        self.noautolink = False
        self._data = data
        if isinstance(data, str):
            self.html = data
        elif isinstance(data, list):
            self.blocks = [_RichBlock(b) if isinstance(b, dict) else b
                           for b in data]
        elif isinstance(data, dict):
            fields = data.get("fields") if isinstance(
                data.get("fields"), dict) else data
            self.html = fields.get("html") or fields.get("rich_html")
            self.markdown = fields.get("markdown") \
                or fields.get("rich_markdown")
            self.blocks = [_RichBlock(b) if isinstance(b, dict) else b
                           for b in (fields.get("blocks") or [])]
            self.photos = [
                Photo(v, "photo") if isinstance(v, dict) else v
                for v in (fields.get("photos") or [])]
            self.documents = [
                Document(v, v.get("kind") or "document")
                if isinstance(v, dict) else v
                for v in (fields.get("documents") or [])]
            self.users = fields.get("users") or []
            self.rtl = bool(fields.get("rtl"))
            self.noautolink = bool(fields.get("noautolink"))

    def plain_text(self):
        if self.blocks:
            return "\n".join(b.plain_text() for b in self.blocks
                             if isinstance(b, _RichBlock))
        return _strip_html(self.html or self.markdown or "")

    def to_dict(self):
        return _serialize_rich_message(self)

    def __bool__(self):
        return self.present


def _rich_from_value(value):
    if value is None or value is False:
        return None
    if isinstance(value, _RichMessage):
        return value
    return _RichMessage(value)


class _RichPrebuilt:
    """richparser.html_to_input_rich_message result: raw HTML plus a
    mutable .blocks list modules may insert PageBlockPhoto/Document
    into (man/evaluator banner pattern). Serializes with both, so
    Rust renders the HTML and can place the extra blocks."""

    def __init__(self, html=None, markdown=None, blocks=None,
                 photos=None, documents=None, users=None, rtl=False,
                 noautolink=False, files=None):
        self.html = html
        self.markdown = markdown
        self.blocks = list(blocks or [])
        self.photos = list(photos or [])
        self.documents = list(documents or [])
        self.users = list(users or [])
        self.rtl = bool(rtl)
        self.noautolink = bool(noautolink)
        self.files = list(files or [])


def _serialize_rich_node(value):
    if isinstance(value, _RichBlock):
        return _serialize_rich_node(value._data)
    if isinstance(value, _RichMessage):
        return _serialize_rich_message(value)
    if isinstance(value, _RichPrebuilt):
        return _serialize_rich_message(value)
    if isinstance(value, dict):
        if isinstance(value.get("fields"), dict) and (
                value.get("__stub__") or value.get("__type__")):
            return {"__stub__": value.get("__stub__")
                    or value.get("__type__"),
                    "fields": {str(k): _serialize_rich_node(v)
                               for k, v in value["fields"].items()}}
        return {str(k): _serialize_rich_node(v)
                for k, v in value.items()}
    if isinstance(value, (list, tuple)):
        return [_serialize_rich_node(v) for v in value]
    cls_name = type(value).__name__
    if cls_name in _TL_TYPE_FIELDS or cls_name.startswith(
            ("PageBlock", "Page", "Text", "InputRich", "Rich")):
        # Compact complete form: named fields only, recursively.
        fields = _tl_fields_for(cls_name) \
            or getattr(type(value), "_fields", ()) or ()
        args = getattr(value, "_args", ()) or ()
        kwargs = getattr(value, "_kwargs", {}) or {}
        own = vars(value)
        out = {}
        for index, field in enumerate(fields):
            if field in kwargs:
                out[field] = _serialize_rich_node(kwargs[field])
            elif index < len(args):
                out[field] = _serialize_rich_node(args[index])
            elif field in own and own[field] is not None:
                out[field] = _serialize_rich_node(own[field])
            elif "_args" not in own \
                    and getattr(value, field, None) is not None:
                out[field] = _serialize_rich_node(
                    getattr(value, field))
        for key, item in kwargs.items():
            if key not in out:
                out[key] = _serialize_rich_node(item)
        if not fields and not out:
            for key, item in own.items():
                if not key.startswith("_") and key not in ("id", "text"):
                    out[key] = _serialize_rich_node(item)
        return {"__stub__": cls_name, "fields": out}
    return _raw_value(value)


def _serialize_rich_message(value):
    """rich_message= value -> full JSON for Rust.

    Prebuilt TL objects become {"__stub__": "InputRichMessage",
    "fields": {"blocks": [{"__stub__": "PageBlockParagraph",
    "fields": {"text": {"__stub__": "TextPlain",
    "fields": {"text": "..."}}}}, ...], "photos": [...],
    "documents": [...], "users": [...], "rtl": false,
    "noautolink": false}, "args": [...], "kwargs": {...}} — every
    nested block/text/caption/cell named by the TL field tables.
    HTML/markdown variants keep {"html"|"markdown", "files", ...}.
    A bare block list becomes {"blocks": [...]}."""
    if value is None:
        return None
    if isinstance(value, (str,)):
        return value
    if isinstance(value, _RichPrebuilt):
        out = {"__stub__": "InputRichMessage",
               "fields": {
                   "rtl": value.rtl, "noautolink": value.noautolink,
                   "blocks": [_serialize_rich_node(b)
                              for b in value.blocks],
                   "photos": _serialize_rich_node(value.photos),
                   "documents": _serialize_rich_node(value.documents),
                   "users": _serialize_rich_node(value.users)}}
        if value.html:
            out["html"] = value.html
            out["fields"]["html"] = value.html
        if value.markdown:
            out["markdown"] = value.markdown
            out["fields"]["markdown"] = value.markdown
        if value.files:
            out["files"] = _serialize_rich_node(value.files)
        return out
    if isinstance(value, _RichMessage):
        if value.html and not value.blocks:
            return {"html": value.html, "rtl": value.rtl,
                    "noautolink": value.noautolink}
        if value.markdown and not value.blocks:
            return {"markdown": value.markdown, "rtl": value.rtl,
                    "noautolink": value.noautolink}
        return {"__stub__": "InputRichMessage",
                "fields": {
                    "rtl": value.rtl, "noautolink": value.noautolink,
                    "blocks": [_serialize_rich_node(b)
                               for b in value.blocks],
                    "photos": _serialize_rich_node(value.photos),
                    "documents": _serialize_rich_node(value.documents),
                    "users": _serialize_rich_node(value.users)}}
    if isinstance(value, (list, tuple)):
        return {"__stub__": "InputRichMessage",
                "fields": {"blocks": [_serialize_rich_node(b)
                                      for b in value]}}
    if isinstance(value, dict):
        return _serialize_rich_node(value)
    return _raw_value(value)


def _validate_rich_blocks(value, for_inline=False):
    """Original inline rule: no PageBlockThinking/Unsupported in
    prebuilt blocks for inline forms (recursive)."""
    if not for_inline:
        return
    seen = []

    def visit(node):
        if isinstance(node, dict):
            name = node.get("__stub__") or node.get("__type__") \
                or node.get("type")
            if name:
                seen.append(str(name))
            for item in node.values():
                visit(item)
        elif isinstance(node, (list, tuple)):
            for item in node:
                visit(item)
        elif node is not None:
            seen.append(type(node).__name__)
            for attr in ("blocks", "items", "cover"):
                visit(getattr(node, attr, None))

    visit(value)
    for name in seen:
        if name in ("PageBlockThinking", "PageBlockUnsupported"):
            raise ValueError(
                "%s is not allowed in inline rich_message" % name)


_RICH_TEXT_TAGS = {
    "TextBold": "b", "TextItalic": "i", "TextUnderline": "u",
    "TextStrike": "s", "TextFixed": "code", "TextSpoiler": "tg-spoiler",
    "TextMarked": "mark", "TextSubscript": "sub",
    "TextSuperscript": "sup",
}
_RICH_BLOCK_TAGS = {
    "PageBlockTitle": "h1", "PageBlockSubtitle": "h2",
    "PageBlockHeader": "h2", "PageBlockSubheader": "h3",
    "PageBlockHeading1": "h1", "PageBlockHeading2": "h2",
    "PageBlockHeading3": "h3", "PageBlockHeading4": "h4",
    "PageBlockHeading5": "h5", "PageBlockHeading6": "h6",
    "PageBlockParagraph": "p", "PageBlockFooter": "footer",
    "PageBlockKicker": "p",
}


def _rich_text_to_html(value):
    if value is None:
        return ""
    if isinstance(value, str):
        return _escape_html(value)
    if isinstance(value, list):
        return "".join(_rich_text_to_html(v) for v in value)
    if isinstance(value, _RichBlock):
        value = value._data
    if not isinstance(value, dict):
        return _escape_html(getattr(value, "text", "") or "")
    name = value.get("__stub__") or value.get("__type__") \
        or value.get("type") or ""
    fields = value.get("fields") if isinstance(
        value.get("fields"), dict) else value
    inner = _rich_text_to_html(fields.get("text")) \
        if "text" in fields else ""
    if name == "TextEmpty":
        return ""
    if name == "TextPlain":
        return _escape_html(fields.get("text") or "")
    if name == "TextConcat":
        return "".join(_rich_text_to_html(t)
                       for t in (fields.get("texts") or []))
    if name in _RICH_TEXT_TAGS:
        tag = _RICH_TEXT_TAGS[name]
        return "<%s>%s</%s>" % (tag, inner, tag)
    if name == "TextUrl":
        return '<a href="%s">%s</a>' % (
            _html.escape(str(fields.get("url") or ""), quote=True),
            inner)
    if name == "TextEmail":
        return '<a href="mailto:%s">%s</a>' % (
            _html.escape(str(fields.get("email") or ""), quote=True),
            inner)
    if name == "TextPhone":
        return '<a href="tel:%s">%s</a>' % (
            _html.escape(str(fields.get("phone") or ""), quote=True),
            inner)
    if name == "TextMentionName":
        return '<a href="tg://user?id=%s">%s</a>' % (
            fields.get("user_id") or 0, inner)
    if name == "TextCustomEmoji":
        return '<tg-emoji emoji-id="%s">%s</tg-emoji>' % (
            fields.get("document_id") or 0,
            _escape_html(fields.get("alt") or ""))
    if name == "TextMath":
        return "<code>%s</code>" % _escape_html(
            fields.get("source") or "")
    if name == "TextImage":
        return '<a href="tg://document?id=%s"></a>' % (
            fields.get("document_id") or 0)
    if name == "TextButton":
        return _page_button_tag(fields, inner)
    return inner


def _stub_name_fields(value):
    if isinstance(value, _RichBlock):
        value = value._data
    if not isinstance(value, dict):
        return "", {}
    name = value.get("__stub__") or value.get("__type__") \
        or value.get("type") or ""
    fields = value.get("fields") if isinstance(
        value.get("fields"), dict) else value
    return name, fields


def _rich_style_name(style):
    name, fields = _stub_name_fields(style)
    if isinstance(style, str):
        return style
    for key in ("primary", "danger", "success", "link"):
        if fields.get(key):
            return key
    return None


def _page_button_tag(fields, inner_html=None):
    """Prebuilt TextButton/PageButton fields -> <tg-button> tag."""
    if inner_html is None:
        inner_html = _rich_text_to_html(fields.get("text"))
    type_name, type_fields = _stub_name_fields(fields.get("type"))
    style = _rich_style_name(fields.get("style"))
    style_attr = ' style="%s"' % style if style else ""
    def tag(type_, attrs):
        attr_text = "".join(
            ' %s="%s"' % (k, _html.escape(str(v), quote=True))
            for k, v in attrs.items() if v is not None)
        return '<tg-button type="%s"%s%s>%s</tg-button>' % (
            type_, attr_text, style_attr, inner_html)
    if "Callback" in type_name:
        data = type_fields.get("data") or ""
        if isinstance(data, (bytes, bytearray)):
            data = bytes(data).decode("utf-8", "replace")
        return tag("callback_data", {"data": data})
    if "Url" in type_name and "Auth" not in type_name:
        return tag("url", {"url": type_fields.get("url") or ""})
    if "WebView" in type_name:
        return tag("web_app", {"url": type_fields.get("url") or ""})
    if "SwitchInline" in type_name:
        return tag(
            "switch_inline_query_current_chat"
            if type_fields.get("same_peer")
            else "switch_inline_query",
            {"query": type_fields.get("query") or ""})
    if "Copy" in type_name:
        return tag("copy_text",
                   {"text": type_fields.get("copy_text") or ""})
    if "Game" in type_name:
        return tag("game", {})
    return tag("disabled", {})


def _rich_block_to_html(block):
    if isinstance(block, _RichBlock):
        block = block._data
    if not isinstance(block, dict):
        return ""
    name = block.get("__stub__") or block.get("__type__") \
        or block.get("type") or ""
    fields = block.get("fields") if isinstance(
        block.get("fields"), dict) else block
    text_html = _rich_text_to_html(fields.get("text"))
    caption = fields.get("caption")
    caption_html = ""
    if isinstance(caption, dict):
        cap_fields = caption.get("fields") if isinstance(
            caption.get("fields"), dict) else caption
        caption_html = _rich_text_to_html(cap_fields.get("text"))
    if name in _RICH_BLOCK_TAGS:
        tag = _RICH_BLOCK_TAGS[name]
        return "<%s>%s</%s>" % (tag, text_html, tag)
    if name == "PageBlockPreformatted":
        return "<pre>%s</pre>" % text_html
    if name == "PageBlockDivider":
        return "<hr>"
    if name in ("PageBlockBlockquote", "PageBlockPullquote"):
        return "<blockquote>%s</blockquote>" % text_html
    if name == "PageBlockBlockquoteBlocks":
        inner = "".join(_rich_block_to_html(b)
                        for b in (fields.get("blocks") or []))
        return "<blockquote%s>%s</blockquote>" % (
            " expandable" if fields.get("collapsed") else "", inner)
    if name in ("PageBlockList", "PageBlockOrderedList"):
        tag = "ol" if name == "PageBlockOrderedList" else "ul"
        items = []
        for item in fields.get("items") or []:
            if isinstance(item, dict):
                item_fields = item.get("fields") if isinstance(
                    item.get("fields"), dict) else item
                if item_fields.get("blocks"):
                    items.append("<li>%s</li>" % "".join(
                        _rich_block_to_html(b)
                        for b in item_fields["blocks"]))
                else:
                    items.append("<li>%s</li>" % _rich_text_to_html(
                        item_fields.get("text")))
        return "<%s>%s</%s>" % (tag, "".join(items), tag)
    if name == "PageBlockDetails":
        inner = "".join(_rich_block_to_html(b)
                        for b in (fields.get("blocks") or []))
        return "<details%s><summary>%s</summary>%s</details>" % (
            " open" if fields.get("open") else "",
            _rich_text_to_html(fields.get("title")), inner)
    if name == "PageBlockTable":
        rows = []
        for row in fields.get("rows") or []:
            row_fields = row.get("fields") if isinstance(
                row, dict) and isinstance(row.get("fields"), dict) \
                else row if isinstance(row, dict) else {}
            cells = []
            for cell in row_fields.get("cells") or []:
                cell_fields = cell.get("fields") if isinstance(
                    cell, dict) and isinstance(
                        cell.get("fields"), dict) \
                    else cell if isinstance(cell, dict) else {}
                tag = "th" if cell_fields.get("header") else "td"
                cells.append("<%s>%s</%s>" % (
                    tag, _rich_text_to_html(cell_fields.get("text")),
                    tag))
            rows.append("<tr>%s</tr>" % "".join(cells))
        title = _rich_text_to_html(fields.get("title"))
        return "%s<table>%s</table>" % (
            "<p>%s</p>" % title if title else "", "".join(rows))
    if name in ("PageBlockPhoto", "PageBlockVideo", "PageBlockAudio",
                "PageBlockDocument"):
        kind = name[len("PageBlock"):].lower()
        media_id = fields.get(kind + "_id") or fields.get("photo_id") \
            or fields.get("document_id") or 0
        return '<a href="tg://%s?id=%s">%s</a>' % (
            kind, media_id, caption_html)
    if name in ("PageBlockCollage", "PageBlockSlideshow",
                "PageBlockCover"):
        inner = "".join(_rich_block_to_html(b) for b in
                        (fields.get("items")
                         or [fields.get("cover")]))
        return inner + caption_html
    if name == "PageBlockMath":
        return "<pre>%s</pre>" % _escape_html(
            fields.get("source") or "")
    if name == "PageBlockAnchor":
        return '<a name="%s"></a>' % _html.escape(
            str(fields.get("name") or ""), quote=True)
    if name == "PageBlockAuthorDate":
        return "<p>%s</p>" % _rich_text_to_html(fields.get("author"))
    if name == "PageBlockButtonRow":
        align = fields.get("align") or "center"
        if align not in ("left", "center", "right"):
            align = "center"
        buttons = []
        for btn in fields.get("buttons") or []:
            _name, btn_fields = _stub_name_fields(btn)
            buttons.append(_page_button_tag(btn_fields))
        if not buttons:
            return ""
        return '<tg-button-row align="%s">%s</tg-button-row>' % (
            align, "".join(buttons))
    return text_html


def rich_message_to_html(rich_message):
    """telethon.extensions.html.rich_message_to_html equivalent."""
    message = _rich_from_value(rich_message)
    if message is None:
        return ""
    if message.html:
        return message.html
    return "\n".join(_rich_block_to_html(b) for b in message.blocks)


def message_to_html(message):
    rich = getattr(message, "rich_message", None)
    if rich:
        return rich_message_to_html(rich)
    return getattr(message, "html_text", None) \
        or _to_html(getattr(message, "text", "") or "")


def _html_to_input_rich_message(html=None, photos=None, documents=None,
                                users=None, rtl=False, noautolink=False,
                                **kwargs):
    return _RichPrebuilt(
        html=html, photos=photos, documents=documents, users=users,
        rtl=rtl or kwargs.get("rich_rtl"),
        noautolink=noautolink or kwargs.get("rich_noautolink"),
        files=kwargs.get("files"))


def _parse_rich_html(html):
    return [_RichBlock({
        "__stub__": "PageBlockParagraph",
        "fields": {"text": {"__stub__": "TextPlain",
                            "fields": {"text": _strip_html(html or "")}}}})]


_RICH_REF_RE = re.compile(
    r"tg://(photo|video|audio|document)\?id=([A-Za-z0-9_.\-]+)")

_RICH_KIND_EXTS = {
    "photo": (".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp"),
    "video": (".mp4", ".mov", ".webm", ".mkv"),
    "audio": (".mp3", ".ogg", ".oga", ".m4a", ".wav", ".flac"),
}


def _rich_ref_kinds(*texts):
    """id -> kind for tg://<kind>?id=<id> refs in rich html/md."""
    kinds = {}
    for text in texts:
        if isinstance(text, str):
            for kind, ref in _RICH_REF_RE.findall(text):
                kinds.setdefault(ref, kind)
    return kinds


def _strip_dangling_rich_refs(text, supplied):
    """Drop tg://<kind>?id=<id> media refs with no supplied file:
    the kernel rejects the whole form (plain article fallback)
    over one dangling ref; a form without the picture is honest."""
    if not isinstance(text, str) or "tg://" not in text:
        return text

    def _dangling(ref):
        return ref not in supplied

    # Whole media tags first: <img src="tg://photo?id=x"/> etc.
    def _tag(match):
        ref = _RICH_REF_RE.search(match.group(0))
        return "" if ref and _dangling(ref.group(2)) else match.group(0)

    text = re.sub(
        r"<(?:img|video|audio|source|tg-media|media)\b[^>]*"
        r"tg://(?:photo|video|audio|document)\?id=[^>]*>",
        _tag, text, flags=re.I)
    # Markdown image/link forms: ![alt](tg://photo?id=x)
    text = re.sub(
        r"!?\[[^\]]*\]\(tg://(?:photo|video|audio|document)"
        r"\?id=([A-Za-z0-9_.\-]+)\)",
        lambda m: "" if _dangling(m.group(1)) else m.group(0), text)
    # Any bare leftover reference.
    text = _RICH_REF_RE.sub(
        lambda m: "" if _dangling(m.group(2)) else m.group(0), text)
    return text


def _normalize_rich_files(rich):
    """Normalize rich.files entries (ref + media_kind matching the
    tg:// reference / file extension, sane file_name for bytes)
    and strip dangling media refs from the rich texts."""
    if not isinstance(rich, dict):
        return rich
    files = [f for f in (rich.get("files") or [])
             if isinstance(f, dict)]
    ref_kinds = _rich_ref_kinds(
        rich.get("rich_html"), rich.get("rich_markdown"),
        rich.get("rich_blocks_html"))
    for entry in files:
        ref = entry.get("ref") or entry.get("id")
        if ref is not None:
            entry["ref"] = str(ref)
        kind = entry.get("media_kind")
        if kind in (None, "", "auto"):
            kind = ref_kinds.get(str(ref)) if ref is not None else None
        if kind in (None, "", "auto"):
            name = str(entry.get("file_path")
                       or entry.get("file_url")
                       or entry.get("file_name") or "").lower()
            name = name.split("?")[0].split("#")[0]
            kind = "document"
            for cand, exts in _RICH_KIND_EXTS.items():
                if name.endswith(exts):
                    kind = cand
                    break
        entry["media_kind"] = kind
        # Bytes with a generic name resolve as document in the
        # kernel; name them after the ref/kind so photo refs match.
        fname = entry.get("file_name")
        if entry.get("file_b64") and kind in _RICH_KIND_EXTS and (
                not fname or "." not in str(fname)
                or str(fname).lower().endswith(".bin")):
            entry["file_name"] = "%s%s" % (
                ref or "file", _RICH_KIND_EXTS[kind][0])
    rich["files"] = files
    supplied = {str(f["ref"]) for f in files if f.get("ref")}
    for key in ("rich_html", "rich_markdown", "rich_blocks_html"):
        if isinstance(rich.get(key), str):
            rich[key] = _strip_dangling_rich_refs(
                rich[key], supplied)
    return rich


def _rich_payload(html=None, text=None, kwargs=None, for_inline=False):
    kwargs = kwargs or {}
    raw_rich = kwargs.get("rich_message")
    _validate_rich_blocks(raw_rich, for_inline=for_inline)
    rich_message = _serialize_rich_message(raw_rich) \
        if raw_rich is not None else None
    files = kwargs.get("files") or kwargs.get("rich_media")
    rich_html = html or kwargs.get("rich_html") \
        or kwargs.get("rich_text")
    rich_html = _screen_payload(rich_html, kwargs)
    if isinstance(text, Screen):
        text = _screen_payload(text, kwargs)
        rich_html = rich_html or text
    rich_markdown = kwargs.get("rich_markdown") \
        or kwargs.get("markdown_text") \
        or (text if kwargs.get("rich_parse_mode") == "markdown"
            or kwargs.get("markdown") else None)
    if isinstance(rich_message, dict):
        # Prebuilt HTML/markdown variants: surface them at top level
        # too, so Rust renders even without decoding the stub.
        rich_html = rich_html or rich_message.get("html") \
            or (rich_message.get("fields") or {}).get("html")
        rich_markdown = rich_markdown or rich_message.get("markdown") \
            or (rich_message.get("fields") or {}).get("markdown")
    blocks = []
    if isinstance(rich_message, dict):
        blocks = (rich_message.get("fields") or {}).get("blocks") \
            or rich_message.get("blocks") or []
    rich_buttons = _normalize_buttons(kwargs.get("rich_buttons"))
    if rich_buttons:
        if not rich_html:
            raise ValueError(
                "rich_buttons require HTML rich_text, not rich_message")
        rich_html = rich_html + "\n" + _rich_buttons_html(rich_buttons)
    files_payload = _rich_files_payload(files)
    if isinstance(rich_message, dict):
        fields = rich_message.get("fields") or {}
        for kind, key in (("photo", "photos"), ("document", "documents")):
            for item in fields.get(key) or []:
                _name, item_fields = _stub_name_fields(item)
                media_id = item_fields.get("id")
                if media_id:
                    files_payload.append({
                        "ref": str(media_id),
                        "media_kind": kind,
                        "media_ref": {
                            "kind": kind,
                            "id": media_id,
                            "access_hash":
                                item_fields.get("access_hash") or 0,
                            "file_reference":
                                item_fields.get("file_reference") or [],
                        },
                    })
    return _normalize_rich_files({
        "rich_blocks_html": "\n".join(
            _rich_block_to_html(b) for b in blocks) or None,
        "rich_html": rich_html,
        "rich_markdown": rich_markdown,
        "rich_message": rich_message,
        "rich_blocks": blocks,
        "rich_parse_mode": kwargs.get("rich_parse_mode")
        or ("markdown" if kwargs.get("markdown") else "html"),
        "rich_buttons": rich_buttons,
        "rtl": bool(kwargs.get("rtl") or kwargs.get("rich_rtl")),
        "noautolink": bool(kwargs.get("noautolink")
                           or kwargs.get("rich_noautolink")),
        "fallback": kwargs.get("fallback", True) is not False,
        "fallback_text": kwargs.get("fallback_text"),
        "files": files_payload,
    })


def _rich_buttons_html(rows):
    """Normalized rich_buttons rows -> <tg-button-row> HTML
    (core/lib/rich_buttons.py render_rich_buttons)."""
    out = []
    for row in rows or []:
        if isinstance(row, dict):
            align = row.get("align") or "center"
            buttons = row.get("buttons") or []
        else:
            align = "center"
            buttons = row
        tags = []
        for btn in buttons:
            if not isinstance(btn, dict):
                continue
            kind = btn.get("kind") or "callback"
            style = btn.get("style")
            if kind == "callback":
                tags.append(_tg_button_tag(
                    btn.get("text") or "", "callback_data",
                    {"data": btn.get("data") or ""}, style))
            elif kind == "url":
                tags.append(_tg_button_tag(
                    btn.get("text") or "", "url",
                    {"url": btn.get("url") or ""}, style))
            elif kind == "copy":
                tags.append(_tg_button_tag(
                    btn.get("text") or "", "copy_text",
                    {"text": btn.get("copy_text") or ""}, style))
            elif kind == "switch":
                tags.append(_tg_button_tag(
                    btn.get("text") or "",
                    "switch_inline_query_current_chat"
                    if btn.get("same_peer", True)
                    else "switch_inline_query",
                    {"query": btn.get("switch_inline") or ""}, style))
            elif kind == "game":
                tags.append(_tg_button_tag(
                    btn.get("text") or "", "game", {}, style))
            else:
                tags.append(_tg_button_tag(
                    btn.get("text") or "", "disabled", {}, style))
        if tags:
            out.append('<tg-button-row align="%s">%s</tg-button-row>'
                       % (align, "".join(tags)))
    return "\n".join(out)


def _rich_files_payload(files):
    if not files:
        return []
    if isinstance(files, dict):
        items = list(files.items())
    elif isinstance(files, (list, tuple)):
        items = [(None, item) for item in files]
    else:
        items = [(None, files)]
    payload = []
    for key, item in items:
        if isinstance(item, (list, tuple)) and len(item) == 2 \
                and key is None:
            key, item = item
        if isinstance(item, dict) and any(
                item.get(k) for k in ("file_path", "file_url",
                                      "file_b64", "media_ref",
                                      "uploaded_token")):
            # Already a payload entry: keep it, just normalize.
            entry = dict(item)
        elif isinstance(item, dict) and (
                item.get("path") or item.get("url")
                or item.get("b64") or item.get("bytes")):
            entry = _media_payload(
                item.get("path") or item.get("url")
                or item.get("b64") or item.get("bytes"),
                {"file_name": item.get("file_name")
                 or item.get("name"),
                 "media_kind": item.get("media_kind")
                 or item.get("kind")})
        else:
            entry = _media_payload(item, {})
        if key is not None:
            entry["ref"] = str(key)
        elif entry.get("id") is not None and not entry.get("ref"):
            entry["ref"] = str(entry["id"])
        payload.append(entry)
    # media_kind/file_name normalization happens in
    # _normalize_rich_files once the referencing HTML is known.
    return payload



def buttons_is_empty(buttons):
    return not buttons


def _esc_html(v):
    return str(v).replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")


def _esc_attr(v):
    return _esc_html(v).replace('"', "&quot;")


_CELL_SAFE_TAGS = frozenset((
    "b", "strong", "i", "em", "u", "s", "del", "strike", "code",
    "tg-spoiler", "spoiler", "sub", "sup", "mark"))


def _sanitize_cell_html(value):
    """Table cell: module-composed safe inline fragments (tg-emoji,
    b/code/a...) pass through, everything else is escaped text, so
    a checked username cannot inject markup and composed cells do
    not show raw &lt;tg-emoji...&gt; in the rich form."""
    text = str(value)
    out = []
    pos = 0
    for match in re.finditer(r"<(/?)([a-zA-Z][a-zA-Z0-9-]*)((?:\s[^>]*)?)(/?)>", text):
        out.append(_esc_html(text[pos:match.start()]))
        pos = match.end()
        closing, name, attrs = match.group(1), match.group(2).lower(), match.group(3)
        if name in _CELL_SAFE_TAGS and not attrs.strip():
            out.append("<%s%s>" % (closing, name))
        elif name in ("tg-emoji", "emoji"):
            if closing:
                out.append("</tg-emoji>")
            else:
                id_match = re.search(
                    r"(?:emoji-id|document_id|id)\s*=\s*[\"']?(\d+)", attrs)
                if id_match:
                    out.append('<tg-emoji emoji-id="%s">' % id_match.group(1))
        elif name == "a":
            if closing:
                out.append("</a>")
            else:
                href = re.search(r"href\s*=\s*[\"']([^\"']+)[\"']", attrs)
                if href and href.group(1).startswith(
                        ("https://", "http://", "tg://")):
                    out.append('<a href="%s">' % _esc_attr(href.group(1)))
        elif name == "br":
            out.append("<br/>")
        else:
            out.append(_esc_html(match.group(0)))
    out.append(_esc_html(text[pos:]))
    return "".join(out)


class Screen:
    """Ataraxia inline screen (ataraxia.inline.screens.Screen):
    rich HTML page built with add()/table()/row(), callback taps in
    self.taps (data -> {text, callback, args, force_me, style,
    emoji_id}), toast shown on show(), footer() close keyboard."""

    def __init__(self, premium=None):
        if premium is None:
            premium = os.environ.get("RCUB_PREMIUM", "1") not in (
                "0", "false", "False", "")
        self.premium = bool(premium)
        self.taps = {}
        self.toast = None
        self.alert = False
        self.notice = None
        self._parts = []
        self._keyboard = None
        self._footer_added = False

    def add(self, part):
        if part is None:
            return self
        self._parts.append(str(part))
        return self

    def keyboard(self, keyboard):
        self._keyboard = keyboard
        self._footer_added = False
        return self

    def footer(self, close_text="Close"):
        # Working Close row (audit 11 P0): footer() alone sets
        # the keyboard, after keyboard(rows) it appends the
        # Close row instead of clobbering the rows. Returns the
        # footer rows for keyboard(rows + footer()) style; that
        # later keyboard() call wins and resets the flag.
        rows = [[{"text": close_text, "action": "close",
                  "style": "danger"}]]
        if not getattr(self, "_footer_added", False):
            if self._keyboard:
                self._keyboard = list(self._keyboard) + rows
            else:
                self._keyboard = rows
            self._footer_added = True
        return rows

    @staticmethod
    def table(rows, keys=False, **kwargs):
        out = ["<table>"]
        for row in rows or []:
            cells = list(row) if isinstance(row, (list, tuple)) else [row]
            out.append("<tr>")
            for i, cell in enumerate(cells):
                tag = "th" if keys and i == 0 else "td"
                # Safe inline fragments a module composed itself
                # (tg-emoji, b, code, a) pass through sanitized;
                # everything else is escaped, so a checked
                # username cannot inject rich HTML and composed
                # cells never show raw &lt;tg-emoji&gt;.
                cell_text = _sanitize_cell_html(cell)
                out.append("<%s>%s</%s>" % (tag, cell_text, tag))
            out.append("</tr>")
        out.append("</table>")
        return "".join(out)

    @staticmethod
    def row(*buttons, align=None, **kwargs):
        align_attr = ' align="%s"' % _esc_attr(align) if align else ""
        return "<tg-button-row%s>%s</tg-button-row>" % (
            align_attr, "".join(str(b) for b in buttons))

    # --- full ataraxia Screen surface ---
    @property
    def body(self):
        return self._parts

    @property
    def markup(self):
        return self._keyboard or []

    @property
    def source(self):
        return self.html()

    def warn(self, text):
        self.notice = str(text)
        return self.add("<blockquote>%s</blockquote>"
                        % _esc_html(text))

    def _icon_value(self, name):
        try:
            packs = get_langpacks()
        except Exception:
            packs = {}
        for locale in (getattr(_STATE, "language", None), "en", "ru"):
            section = (packs.get(locale) or {}).get("material_emoji") \
                or {}
            value = section.get(str(name))
            if value:
                return str(value)
        return ""

    def icon(self, name):
        value = self._icon_value(name)
        match = _PREMIUM_EMOJI_RE.fullmatch(value.strip()) \
            if value else None
        if match and self.premium:
            return ('<tg-emoji emoji-id="%s">%s</tg-emoji>'
                    % (match.group(1), _esc_html(match.group(2))))
        return self.fallback(name)

    def fallback(self, name):
        value = self._icon_value(name)
        match = _PREMIUM_EMOJI_RE.fullmatch(value.strip()) \
            if value else None
        return match.group(2) if match else value

    def t(self, key, default=None):
        try:
            packs = get_langpacks()
        except Exception:
            packs = {}
        for locale in (getattr(_STATE, "language", None), "en", "ru"):
            for section in (packs.get(locale) or {}).values():
                if isinstance(section, dict) and key in section \
                        and isinstance(section[key], str):
                    return section[key]
        return default if default is not None else key

    def tap(self, label, callback, *args, style="link", icon=None,
            kwargs=None, **extra):
        data = "tap_" + "".join(
            random.choice("abcdefghijklmnopqrstuvwxyz0123456789")
            for _ in range(16))
        self.taps[data] = {"text": label, "callback": callback,
                           "args": args, "kwargs": kwargs or {},
                           "_callback_data": data, "style": style,
                           **extra}
        icon_attr = (' icon="%s"' % _esc_attr(str(icon))) if icon else ""
        return ('<tg-button type="callback_data" style="%s"%s '
                'data="%s">%s</tg-button>'
                % (_esc_attr(style), icon_attr, data,
                   _esc_html(label)))

    def copy(self, label, value, icon="copy"):
        icon_attr = (' icon="%s"' % _esc_attr(str(icon))) \
            if icon and str(icon).isdigit() else ""
        return ('<tg-button type="copy_text"%s text="%s">%s</tg-button>'
                % (icon_attr, _esc_attr(str(value)[:256]),
                   _esc_html(label)))

    def badge(self, text, style=None, icon=None):
        icon_attr = (' icon="%s"' % _esc_attr(str(icon))) if icon else ""
        style_attr = (' style="%s"' % _esc_attr(style)) if style else ""
        return ('<tg-button type="disabled"%s%s>%s</tg-button>'
                % (style_attr, icon_attr, _esc_html(text)))

    @staticmethod
    def details(summary, body, open=False):
        # summary is plain text (escaped); body is rich HTML the
        # module composed (add()/table()/tap() output), as in
        # quote() below - escaping it would break the screen.
        return ("<details%s><summary>%s</summary>%s</details>"
                % (" open" if open else "", _esc_html(summary), body))

    @staticmethod
    def quote(body, expandable=False):
        return ("<blockquote%s>%s</blockquote>"
                % (" expandable" if expandable else "", body))

    @staticmethod
    def image(url):
        return '<img src="%s"/>' % _esc_attr(url)

    def key(self, label, icon=None, style=None):
        # No callback: a disabled label key, not a pressable noop.
        btn = {"text": label, "disabled": True}
        if style:
            btn["style"] = style
        if icon:
            btn["icon"] = icon
        return btn

    def button(self, label, callback, *args, style=None, icon=None,
               kwargs=None, **extra):
        btn = {"text": label, "callback": callback, "args": args,
               "kwargs": kwargs or {}, **extra}
        if style:
            btn["style"] = style
        if icon:
            btn["icon"] = icon
        return btn

    def input(self, label, handler, prompt, *args, style=None,
              icon=None, kwargs=None, **extra):
        btn = {"text": label, "input": prompt, "handler": handler,
               "args": args, "kwargs": kwargs or {}, **extra}
        if style:
            btn["style"] = style
        if icon:
            btn["icon"] = icon
        return btn

    def copy_button(self, label, value, icon="copy"):
        btn = {"text": label, "copy": str(value)[:256]}
        if icon and str(icon).isdigit():
            btn["icon"] = icon
        return btn

    @staticmethod
    def label(text):
        return {"text": text, "disabled": True}

    def back(self, callback, *args, kwargs=None):
        return {"text": "Back", "callback": callback, "args": args,
                "kwargs": kwargs or {}}

    def close(self):
        return {"text": "Close", "action": "close"}

    def pager(self, callback, page, pages, *args, kwargs=None):
        kw = dict(kwargs or {})
        pages = max(1, int(pages or 1))
        page = min(max(1, int(page or 1)), pages)
        return [
            {"text": "<", "callback": callback, "args": args,
             "kwargs": {**kw, "page": max(1, page - 1)},
             "disabled": page <= 1},
            {"text": "%s / %s" % (page, pages), "disabled": True},
            {"text": ">", "callback": callback, "args": args,
             "kwargs": {**kw, "page": min(pages, page + 1)},
             "disabled": page >= pages},
        ]

    @staticmethod
    def page(items, page, size):
        items = list(items)
        size = max(1, int(size or 1))
        pages = max(1, (len(items) + size - 1) // size)
        page = min(max(1, page), pages)
        return items[(page - 1) * size:page * size], page, pages

    def plain(self):
        return self.html(), self._keyboard or []

    def html(self):
        return "\n".join(part for part in self._parts if part)

    __str__ = html

    def register_taps(self, module_name=None, defaults=None):
        # Module ownership (audit 11 P1): taps must belong to the
        # module so unload cleans them and the persist descriptor
        # names it. Callers (form/show) rarely know it; the
        # running handler's collector / current_module does.
        if module_name is None:
            collector = _CURRENT.get()
            module_name = getattr(collector, "module_name", "") \
                or _STATE.current_module or ""
        for data, btn in list(self.taps.items()):
            callback = btn.get("callback")
            if not callable(callback):
                continue
            # tap-level security wins, form defaults (force_me/
            # always_allow of the form carrying the screen) fill
            # the rest - same resolution as ordinary buttons.
            if any(k in btn for k in ("force_me", "always_allow",
                                      "allow_user", "allow_users",
                                      "disable_security",
                                      "manual_security")):
                allow_user = btn.get("allow_user",
                                     btn.get("allow_users"))
                resolved = _resolve_allow_user(
                    allow_user, btn.get("always_allow"),
                    btn.get("disable_security"),
                    btn.get("manual_security"),
                    btn.get("force_me"), defaults)
                allow_all, allow_ids = _allow_spec(resolved)
            elif defaults:
                resolved = _resolve_allow_user(
                    None, defaults=defaults)
                if resolved is None:
                    allow_all, allow_ids = False, []
                else:
                    allow_all, allow_ids = _allow_spec(resolved)
            else:
                # No form defaults: owner-only, never allow_all.
                allow_all, allow_ids = False, []
            # is-not-None chain (PR#68): unit ttl=0 (never) must
            # not become 900; never is expires_at=None here.
            ttl = btn.get("ttl")
            if ttl is None:
                ttl = (defaults or {}).get("ttl")
            if ttl is None:
                ttl = 900
            elif ttl == 0:
                ttl = None
            _STATE.callbacks[data] = {
                "handler": callback,
                "args": tuple(btn.get("args") or ()),
                "kwargs": dict(btn.get("kwargs") or {}),
                "data": data,
                "module": module_name,
                "allow_all": allow_all,
                "allow_users": allow_ids,
                "allow_expires_at": None,
                "expires_at": time.time() + ttl if ttl is not None else None,
                "on_unload": btn.get("on_unload")
                or (defaults or {}).get("on_unload"),
                "form_id": (defaults or {}).get("form_id"),
            }
            _persist_callback("callbacks", data, _STATE.callbacks[data],
                              callback)



def _screen_payload(value, kwargs=None):
    """Screen -> rich HTML string, registering taps with the
    caller's security defaults; non-Screen passes through.
    Keyboard is stashed into kwargs["buttons"] when empty so
    edit_rich(html=Screen) keeps footer/input rows."""
    if not isinstance(value, Screen):
        return value
    kwargs = kwargs if kwargs is not None else {}
    defaults = _button_defaults_from(kwargs)
    for key in ("ttl", "form_id"):
        if key in kwargs:
            if defaults is None:
                defaults = {}
            defaults[key] = kwargs[key]
    value.register_taps(defaults=defaults)
    if buttons_is_empty(kwargs.get("buttons")) \
            and buttons_is_empty(kwargs.get("reply_markup")) \
            and value._keyboard:
        kwargs["buttons"] = value._keyboard
    return value.html()

_NAV_SESSIONS = {}
_FSM_STATES = {}


def _sanitise_text(text):
    # <tg-emoji> is preserved (MCUB-fork testing PR #67 removed the
    # strip that downgraded premium emoji to the fallback glyph);
    # only the legacy <emoji> wrapper tags are dropped.
    text = _text_of(text).replace("\x00", "")
    return re.sub(r"</?emoji(?:\s[^>]*)?>", "", text)


class _InlineProxy:
    """self.inline / self.subinline. form() accepts both dialects:
    Hikka form(text, reply_markup=...|buttons=..., message=event,
    always_allow=, force_me=, manual_security=, disable_security=,
    on_unload=, ttl=) -> InlineMessage and
    MCUB form(chat_id|event, text, buttons=..., ttl=200, fields=...,
    media=..., allow_user=...) -> (True, message), or the form_id str
    when auto_send=False. rich_form likewise with rich_* payload.
    The form travels as a handler output; Rust renders it via the
    inline bot (form_id/ttl/allow_user/media in output.form)."""

    def __init__(self):
        self._bot_username = os.environ.get(
            "RCUB_INLINE_BOT_USERNAME") or ""
        # InlineManager state modules touch directly.
        self._units = {}
        self._custom_map = {}
        self._me = None

    @property
    def bot_username(self):
        # Env wins, else kernel config inline_bot_username (Rust
        # writes it there; env-only left inline.bot None on
        # configured installs).
        if self._bot_username:
            return self._bot_username
        try:
            return str(_DB._kernel_config().get(
                "inline_bot_username") or "")
        except Exception:
            return ""

    @bot_username.setter
    def bot_username(self, value):
        self._bot_username = str(value or "")

    @property
    def init_complete(self):
        return bool(self.bot_username)

    @init_complete.setter
    def init_complete(self, value):
        self._init_complete = bool(value)

    @property
    def bot(self):
        # Always a facade object (username may be "" until Rust
        # learns it); modules/eval check `bot is not None`.

        async def _copy_message(chat_id, from_chat_id=None,
                                message_id=None, **kwargs):
            # No copy RPC kind: forward without author via
            # forward_messages (drop_author) is the closest real
            # operation; caption override is not supported there.
            if kwargs.get("caption"):
                raise NotImplementedError(
                    "bot.copy_message caption override is not "
                    "supported by RCUB RPC")
            return await _CLIENT.forward_messages(
                chat_id, message_id, from_peer=from_chat_id,
                drop_author=True)

        async def _answer_callback_query(callback_query_id=None,
                                         text=None, show_alert=False,
                                         **kwargs):
            collector = _CURRENT.get()
            if collector is None:
                raise NotImplementedError(
                    "bot.answer_callback_query outside a callback "
                    "handler has no RCUB RPC route")
            collector.add("callback_answer", text or "",
                          kwargs.get("chat_id"), alert=bool(show_alert))
            return True

        async def _answer_inline_query(inline_query_id=None,
                                       results=None, **kwargs):
            collector = _CURRENT.get()
            if collector is None:
                raise NotImplementedError(
                    "bot.answer_inline_query outside an inline "
                    "handler has no RCUB RPC route")
            for result in results or []:
                title = getattr(result, "title", None) or (
                    result.get("title") if isinstance(result, dict)
                    else "")
                text = getattr(result, "text", None) or (
                    result.get("text") if isinstance(result, dict)
                    else title)
                collector.add(
                    "inline", _text_of(text), kwargs.get("chat_id"),
                    getattr(result, "buttons", None)
                    or (result.get("buttons")
                        if isinstance(result, dict) else None),
                    form={"article": {"title": str(title or ""),
                                      "text": _text_of(text)}})
            return True

        async def _answer_guest_query(guest_query_id=None,
                                      result=None, **kwargs):
            raise NotImplementedError(
                "bot.answer_guest_query raw Bot API route is not "
                "available in RCUB; use inline.answer_guest(...)")

        async def _get_file(file_id=None, **kwargs):
            raise NotImplementedError(
                "bot.get_file is not available in RCUB RPC; use "
                "client.download_media on the message")

        async def _download_file(file_path=None, destination=None,
                                 **kwargs):
            raise NotImplementedError(
                "bot.download_file is not available in RCUB RPC; "
                "use client.download_media on the message")

        async def _invoke(request=None, *args, **kwargs):
            if request is None:
                raise NotImplementedError(
                    "bot.invoke needs a raw TL request")
            return await _CLIENT(request, *args, **kwargs)

        async def _bot_edit_message(*args, **kwargs):
            # aiogram/Hikka bot dialect: edit_message(
            # inline_message_id, text, reply_markup=...) or
            # edit_message(text=..., inline_message_id=...);
            # telethon dialect: edit_message(entity, msg, text).
            inline_id = kwargs.get("inline_message_id")
            args = list(args)
            if inline_id is None and args and \
                    _is_inline_message_id(args[0]):
                inline_id = args.pop(0)
            if inline_id is not None:
                text = kwargs.pop("text", None)
                if text is None and args:
                    # (inline_id, text) or (chat, msg, text) leftovers
                    text = args[-1] if len(args) > 1 else args[0]
                return await _edit_inline_message(
                    inline_id, text, kwargs)
            return await _CLIENT.edit_message(*args, **kwargs)

        return types.SimpleNamespace(
            username=self.bot_username, id=self.bot_id,
            send_message=_CLIENT.send_message,
            edit_message=_bot_edit_message,
            edit_message_text=_bot_edit_message,
            edit_message_reply_markup=_bot_edit_message,
            send_rich_message=_CLIENT.send_rich_message,
            edit_rich_message=_CLIENT.edit_rich_message,
            get_rich_message=_CLIENT.get_rich_message,
            send_file=_CLIENT.send_file,
            send_document=_CLIENT.send_file,
            send_photo=_CLIENT.send_file,
            send_video=_CLIENT.send_file,
            send_animation=_CLIENT.send_file,
            send_audio=_CLIENT.send_file,
            send_voice=_CLIENT.send_file,
            send_sticker=_CLIENT.send_file,
            send_media_group=_CLIENT.send_album,
            forward_message=_CLIENT.forward_messages,
            forward_messages=_CLIENT.forward_messages,
            copy_message=_copy_message,
            copy_messages=_copy_message,
            pin_chat_message=_CLIENT.pin_message,
            pin_message=_CLIENT.pin_message,
            unpin_chat_message=_CLIENT.unpin_message,
            unpin_all_chat_messages=_CLIENT.unpin_all_messages,
            answer_callback_query=_answer_callback_query,
            answer_inline_query=_answer_inline_query,
            answer_guest_query=_answer_guest_query,
            get_file=_get_file,
            download_file=_download_file,
            download=_download_file,
            invoke=_invoke,
            delete_message=_CLIENT.delete_messages,
            delete_messages=_CLIENT.delete_messages,
            get_chat=_CLIENT.get_entity,
            get_me=_CLIENT.get_me)

    async def __call__(self, event=None, query="", *args, **kwargs):
        # MCUB ModuleBase.inline(chat_id, title, fields=None,
        # buttons=None, auto_send=True, ttl=200, reply_to=None):
        # int chat_id + title means form, not an inline query.
        if isinstance(event, int) and query:
            fields = args[0] if len(args) > 0 else kwargs.pop("fields", None)
            buttons = args[1] if len(args) > 1 else kwargs.pop("buttons", None)
            if len(args) > 2:
                kwargs.setdefault("auto_send", args[2])
            if len(args) > 3:
                kwargs.setdefault("ttl", args[3])
            if len(args) > 4:
                kwargs.setdefault("reply_to", args[4])
            return await self.form(
                event, query, buttons=buttons, fields=fields, **kwargs)
        action = {"kind": "inline_query", "query": str(query or "")}
        if event is not None:
            action.update(_peer_ref_fields(event))
        result = await _rpc(action)
        return result or []

    def _form_args(self, args, kwargs, rich=False):
        """Both dialects by argument TYPES, not MCUB position only:
        Hikka form(text, message, reply_markup) / form(text, chat_id,
        markup) -> InlineMessage; MCUB form(chat_id|event, text,
        buttons) -> (True, message). Kwargs text/message/chat_id/
        buttons/reply_markup work in either dialect."""
        chat_id = kwargs.get("chat_id")
        text = kwargs.get("text")
        message = kwargs.get("message")
        if message is None:
            message = kwargs.get("event")
        buttons = kwargs.get("buttons")
        if buttons is None:
            buttons = kwargs.get("reply_markup")
        mcub_style = False
        rest = list(args)
        if rest and isinstance(rest[0], Event):
            message = rest.pop(0)
            mcub_style = True
            if rest:
                text = rest.pop(0)
            if rest and buttons is None:
                buttons = rest.pop(0)
        elif rest and isinstance(rest[0], int) \
                and not isinstance(rest[0], bool):
            chat_id = rest.pop(0)
            mcub_style = True
            if rest:
                text = rest.pop(0)
            if rest and buttons is None:
                buttons = rest.pop(0)
        elif rest:
            text = rest.pop(0)
            if rest:
                candidate = rest.pop(0)
                if isinstance(candidate, Event):
                    message = candidate
                elif isinstance(candidate, int) \
                        and not isinstance(candidate, bool):
                    chat_id = candidate
                elif buttons is None:
                    buttons = candidate
            if rest and buttons is None:
                buttons = rest.pop(0)
        if isinstance(message, int) and not isinstance(message, bool):
            if chat_id is None:
                chat_id = message
            message = None
        if isinstance(chat_id, Event):
            message, chat_id = chat_id, chat_id.chat_id
        if isinstance(message, Event) and not chat_id:
            chat_id = message.chat_id
        return mcub_style, chat_id, "" if text is None else text, \
            buttons, message

    def screen(self, premium=None):
        return Screen(premium=premium)

    async def show(self, call, screen, **kwargs):
        """Ataraxia inline.show(call, screen): edit the form in
        place to the screen, toast as callback answer. The new
        screen inherits the original form's security defaults
        (force_me/always_allow/allow_user) unless overridden."""
        defaults = _button_defaults_from(kwargs) or {}
        unit = self._units.get(getattr(call, "unit_id", None)) or {}
        form = unit.get("form") or {}
        # Same PR#68 inheritance as edit_rich (which re-derives it
        # for the keyboard and the kernel override); here it only
        # governs the screen taps registered below. Explicit
        # False/[] in kwargs win, ttl=0 (never) is kept.
        effective, _explicit = _effective_form_security(
            form, kwargs, unit.get("_security"))
        defaults.update(effective)
        defaults["form_id"] = form.get("form_id") \
            or getattr(call, "unit_id", None)
        if kwargs.get("ttl") is not None:
            defaults["ttl"] = kwargs["ttl"]
        elif form.get("ttl") is not None:
            defaults["ttl"] = form["ttl"]
        if isinstance(screen, Screen):
            screen.register_taps(defaults=defaults or None)
            html_text = screen.html()
            toast = screen.toast
            keyboard = screen._keyboard
        else:
            html_text, toast, keyboard = str(screen), None, None
        result = await call.edit_rich(
            html=html_text, buttons=keyboard, **kwargs)
        if toast:
            await call.answer(toast)
        return result

    async def form(self, *args, **kwargs):
        return await self._form(False, args, kwargs)

    async def inline_form(self, chat_id, title, fields=None,
                          buttons=None, auto_send=True, ttl=200,
                          media=None, media_type="photo",
                          reply_to=None, parse_mode="html",
                          rich_text=None, **kwargs):
        """MCUB InlineManager.inline_form: fields appended under
        title, auto_send=False returns form_id str."""
        if rich_text is not None:
            kwargs.setdefault("rich_text", rich_text)
            return await self.rich_form(
                chat_id, title, buttons=buttons, fields=fields,
                auto_send=auto_send, ttl=ttl, media=media,
                media_type=media_type, reply_to=reply_to,
                parse_mode=parse_mode, **kwargs)
        return await self.form(
            chat_id, title, buttons=buttons, fields=fields,
            auto_send=auto_send, ttl=ttl, media=media,
            media_type=media_type, reply_to=reply_to,
            parse_mode=parse_mode, **kwargs)

    def _handler_owner(self, handler):
        owner = getattr(handler, "__self__", None)
        module = getattr(owner, "name", None) or _STATE.current_module
        if not module:
            collector = _CURRENT.get()
            module = getattr(collector, "module_name", None) or None
        return module

    def register_inline_handler(self, pattern, handler):
        module = self._handler_owner(handler)
        _STATE.inline_handlers[str(pattern).lower()] = {
            "handler": handler, "module": module,
            "name": getattr(handler, "__name__", str(pattern)),
            "security": None}
        return handler

    def unregister_module_inline_handlers(self, module_name):
        for pattern in [p for p, e in _STATE.inline_handlers.items()
                        if e.get("module") == module_name]:
            _STATE.inline_handlers.pop(pattern, None)

    def register_callback_handler(self, pattern, handler):
        module = self._handler_owner(handler) or getattr(
            handler, "__module__", "callback")
        _STATE.callback_handlers.append({
            "handler": handler, "module": module,
            "pattern": pattern.decode() if isinstance(pattern, bytes)
            else str(pattern),
            "name": getattr(handler, "__name__", "callback"),
            "security": None})
        return handler

    def get_module_inline_commands(self, module_name):
        return [(cmd, getattr(entry.get("handler"), "__doc__", None))
                for cmd, entry in _STATE.inline_handlers.items()
                if entry.get("module") == module_name]

    async def inline_query_and_click(self, chat_id, query,
                                     bot_username=None,
                                     result_index=0, buttons=None,
                                     silent=False, reply_to=None,
                                     form_sms=None, **kwargs):
        """MCUB: inline query via bot and click result into chat.
        Rust transport: inline_query RPC returns results; clicking
        is emitted as a form output carrying the chosen result."""
        if isinstance(chat_id, Event):
            reply_to = reply_to or chat_id.id
            chat_id = chat_id.chat_id
        bot = bot_username or self.bot_username or None
        if not bot:
            raise ValueError("No inline bot configured")
        results = await _rpc({
            "kind": "inline_query", "query": str(query or ""),
            "chat_id": chat_id, "bot": bot,
            "result_index": result_index})
        if not results:
            return False, None
        result = results[min(result_index, len(results) - 1)] \
            if isinstance(results, list) else results
        text = ""
        if isinstance(result, dict):
            text = result.get("text") or result.get("title") or ""
        collector = _CURRENT.get()
        detached = collector is None
        if detached:
            collector = Collector()
        collector.add("inline_form", str(text), chat_id, buttons,
                      form={"inline_result": _jsonable(result),
                            "bot": bot, "query": str(query or ""),
                            "result_index": result_index,
                            "silent": bool(silent),
                            "reply_to": reply_to})
        if detached:
            _STATE.pending_outputs.extend(collector.outputs)
        return True, InlineMessage(
            text=str(text), chat_id=chat_id or 0, collector=collector)

    async def rich_form(self, *args, **kwargs):
        return await self._form(True, args, kwargs)

    async def _form(self, rich, args, kwargs):
        # Ataraxia: form("", message, rich_html=Screen, force_me=True);
        # Screen also positional / text= / reply_markup=. Taps are
        # registered below, once form security defaults are known,
        # so force_me/always_allow govern tap buttons too.
        screen_objs = []

        def take_screen(scr):
            screen_objs.append(scr)
            kwargs["rich_html"] = scr.html()
            if buttons_is_empty(kwargs.get("buttons")) \
                    and scr._keyboard:
                kwargs["buttons"] = scr._keyboard
            return True

        screen_obj = kwargs.get("rich_html") or kwargs.get("rich_text")
        if isinstance(screen_obj, Screen):
            rich = take_screen(screen_obj)
        if isinstance(kwargs.get("text"), Screen):
            rich = take_screen(kwargs.pop("text"))
        args = list(args)
        for index, arg in enumerate(args):
            if isinstance(arg, Screen):
                rich = take_screen(arg)
                args[index] = ""
        if isinstance(kwargs.get("reply_markup"), Screen):
            rich = take_screen(kwargs.pop("reply_markup"))
        # MCUB positional form(chat_id, title, fields, buttons, ...):
        # 4+ positional with int/event first is fields+buttons, and a
        # 3rd positional dict / scalar list is fields, not buttons.
        if len(args) >= 4 and isinstance(args[0], (int, Event)) \
                and not isinstance(args[0], bool) \
                and "fields" not in kwargs:
            kwargs["fields"] = args[2]
            args = [args[0], args[1], args[3]] + list(args[4:])
            for name, idx in (("auto_send", 0), ("ttl", 1),
                              ("media", 2), ("media_type", 3),
                              ("reply_to", 4), ("parse_mode", 5)):
                if len(args) > 3 + idx and name not in kwargs:
                    kwargs[name] = args[3 + idx]
            args = args[:3]
        elif len(args) == 3 and isinstance(args[0], (int, Event)) \
                and not isinstance(args[0], bool) \
                and "fields" not in kwargs and "buttons" not in kwargs:
            third = args[2]
            if isinstance(third, dict) or (
                    isinstance(third, (list, tuple)) and third
                    and all(isinstance(x, (str, int, float, bool))
                            for x in third)):
                kwargs["fields"] = third
                args = args[:2]
        mcub_style, chat_id, text, buttons, message = self._form_args(
            tuple(args), kwargs, rich)
        fields = kwargs.get("fields")
        if fields:
            lines = [_text_of(text)] if _text_of(text) else []
            if isinstance(fields, dict):
                lines += ["%s: %s" % (k, v) for k, v in fields.items()]
            elif isinstance(fields, (list, tuple)):
                lines += ["Field %s: %s" % (i, v)
                          for i, v in enumerate(fields, 1)]
            else:
                lines.append(str(fields))
            text = "\n".join(lines)
        if not chat_id:
            # Hikka: no message/chat -> False, never a detached form
            # in pending_outputs. MCUB dialect reports (False, None).
            return (False, None) if mcub_style else False
        collector = _CURRENT.get()
        if isinstance(message, Event):
            collector = message._collector
        if collector is None:
            collector = Collector()
            detached = True
        else:
            detached = False
        media = kwargs.get("media")
        media_kind = kwargs.get("media_type") or kwargs.get("media_kind")
        for alias in ("photo", "video", "audio", "voice", "sticker",
                      "gif", "animation", "document"):
            if media is None and kwargs.get(alias) is not None:
                media = kwargs[alias]
                media_kind = media_kind or alias
        form_id = "form_" + uuid.uuid4().hex[:16]
        # Rich (live) forms stream during generation: 200s expired
        # mid-answer and killed Stop/Steer/Actions. Default a day.
        ttl = kwargs.get("ttl", 86400 if rich else 200)
        if ttl is None:
            ttl = 3600
        defaults = _button_defaults_from(kwargs) or {}
        defaults["form_id"] = form_id
        defaults["ttl"] = ttl
        # Hikka default allow: the sender of the message the form
        # answers (plus always_allow), not owner-only.
        effective_allow = kwargs.get("allow_user")
        if effective_allow is None and isinstance(message, Event) \
                and message.sender_id:
            effective_allow = message.sender_id
            defaults.setdefault("allow_user", effective_allow)
        resolved_allow = _resolve_allow_user(
            effective_allow, kwargs.get("always_allow"),
            kwargs.get("disable_security"),
            kwargs.get("manual_security"), kwargs.get("force_me"))
        allow_all, allow_ids = _allow_spec(resolved_allow)
        for scr in screen_objs:
            scr.register_taps(defaults=defaults)
        # -1 is the unknown-owner force_me sentinel: sidecar buttons
        # enforce it; Rust only needs the force_me flag + known id.
        allow_ids = [i for i in allow_ids if i and i > 0]
        form = {
            "form_id": form_id,
            "ttl": ttl,
            "allow_user": "all" if allow_all else allow_ids or None,
            "always_allow": _jsonable(kwargs.get("always_allow")),
            "force_me": bool(kwargs.get("force_me")),
            "manual_security": bool(kwargs.get("manual_security")),
            "disable_security": bool(kwargs.get("disable_security")),
            "on_unload": callable(kwargs.get("on_unload")),
            "fields": _jsonable(kwargs.get("fields")),
            "auto_send": kwargs.get("auto_send", True) is not False,
            "media": (_media_payload(media[0], kwargs, media_kind)
                      if isinstance(media, (list, tuple)) and media
                      else _media_payload(media, kwargs, media_kind)
                      if media is not None else None),
            "files": [_media_payload(m, kwargs, media_kind)
                      for m in media]
            if isinstance(media, (list, tuple)) and len(media) > 1
            else None,
            "album": bool(isinstance(media, (list, tuple))
                          and len(media) > 1),
            "media_kind": media_kind,
            "reply_to": _reply_to_spec(
                kwargs.get("reply_to")
                or (message.id if isinstance(message, Event) else None),
                kwargs),
            "silent": bool(kwargs.get("silent")),
            "location": _jsonable(kwargs.get("location")),
            "mime_type": kwargs.get("mime_type"),
            "guest": bool(kwargs.get("guest")),
            "guest_query_id": kwargs.get("guest_query_id"),
            "title": kwargs.get("title"),
            "description": kwargs.get("description"),
            "show_caption_above_media": bool(
                kwargs.get("show_caption_above_media")),
            "disable_web_page_preview": kwargs.get(
                "disable_web_page_preview"),
        }
        spec = {k: kwargs[k] for k in (
            "parse_mode", "formatting_entities", "entities",
            "link_preview", "silent", "background", "invert_media",
            "schedule", "convert_emoji") if k in kwargs}
        spec["form"] = form
        spec["reply_to"] = form["reply_to"]
        spec["_button_defaults"] = defaults
        if rich:
            if kwargs.get("rich_buttons") \
                    and kwargs.get("rich_message") is not None:
                raise ValueError(
                    "rich_buttons require HTML rich_text, "
                    "not rich_message")
            spec["rich"] = _rich_payload(
                html=kwargs.get("rich_html") or kwargs.get("rich_text")
                or (text if kwargs.get("rich_parse_mode") != "markdown"
                    else None),
                text=text, kwargs=kwargs, for_inline=True)
        kind = "rich_form" if rich else "inline_form"
        live_inline_id = None
        if rich and form["auto_send"]:
            # Live rich form: kernel creates the bot form NOW and
            # returns its inline_message_id, so edit_rich during
            # the handler (streaming status, final answer) edits
            # the same form in Telegram instead of collapsing
            # into a collector output rendered after return.
            try:
                result = await _rpc({
                    "kind": "live_rich_form",
                    "form_id": form_id,
                    "chat_id": chat_id,
                    "text": _text_of(text),
                    "rich": spec.get("rich"),
                    "form": form,
                    "buttons": _normalize_buttons_with(
                        buttons, defaults),
                    "buttons_set": buttons is not None,
                })
                if isinstance(result, dict) and result.get(
                        "inline_message_id"):
                    live_inline_id = result["inline_message_id"]
            except Exception as live_err:
                print("[live_rich_form] fallback:", live_err,
                      flush=True)
                live_inline_id = None
        if live_inline_id is None:
            collector.add(kind, text, chat_id, buttons, **spec)
        if detached:
            _STATE.pending_outputs.extend(collector.outputs)
        form_message = InlineMessage(
            text=_text_of(text), chat_id=chat_id or 0,
            collector=collector, unit_id=form_id,
            inline_message_id=live_inline_id,
            sender_id=getattr(message, "sender_id", 0) or 0)
        form_message._live_form = live_inline_id is not None
        self._units[form_id] = {
            "id": form_id, "text": _text_of(text),
            "buttons": buttons, "chat": chat_id,
            "message_id": getattr(message, "id", None),
            "top_msg_id": getattr(message, "topic_id", None),
            "current_index": 0, "form": form,
            # Raw pre-resolution security state: form["allow_user"]
            # is resolved, so PR#68 edit inheritance needs the
            # original allow/flags to recompute after an explicit
            # False. Private: stripped from form snapshots.
            "_security": {
                "force_me": kwargs.get("force_me"),
                "always_allow": kwargs.get("always_allow"),
                "allow_user": effective_allow,
                "manual_security": kwargs.get("manual_security"),
                "disable_security": kwargs.get(
                    "disable_security"),
            }}
        form_message.form = _form_snapshot(
            self._units, form_id,
            getattr(message, "id", None))
        on_unload = kwargs.get("on_unload")
        if callable(on_unload):
            _STATE.form_unload[form_id] = on_unload
            form_message._on_unload = on_unload
            if form["auto_send"] and ttl:
                try:
                    asyncio.get_running_loop().create_task(
                        _form_unload_timer(form_id, ttl, form_message))
                except RuntimeError:
                    pass
        if not form["auto_send"]:
            return form_id
        return (True, form_message) if mcub_style or rich else form_message

    # -- navigation sessions (gallery/list/text) --
    def _nav_register(self, session):
        session_id = "nav_" + uuid.uuid4().hex[:16]
        session["id"] = session_id
        session["expires_at"] = time.time() + (session.get("ttl") or 900)
        _NAV_SESSIONS[session_id] = session
        for key, value in list(_NAV_SESSIONS.items()):
            if value.get("expires_at", 0) < time.time():
                _NAV_SESSIONS.pop(key, None)
        return session_id

    def _nav_buttons(self, session, page, pages):
        rows = []
        if pages > 1:
            async def _nav(call, _page=None, _sid=session["id"]):
                await self._nav_show(call, _sid, _page)

            rows.append([
                {"text": "<", "callback": _nav,
                 "args": (max(0, page - 1),)},
                {"text": "%s/%s" % (page + 1, pages),
                 "disabled": True},
                {"text": ">", "callback": _nav,
                 "args": (min(pages - 1, page + 1),)},
            ])
        custom = session.get("custom_buttons") or []
        if custom:
            if isinstance(custom, dict) or (
                    custom and not isinstance(custom[0], (list, tuple))):
                custom = [custom]
            rows.extend(custom)
        reply_markup = session.get("reply_markup")
        if reply_markup:
            if isinstance(reply_markup, dict) or (
                    reply_markup
                    and not isinstance(reply_markup[0], (list, tuple))):
                reply_markup = [reply_markup]
            rows.extend(reply_markup)
        return rows

    def _nav_page(self, session, page):
        """(text, media, media_kind, buttons) for one nav page."""
        kind = session["kind"]
        if kind == "gallery":
            rows = session["rows"]
            page = min(max(0, page), len(rows) - 1)
            item = rows[page]
            media, media_kind, caption = None, None, ""
            if isinstance(item, dict):
                for alias in ("photo", "gif", "video", "file",
                              "document", "animation", "media"):
                    if item.get(alias) is not None:
                        media, media_kind = item[alias], alias
                        break
                caption = _text_of(item.get("text") or item.get("caption")
                              or item.get("title") or "")
            else:
                media = item
            text = session.get("caption") or session.get("text") or ""
            if isinstance(text, (list, tuple)):
                # caption=[per-photo captions] dialect
                text = text[page] if page < len(text) else ""
            if callable(text):
                try:
                    text = text(page, item)
                except TypeError:
                    text = text()
            text = _text_of(text)
            if caption:
                text = (text + "\n" + caption) if text else caption
            return page, text, media, media_kind, \
                self._nav_buttons(session, page, len(rows))
        if kind == "list":
            items = session["items"]
            per_page = session.get("per_page") or 5
            pages = max(1, (len(items) + per_page - 1) // per_page)
            page = min(max(0, page), pages - 1)
            chunk = items[page * per_page:(page + 1) * per_page]
            body = "\n".join("\u2022 %s" % item for item in chunk)
            title = session.get("text") or ""
            text = (title + "\n" + body) if title else body
            return page, text, None, None, \
                self._nav_buttons(session, page, pages)
        chunks = session["chunks"]
        page = min(max(0, page), len(chunks) - 1)
        return page, chunks[page], None, None, \
            self._nav_buttons(session, page, len(chunks))

    async def _nav_show(self, call, session_id, page):
        session = _NAV_SESSIONS.get(session_id)
        if session is None or session.get("expires_at", 0) < time.time():
            await call.answer("Expired", alert=True)
            return
        page, text, media, media_kind, buttons = self._nav_page(
            session, page or 0)
        session["page"] = page
        edit_kwargs = dict(session.get("security") or {})
        if media is not None:
            edit_kwargs["file"] = media
            edit_kwargs["media"] = _media_payload(
                media, {}, media_kind)
            edit_kwargs["media_kind"] = media_kind
        await call.edit(text, buttons=buttons, **edit_kwargs)

    async def _nav_form(self, session, message, chat_id, mcub_style,
                        kwargs):
        page, text, media, media_kind, buttons = self._nav_page(
            session, 0)
        form_kwargs = {k: v for k, v in kwargs.items()
                       if k not in ("rows", "items", "strings", "media",
                                    "caption", "custom_buttons",
                                    "next_handler", "preload",
                                    "per_page", "chars_per_page",
                                    "escape_html", "text", "message",
                                    "chat_id", "reply_markup",
                                    "buttons")}
        if media is not None:
            form_kwargs["media"] = media
            form_kwargs["media_kind"] = media_kind
        if mcub_style:
            return await self.form(chat_id, text, buttons=buttons,
                                   **form_kwargs)
        return await self.form(text, message if message is not None
                               else chat_id, buttons, **form_kwargs)

    @staticmethod
    def _nav_security(kwargs):
        return {k: kwargs[k] for k in (
            "allow_user", "always_allow", "force_me",
            "manual_security", "disable_security", "on_unload")
            if k in kwargs}

    async def text(self, *args, **kwargs):
        """MCUB text(chat_id, text, chars_per_page=1000) -> (ok, msg);
        Hikka text(text, message) / text(message, text) -> msg/False.
        Long text is paginated with [<] [>] navigation."""
        chars = kwargs.pop("chars_per_page", None)
        rest = list(args)
        if rest and isinstance(rest[-1], int) \
                and not isinstance(rest[-1], bool) and len(rest) >= 3:
            chars = rest.pop()
        mcub_style, chat_id, text, buttons, message = self._form_args(
            tuple(rest), kwargs)
        if rest and isinstance(rest[0], Event):
            mcub_style = False
        text = _text_of(text)
        if not text or not chat_id:
            return (False, None) if mcub_style else False
        chars = int(chars or 1000)
        if chars <= 0:
            chars = 1000
        chunks = _html_chunks(text, chars) or [text]
        session = {"kind": "text", "chunks": chunks, "page": 0,
                   "ttl": kwargs.get("ttl") or 900,
                   "reply_markup": buttons,
                   "security": self._nav_security(kwargs)}
        self._nav_register(session)
        return await self._nav_form(session, message, chat_id,
                                    mcub_style, kwargs)

    async def gallery(self, *args, **kwargs):
        """Hikka gallery(message, text, rows) -> InlineMessage/False;
        MCUB gallery(chat_id, title, rows) -> (ok, msg). Rows are
        capped at 10; navigation edits caption+media per page.
        caption (str|callable(page,item)), custom_buttons and
        reply_markup rows are appended under the nav row;
        next_handler/preload are accepted (rows are preloaded)."""
        rows = kwargs.get("rows")
        if rows is None:
            rows = kwargs.get("items")
        if rows is None:
            rows = kwargs.get("media")
        if rows is None:
            # gallery(message=, next_handler=[urls]|callable,
            # caption=str|list|callable, custom_buttons=)
            rows = kwargs.get("next_handler")
        rest = list(args)
        # rows as the trailing list argument in either dialect
        if rows is None and rest and isinstance(rest[-1], (list, tuple)):
            rows = rest.pop()
        mcub_style, chat_id, text, buttons, message = self._form_args(
            tuple(rest), kwargs)
        if rest and isinstance(rest[0], Event):
            mcub_style = False
        if callable(rows):
            rows = rows()
            if inspect.isawaitable(rows):
                rows = await rows
        if isinstance(rows, (str, bytes)):
            rows = [rows]
        rows = list(rows or [])[:10]
        if not rows or not chat_id:
            return (False, None) if mcub_style else False
        session = {"kind": "gallery", "rows": rows, "page": 0,
                   "text": _text_of(text),
                   "caption": kwargs.get("caption"),
                   "custom_buttons": kwargs.get("custom_buttons"),
                   "reply_markup": buttons,
                   "ttl": kwargs.get("ttl") or 900,
                   "security": self._nav_security(kwargs)}
        self._nav_register(session)
        return await self._nav_form(session, message, chat_id,
                                    mcub_style, kwargs)

    async def list(self, *args, **kwargs):
        """Hikka list(message, strings, text?) / list(text, message,
        strings) / list(text=, message=, strings=) -> msg/False;
        MCUB list(chat_id, title, items) -> (ok, msg). Paginated,
        5 items per page (per_page= overrides)."""
        items = kwargs.get("strings")
        if items is None:
            items = kwargs.get("items")
        rest = list(args)
        mcub_style = bool(rest and isinstance(rest[0], int)
                          and not isinstance(rest[0], bool))
        message = kwargs.get("message") or kwargs.get("event")
        chat_id = kwargs.get("chat_id")
        text = kwargs.get("text") or ""
        buttons = kwargs.get("buttons") or kwargs.get("reply_markup")
        if rest and isinstance(rest[0], Event):
            message = rest.pop(0)
            if rest and isinstance(rest[0], (list, tuple)):
                items = rest.pop(0)
            if rest:
                text = rest.pop(0)
        elif mcub_style:
            chat_id = rest.pop(0)
            if rest:
                text = rest.pop(0)
            if rest and isinstance(rest[0], (list, tuple)):
                items = rest.pop(0)
        elif rest and isinstance(rest[0], str):
            text = rest.pop(0)
            if rest and isinstance(rest[0], (Event, int)):
                candidate = rest.pop(0)
                if isinstance(candidate, Event):
                    message = candidate
                else:
                    chat_id = candidate
            if rest and isinstance(rest[0], (list, tuple)):
                items = rest.pop(0)
        if isinstance(message, int) and not isinstance(message, bool):
            chat_id, message = chat_id or message, None
        if isinstance(message, Event) and not chat_id:
            chat_id = message.chat_id
        items = [str(item) for item in (items or [])]
        if not items or not chat_id:
            return (False, None) if mcub_style else False
        if kwargs.get("custom_buttons") is not None:
            extra = kwargs["custom_buttons"]
            buttons = (list(buttons) if isinstance(
                buttons, (list, tuple)) else []) + (
                list(extra) if isinstance(extra, (list, tuple))
                else [extra])
        session = {"kind": "list", "items": items, "page": 0,
                   "text": _text_of(text),
                   "per_page": kwargs.get("per_page") or 5,
                   "reply_markup": buttons,
                   "ttl": kwargs.get("ttl") or 900,
                   "security": self._nav_security(kwargs)}
        self._nav_register(session)
        return await self._nav_form(session, message, chat_id,
                                    mcub_style, kwargs)

    async def query(self, *args, **kwargs):
        """MCUB query(chat_id, query, bot_username, ...) clicks the
        result; Hikka query(query, user_id, offset, cache_time)
        returns raw results."""
        if len(args) >= 2 and isinstance(args[0], (int, Event)) \
                and not isinstance(args[0], bool) \
                and isinstance(args[1], str):
            return await self.inline_query_and_click(*args, **kwargs)
        query = kwargs.get("query") or ""
        user_id = kwargs.get("user_id")
        offset = kwargs.get("offset") or ""
        cache_time = kwargs.get("cache_time", 300)
        rest = list(args)
        if rest:
            query = rest.pop(0)
        if rest:
            user_id = rest.pop(0)
        if rest:
            offset = rest.pop(0)
        if rest:
            cache_time = rest.pop(0)
        result = await _rpc({
            "kind": "inline_query", "query": str(query or ""),
            "user_id": user_id, "offset": str(offset or ""),
            "cache_time": cache_time,
            "bot": kwargs.get("bot") or self.bot_username or None})
        return result or []

    async def query_gallery(self, query=None, items=None, *args,
                            **kwargs):
        """query_gallery(query, items=[{title, description,
        next_handler, caption}]) -> answer the inline query with
        one article per gallery; pressing opens via form buttons
        is approximated by the article text/caption."""
        if items is None and args:
            items = args[0]
        articles = []
        for item in items or []:
            if not isinstance(item, dict):
                continue
            articles.append({
                "title": item.get("title") or "",
                "text": item.get("caption") or item.get("title") or "",
                "description": item.get("description") or "",
                "buttons": item.get("buttons")
                or item.get("reply_markup")})
        if isinstance(query, InlineMessage):
            return await query.answer(articles)
        collector = _CURRENT.get()
        if collector is None:
            return False
        for article in articles:
            collector.add("inline", article["text"], None,
                          article["buttons"],
                          form={"article": _jsonable(article)})
        return True

    def sanitise_text(self, text):
        return _sanitise_text(text)

    sanitize_text = sanitise_text

    def build_pagination(self, callback, total_pages, unit_id=None,
                         current_page=None, **kwargs):
        # Upstream: current_page is 1-based, callback args are
        # (number - 1,), current label is "· N ·".
        if current_page is None:
            unit = self._units.get(unit_id) or {}
            current_page = int(unit.get("current_index") or 0) + 1
        rows, row = [], []
        for number in range(1, max(0, int(total_pages or 0)) + 1):
            label = "\u00b7 %s \u00b7" % number \
                if number == current_page else str(number)
            row.append({"text": label, "callback": callback,
                        "args": (number - 1,)})
            if len(row) >= 8:
                rows.append(row)
                row = []
        if row:
            rows.append(row)
        return rows

    async def check_inline_security(self, func, user=None, **kwargs):
        user_id = user if isinstance(user, int) else getattr(
            user, "id", None) or getattr(user, "sender_id", None) \
            or kwargs.get("user_id") or 0
        event = Event(text="", chat_id=kwargs.get("chat_id") or user_id,
                      sender_id=user_id,
                      outgoing=bool(kwargs.get("outgoing")))
        return await SecurityChecker(_CLIENT, _DB).check(func, event)

    def check_bot(self, username=None):
        if not username:
            return bool(self.bot_username)
        return str(username).lstrip("@").lower() == \
            self.bot_username.lstrip("@").lower()

    def set_fsm_state(self, key, value=None, **kwargs):
        _FSM_STATES[key] = value
        return value

    def get_fsm_state(self, key, default=None):
        return _FSM_STATES.get(key, default)

    ss = set_fsm_state
    gs = get_fsm_state

    @property
    def bot_id(self):
        raw = os.environ.get("RCUB_INLINE_BOT_ID")
        if raw:
            try:
                return int(raw)
            except ValueError:
                pass
        # Rust learns the bot id after sidecar spawn (inline Ready)
        # and persists it in .rcub_inline_offset as "bot_id:offset"
        # next to the db; read it back instead of reporting 0.
        try:
            path = os.path.join(
                os.path.dirname(os.path.abspath(_DB_PATH)),
                ".rcub_inline_offset")
            with open(path, encoding="utf-8") as f:
                return int(f.read().strip().split(":", 1)[0])
        except Exception:
            return 0

    def generate_markup(self, buttons=None, markup_obj=None,
                        **kwargs):
        # generate_markup(markup_obj=[[{text, callback|url,
        # style, emoji_id, action, input}]]); Hikka positional.
        # Normalization registers callback tokens downstream, so
        # the returned markup is pressable, not dead.
        if buttons is None:
            buttons = markup_obj
        if isinstance(buttons, str):
            unit = self._units.get(buttons) or {}
            buttons = unit.get("buttons")
        rows = _normalize_buttons_with(
            buttons, _button_defaults_from(kwargs))
        if not rows:
            return None
        return {"inline_keyboard": rows}

    _generate_markup = generate_markup
    process_buttons = generate_markup

    async def answer_guest(self, message, text=None, **kwargs):
        """Ataraxia answer_guest: forward photo/gif/video/title/
        description/ttl/security kwargs into form (which already
        renders media + ttl + allow rules), guest defaults open
        unless force_me/always_allow."""
        media = [kwargs.get(k) for k in ("photo", "gif", "video")]
        if sum(1 for item in media if item is not None) > 1:
            return False
        if text is None and not any(media):
            return False
        if "disable_security" not in kwargs:
            kwargs["disable_security"] = not (
                kwargs.get("force_me") or kwargs.get("always_allow"))
        kwargs.setdefault("guest", True)
        guest_query_id = getattr(message, "guest_query_id", None)
        if guest_query_id:
            kwargs.setdefault("guest_query_id", guest_query_id)
        return await self.form(text or "", message=message, **kwargs)

    async def article(self, *args, **kwargs):
        """inline.article(title, text/description, buttons=) ->
        one inline article output; returns the InlineMessage."""
        title = kwargs.get("title") or (args[0] if args else "")
        text = kwargs.get("text") or kwargs.get("description") or \
            (args[1] if len(args) > 1 else title)
        buttons = kwargs.get("buttons") or kwargs.get("reply_markup")
        collector = _CURRENT.get() or Collector()
        article = {"title": str(title or ""), "text": _text_of(text),
                   "description": kwargs.get("description") or "",
                   "buttons": buttons,
                   "url": kwargs.get("url"),
                   "thumb": _jsonable(kwargs.get("thumb"))}
        collector.add("inline", article["text"], kwargs.get("chat_id"),
                      buttons, form={"article": _jsonable(article)})
        if _CURRENT.get() is None:
            _STATE.pending_outputs.extend(collector.outputs)
        return InlineMessage(text=article["text"],
                             chat_id=kwargs.get("chat_id") or 0,
                             collector=collector)


_INLINE = _InlineProxy()


def _file_fields(file, kwargs):
    """send_file payload: path / URL / bytes / file-like / upload
    handle / existing media / InputMediaWebPage."""
    kwargs = kwargs or {}
    name = kwargs.get("file_name")
    if file is None:
        return {}
    if isinstance(file, _UploadedFile):
        return {"uploaded_token": file.token, "uploaded_id": file.id,
                "file_path": file.path,
                "file_name": name or file.name, "file_size": file.size}
    if isinstance(file, dict) and (file.get("uploaded_token")
                                   or file.get("token")):
        return {"uploaded_token": file.get("uploaded_token")
                or file.get("token"),
                "file_name": name or file.get("name")}
    if isinstance(file, _Media):
        return {"media_ref": file.to_dict(),
                "file_name": name or file.name}
    if isinstance(file, Event):
        return {"media_ref": {"chat_id": file.chat_id,
                              "message_id": file.id,
                              "kind": file.media.kind if file.media
                              else None},
                "file_name": name}
    # Telethon event.file / media wrappers:
    # objects wrapping a media_ref or chat/message handle.
    _inner = getattr(file, "_media", None)
    if _inner is not None and not isinstance(file, (str, bytes)):
        _ref = _inner.to_dict() if hasattr(_inner, "to_dict") else {}
        for _k in ("chat_id", "message_id"):
            _v = getattr(file, _k, None)
            if _v:
                _ref[_k] = _v
        if _ref:
            return {"media_ref": _ref,
                    "file_name": name or getattr(file, "file_name", None)
                    or getattr(_inner, "name", None)}
    if type(file).__name__ in ("Attachment", "_Attachment", "File"):
        _ref = {}
        for _k in ("chat_id", "message_id", "id", "kind"):
            _v = getattr(file, _k, None)
            if _v:
                _ref[_k] = _v
        _mid = getattr(file, "message_id", None) or getattr(
            file, "id", None)
        if _mid:
            _ref["message_id"] = _mid
        if _ref.get("message_id"):
            return {"media_ref": _ref,
                    "file_name": name or getattr(file, "file_name", None)
                    or getattr(file, "name", None)}
        _path = getattr(file, "path", None) or getattr(
            file, "file_path", None)
        if _path:
            file = _path
    if isinstance(file, memoryview):
        return {"file_b64": base64.b64encode(file.tobytes()).decode(),
                "file_name": name or "file.bin"}
    if isinstance(file, str) and file.startswith("rcub:"):
        _parts = file.split(":")
        # rcub:<chat>:<msg>:<kind> handle from download_media
        try:
            return {"media_ref": {"chat_id": int(_parts[1]),
                                  "message_id": int(_parts[2]),
                                  "kind": _parts[3] if len(_parts) > 3
                                  else None},
                    "file_name": name}
        except Exception:
            pass
    # Raw TL Photo/Document/MessageMedia* objects by fields
    _cls = type(file).__name__
    if _cls in ("Photo", "Document", "MessageMediaPhoto",
                "MessageMediaDocument", "PhotoSize",
                "DocumentAttributeFilename"):
        _nested = getattr(file, "photo", None) or getattr(
            file, "document", None)
        _src = _nested if _nested is not None else file
        _ref = {"kind": "photo" if "Photo" in _cls else "document"}
        for _k in ("id", "access_hash", "file_reference", "dc_id"):
            _v = getattr(_src, _k, None)
            if _v is None and hasattr(_src, "_kwargs"):
                _v = _src._kwargs.get(_k)
            if _v is not None:
                _ref[_k] = base64.b64encode(_v).decode() \
                    if isinstance(_v, (bytes, bytearray)) else _v
        if _ref.get("id"):
            return {"media_ref": _ref, "file_name": name}
    if not isinstance(file, (str, os.PathLike, bytes, bytearray)) \
            and not hasattr(file, "read") \
            and not hasattr(file, "getvalue"):
        # Unknown object: honest error instead of fake repr path
        # (modules saw file_path="_PyroPhoto(...)" silently).
        if hasattr(file, "__fspath__"):
            file = os.fspath(file)
        else:
            raise TypeError(
                "unsupported file type %s: pass path/URL/bytes/"
                "file-like/media object" % type(file).__name__)
    cls_name = type(file).__name__
    if cls_name == "InputMediaWebPage":
        return {"webpage": {
            "url": _stub_field(file, "url"),
            "optional": bool(_stub_field(file, "optional")),
            "force_large_media": bool(
                _stub_field(file, "force_large_media")),
            "force_small_media": bool(
                _stub_field(file, "force_small_media"))}}
    if cls_name in ("InputMediaPhoto", "InputMediaDocument",
                    "InputMediaPhotoExternal",
                    "InputMediaDocumentExternal",
                    "InputMediaUploadedPhoto",
                    "InputMediaUploadedDocument", "InputPhoto",
                    "InputDocument"):
        return {"media_input": _raw_value(file), "file_name": name}
    if isinstance(file, (bytes, bytearray)):
        return {"file_b64": base64.b64encode(bytes(file)).decode(),
                "file_name": name or "file.bin"}
    if hasattr(file, "getvalue"):
        return {"file_b64": base64.b64encode(file.getvalue()).decode(),
                "file_name": name or getattr(file, "name", None)
                or "file.bin"}
    if hasattr(file, "read"):
        try:
            position = file.tell()
            file.seek(0)
        except Exception:
            position = None
        data = file.read()
        if position is not None:
            try:
                file.seek(position)
            except Exception:
                pass
        if isinstance(data, str):
            data = data.encode()
        return {"file_b64": base64.b64encode(data or b"").decode(),
                "file_name": name or getattr(file, "name", None)
                or "file.bin"}
    path = str(file or "")
    if path.startswith(("http://", "https://")):
        url_name = name or urlparse(path).path.rsplit("/", 1)[-1] or None
        return {"file_url": path, "file_name": url_name}
    return {"file_path": path,
            "file_name": name or os.path.basename(path) or None}


def _serialize_attribute(attribute):
    if isinstance(attribute, dict):
        return _jsonable(attribute)
    cls_name = type(attribute).__name__
    kind = re.sub(r"^DocumentAttribute", "", cls_name).lower()
    fields = {
        "video": ("duration", "w", "h", "preload_prefix_size",
                  "video_start_ts", "video_codec", "round_message",
                  "supports_streaming", "nosound"),
        "audio": ("duration", "title", "performer", "waveform",
                  "voice"),
        "sticker": ("alt", "stickerset", "mask_coords"),
        "customemoji": ("alt", "stickerset"),
        "filename": ("file_name",),
        "imagesize": ("w", "h"),
        "animated": (),
        "hasstickers": (),
    }.get(kind.replace("_", ""), ())
    args = getattr(attribute, "_args", ()) or ()
    kwargs = getattr(attribute, "_kwargs", {}) or {}
    out = {"type": kind}
    for index, field in enumerate(fields):
        value = kwargs.get(field)
        if value is None:
            value = getattr(attribute, field, None)
        if value is None and index < len(args):
            value = args[index]
        if value is not None:
            out[field] = _raw_value(value)
    for key, value in kwargs.items():
        if key not in out:
            out[key] = _raw_value(value)
    return out


def _seconds_of(value):
    if value is None or isinstance(value, bool):
        return value
    if hasattr(value, "total_seconds"):
        return int(value.total_seconds())
    if hasattr(value, "timestamp"):
        try:
            return int(value.timestamp())
        except Exception:
            return None
    return value


def _waveform_of(value):
    if value is None:
        return None
    if isinstance(value, (bytes, bytearray)):
        return base64.b64encode(bytes(value)).decode()
    if isinstance(value, (list, tuple)):
        return list(value)
    return _jsonable(value)


def _media_payload(file, kwargs=None, media_kind=None):
    """Full media block for send_file/edit/form: file fields +
    media_kind + attributes/thumb/mime/streaming/spoiler/ttl."""
    kwargs = kwargs or {}
    payload = _file_fields(file, kwargs)
    kind = media_kind or kwargs.get("media_kind") or "auto"
    if kwargs.get("voice_note"):
        kind = "voice"
    if kwargs.get("video_note"):
        kind = "video"
    payload.update({
        "media_kind": kind,
        "force_document": bool(kwargs.get("force_document")),
        "voice_note": bool(kwargs.get("voice_note")) or kind == "voice",
        "video_note": bool(kwargs.get("video_note")),
        "supports_streaming": kwargs.get("supports_streaming"),
        "mime_type": kwargs.get("mime_type"),
        "spoiler": bool(kwargs.get("spoiler")),
        "ttl": _seconds_of(kwargs.get("ttl")),
        "duration": _seconds_of(kwargs.get("duration")),
        "waveform": _waveform_of(kwargs.get("waveform")),
        "width": kwargs.get("width") or kwargs.get("w"),
        "height": kwargs.get("height") or kwargs.get("h"),
        "title": kwargs.get("title"),
        "performer": kwargs.get("performer"),
        "alt": kwargs.get("alt"),
        "attributes": [_serialize_attribute(a)
                       for a in (kwargs.get("attributes") or [])],
    })
    thumb = kwargs.get("thumb")
    if thumb is not None:
        payload["thumb"] = _file_fields(thumb, {})
    return payload


# Raw TL field table: positional args map to TL field order for the
# requests MCUB core + Эми's modules actually call (audits 04/09).
# Rust decodes kwargs by name; unknown requests still travel with
# args/kwargs and fail honestly as RCUB_UNSUPPORTED_RAW there.
_RAW_FIELDS = {
    ("account", "CheckUsernameRequest"): ("username",),
    ("account", "UpdateUsernameRequest"): ("username",),
    ("account", "UpdateProfileRequest"): ("first_name", "last_name",
                                         "about"),
    ("account", "UpdateStatusRequest"): ("offline",),
    ("account", "UpdateNotifySettingsRequest"): ("peer", "settings"),
    ("account", "ResetNotifySettingsRequest"): (),
    ("account", "GetNotifySettingsRequest"): ("peer",),
    ("account", "GetAuthorizationsRequest"): (),
    ("account", "ResetAuthorizationRequest"): ("hash",),
    ("channels", "DeleteParticipantHistoryRequest"): ("channel",
                                                      "participant"),
    ("channels", "ReportSpamRequest"): ("channel", "participant", "id"),
    ("messages", "EditChatDefaultBannedRightsRequest"): (
        "peer", "banned_rights"),
    ("messages", "ReadMentionsRequest"): ("peer", "top_msg_id"),
    ("messages", "ReadReactionsRequest"): ("peer", "top_msg_id"),
    ("messages", "ReportSpamRequest"): ("peer",),
    ("bots", "CheckUsernameRequest"): ("username", "additional"),
    ("channels", "CheckUsernameRequest"): ("channel", "username"),
    ("channels", "UpdateUsernameRequest"): ("channel", "username"),
    ("channels", "CreateChannelRequest"): (
        "title", "about", "broadcast", "megagroup", "for_import",
        "geo_point", "address", "ttl_period", "forum"),
    ("channels", "DeleteChannelRequest"): ("channel",),
    ("channels", "InviteToChannelRequest"): ("channel", "users"),
    ("channels", "JoinChannelRequest"): ("channel",),
    ("channels", "LeaveChannelRequest"): ("channel",),
    ("channels", "EditTitleRequest"): ("channel", "title"),
    ("channels", "EditPhotoRequest"): ("channel", "photo"),
    ("channels", "EditAdminRequest"): ("channel", "user_id",
                                       "admin_rights", "rank"),
    ("channels", "EditBannedRequest"): ("channel", "participant",
                                        "banned_rights"),
    ("channels", "GetParticipantRequest"): ("channel", "participant"),
    ("channels", "GetParticipantsRequest"): ("channel", "filter",
                                             "offset", "limit", "hash"),
    ("channels", "GetFullChannelRequest"): ("channel",),
    ("channels", "ToggleAntiSpamRequest"): ("channel", "enabled"),
    ("channels", "DeleteHistoryRequest"): ("channel", "max_id",
                                           "for_everyone"),
    ("contacts", "ResolveUsernameRequest"): ("username",),
    ("contacts", "ResolvePhoneRequest"): ("phone",),
    ("contacts", "BlockRequest"): ("id", "my_stories_from"),
    ("contacts", "UnblockRequest"): ("id", "my_stories_from"),
    ("contacts", "SearchRequest"): ("q", "limit"),
    ("contacts", "DeleteContactsRequest"): ("id",),
    ("contacts", "GetBlockedRequest"): ("offset", "limit",
                                        "my_stories_from"),
    ("folders", "EditPeerFoldersRequest"): ("folder_peers",),
    ("messages", "CreateChatRequest"): ("users", "title", "ttl_period"),
    ("messages", "AddChatUserRequest"): ("chat_id", "user_id", "fwd_limit"),
    ("messages", "DeleteChatUserRequest"): ("chat_id", "user_id",
                                            "revoke_history"),
    ("messages", "ExportChatInviteRequest"): (
        "peer", "legacy_revoke_permanent", "request_needed",
        "expire_date", "usage_limit", "title"),
    ("messages", "CheckChatInviteRequest"): ("hash",),
    ("messages", "ImportChatInviteRequest"): ("hash",),
    ("messages", "GetStickerSetRequest"): ("stickerset", "hash"),
    ("messages", "GetCustomEmojiDocumentsRequest"): ("document_id",),
    ("messages", "SendReactionRequest"): ("peer", "msg_id", "reaction",
                                          "big", "add_to_recent"),
    ("messages", "GetFullChatRequest"): ("chat_id",),
    ("messages", "GetDiscussionMessageRequest"): ("peer", "msg_id"),
    ("messages", "GetHistoryRequest"): (
        "peer", "offset_id", "offset_date", "add_offset", "limit",
        "max_id", "min_id", "hash"),
    ("messages", "GetDialogsRequest"): (
        "offset_date", "offset_id", "offset_peer", "limit", "hash",
        "exclude_pinned", "folder_id"),
    ("messages", "GetCommonChatsRequest"): ("user_id", "max_id",
                                            "limit"),
    ("messages", "SendMessageRequest"): (
        "peer", "message", "no_webpage", "silent", "background",
        "clear_draft", "reply_to", "random_id", "reply_markup",
        "entities", "schedule_date", "send_as", "noforwards",
        "update_stickersets_order", "invert_media", "quick_reply_shortcut"),
    ("messages", "SendMediaRequest"): (
        "peer", "media", "message", "silent", "background", "clear_draft",
        "reply_to", "random_id", "reply_markup", "entities",
        "schedule_date", "send_as", "noforwards", "invert_media"),
    ("messages", "UploadMediaRequest"): ("peer", "media",
                                        "business_connection_id"),
    ("messages", "EditMessageRequest"): (
        "peer", "id", "no_webpage", "message", "media", "reply_markup",
        "entities", "schedule_date", "invert_media"),
    ("messages", "DeleteMessagesRequest"): ("id", "revoke"),
    ("messages", "DeleteHistoryRequest"): ("peer", "max_id", "just_clear",
                                           "revoke"),
    ("messages", "UnpinAllMessagesRequest"): ("peer", "top_msg_id"),
    ("messages", "UpdatePinnedMessageRequest"): ("peer", "id", "silent",
                                                 "unpin", "pm_oneside"),
    ("messages", "SetHistoryTTLRequest"): ("peer", "period"),
    ("messages", "CreateForumTopicRequest"): (
        "peer", "title", "icon_color", "icon_emoji_id", "random_id",
        "send_as"),
    ("messages", "EditForumTopicRequest"): (
        "peer", "topic_id", "title", "icon_emoji_id", "closed", "hidden"),
    ("messages", "GetForumTopicsRequest"): (
        "peer", "q", "offset_date", "offset_id", "offset_topic", "limit"),
    ("messages", "GetForumTopicsByIDRequest"): ("peer", "topics"),
    ("messages", "EditChatTitleRequest"): ("chat_id", "title"),
    ("messages", "EditChatAboutRequest"): ("peer", "about"),
    ("messages", "EditChatAdminRequest"): ("chat_id", "user_id",
                                           "is_admin"),
    ("messages", "EditChatPhotoRequest"): ("chat_id", "photo"),
    ("messages", "GetBotCallbackAnswerRequest"): (
        "peer", "msg_id", "data", "password"),
    ("messages", "SetBotCallbackAnswerRequest"): (
        "query_id", "message", "alert", "url", "cache_time"),
    ("messages", "EditInlineBotMessageRequest"): (
        "id", "no_webpage", "message", "media", "reply_markup",
        "entities", "invert_media", "rich_message"),
    ("messages", "ToggleDialogPinRequest"): ("peer", "pinned"),
    ("messages", "ReadHistoryRequest"): ("peer", "max_id"),
    ("messages", "GetMessagesViewsRequest"): ("peer", "id",
                                              "increment"),
    ("messages", "ForwardMessagesRequest"): (
        "from_peer", "id", "to_peer", "silent", "background",
        "with_my_score", "drop_author", "drop_media_captions",
        "random_id", "schedule_date", "send_as", "noforwards"),
    ("users", "GetSavedMusicRequest"): ("id", "offset", "limit",
                                         "hash"),
    ("users", "GetFullUserRequest"): ("id",),
    ("users", "GetUsersRequest"): ("id",),
    ("photos", "UploadProfilePhotoRequest"): ("file", "video",
                                              "video_start_ts", "bot"),
    ("photos", "DeletePhotosRequest"): ("id",),
    ("photos", "GetUserPhotosRequest"): ("user_id", "offset", "max_id",
                                         "limit"),
    ("help", "GetConfigRequest"): (),
    ("stickers", "GetStickerSetRequest"): ("stickerset", "hash"),
    ("functions", "PingRequest"): ("ping_id",),
}

_TL_TYPE_FIELDS = {
    "ChatAdminRights": ChatAdminRights._fields,
    "ChatBannedRights": ChatBannedRights._fields,
    "InputPeerNotifySettings": (
        "show_previews", "silent", "mute_until", "ios_sound",
        "android_sound", "other_sound", "stories_muted",
        "stories_hide_sender", "stories_ios_sound",
        "stories_android_sound", "stories_other_sound"),
    "ReactionEmoji": ("emoticon",),
    "ReactionCustomEmoji": ("document_id",),
    "ReactionPaid": (),
    "InputStickerSetId": ("id", "access_hash"),
    "InputStickerSetShortName": ("short_name",),
    "InputStickerSetAnimatedEmoji": (),
    "InputStickerSetDice": ("emoticon",),
    "InputFolderPeer": ("peer", "folder_id"),
    "InputChannel": ("channel_id", "access_hash"),
    "InputChannelEmpty": (),
    "InputUser": ("user_id", "access_hash"),
    "InputUserSelf": (),
    "InputPeerUser": ("user_id", "access_hash"),
    "InputPeerChat": ("chat_id",),
    "InputPeerChannel": ("channel_id", "access_hash"),
    "InputPeerSelf": (),
    "InputPeerEmpty": (),
    "InputNotifyPeer": ("peer",),
    "InputNotifyUsers": (),
    "InputNotifyChats": (),
    "InputMediaWebPage": ("url", "optional", "force_large_media",
                          "force_small_media"),
    "InputMediaPhoto": ("id", "spoiler", "ttl_seconds"),
    "InputMediaDocument": ("id", "spoiler", "ttl_seconds", "query"),
    "InputMediaPhotoExternal": ("url", "spoiler", "ttl_seconds"),
    "InputMediaDocumentExternal": ("url", "spoiler", "ttl_seconds"),
    "InputMediaUploadedPhoto": ("file", "stickers", "spoiler",
                                "ttl_seconds"),
    "InputMediaUploadedDocument": (
        "file", "mime_type", "attributes", "thumb", "stickers",
        "force_file", "spoiler", "ttl_seconds", "nosound_video"),
    "InputPhoto": ("id", "access_hash", "file_reference"),
    "InputDocument": ("id", "access_hash", "file_reference"),
    "InputFile": ("id", "parts", "name", "md5_checksum"),
    "InputFileBig": ("id", "parts", "name"),
    "InputWebDocument": ("url", "size", "mime_type", "attributes"),
    "InputChatUploadedPhoto": ("file", "video", "video_start_ts",
                               "video_emoji_markup"),
    "InputChatPhoto": ("id",),
    "InputReplyToMessage": (
        "reply_to_msg_id", "reply_to_peer_id", "quote_text",
        "quote_entities", "quote_offset", "reply_to_top_id"),
    "InputReplyToMonoForum": ("monoforum_peer_id",),
    "DocumentAttributeFilename": ("file_name",),
    "DocumentAttributeSticker": ("alt", "stickerset", "mask_coords"),
    "DocumentAttributeVideo": ("duration", "w", "h", "round_message",
                               "supports_streaming", "nosound"),
    "DocumentAttributeAudio": ("duration", "title", "performer",
                               "voice", "waveform"),
    "DocumentAttributeImageSize": ("w", "h"),
    "DocumentAttributeAnimated": (),
    "Poll": ("id", "question", "answers", "closed", "public_voters",
             "multiple_choice", "quiz", "close_period", "close_date"),
    "PollAnswer": ("text", "option"),
    "InputMediaPoll": ("poll", "correct_answers", "solution",
                       "solution_entities"),
    "KeyboardButtonSwitchInline": ("text", "query", "same_peer"),
    "ChannelParticipantsAdmins": (),
    "ChannelParticipantsBots": (),
    "ChannelParticipantsBanned": ("q",),
    "ChannelParticipantsKicked": ("q",),
    "ChannelParticipantsRecent": (),
    "ChannelParticipantsSearch": ("q",),
    "ChannelParticipantsContacts": ("q",),
    "ChannelParticipantsMentions": ("q", "top_msg_id"),
    # Rich page (inputRichMessage / pageBlock* / richText*): positional
    # args map to TL field order, nested blocks/texts serialize
    # recursively through _raw_value.
    "InputRichMessage": ("rtl", "noautolink", "blocks", "photos",
                         "documents", "users"),
    "InputRichMessageHTML": ("rtl", "noautolink", "html", "files"),
    "InputRichMessageMarkdown": ("rtl", "noautolink", "markdown",
                                 "files"),
    "InputRichFilePhoto": ("id", "photo"),
    "InputRichFileDocument": ("id", "document"),
    "RichMessage": ("rtl", "noautolink", "blocks", "photos",
                    "documents", "users"),
    "PageBlockUnsupported": (),
    "PageBlockTitle": ("text",),
    "PageBlockSubtitle": ("text",),
    "PageBlockAuthorDate": ("author", "published_date"),
    "PageBlockHeader": ("text",),
    "PageBlockSubheader": ("text",),
    "PageBlockParagraph": ("text",),
    "PageBlockPreformatted": ("text", "language"),
    "PageBlockFooter": ("text",),
    "PageBlockDivider": (),
    "PageBlockAnchor": ("name",),
    "PageBlockList": ("items",),
    "PageBlockBlockquote": ("text", "caption"),
    "PageBlockBlockquoteBlocks": ("blocks", "caption", "collapsed"),
    "PageBlockPullquote": ("text", "caption"),
    "PageBlockPhoto": ("photo_id", "caption", "url", "webpage_id",
                       "spoiler"),
    "PageBlockVideo": ("video_id", "caption", "spoiler"),
    "PageBlockCover": ("cover",),
    "PageBlockEmbed": ("url", "html", "poster_photo_id", "caption",
                       "full_width", "allow_scrolling", "w", "h"),
    "PageBlockEmbedPost": ("url", "webpage_id", "author_photo_id",
                           "author", "date", "blocks", "caption"),
    "PageBlockCollage": ("items", "caption"),
    "PageBlockSlideshow": ("items", "caption"),
    "PageBlockChannel": ("channel",),
    "PageBlockAudio": ("audio_id", "caption"),
    "PageBlockDocument": ("document_id", "caption", "spoiler"),
    "PageBlockKicker": ("text",),
    "PageBlockTable": ("title", "rows", "bordered", "striped"),
    "PageBlockOrderedList": ("items",),
    "PageBlockDetails": ("blocks", "title", "open"),
    "PageBlockRelatedArticles": ("title", "articles"),
    "PageBlockMap": ("geo", "zoom", "w", "h", "caption"),
    "InputPageBlockMap": ("geo", "zoom", "w", "h", "caption"),
    "PageBlockHeading1": ("text",),
    "PageBlockHeading2": ("text",),
    "PageBlockHeading3": ("text",),
    "PageBlockHeading4": ("text",),
    "PageBlockHeading5": ("text",),
    "PageBlockHeading6": ("text",),
    "PageBlockMath": ("source",),
    "PageBlockThinking": ("text",),
    "PageBlockButtonRow": ("align_left", "align_center",
                           "align_right", "buttons"),
    "PageButton": ("text", "type", "style"),
    "RichButtonStyle": ("bg_primary", "bg_danger", "bg_success",
                        "bg_link"),
    "PageCaption": ("text", "credit"),
    "PageListItemText": ("text", "checkbox", "checked"),
    "PageListItemBlocks": ("blocks", "checkbox", "checked"),
    "PageListOrderedItemText": ("num", "text", "checkbox", "checked"),
    "PageListOrderedItemBlocks": ("num", "blocks", "checkbox",
                                  "checked"),
    "PageTableRow": ("cells",),
    "PageTableCell": ("text", "header", "align_center", "align_right",
                      "valign_middle", "valign_bottom", "colspan",
                      "rowspan"),
    "PageRelatedArticle": ("url", "webpage_id", "title", "description",
                           "photo_id", "author", "published_date"),
    "TextEmpty": (),
    "TextPlain": ("text",),
    "TextBold": ("text",),
    "TextItalic": ("text",),
    "TextUnderline": ("text",),
    "TextStrike": ("text",),
    "TextFixed": ("text",),
    "TextSpoiler": ("text",),
    "TextMarked": ("text",),
    "TextSubscript": ("text",),
    "TextSuperscript": ("text",),
    "TextConcat": ("texts",),
    "TextUrl": ("text", "url", "webpage_id"),
    "TextEmail": ("text", "email"),
    "TextPhone": ("text", "phone"),
    "TextAnchor": ("text", "name"),
    "TextMentionName": ("text", "user_id"),
    "TextCustomEmoji": ("document_id", "alt"),
    "TextImage": ("document_id", "w", "h"),
    "TextMath": ("source",),
    "TextButton": ("text", "type", "style"),
    "GeoPoint": ("long", "lat", "access_hash", "accuracy_radius"),
    "InputGeoPoint": ("lat", "long", "accuracy_radius"),
}


def _raw_namespace(module):
    parts = str(module or "").split(".")
    if "functions" in parts:
        index = parts.index("functions")
        if index + 1 < len(parts):
            return parts[index + 1]
    return parts[-1] if parts else ""


def _stub_fields_dict(value):
    """Stub/real TLObject -> {field: raw_value} by field table."""
    cls_name = type(value).__name__
    namespace = _raw_namespace(type(value).__module__) \
        if ".functions" in type(value).__module__ else None
    fields = _tl_fields_for(cls_name, namespace) \
        or getattr(type(value), "_fields", ()) or ()
    args = getattr(value, "_args", ()) or ()
    kwargs = getattr(value, "_kwargs", {}) or {}
    own = vars(value)
    out = {}
    for index, field in enumerate(fields):
        if field in own and field not in ("_args", "_kwargs"):
            # Mutations after construction are the truth.
            out[field] = _raw_value(own[field])
        elif field in kwargs:
            out[field] = _raw_value(kwargs[field])
        elif index < len(args):
            out[field] = _raw_value(args[index])
        elif field in own and own[field] is not None:
            # __dict__ only: _Stub.__getattr__ invents a stub for any
            # missing attribute, which must not serialize as a field.
            out[field] = _raw_value(own[field])
        elif "_args" not in own \
                and getattr(value, field, None) is not None:
            out[field] = _raw_value(getattr(value, field))
    for key, item in kwargs.items():
        if key not in out:
            out[key] = _raw_value(item)
    if not out and not args and not kwargs:
        for key, item in vars(value).items():
            if not key.startswith("_"):
                out[key] = _raw_value(item)
    return out


def _raw_value(value):
    if value is None or isinstance(value, (bool, int, float, str)):
        return value
    if isinstance(value, (bytes, bytearray)):
        return {"__bytes_b64__": base64.b64encode(bytes(value)).decode()}
    if isinstance(value, Entity):
        return {"__entity__": value.chat_id,
                "access_hash": value.access_hash, "kind": value.kind}
    if isinstance(value, Dialog):
        return {"__entity__": value.id, "kind": value.entity.kind}
    if isinstance(value, (PeerUser, PeerChat, PeerChannel)):
        return {"__entity__": _chat_id_from_ref(value)}
    if isinstance(value, (InputPeerUser, InputPeerChat, InputPeerChannel)):
        return {"__entity__": _chat_id_from_ref(value),
                "access_hash": getattr(value, "access_hash", None),
                "kind": value.kind,
                "__stub__": type(value).__name__}
    if isinstance(value, Event):
        return {"__message__": value.id, "chat_id": value.chat_id}
    if isinstance(value, _UploadedFile):
        return {"__uploaded__": value.token, "uploaded_token": value.token,
                "id": value.id, "name": value.name, "path": value.path}
    if isinstance(value, _Media):
        return {"__media__": value.to_dict()}
    if isinstance(value, _MessageEntity):
        return {"__stub__": type(value).__name__,
                "fields": value.to_dict()}
    if isinstance(value, (ChatAdminRights, ChatBannedRights)):
        return {"__stub__": type(value).__name__,
                "fields": value.to_dict()}
    if isinstance(value, (list, tuple, set)):
        return [_raw_value(v) for v in value]
    if isinstance(value, dict):
        return {str(k): _raw_value(v) for k, v in value.items()}
    if isinstance(value, (datetime.datetime, datetime.date)):
        return _schedule_value(value) if isinstance(
            value, datetime.datetime) else value.isoformat()
    if isinstance(value, pathlib.PurePath):
        return str(value)
    cls_name = type(value).__name__
    if isinstance(value, _TLObject) \
            or cls_name in _TL_TYPE_FIELDS or cls_name in _ENTITY_FIELDS \
            or hasattr(value, "_args") or hasattr(value, "_kwargs") \
            or "telethon" in type(value).__module__ \
            or "herokutl" in type(value).__module__ \
            or "hikkatl" in type(value).__module__ \
            or "ataraxiatl" in type(value).__module__:
        return {"__stub__": cls_name,
                "module": type(value).__module__,
                "args": [_raw_value(a)
                         for a in getattr(value, "_args", ()) or ()],
                "kwargs": {k: _raw_value(v) for k, v in
                           (getattr(value, "_kwargs", {}) or {}).items()},
                "fields": _stub_fields_dict(value)}
    return _jsonable(value)


def _raw_request_payload(request):
    """client(Request(...)) -> RPC action with positional args mapped
    to TL field names (kwargs win), namespace parsed exactly."""
    name = type(request).__name__
    module = type(request).__module__
    namespace = _raw_namespace(module)
    args = list(getattr(request, "_args", ()) or ())
    kwargs = dict(getattr(request, "_kwargs", {}) or {})
    if not args and not kwargs:
        # Real Telethon TLObject: fields are named attributes.
        fields = _tl_fields_for(name, namespace)
        for field in fields:
            if getattr(request, field, None) is not None:
                kwargs[field] = getattr(request, field)
        if not kwargs:
            kwargs = {k: v for k, v in vars(request).items()
                      if not k.startswith("_")}
    merged = {}
    fields = _tl_fields_for(name, namespace)
    for index, field in enumerate(fields):
        if index < len(args):
            merged[field] = args[index]
    merged.update(kwargs)
    for _k, _v in vars(request).items():
        if not _k.startswith("_"):
            merged[_k] = _v
    return {
        "kind": "raw",
        "request": name,
        "module": module,
        "namespace": namespace,
        "args": [_raw_value(a) for a in args],
        "kwargs": {k: _raw_value(v) for k, v in merged.items()},
        "fields": list(fields),
    }


def _participant_from_result(value):
    """channels participant dict -> namespace with real rights
    objects (ChatAdminRights/ChatBannedRights), like Telethon."""
    if not isinstance(value, dict):
        return value
    fields = {}
    for key, item in value.items():
        if key == "admin_rights" and isinstance(item, dict):
            fields[key] = ChatAdminRights.from_value(item)
        elif key == "banned_rights" and isinstance(item, dict):
            fields[key] = ChatBannedRights.from_value(item)
        elif key == "peer" and isinstance(item, dict):
            peer_cls = {"PeerUser": PeerUser, "PeerChat": PeerChat,
                        "PeerChannel": PeerChannel}.get(
                            item.get("type"), PeerUser)
            fields[key] = peer_cls(item.get("id") or 0)
        elif isinstance(item, (dict, list)):
            fields[key] = _raw_result(item)
        else:
            fields[key] = item
    return types.SimpleNamespace(**fields)


def _raw_result(result):
    """Wrap a raw-TL RPC result in Telethon-shaped objects: chats/
    users -> Entity, messages -> Event, documents -> Document,
    nested dicts -> namespace with __tl_type__."""
    if isinstance(result, list):
        return [_raw_result(item) for item in result]
    if not isinstance(result, dict):
        return result
    if result.get("__entity__") is not None or (
            result.get("chat_id") is not None
            and result.get("kind") in ("user", "chat", "channel")
            and "id" in result):
        return Entity.from_dict(result)
    fields = {}
    for key, value in result.items():
        if key in ("__raw__",):
            continue
        if key == "__type__":
            fields["__tl_type__"] = value
        elif key == "peer" and isinstance(value, dict):
            peer_cls = {"PeerUser": PeerUser, "PeerChat": PeerChat,
                        "PeerChannel": PeerChannel}.get(
                            value.get("type"), PeerUser)
            fields[key] = peer_cls(value.get("id") or 0)
        elif key in ("users", "chats") and isinstance(value, list):
            fields[key] = [Entity.from_dict(v) if isinstance(v, dict)
                           else v for v in value]
        elif key == "messages":
            fields[key] = _messages_from_result(value)
        elif key == "documents" and isinstance(value, list):
            fields[key] = [
                Document(v, v.get("kind") or "document")
                if isinstance(v, dict) else v for v in value]
        elif key == "photos" and isinstance(value, list):
            fields[key] = [
                Photo(v, "photo") if isinstance(v, dict) else v
                for v in value]
        elif key in ("document", "sticker", "photo", "video",
                     "music") and isinstance(value, dict):
            fields[key] = _media_from_value(value) \
                if key in ("photo", "video") else Document(
                    value, value.get("kind") or "document")
        elif key == "media" and isinstance(value, dict):
            fields[key] = _message_media_from_value(value)
        elif key in ("user", "chat", "channel") \
                and isinstance(value, dict):
            fields[key] = Entity.from_dict(value)
        elif key in ("my_results", "results") \
                and isinstance(value, list):
            fields[key] = [
                {"PeerUser": PeerUser, "PeerChat": PeerChat,
                 "PeerChannel": PeerChannel}.get(
                     v.get("type"), PeerUser)(v.get("id") or 0)
                if isinstance(v, dict) else v for v in value]
        elif key == "participants" and isinstance(value, list):
            fields[key] = [_participant_from_result(v)
                           for v in value]
        elif key == "participant" and isinstance(value, dict):
            fields[key] = _participant_from_result(value)
        elif isinstance(value, (dict, list)):
            fields[key] = _raw_result(value)
        else:
            fields[key] = value
    type_name = result.get("__type__") or result.get("__stub__")
    if type_name:
        cls = _tl_type_class(str(type_name))
        if cls is not Event:
            obj = cls(**{k: v for k, v in fields.items()
                         if k != "__tl_type__"})
            obj.__tl_type__ = str(type_name)
            return obj
    return types.SimpleNamespace(**fields)


# --------------------------------------------------------------------------
# MCUB contract foundations (audit_full/07 P0): real exception classes
# (except CallInsecure must work), core.lib.types markers for
# isinstance, core.lib.rich_buttons port, core.lib.time.cache.TTLCache,
# core_inline.handlers.InlineHandlers. Missing MCUB API must fail at
# import time, never as a truthy stub.
# --------------------------------------------------------------------------

class CallInsecure(Exception):
    """Raised when a module attempts to access protected core
    internals (core.lib.utils.exceptions.CallInsecure)."""

    def __init__(self, name, module_name=None):
        self.name = name
        self.module_name = module_name
        if module_name:
            message = ("Module '%s' attempted insecure access to '%s'"
                       % (module_name, name))
        else:
            message = "Insecure access to protected core attribute '%s'" % name
        super().__init__(message)


class CommandConflictError(Exception):
    def __init__(self, message, conflict_type=None, command=None):
        super().__init__(message)
        self.conflict_type = conflict_type
        self.command = command


class McubTelethonError(Exception):
    pass


class _KernelType:
    """core.lib.types.Kernel marker: isinstance(kernel, Kernel)."""


class _ClientType:
    """core.lib.types.Client marker: isinstance(client, Client)."""


class _RegisterType:
    """core.lib.types.Register marker."""


_RICH_BUTTON_STYLES = frozenset({"primary", "danger", "success", "link"})
_RICH_BUTTON_ALIGNMENTS = frozenset({"left", "center", "right"})
_RICH_BUTTON_ATTRS = {
    "callback_data": frozenset({"data", "requires-password"}),
    "url": frozenset({"url"}),
    "web_app": frozenset({"url"}),
    "switch_inline_query": frozenset({"query"}),
    "switch_inline_query_current_chat": frozenset({"query"}),
    "copy_text": frozenset({"text"}),
    "disabled": frozenset(),
    "game": frozenset(),
}


class RichCallbackButton:
    __slots__ = ("text", "token", "style")

    def __init__(self, text, token, style=None):
        self.text = text
        self.token = token
        self.style = style

    def __eq__(self, other):
        return (type(other) is RichCallbackButton
                and (self.text, self.token, self.style)
                == (other.text, other.token, other.style))

    def __repr__(self):
        return "RichCallbackButton(%r, %r, style=%r)" % (
            self.text, self.token, self.style)


class RichPageButton:
    __slots__ = ("text", "type", "attrs", "style")

    def __init__(self, text, type, attrs=None, style=None):
        self.text = text
        self.type = type
        self.attrs = attrs
        self.style = style

    def __eq__(self, other):
        return (type(other) is RichPageButton
                and (self.text, self.type, self.attrs, self.style)
                == (other.text, other.type, other.attrs, other.style))

    def __repr__(self):
        return "RichPageButton(%r, %r, attrs=%r, style=%r)" % (
            self.text, self.type, self.attrs, self.style)


class RichButtonRow:
    __slots__ = ("buttons", "align")

    def __init__(self, buttons, align="center"):
        self.buttons = tuple(buttons)
        self.align = align

    def __eq__(self, other):
        return (type(other) is RichButtonRow
                and self.buttons == other.buttons
                and self.align == other.align)

    def __repr__(self):
        return "RichButtonRow(%r, align=%r)" % (self.buttons, self.align)


def validate_rich_button(text, token, style=None):
    if not isinstance(text, str) or not text:
        raise ValueError("rich button text must be a non-empty string")
    if not isinstance(token, str) or not 1 <= len(token.encode("utf-8")) <= 64:
        raise ValueError("rich callback token must be 1..64 UTF-8 bytes")
    if style is not None and style not in _RICH_BUTTON_STYLES:
        raise ValueError(
            "rich button style must be one of: primary, danger, success, link")


def _render_rich_button_tag(button_type, text, attrs, style):
    style_attr = ' style="%s"' % _html.escape(style, quote=True) if style else ""
    attrs_html = "".join(
        ' %s="%s"' % (name, _html.escape(value, quote=True))
        for name, value in attrs.items())
    return '<tg-button type="%s"%s%s>%s</tg-button>' % (
        _html.escape(button_type, quote=True), attrs_html, style_attr,
        _html.escape(text, quote=True))


def render_rich_button(button):
    validate_rich_button(button.text, button.token, button.style)
    return _render_rich_button_tag(
        "callback_data", button.text, {"data": button.token}, button.style)


def validate_rich_page_button(button):
    validate_rich_button(button.text, "x", button.style)
    if button.type not in _RICH_BUTTON_ATTRS:
        raise ValueError(
            "unsupported rich page-button type: %s" % button.type)
    attrs = button.attrs or {}
    if not isinstance(attrs, dict) or set(attrs) - _RICH_BUTTON_ATTRS[button.type]:
        raise ValueError(
            "invalid attributes for rich page-button type: %s" % button.type)
    for name, value in attrs.items():
        if not isinstance(value, str):
            raise TypeError(
                "rich page-button attribute %s must be a string" % name)
    if button.type in ("url", "web_app"):
        if not attrs.get("url", "").startswith(("https://", "tg://")):
            raise ValueError("rich page-button URL must use https:// or tg://")
    if button.type == "callback_data":
        validate_rich_button(button.text, attrs.get("data", ""), button.style)


def render_rich_page_button(button):
    validate_rich_page_button(button)
    return _render_rich_button_tag(
        button.type, button.text, button.attrs or {}, button.style)


def normalize_rich_buttons(rich_buttons):
    """Normalize rich callback specs into validated page-button rows
    (port of core/lib/rich_buttons.py)."""
    if isinstance(rich_buttons, RichButtonRow):
        rows = [rich_buttons]
    elif isinstance(rich_buttons, (list, tuple)):
        if not rich_buttons:
            raise ValueError("rich_buttons cannot be empty")
        if all(isinstance(b, (RichCallbackButton, RichPageButton))
               for b in rich_buttons):
            rows = [RichButtonRow(tuple(rich_buttons))]
        else:
            rows = list(rich_buttons)
    else:
        raise TypeError("rich_buttons must be rich button specs or rows")
    normalized = []
    for row in rows:
        if isinstance(row, RichButtonRow):
            buttons, align = row.buttons, row.align
        elif isinstance(row, (list, tuple)):
            buttons, align = tuple(row), "center"
        else:
            raise TypeError("rich_buttons accepts only Button.rich.inline specs")
        if not buttons:
            raise ValueError("rich button rows cannot be empty")
        if len(buttons) > 8:
            raise ValueError("rich button rows support at most 8 buttons")
        if align not in _RICH_BUTTON_ALIGNMENTS:
            raise ValueError("rich button row align must be left, center or right")
        if not all(isinstance(b, (RichCallbackButton, RichPageButton))
                   for b in buttons):
            raise TypeError("rich_buttons accepts only Button.rich.inline specs")
        for button in buttons:
            if isinstance(button, RichCallbackButton):
                validate_rich_button(button.text, button.token, button.style)
            else:
                validate_rich_page_button(button)
        normalized.append(RichButtonRow(tuple(buttons), align=align))
    return normalized


def render_rich_buttons(rows):
    return "\n".join(
        '<tg-button-row align="%s">%s</tg-button-row>' % (
            _html.escape(row.align, quote=True),
            "".join(render_rich_button(b)
                    if isinstance(b, RichCallbackButton)
                    else render_rich_page_button(b) for b in row.buttons))
        for row in rows)


def append_rich_buttons(html, rich_buttons):
    if not isinstance(html, str):
        raise TypeError("rich_text must be a string when rich_buttons are used")
    return "%s\n%s" % (html, render_rich_buttons(
        normalize_rich_buttons(rich_buttons)))


class TTLCache:
    """core.lib.time.cache.TTLCache: bounded cache, lazy expiry."""

    def __init__(self, max_size=1000, ttl=300):
        self._max_size = max(1, int(max_size))
        self._ttl = ttl
        self._data = {}
        self._expires = {}

    def set(self, key, value, ttl=None):
        self._cleanup_expired()
        if key not in self._data and len(self._data) >= self._max_size:
            oldest = next(iter(self._data))
            self._data.pop(oldest, None)
            self._expires.pop(oldest, None)
        self._data[key] = value
        effective = self._ttl if ttl is None else ttl
        if effective:
            self._expires[key] = time.time() + float(effective)
        else:
            self._expires.pop(key, None)

    def get(self, key, default=None):
        exp = self._expires.get(key)
        if exp is not None and time.time() >= exp:
            self.delete(key)
            return default
        return self._data.get(key, default)

    def delete(self, key):
        self._expires.pop(key, None)
        self._data.pop(key, None)

    remove = delete

    def clear(self):
        self._data.clear()
        self._expires.clear()

    def size(self):
        self._cleanup_expired()
        return len(self._data)

    def _cleanup_expired(self):
        now = time.time()
        for key in [k for k, exp in self._expires.items() if now >= exp]:
            self.delete(key)

    def __contains__(self, key):
        return self.get(key, _UNSET) is not _UNSET

    def __len__(self):
        return self.size()


class InlineHandlers:
    """core_inline.handlers.InlineHandlers (form lookup slice).

    The original resolves rich-edit targets through
    kernel.cache.get(form_id); forms themselves are owned by Rust in
    RCUB, so only the lookup/registration surface is real here.
    Anything else raises AttributeError instead of stubbing."""

    BTN_URL_PREFIX = "tg://btn/"

    def __init__(self, kernel=None, bot_client=None):
        self.kernel = kernel
        self.bot_client = bot_client

    def _cache(self):
        kernel = self.kernel
        cache = getattr(kernel, "cache", None)
        if cache is None:
            cache = _KERNEL.cache
        return cache

    def get_inline_form(self, form_id):
        return self._cache().get(form_id)

    def register_inline_form(self, form_id, form_data, ttl=200):
        self._cache().set(form_id, form_data, ttl=ttl)
        return form_id

    store_inline_form = register_inline_form




def _inline_id_obj(dc_id, msg_id, access_hash, owner_id=None):
    types_mod = sys.modules.get("telethon.tl.types")
    name = ("InputBotInlineMessageID64" if owner_id is not None
            else "InputBotInlineMessageID")
    cls = getattr(types_mod, name, None) if types_mod else None
    fields = {"dc_id": dc_id, "id": msg_id, "access_hash": access_hash}
    if owner_id is not None:
        fields["owner_id"] = owner_id
    if cls is not None:
        try:
            return cls(**fields)
        except Exception:
            pass
    obj = types.SimpleNamespace(**fields)
    obj.__tl_type__ = name
    return obj


def _decode_bot_api_inline_message_id(value):
    """Bot API inline_message_id: urlsafe-base64 of
    struct "<iiiq" (dc_id, message_id, peer_id, access_hash)."""
    try:
        import struct
        raw = base64.urlsafe_b64decode(
            value + "=" * (-len(value) % 4))
        if len(raw) != 20:
            return None
        dc_id, msg_id, peer_id, access_hash = struct.unpack(
            "<iiiq", raw)
    except Exception:
        return None
    return _inline_id_obj(dc_id, msg_id, access_hash,
                          owner_id=peer_id)


def _normalize_inline_message_id(value):
    """core.lib.types.inline_message._normalize_inline_message_id:
    "dc:id:hash" -> InputBotInlineMessageID, "dc:owner:id:hash" ->
    InputBotInlineMessageID64, Bot API base64 -> 64-bit variant."""
    if value is None or not isinstance(value, str):
        return value
    parts = value.split(":")
    if len(parts) in (3, 4):
        try:
            numbers = [int(part) for part in parts]
        except ValueError:
            numbers = None
        if numbers is not None:
            if len(numbers) == 3:
                dc_id, msg_id, access_hash = numbers
                return _inline_id_obj(dc_id, msg_id, access_hash)
            dc_id, owner_id, msg_id, access_hash = numbers
            return _inline_id_obj(dc_id, msg_id, access_hash,
                                  owner_id=owner_id)
    return _decode_bot_api_inline_message_id(value) or value


def _serialize_inline_message_id(value):
    if value is None or isinstance(value, str):
        return value
    dc_id = getattr(value, "dc_id", None)
    msg_id = getattr(value, "id", None)
    access_hash = getattr(value, "access_hash", None)
    if dc_id is None or msg_id is None or access_hash is None:
        return value
    owner_id = getattr(value, "owner_id", None)
    if owner_id is not None:
        return "%s:%s:%s:%s" % (dc_id, owner_id, msg_id, access_hash)
    return "%s:%s:%s" % (dc_id, msg_id, access_hash)


def is_inline_message_id(value):
    return type(value).__name__ in (
        "InputBotInlineMessageID", "InputBotInlineMessageID64",
        "InputBotInlineMessageIDOld") or getattr(
            value, "__tl_type__", None) in (
                "InputBotInlineMessageID",
                "InputBotInlineMessageID64")

class _ClientProxy(_ClientType):
    """Telethon-shaped client backed by Rust RPC: every call executes on
    the real grammers client in main.rs and returns real ids/entities/
    messages. Unknown methods raise NotImplementedError instead of
    faking success with Entity(0)."""

    def __init__(self):
        self._warned = set()

    @property
    def tg_id(self):
        return _STATE.owner_id or 0

    @property
    def dispatcher(self):
        # ataraxia modules reach security via
        # client.dispatcher.security; it must be the SAME manager
        # object allmodules.security exposes, not a fresh checker
        # whose rules/sgroups would diverge.
        ns = getattr(_STATE, "dispatcher_ns", None)
        if ns is None:
            ns = types.SimpleNamespace()
            _STATE.dispatcher_ns = ns
        ns.security = _shared_security()
        ns.loader = globals().get("_ALLMODULES")
        ns.client = self
        return ns

    @property
    def loader(self):
        return globals().get("_ALLMODULES")

    @property
    def parse_mode(self):
        return _STATE.client_parse_mode

    @parse_mode.setter
    def parse_mode(self, value):
        _STATE.client_parse_mode = _parse_mode_value(
            {"parse_mode": value})

    def set_parse_mode(self, value):
        self.parse_mode = value
        return _STATE.client_parse_mode

    @property
    def convert_emoji(self):
        return _STATE.convert_emoji

    @convert_emoji.setter
    def convert_emoji(self, value):
        _STATE.convert_emoji = bool(value) if value is not None else None

    def _collector(self):
        return _CURRENT.get()

    async def send_message(self, entity, message="", *args, **kwargs):
        if args and not message:
            message = args[0]
        text = message or kwargs.get("caption") or ""
        file = kwargs.get("file")
        if file is not None:
            return await self.send_file(
                entity, file, caption=text, **{
                    k: v for k, v in kwargs.items()
                    if k not in ("file", "caption")})
        if not _strip_html(_text_of(text)).strip():
            # MESSAGE_EMPTY guard (FHeta lolicmd sends empty text):
            # no file here (handled above). With buttons Telegram
            # still needs text -> placeholder; without -> no-op.
            if kwargs.get("buttons") or kwargs.get("reply_markup"):
                text = "\u2026"
            else:
                return Event(text="",
                             chat_id=_chat_id_from_ref(entity) or 0,
                             collector=self._collector())
        spec = _msg_spec(text, kwargs)
        result = await _rpc({
            "kind": "send_message", **_peer_ref_fields(entity),
            **spec,
            "buttons": _normalize_buttons(
                kwargs.get("buttons") or kwargs.get("reply_markup")),
            "buttons_set": kwargs.get("buttons") is not None
            or kwargs.get("reply_markup") is not None,
        })
        sent = _event_from_dict(result, self._collector())
        return sent or Event(text=_text_of(text),
                             chat_id=_chat_id_from_ref(entity) or 0,
                             collector=self._collector())

    async def send_album(self, entity, files, caption="",
                         **kwargs):
        return await self.send_file(
            entity, list(files), caption=caption, **kwargs)

    async def safe_send_message(self, entity, message="",
                                *args, **kwargs):
        # Telethon safe_send_message: split overlong text.
        text = _text_of(message or (args[0] if args else ""))
        if len(text) <= 4096:
            return await self.send_message(
                entity, text, **kwargs)
        sent = None
        for start in range(0, len(text), 4096):
            sent = await self.send_message(
                entity, text[start:start + 4096], **kwargs)
        return sent

    async def edit_message(self, entity, message=None, text=None,
                           *args, **kwargs):
        inline_id = kwargs.get("inline_message_id")
        if inline_id is None and _is_inline_message_id(entity):
            inline_id = entity
            entity = 0
        if inline_id is not None:
            if text is None:
                text = message if isinstance(message, str) else (
                    args[0] if args else kwargs.get("caption"))
            return await _edit_inline_message(
                inline_id, text, kwargs)
        if isinstance(entity, Event) and message is None:
            entity, message = entity.chat_id, entity
        if text is None and isinstance(message, str):
            text, message = message, None
        if text is None and args:
            text = args[0]
        keep_text = False
        if text is None:
            text = kwargs.get("caption")
            if text is None:
                keep_text = True
                text = message.text if isinstance(message, Event) else ""
        message_id = message.id if isinstance(message, Event) else message
        spec = _msg_spec(text, kwargs)
        action = {
            "kind": "edit_message", **_peer_ref_fields(entity),
            "message_id": int(message_id or 0), **spec,
            "keep_text": keep_text,
            "buttons": _normalize_buttons(
                kwargs.get("buttons") or kwargs.get("reply_markup")),
            "buttons_set": kwargs.get("buttons") is not None
            or kwargs.get("reply_markup") is not None,
        }
        if kwargs.get("file") is not None:
            action["file"] = _media_payload(kwargs["file"], kwargs)
            action.update(action["file"])
        result = await _rpc(action)
        return _event_from_dict(result, self._collector()) or Event(
            text=_text_of(text), chat_id=_chat_id_from_ref(entity) or 0,
            message_id=int(message_id or 0), collector=self._collector())

    async def send_rich_message(self, entity, html=None, text=None,
                                **kwargs):
        rich = _rich_payload(html=html, text=text, kwargs=kwargs)
        spec = _msg_spec(html or text or "", kwargs)
        result = await _rpc({
            "kind": "send_rich_message", **_peer_ref_fields(entity),
            **spec, "rich": rich,
            "buttons": _normalize_buttons(
                kwargs.get("buttons") or kwargs.get("rich_buttons")),
        })
        return _event_from_dict(result, self._collector()) or Event(
            text=str(text or ""), chat_id=_chat_id_from_ref(entity) or 0,
            collector=self._collector())

    async def edit_rich_message(self, entity, message=None, html=None,
                                text=None, **kwargs):
        if isinstance(entity, Event) and message is None:
            entity, message = entity.chat_id, entity
        message_id = message.id if isinstance(message, Event) else message
        rich = _rich_payload(html=html, text=text, kwargs=kwargs)
        result = await _rpc({
            "kind": "edit_rich_message", **_peer_ref_fields(entity),
            "message_id": int(message_id or 0),
            "inline_message_id": kwargs.get("inline_message_id"),
            "rich": rich,
            "buttons": _normalize_buttons(
                kwargs.get("buttons") or kwargs.get("rich_buttons")),
            "buttons_set": kwargs.get("buttons_set", True),
            "link_preview": kwargs.get("link_preview", True) is not False,
        })
        return _event_from_dict(result, self._collector()) or Event(
            text=str(text or ""), chat_id=_chat_id_from_ref(entity) or 0,
            message_id=int(message_id or 0), collector=self._collector())

    async def get_rich_message(self, entity, message_id=None, **kwargs):
        result = await _rpc({
            "kind": "get_rich_message", **_peer_ref_fields(entity),
            "message_id": int(message_id or kwargs.get("id") or 0)})
        if isinstance(result, dict) and (
                result.get("rich_message") is not None
                or result.get("blocks") is not None):
            return _rich_from_value(
                result.get("rich_message") or result)
        return _raw_result(result)

    async def get_me(self):
        try:
            me = Entity.from_dict(await _rpc({"kind": "get_me"}))
            if me.id:
                _STATE.owner_id = me.id
            return me
        except Exception:
            return Entity(_STATE.owner_id or 0, first_name="me")

    async def get_entity(self, entity, *args, **kwargs):
        if isinstance(entity, (list, tuple)):
            return [await self.get_entity(item) for item in entity]
        if isinstance(entity, Entity) and entity.id \
                and (entity.username or entity.title
                     or entity.first_name):
            return entity
        if isinstance(entity, str) and entity in ("me", "self"):
            return await self.get_me()
        chat_id = _chat_id_from_ref(entity)
        if chat_id and chat_id in _STATE.entity_cache \
                and not kwargs.get("force"):
            cached = _STATE.entity_cache[chat_id]
            if cached.username or cached.title or cached.first_name:
                return cached
        fields = _peer_ref_fields(entity)
        if "invalid_entity" in fields:
            raise _cannot_find(entity)
        result = await _rpc({"kind": "get_entity", **fields})
        resolved = Entity.from_dict(result)
        if not resolved.id:
            raise _cannot_find(entity)
        return resolved

    async def get_input_entity(self, entity, *args, **kwargs):
        if isinstance(entity, (InputPeerUser, InputPeerChat,
                               InputPeerChannel)):
            return entity
        resolved = await self.get_entity(entity)
        return resolved.input_entity

    async def get_peer_id(self, entity, *args, **kwargs):
        chat_id = _chat_id_from_ref(entity)
        if chat_id:
            return chat_id
        return (await self.get_entity(entity)).chat_id

    async def get_messages(self, entity, *args, **kwargs):
        """Telethon get_messages: TotalList with .total; limit=0 is a
        count-only query (empty list, real total), filter/search/
        from_user/min_id/max_id/offset_date/reply_to go to the server
        (messages.search / getReplies), not a local substring scan."""
        ids = kwargs.get("ids")
        if ids is not None:
            single = isinstance(ids, int)
            result = await _rpc({
                "kind": "get_messages", **_peer_ref_fields(entity),
                "message_ids": [ids] if single else list(ids)})
            messages = _messages_from_result(result, self._collector())
            if single:
                return messages[0] if messages else None
            total = result.get("total") if isinstance(result, dict) \
                else None
            return TotalList(messages, total)
        if "limit" in kwargs:
            limit = kwargs.get("limit")
        elif args:
            limit = args[0]
        else:
            limit = 1
        # Telethon: limit=None means "all" (sidecar cap 1000/page RPC;
        # Rust paginates), limit=0 means count only.
        result = await _rpc({
            "kind": "iter_messages", **_peer_ref_fields(entity),
            "limit": None if limit is None else int(limit),
            "offset_id": int(kwargs.get("offset_id") or 0),
            "offset_date": _schedule_value(kwargs.get("offset_date")),
            "min_id": int(kwargs.get("min_id") or 0),
            "max_id": int(kwargs.get("max_id") or 0),
            "search": kwargs.get("search"),
            "filter": _filter_name(kwargs.get("filter")),
            "from_user": _peer_ref_fields(kwargs["from_user"])
            if kwargs.get("from_user") is not None else None,
            "reply_to": kwargs.get("reply_to"),
            "reverse": bool(kwargs.get("reverse"))})
        messages = _messages_from_result(result, self._collector())
        total = result.get("total") if isinstance(result, dict) else None
        return TotalList(messages, total)

    def iter_messages(self, entity, *args, **kwargs):
        if "limit" not in kwargs and not args:
            kwargs["limit"] = None
        return _AsyncIter(
            lambda: self.get_messages(entity, *args, **kwargs))

    async def get_dialogs(self, *args, **kwargs):
        limit = kwargs.get("limit")
        if limit is None and args:
            limit = args[0]
        result = await _rpc({
            "kind": "iter_dialogs",
            "limit": int(limit) if limit else 1000,
            "folder": kwargs.get("folder"),
            "folder_id": kwargs.get("folder_id"),
            "archived": kwargs.get("archived"),
            "offset_date": _schedule_value(kwargs.get("offset_date")),
            "offset_id": kwargs.get("offset_id"),
            "ignore_pinned": bool(kwargs.get("ignore_pinned"))})
        if isinstance(result, dict):
            items = result.get("dialogs") or result.get("items") or []
            total = result.get("total")
        else:
            items, total = result or [], None
        return TotalList([Dialog(d) for d in items], total)

    def iter_dialogs(self, *args, **kwargs):
        return _AsyncIter(lambda: self.get_dialogs(*args, **kwargs))

    async def get_participants(self, entity, *args, **kwargs):
        limit = kwargs.get("limit")
        if limit is None and args:
            limit = args[0]
        filter_value = kwargs.get("filter")
        filter_name = None
        if filter_value is not None:
            filter_name = filter_value if isinstance(filter_value, str) \
                else type(filter_value).__name__
        result = await _rpc({
            "kind": "iter_participants", **_peer_ref_fields(entity),
            "limit": int(limit) if limit else 1000,
            "search": kwargs.get("search"),
            "filter": filter_name,
            "aggressive": bool(kwargs.get("aggressive"))})
        if isinstance(result, dict):
            items = result.get("participants") or result.get("items") or []
            total = result.get("total")
        else:
            items, total = result or [], None
        participants = []
        for item in items:
            if isinstance(item, dict) and isinstance(
                    item.get("user"), dict):
                user = Entity.from_dict(item["user"])
                participant = item.get("participant") or {}
                user.participant = types.SimpleNamespace(
                    **participant) if isinstance(participant, dict) \
                    else participant
                user.is_creator = bool(
                    isinstance(participant, dict)
                    and participant.get("type") == "creator")
                user.is_admin = bool(
                    user.is_creator or isinstance(participant, dict)
                    and participant.get("type") == "admin")
            else:
                user = Entity.from_dict(item)
            participants.append(user)
        return TotalList(participants, total)

    def iter_participants(self, entity, *args, **kwargs):
        return _AsyncIter(
            lambda: self.get_participants(entity, *args, **kwargs))

    async def get_stories(self, entity, *args, **kwargs):
        """ataraxiatl get_stories: active (default), pinned=True,
        archived=True, or ids=[...]; TotalList[StoryItem|Skipped]."""
        ids = kwargs.get("ids")
        limit = kwargs.get("limit")
        if limit is None and args:
            limit = args[0]
        result = await _rpc({
            "kind": "get_stories", **_peer_ref_fields(entity),
            "limit": int(limit) if limit else None,
            "archived": bool(kwargs.get("archived")),
            "pinned": bool(kwargs.get("pinned")),
            "ids": [int(i) for i in ids] if ids else None})
        items = result.get("stories") if isinstance(result, dict) \
            else result
        stories = [_tl_value_from_dict(v) if isinstance(v, dict)
                   else v for v in (items or [])]
        total = result.get("total") if isinstance(result, dict) \
            else None
        return TotalList(stories, total)

    def iter_stories(self, entity, *args, **kwargs):
        return _AsyncIter(
            lambda: self.get_stories(entity, *args, **kwargs))

    async def get_saved_gifts(self, entity, *args, **kwargs):
        limit = kwargs.get("limit")
        if limit is None and args:
            limit = args[0]
        result = await _rpc({
            "kind": "get_saved_gifts", **_peer_ref_fields(entity),
            "limit": int(limit) if limit else None})
        items = result.get("gifts") if isinstance(result, dict) \
            else result
        gifts = [_tl_value_from_dict(v) if isinstance(v, dict)
                 else v for v in (items or [])]
        total = result.get("total") if isinstance(result, dict) \
            else None
        return TotalList(gifts, total)

    def iter_saved_gifts(self, entity, *args, **kwargs):
        return _AsyncIter(
            lambda: self.get_saved_gifts(entity, *args, **kwargs))

    async def get_permissions(self, entity, user=None, **kwargs):
        if user is None:
            user = kwargs.get("participant") or "me"
        result = await _rpc({
            "kind": "get_permissions", **_peer_ref_fields(entity),
            "user": _peer_ref_fields(user)
            if not isinstance(user, int) else {"chat_id": user},
            "user_id": _chat_id_from_ref(user)})
        if not isinstance(result, dict):
            raise RPCError("get_permissions: empty result")
        return ParticipantPermissions(result)

    async def edit_admin(self, entity, user, is_admin=True, title=None,
                         **kwargs):
        rights = kwargs.pop("admin_rights", None)
        if rights is None and kwargs:
            rights = {k: v for k, v in kwargs.items()
                      if k in ChatAdminRights._fields}
        return bool(await _rpc({
            "kind": "edit_admin", **_peer_ref_fields(entity),
            "user": _peer_ref_fields(user)
            if not isinstance(user, int) else {"chat_id": user},
            "user_id": _chat_id_from_ref(user),
            "is_admin": bool(is_admin), "title": title,
            "rank": title,
            "admin_rights": ChatAdminRights.from_value(rights).to_dict()
            if rights is not None else None}))

    async def edit_permissions(self, entity, user, until_date=None,
                               **kwargs):
        rights = kwargs.pop("banned_rights", None)
        if rights is None:
            # Telethon edit_permissions kwargs are *allowed* flags:
            # send_messages=False bans sending.
            rights = {}
            for key, value in kwargs.items():
                if key in ChatBannedRights._fields and key != "until_date":
                    rights[key] = not value if isinstance(value, bool) \
                        else value
        if until_date is not None:
            rights = dict(rights)
            rights["until_date"] = _schedule_value(until_date) \
                if not isinstance(until_date, int) else until_date
        return bool(await _rpc({
            "kind": "edit_permissions", **_peer_ref_fields(entity),
            "user": _peer_ref_fields(user)
            if not isinstance(user, int) else {"chat_id": user},
            "user_id": _chat_id_from_ref(user),
            "banned_rights": ChatBannedRights.from_value(rights).to_dict(),
            "until_date": rights.get("until_date")}))

    async def kick_participant(self, entity, user, **kwargs):
        return bool(await _rpc({
            "kind": "kick_participant", **_peer_ref_fields(entity),
            "user": _peer_ref_fields(user)
            if not isinstance(user, int) else {"chat_id": user},
            "user_id": _chat_id_from_ref(user)}))

    async def send_file(self, entity, file=None, *args, **kwargs):
        return await self._send_file_kind(entity, file, "auto",
                                          args, kwargs)

    async def _send_file_kind(self, entity, file, media_kind, args,
                              kwargs):
        kwargs = dict(kwargs)
        if file is None and args:
            file, args = args[0], args[1:]
        caption = kwargs.get("caption")
        if caption is None and args:
            caption = args[0]
        if caption is None:
            caption = kwargs.get("message") or ""
        if media_kind == "document":
            kwargs.setdefault("force_document", True)
        if media_kind == "voice":
            kwargs.setdefault("voice_note", True)
        spec = _msg_spec(caption, kwargs)
        if isinstance(file, (list, tuple)):
            captions = caption if isinstance(
                caption, (list, tuple)) else None
            if captions is not None:
                caption = captions[0] if captions else ""
                spec = _msg_spec(caption, kwargs)
            per_file_kwargs = {
                k: v for k, v in kwargs.items()
                if k not in ("file_name", "thumb", "attributes",
                             "duration", "width", "height", "title",
                             "performer")}
            files = []
            for index, item in enumerate(file):
                payload = _media_payload(item, per_file_kwargs,
                                         media_kind)
                if captions is not None and index < len(captions):
                    cap_spec = _msg_spec(captions[index], kwargs)
                    payload["caption_html"] = cap_spec["html"]
                    payload["caption_text"] = cap_spec["text"]
                    payload["caption_entities"] = cap_spec["entities"]
                files.append(payload)
            result = await _rpc({
                "kind": "send_file", **_peer_ref_fields(entity),
                "files": files, "album": True,
                "media_kind": media_kind,
                "caption_html": spec["html"], **spec,
                "buttons": _normalize_buttons(
                    kwargs.get("buttons")
                    or kwargs.get("reply_markup")),
                "buttons_set": kwargs.get("buttons") is not None
                or kwargs.get("reply_markup") is not None,
            })
            messages = _messages_from_result(result, self._collector())
            return messages or [Event(
                text=_text_of(caption),
                chat_id=_chat_id_from_ref(entity) or 0,
                collector=self._collector())]
        payload = _media_payload(file, kwargs, media_kind)
        result = await _rpc({
            "kind": "send_file", **_peer_ref_fields(entity),
            **payload, "caption_html": spec["html"], **spec,
            "buttons": _normalize_buttons(
                kwargs.get("buttons") or kwargs.get("reply_markup")),
            "buttons_set": kwargs.get("buttons") is not None
            or kwargs.get("reply_markup") is not None,
        })
        sent = _event_from_dict(result, self._collector())
        return sent or Event(text=_text_of(caption),
                             chat_id=_chat_id_from_ref(entity) or 0,
                             collector=self._collector())

    async def send_photo(self, entity, file=None, *args, **kwargs):
        return await self._send_file_kind(entity, file, "photo",
                                          args, kwargs)

    async def send_document(self, entity, file=None, *args, **kwargs):
        return await self._send_file_kind(entity, file, "document",
                                          args, kwargs)

    async def send_video(self, entity, file=None, *args, **kwargs):
        return await self._send_file_kind(entity, file, "video",
                                          args, kwargs)

    async def send_audio(self, entity, file=None, *args, **kwargs):
        return await self._send_file_kind(entity, file, "audio",
                                          args, kwargs)

    async def send_voice(self, entity, file=None, *args, **kwargs):
        return await self._send_file_kind(entity, file, "voice",
                                          args, kwargs)

    async def send_sticker(self, entity, file=None, *args, **kwargs):
        return await self._send_file_kind(entity, file, "sticker",
                                          args, kwargs)

    async def send_gif(self, entity, file=None, *args, **kwargs):
        return await self._send_file_kind(entity, file, "gif",
                                          args, kwargs)

    async def send_animation(self, entity, file=None, *args, **kwargs):
        return await self._send_file_kind(entity, file, "animation",
                                          args, kwargs)

    async def delete_messages(self, entity, message_ids=None, **kwargs):
        single = isinstance(message_ids, (int, Event))
        if single:
            message_ids = [message_ids]
        ids = [m.id if isinstance(m, Event) else int(m)
               for m in (message_ids or [])]
        result = await _rpc({
            "kind": "delete_messages", **_peer_ref_fields(entity),
            "message_ids": ids,
            "revoke": kwargs.get("revoke", True) is not False})
        if isinstance(result, list):
            return [types.SimpleNamespace(**item)
                    if isinstance(item, dict) else item
                    for item in result]
        return [types.SimpleNamespace(pts_count=1 if result else 0)
                for _ in ids]

    async def delete_dialog(self, entity, **kwargs):
        return bool(await _rpc({
            "kind": "delete_dialog", **_peer_ref_fields(entity),
            "revoke": kwargs.get("revoke", True) is not False}))

    async def pin_message(self, entity, message=None, **kwargs):
        message_id = message.id if isinstance(message, Event) else message
        return bool(await _rpc({
            "kind": "pin_message", **_peer_ref_fields(entity),
            "message_id": int(message_id or 0),
            "notify": bool(kwargs.get("notify")),
            "pm_oneside": bool(kwargs.get("pm_oneside"))}))

    async def unpin_message(self, entity, message=None, **kwargs):
        message_id = message.id if isinstance(message, Event) else message
        return bool(await _rpc({
            "kind": "unpin_message", **_peer_ref_fields(entity),
            "message_id": int(message_id or 0)}))

    async def unpin_all_messages(self, entity, **kwargs):
        return bool(await _rpc({
            "kind": "unpin_all_messages", **_peer_ref_fields(entity)}))

    async def forward_messages(self, entity, messages=None, from_peer=None,
                               **kwargs):
        single = isinstance(messages, (int, Event))
        if single:
            messages = [messages]
        ids = [m.id if isinstance(m, Event) else int(m)
               for m in (messages or [])]
        from_fields = _peer_ref_fields(from_peer) \
            if from_peer is not None else {}
        result = await _rpc({
            "kind": "forward_messages", **_peer_ref_fields(entity),
            "from_chat_id": from_fields.get("chat_id"),
            "from_username": from_fields.get("username"),
            "message_ids": ids,
            "drop_author": bool(kwargs.get("drop_author")),
            "drop_media_captions": bool(
                kwargs.get("drop_media_captions")),
            "silent": bool(kwargs.get("silent")),
            "background": bool(kwargs.get("background")),
            "schedule": _schedule_value(kwargs.get("schedule")),
            "noforwards": bool(kwargs.get("noforwards")),
            "comment_to": kwargs.get("comment_to")})
        forwarded = _messages_from_result(result, self._collector())
        if single:
            return forwarded[0] if forwarded else None
        return forwarded

    async def download_media(self, message, file=None, **kwargs):
        """Telethon download_media: message/Event, Photo/Document,
        MessageMedia* wrapper, story/gift/music media; file may be a
        path, bytes, or a file-like object; progress_callback(current,
        total) is called (awaited when async) while copying into a
        file-like. workers= is accepted (grammers downloads big
        files concurrently itself; the exact worker count is not
        controllable through the RPC)."""
        if file is None:
            file = kwargs.get("file")
        want_bytes = file is bytes or kwargs.get("as_bytes")
        file_like = hasattr(file, "write") and not isinstance(
            file, (str, pathlib.PurePath))
        path = str(file) if isinstance(
            file, (str, pathlib.PurePath)) else None
        progress = kwargs.get("progress_callback")
        media = None
        if isinstance(message, Event):
            action = {"kind": "download_media",
                      "chat_id": message.chat_id,
                      "message_id": message.id}
            media = message.media
            # Webpage/paid/rich media has no single downloadable
            # message media in grammers: hand Rust the inner ref.
            inner = getattr(media, "document", None) or getattr(
                media, "photo", None)
            if isinstance(media, (MessageMediaWebPage,
                                  MessageMediaPaidMedia)) \
                    and isinstance(inner, _Media):
                action["media_ref"] = inner.to_dict()
        elif isinstance(message, _Media):
            inner = getattr(message, "document", None) or getattr(
                message, "photo", None) or message
            action = {"kind": "download_media",
                      "chat_id": kwargs.get("chat_id"),
                      "message_id": kwargs.get("message_id"),
                      "media_ref": inner.to_dict()}
            media = inner
        elif isinstance(message, (Photo, Document)):
            action = {"kind": "download_media",
                      "media_ref": message.to_dict()}
            media = message
        elif getattr(message, "_data", None) is not None or \
                type(message).__name__ in ("Document", "Photo"):
            # Registry TL stub carrying fields but no _Media data:
            # only id/access_hash/file_reference can travel.
            ref = {"kind": "photo" if type(message).__name__
                   == "Photo" else "document",
                   "id": getattr(message, "id", None),
                   "access_hash": getattr(message, "access_hash", None),
                   "dc_id": getattr(message, "dc_id", None),
                   "size": getattr(message, "size", None),
                   "mime_type": getattr(message, "mime_type", None)}
            file_reference = getattr(message, "file_reference", None)
            if isinstance(file_reference, (bytes, bytearray)):
                ref["file_reference"] = base64.b64encode(
                    bytes(file_reference)).decode()
            action = {"kind": "download_media", "media_ref": ref}
            media = message
        else:
            action = {"kind": "download_media",
                      "chat_id": kwargs.get("chat_id"),
                      "message_id": int(message or 0)}
        tmp_path = None
        if file_like:
            fd, tmp_path = tempfile.mkstemp(prefix="rcub_dl_")
            os.close(fd)
            path = tmp_path
        action.update({
            "path": path, "want_bytes": bool(want_bytes),
            "thumb": _jsonable(kwargs.get("thumb"))
            if not isinstance(kwargs.get("thumb"), int)
            else kwargs.get("thumb"),
            "media_name": getattr(media, "name", None),
            "media_kind": getattr(media, "kind", None),
        })
        try:
            result = await _rpc(action)
            if isinstance(result, dict) and \
                    result.get("data_b64") is not None:
                data = base64.b64decode(result["data_b64"])
                if file_like:
                    file.write(data)
                    if progress is not None:
                        await _maybe_await(progress(len(data),
                                                    len(data)))
                    return file
                return data
            result_path = result.get("path") \
                if isinstance(result, dict) else result
            if file_like:
                if not result_path or not os.path.exists(result_path):
                    return None
                total = os.path.getsize(result_path)
                done = 0
                with open(result_path, "rb") as handle:
                    while True:
                        chunk = handle.read(1024 * 1024)
                        if not chunk:
                            break
                        file.write(chunk)
                        done += len(chunk)
                        if progress is not None:
                            await _maybe_await(progress(done, total))
                if hasattr(file, "flush"):
                    file.flush()
                return file
            if want_bytes and isinstance(result_path, str):
                with open(result_path, "rb") as handle:
                    data = handle.read()
                if progress is not None:
                    await _maybe_await(progress(len(data), len(data)))
                return data
            if progress is not None and isinstance(result_path, str) \
                    and os.path.exists(result_path):
                size = os.path.getsize(result_path)
                await _maybe_await(progress(size, size))
            return result_path
        finally:
            if tmp_path and os.path.exists(tmp_path):
                try:
                    os.remove(tmp_path)
                except OSError:
                    pass

    async def download_profile_photo(self, entity, file=None, **kwargs):
        want_bytes = file is bytes
        result = await _rpc({
            "kind": "download_profile_photo", **_peer_ref_fields(entity),
            "path": str(file) if isinstance(
                file, (str, pathlib.PurePath)) else None,
            "download_big": kwargs.get("download_big", True) is not False,
            "big": kwargs.get("download_big", True) is not False,
            "want_bytes": bool(want_bytes)})
        if isinstance(result, dict) and result.get("data_b64"):
            return base64.b64decode(result["data_b64"])
        if isinstance(result, dict):
            return result.get("path")
        return result

    async def get_profile_photos(self, entity, limit=None, **kwargs):
        result = await _rpc({
            "kind": "get_profile_photos", **_peer_ref_fields(entity),
            "limit": int(limit or kwargs.get("limit") or 0),
            "offset": int(kwargs.get("offset") or 0),
            "max_id": int(kwargs.get("max_id") or 0)})
        if isinstance(result, dict):
            items = result.get("photos") or []
            total = result.get("total")
        else:
            items, total = result or [], None
        return TotalList([_media_from_value(
            dict(item, kind="photo") if isinstance(item, dict) else item)
            for item in items], total)

    def iter_profile_photos(self, entity, limit=None, **kwargs):
        return _AsyncIter(
            lambda: self.get_profile_photos(entity, limit, **kwargs))

    async def upload_file(self, file, **kwargs):
        result = await _rpc({"kind": "upload_file",
                             **_file_fields(file, kwargs),
                             "file_name": kwargs.get("file_name")})
        return _UploadedFile(result, kwargs.get("file_name"))

    async def upload_files(self, files, **kwargs):
        return list(await asyncio.gather(*(
            self.upload_file(item, **kwargs) for item in files)))

    async def send_reaction(self, entity, message_id, reaction=None,
                            **kwargs):
        if isinstance(message_id, Event):
            entity, message_id = message_id.chat_id, message_id.id
        if reaction is None:
            payload = {"reaction": None, "remove": True}
        elif isinstance(reaction, int):
            payload = {"reaction": None, "custom_emoji_id": reaction}
        elif isinstance(reaction, (list, tuple)):
            payload = {"reactions": [_reaction_value(r) for r in reaction],
                       "reaction": _reaction_value(reaction[0])
                       if reaction else None}
        else:
            payload = {"reaction": _reaction_value(reaction)}
        return bool(await _rpc({
            "kind": "send_reaction", **_peer_ref_fields(entity),
            "message_id": int(message_id or 0),
            "big": bool(kwargs.get("big")),
            "add_to_recent": bool(kwargs.get("add_to_recent")),
            **payload}))

    async def mark_read(self, entity, **kwargs):
        message = kwargs.get("message")
        max_id = kwargs.get("max_id")
        if isinstance(message, Event):
            max_id = message.id
        elif isinstance(message, int):
            max_id = message
        return bool(await _rpc({
            "kind": "mark_read", **_peer_ref_fields(entity),
            "max_id": int(max_id) if max_id else None}))

    send_read_acknowledge = mark_read

    async def edit_folder(self, entity, folder=None, **kwargs):
        folder_id = folder if isinstance(folder, int) \
            else kwargs.get("folder_id", 1 if kwargs.get("archive")
                            else 0)
        return bool(await _rpc({
            "kind": "edit_folder", **_peer_ref_fields(entity),
            "folder_id": int(folder_id or 0)}))

    def action(self, entity, action="typing", **kwargs):
        client = self

        class _ActionContext:
            async def __aenter__(self):
                try:
                    await _rpc({
                        "kind": "send_typing",
                        **_peer_ref_fields(entity),
                        "action": str(action)})
                except Exception:
                    pass
                return self

            async def __aexit__(self, *exc):
                return False

        return _ActionContext()

    typing = action

    async def is_user_authorized(self):
        return True

    def is_connected(self):
        return True

    async def connect(self):
        return True

    async def disconnect(self):
        return True

    def add_event_handler(self, handler, event=None):
        canonical, filters = _event_spec(event)
        if canonical is None:
            # Bare @client.on(): new-message watcher (back-compat;
            # Telethon would assume Raw, modules here expect messages).
            _register_watcher(handler, {}, "client",
                              getattr(handler, "__name__", "handler"))
            return handler
        _register_event_handler(
            handler, canonical, filters, "client",
            getattr(handler, "__name__", "handler"))
        return handler

    def remove_event_handler(self, handler, event=None):
        _STATE.watchers = [w for w in _STATE.watchers
                           if w["handler"] is not handler]
        _STATE.event_handlers = [
            e for e in _STATE.event_handlers
            if e["handler"] is not handler]

    def on(self, event=None):
        def decorator(func):
            self.add_event_handler(func, event)
            return func
        return decorator

    async def __call__(self, request, *args, **kwargs):
        """Raw TL request: positional args mapped to TL fields by
        table, nested types serialized, Rust invokes on grammers."""
        result = await _rpc(_raw_request_payload(request))
        return _raw_result(result)

    @property
    def api(self):
        """client.api.call(request): raw TL API call (FHeta etc.)."""
        client = self

        class _ClientApi:
            async def call(self, request, *args, **kwargs):
                return await client(request, *args, **kwargs)

            __call__ = call
            invoke = call
            request = call

        return _ClientApi()

    def conversation(self, entity, timeout=60, exclusive=True,
                     max_messages=None, **kwargs):
        """Telethon conversation: async CM, send + get_response
        by polling history for newer incoming messages."""
        client = self

        class _Conversation:
            def __init__(self):
                self.entity = entity
                self.timeout = timeout
                self._last_id = 0
                self._sent = []

            async def __aenter__(self):
                try:
                    msgs = await client.get_messages(entity, limit=1)
                    if msgs:
                        self._last_id = int(getattr(msgs[0], "id", 0) or 0)
                except Exception:
                    pass
                return self

            async def __aexit__(self, *exc):
                return False

            async def send_message(self, message="", *args, **kw):
                sent = await client.send_message(
                    entity, message, *args, **kw)
                sid = int(getattr(sent, "id", 0) or 0)
                if sid:
                    self._last_id = max(self._last_id, sid)
                    self._sent.append(sid)
                return sent

            async def send_file(self, file=None, *args, **kw):
                sent = await client.send_file(entity, file, *args, **kw)
                sid = int(getattr(sent, "id", 0) or 0)
                if sid:
                    self._last_id = max(self._last_id, sid)
                return sent

            async def get_response(self, timeout=None, **kw):
                wait = self.timeout if timeout is None else timeout
                deadline = time.monotonic() + float(wait or 60)
                while True:
                    msgs = await client.get_messages(
                        entity, limit=20, min_id=self._last_id)
                    fresh = [m for m in msgs
                             if int(getattr(m, "id", 0) or 0) > self._last_id
                             and not getattr(m, "out", False)
                             and getattr(m, "sender_id", None)
                             != (_STATE.owner_id or None)]
                    if fresh:
                        msg = min(fresh, key=lambda m: int(m.id))
                        self._last_id = int(msg.id)
                        return msg
                    if time.monotonic() >= deadline:
                        raise asyncio.TimeoutError(
                            "conversation response timeout")
                    await asyncio.sleep(0.5)

            get_edit = get_response

            async def mark_read(self, **kw):
                return await client.mark_read(entity, **kw)

            def cancel(self):
                pass

        return _Conversation()

    def __getattr__(self, name):
        if name.startswith("_"):
            raise AttributeError(name)
        if name not in self._warned:
            self._warned.add(name)
            _log("client.%s is not implemented in RCUB sidecar" % name)

        async def stub(*args, **kwargs):
            raise NotImplementedError(
                "client.%s is not implemented in RCUB sidecar" % name)

        return stub


def _reaction_value(reaction):
    if reaction is None:
        return None
    if isinstance(reaction, int):
        return {"custom_emoji_id": reaction}
    cls_name = type(reaction).__name__
    if cls_name == "ReactionCustomEmoji":
        return {"custom_emoji_id": _stub_field(reaction, "document_id")}
    if cls_name == "ReactionEmoji":
        return _stub_field(reaction, "emoticon")
    if cls_name == "ReactionPaid":
        return {"paid": True}
    return str(reaction)


_CLIENT = _ClientProxy()


class _AllModules:
    @property
    def modules(self):
        return list(_STATE.instances)

    @property
    def commands(self):
        return {name: entry["handler"]
                for name, entry in _STATE.commands.items()}

    db = _DB
    _db = _DB
    client = _CLIENT
    inline = _INLINE

    @property
    def security(self):
        return _shared_security()

    @property
    def translator(self):
        return globals().get("_translator")

    @property
    def dispatcher(self):
        return _CLIENT.dispatcher

    @property
    def libraries(self):
        return list(_LIBRARIES)

    @property
    def aliases(self):
        return dict(_STATE.aliases)

    @property
    def inline_handlers(self):
        return dict(_STATE.inline_handlers) \
            if hasattr(_STATE, "inline_handlers") else {}

    @property
    def watchers(self):
        return list(_STATE.watchers)

    @property
    def callback_handlers(self):
        return {entry["name"]: entry["handler"]
                for entry in _STATE.callback_handlers}

    @property
    def bot_update_handlers(self):
        return list(_STATE.bot_update_handlers)

    allclients = []
    fully_ready = True
    fully_loaded = True

    def lookup(self, name):
        lowered = str(name or "").lower()
        if lowered in ("loader", "hikka.loader", "heroku.loader"):
            return sys.modules.get("hikka.loader")
        for instance in list(_STATE.instances) + list(_LIBRARIES):
            candidates = [getattr(instance, "name", None),
                          type(instance).__name__]
            strings = getattr(type(instance), "strings", None)
            if isinstance(strings, dict):
                candidates.append(strings.get("name"))
            stem = getattr(instance, "_rcub_stem", None)
            candidates.append(stem)
            if any(isinstance(c, str) and c.lower() == lowered
                   for c in candidates):
                return instance
            if isinstance(instance, Library) and lowered.endswith("lib") \
                    is False and type(instance).__name__.lower() == \
                    lowered + "lib":
                return instance
        return None

    def get_prefix(self):
        return _PREFIX

    def get_prefixes(self, event=None):
        return [_PREFIX]

    async def load_module(self, *args, **kwargs):
        return False

    async def unload_module(self, name=None, *args, **kwargs):
        instance = name if isinstance(name, _BaseModule) \
            else self.lookup(str(name or ""))
        if instance is None:
            return False
        return await _unload_instance(instance)

    # --- Modules management API (ataraxia loader.Modules) ---
    def _instance_names(self, instance):
        return {getattr(instance, "name", ""), type(instance).__name__,
                getattr(instance, "_rcub_stem", "")} - {""}

    def get_classname(self, name):
        for instance in reversed(self.modules):
            if name in (getattr(instance, "name", None),
                        type(instance).__module__,
                        type(instance).__name__):
                return type(instance).__module__
        return name

    def source_path(self, name):
        instance = self.lookup(str(name or ""))
        stem = getattr(instance, "_rcub_stem", None) or str(name or "")
        return pathlib.Path(_MODULES_DIR) / (stem + ".py")

    def installed_modules(self):
        urls = {}
        try:
            urls = _DB.get("LoaderMod", "loaded_modules", {}) or {}
        except Exception:
            urls = {}
        result = []
        try:
            names = sorted(os.listdir(_MODULES_DIR))
        except Exception:
            names = []
        for filename in names:
            if filename.lower().endswith(".py") \
                    and not filename.startswith((".", "_")):
                stem = filename[:-3]
                result.append((pathlib.Path(_MODULES_DIR) / filename,
                               urls.get(stem, "<file>")
                               if isinstance(urls, dict) else "<file>"))
        return result

    def find_alias(self, alias, include_legacy=False):
        if not alias:
            return None
        key = _normalize_command_name(str(alias).split()[0])
        target = _STATE.aliases.get(key)
        if target:
            return target
        for name, entry in _STATE.commands.items():
            meta = entry.get("meta") or {}
            aliases = meta.get("alias") or meta.get("aliases") or []
            if isinstance(aliases, str):
                aliases = [aliases]
            if key in [_normalize_command_name(a) for a in aliases]:
                return name
        return None

    def add_alias(self, alias, cmd, args=None):
        cmd_clean = _normalize_command_name(str(cmd or "").split()[0]) \
            if str(cmd or "").strip() else ""
        if cmd_clean not in _STATE.commands:
            real = self.find_alias(cmd_clean)
            if real and real in _STATE.commands:
                cmd_clean = real
            else:
                return False
        key = _normalize_command_name(str(alias or ""))
        if not key or key in _STATE.commands:
            return False
        _STATE.aliases[key] = ("%s %s" % (cmd_clean, str(args).strip())
                               if args and str(args).strip()
                               else cmd_clean)
        return True

    def add_aliases(self, aliases):
        for alias, cmd in dict(aliases or {}).items():
            parts = str(cmd).split(maxsplit=1)
            self.add_alias(alias, parts[0],
                           parts[1] if len(parts) > 1 else None)

    def remove_alias(self, alias):
        key = _normalize_command_name(str(alias or ""))
        return _STATE.aliases.pop(key, None) is not None

    def dispatch(self, command):
        """(resolved_command_with_args, handler) or (command, None),
        upstream Modules.dispatch shape."""
        text = str(command or "").strip()
        if not text:
            return text, None
        head, _, rest = text.partition(" ")
        key = _normalize_command_name(head)
        for candidate in (key, _STATE.aliases.get(key),
                          self.find_alias(key)):
            if not candidate:
                continue
            parts = str(candidate).split(maxsplit=1)
            name = _normalize_command_name(parts[0])
            entry = _STATE.commands.get(name)
            if entry is not None:
                extra = parts[1] if len(parts) > 1 else ""
                resolved = name + ((" " + extra) if extra else "") \
                    + ((" " + rest) if rest else "")
                return resolved, entry["handler"]
        return text, None

    async def check_security(self, message=None, func=None, *args,
                             **kwargs):
        return await self.security.check(message, func, *args, **kwargs)

    # Honest facade: RCUB has no secure-boot gate; upstream
    # Modules.secure_boot is a bool flag, and it is False here.
    secure_boot = False

    # register_*/unregister_* over the live registries. Instance
    # scan mirrors loader registration: is_command/is_watcher/
    # is_inline_handler/is_callback_handler/is_raw_handler marks.
    # Instance facades are not handlers: the client proxy
    # fabricates a stub for any attribute name, so scanning it
    # made every marker (is_command/is_bot_update_handler/...)
    # look set and register_module(instance) crashed or
    # registered bogus handlers.
    _FACADE_ATTRS = frozenset({
        "client", "_client", "db", "_db", "kernel", "register",
        "allmodules", "inline", "subinline", "bot_client",
        "inline_bot", "Button",
    })

    def _handler_attrs(self, instance):
        return [name for name in dir(instance)
                if name not in self._FACADE_ATTRS]

    def register_commands(self, instance):
        count = 0
        module_name = getattr(instance, "name", None) \
            or type(instance).__name__
        for attr_name in self._handler_attrs(instance):
            if attr_name.startswith("_"):
                continue
            try:
                handler = getattr(instance, attr_name)
            except Exception:
                continue
            if not callable(handler) or not (
                    getattr(handler, "__hikka_command__", False)
                    or getattr(handler, "is_command", False)
                    or attr_name.endswith("cmd")):
                continue
            pattern = getattr(handler, "__explicit_name__", None) \
                or _command_name_from_attr(attr_name)
            if _normalize_command_name(pattern) in _STATE.commands:
                continue
            meta = dict(getattr(handler, "__command_kwargs__", {})
                        or {})
            if _register_command(
                    pattern, handler, module_name, meta,
                    getattr(handler, "security", 0) or 0,
                    stem=getattr(instance, "_rcub_stem", None)):
                count += 1
        return count

    def unregister_commands(self, instance):
        names = self._instance_names(instance)
        removed = [cmd for cmd, entry in _STATE.commands.items()
                   if entry.get("module") in names]
        for cmd in removed:
            _STATE.commands.pop(cmd, None)
        for alias, target in list(_STATE.aliases.items()):
            if str(target).split()[0] in removed:
                _STATE.aliases.pop(alias, None)
        return len(removed)

    def register_watchers(self, instance):
        count = 0
        module_name = getattr(instance, "name", None) \
            or type(instance).__name__
        existing = {id(w.get("handler")) for w in _STATE.watchers}
        for attr_name in self._handler_attrs(instance):
            try:
                handler = getattr(instance, attr_name)
            except Exception:
                continue
            if callable(handler) and id(handler) not in existing and (
                    getattr(handler, "__hikka_watcher__", False)
                    or getattr(handler, "is_watcher", False)):
                _register_watcher(
                    handler,
                    getattr(handler, "__watcher_kwargs__", {}) or {},
                    module_name, attr_name)
                count += 1
        return count

    def unregister_watchers(self, instance):
        names = self._instance_names(instance)
        before = len(_STATE.watchers)
        _STATE.watchers = [w for w in _STATE.watchers
                           if w.get("module") not in names]
        return before - len(_STATE.watchers)

    def register_inline_stuff(self, instance):
        count = 0
        module_name = getattr(instance, "name", None) \
            or type(instance).__name__
        for attr_name in self._handler_attrs(instance):
            try:
                handler = getattr(instance, attr_name)
            except Exception:
                continue
            if not callable(handler):
                continue
            if getattr(handler, "__hikka_inline_handler__", False) \
                    or getattr(handler, "is_inline_handler", False):
                pattern = getattr(handler, "__explicit_name__", None) \
                    or attr_name.removesuffix("_inline_handler")
                _STATE.inline_handlers[str(pattern).lower()] = {
                    "handler": handler, "module": module_name,
                    "name": attr_name, "security": None}
                count += 1
            if getattr(handler, "__hikka_callback_handler__", False) \
                    or getattr(handler, "is_callback_handler", False):
                if not any(e.get("handler") is handler
                           for e in _STATE.callback_handlers):
                    _STATE.callback_handlers.append({
                        "handler": handler, "module": module_name,
                        "name": attr_name})
                    count += 1
        return count

    def unregister_inline_stuff(self, instance):
        names = self._instance_names(instance)
        removed = [p for p, e in _STATE.inline_handlers.items()
                   if e.get("module") in names]
        for pattern in removed:
            _STATE.inline_handlers.pop(pattern, None)
        before = len(_STATE.callback_handlers)
        _STATE.callback_handlers = [
            e for e in _STATE.callback_handlers
            if e.get("module") not in names]
        return len(removed) + before - len(_STATE.callback_handlers)

    def register_raw_handlers(self, instance):
        count = 0
        module_name = getattr(instance, "name", None) \
            or type(instance).__name__
        register_event = globals().get("_register_event_handler")
        for attr_name in self._handler_attrs(instance):
            try:
                handler = getattr(instance, attr_name)
            except Exception:
                continue
            if callable(handler) and (
                    getattr(handler, "is_raw_handler", False)
                    or getattr(handler, "__raw_handler__", False)):
                if register_event is not None:
                    register_event(
                        handler, "raw",
                        {"types": getattr(handler, "updates", ())},
                        module_name, attr_name)
                    count += 1
        return count

    def unregister_raw_handlers(self, instance):
        names = self._instance_names(instance)
        before = len(_STATE.event_handlers)
        _STATE.event_handlers = [
            e for e in _STATE.event_handlers
            if not (e.get("module") in names
                    and e.get("event_type") == "raw")]
        return before - len(_STATE.event_handlers)

    def register_bot_update_handlers(self, instance):
        count = 0
        module_name = getattr(instance, "name", None) \
            or type(instance).__name__
        for attr_name in self._handler_attrs(instance):
            try:
                handler = getattr(instance, attr_name)
            except Exception:
                continue
            if callable(handler) and getattr(
                    handler, "is_bot_update_handler", False) and not any(
                    e.get("handler") is handler
                    for e in _STATE.bot_update_handlers):
                types = getattr(handler, "bot_update_types", [])
                _STATE.bot_update_handlers.append({
                    "handler": handler, "module": module_name,
                    "name": attr_name,
                    "types": list(types) if isinstance(
                        types, (list, tuple, set)) else []})
                count += 1
        return count

    def unregister_bot_update_handlers(self, instance):
        names = self._instance_names(instance)
        before = len(_STATE.bot_update_handlers)
        _STATE.bot_update_handlers = [
            e for e in _STATE.bot_update_handlers
            if e.get("module") not in names]
        return before - len(_STATE.bot_update_handlers)

    def register_module(self, instance, *args, **kwargs):
        if instance not in _STATE.instances:
            _STATE.instances.append(instance)
        return (self.register_commands(instance)
                + self.register_watchers(instance)
                + self.register_inline_stuff(instance)
                + self.register_raw_handlers(instance)
                + self.register_bot_update_handlers(instance))

    def unregister_module(self, instance, *args, **kwargs):
        if isinstance(instance, str):
            instance = self.lookup(instance)
        if instance is None:
            return False
        self.unregister_commands(instance)
        self.unregister_watchers(instance)
        self.unregister_inline_stuff(instance)
        self.unregister_raw_handlers(instance)
        self.unregister_bot_update_handlers(instance)
        if instance in _STATE.instances:
            _STATE.instances.remove(instance)
        return True

    async def register_all(self, no_external=False, *args, **kwargs):
        for instance in list(_STATE.instances):
            self.register_module(instance)
        return list(_STATE.instances)

    unregister_all = unregister_module

    def send_config_one(self, mod, skip_hook=False):
        instance = self.lookup(mod) if isinstance(mod, str) else mod
        if instance is None:
            return False
        bind = getattr(instance, "_bind_config", None)
        if callable(bind):
            try:
                bind()
            except Exception as e:
                _log("send_config_one %s failed: %s"
                     % (getattr(instance, "name", mod), e))
                return False
        if not skip_hook:
            hook = globals().get("_subclass_method")
            config_complete = hook(instance, "config_complete") \
                if hook else None
            if config_complete is not None:
                try:
                    result = config_complete()
                    if inspect.isawaitable(result):
                        asyncio.ensure_future(result)
                except Exception as e:
                    _log("config_complete %s failed: %s"
                         % (getattr(instance, "name", mod), e))
                    return False
        return True

    def send_config(self, skip_hook=False):
        return all([self.send_config_one(mod, skip_hook)
                    for mod in self.modules])

    async def send_ready_one(self, mod, no_self_unload=False,
                             from_dlmod=False, **kwargs):
        instance = self.lookup(mod) if isinstance(mod, str) else mod
        if instance is None:
            return False
        hook = globals().get("_subclass_method")
        try:
            if from_dlmod and hook:
                on_dlmod = hook(instance, "on_dlmod")
                if on_dlmod is not None:
                    await _maybe_await(_call_with_arity(
                        on_dlmod, _CLIENT, _DB))
            self.send_config_one(instance)
            if hook:
                client_ready = hook(instance, "client_ready")
                if client_ready is not None:
                    await _maybe_await(_call_with_arity(
                        client_ready, _CLIENT, _DB))
        except Exception as e:
            if no_self_unload:
                raise
            _log("send_ready_one %s failed:\n%s"
                 % (getattr(instance, "name", mod),
                    traceback.format_exc()))
            return False
        return True

    async def send_ready(self):
        results = await asyncio.gather(
            *[self.send_ready_one(mod) for mod in self.modules],
            return_exceptions=True)
        return all(r is True for r in results)

    async def reload_translations(self):
        translator = self.translator
        if translator is not None:
            try:
                await _maybe_await(translator.init())
            except Exception as e:
                _log("reload_translations init failed: %s" % e)
                return False
        for instance in self.modules:
            hook = globals().get("_subclass_method")
            config_complete = hook(instance, "config_complete") \
                if hook else None
            if config_complete is None:
                continue
            try:
                try:
                    result = config_complete(
                        reload_dynamic_translate=True)
                except TypeError:
                    result = config_complete()
                await _maybe_await(result)
            except Exception as e:
                _log("reload_translations %s failed: %s"
                     % (getattr(instance, "name", "?"), e))
        return True


_ALLMODULES = _AllModules()


class _MessageEventProxy:
    """Register.message_proxy: wrap a raw message as event-like."""

    def __init__(self, msg, original_event=None):
        object.__setattr__(self, "_msg", msg)
        object.__setattr__(self, "_original_event", original_event)

    @property
    def message(self):
        return object.__getattribute__(self, "_msg")

    @property
    def is_reply(self):
        msg = object.__getattribute__(self, "_msg")
        return bool(msg is not None
                    and getattr(msg, "reply_to", None))

    @property
    def reply_to_msg_id(self):
        msg = object.__getattribute__(self, "_msg")
        rt = getattr(msg, "reply_to", None) if msg else None
        return getattr(rt, "reply_to_msg_id", None) if rt else None

    @property
    def document(self):
        msg = object.__getattribute__(self, "_msg")
        return getattr(msg, "document", None) if msg else None

    def __getattr__(self, name):
        msg = object.__getattribute__(self, "_msg")
        return getattr(msg, name, None) if msg is not None else None

    async def edit(self, *args, **kwargs):
        return await object.__getattribute__(self, "_msg").edit(
            *args, **kwargs)

    async def reply(self, *args, **kwargs):
        return await object.__getattribute__(self, "_msg").reply(
            *args, **kwargs)

    async def get_reply_message(self):
        original = object.__getattribute__(self, "_original_event")
        if original is not None:
            return await original.get_reply_message()
        return await object.__getattribute__(
            self, "_msg").get_reply_message()

    def no_owner(self):
        return True


class Register(_RegisterType):
    """Functional registration (register.command / kernel.register)."""

    def command(self, pattern, func=None, **kwargs):
        deco = self._command(pattern, "command", **kwargs)
        return deco(func) if callable(func) else deco

    def bot_command(self, pattern, func=None, **kwargs):
        deco = self._command(pattern, "bot", **kwargs)
        return deco(func) if callable(func) else deco

    def guest_command(self, pattern, func=None, **kwargs):
        deco = self._command(pattern, "guest", **kwargs)
        return deco(func) if callable(func) else deco

    def _command(self, pattern, channel, **kwargs):
        def decorator(func):
            if _STATE.current_module is None:
                _register_command(pattern, func, "runtime", kwargs,
                                  getattr(func, "security", 0),
                                  bool(getattr(func, "_mcub_owner",
                                               None)), channel=channel)
            else:
                _STATE.pending_registrations.append({
                    "kind": "command", "pattern": pattern, "func": func,
                    "meta": kwargs, "module": _STATE.current_module,
                    "channel": channel})
            return func
        return decorator

    def watcher(self, func=None, **tags):
        def decorator(f):
            if _STATE.current_module is None:
                _register_watcher(f, _tags_from_func(f, tags), "runtime",
                                  getattr(f, "__name__", "watcher"))
            else:
                _STATE.pending_registrations.append({
                    "kind": "watcher", "func": f, "tags": tags,
                    "module": _STATE.current_module})
            return f
        return decorator(func) if func is not None else decorator

    def event(self, event_type, *args, bot_client=False, **kwargs):
        canonical = _canonical_event_type(event_type)
        if canonical is None:
            raise ValueError(
                "Unknown event type: %r. Valid: %s"
                % (event_type, ", ".join(sorted(_EVENT_TYPE_ALIASES))))
        if canonical in ("inlinequery", "callbackquery") \
                and "pattern" not in kwargs and "data" not in kwargs:
            raise ValueError(
                "Refusing to register %r event handler without a "
                "pattern/data filter - it would fire on EVERY "
                "incoming update." % (event_type,))
        filters = dict(kwargs)
        if args and "pattern" not in filters and canonical in (
                "newmessage", "messageedited", "inlinequery",
                "callbackquery"):
            filters["pattern"] = args[0]
        if args and canonical == "raw" and "types" not in filters:
            filters["types"] = args

        def decorator(func):
            if _STATE.current_module is None:
                _register_event_handler(
                    func, canonical, filters, "runtime",
                    getattr(func, "__name__", "event"),
                    bot_client=bot_client)
            else:
                _STATE.pending_registrations.append({
                    "kind": "event", "func": func,
                    "event_type": canonical, "filters": filters,
                    "bot_client": bot_client,
                    "module": _STATE.current_module})
            return func
        return decorator

    def loop(self, interval=60, autostart=True, wait_before=False,
             module=None):
        def decorator(func):
            # Original: func(kernel); manual checker.start()/stop()
            # on the returned InfiniteLoop must work too.
            loop = InfiniteLoop(
                lambda _inst, _f=func: _call_with_arity(_f, _KERNEL),
                interval, autostart, wait_before)
            loop.module_instance = True
            loop._kernel = _KERNEL
            loop.kernel = _KERNEL
            _STATE.pending_registrations.append({
                "kind": "loop", "func": func, "interval": interval,
                "autostart": autostart, "wait_before": wait_before,
                "loop": loop,
                "module": _STATE.current_module})
            return loop
        return decorator

    def method(self, func=None):
        def decorator(f):
            _STATE.pending_registrations.append({
                "kind": "method", "func": f,
                "module": _STATE.current_module})
            return f
        return decorator(func) if func is not None else decorator

    def on_load(self, func=None):
        def decorator(f):
            _STATE.pending_registrations.append({
                "kind": "on_load", "func": f,
                "module": _STATE.current_module})
            return f
        return decorator(func) if func is not None else decorator

    def on_install(self, func=None):
        def decorator(f):
            _STATE.pending_registrations.append({
                "kind": "on_install", "func": f,
                "module": _STATE.current_module})
            return f
        return decorator(func) if func is not None else decorator

    def uninstall(self, func=None):
        def decorator(f):
            _STATE.pending_registrations.append({
                "kind": "uninstall", "func": f,
                "module": _STATE.current_module})
            return f
        return decorator(func) if func is not None else decorator

    def owner(self, func=None, only_admin=False):
        def decorator(f):
            f._mcub_owner = [{"only_admin": only_admin}]
            return f
        return decorator(func) if func is not None else decorator

    def inline_temp(self, handler=None, ttl=300, article=None, data=None,
                    allow_user=None, allow_ttl=100, **kwargs):
        """Register an inline_temp handler; returns its temp id (the
        switch query prefix), like kernel.register.inline_temp."""
        if handler is None:
            def decorator(f):
                _register_input_temp(
                    f, ttl=ttl, allow_user=allow_user,
                    allow_ttl=allow_ttl, article=article, data=data,
                    module_name=_STATE.current_module or "")
                return f
            return decorator
        return _register_input_temp(
            handler, ttl=ttl, allow_user=allow_user,
            allow_ttl=allow_ttl, article=article, data=data,
            module_name=_STATE.current_module or "")

    def get_commands(self):
        return {name: entry["handler"]
                for name, entry in _STATE.commands.items()}

    def get_command(self, command):
        name = _normalize_command_name(command)
        entry = _STATE.commands.get(name) or _STATE.commands.get(
            _STATE.aliases.get(name, ""))
        if entry is None:
            return {"handler": None, "owner": None, "docs": {}}
        meta = entry.get("meta") or {}
        docs = {k[4:]: v for k, v in meta.items()
                if k.startswith("doc_") and v}
        if meta.get("doc"):
            docs.setdefault("en", meta["doc"])
        return {"handler": entry["handler"],
                "owner": entry.get("module"), "docs": docs}

    def get_registered_methods(self):
        return dict(_STATE.registered_methods)

    def get_watchers(self):
        out = []
        for entry in _STATE.watchers:
            module = entry.get("module") or ""
            name = entry.get("name") or getattr(
                entry["handler"], "__name__", "watcher")
            out.append({
                "module": module, "method": name,
                "enabled": (module, name)
                not in _STATE.disabled_watchers,
                "tags": dict(entry.get("tags") or {}),
                "bot_client": False,
                "wrapper": entry["handler"],
                "handler": entry["handler"],
                "event": None, "client": _CLIENT})
        return out

    def disable_watcher(self, module_name, watcher_name):
        for entry in _STATE.watchers:
            if entry.get("module") == module_name and \
                    entry.get("name") == watcher_name:
                _STATE.disabled_watchers.add(
                    (module_name, watcher_name))
                return True
        return False

    def enable_watcher(self, module_name, watcher_name):
        key = (module_name, watcher_name)
        if key in _STATE.disabled_watchers:
            _STATE.disabled_watchers.discard(key)
            return True
        return any(entry.get("module") == module_name
                   and entry.get("name") == watcher_name
                   for entry in _STATE.watchers)

    def get_events(self):
        return [(entry["handler"], entry.get("event_type"), _CLIENT)
                for entry in _STATE.event_handlers]

    def get_loops(self):
        loops = list(_STATE.functional_loops)
        for instance in _STATE.instances:
            for loop in getattr(instance, "_loops", []) or []:
                if loop not in loops:
                    loops.append(loop)
        return loops

    def get_all_aliases(self):
        return dict(_STATE.aliases)

    def get_command_alias(self, command):
        for alias, cmd in _STATE.aliases.items():
            if cmd == command:
                return alias
        return None

    def get_use_bot(self):
        username = _KERNEL.inline_bot_username or None
        return {"available": bool(username),
                "connected": bool(username),
                "username": username}

    def cleanup_inline_temp(self, force=False):
        now = time.time()
        gone = [tid for tid, entry in _STATE.inline_temps.items()
                if force or (entry.get("expires_at")
                             and entry["expires_at"] < now)]
        for tid in gone:
            _STATE.inline_temps.pop(tid, None)
        return len(gone)

    async def invoke(self, command, args=None, chat_id=None,
                     reply_to=None, *, prefix=None,
                     original_event=None):
        name = _normalize_command_name(command)
        entry = _STATE.commands.get(name) or _STATE.commands.get(
            _STATE.aliases.get(name, ""))
        if entry is None:
            return None
        collector = Collector()
        ev = Event(
            text=(prefix or _PREFIX) + name
            + ((" " + str(args)) if args else ""),
            args="" if args is None else str(args),
            chat_id=chat_id or getattr(original_event, "chat_id", 0)
            or _STATE.owner_id or 0,
            sender_id=_STATE.owner_id or 0, outgoing=True,
            collector=collector, name=name,
            message_id=reply_to or 0)
        await _invoke(entry["handler"], ev, collector,
                      entry["module"], report_error=True)
        return ev

    def message_proxy(self, msg, original_event=None):
        return _MessageEventProxy(msg, original_event=original_event)

    def get_event_handlers(self):
        return list(_STATE.event_handlers)

    def unregister_event(self, handler):
        before = len(_STATE.event_handlers)
        _STATE.event_handlers = [
            e for e in _STATE.event_handlers
            if e["handler"] is not handler]
        return len(_STATE.event_handlers) != before

    def unregister_command(self, name):
        return _STATE.commands.pop(str(name).lower(), None) is not None

    def get_bot_commands(self):
        return {name: (name, entry["handler"])
                for name, entry in _STATE.bot_commands.items()}

    def get_guest_commands(self):
        out = {name: entry["handler"]
               for name, entry in _STATE.guest_commands.items()}
        for alias, target in _STATE.guest_aliases.items():
            entry = _STATE.guest_commands.get(target)
            if entry is not None:
                out[alias] = entry["handler"]
        return out

    def get_module_guest_commands(self, module_name, lang=None):
        out = []
        for name, entry in _STATE.guest_commands.items():
            if entry.get("module") != module_name:
                continue
            meta = entry.get("meta") or {}
            doc = meta.get("doc_%s" % lang) or meta.get("doc_en") \
                or meta.get("doc_ru") or meta.get("doc") or ""
            aliases = [a for a, t in _STATE.guest_aliases.items()
                       if t == name]
            out.append((name, str(doc), aliases))
        return out

    def unregister_bot_command(self, cmd):
        name = _normalize_command_name(cmd)
        _STATE.bot_aliases = {a: t for a, t in _STATE.bot_aliases.items()
                              if t != name and a != name}
        return _STATE.bot_commands.pop(name, None) is not None

    def unregister_guest_command(self, cmd):
        name = _normalize_command_name(cmd)
        if name in _STATE.guest_aliases:
            del _STATE.guest_aliases[name]
            return True
        _STATE.guest_aliases = {
            a: t for a, t in _STATE.guest_aliases.items() if t != name}
        return _STATE.guest_commands.pop(name, None) is not None

    def unregister_module_guest_commands(self, module_name):
        gone = [c for c, e in _STATE.guest_commands.items()
                if e.get("module") == module_name]
        for cmd in gone:
            _STATE.guest_commands.pop(cmd, None)
        _STATE.guest_aliases = {
            a: t for a, t in _STATE.guest_aliases.items()
            if t not in gone}
        return gone


_REGISTER = Register()


class _KernelCache(dict):
    """kernel.cache: dict + get/set(key, value, ttl=...) like the
    original cache; expiry checked lazily on get."""

    def __init__(self):
        super().__init__()
        self._expires = {}

    def get(self, key, default=None):
        exp = self._expires.get(key)
        if exp is not None and time.time() >= exp:
            self.pop(key, None)
            self._expires.pop(key, None)
            return default
        return super().get(key, default)

    def set(self, key, value, ttl=None, **kwargs):
        if ttl is None:
            ttl = kwargs.get("expire") or kwargs.get("timeout")
        self[key] = value
        if ttl:
            self._expires[key] = time.time() + float(ttl)
        else:
            self._expires.pop(key, None)
        return value

    def delete(self, key):
        self._expires.pop(key, None)
        return self.pop(key, None) is not None

    remove = delete


_SENSITIVE_CONFIG_KEYS = frozenset({
    "api_id", "api_hash", "phone", "inline_bot_token", "bot_token",
    "password", "session", "session_file", "auth_key",
    "module_configs", "owner_prefixes", "sudo", "admins", "support",
    "owner_id", "inline_bot_id", "web_password", "api_key",
})

_SYSTEM_MODULE_NAMES = (
    # Mirror of system.rs SYSTEM_MODULES (original system_modules.json).
    "MCUB_info", "api_protection", "command", "config", "evaluator",
    "installation", "loader", "log_bot", "man", "security_module",
    "settings", "switch_inline", "terminal", "tester", "tr",
    "translations", "updates", "userbot-backup",
)


class _KernelConfigDict(dict):
    """kernel.config: live view of config.json (audit P0-3).

    Reads refresh from the file Rust owns (content-cached in _DB);
    writes are tracked as dirty and only reach disk on
    kernel.save_config(), which merges them into the fresh file so
    module_configs and Rust-side edits are never clobbered."""

    def __init__(self):
        super().__init__()
        self._dirty = {}
        self._deleted = set()
        self._refresh()

    def _refresh(self):
        stored = _DB._kernel_config()
        merged = {
            "language": _LANG,
            "command_prefix": _PREFIX,
            "prefix": _PREFIX,
            "inline_bot_username": (
                os.environ.get("RCUB_INLINE_BOT_USERNAME") or ""),
        }
        if isinstance(stored, dict):
            merged.update(stored)
        for key in self._deleted:
            merged.pop(key, None)
        merged.update(self._dirty)
        dict.clear(self)
        dict.update(self, merged)

    def __getitem__(self, key):
        self._refresh()
        return dict.__getitem__(self, key)

    def get(self, key, default=None):
        self._refresh()
        return dict.get(self, key, default)

    def __contains__(self, key):
        self._refresh()
        return dict.__contains__(self, key)

    def keys(self):
        self._refresh()
        return dict.keys(self)

    def items(self):
        self._refresh()
        return dict.items(self)

    def values(self):
        self._refresh()
        return dict.values(self)

    def __iter__(self):
        self._refresh()
        return dict.__iter__(self)

    def __len__(self):
        self._refresh()
        return dict.__len__(self)

    def __setitem__(self, key, value):
        self._dirty[key] = _jsonable(value)
        self._deleted.discard(key)
        dict.__setitem__(self, key, self._dirty[key])

    def __delitem__(self, key):
        self._dirty.pop(key, None)
        self._deleted.add(key)
        dict.pop(self, key, None)

    def update(self, *args, **kwargs):
        for key, value in dict(*args, **kwargs).items():
            self[key] = value

    def pop(self, key, *args):
        value = self.get(key, _UNSET)
        if value is _UNSET:
            if args:
                return args[0]
            raise KeyError(key)
        del self[key]
        return value

    def setdefault(self, key, default=None):
        if key not in self:
            self[key] = default
        return dict.__getitem__(self, key)

    def save(self):
        """Merge dirty keys into fresh config.json atomically.
        Returns True; raises OSError on write failure (no silent
        success)."""
        # command_prefix/prefix/prefix_base_* are Rust-owned: the
        # sidecar only mirrors the prefix (RCUB_PREFIX/set_prefix),
        # it must never persist one. A dirty "w" flushed by any
        # module's save_config() resurrected the rolled-back
        # prefix in config.json and man rendered it again.
        for key in ("command_prefix", "prefix",
                    "prefix_base_v2", "prefix_base_v3",
                    "prefix_base_v4", "prefix_base_v5"):
            self._dirty.pop(key, None)
            self._deleted.discard(key)
        if not self._dirty and not self._deleted:
            return True
        path = _DB._kernel_config_path()
        fresh = dict(_DB._kernel_config_fresh())
        for key in self._deleted:
            fresh.pop(key, None)
        fresh.update(self._dirty)
        _atomic_write_json(path, fresh, indent=2)
        _DB._kernel_cache = None
        self._dirty = {}
        self._deleted = set()
        self._refresh()
        return True


class _BotClientProxy(_ClientType):
    """kernel.bot_client when an inline bot is configured.

    Honest slice: identity (get_me resolves the bot, not the owner)
    and inline-message edits (Rust executes those as the bot).
    Sending as the bot is not wired through the sidecar RPC, so it
    raises NotImplementedError instead of silently sending as the
    user. Use inline forms for bot-delivered messages."""

    def __init__(self, username):
        object.__setattr__(self, "_username", username)

    @property
    def username(self):
        return object.__getattribute__(self, "_username")

    async def get_me(self):
        return await _CLIENT.get_entity(self.username)

    async def edit_message(self, entity=None, message=None, text=None,
                           *args, **kwargs):
        if kwargs.get("inline_message_id") is None and \
                _is_inline_message_id(entity):
            kwargs["inline_message_id"] = entity
            entity = 0
            if text is None and isinstance(message, str):
                text, message = message, None
        if kwargs.get("inline_message_id") is None:
            raise NotImplementedError(
                "bot_client.edit_message needs inline_message_id in RCUB; "
                "plain bot edits are not wired through the sidecar")
        return await _edit_inline_message(
            kwargs["inline_message_id"], text, kwargs)

    async def edit_rich_message(self, entity=None, message=None,
                                *args, **kwargs):
        if kwargs.get("inline_message_id") is None:
            raise NotImplementedError(
                "bot_client.edit_rich_message needs inline_message_id "
                "in RCUB")
        return await _CLIENT.edit_rich_message(
            entity or 0, message, *args, **kwargs)

    async def send_message(self, *args, **kwargs):
        raise NotImplementedError(
            "bot_client.send_message is not wired through the RCUB "
            "sidecar; use an inline/rich form (bot-delivered) or "
            "kernel.client (user-delivered)")

    send_file = send_message
    send_photo = send_message
    send_document = send_message

    async def __call__(self, request, *args, **kwargs):
        raise NotImplementedError(
            "raw bot_client requests are not wired through the RCUB "
            "sidecar; use kernel.client or an inline form edit")

    def __bool__(self):
        return True

    def __repr__(self):
        return "<BotClientProxy @%s>" % self.username


class _Kernel(_KernelType):
    VERSION = _VERSION
    version = _VERSION

    def __init__(self):
        self.config = _KernelConfigDict()
        self.custom_prefix = _PREFIX
        self.prefix = _PREFIX
        self.lang = _LANG
        self.client = _CLIENT
        self.db = _DB
        self.db_manager = _DB
        self.register = _REGISTER
        self.inline = _INLINE
        self.allmodules = _ALLMODULES
        self.logger = _ModuleLogger("kernel")
        self._bot_client = None
        self.command_handlers = {}
        self.aliases = {}
        self.modules = {}
        self.cache = _KernelCache()
        self.MODULES_LOADED_DIR = _MODULES_DIR
        self.MODULES_DIR = os.path.dirname(
            os.path.abspath(_MODULES_DIR))
        self.LOGS_DIR = os.path.join(self.MODULES_DIR, "logs")
        self.DB_FILE = _DB_PATH

    @property
    def CONFIG_FILE(self):
        return _DB._kernel_config_path()

    @property
    def inline_bot_username(self):
        return (self.config.get("inline_bot_username")
                or os.environ.get("RCUB_INLINE_BOT_USERNAME") or "")

    def is_bot_available(self):
        return bool(self.inline_bot_username)

    @property
    def bot_client(self):
        username = self.inline_bot_username
        if not username:
            return None
        if self._bot_client is None or \
                self._bot_client.username != username:
            self._bot_client = _BotClientProxy(username)
        return self._bot_client

    @property
    def inline_bot(self):
        return self.bot_client

    def is_admin(self, sender_id):
        try:
            sender_id = abs(int(sender_id))
        except (TypeError, ValueError):
            return False
        return sender_id == _STATE.owner_id or sender_id in \
            _security_db_list("sudo", _DB)

    async def is_sudo(self, user_id=None):
        if user_id is None:
            return False
        try:
            user_id = abs(int(user_id))
        except (TypeError, ValueError):
            return False
        return user_id == _STATE.owner_id or user_id in \
            _security_db_list("sudo", _DB)

    async def is_admin_async(self, user_id=None):
        return self.is_admin(user_id)

    async def is_allow(self, *args, allow_user=None, **kwargs):
        # MCUB: is_allow(call_type, call_target, user_id, context=,
        # allow_user=). Legacy RCUB: is_allow(sender_id).
        if len(args) == 1 and isinstance(args[0], (int, type(None))):
            sender_id = args[0]
            return self.is_admin(sender_id) or \
                abs(int(sender_id or 0)) in \
                _security_db_list("support", _DB)
        user_id = args[2] if len(args) > 2 else kwargs.get("user_id")
        if user_id is None:
            return False
        if allow_user == "all":
            return True
        if isinstance(allow_user, (list, tuple, set)):
            if abs(int(user_id)) in [abs(int(x)) for x in allow_user
                                     if str(x).lstrip("-").isdigit()]:
                return True
        elif isinstance(allow_user, int) and \
                abs(int(user_id)) == abs(allow_user):
            return True
        return self.is_admin(user_id) or abs(int(user_id or 0)) in \
            _security_db_list("support", _DB)

    async def handle_error(self, error, source="unknown",
                           message=None, event=None, context=None):
        label = message or context or source or "error"
        self.logger.error("%s: %r" % (label, error))
        return False

    def log_error(self, message):
        self.logger.error(str(message))

    async def log_error_async(self, message):
        self.logger.error(str(message))

    async def log_error_from_exc(self, source="unknown"):
        self.logger.error("%s: %s" % (source, traceback.format_exc()))

    def log_debug(self, message):
        self.logger.debug(str(message))

    @property
    def ADMIN_ID(self):
        return _STATE.owner_id

    def get_prefix_for_sender(self, sender_id=None):
        return _PREFIX

    def lookup_module(self, name):
        return _ALLMODULES.lookup(name)

    async def db_get(self, module, key, default=None):
        return await _DB.db_get(module, key, default)

    async def db_set(self, module, key, value):
        await _DB.db_set(module, key, value)

    async def get_module_config(self, name, default=None):
        config = _DB.get_config(name)
        return config if config else (
            default if default is not None else config)

    async def delete_module_config(self, name):
        _STATE.config_schemas.pop(name, None)
        return _DB.delete_config(name)

    async def get_module_config_key(self, name, key, default=None):
        return _DB.get_config(name).get(key, default)

    async def set_module_config_key(self, name, key, value):
        config = _DB.get_config(name)
        config[key] = value
        _DB.set_config(name, config)
        return True

    async def delete_module_config_key(self, name, key):
        config = _DB.get_config(name)
        if key not in config:
            return False
        config.pop(key, None)
        _DB.set_config(name, config)
        return True

    async def update_module_config(self, name, updates):
        config = _DB.get_config(name)
        config.update(dict(updates or {}))
        _DB.set_config(name, config)
        return True

    async def get_all_module_names_with_config(self):
        names = set(_DB._data.get("config") or {})
        names.update(
            (_DB._kernel_config().get("module_configs") or {}).keys())
        return sorted(names)

    async def save_module_config(self, name, data=None):
        if data is None:
            instance = _ALLMODULES.lookup(name)
            cfg = getattr(instance, "config", None) if instance else None
            data = cfg.to_dict() if cfg is not None else {}
        _DB.set_config(name, data)
        return True

    def store_module_config_schema(self, name, schema):
        _STATE.config_schemas[name] = schema
        return True

    def save_config(self):
        return self.config.save()

    @property
    def inline_form(self):
        return _INLINE.form

    @property
    def loaded_modules(self):
        return {i.name: i for i in _STATE.instances}

    @property
    def system_modules(self):
        return {name: types.SimpleNamespace(
                    name=name, system=True, _class_instance=None)
                for name in _SYSTEM_MODULE_NAMES}

    async def reply_with_html(self, event, text, **kwargs):
        return await event.reply(text, **kwargs)

    @property
    def strings(self):
        return Strings({"name": "kernel"}, lang=self.lang)

    def get_module_strings(self, module_name, locale=None):
        return Strings({"name": module_name},
                       lang=locale or self.lang)

    def get_kernel_strings(self, locale=None):
        return Strings({"name": "kernel"}, lang=locale or self.lang)

    def get_langpacks(self, locale=None):
        return get_langpacks(locale)

    def raw_text(self, message):
        """Original: Telethon html.unparse(message, entities) —
        HTML form of the message, plain string escaped."""
        if message is None:
            return ""
        if isinstance(message, str):
            return _escape_html(message)
        html_text = getattr(message, "html_text", None)
        if isinstance(html_text, str) and html_text:
            return html_text
        text = getattr(message, "message", None)
        if not isinstance(text, str):
            text = getattr(message, "text", "") or ""
        entities = getattr(message, "entities", None) or []
        if entities:
            return self.format_with_html(text, entities)
        return _escape_html(text)

    def format_with_html(self, text, entities=None):
        if not text:
            return ""
        if not entities:
            return _escape_html(str(text))
        return _entities_to_html(str(text), entities)

    def html_text(self, message):
        if message is None:
            return ""
        return getattr(message, "html_text", None) \
            or self.raw_text(message)


_KERNEL = _Kernel()


# --------------------------------------------------------------------------
# Per-module isolation facades (audit_full/07 P0-2, original
# core/lib/loader/kernel_proxy.py). Modules never receive the shared
# _KERNEL/_CLIENT/_DB/_REGISTER objects: protected kernel registries
# and private names raise CallInsecure, db access is scoped to the
# module's own namespace, config writes are module-scoped until
# save_config(), dangerous client methods are denied.
# Documented RCUB deviations from the original proxy: client.on /
# add_event_handler / parse_mode stay available (RCUB watcher
# registration path + heroku ports), and a small set of shared
# loader namespaces is read-only readable (heroku.forums channel id,
# security sudo/support lists, loader prefixes) - writes still deny.
# --------------------------------------------------------------------------

# "loader"/"_loader" are deliberately absent (MCUB testing
# dbbab62 parity): _loader is still denied by the underscore rule
# in the proxy, and there is no raw kernel.loader in the sidecar
# to expose, so kernel.loader is a plain AttributeError.
PROTECTED_KERNEL_NAMES = frozenset({
    "loaded_modules", "system_modules", "command_handlers",
    "bot_command_handlers", "command_owners", "bot_command_owners",
    "command_metadata", "command_docs", "guest_handler",
    "guest_handler_owners", "guest_handler_docs",
    "guest_handler_aliases", "inline_handlers",
    "inline_handlers_owners", "callback_handlers",
    "callback_permissions", "inline_callback_map",
    "_inline_temp_map", "_inline_temp_uuids",
    "_class_module_instances",
    "load_module_from_file", "load_system_modules",
    "load_user_modules", "reload_module", "unload_module",
    "unregister_module_commands", "current_loading_module",
    "error_load_modules", "_log", "_inline_cb_lock",
})

_CLIENT_DANGEROUS_METHODS = frozenset({
    "disconnect", "disconnect_coro", "reconnect", "connect",
    "run_until_disconnected", "logout", "log_out", "qr_login",
    "sign_out", "sign_in", "sign_up", "start", "send_code_request",
    "session", "session_name", "session_path", "api_id", "api_hash",
    "phone", "phone_code_hash", "authorization_key",
    "list_event_handlers", "protection_mode", "set_protection_mode",
    "set_protection_policy", "add_event_middleware",
    "remove_event_middleware", "add_request_middleware",
    "remove_request_middleware", "remove_module_handlers",
    "set_proxy", "set_receive_updates", "takeout", "end_takeout",
    "_client", "_session", "_sender", "_dc_id",
})

_DB_DANGEROUS_METHODS = frozenset({
    "close", "drop_db", "delete_db", "remove_db", "execute", "cur",
    "cursor", "conn", "connection", "_conn", "_cursor", "_close",
    "_data", "_path",
})

_SHARED_DB_READ_NAMESPACES = frozenset({
    "heroku.forums", "hikka.loader", "heroku.loader", "loader",
    "hikka.security", "heroku.security", "security",
    "core.security", "rcub.security", "ataraxia.security",
    "elys.security",
})


def _own_names(module_name, instance=None):
    names = {str(module_name or "").lower()}
    if instance is not None:
        names.add(str(getattr(instance, "name", "") or "").lower())
        names.add(type(instance).__name__.lower())
        names.add(str(getattr(instance, "_rcub_stem", "") or "").lower())
    names.discard("")
    return names


def _wrap_foreign_module(target, owner_name, instance=None):
    """MCUB kernel_proxy module-object wrapping for lookup paths.

    Foreign instances go through the mcub compat's
    _mcub_wrap_module_object (resolved from globals at call time,
    since compats load lazily; raw fallback when mcub is not
    loaded). Self-lookup stays identity, and libraries stay raw:
    they are shared-by-design objects import_lib hands out, not
    module instances. A plain module object (the hikka.loader
    _ALLMODULES.lookup returns) wraps to None, as upstream
    allmodules never exposes the loader. Internal
    _ALLMODULES.lookup callers are untouched."""
    if target is None or target is instance:
        return target
    if isinstance(target, Library):
        return target
    if instance is None:
        # Caller known only by name (kernel proxy built without
        # an instance): a name match is the self-lookup. With a
        # real instance, identity above is the only exemption -
        # name matching would also exempt a foreign instance of
        # the same class/name.
        own = _own_names(owner_name, None)
        target_names = {
            str(getattr(target, "name", "") or "").lower(),
            type(target).__name__.lower(),
            str(getattr(target, "_rcub_stem", "") or "").lower(),
        }
        if own & (target_names - {""}):
            return target
    wrap = globals().get("_mcub_wrap_module_object")
    if not callable(wrap):
        return target
    return wrap(target, owner_name=owner_name)


class _ConfigProxy:
    """kernel.config for user modules: reads fall through to the
    live kernel config (sensitive keys hidden), writes stay in a
    module-scoped override dict until kernel.save_config() flushes
    them to config.json (sensitive keys can never be written)."""

    def __init__(self, module_name):
        object.__setattr__(self, "_module_name", module_name)
        object.__setattr__(self, "_overrides", {})
        object.__setattr__(self, "_deleted", set())

    @property
    def module_name(self):
        return object.__getattribute__(self, "_module_name")

    def _deny(self, name):
        raise CallInsecure(name, self.module_name)

    def _merged(self):
        merged = {k: v for k, v in _KERNEL.config.items()
                  if k not in _SENSITIVE_CONFIG_KEYS}
        for key in object.__getattribute__(self, "_deleted"):
            merged.pop(key, None)
        merged.update(object.__getattribute__(self, "_overrides"))
        return merged

    def get(self, key, default=None):
        if key in _SENSITIVE_CONFIG_KEYS:
            return default
        return self._merged().get(key, default)

    def __getitem__(self, key):
        if key in _SENSITIVE_CONFIG_KEYS:
            self._deny("config[%r]" % key)
        return self._merged()[key]

    def __contains__(self, key):
        return key in self._merged()

    def __len__(self):
        return len(self._merged())

    def __iter__(self):
        return iter(self._merged())

    def keys(self):
        return self._merged().keys()

    def values(self):
        return self._merged().values()

    def items(self):
        return self._merged().items()

    def __setitem__(self, key, value):
        if key in _SENSITIVE_CONFIG_KEYS:
            self._deny("config[%r]" % key)
        object.__getattribute__(self, "_overrides")[key] = _jsonable(value)
        object.__getattribute__(self, "_deleted").discard(key)

    def __delitem__(self, key):
        if key in _SENSITIVE_CONFIG_KEYS:
            self._deny("config[%r]" % key)
        overrides = object.__getattribute__(self, "_overrides")
        if key in overrides:
            del overrides[key]
        elif key in _KERNEL.config:
            object.__getattribute__(self, "_deleted").add(key)
        else:
            raise KeyError(key)

    def update(self, *args, **kwargs):
        for key, value in dict(*args, **kwargs).items():
            self[key] = value

    def pop(self, key, *args):
        value = self.get(key, _UNSET)
        if value is _UNSET:
            if args:
                return args[0]
            raise KeyError(key)
        del self[key]
        return value

    def setdefault(self, key, default=None):
        if key not in self:
            self[key] = default
        return self[key]

    def clear(self):
        object.__getattribute__(self, "_overrides").clear()
        object.__getattribute__(self, "_deleted").clear()

    def flush(self):
        overrides = object.__getattribute__(self, "_overrides")
        deleted = object.__getattribute__(self, "_deleted")
        for key in list(overrides) + list(deleted):
            if key in _SENSITIVE_CONFIG_KEYS:
                self._deny("config[%r]" % key)
        for key in deleted:
            if key in _KERNEL.config:
                del _KERNEL.config[key]
        for key, value in overrides.items():
            _KERNEL.config[key] = value
        result = _KERNEL.save_config()
        overrides.clear()
        deleted.clear()
        return result

    def __repr__(self):
        return repr(self._merged())


class _ModuleDbProxy:
    """self.db scoped to the module namespace (own name / class
    name / file stem). Cross-module access raises CallInsecure;
    shared loader namespaces are read-only (see header)."""

    def __init__(self, module_name, instance=None):
        object.__setattr__(self, "_module_name", module_name)
        object.__setattr__(self, "_instance", instance)

    @property
    def module_name(self):
        return object.__getattribute__(self, "_module_name")

    def _deny(self, name):
        raise CallInsecure(name, self.module_name)

    def _is_own(self, owner):
        return str(owner or "").lower() in _own_names(
            self.module_name,
            object.__getattribute__(self, "_instance"))

    def _check_read(self, owner):
        if self._is_own(owner):
            return
        if str(owner or "").lower() in _SHARED_DB_READ_NAMESPACES:
            return
        self._deny("db[%r]" % (owner,))

    def _check_write(self, owner):
        if not self._is_own(owner):
            self._deny("db[%r]" % (owner,))

    def get(self, owner, key=None, default=None):
        # Scoped 1-arg form db.get("key") only when key omitted;
        # 2/3-arg form is (owner, key[, default]) and cross-module
        # access is checked, never reinterpreted as own key.
        if key is None:
            return _DB.get(self.module_name, owner, default)
        self._check_read(owner)
        return _DB.get(owner, key, default)

    def set(self, owner, key, value=_UNSET):
        # Scoped 2-arg form db.set("key", value); explicit
        # db.set(owner, key, None) writes None to owner (checked).
        if value is _UNSET:
            return _DB.set(self.module_name, owner, key)
        self._check_write(owner)
        return _DB.set(owner, key, value)

    def delete(self, owner, key=None):
        self._check_write(owner)
        return _DB.delete(owner, key)

    def pointer(self, owner, key, default=None, item_type=None):
        self._check_write(owner)
        return _DB.pointer(owner, key, default, item_type)

    def __getitem__(self, owner):
        self._check_read(owner)
        if self._is_own(owner):
            return _DB[owner]
        return dict(_DB.get(owner) or {})

    def __setitem__(self, owner, value):
        self._check_write(owner)
        _DB[owner] = value

    def setdefault(self, owner, default=None):
        self._check_write(owner)
        return _DB.setdefault(owner, default)

    def keys(self):
        bucket = _DB.get(self.module_name) or {}
        return list(bucket.keys()) if isinstance(bucket, dict) else []

    def save(self):
        return _DB.save()

    async def db_get(self, module, key, default=None):
        self._check_read(module)
        return await _DB.db_get(module, key, default)

    async def db_set(self, module, key, value):
        self._check_write(module)
        await _DB.db_set(module, key, value)

    async def db_delete(self, module, key):
        self._check_write(module)
        await _DB.db_delete(module, key)

    async def db_get_module_keys(self, module):
        self._check_read(module)
        return await _DB.db_get_module_keys(module)

    async def async_get(self, module, key, default=None):
        self._check_read(module)
        return await _DB.async_get(module, key, default)

    async def async_set(self, module, key, value):
        self._check_write(module)
        await _DB.async_set(module, key, value)

    def get_config(self, module):
        self._check_read(module)
        return _DB.get_config(module)

    def set_config(self, module, data):
        self._check_write(module)
        return _DB.set_config(module, data)

    def is_installed(self, module):
        self._check_read(module)
        return _DB.is_installed(module)

    def mark_installed(self, module):
        self._check_write(module)
        return _DB.mark_installed(module)

    # Asset channel (hikka/heroku/ataraxia Database surface):
    # call self.db.store_asset/fetch_asset/ensure_content_channel.
    async def store_asset(self, message, *args, **kwargs):
        return await _DB.store_asset(message, *args, **kwargs)

    async def fetch_asset(self, asset_id, *args, **kwargs):
        return await _DB.fetch_asset(asset_id, *args, **kwargs)

    async def ensure_content_channel(self, *args, **kwargs):
        return await _DB.ensure_content_channel(*args, **kwargs)

    def flush(self):
        flush = getattr(_DB, "flush", None)
        return flush() if callable(flush) else _DB.save()

    def update(self, *args, **kwargs):
        return _DB.update(*args, **kwargs)

    def __getattr__(self, name):
        if name == "__origin__":
            return "<file>"
        if name in _DB_DANGEROUS_METHODS or name.startswith("_"):
            self._deny(name)
        raise AttributeError(
            "db.%s is not available to modules in RCUB" % name)

    def __setattr__(self, name, value):
        if name == "__origin__":
            object.__setattr__(self, name, value)
            return
        self._deny(name)

    def __repr__(self):
        return "<DatabaseProxy module=%r>" % self.module_name


class _ModuleClientProxy(_ClientType):
    """self.client: Telethon-shaped RPC client minus session-
    destructive methods (original _CLIENT_DANGEROUS_METHODS, minus
    the RCUB watcher/parse-mode surface documented in the header)."""

    _ALLOWED_PRIVATE = frozenset({
        "_parse_message_text", "_get_response_message",
    })
    _SETTABLE = frozenset({"parse_mode", "convert_emoji", "tg_id"})

    def __init__(self, module_name):
        object.__setattr__(self, "_module_name", module_name)

    @property
    def module_name(self):
        return object.__getattribute__(self, "_module_name")

    def _deny(self, name):
        raise CallInsecure(name, self.module_name)

    def __getattribute__(self, name):
        if name in ("module_name", "_deny", "__class__", "__repr__",
                    "__dir__", "__call__", "_ALLOWED_PRIVATE",
                    "_SETTABLE"):
            return object.__getattribute__(self, name)
        if name in _CLIENT_DANGEROUS_METHODS:
            object.__getattribute__(self, "_deny")(name)
        if name == "__origin__":
            return getattr(_CLIENT, name, "<file>")
        if name.startswith("_") and name not in \
                object.__getattribute__(self, "_ALLOWED_PRIVATE"):
            if name.startswith("__") and name.endswith("__"):
                raise AttributeError(name)
            object.__getattribute__(self, "_deny")(name)
        return getattr(_CLIENT, name)

    async def __call__(self, request, *args, **kwargs):
        return await _CLIENT(request, *args, **kwargs)

    def __setattr__(self, name, value):
        if name == "__origin__" or name in \
                object.__getattribute__(self, "_SETTABLE"):
            setattr(_CLIENT, name, value)
            return
        object.__getattribute__(self, "_deny")(name)

    def __delattr__(self, name):
        if name == "__origin__":
            try:
                delattr(_CLIENT, name)
            except AttributeError:
                pass
            return
        object.__getattribute__(self, "_deny")(name)

    def __repr__(self):
        return "<ClientProxy module=%r>" % self.module_name


class _ModuleRegisterProxy(_RegisterType):
    """self.register / kernel.register: registration goes through
    the real register, but kernel backdoor and unregistering other
    modules' commands are denied. module_name may be a callable
    (functional style: resolved from the loading module)."""

    def __init__(self, module_name, instance=None):
        object.__setattr__(self, "_module_name", module_name)
        object.__setattr__(self, "_instance", instance)

    @property
    def module_name(self):
        name = object.__getattribute__(self, "_module_name")
        if callable(name):
            return name() or "runtime"
        return name

    def _deny(self, name):
        raise CallInsecure(name, self.module_name)

    def _is_own_entry(self, entry):
        if not isinstance(entry, dict):
            return False
        owner = str(entry.get("module") or "").lower()
        if owner in _own_names(
                self.module_name,
                object.__getattribute__(self, "_instance")):
            return True
        handler = entry.get("handler")
        instance = object.__getattribute__(self, "_instance")
        return instance is not None and \
            getattr(handler, "__self__", None) is instance

    def unregister_command(self, name):
        entry = _STATE.commands.get(str(name).lower())
        if entry is not None and not self._is_own_entry(entry):
            self._deny("unregister_command(%r)" % (name,))
        return _REGISTER.unregister_command(name)

    def unregister_event(self, handler):
        own = [e for e in _STATE.event_handlers
               if e.get("handler") is handler]
        if own and not any(self._is_own_entry(e) for e in own):
            self._deny("unregister_event")
        return _REGISTER.unregister_event(handler)

    def __getattribute__(self, name):
        if name in ("module_name", "_deny", "_is_own_entry",
                    "unregister_command", "unregister_event",
                    "__class__", "__repr__", "__dir__"):
            return object.__getattribute__(self, name)
        if name in ("kernel", "_kernel") or (
                name.startswith("_")
                and not (name.startswith("__") and name.endswith("__"))):
            object.__getattribute__(self, "_deny")(name)
        return getattr(_REGISTER, name)

    def __setattr__(self, name, value):
        if name == "__origin__":
            object.__setattr__(self, name, value)
            return
        object.__getattribute__(self, "_deny")(name)

    def __repr__(self):
        return "<ModuleRegisterProxy module=%r>" % self.module_name


class _ModuleAllModulesProxy:
    """self.allmodules without raw db/client backdoors."""

    def __init__(self, module_name, instance, db, client):
        object.__setattr__(self, "_module_name", module_name)
        object.__setattr__(self, "_instance", instance)
        object.__setattr__(self, "_db", db)
        object.__setattr__(self, "_client", client)

    @property
    def modules(self):
        owner = object.__getattribute__(self, "_module_name")
        instance = object.__getattribute__(self, "_instance")
        return [_wrap_foreign_module(item, owner, instance)
                for item in list(_STATE.instances)]

    @property
    def commands(self):
        return {name: entry["handler"]
                for name, entry in _STATE.commands.items()}

    @property
    def db(self):
        return object.__getattribute__(self, "_db")

    @property
    def client(self):
        return object.__getattribute__(self, "_client")

    @property
    def inline(self):
        return _INLINE

    @property
    def libraries(self):
        return list(_LIBRARIES)

    @property
    def security(self):
        return SecurityChecker(self.client, self.db)

    def lookup(self, name):
        return _wrap_foreign_module(
            _ALLMODULES.lookup(name),
            object.__getattribute__(self, "_module_name"),
            object.__getattribute__(self, "_instance"))

    def get_prefix(self):
        return _PREFIX

    def get_prefixes(self, event=None):
        return [_PREFIX]

    async def load_module(self, *args, **kwargs):
        return False

    async def unload_module(self, name=None, *args, **kwargs):
        instance = object.__getattribute__(self, "_instance")
        target = name if isinstance(name, _BaseModule) else \
            _ALLMODULES.lookup(str(name or ""))
        if target is None or target is not instance:
            raise CallInsecure(
                "unload_module(%r)" % (name,),
                object.__getattribute__(self, "_module_name"))
        return await _unload_instance(target)


class _ModuleKernelProxy(_KernelType):
    """self.kernel: safe facade (original ModuleKernelProxy).
    Protected registries/private names raise CallInsecure; use
    lookup_module / loaded_modules_view / system_modules_view /
    loaded_module_names for read-only introspection."""

    _LOCAL = frozenset({
        "module_name", "is_protected", "lookup_module",
        "get_loaded_module", "iter_loaded_module_names",
        "loaded_module_names", "loaded_modules_view",
        "system_modules_view", "client", "bot_client", "inline_bot",
        "register", "db", "db_manager", "config", "allmodules",
        "aliases", "save_config", "db_get", "db_set", "db_delete",
        "get_module_config", "save_module_config",
        "delete_module_config", "get_module_config_key",
        "set_module_config_key", "delete_module_config_key",
        "update_module_config", "get_all_module_names_with_config",
        "store_module_config_schema", "_deny", "_check_own",
        "__class__", "__repr__", "__dir__",
    })

    def __init__(self, module_name, instance=None):
        object.__setattr__(self, "_module_name", module_name)
        object.__setattr__(self, "_instance", instance)
        object.__setattr__(self, "_state", {})
        object.__setattr__(self, "_client_proxy",
                           _ModuleClientProxy(module_name))
        object.__setattr__(self, "_db_proxy",
                           _ModuleDbProxy(module_name, instance))
        object.__setattr__(self, "_register_proxy",
                           _ModuleRegisterProxy(module_name, instance))
        object.__setattr__(self, "_config_proxy",
                           _ConfigProxy(module_name))
        object.__setattr__(self, "_allmodules_proxy",
                           _ModuleAllModulesProxy(
                               module_name, instance,
                               object.__getattribute__(self, "_db_proxy"),
                               object.__getattribute__(
                                   self, "_client_proxy")))

    @property
    def module_name(self):
        return object.__getattribute__(self, "_module_name")

    def is_protected(self, name):
        return name in PROTECTED_KERNEL_NAMES or name.startswith("_")

    def _deny(self, name):
        raise CallInsecure(name, self.module_name)

    def _check_own(self, name, what):
        if str(name or "").lower() not in _own_names(
                self.module_name,
                object.__getattribute__(self, "_instance")):
            self._deny("%s(%r)" % (what, name))

    @property
    def client(self):
        return object.__getattribute__(self, "_client_proxy")

    @property
    def bot_client(self):
        return _KERNEL.bot_client

    @property
    def inline_bot(self):
        return _KERNEL.bot_client

    @property
    def register(self):
        return object.__getattribute__(self, "_register_proxy")

    @property
    def db(self):
        return object.__getattribute__(self, "_db_proxy")

    @property
    def db_manager(self):
        return object.__getattribute__(self, "_db_proxy")

    @property
    def config(self):
        return object.__getattribute__(self, "_config_proxy")

    @property
    def allmodules(self):
        return object.__getattribute__(self, "_allmodules_proxy")

    @property
    def aliases(self):
        return types.MappingProxyType(dict(_STATE.aliases))

    def save_config(self):
        return object.__getattribute__(self, "_config_proxy").flush()

    async def db_get(self, module, key, default=None):
        self._check_own(module, "db_get")
        return await _DB.db_get(module, key, default)

    async def db_set(self, module, key, value):
        self._check_own(module, "db_set")
        await _DB.db_set(module, key, value)

    async def db_delete(self, module, key):
        self._check_own(module, "db_delete")
        await _DB.db_delete(module, key)

    async def get_module_config(self, name, default=None):
        self._check_own(name, "get_module_config")
        return await _KERNEL.get_module_config(name, default)

    async def delete_module_config(self, name):
        self._check_own(name, "delete_module_config")
        return await _KERNEL.delete_module_config(name)

    async def get_module_config_key(self, name, key, default=None):
        self._check_own(name, "get_module_config_key")
        return await _KERNEL.get_module_config_key(name, key, default)

    async def set_module_config_key(self, name, key, value):
        self._check_own(name, "set_module_config_key")
        return await _KERNEL.set_module_config_key(name, key, value)

    async def delete_module_config_key(self, name, key):
        self._check_own(name, "delete_module_config_key")
        return await _KERNEL.delete_module_config_key(name, key)

    async def update_module_config(self, name, updates):
        self._check_own(name, "update_module_config")
        return await _KERNEL.update_module_config(name, updates)

    async def get_all_module_names_with_config(self):
        return await _KERNEL.get_all_module_names_with_config()

    async def save_module_config(self, name, data=None):
        self._check_own(name, "save_module_config")
        return await _KERNEL.save_module_config(name, data)

    def store_module_config_schema(self, name, schema):
        self._check_own(name, "store_module_config_schema")
        return _KERNEL.store_module_config_schema(name, schema)

    def lookup_module(self, name, all_loaded=False):
        return _wrap_foreign_module(
            _ALLMODULES.lookup(name), self.module_name,
            object.__getattribute__(self, "_instance"))

    get_loaded_module = lookup_module

    def iter_loaded_module_names(self):
        names = {i.name for i in _STATE.instances}
        names.update(_SYSTEM_MODULE_NAMES)
        return tuple(sorted(names))

    @property
    def loaded_module_names(self):
        return self.iter_loaded_module_names()

    @property
    def loaded_modules_view(self):
        instance = object.__getattribute__(self, "_instance")
        return types.MappingProxyType(
            {i.name: _wrap_foreign_module(
                i, self.module_name, instance)
             for i in _STATE.instances})

    @property
    def system_modules_view(self):
        return types.MappingProxyType(_KERNEL.system_modules)

    def __getattribute__(self, name):
        if name in object.__getattribute__(self, "_LOCAL"):
            return object.__getattribute__(self, name)
        if name in PROTECTED_KERNEL_NAMES or (
                name.startswith("_")
                and not (name.startswith("__") and name.endswith("__"))):
            object.__getattribute__(self, "_deny")(name)
        state = object.__getattribute__(self, "_state")
        if name in state:
            return state[name]
        return getattr(_KERNEL, name)

    def __setattr__(self, name, value):
        if name in PROTECTED_KERNEL_NAMES or (
                name.startswith("_")
                and not (name.startswith("__") and name.endswith("__"))):
            object.__getattribute__(self, "_deny")(name)
        object.__getattribute__(self, "_state")[name] = value

    def __delattr__(self, name):
        object.__getattribute__(self, "_deny")(name)

    def __repr__(self):
        return "<ModuleKernelProxy module=%r>" % self.module_name


def _module_facades(module_name, instance):
    """(kernel, client, db, register, allmodules) proxies for one
    module instance; kernel proxy owns the shared sub-proxies."""
    kernel = _ModuleKernelProxy(module_name, instance)
    return kernel, kernel.client, kernel.db, kernel.register, \
        kernel.allmodules



# --------------------------------------------------------------------------
# Decorators: MCUB (module_base) + Hikka (loader) + security
# --------------------------------------------------------------------------

def _mark(func, attr, value):
    if not hasattr(func, attr):
        setattr(func, attr, [])
    getattr(func, attr).append(value)
    return func


def _validate_doc_kwargs(kwargs):
    invalid = [k for k in kwargs if not k.startswith("doc_")]
    if invalid:
        raise TypeError("unexpected keyword argument %r" % invalid[0])
    return kwargs


def mcub_command(pattern=None, *, alias=None, doc=None, doc_ru=None,
                 doc_en=None, **doc_kwargs):
    meta = {"alias": alias, "doc": doc, "doc_ru": doc_ru, "doc_en": doc_en}
    meta.update(_validate_doc_kwargs(doc_kwargs))
    if callable(pattern):
        func = pattern
        return _mark(func, "_mcub_commands",
                     (_command_name_from_attr(func.__name__), meta))

    def decorator(func):
        name = pattern or _command_name_from_attr(func.__name__)
        return _mark(func, "_mcub_commands", (name, meta))
    return decorator


def mcub_bot_command(pattern=None, *, alias=None, doc=None, doc_ru=None,
                 doc_en=None, **doc_kwargs):
    meta = {"alias": alias, "doc": doc, "doc_ru": doc_ru, "doc_en": doc_en}
    meta.update(_validate_doc_kwargs(doc_kwargs))
    if callable(pattern):
        func = pattern
        return _mark(func, "_mcub_bot_commands",
                     (_command_name_from_attr(func.__name__), meta))

    def decorator(func):
        name = pattern or _command_name_from_attr(func.__name__)
        return _mark(func, "_mcub_bot_commands", (name, meta))
    return decorator


def mcub_guest_command(pattern=None, *, alias=None, doc=None, doc_ru=None,
                 doc_en=None, **doc_kwargs):
    meta = {"alias": alias, "doc": doc, "doc_ru": doc_ru, "doc_en": doc_en}
    meta.update(_validate_doc_kwargs(doc_kwargs))
    if callable(pattern):
        func = pattern
        return _mark(func, "_mcub_guest_commands",
                     (_command_name_from_attr(func.__name__), meta))

    def decorator(func):
        name = pattern or _command_name_from_attr(func.__name__)
        return _mark(func, "_mcub_guest_commands", (name, meta))
    return decorator


def mcub_inline(pattern=None):
    if callable(pattern):
        func = pattern
        return _mark(func, "_mcub_inline",
                     _command_name_from_attr(func.__name__))

    def decorator(func):
        return _mark(func, "_mcub_inline",
                     pattern or _command_name_from_attr(func.__name__))
    return decorator


def mcub_callback(func=None, *, ttl=900):
    def decorator(f):
        return _mark(f, "_mcub_callbacks", {"ttl": ttl})
    return decorator(func) if func is not None else decorator


def mcub_watcher(func=None, *, bot_client=False, **tags):
    def decorator(f):
        return _mark(f, "_mcub_watchers",
                     {"bot_client": bot_client, "tags": tags})
    return decorator(func) if func is not None else decorator


def mcub_loop(interval=60, autostart=True, wait_before=False):
    def decorator(func):
        return _mark(func, "_mcub_loops", {
            "interval": interval, "autostart": autostart,
            "wait_before": wait_before})
    return decorator


def mcub_event(event_type, *args, bot_client=False, **kwargs):
    def decorator(func):
        return _mark(func, "_mcub_events", {
            "event_type": event_type, "args": args,
            "bot_client": bot_client, "kwargs": kwargs})
    return decorator


def mcub_inline_temp(func=None, *, ttl=300, allow_user=None, allow_ttl=100,
                     article=None, data=None):
    def decorator(f):
        return _mark(f, "_mcub_inline_temp", {
            "ttl": ttl, "allow_user": allow_user, "allow_ttl": allow_ttl,
            "article": article, "data": data})
    return decorator(func) if func is not None else decorator


def _simple_marker(attr):
    def decorator_factory(func=None):
        def decorator(f):
            return _mark(f, attr, True)
        return decorator(func) if func is not None else decorator
    return decorator_factory


mcub_method = _simple_marker("_mcub_methods")
mcub_on_install = _simple_marker("_mcub_on_install")
mcub_on_uninstall = _simple_marker("_mcub_uninstall")


def mcub_owner_only(func=None, *, only_admin=False):
    def decorator(f):
        return _mark(f, "_mcub_owner", {"only_admin": only_admin})
    return decorator(func) if func is not None else decorator


def mcub_permissions(func=None, *, log_level="error", **perms):
    def decorator(f):
        return _mark(f, "_mcub_permissions",
                     {"log_level": log_level, **perms})
    return decorator(func) if func is not None else decorator


def mcub_error_handler(func=None, *, log_level="error", reraise=False,
                       message=None):
    def decorator(f):
        return _mark(f, "_mcub_error_handler", {
            "log_level": log_level, "reraise": reraise, "message": message})
    return decorator(func) if func is not None else decorator


# security flags (hikka_compat/security.py values)
OWNER = 1 << 0
SUDO = 1 << 1
SUPPORT = 1 << 2
GROUP_OWNER = 1 << 3
GROUP_ADMIN_ADD_ADMINS = 1 << 4
GROUP_ADMIN_CHANGE_INFO = 1 << 5
GROUP_ADMIN_BAN_USERS = 1 << 6
GROUP_ADMIN_DELETE_MESSAGES = 1 << 7
GROUP_ADMIN_PIN_MESSAGES = 1 << 8
GROUP_ADMIN_INVITE_USERS = 1 << 9
GROUP_ADMIN = 1 << 10
GROUP_MEMBER = 1 << 11
PM = 1 << 12
EVERYONE = 1 << 13
GROUP_ADMIN_ANY = (GROUP_ADMIN_ADD_ADMINS | GROUP_ADMIN_CHANGE_INFO
                   | GROUP_ADMIN_BAN_USERS | GROUP_ADMIN_DELETE_MESSAGES
                   | GROUP_ADMIN_PIN_MESSAGES | GROUP_ADMIN_INVITE_USERS
                   | GROUP_ADMIN)
DEFAULT_PERMISSIONS = OWNER
PUBLIC_PERMISSIONS = GROUP_OWNER | GROUP_ADMIN_ANY | GROUP_MEMBER | PM
ALL_PERMISSIONS = (1 << 14) - 1  # includes EVERYONE: unrestricted means everyone
BITMAP = {"OWNER": OWNER, "SUDO": SUDO, "SUPPORT": SUPPORT,
          "GROUP_OWNER": GROUP_OWNER,
          "GROUP_ADMIN_ADD_ADMINS": GROUP_ADMIN_ADD_ADMINS,
          "GROUP_ADMIN_CHANGE_INFO": GROUP_ADMIN_CHANGE_INFO,
          "GROUP_ADMIN_BAN_USERS": GROUP_ADMIN_BAN_USERS,
          "GROUP_ADMIN_DELETE_MESSAGES": GROUP_ADMIN_DELETE_MESSAGES,
          "GROUP_ADMIN_PIN_MESSAGES": GROUP_ADMIN_PIN_MESSAGES,
          "GROUP_ADMIN_INVITE_USERS": GROUP_ADMIN_INVITE_USERS,
          "GROUP_ADMIN": GROUP_ADMIN, "GROUP_MEMBER": GROUP_MEMBER,
          "PM": PM, "EVERYONE": EVERYONE}


def _sec(func, flags):
    func.security = getattr(func, "security", 0) | OWNER | flags
    return func


def sec_owner(func):
    return _sec(func, OWNER)


def sec_sudo(func):
    return _sec(func, SUDO)


def sec_support(func):
    return _sec(func, SUPPORT)


def sec_group_owner(func):
    return _sec(func, GROUP_OWNER)


def sec_group_admin(func):
    return _sec(func, GROUP_ADMIN)


def sec_group_member(func):
    return _sec(func, GROUP_MEMBER)


def sec_pm(func):
    return _sec(func, PM)


def sec_unrestricted(func):
    return _sec(func, ALL_PERMISSIONS)


def sec_inline_everyone(func):
    return _sec(func, EVERYONE)


class SecurityGroup:
    def __init__(self, name="", users=None, permissions=None):
        self.name = name
        self.users = users or []
        self.permissions = permissions or []


def _security_ids(value):
    """sudo/support list in any stored shape -> [int ids]."""
    ids = []
    if value is None:
        return ids
    if isinstance(value, dict):
        for key in ("id", "user_id", "tg_id"):
            if value.get(key) is not None:
                return _security_ids(value[key])
        for item in value.values():
            ids.extend(_security_ids(item))
        return ids
    if isinstance(value, (list, tuple, set)):
        for item in value:
            ids.extend(_security_ids(item))
        return ids
    if isinstance(value, str):
        for part in re.split(r"[\s,;]+", value.strip()):
            if part.isdigit() and int(part):
                ids.append(int(part))
        return ids
    if isinstance(value, (int, float)) and not isinstance(value, bool):
        return [int(value)] if value and value > 0 else []
    chat_id = _chat_id_from_ref(value)
    return [chat_id] if chat_id and chat_id > 0 else []


def _security_db_list(kind, db=None):
    """sudo/support ids from env + db buckets other loaders write:
    hikka.security/heroku.security/security/... x sudo/support."""
    ids = _security_ids(os.environ.get(
        "RCUB_%s_IDS" % kind.upper()))
    try:
        _cfg = _DB._kernel_config()
    except Exception:
        _cfg = {}
    if isinstance(_cfg, dict):
        for _k in (kind, kind + "_users", kind + "_ids",
                   "admins" if kind == "sudo" else kind):
            ids.extend(_security_ids(_cfg.get(_k)))
    db = db if db is not None else _DB
    owners = ("hikka.security", "heroku.security", "security",
              "core.security", "rcub.security", "hikka", "heroku",
              "hikka.loader", "loader", "ataraxia.security",
              "ataraxia.loader", "ataraxia", "elys.security",
              "elys.loader", "elys")
    keys = (kind, kind + "_users", kind + "_ids", kind + "_list")
    for owner in owners:
        try:
            bucket = db.get(owner)
        except Exception:
            bucket = None
        if isinstance(bucket, dict):
            for key in keys:
                ids.extend(_security_ids(bucket.get(key)))
            groups = bucket.get("groups")
            if isinstance(groups, dict):
                ids.extend(_security_ids(groups.get(kind)))
        for key in keys:
            try:
                ids.extend(_security_ids(db.get(owner, key)))
            except Exception:
                pass
    return list(dict.fromkeys(i for i in ids if i))


_ADMIN_RIGHT_FLAGS = {
    GROUP_ADMIN_ADD_ADMINS: "add_admins",
    GROUP_ADMIN_CHANGE_INFO: "change_info",
    GROUP_ADMIN_BAN_USERS: "ban_users",
    GROUP_ADMIN_DELETE_MESSAGES: "delete_messages",
    GROUP_ADMIN_PIN_MESSAGES: "pin_messages",
    GROUP_ADMIN_INVITE_USERS: "invite_users",
}


class SecurityChecker:
    """Hikka security check against what the event actually carries:
    sender id (owner/sudo/support), chat type (pm/group_member) and
    sender creator/admin_rights when Rust sent them. Unknown admin
    status fails closed; the owner (incl. outgoing) always passes."""

    def __init__(self, client=None, db=None, owner_id=None):
        self.client = client
        self.db = db
        self._owner = owner_id
        self._sudo = None
        self._support = None
        self._sgroups = {}
        self._default_value = None
        self._any_admin = None

    @property
    def owner(self):
        return self._owner or _STATE.owner_id

    @owner.setter
    def owner(self, value):
        self._owner = value

    @property
    def sudo(self):
        if self._sudo is not None:
            return list(self._sudo)
        return _security_db_list("sudo", self.db)

    @sudo.setter
    def sudo(self, value):
        self._sudo = _security_ids(value)

    @property
    def support(self):
        if self._support is not None:
            return list(self._support)
        return _security_db_list("support", self.db)

    @support.setter
    def support(self, value):
        self._support = _security_ids(value)

    @property
    def all_users(self):
        users = set(self.sudo) | set(self.support)
        if self.owner:
            users.add(abs(int(self.owner)))
        return list(users)

    @property
    def groups(self):
        result = []
        db = self.db if self.db is not None else _DB
        for owner in ("heroku.security", "hikka.security", "security",
                      "ataraxia.security", "elys.security"):
            try:
                bucket = db.get(owner, "config") or db.get(owner) or {}
            except Exception:
                bucket = {}
            raw = bucket.get("groups") if isinstance(bucket, dict) else None
            if isinstance(raw, list):
                for group in raw:
                    if isinstance(group, dict):
                        result.append(SecurityGroup(
                            group.get("name", ""),
                            _security_ids(group.get("users")),
                            group.get("permissions") or []))
                if result:
                    break
        return result

    # --- SecurityManager rules API (ataraxia security.py;
    # persisted under ataraxia.security, legacy elys.security
    # bucket still read via Database._legacy_owners) ---
    def _db_or_default(self):
        return self.db if self.db is not None else _DB

    def _rules(self, kind):
        """Persisted tsec rules as a mutable PointerList when the
        db supports it (mutations save), else a plain list copy."""
        db = self._db_or_default()
        try:
            value = db.pointer("ataraxia.security", kind, [])
            if isinstance(value, list):
                return value
        except Exception:
            pass
        try:
            raw = db.get("ataraxia.security", kind, []) or []
        except Exception:
            raw = []
        return list(raw) if isinstance(raw, list) else []

    def _save_rules(self, kind, rules):
        try:
            self._db_or_default().set(
                "ataraxia.security", kind, [dict(r) for r in rules
                                        if isinstance(r, dict)])
        except Exception:
            pass

    @property
    def tsec_user(self):
        return self._rules("tsec_user")

    @tsec_user.setter
    def tsec_user(self, value):
        self._save_rules("tsec_user", list(value or []))

    _tsec_user = tsec_user

    @property
    def tsec_chat(self):
        return self._rules("tsec_chat")

    @tsec_chat.setter
    def tsec_chat(self, value):
        self._save_rules("tsec_chat", list(value or []))

    _tsec_chat = tsec_chat

    @property
    def default(self):
        if self._default_value is not None:
            return self._default_value
        try:
            value = self._db_or_default().get(
                "ataraxia.security", "default", None)
        except Exception:
            value = None
        return value if isinstance(value, int) else DEFAULT_PERMISSIONS

    @default.setter
    def default(self, value):
        self._default_value = value
        try:
            self._db_or_default().set(
                "ataraxia.security", "default", value)
        except Exception:
            pass

    _default = default

    @property
    def any_admin(self):
        if self._any_admin is not None:
            return self._any_admin
        try:
            return bool(self._db_or_default().get(
                "ataraxia.security", "any_admin", False))
        except Exception:
            return False

    @any_admin.setter
    def any_admin(self, value):
        self._any_admin = bool(value)

    def apply_sgroups(self, sgroups):
        """Apply security groups {name: SecurityGroup} (upstream)."""
        self._sgroups = dict(sgroups or {})
        return self._sgroups

    @property
    def sgroups(self):
        if self._sgroups:
            return dict(self._sgroups)
        return {g.name: g for g in self.groups if g.name}

    def _reload_rights(self, force=False):
        """Drop expired tsec rules; owner is implicit in RCUB."""
        now = time.time()
        for kind in ("tsec_user", "tsec_chat"):
            rules = self._rules(kind)
            kept = [r for r in rules if not (
                isinstance(r, dict) and r.get("expires")
                and r["expires"] < now)]
            if len(kept) != len(rules):
                self._save_rules(kind, kept)
        return True

    def add_rule(self, target_type, target, rule, duration=0):
        """Add targeted rule: target_type user|chat, rule like
        "command/ping" / "module/Mod" / "inline/x", duration secs
        (0 = forever). Target may be entity or raw id."""
        if target_type not in ("user", "chat"):
            raise ValueError("Invalid target_type: %s" % target_type)
        rule = str(rule or "")
        if not any(rule.startswith(t) for t in
                   ("command", "module", "inline")):
            raise ValueError("Invalid rule: %s" % rule)
        duration = int(duration or 0)
        if duration < 0:
            raise ValueError("Invalid duration: %s" % duration)
        target_id = getattr(target, "id", None)
        if target_id is None:
            try:
                target_id = int(target)
            except (TypeError, ValueError):
                target_id = _chat_id_from_ref(target)
        kind = "tsec_chat" if target_type == "chat" else "tsec_user"
        rules = self._rules(kind)
        rule_type, _, rule_name = rule.partition("/")
        entry = {
            "target": int(target_id) if target_id else 0,
            "rule_type": rule_type,
            "rule": rule_name,
            "expires": int(time.time() + duration) if duration else 0,
            "entity_name": str(
                getattr(target, "first_name", None)
                or getattr(target, "title", None)
                or getattr(target, "username", None) or ""),
            "entity_url": "tg://user?id=%s" % target_id
            if target_type == "user" and target_id else "",
        }
        rules.append(entry)
        self._save_rules(kind, rules)
        return entry

    def remove_rules(self, target_type, target_id):
        if target_type not in ("user", "chat"):
            return False
        kind = "tsec_chat" if target_type == "chat" else "tsec_user"
        rules = self._rules(kind)
        kept = [r for r in rules if not (
            isinstance(r, dict)
            and int(r.get("target") or 0) == int(target_id))]
        if len(kept) == len(rules):
            return False
        self._save_rules(kind, kept)
        return True

    def remove_rule(self, target_type, target_id, rule_cont):
        if target_type not in ("user", "chat"):
            return False
        kind = "tsec_chat" if target_type == "chat" else "tsec_user"
        rules = self._rules(kind)
        kept = [r for r in rules if not (
            isinstance(r, dict)
            and int(r.get("target") or 0) == int(target_id)
            and r.get("rule") == rule_cont)]
        if len(kept) == len(rules):
            return False
        self._save_rules(kind, kept)
        return True

    def _rule_matches(self, rule, command, module_name=None):
        if not isinstance(rule, dict):
            return False
        if rule.get("expires") and rule["expires"] < time.time():
            return False
        rtype, rname = rule.get("rule_type"), rule.get("rule")
        if rtype in ("command", "inline"):
            return rname == command
        if rtype == "module":
            if module_name:
                return rname == module_name
            entry = _STATE.commands.get(str(command or "").lower())
            if entry is not None:
                handler = entry.get("handler")
                qual = getattr(handler, "__qualname__", "") or ""
                return rname in (entry.get("module"),
                                 qual.split(".")[0])
            return False
        return False

    def check_tsec(self, user_id, command, chat_id=None,
                   module_name=None):
        """True when a security group or tsec rule grants `command`
        to user_id (upstream check_tsec)."""
        try:
            user_id = abs(int(user_id))
        except (TypeError, ValueError):
            return False
        command = str(command or "")
        for group in list(self._sgroups.values()) or self.groups:
            users = _security_ids(getattr(group, "users", None))
            if user_id not in users:
                continue
            for permission in getattr(group, "permissions", None) or []:
                if isinstance(permission, dict):
                    if self._rule_matches(permission, command,
                                          module_name):
                        return True
                elif str(permission) in (command,
                                         "command/" + command):
                    return True
        for rule in self.tsec_user:
            if isinstance(rule, dict) and abs(
                    int(rule.get("target") or 0)) == user_id \
                    and self._rule_matches(rule, command, module_name):
                return True
        if chat_id:
            for rule in self.tsec_chat:
                if isinstance(rule, dict) and int(
                        rule.get("target") or 0) == int(chat_id) \
                        and self._rule_matches(rule, command,
                                               module_name):
                    return True
        return False

    _check_tsec_inline = check_tsec

    async def check_user(self, func, user_id, chat_id=None,
                         **kwargs):
        """Ataraxia check_user: may user_id run func (callable or
        mask) with no message? Owner/sudo/support, tsec/group
        rules, EVERYONE and PM/GROUP_MEMBER by chat shape; admin
        flags fail closed without participant data."""
        try:
            user_id = abs(int(user_id))
        except (TypeError, ValueError):
            return False
        if self.owner and user_id == abs(int(self.owner)):
            return True
        if user_id in self.sudo or user_id in self.support:
            return True
        command = kwargs.get("command") or getattr(
            func, "__explicit_name__", None) or getattr(
            func, "__name__", None)
        if command:
            name = _normalize_command_name(
                str(command).removesuffix("cmd").rstrip("_")
                if str(command).endswith("cmd") else str(command))
            module_name = None
            owner = getattr(func, "__self__", None)
            if owner is not None:
                module_name = type(owner).__name__
            if self.check_tsec(user_id, name, chat_id=chat_id,
                               module_name=module_name):
                return True
        flags = func if isinstance(func, int) else getattr(
            func, "security", None)
        if flags is None:
            flags = self.default
        if flags & EVERYONE:
            return True
        if chat_id is None:
            return False
        chat_id = int(chat_id)
        if flags & PM and chat_id == user_id:
            return True
        if flags & GROUP_MEMBER and chat_id < 0:
            return True
        return False

    def clear_cache(self):
        self._sudo = None
        self._support = None

    def get_flags(self, obj):
        """Hikka get_flags(user_id): flags OF THE USER (OWNER/SUDO/
        SUPPORT), not the id itself. A callable still yields its own
        .security bitmap (internal convenience)."""
        if callable(obj):
            return getattr(obj, "security", OWNER) or OWNER
        try:
            user_id = abs(int(obj))
        except (TypeError, ValueError):
            return getattr(obj, "security", 0) or 0
        flags = 0
        if self.owner and user_id == abs(int(self.owner)):
            flags |= OWNER | SUDO | SUPPORT
        if user_id in self.sudo:
            flags |= SUDO | SUPPORT
        if user_id in self.support:
            flags |= SUPPORT
        return flags

    async def check(self, message=None, func=None, *args, **kwargs):
        event = None
        for candidate in (kwargs.pop("message", None),
                          kwargs.pop("event", None),
                          kwargs.pop("call", None), message, func) + args:
            if candidate is not None and hasattr(candidate, "sender_id"):
                event = candidate
                break
        flags = None
        for candidate in (kwargs.pop("flags", None),
                          kwargs.pop("permissions", None),
                          kwargs.pop("security", None), func, message) + args:
            if isinstance(candidate, int) and not isinstance(
                    candidate, bool):
                flags = candidate
                break
            if callable(candidate) and getattr(
                    candidate, "security", None):
                flags = candidate.security
                break
        if flags is None:
            flags = OWNER | SUDO | SUPPORT
        if not flags:
            flags = OWNER
        if flags & EVERYONE:
            return True
        sender_id = kwargs.pop("user_id", None)
        if sender_id is None:
            sender_id = kwargs.pop("sender_id", None)
        if sender_id is None and event is not None:
            sender_id = getattr(event, "sender_id", None)
        sender_id = abs(int(sender_id)) if sender_id else 0
        owner_id = self.owner
        if owner_id and sender_id == abs(int(owner_id)):
            return True
        if event is not None and getattr(event, "outgoing", False):
            return True
        if flags & SUDO and sender_id in self.sudo:
            return True
        if flags & SUPPORT and sender_id in self.support:
            return True
        chat_id = kwargs.pop("chat_id", None)
        if chat_id is None and event is not None:
            chat_id = getattr(event, "chat_id", 0)
        chat_id = int(chat_id or 0)
        is_private = kwargs.pop("is_private", None)
        if is_private is None and event is not None:
            is_private = getattr(event, "is_private", None)
        if is_private is None:
            is_private = chat_id > 0
        if flags & PM and is_private:
            return True
        is_group = kwargs.pop("is_group", None)
        if is_group is None and event is not None:
            is_group = getattr(event, "is_group", None)
        if is_group is None:
            # Hikka: any negative chat_id counts for GROUP_MEMBER,
            # channels included (unrestricted must pass there);
            # admin/owner flags still need real rights below.
            is_group = chat_id < 0
        if flags & GROUP_MEMBER and is_group:
            return True
        sender = getattr(event, "sender", None) if event else None
        participant = kwargs.pop("participant", None) or getattr(
            sender, "participant", None)
        ptype = ""
        if isinstance(participant, dict):
            ptype = str(participant.get("type") or "")
        elif participant is not None:
            ptype = str(getattr(participant, "type", "") or "")
        is_creator = bool(
            kwargs.pop("is_creator", None)
            or kwargs.pop("group_owner", None)
            or getattr(sender, "creator", False)
            or getattr(sender, "is_creator", False)
            or ptype in ("creator", "owner"))
        if flags & GROUP_OWNER and is_group and is_creator:
            return True
        rights = kwargs.pop("admin_rights", None)
        if rights is None:
            rights = getattr(sender, "admin_rights", None)
        if rights is None and isinstance(participant, dict):
            rights = participant.get("admin_rights")

        def has_right(name):
            if isinstance(rights, dict):
                return bool(rights.get(name))
            return bool(getattr(rights, name, False))

        is_admin = bool(
            kwargs.pop("is_admin", None)
            or getattr(sender, "is_admin", False)
            or ptype == "admin" or is_creator
            or any(has_right(name)
                   for name in _ADMIN_RIGHT_FLAGS.values()))
        if flags & GROUP_ADMIN and is_group and is_admin:
            return True
        for flag, right in _ADMIN_RIGHT_FLAGS.items():
            if flags & flag and is_group and (
                    is_creator or has_right(right)):
                return True
        return False

    __call__ = check


def _shared_security():
    """One SecurityManager for dispatcher/allmodules/modules."""
    manager = getattr(_STATE, "security_manager", None)
    if manager is None:
        manager = SecurityChecker(_CLIENT, _DB)
        _STATE.security_manager = manager
    return manager


# hikka loader decorators
def tds(cls):
    cls.__hikka_module__ = True
    return cls


def tag(*tags, **kwarg_tags):
    def inner(func):
        for name in tags:
            setattr(func, name, True)
        for name, value in kwarg_tags.items():
            setattr(func, name, value)
        return func
    return inner


def _hikka_decorator(attr, flag):
    def factory(*args, **kwargs):
        def decorator(func):
            setattr(func, attr, True)
            setattr(func, flag, True)
            setattr(func, "__command_kwargs__", dict(kwargs))
            for key, value in kwargs.items():
                try:
                    setattr(func, key, value)
                except (AttributeError, TypeError):
                    pass
            if args and isinstance(args[0], str):
                func.__explicit_name__ = args[0]
            return func
        if args and callable(args[0]):
            return decorator(args[0])
        return decorator
    return factory


hikka_command = _hikka_decorator("__hikka_command__", "is_command")
hikka_inline_handler = _hikka_decorator(
    "__hikka_inline_handler__", "is_inline_handler")
hikka_callback_handler = _hikka_decorator(
    "__hikka_callback_handler__", "is_callback_handler")
hikka_debug_method = _hikka_decorator(
    "__hikka_debug_method__", "is_debug_method")


def hikka_watcher(*args, **kwargs):
    positional = [a for a in args if isinstance(a, str)]

    def decorator(func):
        func.__hikka_watcher__ = True
        func.is_watcher = True
        merged = dict(kwargs)
        for name in positional:
            merged.setdefault(name, True)
        func.__watcher_kwargs__ = merged
        for key, value in merged.items():
            try:
                setattr(func, key, value)
            except (AttributeError, TypeError):
                pass
        return func
    if args and callable(args[0]):
        return decorator(args[0])
    return decorator


def hikka_on(event_type):
    def decorator(func):
        func.__hikka_on_event__ = event_type
        return func
    return decorator


def hikka_raw_handler(*updates):
    def decorator(func):
        func.is_raw_handler = True
        func.__raw_handler__ = True
        func.updates = updates
        return func
    return decorator


class InfiniteLoop:
    def __init__(self, func, interval=5, autostart=False,
                 wait_before=False, stop_clause=None):
        self.func = func
        self.interval = max(0.1, float(interval or 5))
        self.autostart = autostart
        self._wait_before = wait_before
        self._stop_clause = stop_clause
        self.module_instance = None
        self._kernel = None
        self.kernel = None
        self.status = False
        self.last_run = None
        self.last_error = None
        self.fail_count = 0
        self._task = None

    @property
    def is_running(self):
        return bool(self._task and not self._task.done()
                    and self.status)

    def restart(self, *args, **kwargs):
        self.stop()
        self.start(*args, **kwargs)

    def start(self, *args, **kwargs):
        if self._task is None or self._task.done():
            self._task = asyncio.ensure_future(
                self.actual_loop(*args, **kwargs))
            _STATE.loop_tasks.append(self._task)

    def stop(self, *args, **kwargs):
        self.status = False
        if self._task is not None:
            self._task.cancel()
            self._task = None

    async def actual_loop(self, *args, **kwargs):
        while self.module_instance is None:
            await asyncio.sleep(0.1)
        if isinstance(self._stop_clause, str) and self._stop_clause:
            try:
                self.module_instance.set(self._stop_clause, True)
            except Exception:
                pass
        self.status = True
        while self.status:
            if self._wait_before:
                await asyncio.sleep(self.interval)
            try:
                self.last_run = time.time()
                await _maybe_await(
                    self.func(self.module_instance, *args, **kwargs))
                self.last_error = None
                self.fail_count = 0
            except asyncio.CancelledError:
                break
            except Exception as e:
                self.last_error = e
                self.fail_count += 1
                if type(e).__name__ == "StopLoop":
                    break
                _log("loop %s failed:\n%s" % (
                    getattr(self.func, "__name__", "?"),
                    traceback.format_exc()))
            if not self._wait_before:
                await asyncio.sleep(self.interval)
        self.status = False


def hikka_loop(interval=5, autostart=False, wait_before=False,
               stop_clause=None):
    def wrapped(func):
        return InfiniteLoop(func, interval, autostart, wait_before,
                            stop_clause)
    return wrapped


class Placeholder:
    def __call__(self, func):
        meta = list(getattr(func, "__custom_placeholders__", []))
        meta.append({"key": func.__name__})
        func.__custom_placeholders__ = meta
        return func


hikka_placeholder = Placeholder()


# --------------------------------------------------------------------------
# Module base classes (MCUB ModuleBase, Hikka/Heroku loader.Module)
# --------------------------------------------------------------------------

def _class_attr(cls, name):
    for klass in cls.__mro__:
        if name in klass.__dict__:
            return klass.__dict__[name]
    return None


class _ArgsList(list):
    """Original args parser result: list with .args attribute."""
    @property
    def args(self):
        return list(self)


async def _animate(message, frames, interval=0.5, inline=False,
                   **kwargs):
    """Simple Hikka animate: edit the message through the frames,
    sleeping `interval` between them (frame may be text, a
    (text, delay) pair or {"text":..., "buttons":...})."""
    if isinstance(message, (list, tuple)) and isinstance(
            frames, Event):
        message, frames = frames, message
    if isinstance(frames, (str, dict)):
        frames = [frames]
    frames = list(frames or [])
    for index, frame in enumerate(frames):
        delay = interval
        edit_kwargs = dict(kwargs)
        if isinstance(frame, (list, tuple)) and len(frame) == 2 and \
                isinstance(frame[1], (int, float)):
            frame, delay = frame
        if isinstance(frame, dict):
            edit_kwargs.update({k: v for k, v in frame.items()
                                if k != "text"})
            frame = frame.get("text") or ""
        if isinstance(message, Event) and not isinstance(
                message, InlineMessage):
            # Live edit per frame (sleep below is between real
            # edits); sealed collector frames only rendered after
            # the handler, back-to-back, so nothing animated.
            buttons = edit_kwargs.pop("buttons", None)
            if buttons is None:
                buttons = edit_kwargs.pop("reply_markup", None)
            else:
                edit_kwargs.pop("reply_markup", None)
            if buttons is not None:
                edit_kwargs["buttons"] = buttons
            try:
                await message.edit(str(frame), **edit_kwargs)
            except Exception:
                pass
            if message.id and message._output_index is not None:
                # Collector fallback (no client): seal the frame
                # so the next one does not collapse into it.
                outputs = message._collector.outputs
                if 0 <= message._output_index < len(outputs):
                    outputs[message._output_index]["_sealed"] = True
                message._output_index = None
        elif isinstance(message, Event):
            buttons = edit_kwargs.pop("buttons", None)
            if buttons is None:
                buttons = edit_kwargs.pop("reply_markup", None)
            else:
                edit_kwargs.pop("reply_markup", None)
            message._collector.add(
                "edit", str(frame), message.chat_id, buttons,
                message_id=message.id or None, new_output=True,
                _sealed=True, **edit_kwargs)
            message.text = str(frame)
        elif callable(getattr(message, "edit", None)):
            await _maybe_await(message.edit(str(frame), **edit_kwargs))
        if index + 1 < len(frames) and delay:
            await asyncio.sleep(max(0.0, float(delay)))
    return message


class _BaseModule:
    name = "Unnamed"
    version = ""
    author = "unknown"
    description = {}
    dependencies = []
    banner_url = None
    strings = {}
    _ui_texts = {}
    config = None

    def __init__(self, kernel=None, client=None, register=None, *args, **kw):
        if getattr(self, "_rcub_setup", False):
            return
        self._rcub_setup = True
        self.inline = _INLINE
        self.subinline = _INLINE
        self.cache = _KERNEL.cache
        self._loops = []
        self._inline_temp_ids = {}
        self._watchers = []
        self._method_funcs = []
        self._on_install_funcs = []
        self._uninstall_funcs = []
        cls = type(self)
        raw_name = _class_attr(cls, "name")
        _library_base = globals().get("Library")
        if _library_base is not None and cls is not _library_base \
                and issubclass(cls, _library_base):
            raw_name = cls.__name__
        raw_strings = _class_attr(cls, "strings")
        if not raw_name or raw_name in ("Unnamed", "UnknownHikkaModule"):
            for _tbl in (raw_strings, _class_attr(cls, "strings_ru"),
                         _class_attr(cls, "strings_en")):
                if isinstance(_tbl, dict) and isinstance(
                        _tbl.get("name"), str) and _tbl["name"] not in (
                        "Unnamed", "UnknownHikkaModule"):
                    raw_name = _tbl["name"]; break
        if not raw_name or raw_name in ("Unnamed", "UnknownHikkaModule"):
            raw_name = getattr(_STATE, "current_module", None) or cls.__name__
        self.name = raw_name or cls.__name__
        # Per-module isolation facades (P0-2): never the shared
        # _KERNEL/_CLIENT/_DB/_REGISTER objects.
        (self.kernel, self.client, self.db, self.register,
         self.allmodules) = _module_facades(self.name, self)
        self._client = self.client
        self._register = self.register
        self._db = self.db
        self.security = SecurityChecker(self.client, self.db)
        self._security = self.security
        self.log = _ModuleLogger(self.name)
        self.logger = self.log
        if "_config" not in self.__dict__:
            raw_config = _class_attr(cls, "config")
            object.__setattr__(
                self, "_config",
                raw_config if isinstance(raw_config, ModuleConfig) else None)
        if "_strings_obj" not in self.__dict__:
            object.__setattr__(self, "_strings_obj", self._build_strings())
        self._bind_config()

    def __getattr__(self, name):
        if name == "__origin__":
            ensure = globals().get("_rcub_ensure_origin")
            if ensure is not None:
                return ensure(self)
            return "<file>"
        # Complex modules touch self.inline/db/client in __init__
        # without super().__init__(): set up on first access.
        if name in ("inline", "subinline", "db", "client", "kernel",
                    "register", "allmodules", "security", "log",
                    "logger", "cache", "_loops", "_watchers",
                    "_method_funcs", "_on_install_funcs",
                    "_uninstall_funcs", "_inline_temp_ids"):
            if not self.__dict__.get("_rcub_setup"):
                _BaseModule.__init__(self)
            return self.__dict__[name]
        raise AttributeError(name)

    def _build_strings(self):
        cls = type(self)
        extra = {}
        for locale in _LANGS:
            table = _class_attr(cls, "strings_" + locale)
            if isinstance(table, dict):
                extra[locale] = table
        raw = _class_attr(cls, "strings")
        # strings = {"name": "eval"} names the langpack section;
        # otherwise the module name is tried as a section name.
        section = raw.get("name") if isinstance(raw, dict) else None
        return Strings(raw, _class_attr(cls, "_ui_texts"), extra,
                       name=section or getattr(self, "name", None))

    def _bind_config(self):
        config = self.__dict__.get("_config")
        if isinstance(config, ModuleConfig):
            # Loader binds twice per instance (__init__ + explicit
            # call after construction); the second bind with the
            # same owner and unchanged values is pure stat/merge
            # churn inside Modules startup.
            if getattr(config, "_rcub_bound_for", None) is self \
                    and getattr(config, "_rcub_bound_data", None) \
                    == config.to_dict():
                return
            config.bind_owner(self)
            saved = _DB.get_config(self.name)
            if saved:
                config.from_dict(saved)
            module_name = self.name
            config._persist = lambda data: _DB.set_config(module_name, data)
            try:
                # Publish defaults to kernel config.json so .cfg lists
                # this module with its keys even before first edit.
                data = config.to_dict()
                _DB.set_config(module_name, data)
                config._last_store = dict(data)
                config._rcub_bound_for = self
                config._rcub_bound_data = data
            except Exception:
                pass

    def __getattribute__(self, name):
        if name == "config":
            try:
                return object.__getattribute__(self, "_config")
            except AttributeError:
                pass
        if name == "strings":
            try:
                return object.__getattribute__(self, "_strings_obj")
            except AttributeError:
                pass
        return object.__getattribute__(self, name)

    def __setattr__(self, name, value):
        if name == "config":
            object.__setattr__(self, "_config", value)
            if getattr(self, "_rcub_setup", False):
                self._bind_config()
            return
        if name == "strings":
            if isinstance(value, Strings):
                object.__setattr__(self, "_strings_obj", value)
            elif isinstance(value, dict):
                object.__setattr__(self, "_strings_obj", Strings(
                    value, _class_attr(type(self), "_ui_texts"),
                    name=getattr(self, "name", None)))
            else:
                object.__setattr__(self, "_strings_obj", value)
            return
        object.__setattr__(self, name, value)

    # lifecycle (subclasses may override; loader calls these)
    async def on_load(self):
        for func in list(self._method_funcs):
            try:
                await _maybe_await(func(self))
            except Exception:
                self.log.error("@method %s failed:\n%s" % (
                    getattr(func, "__name__", "?"), traceback.format_exc()))

    async def on_install(self):
        for func in list(self._on_install_funcs):
            try:
                await _maybe_await(func(self))
            except Exception:
                self.log.error("@on_install %s failed:\n%s" % (
                    getattr(func, "__name__", "?"), traceback.format_exc()))

    async def on_unload(self):
        for func in list(self._uninstall_funcs):
            try:
                await _maybe_await(func(self))
            except Exception:
                pass

    async def on_reload(self):
        pass

    async def on_config_update(self, key, old_value, new_value):
        pass

    async def on_language_change(self, new_lang):
        pass

    def internal_init(self):
        if not getattr(self, "_rcub_setup", False):
            _BaseModule.__init__(self)
        self._bind_config()

    # helpers modules expect
    @property
    def tg_id(self):
        return getattr(self, "_tg_id", None) or _STATE.owner_id or 0

    @tg_id.setter
    def tg_id(self, value):
        object.__setattr__(self, "_tg_id", value)

    def get_prefix(self, event=None):
        return _PREFIX

    def get_prefixes(self, event=None):
        prefixes = [_PREFIX]
        for owner, key in (("hikka.loader", "prefixes"),
                           ("heroku.loader", "prefixes"),
                           ("loader", "prefixes"),
                           ("hikka.loader", "prefix")):
            value = _DB.get(owner, key)
            if isinstance(value, str):
                value = [value]
            for prefix in value or []:
                if isinstance(prefix, str) and prefix \
                        and prefix not in prefixes:
                    prefixes.append(prefix)
        return prefixes

    def get_string(self, key, *args, **kwargs):
        default = kwargs.pop("default", None)
        value = self.strings.get(key)
        if value is None:
            return default if default is not None else key
        if args or kwargs:
            try:
                return str(value).format(*args, **kwargs)
            except Exception:
                return str(value)
        return value

    async def animate(self, message, frames=None, interval=0.5,
                      inline=False, **kwargs):
        if frames is None and isinstance(message, (list, tuple)):
            raise TypeError("animate(message, frames) needs a message")
        if isinstance(frames, (int, float)):
            interval, frames = frames, kwargs.pop("frames", [])
        return await _animate(message, frames, interval=interval,
                              inline=inline, **kwargs)

    def get_lang(self):
        return _LANG

    @property
    def lang(self):
        return _LANG

    def args(self, event):
        raw = getattr(event, "args", "") or ""
        if not raw:
            text = getattr(event, "text", "") or ""
            raw = text.split(None, 1)[1] if " " in text else ""
        try:
            import shlex
            parts = shlex.split(raw)
        except ValueError:
            parts = raw.split()
        return _ArgsList(parts)

    def args_raw(self, event):
        return getattr(event, "args", "") or ""

    def args_html(self, event):
        return _escape_html(getattr(event, "args", "") or "")

    async def answer(self, event, text, **kwargs):
        return await event.answer(text, **kwargs)

    async def edit(self, event, text, **kwargs):
        if kwargs.pop("as_html", None):
            kwargs.setdefault("parse_mode", "html")
        if "reply_markup" in kwargs:
            kwargs["buttons"] = kwargs.pop("reply_markup")
        return await event.edit(text, **kwargs)

    async def reply(self, event, text, **kwargs):
        if kwargs.pop("as_html", None):
            kwargs.setdefault("parse_mode", "html")
        if "reply_markup" in kwargs:
            kwargs["buttons"] = kwargs.pop("reply_markup")
        return await event.reply(text, **kwargs)

    async def invoke(self, command, args="", message=None, **kwargs):
        """Hikka invoke(command, args="", message=None); the MCUB
        invoke(command, event, args) shape still works. With a
        message, the command runs in that chat/collector and the
        fake event is returned; without one, the result dict is."""
        event = message or kwargs.pop("event", None)
        if isinstance(args, Event):
            # invoke(cmd, event, "args")
            event, args = args, message if isinstance(message, str) \
                else kwargs.pop("args", "")
        if "args" in kwargs:
            args = kwargs.pop("args")
        command = str(command or "")
        if not args and " " in command.strip():
            command, args = command.strip().split(None, 1)
        args = "" if args is None else str(args)
        name = _normalize_command_name(command)
        entry = _STATE.commands.get(name) or _STATE.commands.get(
            _STATE.aliases.get(name, ""))
        if entry is None:
            return None
        shared = isinstance(event, Event)
        collector = Collector()
        ev = Event(
            text=_PREFIX + name + (" " + args if args else ""),
            args=args,
            chat_id=getattr(event, "chat_id", 0)
            or kwargs.get("chat_id", 0),
            sender_id=getattr(event, "sender_id", None)
            or _STATE.owner_id or 0,
            outgoing=getattr(event, "outgoing", True),
            collector=collector, name=name,
            message_id=getattr(event, "id", 0) or 0,
            extra={"is_private": getattr(event, "is_private", None),
                   "is_group": getattr(event, "is_group", None),
                   "is_channel": getattr(event, "is_channel", None)}
            if shared else None)
        await _invoke(entry["handler"], ev, collector, entry["module"],
                      report_error=True)
        if shared:
            for output in collector.outputs:
                output["_sealed"] = True
            event._collector.outputs.extend(collector.outputs)
            event._collector.actions.extend(collector.actions)
            return ev
        return collector.result()

    def inline_temp(self, func=None, ttl=300, allow_user=None,
                    allow_ttl=100, article=None, data=None):
        # Original ModuleBase.inline_temp(func, ...): registers the
        # bound handler and returns its temp id.
        if func is None:
            def decorator(f):
                temp_id = _register_input_temp(
                    _bound_temp(self, f), ttl=ttl, allow_user=allow_user,
                    allow_ttl=allow_ttl, article=article, data=data,
                    module_name=self.name)
                self._inline_temp_ids[
                    "%s:%s" % (self.name, f.__name__)] = temp_id
                return f
            return decorator
        handler = func
        if getattr(func, "__self__", None) is None:
            handler = _bound_temp(self, func)
        temp_id = _register_input_temp(
            handler, ttl=ttl, allow_user=allow_user,
            allow_ttl=allow_ttl, article=article, data=data,
            module_name=self.name)
        self._inline_temp_ids[
            "%s:%s" % (self.name, getattr(func, "__name__", ""))] = temp_id
        return temp_id

    def get_inline_temp_id(self, method_name, module_name=None):
        # Original: key = f"{module_name or self.name}:{method_name}".
        ids = getattr(self, "_inline_temp_ids", None) or {}
        key = "%s:%s" % (module_name or self.name, method_name)
        if key in ids:
            return ids[key]
        # Decorated handler registered under the instance name may
        # differ in case from the class name the module asks with.
        for stored, temp_id in ids.items():
            if stored.lower() == key.lower():
                return temp_id
        return None

    def lookup_module(self, module_name, all_loaded=False):
        return _ALLMODULES.lookup(module_name)

    def require_module(self, module_name, all_loaded=False):
        module = _ALLMODULES.lookup(module_name)
        if module is None:
            raise LookupError("Module %s is not loaded" % module_name)
        return module

    lookup = lookup_module

    def get(self, key, default=None):
        return _DB.get(self.name, key, default)

    def set(self, key, value):
        _DB.set(self.name, key, value)

    def pointer(self, key, default=None, item_type=None):
        return _DB.pointer(self.name, key, default, item_type)

    async def save_config(self):
        config = self.__dict__.get("_config")
        if isinstance(config, ModuleConfig):
            _DB.set_config(self.name, config.to_dict())

    def callback_button(self, text, handler, ttl=900, args=(),
                        kwargs=None, data=None, style=None, icon=None,
                        allow_user=None, allow_ttl=100, **kw):
        return _ButtonFactory(self).inline(
            text, handler, data=data, args=args, kwargs=kwargs, ttl=ttl,
            style=style, icon=icon, allow_user=allow_user,
            allow_ttl=allow_ttl)

    @property
    def Button(self):
        return _ButtonFactory(self)

    async def import_lib(self, url, name=None, suspend_on_error=False):
        return await _import_lib(
            url, name, suspend_on_error=suspend_on_error)

    def __repr__(self):
        return "<%s %s>" % (type(self).__name__, getattr(self, "name", "?"))


class ModuleBase(_BaseModule):
    """MCUB class-style module base."""

    _cmd_registry = []
    _inline_registry = []
    _callback_registry = []
    _watcher_registry = []
    _loop_registry = []
    _event_registry = []
    _method_registry = []
    _on_install_registry = []
    _uninstall_registry = []
    _bot_cmd_registry = []
    _guest_cmd_registry = []
    _owner_registry = []
    _permission_registry = []
    _error_handler_registry = []
    _inline_temp_registry = []

    def __init_subclass__(cls, **kwargs):
        super().__init_subclass__(**kwargs)
        for attr in ("_cmd_registry", "_inline_registry",
                     "_callback_registry", "_watcher_registry",
                     "_loop_registry", "_event_registry", "_method_registry",
                     "_on_install_registry", "_uninstall_registry",
                     "_bot_cmd_registry", "_guest_cmd_registry",
                     "_owner_registry", "_permission_registry",
                     "_error_handler_registry", "_inline_temp_registry"):
            setattr(cls, attr, [])
        for attr in list(cls.__dict__.values()):
            if not callable(attr):
                continue
            for pattern, meta in getattr(attr, "_mcub_commands", []):
                cls._cmd_registry.append((pattern, attr, meta))
            for pattern in getattr(attr, "_mcub_inline", []):
                cls._inline_registry.append((pattern, attr))
            for info in getattr(attr, "_mcub_callbacks", []):
                cls._callback_registry.append((attr, info["ttl"]))
            for info in getattr(attr, "_mcub_watchers", []):
                cls._watcher_registry.append(
                    (attr, info["bot_client"], info["tags"]))
            for info in getattr(attr, "_mcub_loops", []):
                cls._loop_registry.append(
                    (attr, info["interval"], info["autostart"],
                     info["wait_before"]))
            for info in getattr(attr, "_mcub_events", []):
                cls._event_registry.append(
                    (attr, info["event_type"], info["args"],
                     info["bot_client"], info["kwargs"]))
            if getattr(attr, "_mcub_methods", None):
                cls._method_registry.append(attr)
            for info in getattr(attr, "_mcub_inline_temp", []):
                cls._inline_temp_registry.append((attr, info))
            if getattr(attr, "_mcub_on_install", None):
                cls._on_install_registry.append(attr)
            if getattr(attr, "_mcub_uninstall", None):
                cls._uninstall_registry.append(attr)
            for pattern, meta in getattr(attr, "_mcub_bot_commands", []):
                cls._bot_cmd_registry.append((pattern, attr, meta))
            for pattern, meta in getattr(attr, "_mcub_guest_commands", []):
                cls._guest_cmd_registry.append((pattern, attr, meta))
            for info in getattr(attr, "_mcub_owner", []):
                cls._owner_registry.append((attr, info))
            for info in getattr(attr, "_mcub_permissions", []):
                cls._permission_registry.append((attr, info))
            for info in getattr(attr, "_mcub_error_handler", []):
                cls._error_handler_registry.append((attr, info))


class HikkaModule(_BaseModule):
    """Hikka/Heroku loader.Module."""

    strings = {"name": "UnknownHikkaModule"}
    strings_ru = {}
    strings_en = {}


class Library(_BaseModule):
    """Hikka/Heroku loader.Library: name is the class name (*Lib),
    internal_init() wires db/client/allmodules/inline/lookup, then
    import_lib runs init() and hydrates LibraryConfig."""

    strings = {"name": "UnknownLibrary"}

    def internal_init(self):
        if not getattr(self, "_rcub_setup", False):
            _BaseModule.__init__(self)
        self.name = type(self).__name__
        self._allmodules_ref = getattr(
            self, "allmodules", None) or _ALLMODULES
        self.lookup = self._allmodules_ref.lookup
        config = self.__dict__.get("_config")
        if isinstance(config, ModuleConfig):
            # Rebind under the class name even if __init__ bound the
            # config before the name was corrected.
            config._rcub_bound_for = None
        self._bind_config()

    @property
    def allclients(self):
        ref = getattr(self, "_allmodules_ref", None) or _ALLMODULES
        return getattr(ref, "allclients", []) or []

    def _lib_get(self, key, default=None):
        return _DB.get(type(self).__name__, key, default)

    def _lib_set(self, key, value):
        _DB.set(type(self).__name__, key, value)

    def _lib_pointer(self, key, default=None, item_type=None):
        return _DB.pointer(type(self).__name__, key, default,
                           item_type)


# --------------------------------------------------------------------------
# utils (hikka.utils / heroku.utils / mcub_utils.utils)
# --------------------------------------------------------------------------

def _event_args(event):
    args = getattr(event, "args", None)
    if isinstance(args, str):
        return args
    text = getattr(event, "text", "") or ""
    parts = text.split(maxsplit=1)
    return parts[1] if len(parts) > 1 else ""


async def _utils_answer(message, text="", **kwargs):
    if isinstance(message, Event):
        return await message.answer(text, **kwargs)
    collector = _CURRENT.get()
    if collector is not None:
        collector.add("reply", text, None, kwargs.get("buttons"))
    return message


async def _utils_answer_file(message, file=None, caption=None, **kwargs):
    if isinstance(message, Event) and file is not None:
        kwargs.setdefault("reply_to", message.id or None)
        return await _CLIENT.send_file(
            message.chat_id, file, caption=caption or "", **kwargs)
    if isinstance(message, Event):
        return await message.reply(caption or "[file]", **kwargs)
    return message


def _get_args(message):
    return _event_args(message).split()


def _get_args_raw(message):
    return _event_args(message)


def _get_args_split_by(message, separator):
    raw = _event_args(message)
    return raw.split(separator) if raw else []


def _mention(user, name=None):
    entity = _entity_from_ref(user)
    if name:
        entity.first_name = name
    return entity.mention


async def _get_user(message):
    if isinstance(message, Event):
        return message.sender
    return Entity(0)


async def _get_target(message, args=None):
    raw = args if args is not None else _event_args(message)
    token = (raw or "").strip().split()[0] if (raw or "").strip() else ""
    if not token and isinstance(message, Event):
        return message.sender
    return _entity_from_ref(token)


_PLACEHOLDERS = {}


def _register_placeholder(key, func=None, **kwargs):
    if func is not None:
        _PLACEHOLDERS[key] = func
    return func


def _smart_split(text, length=4096, **kwargs):
    text = str(text)
    return [text[i:i + length] for i in range(0, len(text), length)] or [""]


def _raw_stub(namespace, name, **kwargs):
    return _tl_function_class(namespace, name)(**kwargs)


async def _invite_inline_bot(client, peer):
    username = _INLINE.bot_username or os.environ.get(
        "RCUB_INLINE_BOT_USERNAME") or ""
    if not username:
        _log("invite_inline_bot: inline bot username unknown, skipping")
        return False
    try:
        bot = await _CLIENT.get_entity(username)
        await _CLIENT(_raw_stub(
            "channels", "InviteToChannelRequest",
            channel=peer, users=[bot]))
        return True
    except Exception as e:
        _log("invite_inline_bot failed: %s" % e)
        return False


async def _asset_channel(client, title, description="", *, channel=False,
                         silent=False, archive=False, invite_bot=False,
                         avatar=None, ttl=None, forum=False,
                         hide_general=False, _folder=None, **kwargs):
    """Hikka utils.asset_channel: find by title in dialogs or create,
    returns (peer, created). Cache 300s like the original."""
    del silent, avatar, _folder
    cached = _STATE.asset_cache.get(title)
    if cached and cached.get("exp", 0) > time.time():
        return cached.get("peer"), False
    try:
        async for dialog in _CLIENT.iter_dialogs():
            dialog_title = getattr(dialog, "title", None) or getattr(
                getattr(dialog, "entity", None), "title", None)
            if dialog_title != title:
                continue
            peer = getattr(dialog, "entity", None) or dialog
            _STATE.asset_cache[title] = {
                "peer": peer, "exp": time.time() + 300}
            if invite_bot:
                await _invite_inline_bot(client, peer)
            return peer, False
    except Exception as e:
        _log("asset_channel dialog search failed: %s" % e)
    result = await _CLIENT(_raw_stub(
        "channels", "CreateChannelRequest", title=title,
        about=description, megagroup=not channel, broadcast=channel,
        forum=forum))
    peer = None
    for attr in ("chats", "chat", "channel", "peer"):
        value = getattr(result, attr, None)
        if isinstance(value, list) and value:
            peer = value[0]
            break
        if value is not None:
            peer = value
            break
    if peer is None:
        raise RPCError("asset_channel: CreateChannel returned no chat")
    if invite_bot:
        await _invite_inline_bot(client, peer)
    if archive:
        try:
            await _CLIENT.edit_folder(peer, 1)
        except Exception:
            pass
    if ttl:
        try:
            await _CLIENT(_raw_stub(
                "messages", "SetHistoryTTLRequest", peer=peer,
                period=ttl))
        except Exception:
            pass
    if hide_general and forum:
        try:
            await _CLIENT(_raw_stub(
                "messages", "EditForumTopicRequest", peer=peer,
                topic_id=1, hidden=True))
        except Exception:
            pass
    _STATE.asset_cache[title] = {"peer": peer, "exp": time.time() + 300}
    return peer, True


async def _asset_forum_topic(client, db, peer, title, description=None,
                             icon_emoji_id=None, invite_bot=False,
                             **kwargs):
    del invite_bot
    entity = peer
    try:
        entity = await _CLIENT.get_entity(peer)
    except Exception:
        pass
    try:
        result = await _CLIENT(_raw_stub(
            "messages", "GetForumTopicsRequest", peer=entity,
            offset_date=0, offset_id=0, offset_topic=0, limit=100))
        for topic in getattr(result, "topics", []) or []:
            if getattr(topic, "title", None) == title:
                return topic
    except Exception:
        pass
    result = await _CLIENT(_raw_stub(
        "messages", "CreateForumTopicRequest", peer=entity, title=title,
        icon_emoji_id=icon_emoji_id,
        random_id=random.getrandbits(63)))
    topic_id = getattr(result, "id", None) or getattr(
        getattr(result, "topic", None), "id", None)
    topic = types.SimpleNamespace(id=topic_id, title=title, peer=entity)
    if description:
        try:
            await _CLIENT.send_message(entity, description,
                                       reply_to=topic_id)
        except Exception:
            pass
    return topic


async def _utils_dnd(client, peer, archive=True, **kwargs):
    settings = _tl_type_class("InputPeerNotifySettings")(
        show_previews=False, silent=True,
        mute_until=int(time.time()) + 365 * 24 * 3600)
    notify_peer = _tl_type_class("InputNotifyPeer")(peer=peer)
    await _CLIENT(_raw_stub(
        "account", "UpdateNotifySettingsRequest",
        peer=notify_peer, settings=settings))
    if archive:
        try:
            await _CLIENT.edit_folder(peer, 1)
        except Exception:
            pass
    return True


async def _run_sync(func, *args, **kwargs):
    import functools
    return await asyncio.get_running_loop().run_in_executor(
        None, functools.partial(func, *args, **kwargs))


# --- utils semantics (ataraxia/utils/*.py __all__, Hikka same) ---
_TG_HTML_TAGS = {
    "b", "strong", "i", "em", "u", "ins", "s", "strike", "del",
    "code", "pre", "a", "tg-emoji", "tg-spoiler", "spoiler",
    "blockquote", "br"}
_TAG_TOKEN_RE = re.compile(
    r"<(/?)([a-zA-Z][a-zA-Z0-9-]*)((?:\s[^<>]*)?)(/?)>")
_EMOJI_RE = re.compile(
    "[\U0001F000-\U0001FAFF\u2600-\u27BF\uFE0F\u200D"
    "\U0001F1E6-\U0001F1FF]+")


def _utils_remove_emoji(text):
    return _EMOJI_RE.sub("", str(text or ""))


def _utils_validate_html(html):
    """Drop broken/unknown tags, escape stray <>& in text, close
    tags left open. Telegram-supported tags pass through."""
    text = str(html or "")
    out, stack, pos = [], [], 0
    for match in _TAG_TOKEN_RE.finditer(text):
        out.append(_escape_html(text[pos:match.start()]))
        pos = match.end()
        closing, name, attrs, self_close = (
            match.group(1), match.group(2).lower(),
            match.group(3) or "", match.group(4))
        if name not in _TG_HTML_TAGS:
            continue
        if name == "br":
            out.append("<br>")
            continue
        if closing:
            if name in stack:
                while stack and stack[-1] != name:
                    out.append("</%s>" % stack.pop())
                stack.pop()
                out.append("</%s>" % name)
            continue
        if name == "a":
            href = re.search(
                r"href\s*=\s*(?:\"([^\"]*)\"|'([^']*)'|(\S+))",
                attrs)
            url = next((g for g in href.groups() if g), "") \
                if href else ""
            out.append('<a href="%s">' % _escape_html(url).replace(
                '"', "&quot;") if url else "<a>")
        elif name == "tg-emoji":
            emoji_id = re.search(r"emoji-id\s*=\s*[\"']?(\d+)",
                                 attrs)
            out.append('<tg-emoji emoji-id="%s">' % emoji_id.group(1)
                       if emoji_id else "<tg-emoji>")
        elif name == "code":
            lang = re.search(r"class\s*=\s*[\"']language-([\w+-]+)",
                             attrs)
            out.append('<code class="language-%s">' % lang.group(1)
                       if lang else "<code>")
        else:
            out.append("<%s>" % name)
        if self_close:
            out.append("</%s>" % name)
        else:
            stack.append(name)
    out.append(_escape_html(text[pos:]))
    while stack:
        out.append("</%s>" % stack.pop())
    return "".join(out)


def _utils_escape_non_html(text):
    """Escape everything except Telegram-supported tags."""
    text = _text_of(text)
    out, pos = [], 0
    for match in _TAG_TOKEN_RE.finditer(text):
        if match.group(2).lower() in _TG_HTML_TAGS:
            out.append(_escape_html(text[pos:match.start()]))
            out.append(match.group(0))
            pos = match.end()
    out.append(_escape_html(text[pos:]))
    return "".join(out)


def _utils_escape_quotes(text):
    return _escape_html(text).replace('"', "&quot;")


def _utils_get_lang_flag(code):
    code = [c for c in str(code or "").lower() if c.isalnum()]
    if len(code) == 2:
        return "".join(
            chr(ord(c.upper()) + (ord("\U0001F1E6") - ord("A")))
            for c in code)
    return str(code or "") if not code else "".join(code)


def _utils_mime_type(message):
    media = getattr(message, "media", None)
    for candidate in (media, getattr(message, "document", None),
                      getattr(media, "document", None)):
        mime = getattr(candidate, "mime_type", None)
        if mime:
            return str(mime)
    extra = getattr(message, "_extra", None) or {}
    if isinstance(extra, dict):
        media_dict = extra.get("media") or {}
        if isinstance(media_dict, dict) and media_dict.get(
                "mime_type"):
            return str(media_dict["mime_type"])
    return ""


def _utils_get_topic(message):
    form = getattr(message, "form", None)
    if isinstance(form, dict) and form.get("top_msg_id"):
        return form["top_msg_id"]
    topic = getattr(message, "topic_id", None) \
        or getattr(message, "reply_to_top_id", None)
    if topic:
        return topic
    reply_to = getattr(message, "reply_to", None)
    if reply_to is not None:
        if getattr(reply_to, "forum_topic", False):
            return getattr(reply_to, "reply_to_top_id", None) \
                or getattr(reply_to, "reply_to_msg_id", None)
        return getattr(reply_to, "top_msg_id", None)
    return None


async def _utils_get_topic_id(db, topic_name):
    try:
        cache = db.get("ataraxia.forums", "forums_cache", {}) or {}
    except Exception:
        return None
    if not isinstance(cache, dict):
        return None
    for topics in cache.values():
        if isinstance(topics, dict) and topics.get(topic_name):
            return topics[topic_name]
    return None


def _utils_get_kwargs():
    frame = inspect.currentframe()
    try:
        caller = frame.f_back if frame else None
        if caller is None:
            return {}
        keys, _, _, values = inspect.getargvalues(caller)
        return {k: values[k] for k in keys if k != "self"}
    finally:
        del frame


def _utils_get_args_bool(message):
    result = []
    for arg in _get_args(message):
        lower = str(arg).lower()
        if lower in ("true", "yes", "1", "on"):
            result.append(True)
        elif lower in ("false", "no", "0", "off"):
            result.append(False)
    return result


def _utils_iter_attrs(obj):
    for name in dir(obj):
        try:
            yield name, getattr(obj, name)
        except Exception:
            continue


def _utils_check_url(url):
    try:
        return bool(urlparse(str(url)).netloc)
    except Exception:
        return False


def _utils_sanitise_text(text, **kwargs):
    # Same as _sanitise_text: tg-emoji survives, <emoji> wrappers go.
    return re.sub(r"</?emoji(?:\s[^>]*)?>", "", str(text or ""))


def _utils_format_file_size(size):
    try:
        size = float(size or 0)
    except (TypeError, ValueError):
        return "0 B"
    for unit in ("B", "KB", "MB", "GB", "TB"):
        if abs(size) < 1024 or unit == "TB":
            return "%s %s" % (
                int(size) if unit == "B" else round(size, 2), unit)
        size /= 1024
    return "%s TB" % round(size, 2)


def _utils_get_placeholders(module_name=None, *args, **kwargs):
    result = {}
    for key, func in list(_PLACEHOLDERS.items()):
        try:
            result[key] = func() if callable(func) else func
        except Exception:
            result[key] = ""
    return result


def _utils_unregister_placeholders(module_name=None, *args, **kw):
    removed = 0
    for key in list(_PLACEHOLDERS):
        if module_name is None or str(key).startswith(
                str(module_name)):
            del _PLACEHOLDERS[key]
            removed += 1
    return removed


def _rich_message_to_html(rich, *args, **kwargs):
    """utils.rich.rich_message_to_html: dict/str rich payload
    -> HTML text (blocks joined, text fields escaped)."""
    if rich is None:
        return ""
    if isinstance(rich, str):
        return rich
    if isinstance(rich, dict):
        for key in ("html", "rich_html", "text", "markdown"):
            if isinstance(rich.get(key), str) and rich[key]:
                return rich[key]
        blocks = rich.get("blocks") or rich.get("items") or []
        return "\n".join(
            _rich_message_to_html(block) for block in blocks)
    if isinstance(rich, (list, tuple)):
        return "\n".join(_rich_message_to_html(x) for x in rich)
    text = getattr(rich, "text", None)
    return str(text) if text else ""


_BOOT_TS = time.time()


def _utils_uptime():
    return max(0, int(time.time() - _BOOT_TS))


def _utils_formatted_uptime():
    seconds = _utils_uptime()
    days, seconds = divmod(seconds, 86400)
    hours, seconds = divmod(seconds, 3600)
    minutes, seconds = divmod(seconds, 60)
    parts = []
    if days:
        parts.append("%dd" % days)
    if hours:
        parts.append("%dh" % hours)
    if minutes:
        parts.append("%dm" % minutes)
    parts.append("%ds" % seconds)
    return " ".join(parts)


def _utils_ram_mb():
    try:
        with open("/proc/self/status", encoding="utf-8") as f:
            for line in f:
                if line.startswith("VmRSS:"):
                    return int(line.split()[1]) / 1024
    except Exception:
        pass
    return 0.0



# --- real utils helpers (were identity/zero fakes) ---
_CENSOR_PATTERNS = (
    re.compile(r"\b\d{5,}:[A-Za-z0-9_-]{30,}\b"),
    re.compile(r"(?<![\w])\+?\d[\d\s()\-]{8,}\d(?![\w])"),
    re.compile(r"\b[A-Fa-f0-9]{32,}\b"),
)


def _utils_censor(obj, to_censor=None, replace_with=None):
    """Upstream censor(obj, ["phone"]) recursive attr redaction;
    plain strings get phone/token/secret patterns redacted."""
    if replace_with is None:
        replace_with = "redacted_{count}_chars"
    if isinstance(obj, str):
        text = obj
        for pattern in _CENSOR_PATTERNS:
            text = pattern.sub(
                lambda m: replace_with.format(count=len(m.group(0))),
                text)
        return text
    if to_censor is None:
        to_censor = ["phone"]
    seen = set()

    def walk(value):
        if id(value) in seen:
            return value
        seen.add(id(value))
        if isinstance(value, dict):
            for key in list(value):
                if key in to_censor and value[key] is not None:
                    value[key] = replace_with.format(
                        count=len(str(value[key])))
                else:
                    value[key] = walk(value[key])
            return value
        if isinstance(value, (list, tuple)):
            return type(value)(walk(item) for item in value)
        if hasattr(value, "__dict__"):
            for key, item in list(vars(value).items()):
                try:
                    if key in to_censor and item is not None:
                        setattr(value, key, replace_with.format(
                            count=len(str(item))))
                    elif not key.startswith("_"):
                        setattr(value, key, walk(item))
                except Exception:
                    pass
        return value

    return walk(obj)


def _utils_relocate_entities(entities, offset, text=None):
    result = []
    length = len(text) if text is not None else 0
    for ent in list(entities or []):
        try:
            ent.offset += offset
            if ent.offset < 0:
                ent.length += ent.offset
                ent.offset = 0
            if text is not None and ent.offset + ent.length > length:
                ent.length = length - ent.offset
            if ent.length > 0:
                result.append(ent)
        except Exception:
            result.append(ent)
    return result


def _utils_find_caller(stack=None):
    if stack is None:
        try:
            stack = inspect.stack()
        except Exception:
            return None
    bases = tuple(cls for cls in (globals().get("HikkaModule"),
                                  globals().get("ModuleBase"),
                                  globals().get("_BaseModule")) if cls)
    for frame_info in stack:
        frame = getattr(frame_info, "frame", None)
        if frame is None:
            continue
        for cls in list(frame.f_globals.values()):
            if inspect.isclass(cls) and bases and \
                    issubclass(cls, bases) and cls not in bases:
                func = getattr(cls, frame_info.function, None)
                if func is not None:
                    return func
    return None


def _proc_meminfo():
    info = {}
    try:
        with open("/proc/meminfo", encoding="utf-8") as f:
            for line in f:
                key, _, rest = line.partition(":")
                parts = rest.split()
                if parts:
                    info[key.strip()] = int(parts[0]) * 1024
    except Exception:
        pass
    return info


def _utils_swap_usage():
    info = _proc_meminfo()
    total, free = info.get("SwapTotal", 0), info.get("SwapFree", 0)
    used = max(0, total - free)
    return {"total": total, "used": used, "free": free,
            "percent": round(used * 100 / total, 1) if total else 0.0}


def _utils_cpu_usage():
    try:
        return "%s%%" % round(min(
            100.0, os.getloadavg()[0] * 100 / (os.cpu_count() or 1)), 1)
    except Exception:
        return "0%"


def _utils_disk_usage(path="."):
    try:
        import shutil
        usage = shutil.disk_usage(path or ".")
        return {"total": usage.total, "used": usage.used,
                "free": usage.free,
                "percent": round(usage.used * 100 / usage.total, 1)
                if usage.total else 0.0}
    except Exception:
        return {"total": 0, "used": 0, "free": 0, "percent": 0.0}


def _utils_ip_address():
    import socket
    try:
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
            sock.connect(("8.8.8.8", 80))
            return sock.getsockname()[0]
    except Exception:
        try:
            return socket.gethostbyname(socket.gethostname())
        except Exception:
            return ""


def _utils_network_interfaces():
    import socket
    result = {}
    try:
        for _idx, name in socket.if_nameindex():
            result[name] = ""
        for info in socket.getaddrinfo(socket.gethostname(), None):
            result.setdefault(socket.gethostname(), info[4][0])
    except Exception:
        pass
    ip = _utils_ip_address()
    if ip and ip not in result.values():
        result["default"] = ip
    return result


def _git_dir():
    for base in (os.path.dirname(os.path.abspath(_DB_PATH)),
                 os.getcwd(),
                 os.path.dirname(os.path.abspath(_MODULES_DIR))):
        candidate = os.path.join(base, ".git")
        if os.path.isdir(candidate):
            return candidate
    return None


def _git_head():
    git_dir = _git_dir()
    if not git_dir:
        return ""
    try:
        with open(os.path.join(git_dir, "HEAD"), encoding="utf-8") as f:
            head = f.read().strip()
        if not head.startswith("ref:"):
            return head
        ref = head[4:].strip()
        ref_path = os.path.join(git_dir, ref)
        if os.path.isfile(ref_path):
            with open(ref_path, encoding="utf-8") as f:
                return f.read().strip()
        packed = os.path.join(git_dir, "packed-refs")
        if os.path.isfile(packed):
            with open(packed, encoding="utf-8") as f:
                for line in f:
                    if line.strip().endswith(ref):
                        return line.split()[0]
    except Exception:
        pass
    return ""


def _utils_git_hash():
    return _git_head() or False


def _utils_git_info():
    hash_ = _git_head()
    return (hash_, "https://github.com/emilyyessheis/RCUB/commit/"
            + hash_ if hash_ else "")


def _utils_commit_url():
    hash_ = _git_head()
    return ('<a href="https://github.com/emilyyessheis/RCUB/commit/%s">'
            "#%s</a>" % (hash_, hash_[:7])) if hash_ else "Unknown"


def _utils_git_status():
    # No subprocess git in sidecar; honest unknown, not fake Clean.
    return "Unknown" if _git_dir() else "Not a Git repo"


def _utils_last_commit_message():
    git_dir = _git_dir()
    if git_dir:
        try:
            with open(os.path.join(git_dir, "COMMIT_EDITMSG"),
                      encoding="utf-8", errors="replace") as f:
                return f.read().strip() or "Unknown"
        except Exception:
            pass
    return "Unknown"


async def _utils_is_up_to_date():
    """Ataraxia async; RCUB updates via releases, no remote check."""
    return True


async def _utils_get_message_link(message, chat=None):
    if getattr(message, "is_private", False):
        return ("tg://openmessage?user_id=%s&message_id=%s"
                % (getattr(message, "chat_id", 0),
                   getattr(message, "id", 0)))
    if chat is None:
        chat = getattr(message, "chat", None)
    if chat is None and hasattr(message, "get_chat"):
        try:
            chat = await message.get_chat()
        except Exception:
            chat = None
    reply_to = getattr(message, "reply_to", None)
    topic = ("?topic=%s" % reply_to.reply_to_msg_id
             if getattr(reply_to, "forum_topic", False)
             and getattr(reply_to, "reply_to_msg_id", None) else "")
    username = getattr(chat, "username", None)
    if username:
        return "https://t.me/%s/%s%s" % (
            username, getattr(message, "id", 0), topic)
    chat_id = getattr(chat, "id", None) or getattr(
        message, "chat_id", 0)
    bare = str(abs(int(chat_id or 0)))
    if bare.startswith("100"):
        bare = bare[3:]
    return "https://t.me/c/%s/%s%s" % (
        bare, getattr(message, "id", 0), topic)


def _utils_run_async(*args, **kwargs):
    """Upstream run_async(loop, coro) blocks; legacy
    run_async(func, *a) schedules coroutine funcs."""
    if args and isinstance(args[0], asyncio.AbstractEventLoop):
        return asyncio.run_coroutine_threadsafe(
            args[1], args[0]).result()
    if args and inspect.isawaitable(args[0]):
        return asyncio.ensure_future(args[0])
    func = args[0]
    if inspect.iscoroutinefunction(func):
        return asyncio.ensure_future(func(*args[1:], **kwargs))
    return func(*args[1:], **kwargs)


async def _utils_get_placeholder(key, data=None, **kwargs):
    func = _PLACEHOLDERS.get(key)
    if isinstance(func, dict):
        func = func.get("callback")
    if func is None:
        return kwargs.get("default", "")
    try:
        value = func(data) if callable(func) else func
    except TypeError:
        value = func() if callable(func) else func
    value = await _maybe_await(value)
    return "" if value is None else str(value)


async def _utils_get_placeholders_async(data=None, custom_message=None,
                                        *args, **kwargs):
    if isinstance(data, str) and custom_message is None:
        data, custom_message = {}, None
    result = dict(data or {})
    for name in list(_PLACEHOLDERS):
        if custom_message is None or \
                ("{%s}" % name) in str(custom_message):
            result[name] = await _utils_get_placeholder(name, result)
    return result


def _utils_config_placeholders(*args, **kwargs):
    return "\n".join("{%s}" % n for n in _PLACEHOLDERS) or None


def _utils_module_placeholders(module_name=None, *args, **kwargs):
    return [n for n in _PLACEHOLDERS if module_name is None
            or str(n).startswith(str(module_name))]


def _utils_help_placeholders(module_name=None, *args, **kwargs):
    return ["{%s}" % n
            for n in _utils_module_placeholders(module_name)]


async def _utils_wait_for_content_channel(db=None, delay=10, **kwargs):
    db = db if db is not None else _DB
    for owner in ("ataraxia.forums", "heroku.forums",
                  "hikka.forums", "elys.forums"):
        try:
            cid = db.get(owner, "channel_id", None)
        except Exception:
            cid = None
        if cid:
            return cid
    ensure = getattr(db, "ensure_content_channel", None)
    if ensure is not None:
        channel = await ensure()
        cid = getattr(channel, "id", None) or channel
        if cid:
            return cid
    while True:
        await asyncio.sleep(delay or 10)
        cid = db.get("ataraxia.forums", "channel_id", None)
        if cid:
            return cid


async def _utils_set_avatar(client=None, peer=None, avatar=None,
                            **kwargs):
    if avatar is None:
        avatar = kwargs.get("photo") or kwargs.get("file")
    if peer is None:
        peer, avatar, client = client, peer, _CLIENT
    client = client if client is not None else _CLIENT
    data = None
    if isinstance(avatar, (bytes, bytearray)):
        data = bytes(avatar)
    elif isinstance(avatar, str) and avatar.startswith(
            ("http://", "https://")):
        import urllib.request
        data = await _run_sync(
            lambda: urllib.request.urlopen(avatar, timeout=30).read())
    elif isinstance(avatar, (str, os.PathLike)) and os.path.isfile(
            str(avatar)):
        with open(str(avatar), "rb") as f:
            data = f.read()
    if not data or peer is None:
        return False
    uploaded = await client.upload_file(data, file_name="photo.png")
    await client(_raw_stub(
        "channels", "EditPhotoRequest", channel=peer, photo=uploaded))
    return True



_UTILS_ATTRS = {
    "answer": _utils_answer,
    "answer_file": _utils_answer_file,
    "get_args": _get_args,
    "get_args_raw": _get_args_raw,
    "get_args_split_by": _get_args_split_by,
    "get_args_html": lambda m: _escape_html(_event_args(m)),
    "get_args_int": lambda m: [int(x) for x in _get_args(m)
                               if str(x).lstrip("-").isdigit()],
    "get_args_bool": _utils_get_args_bool,
    "get_kwargs": _utils_get_kwargs,
    "iter_attrs": _utils_iter_attrs,
    "validate_html": _utils_validate_html,
    "get_chat_id": lambda m: getattr(m, "chat_id", 0),
    "get_entity_id": lambda e: getattr(e, "id", 0),
    "escape_html": _escape_html,
    "escape_non_html": _utils_escape_non_html,
    "escape_quotes": _utils_escape_quotes,
    "remove_html": _strip_html,
    "remove_emoji": _utils_remove_emoji,
    "sanitize_text": _utils_sanitise_text,
    "sanitise_text": _utils_sanitise_text,
    "get_lang_flag": _utils_get_lang_flag,
    "ascii_face": lambda: "(\u2022\u203f\u2022)",
    "check_url": _utils_check_url,
    "is_url": _utils_check_url,
    "get_entity_url": lambda e, openmessage=False:
        "tg://user?id=%s" % getattr(e, "id", 0),
    "get_link": lambda u: "tg://user?id=%s" % getattr(u, "id", 0),
    "mention": _mention,
    "get_user": _get_user,
    "get_target": _get_target,
    "get_topic": _utils_get_topic,
    "get_topic_id": _utils_get_topic_id,
    "mime_type": _utils_mime_type,
    "get_message_link": _utils_get_message_link,
    "has_media": lambda m: bool(getattr(m, "media", None)),
    "extract_urls": lambda t: re.findall(
        r"https?://[^\s<>\"']+", str(t or "")),
    "censor": _utils_censor,
    "is_serializable": lambda v: _jsonable(v) is not None,
    "smart_split": _smart_split,
    "array_sum": lambda arrays: [item for arr in arrays for item in arr],
    "run_sync": _run_sync,
    "run_async": _utils_run_async,
    "rand": lambda size: "".join(
        random.choice("abcdefghijklmnopqrstuvwxyz0123456789")
        for _ in range(size)),
    "chunks": lambda lst, n: [list(lst)[i:i + n]
                              for i in range(0, len(list(lst)), n)],
    "merge": lambda *dicts: {k: v for d in dicts if isinstance(
        d, dict) for k, v in d.items()},
    "format_file_size": _utils_format_file_size,
    "get_iso_time": lambda ts=None: datetime.datetime.fromtimestamp(
        ts or time.time(), datetime.timezone.utc).isoformat(),
    "safe_getattr": lambda obj, name, default=None: getattr(
        obj, name, default),
    "ensure_child_watcher": lambda: None,
    "atexit": lambda func, *a, **k: func,
    "get_hostname": lambda: __import__("socket").gethostname(),
    "resolve_domain": lambda domain: __import__(
        "socket").gethostbyname(str(domain)),
    "is_port_open": lambda host, port, timeout=2: _is_port_open(
        host, port, timeout),
    "get_network_interfaces": _utils_network_interfaces,
    "get_version_raw": lambda: _VERSION,
    "get_base_dir": lambda: os.path.dirname(
        os.path.abspath(_DB_PATH)),
    "get_dir": lambda mod=None: os.path.dirname(
        os.path.abspath(_DB_PATH)),
    "register_placeholder": _register_placeholder,
    "unregister_placeholders": _utils_unregister_placeholders,
    "get_placeholder": _utils_get_placeholder,
    "get_placeholders": _utils_get_placeholders_async,
    "config_placeholders": _utils_config_placeholders,
    "module_placeholders": _utils_module_placeholders,
    "help_placeholders": _utils_help_placeholders,
    "debug_placeholders": lambda *a, **k: dict(_PLACEHOLDERS),
    "is_async_enabled": lambda: True,
    "get_loading_placeholder": lambda *a, **k: "\u23f3",
    "uptime": _utils_uptime,
    "formatted_uptime": _utils_formatted_uptime,
    "get_ram_usage": _utils_ram_mb,
    "get_ram_usage_system": _utils_ram_mb,
    "get_swap_usage": _utils_swap_usage,
    "get_cpu_usage": _utils_cpu_usage,
    "get_disk_usage": _utils_disk_usage,
    "get_ip_address": _utils_ip_address,
    "get_platform_name": lambda: "RCUB",
    "get_named_platform": lambda: "RCUB",
    "get_platform_emoji": lambda: "",
    "get_named_platform_emoji": lambda: "",
    "get_git_info": _utils_git_info,
    "get_git_hash": _utils_git_hash,
    "get_commit_url": _utils_commit_url,
    "get_git_status": _utils_git_status,
    "get_last_commit_message": _utils_last_commit_message,
    "get_commit_count": lambda: 0,
    "is_up_to_date": _utils_is_up_to_date,
    "relocate_entities": _utils_relocate_entities,
    "find_caller": _utils_find_caller,
    "wait_for_content_channel": _utils_wait_for_content_channel,
    "set_avatar": _utils_set_avatar,
    "dnd": _utils_dnd,
    "asset_channel": _asset_channel,
    "asset_forum_topic": _asset_forum_topic,
    "invite_inline_bot": _invite_inline_bot,
    "get_prefix": lambda *a, **k: _PREFIX,
    "get_prefixes": lambda *a, **k: [_PREFIX],
    "animate": _animate,
    "get_command_text": lambda event: getattr(event, "text", "") or "",
    "parse_arguments": lambda text, prefix=None:
        text.split(maxsplit=1)[1].split() if len(text.split(maxsplit=1)) > 1
        else [],
    "rich_message_to_html": _rich_message_to_html,
}


def _is_port_open(host, port, timeout=2):
    import socket
    try:
        with socket.create_connection((str(host), int(port)),
                                      timeout=timeout):
            return True
    except Exception:
        return False


# --------------------------------------------------------------------------
# Fake packages in sys.modules: core.* (MCUB), hikka/heroku + relative
# imports (rcub_modules.*), telethon/herokutl/hikkatl stubs.
# --------------------------------------------------------------------------

class _StubMeta(type):
    def __getattr__(cls, name):
        # Nested invention only for generic (non-TL) stub classes;
        # TL classes answer honestly (CONSTRUCTOR_ID/_fields are
        # real attributes, typos are AttributeErrors).
        if name.startswith("_") or not getattr(cls, "_generic_stub",
                                               False):
            raise AttributeError(name)
        stub = _stub_class(cls.__module__, name)
        setattr(cls, name, stub)
        return stub


class _Stub(_TLObject, metaclass=_StubMeta):
    """Registry-created TL type/request (or generic fake-package
    placeholder). Fields default to None like Telethon; unknown
    attributes raise instead of inventing truthy stubs."""

    _generic_stub = False

    def __init__(self, *args, **kwargs):
        self._args = args
        self._kwargs = kwargs
        fields = type(self)._fields or ()
        for index, field in enumerate(fields):
            if field in kwargs:
                setattr(self, field, kwargs[field])
            elif index < len(args):
                setattr(self, field, args[index])
            else:
                setattr(self, field, None)
        for key, value in kwargs.items():
            if key not in vars(self):
                setattr(self, key, value)

    def __getattr__(self, name):
        if name.startswith("_") \
                or not getattr(type(self), "_generic_stub", False):
            raise AttributeError(
                "%s object has no attribute %r"
                % (type(self).__name__, name))
        return _Stub()

    def __bool__(self):
        return True

    def __str__(self):
        text = vars(self).get("text")
        return str(text) if text else self.stringify()


# --- TL constructor registry (compats/telethon/tl_registry.py) ---
# One canonical class per constructor across every alias top
# (telethon/herokutl/hikkatl/ataraxiatl) and
# across types/tl.types: identity and isinstance hold in stub mode.
_TL_TOPS = ("telethon", "herokutl", "hikkatl", "ataraxiatl")
_TL_REGISTRY = None
_TL_CLASSES = {}
_TL_EXPLICIT = {}


def _load_tl_registry():
    global _TL_REGISTRY
    if _TL_REGISTRY is not None:
        return _TL_REGISTRY
    registry = {"types": {}, "functions": {}, "namespaced": {},
                "namespaces": set()}
    try:
        path = os.path.join(_compat_dir(), "telethon",
                            "tl_registry.py")
        namespace = {"__file__": path}
        try:
            _loader = importlib.machinery.SourceFileLoader(
                "rcub_tl_registry", path)
            exec(_loader.get_code("rcub_tl_registry"), namespace)
        except Exception:
            with open(path, encoding="utf-8") as f:
                exec(compile(f.read(), path, "exec"), namespace)
        for line in namespace["TL_REGISTRY"].splitlines():
            parts = line.split(" ")
            if len(parts) < 3:
                continue
            kind = parts[0]
            if kind == "T":
                name, cid = parts[1], parts[2]
                fields = tuple(parts[3].split(",")) \
                    if len(parts) > 3 and parts[3] else ()
                registry["types"][name] = (int(cid, 16), fields)
            elif kind in ("F", "N"):
                ns, name, cid = parts[1], parts[2], parts[3]
                fields = tuple(parts[4].split(",")) \
                    if len(parts) > 4 and parts[4] else ()
                key = "functions" if kind == "F" else "namespaced"
                registry[key][(ns, name)] = (int(cid, 16), fields)
                if kind == "F" and ns != "-":
                    registry["namespaces"].add(ns)
    except Exception as e:
        _log("TL registry unavailable (%s); hand field tables only" % e)
    _TL_REGISTRY = registry
    return registry


def _tl_fields_for(name, namespace=None):
    """Field order for a TL constructor: registry (layer 233,
    Telethon __init__ order) wins over the hand tables."""
    registry = _load_tl_registry()
    if namespace is not None:
        entry = registry["functions"].get((namespace, name))
        if entry is not None:
            return entry[1]
        return _RAW_FIELDS.get((namespace, name)) or ()
    entry = registry["types"].get(name)
    if entry is not None:
        return entry[1]
    return _TL_TYPE_FIELDS.get(name) \
        or _ENTITY_FIELDS.get(name) or ()


def _make_tl_class(name, module, base, constructor_id, fields):
    return _StubMeta(name, (base,), {
        "__module__": module,
        "CONSTRUCTOR_ID": constructor_id,
        "_fields": tuple(fields),
        "_generic_stub": False,
    })


def _tl_type_class(name):
    """Canonical telethon.tl.types.<name> class (explicit shim
    classes win: Message is Event, User/Chat/Channel are Entity
    subclasses, MessageEntity* are _MessageEntity subclasses)."""
    if name in _TL_EXPLICIT:
        return _TL_EXPLICIT[name]
    if name in _ENTITY_CLASSES:
        return _ENTITY_CLASSES[name]
    key = ("types", name)
    cls = _TL_CLASSES.get(key)
    if cls is None:
        registry = _load_tl_registry()
        cid, fields = registry["types"].get(
            name, (0, _tl_fields_for(name)))
        cls = _make_tl_class(name, "telethon.tl.types", _Stub,
                             cid, fields)
        _TL_CLASSES[key] = cls
    return cls


def _tl_function_class(namespace, name):
    """Canonical telethon.tl.functions.<namespace>.<name> request
    class (TLRequest subclass, positional fields mapped)."""
    key = ("functions", namespace, name)
    cls = _TL_CLASSES.get(key)
    if cls is None:
        registry = _load_tl_registry()
        cid, fields = registry["functions"].get(
            (namespace, name),
            (0, _tl_fields_for(name, namespace)))
        module = "telethon.tl.functions" + (
            "." + namespace if namespace not in (None, "-") else "")
        cls = _make_tl_class(name, module, _TLRequest, cid, fields)
        # _Stub.__init__ does the field mapping; TLRequest is the
        # isinstance base modules check against.
        cls.__bases__ = (_Stub, _TLRequest)
        _TL_CLASSES[key] = cls
    return cls


def _tl_namespaced_type_class(namespace, name):
    key = ("namespaced", namespace, name)
    cls = _TL_CLASSES.get(key)
    if cls is None:
        registry = _load_tl_registry()
        cid, fields = registry["namespaced"].get((namespace, name),
                                                 (0, ()))
        cls = _make_tl_class(
            name, "telethon.tl.types." + namespace, _Stub, cid, fields)
        _TL_CLASSES[key] = cls
    return cls


def _stub_class(module, name):
    """Generic fake-package placeholder class, canonical per
    (module, name) so identity holds across alias tops."""
    rest = module
    for top in _TL_TOPS:
        if module == top or module.startswith(top + "."):
            rest = "telethon" + module[len(top):]
            break
    key = ("generic", rest, name)
    cls = _TL_CLASSES.get(key)
    if cls is None:
        cls = _StubMeta(name, (_Stub,), {
            "__module__": rest, "_fields": (),
            "_generic_stub": True})
        _TL_CLASSES[key] = cls
    return cls


def _tl_rest(module_name):
    """telethon-family module name -> path below the top
    ('' / 'tl.types' / 'tl.functions.channels' / ...), else None."""
    for top in _TL_TOPS:
        if module_name == top:
            return ""
        if module_name.startswith(top + "."):
            return module_name[len(top) + 1:]
    return None


_TL_EXPLICIT.update({
    "PeerUser": PeerUser, "PeerChat": PeerChat,
    "PeerChannel": PeerChannel, "User": User, "Chat": Chat,
    "Channel": Channel, "Message": Event,
    "ChatAdminRights": ChatAdminRights,
    "ChatBannedRights": ChatBannedRights,
    "InputPeerUser": InputPeerUser, "InputPeerChat": InputPeerChat,
    "InputPeerChannel": InputPeerChannel,
    "InputPeerSelf": InputPeerSelf,
    "Document": Document, "Photo": Photo, "WebPage": WebPage,
    "MessageMediaPhoto": MessageMediaPhoto,
    "MessageMediaDocument": MessageMediaDocument,
    "MessageMediaWebPage": MessageMediaWebPage,
    "MessageMediaPaidMedia": MessageMediaPaidMedia,
})


# Telethon submodules with a fixed, honest surface: unknown names
# raise AttributeError instead of inventing a stub class.
_TL_HONEST_RESTS = frozenset((
    "", "tl", "tl.custom", "custom", "utils", "sessions", "hints",
    "events", "extensions", "extensions.html",
    "extensions.markdown", "extensions.richparser",
    "tl.tlobject", "tl.custom.message", "tl.custom.button",
    "tl.custom.draft", "tl.custom.file", "custom.file",
))


class _StubModule(types.ModuleType):
    def __dir__(self):
        names = set(super().__dir__())
        rest = _tl_rest(self.__name__)
        if rest in ("tl.types", "types"):
            names.update(_load_tl_registry()["types"])
            names.update(_TL_EXPLICIT)
            names.update(_ENTITY_CLASSES)
        elif rest is not None and rest.startswith("tl.functions."):
            namespace = rest.split(".")[2]
            names.update(
                name for ns, name in
                _load_tl_registry()["functions"] if ns == namespace)
        return sorted(names)

    def __getattr__(self, name):
        if name.startswith("_"):
            raise AttributeError(name)
        rest = _tl_rest(self.__name__)
        if rest is not None:
            if rest in ("tl.types", "types"):
                cls = _tl_type_class(name)
                setattr(self, name, cls)
                return cls
            if rest == "tl.functions":
                registry = _load_tl_registry()
                if name in registry["namespaces"] or name in (
                        "auth", "account", "bots", "channels",
                        "chatlists", "contacts", "folders", "help",
                        "langpack", "messages", "payments", "phone",
                        "photos", "premium", "smsjobs", "stats",
                        "stickers", "stories", "updates", "upload",
                        "users"):
                    module = sys.modules.get(self.__name__ + "." + name)
                    if module is None:
                        module = _make_module(
                            self.__name__ + "." + name,
                            package=True, stub=True)
                    setattr(self, name, module)
                    return module
                cls = _tl_function_class("-", name)
                setattr(self, name, cls)
                return cls
            if rest.startswith("tl.functions."):
                namespace = rest.split(".")[2]
                cls = _tl_function_class(namespace, name)
                setattr(self, name, cls)
                return cls
            if rest.startswith("tl.types."):
                namespace = rest.split(".")[2]
                cls = _tl_namespaced_type_class(namespace, name)
                setattr(self, name, cls)
                return cls
            if rest in _TL_HONEST_RESTS:
                raise AttributeError(
                    "module %r has no attribute %r"
                    % (self.__name__, name))
        stub = _stub_class(self.__name__, name)
        setattr(self, name, stub)
        return stub


class _HonestModule(types.ModuleType):
    """Known-but-unimplemented API: importing the module works,
    touching any public name raises ImportError naming the missing
    API instead of returning a truthy invented stub class."""

    def __getattr__(self, name):
        if name.startswith("_"):
            raise AttributeError(name)
        raise ImportError(
            "%s.%s is not implemented in RCUB compat (no stub "
            "fallback)" % (self.__name__, name))


def _make_module(name, package=False, stub=False, honest=False, **attrs):
    if honest:
        module = _HonestModule(name)
    elif stub:
        module = _StubModule(name)
    else:
        module = types.ModuleType(name)
    module.__file__ = "<rcub_sidecar %s>" % name
    module.__package__ = name if package else \
        name.rpartition(".")[0]
    try:
        module.__spec__ = importlib.util.spec_from_loader(
            name, loader=None, is_package=package)
        module.__spec__.submodule_search_locations = \
            [] if package else None
    except Exception:
        module.__spec__ = None
    if package:
        module.__path__ = []
    for key, value in attrs.items():
        setattr(module, key, value)
    sys.modules[name] = module
    if "." in name:
        parent_name, _, child = name.rpartition(".")
        parent = sys.modules.get(parent_name)
        if parent is not None:
            setattr(parent, child, module)
    return module


class _StubLoader:
    def create_module(self, spec):
        module = _StubModule(spec.name)
        module.__path__ = []
        module.__file__ = "<rcub_sidecar stub %s>" % spec.name
        return module

    def exec_module(self, module):
        pass


class _HonestLoader:
    def create_module(self, spec):
        module = _HonestModule(spec.name)
        module.__path__ = []
        module.__file__ = "<rcub_sidecar honest %s>" % spec.name
        return module

    def exec_module(self, module):
        pass


class _StubFinder:
    """Creates stub submodules for fake-package imports such as
    `from telethon.tl.functions.account import CheckUsernameRequest`
    or `from heroku.inline.types import InlineCall`."""

    _PREFIXES = ("telethon.", "herokutl.", "hikkatl.", "ataraxiatl.",
                 "hikka.", "heroku.", "friendly_telegram.", "ftg.")

    # Known ataraxia tree (compats/ataraxia): anything else under
    # ataraxia. is an honest ImportError, not a silent stub
    # package whose attributes invent classes (audit 11 P2).
    _ATARAXIA_KNOWN = frozenset(
        "loader utils security validators types inline geek "
        "translations main version libraries database log pointers "
        "client dispatcher inline.bot inline.botapi inline.convert "
        "inline.errors inline.events inline.form inline.guest "
        "inline.list inline.utils inline.core inline.screens "
        "inline.types inline.manager utils.args utils.ataraxia "
        "utils.entity utils.git utils.messages utils.network "
        "utils.other utils.output utils.placeholders "
        "utils.platform inline.token_obtainment _internal _cache "
        "_reference_finder api emoji pack runtime "
        "runtime.specs runtime.filters runtime.config "
        "runtime.module runtime.guard runtime.context "
        "runtime.source".split())

    # Known rcub_modules tree (relative imports of hikka/heroku/
    # ataraxia/mcub modules land here); anything else under
    # rcub_modules. is an honest ImportError instead of a silent
    # stub package. (Elys compat was removed: elys.* and its
    # elys-only submodules no longer resolve at all.)
    _RCUB_KNOWN = frozenset(
        "loader utils security validators types inline database "
        "translations main version geek libraries pointers log "
        "tl_cache dispatcher client strings compat compat.geek "
        "compat.dragon compat.pyroproxy web web.core web.debugger "
        "_internal _local_storage inline.types inline.core "
        "inline.form inline.gallery inline.list inline.events "
        "inline.utils inline.query_gallery inline.bot_pm "
        "inline.screens inline.manager inline.guest inline.bot "
        "inline.botapi inline.convert inline.errors "
        "inline.token_obtainment utils.args utils.ataraxia "
        "utils.entity utils.git utils.messages utils.network "
        "utils.other utils.output utils.placeholders "
        "utils.platform utils.rich _reference_finder loaded".split())

    def find_spec(self, fullname, path=None, target=None):
        if fullname in sys.modules:
            return None
        if fullname.startswith("rcub_modules.loaded."):
            _stem = fullname[len("rcub_modules.loaded."):]
            if "." not in _stem:
                for _ext in (".py", ".PY"):
                    _path = os.path.join(_MODULES_DIR, _stem + _ext)
                    if os.path.isfile(_path):
                        return importlib.util.spec_from_file_location(
                            fullname, _path)
            return None
        if fullname.startswith("rcub_modules."):
            rest = fullname[len("rcub_modules."):]
            if rest in self._RCUB_KNOWN:
                return importlib.util.spec_from_loader(
                    fullname, _StubLoader(), is_package=True)
            return None
        if fullname.startswith("ataraxia."):
            if fullname[len("ataraxia."):] in self._ATARAXIA_KNOWN:
                return importlib.util.spec_from_loader(
                    fullname, _StubLoader(), is_package=True)
            return None
        if fullname.startswith(self._PREFIXES):
            return importlib.util.spec_from_loader(
                fullname, _StubLoader(), is_package=True)
        return None


sys.meta_path.append(_StubFinder())


class _EventBuilder:
    """telethon.events.* builder: carries the filter kwargs
    (pattern/chats/blacklist_chats/from_users/incoming/outgoing/
    forwards/func, Raw types=, CallbackQuery data=) so client.on /
    register.event deliver by type instead of as plain watchers."""

    _event_type = "newmessage"

    _POSITIONAL = {
        "newmessage": ("chats", "blacklist_chats", "func", "pattern"),
        "messageedited": ("chats", "blacklist_chats", "func", "pattern"),
        "messagedeleted": ("chats", "blacklist_chats", "func"),
        "callbackquery": ("data", "pattern", "chats", "blacklist_chats",
                          "func"),
        "inlinequery": ("pattern", "func"),
        "chataction": ("chats", "func"),
        "userupdate": ("chats", "func"),
        "album": ("chats", "blacklist_chats", "func"),
    }

    def __init__(self, *args, **kwargs):
        self.args = args
        self.filters = dict(kwargs)
        _fields = self._POSITIONAL.get(self._event_type, ())
        for _i, _val in enumerate(args):
            if _i < len(_fields) and _fields[_i] not in self.filters \
                    and _val is not None:
                self.filters[_fields[_i]] = _val
        if args and self._event_type == "raw" \
                and "types" not in self.filters:
            self.filters["types"] = args
        for key, value in self.filters.items():
            setattr(self, key, value)

    def __repr__(self):
        return "events.%s(%r)" % (type(self).__name__, self.filters)


def _event_builder_class(name, event_type):
    return type(name, (_EventBuilder,),
                {"_event_type": event_type, "Event": Event,
                 "__module__": "telethon.events"})


_EVENT_BUILDERS = {
    name: _event_builder_class(name, event_type)
    for name, event_type in (
        ("NewMessage", "newmessage"),
        ("MessageEdited", "messageedited"),
        ("MessageDeleted", "messagedeleted"),
        ("MessageRead", "messageread"),
        ("ChatAction", "chataction"),
        ("UserUpdate", "userupdate"),
        ("Album", "album"),
        ("InlineQuery", "inlinequery"),
        ("CallbackQuery", "callbackquery"),
        ("JoinRequest", "joinrequest"),
        ("GuestMessage", "guestmessage"),
        ("Raw", "raw"),
    )
}


class StopPropagation(Exception):
    pass


class _TelethonButton:
    """Direct telethon.Button.* surface (same normalized dicts)."""

    _factory = None

    @classmethod
    def _f(cls):
        if cls._factory is None:
            cls._factory = _ButtonFactory(None)
        return cls._factory

    @staticmethod
    def inline(text, data=None, style=None, icon=None, **kw):
        return _TelethonButton._f().inline(
            text, data=data, style=style, icon=icon, **kw)

    callback = inline

    @staticmethod
    def url(text, url, style=None, icon=None, **kw):
        return _TelethonButton._f().url(text, url, style=style, icon=icon)

    @staticmethod
    def switch_inline(text, query="", same_peer=True, style=None,
                      icon=None, **kw):
        return _TelethonButton._f().switch_inline(
            text, query, same_peer=same_peer, style=style, icon=icon)

    @staticmethod
    def text(text, resize=True, selective=False, style=None, icon=None,
             **kw):
        return _TelethonButton._f().text(
            text, resize=resize, selective=selective, style=style,
            icon=icon)

    @staticmethod
    def copy(text="Copy", copy_text=None, style=None, icon=None, **kw):
        return _TelethonButton._f().copy(
            text, copy_text=copy_text, style=style, icon=icon)

    @staticmethod
    def game(text="Play Game", style=None, icon=None, **kw):
        return _TelethonButton._f().game(text, style=style, icon=icon)

    @staticmethod
    def request_phone(text="Share phone", request_title=None, style=None,
                      icon=None, **kw):
        return _TelethonButton._f().request_phone(
            text, request_title=request_title, style=style, icon=icon)

    @staticmethod
    def request_location(text="Share location", request_title=None,
                         live_period=None, style=None, icon=None, **kw):
        return _TelethonButton._f().request_location(
            text, request_title=request_title, live_period=live_period,
            style=style, icon=icon)

    @staticmethod
    def request_poll(text="Create Poll", request_title=None, quiz=False,
                     style=None, icon=None, **kw):
        return _TelethonButton._f().request_poll(
            text, request_title=request_title, quiz=quiz, style=style,
            icon=icon)

    @staticmethod
    def unknown(data=None, text="Button", style=None, icon=None, **kw):
        return _TelethonButton._f().unknown(
            data, text, style=style, icon=icon)

    @staticmethod
    def auth(text, url=None, style=None, icon=None, **kw):
        return _TelethonButton._f().auth(
            text, url=url, style=style, icon=icon)

    @staticmethod
    def buy(text="Buy", style=None, icon=None, **kw):
        return _TelethonButton._f().buy(text, style=style, icon=icon)

    @staticmethod
    def web_app(text, url, style=None, icon=None, **kw):
        return _TelethonButton._f().web_app(
            text, url, style=style, icon=icon)

    @staticmethod
    def from_array(buttons):
        return _normalize_buttons(buttons)


class _FloodWaitError(Exception):
    def __init__(self, seconds=0, *args):
        super().__init__(*args)
        self.seconds = seconds


class _ScamDetectionError(Exception):
    pass


class _ErrorModule(types.ModuleType):
    def __getattr__(self, name):
        if name.startswith("_"):
            raise AttributeError(name)
        cls = _rpc_error_class(name)
        setattr(self, name, cls)
        return cls


def _resolve_id(value):
    chat_id = _chat_id_from_ref(value)
    if chat_id is None:
        return (value, None)
    bare, kind = _bare_from_marked(chat_id)
    peer_cls = {"user": PeerUser, "chat": PeerChat,
                "channel": PeerChannel}[kind]
    return (bare, peer_cls)


def _utf16_to_index(text, offset):
    units = 0
    for index, char in enumerate(text):
        if units >= offset:
            return index
        units += 2 if ord(char) > 0xFFFF else 1
    return len(text)


_HTML_ENTITY_TAGS = {
    "b": "bold", "strong": "bold", "i": "italic", "em": "italic",
    "u": "underline", "ins": "underline", "s": "strike",
    "strike": "strike", "del": "strike", "code": "code",
    "pre": "pre", "blockquote": "blockquote",
    "tg-spoiler": "spoiler",
}


def _html_parse(text):
    """telethon.extensions.html.parse: (plain_text, entities)
    with UTF-16 offsets, MessageEntity* objects."""
    from html.parser import HTMLParser

    plain = []
    entities = []
    stack = []
    length = [0]

    class Parser(HTMLParser):
        def handle_starttag(self, tag, attrs):
            attrs = dict(attrs)
            if tag == "br":
                plain.append("\n")
                length[0] += 1
                return
            stack.append((tag, length[0], attrs))

        def handle_startendtag(self, tag, attrs):
            if tag == "br":
                plain.append("\n")
                length[0] += 1

        def handle_endtag(self, tag):
            for index in range(len(stack) - 1, -1, -1):
                if stack[index][0] == tag:
                    _, start, attrs = stack.pop(index)
                    break
            else:
                return
            span = length[0] - start
            if span <= 0:
                return
            if tag == "a":
                href = attrs.get("href") or ""
                match = re.match(r"tg://user\?id=(\d+)", href)
                if match:
                    entities.append(_entity_class("mention_name")(
                        start, span, user_id=int(match.group(1))))
                elif href:
                    entities.append(_entity_class("text_url")(
                        start, span, url=href))
                return
            if tag == "tg-emoji":
                emoji_id = attrs.get("emoji-id") or attrs.get("id")
                if emoji_id:
                    entities.append(_entity_class("custom_emoji")(
                        start, span, document_id=int(emoji_id)))
                return
            if tag == "span" and "tg-spoiler" in (
                    attrs.get("class") or ""):
                entities.append(_entity_class("spoiler")(start, span))
                return
            type_name = _HTML_ENTITY_TAGS.get(tag)
            if type_name:
                fields = {}
                if tag == "pre":
                    cls = attrs.get("class") or ""
                    match = re.search(r"language-([\w+-]+)", cls)
                    if match:
                        fields["language"] = match.group(1)
                if tag == "blockquote" and "expandable" in attrs:
                    fields["collapsed"] = True
                entities.append(_entity_class(type_name)(
                    start, span, **fields))

        def handle_data(self, data):
            plain.append(data)
            length[0] += _utf16_len(data)

    Parser(convert_charrefs=True).feed(str(text or ""))
    entities.sort(key=lambda e: (e.offset, -e.length))
    return "".join(plain), entities


def _html_unparse(text, entities=None):
    """telethon.extensions.html.unparse: plain + entities -> HTML."""
    text = _text_of(text)
    tags = {
        "bold": ("<b>", "</b>"), "italic": ("<i>", "</i>"),
        "underline": ("<u>", "</u>"), "strike": ("<s>", "</s>"),
        "code": ("<code>", "</code>"), "spoiler": (
            '<span class="tg-spoiler">', "</span>"),
        "blockquote": ("<blockquote>", "</blockquote>"),
    }
    spans = []
    for entity in entities or []:
        type_name = _entity_type_name(
            getattr(entity, "_type", None)
            or type(entity).__name__)
        start = _utf16_to_index(text, entity.offset)
        end = _utf16_to_index(text, entity.offset + entity.length)
        if type_name == "text_url":
            pair = ('<a href="%s">' % _escape_html(
                getattr(entity, "url", "") or ""), "</a>")
        elif type_name == "mention_name":
            pair = ('<a href="tg://user?id=%s">'
                    % getattr(entity, "user_id", 0), "</a>")
        elif type_name == "custom_emoji":
            pair = ('<tg-emoji emoji-id="%s">'
                    % getattr(entity, "document_id", 0), "</tg-emoji>")
        elif type_name == "pre":
            pair = ("<pre>", "</pre>")
        elif type_name in tags:
            pair = tags[type_name]
        else:
            continue
        spans.append((start, end, pair))
    result = _escape_html(text)
    # Insert on escaped text via index mapping of plain offsets.
    escaped_index = []
    pos = 0
    for char in text:
        escaped_index.append(pos)
        pos += len(_escape_html(char))
    escaped_index.append(pos)
    for start, end, (open_tag, close_tag) in sorted(
            spans, key=lambda s: (-s[0], s[1])):
        e_start, e_end = escaped_index[start], escaped_index[end]
        result = (result[:e_start] + open_tag + result[e_start:e_end]
                  + close_tag + result[e_end:])
    return result


_MARKDOWN_TOKENS = (
    (re.compile(r"```(\w*)\n?(.*?)```", re.S), "pre"),
    (re.compile(r"\*\*(.+?)\*\*", re.S), "bold"),
    (re.compile(r"__(.+?)__", re.S), "italic"),
    (re.compile(r"~~(.+?)~~", re.S), "strike"),
    (re.compile(r"`([^`]+)`"), "code"),
    (re.compile(r"\[([^\]]+)\]\(([^)]+)\)"), "text_url"),
)


def _markdown_parse(text):
    """telethon.extensions.markdown.parse subset: **bold**,
    __italic__, ~~strike~~, `code`, ```pre```, [text](url)."""
    text = _text_of(text)
    plain = []
    entities = []
    length = 0
    pos = 0
    while pos < len(text):
        best = None
        for pattern, type_name in _MARKDOWN_TOKENS:
            match = pattern.search(text, pos)
            if match and (best is None
                          or match.start() < best[0].start()):
                best = (match, type_name)
        if best is None:
            plain.append(text[pos:])
            break
        match, type_name = best
        plain.append(text[pos:match.start()])
        length += _utf16_len(text[pos:match.start()])
        inner = match.group(2) if type_name in ("pre", "text_url") \
            else match.group(1)
        fields = {}
        if type_name == "pre" and match.group(1):
            fields["language"] = match.group(1)
        if type_name == "text_url":
            inner = match.group(1)
            fields["url"] = match.group(2)
        entities.append(_entity_class(type_name)(
            length, _utf16_len(inner), **fields))
        plain.append(inner)
        length += _utf16_len(inner)
        pos = match.end()
    return "".join(plain), entities


def _markdown_unparse(text, entities=None):
    markers = {"bold": "**", "italic": "__", "strike": "~~",
               "code": "`"}
    text = _text_of(text)
    spans = []
    for entity in entities or []:
        type_name = _entity_type_name(
            getattr(entity, "_type", None)
            or type(entity).__name__)
        if type_name in markers:
            spans.append((_utf16_to_index(text, entity.offset),
                          _utf16_to_index(
                              text, entity.offset + entity.length),
                          markers[type_name], markers[type_name]))
        elif type_name == "text_url":
            spans.append((_utf16_to_index(text, entity.offset),
                          _utf16_to_index(
                              text, entity.offset + entity.length),
                          "[", "](%s)" % (entity.url or "")))
    for start, end, open_mark, close_mark in sorted(
            spans, key=lambda s: -s[0]):
        text = (text[:start] + open_mark + text[start:end]
                + close_mark + text[end:])
    return text


class _ParseMode:
    """utils.sanitize_parse_mode result: .parse/.unparse."""

    def __init__(self, mode):
        self.mode = mode

    def parse(self, text):
        if self.mode == "html":
            return _html_parse(text)
        if self.mode == "markdown":
            return _markdown_parse(text)
        return text, []

    def unparse(self, text, entities=None):
        if self.mode == "html":
            return _html_unparse(text, entities)
        if self.mode == "markdown":
            return _markdown_unparse(text, entities)
        return text


def _sanitize_parse_mode(mode):
    if mode is None or mode is False:
        return None
    if isinstance(mode, _ParseMode):
        return mode
    if callable(getattr(mode, "parse", None)):
        return mode
    name = str(mode).strip().lower()
    if name in ("html", "htm"):
        return _ParseMode("html")
    if name in ("markdown", "md"):
        return _ParseMode("markdown")
    if name in ("", "none", "text", "plain"):
        return None
    raise ValueError("unknown parse mode %r" % (mode,))


def _parse_phone(phone):
    cleaned = re.sub(r"[^\d+]", "", str(phone or ""))
    cleaned = ("+" if cleaned.startswith("+") else "") \
        + cleaned.replace("+", "")
    return cleaned or None


def _get_extension(media):
    name = getattr(media, "name", None) \
        or getattr(media, "file_name", None) or ""
    if "." in str(name):
        return "." + str(name).rsplit(".", 1)[-1].lower()
    mime = getattr(media, "mime_type", None) or ""
    return {"image/jpeg": ".jpg", "image/png": ".png",
            "video/mp4": ".mp4", "audio/mpeg": ".mp3",
            "audio/ogg": ".ogg", "application/pdf": ".pdf",
            "image/webp": ".webp", "image/gif": ".gif"}.get(mime, "")


def _split_text(text, entities=None, limit=4096):
    """utils.split_text: [(chunk, entities)] at word boundaries."""
    text = _text_of(text)
    if len(text) <= limit:
        return [(text, list(entities or []))]
    chunks = []
    rest = text
    offset = 0
    while len(rest) > limit:
        cut = rest.rfind("\n", 0, limit)
        if cut < limit // 2:
            cut = rest.rfind(" ", 0, limit)
        if cut <= 0:
            cut = limit
        chunk = rest[:cut]
        chunks.append((chunk, _entities_in_range(
            entities, offset, offset + _utf16_len(chunk))))
        offset += _utf16_len(rest[:cut + 1])
        rest = rest[cut + 1:] if rest[cut] in " \n" else rest[cut:]
    chunks.append((rest, _entities_in_range(
        entities, offset, offset + _utf16_len(rest))))
    return chunks


def _entities_in_range(entities, start, end):
    result = []
    for entity in entities or []:
        if start <= entity.offset < end:
            clone = type(entity)(
                entity.offset - start,
                min(entity.length, end - entity.offset),
                **{k: v for k, v in vars(entity).items()
                   if k not in ("offset", "length")})
            result.append(clone)
    return result


def _add_surrogate(text):
    return str(text or "").encode(
        "utf-16-le", "surrogatepass").decode(
        "utf-16-le", "surrogatepass")


def _del_surrogate(text):
    return "".join(char for char in str(text or "")
                   if not 0xD800 <= ord(char) <= 0xDFFF)


class _RichBuilder:
    """telethon.custom.RichBuilder (Telethon-MCUB helper):
    chainable rich-HTML builder, str() renders the HTML."""

    def __init__(self):
        self._parts = []

    def _add(self, html):
        self._parts.append(html)
        return self

    def h1(self, text):
        return self._add("<h1>%s</h1>" % _escape_html(text))

    def h2(self, text):
        return self._add("<h2>%s</h2>" % _escape_html(text))

    def h3(self, text):
        return self._add("<h3>%s</h3>" % _escape_html(text))

    def h4(self, text):
        return self._add("<h4>%s</h4>" % _escape_html(text))

    def h5(self, text):
        return self._add("<h5>%s</h5>" % _escape_html(text))

    def h6(self, text):
        return self._add("<h6>%s</h6>" % _escape_html(text))

    def p(self, text):
        return self._add("<p>%s</p>" % text)

    def pre(self, text, language=None):
        attr = ' class="language-%s"' % language if language else ""
        return self._add("<pre%s>%s</pre>" % (attr, _escape_html(text)))

    def quote(self, text, expandable=False):
        attr = " expandable" if expandable else ""
        return self._add(
            "<blockquote%s>%s</blockquote>" % (attr, text))

    blockquote = quote

    def details(self, summary, text, open=False):
        return self._add("<details%s><summary>%s</summary>%s</details>"
                         % (" open" if open else "",
                            _escape_html(summary), text))

    def ul(self, items):
        return self._add("<ul>%s</ul>" % "".join(
            "<li>%s</li>" % item for item in items))

    def ol(self, items):
        return self._add("<ol>%s</ol>" % "".join(
            "<li>%s</li>" % item for item in items))

    def checklist(self, items):
        lines = []
        for item in items:
            if isinstance(item, (tuple, list)):
                text, checked = item[0], bool(item[1]) \
                    if len(item) > 1 else False
            else:
                text, checked = item, False
            lines.append("[%s] %s" % ("x" if checked else " ", text))
        return self._add("<p>%s</p>" % "<br>".join(lines))

    def table(self, rows, headers=None):
        parts = ["<table>"]
        if headers:
            parts.append("<tr>%s</tr>" % "".join(
                "<th>%s</th>" % cell for cell in headers))
        for row in rows:
            parts.append("<tr>%s</tr>" % "".join(
                "<td>%s</td>" % cell for cell in row))
        parts.append("</table>")
        return self._add("".join(parts))

    def br(self):
        return self._add("<br>")

    def hr(self):
        return self._add("<hr>")

    def link(self, text, url):
        return '<a href="%s">%s</a>' % (
            _escape_html(url), _escape_html(text))

    def media(self, text, media_id, kind="media"):
        return self._add('<a href="tg://media?id=%s">%s</a>' % (
            _escape_html(str(media_id)), _escape_html(text)))

    @staticmethod
    def bold(text):
        return "<b>%s</b>" % text

    b = bold

    @staticmethod
    def italic(text):
        return "<i>%s</i>" % text

    i = italic

    @staticmethod
    def underline(text):
        return "<u>%s</u>" % text

    u = underline

    @staticmethod
    def strike(text):
        return "<s>%s</s>" % text

    s = strike

    @staticmethod
    def sub(text):
        return "<sub>%s</sub>" % text

    @staticmethod
    def sup(text):
        return "<sup>%s</sup>" % text

    @staticmethod
    def code(text):
        return "<code>%s</code>" % _escape_html(text)

    @staticmethod
    def spoiler(text):
        return '<span class="tg-spoiler">%s</span>' % text

    def __str__(self):
        return "".join(self._parts)

    __html__ = __str__


class _Draft:
    """telethon.custom.Draft shape (dialog draft)."""

    def __init__(self, text="", entities=None, date=None,
                 reply_to=None, **kwargs):
        self.text = text or ""
        self.raw_text = self.text
        self.entities = list(entities or [])
        self.date = _tl_datetime(date)
        self.reply_to = reply_to
        for key, value in kwargs.items():
            setattr(self, key, value)

    def __bool__(self):
        return bool(self.text)


class _MemorySession:
    def __init__(self, *args, **kwargs):
        self._args = args

    def save(self):
        return None


class _StringSession(_MemorySession):
    def __init__(self, session=""):
        self.session = session or ""

    def save(self):
        return self.session


class _SQLiteSession(_MemorySession):
    def __init__(self, session_id=""):
        self.session_id = session_id


class _TelegramClientStub:
    """telethon.TelegramClient in stub mode: construction is
    harmless (modules build one at import), using it fails
    honestly instead of inventing a working client. The module's
    own client (self.client) is the RCUB-backed one."""

    def __init__(self, *args, **kwargs):
        self._args = args
        self._kwargs = kwargs

    def _unavailable(self, *args, **kwargs):
        raise RuntimeError(
            "TelegramClient is not available in RCUB stub mode; "
            "use the module client (self.client) instead")

    start = connect = disconnect = run_until_disconnected = \
        _unavailable
    __call__ = _unavailable

    async def __aenter__(self):
        self._unavailable()

    async def __aexit__(self, *exc):
        return False


# Real Telethon is heavy (tl types/functions): importing it eagerly
# in _install_fake_packages taxed every restart even when no loaded
# module touches telethon/herokutl/... . Install lazy proxies
# instead; the first attribute access (or unknown-submodule import)
# loads the real package exactly as the eager path did, and a failed
# real import falls back to the stub packages below.
_TELETHON_PROXIES = {}
_TELETHON_LOADED = None
_TELETHON_FINDER = None
_TELETHON_TOPS = ("telethon", "herokutl", "hikkatl", "ataraxiatl")
_TELETHON_SUBS = ("events", "errors", "tl", "tl.types",
                  "tl.functions", "types", "utils", "extensions",
                  "extensions.html", "extensions.richparser")


class _LazyTelethonModule(types.ModuleType):
    def __getattr__(self, name):
        if name in ("__wrapped__", "__deepcopy__", "__getstate__",
                    "__setstate__", "__getinitargs__"):
            raise AttributeError(name)
        _load_real_telethon()
        target = sys.modules.get(self._target)
        if target is None:
            target = importlib.import_module(self._target)
        return getattr(target, name)


class _TelethonFinder:
    """Unknown telethon.* submodule import: load the real package
    first, then delegate to the real submodule (alias tops map onto
    telethon.*). Removed once the real package is loaded."""

    def find_spec(self, fullname, path=None, target=None):
        top = fullname.split(".", 1)[0]
        if top not in _TELETHON_TOPS or fullname in _TELETHON_PROXIES:
            return None
        loaded = _load_real_telethon()
        if loaded is None or getattr(loaded, "_rcub_stub", False):
            return None
        real_name = "telethon" + fullname[len(top):]
        try:
            module = importlib.import_module(real_name)
        except Exception:
            return None
        sys.modules[fullname] = module
        return module.__spec__


def _load_real_telethon():
    global _TELETHON_LOADED, _TELETHON_FINDER
    if _TELETHON_LOADED is not None:
        return _TELETHON_LOADED
    proxies = dict(_TELETHON_PROXIES)
    for name in proxies:
        sys.modules.pop(name, None)
    if _TELETHON_FINDER is not None:
        try:
            sys.meta_path.remove(_TELETHON_FINDER)
        except ValueError:
            pass
        _TELETHON_FINDER = None
    loaded = _import_real_telethon()
    if loaded is None:
        loaded = _install_telethon_stubs()
    _TELETHON_LOADED = loaded
    # Held proxy references (``import telethon`` at module top)
    # become the real module contents.
    for proxy in proxies.values():
        target = sys.modules.get(proxy._target)
        if target is None:
            try:
                target = importlib.import_module(proxy._target)
            except Exception:
                continue
        name, package = proxy.__name__, proxy.__package__
        proxy.__dict__.update(target.__dict__)
        proxy.__name__, proxy.__package__ = name, package
    return loaded


def _import_real_telethon():
    try:
        import telethon  # noqa: F401
        real = sys.modules["telethon"]
        for alias in ("herokutl", "hikkatl", "ataraxiatl"):
            sys.modules[alias] = real
            for sub in ("events", "errors", "tl", "tl.types",
                        "tl.functions", "types", "utils"):
                if "telethon." + sub in sys.modules:
                    sys.modules[alias + "." + sub] = \
                        sys.modules["telethon." + sub]
        # Upstream Telethon has no richparser (MCUB fork feature);
        # provide the shim one so modules building prebuilt rich
        # messages still serialize fully.
        try:
            import telethon.extensions.richparser  # noqa: F401
        except Exception:
            _make_module(
                "telethon.extensions.richparser",
                html_to_input_rich_message=_html_to_input_rich_message,
                parse_rich_html=_parse_rich_html)
        try:
            import telethon.extensions.html as _tl_html
            if not hasattr(_tl_html, "rich_message_to_html"):
                _tl_html.rich_message_to_html = rich_message_to_html
            if not hasattr(_tl_html, "message_to_html"):
                _tl_html.message_to_html = message_to_html
        except Exception:
            _make_module(
                "telethon.extensions.html",
                rich_message_to_html=rich_message_to_html,
                message_to_html=message_to_html)
        return real
    except Exception:
        return None


def _get_display_name(entity):
    if entity is None:
        return ""
    title = getattr(entity, "title", None)
    if title:
        return title
    name = " ".join(p for p in (getattr(entity, "first_name", None),
                                getattr(entity, "last_name", None)) if p)
    return name or getattr(entity, "username", None) or \
        _entity_from_ref(entity).name


def _get_input_user(entity):
    """ataraxiatl.utils.get_input_user: Entity/InputPeerUser ->
    InputUser(user_id, access_hash); self -> InputUserSelf."""
    if type(entity).__name__ in ("InputUser", "InputUserSelf"):
        return entity
    resolved = _entity_from_ref(entity)
    if resolved.is_self:
        return _tl_type_class("InputUserSelf")()
    return _tl_type_class("InputUser")(
        user_id=resolved.id, access_hash=resolved.access_hash or 0)


def _get_input_channel(entity):
    if type(entity).__name__ == "InputChannel":
        return entity
    resolved = _entity_from_ref(entity)
    return _tl_type_class("InputChannel")(
        channel_id=resolved.id,
        access_hash=resolved.access_hash or 0)


def _get_input_chat(entity):
    resolved = _entity_from_ref(entity)
    return _tl_type_class("InputChat")(chat_id=resolved.id)


def _install_telethon_stubs():
    """Canonical stub universe: one class per TL constructor
    (registry, layer 233) shared by every alias top and by
    types/tl.types; explicit shim classes (Message=Event,
    User/Chat/Channel, Peer*, entities, media) are the same
    objects modules receive from handlers. Unknown names in
    fixed-surface modules (utils/custom/events/...) raise
    AttributeError instead of inventing truthy stubs."""
    registry = _load_tl_registry()
    for name, cls in list(_TL_EXPLICIT.items()) \
            + list(_ENTITY_CLASSES.items()):
        entry = registry["types"].get(name)
        if entry is not None:
            cls.CONSTRUCTOR_ID = entry[0]
    tl_types = dict(_TL_EXPLICIT)
    tl_types.update(_ENTITY_CLASSES)

    def _unavailable_bot_file_id(*args, **kwargs):
        raise NotImplementedError(
            "bot file_id packing is not available in RCUB stub mode")

    utils_attrs = {
        "get_peer_id": lambda e: _chat_id_from_ref(e) or 0,
        "get_display_name": _get_display_name,
        "get_input_user": _get_input_user,
        "get_input_channel": _get_input_channel,
        "get_input_chat": _get_input_chat,
        "resolve_id": _resolve_id,
        "get_input_peer": lambda e: _entity_from_ref(e).input_entity,
        "get_input_entity": lambda e: _entity_from_ref(e).input_entity,
        "get_peer": lambda e: _entity_from_ref(e).peer_id,
        "parse_phone": _parse_phone,
        "sanitize_parse_mode": _sanitize_parse_mode,
        "is_list_like": lambda v: isinstance(v, (list, tuple, set)),
        "get_extension": _get_extension,
        "split_text": _split_text,
        "add_surrogate": _add_surrogate,
        "del_surrogate": _del_surrogate,
        "chunk_list": lambda lst, n: [
            list(lst)[i:i + n] for i in range(0, len(list(lst)), n)],
        "pack_bot_file_id": _unavailable_bot_file_id,
        "resolve_bot_file_id": _unavailable_bot_file_id,
    }
    custom_attrs = {
        "Message": Event, "Dialog": Dialog, "Draft": _Draft,
        "Button": _TelethonButton, "RichBuilder": _RichBuilder,
        "File": File,
    }
    import typing as _typing
    for top in _TELETHON_TOPS:
        _make_module(top, package=True, stub=True,
                     Button=_TelethonButton,
                     TelegramClient=_TelegramClientStub,
                     __version__=_VERSION + "+rcub-stub",
                     events=None, errors=None)
        _make_module(top + ".version", stub=True,
                     __version__=_VERSION + "+rcub-stub")
        _make_module(top + ".events", package=True, stub=True,
                     StopPropagation=StopPropagation,
                     **_EVENT_BUILDERS)
        errors_mod = _ErrorModule(top + ".errors")
        errors_mod.__path__ = []
        for _name, _cls in _RPC_ERROR_CLASSES.items():
            setattr(errors_mod, _name, _cls)
        sys.modules[top + ".errors"] = errors_mod
        setattr(sys.modules[top], "errors", errors_mod)
        _make_module(top + ".errors.common", stub=True,
                     ScamDetectionError=_ScamDetectionError,
                     RPCError=RPCError, FloodWaitError=FloodWaitError)
        _make_module(top + ".tl", package=True, stub=True,
                     TLObject=_TLObject, TLRequest=_TLRequest)
        _make_module(top + ".tl.tlobject", stub=True,
                     TLObject=_TLObject, TLRequest=_TLRequest)
        types_mod = _make_module(top + ".tl.types", package=True,
                                 stub=True, **tl_types)
        types_mod.__all__ = sorted(
            set(registry["types"]) | set(tl_types))
        _make_module(top + ".tl.functions", package=True, stub=True)
        for namespace in sorted(registry["namespaces"]):
            func_mod = _make_module(
                top + ".tl.functions." + namespace,
                package=True, stub=True)
            func_mod.__all__ = sorted(
                name for ns, name in registry["functions"]
                if ns == namespace)
        _make_module(top + ".tl.custom", package=True, stub=True,
                     **custom_attrs)
        _make_module(top + ".tl.custom.message", stub=True,
                     Message=Event)
        _make_module(top + ".tl.custom.button", stub=True,
                     Button=_TelethonButton)
        _make_module(top + ".tl.custom.draft", stub=True,
                     Draft=_Draft)
        _make_module(top + ".tl.custom.file", stub=True, File=File)
        _make_module(top + ".custom.file", stub=True, File=File)
        top_types_mod = _make_module(top + ".types", package=True,
                                     stub=True, **tl_types)
        top_types_mod.__all__ = types_mod.__all__
        _make_module(top + ".custom", package=True, stub=True,
                     **custom_attrs)
        _make_module(top + ".sessions", package=True, stub=True,
                     MemorySession=_MemorySession,
                     StringSession=_StringSession,
                     SQLiteSession=_SQLiteSession)
        _make_module(top + ".hints", stub=True,
                     Entity=_typing.Any, EntityLike=_typing.Any)
        _make_module(top + ".utils", package=True, stub=True,
                     **utils_attrs)
        _make_module(top + ".extensions", package=True, stub=True)
        _make_module(
            top + ".extensions.richparser", stub=True,
            html_to_input_rich_message=_html_to_input_rich_message,
            parse_rich_html=_parse_rich_html)
        _make_module(
            top + ".extensions.html", stub=True,
            rich_message_to_html=rich_message_to_html,
            message_to_html=message_to_html,
            parse=_html_parse, unparse=_html_unparse,
            CUSTOM_EMOJIS={})
        _make_module(
            top + ".extensions.markdown", stub=True,
            parse=_markdown_parse, unparse=_markdown_unparse)
    top = sys.modules["telethon"]
    top._rcub_stub = True
    return top

def _install_telethon():
    global _TELETHON_FINDER
    try:
        spec = importlib.util.find_spec("telethon")
    except Exception:
        spec = None
    if spec is None:
        _install_telethon_stubs()
        return
    if spec.submodule_search_locations is None:
        # Single-file telethon module: no submodules to proxy.
        _load_real_telethon()
        return
    for top in _TELETHON_TOPS:
        for sub in (None,) + _TELETHON_SUBS:
            name = top if sub is None else top + "." + sub
            proxy = _LazyTelethonModule(name)
            proxy._target = ("telethon" if sub is None
                             else "telethon." + sub)
            proxy.__path__ = []
            proxy.__package__ = (name if sub is None
                                 else name.rpartition(".")[0])
            proxy.__file__ = "<rcub lazy telethon %s>" % name
            _TELETHON_PROXIES[name] = proxy
            sys.modules[name] = proxy
            if sub is not None:
                parent = sys.modules.get(name.rpartition(".")[0])
                if parent is not None:
                    setattr(parent, name.rpartition(".")[2], proxy)
    _TELETHON_FINDER = _TelethonFinder()
    sys.meta_path.insert(0, _TELETHON_FINDER)


class LoadError(Exception):
    pass


class CoreOverwriteError(LoadError):
    pass


class CoreUnloadError(Exception):
    pass


class SelfUnload(Exception):
    pass


class SelfSuspend(Exception):
    pass


class StopLoop(Exception):
    pass



def _instances_for(mod):
    """types.get_*(mod) argument -> [module instances] (instance,
    class, name, python module, or None for everything loaded)."""
    if mod is None:
        return list(_STATE.instances)
    if isinstance(mod, _BaseModule):
        return [mod]
    if isinstance(mod, str):
        instance = _ALLMODULES.lookup(mod)
        return [instance] if instance is not None else []
    if inspect.isclass(mod):
        found = [i for i in _STATE.instances if isinstance(i, mod)]
        return found
    if isinstance(mod, types.ModuleType):
        return [i for i in _STATE.instances
                if type(i).__module__ == mod.__name__]
    return []


def _module_methods(mod):
    """(instance_or_None, attr_name, func, bound_or_func) for a
    types.get_* argument, including not-yet-registered classes."""
    instances = _instances_for(mod)
    if instances:
        for instance in instances:
            seen = set()
            for klass in type(instance).__mro__:
                if klass in (_BaseModule, ModuleBase, HikkaModule,
                             Library, object):
                    continue
                for attr_name, attr in klass.__dict__.items():
                    if attr_name in seen or not callable(attr):
                        continue
                    seen.add(attr_name)
                    yield instance, attr_name, attr, getattr(
                        instance, attr_name, attr)
        return
    if inspect.isclass(mod):
        for attr_name, attr in vars(mod).items():
            if callable(attr):
                yield None, attr_name, attr, attr
    elif isinstance(mod, types.ModuleType):
        for attr_name, attr in vars(mod).items():
            if callable(attr) and getattr(
                    attr, "__module__", None) == mod.__name__:
                yield None, attr_name, attr, attr


def _types_registry(mod, kind):
    result = {}
    names = set()
    for instance, attr_name, func, bound in _module_methods(mod):
        if instance is not None:
            names.add(instance.name)
        if kind == "commands":
            match = getattr(func, "is_command", False) or getattr(
                func, "_mcub_commands", None) or (
                attr_name.endswith("cmd") and len(attr_name) > 3
                and not attr_name.startswith("_"))
            keys = [attr_name]
            if attr_name.endswith("cmd") and len(attr_name) > 3:
                keys.append(attr_name[:-3])
            explicit = getattr(func, "__explicit_name__", None)
            if explicit:
                keys.append(str(explicit))
            for pattern, _meta in getattr(func, "_mcub_commands", []):
                keys.append(_normalize_command_name(pattern))
        elif kind == "inline":
            match = getattr(func, "is_inline_handler", False) or \
                getattr(func, "_mcub_inline", None) or \
                attr_name.endswith("_inline_handler")
            keys = [attr_name]
            if attr_name.endswith("_inline_handler"):
                keys.append(attr_name[:-len("_inline_handler")])
            for pattern in getattr(func, "_mcub_inline", []):
                keys.append(str(pattern).lower())
        elif kind == "callback":
            match = getattr(func, "is_callback_handler", False) or \
                getattr(func, "_mcub_callbacks", None) or \
                (attr_name.endswith("_callback_handler")
                 and len(attr_name) > len("_callback_handler")
                 and not attr_name.startswith("_"))
            keys = [attr_name]
            if attr_name.endswith("_callback_handler"):
                keys.append(attr_name[:-len("_callback_handler")])
        else:
            match = getattr(func, "is_watcher", False) or getattr(
                func, "_mcub_watchers", None) or attr_name == "watcher"
            keys = [attr_name]
        if match:
            for key in keys:
                if key:
                    result[key] = bound
    if mod is None:
        names = None
    # Merge the live registry (registered names/aliases may differ
    # from method names; runtime-registered handlers have no method).
    if kind == "commands":
        for name, entry in _STATE.commands.items():
            if names is None or entry.get("module") in names:
                result.setdefault(name, entry["handler"])
        for alias, name in _STATE.aliases.items():
            entry = _STATE.commands.get(name)
            if entry is not None and (
                    names is None or entry.get("module") in names):
                result.setdefault(alias, entry["handler"])
    elif kind == "inline":
        for name, entry in _STATE.inline_handlers.items():
            if names is None or entry.get("module") in names:
                result.setdefault(name, entry["handler"])
                if entry.get("name"):
                    result.setdefault(entry["name"], entry["handler"])
    elif kind == "callback":
        for entry in _STATE.callback_handlers:
            if names is None or entry.get("module") in names:
                result.setdefault(entry["name"], entry["handler"])
                if entry["name"].endswith("_callback_handler"):
                    result.setdefault(
                        entry["name"][:-len("_callback_handler")],
                        entry["handler"])
    else:
        for entry in _STATE.watchers:
            if names is None or entry.get("module") in names:
                result.setdefault(entry["name"], entry["handler"])
    return result


def _get_commands(mod=None):
    return _types_registry(mod, "commands")


def _get_inline_handlers(mod=None):
    return _types_registry(mod, "inline")


def _get_callback_handlers(mod=None):
    return _types_registry(mod, "callback")


def _get_watchers(mod=None):
    return _types_registry(mod, "watchers")


# --- loader extras (ataraxia/loader.py, hikka/heroku same) ---
def _ratelimit(func=None, *args, **kwargs):
    """@loader.ratelimit (bare, upstream) and @loader.ratelimit(5)
    both mark the command; dispatch enforces owner-only anyway,
    the flag is what modules/upstream check."""
    def mark(f):
        f.ratelimit = True
        if args:
            f.ratelimit_seconds = args[0]
        if kwargs:
            f.ratelimit_kwargs = kwargs
        return f
    return mark(func) if callable(func) else mark


def _need_update(*update_types, **kwargs):
    """@loader.need_update("message", ...): bot-update
    handler, NOT a version check. Marks the method; registration
    collects it into _STATE.bot_update_handlers and inline/callback
    dispatch fires matching types. Bare form also accepted."""
    if len(update_types) == 1 and callable(update_types[0]):
        func = update_types[0]
        func.is_bot_update_handler = True
        func.bot_update_types = []
        func.id = uuid.uuid4().hex
        return func

    def inner(func):
        func.is_bot_update_handler = True
        func.bot_update_types = list(update_types)
        func.id = uuid.uuid4().hex
        return func
    return inner


class ConfigCategory(Group):
    """types.ConfigCategory(name, *ConfigValue, doc=): a
    named config group; ModuleConfig registers its children."""

    def __init__(self, name="", *config_values, doc="No description",
                 **kwargs):
        values = [v for v in config_values
                  if isinstance(v, (ConfigValue, _UiItem))]
        super().__init__(*values, title=str(name or ""),
                         description=doc if isinstance(doc, str)
                         else "", **kwargs)
        self.name = str(name or "")
        self.items = values
        self._doc = doc

    def getdoc(self):
        return self._doc() if callable(self._doc) else self._doc

    def _config_values(self):
        return list(self.items)


class StringLoader:
    """types.StringLoader(data, origin): source loader over a
    string (importlib SourceLoader shape)."""

    def __init__(self, data="", origin="<string>"):
        self.data = data.encode("utf-8") \
            if isinstance(data, str) else (data or b"")
        self.origin = origin

    def get_source(self, fullname=None):
        return self.data.decode("utf-8", "replace")

    def get_code(self, fullname=None):
        source = self.get_source(fullname)
        return compile(source, self.origin, "exec",
                       dont_inherit=True) if source else None

    def get_filename(self, *args, **kwargs):
        return self.origin

    def get_data(self, *args, **kwargs):
        return self.data


SUPPORTED_LANGUAGES = {
    "en": "\U0001F1EC\U0001F1E7 English",
    "ru": "\U0001F1F7\U0001F1FA \u0420\u0443\u0441\u0441\u043a\u0438\u0439",
    "uk": "\U0001F1FA\U0001F1E6 \u0423\u043a\u0440\u0430\u0457\u043d\u0441\u044c\u043a\u0438\u0439",
    "de": "\U0001F1E9\U0001F1EA Deutsch",
    "ja": "\U0001F1EF\U0001F1F5 \u65e5\u672c\u8a9e",
}
LANGUAGE_ALIASES = {"ua": "uk", "jp": "ja"}
LANGUAGE_COMPAT_ALIASES = {"uk": ("ua",), "ja": ("jp",)}
MEME_LANGUAGES = {
    "leet": "\U0001F3F4\u200D\u2620\uFE0F 1337",
    "uwu": "\U0001F3F4\u200D\u2620\uFE0F UwU",
    "tiktok": "\U0001F3F4\u200D\u2620\uFE0F TikTokKid",
    "neofit": "\U0001F3F4\u200D\u2620\uFE0F Neofit",
    "lust": "\U0001FAE0 \u041F\u043E\u0445\u043E\u0442\u044C",
}
# Extra RCUB input aliases kept out of LANGUAGE_ALIASES (upstream
# dict is exactly ua/jp) but still normalized on input.
_LANGUAGE_INPUT_ALIASES = {"rus": "ru", "eng": "en"}


def _normalize_language(code):
    code = str(code or "").strip().lower().replace("_", "-") \
        .split("-")[0]
    return LANGUAGE_ALIASES.get(
        code, _LANGUAGE_INPUT_ALIASES.get(code, code))


def _normalize_language_token(code):
    text = str(code or "")
    return text if _utils_check_url(text) else _normalize_language(text)


def _iter_language_codes(language=None):
    if language is None:
        return list(SUPPORTED_LANGUAGES)
    if _utils_check_url(str(language)):
        return [str(language)]
    code = _normalize_language(language)
    return [code] + list(LANGUAGE_COMPAT_ALIASES.get(code, ()))


def _get_language_pack_path(language):
    roots = [os.path.join(os.path.dirname(
                 os.path.abspath(_MODULES_DIR)), "core", "langpacks"),
             os.path.join(os.path.dirname(os.path.abspath(_DB_PATH)),
                          "core", "langpacks"),
             os.path.join(os.getcwd(), "core", "langpacks"),
             os.path.join(os.getcwd(), "langpacks")]
    for code in _iter_language_codes(language):
        for root in roots:
            for suffix in (".json", ".yml", ".yaml"):
                candidate = pathlib.Path(root) / (code + suffix)
                if candidate.exists():
                    return candidate
    return None


def _translations_fmt(text, kwargs=None, **kw):
    """Upstream fmt(text, {key: value}): {key} replacement only
    (no str.format positional/index tricks), emoji tags stripped."""
    values = dict(kwargs or {})
    values.update(kw)
    result = str(text or "")
    for key, value in values.items():
        result = result.replace("{%s}" % key, str(value))
    return re.sub(r"</?emoji(?:\s[^>]*)?>", "", result)


class Translator:
    """translations.Translator(client, db) / external
    translator: gettext/getkey over RCUB langpacks, key fallback."""

    def __init__(self, client=None, db=None, *args, **kwargs):
        self.client = client
        self.db = db if db is not None else _DB
        self.lang = _LANG

    async def init(self, *args, **kwargs):
        return True

    def getkey(self, key, lang=None):
        strings = get_module_strings("kernel", lang or self.lang)
        value = strings.get(key)
        return value if value is not None else key

    def gettext(self, text, lang=None):
        return self.getkey(text, lang)

    def get(self, key, lang=None):
        return self.getkey(key, lang or self.lang)

    def getdict(self, key, **kwargs):
        return {lang: self.getkey(key, lang)
                for lang in SUPPORTED_LANGUAGES}

    async def load_module_translations(self, pack_url,
                                       cache_path=None):
        return False


ExternalTranslator = Translator
_translator = Translator()


def _translations_attrs():
    return {
        "Strings": Strings, "Translator": Translator,
        "ExternalTranslator": ExternalTranslator,
        "BaseTranslator": Translator, "translator": _translator,
        "SUPPORTED_LANGUAGES": SUPPORTED_LANGUAGES,
        "LANGUAGE_ALIASES": LANGUAGE_ALIASES,
        "LANGUAGE_COMPAT_ALIASES": LANGUAGE_COMPAT_ALIASES,
        "MEME_LANGUAGES": MEME_LANGUAGES,
        "normalize_language": _normalize_language,
        "normalize_language_token": _normalize_language_token,
        "iter_language_codes": _iter_language_codes,
        "get_language_pack_path": _get_language_pack_path,
        "fmt": _translations_fmt,
    }


_LATIN_MOCK_WORDS = ["Amor", "Astra", "Caelum", "Cogito", "Cresco",
                     "Fides", "Gloria", "Honor", "Lumen", "Magnus",
                     "Memoria", "Natura", "Novus", "Omnis", "Pax",
                     "Ratio", "Sapientia", "Sol", "Spes", "Stella",
                     "Terra", "Veritas", "Victoria", "Vita", "Vox"]


class _SuperList(list):
    """ataraxia.main.SuperList: attr access fans out to items."""

    def __getattr__(self, name):
        if name.startswith("_"):
            raise AttributeError(name)

        async def fanout(*args, **kwargs):
            results = []
            for item in self:
                value = getattr(item, name)(*args, **kwargs)
                results.append(await _maybe_await(value))
            return results

        return fanout


class _InteractiveAuthRequired(Exception):
    pass


_FRAMEWORK_VERSIONS = {"ataraxia": "Ethene"}


def _caller_framework():
    """Framework of the user module on the stack / being loaded."""
    current = getattr(_STATE, "current_framework", None)
    if current:
        return current
    by_stem = getattr(_STATE, "framework_by_stem", {}) or {}
    frame = inspect.currentframe()
    try:
        while frame is not None:
            name = frame.f_globals.get("__name__", "")
            if isinstance(name, str) and name.startswith(
                    "rcub_modules.loaded."):
                stem = name.rsplit(".", 1)[-1]
                if stem in by_stem:
                    return by_stem[stem]
                fw = frame.f_globals.get("_rcub_framework")
                if fw:
                    return fw
            frame = frame.f_back
    finally:
        del frame
    stem = getattr(_STATE, "current_module", None)
    return by_stem.get(stem)


class _FrameworkIdentityModule(types.ModuleType):
    """rcub_modules.version/main: relative imports must report the
    importing module's framework identity (ataraxia "Ethene"),
    not silently RCUB's version."""

    def __getattribute__(self, name):
        if name in ("__version__", "version"):
            framework = _caller_framework()
            if framework in _FRAMEWORK_VERSIONS:
                return _FRAMEWORK_VERSIONS[framework]
        if name == "branch":
            framework = _caller_framework()
            if framework == "ataraxia":
                return "main"
        if name in ("commit", "commit_full"):
            if _caller_framework() == "ataraxia":
                return "unknown"
        return super().__getattribute__(name)


def _wrap_framework_identity(name):
    module = sys.modules.get(name)
    if module is None or isinstance(module, _FrameworkIdentityModule):
        return module
    wrapped = _FrameworkIdentityModule(name)
    wrapped.__dict__.update(module.__dict__)
    sys.modules[name] = wrapped
    parent_name, _, child = name.rpartition(".")
    parent = sys.modules.get(parent_name)
    if parent is not None:
        setattr(parent, child, wrapped)
    return wrapped


def _main_attrs(top):
    """<top>.main: main.ataraxia.ready (set Event), main.__version__,
    BASE_PATH, get_config_key/save_config_key over kernel config."""
    ready = asyncio.Event()
    ready.set()
    state_ns = types.SimpleNamespace(
        ready=ready, proxy=None, conn=None,
        api_token=types.SimpleNamespace(ID=0, HASH=""),
        save_client_session=lambda *a, **k: True)
    base = os.path.dirname(os.path.abspath(_DB_PATH))
    version = {"ataraxia": "Ethene"}.get(top, _VERSION_TUPLE)
    state_ns.clients = [_CLIENT]
    state_ns.sessions = []
    state_ns.arguments = types.SimpleNamespace(
        phone=None, qr_login=False, no_git=True)

    def get_config_key(key):
        if key in _SENSITIVE_CONFIG_KEYS:
            return False
        stored = _DB.get("rcub.main", key)
        if stored is not None:
            return stored
        config = _DB._kernel_config()
        value = config.get(key)
        return value if value is not None else False

    def save_config_key(key, value):
        if key in _SENSITIVE_CONFIG_KEYS:
            return False
        _DB.set("rcub.main", key, value)
        return True

    return {
        "ataraxia": state_ns,
        "__version__": version,
        "BASE_DIR": base,
        "BASE_PATH": pathlib.Path(base),
        "CONFIG_PATH": pathlib.Path(base) / "config.json",
        "SESSIONS_DIR": os.path.join(base, "sessions"),
        "LATIN_MOCK": ["Amor", "Arbor", "Astra", "Aurum", "Bellum",
                       "Caelum", "Calor", "Candor", "Carpe", "Certo",
                       "Civis", "Clemens", "Coetus", "Cogito",
                       "Consilium", "Cresco", "Cura", "Cursus",
                       "Decus", "Deus", "Dies", "Dominus", "Donum",
                       "Fides", "Finis", "Flamma", "Fortis", "Gloria",
                       "Gratia", "Honor", "Ignis", "Imperium", "Labor",
                       "Legio", "Liberi", "Lumen", "Lux", "Magister",
                       "Magnus", "Manus", "Memoria", "Mens", "Mors",
                       "Natura", "Nobilis", "Nomen", "Novus", "Nox",
                       "Oculus", "Omnis", "Opus", "Orbis", "Ordo",
                       "Pax", "Persona", "Pietas", "Populus",
                       "Potentia", "Primus", "Ratio", "Regnum",
                       "Sanguis", "Sapientia", "Sermo", "Signum",
                       "Sol", "Spes", "Spiritus", "Stella", "Terra",
                       "Tigris", "Tristis", "Unitas", "Universus",
                       "Valor", "Veritas", "Verus", "Via", "Victoria",
                       "Vita", "Vox", "Vultus", "Zephyrus"],
        "clients": [_CLIENT], "sessions": [],
        "arguments": state_ns.arguments,
        "SuperList": _SuperList,
        "InteractiveAuthRequired": _InteractiveAuthRequired,
        "parse_arguments": lambda *a, **k: state_ns.arguments,
        "get_config_key": get_config_key,
        "save_config_key": save_config_key,
        "get_app_name": lambda: "RCUB",
        "generate_app_name": lambda: " ".join(
            random.choices(_LATIN_MOCK_WORDS, k=3)),
    }



def _compat_attrs():
    loader_attrs = {
        "Module": HikkaModule,
        "Library": Library,
        "tds": tds,
        "command": hikka_command,
        "watcher": hikka_watcher,
        "inline_handler": hikka_inline_handler,
        "callback_handler": hikka_callback_handler,
        "loop": hikka_loop,
        "tag": tag,
        "on": hikka_on,
        "raw_handler": hikka_raw_handler,
        "debug_method": hikka_debug_method,
        "placeholder": hikka_placeholder,
        "ModuleConfig": ModuleConfig,
        "LibraryConfig": ModuleConfig,
        "ConfigValue": ConfigValue,
        "validators": validators,
        "InfiniteLoop": InfiniteLoop,
        "LoadError": LoadError,
        "CoreOverwriteError": CoreOverwriteError,
        "CoreUnloadError": CoreUnloadError,
        "SelfUnload": SelfUnload,
        "SelfSuspend": SelfSuspend,
        "StopLoop": StopLoop,
        "VALID_PIP_PACKAGES": re.compile(
            r"^\s*# ?requires:(?: ?)((?:\S+ )*(?:\S+))\s*$",
            re.MULTILINE),
        "VALID_APT_PACKAGES": re.compile(
            r"^\s*# ?packages:(?: ?)((?:\S+ )*(?:\S+))\s*$",
            re.MULTILINE),
        "IMPORT_TO_PIP": {"PIL": "Pillow", "cv2": "opencv-python",
                          "sklearn": "scikit-learn",
                          "bs4": "beautifulsoup4", "yaml": "PyYAML",
                          "dotenv": "python-dotenv"},
        "USER_INSTALL": True,
        "import_lib": _import_lib,
        "Modules": _AllModules,
        "StringLoader": StringLoader,
        "Strings": Strings,
        "Translator": Translator,
        "JSONSerializable": (str, int, float, bool, list, dict,
                             type(None)),
        "ListLike": (list, set, tuple),
        "BotUpdateType": BOT_UPDATE_TYPES,
        "MODULES_NAME": "modules",
        "BASE_DIR": os.path.dirname(os.path.abspath(_DB_PATH)),
        "LOADED_MODULES_DIR": os.path.abspath(_MODULES_DIR),
        "LOADED_MODULES_PATH": pathlib.Path(
            os.path.abspath(_MODULES_DIR)),
        # Ataraxia loader extras (ataraxia/loader.py __all__)
        "need_update": _need_update,
        "ratelimit": _ratelimit,
        "owner": sec_owner, "sudo": sec_sudo, "support": sec_support,
        "group_owner": sec_group_owner, "group_admin": sec_group_admin,
        "group_admin_add_admins": lambda f: _sec(
            f, GROUP_ADMIN_ADD_ADMINS),
        "group_admin_change_info": lambda f: _sec(
            f, GROUP_ADMIN_CHANGE_INFO),
        "group_admin_ban_users": lambda f: _sec(f, GROUP_ADMIN_BAN_USERS),
        "group_admin_delete_messages": lambda f: _sec(
            f, GROUP_ADMIN_DELETE_MESSAGES),
        "group_admin_pin_messages": lambda f: _sec(
            f, GROUP_ADMIN_PIN_MESSAGES),
        "group_admin_invite_users": lambda f: _sec(
            f, GROUP_ADMIN_INVITE_USERS),
        "group_member": sec_group_member, "pm": sec_pm,
        "unrestricted": sec_unrestricted,
        "inline_everyone": sec_inline_everyone,
        "ConfigCategory": ConfigCategory,
        # Upstream Command is a typing alias for a handler callable.
        "Command": types.FunctionType,
        "InlineMessage": InlineMessage,
        "InlineCall": InlineCall,
        "get_commands": _get_commands,
        "get_inline_handlers": _get_inline_handlers,
        "get_callback_handlers": _get_callback_handlers,
        "get_watchers": _get_watchers,
        "guest_command": mcub_guest_command,
        "bot_command": mcub_bot_command,
        "get_guest_handlers": lambda mod=None: dict(_STATE.guest_commands),
        "get_bot_handlers": lambda mod=None: dict(_STATE.bot_commands),
    }
    security_attrs = {
        "owner": sec_owner,
        "sudo": sec_sudo,
        "support": sec_support,
        "group_owner": sec_group_owner,
        "group_admin": sec_group_admin,
        "group_admin_add_admins": lambda f: _sec(
            f, GROUP_ADMIN_ADD_ADMINS),
        "group_admin_change_info": lambda f: _sec(
            f, GROUP_ADMIN_CHANGE_INFO),
        "group_admin_ban_users": lambda f: _sec(f, GROUP_ADMIN_BAN_USERS),
        "group_admin_delete_messages": lambda f: _sec(
            f, GROUP_ADMIN_DELETE_MESSAGES),
        "group_admin_pin_messages": lambda f: _sec(
            f, GROUP_ADMIN_PIN_MESSAGES),
        "group_admin_invite_users": lambda f: _sec(
            f, GROUP_ADMIN_INVITE_USERS),
        "group_member": sec_group_member,
        "pm": sec_pm,
        "unrestricted": sec_unrestricted,
        "inline_everyone": sec_inline_everyone,
        "OWNER": OWNER, "SUDO": SUDO, "SUPPORT": SUPPORT,
        "GROUP_OWNER": GROUP_OWNER, "GROUP_ADMIN": GROUP_ADMIN,
        "GROUP_MEMBER": GROUP_MEMBER, "PM": PM, "EVERYONE": EVERYONE,
        "GROUP_ADMIN_ANY": GROUP_ADMIN_ANY,
        "GROUP_ADMIN_ADD_ADMINS": GROUP_ADMIN_ADD_ADMINS,
        "GROUP_ADMIN_CHANGE_INFO": GROUP_ADMIN_CHANGE_INFO,
        "GROUP_ADMIN_BAN_USERS": GROUP_ADMIN_BAN_USERS,
        "GROUP_ADMIN_DELETE_MESSAGES": GROUP_ADMIN_DELETE_MESSAGES,
        "GROUP_ADMIN_PIN_MESSAGES": GROUP_ADMIN_PIN_MESSAGES,
        "GROUP_ADMIN_INVITE_USERS": GROUP_ADMIN_INVITE_USERS,
        "DEFAULT_PERMISSIONS": DEFAULT_PERMISSIONS,
        "PUBLIC_PERMISSIONS": PUBLIC_PERMISSIONS,
        "ALL": ALL_PERMISSIONS, "BITMAP": BITMAP,
        "SecurityGroup": SecurityGroup,
        "SecurityChecker": SecurityChecker,
        "SecurityManager": SecurityChecker,
    }
    types_attrs = {
        "Module": HikkaModule,
        "Library": Library,
        "ModuleConfig": ModuleConfig,
        "LibraryConfig": ModuleConfig,
        "ConfigValue": ConfigValue,
        "ConfigCategory": ConfigCategory,
        "Command": types.FunctionType,
        "StringLoader": StringLoader,
        "JSONSerializable": (str, int, float, bool, list, dict,
                             type(None)),
        "ListLike": (list, set, tuple),
        "InlineMessage": InlineMessage,
        "InlineCall": InlineCall,
        "BotInlineCall": BotInlineCall,
        "BotInlineMessage": BotInlineMessage,
        "BotMessage": BotMessage,
        "InlineQuery": InlineQuery,
        "InlineUnit": InlineUnit,
        "LoadError": LoadError,
        "CoreOverwriteError": CoreOverwriteError,
        "CoreUnloadError": CoreUnloadError,
        "SelfUnload": SelfUnload,
        "SelfSuspend": SelfSuspend,
        "StopLoop": StopLoop,
        "PointerDict": PointerDict,
        "PointerList": PointerList,
        "get_commands": _get_commands,
        "get_inline_handlers": _get_inline_handlers,
        "get_callback_handlers": _get_callback_handlers,
        "get_watchers": _get_watchers,
    }

    return loader_attrs, security_attrs, types_attrs


def _register_top_package(top, shared):
    loader_attrs, security_attrs, types_attrs = shared["_attrs"]
    _make_module(top, package=True)
    shared[top + ".loader"] = _make_module(
        top + ".loader", **loader_attrs)
    shared[top + ".utils"] = _make_module(top + ".utils",
                                          **_UTILS_ATTRS)
    shared[top + ".security"] = _make_module(top + ".security",
                                             **security_attrs)
    shared[top + ".validators"] = _make_module(
        top + ".validators", validators=validators,
        ValidationError=ValidationError, Validator=Validator,
        Boolean=Boolean, Integer=Integer, Float=Float, String=String,
        Choice=Choice, MultiChoice=MultiChoice, Series=Series,
        RegExp=RegExp, Link=Link, Hidden=Hidden,
        TelegramID=TelegramID, EntityLike=EntityLike,
        NoneType=NoneType, Union=Union, Emoji=Emoji,
        RandomLink=RandomLink, RandomLinkList=RandomLinkList, Secret=Secret, Placeholders=Placeholders)
    shared[top + ".types"] = _make_module(top + ".types",
                                          **types_attrs)
    shared[top + ".inline"] = _make_module(
        top + ".inline", package=True,
        InlineMessage=InlineMessage,
        InlineCall=InlineCall, BotMessage=BotMessage,
        BotInlineCall=BotInlineCall,
        BotInlineMessage=BotInlineMessage,
        InlineQuery=InlineQuery, InlineUnit=InlineUnit,
        InlineResults=InlineResults)
    _make_module(top + ".inline.types",
                 InlineCall=InlineCall,
                 InlineMessage=InlineMessage,
                 BotMessage=BotMessage,
                 BotInlineCall=BotInlineCall,
                 BotInlineMessage=BotInlineMessage,
                 InlineQuery=InlineQuery,
                 InlineUnit=InlineUnit,
                 InlineResults=InlineResults)
    shared[top + ".geek"] = _make_module(
        top + ".geek", compat=lambda code: code)
    shared[top + ".translations"] = _make_module(
        top + ".translations", **_translations_attrs())
    shared[top + ".main"] = _make_module(
        top + ".main", **_main_attrs(top))
    _fw_version = _FRAMEWORK_VERSIONS.get(top, _VERSION_TUPLE)
    shared[top + ".version"] = _make_module(
        top + ".version", __version__=_fw_version,
        version=_fw_version, branch="main",
        commit="unknown", commit_full="unknown",
        NO_GIT=True, get_branch=lambda: "main")
    shared[top + ".loader"].security = shared[top + ".security"]
    shared[top + ".loader"].utils = shared[top + ".utils"]
    shared[top + ".loader"].types = shared[top + ".types"]
    package = sys.modules[top]
    package.loader = shared[top + ".loader"]
    package.utils = shared[top + ".utils"]
    package.security = shared[top + ".security"]
    package.validators = shared[top + ".validators"]
    package.types = shared[top + ".types"]
    package.inline = shared[top + ".inline"]
    package.translations = shared[top + ".translations"]
    package.main = shared[top + ".main"]
    package.version = shared[top + ".version"]
    package.geek = shared[top + ".geek"]


def _compat_dir():
    env = os.environ.get("RCUB_COMPATS_DIR")
    if env:
        return env
    here = os.path.dirname(os.path.abspath(__file__))
    candidate = os.path.join(here, "compats")
    if os.path.isdir(candidate):
        return candidate
    return os.path.join(
        os.path.dirname(os.path.abspath(_DB_PATH)), "compats")


def _exec_compat_file(path, cache_name):
    # SourceFileLoader.get_code reuses __pycache__ bytecode across
    # restarts; compile(source) re-parsed ~250 KB of compat code on
    # every boot (visible slice of Modules time on a phone).
    loader = importlib.machinery.SourceFileLoader(cache_name, path)
    try:
        code = loader.get_code(cache_name)
    except Exception:
        # Cache dir unwritable/corrupt: plain compile, same code.
        with open(path, encoding="utf-8") as f:
            code = compile(f.read(), path, "exec")
    exec(code, globals())


def _exec_compat_parts(parts):
    """Multi-file compat entry point: a compat's compat.py calls
    _exec_compat_parts(["loader.py", "utils.py", ...]) and each
    part is exec'd in the sidecar namespace, in order, from the
    current compat's folder (set by _load_compat). Parts share
    globals exactly like one big compat.py did, so splitting a
    compat into real per-area files changes no semantics.
    """
    compat_dir = globals().get("_RCUB_CURRENT_COMPAT_DIR")
    compat_name = globals().get("_RCUB_CURRENT_COMPAT_NAME", "compat")
    if not compat_dir:
        raise RuntimeError(
            "_exec_compat_parts called outside _load_compat")
    for part in parts:
        # Parts are named either bare ("loader.py", relative to
        # the compat folder) or prefixed ("mcub/loader.py",
        # relative to compats/); accept both spellings.
        candidates = [os.path.join(compat_dir, part)]
        prefix = compat_name + "/"
        if part.startswith(prefix):
            candidates.append(
                os.path.join(compat_dir, part[len(prefix):]))
            candidates.append(
                os.path.join(os.path.dirname(compat_dir), part))
        path = next((c for c in candidates if os.path.isfile(c)),
                    candidates[0])
        cache_name = "rcub_compat_%s_%s" % (
            compat_name,
            os.path.splitext(os.path.basename(part))[0])
        _exec_compat_file(path, cache_name)


def _load_compat(name, shared):
    """Each compat lives in its own folder: compats/<name>/compat.py
    next to the sidecar (sources: src/compats/<name>/). It is exec'd
    in the sidecar namespace and must define register_<name>_compat.
    Multi-file compats split into per-area parts next to compat.py
    and pull them in via _exec_compat_parts([...]).
    """
    path = os.path.join(_compat_dir(), name, "compat.py")
    globals()["_RCUB_CURRENT_COMPAT_DIR"] = os.path.dirname(path)
    globals()["_RCUB_CURRENT_COMPAT_NAME"] = name
    _exec_compat_file(path, "rcub_compat_" + name)
    globals()["register_%s_compat" % name](shared)


_COMPAT_LOAD_ERRORS = {}
_SHARED_INLINE_BOT = _InlineProxy.__dict__["bot"]
_SHARED_ANSWER_GUEST = _InlineProxy.__dict__["answer_guest"]
_SHARED_UTILS_KEYS = (
    "censor", "relocate_entities", "find_caller", "get_message_link",
    "is_up_to_date", "run_async", "get_placeholder",
    "get_placeholders", "config_placeholders", "module_placeholders",
    "help_placeholders", "debug_placeholders",
    "wait_for_content_channel", "set_avatar", "get_cpu_usage",
    "get_swap_usage", "get_disk_usage", "get_ip_address",
    "get_network_interfaces", "get_git_info", "get_git_hash",
    "get_commit_url", "get_git_status", "get_last_commit_message",
    "get_commit_count")
_SHARED_UTILS_ATTRS = {k: _UTILS_ATTRS[k] for k in _SHARED_UTILS_KEYS
                       if k in _UTILS_ATTRS}
_SHARED_ALLMODULES_METHODS = {
    _name: _AllModules.__dict__[_name]
    for _name in ("add_alias", "add_aliases", "remove_alias",
                  "find_alias", "dispatch", "get_classname",
                  "register_commands", "unregister_commands",
                  "register_watchers", "unregister_watchers",
                  "register_inline_stuff", "unregister_inline_stuff",
                  "register_raw_handlers", "unregister_raw_handlers",
                  "register_bot_update_handlers",
                  "unregister_bot_update_handlers",
                  "register_module", "unregister_module",
                  "send_config_one", "send_config", "send_ready_one",
                  "send_ready", "check_security",
                  "reload_translations", "source_path",
                  "installed_modules")
    if _name in _AllModules.__dict__}


# Lazy compats: exec'ing every compat (hikka alone is ~190 KB)
# taxed every restart even when the installed modules only use
# one framework. At sidecar start only telethon (the base every
# dialect builds on) loads; the rest load on demand:
#   * _load_all ensures the frameworks detected in modules_loaded
#     (scan cache fills _FRAMEWORK_CACHE before any exec), and
#   * _LazyCompatFinder ensures a compat on first import of its
#     top-level package (eval, .im of a new framework, a module
#     importing another dialect at runtime).
# Dependency expansion keeps the original fixed load order for
# whatever subset loads, so identity/aliasing semantics match the
# old eager boot. RCUB_LAZY_COMPATS=0 restores eager loading.
_COMPAT_ORDER = ("telethon", "hikka", "heroku",
                 "mcub", "ataraxia", "ftg")
# mcub needs shared["hikka.loader"]; heroku aliases hikka
# objects; ftg reuses hikka classes + the ftg.tl alias.
_COMPAT_DEPS = {
    "telethon": (),
    "hikka": ("telethon", "mcub"),
    "heroku": ("hikka",),
    "mcub": ("hikka",),
    "ataraxia": ("hikka", "mcub"),
    "ftg": ("telethon", "hikka", "mcub"),
}
# top-level import name -> compat that provides it
_COMPAT_TOPS = {
    "hikka": "hikka", "ftg": "ftg", "heroku": "heroku",
    "ataraxia": "ataraxia",
    "friendly_telegram": "ftg",
    "core": "mcub", "core_inline": "mcub", "mcub_utils": "mcub",
    "rcub_modules": "mcub",
}
_LAZY_COMPATS = os.environ.get("RCUB_LAZY_COMPATS", "1") not in (
    "0", "false", "off", "no")
_LOADED_COMPATS = set()
_LOADING_COMPATS = set()
_COMPAT_SHARED = None
_BOOT_COMPAT_MS = 0.0
_BOOT_SIDECAR_MS = None
_BOOT_SUMMARY_DONE = False


def _compat_shared():
    global _COMPAT_SHARED
    if _COMPAT_SHARED is None:
        _COMPAT_SHARED = {"_attrs": _compat_attrs()}
        _COMPAT_SHARED["utils_mod"] = _make_module(
            "rcub_utils", **_UTILS_ATTRS)
        _COMPAT_SHARED["compat_errors"] = {}
    return _COMPAT_SHARED


def _ensure_compats(names):
    """Load the named compats (+deps, original order) if missing.
    Unknown names load everything: correctness over speed when
    detection is unsure. Returns names loaded by this call."""
    global _BOOT_COMPAT_MS
    wanted = set()
    stack = list(names or ())
    while stack:
        name = stack.pop()
        if name not in _COMPAT_DEPS:
            wanted.update(_COMPAT_ORDER)
            break
        if name in wanted:
            continue
        wanted.add(name)
        stack.extend(_COMPAT_DEPS[name])
    todo = [n for n in _COMPAT_ORDER
            if n in wanted and n not in _LOADED_COMPATS
            and n not in _LOADING_COMPATS]
    if not todo:
        return []
    shared = _compat_shared()
    _t0 = time.perf_counter()
    for name in todo:
        _LOADING_COMPATS.add(name)
        try:
            _load_compat(name, shared)
            _LOADED_COMPATS.add(name)
            _COMPAT_LOAD_ERRORS.pop(name, None)
        except Exception as e:
            # One broken compat must not kill the whole sidecar:
            # log loudly, remember it, keep loading the rest.
            _COMPAT_LOAD_ERRORS[name] = "%s: %s" % (
                type(e).__name__, e)
            _log("compat %s failed to load (continuing without it):"
                 "\n%s" % (name, traceback.format_exc()))
        finally:
            _LOADING_COMPATS.discard(name)
    shared["compat_errors"] = dict(_COMPAT_LOAD_ERRORS)
    _compat_fixups(shared)
    _BOOT_COMPAT_MS += (time.perf_counter() - _t0) * 1000
    return todo


def _ensure_framework(framework):
    if framework in _COMPAT_DEPS:
        return _ensure_compats([framework])
    # Unknown/legacy framework tag: load all, as eager boot did.
    return _ensure_compats(list(_COMPAT_ORDER))


class _LazyCompatFinder:
    """First import of a framework top (hikka/heroku/core/...)
    loads its compat, then answers with the real fake package.
    Installed ahead of the stub finder so a not-yet-loaded dialect
    is never masked by an invented stub submodule."""

    def find_spec(self, fullname, path=None, target=None):
        top = fullname.split(".", 1)[0]
        compat = _COMPAT_TOPS.get(top)
        if compat is None or compat in _LOADED_COMPATS \
                or compat in _LOADING_COMPATS:
            return None
        if fullname.startswith("rcub_modules.loaded."):
            return None
        _ensure_compats([compat])
        module = sys.modules.get(fullname)
        if module is not None:
            return getattr(module, "__spec__", None)
        return None


def _install_fake_packages():
    global _BOOT_SIDECAR_MS
    shared = _compat_shared()
    if not any(isinstance(f, _LazyCompatFinder)
               for f in sys.meta_path):
        sys.meta_path.insert(0, _LazyCompatFinder())
    if _LAZY_COMPATS:
        _ensure_compats(["telethon"])
    else:
        _ensure_compats(list(_COMPAT_ORDER))
    # Sidecar phase: process spawn (RCUB_SPAWN_UNIX_MS from Rust)
    # + interpreter imports + telethon base, until load_all.
    _spawn_ms = os.environ.get("RCUB_SPAWN_UNIX_MS")
    try:
        _BOOT_SIDECAR_MS = max(
            0.0, time.time() * 1000 - float(_spawn_ms))
    except Exception:
        _BOOT_SIDECAR_MS = (time.perf_counter() - _BOOT_T0) * 1000
    return shared["utils_mod"]


def _rcub_origin_for(instance, stem=None):
    """Hikka instance.__origin__: download URL when known,
    else the module file path, else "<file>". Upstream sets
    ret.__origin__ = origin in register_module; modules read
    it in client_ready (FHeta persist_install) and RCUB never
    set it, so client_ready died with AttributeError and the
    hikka lifecycle wrapper unloaded the module."""
    d = getattr(instance, "__dict__", {}) or {}
    for value in (d.get("__origin__"), d.get("source_url")):
        if isinstance(value, str) and value:
            return value
    stem = stem or d.get("_rcub_stem")
    keys = [stem, type(instance).__name__, d.get("name")]
    try:
        urls = _DB.get("LoaderMod", "loaded_modules", {}) or {}
    except Exception:
        urls = {}
    if isinstance(urls, dict):
        for key in keys:
            value = urls.get(key) if key else None
            if isinstance(value, str) and value.startswith("http"):
                return value
    mod = sys.modules.get(getattr(type(instance), "__module__", ""))
    file = getattr(mod, "__file__", "") or ""
    if isinstance(file, str) and file and not file.startswith("<"):
        return file
    if stem:
        return os.path.join(_MODULES_DIR, str(stem) + ".py")
    return "<file>"


def _rcub_ensure_origin(instance, stem=None):
    try:
        current = instance.__dict__.get("__origin__")
    except Exception:
        current = None
    if not (isinstance(current, str) and current):
        try:
            object.__setattr__(
                instance, "__origin__",
                _rcub_origin_for(instance, stem))
        except Exception:
            pass
    return instance.__dict__.get("__origin__", "<file>")


def _api_getter(self):
    # Module-assigned api (self.api = FHetaAPI(self)) wins;
    # otherwise self.api.call(request): raw TL via client.api.
    # Defined in the sidecar itself, not only in
    # compats/hikka/module.py: the kernel sync heals external
    # compat files back to the embedded generation on boot
    # unless they are in the hotfix overlay state, so a
    # module.py-only fix never reaches the device.
    if "_hh_api" in self.__dict__:
        return self.__dict__["_hh_api"]
    client = (self.__dict__.get("client")
              or self.__dict__.get("_client")
              or getattr(self, "client", None))
    return getattr(client, "api", None)


def _api_setter(self, value):
    object.__setattr__(self, "_hh_api", value)


def _rcub_fix_api_property(*classes):
    """Repair a setter-less `api` property on module classes.

    The embedded hikka compat installed
    `cls.api = property(_api_getter)` with no setter, so a
    module doing `self.api = FHetaAPI(self)` in client_ready
    died with "property '_api_getter' ... has no setter".
    Replace that property (and any setter-less api property)
    with the sidecar _api_getter/_api_setter pair, on the
    given classes, their MRO and their subclasses."""
    seen = set()
    stack = [c for c in classes if isinstance(c, type)]
    if not stack:
        stack = [globals().get(n) for n in
                 ("HikkaModule", "Library", "_BaseModule")]
        stack = [c for c in stack if isinstance(c, type)]
    while stack:
        cls = stack.pop()
        if cls in seen:
            continue
        seen.add(cls)
        stack.extend(cls.__subclasses__())
        for klass in cls.__mro__:
            if klass in seen and klass is not cls:
                continue
            seen.add(klass)
            prop = klass.__dict__.get("api")
            if not isinstance(prop, property):
                continue
            if prop.fget is _api_getter and prop.fset is _api_setter:
                continue
            if prop.fset is None or getattr(
                    prop.fget, "__name__", "") == "_api_getter":
                try:
                    klass.api = property(_api_getter, _api_setter)
                except Exception:
                    pass


def _rcub_allow_origin_proxy():
    """No protection for __origin__ on module-object proxies.

    FHeta Install reads __origin__ off a looked-up module
    (allmodules/lookup -> _McubModuleObjectProxy), whose
    underscore rule raised CallInsecure('__origin__'). Patch
    the proxy class here in the sidecar too, so the fix holds
    even if compats/mcub/loader.py heals back to the embedded
    generation: __origin__ reads/writes/deletes go straight
    to the target, everything else keeps the old rules."""
    cls = globals().get("_McubModuleObjectProxy")
    if not isinstance(cls, type):
        return
    if getattr(cls, "_rcub_origin_allowed", False):
        return
    orig_get = cls.__getattribute__
    orig_set = cls.__setattr__
    orig_del = cls.__delattr__

    def __getattribute__(self, name):
        if name == "__origin__":
            target = object.__getattribute__(self, "_target")
            try:
                return _rcub_ensure_origin(target)
            except Exception:
                return getattr(target, "__origin__", "<file>")
        return orig_get(self, name)

    def __setattr__(self, name, value):
        if name == "__origin__":
            setattr(object.__getattribute__(self, "_target"),
                    name, value)
            return
        return orig_set(self, name, value)

    def __delattr__(self, name):
        if name == "__origin__":
            try:
                delattr(object.__getattribute__(self, "_target"),
                        name)
            except AttributeError:
                pass
            return
        return orig_del(self, name)

    cls.__getattribute__ = __getattribute__
    cls.__setattr__ = __setattr__
    cls.__delattr__ = __delattr__
    cls._rcub_origin_allowed = True


def _compat_fixups(shared):
    # Setter-less api property from the embedded hikka compat:
    # repair it here, in the sidecar, after every compat load.
    _rcub_fix_api_property()
    # hikka.loader.load_module(source, None, origin=..., **opts):
    # FHeta Install calls it on the loader module, where it was
    # missing (only allmodules had it). Real loader: exec source,
    # register instance, lifecycle; stem from origin URL/path.
    _hh_load = globals().get("_hh_load_module")
    if callable(_hh_load):
        for _ln in ("hikka.loader", "heroku.loader", "loader",
                    "rcub_modules.loader"):
            _lm = sys.modules.get(_ln)
            if _lm is not None:
                _lm.load_module = _hh_load
                if callable(globals().get("_hh_register_module")):
                    _lm.register_module = \
                        globals()["_hh_register_module"]
    # __origin__ is unprotected on module-object proxies
    # (FHeta Install); patch after every compat load.
    _rcub_allow_origin_proxy()
    # Compat patches (hikka) replace several _AllModules methods
    # with weaker versions (register_watchers that registers
    # nothing, dispatch without alias args, check_security on a
    # fresh checker). Restore the shared implementations on the
    # base class; per-module proxy subclasses keep their own
    # restricted overrides.
    for _name in ("add_alias", "add_aliases", "remove_alias",
                  "find_alias", "dispatch", "get_classname",
                  "register_commands", "unregister_commands",
                  "register_watchers", "unregister_watchers",
                  "register_inline_stuff", "unregister_inline_stuff",
                  "register_raw_handlers", "unregister_raw_handlers",
                  "register_bot_update_handlers",
                  "unregister_bot_update_handlers",
                  "unregister_module",
                  "send_config_one", "send_config", "send_ready_one",
                  "send_ready", "check_security",
                  "reload_translations", "source_path",
                  "installed_modules"):
        if _name in _SHARED_ALLMODULES_METHODS:
            setattr(_AllModules, _name,
                    _SHARED_ALLMODULES_METHODS[_name])
    # register_module is two APIs under one name: the shared
    # instance form (sync, registers an already-built instance)
    # and the hikka spec/source form (async, loads from a module
    # spec, source string or path). Restoring the shared one
    # clobbered the hikka form, so allmodules.register_module(
    # source) registered nothing; dispatch on the argument type
    # instead. The hikka loader resolves from globals at call
    # time (compats load lazily); without it, source/spec forms
    # return None and the instance form keeps working.
    def _register_module_dispatch(self, instance=None, *args,
                                  **kwargs):
        if not isinstance(instance, _BaseModule) and (
                instance is None
                or isinstance(instance, (str, bytes, os.PathLike,
                                         types.ModuleType))
                or kwargs.get("source") is not None
                or kwargs.get("origin") is not None
                or (hasattr(instance, "loader")
                    and hasattr(instance, "name")
                    and (hasattr(instance, "origin")
                         or hasattr(
                             instance,
                             "submodule_search_locations")))):
            hh_register = globals().get("_hh_register_module")
            if callable(hh_register):
                return hh_register(instance, *args, **kwargs)
            return None
        shared_register = _SHARED_ALLMODULES_METHODS.get(
            "register_module")
        return shared_register(_ALLMODULES, instance,
                               *args, **kwargs)

    _AllModules.register_module = _register_module_dispatch
    if callable(globals().get("_hh_register_module")):
        # The per-module proxy got the hikka staticmethod form;
        # give it the same dispatch so the instance form there
        # does not fall into the spec loader either.
        _ModuleAllModulesProxy.register_module = \
            _register_module_dispatch
    # Same for utils: compat patches overwrite shared entries
    # with sync/weak variants (sync get_message_link/is_up_to_date,
    # wait_for_content_channel that never waits). Restore the
    # shared upstream-shaped implementations everywhere utils
    # modules were already registered from the dict.
    _UTILS_ATTRS.update(_SHARED_UTILS_ATTRS)
    for _mod_name, _mod in list(sys.modules.items()):
        if _mod is None:
            continue
        if _mod_name == "rcub_utils" or _mod_name.split(".")[0] in (
                "hikka", "heroku", "ataraxia",
                "rcub_modules") and (".utils" in _mod_name):
            for _key, _value in _SHARED_UTILS_ATTRS.items():
                try:
                    if _key in vars(_mod):
                        setattr(_mod, _key, _value)
                except Exception:
                    pass
    # Main/translations identity: compat wrappers overwrite
    # LATIN_MOCK (str), BASE_PATH/CONFIG_PATH (str) and fmt
    # (str.format) for later tops incl. relative rcub_modules.*.
    for _top in ("ataraxia", "rcub_modules"):
        _main_mod = sys.modules.get(_top + ".main")
        if _main_mod is not None:
            _base = os.path.dirname(os.path.abspath(_DB_PATH))
            _main_mod.BASE_PATH = pathlib.Path(_base)
            _main_mod.BASE_DIR = _base
            _main_mod.CONFIG_PATH = pathlib.Path(_base) / "config.json"
            if not isinstance(getattr(_main_mod, "LATIN_MOCK", None),
                              list):
                _main_mod.LATIN_MOCK = list(_LATIN_MOCK_WORDS)
        _tr_mod = sys.modules.get(_top + ".translations")
        if _tr_mod is not None:
            _tr_mod.LANGUAGE_ALIASES = dict(LANGUAGE_ALIASES)
            _tr_mod.LANGUAGE_COMPAT_ALIASES = dict(
                LANGUAGE_COMPAT_ALIASES)
            _tr_mod.MEME_LANGUAGES = dict(MEME_LANGUAGES)
            _tr_mod.normalize_language = _normalize_language
            _tr_mod.normalize_language_token = \
                _normalize_language_token
            _tr_mod.iter_language_codes = _iter_language_codes
            _tr_mod.get_language_pack_path = _get_language_pack_path
            _tr_mod.fmt = _translations_fmt
    # Inline bot facade: compat patches replace it with
    # None-when-username-unknown variants; shared facade is
    # complete and always present.
    _InlineProxy.bot = _SHARED_INLINE_BOT
    _InlineProxy._bot = _SHARED_INLINE_BOT
    _InlineProxy.answer_guest = _SHARED_ANSWER_GUEST
    # Validators module-level names on every top: hikka compat
    # sets them only on hikka/heroku; ataraxia/
    # rcub_modules validators modules were missing them (late
    # compats overwrite the shared validators module). Same
    # objects everywhere, values from hikka compat.
    _allowed = None
    _hh_allowed = globals().get("_hh_allowed_emojis")
    if callable(_hh_allowed):
        try:
            _allowed = _hh_allowed()
        except Exception:
            _allowed = None
    if not _allowed:
        for _top in ("hikka", "heroku"):
            _vm = sys.modules.get(_top + ".validators")
            _cand = getattr(_vm, "ALLOWED_EMOJIS", None)
            if _cand:
                _allowed = _cand
                break
    _localized = globals().get("_LocalizedText")
    if _localized is None:
        _vm = sys.modules.get("hikka.validators")
        _localized = getattr(_vm, "LocalizedText", None)
    for _top in ("hikka", "heroku", "ataraxia",
                 "rcub_modules"):
        _vm = sys.modules.get(_top + ".validators")
        if _vm is None:
            continue
        if _allowed is not None:
            _vm.ALLOWED_EMOJIS = _allowed
        _vm.ConfigAllowedTypes = (tuple, list, str, int, bool,
                                  type(None))
        if _localized is not None:
            _vm.LocalizedText = _localized
    # Heroku clones: heroku compat shallow-clones main/log/
    # tl_cache/_internal so heroku-only names do not pollute
    # hikka.*, but later compats re-alias sys.modules["heroku.*"]
    # back to the hikka objects. Re-clone here (idempotent) so
    # heroku.main is not hikka.main while heroku.loader stays
    # hikka.loader (shared implementation identity).
    for _child in ("main", "log", "tl_cache", "_internal",
                   "translations"):
        _name = "heroku." + _child
        _mod = sys.modules.get(_name)
        if _mod is None:
            continue
        if getattr(_mod, "_rcub_heroku_clone", False):
            # Heroku compat clone inherits __name__="hikka.*" from
            # the copied dict; normalize so reprs/relative-import
            # identity read as heroku.*.
            if getattr(_mod, "__name__", None) != _name:
                _mod.__name__ = _name
            _spec = getattr(_mod, "__spec__", None)
            if _spec is not None and _spec.name != _name:
                # repr() reads __spec__.name; copy the spec so
                # hikka.* keeps its own.
                import copy as _copy_mod
                _spec = _copy_mod.copy(_spec)
                _spec.name = _name
                _mod.__spec__ = _spec
            _parent = sys.modules.get("heroku")
            if _parent is not None:
                setattr(_parent, _child, _mod)
            continue
        if _mod is not sys.modules.get("hikka." + _child):
            continue
        _clone = types.ModuleType(_name)
        _clone.__dict__.update(vars(_mod))
        _clone.__name__ = _name
        _spec = getattr(_clone, "__spec__", None)
        if _spec is not None and _spec.name != _name:
            import copy as _copy_mod
            _spec = _copy_mod.copy(_spec)
            _spec.name = _name
            _clone.__spec__ = _spec
        _clone._rcub_heroku_clone = True
        sys.modules[_name] = _clone
        _parent = sys.modules.get("heroku")
        if _parent is not None:
            setattr(_parent, _child, _clone)
    _heroku_main = sys.modules.get("heroku.main")
    if _heroku_main is not None:
        _base = os.path.dirname(os.path.abspath(_DB_PATH))
        _heroku_main.BASE_PATH = pathlib.Path(_base)
        _heroku_main.BASE_DIR = _base
        _heroku_main.CONFIG_PATH = pathlib.Path(_base) / "config.json"
        if not isinstance(getattr(_heroku_main, "LATIN_MOCK", None),
                          list):
            _heroku_main.LATIN_MOCK = list(_LATIN_MOCK_WORDS)
    _heroku_tr = sys.modules.get("heroku.translations")
    if _heroku_tr is not None and getattr(
            _heroku_tr, "_rcub_heroku_clone", False):
        _heroku_tr.LANGUAGE_ALIASES = dict(LANGUAGE_ALIASES)
        _heroku_tr.LANGUAGE_COMPAT_ALIASES = dict(
            LANGUAGE_COMPAT_ALIASES)
        _heroku_tr.MEME_LANGUAGES = dict(MEME_LANGUAGES)
        _heroku_tr.normalize_language = _normalize_language
        _heroku_tr.normalize_language_token = (
            _normalize_language_token)
        _heroku_tr.iter_language_codes = _iter_language_codes
        _heroku_tr.get_language_pack_path = _get_language_pack_path
        _heroku_tr.fmt = _translations_fmt
    # Ataraxia utils.entity placeholders for TL types that the
    # registry now provides canonically: swap field-less
    # placeholder classes for the real telethon.tl.types classes
    # so isinstance/identity hold across dialects.
    _entity_mod = sys.modules.get("ataraxia.utils.entity")
    if _entity_mod is not None:
        for _tl_name in ("InputPeerNotifySettings",
                         "MessageEntityBankCard",
                         "MessageEntityUnknown"):
            _cur = getattr(_entity_mod, _tl_name, None)
            if _cur is None or not getattr(_cur, "_fields", None):
                try:
                    setattr(_entity_mod, _tl_name,
                            _tl_type_class(_tl_name))
                except Exception:
                    pass
    _wrap_framework_identity("rcub_modules.version")
    _wrap_framework_identity("rcub_modules.main")
    # Relative-import mirrors (rcub_modules.emojis etc.) must be
    # attributes of their parent package: `from .. import emojis`
    # reads the attribute, not sys.modules. Later compats may
    # recreate the parent, so re-assert after every compat load.
    for _name, _mod in list(sys.modules.items()):
        if _name.startswith("rcub_modules.") and "." in _name:
            _parent_name, _, _child = _name.rpartition(".")
            _parent = sys.modules.get(_parent_name)
            if _parent is not None and not hasattr(_parent, _child):
                setattr(_parent, _child, _mod)
    # Relative imports (from .. import loader) land on
    # rcub_modules.loader: it must carry every framework's loader
    # attributes (ataraxia Screen, InlineManager),
    # not just the generic mcub surface.
    # utils.rich etc as attributes of rcub_modules.utils
    _rel_utils = sys.modules.get("rcub_modules.utils")
    if _rel_utils is not None:
        for _name, _mod in list(sys.modules.items()):
            if _name.startswith("rcub_modules.utils."):
                setattr(_rel_utils, _name.rpartition(".")[2], _mod)
    _rel_loader = sys.modules.get("rcub_modules.loader")
    if _rel_loader is not None:
        for _fw in ("ataraxia", "hikka", "heroku", "ftg"):
            _fw_loader = sys.modules.get(_fw + ".loader")
            if _fw_loader is None:
                continue
            for _k, _v in list(vars(_fw_loader).items()):
                if not hasattr(_rel_loader, _k):
                    setattr(_rel_loader, _k, _v)



# --------------------------------------------------------------------------
# Loader + dispatch
# --------------------------------------------------------------------------

_WATCHER_TAG_NAMES = (
    "out", "incoming", "in", "only_pm", "no_pm", "only_groups",
    "no_groups", "only_channels", "no_channels", "only_media", "no_media",
    "only_photos", "no_photos", "only_videos", "no_videos", "only_audios",
    "no_audios", "only_docs", "no_docs", "only_stickers", "no_stickers",
    "only_forwards", "no_forwards", "only_reply", "no_reply", "regex",
    "startswith", "endswith", "contains", "from_id", "chat_id",
    "no_commands", "only_commands", "only_inline", "no_inline", "mention",
    "only_admin", "only_messages", "only_message",
    "no_mention", "editable", "filter", "chataction", "edited",
)


def _normalize_command_name(pattern):
    name = str(pattern).strip()
    if name.startswith("^"):
        name = name[1:]
    if name.endswith("$"):
        name = name[:-1]
    if name.startswith(_PREFIX) and len(name) > len(_PREFIX):
        name = name[len(_PREFIX):]
    elif len(name) > 1 and name[0] in ".!?/" and (
            name[1].isalnum() or name[1] == "_"):
        name = name[1:]
    return name.lower()


def _command_name_from_attr(attr_name):
    if attr_name.endswith("_cmd") and len(attr_name) > 4:
        return attr_name[:-4]
    if attr_name.endswith("cmd") and len(attr_name) > 3:
        return attr_name[:-3].rstrip("_")
    return attr_name


def _register_command(pattern, handler, module_name, meta=None,
                      security=0, owner_only=False, permission_tags=None,
                      channel="command", compat=None,
                      replace_compat_only=False, stem=None):
    if compat is None:
        compat = bool(getattr(_STATE, "registering_compat", False))
    if not isinstance(meta, dict):
        meta = {"doc": str(meta)} if meta is not None else {}
    else:
        meta = dict(meta)
    for _key in ("doc", "doc_ru", "doc_en"):
        if _key in meta and not isinstance(meta[_key], (str, dict)):
            meta[_key] = str(meta[_key])
    aliases = meta.get("alias") or meta.get("aliases") or []
    if isinstance(aliases, (str, int, float)):
        aliases = [aliases]
    elif isinstance(aliases, (list, tuple, set)):
        aliases = list(aliases)
    else:
        aliases = [aliases]
    aliases = [_normalize_command_name(a) for a in aliases]
    aliases = [a for a in aliases if a]
    meta["alias"] = aliases
    name = _normalize_command_name(pattern)
    if not name:
        return False
    entry = {"name": name, "handler": handler, "module": module_name,
             "meta": meta, "channel": channel, "security": security or 0,
             "owner_only": owner_only, "compat": bool(compat),
             "stem": stem or _STATE.current_module or module_name,
             "permission_tags": permission_tags or {}}
    if re.search(r"[|()\[\]+*?\\]", name):
        try:
            entry["regex"] = re.compile(name)
            if compat or replace_compat_only:
                _STATE.regex_commands = [
                    e for e in _STATE.regex_commands
                    if e.get("name") != name or not e.get("compat")]
                if any(e.get("name") == name
                       for e in _STATE.regex_commands):
                    return False
            else:
                _STATE.regex_commands = [
                    e for e in _STATE.regex_commands
                    if e.get("name") != name]
            _STATE.regex_commands.append(entry)
            return True
        except re.error as e:
            _log("bad command pattern %r: %s" % (pattern, e))
            return False
    registry = (_STATE.bot_commands if channel == "bot"
                else _STATE.guest_commands if channel == "guest"
                else _STATE.commands)
    old = registry.get(name)
    if old is not None and old.get("module") != module_name:
        if compat or (replace_compat_only and not old.get("compat")):
            _log("compat command %r from %s skipped: %s owns it" % (
                name, module_name, old.get("module")))
            return False
        conflict = ("command %r from %s replaces %s" % (
            name, module_name, old.get("module")))
        _log(conflict)
        _STATE.registration_conflicts.append(conflict)
    alias_registry = (_STATE.bot_aliases if channel == "bot"
                      else _STATE.guest_aliases if channel == "guest"
                      else _STATE.aliases)
    # Drop aliases that pointed at the replaced registration and
    # were not redeclared; otherwise a stale alias silently runs
    # the new module under the old module's alias.
    for alias, target in list(alias_registry.items()):
        if target == name and alias not in aliases:
            del alias_registry[alias]
    registry[name] = entry
    for alias in aliases:
        if alias == name or alias in registry:
            continue
        if compat and alias in alias_registry:
            continue
        alias_registry[alias] = name
    return True


def _register_watcher(handler, tags, module_name, name="watcher"):
    _STATE.watchers.append({"handler": handler, "tags": dict(tags or {}),
                            "module": module_name, "name": name})


_EVENT_TYPE_ALIASES = {
    "newmessage": "newmessage", "message": "newmessage",
    "messageedited": "messageedited", "edited": "messageedited",
    "messagedeleted": "messagedeleted", "deleted": "messagedeleted",
    "messageread": "messageread", "read": "messageread",
    "userupdate": "userupdate", "user": "userupdate",
    "chataction": "chataction", "action": "chataction",
    "joinrequest": "joinrequest", "request": "joinrequest",
    "album": "album",
    "inlinequery": "inlinequery", "inline": "inlinequery",
    "callbackquery": "callbackquery", "callback": "callbackquery",
    "guestmessage": "guestmessage", "guest": "guestmessage",
    "raw": "raw", "custom": "raw",
}


def _canonical_event_type(event_type):
    if event_type is None:
        return None
    if isinstance(event_type, _EventBuilder):
        return event_type._event_type
    if isinstance(event_type, type) and issubclass(
            event_type, _EventBuilder):
        return event_type._event_type
    name = getattr(event_type, "__name__", None) \
        or type(event_type).__name__ \
        if not isinstance(event_type, str) else event_type
    key = re.sub(r"[^a-z]", "", str(name).lower())
    return _EVENT_TYPE_ALIASES.get(key)


def _event_spec(event):
    """events.X(...) instance / class / string -> (canonical, filters)."""
    if event is None:
        return None, {}
    if isinstance(event, _EventBuilder):
        return event._event_type, dict(event.filters)
    canonical = _canonical_event_type(event)
    filters = {}
    if not isinstance(event, (str, type)):
        filters = dict(getattr(event, "_kwargs", {}) or {})
        args = getattr(event, "_args", ()) or ()
        if args and canonical == "raw":
            filters.setdefault("types", args)
        elif args and "pattern" not in filters:
            filters["pattern"] = args[0]
        # Real Telethon builder: filters in attributes
        for _k in ("pattern", "chats", "blacklist_chats",
                   "from_users", "incoming", "outgoing", "forwards",
                   "func", "types", "data", "inbox"):
            if _k not in filters:
                _v = getattr(event, _k, None)
                if _v is not None:
                    filters[_k] = _v
        if "pattern" in filters and hasattr(
                filters["pattern"], "pattern"):
            filters["pattern"] = filters["pattern"].pattern
    return canonical, filters


def _register_event_handler(handler, event_type, filters, module_name,
                            name="event", bot_client=False):
    canonical = _canonical_event_type(event_type)
    if canonical is None:
        raise ValueError("Unknown event type: %r" % (event_type,))
    filters = dict(filters or {})
    if canonical in ("inlinequery", "callbackquery") \
            and "pattern" not in filters and "data" not in filters:
        raise ValueError(
            "Refusing to register %r event handler without a "
            "pattern/data filter" % (event_type,))
    if module_name != "client" and name not in ("handler", "<lambda>"):
        for existing in _STATE.event_handlers:
            if existing["module"] == module_name \
                    and existing["name"] == name \
                    and existing["event_type"] == canonical \
                    and existing.get("filters") == filters:
                return existing
    entry = {"handler": handler, "event_type": canonical,
             "filters": filters, "module": module_name, "name": name,
             "bot_client": bool(bot_client)}
    _STATE.event_handlers.append(entry)
    return entry


def _id_matches(wanted, actual, entity=None):
    """Filter ref (int / Entity / Peer* / InputPeer* / username)
    against a marked id; username matches the known entity."""
    if wanted is None or actual is None:
        return False
    if isinstance(wanted, str) and not wanted.lstrip("-").isdigit():
        username = getattr(entity, "username", None)
        return bool(username) and wanted.lstrip("@").lower() \
            == str(username).lower()
    wanted_id = _chat_id_from_ref(wanted)
    if wanted_id is None:
        username = getattr(wanted, "username", None)
        entity_username = getattr(entity, "username", None)
        return bool(username and entity_username) \
            and str(username).lower() == str(entity_username).lower()
    try:
        wanted_id = int(wanted_id)
        actual = int(actual)
    except (TypeError, ValueError):
        return str(wanted_id) == str(actual)
    if wanted_id == actual:
        return True
    return _bare_from_marked(wanted_id)[0] \
        == _bare_from_marked(actual)[0]


def _event_filter_passes(event, entry, req):
    filters = entry.get("filters") or {}
    if "bot_client" in req and bool(req.get("bot_client")) \
            != bool(entry.get("bot_client")):
        return False
    # Telethon: incoming=False means outgoing-only (and vice versa).
    if "incoming" in filters \
            and bool(filters["incoming"]) == bool(event.outgoing):
        return False
    if "outgoing" in filters \
            and bool(filters["outgoing"]) != bool(event.outgoing):
        return False
    chats = filters.get("chats")
    if chats is not None:
        if not isinstance(chats, (list, tuple, set)):
            chats = [chats]
        if not any(_id_matches(c, event.chat_id, event.chat)
                   for c in chats):
            return False
    blacklist = filters.get("blacklist_chats")
    if blacklist is not None:
        if not isinstance(blacklist, (list, tuple, set)):
            blacklist = [blacklist]
        if any(_id_matches(c, event.chat_id, event.chat)
               for c in blacklist):
            return False
    from_users = filters.get("from_users")
    if from_users is not None:
        if not isinstance(from_users, (list, tuple, set)):
            from_users = [from_users]
        if not any(_id_matches(u, event.sender_id, event.sender)
                   for u in from_users):
            return False
    if "forwards" in filters:
        if bool(filters["forwards"]) != (event.fwd_from is not None):
            return False
    if "inbox" in filters and entry["event_type"] == "messageread":
        if bool(filters["inbox"]) != bool(event.inbox):
            return False
    if entry["event_type"] == "raw":
        types = filters.get("types")
        if types:
            if not isinstance(types, (list, tuple, set)):
                types = [types]
            names = {getattr(t, "__name__", str(t)) for t in types}
            raw_type = event.raw_type or ""
            if raw_type not in names and not any(
                    raw_type.endswith(name) or name.endswith(raw_type)
                    for name in names if raw_type):
                return False
    pattern = filters.get("pattern")
    if pattern is not None:
        if entry["event_type"] == "callbackquery":
            target = event.data
            if isinstance(target, bytes):
                target = target.decode("utf-8", "replace")
            target = str(target or "")
        elif entry["event_type"] == "inlinequery":
            target = str(event.query or event.text or "")
        else:
            target = event.text or ""
        try:
            if isinstance(pattern, bytes):
                pattern = pattern.decode("utf-8", "replace")
            elif not isinstance(pattern, str) \
                    and isinstance(getattr(pattern, "pattern", None),
                                   bytes):
                pattern = re.compile(
                    pattern.pattern.decode("utf-8", "replace"),
                    pattern.flags)
            match = re.match(pattern, target) \
                if isinstance(pattern, str) \
                else pattern.match(target)
        except Exception:
            return False
        if not match:
            return False
        event.pattern_match = _PatternMatch(event.args, target, match)
    data = filters.get("data")
    if data is not None and entry["event_type"] == "callbackquery":
        actual = event.data
        if isinstance(data, bytes) and isinstance(actual, str):
            actual = actual.encode()
        if isinstance(data, str) and isinstance(actual, bytes):
            actual = actual.decode("utf-8", "replace")
        if actual != data:
            return False
    return True


def _tags_from_func(func, explicit=None):
    tags = {}
    for name in _WATCHER_TAG_NAMES:
        if hasattr(func, name):
            tags[name] = getattr(func, name)
    tags.update(getattr(func, "__watcher_kwargs__", {}) or {})
    tags.update(explicit or {})
    return tags


def _bound(instance, func):
    def handler(event, _f=func, _i=instance):
        return _f(_i, event)
    handler.__name__ = getattr(func, "__name__", "handler")
    return handler


def _bound_temp(instance, func):
    # inline_temp chosen handler: (event, args, data) like original.
    def handler(event, args=None, data=None, _f=func, _i=instance):
        return _call_with_arity(
            lambda ev, a, d: _f(_i, ev, a, d), event, args, data) \
            if len(inspect.signature(_f).parameters) > 2 else _f(_i, event)
    handler.__name__ = getattr(func, "__name__", "handler")
    return handler


def _merged_aliases(func):
    out = []
    for a in (getattr(func, "alias", None), getattr(func, "aliases", None)):
        if isinstance(a, (list, tuple, set)):
            out.extend(a)
        elif a:
            out.append(a)
    return out or None


def _register_instance(instance):
    cls = type(instance)
    owner_names = {}
    permission_map = {}
    seen = set()
    funcs = []
    for klass in cls.__mro__:
        if klass in (_BaseModule, ModuleBase, HikkaModule, Library, object):
            continue
        for attr_name, attr in klass.__dict__.items():
            if attr_name in seen:
                continue
            seen.add(attr_name)
            if isinstance(attr, (staticmethod, classmethod)):
                attr = attr.__func__
            if isinstance(attr, InfiniteLoop):
                attr.module_instance = instance
                instance._loops.append(attr)
                if attr.autostart:
                    attr.start()
                continue
            if not callable(attr):
                continue
            funcs.append((attr_name, attr))
            for info in getattr(attr, "_mcub_owner", []):
                owner_names[attr_name] = info
            for info in getattr(attr, "_mcub_permissions", []):
                permission_map.setdefault(attr_name, {}).update(info)
    for attr_name, func in funcs:
        handler = _bound(instance, func)
        _doc_fallback = {}
        _raw_doc = getattr(func, "__doc__", None)
        if isinstance(_raw_doc, dict):
            _doc_fallback = {str(k): str(v) for k, v in _raw_doc.items()}
        elif isinstance(_raw_doc, str) and _raw_doc.strip():
            _first = _raw_doc.strip().splitlines()[0].strip()
            _doc_fallback = {"doc": _first, "doc_en": _first,
                             "doc_ru": _first}
        for _k in ("doc", "doc_ru", "doc_en"):
            _v = getattr(func, _k, None)
            if isinstance(_v, str) and _v:
                _doc_fallback[_k] = _v
        _cmd_base = attr_name[:-3] if attr_name.endswith("cmd") \
            and len(attr_name) > 3 else attr_name
        for _loc, _tbl_name in (("doc", "strings"),
                                ("doc_ru", "strings_ru"),
                                ("doc_en", "strings_en")):
            _tbl = _class_attr(cls, _tbl_name)
            if isinstance(_tbl, dict):
                _v = _tbl.get("_cmd_doc_" + _cmd_base) or \
                    _tbl.get("_cmd_doc_" + attr_name)
                if isinstance(_v, str) and _v:
                    _doc_fallback.setdefault(_loc, _v)
                    if _loc == "doc":
                        _doc_fallback.setdefault("doc_ru", _v)
                        _doc_fallback.setdefault("doc_en", _v)
        security = getattr(func, "security", 0)
        owner_only = attr_name in owner_names
        permission_tags = permission_map.get(attr_name)
        registered = False
        for pattern, meta in getattr(func, "_mcub_commands", []):
            _register_command(pattern, handler, instance.name,
                              {**_doc_fallback,
                               **{k: v for k, v in (meta or {}).items() if v}},
                              security, owner_only, permission_tags)
            registered = True
        for pattern, meta in getattr(func, "_mcub_bot_commands", []):
            _register_command(pattern, handler, instance.name,
                              {**_doc_fallback,
                               **{k: v for k, v in (meta or {}).items() if v}},
                              security, owner_only, permission_tags,
                              channel="bot")
            registered = True
        for pattern, meta in getattr(func, "_mcub_guest_commands", []):
            _register_command(pattern, handler, instance.name,
                              {**_doc_fallback,
                               **{k: v for k, v in (meta or {}).items() if v}},
                              security, owner_only, permission_tags,
                              channel="guest")
            registered = True
        for pattern in getattr(func, "_mcub_inline", []):
            _STATE.inline_handlers[str(pattern).lower()] = {
                "handler": handler, "module": instance.name,
                "name": attr_name, "security": security}
        for info in getattr(func, "_mcub_inline_temp", []):
            temp_id = _register_input_temp(
                handler, ttl=info.get("ttl") or 300,
                allow_user=info.get("allow_user"),
                allow_ttl=info.get("allow_ttl") or 100,
                article=info.get("article"), data=info.get("data"),
                module_name=instance.name)
            _STATE.inline_handlers[attr_name.lower()] = {
                "handler": handler, "module": instance.name,
                "name": attr_name, "security": security,
                "temp_id": temp_id}
            if not hasattr(instance, "_inline_temp_ids"):
                instance._inline_temp_ids = {}
            instance._inline_temp_ids[
                "%s:%s" % (instance.name, attr_name)] = temp_id
        for info in getattr(func, "_mcub_watchers", []):
            _register_watcher(handler, _tags_from_func(func, info["tags"]),
                              instance.name, attr_name)
        for info in getattr(func, "_mcub_events", []):
            filters = dict(info["kwargs"] or {})
            args = info.get("args") or ()
            canonical = _canonical_event_type(info["event_type"])
            if args and canonical == "raw":
                filters.setdefault("types", args)
            elif args and "pattern" not in filters:
                filters["pattern"] = args[0]
            try:
                _register_event_handler(
                    handler, info["event_type"], filters,
                    instance.name, attr_name,
                    bot_client=bool(info.get("bot_client")))
            except ValueError as e:
                _log("[%s] @event %s: %s"
                     % (instance.name, attr_name, e))
        for info in getattr(func, "_mcub_loops", []):
            loop = InfiniteLoop(func, info["interval"], info["autostart"],
                                info["wait_before"])
            loop.module_instance = instance
            instance._loops.append(loop)
            try:
                object.__setattr__(instance, attr_name, loop)
            except Exception:
                pass
            if info["autostart"]:
                loop.start()
        if getattr(func, "_mcub_methods", None):
            instance._method_funcs.append(func)
        if getattr(func, "_mcub_on_install", None):
            instance._on_install_funcs.append(func)
        if getattr(func, "_mcub_uninstall", None):
            instance._uninstall_funcs.append(func)
        # Hikka/Heroku discovery
        if not registered and (
                getattr(func, "is_command", False)
                or (attr_name.endswith("cmd") and len(attr_name) > 3
                    and not attr_name.startswith("_"))):
            explicit = getattr(func, "__explicit_name__", None)
            cmd_name = explicit or _command_name_from_attr(attr_name)
            meta = {"alias": _merged_aliases(func), **_doc_fallback}
            _register_command(cmd_name, handler, instance.name, meta,
                              security, owner_only, permission_tags)
        if getattr(func, "is_watcher", False) or attr_name == "watcher":
            if not getattr(func, "_mcub_watchers", None):
                _register_watcher(handler, _tags_from_func(func),
                                  instance.name, attr_name)
        if getattr(func, "is_inline_handler", False) or \
                attr_name.endswith("_inline_handler"):
            # Explicit @inline_handler("foo") name wins over the
            # method-name key (audit 11 P2).
            key = getattr(func, "__explicit_name__", None) or (
                attr_name[:-len("_inline_handler")]
                if attr_name.endswith("_inline_handler")
                else attr_name)
            _STATE.inline_handlers[key.lower()] = {
                "handler": handler, "module": instance.name,
                "name": attr_name, "security": security}
        if getattr(func, "is_callback_handler", False) or \
                (attr_name.endswith("_callback_handler")
                 and len(attr_name) > len("_callback_handler")
                 and not attr_name.startswith("_")):
            pattern = getattr(func, "pattern", None) \
                or getattr(func, "callback_pattern", None) \
                or getattr(func, "__pattern__", None)
            _STATE.callback_handlers.append({
                "handler": handler, "module": instance.name,
                "pattern": str(pattern) if pattern else None,
                "name": attr_name, "security": security})
        hikka_on = getattr(func, "__hikka_on_event__", None)
        if hikka_on is not None:
            canonical, filters = _event_spec(hikka_on)
            try:
                _register_event_handler(
                    handler, canonical or hikka_on, filters,
                    instance.name, attr_name)
            except ValueError as e:
                _log("[%s] @on %s: %s" % (instance.name, attr_name, e))
        if getattr(func, "is_raw_handler", False):
            updates = getattr(func, "updates", ()) or ()
            try:
                _register_event_handler(
                    handler, "raw",
                    {"types": updates} if updates else {},
                    instance.name, attr_name)
            except ValueError as e:
                _log("[%s] @raw_handler %s: %s"
                     % (instance.name, attr_name, e))
        if getattr(func, "is_bot_update_handler", False):
            _STATE.bot_update_handlers.append({
                "handler": handler, "module": instance.name,
                "name": attr_name,
                "types": list(getattr(
                    func, "bot_update_types", []) or []),
                "id": getattr(func, "id", None)})


def _apply_pending(module_stem):
    pending = list(_STATE.pending_registrations)
    _STATE.pending_registrations = []
    lifecycle = []
    for item in pending:
        kind = item["kind"]
        func = item["func"]
        if kind == "command":
            _register_command(
                item["pattern"], func, module_stem, item.get("meta"),
                getattr(func, "security", 0),
                bool(getattr(func, "_mcub_owner", None)),
                channel=item.get("channel") or "command")
        elif kind == "watcher":
            _register_watcher(func, _tags_from_func(func, item.get("tags")),
                              module_stem,
                              getattr(func, "__name__", "watcher"))
        elif kind == "event":
            try:
                _register_event_handler(
                    func, item["event_type"], item.get("filters"),
                    module_stem, getattr(func, "__name__", "event"),
                    bot_client=bool(item.get("bot_client")))
            except ValueError as e:
                _log("[%s] register.event: %s" % (module_stem, e))
        elif kind == "loop":
            loop = item.get("loop") or InfiniteLoop(
                lambda _inst, _f=func: _call_with_arity(_f, _KERNEL),
                item["interval"], item["autostart"],
                item["wait_before"])
            loop.module_instance = True
            loop._kernel = _KERNEL
            loop.kernel = _KERNEL
            if loop not in _STATE.functional_loops:
                _STATE.functional_loops.append(loop)
            if item["autostart"]:
                loop.start()
        elif kind == "uninstall":
            _STATE.uninstall_funcs.append(
                {"func": func, "module": module_stem})
        elif kind in ("method", "on_load", "on_install"):
            if kind == "method":
                _STATE.registered_methods[
                    getattr(func, "__name__", "method")] = func
            lifecycle.append(item)
    return lifecycle


def _register_module_level_functions(module, stem):
    for attr_name, attr in list(vars(module).items()):
        if not callable(attr) or inspect.isclass(attr):
            continue
        if getattr(attr, "__module__", None) != module.__name__:
            continue
        registered = False
        for pattern, meta in getattr(attr, "_mcub_commands", []):
            _register_command(pattern, attr, stem, meta,
                              getattr(attr, "security", 0))
            registered = True
        for pattern, meta in getattr(attr, "_mcub_bot_commands", []):
            _register_command(pattern, attr, stem, meta,
                              getattr(attr, "security", 0), channel="bot")
            registered = True
        for pattern, meta in getattr(attr, "_mcub_guest_commands", []):
            _register_command(pattern, attr, stem, meta,
                              getattr(attr, "security", 0), channel="guest")
            registered = True
        if not registered and (
                getattr(attr, "is_command", False)
                or (attr_name.endswith("cmd") and len(attr_name) > 3
                    and not attr_name.startswith("_"))):
            doc = getattr(attr, "__doc__", None)
            meta = {"alias": _merged_aliases(attr)}
            if isinstance(doc, str) and doc.strip():
                first = doc.strip().splitlines()[0].strip()
                meta.update({"doc": first, "doc_ru": first,
                             "doc_en": first})
            _register_command(
                getattr(attr, "__explicit_name__", None)
                or _command_name_from_attr(attr_name),
                attr, stem, meta, getattr(attr, "security", 0))
        for info in getattr(attr, "_mcub_watchers", []):
            _register_watcher(attr, _tags_from_func(attr, info["tags"]),
                              stem, getattr(attr, "__name__", "watcher"))
        if getattr(attr, "is_watcher", False) or attr_name == "watcher":
            if not getattr(attr, "_mcub_watchers", None):
                _register_watcher(attr, _tags_from_func(attr), stem,
                                  attr_name)
        for info in getattr(attr, "_mcub_events", []):
            filters = dict(info["kwargs"] or {})
            args = info.get("args") or ()
            if args and _canonical_event_type(
                    info["event_type"]) == "raw":
                filters.setdefault("types", args)
            elif args and "pattern" not in filters:
                filters["pattern"] = args[0]
            try:
                _register_event_handler(
                    attr, info["event_type"], filters, stem,
                    getattr(attr, "__name__", "event"),
                    bot_client=bool(info.get("bot_client")))
            except ValueError as e:
                _log("[%s] @event: %s" % (stem, e))


def _subclass_method(instance, name):
    """Method only when a user class defines it (not the base stub)."""
    for klass in type(instance).__mro__:
        if klass in (_BaseModule, ModuleBase, HikkaModule, Library,
                     object):
            break
        if name in klass.__dict__:
            return getattr(instance, name)
    return None


async def _unload_instance(instance, suspend=False):
    """SelfUnload/SelfSuspend + unload_module: drop the module and
    every registry entry it owns (commands/aliases/watchers/inline/
    callback/event handlers, live callback tokens and input temps),
    stop its loops, run on_unload best-effort."""
    if instance is None or getattr(instance, "_rcub_unloading", False):
        return False
    instance._rcub_unloading = True
    name = getattr(instance, "name", "")
    names = {name, getattr(instance, "_rcub_stem", ""),
             type(instance).__name__} - {""}
    for loop in list(getattr(instance, "_loops", []) or []):
        try:
            loop.stop()
        except Exception:
            pass
    removed = {cmd for cmd, entry in _STATE.commands.items()
               if entry.get("module") in names}
    for cmd in removed:
        _STATE.commands.pop(cmd, None)
    for registry in (_STATE.bot_commands, _STATE.guest_commands):
        for cmd in [c for c, e in registry.items()
                    if e.get("module") in names]:
            registry.pop(cmd, None)
    _STATE.aliases = {a: c for a, c in _STATE.aliases.items()
                      if c not in removed}
    for _reg, _aliases in ((_STATE.bot_commands, "_STATE.bot_aliases"),
                           (_STATE.guest_commands,
                            "_STATE.guest_aliases")):
        _gone = {c for c, e in _reg.items()
                 if e.get("module") in names}
        setattr(_STATE, _aliases.split(".")[1], {
            a: c for a, c in getattr(
                _STATE, _aliases.split(".")[1]).items()
            if c not in _gone})
    _STATE.regex_commands = [
        e for e in _STATE.regex_commands if e.get("module") not in names]
    _STATE.watchers = [w for w in _STATE.watchers
                       if w.get("module") not in names]
    _STATE.event_handlers = [
        e for e in _STATE.event_handlers if e.get("module") not in names]
    _STATE.inline_handlers = {
        k: v for k, v in _STATE.inline_handlers.items()
        if v.get("module") not in names}
    _STATE.callback_handlers = [
        c for c in _STATE.callback_handlers
        if c.get("module") not in names]
    _STATE.callbacks = {
        k: v for k, v in _STATE.callbacks.items()
        if v.get("module") not in names}
    _STATE.inline_temps = {
        k: v for k, v in _STATE.inline_temps.items()
        if v.get("module") not in names}
    if instance in _STATE.instances:
        _STATE.instances.remove(instance)
    if suspend and instance not in _STATE.suspended:
        _STATE.suspended.append(instance)
    _KERNEL.command_handlers = {
        n: e["handler"] for n, e in _STATE.commands.items()}
    _KERNEL.aliases = dict(_STATE.aliases)
    _KERNEL.modules = {i.name: i for i in _STATE.instances}
    _release = getattr(instance, "_ethene_release", None)
    if callable(_release):
        try:
            _release()
        except Exception:
            pass
    try:
        await _maybe_await(instance.on_unload())
    except (SelfUnload, SelfSuspend):
        pass
    except Exception:
        _log("[%s] on_unload failed:\n%s"
             % (name, traceback.format_exc()))
    _log("[%s] %s" % (name, "suspended" if suspend else "unloaded"))
    return True


async def _run_lifecycle(instance, stem, errors=None):
    """Hikka/MCUB lifecycle order: on_install (first time) ->
    on_dlmod -> config_complete -> on_load -> client_ready.
    SelfUnload/SelfSuspend at any stage removes the module."""
    # Belt and braces: client_ready may assign self.api.
    _rcub_fix_api_property(type(instance))
    _rcub_ensure_origin(instance, stem)
    stages = []
    if not _DB.is_installed(instance.name):
        stages.append(("on_install", instance.on_install, ()))
    on_dlmod = _subclass_method(instance, "on_dlmod")
    if on_dlmod is not None and not _DB.is_installed(instance.name):
        stages.append(("on_dlmod", on_dlmod, (instance.client, instance.db)))
    config_complete = _subclass_method(instance, "config_complete")
    if config_complete is not None:
        stages.append(("config_complete", config_complete, ()))
    stages.append(("on_load", instance.on_load, ()))
    client_ready = _subclass_method(instance, "client_ready")
    if client_ready is not None:
        stages.append(("client_ready", client_ready, (instance.client, instance.db)))
    for stage, func, candidates in stages:
        try:
            await _maybe_await(_call_with_arity(func, *candidates))
        except SelfUnload:
            await _unload_instance(instance)
            return False
        except SelfSuspend:
            await _unload_instance(instance, suspend=True)
            return False
        except asyncio.CancelledError:
            # Hotfix restart / lifecycle timeout cancels a stage
            # mid-RPC (FHeta conversation send_message): that is
            # not a module failure. Keep the module registered,
            # record no client_ready error (the hikka wrapper
            # unloads on those), just stop this lifecycle run;
            # the restarted sidecar reruns it.
            _log("[%s] %s cancelled (restart/timeout), "
                 "module kept" % (instance.name, stage))
            return True
        except Exception as e:
            _log("[%s] %s failed:\n%s"
                 % (instance.name, stage, traceback.format_exc()))
            if errors is not None:
                errors.append("%s.py: %s: %s: %s" % (
                    stem, stage, type(e).__name__, e))
        if stage == "on_install":
            _DB.mark_installed(instance.name)
        if stage == "on_load":
            _start = getattr(instance, "_ethene_start_loops", None)
            if callable(_start):
                try:
                    _start()
                except Exception:
                    _log("[%s] ethene loops failed:\n%s"
                         % (instance.name, traceback.format_exc()))
    return True


# --------------------------------------------------------------------------
# pip dependencies: `# requires: pkg ...` / `# scope: pip pkg ...` headers
# and class `dependencies = [...]` (MCUB/Hikka syntax) install before the
# module execs; a ModuleNotFoundError for a third-party import installs
# and retries. RCUB_NO_PIP=1 disables installs (offline/tests).
#
# Framework names are NEVER pip packages here: hikka /
# heroku / ataraxia / ftg (+ their *tl forks, mcub, core
# shims) are provided by the RCUB compat layer, so a
# module header like `# requires: hikka speedtest-cli` installs
# only speedtest-cli. Installing the framework name from PyPI would
# fetch an unrelated package (or fail and poison the negative
# cache).
# --------------------------------------------------------------------------

_REQUIRES_RE = re.compile(
    r"^#\s*(?:requires:|scope:\s*pip)\s*(.+?)\s*$", re.I)
_PIP_SPEC_RE = re.compile(r"^[A-Za-z0-9_.\-]+(\[[A-Za-z0-9_,.\-]+\])?"
                          r"([<>=!~]=?[^,;\s]+(,[<>=!~]=?[^,;\s]+)*)?$")
_FRAMEWORK_PACKAGES = frozenset({
    "hikka", "hikkatl", "heroku",
    "herokutl", "ataraxia", "ataraxiatl",
    "ftg", "friendly-telegram", "friendly_telegram",
    "mcub", "core", "core-inline",
    "mcub-utils", "rcub-modules",
    # Dragon/TETKO/Pixelazer/Elys compats were removed, but their
    # names stay blocked: pip must not silently install the
    # real Pyrogram or a foreign tetko/pixelazer package for a
    # module RCUB cannot run; it fails honestly on import.
    "dragon", "dragon-userbot", "pyrogram", "tetko",
    "tetko-userbot", "pixelazer", "pixelazertl", "pixelazer-tl",
    "telethon", "heroku-tl", "hikka-tl",
    "ataraxia-tl", "hotaru", "hotaru-sdk",
    "elys", "elystl", "elys-tl",
})
_IMPORT_TO_PIP = {
    "PIL": "Pillow", "cv2": "opencv-python", "sklearn": "scikit-learn",
    "bs4": "beautifulsoup4", "yaml": "PyYAML", "dotenv": "python-dotenv",
    "dateutil": "python-dateutil", "Crypto": "pycryptodome",
    "speech_recognition": "SpeechRecognition", "gi": "PyGObject",
    "speedtest": "speedtest-cli", "ffmpeg": "ffmpeg-python",
    "git": "GitPython", "magic": "python-magic", "dns": "dnspython",
    "jwt": "PyJWT", "OpenSSL": "pyOpenSSL", "nacl": "PyNaCl",
    "socks": "PySocks", "yt_dlp": "yt-dlp", "usb": "pyusb",
    "wx": "wxPython", "Image": "Pillow", "pkg_resources": "setuptools",
    "google.generativeai": "google-generativeai",
    # Vplay & co: the module declares py-tgcalls and imports
    # pytgcalls and/or ntgcalls (py-tgcalls' native dependency)
    # directly. A missing ntgcalls must install py-tgcalls, which
    # pulls the matching ntgcalls, not a bare latest ntgcalls
    # that may not match the installed pytgcalls.
    "pytgcalls": "py-tgcalls", "ntgcalls": "py-tgcalls",
}
_PIP_TRIED = set()
_PIP_FAIL_TTL = 3600
_DIST_CACHE = None


def _norm_dist(name):
    # PEP 503: speedtest-cli == speedtest_cli == Speedtest-CLI.
    return re.sub(r"[-_.]+", "-", str(name)).lower()


def _spec_name(spec):
    return re.split(r"[\[<>=!~ ;]", str(spec), 1)[0]


def _is_framework_package(spec):
    return _norm_dist(_spec_name(spec)) in _FRAMEWORK_PACKAGES


# Distribution -> import names it provides (known ones only).
# py-tgcalls provides both pytgcalls and ntgcalls: a module that
# declares py-tgcalls and imports ntgcalls directly is satisfied
# by either being importable, and unsatisfied when neither is,
# whatever the dist metadata or the positive cache claims.
_PIP_TO_IMPORTS = {}
for _imp, _pip in _IMPORT_TO_PIP.items():
    _PIP_TO_IMPORTS.setdefault(_norm_dist(_pip), []).append(_imp)
_PIP_TO_IMPORTS[_norm_dist("py-tgcalls")] = ["pytgcalls", "ntgcalls"]
_PIP_TO_IMPORTS[_norm_dist("Pillow")] = ["PIL"]

# Import name written in a requires header -> providing
# distribution. ntgcalls is excluded: it is a real distribution
# and a version pin on it is not a py-tgcalls pin (the
# missing-import map above still sends a bare `import ntgcalls`
# failure to py-tgcalls).
_IMPORT_NAME_TO_PIP = {
    imp.lower(): pip for imp, pip in _IMPORT_TO_PIP.items()
    if imp != "ntgcalls"}


def _canonical_spec(spec):
    """`# requires: pytgcalls` -> py-tgcalls (a bare pytgcalls pip
    install finds nothing and poisons the negative cache)."""
    spec = str(spec).strip()
    name = _spec_name(spec)
    pip = _IMPORT_NAME_TO_PIP.get(name.lower())
    if not pip or _norm_dist(pip) == _norm_dist(name):
        return spec
    return pip + spec[len(name):]


def _find_spec_safe(name):
    try:
        return importlib.util.find_spec(name) is not None
    except Exception:
        return False


def _parse_requirement_line(line):
    """One requires payload -> pip specs.

    Handles commas, `name >= 1.0`, `name>=1.0, <2`, extras, quotes
    and a trailing `; marker` (marker dropped, package kept).
    Flags / URLs / bare versions are dropped with a log line, never
    silently and never passed to pip (one junk token used to fail
    the whole batch and poison the negative cache).
    """
    _raw = re.sub(r"(?<!\S)#.*$", "", str(line))
    line, _marker = (_raw.split(";", 1) + [""])[:2]
    if _marker.strip():
        # Evaluate the common environment markers instead of
        # dropping them and installing unconditionally.
        _m = re.search(
            r"python_version\s*(<=|>=|==|!=|<|>)\s*['\"]([0-9.]+)['\"]",
            _marker)
        if _m:
            import sys as _sys
            _cur = tuple(_sys.version_info[:2])
            _want = tuple(int(x) for x in _m.group(2).split(".")[:2])
            _ok = {"<": _cur < _want, "<=": _cur <= _want,
                   ">": _cur > _want, ">=": _cur >= _want,
                   "==": _cur == _want, "!=": _cur != _want}[_m.group(1)]
            if not _ok:
                return []
    # Commas inside extras (requests[security,socks]) are not
    # spec separators.
    line = re.sub(r"\[[^\]]*\]",
                  lambda m: m.group(0).replace(",", "\x00"), line)
    specs = []
    _toks = re.split(r"[\s,]+", line.strip())
    _skip_next = False
    for tok in _toks:
        tok = tok.replace("\x00", ",")
        tok = tok.strip("\"'")
        if not tok:
            continue
        if _skip_next:
            _skip_next = False
            continue
        if tok in ("-r", "--requirement", "-c", "--constraint",
                   "--index-url", "--extra-index-url", "-i",
                   "--find-links", "-f", "--target", "-t"):
            _log("[deps] ignored unsafe requirement %r" % tok)
            _skip_next = True
            continue
        if tok == "@":
            # Direct reference pkg @ https://... : drop the whole
            # spec, never install the bare name instead.
            if specs:
                specs.pop()
            _skip_next = True
            continue
        if tok.startswith("-") or "://" in tok or tok.startswith(
                ("git+", "hg+", "svn+", "bzr+")):
            _log("[deps] ignored unsafe requirement %r" % tok)
            continue
        if re.fullmatch(r"[<>=!~]=?[^,;\s]*", tok) or \
                re.fullmatch(r"[0-9][0-9A-Za-z.!+*]*", tok):
            # Operator / version fragment of `name >= 1.0` or
            # `name>=1.0, <2`: glue it onto the previous spec.
            if not specs:
                _log("[deps] ignored stray requirement %r" % tok)
            elif re.fullmatch(r"[<>=!~]=?[^,;\s]*", tok) and \
                    re.search(r"[<>=!~]=?[^,;\s]+$", specs[-1]):
                specs[-1] += "," + tok  # name>=1.0, <2
            elif re.fullmatch(r"[0-9][0-9A-Za-z.!+*]*", tok) and \
                    not re.search(r"[<>=!~]$", specs[-1]):
                _log("[deps] ignored stray requirement %r" % tok)
            else:
                specs[-1] += tok
            continue
        if _PIP_SPEC_RE.match(tok):
            specs.append(tok)
        else:
            _log("[deps] ignored invalid requirement %r" % tok)
    return [s for s in specs if _PIP_SPEC_RE.match(s)]


def _parse_requires_text(text):
    """All requires/scope-pip comments + class dependencies lists.

    Comments come from tokenize (whole file, any position, strings
    containing '# requires:' do not count), like the original MCUB
    parse_requires; a broken file falls back to a line regex over
    the comments tokenize managed to yield plus the raw text.
    """
    packages = []
    # Candidate gating, exact same result: a requires/scope comment
    # token must contain the marker substring, and a dependencies
    # assignment must match the assignment shape, so tokenize/AST
    # over the whole file (the dominant Modules startup cost on
    # big modules: tokenize+AST+compile was three full parses per
    # restart) only runs when its result can be non-empty. The
    # tokenize pass still keeps '# requires:' inside strings from
    # counting whenever a candidate exists anywhere.
    _req_candidate = re.search(
        r"#\s*(?:requires:|scope:\s*pip)", text, re.I)
    _dep_candidate = re.search(
        r"\bdependencies\s*(?::[^=\n]+)?=\s*[\[(]", text)
    if not _req_candidate and not _dep_candidate:
        return []
    comments = []
    _tokenize_ok = True
    if _req_candidate:
        try:
            import tokenize
            for tok in tokenize.generate_tokens(
                    io.StringIO(text).readline):
                if tok.type == tokenize.COMMENT:
                    comments.append(tok.string)
        except Exception:
            _tokenize_ok = False
    if _tokenize_ok:
        for comment in comments:
            match = _REQUIRES_RE.match(comment.strip())
            if match:
                packages.extend(_parse_requirement_line(match.group(1)))
    else:
        for line in text.splitlines():
            match = re.match(
                r"^\s*#\s*(?:requires:|scope:\s*pip)\s*(.+?)\s*$",
                line, re.I)
            if match:
                packages.extend(_parse_requirement_line(match.group(1)))
    # dependencies = [...] via AST so strings/comments mentioning
    # it do not count; regex only for unparseable files.
    _deps_found = False
    if _dep_candidate:
        try:
            import ast as _ast
            for _node in _ast.walk(_ast.parse(text)):
                _targets = []
                if isinstance(_node, _ast.Assign):
                    _targets = list(_node.targets)
                elif isinstance(_node, _ast.AnnAssign):
                    _targets = [_node.target]
                if any(isinstance(t, _ast.Name) and t.id == "dependencies"
                       or isinstance(t, _ast.Attribute)
                       and t.attr == "dependencies" for t in _targets):
                    _val = _node.value
                    if isinstance(_val, (_ast.List, _ast.Tuple)):
                        for _elt in _val.elts:
                            if isinstance(_elt, _ast.Constant) \
                                    and isinstance(_elt.value, str):
                                _deps_found = True
                                packages.extend(
                                    _parse_requirement_line(_elt.value))
        except Exception:
            pass
    if not _deps_found and not _tokenize_ok:
        for match in re.finditer(
                r"\bdependencies\s*(?::[^=\n]+)?=\s*[\[(]([^\])]*)[\])]",
                text, re.S):
            for item in re.findall(r"['\"]([^'\"]+)['\"]", match.group(1)):
                packages.extend(_parse_requirement_line(item))
    seen = []
    keys = set()
    for pkg in packages:
        pkg = _canonical_spec(pkg)
        key = _norm_dist(_spec_name(pkg)) + pkg[len(_spec_name(pkg)):]
        if key not in keys:
            keys.add(key)
            seen.append(pkg)
    return seen


def _deps_cache_path():
    return os.path.join(
        os.path.dirname(os.path.abspath(_DB_PATH)), ".rcub_deps.json")


def _dist_cache_entry(name):
    """(positive, version-or-None) for a dist-cache entry:
    legacy True, or {"version": v} from a versioned check."""
    entry = _load_dist_cache().get(_norm_dist(name))
    if entry is True:
        return True, None
    if isinstance(entry, dict) and entry.get("version"):
        return True, str(entry["version"])
    return False, None


def _load_dist_cache():
    global _DIST_CACHE
    if _DIST_CACHE is None:
        try:
            with open(_deps_cache_path(), encoding="utf-8") as f:
                _DIST_CACHE = json.load(f)
            if not isinstance(_DIST_CACHE, dict):
                _DIST_CACHE = {}
        except Exception:
            _DIST_CACHE = {}
    return _DIST_CACHE


_DIST_CACHE_DEFER = 0
_DIST_CACHE_DIRTY = False


def _save_dist_cache():
    global _DIST_CACHE_DIRTY
    if _DIST_CACHE is None:
        return
    if _DIST_CACHE_DEFER:
        _DIST_CACHE_DIRTY = True
        return
    try:
        cache_path = _deps_cache_path()
        tmp = cache_path + ".tmp.%d" % os.getpid()
        with open(tmp, "w", encoding="utf-8") as f:
            json.dump(_DIST_CACHE, f)
        os.replace(tmp, cache_path)
        os.chmod(cache_path, 0o600)
    except Exception:
        pass


def _pip_failed_recently(spec, upgrade=False):
    entry = _load_dist_cache().get(_norm_dist(_spec_name(spec)))
    if not isinstance(entry, dict):
        return False
    if upgrade and not entry.get("upgrade"):
        # A failed plain install must not block the version-skew
        # repair upgrade (Vplay/aiohttp RequestKey): it is a
        # different operation and the module is dead without it.
        # A failed upgrade itself still negative-caches, so a
        # broken package does not cost a pip run every restart.
        return False
    try:
        failed_at = float(entry.get("failed_at") or 0)
    except (TypeError, ValueError):
        return False
    return 0 <= time.time() - failed_at < _PIP_FAIL_TTL


def _pip_mark_failed(packages, error="", upgrade=False):
    cache = _load_dist_cache()
    for spec in packages:
        cache[_norm_dist(_spec_name(spec))] = {
            "failed_at": time.time(), "error": str(error)[-500:],
            "upgrade": bool(upgrade)}
    _save_dist_cache()


def _pip_mark_ok(packages):
    cache = _load_dist_cache()
    for spec in packages:
        cache[_norm_dist(_spec_name(spec))] = True
    _save_dist_cache()


def _version_tuple(text):
    parts = []
    for piece in re.split(r"[.!+]", str(text)):
        match = re.match(r"\d+", piece)
        parts.append(int(match.group(0)) if match else 0)
        if not match or piece != match.group(0):
            break
    return tuple(parts) or (0,)


def _spec_satisfied(spec, installed_version):
    """Minimal >=/<=/>/</==/!=/~= check without packaging."""
    match = re.search(r"([<>=!~]=?)([^,;\s]+(?:,[<>=!~]=?[^,;\s]+)*)$",
                      spec)
    if not match:
        return True
    have = _version_tuple(installed_version)
    for clause in re.finditer(r"([<>=!~]=?)([^,;\s]+)",
                              match.group(1) + match.group(2)):
        op, want = clause.group(1), _version_tuple(
            clause.group(2).rstrip(".*"))
        size = max(len(have), len(want))
        left = have + (0,) * (size - len(have))
        right = want + (0,) * (size - len(want))
        ok = {">=": left >= right, "<=": left <= right,
              ">": left > right, "<": left < right,
              "==": left == right, "!=": left != right,
              "~=": left >= right and left[:max(1, size - 1)]
              == right[:max(1, size - 1)]}.get(op, True)
        if not ok:
            return False
    return True


def _dist_installed(spec):
    # Positive-result cache on disk: importlib.metadata scans every
    # installed distribution; doing that per module per restart was
    # a startup tax. A versioned spec is always rechecked against
    # the installed version (a stale positive must not satisfy
    # `pkg>=99`).
    #
    # Installed-but-invisible is the Vplay failure: the cache (or
    # dist metadata in a venv/user site this interpreter did not
    # have on sys.path) said py-tgcalls was installed while
    # `import ntgcalls` raised ModuleNotFoundError, so pip never
    # ran and the module died on every restart. For distributions
    # whose import names are known, import visibility is the
    # ground truth both ways: importable without dist-info
    # (manual / --target install of ntgcalls) counts as installed,
    # metadata with nothing importable does not, and a stale
    # positive cache entry is dropped instead of trusted.
    spec = _canonical_spec(spec)
    name = _spec_name(spec)
    cache = _load_dist_cache()
    versioned = bool(re.search(r"[<>=!~]", spec))
    imports = _PIP_TO_IMPORTS.get(_norm_dist(name), [])
    if imports and not versioned:
        # ALL known imports, not any: py-tgcalls with pytgcalls
        # present but ntgcalls missing (Vplay) is not installed.
        if all(_find_spec_safe(imp) for imp in imports):
            if not _dist_cache_entry(name)[0]:
                cache[_norm_dist(name)] = True
                _save_dist_cache()
            return True
        if _dist_cache_entry(name)[0]:
            cache.pop(_norm_dist(name), None)
            _save_dist_cache()
        return False
    _positive, _cached_version = _dist_cache_entry(name)
    if _positive and not versioned:
        return True
    if _positive and _cached_version \
            and _spec_satisfied(spec, _cached_version) \
            and (not imports
                 or all(_find_spec_safe(imp) for imp in imports)):
        return True
    try:
        import importlib.metadata
        dist = importlib.metadata.distribution(name)
    except Exception:
        if _dist_cache_entry(name)[0]:
            cache.pop(_norm_dist(name), None)
            _save_dist_cache()
        return False
    if versioned and not _spec_satisfied(spec, dist.version):
        return False
    if imports and not all(_find_spec_safe(imp) for imp in imports):
        # Metadata present, import invisible: partial install or
        # installed for another interpreter. Not installed here;
        # pip (force-reinstall after a no-op success) heals it.
        if _dist_cache_entry(name)[0]:
            cache.pop(_norm_dist(name), None)
            _save_dist_cache()
        return False
    if not _dist_cache_entry(name)[0] or versioned:
        # Remember the verified version: the next restart's
        # fast path can satisfy `pkg>=x` from the cache instead
        # of scanning importlib.metadata again.
        cache[_norm_dist(name)] = {"version": str(dist.version)}
        _save_dist_cache()
    return True


def _pip_strategies():
    """argv prefixes, first success wins (original MCUB order).

    Outside a venv --break-system-packages goes first: on
    externally-managed Python (Alpine/NoWeight, Debian, PEP 668)
    it is the only variant that works, elsewhere it is harmless.
    Then plain, then --user for read-only site-packages. Inside a
    venv both flags are invalid, so plain only.
    """
    base = [sys.executable, "-m", "pip", "install", "--quiet",
            "--disable-pip-version-check", "--no-warn-script-location"]
    if sys.prefix != getattr(sys, "base_prefix", sys.prefix):
        return [base]
    return [base + ["--break-system-packages"], base,
            base + ["--user"]]


def _pip_run(packages, extra=()):
    """One batch through every strategy. Returns (ok, last_output)."""
    import shutil
    import subprocess
    output = ""
    strategies = _pip_strategies()
    for index, argv in enumerate(strategies):
        try:
            proc = subprocess.run(
                argv + list(extra) + packages,
                capture_output=True, text=True, timeout=600)
        except Exception as e:
            output = str(e)
            continue
        output = (proc.stderr or "") + (proc.stdout or "")
        if proc.returncode == 0:
            return True, output
        if "No module named pip" in output:
            # ensurepip-less Python: fall back to a pip binary,
            # but only one for this interpreter. A pip3 belonging
            # to another python (Termux vs Alpine, venv vs system)
            # installs where this sidecar cannot see it; success
            # then got cached and the import stayed missing.
            for binary in ("pip3", "pip"):
                path = shutil.which(binary)
                if not path:
                    continue
                try:
                    ver = subprocess.run(
                        [path, "--version"], capture_output=True,
                        text=True, timeout=30)
                    match = re.search(r"\(python (\d+)\.(\d+)",
                                      ver.stdout or "")
                    if not match or (int(match.group(1)),
                                     int(match.group(2))) \
                            != sys.version_info[:2]:
                        _log("[deps] ignoring %s: not pip for "
                             "python %d.%d (%s)"
                             % (path, sys.version_info[0],
                                sys.version_info[1],
                                (ver.stdout or "").strip()))
                        continue
                    proc = subprocess.run(
                        [path, "install", "--quiet",
                         "--disable-pip-version-check",
                         "--no-warn-script-location",
                         "--break-system-packages"]
                        + list(extra) + packages,
                        capture_output=True, text=True, timeout=600)
                except Exception as e:
                    output = str(e)
                    continue
                output = (proc.stderr or "") + (proc.stdout or "")
                if proc.returncode == 0:
                    return True, output
            break
        if re.search(r"No matching distribution|Could not find a "
                     r"version|Invalid requirement|ERROR: Invalid",
                     output):
            break  # another strategy cannot fix a missing package
    return False, output


def _pip_verify(packages):
    """Specs this interpreter can actually use after a pip run:
    known import names importable, or metadata present, or the
    derived import name findable (stub/manual installs)."""
    _refresh_sys_path()
    importlib.invalidate_caches()
    verified = []
    for pkg in packages:
        if _dist_installed(pkg) or _find_spec_safe(
                _spec_name(pkg).replace("-", "_")):
            verified.append(pkg)
    return verified


def _pip_install(packages, force=False, upgrade=False,
                 reinstall=False):
    """Install pip specs; framework names never reach pip.

    force (missing-import retry): exec just proved the import is
    missing, so an earlier "install" in this load that landed
    somewhere invisible must not block one more attempt.
    upgrade/reinstall (version-skew repair): the package IS
    installed but too old / partially overwritten
    (`cannot import name 'RequestKey' from 'aiohttp.helpers'`),
    so a plain install is a pip no-op; --upgrade, then
    --force-reinstall when even the latest metadata lies.
    """
    extra = (("--upgrade",) if upgrade else ()) + \
        (("--force-reinstall",) if reinstall else ())
    wanted = []
    for pkg in packages or []:
        pkg = _canonical_spec(str(pkg).strip())
        if not pkg:
            continue
        if _is_framework_package(pkg):
            _log("[deps] %s is a framework provided by RCUB compat, "
                 "not a pip package; skipped" % _spec_name(pkg))
            continue
        if not _PIP_SPEC_RE.match(pkg):
            _log("[deps] ignored invalid requirement %r" % pkg)
            continue
        if pkg not in wanted:
            wanted.append(pkg)
    if not wanted:
        return False
    if os.environ.get("RCUB_NO_PIP"):
        _log("[deps] pip disabled (RCUB_NO_PIP), not installing %s"
             % " ".join(wanted))
        return False
    todo = []
    for pkg in wanted:
        if pkg in _PIP_TRIED and not force:
            _log("[deps] pip %s already tried in this load, skipped"
                 % pkg)
        elif _pip_failed_recently(pkg, upgrade):
            # Even on force: exec proved the import missing, but a
            # pip run that failed minutes ago will fail again and
            # costs seconds on EVERY restart (Vplay/ntgcalls made
            # Modules 5.8 s). A manual install needs no pip at
            # all -- import visibility is checked before this.
            _log("[deps] pip %s skipped: install failed recently "
                 "(retry in <=%d min; reset: delete .rcub_deps.json)"
                 % (pkg, _PIP_FAIL_TTL // 60))
        else:
            todo.append(pkg)
    if not todo:
        return False
    _PIP_TRIED.update(todo)
    _log("pip install %s%s" % (" ".join(extra + ("",)) if extra
                               else "", " ".join(todo)))
    ok, output = _pip_run(todo, extra)
    if ok:
        verified = _pip_verify(todo)
        if len(verified) < len(todo):
            # pip claims success but this interpreter cannot
            # import it: metadata satisfied pip while the package
            # files are missing/partial (or landed for another
            # python). One force-reinstall through this
            # interpreter's pip, then verify again. Never cache
            # an invisible install as ok: that cache entry is
            # what kept ntgcalls "installed" and missing forever.
            _log("[deps] pip ok but %s not importable by %s; "
                 "force-reinstalling"
                 % (", ".join(p for p in todo
                              if p not in verified),
                    sys.executable))
            ok, output = _pip_run(
                todo, extra + ("--force-reinstall",))
            if ok:
                verified = _pip_verify(todo)
        if verified:
            _pip_mark_ok(verified)
        if len(verified) == len(todo):
            return True
        _log("[deps] pip installed %s but still not importable "
             "by %s (python %d.%d); not marking installed. "
             "Install into this python or its venv/user site."
             % (" ".join(todo), sys.executable,
                sys.version_info[0], sys.version_info[1]))
        return bool(verified)
    _log("pip install %s failed:\n%s"
         % (" ".join(todo), output[-2000:]))
    if len(todo) == 1:
        bare = _spec_name(todo[0])
        if bare != todo[0]:
            _log("[deps] %s failed, retrying unpinned %s"
                 % (todo[0], bare))
            ok, output = _pip_run([bare], extra)
            if ok and _pip_verify([bare]):
                _pip_mark_ok([bare])
                return True
        _pip_mark_failed(todo, output, upgrade)
        return False
    # One bad package must not poison the batch: retry singly and
    # negative-cache only the ones that really fail.
    installed_any = False
    for pkg in todo:
        ok, output = _pip_run([pkg], extra)
        if ok and _pip_verify([pkg]):
            installed_any = True
            _pip_mark_ok([pkg])
            continue
        # A version pin with no wheel for this interpreter
        # (py-tgcalls==3.0.0 on Termux python3.14/aarch64) must
        # not kill the module when an unpinned install works:
        # retry the bare distribution once before giving up.
        bare = _spec_name(pkg)
        if bare != pkg:
            _log("[deps] %s failed/unusable, retrying unpinned %s"
                 % (pkg, bare))
            ok, output = _pip_run([bare], extra)
            if ok and _pip_verify([bare]):
                installed_any = True
                _pip_mark_ok([bare])
                continue
        if ok:
            _log("[deps] pip installed %s but it is not "
                 "importable by %s; not marking installed"
                 % (pkg, sys.executable))
        else:
            _log("pip install %s failed:\n%s" % (pkg, output[-2000:]))
            _pip_mark_failed([pkg], output, upgrade)
    if installed_any:
        importlib.invalidate_caches()
    return installed_any


_FRAMEWORK_CACHE = {}
_META_CACHE = {}


def _parse_header_meta(text):
    """author/version/banner from `# meta ...:` header lines
    (first 8 KB), same rules _meta_payload used to re-read and
    re-parse for every instance on every load_all/meta request."""
    meta = {}
    for line in text[:8192].splitlines():
        m = re.match(
            r"#\s*meta\s+(developer|author|version|banner|pic)"
            r"\s*:\s*(.+)$", line.strip(), re.I)
        if not m:
            continue
        key, value = m.group(1).lower(), m.group(2).strip()
        if key in ("developer", "author"):
            meta.setdefault("author", value)
        elif key == "version":
            meta.setdefault("version", value)
        elif key in ("banner", "pic"):
            meta.setdefault("banner", value)
    return meta


def _scan_cache_path():
    return os.path.join(
        os.path.dirname(os.path.abspath(_DB_PATH)),
        ".rcub_scan_cache.json")


def _scan_module_deps(paths, prune=False):
    # Deps+framework+header-meta scan, cached on disk by
    # (mtime_ns, size):
    # tokenize+AST over every module file on every restart was
    # the single biggest slice of Modules time (a 1.3 MB module
    # alone cost over a second of scan on a phone). Unchanged
    # files are never re-read or re-parsed; a reinstall changes
    # mtime/size and rescans exactly that file. The same read
    # fills the framework cache, so _detect_framework does not
    # re-read 64 KB per instance either.
    cache = {}
    try:
        with open(_scan_cache_path(), encoding="utf-8") as f:
            raw_cache = json.load(f)
        if isinstance(raw_cache, dict) \
                and raw_cache.get("v") == 2 \
                and isinstance(raw_cache.get("files"), dict):
            cache = raw_cache["files"]
    except Exception:
        cache = {}
    result = {}
    dirty = False
    seen = set()
    for path in paths:
        key = os.path.abspath(path)
        seen.add(key)
        try:
            stat = os.stat(path)
            stamp = [stat.st_mtime_ns, stat.st_size]
        except Exception:
            result[path] = []
            continue
        entry = cache.get(key)
        if isinstance(entry, list) and len(entry) == 5 \
                and entry[0] == stamp[0] and entry[1] == stamp[1] \
                and isinstance(entry[2], list) \
                and isinstance(entry[3], str) \
                and isinstance(entry[4], dict):
            _FRAMEWORK_CACHE[path] = entry[3]
            _META_CACHE[path] = entry[4]
            result[path] = list(entry[2])
            continue
        try:
            with open(path, "rb") as f:
                raw = f.read(2 * 1024 * 1024)
        except Exception:
            result[path] = []
            continue
        text = raw.decode("utf-8", "replace")
        framework = _detect_framework_src(text[:65536])
        packages = _parse_requires_text(text)
        meta = _parse_header_meta(text)
        _FRAMEWORK_CACHE[path] = framework
        _META_CACHE[path] = meta
        result[path] = packages
        cache[key] = [stamp[0], stamp[1], packages, framework, meta]
        dirty = True
    if prune:
        stale = [k for k in cache if k not in seen]
        for k in stale:
            del cache[k]
        dirty = dirty or bool(stale)
    if dirty:
        try:
            cache_path = _scan_cache_path()
            tmp = cache_path + ".tmp.%d" % os.getpid()
            with open(tmp, "w", encoding="utf-8") as f:
                json.dump({"v": 2, "files": cache}, f)
            os.replace(tmp, cache_path)
            os.chmod(cache_path, 0o600)
        except Exception:
            pass
    return result


def _module_dep_packages(path):
    return _scan_module_deps([path]).get(path, [])


_CODE_CACHE_USED = set()


def _code_cache_dir():
    return os.path.join(
        os.path.dirname(os.path.abspath(_DB_PATH)), ".rcub_pycache")


def _compile_module_cached(src, path):
    # Marshal cache keyed by sha256(path + source): compiling
    # every module from bytes on every restart was the second
    # big slice of Modules time. The hash makes a stale entry
    # impossible (any edit is a different key), unlike mtime+size
    # pyc validation, which executed the previous generation of
    # a same-size reinstall. Small files compile faster than
    # the cache IO, so they skip it.
    if len(src) < 16384:
        return compile(src, path, "exec", dont_inherit=True)
    import hashlib
    import marshal
    key = hashlib.sha256(
        path.encode("utf-8", "replace") + b"\0" + src).hexdigest()
    cache_path = os.path.join(
        _code_cache_dir(),
        "%d%d-%s.marshal" % (sys.version_info[0],
                             sys.version_info[1], key))
    _CODE_CACHE_USED.add(cache_path)
    try:
        with open(cache_path, "rb") as f:
            code = marshal.loads(f.read())
        if isinstance(code, types.CodeType):
            return code
    except Exception:
        pass
    code = compile(src, path, "exec", dont_inherit=True)
    try:
        os.makedirs(_code_cache_dir(), exist_ok=True)
        tmp = cache_path + ".tmp.%d" % os.getpid()
        with open(tmp, "wb") as f:
            f.write(marshal.dumps(code))
        os.replace(tmp, cache_path)
        os.chmod(cache_path, 0o600)
    except Exception:
        pass
    return code


def _prune_code_cache(used=None):
    # Entries this load did not use belong to removed/updated
    # modules; drop them so the cache stays one generation deep.
    # Runs in a thread after ready (listdir+unlinks are not boot
    # critical); an entry a newer load already reused is kept.
    keep = set(_CODE_CACHE_USED if used is None else used)
    try:
        for name in os.listdir(_code_cache_dir()):
            full = os.path.join(_code_cache_dir(), name)
            if name.endswith(".marshal") \
                    and full not in keep \
                    and full not in _CODE_CACHE_USED:
                try:
                    os.remove(full)
                except Exception:
                    pass
    except Exception:
        pass


def _install_packages(packages):
    """Install declared deps; returns specs still not installed."""
    global _DIST_CACHE_DEFER, _DIST_CACHE_DIRTY
    # Fast path: every spec already verified installed on a
    # previous boot (positive dist cache, unversioned, no known
    # import-visibility check needed) -> no sys.path refresh, no
    # metadata scans. Anything else takes the full path below,
    # which re-verifies visibility (Vplay) and installs missing.
    _specs = [_canonical_spec(pkg) for pkg in packages or ()]
    def _verified_before(pkg):
        if _is_framework_package(pkg):
            return True
        _positive, _cached_version = _dist_cache_entry(
            _spec_name(pkg))
        if not _positive:
            return False
        if re.search(r"[<>=!~]", pkg) and not (
                _cached_version
                and _spec_satisfied(pkg, _cached_version)):
            return False
        _imports = _PIP_TO_IMPORTS.get(
            _norm_dist(_spec_name(pkg))) or ()
        return all(_find_spec_safe(imp) for imp in _imports)
    if _specs and all(_verified_before(pkg) for pkg in _specs):
        return []
    _refresh_sys_path()
    # One dist-cache write for the whole batch: _dist_installed
    # used to rewrite .rcub_deps.json per package per module.
    _DIST_CACHE_DEFER += 1
    try:
        missing = []
        seen = set()
        _check = []
        for pkg in packages or []:
            pkg = _canonical_spec(pkg)
            if pkg in seen:
                continue
            seen.add(pkg)
            if _is_framework_package(pkg):
                _log("[deps] %s is a framework provided by RCUB compat, "
                     "not a pip package; skipped" % _spec_name(pkg))
            else:
                _check.append(pkg)
        if len(_check) > 1:
            # importlib.metadata scans are filesystem IO; checking
            # serially on Termux storage taxed every restart.
            from concurrent.futures import ThreadPoolExecutor
            with ThreadPoolExecutor(
                    max_workers=min(4, len(_check))) as _pool:
                _installed = list(_pool.map(_dist_installed, _check))
            missing = [pkg for pkg, ok in zip(_check, _installed)
                       if not ok]
        elif _check and not _dist_installed(_check[0]):
            missing = list(_check)
        if missing:
            _pip_install(missing)
        return [pkg for pkg in missing if not _dist_installed(pkg)]
    finally:
        _DIST_CACHE_DEFER -= 1
        if not _DIST_CACHE_DEFER and _DIST_CACHE_DIRTY:
            _DIST_CACHE_DIRTY = False
            _save_dist_cache()


def _install_module_deps(path):
    return _install_packages(_module_dep_packages(path))


def _evict_package(top):
    """Drop a top-level package from sys.modules after a repair
    upgrade: the failed import left the OLD (partially
    initialized) modules cached, so a retry without eviction
    re-raises the same ImportError against the new files."""
    for name in [n for n in list(sys.modules)
                 if n == top or n.startswith(top + ".")]:
        sys.modules.pop(name, None)
    importlib.invalidate_caches()


def _skew_target(error, full):
    """(module, attr) for a version-skew ImportError, else None.

    `cannot import name 'RequestKey' from 'aiohttp.helpers'`
    (Vplay): aiohttp.helpers EXISTS, it is just older than the
    code importing from it (RequestKey landed in aiohttp
    3.14.4) or a partial upgrade overwrote half the package.
    e.name is the source module, find_spec finds it, and the old
    code returned "found, no pip needed" and retried into the
    identical failure forever. A missing submodule of an
    installed package (`import aiohttp.newthing`) is the same
    skew. Circular/partially-initialized imports are not skew
    and pip cannot fix them.
    """
    msg = str(error)
    if "partially initialized" in msg or "circular" in msg:
        return None
    # Local code is never a pip distribution: a typo'd name in a
    # sibling module / rcub internals must stay an honest
    # ImportError, not `pip install rcub_modules`.
    _top = (full or "").split(".")[0]
    _m = re.search(r"from '([^']+)'", msg)
    if _m:
        _top = _m.group(1).split(".")[0]
    if _top == "rcub_modules" or _top.startswith("rcub_"):
        return None
    try:
        _spec = importlib.util.find_spec(_top) if _top else None
        _origin = getattr(_spec, "origin", "") or ""
        if _origin and os.path.abspath(_origin).startswith(
                os.path.abspath(_MODULES_DIR) + os.sep):
            return None
    except Exception:
        pass
    match = re.search(
        r"cannot import name '([^']+)' from '([^']+)'", msg)
    if match:
        return match.group(2), match.group(1)
    if full and "." in full and _find_spec_safe(full.split(".")[0]) \
            and not _find_spec_safe(full):
        return full, None
    return None


def _repair_version_skew(error, full):
    """Upgrade (then force-reinstall) the skewed distribution
    and verify the exact name/submodule imports afterwards."""
    target = _skew_target(error, full)
    if not target:
        return False
    module_name, attr = target
    top = module_name.split(".")[0]
    pip_name = _IMPORT_TO_PIP.get(top, top)
    _log("[deps] version skew: %s -- upgrading %s"
         % (str(error)[:200], pip_name))

    def _verify():
        _refresh_sys_path()
        _evict_package(top)
        try:
            module = importlib.import_module(module_name)
        except Exception as e:
            _log("[deps] skew verify: import %s still fails: %s"
                 % (module_name, e))
            return False
        if attr and not hasattr(module, attr):
            try:
                importlib.import_module(
                    module_name + "." + attr)
                return True
            except Exception:
                _log("[deps] skew verify: %s has no %s (loaded "
                     "from %s); an older copy may shadow the "
                     "upgraded one on sys.path"
                     % (module_name, attr,
                        getattr(module, "__file__", "?")))
                return False
        return True

    if _pip_install([pip_name], force=True, upgrade=True) \
            and _verify():
        _log("[deps] version skew repaired: %s upgraded"
             % pip_name)
        return True
    # pip said ok (already latest) but the name is still
    # missing: partial/corrupt install, metadata lying about
    # the files. One force-reinstall through this interpreter.
    if _pip_install([pip_name], force=True, upgrade=True,
                    reinstall=True) and _verify():
        _log("[deps] version skew repaired: %s force-reinstalled"
             % pip_name)
        return True
    _log("[deps] version skew NOT repaired for %s; manual fix: "
         "%s -m pip install -U --force-reinstall %s"
         % (pip_name, sys.executable, pip_name))
    return False


def _install_for_missing_import(error):
    full = str(getattr(error, "name", "") or "")
    if not full:
        target = _skew_target(error, "")
        if not target:
            return False
        full = target[0]
    parts = full.split(".")
    if parts[0] in sys.stdlib_module_names:
        return False
    if _is_framework_package(parts[0]) or parts[0] in (
            "telethon", "herokutl", "hikkatl",
            "ataraxiatl",
            # pyrogram/utils.* (Dragon-Userbot surface, compat
            # removed): an honest ImportError, never a pip install
            # of the real pyrogram/utils packages.
            "pyrogram", "utils"):
        return False
    # Installed but invisible beats pip: ntgcalls sitting in a
    # venv/user site this interpreter did not have on sys.path
    # (filled after startup, PYTHONNOUSERSITE, ...) only needs
    # the path refresh, not a reinstall. But a version skew
    # (cannot import name X from an existing module) must NOT
    # take this exit: the module is findable and still broken.
    _refresh_sys_path()
    importlib.invalidate_caches()
    if _skew_target(error, full):
        return _repair_version_skew(error, full)
    if _find_spec_safe(full):
        _log("[deps] %s found after sys.path refresh, no pip "
             "needed" % full)
        return True
    # Dotted map first (google.generativeai), then shorter
    # prefixes. ntgcalls/pytgcalls -> py-tgcalls (see map).
    # force: the deps phase may already have "installed" it into
    # an invisible place in this same load.
    if parts[0] == "ntgcalls":
        # Direct ntgcalls first: it is a real distribution and
        # `pip install ntgcalls` is what works on Termux, while
        # py-tgcalls may pin an ntgcalls with no wheel here.
        return _pip_install(["ntgcalls"], force=True) or \
            _pip_install(["py-tgcalls"], force=True)
    for size in range(len(parts), 0, -1):
        candidate = ".".join(parts[:size])
        if candidate in _IMPORT_TO_PIP:
            return _pip_install([_IMPORT_TO_PIP[candidate]],
                                force=True)
    return _pip_install([parts[0]], force=True)


async def _handle_atx_install(req):
    """Rust .im/.dlm on a .atx file: install via the ataraxia
    compat pack.install, honest error instead of a crash."""
    path = req.get("path") or ""
    try:
        with open(path, "rb") as _f:
            data = _f.read(21 * 1024 * 1024 + 1)
    except Exception as e:
        return {"type": "result", "ok": False,
                "error": "cannot read package: %s" % e}
    if len(data) > 21 * 1024 * 1024:
        return {"type": "result", "ok": False,
                "error": "package too large"}
    _ensure_compats(["ataraxia"])
    install = globals().get("_ataraxia_install_atx")
    if install is None:
        return {"type": "result", "ok": False,
                "error": "ataraxia compat is not loaded"}
    def _fail(e):
        reason = getattr(e, "reason", None)
        detail = getattr(e, "detail", None) or str(e)
        error = ("%s: %s" % (reason, detail)) if reason else \
            ("%s: %s" % (type(e).__name__, e))
        return {"type": "result", "ok": False, "error": error}
    # Dependencies from module.toml install through the same pip
    # mechanism as ordinary modules (framework blocklist, dist
    # cache, spec validation) BEFORE the package lands, so a
    # module never loads half-installed. Invalid/unsafe specs and
    # deps pip could not install refuse the whole install
    # honestly; framework names are compat-provided (skip +
    # warning), system-packages cannot be pip-installed (warning).
    deps_installed = []
    deps_warnings = []
    read_atx = globals().get("_ataraxia_read_atx")
    if read_atx is not None:
        try:
            _files, pre_meta = read_atx(data)
        except Exception as e:
            return _fail(e)
        declared = [str(d) for d in
                    (getattr(pre_meta, "dependencies", ()) or ())]
        if len(declared) > 32:
            return {"type": "result", "ok": False,
                    "error": "too many dependencies (%d, limit 32)"
                             % len(declared)}
        specs = []
        for item in declared:
            if len(item) > 200:
                return {"type": "result", "ok": False,
                        "error": "invalid dependency %r" % item[:80]}
            parsed = _parse_requirement_line(item)
            if not parsed:
                # A marker that excludes this python parses to
                # nothing legitimately; anything else is junk or
                # unsafe (URL/flag/direct reference) and refuses.
                if ";" in item and "python_version" in item:
                    deps_warnings.append(
                        "dependency %s skipped (environment marker)"
                        % item)
                    continue
                return {"type": "result", "ok": False,
                        "error": "invalid or unsafe dependency %r"
                                 % item}
            for spec in parsed:
                if _is_framework_package(spec):
                    deps_warnings.append(
                        "dependency %s is provided by the RCUB "
                        "compat layer, not pip; skipped"
                        % _spec_name(spec))
                elif spec not in specs:
                    specs.append(spec)
        for pkg in (getattr(pre_meta, "system_packages", ()) or ()):
            deps_warnings.append(
                "system package %s is not installed by RCUB; "
                "install it manually if the module needs it" % pkg)
        if specs:
            missing = await asyncio.to_thread(
                _install_packages, specs)
            if missing:
                return {"type": "result", "ok": False,
                        "error": "could not install dependencies: %s"
                                 % ", ".join(missing)}
            deps_installed = specs
    try:
        meta = install(data)
    except Exception as e:
        return _fail(e)
    return {"type": "result", "ok": True,
            "id": str(getattr(meta, "id", "") or ""),
            "name": str(getattr(meta, "name", "") or ""),
            "version": str(getattr(meta, "version", "") or ""),
            "author": str(getattr(meta, "author", "") or ""),
            "deps_installed": deps_installed,
            "deps_warnings": deps_warnings}


def _detect_framework(path):
    """Framework of a user module by its imports (man type line):
    ftg/ataraxia/heroku/hikka, else mcub.
    (Dragon/TETKO/Pixelazer/Elys compats were removed: their
    modules detect as mcub/hikka and fail honestly on import.)"""
    cached = _FRAMEWORK_CACHE.get(path)
    if cached:
        return cached
    try:
        with open(path, encoding="utf-8", errors="replace") as _f:
            src = _f.read(65536)
    except Exception:
        return "mcub"
    return _detect_framework_src(src)


def _detect_framework_src(src):
    if "heroku_min" in src[:4096]:
        return "heroku"
    # Telethon-fork imports name the framework even with the
    # relative Hikka form (XCdn: ataraxiatl + from .. import loader
    # is Ataraxia, not Hikka).
    for tl, fw in (("ataraxiatl", "ataraxia"),
                   ("hikkatl", "hikka"), ("herokutl", "heroku")):
        if re.search(r"(?m)^\s*(?:from|import)\s+" + tl + r"\b", src):
            return fw
    for fw in ("friendly_telegram", "ftg", "ataraxia",
               "heroku", "hikka"):
        if re.search(r"(?m)^\s*(?:from|import)\s+" + fw + r"\b", src) \
                or re.search(r"(?m)^\s*from\s+\.\.+\s+import\s+.*\b"
                             + fw + r"\b", src):
            return "ftg" if fw in ("friendly_telegram", "ftg") else fw
    if re.search(r"(?m)^\s*from\s+\.\.+\s+import\s+.*"
                 r"\b(loader|utils)\b", src):
        return "hikka"
    return "mcub"


def _meta_fingerprint():
    """Cheap registry fingerprint: refresh_meta after every
    callback action used to rebuild + serialize the full
    meta payload (and Rust re-cloned it into man state) even
    when nothing changed. Handler/instance ids catch reloads;
    names/aliases catch registry edits."""
    try:
        parts = [
            tuple(sorted(_STATE.commands)),
            tuple(sorted(_STATE.bot_commands)),
            tuple(sorted(_STATE.guest_commands)),
            tuple(sorted(_STATE.aliases.items())),
            tuple(sorted(_STATE.inline_handlers)),
            tuple(e.get("name") for e in _STATE.regex_commands),
            tuple((i.name, id(i)) for i in _STATE.instances),
            len(_STATE.watchers), len(_STATE.event_handlers),
            len(getattr(_STATE, "load_errors", []) or []),
            tuple(sorted(getattr(
                _STATE, "functional_styles", {}) or {})),
        ]
        return str(hash(tuple(parts)))
    except Exception:
        return ""


def _is_ethene_instance(inst):
    """Ataraxia Ethene (api=1) vs old Rise, by fact: the class
    carries _ethene_meta/_ethene_locales (.atx shim), derives from
    the Ethene Module base, its source imports ataraxia.api, or it
    was installed as an .atx package (.ataraxia/<stem>/ exists).
    Plain Rise modules (loader.Module) are not Ethene."""
    cls = type(inst)
    if getattr(cls, "_ethene_meta", None) is not None \
            or getattr(cls, "_ethene_locales", None) is not None \
            or getattr(inst, "_ethene_meta", None) is not None:
        return True
    try:
        if any(getattr(base, "__name__", "") == "_EtheneModule"
               for base in cls.__mro__):
            return True
    except Exception:
        pass
    stem = getattr(inst, "_rcub_stem", "") or getattr(inst, "name", "")
    if stem and os.path.isdir(os.path.join(
            _MODULES_DIR, ".ataraxia", stem)):
        return True
    if stem:
        try:
            with open(os.path.join(_MODULES_DIR, stem + ".py"),
                      encoding="utf-8", errors="replace") as _fh:
                src = _fh.read(65536)
        except Exception:
            return False
        return bool(re.search(
            r"(?m)^\s*(?:from\s+ataraxia\.api\b"
            r"|import\s+ataraxia\.api\b"
            r"|from\s+ataraxia\s+import\s+[^\n]*\bapi\b)", src)
            or "_ethene_meta" in src or "ataraxia_pkg_" in src
            or "'.ataraxia'" in src or '".ataraxia"' in src)
    return False


def _meta_payload(commands, event_types, errors):
    command_meta = []
    for entry in (list(_STATE.commands.values())
                  + list(_STATE.bot_commands.values())
                  + list(_STATE.guest_commands.values())):
        meta = dict(entry.get("meta") or {})
        doc = meta.get("doc")
        if isinstance(doc, dict):
            for _k, _v in doc.items():
                meta.setdefault("doc_" + str(_k), _v)
            doc = doc.get("en") or doc.get("ru") or ""
        aliases = meta.get("alias") or meta.get("aliases") or []
        if isinstance(aliases, (str, int, float)):
            aliases = [aliases]
        elif not isinstance(aliases, (list, tuple, set)):
            aliases = [aliases]
        if entry.get("compat"):
            continue
        command_meta.append({
            "name": entry["name"],
            "module": entry["module"],
            "channel": entry.get("channel") or "command",
            "stem": entry.get("stem") or entry["module"],
            "doc": doc or "",
            "doc_ru": meta.get("doc_ru") or "",
            "doc_en": meta.get("doc_en") or "",
            "alias": [str(a) for a in aliases]})
    for _name, _entry in _STATE.inline_handlers.items():
        command_meta.append({
            "name": _name, "module": _entry.get("module") or "",
            "stem": _entry.get("stem") or _entry.get("module") or "",
            "channel": "inline", "doc": "", "doc_ru": "",
            "doc_en": "", "alias": []})
    for _entry in _STATE.regex_commands:
        command_meta.append({
            "name": _entry.get("name") or "",
            "module": _entry.get("module") or "",
            "stem": _entry.get("stem") or _entry.get("module") or "",
            "channel": "command", "doc": "", "doc_ru": "",
            "doc_en": "", "alias": []})
    module_meta = []
    for _i in _STATE.instances:
        if getattr(_i, "_rcub_compat", False):
            continue
        _desc = getattr(_i, "description", "") or ""
        if isinstance(_desc, dict):
            _desc = _desc.get("ru") or _desc.get("en") or ""
        _ver = getattr(_i, "version", "") or ""
        if isinstance(_ver, (list, tuple)):
            _ver = ".".join(str(x) for x in _ver)
        _author = str(getattr(_i, "author", "") or "")
        _banner = str(getattr(_i, "banner", "") or
                      getattr(_i, "banner_url", "") or "")
        if _author in ("", "unknown") or not _ver or not _banner:
            _path = os.path.join(
                _MODULES_DIR,
                (getattr(_i, "_rcub_stem", "") or _i.name) + ".py")
            _meta = _META_CACHE.get(_path)
            if _meta is None:
                try:
                    with open(_path, encoding="utf-8",
                              errors="ignore") as _fh:
                        _meta = _parse_header_meta(_fh.read(8192))
                    _META_CACHE[_path] = _meta
                except Exception:
                    _meta = {}
            if _author in ("", "unknown"):
                _author = _meta.get("author") or _author
            if not _ver:
                _ver = _meta.get("version") or _ver
            if not _banner:
                _banner = _meta.get("banner") or _banner
        if _author in ("", "unknown"):
            _strings = getattr(type(_i), "strings", None)
            if isinstance(_strings, dict):
                _author = str(_strings.get("author") or _author)
        if not _desc:
            for _tbl_name in ("strings_ru", "strings", "strings_en"):
                _tbl = getattr(type(_i), _tbl_name, None)
                if isinstance(_tbl, dict) and _tbl.get("_cls_doc"):
                    _desc = str(_tbl["_cls_doc"]); break
        if not _desc:
            _desc = str(getattr(type(_i), "__doc__", "") or "").strip()
        module_meta.append({
            "name": _i.name,
            "stem": getattr(_i, "_rcub_stem", "") or _i.name,
            "author": _author,
            "version": str(_ver),
            "description": str(_desc),
            "banner": _banner,
            "framework": str(getattr(_i, "_rcub_framework", "")
                             or "mcub"),
            "ethene": bool(
                str(getattr(_i, "_rcub_framework", "") or "")
                == "ataraxia" and _is_ethene_instance(_i)),
            "style": ("library" if isinstance(_i, Library) else
                      "class" if isinstance(_i, ModuleBase) else
                      str(getattr(_i, "_rcub_style", "") or ""))})
    for _stem, _style in list(getattr(
            _STATE, "functional_styles", {}).items()):
        if not any(m["stem"].lower() == _stem.lower()
                   for m in module_meta):
            module_meta.append({
                "name": _stem, "stem": _stem, "author": "",
                "version": "", "description": "", "banner": "",
                "framework": "mcub", "style": _style})
    return {"type": "ready", "meta_fp": _meta_fingerprint(),
            "commands": commands,
            "command_meta": command_meta,
            "module_meta": module_meta,
            "modules": [i.name for i in _STATE.instances
                        if not getattr(i, "_rcub_compat", False)],
            "events": event_types,
            "watchers": len(_STATE.watchers),
            "event_handlers": len(_STATE.event_handlers),
            "conflicts": list(_STATE.registration_conflicts),
            "errors": errors}



def _top_level_imports(code):
    """Absolute top-level import roots of a module code object,
    from IMPORT_NAME instructions (level is the LOAD_CONST two
    instructions earlier; relative imports are skipped)."""
    roots = []
    try:
        import dis
        instrs = list(dis.get_instructions(code))
    except Exception:
        return roots
    for i, ins in enumerate(instrs):
        if ins.opname != "IMPORT_NAME" or not ins.argval:
            continue
        level = instrs[i - 2].argval if i >= 2 else 0
        if level:
            continue
        root = str(ins.argval).split(".")[0]
        if root and root not in roots:
            roots.append(root)
    return roots


def _prefetch_module_codes(paths):
    """Read+compile every module file in parallel threads while
    the main thread execs compats / waits on pip checks, then
    pre-import the modules' top-level imports in the same pool:
    a heavy undeclared import (requests/PIL/aiohttp) otherwise
    pays its whole import serially inside the exec loop, while
    here imports overlap each other (IO-bound on Termux
    storage) and the compat exec on the main thread. Exec
    itself stays sequential in file order (shared registries,
    last-registration-wins). Import failures are swallowed:
    the exec loop surfaces the real error with its
    missing-import install retry. RCUB_PREIMPORT=0 disables.
    A compile failure yields None and the exec loop re-reads,
    surfacing the real error there."""
    def _one(path):
        try:
            with open(path, "rb") as fh:
                return path, _compile_module_cached(fh.read(), path)
        except Exception:
            return path, None
    if len(paths) <= 1:
        return dict(_one(path) for path in paths)
    from concurrent.futures import ThreadPoolExecutor
    with ThreadPoolExecutor(max_workers=min(4, len(paths))) as pool:
        codes = dict(pool.map(_one, paths))
        if os.environ.get("RCUB_PREIMPORT") != "0":
            stems = {os.path.splitext(os.path.basename(p))[0]
                     for p in paths}
            roots = []
            for code in codes.values():
                if code is None:
                    continue
                for root in _top_level_imports(code):
                    if root in stems or root in sys.modules \
                            or root in _COMPAT_TOPS \
                            or _is_framework_package(root):
                        continue
                    if root not in roots:
                        roots.append(root)
            def _imp(root):
                try:
                    importlib.import_module(root)
                except Exception:
                    pass
            if roots:
                # Imports are IO-bound (many small files on
                # Termux storage); more workers than the
                # compile pool overlap more of that IO.
                with ThreadPoolExecutor(
                        max_workers=min(8, len(roots))) as ipool:
                    list(ipool.map(_imp, roots))
        return codes


def _preimport_packages(packages, skip_names=()):
    for pkg in packages or ():
        if _is_framework_package(pkg):
            continue
        name = _spec_name(pkg)
        if _norm_dist(name) in skip_names:
            continue
        imports = _PIP_TO_IMPORTS.get(_norm_dist(name)) or [
            name.replace("-", "_")]
        for imp in imports:
            top = imp.split(".")[0]
            if top in sys.modules:
                continue
            try:
                importlib.import_module(top)
            except Exception:
                pass


def _cached_dep_packages(paths):
    """(declared deps, frameworks) from the scan cache,
    without rescanning: enough to start pre-importing heavy
    deps while the real scan/install runs. Stale entries only
    cost a swallowed import attempt."""
    try:
        with open(_scan_cache_path(), encoding="utf-8") as f:
            raw = json.load(f)
        files = raw.get("files") if isinstance(raw, dict) else None
        if not isinstance(files, dict):
            return [], set()
        packages = []
        frameworks = set()
        for path in paths:
            entry = files.get(os.path.abspath(path))
            if isinstance(entry, list) and len(entry) == 5 \
                    and isinstance(entry[2], list):
                for pkg in entry[2]:
                    if pkg not in packages:
                        packages.append(pkg)
                if isinstance(entry[3], str):
                    frameworks.add(entry[3])
        return packages, frameworks
    except Exception:
        return [], set()


def _install_and_preimport(packages):
    """Install declared deps, then import them in this thread
    while the main thread execs compats. A module's top-level
    `import aiohttp` otherwise pays the whole import (100+ ms
    on a phone, PIL/requests similar) serially inside the exec
    loop; pre-imported, it is a sys.modules hit. Import errors
    are swallowed here: the module exec surfaces the real one
    with its missing-import install retry."""
    missing = _install_packages(packages)
    _preimport_packages(
        packages,
        {_norm_dist(_spec_name(m)) for m in missing})
    return missing


async def _load_all():
    _PIP_TRIED.clear()
    _CODE_CACHE_USED.clear()
    for task in _STATE.loop_tasks:
        task.cancel()
    _STATE.loop_tasks = []
    # A background lifecycle from the previous load must not
    # register into the fresh registry of this one.
    _prev_life = getattr(_STATE, "lifecycle_task", None)
    if _prev_life is not None and not _prev_life.done():
        _prev_life.cancel()
        try:
            await _prev_life
        except BaseException:
            pass
    _STATE.lifecycle_task = None
    async def _unload_quiet(instance):
        try:
            await asyncio.wait_for(
                _maybe_await(instance.on_unload()), 5)
        except Exception:
            pass
    if _STATE.instances:
        await asyncio.gather(*(
            _unload_quiet(i) for i in list(_STATE.instances)))
    _STATE.instances = []
    _STATE.suspended = []
    _STATE.commands = {}
    _STATE.bot_commands = {}
    _STATE.guest_commands = {}
    _STATE.aliases = {}
    _STATE.bot_aliases = {}
    _STATE.guest_aliases = {}
    _STATE.regex_commands = []
    _STATE.watchers = []
    _STATE.event_handlers = []
    _STATE.inline_handlers = {}
    _STATE.callbacks = {}
    _STATE.callback_handlers = []
    _STATE.bot_update_handlers = []
    _STATE.inline_temps = {}
    _STATE.pending_actions = []
    _STATE.registration_conflicts = []
    _STATE.registering_compat = False
    errors = []
    _DB.begin_defer()
    global _CALLBACK_DEFER
    _CALLBACK_DEFER += 1
    try:
        # Oldest first, newest last: with last-registration-wins a
        # module just installed via .im wins a duplicate command over
        # an older module, whatever their file names are. scandir
        # gives mtime from the directory entry: one stat per file,
        # not isfile+stat.
        entries = []
        with os.scandir(_MODULES_DIR) as scan:
            for entry in scan:
                try:
                    mtime = entry.stat().st_mtime_ns \
                        if entry.is_file() else 0
                except Exception:
                    mtime = 0
                entries.append((mtime, entry.name))
        files = [name for _mtime, name in sorted(entries)]
    except Exception as e:
        _CALLBACK_DEFER -= 1
        _flush_callbacks()
        _DB.flush_deferred()
        return {"type": "ready", "commands": [], "modules": [],
                "errors": ["%s: %s" % (_MODULES_DIR, e)]}
    dep_paths = [
        os.path.join(_MODULES_DIR, filename) for filename in files
        if filename.lower().endswith(".py")
        and not filename.startswith((".", "_"))
]
    _load_t0 = time.perf_counter()
    _compat_ms_before = _BOOT_COMPAT_MS
    _deps_t0 = time.perf_counter()
    # Code prefetch needs only the file list: start it before
    # the deps scan so read+compile overlaps the scan instead
    # of queueing behind it.
    _prefetch_task = asyncio.create_task(asyncio.to_thread(
        _prefetch_module_codes, dep_paths)) if dep_paths else None
    _cached_packages, _cached_frameworks = \
        _cached_dep_packages(dep_paths)
    if _cached_packages:
        asyncio.create_task(asyncio.to_thread(
            _preimport_packages, _cached_packages))
    _scan_task = asyncio.create_task(asyncio.to_thread(
        _scan_module_deps, dep_paths, True))
    # hikka+mcub are pulled by every dialect; exec them on the
    # main thread while the scan runs in its thread instead of
    # idling until it lands. The scan then ensures whatever
    # else the modules need.
    if dep_paths:
        _ensure_compats(["hikka", "mcub"])
    dep_packages = await _scan_task
    # Lazy compats: load exactly the frameworks the installed
    # modules were detected as (scan filled _FRAMEWORK_CACHE);
    # a path with no detection loads everything (unsure = eager).
    _frameworks = set()
    for _path in dep_paths:
        _fw = _FRAMEWORK_CACHE.get(_path)
        if _fw:
            _frameworks.add(_fw)
        else:
            _frameworks.update(_COMPAT_ORDER)
    # All declared deps in ONE install pass before any exec:
    # per-module passes paid _refresh_sys_path + dist checks +
    # cache writes serially between modules. The install checks
    # and the module-code prefetch run in threads WHILE the main
    # thread execs the compats: three independent phases that
    # used to serialize inside the modules window.
    _all_packages = []
    for _pkgs in dep_packages.values():
        for _pkg in _pkgs:
            if _pkg not in _all_packages:
                _all_packages.append(_pkg)
    _install_task = asyncio.create_task(asyncio.to_thread(
        _install_and_preimport, _all_packages)) \
        if _all_packages else None
    if _frameworks:
        _ensure_compats(sorted(_frameworks))
    _still_missing_all = set()
    if _install_task is not None:
        try:
            _still_missing_all = set(await _install_task)
        except Exception as e:
            _still_missing_all = set(_all_packages)
            _log("[deps] install failed: %s" % e)
    _prefetched = {}
    if _prefetch_task is not None:
        try:
            _prefetched = await _prefetch_task
        except Exception:
            _prefetched = {}
    _deps_ms = (time.perf_counter() - _deps_t0) * 1000
    if _BOOT_TIMING:
        _log("[boot] deps scan+install %.0f ms" % _deps_ms)
    _exec_t0 = time.perf_counter()
    _deferred_lifecycle = []
    _exec_times = []
    for filename in files:
        if not filename.lower().endswith(".py") or filename.startswith((".", "_")):
            continue
        stem = filename[:-3]
        path = os.path.join(_MODULES_DIR, filename)
        mod_name = "rcub_modules.loaded." + stem
        _STATE.pending_registrations = []
        _STATE.current_module = stem
        _STATE.current_framework = _detect_framework(path)
        if not hasattr(_STATE, "framework_by_stem"):
            _STATE.framework_by_stem = {}
        _STATE.framework_by_stem[stem] = _STATE.current_framework
        _mod_t0 = time.perf_counter()
        packages = dep_packages.get(path) or []
        if packages:
            still_missing = [p for p in packages
                             if p in _still_missing_all
                             or _canonical_spec(p)
                             in _still_missing_all]
            if still_missing:
                # Log only, not load errors: the dep may be
                # optional, and a working module must not be
                # rolled back by .im for it. If it is imported,
                # exec fails below with the import name.
                _log("[deps] %s: не установлены %s (сброс "
                     "негативного кэша — удалить .rcub_deps.json)"
                     % (filename, ", ".join(still_missing)))
        module = None
        tried_imports = set()
        for attempt in range(5):
            try:
                spec = importlib.util.spec_from_file_location(mod_name, path)
                module = importlib.util.module_from_spec(spec)
                module.__package__ = "rcub_modules.loaded"
                module.__path__ = [_MODULES_DIR]
                # MCUB functional style globals (per-module facades)
                _fac = _module_facades(stem, None)
                module.__dict__.setdefault("kernel", _fac[0])
                module.__dict__.setdefault("client", _fac[1])
                module.__dict__.setdefault("register", _fac[3])
                module.__dict__.setdefault("custom_prefix", _PREFIX)
                if _MODULES_DIR not in sys.path:
                    sys.path.append(_MODULES_DIR)
                sys.modules[mod_name] = module
                # Compile the bytes on disk, never exec_module:
                # its __pycache__ validation is mtime-seconds+size,
                # so a same-size reinstall within one second (or a
                # tar/cp -p copy) executed the previous generation
                # and the new module silently did not register.
                # _compile_module_cached keys its marshal cache by
                # sha256 of the source, so it cannot go stale.
                _code = _prefetched.get(path)
                if _code is None:
                    with open(path, "rb") as _fh:
                        _src = _fh.read()
                    _code = _compile_module_cached(_src, path)
                exec(_code, module.__dict__)
                break
            except ImportError as e:
                # Up to 4 missing-import installs per module (a
                # module with two undeclared deps used to die on
                # the second), each import name tried once.
                missing = str(getattr(e, "name", "") or "")
                if attempt < 4 and missing \
                        and missing not in tried_imports:
                    tried_imports.add(missing)
                    if await asyncio.to_thread(
                            _install_for_missing_import, e):
                        continue
                errors.append(
                    "%s: %s: %s" % (filename, type(e).__name__, e))
                _log("load %s failed:\n%s"
                     % (filename, traceback.format_exc()))
                module = None
                break
            except BaseException as e:
                # SystemExit/KeyboardInterrupt from module top level
                # must not kill the sidecar (every later module and
                # the install itself died with it).
                if isinstance(e, KeyboardInterrupt) and attempt == 0:
                    _log("load %s interrupted" % filename)
                errors.append(
                    "%s: %s: %s" % (filename, type(e).__name__, e))
                _log("load %s failed:\n%s"
                     % (filename, traceback.format_exc()))
                module = None
                break
        if module is None:
            continue
        instances = []
        _seen_classes = set()
        _skipped = []
        # Deepest subclass wins: a base module class defined in the
        # same file as its child must not instantiate as a second
        # module with conflicting commands.
        _candidates = []
        for _o in list(vars(module).values()):
            if inspect.isclass(_o) and _o not in _candidates:
                try:
                    if issubclass(_o, _BaseModule) and _o not in (
                            _BaseModule, ModuleBase, HikkaModule, Library):
                        _candidates.append(_o)
                except Exception:
                    pass
        _shadowed = set()
        for _o in _candidates:
            for _b in _o.__mro__[1:]:
                if _b in _candidates:
                    _shadowed.add(id(_b))
        _tds = [o for o in _candidates
                if o.__dict__.get("__hikka_module__")]
        if _tds:
            for _o in _candidates:
                if _o not in _tds and not (
                        inspect.isclass(_o)
                        and issubclass(_o, Library)):
                    _shadowed.add(id(_o))
        try:
            for _attr, obj in list(vars(module).items()):
                # Module-level ready instance: mod = MyMod()
                if isinstance(obj, _BaseModule) \
                        and type(obj) not in _seen_classes:
                    _seen_classes.add(type(obj))
                    try:
                        if not getattr(obj, "_rcub_setup", False):
                            _BaseModule.__init__(obj)
                        obj._rcub_stem = stem
                        _rcub_ensure_origin(obj, stem)
                        obj._rcub_framework = _detect_framework(path)
                        obj._bind_config()
                        instances.append(obj)
                        _STATE.instances.append(obj)
                        _register_instance(obj)
                    except BaseException as e:
                        errors.append("%s: %s: %s" % (
                            filename, type(e).__name__, e))
                        _log("register %s instance failed:\n%s"
                             % (stem, traceback.format_exc()))
                    continue
                if not inspect.isclass(obj) or id(obj) in _seen_classes:
                    continue
                _seen_classes.add(id(obj))
                if obj in (_BaseModule, ModuleBase, HikkaModule, Library):
                    continue
                if id(obj) in _shadowed:
                    continue
                _obj_mod = getattr(obj, "__module__", None) or ""
                _own = _obj_mod == mod_name or _obj_mod.startswith(
                    "rcub_modules.loaded.")
                _is_sub = False
                try:
                    _is_sub = issubclass(obj, _BaseModule)
                except Exception:
                    _is_sub = False
                if not _is_sub:
                    # Duck-typed complex module: own class with
                    # *cmd handlers / strings but a base class the
                    # compat layer does not know (custom framework
                    # fork). Adopt it instead of silently skipping.
                    _cmds = [n for n in vars(obj)
                             if n.endswith("cmd") and len(n) > 3
                             and not n.startswith("_")]
                    if _own and _cmds:
                        try:
                            obj = type(obj.__name__, (obj, _BaseModule),
                                       {"__module__": mod_name})
                            _is_sub = True
                        except Exception:
                            _is_sub = False
                    if not _is_sub:
                        if _own and _cmds:
                            _skipped.append(
                                "%s (cmds %s, bases %s)" % (
                                    obj.__name__, ",".join(_cmds[:4]),
                                    ",".join(b.__name__
                                             for b in obj.__bases__)))
                        continue
                if not _own and not (
                        _attr.lower() == stem.lower()
                        or obj.__name__.lower() == stem.lower()):
                    # Imported subclass from another file: only the
                    # module's namesake is this file's module, the
                    # rest are helpers/libraries.
                    continue
                try:
                    # Arity by signature: an internal TypeError in
                    # __init__ must surface, not trigger a retry
                    # with kernel args that masks the real bug.
                    try:
                        _params = [q for q in inspect.signature(
                            obj).parameters.values()
                            if q.kind in (q.POSITIONAL_ONLY,
                                          q.POSITIONAL_OR_KEYWORD)
                            and q.default is q.empty]
                    except (TypeError, ValueError):
                        _params = []
                    if len(_params) >= 3:
                        instance = obj(_KERNEL, _CLIENT, _REGISTER)
                    elif len(_params) == 2:
                        instance = obj(_KERNEL, _CLIENT)
                    elif len(_params) == 1:
                        instance = obj(_KERNEL)
                    else:
                        instance = obj()
                except BaseException as e:
                    errors.append("%s: %s: %s" % (
                        filename, type(e).__name__, e))
                    _log("init %s.%s failed:\n%s"
                         % (stem, obj.__name__, traceback.format_exc()))
                    continue
                try:
                    if not getattr(instance, "_rcub_setup", False):
                        _BaseModule.__init__(instance)
                    instance._rcub_stem = stem
                    _rcub_ensure_origin(instance, stem)
                    instance._rcub_framework = _detect_framework(path)
                    instance._bind_config()
                    instances.append(instance)
                    _STATE.instances.append(instance)
                    if isinstance(instance, Library):
                        try:
                            instance.internal_init()
                        except Exception:
                            pass
                        _LIBRARIES[:] = [x for x in _LIBRARIES
                                         if x.name != instance.name]
                        _LIBRARIES.append(instance)
                    else:
                        _register_instance(instance)
                except BaseException as e:
                    errors.append("%s: %s: %s" % (
                        filename, type(e).__name__, e))
                    _log("register %s.%s failed:\n%s"
                         % (stem, obj.__name__, traceback.format_exc()))
                    if instance in instances:
                        instances.remove(instance)
                    if instance in _STATE.instances:
                        _STATE.instances.remove(instance)
            _register_module_level_functions(module, stem)
            _pending_count = len(_STATE.pending_registrations)
            lifecycle = _apply_pending(stem)
            # Two-phase load: client_ready/on_load run after ALL
            # files are exec'd+registered, so lookup() of another
            # module does not depend on file order/mtime.
            _deferred_lifecycle.append(
                (stem, filename, list(instances), lifecycle, module))
            if not instances and not _pending_count and not callable(
                    vars(module).get("register")) and not any(
                    e.startswith(filename + ":") for e in errors):
                _classes = [o.__name__ for o in vars(module).values()
                            if inspect.isclass(o)]
                errors.append(
                    "%s: no module instance registered "
                    "(classes: %s%s)" % (
                        filename,
                        ",".join(_classes[:8]) or "none",
                        ("; skipped: " + "; ".join(_skipped[:4]))
                        if _skipped else ""))
                _log("load %s: no instance (classes %s skipped %s)"
                     % (filename, _classes, _skipped))
        except BaseException as e:
            # One broken module must not kill load_all for every file
            # after it (commands of all later modules went dead).
            errors.append("%s: %s: %s" % (filename, type(e).__name__, e))
            _log("load %s failed:\n%s"
                 % (filename, traceback.format_exc()))
        finally:
            _STATE.pending_registrations = []
            _ms = (time.perf_counter() - _mod_t0) * 1000
            _exec_times.append((filename, _ms))
            if _BOOT_TIMING and _ms >= 30:
                _log("[boot] module %s %.0f ms" % (filename, _ms))
    _exec_ms = (time.perf_counter() - _exec_t0) * 1000
    if _BOOT_TIMING:
        _log("[boot] module exec+register %.0f ms" % _exec_ms)
    _life_t0 = time.perf_counter()
    # Lifecycle in parallel: exec+register of every module is
    # already done (two-phase), so on_load/client_ready of
    # different modules only wait on each other through shared
    # registries. current_module/pending_registrations are
    # ContextVars, errors/_DB appends are sync sections between
    # awaits. One module doing a network call in on_load no
    # longer serializes every module behind it; a hung module
    # hits the timeout instead of hanging boot.
    # RCUB_LIFECYCLE_PARALLEL=1 forces the old sequential order,
    # RCUB_LIFECYCLE_TIMEOUT=0 disables the timeout.
    try:
        _life_timeout = float(
            os.environ.get("RCUB_LIFECYCLE_TIMEOUT") or 15)
    except ValueError:
        _life_timeout = 15.0
    try:
        _life_parallel = max(1, int(
            os.environ.get("RCUB_LIFECYCLE_PARALLEL") or 32))
    except ValueError:
        _life_parallel = 32
    # Grace: ready must not wait for the slowest on_load. A module
    # doing a 13 s network call in client_ready used to hold the
    # whole "fully loaded" (and every command behind it) hostage
    # even though its commands were already registered. The wait
    # is adaptive: grace is the ceiling, but once no lifecycle
    # has completed for a quiet window (0.04 s) the rest are
    # long-runners (network/sleep) and finish in the background
    # instead of taxing every restart. The ceiling itself is
    # 0.3 s: with completions trickling in (staggered network
    # on_loads) the old 2 s ceiling was paid in full on every
    # restart even though every command was already registered
    # and dispatchable. Completion + slow modules are logged,
    # and Rust refreshes meta early and often so late
    # registrations dispatch.
    # RCUB_LIFECYCLE_GRACE=0 restores wait-for-all.
    try:
        _life_grace = float(
            os.environ.get("RCUB_LIFECYCLE_GRACE") or 0.3)
    except ValueError:
        _life_grace = 0.3
    _life_times = []
    _life_sem = asyncio.Semaphore(_life_parallel)

    async def _lifecycle_one(stem, filename, instances,
                             lifecycle, module):
        _STATE.current_module = stem
        _STATE.pending_registrations = []
        try:
            if not instances:
                _reg = vars(module).get("register")
                if callable(_reg):
                    try:
                        _rp = list(inspect.signature(
                            _reg).parameters.values())
                        _style = ("kernel" if _rp and
                                  _rp[0].name == "kernel"
                                  else "client_old")
                    except Exception:
                        _style = "kernel"
                    if not hasattr(_STATE, "functional_styles"):
                        _STATE.functional_styles = {}
                    _STATE.functional_styles[stem] = _style
                    try:
                        await _maybe_await(_call_with_arity(
                            _reg, vars(module).get("kernel") or _KERNEL))
                    except BaseException as e:
                        errors.append("%s: register: %s: %s" % (
                            filename, type(e).__name__, e))
                    lifecycle.extend(_apply_pending(stem))
            for instance in instances:
                await _run_lifecycle(instance, stem, errors)
            for _round in range(4):
                if not _STATE.pending_registrations:
                    break
                lifecycle.extend(_apply_pending(stem))
            for item in lifecycle:
                if item["kind"] == "on_install" and _DB.is_installed(stem):
                    continue
                try:
                    await _maybe_await(
                        _call_with_arity(item["func"], _KERNEL))
                except BaseException as e:
                    errors.append("%s: %s: %s: %s" % (
                        filename, item["kind"], type(e).__name__, e))
                    _log("[%s] %s failed:\n%s" % (
                        stem, item["kind"], traceback.format_exc()))
                if item["kind"] == "on_install":
                    _DB.mark_installed(stem)
            if _STATE.pending_registrations:
                _apply_pending(stem)
        except asyncio.CancelledError:
            # Hotfix restart / shutdown / timeout: not a module
            # error, do not record one and do not unload.
            _log("lifecycle %s cancelled (restart/timeout), "
                 "module kept" % filename)
        except BaseException as e:
            errors.append("%s: %s: %s" % (filename, type(e).__name__, e))
            _log("lifecycle %s failed:\n%s"
                 % (filename, traceback.format_exc()))
    async def _lifecycle_guarded(entry):
        stem, filename = entry[0], entry[1]
        _lt0 = time.perf_counter()
        try:
            # Semaphore outside the timeout: queueing behind
            # other modules is not this module hanging.
            async with _life_sem:
                if _life_timeout > 0:
                    await asyncio.wait_for(
                        _lifecycle_one(*entry), _life_timeout)
                else:
                    await _lifecycle_one(*entry)
        except asyncio.TimeoutError:
            _log("lifecycle %s timed out after %.0fs, cancelled, "
                 "module kept" % (filename, _life_timeout))
        except asyncio.CancelledError:
            _log("lifecycle %s cancelled (restart/timeout), "
                 "module kept" % filename)
        except BaseException as e:
            errors.append("%s: %s: %s"
                          % (filename, type(e).__name__, e))
            _log("lifecycle %s failed:\n%s"
                 % (filename, traceback.format_exc()))
        finally:
            _life_times.append(
                (filename, (time.perf_counter() - _lt0) * 1000))

    _life_pending = 0
    _life_pending_names = []
    if _deferred_lifecycle:
        _life_tasks = [asyncio.ensure_future(
            _lifecycle_guarded(entry))
            for entry in _deferred_lifecycle]
        if _life_grace > 0:
            _quiet = min(_life_grace, 0.04)
            _start = time.perf_counter()
            _deadline = _start + _life_grace
            _last_done = _start
            _pending = set(_life_tasks)
            while _pending:
                _now = time.perf_counter()
                _wait = min(_deadline - _now,
                            _last_done + _quiet - _now)
                if _wait <= 0:
                    break
                _done_now, _pending = await asyncio.wait(
                    _pending, timeout=_wait,
                    return_when=asyncio.FIRST_COMPLETED)
                if _done_now:
                    _last_done = time.perf_counter()
            _done = set(_life_tasks) - _pending
        else:
            _done, _pending = set(_life_tasks), set()
            await asyncio.gather(*_life_tasks)
        _life_pending = len(_pending)
        _life_pending_names = [
            entry[1] for entry, task in zip(
                _deferred_lifecycle, _life_tasks)
            if task in _pending]
        if _pending:
            _err_mark = len(errors)
            _bg_t0 = time.perf_counter()
            async def _lifecycle_background():
                await asyncio.gather(*_pending,
                                     return_exceptions=True)
                _slow = ", ".join(
                    "%s:%.0fms" % (n, ms) for n, ms in sorted(
                        _life_times, key=lambda x: -x[1])[:5]
                    if ms >= 50)
                _log("[boot] lifecycle background done in %.0fms "
                     "slow=%s errors=%s"
                     % ((time.perf_counter() - _bg_t0) * 1000,
                        _slow or "none",
                        "; ".join(errors[_err_mark:]) or "none"))
            _STATE.lifecycle_task = asyncio.ensure_future(
                _lifecycle_background())
    _lifecycle_ms = (time.perf_counter() - _life_t0) * 1000
    if _BOOT_TIMING:
        _log("[boot] lifecycle %.0f ms" % _lifecycle_ms)
    _STATE.current_module = None
    _restore_callbacks()
    # Cache pruning is housekeeping, not readiness: thread it.
    asyncio.create_task(asyncio.to_thread(
        _prune_code_cache, set(_CODE_CACHE_USED)))
    _CALLBACK_DEFER -= 1
    _flush_callbacks()
    _DB.flush_deferred()
    _KERNEL.command_handlers = {
        name: entry["handler"] for name, entry in _STATE.commands.items()}
    _KERNEL.aliases = dict(_STATE.aliases)
    _KERNEL.modules = {i.name: i for i in _STATE.instances}
    commands = sorted(set(_STATE.commands) | set(_STATE.aliases)
                      | {e["name"] for e in _STATE.regex_commands})
    event_types = sorted({e["event_type"]
                          for e in _STATE.event_handlers})
    _log("loaded %d module(s), %d command(s), %d watcher(s), "
         "%d event handler(s), %d error(s)"
         % (len(_STATE.instances), len(commands), len(_STATE.watchers),
            len(_STATE.event_handlers), len(errors)))
    # Every load, not just the first: the summary + slowest
    # modules are the only way to see WHO ate the Modules time
    # (the Telegram "fully loaded" line only shows the total).
    _modules_ms = max(
        0.0, (time.perf_counter() - _load_t0) * 1000
        - (_BOOT_COMPAT_MS - _compat_ms_before))
    _sidecar_ms = _BOOT_SIDECAR_MS or 0.0
    def _slow_top(times):
        return ",".join(
            "%s:%.0fms" % (n, ms) for n, ms in sorted(
                times, key=lambda x: -x[1])[:5] if ms >= 50) or "none"
    _log("[boot] sidecar=%.0fms compats=%s:%.0fms "
         "deps=%.0fms exec=%.0fms lifecycle=%.0fms "
         "modules=%.0fms total=%.0fms "
         "lifecycle_pending=%d:%s slow_exec=%s "
         "slow_lifecycle=%s"
         % (_sidecar_ms,
            ",".join(n for n in _COMPAT_ORDER
                     if n in _LOADED_COMPATS) or "none",
            _BOOT_COMPAT_MS, _deps_ms, _exec_ms,
            _lifecycle_ms, _modules_ms,
            _sidecar_ms + _BOOT_COMPAT_MS + _modules_ms,
            _life_pending,
            ",".join(_life_pending_names) or "none",
            _slow_top(_exec_times),
            _slow_top(_life_times)))
    # Background lifecycle keeps appending to this list; meta
    # refreshes surface late errors instead of terminal-only.
    _STATE.load_errors = errors
    return _meta_payload(commands, event_types, errors)


def _html_chunks(text, chars):
    """Split HTML text into <=chars chunks without cutting tags
    or entities; open tags are closed at chunk end and reopened
    on the next chunk so every page is valid HTML."""
    text = str(text or "")
    if len(text) <= chars:
        return [text] if text else []
    tokens = re.findall(r"<[^>]+>|&[A-Za-z#0-9]+;|[^<&]+|.", text, re.S)
    chunks, cur, open_tags = [], "", []
    void = {"br", "img", "hr", "input", "meta", "link"}
    def closing(tags):
        return "".join("</%s>" % t for t in reversed(tags))
    def opening(tags):
        return "".join("<%s>" % t for t in tags)
    for tok in tokens:
        extra = len(closing(open_tags))
        if cur and len(cur) + len(tok) + extra > chars:
            chunks.append(cur + closing(open_tags))
            cur = opening(open_tags)
        if tok.startswith("<") and not tok.startswith("</") \
                and not tok.endswith("/>"):
            m = re.match(r"<([A-Za-z][A-Za-z0-9-]*)", tok)
            if m and m.group(1).lower() not in void:
                # split long text token handled below; tag fits
                cur += tok
                open_tags.append(m.group(1).lower())
                continue
        if tok.startswith("</"):
            m = re.match(r"</([A-Za-z][A-Za-z0-9-]*)", tok)
            if m and m.group(1).lower() in open_tags:
                while open_tags and open_tags[-1] != m.group(1).lower():
                    cur += "</%s>" % open_tags.pop()
                if open_tags:
                    open_tags.pop()
            cur += tok
            continue
        # plain text / entity: may need hard split
        while tok:
            room = chars - len(cur) - len(closing(open_tags))
            if room <= 0:
                chunks.append(cur + closing(open_tags))
                cur = opening(open_tags)
                room = chars - len(cur) - len(closing(open_tags))
                if room <= 0:
                    break
            cur += tok[:room]
            tok = tok[room:]
            if tok:
                chunks.append(cur + closing(open_tags))
                cur = opening(open_tags)
    if cur and cur != opening(open_tags):
        chunks.append(cur + closing(open_tags))
    return chunks


def _watcher_passes(event, tags):
    text = event.text or ""
    if tags.get("out") and not event.outgoing:
        return False
    if (tags.get("incoming") or tags.get("in")) and event.outgoing:
        return False
    if tags.get("only_pm") and not event.is_private:
        return False
    if tags.get("no_pm") and event.is_private:
        return False
    if tags.get("only_groups") and not event.is_group:
        return False
    if tags.get("no_groups") and event.is_group:
        return False
    if tags.get("only_channels") and not event.is_channel:
        return False
    if tags.get("no_channels") and event.is_channel:
        return False
    media_checks = {
        "only_media": event.media is not None,
        "only_photos": event.photo is not None,
        "only_videos": event.video is not None,
        "only_audios": event.audio is not None or event.voice is not None,
        "only_docs": event.document is not None,
        "only_stickers": event.sticker is not None,
        "only_forwards": event.fwd_from is not None,
        "only_reply": event.is_reply,
        "mention": event.mentioned,
        "chataction": event.action is not None,
    }
    for only, passed in media_checks.items():
        if tags.get(only) and not passed:
            return False
    for no_tag, passed in (
            ("no_media", event.media is not None),
            ("no_photos", event.photo is not None),
            ("no_videos", event.video is not None),
            ("no_audios", event.audio is not None
             or event.voice is not None),
            ("no_docs", event.document is not None),
            ("no_stickers", event.sticker is not None),
            ("no_forwards", event.fwd_from is not None),
            ("no_reply", event.is_reply),
            ("no_mention", event.mentioned)):
        if tags.get(no_tag) and passed:
            return False
    if tags.get("editable") and not event.outgoing:
        return False
    is_command = text.startswith(_PREFIX) or (
        text[:1] in (".", "!", "?", "/") and len(text) > 1)
    if tags.get("no_commands") and is_command:
        return False
    if tags.get("only_commands") and not is_command:
        return False
    if "regex" in tags:
        try:
            if not re.search(tags["regex"], text):
                return False
        except re.error:
            return False
    for key, check in (("startswith", str.startswith),
                       ("endswith", str.endswith)):
        if key in tags:
            value = tags[key]
            values = value if isinstance(value, (list, tuple)) else (value,)
            if not any(check(text, str(v)) for v in values):
                return False
    if "contains" in tags:
        _want = tags["contains"]
        _vals = _want if isinstance(_want, (list, tuple)) else (_want,)
        if not any(str(v) in text for v in _vals):
            return False
    if tags.get("edited") and not getattr(event, "_edited", False):
        return False
    _via = getattr(event, "via_bot_id", None) or getattr(
        event, "via_bot", None)
    if tags.get("only_inline") and not _via:
        return False
    if tags.get("no_inline") and _via:
        return False
    if tags.get("only_admin") and not (
            getattr(event, "is_admin", False)
            or getattr(event, "outgoing", False)):
        return False
    for _tag, _val, _ent in (("from_id", event.sender_id,
                              getattr(event, "sender", None)),
                             ("chat_id", event.chat_id,
                              getattr(event, "chat", None))):
        if _tag in tags and tags[_tag]:
            _want = tags[_tag]
            _vals = _want if isinstance(
                _want, (list, tuple, set)) else (_want,)
            if not any(_id_matches(v, _val, _ent) for v in _vals):
                return False
    return True


async def _invoke(handler, event, collector, module_name, report_error):
    """Run one handler; returns True when it raised
    StopPropagation (Telethon: stop the handler chain, not an
    error)."""
    if module_name:
        collector.module_name = module_name
    token = _CURRENT.set(collector)
    try:
        coro = _maybe_await(handler(event))
        if _HANDLER_TIMEOUT > 0:
            await asyncio.wait_for(coro, _HANDLER_TIMEOUT)
        else:
            await coro
    except StopPropagation:
        return True
    except (SelfUnload, SelfSuspend) as e:
        instance = _ALLMODULES.lookup(module_name)
        if instance is not None:
            await _unload_instance(
                instance, suspend=isinstance(e, SelfSuspend))
        else:
            _log("[%s] %s (no instance to unload)"
                 % (module_name, type(e).__name__))
    except asyncio.TimeoutError:
        _log("[%s] handler timed out after %ss"
             % (module_name, _HANDLER_TIMEOUT))
        if report_error:
            collector.add("edit", "❌ <b>Timeout</b> after %ss"
                          % int(_HANDLER_TIMEOUT), event.chat_id)
    except Exception as e:
        if type(e).__name__ == "StopPropagation":
            # Real-telethon StopPropagation class (real mode).
            return True
        if type(e).__name__ == "ContinuePropagation":
            # ContinuePropagation: next handler, no error.
            return False
        _log("[%s] handler failed:\n%s" % (module_name,
                                           traceback.format_exc()))
        if report_error == "alert":
            collector.add(
                "callback_answer",
                "❌ %s" % (str(e)[:180] or type(e).__name__),
                event.chat_id, alert=True,
                inline_message_id=getattr(event, "inline_message_id",
                                          None))
        elif report_error:
            collector.add(
                "edit",
                "❌ <b>Error:</b> <code>%s</code>"
                % _escape_html(str(e)[:500] or type(e).__name__),
                event.chat_id)
    finally:
        _CURRENT.reset(token)
    return False


def _learn_owner(req):
    if req.get("outgoing") and req.get("sender_id") \
            and not os.environ.get("RCUB_OWNER_ID"):
        _STATE.owner_id = int(req["sender_id"])


async def _handle_command(req):
    _learn_owner(req)
    if req.get("prefix"):
        _set_prefix(str(req["prefix"]))
    name = _normalize_command_name(req.get("name") or "")
    # Channel isolation (original: three separate registries). The
    # owner prefix must not reach guest/bot-only handlers, guest mode
    # must not reach owner/bot handlers, /bot must not reach either.
    channel = str(req.get("channel") or "command").lower()
    if channel not in ("command", "guest", "bot"):
        channel = "command"
    registry, alias_registry = (
        (_STATE.guest_commands, _STATE.guest_aliases)
        if channel == "guest" else
        (_STATE.bot_commands, _STATE.bot_aliases)
        if channel == "bot" else
        (_STATE.commands, _STATE.aliases))
    entry = registry.get(name)
    if entry is None and name in alias_registry:
        entry = registry.get(alias_registry[name])
    if entry is None and channel == "command":
        for candidate in _STATE.regex_commands:
            if candidate["regex"].fullmatch(name):
                entry = candidate
                break
    if entry is None:
        return _empty_result(found=False)
    sender_id = int(req.get("sender_id") or 0)
    args = req.get("args") or ""
    # Original event text per channel: guest handler sees
    # "<cmd> <args>" (mention stripped, dispatcher.py), bot handler
    # sees "/<cmd> <args>", owner sees "<prefix><cmd> <args>".
    if channel == "guest":
        text = (name + (" " + args if args else ""))
    elif channel == "bot":
        text = ("/" + name + (" " + args if args else ""))
    else:
        text = req.get("text") or (_PREFIX + name
                                   + (" " + args if args else ""))
    collector = Collector()
    event = Event(text=text, args=args, chat_id=int(req.get("chat_id") or 0),
                  sender_id=sender_id,
                  outgoing=bool(req.get("outgoing",
                                        channel == "command")),
                  collector=collector, name=name,
                  message_id=int(req.get("message_id") or 0), extra=req)
    event.channel = channel
    event.is_guest = channel == "guest"
    event.is_bot_command = channel == "bot"
    if channel == "guest":
        # dispatcher.py guest attrs; guest_command is the invoked
        # name (alias included, like the original resolve).
        event.guest_command = name
        event.guest_args = args
        event.guest_argv = args.split()
    if channel == "bot":
        event.bot_command = name
    security = entry.get("security") or 0
    if security and not await SecurityChecker(_CLIENT, _DB).check(
            event, flags=security):
        _log("command %s denied for %s (security %s)"
             % (name, sender_id, security))
        return _empty_result(found=True, denied=True)
    if entry.get("owner_only") and _STATE.owner_id and sender_id \
            and sender_id != _STATE.owner_id \
            and not event.outgoing:
        _log("command %s denied for %s (owner only)" % (name, sender_id))
        return _empty_result(found=True, denied=True)
    if entry.get("permission_tags") and not _watcher_passes(
            event, entry["permission_tags"]):
        return _empty_result(found=True, denied=True)
    await _invoke(entry["handler"], event, collector, entry["module"],
                  report_error=True)
    return collector.result()


async def _handle_watcher(req):
    _learn_owner(req)
    text = req.get("text") or ""
    main_collector = Collector()
    for watcher in list(_STATE.watchers):
        if (watcher.get("module"), watcher.get("name")) in \
                _STATE.disabled_watchers:
            continue
        collector = Collector()
        event = Event(text=text, args="", chat_id=int(req.get("chat_id") or 0),
                      sender_id=int(req.get("sender_id") or 0),
                      outgoing=bool(req.get("outgoing")),
                      collector=collector,
                      message_id=int(req.get("message_id") or 0), extra=req)
        if not _watcher_passes(event, watcher["tags"]):
            continue
        filter_func = watcher["tags"].get("filter")
        if callable(filter_func):
            try:
                if not await _maybe_await(filter_func(event)):
                    continue
            except Exception:
                continue
        stopped = await _invoke(watcher["handler"], event, collector,
                                watcher["module"], report_error=False)
        main_collector.outputs.extend(collector.outputs)
        main_collector.actions.extend(collector.actions)
        if stopped:
            return main_collector.result()
    # New-message event handlers ride the watcher path (original:
    # watcher + register.event("newmessage") both see every message);
    # service messages additionally fan out to chataction handlers.
    types = ["newmessage"]
    if req.get("action"):
        types.append("chataction")
    await _deliver_event_handlers(req, types, main_collector)
    # Telethon Raw sees every update, including new messages:
    # Rust's watcher path carries no raw block, synthesize the
    # UpdateNewMessage/UpdateNewChannelMessage TL object here.
    if any(e["event_type"] == "raw" for e in _STATE.event_handlers):
        await _deliver_event_handlers(
            _synthetic_raw_req(req, edited=False), ["raw"],
            main_collector)
    return main_collector.result()


def _synthetic_raw_req(req, edited):
    chat_id = int(req.get("chat_id") or 0)
    channel = chat_id <= -1000000000000 or bool(req.get("channel_id"))
    if edited:
        update_type = "UpdateEditChannelMessage" if channel \
            else "UpdateEditMessage"
    else:
        update_type = "UpdateNewChannelMessage" if channel \
            else "UpdateNewMessage"
    message = {key: req[key] for key in (
        "text", "chat_id", "sender_id", "outgoing", "date", "media",
        "entities", "reply_to_msg_id", "grouped_id", "views",
        "forwards", "edit_date", "sender", "chat", "action")
        if key in req}
    message["id"] = req.get("message_id") or req.get("id") or 0
    raw_req = dict(req)
    raw_req["raw"] = {"__type__": update_type, "message": message,
                      "pts": req.get("pts") or 0,
                      "pts_count": req.get("pts_count") or 1}
    raw_req["raw_type"] = update_type
    return raw_req


async def _deliver_event_handlers(req, event_types, main_collector):
    for entry in list(_STATE.event_handlers):
        if entry["event_type"] not in event_types:
            continue
        collector = Collector()
        event = Event(
            text=req.get("text") or "", args=req.get("args") or "",
            chat_id=int(req.get("chat_id") or 0),
            sender_id=int(req.get("sender_id") or 0),
            outgoing=bool(req.get("outgoing")),
            collector=collector,
            message_id=int(req.get("message_id")
                           or req.get("id") or 0),
            extra=req)
        event.event_type = entry["event_type"]
        if not _event_filter_passes(event, entry, req):
            continue
        filter_func = (entry.get("filters") or {}).get("func")
        if callable(filter_func):
            try:
                if not await _maybe_await(filter_func(event)):
                    continue
            except Exception:
                continue
        stopped = await _invoke(entry["handler"], event, collector,
                                entry["module"], report_error=False)
        main_collector.outputs.extend(collector.outputs)
        main_collector.actions.extend(collector.actions)
        if stopped:
            break


async def _handle_event(req):
    """{"type":"event","event_type":..., ...message/update dict}:
    edited/deleted/chataction/read/userupdate/joinrequest/album/
    inlinequery/callbackquery/raw/guestmessage delivery. A raw block
    on a typed event also fans out to raw handlers (Telethon)."""
    _learn_owner(req)
    canonical = _canonical_event_type(req.get("event_type"))
    main_collector = Collector()
    if canonical is None:
        _log("unknown event_type: %r" % (req.get("event_type"),))
        return main_collector.result()
    req = dict(req)
    req["event_type"] = canonical
    types = [canonical]
    if canonical != "raw" and (req.get("raw") or req.get("update")
                               or req.get("raw_type")):
        types.append("raw")
    await _deliver_event_handlers(req, types, main_collector)
    if canonical == "messageedited":
        for watcher in list(_STATE.watchers):
            if (watcher.get("module"), watcher.get("name")) in \
                    _STATE.disabled_watchers:
                continue
            if not watcher["tags"].get("edited"):
                continue
            collector = Collector()
            event = Event(
                text=req.get("text") or "", args="",
                chat_id=int(req.get("chat_id") or 0),
                sender_id=int(req.get("sender_id") or 0),
                outgoing=bool(req.get("outgoing")),
                collector=collector,
                message_id=int(req.get("message_id")
                               or req.get("id") or 0), extra=req)
            event._edited = True
            if not _watcher_passes(event, watcher["tags"]):
                continue
            stopped = await _invoke(
                watcher["handler"], event, collector,
                watcher["module"], report_error=False)
            main_collector.outputs.extend(collector.outputs)
            main_collector.actions.extend(collector.actions)
            if stopped:
                break
    if canonical in ("messageedited", "newmessage") \
            and "raw" not in types and any(
                e["event_type"] == "raw"
                for e in _STATE.event_handlers):
        await _deliver_event_handlers(
            _synthetic_raw_req(req, edited=canonical == "messageedited"),
            ["raw"], main_collector)
    return main_collector.result()


_EVAL_NO_RETURN = object()


def _compile_eval_function(code):
    tree = ast.parse(code or "pass", mode="exec")
    body = list(tree.body)
    if body and isinstance(body[-1], ast.Expr):
        body[-1] = ast.copy_location(
            ast.Return(value=body[-1].value), body[-1])
    body.append(ast.Return(value=ast.Name(id="_NO_RETURN",
                                          ctx=ast.Load())))
    fn = ast.AsyncFunctionDef(
        name="__exec",
        args=ast.arguments(posonlyargs=[], args=[], vararg=None,
                           kwonlyargs=[], kw_defaults=[], kwarg=None,
                           defaults=[]),
        body=body, decorator_list=[])
    module = ast.Module(body=[fn], type_ignores=[])
    ast.fix_missing_locations(module)
    return compile(module, "<evaluator>", "exec")


def _format_eval_value(value):
    if isinstance(value, str):
        return value
    width = 1 if isinstance(
        value, (dict, list, tuple, set, frozenset)) else 88
    import pprint
    return pprint.pformat(value, width=width, compact=False,
                          sort_dicts=False)


class _EvalSelf:
    """`self` for .py when no evaluator module instance is loaded."""

    name = "evaluator"

    def __init__(self):
        self.client = _CLIENT
        self.kernel = _KERNEL
        self.db = _DB
        self.inline = _INLINE
        self.subinline = _INLINE
        self.allmodules = _ALLMODULES
        self.register = _REGISTER
        self.log = _ModuleLogger("evaluator")
        self.strings = Strings({"name": "eval"})
        self.config = {}

    @property
    def Button(self):
        return _ButtonFactory(self)

    def get_prefix(self, event=None):
        return _PREFIX

    def get_lang(self):
        return _LANG


async def _handle_eval(req):
    """{"type":"eval","code":..., ...message dict, "reply": {...},
    "me": {...}, "pipe_input": "..."} — original evaluator locals."""
    _learn_owner(req)
    code = _html.unescape(str(req.get("code") or "")).replace(
        "\u00a0", " ").strip()
    pipe_input = req.get("pipe_input") or ""
    if not code and pipe_input:
        code = str(pipe_input)
    collector = Collector()
    event = Event(
        text=req.get("text") or (_PREFIX + "py " + code),
        args=code, chat_id=int(req.get("chat_id") or 0),
        sender_id=int(req.get("sender_id") or 0),
        outgoing=bool(req.get("outgoing", True)),
        collector=collector,
        message_id=int(req.get("message_id") or req.get("id") or 0),
        extra=req)
    reply = _event_from_dict(req["reply"], collector) \
        if isinstance(req.get("reply"), dict) else None
    if reply is None and event.reply_to_msg_id:
        try:
            reply = await event.get_reply_message()
        except Exception:
            reply = None
    me = Entity.from_dict(req["me"]) \
        if isinstance(req.get("me"), dict) else None
    if me is None or not me.id:
        try:
            me = await _CLIENT.get_me()
        except Exception:
            me = Entity(_STATE.owner_id or 0, first_name="me")
    self_obj = _ALLMODULES.lookup("evaluator") \
        or _ALLMODULES.lookup("eval") or _EvalSelf()
    telethon_mod = sys.modules.get("telethon")
    local_vars = {
        "loader": sys.modules.get("hikka.loader"),
        "self": self_obj,
        "r_text": _KERNEL.raw_text(reply),
        "r_html": _KERNEL.html_text(reply),
        "r": reply,
        "c": _CLIENT,
        "m": event,
        "me": me,
        "start_time": time.time(),
        "kernel": _KERNEL,
        "k": _KERNEL,
        "client": _CLIENT,
        "bot": _KERNEL.bot_client or _INLINE.bot,
        "event": event,
        "utils": sys.modules.get("rcub_utils"),
        "asyncio": asyncio,
        "telethon": telethon_mod,
        "Button": getattr(telethon_mod, "Button", _TelethonButton),
        "events": getattr(telethon_mod, "events", None)
        or sys.modules.get("telethon.events"),
        "pipe_input": pipe_input,
        "_": pipe_input,
        "_NO_RETURN": _EVAL_NO_RETURN,
    }
    # MCUB evaluator persistent `function` store, provided by the
    # mcub compat; resolved at call time with a raw fallback
    # (no `function` local) when mcub is not loaded.
    _eval_store = globals().get("_mcub_eval_function_store")
    if callable(_eval_store):
        try:
            local_vars["function"] = await _eval_store(local_vars)
        except Exception:
            _log("eval function store failed:\n%s"
                 % traceback.format_exc())
    output = io.StringIO()
    return_val = _EVAL_NO_RETURN
    traceback_text = None
    token = _CURRENT.set(collector)
    try:
        async def run():
            with contextlib.redirect_stdout(output), \
                    contextlib.redirect_stderr(output):
                exec(_compile_eval_function(code), local_vars)
                return await local_vars["__exec"]()

        if _HANDLER_TIMEOUT > 0:
            return_val = await asyncio.wait_for(run(),
                                                _HANDLER_TIMEOUT)
        else:
            return_val = await run()
    except Exception:
        traceback_text = traceback.format_exc()
    finally:
        _CURRENT.reset(token)
    elapsed_ms = round((time.time() - local_vars["start_time"]) * 1000,
                       2)
    stdout_text = output.getvalue().rstrip("\n")
    has_return = return_val is not _EVAL_NO_RETURN \
        and return_val is not None
    result_text = _format_eval_value(return_val) if has_return else ""
    error = None
    if traceback_text:
        lines = [line for line in traceback_text.splitlines() if line]
        error = lines[-1] if lines else "Error"
        text = traceback_text.rstrip("\n")
    else:
        text = "\n".join(part for part in (stdout_text, result_text)
                         if part)
    collector.add(
        "eval", text, event.chat_id, parse_mode="none",
        message_id=event.id or None,
        stdout=stdout_text, result=result_text,
        has_return=has_return, error=error,
        traceback=traceback_text, elapsed_ms=elapsed_ms)
    return collector.result()


def _set_prefix(prefix):
    global _PREFIX
    if not prefix:
        return
    _PREFIX = prefix
    os.environ["RCUB_PREFIX"] = prefix
    try:
        _KERNEL.prefix = prefix
        _KERNEL.custom_prefix = prefix
        # Mirror only: writing kernel.config here marked
        # command_prefix dirty, and the next module save_config()
        # flushed that snapshot back over config.json, undoing
        # Rust-side prefix resets. Reads refresh from the file
        # Rust owns, which already carries the new prefix.
    except Exception:
        pass
    for instance in list(_STATE.instances):
        for attr in ("prefix", "custom_prefix"):
            if hasattr(instance, attr):
                try:
                    setattr(instance, attr, prefix)
                except Exception:
                    pass


async def _handle_set_prefix(req):
    _set_prefix(str(req.get("prefix") or ""))
    return {"type": "result", "outputs": []}


async def _handle_set_language(req):
    """{"type":"set_language","lang":"en"}: langpack reload + locale
    switch for module strings + on_language_change hooks."""
    global _LANG
    new_lang = str(req.get("lang") or _LANG or "ru").lower()
    _LANG = new_lang
    clear_langpacks_cache()
    get_langpacks()
    _KERNEL.lang = new_lang
    _KERNEL.config["language"] = new_lang
    collector = Collector()
    for instance in list(_STATE.instances):
        strings = instance.__dict__.get("_strings_obj")
        if isinstance(strings, Strings):
            strings.set_locale(new_lang)
        hook = None
        for klass in type(instance).__mro__:
            if klass in (_BaseModule, ModuleBase, HikkaModule,
                         Library):
                break
            if "on_language_change" in klass.__dict__:
                hook = getattr(instance, "on_language_change")
                break
        if hook is not None:
            event = Event(chat_id=0, sender_id=_STATE.owner_id or 0,
                          collector=collector)
            token = _CURRENT.set(collector)
            try:
                await _maybe_await(hook(new_lang))
            except Exception:
                _log("[%s] on_language_change failed:\n%s"
                     % (instance.name, traceback.format_exc()))
            finally:
                _CURRENT.reset(token)
    _log("language set to %s (locales: %s)"
         % (new_lang, ", ".join(get_available_locales())))
    return collector.result()


async def _handle_inline(req):
    query = (req.get("query") or req.get("text") or "").strip()
    parts = query.split(maxsplit=1)
    key = parts[0].lower() if parts else ""
    typed = parts[1] if len(parts) > 1 else ""
    sender_id = int(req.get("sender_id") or 0)
    temp = _STATE.inline_temps.get(parts[0]) if parts else None
    if temp is not None:
        # Button.input / inline_temp: answer the article now; the
        # handler runs on chosen (UpdateBotInlineSend), not on typing.
        collector = Collector()
        expired = temp.get("expires_at") \
            and temp["expires_at"] < time.time()
        allowed = temp.get("allow_all") \
            or sender_id in (temp.get("allow_users") or []) \
            or (_STATE.owner_id and sender_id == _STATE.owner_id)
        if expired or not allowed:
            collector.add(
                "inline", "Not allowed" if not allowed else "Expired",
                int(req.get("chat_id") or 0),
                form={"article": {"title": "Not allowed"
                                  if not allowed else "Expired",
                                  "text": "Not allowed"
                                  if not allowed else "Expired"},
                      "temp_id": parts[0], "denied": True})
            return collector.result()
        article = None
        if callable(temp.get("article")):
            try:
                _ev = InlineMessage(
                    text=query, args=typed,
                    chat_id=int(req.get("chat_id") or 0),
                    sender_id=sender_id, collector=collector)
                _ev.query = query
                article = await _maybe_await(_call_with_arity(
                    temp["article"], _ev, typed))
            except Exception:
                _log("inline_temp article failed:\n%s"
                     % traceback.format_exc())
        if not isinstance(article, dict):
            article = {"title": typed or "Send",
                       "text": typed or "Send",
                       "description": typed}
        collector.add(
            "inline_temp", article.get("text") or typed,
            int(req.get("chat_id") or 0), article.get("buttons"),
            form={"article": _jsonable(article), "temp_id": parts[0],
                  "typed_text": typed,
                  "allow_user": "all" if temp.get("allow_all")
                  else temp.get("allow_users") or None,
                  "ttl": temp.get("expires_at")})
        return collector.result()
    entry = _STATE.inline_handlers.get(key) \
        or _STATE.inline_handlers.get("")
    if entry is None:
        return _empty_result()
    collector = Collector()
    event = InlineQuery(
        text=query, args=typed,
        chat_id=int(req.get("chat_id") or 0),
        sender_id=sender_id, outgoing=False,
        collector=collector)
    if entry.get("security") and not await SecurityChecker(
            _CLIENT, _DB).check(event, flags=entry["security"]):
        _log("inline %s denied for %s" % (key, sender_id))
        return _empty_result()
    await _invoke(entry["handler"], event, collector, entry["module"],
                  report_error=False)
    await _fire_bot_update("inline_query", event, collector)
    return collector.result()


async def _fire_bot_update(update_type, event, collector):
    """@loader.need_update handlers for bot update types the
    sidecar actually receives (inline_query/callback_query/
    chosen_inline_result). Other types have no Rust transport yet
    and stay registered-only."""
    for entry in list(_STATE.bot_update_handlers):
        types_ = entry.get("types") or []
        if types_ and update_type not in types_:
            continue
        await _invoke(entry["handler"], event, collector,
                      entry["module"], report_error=False)


def _resolve_mcub_inline_id(form_id, inline_id):
    """MCUB wait_inline_id: hand a freshly learned
    inline_message_id to the mcub compat waiter registry (lives
    in sidecar globals after mcub compat loads). Exact form_id
    match wins; a single pending waiter is resolved as fallback
    (chosen/callback transports do not always carry the form_id
    the module waited on)."""
    if not inline_id:
        return
    _fn = globals().get("_mcub_resolve_inline_id_waiter")
    if not callable(_fn):
        return
    _waiters = globals().get("_MCUB_INLINE_ID_WAITERS") or {}
    if form_id and form_id in _waiters:
        _keys = [form_id]
    elif len(_waiters) == 1:
        _keys = list(_waiters)
    else:
        _keys = []
    for _key in _keys:
        try:
            _fn(None, _key, inline_id)
        except Exception:
            pass


async def _handle_chosen(req):
    """Chosen inline result for Button.input/inline_temp: Rust sends
    {type:"chosen", temp_id|query, typed_text, sender_id, chat_id,
    message_id, inline_message_id} on UpdateBotInlineSend /
    chosen_inline_result. Handler gets (event, typed_text, data)."""
    query = (req.get("query") or "").strip()
    parts = query.split(maxsplit=1)
    temp_id = req.get("temp_id") or (parts[0] if parts else "")
    typed = req.get("typed_text")
    if typed is None:
        typed = parts[1] if len(parts) > 1 else ""
    temp = _STATE.inline_temps.get(temp_id)
    _resolve_mcub_inline_id(
        (temp or {}).get("form_id") or temp_id,
        req.get("inline_message_id"))
    collector = Collector()
    if temp is None or temp.get("handler") is None:
        event = BotInlineCall(
            text=typed, args=typed,
            chat_id=int(req.get("chat_id") or 0),
            sender_id=int(req.get("sender_id") or 0),
            outgoing=False, collector=collector,
            message_id=int(req.get("message_id") or 0),
            inline_message_id=req.get("inline_message_id"))
        await _fire_bot_update("chosen_inline_result", event,
                               collector)
        return collector.result()
    sender_id = int(req.get("sender_id") or 0)
    if temp.get("expires_at") and temp["expires_at"] < time.time():
        await _run_on_unload(temp.get("form_id"), None,
                             temp.get("on_unload"))
        return collector.result()
    if not temp.get("allow_all") \
            and sender_id not in (temp.get("allow_users") or []) \
            and sender_id != _STATE.owner_id:
        _log("inline_temp %s denied for %s" % (temp_id, sender_id))
        return collector.result()
    event = InlineMessage(
        text=typed, args=typed, chat_id=int(req.get("chat_id") or 0),
        sender_id=sender_id, outgoing=False, collector=collector,
        data=temp.get("data"),
        message_id=int(req.get("message_id") or 0),
        inline_message_id=req.get("inline_message_id"))

    async def call(ev):
        # Screen.input(..., *args, kwargs={...}): handler gets
        # (event, typed, *args, **kwargs). No args/kwargs keeps
        # the legacy (event, typed, data) arity-trimmed call.
        extra_args = tuple(temp.get("args") or ())
        extra_kwargs = dict(temp.get("kwargs") or {})
        if extra_args or extra_kwargs:
            result = temp["handler"](
                ev, typed, *extra_args, **extra_kwargs)
        else:
            result = _call_with_arity(
                temp["handler"], ev, typed, temp.get("data"))
        return await _maybe_await(result)

    await _invoke(call, event, collector, temp.get("module") or "",
                  report_error=False)
    return collector.result()


async def _handle_callback(req):
    token = req.get("token") or req.get("data") or ""
    entry = _STATE.callbacks.get(token)
    collector = Collector()
    sender_id = int(req.get("sender_id") or 0)
    chat_id = int(req.get("chat_id") or 0)

    def toast(text, alert=False):
        collector.add("callback_answer", text, chat_id, alert=alert,
                      inline_message_id=req.get("inline_message_id"))
        return collector.result()

    if entry is not None and entry.get("expires_at") \
            and entry["expires_at"] < time.time():
        _STATE.callbacks.pop(token, None)
        await _run_on_unload(entry.get("form_id"), None,
                             entry.get("on_unload"))
        return toast("⏳ Форма устарела, отправьте команду ещё раз")
    if entry is not None and not _callback_allows(entry, sender_id):
        return toast("⛔ Нет доступа к этой кнопке")
    data = entry.get("data") if entry else token
    event = InlineCall(
        text=req.get("text") or "", args="",
        chat_id=chat_id,
        sender_id=sender_id, outgoing=False,
        collector=collector, data=data,
        message_id=int(req.get("message_id") or 0),
        inline_message_id=req.get("inline_message_id"),
        unit_id=(entry or {}).get("form_id"))
    if entry is not None:
        event._on_unload = entry.get("on_unload")
    if entry is not None and entry.get("handler") is not None:
        handler = entry["handler"]
        extra_args = tuple(entry.get("args") or ())
        extra_kwargs = dict(entry.get("kwargs") or {})

        async def call(ev):
            if extra_args or extra_kwargs:
                call_kwargs = dict(extra_kwargs)
                if "data" not in call_kwargs and data is not None:
                    try:
                        params = inspect.signature(handler).parameters
                    except (TypeError, ValueError):
                        params = {}
                    if "data" in params or any(
                            p.kind == inspect.Parameter.VAR_KEYWORD
                            for p in params.values()):
                        call_kwargs["data"] = data
                result = handler(ev, *extra_args, **call_kwargs)
            else:
                result = _call_with_arity(handler, ev, data)
            return await _maybe_await(result)

        before = len(collector.outputs)
        await _invoke(call, event, collector, entry["module"],
                      report_error="alert")
        await _fire_bot_update("callback_query", event, collector)
        if len(collector.outputs) == before and not event._answered:
            collector.add("callback_answer", "", chat_id,
                          inline_message_id=req.get(
                              "inline_message_id"))
        return collector.result()
    _resolve_mcub_inline_id(
        (entry or {}).get("form_id"), req.get("inline_message_id"))
    # MCUB CodeInline callbacks: registry lives in mcub compat
    # state (sidecar globals); button callback_data is the token.
    _mcub_registry = globals().get("_MCUB_INLINE_CALLBACKS") or {}
    _mcub_entry = _mcub_registry.get(token)
    if _mcub_entry is not None:
        if _mcub_entry.get("expires_at") \
                and _mcub_entry["expires_at"] < time.time():
            _mcub_registry.pop(token, None)
            return toast("⏳ Форма устарела, отправьте команду ещё раз")
        _handler = _mcub_entry.get("handler")
        if _handler is not None:
            event.data = token
            _m_args = tuple(_mcub_entry.get("args") or ())
            _m_kwargs = dict(_mcub_entry.get("kwargs") or {})

            async def _mcub_call(ev):
                if _m_args or _m_kwargs:
                    result = _handler(ev, *_m_args, **_m_kwargs)
                else:
                    result = _call_with_arity(_handler, ev, token)
                return await _maybe_await(result)

            _before = len(collector.outputs)
            await _invoke(
                _mcub_call, event, collector,
                getattr(_handler, "__module__", None) or "mcub",
                report_error="alert")
            await _fire_bot_update("callback_query", event, collector)
            if len(collector.outputs) == _before \
                    and not event._answered:
                collector.add("callback_answer", "", chat_id,
                              inline_message_id=req.get(
                                  "inline_message_id"))
            return collector.result()
    if entry is not None:
        # Long-data wrapper token with no handler: data is the payload.
        event.data = data
    # Raw-data button: prefix-match @callback_handler registrations;
    # patternless handlers only get data no pattern claimed.
    matched = [c for c in _STATE.callback_handlers
               if c.get("pattern") and str(token).startswith(c["pattern"])]
    if not matched:
        matched = [c for c in _STATE.callback_handlers
                   if not c.get("pattern")]
    if not matched and str(token).startswith("cb:"):
        return toast("⏳ Форма устарела, отправьте команду ещё раз")
    for candidate in matched:
        if candidate.get("security") and not await SecurityChecker(
                _CLIENT, _DB).check(
                    event, flags=candidate["security"]):
            _log("callback %s denied for %s"
                 % (candidate.get("name"), sender_id))
            continue
        await _invoke(candidate["handler"], event, collector,
                      candidate["module"], report_error=False)
    return collector.result()


async def _main():
    _fake_t0 = time.perf_counter() if _BOOT_TIMING else 0
    _install_fake_packages()
    if _BOOT_TIMING:
        _log("[boot] fake packages+langpacks %.0f ms"
             % ((time.perf_counter() - _fake_t0) * 1000))
    queue = asyncio.Queue()
    loop = asyncio.get_running_loop()

    def reader():
        try:
            for raw in sys.stdin.buffer:
                line = raw.decode("utf-8", "replace").strip()
                if not line:
                    continue
                # action_result resolves the waiting RPC future directly;
                # queueing it behind the running handler would deadlock.
                if '"action_result"' in line:
                    try:
                        reply = json.loads(line)
                    except Exception:
                        reply = None
                    if reply is not None and \
                            reply.get("type") == "action_result":
                        loop.call_soon_threadsafe(_resolve_rpc, reply)
                        continue
                loop.call_soon_threadsafe(queue.put_nowait, line)
        except Exception:
            pass
        loop.call_soon_threadsafe(queue.put_nowait, None)

    import threading
    threading.Thread(target=reader, daemon=True).start()
    while True:
        line = await queue.get()
        if line is None:
            break
        try:
            req = json.loads(line)
        except Exception:
            _log("bad protocol line: %s" % line[:200])
            continue
        req_type = req.get("type")
        try:
            if req_type == "load_all":
                _send(await _load_all())
            elif req_type == "command":
                _send(await _handle_command(req))
            elif req_type == "atx_install":
                _send(await _handle_atx_install(req))
            elif req_type == "watcher":
                _send(await _handle_watcher(req))
            elif req_type == "event":
                _send(await _handle_event(req))
            elif req_type == "eval":
                _send(await _handle_eval(req))
            elif req_type == "set_prefix":
                _send(await _handle_set_prefix(req))
            elif req_type == "set_language":
                _send(await _handle_set_language(req))
            elif req_type == "inline":
                _send(await _handle_inline(req))
            elif req_type == "callback":
                _send(await _handle_callback(req))
            elif req_type == "chosen":
                _send(await _handle_chosen(req))
            elif req_type == "meta":
                _fp = _meta_fingerprint()
                if _fp and req.get("fp") == _fp:
                    _send({"type": "ready", "unchanged": True,
                           "meta_fp": _fp})
                    continue
                _commands = sorted(set(_STATE.commands)
                                   | set(_STATE.aliases)
                                   | {e["name"] for e in
                                      _STATE.regex_commands})
                _events = sorted({e["event_type"] for e in
                                  _STATE.event_handlers})
                _send(_meta_payload(
                    _commands, _events,
                    list(getattr(_STATE, "load_errors", [])
                         or [])))
            elif req_type == "ping":
                _send({"type": "result", "text": "pong", "html": "pong",
                       "results": ["pong"], "actions": []})
            elif req_type == "shutdown":
                break
            else:
                _log("unknown request type: %r" % req_type)
                _send(_empty_result())
        except Exception:
            _log("request %s failed:\n%s" % (req_type,
                                             traceback.format_exc()))
            if req_type == "load_all":
                _send({"type": "ready", "commands": [], "modules": [],
                       "errors": ["sidecar load_all crashed"]})
            else:
                _send(_empty_result())
    for task in _STATE.loop_tasks:
        task.cancel()
    # The stdin reader thread blocks interpreter shutdown; exit hard.
    os._exit(0)


if __name__ == "__main__":
    asyncio.run(_main())
