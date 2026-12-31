# ------------------------------------------------------------------
# log: ataraxiaException / TelegramLogsHandler / helpers
# ------------------------------------------------------------------

def _log_override_text(exception):
    if isinstance(exception, (TimeoutError, asyncio.TimeoutError)):
        return ("✈️ <b>You have problems with internet connection "
                "on your server.</b>")
    if isinstance(exception, ModuleNotFoundError):
        text = "".join(traceback.format_exception_only(
            type(exception), exception))
        return "📦 %s" % text.split(":", 1)[-1].strip()
    if type(exception).__name__ == "CoreOverwriteError":
        return "⚠️ %s" % exception
    if "TRANSLATION_TIMEOUT" in str(exception):
        return ("🕓 <b>Telegram translation service timed out. "
                "Please try again later.</b>")
    seconds = getattr(exception, "seconds", None)
    if type(exception).__name__ in ("FloodWaitError", "FloodWait") \
            and seconds is not None:
        return ("✋ <b>Bot is hitting limits and got %s seconds "
                "floodwait</b>" % seconds)
    return None


def _log_exception_class(name):
    class _FrameworkException:
        """Upstream log exception container (not an Exception
        subclass): message + full_stack + sysinfo, built via
        from_exc_info(*sys.exc_info())."""

        def __init__(self, message, full_stack, sysinfo=None):
            self.message = message
            self.full_stack = full_stack
            self.sysinfo = sysinfo
            self.debug_url = None

        @classmethod
        def from_exc_info(cls, exc_type, exc_value, tb, stack=None,
                          comment=None):
            full_traceback = "".join(traceback.format_exception(
                exc_type, exc_value, tb)).replace(
                    "Traceback (most recent call last):\n", "")
            line_regex = re.compile(
                r'  File "(.*?)", line ([0-9]+), in (.+)')

            def format_line(line):
                filename_, lineno_, name_ = \
                    line_regex.search(line).groups()
                return (
                    "👉 <code>%s:%s</code> <b>in</b> <code>%s</code>"
                    % (_screen_escape(filename_), lineno_,
                       _screen_escape(name_)))

            filename = lineno = func_name = None
            for line in reversed(full_traceback.splitlines()):
                match = line_regex.search(line)
                if match:
                    filename, lineno, func_name = match.groups()
                    break
            formatted = "\n".join(
                format_line(line) if line_regex.search(line)
                else "<code>%s</code>" % _screen_escape(line)
                for line in full_traceback.splitlines())
            message = _log_override_text(exc_value) or (
                "<b>🎯 Source:</b> <code>%s:%s</code><b> in</b> "
                "<code>%s</code>\n<b>❓ Error:</b> "
                "<pre><code class=\"language-python\">%s</code></pre>%s"
                % (_screen_escape(filename), lineno,
                   _screen_escape(func_name),
                   _screen_escape("".join(
                       traceback.format_exception_only(
                           exc_type, exc_value)).strip()),
                   ("\n💭 <b>Message:</b> <code>%s</code>"
                    % _screen_escape(comment)) if comment else ""))
            return cls(message=message, full_stack=formatted,
                       sysinfo=(exc_type, exc_value, tb))

    _FrameworkException.__name__ = name
    _FrameworkException.__qualname__ = name
    return _FrameworkException


def _log_getlines(filename, module_globals=None):
    import linecache
    try:
        if filename.startswith("<") and filename.endswith(">"):
            module = filename[1:-1].split(maxsplit=1)[-1]
            mod = sys.modules.get(module)
            loader = getattr(mod, "__loader__", None)
            if loader is not None and hasattr(loader, "get_source"):
                source = loader.get_source(module)
                if source:
                    return [line + "\n"
                            for line in source.splitlines()]
    except Exception:
        pass
    return linecache.getlines(filename, module_globals)


class _TelegramLogsHandler(logging.Handler):
    """Buffering log handler (upstream TelegramLogsHandler shape).
    RCUB has no TG log chat of its own, so records are buffered
    for dumps() and forwarded to target handlers; sender()/
    queue_poller() are honest no-ops."""

    def __init__(self, targets=(), capacity=7000):
        super().__init__(0)
        self.buffer = []
        self.handledbuffer = []
        self._queue = []
        self._mods = {}
        self.tg_buff = []
        self.force_send_all = False
        self.tg_level = 20
        self.ignore_common = False
        self.targets = tuple(targets or ())
        self.capacity = capacity
        self.lvl = logging.NOTSET
        self._task = None

    def emit(self, record):
        if not hasattr(record, "ataraxia_caller"):
            record.ataraxia_caller = None
        if not hasattr(record, "elys_caller"):
            record.elys_caller = None
        self.buffer.append(record)
        overflow = len(self.buffer) + len(self.handledbuffer) \
            - self.capacity
        if overflow > 0:
            del self.handledbuffer[:overflow]
            overflow = len(self.buffer) - self.capacity
            if overflow > 0:
                del self.buffer[:overflow]
        for target in self.targets:
            try:
                if record.levelno >= target.level:
                    target.handle(record)
            except Exception:
                pass

    def dumps(self, lvl=0, client_id=None):
        formatter = self.targets[0].formatter if self.targets \
            and self.targets[0].formatter else logging.Formatter(
                "%(levelname)s %(name)s: %(message)s")
        return [
            formatter.format(record)
            for record in (self.buffer + self.handledbuffer)
            if record.levelno >= lvl
            and (not getattr(record, "ataraxia_caller", None)
                 or client_id == record.ataraxia_caller)
        ]

    def install_tg_log(self, mod):
        self._mods[getattr(mod, "tg_id", None)] = mod

    def get_logid_by_client(self, client_id):
        return self._mods[client_id].logchat

    async def get_logs_topic_id_by_client(self, client_id):
        mod = self._mods[client_id]
        return await _UTILS_ATTRS["get_topic_id"](mod.db, "Logs")

    async def queue_poller(self):
        return None

    async def sender(self):
        self.tg_buff = []
        return None

    def setLevel(self, level):
        self.lvl = level
        super().setLevel(level)


def _log_init(logger_name):
    """Attach a TelegramLogsHandler to the framework logger only;
    upstream init() hijacks the root logger, which would fight
    the sidecar protocol streams."""
    logger = logging.getLogger(logger_name)
    for handler in logger.handlers:
        if isinstance(handler, _TelegramLogsHandler):
            return handler
    handler = _TelegramLogsHandler((), 7000)
    logger.addHandler(handler)
    return handler
