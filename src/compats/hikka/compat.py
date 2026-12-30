# Hikka/Heroku compat: loader/validators/utils/types/security/inline.
#
# Audit: audit_full/08-hikka-loader.md + 10-heroku.md. Most P0s of
# those audits (Series/RegExp/Float validators, security.check /
# get_flags, import_lib Library instances, lookup, find_spec) were
# already fixed in the sidecar shim itself; this file finishes the
# remaining loader/validators/utils surface in compats, where the
# dialect facades belong:
#
#   * loader.ModuleConfig/ConfigValue Hikka facade: cfg[missing]
#     is None (MCUB core.* config keeps KeyError), get() falls back
#     to default on None, getdoc/getdef/change_validator/reload/
#     load_from_dict, default validated at construction.
#   * validators.RegExp(pattern, flags, description) positional
#     description + real validator docs.
#   * loader: Safe*Proxy, Placeholder, HerokuReplyMarkup,
#     get_module_hash, set_session_access_hashes, security
#     constants (OWNER/SUDO/.../BITMAP) on loader itself.
#   * decorators: ru_doc/en_doc -> doc_ru/doc_en/__doc_ru__,
#     __inline_handler_kwargs__/__callback_handler_kwargs__,
#     __watcher_tags__, placeholder auto-registration.
#   * Module: commands/heroku_commands/inline_handlers/
#     callback_handlers/watchers (+heroku_*, aiogram_watchers),
#     translator, ui, allclients, request_join, async_init.
#   * allmodules: aliases add/remove, dispatch, get_classname,
#     register_module/load_module (real, from spec/source/file),
#     register/unregister_*, send_config_one/send_ready_one,
#     check_security, reload_translations, translator/bot_client/
#     secure_boot; commands include aliases.
#   * utils: smart_split generator (Hikka signature), escape_
#     non_html strips tags, get_args_raw/split_by/html, check_url
#     scheme+netloc, get_entity_url/get_link username forms,
#     placeholders registry (register/get/unregister/config/help),
#     BASEDIR/USERS_DIR/DOWNLOADS_DIR, wait_for_content_channel,
#     get_topic_id forums cache, real uptime/cpu/platform/git.
#   * Honest submodules instead of stub-finder inventions:
#     log.HerokuException, main.heroku dummy state (ready Event),
#     strings.Strings, compat.geek/geek.compat (real transform),
#     inline.utils (generate_markup/process_buttons/
#     InlineMarkupBuilder/sanitise_text), _internal,
#     _local_storage, tl_cache, web(.core); unknown hikka.* /
#     heroku.* is an ImportError, not a stub class.
#   * heroku.* aliases the SAME module objects as hikka.*
#     (original MCUB: one compat layer, two names), ftg/tgcalls
#     alias herokutl.
#
# Shared-attrs patching: hikka/heroku register before mcub, so
# mutating shared["_attrs"] + _UTILS_ATTRS also fixes the
# rcub_modules.* tree that relative imports (`from .. import
# loader, utils`) resolve to. MCUB modules importing through
# core.lib.loader.module_config keep the MCUB classes untouched.


# ---------------------------------------------------------------------------
# Config facade (hikka_compat/config.py semantics over MCUB classes)
# ---------------------------------------------------------------------------

class _HikkaConfigValue(ConfigValue):
    """ConfigValue(option, default, doc, validator=...): the
    default is validated at construction (original raises on a
    bad default immediately instead of at first save)."""

    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        validator = kwargs.get("validator")
        if validator is None and len(args) > 3:
            validator = args[3]
        if validator is not None and self._default is not None \
                and not callable(self._default):
            self._default = validator.validate(self._default)


class _HikkaModuleConfig(ModuleConfig):
    """Hikka ModuleConfig: missing key reads as None, get()
    returns default for a None value, plus the original method
    surface. Writing an unknown key still raises KeyError."""

    def __init__(self, *items, **kwargs):
        # Mixed form: "key", default, "doc" triples interleaved
        # with ConfigValue/UI items (Heroku modules do this; the
        # shim only accepts pure triples or pure ConfigValues).
        if any(isinstance(i, (ConfigValue, _UiItem))
               for i in items) and any(
                   isinstance(i, str) for i in items):
            converted, index = [], 0
            while index < len(items):
                item = items[index]
                if isinstance(item, str):
                    default = items[index + 1] \
                        if index + 1 < len(items) else None
                    doc = items[index + 2] \
                        if index + 2 < len(items) else None
                    converted.append(_HikkaConfigValue(
                        item, default, doc))
                    index += 3
                else:
                    converted.append(item)
                    index += 1
            items = tuple(converted)
        super().__init__(*items, **kwargs)

    def __getitem__(self, key):
        if key not in self._values:
            return None
        return self._values[key].get_value()

    def get(self, key, default=None):
        if key not in self._values:
            return default
        value = self._values[key].get_value()
        return default if value is None else value

    def getdoc(self, key, message=None):
        cv = self._values.get(key)
        if cv is None:
            return ""
        doc = cv.get_description(self._owner)
        if callable(doc):
            try:
                doc = doc(message)
            except TypeError:
                doc = doc()
        return doc or ""

    def getdef(self, key):
        cv = self._values.get(key)
        return cv.default if cv is not None else None

    def change_validator(self, key, validator):
        if key in self._values:
            self._values[key].validator = validator
        return self

    def reload(self):
        self._sync()
        return self

    def load_from_dict(self, data):
        for key, value in dict(data or {}).items():
            if key.startswith("__mcub_config"):
                continue
            if key in self._values:
                self.set_no_raise(key, value)
        self._sync()
        return self

    @property
    def schema(self):
        result = []
        for item in super().schema:
            cv = self._values.get(item.get("key"))
            if cv is not None:
                item = dict(item)
                item["secret"] = cv.is_secret
                possible = getattr(cv.validator, "possible_values",
                                   None)
                if possible is not None:
                    item["possible_values"] = list(possible)
                    item["choices"] = list(possible)
                separator = getattr(cv.validator, "separator", None)
                if separator is not None:
                    item["separator"] = separator
            result.append(item)
        return result


_HikkaLibraryConfig = _HikkaModuleConfig


# ---------------------------------------------------------------------------
# Validators facade
# ---------------------------------------------------------------------------

class _HikkaRegExp(RegExp):
    """RegExp(pattern, flags=0, description=None): the third
    positional is the doc, not a default value."""

    def __init__(self, pattern, flags=0, description=None, **kw):
        # MCUB form RegExp(pattern, default, flags) vs Hikka
        # RegExp(pattern, flags, description): a str second arg
        # with an int third (or default=/fullmatch= kwargs) is
        # the MCUB default, otherwise it is the Hikka doc.
        if isinstance(flags, str) and (
                isinstance(description, int)
                or "default" in kw or "fullmatch" in kw):
            super().__init__(pattern, flags,
                             flags=description or 0, **kw)
            return
        if isinstance(flags, (dict, str)) and description is None:
            description, flags = flags, 0
        super().__init__(pattern, kw.pop("default", ""),
                         flags=flags or 0, **kw)
        if description is not None:
            self.doc = description if isinstance(description, dict) \
                else {"en": str(description)}


class _HikkaSeries(Series):
    """Series(separator=",", *, validator=None, min_len=None,
    max_len=None): the shim Series takes validator first, so
    Series(",", validator=Integer()) died with "multiple values
    for argument 'validator'". MCUB Series(validator) positional
    still works."""

    def __init__(self, separator=",", *args, validator=None,
                 min_len=None, max_len=None, default=None, **kw):
        if not isinstance(separator, str):
            # MCUB positional validator / default list.
            if validator is None and hasattr(separator, "validate"):
                validator, separator = separator, ","
            elif isinstance(separator, (list, tuple)):
                default, separator = list(separator), ","
        if args and validator is None:
            validator = args[0]
        super().__init__(validator=validator, default=default,
                         min_len=min_len, max_len=max_len,
                         separator=separator, **kw)


_VALIDATOR_DOCS = {
    "Boolean": "boolean value", "Integer": "integer value",
    "Float": "float value", "String": "string value",
    "Choice": "one of allowed values",
    "MultiChoice": "multiple allowed values",
    "Series": "series value", "RegExp": "regexp value",
    "Link": "url value", "Hidden": "hidden value",
    "TelegramID": "telegram id value",
    "EntityLike": "entity-like value", "NoneType": "null value",
    "Union": "union value", "Emoji": "emoji value",
    "RandomLink": "random link value",
}


def _hh_patch_validator_docs():
    for name, doc in _VALIDATOR_DOCS.items():
        cls = globals().get(name)
        if cls is None or getattr(cls, "_hh_doc_patched", False):
            continue
        original_init = cls.__init__

        def make_init(original, text):
            def __init__(self, *args, **kwargs):
                original(self, *args, **kwargs)
                if not getattr(self, "doc", None) \
                        or self.doc == {"en": ""}:
                    self.doc = {"en": text}
            return __init__

        cls.__init__ = make_init(original_init, doc)
        cls._hh_doc_patched = True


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


class SafeClientProxy(_SafeProxy):
    pass


class SafeDatabaseProxy(_SafeProxy):
    pass


class SafeInlineProxy(_SafeProxy):
    pass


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


class HerokuReplyMarkup:
    """types.HerokuReplyMarkup: button rows for inline forms;
    iterable of rows, .buttons/.inline_keyboard views."""

    def __init__(self, buttons=None, *args, **kwargs):
        if buttons is None:
            buttons = kwargs.get("inline_keyboard") or []
        rows = []
        for row in buttons or []:
            if isinstance(row, dict) and "buttons" in row:
                row = row["buttons"]
            rows.append(list(row) if isinstance(row, (list, tuple))
                        else [row])
        self.buttons = rows
        self.inline_keyboard = rows

    def __iter__(self):
        return iter(self.buttons)

    def __len__(self):
        return len(self.buttons)

    def __bool__(self):
        return bool(self.buttons)

    def to_dict(self):
        return {"inline_keyboard": self.buttons}


class _CacheRecord:
    _fields = ()

    def __init__(self, *args, **kwargs):
        for index, field in enumerate(self._fields):
            if field in kwargs:
                setattr(self, field, kwargs[field])
            elif index < len(args):
                setattr(self, field, args[index])
            else:
                setattr(self, field, None)
        for key, value in kwargs.items():
            if key not in self._fields:
                setattr(self, key, value)


class CacheRecordEntity(_CacheRecord):
    _fields = ("id", "entity")


class CacheRecordPerms(_CacheRecord):
    _fields = ("id", "perms", "admin_rights")


class CacheRecordFullChannel(_CacheRecord):
    _fields = ("id", "full_channel", "channel")


class CacheRecordFullUser(_CacheRecord):
    _fields = ("id", "full_user", "user")


def _hh_get_module_hash(module):
    import hashlib
    origin = getattr(module, "__origin__", "") or ""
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
    pass


def _hh_geek_compat(code):
    """geek.compat(code): GeekTG -> Hikka import rewrites
    (original hikka_compat/geek.py, verbatim rules)."""
    return "\n".join(
        re.sub(
            r"^( *)from \.\.inline import (.+)$",
            r"\1from ..inline.types import \2",
            re.sub(
                r"^( *)from \.\.inline import rand[^,]*$",
                r"\1from ..utils import rand",
                re.sub(
                    r"^( *)from \.\.inline import rand, ?(.+)$",
                    r"\1from ..inline.types import \2\n"
                    r"\1from ..utils import rand",
                    re.sub(
                        r"^( *)from \.\.inline import (.+), ?rand[^,]*$",
                        r"\1from ..inline.types import \2\n"
                        r"\1from ..utils import rand",
                        re.sub(
                            r"^( *)from \.\.inline import (.+), ?rand, ?(.+)$",
                            r"\1from ..inline.types import \2, \3\n"
                            r"\1from ..utils import rand",
                            line.replace(
                                "GeekInlineQuery", "InlineQuery"
                            ).replace("self.inline._bot",
                                      "self.inline.bot"),
                            flags=re.M),
                        flags=re.M),
                    flags=re.M),
                flags=re.M),
            flags=re.M)
        for line in str(code).splitlines())


# ---------------------------------------------------------------------------
# Utils (hikka_compat/utils.py semantics)
# ---------------------------------------------------------------------------

def _hh_get_args_raw(message):
    args = getattr(message, "args", None)
    if isinstance(args, str) and args:
        return args.strip()
    text = getattr(message, "raw_text", None) \
        or getattr(message, "text", "") or ""
    parts = str(text).split(maxsplit=1)
    return parts[1].strip() if len(parts) > 1 else ""


def _hh_get_args(message):
    return [item for item in _hh_get_args_raw(message).split()
            if item]


def _hh_get_args_split_by(message, separator):
    return [part.strip()
            for part in _hh_get_args_raw(message).split(separator)
            if part.strip()]


def _hh_get_args_html(message):
    return _escape_html(_hh_get_args_raw(message))


def _hh_escape_non_html(text):
    """Strip every tag, then escape what is left (Hikka)."""
    return _escape_html(re.sub(r"<[^>]+>", "",
                               "" if text is None else str(text)))


def _hh_check_url(url):
    try:
        parsed = urlparse(str(url))
    except Exception:
        return False
    return bool(parsed.scheme and parsed.netloc)


def _hh_get_entity_url(entity, openmessage=False):
    if entity is None:
        return ""
    username = getattr(entity, "username", None)
    if username:
        return "tg://resolve?domain=%s" % username
    uid = entity if isinstance(entity, int) \
        else getattr(entity, "id", entity)
    if uid:
        return ("tg://openmessage?id=%s" % uid if openmessage
                else "tg://user?id=%s" % uid)
    return ""


def _hh_get_link(user):
    username = getattr(user, "username", None)
    if username:
        return "https://t.me/%s" % username
    uid = user if isinstance(user, int) else getattr(user, "id", user)
    return "tg://user?id=%s" % uid


def _hh_smart_split(text, entities=None, length=4096,
                    split_on=("\n", " "), min_length=1):
    """Generator splitting on newline/space boundaries. The old
    RCUB positional form smart_split(text, length) still works:
    an int second argument is the length, not entities."""
    if isinstance(entities, int) and not isinstance(entities, bool):
        length = entities
    del min_length
    text = "" if text is None else str(text)
    if not text:
        yield ""
        return
    if not length or length < 1:
        length = 4096
    remaining = text
    while remaining:
        if len(remaining) <= length:
            yield remaining
            break
        chunk = remaining[:length]
        cut = max(chunk.rfind(split_on[0]),
                  chunk.rfind(split_on[-1]))
        if cut <= 0:
            cut = length
        yield remaining[:cut]
        remaining = remaining[cut:].lstrip()


def _hh_placeholder_entry(value):
    if isinstance(value, dict):
        return value
    return {"module_name": None, "callback": value,
            "description": None}


def _hh_register_placeholder(placeholder, callback=None,
                             description=None, **kwargs):
    """utils.register_placeholder(name, callback, description):
    registry entry {module_name, callback, description}; also
    usable as a decorator register_placeholder(name)."""
    if callback is None:
        def decorator(func):
            _hh_register_placeholder(placeholder, func, description)
            return func
        return decorator
    owner = getattr(callback, "__self__", None)
    module_name = kwargs.get("module_name") \
        or getattr(owner, "_module_name", None) \
        or getattr(owner, "name", None) \
        or (type(owner).__name__ if owner is not None else None)
    _PLACEHOLDERS[str(placeholder)] = {
        "module_name": module_name,
        "callback": callback,
        "description": description,
    }
    return True


async def _hh_get_placeholders(data, custom_message=None):
    """async get_placeholders(data, custom_message): fill data
    with {placeholder} values the message actually references.
    With no message, fill every registered placeholder."""
    if not isinstance(data, dict):
        data = {}
    for placeholder, entry in list(_PLACEHOLDERS.items()):
        if custom_message is not None \
                and ("{%s}" % placeholder) not in str(custom_message):
            continue
        callback = _hh_placeholder_entry(entry)["callback"]
        try:
            value = callback(data)
        except TypeError:
            try:
                value = callback()
            except TypeError:
                continue
        value = await _maybe_await(value)
        data[placeholder] = str(value)
    return data


def _hh_unregister_placeholders(module_name=None, *args, **kwargs):
    removed = 0
    for name in list(_PLACEHOLDERS):
        entry = _hh_placeholder_entry(_PLACEHOLDERS[name])
        if module_name is None \
                or entry.get("module_name") == module_name \
                or name == module_name:
            del _PLACEHOLDERS[name]
            removed += 1
    return removed


def _hh_config_placeholders():
    if not _PLACEHOLDERS:
        return None
    return "\n".join(
        "{%s} - %s" % (
            name,
            _hh_placeholder_entry(entry).get("description")
            or "No docs")
        for name, entry in _PLACEHOLDERS.items())


def _hh_help_placeholders(module_name=None, module=None):
    prefix = "• "
    return [
        "%s {%s} - %s" % (
            prefix, name,
            _hh_placeholder_entry(entry).get("description")
            or "No docs")
        for name, entry in _PLACEHOLDERS.items()
        if module_name is None
        or _hh_placeholder_entry(entry).get("module_name")
        == module_name]


def _hh_get_placeholder(key, default=""):
    entry = _PLACEHOLDERS.get(key)
    if entry is None:
        return default
    callback = _hh_placeholder_entry(entry)["callback"]
    return callback if callback is not None else default


async def _hh_wait_for_content_channel(db, timeout=0):
    del timeout
    try:
        return db.get("heroku.forums", "channel_id", None)
    except Exception:
        return None


async def _hh_get_topic_id(db, topic_name):
    try:
        topics = db.get("heroku.forums", "topics", {}) or {}
    except Exception:
        return None
    if isinstance(topics, dict):
        if topic_name in topics:
            return topics[topic_name]
        for value in topics.values():
            if isinstance(value, dict) and topic_name in value:
                return value[topic_name]
    return None


def _hh_formatted_uptime():
    total = _utils_uptime()
    days, remainder = divmod(total, 86400)
    hours, remainder = divmod(remainder, 3600)
    minutes, seconds = divmod(remainder, 60)
    clock = "%d:%02d:%02d" % (hours, minutes, seconds)
    return "%d day(s), %s" % (days, clock) if days else clock


def _hh_get_cpu_usage():
    try:
        with open("/proc/loadavg", encoding="utf-8") as f:
            load = float(f.read().split()[0])
        cpus = os.cpu_count() or 1
        return "%.2f" % min(100.0, load / cpus * 100.0)
    except Exception:
        return "0.00"


def _hh_platform_name():
    import platform
    if "LAVHOST" in os.environ:
        return "lavHost %s" % os.environ["LAVHOST"]
    system = platform.system()
    if system == "Windows":
        return "Windows"
    if system == "Darwin":
        return "MacOS"
    if "DOCKER" in os.environ:
        return "Docker"
    return system or "VDS"


def _hh_git(args):
    try:
        import subprocess
        base = os.path.dirname(os.path.abspath(_DB_PATH))
        out = subprocess.run(
            ["git"] + args, cwd=base, capture_output=True,
            text=True, timeout=3)
        return out.stdout.strip() if out.returncode == 0 else ""
    except Exception:
        return ""


def _hh_get_git_hash():
    return _hh_git(["rev-parse", "HEAD"]) or False


def _hh_patch_utils_attrs():
    base = os.path.dirname(os.path.abspath(_DB_PATH))
    _UTILS_ATTRS.update({
        "get_args": _hh_get_args,
        "get_args_raw": _hh_get_args_raw,
        "get_args_split_by": _hh_get_args_split_by,
        "get_args_html": _hh_get_args_html,
        "escape_non_html": _hh_escape_non_html,
        "check_url": _hh_check_url,
        "is_url": _hh_check_url,
        "get_entity_url": _hh_get_entity_url,
        "get_link": _hh_get_link,
        "smart_split": _hh_smart_split,
        "register_placeholder": _hh_register_placeholder,
        "unregister_placeholders": _hh_unregister_placeholders,
        "unregister_placeholder": _hh_unregister_placeholders,
        "get_placeholders": _hh_get_placeholders,
        "get_placeholder": _hh_get_placeholder,
        "config_placeholders": _hh_config_placeholders,
        "help_placeholders": _hh_help_placeholders,
        "module_placeholders": _hh_help_placeholders,
        "wait_for_content_channel": _hh_wait_for_content_channel,
        "get_topic_id": _hh_get_topic_id,
        "formatted_uptime": _hh_formatted_uptime,
        "get_cpu_usage": _hh_get_cpu_usage,
        "get_platform_name": _hh_platform_name,
        "get_named_platform": _hh_platform_name,
        "get_platform_emoji": lambda: "🪐",
        "get_named_platform_emoji": lambda: "🪐",
        "get_git_hash": _hh_get_git_hash,
        "get_commit_url": lambda: "",
        "get_git_status": lambda: _hh_git(["status", "--porcelain"]),
        "get_last_commit_message":
            lambda: _hh_git(["log", "-1", "--pretty=%s"]),
        "get_commit_count":
            lambda: int(_hh_git(["rev-list", "--count", "HEAD"])
                        or 0),
        "get_git_info": lambda: {
            "hash": _hh_get_git_hash(),
            "branch": _hh_git(["rev-parse", "--abbrev-ref",
                               "HEAD"])},
        "is_up_to_date": lambda: True,
        "BASEDIR": base,
        "USERS_DIR": base,
        "DOWNLOADS_DIR": os.path.join(base, "downloads"),
    })


# ---------------------------------------------------------------------------
# Decorators: doc mapping, per-kind kwargs, watcher tags, placeholder
# ---------------------------------------------------------------------------

def _hh_wrap_decorator(original, kind):
    """Wrap a shim hikka decorator so kwargs land in the
    original attribute names: __<kind>_kwargs__, ru_doc ->
    doc_ru/__doc_ru__, en_doc -> doc_en/__doc__ (registration
    reads doc/doc_ru/doc_en for .man)."""

    def factory(*args, **kwargs):
        def decorator(func):
            result = original(*args, **kwargs)(func) \
                if args or kwargs else original(func)
            func = result if callable(result) else func
            setattr(func, "__%s_kwargs__" % kind, dict(kwargs))
            if kind != "command":
                # __command_kwargs__ belongs to commands only; an
                # inline/callback decorator must not overwrite it.
                if "__command_kwargs__" in func.__dict__ \
                        and not getattr(func, "__hikka_command__",
                                        False):
                    del func.__dict__["__command_kwargs__"]
            if "ru_doc" in kwargs:
                func.__doc_ru__ = kwargs["ru_doc"]
                func.doc_ru = kwargs["ru_doc"]
            if "en_doc" in kwargs:
                func.doc_en = kwargs["en_doc"]
                if not func.__doc__:
                    func.__doc__ = kwargs["en_doc"]
            return func

        if args and callable(args[0]) and not kwargs:
            return decorator(args[0])
        return decorator

    return factory


def _hh_wrap_watcher(original):
    def factory(*args, **kwargs):
        def decorator(func):
            result = original(*args, **kwargs)(func) \
                if args or kwargs else original(func)
            func = result if callable(result) else func
            func.__watcher_tags__ = tuple(
                a for a in args if isinstance(a, str))
            return func

        if args and callable(args[0]) and not kwargs:
            return decorator(args[0])
        return decorator

    return factory


class _HikkaPlaceholder:
    """@loader.placeholder: method name becomes {name}; the
    callback is registered immediately and resolves the live
    module instance at call time (registration in the original
    happens at load, when the instance exists)."""

    def __call__(self, func=None, description=None):
        if func is None or isinstance(func, str):
            desc = func if isinstance(func, str) else description

            def decorator(fn):
                return self._register(fn, desc)

            return decorator
        return self._register(func, description)

    def _register(self, func, description=None):
        meta = list(getattr(func, "__custom_placeholders__", []))
        meta.append({"key": func.__name__,
                     "description": description})
        func.__custom_placeholders__ = meta
        func.is_placeholder = True

        async def callback(data=None, _func=func):
            for instance in list(_STATE.instances):
                bound = getattr(instance, _func.__name__, None)
                if bound is not None and getattr(
                        bound, "__func__", None) is _func:
                    try:
                        return await _maybe_await(bound(data))
                    except TypeError:
                        return await _maybe_await(bound())
            return ""

        callback.__name__ = func.__name__
        _PLACEHOLDERS[func.__name__] = {
            "module_name": None,
            "callback": callback,
            "description": description,
        }
        return func


_hh_placeholder = _HikkaPlaceholder()


# ---------------------------------------------------------------------------
# Module surface: commands/watchers dicts, translator, ui, ...
# ---------------------------------------------------------------------------

def _hh_get_members(module, ending, attribute=None, strict=False):
    result = {}
    for method_name in dir(type(module)):
        if isinstance(getattr(type(module), method_name, None),
                      property):
            continue
        method = getattr(module, method_name, None)
        if not callable(method):
            continue
        matches_ending = (method_name == ending) if strict \
            else method_name.endswith(ending)
        matches_attr = bool(attribute
                            and getattr(method, attribute, False))
        if not matches_ending and not matches_attr:
            continue
        key = (method_name.rsplit(ending, maxsplit=1)[0]
               if matches_ending else method_name).lower()
        result[key or method_name.lower()] = method
    return result


class _CompatUI:
    def __init__(self, module):
        self.main = module

    def emoji(self, key):
        themes = getattr(self.main, "THEMES", None)
        config = getattr(self.main, "config", None) or {}
        theme = config.get("theme") if hasattr(config, "get") \
            else None
        if isinstance(themes, dict):
            theme_map = themes.get(theme) \
                or themes.get("default") or {}
            if isinstance(theme_map, dict) and key in theme_map:
                return str(theme_map[key])
        try:
            value = self.main.strings[key]
            if isinstance(value, str) and "emoji" in value:
                return value
        except Exception:
            pass
        return ""


def _hh_build_ui(module):
    module_obj = sys.modules.get(type(module).__module__)
    ui_cls = getattr(module_obj,
                     "%sUI" % type(module).__name__, None)
    if callable(ui_cls):
        try:
            return ui_cls(module)
        except Exception:
            pass
    return _CompatUI(module)


def _hh_patch_module_class(cls):
    if getattr(cls, "_hh_patched", False):
        return
    cls._hh_patched = True

    def members(ending, attribute=None, strict=False):
        def getter(self):
            return _hh_get_members(self, ending, attribute, strict)

        def setter(self, _value):
            pass

        return property(getter, setter)

    cls.commands = members("cmd", "is_command")
    cls.heroku_commands = members("cmd", "is_command")
    cls.inline_handlers = members("_inline_handler",
                                  "is_inline_handler")
    cls.heroku_inline_handlers = members("_inline_handler",
                                         "is_inline_handler")
    cls.callback_handlers = members("_callback_handler",
                                    "is_callback_handler")
    cls.heroku_callback_handlers = members("_callback_handler",
                                           "is_callback_handler")
    cls.watchers = members("watcher", "is_watcher", strict=True)
    cls.heroku_watchers = members("watcher", "is_watcher",
                                  strict=True)
    cls.aiogram_watchers = members("aiogram_watcher")

    def _translator_getter(self):
        return globals().get("_translator")

    cls.translator = property(_translator_getter)

    def _ui_getter(self):
        ui = self.__dict__.get("_hh_ui")
        if ui is None:
            ui = _hh_build_ui(self)
            object.__setattr__(self, "_hh_ui", ui)
        return ui

    def _ui_setter(self, value):
        object.__setattr__(self, "_hh_ui", value)

    cls.ui = property(_ui_getter, _ui_setter)

    def _allclients_getter(self):
        ref = getattr(self, "allmodules", None)
        return getattr(ref, "allclients", []) or []

    if "allclients" not in cls.__dict__:
        cls.allclients = property(_allclients_getter)

    async def request_join(self, *args, **kwargs):
        return True

    async def async_init(self):
        return None

    cls.request_join = request_join
    cls.async_init = async_init
    cls._db_owner = property(
        lambda self: getattr(self, "name", type(self).__name__))
    cls._module_name = property(
        lambda self: getattr(self, "_rcub_stem", None)
        or getattr(self, "name", type(self).__name__))


# ---------------------------------------------------------------------------
# Strings: external_strings, dict values by language, prefix
# groups, literal \n unescape, ua alias
# ---------------------------------------------------------------------------

def _hh_unescape(value):
    if isinstance(value, str) and "\\n" in value:
        return value.replace("\\n", "\n")
    return value


def _hh_patch_strings():
    if getattr(Strings, "_hh_patched", False):
        return
    Strings._hh_patched = True
    original_lookup = Strings._lookup
    original_call = Strings.__call__

    def _external(self):
        return self.__dict__.setdefault("_external_strings", {})

    Strings.external_strings = property(
        _external,
        lambda self, value: self.__dict__.__setitem__(
            "_external_strings", dict(value or {})))

    def _lookup(self, key):
        external = self.__dict__.get("_external_strings") or {}
        if key in external:
            return _hh_unescape(external[key])
        value = original_lookup(self, key)
        if value is None:
            # {"k": {"en": ..., "ru": ...}} language table: the
            # shim absorbed it as a group; pick the locale when
            # every group key is a language code.
            table = self._group_table(key) or {}
            langs = {"en", "ru", "uk", "ua", "de", "jp", "uz",
                     "kk", "be", "es", "fr", "it", "pt", "tr"}
            if table and set(table) <= langs:
                for locale in (self.locale, "ru", "en"):
                    if locale in table:
                        return _hh_unescape(table[locale])
                return next(iter(table.values()))
            return None
        return _hh_unescape(value)

    def _prefix_group(self, key):
        prefix = str(key) + "_"
        merged = {}
        for source in (self._flat,
                       self._nested.get(self.locale) or {}):
            for name, value in source.items():
                if name.startswith(prefix) \
                        and isinstance(value, str):
                    merged[name[len(prefix):]] = _hh_unescape(value)
        if not merged:
            return None
        group = Strings(name=self._name, lang=self.locale,
                        langpack=False)
        group._flat = merged
        group._sync()
        return group

    def __call__(self, key, *args, **kwargs):
        if self._lookup(key) is None:
            group = self._group(key) or _prefix_group(self, key)
            if group is not None:
                return group
        return original_call(self, key, *args, **kwargs)

    Strings._lookup = _lookup
    Strings.__call__ = __call__
    Strings._prefix_group = _prefix_group


def _hh_patch_build_strings():
    if getattr(_BaseModule, "_hh_strings_patched", False):
        return
    _BaseModule._hh_strings_patched = True
    original = _BaseModule._build_strings

    def _build_strings(self):
        strings = original(self)
        # Hikka spells Ukrainian strings_ua; shim _LANGS has uk.
        table = _class_attr(type(self), "strings_ua")
        if isinstance(table, dict) and table:
            strings._absorb_table("uk", table)
            strings._sync()
        return strings

    _BaseModule._build_strings = _build_strings


# ---------------------------------------------------------------------------
# allmodules: aliases/dispatch/register_*/load_module/...
# ---------------------------------------------------------------------------

async def _hh_load_source_module(source, stem, origin=""):
    """Exec module source as rcub_modules.loaded.<stem>,
    instantiate, register and run lifecycle (the _load_all
    per-file path, minus pip deps). Returns the instance(s)."""
    stem = re.sub(r"[^0-9A-Za-z_]+", "_", str(stem)).strip("_") \
        or "extmod"
    mod_name = "rcub_modules.loaded." + stem
    module = types.ModuleType(mod_name)
    module.__package__ = "rcub_modules.loaded"
    module.__file__ = origin or ("<%s>" % stem)
    module.__spec__ = importlib.util.spec_from_loader(
        mod_name, loader=None, origin=module.__file__)
    sys.modules[mod_name] = module
    previous_module = _STATE.current_module
    _STATE.current_module = stem
    _STATE.pending_registrations = []
    instances = []
    try:
        exec(compile(source, module.__file__, "exec"),
             module.__dict__)
        for obj in list(vars(module).values()):
            if not inspect.isclass(obj) \
                    or getattr(obj, "__module__", None) != mod_name \
                    or not issubclass(obj, _BaseModule) \
                    or obj in (_BaseModule, ModuleBase, HikkaModule,
                               Library):
                continue
            if issubclass(obj, Library):
                lib = obj()
                if not getattr(lib, "_rcub_setup", False):
                    _BaseModule.__init__(lib)
                lib.internal_init()
                if lib not in _LIBRARIES:
                    _LIBRARIES.append(lib)
                instances.append(lib)
                continue
            try:
                instance = obj()
            except TypeError:
                instance = obj(_KERNEL, _CLIENT, _REGISTER)
            if not getattr(instance, "_rcub_setup", False):
                _BaseModule.__init__(instance)
            instance._rcub_stem = stem
            instance._bind_config()
            # Reloading the same stem replaces the old instance.
            for old in [i for i in _STATE.instances
                        if getattr(i, "_rcub_stem", None) == stem
                        and i is not instance]:
                await _unload_instance(old)
            _STATE.instances.append(instance)
            _register_instance(instance)
            instances.append(instance)
        if "_register_module_level_functions" in globals():
            _register_module_level_functions(module, stem)
        lifecycle = _apply_pending(stem) \
            if "_apply_pending" in globals() else []
        errors = []
        for instance in instances:
            if not isinstance(instance, Library):
                await _run_lifecycle(instance, stem, errors)
        for _round in range(4):
            if not _STATE.pending_registrations:
                break
            lifecycle.extend(_apply_pending(stem))
        if errors:
            _log("register_module %s: %s" % (stem, errors))
    finally:
        _STATE.pending_registrations = []
        _STATE.current_module = previous_module
    return instances


async def _hh_register_module(spec=None, *args, **kwargs):
    """allmodules.register_module(spec): spec is a module spec
    (loader.get_source/get_data), a source string, a path, or
    None with origin=... Returns the instance or None."""
    origin = kwargs.get("origin") or getattr(spec, "origin", "") \
        or ""
    source = kwargs.get("source")
    if isinstance(spec, str):
        if "\n" in spec or "class " in spec:
            source = spec
        else:
            origin = origin or spec
    if source is None and spec is not None \
            and not isinstance(spec, str):
        loader_obj = getattr(spec, "loader", None)
        for getter, arg in (
                ("get_source", getattr(spec, "name", None)),
                ("get_data", getattr(spec, "origin", None)
                 or getattr(spec, "name", ""))):
            fn = getattr(loader_obj, getter, None)
            if fn is None:
                continue
            try:
                source = fn(arg)
            except Exception:
                source = None
            if source:
                break
    if isinstance(source, bytes):
        source = source.decode("utf-8", "replace")
    if not source and origin and os.path.isfile(origin):
        with open(origin, encoding="utf-8") as f:
            source = f.read()
    if not source:
        return _ALLMODULES.lookup(
            os.path.splitext(os.path.basename(origin))[0]) \
            if origin else None
    stem = kwargs.get("module_name") \
        or getattr(spec, "name", "") \
        or os.path.splitext(os.path.basename(origin))[0] \
        or "extmod"
    stem = str(stem).split(".")[-1]
    instances = await _hh_load_source_module(source, stem, origin)
    return instances[0] if instances else None


async def _hh_load_module(path=None, module_name=None, *args,
                          **kwargs):
    """allmodules.load_module(path, module_name): load a .py
    file (or source string) and return True/instance."""
    source = kwargs.get("source")
    origin = ""
    if isinstance(path, str) and ("\n" in path or "class " in path):
        source = path
    elif path:
        origin = str(path)
    if source is None and origin:
        if not os.path.isfile(origin):
            candidate = os.path.join(_MODULES_DIR, origin)
            origin = candidate if os.path.isfile(candidate) \
                else origin
        if not os.path.isfile(origin):
            return False
        with open(origin, encoding="utf-8") as f:
            source = f.read()
    if not source:
        return False
    stem = module_name or os.path.splitext(
        os.path.basename(origin))[0] or "extmod"
    instances = await _hh_load_source_module(source, stem, origin)
    return instances[0] if instances else False


def _hh_commands_with_aliases():
    result = {name: entry["handler"]
              for name, entry in _STATE.commands.items()}
    for alias, target in _STATE.aliases.items():
        entry = _STATE.commands.get(target)
        if entry is not None:
            result.setdefault(alias, entry["handler"])
    return result


def _hh_patch_allmodules(cls, restrict_aliases=False):
    if getattr(cls, "_hh_patched", False):
        return
    cls._hh_patched = True
    cls.commands = property(lambda self: _hh_commands_with_aliases())
    cls.aliases = property(lambda self: dict(_STATE.aliases))
    cls.translator = property(
        lambda self: globals().get("_translator"))
    cls.bot_client = property(
        lambda self: getattr(_KERNEL, "bot_client", None))
    cls.secure_boot = False
    if "allclients" not in cls.__dict__:
        cls.allclients = property(lambda self: [])
    if "inline_handlers" not in cls.__dict__:
        cls.inline_handlers = property(
            lambda self: dict(_STATE.inline_handlers))
    if "callback_handlers" not in cls.__dict__:
        cls.callback_handlers = property(lambda self: {
            entry["name"]: entry["handler"]
            for entry in _STATE.callback_handlers})
    if "watchers" not in cls.__dict__:
        cls.watchers = property(lambda self: list(_STATE.watchers))
    if "libraries" not in cls.__dict__:
        cls.libraries = property(lambda self: list(_LIBRARIES))

    def _own_command(self, command):
        if not restrict_aliases:
            return True
        entry = _STATE.commands.get(str(command).lower())
        owner = object.__getattribute__(self, "_instance") \
            if hasattr(self, "_instance") else None
        return entry is not None and owner is not None \
            and entry.get("module") == getattr(owner, "name", None)

    def add_alias(self, alias, command, *args):
        alias = str(alias).strip().lower().lstrip(".")
        command = str(command).strip().lower().lstrip(".")
        if not alias or not command:
            return False
        if command not in _STATE.commands:
            return False
        if not _own_command(self, command):
            return False
        _STATE.aliases[alias] = command
        return True

    def add_aliases(self, aliases):
        return sum(int(self.add_alias(alias, command))
                   for alias, command in (aliases or {}).items())

    def remove_alias(self, alias):
        alias = str(alias).strip().lower().lstrip(".")
        if alias not in _STATE.aliases:
            return False
        if restrict_aliases and not _own_command(
                self, _STATE.aliases[alias]):
            return False
        del _STATE.aliases[alias]
        return True

    def get_classname(self, module):
        if isinstance(module, str):
            found = _ALLMODULES.lookup(module)
            return type(found).__name__ if found else module
        return type(module).__name__

    def dispatch(self, command):
        command = str(command).strip().lower().lstrip(".")
        commands = _hh_commands_with_aliases()
        if command in commands:
            target = _STATE.aliases.get(command, command)
            return target, commands[command]
        return command, None

    async def register_all(self, no_external=False):
        del no_external
        return list(_STATE.instances)

    def register_commands(self, instance):
        count = 0
        for name, method in _hh_get_members(
                instance, "cmd", "is_command").items():
            _register_command(name, method,
                              getattr(instance, "name", "module"),
                              {}, getattr(method, "security", 0))
            count += 1
        return count

    def unregister_commands(self, instance, *args):
        removed = 0
        for name in list(_STATE.commands):
            if _STATE.commands[name].get("module") == getattr(
                    instance, "name", None):
                del _STATE.commands[name]
                removed += 1
        return removed

    def register_inline_stuff(self, instance):
        count = 0
        for name, method in _hh_get_members(
                instance, "_inline_handler",
                "is_inline_handler").items():
            _STATE.inline_handlers[name] = {
                "handler": method,
                "module": getattr(instance, "name", "module"),
                "name": name,
                "security": getattr(method, "security", 0)}
            count += 1
        return count

    def unregister_inline_stuff(self, instance, *args):
        removed = 0
        for name in list(_STATE.inline_handlers):
            if _STATE.inline_handlers[name].get("module") == \
                    getattr(instance, "name", None):
                del _STATE.inline_handlers[name]
                removed += 1
        return removed

    def register_watchers(self, instance):
        return len(_hh_get_members(instance, "watcher",
                                   "is_watcher", strict=True))

    def unregister_watchers(self, instance, *args):
        before = len(_STATE.watchers)
        _STATE.watchers = [
            w for w in _STATE.watchers
            if w.get("module") != getattr(instance, "name", None)]
        return before - len(_STATE.watchers)

    def register_raw_handlers(self, instance):
        return sum(
            1 for name in dir(instance)
            if callable(getattr(instance, name, None))
            and getattr(getattr(instance, name),
                        "is_raw_handler", False))

    def unregister_raw_handlers(self, instance, *args):
        return True

    def send_config_one(self, instance):
        config = getattr(instance, "config", None)
        if not config:
            return False
        saved = {}
        for owner in (getattr(instance, "name", None),
                      type(instance).__name__):
            if not owner:
                continue
            try:
                data = _DB.get(owner, "__config__", {}) or {}
            except Exception:
                data = {}
            if isinstance(data, dict):
                saved.update(data)
        for option in list(getattr(config, "_values", {}) or {}):
            env_key = "%s.%s" % (type(instance).__name__, option)
            if env_key in os.environ:
                saved[option] = os.environ[env_key]
        for option, value in saved.items():
            try:
                config.set_no_raise(option, value)
            except Exception:
                continue
        return True

    async def send_ready_one(self, instance, *args, **kwargs):
        try:
            await _maybe_await(_call_with_arity(
                instance.client_ready, _CLIENT, _DB))
        except Exception:
            return False
        return True

    async def check_security(self, message, func):
        checker = SecurityChecker(_CLIENT, _DB)
        return bool(await checker.check(func, message))

    async def reload_translations(self):
        try:
            clear_langpacks_cache()
        except Exception:
            pass
        return True

    cls.add_alias = add_alias
    cls.add_aliases = add_aliases
    cls.remove_alias = remove_alias
    cls.get_classname = get_classname
    cls.dispatch = dispatch
    cls.register_module = staticmethod(_hh_register_module)
    cls.load_module = staticmethod(_hh_load_module)
    cls.register_all = register_all
    cls.register_commands = register_commands
    cls.unregister_commands = unregister_commands
    cls.register_inline_stuff = register_inline_stuff
    cls.unregister_inline_stuff = unregister_inline_stuff
    cls.register_watchers = register_watchers
    cls.unregister_watchers = unregister_watchers
    cls.register_raw_handlers = register_raw_handlers
    cls.unregister_raw_handlers = unregister_raw_handlers
    cls.send_config_one = send_config_one
    cls.send_ready_one = send_ready_one
    cls.check_security = check_security
    cls.reload_translations = reload_translations


# ---------------------------------------------------------------------------
# Shared patch + per-top registration
# ---------------------------------------------------------------------------

_HH_KNOWN_SUBMODULES = frozenset(
    "loader utils security validators types inline inline.types "
    "inline.utils geek compat compat.geek translations strings "
    "main version libraries log _internal _local_storage "
    "tl_cache web web.core client".split())


def _hh_patch_stub_finder():
    """Unknown hikka.*/heroku.* -> ImportError (audit 10 P0-4:
    the stub finder masked missing submodules as working
    classes). Known tree + libraries.<uuid> still resolve."""
    finder_cls = globals().get("_StubFinder")
    if finder_cls is None or getattr(finder_cls, "_hh_patched",
                                     False):
        return
    finder_cls._hh_patched = True
    original = finder_cls.find_spec

    def find_spec(self, fullname, path=None, target=None):
        for top in ("hikka.", "heroku."):
            if fullname.startswith(top):
                rest = fullname[len(top):]
                if rest in _HH_KNOWN_SUBMODULES \
                        or rest.startswith("libraries."):
                    return original(self, fullname, path, target)
                return None
        return original(self, fullname, path, target)

    finder_cls.find_spec = find_spec
    # Relative imports resolve to rcub_modules.*: allow the
    # Hikka/Heroku-only submodules there too.
    known = getattr(finder_cls, "_ELYS_KNOWN", frozenset())
    finder_cls._ELYS_KNOWN = known | _HH_KNOWN_SUBMODULES


def _hh_patch_shared(shared):
    if shared.get("_hh_patched"):
        return
    shared["_hh_patched"] = True
    _hh_patch_validator_docs()
    _hh_patch_utils_attrs()
    _hh_patch_module_class(HikkaModule)
    _hh_patch_module_class(Library)
    _hh_patch_strings()
    _hh_patch_build_strings()
    _hh_patch_allmodules(_AllModules)
    proxy_cls = globals().get("_ModuleAllModulesProxy")
    if proxy_cls is not None:
        _hh_patch_allmodules(proxy_cls, restrict_aliases=True)
    _hh_patch_stub_finder()
    validators.RegExp = _HikkaRegExp
    validators.Series = _HikkaSeries
    # _register_top_package hardcodes the global RegExp into
    # every <top>.validators module; point it at the facade so
    # hikka/heroku/rcub_modules all get the Hikka signature.
    globals()["RegExp"] = _HikkaRegExp
    globals()["Series"] = _HikkaSeries

    loader_attrs, security_attrs, types_attrs = shared["_attrs"]
    loader_attrs.update({
        "ModuleConfig": _HikkaModuleConfig,
        "LibraryConfig": _HikkaLibraryConfig,
        "ConfigValue": _HikkaConfigValue,
        "SafeAllModulesProxy": SafeAllModulesProxy,
        "SafeClientProxy": SafeClientProxy,
        "SafeDatabaseProxy": SafeDatabaseProxy,
        "SafeInlineProxy": SafeInlineProxy,
        "Placeholder": _HikkaPlaceholder,
        "HerokuReplyMarkup": HerokuReplyMarkup,
        "get_module_hash": _hh_get_module_hash,
        "set_session_access_hashes": _hh_set_session_access_hashes,
        "command": _hh_wrap_decorator(hikka_command, "command"),
        "inline_handler": _hh_wrap_decorator(
            hikka_inline_handler, "inline_handler"),
        "callback_handler": _hh_wrap_decorator(
            hikka_callback_handler, "callback_handler"),
        "debug_method": _hh_wrap_decorator(
            hikka_debug_method, "debug_method"),
        "watcher": _hh_wrap_watcher(hikka_watcher),
        "placeholder": _hh_placeholder,
    })
    for name in ("OWNER", "SUDO", "SUPPORT", "GROUP_OWNER",
                 "GROUP_ADMIN", "GROUP_MEMBER", "PM", "EVERYONE",
                 "ALL", "BITMAP", "DEFAULT_PERMISSIONS",
                 "PUBLIC_PERMISSIONS", "GROUP_ADMIN_ANY",
                 "GROUP_ADMIN_ADD_ADMINS",
                 "GROUP_ADMIN_CHANGE_INFO",
                 "GROUP_ADMIN_BAN_USERS",
                 "GROUP_ADMIN_DELETE_MESSAGES",
                 "GROUP_ADMIN_PIN_MESSAGES",
                 "GROUP_ADMIN_INVITE_USERS"):
        if name in security_attrs:
            loader_attrs[name] = security_attrs[name]
    types_attrs.update({
        "ModuleConfig": _HikkaModuleConfig,
        "LibraryConfig": _HikkaLibraryConfig,
        "ConfigValue": _HikkaConfigValue,
        "SafeAllModulesProxy": SafeAllModulesProxy,
        "SafeClientProxy": SafeClientProxy,
        "SafeDatabaseProxy": SafeDatabaseProxy,
        "SafeInlineProxy": SafeInlineProxy,
        "InlineProxy": SafeInlineProxy,
        "DbProxy": SafeDatabaseProxy,
        "HerokuReplyMarkup": HerokuReplyMarkup,
        "CacheRecord": CacheRecordEntity,
        "CacheRecordEntity": CacheRecordEntity,
        "CacheRecordPerms": CacheRecordPerms,
        "CacheRecordFullChannel": CacheRecordFullChannel,
        "CacheRecordFullUser": CacheRecordFullUser,
    })


class _InlineMarkupBuilder:
    """inline.utils.InlineMarkupBuilder: collect rows, build()
    returns pressable markup via the inline proxy."""

    def __init__(self, buttons=None):
        self.rows = [list(row) for row in (buttons or [])]

    def add(self, *buttons):
        self.rows.append(list(buttons))
        return self

    def row(self, *buttons):
        return self.add(*buttons)

    def build(self):
        return _INLINE.generate_markup(self.rows)

    __call__ = build


def _hh_inline_utils_attrs():
    return {
        "generate_markup": _INLINE.generate_markup,
        "process_buttons": _INLINE.process_buttons,
        "InlineMarkupBuilder": _InlineMarkupBuilder,
        "sanitise_text": _INLINE.sanitise_text,
        "sanitize_text": _INLINE.sanitise_text,
        "build_pagination": _INLINE.build_pagination,
        "VALID_BUTTON_STYLES": ("primary", "success", "danger",
                                "default"),
    }


def _hh_register_extra_submodules(top, shared):
    """Honest submodules for one top (also mirrored under
    rcub_modules for relative imports)."""
    ready = asyncio.Event()
    ready.set()
    main_ns = types.SimpleNamespace(
        ready=ready, proxy=None, conn=None, api_token=None,
        arguments=types.SimpleNamespace(),
        web=types.SimpleNamespace())
    for prefix in (top, "rcub_modules"):
        if prefix == "rcub_modules" and top != "hikka":
            continue
        _make_module(prefix + ".libraries", package=True)
        _make_module(prefix + ".log",
                     HerokuException=HerokuException,
                     logger=_log)
        _make_module(prefix + ".strings", Strings=Strings)
        _make_module(prefix + ".compat", package=True)
        _make_module(prefix + ".compat.geek",
                     compat=_hh_geek_compat)
        _make_module(prefix + ".geek", compat=_hh_geek_compat)
        _make_module(prefix + ".inline.utils",
                     **_hh_inline_utils_attrs())
        _make_module(prefix + "._internal", package=True,
                     fw_protect=lambda *a, **k: True,
                     restart=lambda *a, **k: False)
        _make_module(prefix + "._local_storage", package=True,
                     RemoteStorage=_SafeProxy)
        _make_module(prefix + ".tl_cache", package=True,
                     CustomTelegramClient=SafeClientProxy)
        _make_module(prefix + ".web", package=True,
                     Web=_SafeProxy)
        _make_module(prefix + ".web.core", Web=_SafeProxy)
        main_mod = sys.modules.get(prefix + ".main")
        if main_mod is None:
            main_mod = _make_module(prefix + ".main",
                                    **_main_attrs(prefix))
        main_mod.heroku = main_ns
        main_mod.hikka = main_ns
        main_mod.ready = ready
    package = sys.modules.get(top)
    if package is not None:
        for child in ("libraries", "log", "strings", "compat",
                      "geek"):
            setattr(package, child,
                    sys.modules.get("%s.%s" % (top, child)))
    inline_mod = sys.modules.get(top + ".inline")
    if inline_mod is not None:
        inline_mod.utils = sys.modules.get(top + ".inline.utils")


def _hh_alias_ftg():
    """ftg/tgcalls -> herokutl (original fake_package aliases)."""
    for alias in ("ftg", "tgcalls"):
        if alias in sys.modules:
            continue
        target = sys.modules.get("herokutl")
        if target is not None:
            sys.modules[alias] = target
        for name, module in list(sys.modules.items()):
            if name.startswith("herokutl."):
                sys.modules.setdefault(
                    alias + name[len("herokutl"):], module)


def register_hikka_compat(shared):
    _hh_patch_shared(shared)
    _register_top_package("hikka", shared)
    _hh_register_extra_submodules("hikka", shared)
    _hh_alias_ftg()
