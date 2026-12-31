# ---------------------------------------------------------------------------
# InfiniteLoop / Database / inline types / security / main /
# translations: in-place dual-mode patches
# ---------------------------------------------------------------------------

def _hh_patch_infinite_loop():
    """interval=0 normalizes to 0.1 (was 5.0), stop() returns an
    awaitable, and stop_clause is re-read every iteration (the
    shim set it True once and never checked it again, so
    db-set False never stopped the loop)."""
    if getattr(InfiniteLoop, "_hh_patched", False):
        return
    InfiniteLoop._hh_patched = True
    original_init = InfiniteLoop.__init__
    original_loop = InfiniteLoop.actual_loop

    def __init__(self, func, interval=5, autostart=False,
                 wait_before=False, stop_clause=None):
        original_init(self, func, interval, autostart,
                      wait_before, stop_clause)
        try:
            value = float(interval)
        except (TypeError, ValueError):
            value = 0.1
        self.interval = max(0.1, value)

    async def _wait_stopped(self, task):
        if task is not None:
            try:
                await task
            except (asyncio.CancelledError, Exception):
                pass
        return True

    def stop(self, *args, **kwargs):
        self.status = False
        task = self._task
        if task is not None:
            task.cancel()
            self._task = None
        try:
            asyncio.get_running_loop()
        except RuntimeError:
            return None
        return asyncio.ensure_future(self._wait_stopped(task))

    async def actual_loop(self, *args, **kwargs):
        if not isinstance(self._stop_clause, str) \
                or not self._stop_clause:
            return await original_loop(self, *args, **kwargs)
        while self.module_instance is None:
            await asyncio.sleep(0.1)
        try:
            self.module_instance.set(self._stop_clause, True)
        except Exception:
            pass
        self.status = True
        while self.status:
            try:
                if self.module_instance.get(
                        self._stop_clause) is False:
                    break
            except Exception:
                pass
            if self._wait_before:
                await asyncio.sleep(self.interval)
            try:
                await _maybe_await(self.func(
                    self.module_instance, *args, **kwargs))
            except asyncio.CancelledError:
                break
            except Exception:
                if type(sys.exc_info()[1]).__name__ == "StopLoop":
                    break
                import traceback as _tb
                _log("loop %s failed:\n%s" % (
                    getattr(self.func, "__name__", "?"),
                    _tb.format_exc()))
            if not self._wait_before:
                await asyncio.sleep(self.interval)
        self.status = False

    InfiniteLoop.__init__ = __init__
    InfiniteLoop._wait_stopped = _wait_stopped
    InfiniteLoop.stop = stop
    InfiniteLoop.actual_loop = actual_loop
    InfiniteLoop.MIN_INTERVAL = 0.1


class _TypedPointerList(PointerList):
    """pointer(item_type=NamedTuple): items read back as the
    NamedTuple, stored as dicts/lists."""

    def __init__(self, setter, initial, item_type):
        self._item_type = item_type
        super().__init__(setter, [self._convert(v)
                                  for v in (initial or [])])

    def _convert(self, value):
        if isinstance(value, self._item_type):
            return value
        try:
            if isinstance(value, dict):
                return self._item_type(**value)
            if isinstance(value, (list, tuple)):
                return self._item_type(*value)
        except Exception:
            pass
        return value

    def _save(self):
        stored = []
        for value in list(self):
            if hasattr(value, "_asdict"):
                stored.append(value._asdict())
            elif isinstance(value, tuple):
                stored.append(list(value))
            else:
                stored.append(value)
        self._setter(stored)

    def append(self, value):
        list.append(self, self._convert(value))
        self._save()

    def extend(self, values):
        list.extend(self, [self._convert(v) for v in values])
        self._save()

    def insert(self, index, value):
        list.insert(self, index, self._convert(value))
        self._save()

    def __setitem__(self, index, value):
        if isinstance(index, slice):
            value = [self._convert(v) for v in value]
        else:
            value = self._convert(value)
        list.__setitem__(self, index, value)
        self._save()


class _TypedPointerDict(PointerDict):
    def __init__(self, setter, initial, item_type):
        self._item_type = item_type
        super().__init__(setter, {
            key: self._convert(value)
            for key, value in (initial or {}).items()})

    def _convert(self, value):
        if isinstance(value, self._item_type):
            return value
        try:
            if isinstance(value, dict):
                return self._item_type(**value)
            if isinstance(value, (list, tuple)):
                return self._item_type(*value)
        except Exception:
            pass
        return value

    def _save(self):
        stored = {}
        for key, value in dict(self).items():
            if hasattr(value, "_asdict"):
                stored[key] = value._asdict()
            elif isinstance(value, tuple):
                stored[key] = list(value)
            else:
                stored[key] = value
        self._setter(stored)

    def __setitem__(self, key, value):
        dict.__setitem__(self, key, self._convert(value))
        self._save()


def _hh_patch_database():
    """Database/_ModuleDbProxy/Pointer*/_DbBucket surface:
    scalar pointer, item_type, delete/pointer one-arg overloads,
    clear/update/values/items/contains, bucket mutations that
    persist, PointerList.sort/reverse/imul, PointerDict
    popitem/ior, process_db_autofix/preload."""
    if getattr(Database, "_hh_patched", False):
        return
    Database._hh_patched = True
    unset = object()

    def pointer(self, owner, key, default=None, item_type=None):
        value = self.get(owner, key, unset)
        setter = lambda v: self.set(owner, key, v)
        if value is unset:
            value = default
        if isinstance(value, dict):
            if item_type is not None:
                return _TypedPointerDict(setter, value, item_type)
            return PointerDict(setter, value)
        if isinstance(value, list):
            if item_type is not None:
                return _TypedPointerList(setter, value, item_type)
            return PointerList(setter, value)
        if isinstance(default, dict):
            if item_type is not None:
                return _TypedPointerDict(setter, default,
                                         item_type)
            return PointerDict(setter, default)
        if isinstance(default, list):
            if item_type is not None:
                return _TypedPointerList(setter, default,
                                         item_type)
            return PointerList(setter, default)
        # Scalar stored/default: return the scalar itself (the
        # shim returned an empty PointerList, losing the value).
        return value

    def clear(self, owner=None):
        if owner is None:
            self._data["db"] = {}
        else:
            self._data["db"].pop(owner, None)
        self._save()
        return True

    def update(self, owner, data=None):
        if data is None and isinstance(owner, dict):
            for name, bucket in owner.items():
                if isinstance(bucket, dict):
                    self._data["db"].setdefault(name, {}).update(
                        _jsonable(bucket))
        elif isinstance(data, dict):
            self._data["db"].setdefault(owner, {}).update(
                _jsonable(data))
        self._save()
        return True

    def values(self):
        return [self[owner] for owner in self.keys()]

    def items(self):
        return [(owner, self[owner]) for owner in self.keys()]

    def __contains__(self, owner):
        return owner in self._data["db"]

    def __delitem__(self, owner):
        self.delete(owner)

    def process_db_autofix(self, db_data=None):
        return db_data if db_data is not None else True

    async def preload(self, module=None, *keys):
        return None

    Database.pointer = pointer
    Database.clear = clear
    Database.update = update
    Database.values = values
    Database.items = items
    Database.__contains__ = __contains__
    Database.__delitem__ = __delitem__
    Database.process_db_autofix = process_db_autofix
    Database.preload = preload

    def bucket_update(self, *args, **kwargs):
        data = {}
        for arg in args:
            data.update(dict(arg))
        data.update(kwargs)
        for key, value in data.items():
            self[key] = value

    def bucket_pop(self, key, default=None):
        if key in self:
            value = dict.pop(self, key)
            self._db.delete(self._owner, key)
            return value
        return default

    def bucket_popitem(self):
        key, value = dict.popitem(self)
        self._db.delete(self._owner, key)
        return key, value

    def bucket_clear(self):
        for key in list(self):
            del self[key]

    def bucket_setdefault(self, key, default=None):
        if key not in self:
            self[key] = default
        return dict.__getitem__(self, key)

    _DbBucket.update = bucket_update
    _DbBucket.pop = bucket_pop
    _DbBucket.popitem = bucket_popitem
    _DbBucket.clear = bucket_clear
    _DbBucket.setdefault = bucket_setdefault

    def list_sort(self, *args, **kwargs):
        list.sort(self, *args, **kwargs)
        self._save()

    def list_reverse(self):
        list.reverse(self)
        self._save()

    def list_imul(self, n):
        list.__imul__(self, n)
        self._save()
        return self

    PointerList.sort = list_sort
    PointerList.reverse = list_reverse
    PointerList.__imul__ = list_imul

    def dict_popitem(self):
        item = dict.popitem(self)
        self._save()
        return item

    def dict_ior(self, other):
        dict.update(self, other)
        self._save()
        return self

    PointerDict.popitem = dict_popitem
    PointerDict.__ior__ = dict_ior

    original_delete = _ModuleDbProxy.delete
    original_pointer = _ModuleDbProxy.pointer

    def proxy_delete(self, owner, key=None):
        # db.delete("mykey") is the scoped Hikka form; it used
        # to deny as a cross-module access to owner "mykey".
        if key is None and not self._is_own(owner):
            return _DB.delete(self.module_name, owner)
        return original_delete(self, owner, key)

    def proxy_pointer(self, owner, key=None, default=None,
                      item_type=None):
        # db.pointer("key", []) / db.pointer("key", {}, item_type)
        if key is None or not isinstance(key, str):
            return _DB.pointer(
                self.module_name, owner,
                key if key is not None else default, item_type)
        return original_pointer(self, owner, key, default,
                                item_type)

    def proxy_clear(self, owner=None):
        if owner is None or self._is_own(owner):
            return _DB.clear(self.module_name)
        self._check_write(owner)
        return _DB.clear(owner)

    def proxy_update(self, owner, data=None):
        if data is None and isinstance(owner, dict):
            return _DB.update(self.module_name, owner)
        if data is not None and not self._is_own(owner) \
                and isinstance(data, dict) \
                and str(owner).lower() not in \
                _SHARED_DB_READ_NAMESPACES:
            # db.update("key", {...}) scoped form is ambiguous
            # with cross-module; only own-name form writes.
            self._check_write(owner)
        return _DB.update(owner, data)

    def proxy_values(self):
        bucket = _DB.get(self.module_name) or {}
        return list(bucket.values()) \
            if isinstance(bucket, dict) else []

    def proxy_items(self):
        bucket = _DB.get(self.module_name) or {}
        return list(bucket.items()) \
            if isinstance(bucket, dict) else []

    def proxy_contains(self, key):
        bucket = _DB.get(self.module_name) or {}
        return isinstance(bucket, dict) and key in bucket

    def proxy_delitem(self, key):
        if self._is_own(key):
            return _DB.clear(self.module_name)
        return _DB.delete(self.module_name, key)

    def proxy_autofix(self, db_data=None):
        return db_data if db_data is not None else True

    async def proxy_preload(self, module=None, *keys):
        return None

    _ModuleDbProxy.delete = proxy_delete
    _ModuleDbProxy.pointer = proxy_pointer
    _ModuleDbProxy.clear = proxy_clear
    _ModuleDbProxy.update = proxy_update
    _ModuleDbProxy.values = proxy_values
    _ModuleDbProxy.items = proxy_items
    _ModuleDbProxy.__contains__ = proxy_contains
    _ModuleDbProxy.__delitem__ = proxy_delitem
    _ModuleDbProxy.process_db_autofix = proxy_autofix
    _ModuleDbProxy.preload = proxy_preload


