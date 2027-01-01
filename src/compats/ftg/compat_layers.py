# FTG compat/ subpackage: the upstream layers FTG itself
# shipped for other userbots (uniborg, raphielgang/userbot,
# dbhelper) plus geek transform. dbhelper state lives in the
# FTG database (owner "ftg.compat.dbhelper") instead of
# Mongo/Redis; uniborg/raphielgang facades forward to the
# sidecar client/allmodules where they exist.

_FTG_DBHELPER_OWNER = "ftg.compat.dbhelper"


def _ftg_dbhelper_store(key, default):
    db = _FTGDatabase()
    value = db.get(_FTG_DBHELPER_OWNER, key, None)
    return default if value is None else value


def _ftg_dbhelper_save(key, value):
    _FTGDatabase().set(_FTG_DBHELPER_OWNER, key, value)
    return value


def _ftg_dbhelper_attrs():
    async def mute(chatid, userid):
        muted = _ftg_dbhelper_store("mutes", {})
        users = muted.setdefault(str(chatid), [])
        if userid in users:
            return False
        users.append(userid)
        _ftg_dbhelper_save("mutes", muted)
        return True

    async def is_muted(chatid, userid):
        muted = _ftg_dbhelper_store("mutes", {})
        return userid in muted.get(str(chatid), [])

    async def unmute(chatid, userid):
        muted = _ftg_dbhelper_store("mutes", {})
        users = muted.get(str(chatid), [])
        if userid not in users:
            return False
        users.remove(userid)
        _ftg_dbhelper_save("mutes", muted)
        return True

    async def get_muted(chatid):
        return list(_ftg_dbhelper_store(
            "mutes", {}).get(str(chatid), []))

    async def gmute(userid):
        users = _ftg_dbhelper_store("gmutes", [])
        if userid in users:
            return False
        users.append(userid)
        _ftg_dbhelper_save("gmutes", users)
        return True

    async def is_gmuted(userid):
        return userid in _ftg_dbhelper_store("gmutes", [])

    async def ungmute(userid):
        users = _ftg_dbhelper_store("gmutes", [])
        if userid not in users:
            return False
        users.remove(userid)
        _ftg_dbhelper_save("gmutes", users)
        return True

    async def get_gmuted():
        return list(_ftg_dbhelper_store("gmutes", []))

    def _bucket(name, chatid):
        store = _ftg_dbhelper_store(name, {})
        return store, store.setdefault(str(chatid), {})

    async def get_filters(chatid):
        return dict(_ftg_dbhelper_store(
            "filters", {}).get(str(chatid), {}))

    async def get_filter(chatid, keyword):
        filters = await get_filters(chatid)
        if keyword not in filters:
            return None
        return {"chat_id": chatid, "keyword": keyword,
                "msg": filters[keyword]}

    async def add_filter(chatid, keyword, msg):
        store, filters = _bucket("filters", chatid)
        existed = keyword in filters
        filters[keyword] = msg
        _ftg_dbhelper_save("filters", store)
        return not existed

    async def delete_filter(chatid, keyword):
        store, filters = _bucket("filters", chatid)
        if keyword not in filters:
            return False
        del filters[keyword]
        _ftg_dbhelper_save("filters", store)
        return True

    async def get_notes(chatid):
        return dict(_ftg_dbhelper_store(
            "notes", {}).get(str(chatid), {}))

    async def get_note(chatid, name):
        notes = await get_notes(chatid)
        if name not in notes:
            return None
        return {"chat_id": chatid, "name": name,
                "text": notes[name]}

    async def add_note(chatid, name, text):
        store, notes = _bucket("notes", chatid)
        existed = name in notes
        notes[name] = text
        _ftg_dbhelper_save("notes", store)
        return not existed

    async def delete_note(chatid, name):
        store, notes = _bucket("notes", chatid)
        if name not in notes:
            return False
        del notes[name]
        _ftg_dbhelper_save("notes", store)
        return True

    async def get_lists(chatid):
        return dict(_ftg_dbhelper_store(
            "lists", {}).get(str(chatid), {}))

    async def get_list(chatid, name):
        lists = await get_lists(chatid)
        return lists.get(name)

    async def add_list(chatid, name, items):
        store, lists = _bucket("lists", chatid)
        existed = name in lists
        lists[name] = list(items or [])
        _ftg_dbhelper_save("lists", store)
        return not existed

    async def delete_list(chatid, name):
        store, lists = _bucket("lists", chatid)
        if name not in lists:
            return False
        del lists[name]
        _ftg_dbhelper_save("lists", store)
        return True

    async def set_list(oldchatid, name, newchatid):
        items = await get_list(oldchatid, name)
        if items is None:
            return False
        await delete_list(oldchatid, name)
        await add_list(newchatid, name, items)
        return True

    async def approval(userid):
        return userid in _ftg_dbhelper_store("approved", [])

    async def approve(userid):
        users = _ftg_dbhelper_store("approved", [])
        if userid in users:
            return False
        users.append(userid)
        _ftg_dbhelper_save("approved", users)
        return True

    async def block_pm(userid):
        users = _ftg_dbhelper_store("approved", [])
        if userid not in users:
            return False
        users.remove(userid)
        _ftg_dbhelper_save("approved", users)
        return True

    async def notif_state():
        return bool(_ftg_dbhelper_store("notif", True))

    async def notif_on():
        _ftg_dbhelper_save("notif", True)
        return True

    async def notif_off():
        _ftg_dbhelper_save("notif", False)
        return True

    def strb(redis_string):
        if isinstance(redis_string, bytes):
            return redis_string.decode("utf-8", "replace")
        return str(redis_string)

    async def is_afk():
        return _ftg_dbhelper_store("afk", None) is not None

    async def afk(reason):
        _ftg_dbhelper_save("afk", str(reason or ""))
        return True

    async def afk_reason():
        return _ftg_dbhelper_store("afk", None)

    async def no_afk():
        _ftg_dbhelper_save("afk", None)
        return True

    def _ban_funcs(name):
        async def get_all():
            return list(_ftg_dbhelper_store(name, []))

        async def add(chatid):
            chats = _ftg_dbhelper_store(name, [])
            if chatid in chats:
                return False
            chats.append(chatid)
            _ftg_dbhelper_save(name, chats)
            return True

        async def remove(chatid):
            chats = _ftg_dbhelper_store(name, [])
            if chatid not in chats:
                return False
            chats.remove(chatid)
            _ftg_dbhelper_save(name, chats)
            return True

        async def check(chatid):
            return chatid in _ftg_dbhelper_store(name, [])

        return get_all, add, remove, check

    get_fban, add_chat_fban, remove_chat_fban, is_fban = \
        _ban_funcs("fban")
    get_gban, add_chat_gban, remove_chat_gban, is_gban = \
        _ban_funcs("gban")

    async def get_time():
        return _ftg_dbhelper_store("time", None)

    async def set_time(country, timezone=1):
        _ftg_dbhelper_save(
            "time", {"country": country, "timezone": timezone})
        return True

    async def get_weather():
        return _ftg_dbhelper_store("weather", None)

    async def set_weather(city):
        _ftg_dbhelper_save("weather", city)
        return True

    return {
        "mute": mute, "is_muted": is_muted, "unmute": unmute,
        "get_muted": get_muted, "gmute": gmute,
        "is_gmuted": is_gmuted, "ungmute": ungmute,
        "get_gmuted": get_gmuted, "get_filters": get_filters,
        "get_filter": get_filter, "add_filter": add_filter,
        "delete_filter": delete_filter, "get_notes": get_notes,
        "get_note": get_note, "add_note": add_note,
        "delete_note": delete_note, "get_lists": get_lists,
        "get_list": get_list, "add_list": add_list,
        "delete_list": delete_list, "set_list": set_list,
        "approval": approval, "approve": approve,
        "block_pm": block_pm, "notif_state": notif_state,
        "notif_on": notif_on, "notif_off": notif_off,
        "strb": strb, "is_afk": is_afk, "afk": afk,
        "afk_reason": afk_reason, "no_afk": no_afk,
        "get_fban": get_fban, "add_chat_fban": add_chat_fban,
        "remove_chat_fban": remove_chat_fban,
        "is_fban": is_fban, "get_gban": get_gban,
        "add_chat_gban": add_chat_gban,
        "remove_chat_gban": remove_chat_gban,
        "is_gban": is_gban, "get_time": get_time,
        "set_time": set_time, "get_weather": get_weather,
        "set_weather": set_weather,
        "logger": _ftg_logger("compat.dbhelper"),
    }


def _ftg_get_cmd_name(pattern):
    name = str(pattern or "")
    for char in "^$\\":
        name = name.replace(char, "")
    name = name.strip()
    if name and name[0] in ".!?/":
        name = name[1:]
    return name.split()[0].lower() if name.split() else ""


class _FTGMarkdownBotPassthrough:
    """compat.util.MarkdownBotPassthrough: transparent proxy."""

    def __init__(self, under=None):
        object.__setattr__(self, "_under", under)

    def __getattr__(self, name):
        under = object.__getattribute__(self, "_under")
        if under is None:
            raise AttributeError(name)
        return getattr(under, name)

    def __setattr__(self, name, value):
        under = object.__getattribute__(self, "_under")
        if under is not None and not name.startswith("_"):
            setattr(under, name, value)
        else:
            object.__setattr__(self, name, value)

    def __call__(self, *args, **kwargs):
        under = object.__getattribute__(self, "_under")
        return under(*args, **kwargs)

    def __repr__(self):
        return repr(object.__getattribute__(self, "_under"))

    def __str__(self):
        return str(object.__getattribute__(self, "_under"))

    def __bool__(self):
        return bool(object.__getattribute__(self, "_under"))


class _FTGUniborgClient(_FTGMarkdownBotPassthrough):
    """compat.uniborg.UniborgClient(module_name): borg facade
    over the sidecar client; .on(event) registers handlers."""

    def __init__(self, module_name=None, client=None):
        super().__init__(client or _ftg_g("_CLIENT"))
        object.__setattr__(self, "_module_name", module_name)
        object.__setattr__(self, "_handlers", [])

    def on(self, event=None, *args, **kwargs):
        def decorator(func):
            self._handlers.append((event, func))
            client = object.__getattribute__(self, "_under")
            add = getattr(client, "add_event_handler", None)
            if callable(add):
                try:
                    add(func, event)
                except Exception:
                    pass
            return func

        if callable(event):
            func, event = event, None
            return decorator(func)
        return decorator

    def registerfunc(self, cb):
        return cb


class _FTGUniborg:
    def __init__(self, clients=None):
        self.clients = list(clients or [])


class _FTGUniborgUtil:
    def __init__(self, clients=None):
        self.clients = list(clients or [])

    def admin_cmd(self, *args, **kwargs):
        pattern = kwargs.get("pattern") or (
            args[0] if args else "")
        name = _ftg_get_cmd_name(pattern)

        def decorator(func):
            func.is_command = True
            func.__hikka_command__ = True
            if name:
                func.__explicit_name__ = name
            return func

        return decorator

    def humanbytes(self, size):
        return _ftg_format_file_size(size)

    def time_formatter(self, ms):
        seconds = int(ms) // 1000 if ms else 0
        minutes, seconds = divmod(seconds, 60)
        hours, minutes = divmod(minutes, 60)
        days, hours = divmod(hours, 24)
        parts = []
        for value, unit in ((days, "d"), (hours, "h"),
                            (minutes, "m"), (seconds, "s")):
            if value:
                parts.append("%d%s" % (value, unit))
        return " ".join(parts) or "0s"


class _FTGUniborgConfig:
    pass


class _FTGRaphielgangConfig:
    """compat.raphielgang.RaphielgangConfig: userbot config
    facade; MONGO/REDIS are honest None (no such services)."""

    def __init__(self, clients=None):
        self.clients = list(clients or [])
        self._db = _FTGDatabase()

    @property
    def bot(self):
        inline = _ftg_g("_INLINE")
        return getattr(inline, "bot", None)

    @property
    def MONGOCLIENT(self):
        return None

    @property
    def MONGO(self):
        return None

    @property
    def REDIS(self):
        return None

    def __getattr__(self, name):
        if name.startswith("_"):
            raise AttributeError(name)
        return self._db.get("ftg.compat.raphielgang", name)


class _FTGRaphielgangEvents:
    def __init__(self, clients=None):
        self.clients = list(clients or [])
        self._handlers = []

    def register(self, *args, **kwargs):
        def decorator(func):
            self._handlers.append((args, kwargs, func))
            return func

        if args and callable(args[0]):
            return decorator(args[0])
        return decorator

    def errors_handler(self, func):
        return func


class _FTGRaphielgangDatabase(_FTGDatabase):
    def __init__(self, clients=None):
        super().__init__()


def _ftg_geek_compat(code):
    delegate = _ftg_g("_hh_geek_compat")
    if callable(delegate):
        return delegate(code)
    return code


class _FTGBotCompat:
    """compat.BotCompat: meta-path finder mapping userbot/
    uniborg imports onto the facades above. Only names that
    are not already importable are claimed."""

    _targets = None

    def __init__(self, clients=None):
        self.clients = list(clients or [])
        self.created = []

    def _ftg_modules_map(self):
        if _FTGBotCompat._targets is None:
            _FTGBotCompat._targets = {
                "userbot": lambda: _FTGRaphielgangConfig(
                    self.clients),
                "userbot.events": lambda: _FTGRaphielgangEvents(
                    self.clients),
                "userbot.modules": lambda: _FTGRaphielgangConfig(
                    self.clients),
                "userbot.modules.dbhelper":
                    lambda: _FTGRaphielgangDatabase(
                        self.clients),
                "uniborg": lambda: _FTGUniborg(self.clients),
                "uniborg.util": lambda: _FTGUniborgUtil(
                    self.clients),
            }
        return _FTGBotCompat._targets

    def find_spec(self, fullname, path=None, target=None):
        if fullname in self._ftg_modules_map() and \
                fullname not in sys.modules:
            import importlib.util as _ilu
            return _ilu.spec_from_loader(fullname, self)
        return None

    def create_module(self, spec):
        module = types.ModuleType(spec.name)
        factory = self._ftg_modules_map()[spec.name]
        instance = factory()
        module.__dict__.update(
            getattr(instance, "__dict__", {}) or {})
        module._ftg_instance = instance
        self.created.append(instance)
        return module

    def exec_module(self, module):
        module.__path__ = []

    async def client_ready(self, client):
        self.clients.append(client)


def _ftg_compat_activate(clients=None):
    layer = _FTGBotCompat(clients)
    if not any(isinstance(finder, _FTGBotCompat)
               for finder in sys.meta_path):
        sys.meta_path.insert(0, layer)
    return layer


def _ftg_compat_layer_attrs():
    """{submodule_suffix: attrs} for friendly_telegram.compat.*"""
    return {
        "compat": {
            "MODULES": {
                "userbot": _FTGRaphielgangConfig,
                "userbot.events": _FTGRaphielgangEvents,
                "userbot.modules": _FTGRaphielgangConfig,
                "userbot.modules.dbhelper":
                    _FTGRaphielgangDatabase,
                "uniborg": _FTGUniborg,
                "uniborg.util": _FTGUniborgUtil,
            },
            "BotCompat": _FTGBotCompat,
            "activate": _ftg_compat_activate,
            "logger": _ftg_logger("compat"),
        },
        "compat.dbhelper": _ftg_dbhelper_attrs(),
        "compat.util": {
            "COMMAND_CHARS": ".!?/",
            "get_cmd_name": _ftg_get_cmd_name,
            "MarkdownBotPassthrough": _FTGMarkdownBotPassthrough,
            "logger": _ftg_logger("compat.util"),
        },
        "compat.uniborg": {
            "UniborgClient": _FTGUniborgClient,
            "Uniborg": _FTGUniborg,
            "UniborgUtil": _FTGUniborgUtil,
            "UniborgConfig": _FTGUniborgConfig,
            "logger": _ftg_logger("compat.uniborg"),
        },
        "compat.raphielgang": {
            "RaphielgangConfig": _FTGRaphielgangConfig,
            "RaphielgangEvents": _FTGRaphielgangEvents,
            "RaphielgangDatabase": _FTGRaphielgangDatabase,
            "logger": _ftg_logger("compat.raphielgang"),
        },
        "geek": {
            "compat": _ftg_geek_compat,
            "logger": _ftg_logger("geek"),
        },
        "compat.geek": {
            "compat": _ftg_geek_compat,
            "logger": _ftg_logger("compat.geek"),
        },
    }
