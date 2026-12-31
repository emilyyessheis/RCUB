class _StatePointer:
    def __init__(self, ns, key, default=None):
        self._ns, self._key, self._default = ns, key, default

    @property
    def value(self):
        return self._ns.get_sync(self._key, self._default)

    @value.setter
    def value(self, v):
        self._ns.set_sync(self._key, v)


class _Awaitable:
    def __init__(self, value):
        self._value = value
    def __await__(self):
        yield from ()
        return self._value
    def __bool__(self):
        return bool(self._value)
    def __eq__(self, other):
        return self._value == other
    def __repr__(self):
        return repr(self._value)
    def __str__(self):
        return str(self._value)
    def __int__(self):
        return int(self._value)
    def __float__(self):
        return float(self._value)
    def __len__(self):
        return len(self._value)
    def __iter__(self):
        return iter(self._value)
    def __getitem__(self, key):
        return self._value[key]
    def __contains__(self, key):
        return key in self._value
    def __add__(self, other):
        return self._value + other
    def __radd__(self, other):
        return other + self._value
    def __hash__(self):
        return hash(self._value)


class StateNamespace:
    """Upstream ctx.state is synchronous KV; async get/set kept
    for Hotaru-era modules."""

    def __init__(self, owner: "Hotaru", module_id: str,
                 capabilities=("state",)):
        self._owner, self._id = owner, module_id
        self._caps = tuple(capabilities or ())
        self._cache = None

    def _ensure(self):
        if "state" not in self._caps:
            raise PermissionError("нужна capability state")
        if self._cache is None:
            self._cache = dict(
                getattr(self._owner, "_state_cache", {}).get(self._id)
                or {})
        return self._cache

    def get_sync(self, key: str, default=None):
        return self._ensure().get(key, default)

    def set_sync(self, key: str, value: Any) -> None:
        data = self._ensure()
        data[key] = value
        cache = getattr(self._owner, "_state_cache", None)
        if cache is None:
            cache = self._owner._state_cache = {}
        cache[self._id] = data
        try:
            asyncio.get_running_loop().create_task(
                self._owner._state_save(self._id, dict(data)))
        except RuntimeError:
            pass

    def delete_sync(self, key: str) -> None:
        data = self._ensure()
        data.pop(key, None)
        cache = getattr(self._owner, "_state_cache", None)
        if cache is None:
            cache = self._owner._state_cache = {}
        cache[self._id] = data
        try:
            asyncio.get_running_loop().create_task(
                self._owner._state_save(self._id, dict(data)))
        except RuntimeError:
            pass

    def __contains__(self, key):
        return key in self._ensure()

    def all(self):
        return dict(self._ensure())

    def clear(self):
        for key in list(self._ensure()):
            self.delete_sync(key)
        return _Awaitable(None)

    def update(self, values):
        for key, value in dict(values).items():
            self.set_sync(key, value)
        return _Awaitable(None)

    def keys(self):
        return list(self._ensure().keys())

    def pointer(self, key: str, default=None):
        return _StatePointer(self, key, default)

    # sync surface (upstream); returned value is also awaitable so
    # modules written as `await ctx.state.get(...)` work too.
    def get(self, key, default=None):
        return _Awaitable(self.get_sync(key, default))

    def set(self, key, value):
        self.set_sync(key, value)
        return _Awaitable(value)

    def delete(self, key):
        self.delete_sync(key)
        return _Awaitable(None)

    async def aget(self, key: str, default=None):
        data = await self._owner._state_all(self._id)
        return data.get(key, default)

    async def aset(self, key: str, value: Any) -> None:
        data = await self._owner._state_all(self._id)
        data[key] = value
        await self._owner._state_save(self._id, data)

    async def adelete(self, key: str) -> None:
        data = await self._owner._state_all(self._id)
        data.pop(key, None)
        await self._owner._state_save(self._id, data)


class HtmlHelper:
    escape = staticmethod(html.escape)
    bold = staticmethod(lambda v: f"<b>{html.escape(str(v))}</b>")
    italic = staticmethod(lambda v: f"<i>{html.escape(str(v))}</i>")
    code = staticmethod(lambda v: f"<code>{html.escape(str(v))}</code>")
    quote = staticmethod(
        lambda v: f"<blockquote>{html.escape(str(v))}</blockquote>")
    link = staticmethod(
        lambda text, url: f'<a href="{html.escape(str(url), quote=True)}">'
        f"{html.escape(str(text))}</a>")
    mention = staticmethod(
        lambda text, user_id: f'<a href="tg://user?id={int(user_id)}">'
        f"{html.escape(str(text))}</a>")
    pre = staticmethod(lambda v: f"<pre>{html.escape(str(v))}</pre>")
    spoiler = staticmethod(
        lambda v: f"<tg-spoiler>{html.escape(str(v))}</tg-spoiler>")
    strike = staticmethod(lambda v: f"<s>{html.escape(str(v))}</s>")
    underline = staticmethod(lambda v: f"<u>{html.escape(str(v))}</u>")
