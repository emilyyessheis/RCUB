# ------------------------------------------------------------------
# client / dispatcher facades
# ------------------------------------------------------------------

def _client_classes():
    class Record(_typing.NamedTuple):
        value: _typing.Any
        ts: float
        expires: float

        def stale(self, now):
            return max(self.expires, self.ts + 3600) < now

    class CustomTelegramClient(type(_CLIENT)):
        """Construction returns the sidecar client singleton."""
        def __new__(cls, *args, **kwargs):
            return _CLIENT

    return Record, CustomTelegramClient


def _dispatcher_class():
    class CommandDispatcher:
        """Facade over the sidecar dispatcher state: security is
        the shared SecurityChecker (same object the client
        exposes), dispatch/handle_* delegate to allmodules."""

        def __init__(self, modules=None, client=None, db=None):
            self._modules = modules or _ALLMODULES
            self._client = client or _CLIENT
            self.client = self._client
            self._db = db or _DB
            dispatcher = getattr(self._client, "dispatcher", None)
            security = getattr(dispatcher, "security", None)
            self.security = security or SecurityChecker(
                self._client, self._db)
            self.check_security = self.security.check
            self.raw_handlers = []
            self._ratelimit_storage_user = {}
            self._ratelimit_storage_chat = {}

        async def handle_command(self, message, *args, **kwargs):
            dispatch = getattr(self._modules, "dispatch", None)
            if dispatch is None:
                raise NotImplementedError(
                    "dispatcher.handle_command is not implemented "
                    "in RCUB compat")
            return dispatch(message)

        async def handle_incoming(self, message, *args, **kwargs):
            return await self.handle_command(message, *args, **kwargs)

        async def handle_raw(self, event, *args, **kwargs):
            raise NotImplementedError(
                "dispatcher.handle_raw is not implemented in RCUB "
                "compat (raw updates go through @loader.raw_handler)")

    return CommandDispatcher


def _ataraxia_inline_manager_class():
    """ataraxia.inline.manager.InlineManager: construction returns
    the sidecar _InlineProxy singleton."""
    class InlineManager:
        def __new__(cls, *args, **kwargs):
            return _INLINE

    return InlineManager
