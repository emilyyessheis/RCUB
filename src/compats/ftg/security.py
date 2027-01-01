# FTG security: OWNER/SUDO/... flags + @loader.owner etc.
#
# Upstream FTG (2019 tree) has no security module -- commands
# were owner-only by construction. Later FTG modules import
# the flag/decorator surface Hikka inherited from FTG's
# descendants, so it is provided here with the exact sidecar
# bit values (dispatch checks func.security against them).
# Existing sidecar constants/decorators/checker are reused
# when present; standalone fallbacks implement the same bits
# and a db-backed checker.

_FTG_SECURITY_BITS = (
    ("OWNER", 1 << 0), ("SUDO", 1 << 1), ("SUPPORT", 1 << 2),
    ("GROUP_OWNER", 1 << 3),
    ("GROUP_ADMIN_ADD_ADMINS", 1 << 4),
    ("GROUP_ADMIN_CHANGE_INFO", 1 << 5),
    ("GROUP_ADMIN_BAN_USERS", 1 << 6),
    ("GROUP_ADMIN_DELETE_MESSAGES", 1 << 7),
    ("GROUP_ADMIN_PIN_MESSAGES", 1 << 8),
    ("GROUP_ADMIN_INVITE_USERS", 1 << 9),
    ("GROUP_ADMIN", 1 << 10), ("GROUP_MEMBER", 1 << 11),
    ("PM", 1 << 12), ("EVERYONE", 1 << 13),
)
_FTG_SECURITY_CONSTANTS = {}
for _ftg_name, _ftg_bit in _FTG_SECURITY_BITS:
    _ftg_existing = _ftg_g(_ftg_name)
    _FTG_SECURITY_CONSTANTS[_ftg_name] = _ftg_existing \
        if isinstance(_ftg_existing, int) else _ftg_bit
del _ftg_name, _ftg_bit, _ftg_existing

_FTG_GROUP_ADMIN_ANY = (
    _FTG_SECURITY_CONSTANTS["GROUP_ADMIN_ADD_ADMINS"]
    | _FTG_SECURITY_CONSTANTS["GROUP_ADMIN_CHANGE_INFO"]
    | _FTG_SECURITY_CONSTANTS["GROUP_ADMIN_BAN_USERS"]
    | _FTG_SECURITY_CONSTANTS["GROUP_ADMIN_DELETE_MESSAGES"]
    | _FTG_SECURITY_CONSTANTS["GROUP_ADMIN_PIN_MESSAGES"]
    | _FTG_SECURITY_CONSTANTS["GROUP_ADMIN_INVITE_USERS"]
    | _FTG_SECURITY_CONSTANTS["GROUP_ADMIN"])
_FTG_DEFAULT_PERMISSIONS = _ftg_g("DEFAULT_PERMISSIONS") or \
    _FTG_SECURITY_CONSTANTS["OWNER"]
_FTG_PUBLIC_PERMISSIONS = _ftg_g("PUBLIC_PERMISSIONS") or (
    _FTG_SECURITY_CONSTANTS["GROUP_OWNER"] | _FTG_GROUP_ADMIN_ANY
    | _FTG_SECURITY_CONSTANTS["GROUP_MEMBER"]
    | _FTG_SECURITY_CONSTANTS["PM"])
_FTG_ALL_PERMISSIONS = _ftg_g("ALL_PERMISSIONS") or \
    ((1 << 14) - 1)
_FTG_BITMAP = dict(_FTG_SECURITY_CONSTANTS)


def _ftg_sec(func, flags):
    """Mark func.security (OWNER always included, as sidecar)."""
    existing = _ftg_g("_sec")
    if callable(existing):
        return existing(func, flags)
    func.security = getattr(func, "security", 0) \
        | _FTG_SECURITY_CONSTANTS["OWNER"] | flags
    return func


def _ftg_security_decorator(global_name, flag_name):
    existing = _ftg_g(global_name)
    if callable(existing):
        return existing
    flags = _FTG_ALL_PERMISSIONS if flag_name == "ALL" else \
        _FTG_SECURITY_CONSTANTS[flag_name]

    def decorator(func):
        return _ftg_sec(func, flags)

    decorator.__name__ = global_name.replace("sec_", "")
    return decorator


_ftg_owner = _ftg_security_decorator("sec_owner", "OWNER")
_ftg_sudo = _ftg_security_decorator("sec_sudo", "SUDO")
_ftg_support = _ftg_security_decorator("sec_support", "SUPPORT")
_ftg_group_owner = _ftg_security_decorator(
    "sec_group_owner", "GROUP_OWNER")
_ftg_group_admin = _ftg_security_decorator(
    "sec_group_admin", "GROUP_ADMIN")
_ftg_group_member = _ftg_security_decorator(
    "sec_group_member", "GROUP_MEMBER")
_ftg_pm = _ftg_security_decorator("sec_pm", "PM")
_ftg_unrestricted = _ftg_security_decorator(
    "sec_unrestricted", "ALL")
_ftg_inline_everyone = _ftg_security_decorator(
    "sec_inline_everyone", "EVERYONE")


def _ftg_group_admin_flag(flag_name):
    def decorator(func):
        return _ftg_sec(func, _FTG_SECURITY_CONSTANTS[flag_name])
    return decorator


class _FTGSecurityGroupFallback:
    def __init__(self, name="", users=None, permissions=None):
        self.name = name
        self.users = list(users or [])
        self.permissions = list(permissions or [])


_FTGSecurityGroup = _ftg_g("SecurityGroup") \
    or _FTGSecurityGroupFallback


class _FTGSecurityCheckerFallback:
    """Db-backed checker for standalone use: owner/sudo/support
    lists live under the "ftg.security" db owner."""

    def __init__(self, client=None, db=None, owner_id=None):
        self.client = client
        self.db = db
        self._owner_id = owner_id

    def _db(self):
        if self.db is not None:
            return self.db
        return _ftg_g("_DB")

    def _list(self, key):
        db = self._db()
        if db is None:
            return []
        try:
            value = db.get("ftg.security", key, [])
        except Exception:
            return []
        return list(value or [])

    @property
    def owner(self):
        if self._owner_id:
            return self._owner_id
        state = _ftg_g("_STATE")
        return getattr(state, "owner_id", None)

    @owner.setter
    def owner(self, value):
        self._owner_id = value

    @property
    def sudo(self):
        return self._list("sudo")

    @sudo.setter
    def sudo(self, value):
        db = self._db()
        if db is not None:
            db.set("ftg.security", "sudo", list(value or []))

    @property
    def support(self):
        return self._list("support")

    @support.setter
    def support(self, value):
        db = self._db()
        if db is not None:
            db.set("ftg.security", "support",
                   list(value or []))

    @property
    def all_users(self):
        users = []
        for user in ([self.owner] if self.owner else []) \
                + self.sudo + self.support:
            if user not in users:
                users.append(user)
        return users

    @property
    def groups(self):
        return []

    def get_flags(self, obj):
        if callable(obj):
            return getattr(obj, "security", 0) \
                or _FTG_DEFAULT_PERMISSIONS
        try:
            user_id = abs(int(obj))
        except (TypeError, ValueError):
            return 0
        flags = 0
        if self.owner and user_id == abs(int(self.owner)):
            flags |= _FTG_ALL_PERMISSIONS
        if user_id in [abs(int(u)) for u in self.sudo]:
            flags |= _FTG_SECURITY_CONSTANTS["SUDO"]
        if user_id in [abs(int(u)) for u in self.support]:
            flags |= _FTG_SECURITY_CONSTANTS["SUPPORT"]
        return flags

    async def check(self, message=None, func=None, *args,
                    **kwargs):
        flags = kwargs.get("flags") or kwargs.get("security")
        if flags is None and callable(func):
            flags = getattr(func, "security", 0)
        if flags is None and callable(message):
            flags = getattr(message, "security", 0)
            message = None
        if not flags:
            flags = _FTG_DEFAULT_PERMISSIONS
        if flags & _FTG_SECURITY_CONSTANTS["EVERYONE"]:
            return True
        sender_id = kwargs.get("user_id") \
            or kwargs.get("sender_id") \
            or getattr(message, "sender_id", None) \
            or getattr(message, "from_id", None)
        if not sender_id:
            return bool(getattr(message, "outgoing", False))
        return bool(self.get_flags(sender_id) & flags)

    __call__ = check

    def clear_cache(self):
        return None


_FTGSecurityChecker = _ftg_g("SecurityChecker") \
    or _FTGSecurityCheckerFallback


class _FTGLiveSecurityList(list):
    """security.groups/all_users/... computed on every read."""

    def __init__(self, getter):
        super().__init__()
        self._getter = getter

    def _items(self):
        try:
            return list(self._getter())
        except Exception:
            return []

    def __iter__(self):
        return iter(self._items())

    def __len__(self):
        return len(self._items())

    def __getitem__(self, index):
        return self._items()[index]

    def __contains__(self, item):
        return item in self._items()

    def __bool__(self):
        return bool(self._items())

    def __repr__(self):
        return repr(self._items())

    def __eq__(self, other):
        return self._items() == list(other)


def _ftg_checker():
    return _FTGSecurityChecker(_ftg_g("_CLIENT"), _ftg_g("_DB"))


def _ftg_security_attrs():
    async def check(func=None, event=None, *args, **kwargs):
        return await _ftg_checker().check(
            event, func, *args, **kwargs)

    attrs = dict(_FTG_SECURITY_CONSTANTS)
    attrs.update({
        "GROUP_ADMIN_ANY": _FTG_GROUP_ADMIN_ANY,
        "DEFAULT_PERMISSIONS": _FTG_DEFAULT_PERMISSIONS,
        "PUBLIC_PERMISSIONS": _FTG_PUBLIC_PERMISSIONS,
        "ALL": _FTG_ALL_PERMISSIONS,
        "BITMAP": dict(_FTG_BITMAP),
        "owner": _ftg_owner,
        "sudo": _ftg_sudo,
        "support": _ftg_support,
        "group_owner": _ftg_group_owner,
        "group_admin": _ftg_group_admin,
        "group_admin_add_admins": _ftg_group_admin_flag(
            "GROUP_ADMIN_ADD_ADMINS"),
        "group_admin_change_info": _ftg_group_admin_flag(
            "GROUP_ADMIN_CHANGE_INFO"),
        "group_admin_ban_users": _ftg_group_admin_flag(
            "GROUP_ADMIN_BAN_USERS"),
        "group_admin_delete_messages": _ftg_group_admin_flag(
            "GROUP_ADMIN_DELETE_MESSAGES"),
        "group_admin_pin_messages": _ftg_group_admin_flag(
            "GROUP_ADMIN_PIN_MESSAGES"),
        "group_admin_invite_users": _ftg_group_admin_flag(
            "GROUP_ADMIN_INVITE_USERS"),
        "group_member": _ftg_group_member,
        "pm": _ftg_pm,
        "unrestricted": _ftg_unrestricted,
        "inline_everyone": _ftg_inline_everyone,
        "SecurityGroup": _FTGSecurityGroup,
        "SecurityChecker": _FTGSecurityChecker,
        "SecurityManager": _FTGSecurityChecker,
        "groups": _FTGLiveSecurityList(
            lambda: _ftg_checker().groups),
        "all_users": _FTGLiveSecurityList(
            lambda: _ftg_checker().all_users),
        "sudo_users": _FTGLiveSecurityList(
            lambda: _ftg_checker().sudo),
        "support_users": _FTGLiveSecurityList(
            lambda: _ftg_checker().support),
        "owner_id": _FTGLiveSecurityList(
            lambda: [_ftg_checker().owner]
            if _ftg_checker().owner else []),
        "clear_cache": lambda: _ftg_checker().clear_cache(),
        "get_flags": lambda obj: _ftg_checker().get_flags(obj),
        "check": check,
        "logger": _ftg_logger("security"),
    })
    return attrs
