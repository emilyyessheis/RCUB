class _McubColors:
    RESET = "\033[0m"
    BLACK = "\033[30m"; RED = "\033[31m"; GREEN = "\033[32m"
    YELLOW = "\033[33m"; BLUE = "\033[34m"; PURPLE = "\033[35m"
    CYAN = "\033[36m"; WHITE = "\033[37m"
    BRIGHT_BLACK = "\033[90m"; BRIGHT_RED = "\033[91m"
    BRIGHT_GREEN = "\033[92m"; BRIGHT_YELLOW = "\033[93m"
    BRIGHT_BLUE = "\033[94m"; BRIGHT_PURPLE = "\033[95m"
    BRIGHT_CYAN = "\033[96m"; BRIGHT_WHITE = "\033[97m"
    BG_BLACK = "\033[40m"; BG_RED = "\033[41m"; BG_GREEN = "\033[42m"
    BG_YELLOW = "\033[43m"; BG_BLUE = "\033[44m"
    BG_PURPLE = "\033[45m"; BG_CYAN = "\033[46m"; BG_WHITE = "\033[47m"
    BOLD = "\033[1m"; DIM = "\033[2m"; ITALIC = "\033[3m"
    UNDERLINE = "\033[4m"; BLINK = "\033[5m"; REVERSE = "\033[7m"
    HIDDEN = "\033[8m"; STRIKETHROUGH = "\033[9m"
    RESET_BOLD = "\033[22m"


class _CaseInsensitiveDict(dict):
    def __init__(self, *args, **kwargs):
        self._lower_keys = {}
        super().__init__()
        self.update(*args, **kwargs)

    def __setitem__(self, key, value):
        actual = self._lower_keys.get(key.lower(), key)
        super().__setitem__(actual, value)
        self._lower_keys[key.lower()] = actual

    def __getitem__(self, key):
        return super().__getitem__(self._lower_keys[key.lower()])

    def __contains__(self, key):
        return isinstance(key, str) and key.lower() in self._lower_keys

    def get(self, key, default=None):
        actual = self._lower_keys.get(key.lower()) \
            if isinstance(key, str) else None
        return super().__getitem__(actual) if actual is not None \
            else default

    def __delitem__(self, key):
        actual = self._lower_keys.pop(key.lower())
        super().__delitem__(actual)

    def pop(self, key, *args):
        actual = self._lower_keys.pop(key.lower(), key)
        return super().pop(actual, *args)

    def setdefault(self, key, default=None):
        if key.lower() in self._lower_keys:
            return self[key]
        self[key] = default
        return default

    def update(self, *args, **kwargs):
        other = dict(*args, **kwargs)
        for key, value in other.items():
            self[key] = value


class _McubProfiler:
    """core.lib.utils.profiler.Profiler phase timer."""

    def __init__(self, enabled=True):
        self.enabled = enabled
        self._phases = {}
        self._stack = []
        self._start_time = time.monotonic()

    def begin(self, name):
        if not self.enabled:
            return
        self._stack.append(name)
        phase = self._phases.setdefault(
            name, {"wall": 0.0, "calls": 0, "_start": None})
        phase["_start"] = time.monotonic()
        phase["calls"] += 1

    def end(self, name=None):
        if not self.enabled or not self._stack:
            return
        name = name or self._stack[-1]
        if name in self._stack:
            self._stack.remove(name)
        phase = self._phases.get(name)
        if phase and phase["_start"] is not None:
            phase["wall"] += time.monotonic() - phase["_start"]
            phase["_start"] = None

    def phase(self, name):
        profiler = self

        class _Ctx:
            def __enter__(self):
                profiler.begin(name)
                return profiler

            def __exit__(self, *exc):
                profiler.end(name)
                return False

        return _Ctx()

    def dump(self):
        lines = ["%s: %.1f ms (%d calls)" % (
            name, phase["wall"] * 1000, phase["calls"])
            for name, phase in self._phases.items()]
        text = "\n".join(lines)
        print(text)
        return text

    def reset(self):
        self._phases.clear()
        self._stack.clear()
        self._start_time = time.monotonic()


_MCUB_PROFILER = _McubProfiler(enabled=False)


def _mcub_get_profiler():
    return _MCUB_PROFILER


def _mcub_enable_profiler():
    _MCUB_PROFILER.enabled = True


class _KeyPin:
    def __init__(self, sha256, fingerprint,
                 additional_fingerprints=()):
        self.sha256 = sha256
        self.fingerprint = fingerprint
        self.additional_fingerprints = tuple(additional_fingerprints)

    @property
    def fingerprints(self):
        return (self.fingerprint, *self.additional_fingerprints)


class _KeyCheck:
    def __init__(self, path, pin, actual_sha256=None,
                 actual_fingerprint=None, actual_fingerprints=(),
                 keys=(), problems=None):
        self.path = path
        self.pin = pin
        self.actual_sha256 = actual_sha256
        self.actual_fingerprint = actual_fingerprint
        self.actual_fingerprints = tuple(actual_fingerprints)
        self.keys = tuple(keys)
        self.problems = list(problems or [])

    @property
    def ok(self):
        return not self.problems


class _KeyIntegrityError(RuntimeError):
    def __init__(self, check):
        self.check = check
        super().__init__(
            "%s: integrity check failed (%s)" % (
                os.path.basename(str(check.path)),
                "; ".join(check.problems)))


def _mcub_ssh_fingerprint(key_line):
    import base64 as _b64
    parts = str(key_line).split()
    if len(parts) < 2:
        raise ValueError("not an OpenSSH public key line")
    try:
        raw = _b64.b64decode(parts[1], validate=True)
    except Exception as exc:
        raise ValueError("invalid OpenSSH key data") from exc
    digest = _hashlib.sha256(raw).digest()
    return "SHA256:" + _b64.b64encode(digest).decode().rstrip("=")


def _mcub_parse_open_ssh_keys(text):
    keys = []
    for line in str(text).splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        try:
            _mcub_ssh_fingerprint(line)
        except ValueError:
            continue
        keys.append(line)
    return keys


def _mcub_default_key_path():
    return os.path.join(os.getcwd(), "mcub.pub")


def _mcub_check_key(path=None, pin=None):
    path = path or _mcub_default_key_path()
    check = _KeyCheck(path, pin)
    try:
        with open(path, "rb") as fh:
            data = fh.read(8192)
    except OSError as exc:
        check.problems.append("cannot read key file: %s" % exc)
        return check
    check.actual_sha256 = _hashlib.sha256(data).hexdigest()
    check.keys = tuple(_mcub_parse_open_ssh_keys(
        data.decode("utf-8", "replace")))
    fingerprints = []
    for key in check.keys:
        try:
            fingerprints.append(_mcub_ssh_fingerprint(key))
        except ValueError:
            pass
    check.actual_fingerprints = tuple(fingerprints)
    check.actual_fingerprint = fingerprints[0] if fingerprints else None
    if pin is not None:
        if getattr(pin, "sha256", None) and \
                pin.sha256 != check.actual_sha256:
            check.problems.append("sha256 mismatch")
        if getattr(pin, "fingerprints", ()) and not (
                set(pin.fingerprints) & set(fingerprints)):
            check.problems.append("fingerprint mismatch")
    return check


def _mcub_verify_key(path=None, pin=None):
    check = _mcub_check_key(path, pin)
    if not check.ok:
        raise _KeyIntegrityError(check)
    return check


def _mcub_mask_sensitive_data(text):
    text = re.sub(r"(?i)(api_hash|password|token|secret)"
                  r"(\s*[:=]\s*)\S+", r"\1\2***", str(text))
    text = re.sub(r"\b\d{9,}\b", "***", text)
    return text


def _mcub_strip_html(text):
    return _html_mod.unescape(re.sub(r"<[^>]+>", "", str(text)))


def _mcub_override_text(exception):
    return None


def _mcub_setup_logging():
    import logging as _logging
    return _logging.getLogger("mcub")


def _mcub_setup_telegram_logging(*args, **kwargs):
    return None


class _McubKernelLogger:
    """core.lib.utils.logger.KernelLogger thin wrapper."""

    def __init__(self, name="mcub"):
        import logging as _logging
        self._logger = _logging.getLogger(name)

    def __getattr__(self, name):
        return getattr(self._logger, name)


class _McubErrorFormatter:
    def format(self, record):
        return _mcub_mask_sensitive_data(
            record.getMessage() if hasattr(record, "getMessage")
            else str(record))


def _mcub_flush_log_queue():
    return 0


async def _mcub_edit_with_send_fallback(event, text, **kwargs):
    try:
        return await event.edit(text, **kwargs)
    except Exception:
        return await event.respond(text, **kwargs)


def _mcub_make_simple_event(kernel, msg, text, chat_id):
    return msg


async def _mcub_run_and_capture(kernel, ev, depth=0):
    return None


def _mcub_purge_caches_full(kernel=None, level=1):
    try:
        clear_langpacks_cache()
    except Exception:
        pass
    return {"level": level, "purged": ["langpacks"]}


# --- mcub_utils pure submodules --------------------------------
def _mcub_is_termux():
    return "com.termux" in os.environ.get("PREFIX", "") or \
        os.path.isdir("/data/data/com.termux")


def _mcub_get_platform():
    if _mcub_is_termux():
        return "termux"
    return _platform_mod.system().lower() or "unknown"


def _mcub_get_platform_name():
    return {"termux": "Termux (Android)", "linux": "Linux",
            "windows": "Windows", "darwin": "macOS"}.get(
                _mcub_get_platform(), _platform_mod.system())


class _PlatformDetector:
    @staticmethod
    def detect():
        return _mcub_get_platform()

    @staticmethod
    def is_termux():
        return _mcub_is_termux()

    @staticmethod
    def is_wsl():
        return "microsoft" in _platform_mod.release().lower()

    @staticmethod
    def name():
        return _mcub_get_platform_name()


def _mcub_parse_html(text):
    """mcub_utils html_parser.parse_html: (plain_text, entities)
    for the common Telegram HTML subset."""
    entities = []
    plain = []
    pos = 0
    stack = []
    tag_map = {"b": "bold", "strong": "bold", "i": "italic",
               "em": "italic", "u": "underline", "s": "strike",
               "code": "code", "pre": "pre"}
    for match in re.finditer(r"<(/?)([a-zA-Z][\w-]*)([^>]*)>|([^<]+)",
                             str(text)):
        closing, tag, _attrs, chunk = match.groups()
        if chunk is not None:
            chunk = _html_mod.unescape(chunk)
            plain.append(chunk)
            pos += len(chunk)
            continue
        tag = tag.lower()
        if tag == "br":
            plain.append("\n")
            pos += 1
            continue
        if tag not in tag_map and tag != "a":
            continue
        if closing:
            for i in range(len(stack) - 1, -1, -1):
                if stack[i][0] == tag:
                    _t, start, url = stack.pop(i)
                    entity = {"type": tag_map.get(tag, "text_link"),
                              "offset": start,
                              "length": pos - start}
                    if url:
                        entity["url"] = url
                    if entity["length"] > 0:
                        entities.append(entity)
                    break
        else:
            url = None
            if tag == "a":
                href = re.search(r'href="([^"]+)"', _attrs or "")
                url = href.group(1) if href else None
            stack.append((tag, pos, url))
    return "".join(plain), entities


def _mcub_telegram_to_html(text, entities=None):
    if not entities:
        return _html_mod.escape(str(text))
    return str(text)


def _mcub_emoji_parser(text):
    return re.sub(
        r'<tg-emoji emoji-id="(\d+)">(.*?)</tg-emoji>',
        r'<emoji document_id=\1>\2</emoji>', str(text))


async def _mcub_send_with_html(client, chat_id, text, **kwargs):
    return await client.send_message(chat_id, text, **kwargs)


async def _mcub_edit_with_html(message, text, **kwargs):
    return await message.edit(text, **kwargs)


async def _mcub_reply_with_html(message, text, **kwargs):
    return await message.reply(text, **kwargs)


async def _mcub_send_file_with_html(client, chat_id, file,
                                    caption=None, **kwargs):
    return await client.send_file(
        chat_id, file, caption=caption, **kwargs)


# custom placeholders registry (mcub_utils)
_MCUB_PLACEHOLDERS = {}


def _mcub_register_placeholder(name, value, scope=None):
    _MCUB_PLACEHOLDERS[(scope, name)] = value
    return value


def _mcub_register_decorated_placeholders(obj, scope=None):
    count = 0
    for name in dir(obj):
        value = getattr(obj, name)
        if getattr(value, "__placeholder__", False):
            _mcub_register_placeholder(name, value, scope)
            count += 1
    return count


def _mcub_unregister_scope(scope):
    keys = [k for k in _MCUB_PLACEHOLDERS if k[0] == scope]
    for key in keys:
        _MCUB_PLACEHOLDERS.pop(key, None)
    return len(keys)


def _mcub_resolve_placeholders(text, scope=None, **extra):
    def _sub(match):
        name = match.group(1)
        value = extra.get(name, _MCUB_PLACEHOLDERS.get(
            (scope, name), _MCUB_PLACEHOLDERS.get((None, name))))
        if value is None:
            return match.group(0)
        return str(value() if callable(value) else value)

    return re.sub(r"\{([A-Za-z_][\w.]*)\}", _sub, str(text))


def _mcub_get_mcub_dir():
    return os.getcwd()


def _mcub_get_sessions_dir():
    return os.path.join(os.getcwd(), "sessions")


def _mcub_get_db_path():
    return os.path.join(os.getcwd(), ".rcub_db.json")


def _mcub_session_exists(name=None):
    base = _mcub_get_sessions_dir()
    if name:
        return os.path.exists(os.path.join(base, name))
    return os.path.isdir(base) and bool(os.listdir(base))


def _mcub_ensure_locked_after_write(path):
    try:
        os.chmod(path, 0o600)
    except Exception:
        pass
    return path


def _mcub_migrate_sessions_and_db(*args, **kwargs):
    return False


def _mcub_safe_extract_archive(archive, dest):
    import tarfile as _tarfile
    dest = os.path.abspath(dest)
    with _tarfile.open(archive) as tar:
        for member in tar.getmembers():
            target = os.path.abspath(os.path.join(dest, member.name))
            if not target.startswith(dest + os.sep) and \
                    target != dest:
                raise ValueError(
                    "unsafe path in archive: %s" % member.name)
        tar.extractall(dest)
    return dest


def _mcub_safe_extract_zip(archive, dest):
    import zipfile as _zipfile
    dest = os.path.abspath(dest)
    with _zipfile.ZipFile(archive) as zf:
        for name in zf.namelist():
            target = os.path.abspath(os.path.join(dest, name))
            if not target.startswith(dest + os.sep) and \
                    target != dest:
                raise ValueError("unsafe path in zip: %s" % name)
        zf.extractall(dest)
    return dest


def _mcub_read_restart_context(*args, **kwargs):
    for name in (".rcub_restart.json", "restart_context.json"):
        path = os.path.join(os.getcwd(), name)
        try:
            with open(path) as fh:
                return json.load(fh)
        except Exception:
            continue
    return None


def _mcub_restart_kernel_honest(*args, **kwargs):
    raise NotImplementedError(
        "mcub_utils.utils.restart.restart_kernel: restart is "
        "owned by the RCUB kernel (use .restart)")


def _mcub_git_verify_honest(*args, **kwargs):
    raise NotImplementedError(
        "mcub_utils.utils.git_verify: update signature "
        "verification is owned by the RCUB kernel")


class _PipelineParser:
    """mcub_utils arg_parser.PipelineParser: split a command
    pipeline on unquoted '|' into argument lists."""

    def __init__(self, text=""):
        self.text = text

    def parse(self, text=None):
        import shlex as _shlex
        text = self.text if text is None else text
        parts, buf, quote = [], [], None
        for char in str(text):
            if quote:
                buf.append(char)
                if char == quote:
                    quote = None
            elif char in "\"'":
                quote = char
                buf.append(char)
            elif char == "|":
                parts.append("".join(buf).strip())
                buf = []
            else:
                buf.append(char)
        if buf:
            parts.append("".join(buf).strip())
        return [_shlex.split(part) for part in parts if part]


def _mcub_tg_emoji_to_link(text):
    return re.sub(
        r'<tg-emoji emoji-id="(\d+)">(.*?)</tg-emoji>',
        r'<a href="tg://emoji?id=\1">\2</a>', str(text))


def _mcub_downgrade_tg_emoji(text):
    return re.sub(
        r'<tg-emoji emoji-id="\d+">(.*?)</tg-emoji>', r"\1",
        str(text))


def _mcub_account_has_premium(*args, **kwargs):
    return False


# --- hikka_compat tree over live hikka objects -----------------
def _mcub_is_hikka_module(source_code):
    return bool(re.search(
        r"from\s+(?:hikka|heroku|ftg)\b|import\s+(?:hikka|heroku)\b"
        r"|class\s+\w+\(loader\.Module\)", str(source_code)))


def _mcub_detect_module_type(source_code):
    if _mcub_is_hikka_module(source_code):
        return "hikka"
    if "ModuleBase" in str(source_code):
        return "mcub"
    return "unknown"


def _mcub_load_hikka_honest(*args, **kwargs):
    raise NotImplementedError(
        "core.lib.loader.hikka_compat load/unload: module "
        "lifecycle is owned by the RCUB kernel loader")


def _mcub_parse_pip_requirements(source_code):
    reqs = []
    for line in str(source_code).splitlines():
        match = re.match(r"#\s*requires:\s*(.+)", line.strip(),
                         re.IGNORECASE)
        if match:
            reqs.extend(match.group(1).replace(",", " ").split())
    return reqs


def _mcub_is_safe_pip_requirement(value):
    return bool(re.match(
        r"^[A-Za-z0-9_.\-]+(\[[A-Za-z0-9_,.\-]+\])?"
        r"([<>=!~]=?[^;\s]+)?$", str(value).strip()))


def _mcub_watcher_passes_filters(event, tags, kernel=None):
    if not tags:
        return True
    checks = {
        "out": lambda: getattr(event, "out", True),
        "in": lambda: not getattr(event, "out", True),
        "only_messages": lambda: bool(getattr(event, "message", True)),
        "no_media": lambda: not getattr(event, "media", False),
        "only_media": lambda: bool(getattr(event, "media", False)),
        "only_pm": lambda: bool(getattr(event, "is_private", False)),
        "no_pm": lambda: not getattr(event, "is_private", False),
        "only_groups": lambda: bool(getattr(event, "is_group", False)),
        "only_channels": lambda: bool(
            getattr(event, "is_channel", False)),
    }
    for tag, wanted in (tags or {}).items():
        check = checks.get(tag)
        if check is not None and wanted and not check():
            return False
    return True
