# Elys dispatcher facade.

def _dispatcher_class():
    class CommandDispatcher:
        """Facade: security is the shared SecurityChecker (same
        object client.dispatcher exposes)."""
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
                    "elys.dispatcher.handle_command is not "
                    "implemented in RCUB compat")
            return dispatch(message)

        async def handle_incoming(self, message, *args, **kwargs):
            return await self.handle_command(message, *args, **kwargs)

        async def handle_raw(self, event, *args, **kwargs):
            raise NotImplementedError(
                "elys.dispatcher.handle_raw is not implemented in "
                "RCUB compat (use @loader.raw_handler)")

    return CommandDispatcher
