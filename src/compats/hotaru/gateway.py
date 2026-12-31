class _TgGateway:
    """ctx.tg: every method requires the mt capability;
    download destinations are confined to the module folder;
    raw MTProto call() is honestly unavailable (no channel in
    the loader for arbitrary MTProto functions)."""
    def __init__(self, ctx):
        self._ctx = ctx
        self._owner = ctx._owner
        self._caps = ctx.capabilities

    def _require(self):
        if "mt" not in self._caps:
            raise PermissionError("нужна capability mt")

    async def send_message(self, chat_id: int, text: str, **kwargs):
        self._require()
        return await self._owner.client.send_message(
            chat_id, text, **kwargs)

    async def get_entity(self, peer):
        self._require()
        return await self._owner.client.get_entity(peer)

    async def get_messages(self, peer, **kwargs):
        self._require()
        return await self._owner.client.get_messages(peer, **kwargs)

    async def get_me(self):
        self._require()
        return await self._owner.client.get_me()

    async def edit_message(self, peer, message_id, text, **kwargs):
        self._require()
        return await self._owner.client.edit_message(
            peer, message_id, text, **kwargs)

    async def delete_messages(self, peer, message_ids, **kwargs):
        self._require()
        return await self._owner.client.delete_messages(
            peer, message_ids, **kwargs)

    async def send_file(self, peer, file, **kwargs):
        self._require()
        if isinstance(file, (str, os.PathLike)) \
                and Path(str(file)).is_file():
            resolved = Path(str(file)).resolve()
            if self._ctx.module_dir.resolve() not in resolved.parents:
                raise PermissionError(
                    "tg.send_file: локальный файл вне папки модуля")
            file = str(resolved)
        return await self._owner.client.send_file(peer, file, **kwargs)

    async def download_file(self, ref=None, destination=None, **kwargs):
        self._require()
        if isinstance(ref, Attachment):
            msg = ref.message
        elif isinstance(ref, dict):
            chat_id = ref.get("chat_id") or kwargs.get("chat_id")
            mid = ref.get("id") or ref.get("message_id")
            msg = await self._owner.client.get_messages(
                chat_id, ids=int(mid))
        elif isinstance(ref, int):
            msg = await self._owner.client.get_messages(
                kwargs.get("chat_id"), ids=int(ref))
        else:
            msg = ref
        data = await _download_message_bytes(msg)
        if destination is None or destination is bytes:
            return data
        if hasattr(destination, "write"):
            destination.write(data)
            return destination
        name = getattr(getattr(msg, "file", None), "name", None) \
            or "file.bin"
        path = self._ctx._confine_dest(destination, name)
        path.write_bytes(data)
        return str(path)

    download_media = download_file

    async def call(self, method: str, kwargs: dict | None = None):
        self._require()
        lowered = str(method).lower()
        if lowered.startswith(("auth.", "phone.", "payments.",
                               "wallet.")) or "secret" in lowered:
            raise PermissionError("метод запрещён политикой Hotaru")
        raise RuntimeError(
            "raw MTProto ctx.tg.call(%s) в RCUB недоступен: у "
            "loader нет канала произвольных MTProto-функций "
            "(upstream cap mt идёт через relay с blocklist). "
            "Доступны ctx.tg.send_message/edit_message/"
            "delete_messages/get_messages/get_entity/get_me/"
            "send_file/download_file и ctx.cap('fetch', ...)"
            % method)
