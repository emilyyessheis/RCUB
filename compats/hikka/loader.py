# ---------------------------------------------------------------------------
# Loader surface: safe proxies, reply markup, cache records, misc
# ---------------------------------------------------------------------------

class _SafeProxy:
    """loader.Safe*Proxy: forwards attribute access/calls to the
    wrapped object (original _ProxyWrapper), remembering the
    origin/module info set via _set_module_info."""

    def __init__(self, target=None, *args, **kwargs):
        object.__setattr__(self, "_target", target)
        object.__setattr__(self, "_origin",
                           args[0] if args else kwargs.get("origin"))
        object.__setattr__(self, "_module_object", None)
        object.__setattr__(self, "_inline_object", None)
        object.__setattr__(self, "_user_id", None)

    def __getattr__(self, name):
        target = object.__getattribute__(self, "_target")
        if target is None:
            raise AttributeError(name)
        return getattr(target, name)

    def __setattr__(self, name, value):
        if name.startswith("_"):
            object.__setattr__(self, name, value)
            return
        target = object.__getattribute__(self, "_target")
        if target is None:
            object.__setattr__(self, name, value)
        else:
            setattr(target, name, value)

    def __call__(self, *args, **kwargs):
        target = object.__getattribute__(self, "_target")
        if target is None:
            raise TypeError("SafeProxy wraps nothing callable")
        return target(*args, **kwargs)

    def _set_module_info(self, module_object, inline_object,
                         user_id=None):
        object.__setattr__(self, "_module_object", module_object)
        object.__setattr__(self, "_inline_object", inline_object)
        object.__setattr__(self, "_user_id", user_id)
        return self

    def __repr__(self):
        return "<%s %r>" % (type(self).__name__,
                            object.__getattribute__(self, "_target"))


def _hh_client_helpers():
    """Heroku/Hikka client helpers shared by the module client
    and SafeClientProxy: force_get_entity, get_perms_cached,
    get_fullchannel/get_fulluser (exp/force cache), hikka_me.
    The shim answered these with a not-implemented stub."""
    cache = {}

    def cache_get(key):
        entry = cache.get(key)
        if entry is None:
            return None, False
        expires_at, value = entry
        if expires_at > time.monotonic():
            return value, True
        cache.pop(key, None)
        return None, False

    def cache_set(key, value, exp):
        if exp and exp > 0:
            now = time.monotonic()
            if len(cache) >= 256:
                for stale in [k for k, (e, _) in cache.items()
                              if e <= now]:
                    cache.pop(stale, None)
                if len(cache) >= 256:
                    cache.pop(next(iter(cache)), None)
            cache[key] = (now + exp, value)

    async def force_get_entity(self, entity):
        return await _CLIENT.get_entity(entity, force=True)

    async def get_perms_cached(self, entity, user=None, exp=300,
                               force=False):
        key = ("perms", getattr(entity, "id", entity),
               getattr(user, "id", user))
        if not force:
            value, hit = cache_get(key)
            if hit:
                return value
        result = await _CLIENT.get_permissions(entity, user)
        cache_set(key, result, exp)
        return result

    async def get_fullchannel(self, channel, exp=300,
                              force=False):
        key = ("fullchannel", getattr(channel, "id", channel))
        if not force:
            value, hit = cache_get(key)
            if hit:
                return value
        result = await _CLIENT(_raw_stub(
            "channels", "GetFullChannelRequest",
            channel=channel))
        cache_set(key, result, exp)
        return result

    async def get_fulluser(self, user, exp=300, force=False):
        key = ("fulluser", getattr(user, "id", user))
        if not force:
            value, hit = cache_get(key)
            if hit:
                return value
        result = await _CLIENT(_raw_stub(
            "users", "GetFullUserRequest", id=user))
        cache_set(key, result, exp)
        return result

    def hikka_me(self):
        owner_id = _STATE.owner_id or 0
        cached = _STATE.entity_cache.get(owner_id)
        if cached is not None:
            return cached
        return Entity(owner_id, first_name="me") \
            if owner_id else None

    return {
        "force_get_entity": force_get_entity,
        "get_perms_cached": get_perms_cached,
        "get_fullchannel": get_fullchannel,
        "get_fulluser": get_fulluser,
        "hikka_me": property(hikka_me),
    }


def _hh_patch_client_proxy():
    if getattr(_ClientProxy, "_hh_patched", False):
        return
    _ClientProxy._hh_patched = True
    for name, value in _hh_client_helpers().items():
        setattr(_ClientProxy, name, value)


class SafeClientProxy(_SafeProxy):
    @property
    def tg_id(self):
        target = object.__getattribute__(self, "_target")
        return getattr(target, "tg_id", None) \
            or getattr(_CLIENT, "tg_id", None)

    @property
    def _bot(self):
        return getattr(_INLINE, "bot", None)

    @property
    def parse_mode(self):
        target = object.__getattribute__(self, "_target")
        return getattr(target, "parse_mode", "html")


for _hh_name, _hh_value in _hh_client_helpers().items():
    setattr(SafeClientProxy, _hh_name, _hh_value)
del _hh_name, _hh_value


class SafeDatabaseProxy(_SafeProxy):
    """Scoped when constructed with a module name:
    SafeDatabaseProxy(db, "Module").get("key") reads the module
    bucket instead of treating "key" as an owner."""

    def __init__(self, target=None, module_name=None, *args,
                 **kwargs):
        super().__init__(target if target is not None else _DB,
                         *args, **kwargs)
        object.__setattr__(
            self, "_module_name",
            module_name or kwargs.get("module_name"))

    def _scoped(self, owner, key):
        name = object.__getattribute__(self, "_module_name")
        if name and key is None:
            return name, owner
        return owner, key

    def get(self, owner, key=None, default=None):
        owner, key = self._scoped(owner, key)
        target = object.__getattribute__(self, "_target")
        return target.get(owner, key, default)

    def set(self, owner, key=None, value=None):
        name = object.__getattribute__(self, "_module_name")
        target = object.__getattribute__(self, "_target")
        if name and value is None:
            return target.set(name, owner, key)
        return target.set(owner, key, value)

    def delete(self, owner, key=None):
        owner, key = self._scoped(owner, key)
        target = object.__getattribute__(self, "_target")
        return target.delete(owner, key)

    def pointer(self, owner, key=None, default=None,
                item_type=None):
        target = object.__getattribute__(self, "_target")
        if key is None or not isinstance(key, str):
            name = object.__getattribute__(self, "_module_name")
            if name:
                # db.pointer("key", default=[]) keyword form:
                # default is the default, not item_type.
                return target.pointer(
                    name, owner,
                    key if key is not None else default,
                    item_type)
        return target.pointer(owner, key, default, item_type)


class SafeInlineProxy(_SafeProxy):
    @property
    def bot(self):
        return getattr(_INLINE, "bot", None)

    @property
    def _bot(self):
        return getattr(_INLINE, "bot", None)

    @property
    def bot_username(self):
        return getattr(_INLINE, "bot_username", "")

    @property
    def bot_id(self):
        return getattr(_INLINE, "bot_id", 0)


class SafeAllModulesProxy(_SafeProxy):
    def __init__(self, real_allmodules=None, safe_client=None,
                 safe_allclients=None, safe_db=None,
                 safe_inline=None, *args, **kwargs):
        super().__init__(real_allmodules or _ALLMODULES,
                         *args, **kwargs)
        object.__setattr__(self, "_safe_client", safe_client)
        object.__setattr__(self, "_safe_allclients",
                           safe_allclients or [])
        object.__setattr__(self, "_safe_db", safe_db)
        object.__setattr__(self, "_safe_inline", safe_inline)

    @property
    def client(self):
        return object.__getattribute__(self, "_safe_client") \
            or _CLIENT

    @property
    def allclients(self):
        return object.__getattribute__(self, "_safe_allclients")

    @property
    def db(self):
        return object.__getattribute__(self, "_safe_db") or _DB

    @property
    def inline(self):
        return object.__getattribute__(self, "_safe_inline") \
            or _INLINE


def _hh_typing_aliases():
    """types aliases are typing constructs upstream, not classes:
    isinstance(rows, HerokuReplyMarkup) must work for plain
    list-of-dict markups (a wrapper class made it always False)."""
    import collections.abc
    import typing
    return {
        "HerokuReplyMarkup": typing.Union[
            list, dict],
        "JSONSerializable": typing.Union[
            str, int, float, bool, list, dict, type(None)],
        "ListLike": typing.Union[list, set, tuple],
        # collections.abc.Callable: isinstance() works, unlike
        # subscripted typing.Callable[..., Awaitable[Any]].
        "Command": collections.abc.Callable,
    }


_HH_TYPING = _hh_typing_aliases()
HerokuReplyMarkup = _HH_TYPING["HerokuReplyMarkup"]


class _CacheRecordBase:
    """types.CacheRecord*: exp is a TTL in seconds from now;
    .expired/.ts and hash/eq by the cache key (original
    hikka_compat/types.py semantics)."""

    def _init_exp(self, exp):
        self._exp = round(time.time() + (exp or 0))
        self.ts = time.time()

    @property
    def expired(self):
        return self._exp < time.time()


class CacheRecordEntity(_CacheRecordBase):
    def __init__(self, hashable_entity=None, resolved_entity=None,
                 exp=0, **kwargs):
        import copy as _copy
        if "entity" in kwargs and resolved_entity is None:
            resolved_entity = kwargs["entity"]
        if "id" in kwargs and hashable_entity is None:
            hashable_entity = kwargs["id"]
        self.entity = _copy.deepcopy(resolved_entity)
        self._hashable_entity = _copy.deepcopy(hashable_entity)
        self.id = hashable_entity
        self._init_exp(kwargs.get("exp", exp))

    def __eq__(self, other):
        return hash(other) == hash(self)

    def __hash__(self):
        return hash(self._hashable_entity)

    def __str__(self):
        return "CacheRecordEntity of %s" % (self.entity,)


class CacheRecordPerms(_CacheRecordBase):
    def __init__(self, hashable_entity=None, hashable_user=None,
                 resolved_perms=None, exp=0, **kwargs):
        import copy as _copy
        if "perms" in kwargs and resolved_perms is None:
            resolved_perms = kwargs["perms"]
        self.perms = _copy.deepcopy(resolved_perms)
        self.admin_rights = kwargs.get("admin_rights")
        self._hashable_entity = _copy.deepcopy(hashable_entity)
        self._hashable_user = _copy.deepcopy(hashable_user)
        self.id = hashable_entity
        self._init_exp(kwargs.get("exp", exp))

    def __eq__(self, other):
        return hash(other) == hash(self)

    def __hash__(self):
        return hash((self._hashable_entity, self._hashable_user))

    def __str__(self):
        return "CacheRecordPerms of %s" % (self.perms,)


class CacheRecordFullChannel(_CacheRecordBase):
    def __init__(self, channel_id=None, full_channel=None, exp=0,
                 **kwargs):
        if "id" in kwargs and channel_id is None:
            channel_id = kwargs["id"]
        self.channel_id = channel_id
        self.id = channel_id
        self.full_channel = full_channel
        self.channel = kwargs.get("channel", full_channel)
        self._init_exp(kwargs.get("exp", exp))

    def __eq__(self, other):
        return hash(other) == hash(self)

    def __hash__(self):
        return hash(self.channel_id)

    def __str__(self):
        return "CacheRecordFullChannel of %s" % (self.channel_id,)


class CacheRecordFullUser(_CacheRecordBase):
    def __init__(self, user_id=None, full_user=None, exp=0,
                 **kwargs):
        if "id" in kwargs and user_id is None:
            user_id = kwargs["id"]
        self.user_id = user_id
        self.id = user_id
        self.full_user = full_user
        self.user = kwargs.get("user", full_user)
        self._init_exp(kwargs.get("exp", exp))

    def __eq__(self, other):
        return hash(other) == hash(self)

    def __hash__(self):
        return hash(self.user_id)

    def __str__(self):
        return "CacheRecordFullUser of %s" % (self.user_id,)


def _hh_security_group_class():
    """security.SecurityGroup is a NamedTuple upstream:
    tuple(group), unpacking and .todict() must work."""
    import collections
    base = collections.namedtuple(
        "SecurityGroup", ("name", "users", "permissions"),
        defaults=("", [], []))

    class SecurityGroup(base):
        __slots__ = ()

        def __new__(cls, name="", users=None, permissions=None):
            return super().__new__(
                cls, name, list(users or []),
                list(permissions or []))

        def todict(self):
            return {"name": self.name, "users": list(self.users),
                    "permissions": list(self.permissions)}

    return SecurityGroup


_HikkaSecurityGroup = _hh_security_group_class()


def _hh_get_module_hash(module):
    import hashlib
    try:
        origin = getattr(module, "__origin__", "") or ""
    except Exception:
        origin = ""
    if not origin:
        cls = module if inspect.isclass(module) else type(module)
        origin = "%s:%s" % (getattr(cls, "__module__", ""),
                            getattr(cls, "__name__", ""))
    return hashlib.sha1(str(origin).encode("utf-8", "replace")
                        ).hexdigest()[:12]


_SESSION_ACCESS_HASHES = []


def _hh_set_session_access_hashes(values):
    _SESSION_ACCESS_HASHES[:] = list(values or [])
    return True


class HerokuException(Exception):
    @classmethod
    def from_exc_info(cls, *args, **kwargs):
        return cls("HerokuException")


class _HikkaLogger:
    """log.logger: modules call logger.info/debug/exception;
    the old value was the bare _log function (no methods).
    Writes into the sidecar log channel."""

    def __init__(self, name="heroku"):
        self.name = name

    def _emit(self, level, msg, args):
        try:
            text = str(msg) % args if args else str(msg)
        except Exception:
            text = str(msg)
        _log("%s %s: %s" % (self.name, level, text))

    def debug(self, msg, *args, **kwargs):
        self._emit("DEBUG", msg, args)

    def info(self, msg, *args, **kwargs):
        self._emit("INFO", msg, args)

    def warning(self, msg, *args, **kwargs):
        self._emit("WARNING", msg, args)

    warn = warning

    def error(self, msg, *args, **kwargs):
        self._emit("ERROR", msg, args)

    def critical(self, msg, *args, **kwargs):
        self._emit("CRITICAL", msg, args)

    def exception(self, msg, *args, **kwargs):
        import traceback as _tb
        self._emit("ERROR", "%s\n%s" % (msg, _tb.format_exc()),
                   args)

    def getChild(self, name):
        return _HikkaLogger("%s.%s" % (self.name, name))

    def setLevel(self, level):
        return None

    def addHandler(self, handler):
        return None


class _HikkaRemoteStorage:
    """_local_storage.RemoteStorage: no remote storage service
    exists in RCUB; fetch/preload are honest async no-ops
    returning None (original stub semantics), not a proxy that
    invents attributes."""

    def __init__(self, *args, **kwargs):
        self.args = args
        self.kwargs = kwargs

    async def fetch(self, *args, **kwargs):
        return None

    async def preload(self, *args, **kwargs):
        return None


