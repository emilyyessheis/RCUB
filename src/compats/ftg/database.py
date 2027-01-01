# FTG database: database.frontend.Database / backend /
# local_backend + self.db.get(owner, key, default) /
# self.db.set(owner, key, value).
#
# Upstream frontend.Database is a dict flushed (debounced) to a
# cloud/local backend; set() returns an awaitable future.
# Here the backend is the sidecar _DB when present (kernel
# persistence, per-module proxy isolation stays intact for
# self.db), otherwise an in-memory store. PointerList/Dict
# reuse the sidecar classes when available.


class _FTGNotifyingFuture(asyncio.Future):
    """database.frontend.NotifyingFuture: on_await callback
    fires when someone actually awaits the flush."""

    def __init__(self, *args, **kwargs):
        self._ftg_on_await = kwargs.pop("on_await", None)
        super().__init__(*args, **kwargs)

    def __await__(self):
        if callable(self._ftg_on_await):
            self._ftg_on_await()
        return super().__await__()


_ftg_pointer_list_base = _ftg_g("PointerList") or list
_ftg_pointer_dict_base = _ftg_g("PointerDict") or dict


class _FTGPointerList(_ftg_pointer_list_base):
    """List that saves through a callback on mutation."""

    def __init__(self, save=None, data=None, *args, **kwargs):
        self._ftg_save = save if callable(save) else None
        initial = data
        if initial is None and args:
            initial = args[0]
        try:
            super().__init__(self._ftg_save, initial or [])
        except TypeError:
            list.__init__(self, initial or [])

    def _ftg_flush(self):
        if self._ftg_save is not None:
            try:
                self._ftg_save(list(self))
            except TypeError:
                self._ftg_save()

    if _ftg_pointer_list_base is list:
        def append(self, item):
            list.append(self, item)
            self._ftg_flush()

        def extend(self, items):
            list.extend(self, items)
            self._ftg_flush()

        def insert(self, index, item):
            list.insert(self, index, item)
            self._ftg_flush()

        def remove(self, item):
            list.remove(self, item)
            self._ftg_flush()

        def pop(self, index=-1):
            value = list.pop(self, index)
            self._ftg_flush()
            return value

        def clear(self):
            list.clear(self)
            self._ftg_flush()

        def __setitem__(self, index, value):
            list.__setitem__(self, index, value)
            self._ftg_flush()

        def __delitem__(self, index):
            list.__delitem__(self, index)
            self._ftg_flush()


class _FTGPointerDict(_ftg_pointer_dict_base):
    """Dict that saves through a callback on mutation."""

    def __init__(self, save=None, data=None, *args, **kwargs):
        self._ftg_save = save if callable(save) else None
        initial = data
        if initial is None and args:
            initial = args[0]
        try:
            super().__init__(self._ftg_save, initial or {})
        except TypeError:
            dict.__init__(self, initial or {})

    def _ftg_flush(self):
        if self._ftg_save is not None:
            try:
                self._ftg_save(dict(self))
            except TypeError:
                self._ftg_save()

    if _ftg_pointer_dict_base is dict:
        def __setitem__(self, key, value):
            dict.__setitem__(self, key, value)
            self._ftg_flush()

        def __delitem__(self, key):
            dict.__delitem__(self, key)
            self._ftg_flush()

        def update(self, *args, **kwargs):
            dict.update(self, *args, **kwargs)
            self._ftg_flush()

        def pop(self, key, *args):
            value = dict.pop(self, key, *args)
            self._ftg_flush()
            return value

        def clear(self):
            dict.clear(self)
            self._ftg_flush()

        def setdefault(self, key, default=None):
            if key not in self:
                dict.__setitem__(self, key, default)
                self._ftg_flush()
            return dict.__getitem__(self, key)


class _FTGDatabase(dict):
    """database.frontend.Database(backend=None, noop=False).

    backend may be: None (sidecar _DB / in-memory), a sidecar
    Database/_ModuleDbProxy-like object (get/set owner,key), or
    an upstream-style backend with do_download/do_upload."""

    _ftg_memory = {}

    def __init__(self, backend=None, noop=False):
        dict.__init__(self)
        self._noop = bool(noop)
        self._backend = backend
        self._loading = False
        self._pending = None
        self._sync_future = None
        if backend is None and not self._noop:
            self._backend = _ftg_g("_DB")
        if self._backend is None:
            # Standalone: shared in-memory store so separate
            # Database() facades see each other's writes.
            self._ftg_store = _FTGDatabase._ftg_memory
        else:
            self._ftg_store = None

    def __repr__(self):
        return object.__repr__(self)

    # -- backend plumbing -------------------------------------
    def _ftg_backend_get(self, owner, key, default=None):
        backend = self._backend
        if backend is None:
            return self._ftg_store.get(owner, {}).get(
                key, default)
        try:
            return backend.get(owner, key, default)
        except TypeError:
            try:
                return backend.get(owner, key)
            except Exception:
                return default

    def _ftg_backend_set(self, owner, key, value):
        backend = self._backend
        if backend is None:
            self._ftg_store.setdefault(owner, {})[key] = value
            return
        backend.set(owner, key, value)

    async def init(self, *args, **kwargs):
        backend = self._backend
        if backend is not None and hasattr(backend, "init"):
            try:
                await _ftg_maybe_await(
                    _ftg_call_with_arity(
                        backend.init, self.reload))
            except Exception as exc:
                _ftg_log("ftg database init failed: %s" % exc)
        if backend is not None and hasattr(
                backend, "do_download"):
            try:
                raw = await _ftg_maybe_await(
                    backend.do_download())
                if raw:
                    self.update(json.loads(raw))
            except Exception:
                pass
        self._loading = False
        return self

    def save(self):
        """Upstream: debounced flush, returns awaitable future.
        Sidecar _DB persists synchronously, so the future is
        already resolved; awaiting it is still valid."""
        if self._sync_future is None or \
                self._sync_future.done():
            try:
                loop = asyncio.get_running_loop()
            except RuntimeError:
                loop = asyncio.new_event_loop()
            self._sync_future = _FTGNotifyingFuture(loop=loop)
            backend = self._backend
            if backend is not None and hasattr(backend, "save"):
                try:
                    backend.save()
                except Exception:
                    pass
            if not self._sync_future.done():
                self._sync_future.set_result(True)
        return self._sync_future

    # -- upstream frontend surface ----------------------------
    def get(self, owner, key=None, default=None):
        if key is None:
            # dict-style get(owner) for module buckets.
            bucket = self._ftg_backend_get(owner, None, None) \
                if self._backend is not None else \
                self._ftg_store.get(owner)
            return bucket if bucket is not None else default
        return self._ftg_backend_get(owner, key, default)

    def set(self, owner, key, value=None):
        if not self._noop:
            self._ftg_backend_set(owner, key, value)
            dict.setdefault(self, owner, {})[key] = value
        return self.save()

    def delete(self, owner, key=None):
        backend = self._backend
        if backend is not None and hasattr(backend, "delete"):
            try:
                return backend.delete(owner, key)
            except Exception:
                pass
        if self._ftg_store is not None:
            bucket = self._ftg_store.get(owner, {})
            if key is None:
                self._ftg_store.pop(owner, None)
            else:
                bucket.pop(key, None)
        if key is None:
            dict.pop(self, owner, None)
        elif owner in self:
            self[owner].pop(key, None)
        return True

    def pointer(self, owner, key, default=None, item_type=None):
        backend = self._backend
        if backend is not None and hasattr(backend, "pointer"):
            try:
                return backend.pointer(
                    owner, key, default, item_type)
            except TypeError:
                return backend.pointer(owner, key, default)
        value = self.get(owner, key, default)
        if isinstance(value, list):
            return _FTGPointerList(
                lambda data: self.set(owner, key, data), value)
        if isinstance(value, dict):
            return _FTGPointerDict(
                lambda data: self.set(owner, key, data), value)
        return value

    async def reload(self, event=None):
        backend = self._backend
        if backend is not None and hasattr(
                backend, "do_download"):
            raw = await _ftg_maybe_await(backend.do_download())
            if raw:
                dict.clear(self)
                self.update(json.loads(raw))
        return self

    async def store_asset(self, message, *args, **kwargs):
        backend = self._backend
        if backend is not None and hasattr(
                backend, "store_asset"):
            return await _ftg_maybe_await(
                backend.store_asset(message, *args, **kwargs))
        raise NotImplementedError(
            "ftg database.store_asset: no asset channel in "
            "this runtime")

    async def fetch_asset(self, asset_id, *args, **kwargs):
        backend = self._backend
        if backend is not None and hasattr(
                backend, "fetch_asset"):
            return await _ftg_maybe_await(
                backend.fetch_asset(asset_id, *args, **kwargs))
        return None

    def keys(self):
        backend = self._backend
        if backend is not None and hasattr(backend, "keys"):
            try:
                return list(backend.keys())
            except Exception:
                pass
        if self._ftg_store is not None:
            return list(self._ftg_store)
        return list(dict.keys(self))

    def __contains__(self, owner):
        return owner in self.keys()

    def __getitem__(self, owner):
        bucket = self.get(owner)
        if bucket is None:
            raise KeyError(owner)
        return bucket

    # Later-FTG async forms.
    async def db_get(self, module, key, default=None):
        return self.get(module, key, default)

    async def db_set(self, module, key, value):
        self.set(module, key, value)
        return True

    async def db_delete(self, module, key):
        return self.delete(module, key)

    async_get = db_get
    async_set = db_set


class _FTGLocalBackend:
    """database.local_backend.LocalBackend(client): JSON file
    backend. Path defaults next to the sidecar db."""

    def __init__(self, client=None, filename=None):
        self._client = client
        self._filename = filename
        self._file = None
        self._lock = asyncio.Lock()

    async def init(self, trigger_refresh=None):
        if not self._filename:
            db_path = _ftg_g("_DB_PATH") or ".rcub_db.json"
            base = os.path.dirname(os.path.abspath(db_path))
            self._filename = os.path.join(
                base, "ftg-database.json")
        if not os.path.exists(self._filename):
            with open(self._filename, "w",
                      encoding="utf-8") as handle:
                json.dump({}, handle)
        return self

    async def do_download(self):
        if not self._filename:
            await self.init()
        async with self._lock:
            with open(self._filename, encoding="utf-8") as handle:
                return handle.read()

    async def do_upload(self, data):
        if not self._filename:
            await self.init()
        async with self._lock:
            with open(self._filename, "w",
                      encoding="utf-8") as handle:
                handle.write(data if isinstance(data, str)
                             else json.dumps(data))
        return True

    async def store_asset(self, message):
        return None

    async def fetch_asset(self, asset_id):
        return None


class _FTGCloudBackend:
    """database.backend.CloudBackend(client): upstream stored
    the db in a private channel. RCUB persistence is kernel
    owned, so this delegates to the sidecar _DB asset/content
    channel when present and is honest otherwise."""

    def __init__(self, client=None):
        self._client = client
        self._me = None
        self.db = None
        self._assets = None
        self._callback = None

    async def init(self, trigger_refresh=None):
        self._callback = trigger_refresh
        if self._client is not None and hasattr(
                self._client, "get_me"):
            try:
                self._me = await _ftg_maybe_await(
                    self._client.get_me())
            except Exception:
                self._me = None
        return self

    async def do_download(self):
        backend = _ftg_g("_DB")
        if backend is None:
            return None
        data = {}
        try:
            for owner in backend.keys():
                bucket = backend.get(owner)
                if isinstance(bucket, dict):
                    data[owner] = bucket
        except Exception:
            return None
        return json.dumps(data)

    async def do_upload(self, data):
        backend = _ftg_g("_DB")
        if backend is None:
            raise NotImplementedError(
                "ftg CloudBackend.do_upload: no sidecar db in "
                "this runtime")
        parsed = json.loads(data) if isinstance(data, str) \
            else dict(data or {})
        for owner, bucket in parsed.items():
            if isinstance(bucket, dict):
                for key, value in bucket.items():
                    backend.set(owner, key, value)
        return True

    async def store_asset(self, message):
        backend = _ftg_g("_DB")
        if backend is not None and hasattr(
                backend, "store_asset"):
            return await _ftg_maybe_await(
                backend.store_asset(message))
        raise NotImplementedError(
            "ftg CloudBackend.store_asset: no asset channel")

    async def fetch_asset(self, asset_id):
        backend = _ftg_g("_DB")
        if backend is not None and hasattr(
                backend, "fetch_asset"):
            return await _ftg_maybe_await(
                backend.fetch_asset(asset_id))
        return None


def _ftg_database_attrs():
    attrs = {
        "Database": _FTGDatabase,
        "NotifyingFuture": _FTGNotifyingFuture,
        "PointerList": _FTGPointerList,
        "PointerDict": _FTGPointerDict,
        "CloudBackend": _FTGCloudBackend,
        "LocalBackend": _FTGLocalBackend,
        "logger": _ftg_logger("database"),
    }
    for name in ("NoAssetsChannel", "NoContentChannel"):
        value = _ftg_g(name)
        if value is not None:
            attrs[name] = value
    return attrs
