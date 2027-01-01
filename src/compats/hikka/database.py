# ---------------------------------------------------------------------------
# InfiniteLoop / Database / inline types / security / main /
# translations: in-place dual-mode patches
# ---------------------------------------------------------------------------

def _hh_patch_infinite_loop():
    """interval=0 normalizes to 0.1 (was 5.0), stop() returns an
    awaitable, stop_clause is re-read every iteration, and
    restart/double-stop/immediate-cancel are race-free: each
    start bumps a generation, so a cancelled old task finishing
    late cannot flip status=False under the new loop (restart
    used to kill itself) or clear the new task handle."""
    if getattr(InfiniteLoop, "_hh_patched", False):
        return
    InfiniteLoop._hh_patched = True
    original_init = InfiniteLoop.__init__

    def __init__(self, func, interval=5, autostart=False,
                 wait_before=False, stop_clause=None):
        original_init(self, func, interval, autostart,
                      wait_before, stop_clause)
        try:
            value = float(interval)
        except (TypeError, ValueError):
            value = 0.1
        self.interval = max(0.1, value)
        self._hh_generation = 0

    async def _wait_stopped(self, task):
        if task is not None:
            try:
                await asyncio.shield(task)
            except (asyncio.CancelledError, Exception):
                pass
        return True

    def start(self, *args, **kwargs):
        task = self._task
        if task is not None and not task.done():
            return task
        self._hh_generation = getattr(
            self, "_hh_generation", 0) + 1
        generation = self._hh_generation
        self.status = True
        task = asyncio.ensure_future(
            self.actual_loop(*args, _hh_generation=generation,
                             **kwargs))
        self._task = task
        _STATE.loop_tasks.append(task)

        def _done(finished, _gen=generation):
            if getattr(self, "_hh_generation", None) == _gen:
                if self._task is finished:
                    self._task = None
                self.status = False

        task.add_done_callback(_done)
        return task

    def stop(self, *args, **kwargs):
        # Bump the generation first: the dying task's finally/
        # done-callback must not touch a later restart.
        self._hh_generation = getattr(
            self, "_hh_generation", 0) + 1
        self.status = False
        task = self._task
        self._task = None
        if task is not None and not task.done():
            task.cancel()
        try:
            asyncio.get_running_loop()
        except RuntimeError:
            return None
        return asyncio.ensure_future(self._wait_stopped(task))

    def restart(self, *args, **kwargs):
        self.stop()
        return self.start(*args, **kwargs)

    async def actual_loop(self, *args, _hh_generation=None,
                          **kwargs):
        generation = _hh_generation
        if generation is None:
            generation = getattr(self, "_hh_generation", 0)

        def current():
            return getattr(self, "_hh_generation", 0) == generation

        try:
            while self.module_instance is None:
                if not current():
                    return
                await asyncio.sleep(0.1)
            if isinstance(self._stop_clause, str) \
                    and self._stop_clause:
                try:
                    self.module_instance.set(
                        self._stop_clause, True)
                except Exception:
                    pass
            if current():
                self.status = True
            while current() and self.status:
                if isinstance(self._stop_clause, str) \
                        and self._stop_clause:
                    try:
                        if self.module_instance.get(
                                self._stop_clause) is False:
                            break
                    except Exception:
                        pass
                if self._wait_before:
                    await asyncio.sleep(self.interval)
                if not current():
                    break
                try:
                    self.last_run = time.time()
                    await _maybe_await(self.func(
                        self.module_instance, *args, **kwargs))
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
        except asyncio.CancelledError:
            pass
        finally:
            if current():
                self.status = False
                if self._task is asyncio.current_task():
                    self._task = None

    InfiniteLoop.__init__ = __init__
    InfiniteLoop._wait_stopped = _wait_stopped
    InfiniteLoop.start = start
    InfiniteLoop.stop = stop
    InfiniteLoop.restart = restart
    InfiniteLoop.actual_loop = actual_loop
    InfiniteLoop.MIN_INTERVAL = 0.1

# --- Pointer nested containers -------------------------------------------
# pointer()["a"]["b"] = 1 / pointer()[0].append(x) must persist:
# nested dict/list values are wrapped in live containers whose
# every mutation saves through the top-level pointer, and saves/
# snapshots unwrap back to plain JSON shapes (deep, so mutating
# .data/copy() cannot leak into the stored value).

def _hh_wrap_nested(value, save):
    if isinstance(value, (_NestedPointerDict, _NestedPointerList)):
        value._hh_save = save
        return value
    if isinstance(value, dict):
        return _NestedPointerDict(value, save)
    if isinstance(value, list):
        return _NestedPointerList(value, save)
    return value


def _hh_unwrap_nested(value):
    if isinstance(value, dict):
        return {k: _hh_unwrap_nested(v)
                for k, v in dict.items(value)}
    if isinstance(value, list):
        return [_hh_unwrap_nested(v) for v in list.__iter__(value)]
    if hasattr(value, "_asdict"):
        return _hh_unwrap_nested(value._asdict())
    return value


class _NestedPointerDict(dict):
    """Nested dict inside a pointer: mutations save the parent."""

    def __init__(self, data, save):
        self._hh_save = save
        super().__init__({k: _hh_wrap_nested(v, save)
                          for k, v in dict(data).items()})

    def __setitem__(self, key, value):
        super().__setitem__(key, _hh_wrap_nested(value,
                                                 self._hh_save))
        self._hh_save()

    def __delitem__(self, key):
        super().__delitem__(key)
        self._hh_save()

    def __ior__(self, other):
        merged = dict(other)
        super().update({k: _hh_wrap_nested(v, self._hh_save)
                        for k, v in merged.items()})
        self._hh_save()
        return self

    def setdefault(self, key, default=None):
        if key in self:
            return dict.__getitem__(self, key)
        value = _hh_wrap_nested(default, self._hh_save)
        super().__setitem__(key, value)
        self._hh_save()
        return value

    def pop(self, key, *args):
        existed = key in self
        value = super().pop(key, *args)
        if existed:
            self._hh_save()
        return value

    def popitem(self):
        item = super().popitem()
        self._hh_save()
        return item

    def update(self, *args, **kwargs):
        merged = dict(*args, **kwargs)
        super().update({k: _hh_wrap_nested(v, self._hh_save)
                        for k, v in merged.items()})
        self._hh_save()

    def clear(self):
        super().clear()
        self._hh_save()

    def copy(self):
        return _hh_unwrap_nested(self)


class _NestedPointerList(list):
    """Nested list inside a pointer: mutations save the parent."""

    def __init__(self, data, save):
        self._hh_save = save
        super().__init__(_hh_wrap_nested(v, save) for v in data)

    def __setitem__(self, index, value):
        if isinstance(index, slice):
            value = [_hh_wrap_nested(v, self._hh_save)
                     for v in value]
        else:
            value = _hh_wrap_nested(value, self._hh_save)
        super().__setitem__(index, value)
        self._hh_save()

    def __delitem__(self, index):
        super().__delitem__(index)
        self._hh_save()

    def __iadd__(self, values):
        super().__iadd__(_hh_wrap_nested(v, self._hh_save)
                         for v in list(values))
        self._hh_save()
        return self

    def __imul__(self, count):
        # Rebuild repeats as independent copies: aliased nested
        # containers would mutate every copy at once.
        plain = _hh_unwrap_nested(self)
        super().__init__(_hh_wrap_nested(v, self._hh_save)
                         for v in plain * count)
        self._hh_save()
        return self

    def append(self, value):
        super().append(_hh_wrap_nested(value, self._hh_save))
        self._hh_save()

    def extend(self, values):
        super().extend(_hh_wrap_nested(v, self._hh_save)
                       for v in list(values))
        self._hh_save()

    def insert(self, index, value):
        super().insert(index, _hh_wrap_nested(value,
                                              self._hh_save))
        self._hh_save()

    def remove(self, value):
        super().remove(value)
        self._hh_save()

    def pop(self, index=-1):
        value = super().pop(index)
        self._hh_save()
        return value

    def clear(self):
        super().clear()
        self._hh_save()

    def sort(self, *args, **kwargs):
        super().sort(*args, **kwargs)
        self._hh_save()

    def reverse(self):
        super().reverse()
        self._hh_save()

    def copy(self):
        return _hh_unwrap_nested(self)


def _hh_patch_pointers():
    """PointerList/PointerDict nested-mutation persistence +
    operator/pop/setdefault semantics (see nested classes)."""
    if getattr(PointerList, "_hh_patched", False):
        return
    PointerList._hh_patched = True
    PointerDict._hh_patched = True

    def list_init(self, setter, initial=None):
        self._setter = setter
        list.__init__(self, (_hh_wrap_nested(v, self._save)
                             for v in (initial or [])))

    def list_save(self):
        self._setter(_hh_unwrap_nested(self))

    def list_data_get(self):
        return _hh_unwrap_nested(self)

    def list_data_set(self, value):
        list.clear(self)
        list.extend(self, (_hh_wrap_nested(v, self._save)
                           for v in (value or [])))
        self._save()

    PointerList.__init__ = list_init
    PointerList._save = list_save
    PointerList.data = property(list_data_get, list_data_set)
    PointerList.tolist = list_data_get
    PointerList.copy = list_data_get

    def list_setitem(self, index, value):
        if isinstance(index, slice):
            value = [_hh_wrap_nested(v, self._save)
                     for v in value]
        else:
            value = _hh_wrap_nested(value, self._save)
        list.__setitem__(self, index, value)
        self._save()

    def list_iadd(self, values):
        list.__iadd__(self, (_hh_wrap_nested(v, self._save)
                             for v in list(values)))
        self._save()
        return self

    def list_imul(self, count):
        plain = _hh_unwrap_nested(self)
        list.__init__(self, (_hh_wrap_nested(v, self._save)
                             for v in plain * count))
        self._save()
        return self

    def list_append(self, value):
        list.append(self, _hh_wrap_nested(value, self._save))
        self._save()

    def list_extend(self, values):
        list.extend(self, (_hh_wrap_nested(v, self._save)
                           for v in list(values)))
        self._save()

    def list_insert(self, index, value):
        list.insert(self, index,
                    _hh_wrap_nested(value, self._save))
        self._save()

    PointerList.__setitem__ = list_setitem
    PointerList.__iadd__ = list_iadd
    PointerList.__imul__ = list_imul
    PointerList.append = list_append
    PointerList.extend = list_extend
    PointerList.insert = list_insert

    def dict_init(self, setter, initial=None):
        self._setter = setter
        dict.__init__(self, {k: _hh_wrap_nested(v, self._save)
                             for k, v in (initial or {}).items()})

    def dict_save(self):
        self._setter(_hh_unwrap_nested(self))

    def dict_data_get(self):
        return _hh_unwrap_nested(self)

    def dict_data_set(self, value):
        dict.clear(self)
        dict.update(self, {k: _hh_wrap_nested(v, self._save)
                           for k, v in dict(value or {}).items()})
        self._save()

    PointerDict.__init__ = dict_init
    PointerDict._save = dict_save
    PointerDict.data = property(dict_data_get, dict_data_set)
    PointerDict.todict = dict_data_get
    PointerDict.copy = dict_data_get

    def dict_setitem(self, key, value):
        dict.__setitem__(self, key,
                         _hh_wrap_nested(value, self._save))
        self._save()

    def dict_update(self, *args, **kwargs):
        merged = dict(*args, **kwargs)
        dict.update(self, {k: _hh_wrap_nested(v, self._save)
                           for k, v in merged.items()})
        self._save()

    def dict_ior(self, other):
        dict_update(self, other)
        return self

    def dict_setdefault(self, key, default=None):
        if key in self:
            return dict.__getitem__(self, key)
        value = _hh_wrap_nested(default, self._save)
        dict.__setitem__(self, key, value)
        self._save()
        return value

    def dict_pop(self, key, *args):
        # dict.pop semantics: missing key without a default is a
        # KeyError, and a no-op pop must not rewrite the store.
        existed = key in self
        value = dict.pop(self, key, *args)
        if existed:
            self._save()
        return value

    PointerDict.__setitem__ = dict_setitem
    PointerDict.update = dict_update
    PointerDict.__ior__ = dict_ior
    PointerDict.setdefault = dict_setdefault
    PointerDict.pop = dict_pop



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
                stored.append(_hh_unwrap_nested(value))
        self._setter(stored)

    def append(self, value):
        list.append(self, _hh_wrap_nested(
            self._convert(value), self._save))
        self._save()

    def extend(self, values):
        list.extend(self, [_hh_wrap_nested(
            self._convert(v), self._save) for v in values])
        self._save()

    def insert(self, index, value):
        list.insert(self, index, _hh_wrap_nested(
            self._convert(value), self._save))
        self._save()

    def __setitem__(self, index, value):
        if isinstance(index, slice):
            value = [_hh_wrap_nested(self._convert(v),
                                     self._save)
                     for v in value]
        else:
            value = _hh_wrap_nested(self._convert(value),
                                    self._save)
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
                stored[key] = _hh_unwrap_nested(value)
        self._setter(stored)

    def __setitem__(self, key, value):
        dict.__setitem__(self, key, _hh_wrap_nested(
            self._convert(value), self._save))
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

    _hh_patch_pointers()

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


