# Inline mixin units (heroku/hikka inline/*.py): upstream
# InlineManager is composed of these; modules import the classes
# for isinstance/subclassing. Methods delegate to the live
# _INLINE proxy (the same object self.inline uses).
class _InlineFormUnit(InlineUnit):
    async def form(self, *args, **kwargs):
        return await _INLINE.form(*args, **kwargs)


class _InlineGalleryUnit(InlineUnit):
    async def gallery(self, *args, **kwargs):
        return await _INLINE.gallery(*args, **kwargs)


class _InlineListUnit(InlineUnit):
    async def list(self, *args, **kwargs):
        return await _INLINE.list(*args, **kwargs)


class _InlineQueryGalleryUnit(InlineUnit):
    async def query_gallery(self, *args, **kwargs):
        return await _INLINE.query_gallery(*args, **kwargs)


class _InlineEventsUnit(InlineUnit):
    """inline.events.Events: bot update handler registration."""

    def register_bot_update_handler(self, handler, *args, **kwargs):
        register = getattr(_INLINE, "register_bot_update_handler",
                           None)
        if register is None:
            raise NotImplementedError(
                "inline.events: bot update handlers are not "
                "available in RCUB compat")
        return register(handler, *args, **kwargs)


class _InlineBotPMUnit(InlineUnit):
    """inline.bot_pm.BotPM: FSM state in bot PM."""

    def set_fsm_state(self, key, value=None, **kwargs):
        return _INLINE.set_fsm_state(key, value, **kwargs)

    def get_fsm_state(self, key, default=None):
        return _INLINE.get_fsm_state(key, default)


class _InlineTokenObtainmentUnit(InlineUnit):
    """inline.token_obtainment.TokenObtainment: obtaining an
    inline bot token is Rust-owned in RCUB."""

    async def obtain_token(self, *args, **kwargs):
        raise NotImplementedError(
            "inline token obtainment is owned by the RCUB "
            "kernel, not available to modules")


class _InlineUtilsUnit(InlineUnit):
    """inline.utils.Utils mixin surface."""

    generate_markup = staticmethod(
        lambda *a, **k: _INLINE.generate_markup(*a, **k))
    sanitise_text = staticmethod(
        lambda *a, **k: _INLINE.sanitise_text(*a, **k))
    build_pagination = staticmethod(
        lambda *a, **k: _INLINE.build_pagination(*a, **k))
    check_inline_security = staticmethod(
        lambda *a, **k: _INLINE.check_inline_security(*a, **k))


class _HikkaWeb:
    """web.core.Web: RCUB has no web UI server; the surface is
    the original stub (async no-ops, get_url -> None)."""

    def __init__(self, *args, **kwargs):
        self.args = args
        self.kwargs = kwargs

    async def add_loader(self, *args, **kwargs):
        return None

    async def start_if_ready(self, *args, **kwargs):
        return None

    async def stop(self, *args, **kwargs):
        return None

    async def get_url(self, proxy_pass=False, *args, **kwargs):
        return None


class _HikkaMainState:
    """main.heroku / main.hikka dummy state (original
    fake_package): ready Event (set: the sidecar is up), web
    stub, arguments, save_client_session."""

    def __init__(self):
        self.ready = asyncio.Event()
        self.ready.set()
        self.web = _HikkaWeb()
        self.arguments = types.SimpleNamespace(
            port=0, proxy_pass=False)
        self.api_token = None
        self.proxy = None
        self.conn = None

    async def save_client_session(self, *args, **kwargs):
        return None


async def _hh_fw_protect(*args, **kwargs):
    return None


async def _hh_restart(*args, **kwargs):
    # A real restart is Rust-owned; from compat this honestly
    # does nothing and reports False instead of pretending.
    return False


def _hh_patch_exceptions():
    """LoadError/CoreOverwriteError/CoreUnloadError/SelfUnload/
    SelfSuspend carry fields upstream (error_message/_error,
    module/command/type/target). Patched in place so shim
    `except SelfUnload` and module-raised instances stay the
    same class."""
    if getattr(LoadError, "_hh_patched", False):
        return
    LoadError._hh_patched = True

    def load_init(self, error_message="", *args, **kwargs):
        if args and not error_message:
            error_message = args[0]
        self.error_message = str(error_message or "")
        self._error = self.error_message
        Exception.__init__(self, self.error_message)

    LoadError.__init__ = load_init
    LoadError.__str__ = lambda self: getattr(
        self, "error_message", "") or Exception.__str__(self)

    def overwrite_init(self, module=None, command=None, *args,
                       **kwargs):
        if args and module is None:
            module = args[0]
        module = kwargs.get("module", module)
        command = kwargs.get("command", command)
        self.module = module
        self.command = command
        self.type = "command" if command else "module"
        self.target = command if command else module
        self.error_message = "%s %s will not be overwritten" % (
            "Command" if command else "Module", self.target)
        self._error = self.error_message
        Exception.__init__(self, self.error_message)

    CoreOverwriteError.__init__ = overwrite_init
    CoreOverwriteError.__str__ = lambda self: getattr(
        self, "error_message", "") or Exception.__str__(self)

    def unload_init(self, module="", *args, **kwargs):
        module = kwargs.get("module", module)
        self.module = module
        self.error_message = (
            "Module %s will not be unloaded, because it's core"
            % module)
        self._error = self.error_message
        Exception.__init__(self, self.error_message)

    CoreUnloadError.__init__ = unload_init
    CoreUnloadError.__str__ = lambda self: getattr(
        self, "error_message", "") or Exception.__str__(self)

    for cls in (SelfUnload, SelfSuspend):
        cls.__init__ = load_init
        cls.__str__ = LoadError.__str__


def _hh_geek_compat(code):
    """geek.compat(code): GeekTG -> Hikka import rewrites
    (original hikka_compat/geek.py, verbatim rules)."""
    return "\n".join(
        re.sub(
            r"^( *)from \.\.inline import (.+)$",
            r"\1from ..inline.types import \2",
            re.sub(
                r"^( *)from \.\.inline import rand[^,]*$",
                r"\1from ..utils import rand",
                re.sub(
                    r"^( *)from \.\.inline import rand, ?(.+)$",
                    r"\1from ..inline.types import \2\n"
                    r"\1from ..utils import rand",
                    re.sub(
                        r"^( *)from \.\.inline import (.+), ?rand[^,]*$",
                        r"\1from ..inline.types import \2\n"
                        r"\1from ..utils import rand",
                        re.sub(
                            r"^( *)from \.\.inline import (.+), ?rand, ?(.+)$",
                            r"\1from ..inline.types import \2, \3\n"
                            r"\1from ..utils import rand",
                            line.replace(
                                "GeekInlineQuery", "InlineQuery"
                            ).replace("self.inline._bot",
                                      "self.inline.bot"),
                            flags=re.M),
                        flags=re.M),
                    flags=re.M),
                flags=re.M),
            flags=re.M)
        for line in str(code).splitlines())


