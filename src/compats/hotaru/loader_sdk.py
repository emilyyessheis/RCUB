def _keystream(key: bytes, nonce: bytes, length: int) -> bytes:
    out = bytearray()
    counter = 0
    while len(out) < length:
        out += hmac.new(key, nonce + counter.to_bytes(8, "big"),
                        hashlib.sha256).digest()
        counter += 1
    return bytes(out[:length])


def hbk_encrypt(data: bytes, password: str) -> bytes:
    """HBK-MCUB1: потоковое шифрование чанками, HMAC-аутентификация."""
    salt = secrets.token_bytes(16)
    key = hashlib.scrypt(password.encode(), salt=salt, n=16384, r=8, p=1,
                         dklen=32)
    nonce = secrets.token_bytes(16)
    body = bytearray()
    chunk_size = 1024 * 1024
    for i in range(0, max(len(data), 1), chunk_size):
        chunk = data[i:i + chunk_size]
        stream = _keystream(key, nonce + (i // chunk_size).to_bytes(4, "big"),
                            len(chunk))
        body += bytes(a ^ b for a, b in zip(chunk, stream))
    tag = hmac.new(key, nonce + bytes(body), hashlib.sha256).digest()
    return b"HBKM1" + salt + nonce + tag + bytes(body)


def hbk_decrypt(blob: bytes, password: str) -> bytes:
    if blob[:4] in (b"HBK2", b"HBK3", b"HBK4"):
        # Upstream backup (NaCl secretstream XChaCha20-Poly1305 +
        # AES-GCM manifest); RCUB has no libsodium dependency and
        # its registry/state layout differs, so say so plainly
        # instead of failing as "wrong password".
        raise ValueError(
            "это .hbk апстримного Hotaru (HBK2/HBK3/HBK4): RCUB "
            "его не восстанавливает, нужен сам Hotaru. Бэкапы "
            "RCUB имеют формат HBKM1 и обратно тоже не "
            "совместимы с апстримом")
    if not blob.startswith(b"HBKM1") or len(blob) < 5 + 16 + 16 + 32:
        raise ValueError("не .hbk бэкап Hotaru (RCUB)")
    salt, nonce, tag = blob[5:21], blob[21:37], blob[37:69]
    body = blob[69:]
    key = hashlib.scrypt(password.encode(), salt=salt, n=16384, r=8, p=1,
                         dklen=32)
    expected = hmac.new(key, nonce + body, hashlib.sha256).digest()
    if not hmac.compare_digest(tag, expected):
        raise ValueError("неверный пароль или бэкап повреждён")
    out = bytearray()
    chunk_size = 1024 * 1024
    for i in range(0, len(body), chunk_size):
        chunk = body[i:i + chunk_size]
        stream = _keystream(key, nonce + (i // chunk_size).to_bytes(4, "big"),
                            len(chunk))
        out += bytes(a ^ b for a, b in zip(chunk, stream))
    return bytes(out)


# ---------------------------------------------------------------- SDK shim
class SDKError(RuntimeError):
    pass


class ArgumentError(SDKError, ValueError):
    pass


class CheckFailed(SDKError, PermissionError):
    pass


class _CogCommand:
    def __init__(self, func, name=None, aliases=()):
        self.func, self.name = func, name or func.__name__
        self.aliases = tuple(aliases)


def _tag_sdk(func, kind, name=None, args=(), opts=None):
    func.__hotaru_sdk__ = (kind, name or func.__name__,
                           tuple(args), dict(opts or {}))
    return func


def _sdk_command(name=None, aliases=(), **kwargs):
    if callable(name):
        func, name = name, None
        func.__hotaru_command__ = _CogCommand(func, None, aliases)
        return _tag_sdk(func, "command", func.__name__,
                        opts={"aliases": tuple(aliases), **kwargs})
    aliases = tuple(aliases) + tuple(kwargs.get("alias") or ())
    def deco(func):
        func.__hotaru_command__ = _CogCommand(
            func, name or kwargs.get("name"), aliases)
        func.__hotaru_opts__ = kwargs
        return _tag_sdk(func, "command",
                        name or kwargs.get("name") or func.__name__,
                        opts={"aliases": aliases, **kwargs})
    return deco


def _sdk_watcher(name=None, **kwargs):
    if callable(name):
        name.__hotaru_watcher__ = name.__name__
        name.__hotaru_listener_event__ = kwargs.get("event", "message")
        return _tag_sdk(name, "watcher", name.__name__,
                        args=(kwargs.get("event", "message"),))
    def deco(func):
        func.__hotaru_watcher__ = name or func.__name__
        func.__hotaru_listener_event__ = kwargs.get("event", "message")
        return _tag_sdk(func, "watcher", name or func.__name__,
                        args=(kwargs.get("event", "message"),))
    return deco


def _sdk_task(interval=60.0, seconds=None, name=None, **kwargs):
    if callable(interval):
        func = interval
        func.__hotaru_task__ = 60.0
        return _tag_sdk(func, "task", func.__name__,
                        opts={"seconds": 60.0})
    secs = float(seconds if seconds is not None else interval)
    def deco(func):
        func.__hotaru_task__ = secs
        return _tag_sdk(func, "task", name or func.__name__,
                        opts={"seconds": secs})
    return deco


def _sdk_listener(event="message", name=None):
    def deco(func):
        func.__hotaru_watcher__ = name or func.__name__
        func.__hotaru_listener_event__ = event
        return _tag_sdk(func, "watcher", name or func.__name__,
                        args=(event,))
    return deco


def _sdk_named(kind):
    """group/subcommand/screen/subscribe/inline/bot_command/
    guest_command/service/error/before_invoke/after_invoke/
    callback: real tags the dispatcher collects and routes."""
    def factory(*args, **kwargs):
        name = kwargs.pop("name", None)
        if args and isinstance(args[0], str) and kind != "subscribe":
            # subcommand("parent") / service("name") /
            # group("name") / screen("name") positional forms
            if kind in ("subcommand",):
                pass  # args[0] is the parent, kept in args
            elif name is None:
                name, args = args[0], args[1:]
        if args and callable(args[0]) and len(args) == 1:
            func = args[0]
            setattr(func, "__hotaru_%s__" % kind, func.__name__)
            return _tag_sdk(func, kind, func.__name__, opts=kwargs)
        def deco(func):
            setattr(func, "__hotaru_%s__" % kind,
                    name or func.__name__)
            func.__hotaru_opts__ = kwargs
            return _tag_sdk(func, kind, name or func.__name__,
                            args=args, opts=kwargs)
        return deco
    return factory


def _rule(kind, value):
    def deco(func):
        func.__hotaru_rules__ = [
            *getattr(func, "__hotaru_rules__", []), (kind, value)]
        return func
    return deco


def _sdk_cooldown(rate, *, seconds):
    if rate < 1 or seconds <= 0:
        raise ValueError("Positive cooldown required")
    return _rule("cooldown", (int(rate), float(seconds)))


def _sdk_concurrency(limit):
    if limit < 1:
        raise ValueError("Positive concurrency required")
    return _rule("concurrency", threading.BoundedSemaphore(int(limit)))


def _sdk_check(predicate):
    return _rule("check", predicate)


def _sdk_owner_only():
    return _rule("check", lambda ctx: ctx.is_owner)


def _sdk_private_only():
    return _rule("check", lambda ctx: (ctx.chat_id or 0) > 0)


def _sdk_group_only():
    return _rule("check", lambda ctx: (ctx.chat_id or 0) < 0)


def _sdk_field(*, default=None, **kwargs):
    return default


class SdkConfig:
    """hotaru_sdk Config: typed fields filled from ctx.config."""
    def __init__(self, ctx):
        try:
            hints = get_type_hints(type(self))
        except Exception:
            hints = {}
        config = ctx.config if ctx is not None else {}
        for key in hints:
            setattr(self, key,
                    config.get(key, getattr(type(self), key, None)))


class Extension:
    def __init__(self, proxy, name):
        self._proxy, self.name = proxy, name

    async def call(self, method, value=""):
        return await self._proxy.call(self.name, method, value)

    def __getattr__(self, method):
        async def _call(value=""):
            return await self._proxy.call(self.name, method, value)
        return _call


class Extensions:
    """ctx.extensions / ctx.ext: services provided by other
    installed modules (@service) plus subscribe peek/ack queues."""
    def __init__(self, owner, module_id):
        self._owner, self._module_id = owner, module_id

    def has(self, name):
        return self._owner._hotaru_service(name) is not None

    def get(self, name):
        if not self.has(name):
            raise SDKError(f"Missing service {name}")
        return Extension(self, name)

    async def call(self, name, method, value=""):
        found = self._owner._hotaru_service(name)
        if found is None:
            raise SDKError(f"Missing service {name}")
        provider_id, func = found
        manifest = (self._owner._modules.get(provider_id)
                    or {}).get("manifest") or {}
        ctx = ModuleContext(
            self._owner, provider_id, None,
            manifest.get("capabilities") or [],
            manifest.get("lexicon") or {},
            config=await self._owner._module_config(provider_id))
        result = func(ctx, method, value) \
            if len(inspect.signature(func).parameters) >= 3 \
            else func(ctx, value)
        if inspect.isawaitable(result):
            result = await result
        return result

    async def peek(self, service, event):
        queue = self._owner._ext_queues.get(
            (self._module_id, str(event))) or []
        return queue[0] if queue else None

    async def ack(self, service, event, event_id):
        queue = self._owner._ext_queues.get(
            (self._module_id, str(event))) or []
        self._owner._ext_queues[(self._module_id, str(event))] = [
            item for item in queue if item.get("id") != event_id]


class ArgsTuple(tuple):
    """ctx.args: upstream tuple of words, but str()/split() keep
    the raw string so classic modules written against the old
    string ctx.args keep working."""
    def __new__(cls, raw=""):
        words = tuple(str(raw or "").split())
        obj = super().__new__(cls, words)
        obj._raw = str(raw or "")
        return obj

    def __str__(self):
        return self._raw

    def split(self, *args):
        return self._raw.split(*args)

    def strip(self, *args):
        return self._raw.strip(*args)

    def __bool__(self):
        return bool(self._raw)


async def _convert_arg(ctx, text, target):
    """Upstream hotaru_sdk._convert semantics."""
    if target in (str, Any, inspect.Parameter.empty):
        return text
    origin = get_origin(target)
    if origin is Union or str(origin) == "types.UnionType" \
            or origin is not None and type(None) in get_args(target) \
            and len(get_args(target)) > 1 and origin is Union:
        for option in get_args(target):
            if option is type(None):
                continue
            try:
                return await _convert_arg(ctx, text, option)
            except (ArgumentError, ValueError):
                continue
        raise ArgumentError(text)
    # X | Y union types
    import types as _types
    if isinstance(target, _types.UnionType):
        for option in get_args(target):
            if option is type(None):
                continue
            try:
                return await _convert_arg(ctx, text, option)
            except (ArgumentError, ValueError):
                continue
        raise ArgumentError(text)
    if origin is Literal:
        for option in get_args(target):
            if str(option) == text:
                return option
        raise ArgumentError(f"{text} ∉ {get_args(target)}")
    if target is timedelta:
        units = {"s": 1, "m": 60, "h": 3600, "d": 86400, "w": 604800}
        parts = re.findall(r"(\d+)([smhdw])", text)
        if not parts or "".join(n + u for n, u in parts) != text:
            raise ArgumentError(text)
        return timedelta(seconds=sum(
            int(n) * units[u] for n, u in parts))
    if target is bool:
        if text.lower() not in ("1", "0", "true", "false",
                                 "yes", "no", "on", "off"):
            raise ArgumentError(text)
        return text.lower() in ("1", "true", "yes", "on")
    if hasattr(target, "convert"):
        result = target.convert(ctx, text)
        return await result if inspect.isawaitable(result) else result
    return target(text)


async def _typed_args(func, ctx, raw_args):
    """Convert shlex words by annotations (upstream _args).
    Returns (args, kwargs) for params after ctx, or None when
    the handler uses the legacy (ctx, invocation) shape."""
    try:
        params = list(inspect.signature(func).parameters.values())
    except (TypeError, ValueError):
        return None
    rest = params[1:]
    if not rest:
        return [], {}
    if len(rest) == 1 and rest[0].name in (
            "invocation", "inv", "event", "message"):
        return None
    try:
        hints = get_type_hints(func)
    except Exception:
        hints = {}
    try:
        words = shlex.split(raw_args or "")
    except ValueError as exc:
        raise ArgumentError(str(exc))
    args, kwargs = [], {}
    for param in rest:
        target = hints.get(param.name, str)
        if param.kind == param.VAR_POSITIONAL:
            args.extend([await _convert_arg(ctx, word, target)
                         for word in words])
            words.clear()
            continue
        if param.kind == param.VAR_KEYWORD:
            continue
        if not words:
            if param.default is not param.empty:
                continue
            raise ArgumentError(param.name)
        if param.kind == param.KEYWORD_ONLY:
            kwargs[param.name] = await _convert_arg(
                ctx, " ".join(words), target)
            words.clear()
        else:
            args.append(await _convert_arg(
                ctx, words.pop(0), target))
    if words:
        raise ArgumentError(" ".join(words))
    return args, kwargs


class Cog:
    """hotaru_sdk Cog: подкласс без аргументов, self.module после
    add_cog, cog_load/cog_unload хуки."""

    def __init__(self, ctx=None):
        self.ctx = ctx
        self._module = None
        self._app = None

    @property
    def module(self):
        if self._module is None:
            raise SDKError("Cog has not been added to a Module")
        return self._module

    async def cog_load(self):
        pass

    async def cog_unload(self):
        pass


class SdkModule:
    """hotaru_sdk Module: cogs/services, setup/teardown.
    teardown() is the module's own hook; the loader calls
    cog_unload on cogs (reversed) before it, like upstream."""

    def __init__(self):
        self.cogs = {}
        self.services = {}
        self._locales = {}

    async def add_cog(self, cog):
        name = type(cog).__name__
        if name in self.cogs:
            raise SDKError("duplicate cog %s" % name)
        cog._module = self
        cog._app = self
        await cog.cog_load()
        self.cogs[name] = cog

    def get_cog(self, name):
        return self.cogs.get(name)

    async def setup(self):
        pass

    async def teardown(self):
        pass


class _SdkUi:
    """hotaru_sdk.ui minimal surface: View/Button containers whose
    bind() produces RCUB inline buttons when possible."""
    class Action:
        def __init__(self, label, style=None, row=0, callback=None):
            self.label, self.style = label, style
            self.row, self.callback = row, callback

    @staticmethod
    def button(*, label, style=None, row=0, callback=None):
        return _SdkUi.Action(label, style, row, callback)

    class View:
        def __init__(self, *actions):
            self.actions = list(actions)

        def add(self, action):
            self.actions.append(action)
            return self

        def bind(self, raw=None):
            return [[{"text": a.label,
                      "callback": a.callback or a.label}]
                    for a in self.actions]

    Pagination = View
    Confirmation = View
    Toggle = View
    Progress = View


def make_hotaru_sdk_shim() -> types.ModuleType:
    mod = types.ModuleType("hotaru_sdk")
    mod.__version__ = "1.0.0"
    mod.Cog = Cog
    mod.Module = SdkModule
    mod.Config = SdkConfig
    mod.field = _sdk_field
    mod.Extension = Extension
    mod.Extensions = Extensions
    mod.command = _sdk_command
    mod.watcher = _sdk_watcher
    mod.listener = _sdk_listener
    mod.task = _sdk_task
    mod.schedule = _sdk_task
    mod.cooldown = _sdk_cooldown
    mod.concurrency = _sdk_concurrency
    mod.check = _sdk_check
    mod.owner_only = _sdk_owner_only
    mod.private_only = _sdk_private_only
    mod.group_only = _sdk_group_only
    for kind in ("group", "subcommand", "screen", "subscribe",
                 "inline", "bot_command", "guest_command", "service",
                 "error", "before_invoke", "after_invoke"):
        setattr(mod, kind, _sdk_named(kind))
    mod.Context = ModuleContext
    mod.ModuleContext = ModuleContext
    mod.Attachment = Attachment
    mod.Invocation = types.SimpleNamespace
    mod.loop = _sdk_task
    mod.inline_handler = _sdk_named("inline")
    mod.callback_handler = _sdk_named("callback")
    mod.SDKError = SDKError
    mod.ArgumentError = ArgumentError
    mod.CheckFailed = CheckFailed
    mod.ui = _SdkUi
    return mod
