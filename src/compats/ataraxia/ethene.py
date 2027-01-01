# Ataraxia Ethene (api=1): ataraxia.api surface over the sidecar.
# Decorators wrap handlers into the sidecar registration attrs
# (is_command/is_watcher/is_inline_handler/callback pattern/...),
# Guard grants live in the db section "ataraxia.rights" exactly
# like upstream, config values in "<module id>.__config__".
# Old Rise surface stays untouched in the other parts.

import ast as _ast
import copy as _copy
import dataclasses as _dc
import enum as _enum
import hashlib as _hashlib
import io as _io
import re as _re
import shlex as _shlex
import tarfile as _tarfile
import time as _time

_ETHENE_VERSION = "Ethene"
_ETHENE_LEGACY_VERSION = "Rise"
_ETHENE_API = 1
_ethene_logger = logging.getLogger("ataraxia.ethene")


class _EtheneLoadError(Exception):
    """Raised by a module that can't work here, the user sees the text."""


class _EtheneSuspend(Exception):
    """Raised by a module to sleep until its config is changed."""


class _EtheneRole(str, _enum.Enum):
    EVERYONE = "everyone"
    MEMBER = "member"
    PM = "pm"
    CREATOR = "creator"
    ADMIN = "admin"
    ADMIN_ADD_ADMINS = "admin:add_admins"
    ADMIN_CHANGE_INFO = "admin:change_info"
    ADMIN_BAN_USERS = "admin:ban_users"
    ADMIN_DELETE_MESSAGES = "admin:delete_messages"
    ADMIN_PIN_MESSAGES = "admin:pin_messages"
    ADMIN_INVITE_USERS = "admin:invite_users"

    def __str__(self):
        return self.value


# ---------------------------------------------------------------- specs

@_dc.dataclass(frozen=True)
class _EtheneSpec:
    kind: str
    name: str = ""
    aliases: tuple = ()
    access: tuple = ()
    dangerous: bool = False
    filter: object = None
    doc: str = ""
    prefix: str = ""
    event: str = ""
    updates: tuple = ()


def _ethene_check_async(decorator, func):
    if not inspect.iscoroutinefunction(func):
        raise TypeError(
            "@%s is for methods with `async def`, not for %r"
            % (decorator, func))


def _ethene_word(value):
    if not isinstance(value, str) or value.split() != [value] \
            or {".", "@"} & set(value):
        raise TypeError(
            "%r is a bad name: it's one word without dots and @"
            % (value,))
    return value.lower()


def _ethene_roles(access):
    if isinstance(access, (str, _EtheneRole)) \
            or not hasattr(access, "__iter__"):
        raise TypeError("access is a list of Role, not %r" % (access,))
    out = []
    for role in access:
        try:
            role = _EtheneRole(str(role))
        except ValueError:
            raise TypeError(
                "access is a list of Role: %r" % (role,)) from None
        if role not in out:
            out.append(role)
    return tuple(out)


def _ethene_doc(func):
    return inspect.getdoc(func) or ""


def _ethene_args_of(event):
    args = getattr(event, "args", None)
    if isinstance(args, str) and args:
        return args
    text = getattr(event, "text", "") or ""
    parts = text.split(maxsplit=1)
    return parts[1] if len(parts) > 1 else ""


def _ethene_place(event):
    chat_id = getattr(event, "chat_id", None)
    if not isinstance(chat_id, int) or isinstance(chat_id, bool):
        chat_id = None
    if getattr(event, "is_private", False):
        kind = "pm"
    elif getattr(event, "is_channel", False) \
            and not getattr(event, "is_group", False):
        kind = "channel"
    elif getattr(event, "is_group", False):
        kind = "group"
    elif chat_id is not None:
        kind = "pm" if chat_id > 0 else "group"
    else:
        kind = None
    return _EthenePlace(chat_id, kind)


def _ethene_guard_allows(module, spec, event):
    """Guard check for one handler invocation (sync part: owners,
    user/group grants, everyone/pm roles; member/admin roles need
    chat perms and are checked through SecurityChecker flags by
    the caller when available)."""
    sender = getattr(event, "sender_id", None)
    if not sender:
        return bool(getattr(event, "outgoing", False))
    guard = _EtheneGuard()
    if sender in guard.owners:
        return True
    if spec is not None and spec.dangerous:
        # Dangerous: only explicit user/group grants, no roles.
        return guard._named_grant(module, spec, sender, event)
    return guard._allows_sync(module, spec, sender, event)


def _ethene_wrap(func, spec, call):
    async def wrapper(self, event, _f=func, _spec=spec, _call=call):
        return await _call(self, _f, _spec, event)
    wrapper.__name__ = func.__name__
    wrapper.__doc__ = func.__doc__
    wrapper.__ataraxia_specs__ = (
        *getattr(func, "__ataraxia_specs__", ()), spec)
    wrapper.__ethene_spec__ = spec
    return wrapper


async def _ethene_call_command(self, func, spec, event):
    if spec.filter is not None and not spec.filter(event):
        return None
    if not _ethene_guard_allows(self, spec, event):
        _log("[ataraxia] command %s denied for %s"
             % (spec.name, getattr(event, "sender_id", None)))
        return None
    return await func(self, event, _ethene_args_of(event))


def _ethene_command(name=None, *, aliases=(), access=(),
                    dangerous=False, filter=None):
    if inspect.isfunction(name):
        raise TypeError(
            "@command is written with brackets: @command(…)")

    def decorator(func):
        _ethene_check_async("command", func)
        word = _ethene_word(func.__name__ if name is None else name)
        if isinstance(aliases, str) or not hasattr(aliases, "__iter__"):
            raise TypeError("aliases is a list, not %r" % (aliases,))
        others = []
        for alias in aliases:
            alias = _ethene_word(alias)
            if alias != word and alias not in others:
                others.append(alias)
        if filter is not None and not isinstance(filter, _EtheneFilter):
            raise TypeError(
                "@command(…) takes a Filter, not %r" % (filter,))
        spec = _EtheneSpec(
            "command", word, tuple(others), _ethene_roles(access),
            bool(dangerous), filter, _ethene_doc(func))
        wrapper = _ethene_wrap(func, spec, _ethene_call_command)
        wrapper.is_command = True
        wrapper.__explicit_name__ = word
        wrapper.alias = list(others)
        wrapper.security = 0
        return wrapper
    return decorator


def _ethene_watcher(filter=None):
    if filter is not None and not isinstance(filter, _EtheneFilter):
        raise TypeError("@watcher(…) takes a Filter, not %r" % (filter,))

    def decorator(func):
        _ethene_check_async("watcher", func)
        spec = _EtheneSpec("watcher", func.__name__, filter=filter)

        async def call(self, f, spec, event):
            if spec.filter is not None and not spec.filter(event):
                return None
            return await f(self, event)
        wrapper = _ethene_wrap(func, spec, call)
        wrapper.is_watcher = True
        return wrapper
    return decorator


def _ethene_raw(*updates):
    if not updates or not all(isinstance(u, type) for u in updates):
        raise TypeError(
            "Types of updates are needed: @raw(UpdateUserTyping, …)")

    def decorator(func):
        _ethene_check_async("raw", func)
        spec = _EtheneSpec("raw", func.__name__, updates=updates)

        async def call(self, f, spec, event):
            return await f(self, getattr(event, "raw", event))
        wrapper = _ethene_wrap(func, spec, call)
        wrapper.is_raw_handler = True
        wrapper.updates = updates
        return wrapper
    return decorator


def _ethene_inline_query(name=None, *, access=()):
    if inspect.isfunction(name):
        raise TypeError(
            "@inline_query is written with brackets: @inline_query(…)")

    def decorator(func):
        _ethene_check_async("inline_query", func)
        word = _ethene_word(func.__name__ if name is None else name)
        spec = _EtheneSpec(
            "inline_query", word, access=_ethene_roles(access),
            doc=_ethene_doc(func))

        async def call(self, f, spec, event):
            if not _ethene_guard_allows(self, spec, event):
                return None
            return await f(self, event)
        wrapper = _ethene_wrap(func, spec, call)
        wrapper.is_inline_handler = True
        wrapper.__explicit_name__ = word
        wrapper.security = 0
        return wrapper
    return decorator


def _ethene_guest_command(name=None):
    if inspect.isfunction(name):
        raise TypeError(
            "@guest_command is written with brackets: "
            "@guest_command(…)")

    def decorator(func):
        _ethene_check_async("guest_command", func)
        word = _ethene_word(func.__name__ if name is None else name)
        spec = _EtheneSpec(
            "guest_command", word, doc=_ethene_doc(func))

        async def call(self, f, spec, event):
            return await f(self, event, _ethene_args_of(event))
        wrapper = _ethene_wrap(func, spec, call)
        wrapper._mcub_guest_commands = [(word, {"doc": spec.doc})]
        return wrapper
    return decorator


def _ethene_callback(prefix):
    if inspect.isfunction(prefix) or not isinstance(prefix, str) \
            or not prefix or ":" in prefix:
        raise TypeError(
            "%r is a bad prefix: it's what stands before `:` "
            "in the data" % (prefix,))

    def decorator(func):
        _ethene_check_async("callback", func)
        spec = _EtheneSpec("callback", func.__name__, prefix=prefix)

        async def call(self, f, spec, event):
            if not _ethene_guard_allows(self, spec, event):
                return None
            return await f(self, event)
        wrapper = _ethene_wrap(func, spec, call)
        wrapper.is_callback_handler = True
        wrapper.pattern = prefix + ":"
        wrapper.security = 0
        return wrapper
    return decorator


def _ethene_bot_event(event="message"):
    if inspect.isfunction(event) or not isinstance(event, str) \
            or not event:
        raise TypeError("%r is not a name of an event" % (event,))

    def decorator(func):
        _ethene_check_async("bot_event", func)
        spec = _EtheneSpec("bot_event", func.__name__, event=event)

        async def call(self, f, spec, ev):
            return await f(self, ev)
        wrapper = _ethene_wrap(func, spec, call)
        wrapper.is_bot_update_handler = True
        # Sidecar transports: inline_query/callback_query/
        # chosen_inline_result; "*" and "message" get those.
        wrapper.bot_update_types = [] if event in ("*", "message") \
            else [event]
        return wrapper
    return decorator


def _ethene_placeholder(name):
    if inspect.isfunction(name):
        raise TypeError(
            "@placeholder is written with brackets: @placeholder(…)")

    def decorator(func):
        _ethene_check_async("placeholder", func)
        word = _ethene_word(name)
        spec = _EtheneSpec(
            "placeholder", word, doc=_ethene_doc(func))

        async def call(self, f, spec, data):
            return await f(self, data)
        wrapper = _ethene_wrap(func, spec, call)
        wrapper.__ethene_placeholder__ = word
        return wrapper
    return decorator


# ---------------------------------------------------------------- filters

class _EtheneFilter:
    def __init__(self, check):
        if not callable(check) or inspect.iscoroutinefunction(check):
            raise TypeError(
                "A filter needs a usual function, not %r" % (check,))
        self.check = check

    def __call__(self, message):
        return bool(self.check(message))

    def __and__(self, other):
        if not isinstance(other, _EtheneFilter):
            return NotImplemented
        return _EtheneFilter(lambda m: self(m) and other(m))

    def __or__(self, other):
        if not isinstance(other, _EtheneFilter):
            return NotImplemented
        return _EtheneFilter(lambda m: self(m) or other(m))

    def __invert__(self):
        return _EtheneFilter(lambda m: not self(m))

    def __bool__(self):
        raise TypeError(
            "Combine filters with `&`, `|` and `~`, not with "
            "`and`, `or` and `not`")


def _ethene_has(name):
    return _EtheneFilter(lambda m: getattr(m, name, False))


def _ethene_mime(kind):
    def check(message):
        media = getattr(message, "media", None)
        mime = getattr(media, "mime_type", "") or ""
        if not mime:
            doc = getattr(message, "document", None)
            mime = getattr(doc, "mime_type", "") or ""
        if not mime and kind == "image/" \
                and getattr(message, "photo", None):
            return True
        return mime.startswith(kind)
    return _EtheneFilter(check)


def _ethene_raw_text(message):
    return getattr(message, "raw_text", None) \
        or getattr(message, "text", None) or ""


def _ethene_bare_id(value):
    try:
        value = int(value)
    except (TypeError, ValueError):
        return None
    text = str(abs(value))
    if text.startswith("100") and len(text) > 10:
        return int(text[3:])
    return abs(value)


def _ethene_filters_namespace():
    ns = types.SimpleNamespace()
    ns.Filter = _EtheneFilter
    ns.out = _ethene_has("out")
    ns.private = _ethene_has("is_private")
    ns.group = _ethene_has("is_group")
    ns.channel = _ethene_has("is_channel") & ~ns.group
    ns.text = _EtheneFilter(_ethene_raw_text)
    ns.media = _ethene_has("media")
    ns.photo = _ethene_mime("image/")
    ns.video = _ethene_mime("video/")
    ns.audio = _ethene_mime("audio/")
    ns.document = _ethene_has("document")
    ns.sticker = _ethene_has("sticker")
    ns.forwarded = _ethene_has("fwd_from")
    ns.reply = _ethene_has("reply_to_msg_id")
    ns.mentioned = _ethene_has("mentioned")
    ns.via_bot = _ethene_has("via_bot_id")
    ns.command = _EtheneFilter(
        lambda m: getattr(m, "is_command", False)
        or bool(_re.match(r"[./!]\w", _ethene_raw_text(m))))
    ns.editable = ns.out & ~ns.forwarded & ~ns.sticker & ~ns.via_bot

    def _ids(ids):
        if not ids or not all(isinstance(i, int) for i in ids):
            raise TypeError(
                "One or several numeric ids are needed, not %r"
                % (ids,))
        return ids

    def chat(*ids):
        wanted = {_ethene_bare_id(i) for i in _ids(ids)}
        return _EtheneFilter(
            lambda m: _ethene_bare_id(getattr(m, "chat_id", None))
            in wanted)

    def user(*ids):
        _ids(ids)
        return _EtheneFilter(
            lambda m: getattr(m, "sender_id", None) in ids)

    def regex(pattern, flags=0):
        compiled = _re.compile(pattern, flags)
        return _EtheneFilter(
            lambda m: compiled.search(_ethene_raw_text(m)))

    ns.chat = chat
    ns.user = user
    ns.regex = regex
    return ns


# ---------------------------------------------------------------- guard

@_dc.dataclass(frozen=True)
class _EtheneGrant:
    who: str
    what: str
    chat: object = None
    until: int = 0

    def __post_init__(self):
        object.__setattr__(self, "who", str(self.who))
        if self.chat is not None:
            object.__setattr__(self, "chat", int(self.chat))
        object.__setattr__(
            self, "until", 0 if self.until is None else int(self.until))

    def alive(self, now):
        return not self.until or self.until > now

    def covers(self, key, chat):
        return (self.what == key
                or self.what == key.split(".", 1)[0] + ".*") \
            and (self.chat is None or self.chat == chat
                 or _ethene_bare_id(self.chat) == _ethene_bare_id(chat))


@_dc.dataclass(frozen=True)
class _EthenePlace:
    id: object = None
    kind: object = None

    @classmethod
    def from_message(cls, message):
        return _ethene_place(message)


def _ethene_handler_key(module, spec):
    module_id = _ethene_module_id(module)
    if spec is None:
        return module_id
    if spec.kind == "command":
        return "%s.%s" % (module_id, spec.name)
    if spec.kind == "callback":
        return "%s.callback.%s" % (module_id, spec.prefix)
    if spec.kind == "inline_query":
        return "%s.inline.%s" % (module_id, spec.name)
    if spec.kind == "guest_command":
        return "%s.guest.%s" % (module_id, spec.name)
    return "%s.%s.%s" % (module_id, spec.kind, spec.name)


def _ethene_module_id(module):
    meta = getattr(module, "_ethene_meta", None)
    if meta is not None and getattr(meta, "id", None):
        return meta.id
    name = getattr(module, "name", "") or type(module).__name__
    return _re.sub(r"[^a-z0-9_]+", "_", str(name).lower()).strip("_") \
        or "module"


class _EtheneGuard:
    """Upstream Guard over the sidecar db: section ataraxia.rights,
    keys owners/groups/grants/users. Member/admin roles are
    resolved through the sidecar SecurityChecker perms cache
    when the event carries them; without perms data they deny
    (fail closed), like upstream without a member record."""

    SECTION = "ataraxia.rights"

    def __init__(self, account=None):
        self.account = account

    @property
    def _owner_id(self):
        return getattr(_STATE, "owner_id", None) or 0

    def _stored_owners(self):
        value = _DB.get(self.SECTION, "owners", []) or []
        return [int(v) for v in value
                if isinstance(v, int) or str(v).lstrip("-").isdigit()]

    @property
    def owners(self):
        return {self._owner_id, *self._stored_owners()} - {0}

    @property
    def groups(self):
        value = _DB.get(self.SECTION, "groups", {}) or {}
        if not isinstance(value, dict):
            return {}
        return {str(k): [int(u) for u in v or []
                         if str(u).lstrip("-").isdigit()]
                for k, v in value.items()}

    @property
    def grants(self):
        value = _DB.get(self.SECTION, "grants", []) or []
        out = []
        for row in value if isinstance(value, list) else []:
            if isinstance(row, dict) and row.get("who") \
                    and row.get("what"):
                try:
                    out.append(_EtheneGrant(
                        row["who"], row["what"], row.get("chat"),
                        row.get("until") or 0))
                except (TypeError, ValueError):
                    continue
        return out

    @property
    def users(self):
        result = set(self.owners)
        for members in self.groups.values():
            result.update(members)
        now = _time.time()
        for grant in self.grants:
            if grant.who.startswith("user:") and grant.alive(now):
                try:
                    result.add(int(grant.who.split(":", 1)[1]))
                except ValueError:
                    pass
        return result

    def _write(self, key, value):
        if value:
            _DB.set(self.SECTION, key, value)
        else:
            _DB.unset(self.SECTION, key) \
                if hasattr(_DB, "unset") else _DB.set(
                    self.SECTION, key, value)

    def _write_grants(self, grants):
        self._write("grants", [
            {"who": g.who, "what": g.what, "chat": g.chat,
             "until": g.until} for g in grants])

    def allow(self, grant):
        grants, placed = [], False
        for row in self.grants:
            if (row.who, row.what, row.chat) == \
                    (grant.who, grant.what, grant.chat):
                if not placed:
                    grants.append(grant)
                    placed = True
            else:
                grants.append(row)
        if not placed:
            grants.append(grant)
        self._write_grants(grants)

    def deny(self, who, what, chat=None):
        grants = self.grants
        kept = [g for g in grants
                if (g.who, g.what, g.chat) != (str(who), what, chat)]
        if len(kept) == len(grants):
            return False
        self._write_grants(kept)
        return True

    def add_owner(self, user):
        if user == self._owner_id or user in self.owners:
            return False
        owners = self._stored_owners()
        owners.append(int(user))
        self._write("owners", owners)
        return True

    def remove_owner(self, user):
        if user == self._owner_id:
            return False
        owners = [u for u in self._stored_owners() if u != user]
        if len(owners) == len(self._stored_owners()):
            return False
        self._write("owners", owners)
        return True

    def set_group(self, name, users):
        groups = self.groups
        groups[str(name)] = [int(u) for u in users]
        self._write("groups", groups)

    def add_to_group(self, name, user):
        groups = self.groups
        members = groups.setdefault(str(name), [])
        if int(user) in members:
            return False
        members.append(int(user))
        self._write("groups", groups)
        return True

    def remove_from_group(self, name, user):
        groups = self.groups
        members = groups.get(str(name))
        if members is None or int(user) not in members:
            return False
        groups[str(name)] = [u for u in members if u != int(user)]
        self._write("groups", groups)
        return True

    def remove_group(self, name):
        groups = self.groups
        changed = groups.pop(str(name), None) is not None
        if changed:
            self._write("groups", groups)
        who = "group:%s" % name
        grants = self.grants
        kept = [g for g in grants if g.who != who]
        if len(kept) != len(grants):
            self._write_grants(kept)
            changed = True
        return changed

    def _named(self, user):
        return {"user:%s" % user, *(
            "group:%s" % name for name, users in self.groups.items()
            if user in users)}

    def _live_grants(self, module, spec, event):
        key = _ethene_handler_key(module, spec)
        keys = {key}
        if spec is not None and spec.kind == "callback" \
                and spec.name.endswith("_callback"):
            keys.add("%s.%s" % (
                _ethene_module_id(module),
                spec.name[: -len("_callback")]))
        place = _ethene_place(event)
        now = _time.time()
        return [g for g in self.grants
                if g.alive(now)
                and any(g.covers(k, place.id) for k in keys)]

    def _named_grant(self, module, spec, user, event):
        named = self._named(user)
        return any(g.who in named
                   for g in self._live_grants(module, spec, event))

    def personal(self, user, module, spec=None):
        named = self._named(user)
        key = _ethene_handler_key(module, spec)
        now = _time.time()
        return any(g.chat is None and g.alive(now) and g.who in named
                   and g.covers(key, None) for g in self.grants)

    def _allows_sync(self, module, spec, user, event):
        if user in self.owners:
            return True
        grants = self._live_grants(module, spec, event)
        if any(g.who in self._named(user) for g in grants):
            return True
        roles = set()
        for grant in grants:
            try:
                roles.add(_EtheneRole(grant.who))
            except ValueError:
                pass
        place = _ethene_place(event)
        if _EtheneRole.EVERYONE in roles:
            return True
        if _EtheneRole.PM in roles and place.kind == "pm" \
                and _ethene_bare_id(place.id) == _ethene_bare_id(user):
            return True
        if spec is not None and spec.kind == "inline_query" \
                and place.id is None:
            if place.kind in (None, "group", "channel") \
                    and roles - {_EtheneRole.PM}:
                return True
            if place.kind is None and _EtheneRole.PM in roles:
                return True
        if place.kind != "group" or not roles - {_EtheneRole.PM}:
            return False
        # Member/admin roles: perms attached to the event by the
        # transport (sender_perms/is_admin/is_creator) or cached
        # SecurityChecker data; absent data denies.
        perms = getattr(event, "sender_perms", None) \
            or getattr(event, "perms", None)
        is_creator = bool(getattr(event, "is_creator", False)
                          or getattr(perms, "is_creator", False))
        is_admin = bool(getattr(event, "is_admin", False)
                        or getattr(perms, "is_admin", False))
        is_member = bool(getattr(event, "is_member", False)
                         or perms is not None)
        if getattr(perms, "is_banned", False) \
                or getattr(perms, "has_left", False):
            return False
        if _EtheneRole.MEMBER in roles and is_member:
            return True
        if is_creator and roles - {_EtheneRole.PM}:
            return True
        if not is_admin:
            return False
        if _EtheneRole.ADMIN in roles:
            return True
        rights = {
            _EtheneRole.ADMIN_ADD_ADMINS: "add_admins",
            _EtheneRole.ADMIN_CHANGE_INFO: "change_info",
            _EtheneRole.ADMIN_BAN_USERS: "ban_users",
            _EtheneRole.ADMIN_DELETE_MESSAGES: "delete_messages",
            _EtheneRole.ADMIN_PIN_MESSAGES: "pin_messages",
            _EtheneRole.ADMIN_INVITE_USERS: "invite_users",
        }
        return any(getattr(perms, right, False)
                   or getattr(event, right, False)
                   for role, right in rights.items() if role in roles)

    async def allows(self, user, module=None, spec=None, event=None):
        if user is None:
            return False
        if user in self.owners:
            return True
        if module is None:
            return False
        if spec is not None and spec.dangerous:
            return self._named_grant(module, spec, user, event)
        return self._allows_sync(module, spec, user, event)


# ---------------------------------------------------------------- config

_ETHENE_TEXT_VALIDATORS = {"String", "Link", "RegExp", "Emoji"}
_ETHENE_EMPTY = {"String": str, "Integer": int, "Boolean": bool,
                 "Series": list, "Float": float}


class _EtheneOption:
    def __init__(self, default, doc="", validator=None, *,
                 on_change=None, folder=""):
        if validator is not None and not isinstance(validator, Validator):
            raise TypeError(
                "validator is an object like String(), not %r"
                % (validator,))
        if on_change is not None and not isinstance(on_change, str):
            raise TypeError(
                "on_change is a name of a method, not %r"
                % (on_change,))
        self.default = default
        self.doc = doc
        self.validator = validator
        self.on_change = on_change
        self.folder = folder
        self.name = ""

    def __set_name__(self, owner, name):
        if name.startswith("_"):
            raise TypeError(
                "%s: the name of an option can't start with _" % name)
        self.name = name

    def __get__(self, config, owner=None):
        return self if config is None else config._values[self.name]

    def __set__(self, config, value):
        config._write(self, self.clean(value))

    def parse(self, text):
        validator = self.validator
        while validator is not None \
                and getattr(validator, "internal_id", "") == "Hidden":
            validator = getattr(validator, "inner", None) or getattr(validator, "validator", None)
        if validator is not None and getattr(
                validator, "internal_id", "") in _ETHENE_TEXT_VALIDATORS:
            return text
        try:
            return _ast.literal_eval(text)
        except Exception:
            return text

    def clean(self, value):
        if isinstance(value, (tuple, set)):
            value = list(value)
        if isinstance(value, list):
            value = [item.strip() if isinstance(item, str) else item
                     for item in value]
        if self.validator is None:
            return value
        if value is None:
            empty = _ETHENE_EMPTY.get(
                getattr(self.validator, "internal_id", ""))
            return empty and empty()
        return self.validator.validate(value)


class _EtheneConfig:
    _options = {}

    def __init_subclass__(cls, **kwargs):
        super().__init_subclass__(**kwargs)
        cls._options = {}
        for base in reversed(cls.__mro__):
            for name, value in vars(base).items():
                if isinstance(value, _EtheneOption):
                    value.name = name
                    cls._options[name] = value
                else:
                    cls._options.pop(name, None)

    def __init__(self, module, section, changed=None):
        self._module = module
        self._section = section
        self._changed = changed
        self._working = True
        self._detached = False
        self._written = None
        self._reload()

    def __setattr__(self, name, value):
        if not name.startswith("_") \
                and name not in type(self)._options \
                and not hasattr(type(self), name):
            raise AttributeError(
                "%s has no option %s" % (type(self).__name__, name))
        super().__setattr__(name, value)

    def getdoc(self, name):
        doc = self._options[name].doc
        return doc(self._module) if callable(doc) else doc

    @property
    def options(self):
        return dict(self._options)

    def names(self):
        return list(self._options)

    def __iter__(self):
        return iter(self._options)

    def __contains__(self, name):
        return name in self._options

    def default(self, name):
        return self._default(self._options[name])

    def is_changed(self, name):
        try:
            return self._values[name] != self._default(
                self._options[name])
        except Exception:
            return True

    def reset(self, name):
        option = self._options[name]
        self._write(option, self._default(option))

    def reset_all(self):
        for name in self._options:
            self.reset(name)

    def _stored(self):
        stored = _DB.get(self._section, "__config__")
        return stored if isinstance(stored, dict) else {}

    def _reload(self):
        stored = self._stored()
        self._values = {
            name: self._read(option, stored)
            for name, option in self._options.items()}

    def _read(self, option, stored):
        if option.name in stored:
            try:
                return _copy.deepcopy(option.clean(stored[option.name]))
            except Exception:
                _ethene_logger.warning(
                    "Wrong value of %s.%s, the default is used",
                    self._section, option.name)
        return self._default(option)

    def _default(self, option):
        default = _copy.deepcopy(option.default)
        try:
            return option.clean(default)
        except Exception:
            return default

    def _write(self, option, value):
        if not self._detached:
            stored = {**self._stored(),
                      option.name: _copy.deepcopy(value)}
            _DB.set(self._section, "__config__", stored)
        self._values[option.name] = _copy.deepcopy(value)
        if option.on_change and self._working:
            self._call(option.on_change)
        if self._changed and not self._detached:
            self._written = option
            try:
                self._changed()
            finally:
                self._written = None

    def _call(self, method):
        try:
            result = getattr(self._module, method)()
            if inspect.iscoroutine(result):
                self._module.spawn(result)
        except Exception:
            _ethene_logger.exception(
                "%s of %s failed", method, self._section)

    def _stop(self):
        self._working = False

    def _detach(self):
        self._working = False
        self._detached = True


# ---------------------------------------------------------------- emoji

class _EtheneEmoji:
    __slots__ = ("id", "char")

    def __init__(self, id, char):
        self.id = str(id)
        self.char = char

    def render(self, premium):
        if premium:
            return '<tg-emoji emoji-id="%s">%s</tg-emoji>' % (
                self.id, self.char)
        return self.char

    def __str__(self):
        return self.render(_ethene_premium())

    def __format__(self, spec):
        return format(self.render(_ethene_premium()), spec)

    def __repr__(self):
        return "Emoji(%r, %r)" % (self.id, self.char)


def _ethene_premium():
    # Never touch _CLIENT.me here: it is an RPC property and
    # emoji rendering must stay sync/offline.
    return bool(getattr(_STATE, "premium", False)
                or os.environ.get("RCUB_PREMIUM") == "1")


_ETHENE_EMOJI_TABLE = {
    "back": ("5807619215321996754", "⬅️"),
    "close": ("5807692706507399432", "✖️"),
    "search": ("6021451978993834164", "🔎"),
    "settings": ("6021582331251268218", "⚙"),
    "edit": ("6024110353296660793", "✏️"),
    "copy": ("6021445064096486884", "💾"),
    "refresh": ("5807900819147724161", "🔄"),
    "ok": ("6019175208240289774", "✅"),
    "on": ("6041919344995209164", "✅"),
    "off": ("5776428312414917091", "⭕️"),
    "add": ("5807642902066634351", "➕"),
    "remove": ("6021413766669801212", "🗑"),
    "eye": ("6024008227564296298", "👁"),
    "eye_hidden": ("6021869252246510287", "👁"),
    "locked": ("6019568309417023812", "🔐"),
    "key": ("6019290828759898301", "🔑"),
    "info": ("6019094432790354513", "💬"),
    "warning": ("6019102674832595118", "⚠️"),
    "module": ("6024065724291488135", "🧩"),
    "package": ("6024106569430472546", "📦"),
    "library": ("6021836189588265800", "📖"),
    "folder": ("6021375494216226506", "📁"),
    "clipboard": ("6026092845775985022", "📋"),
    "number": ("5807558162361884395", "#️⃣"),
    "text": ("6026269596565117758", "🔠"),
    "choice": ("6025946567779818123", "🎛"),
    "link": ("6021452855167164269", "⛓️"),
    "user": ("6024039683904772353", "👤"),
    "bot": ("6019462434178211398", "📱"),
    "users": ("6021690418398239007", "👥"),
    "desktop": ("6021607757457660145", "🖥"),
    "placeholder": ("6026071147601204905", "⬜️"),
    "page": ("6021741567163767583", "💾"),
    "question": ("5807800879553715710", "❓"),
    "error": ("6028583295447472629", "🛑"),
    "crash": ("6019096215201784210", "😖"),
    "thumb": ("6023940002008799618", "👍"),
    "download": ("6021856393114426113", "📥"),
    "speed": ("6023761060786346622", "⚡️"),
    "uptime": ("5807427071370075099", "⏱"),
    "clock": ("6025866767287457872", "🕓"),
    "infinity": ("5807492732830097459", "♾"),
    "load": ("6021384767050618542", "🔥"),
    "keyboard": ("6021741116192201252", "⌨️"),
    "rights": ("6021868492037298942", "🛡"),
    "help": ("6021620268697393273", "ℹ️"),
    "list_item": ("6028549648673675429", "🔸"),
    "idle": ("6028342760099026706", "⚪️"),
    "ataraxia": ("6023920889404332279", "⛈️"),
    "logs": ("5936143551854285132", "📊"),
    "ping": ("5920515922505765329", "⚡"),
    "up": ("5807601906603792598", "⬆️"),
    "down": ("5807510999326006028", "⬇️"),
    "exclamation": ("5807700854060357972", "❗️"),
    "symbols": ("5807809374999025725", "🔣"),
    "hourglass": ("5807879906951960923", "⌛️"),
    "globe": ("5807928135139728476", "🌐"),
    "nothing": ("6019130940012370273", "💬"),
    "chat": ("6019151079114021083", "💬"),
    "stderr": ("6019155812167981039", "💬"),
    "crown": ("6021428854889913572", "👑"),
    "point_up": ("6021440232258279270", "👆"),
    "scroll": ("6021454607513819417", "📜"),
    "eyes": ("6021517988346206310", "👀"),
    "bell": ("6021536113108196448", "🔔"),
    "label": ("6021594546138257831", "🏷"),
    "megaphone": ("6021726637857446455", "📣"),
    "outbox": ("6021773809483258483", "📤"),
    "party": ("6023579259115674297", "🎉"),
    "calendar": ("6023880246128810031", "📅"),
    "wave": ("6023985511482268644", "👋"),
    "print": ("6026306644953012956", "🔣"),
    "wand": ("6026349903863619779", "🪄"),
    "language": ("6030768072296502910", "💬"),
    "alarm": ("6032604359794104706", "⏰"),
    "keycap_1": ("6035214020577859654", "1️⃣"),
    "keycap_2": ("6032932813123098123", "2️⃣"),
    "keycap_3": ("6035205087045884098", "3️⃣"),
    "keycap_4": ("6033086216470010273", "4️⃣"),
    "keycap_5": ("6032910401983747786", "5️⃣"),
    "logo_1": ("5404651863054260920", "⛈️"),
    "logo_2": ("5404474175962258931", "⛈️"),
    "logo_3": ("5404590359122581779", "⛈️"),
    "logo_4": ("5404537174542560251", "⛈️"),
}
_ETHENE_EMOJI_ALIASES = {
    "cancel": "close", "failed": "crash", "done": "thumb",
    "storm": "ataraxia", "channel": "megaphone", "open": "folder",
    "install": "download", "skip": "close", "bullets": "list_item",
    "topic": "logs", "topic_icon": "logs", "c": "desktop",
    "cpp": "desktop", "node": "desktop",
}


def _ethene_emoji_namespace():
    ns = types.SimpleNamespace()
    ns.Emoji = _EtheneEmoji
    for name, (emoji_id, char) in _ETHENE_EMOJI_TABLE.items():
        setattr(ns, name, _EtheneEmoji(emoji_id, char))
    for alias, target in _ETHENE_EMOJI_ALIASES.items():
        setattr(ns, alias, getattr(ns, target))
    ns.platform_logo = (ns.logo_1, ns.logo_2, ns.logo_3, ns.logo_4)
    ns.logo = ns.platform_logo

    def render_text(text, premium):
        def replace(match):
            item = getattr(ns, match[1], None)
            if isinstance(item, _EtheneEmoji):
                return item.render(premium)
            return match[0]
        return _re.sub(
            r"\{e\.([A-Za-z_][A-Za-z0-9_]*)\}", replace, text)

    def plain(text):
        return _re.sub(
            r"<(?:tg-emoji|emoji)\b[^>]*>(.*?)</(?:tg-emoji|emoji)>",
            r"\1", text, flags=_re.S)

    ns.render_text = render_text
    ns.plain = plain
    return ns


# ---------------------------------------------------------------- loop

class _EtheneLoopRunner:
    def __init__(self, module, declared):
        self._module = module
        self._loop = declared
        self._task = None

    @property
    def running(self):
        return self._task is not None and not self._task.done()

    def start(self):
        if not self.running:
            self._task = self._module.spawn(self._repeat())

    def stop(self):
        task, self._task = self._task, None
        if task is not None \
                and task is not asyncio.current_task() \
                and not task.cancelling():
            task.cancel()

    async def _repeat(self):
        task = asyncio.current_task()
        while True:
            try:
                await self._loop.func(self._module)
            except asyncio.CancelledError:
                if task.cancelling():
                    raise
                _ethene_logger.exception(
                    "Loop %s.%s failed",
                    _ethene_module_id(self._module), self._loop.name)
            except (Exception, SystemExit):
                _ethene_logger.exception(
                    "Loop %s.%s failed",
                    _ethene_module_id(self._module), self._loop.name)
            if self._task is not task:
                return
            await asyncio.sleep(self._loop.every)


class _EtheneLoop:
    def __init__(self, every, autostart=True):
        if not isinstance(every, (int, float)) or not every >= 0:
            raise TypeError(
                "@loop(…) takes a number of seconds, not %r" % (every,))
        self.every = every
        self.autostart = autostart
        self.func = None
        self.name = ""

    def __call__(self, func):
        _ethene_check_async("loop", func)
        if getattr(func, "__ataraxia_specs__", ()):
            raise TypeError(
                "%s is a handler, it can't be a loop too"
                % func.__name__)
        self.func = func
        return self

    def __set_name__(self, owner, name):
        self.name = name

    def __get__(self, module, owner=None):
        if module is None:
            return self
        return vars(module).setdefault(
            self.name, _EtheneLoopRunner(module, self))


# ---------------------------------------------------------------- module

@_dc.dataclass(frozen=True)
class _EtheneMeta:
    id: str
    name: str
    version: str = ""
    author: str = ""
    description: str = ""
    banner: str = ""
    icon: str = ""
    dependencies: tuple = ()
    system_packages: tuple = ()
    requires_python: str = ""
    needs: tuple = ()
    replaces: str = ""


class _EtheneSection:
    """self.store: module section of the db, JSON values."""

    def __init__(self, owner):
        self._owner = owner

    def __getitem__(self, key):
        value = _DB.get(self._owner, key, _UNSET)
        if value is _UNSET:
            raise KeyError(key)
        return value

    def __setitem__(self, key, value):
        _DB.set(self._owner, key, value)

    def __delitem__(self, key):
        self[key]
        if hasattr(_DB, "unset"):
            _DB.unset(self._owner, key)
        else:
            _DB.set(self._owner, key, None)

    def __contains__(self, key):
        return _DB.get(self._owner, key, _UNSET) is not _UNSET

    def get(self, key, default=None):
        return _DB.get(self._owner, key, default)

    def live(self, key, default):
        value = self.get(key, default)
        if type(default) not in (list, dict) \
                or type(value) is not type(default):
            raise TypeError(
                "%s is %r: it can't be a live %s"
                % (key, value, type(default).__name__))
        return _DB.pointer(self._owner, key, default)


class _EtheneModules:
    def get(self, id):
        for instance in _STATE.instances:
            if _ethene_module_id(instance) == id:
                return instance
        return None

    def all(self):
        return list(_STATE.instances)

    def __iter__(self):
        return iter(self.all())

    def find(self, word):
        if not isinstance(word, str) or not word.strip():
            return None
        wanted = word.strip().casefold()
        for instance in self.all():
            meta = getattr(instance, "_ethene_meta", None)
            candidates = [
                getattr(meta, "id", None), getattr(meta, "name", None),
                getattr(instance, "name", None),
                type(instance).__name__]
            if any(c and str(c).casefold() == wanted
                   for c in candidates):
                return instance
        return None


class _EtheneAccount:
    """self.account facade over the single RCUB account."""

    def __init__(self, module):
        self._module = module

    @property
    def id(self):
        return getattr(_STATE, "owner_id", None) or 0

    @property
    def client(self):
        return self._module.client

    @property
    def db(self):
        return _DB

    @property
    def inline(self):
        return _INLINE

    @property
    def guard(self):
        return _EtheneGuard(self)

    @property
    def prefix(self):
        return _DB.get("ataraxia.main", "command_prefix", None) \
            or _PREFIX

    def prefix_of(self, user_id=None):
        if user_id is not None:
            prefixes = _DB.get(
                "ataraxia.main", "command_prefixes", {}) or {}
            if isinstance(prefixes, dict):
                value = prefixes.get(str(user_id))
                if isinstance(value, str) and value:
                    return value
        return self.prefix

    @property
    def prefixes(self):
        result = {self.prefix}
        stored = _DB.get("ataraxia.main", "command_prefixes", {}) or {}
        if isinstance(stored, dict):
            result.update(v for v in stored.values()
                          if isinstance(v, str) and v)
        return result

    @property
    def languages(self):
        languages = (_DB.get("ataraxia.translations", "lang")
                     or "").split()
        return languages or [_LANG or "en"]

    async def reload_translations(self):
        return True

    @property
    def clients(self):
        return [self._module.client]

    @property
    def all_clients(self):
        return [self._module.client]

    @property
    def loader(self):
        return types.SimpleNamespace(modules={
            _ethene_module_id(i): types.SimpleNamespace(
                instance=i, meta=getattr(i, "_ethene_meta", None),
                status=types.SimpleNamespace(name="ACTIVE"))
            for i in _STATE.instances})


def _ethene_collect(cls):
    found = {}
    for base in reversed(cls.__mro__):
        for name, value in vars(base).items():
            if isinstance(value, _EtheneLoop) \
                    or getattr(value, "__ataraxia_specs__", None):
                found[name] = value
            else:
                found.pop(name, None)
    loops = tuple(n for n, v in found.items()
                  if isinstance(v, _EtheneLoop))
    handlers = tuple(
        (name, spec) for name, value in found.items()
        if name not in loops
        for spec in getattr(value, "__ataraxia_specs__", ()))
    for hook in ("on_install", "on_load", "on_unload"):
        if not inspect.iscoroutinefunction(getattr(cls, hook)):
            raise TypeError(
                "%s.%s has to be `async def`" % (cls.__name__, hook))
    strings = cls.__dict__.get("strings", {})
    if not isinstance(strings, dict) or not all(
            isinstance(v, dict) for v in strings.values()):
        raise TypeError(
            '%s.strings is texts by languages: '
            '{"en": {"key": "text"}}' % cls.__name__)
    config_cls = _ethene_find_config(cls)
    for name, option in config_cls._options.items():
        if option.on_change and not callable(
                getattr(cls, option.on_change, None)):
            raise TypeError(
                "%s has no %s for on_change of %s"
                % (cls.__name__, option.on_change, name))
    return handlers, loops, config_cls


def _ethene_find_config(cls):
    for base in cls.__mro__:
        if base is _EtheneModule:
            break
        if "config" in vars(base):
            raise TypeError(
                "%s.config is only an annotation: `config: Settings`"
                % base.__name__)
        annotations = getattr(base, "__annotations__", {}) or {}
        if "config" in annotations:
            config = annotations["config"]
            if isinstance(config, str):
                module = sys.modules.get(base.__module__)
                try:
                    config = eval(
                        config, vars(module) if module else {},
                        dict(vars(base)))
                except Exception:
                    pass
            if not (isinstance(config, type)
                    and issubclass(config, _EtheneConfig)):
                raise TypeError(
                    "%s.config: %r is not a Config, or it's defined "
                    "below the module" % (cls.__name__, config))
            return config
    return _EtheneConfig


class _EtheneModule(HikkaModule):
    """ataraxia.api.Module. Everything works in __init__ already;
    super().__init__() isn't needed (sidecar setup is lazy)."""

    strings = {}
    _ethene_declared = ((), (), _EtheneConfig)

    def __init_subclass__(cls, **kwargs):
        super().__init_subclass__(**kwargs)
        cls._ethene_declared = _ethene_collect(cls)

    def _ethene_bind(self):
        if getattr(self, "_ethene_bound", False):
            return
        if not getattr(self, "_rcub_setup", False):
            _BaseModule.__init__(self)
        self._ethene_bound = True
        stem = getattr(self, "_rcub_stem", None) \
            or getattr(_STATE, "current_module", None) \
            or _ethene_module_id(self)
        meta = getattr(type(self), "_ethene_meta", None)
        if meta is None:
            strings = type(self).__dict__.get("strings", {})
            display = None
            if isinstance(strings, dict):
                for table in strings.values():
                    if isinstance(table, dict) \
                            and isinstance(table.get("name"), str):
                        display = table["name"]
                        break
            meta = _EtheneMeta(
                id=_re.sub(r"[^a-z0-9_]+", "_",
                           str(stem).lower()).strip("_") or "module",
                name=display or getattr(self, "name", stem),
                version=str(getattr(type(self), "version", "") or ""),
                author=str(getattr(type(self), "author", "") or ""))
        self._ethene_meta = meta
        self.name = meta.name or self.name
        _handlers, loops, config_cls = type(self)._ethene_declared
        self._ethene_config = config_cls(self, meta.id)
        object.__setattr__(self, "_config", self._ethene_config)
        self._ethene_store = _EtheneSection(meta.id)
        self._ethene_account = _EtheneAccount(self)
        self._ethene_modules = _EtheneModules()
        self._ethene_tasks = set()
        self._ethene_released = False
        # Placeholder handlers register into the shared registry.
        for attr_name, spec in _handlers:
            if spec.kind == "placeholder":
                register = globals().get("register_placeholder")
                if callable(register):
                    try:
                        register(
                            spec.name,
                            lambda data, _n=attr_name:
                                getattr(self, _n)(data))
                    except Exception:
                        pass
        self._ethene_loop_names = loops
        # access=[...] is a request upstream (owner grants in
        # .access); RCUB has no such screen yet, so seed the
        # requested role grants once per handler. The seeded
        # marker makes a later Guard.deny stick across restarts.
        guard = _EtheneGuard()
        seeded = _DB.get(_EtheneGuard.SECTION, "seeded", []) or []
        seeded = list(seeded) if isinstance(seeded, list) else []
        for _attr, spec in _handlers:
            if not spec.access or spec.dangerous:
                continue
            key = _ethene_handler_key(self, spec)
            if key in seeded:
                continue
            for role in spec.access:
                guard.allow(_EtheneGrant(str(role), key))
            seeded.append(key)
        _DB.set(_EtheneGuard.SECTION, "seeded", seeded)

    def __getattribute__(self, name):
        if name == "config":
            bind = object.__getattribute__(self, "_ethene_bind")
            bind()
            return object.__getattribute__(self, "_ethene_config")
        if name in ("store", "meta", "account", "modules"):
            bind = object.__getattribute__(self, "_ethene_bind")
            bind()
            return object.__getattribute__(
                self, "_ethene_" + name)
        if name == "strings":
            # Ethene strings are {lang: {key: text}} class data;
            # the sidecar Strings object would hide that shape.
            for klass in type(self).__mro__:
                if "strings" in vars(klass) \
                        and klass is not _BaseModule:
                    return vars(klass)["strings"]
            return {}
        return super().__getattribute__(name)

    @property
    def allclients(self):
        return [self.client]

    def t(self, key, /, **kwargs):
        self._ethene_bind()
        strings = type(self).__dict__.get("strings", {})
        locales = getattr(type(self), "_ethene_locales", {}) or {}
        languages = list(dict.fromkeys(
            (*self.account.languages, "en",
             *sorted(set(strings) | set(locales)))))
        text = None
        for language in languages:
            if key in locales.get(language, {}):
                text = locales[language][key]
                break
            if key in strings.get(language, {}):
                text = strings[language][key]
                break
        if text is None:
            return key
        text = _ETHENE_EMOJI.render_text(text, _ethene_premium())
        return _re.sub(
            r"\{(\w+)\}",
            lambda m: str(kwargs.get(m[1], m[0])), text)

    def data_dir(self):
        self._ethene_bind()
        path = pathlib.Path(_MODULES_DIR) / ".ataraxia_data" \
            / self._ethene_meta.id
        path.mkdir(parents=True, exist_ok=True)
        return path

    def spawn(self, coro):
        self._ethene_bind()
        if not inspect.iscoroutine(coro):
            raise TypeError(
                "A called `async def` is needed, not %r" % (coro,))
        if self._ethene_released:
            coro.close()
            raise RuntimeError(
                "Module %s is unloaded, it can't start tasks"
                % self._ethene_meta.id)
        task = asyncio.get_running_loop().create_task(coro)
        self._ethene_tasks.add(task)

        def done(done_task):
            self._ethene_tasks.discard(done_task)
            coro.close()
            if not done_task.cancelled() and done_task.exception():
                _ethene_logger.error(
                    "Task %s of %s failed", done_task.get_name(),
                    self._ethene_meta.id,
                    exc_info=done_task.exception())
        task.add_done_callback(done)
        return task

    async def invoke(self, command, args="", message=None, *,
                     peer=None):
        self._ethene_bind()
        name = _normalize_command_name(command)
        entry = _STATE.commands.get(name) \
            or _STATE.commands.get(_STATE.aliases.get(name, ""))
        if entry is None:
            raise ValueError("Command %s not found" % command)
        if message is None and peer is not None:
            sent = self.client.send_message(
                peer, "%s%s%s" % (
                    self.account.prefix, name,
                    (" " + args) if args else ""))
            message = await sent if inspect.isawaitable(sent) else sent
        if message is None:
            collector = Collector()
            message = Event(
                text=self.account.prefix + name
                + ((" " + args) if args else ""),
                args=args, chat_id=0,
                sender_id=getattr(_STATE, "owner_id", 0) or 0,
                outgoing=True, collector=collector, name=name)
            await _invoke(entry["handler"], message, collector,
                          entry["module"], report_error=True)
            return collector.result()
        if not getattr(message, "args", None):
            try:
                message.args = args
            except Exception:
                pass
        collector = getattr(message, "_collector", None) \
            or Collector()
        return await _invoke(entry["handler"], message, collector,
                             entry["module"], report_error=True)

    async def ask_join(self, channel, reason=""):
        # No MTProto inline bot in RCUB: honest False, like
        # upstream with the inline bot off.
        return False

    async def on_install(self):
        pass

    async def on_load(self):
        pass

    async def on_unload(self):
        pass

    def _ethene_start_loops(self):
        self._ethene_bind()
        for name in self._ethene_loop_names:
            declared = getattr(type(self), name)
            if declared.autostart:
                getattr(self, name).start()

    def _ethene_release(self):
        if getattr(self, "_ethene_bound", False):
            self._ethene_released = True
            for name in self._ethene_loop_names:
                runner = vars(self).get(name)
                if isinstance(runner, _EtheneLoopRunner):
                    runner.stop()
            for task in list(self._ethene_tasks):
                task.cancel()
            self._ethene_config._stop()


_ETHENE_EMOJI = _ethene_emoji_namespace()
_ETHENE_FILTERS = _ethene_filters_namespace()


def _ethene_split_args(args):
    try:
        words = _shlex.split(args)
    except ValueError:
        words = args.split()
    return [word for word in words if word]


# ---------------------------------------------------------------- .atx

_ETHENE_ATX_API = 1
_ETHENE_ATX_ID = _re.compile(r"[a-z][a-z0-9_]{1,31}")
_ETHENE_ATX_MAX_ARCHIVE = 20 * 1024 * 1024
_ETHENE_ATX_MAX_TREE = 20 * 1024 * 1024
_ETHENE_ATX_MAX_FILE = 5 * 1024 * 1024
_ETHENE_ATX_MAX_FILES = 500
_ETHENE_ZSTD_MAGIC = b"\x28\xb5\x2f\xfd"
_ETHENE_ATX_NEEDED = {"module.toml", "__init__.py"}
_ETHENE_ATX_JUNK = {"__pycache__", ".git", "__MACOSX", ".DS_Store"}


class _EtheneSourceError(Exception):
    def __init__(self, reason, detail=""):
        super().__init__(reason, detail)
        self.reason = reason
        self.detail = str(detail)[:300]

    def __str__(self):
        return "%s: %s" % (self.reason, self.detail) \
            if self.detail else self.reason


def _ethene_zstd_decompress(data, limit):
    try:
        from compression import zstd
        return zstd.decompress(data)
    except ImportError:
        pass
    try:
        import zstandard
        return zstandard.ZstdDecompressor().decompress(
            data, max_output_size=limit)
    except ImportError:
        pass
    import shutil
    import subprocess
    exe = shutil.which("zstd") or shutil.which("unzstd")
    if exe:
        proc = subprocess.run(
            [exe, "-d", "-c", "-q"], input=data,
            capture_output=True, timeout=60)
        if proc.returncode == 0:
            return proc.stdout
        raise _EtheneSourceError(
            "bad_archive", proc.stderr.decode("utf-8", "replace"))
    raise _EtheneSourceError(
        "bad_archive",
        "no zstd available (Python 3.14 compression.zstd, "
        "zstandard package or zstd binary needed for .atx)")


def _ethene_zstd_compress(data):
    try:
        from compression import zstd
        return zstd.compress(data, level=10)
    except ImportError:
        pass
    try:
        import zstandard
        return zstandard.ZstdCompressor(level=10).compress(data)
    except ImportError:
        pass
    import shutil
    import subprocess
    exe = shutil.which("zstd")
    if exe:
        proc = subprocess.run(
            [exe, "-10", "-c", "-q"], input=data,
            capture_output=True, timeout=60)
        if proc.returncode == 0:
            return proc.stdout
    raise _EtheneSourceError(
        "bad_archive", "no zstd available to pack .atx")


def _ethene_clean_path(name):
    parts = [p for p in name.split("/") if p not in ("", ".")]
    if name.startswith("/") or "\\" in name or "\0" in name \
            or ".." in parts:
        raise _EtheneSourceError("bad_archive", "%s: bad path" % name)
    if len(name.encode()) > 1024 or any(
            len(p.encode()) > 255 for p in parts):
        raise _EtheneSourceError(
            "bad_archive", "the path is too long: %s" % name)
    return "/".join(parts)


def _ethene_is_junk(path):
    parts = path.split("/")
    return bool(_ETHENE_ATX_JUNK & set(parts)) \
        or path.endswith(".pyc") or parts[-1].startswith("._")


def _ethene_read_meta(data):
    try:
        text = data.decode("utf-8-sig")
    except UnicodeDecodeError:
        raise _EtheneSourceError("bad_unicode", "module.toml") \
            from None
    try:
        import tomllib
    except ImportError:
        tomllib = None
    if tomllib is not None:
        try:
            doc = tomllib.loads(text)
        except Exception as e:
            raise _EtheneSourceError("bad_meta", str(e)) from None
    else:
        doc = _ethene_parse_toml_fallback(text)
    api = doc.pop("api", None)
    if type(api) is not int or api != _ETHENE_ATX_API:
        raise _EtheneSourceError(
            "bad_api", "missing" if api is None else repr(api))
    fields = {
        "id": str, "name": str, "version": str, "author": str,
        "description": str, "banner": str, "icon": str,
        "dependencies": list, "system-packages": list,
        "requires-python": str, "needs": list, "replaces": str}
    for key in doc:
        if key not in fields:
            raise _EtheneSourceError("unknown_field", key)
    module_id = doc.get("id")
    if not isinstance(module_id, str) \
            or not _ETHENE_ATX_ID.fullmatch(module_id):
        raise _EtheneSourceError(
            "bad_id", "missing" if module_id is None
            else repr(module_id))
    values = {}
    for key, value in doc.items():
        if fields[key] is str:
            if not isinstance(value, str):
                raise _EtheneSourceError(
                    "bad_meta", "%s: must be a string" % key)
            values[key.replace("-", "_")] = value
        else:
            if not isinstance(value, list) or not all(
                    isinstance(x, str) for x in value):
                raise _EtheneSourceError(
                    "bad_meta", "%s: must be a list of strings" % key)
            values[key.replace("-", "_")] = tuple(value)
    for key in ("dependencies", "system-packages"):
        for item in doc.get(key, ()):
            if not _re.fullmatch(
                    r"[A-Za-z0-9][A-Za-z0-9+._:@/=~-]*(?<!-)", item) \
                    and key == "system-packages":
                raise _EtheneSourceError(
                    "bad_meta", "%s: %r is not a package" % (key, item))
    values.setdefault("name", values.get("name") or module_id)
    return _EtheneMeta(**values)


def _ethene_parse_toml_fallback(text):
    """module.toml subset for Python < 3.11 (no tomllib):
    key = "string" / integer / ["a", "b"] lines only."""
    doc = {}
    for line in text.splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        match = _re.match(r"([A-Za-z0-9_-]+)\s*=\s*(.+)$", line)
        if not match:
            raise _EtheneSourceError("bad_meta", line)
        key, raw = match.groups()
        try:
            doc[key] = _ast.literal_eval(raw)
        except Exception:
            raise _EtheneSourceError(
                "bad_meta", "%s: %s" % (key, raw)) from None
    return doc


def _ethene_check_python(path, data):
    try:
        data.decode("utf-8")
    except UnicodeDecodeError:
        raise _EtheneSourceError("bad_unicode", path) from None
    try:
        tree = _ast.parse(data, path)
        compile(tree, path, "exec", dont_inherit=True)
    except SyntaxError as e:
        raise _EtheneSourceError(
            "syntax", "%s:%s: %s" % (path, e.lineno, e.msg)) from None
    except (ValueError, RecursionError, MemoryError) as e:
        raise _EtheneSourceError("syntax", "%s: %s" % (path, e)) \
            from None
    depth = path.count("/") + 1
    for node in _ast.walk(tree):
        if isinstance(node, _ast.ImportFrom) and node.level > depth:
            raise _EtheneSourceError(
                "outside_import", "%s:%s" % (path, node.lineno))


def _ethene_package(files):
    missing = _ETHENE_ATX_NEEDED - files.keys()
    if missing:
        raise _EtheneSourceError(
            "not_a_module", "no %s" % ", ".join(sorted(missing)))
    meta = _ethene_read_meta(files["module.toml"])
    for path, data in files.items():
        if path.endswith(".py"):
            _ethene_check_python(path, data)
    return files, meta


def _ethene_read_atx(data):
    """(files, meta) from .atx bytes, upstream source.read rules."""
    if len(data) > _ETHENE_ATX_MAX_ARCHIVE:
        raise _EtheneSourceError(
            "archive_too_big",
            "the limit is %s bytes" % _ETHENE_ATX_MAX_ARCHIVE)
    if not data.startswith(_ETHENE_ZSTD_MAGIC):
        head = data.lstrip()[:9].lower()
        if head.startswith((b"<!doctype", b"<html")):
            raise _EtheneSourceError("web_page")
        try:
            data.decode("utf-8")
            reason = "old_format" if data and b"\0" not in data \
                else "not_atx"
        except UnicodeDecodeError:
            reason = "not_atx"
        raise _EtheneSourceError(reason)
    raw = _ethene_zstd_decompress(
        data, _ETHENE_ATX_MAX_TREE + _ETHENE_ATX_MAX_FILES * 4096)
    files = {}
    total = 0
    try:
        with _tarfile.open(fileobj=_io.BytesIO(raw), mode="r:") as tar:
            for member in tar:
                path = _ethene_clean_path(member.name)
                if _ethene_is_junk(path) or member.isdir():
                    continue
                if not path or not member.isreg() \
                        or member.issparse() or member.size < 0:
                    raise _EtheneSourceError(
                        "bad_archive",
                        "%s: not a regular file" % member.name)
                if path in files:
                    raise _EtheneSourceError(
                        "bad_archive", "%s: comes twice" % path)
                if member.size > _ETHENE_ATX_MAX_FILE:
                    raise _EtheneSourceError(
                        "file_too_big",
                        "%s: the limit is %s bytes"
                        % (path, _ETHENE_ATX_MAX_FILE))
                total += member.size
                if total > _ETHENE_ATX_MAX_TREE:
                    raise _EtheneSourceError(
                        "archive_too_big", "too much data in it")
                if len(files) >= _ETHENE_ATX_MAX_FILES:
                    raise _EtheneSourceError(
                        "too_many_files",
                        "the limit is %s" % _ETHENE_ATX_MAX_FILES)
                files[path] = tar.extractfile(member).read()
    except _EtheneSourceError:
        raise
    except Exception as e:
        raise _EtheneSourceError("bad_archive", str(e)) from e
    tops = {path.split("/")[0] for path in files}
    if not _ETHENE_ATX_NEEDED <= files.keys() and len(tops) == 1:
        top = tops.pop() + "/"
        files = {path[len(top):]: content
                 for path, content in files.items()}
    return _ethene_package(files)


def _ethene_pack_atx(files):
    for path in files:
        if not path or _ethene_clean_path(path) != path:
            raise _EtheneSourceError(
                "bad_archive", "%r: bad path" % path)
    _ethene_package(dict(files))
    out = _io.BytesIO()
    with _tarfile.open(fileobj=out, mode="w",
                       format=_tarfile.PAX_FORMAT) as tar:
        for path in sorted(files):
            info = _tarfile.TarInfo(path)
            info.size = len(files[path])
            info.mode = 0o644
            tar.addfile(info, _io.BytesIO(files[path]))
    return _ethene_zstd_compress(out.getvalue())


def _ethene_atx_hash(files):
    tree = _hashlib.sha256()
    for path in sorted(files):
        digest = _hashlib.sha256(files[path]).hexdigest()
        tree.update(("%s\0%s\n" % (path, digest)).encode())
    return tree.hexdigest()


def _ethene_install_atx(data, modules_dir=None):
    """Install an .atx package: files to <modules>/.ataraxia/<id>/,
    a generated <id>.py shim loads the package so relative imports
    and locales work through the normal module loader."""
    files, meta = _ethene_read_atx(data)
    base = pathlib.Path(modules_dir or _MODULES_DIR)
    package_dir = base / ".ataraxia" / meta.id
    package_dir.mkdir(parents=True, exist_ok=True)
    for path, content in files.items():
        target = package_dir / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(content)
    locales = {}
    for path, content in files.items():
        if path.startswith("locales/") and path.endswith(
                (".yml", ".yaml", ".json")):
            lang = path.split("/")[1].rsplit(".", 1)[0]
            table = {}
            if path.endswith(".json"):
                try:
                    parsed = json.loads(content.decode("utf-8"))
                    if isinstance(parsed, dict):
                        table = {str(k): str(v)
                                 for k, v in parsed.items()}
                except Exception:
                    table = {}
            else:
                for line in content.decode(
                        "utf-8", "replace").splitlines():
                    match = _re.match(
                        r"\s*([A-Za-z0-9_.-]+)\s*:\s*(.+?)\s*$", line)
                    if match:
                        table[match.group(1)] = match.group(2).strip(
                            "\"'")
            if table:
                locales[lang] = table
    shim = (
        "# name: %s\n# author: %s\n# version: %s\n"
        "# description: %s\n"
        "import importlib.util as _ilu\n"
        "import os as _os\n"
        "import sys as _sys\n"
        "_pkg_dir = _os.path.join(_os.path.dirname("
        "_os.path.abspath(__file__)), '.ataraxia', %r)\n"
        "_spec = _ilu.spec_from_file_location(\n"
        "    'ataraxia_pkg_%s', _os.path.join(_pkg_dir, '__init__.py'),\n"
        "    submodule_search_locations=[_pkg_dir])\n"
        "_mod = _ilu.module_from_spec(_spec)\n"
        "_sys.modules[_spec.name] = _mod\n"
        "_spec.loader.exec_module(_mod)\n"
        "from ataraxia.api import Module as _EtheneModuleBase\n"
        "for _name in dir(_mod):\n"
        "    _obj = getattr(_mod, _name)\n"
        "    if isinstance(_obj, type) and issubclass("
        "_obj, _EtheneModuleBase) and _obj is not _EtheneModuleBase:\n"
        "        _obj.__module__ = __name__\n"
        "        from ataraxia.runtime.source import Meta as _Meta\n"
        "        _obj._ethene_meta = _Meta(**%r)\n"
        "        globals()[_name] = _obj\n"
        % (meta.name, meta.author, meta.version, meta.description,
           meta.id, meta.id,
           {k: getattr(meta, k) for k in
            ("id", "name", "version", "author", "description",
             "banner", "icon", "dependencies", "system_packages",
             "requires_python", "needs", "replaces")}))
    if locales:
        shim += (
            "for _name in list(globals()):\n"
            "    _obj = globals()[_name]\n"
            "    if isinstance(_obj, type):\n"
            "        _obj._ethene_locales = %r\n" % (locales,))
    (base / (meta.id + ".py")).write_text(shim, encoding="utf-8")
    return meta


def _ethene_api_namespace(utils_mod, validators_mod):
    ns = types.SimpleNamespace()
    ns.Module = _EtheneModule
    ns.Config = _EtheneConfig
    ns.Option = _EtheneOption
    ns.Role = _EtheneRole
    ns.LoadError = _EtheneLoadError
    ns.Suspend = _EtheneSuspend
    ns.command = _ethene_command
    ns.watcher = _ethene_watcher
    ns.raw = _ethene_raw
    ns.inline_query = _ethene_inline_query
    ns.guest_command = _ethene_guest_command
    ns.callback = _ethene_callback
    ns.bot_event = _ethene_bot_event
    ns.placeholder = _ethene_placeholder
    ns.loop = _EtheneLoop
    ns.filters = _ETHENE_FILTERS
    ns.emoji = _ETHENE_EMOJI
    ns.utils = utils_mod
    ns.validators = validators_mod
    ns.__all__ = [
        "Config", "LoadError", "Module", "Option", "Role", "Suspend",
        "bot_event", "callback", "command", "emoji", "filters",
        "guest_command", "inline_query", "loop", "placeholder",
        "raw", "utils", "validators", "watcher"]
    return ns
