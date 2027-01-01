class _LiveSecurityList(list):
    """Module-level security.groups/all_users/sudo_users/
    support_users: computed on every read (a boot-time snapshot
    would be empty/stale)."""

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


def _hh_security_module_attrs():
    def checker():
        return SecurityChecker(_CLIENT, _DB)

    async def check(func, event):
        return await checker().check(func, event)

    return {
        "SecurityGroup": _HikkaSecurityGroup,
        "groups": _LiveSecurityList(lambda: checker().groups),
        "all_users": _LiveSecurityList(
            lambda: checker().all_users),
        "sudo_users": _LiveSecurityList(lambda: checker().sudo),
        "support_users": _LiveSecurityList(
            lambda: checker().support),
        "owner_id": _LiveSecurityList(
            lambda: [checker().owner] if checker().owner
            else []),
        "clear_cache": lambda: checker().clear_cache(),
        "get_flags": lambda user_id: checker().get_flags(user_id),
        "check": check,
    }




def _hh_patch_security():
    """Role-check fixes over the shim SecurityChecker:

    * get_flags(sudo) no longer implies SUPPORT (sudo and
      support are distinct roles; check() already treated them
      distinctly, get_flags disagreed).
    * Unknown sender (no sender_id) fails closed for PM/
      GROUP_MEMBER instead of passing on chat shape alone.
    * GROUP_OWNER/GROUP_ADMIN* with no participant data on the
      event resolve real permissions via client.get_permissions
      (the dispatcher event carries none, so admin-gated
      commands were denied for every non-owner admin), cached
      60s, concurrent lookups for one (chat, user) share a task
      shielded from individual cancellation, and clear_cache()
      invalidates in-flight lookups so a stale result cannot
      repopulate the cache after a reset.
    Specific rights stay specific: GROUP_ADMIN_BAN_USERS needs
    ban_users (or creator), GROUP_ADMIN needs any admin,
    GROUP_OWNER needs creator."""
    if getattr(SecurityChecker, "_hh_patched", False):
        return
    SecurityChecker._hh_patched = True
    SecurityChecker._hh_admin_cache = {}
    SecurityChecker._hh_admin_inflight = {}
    original_check = SecurityChecker.check
    original_get_flags = SecurityChecker.get_flags
    original_clear = SecurityChecker.clear_cache
    admin_required = GROUP_OWNER | GROUP_ADMIN_ANY

    def get_flags(self, obj):
        flags = original_get_flags(self, obj)
        if callable(obj):
            return flags
        try:
            user_id = abs(int(obj))
        except (TypeError, ValueError):
            return flags
        owner = self.owner
        if owner and user_id == abs(int(owner)):
            return flags
        if user_id in self.sudo and user_id not in self.support:
            flags &= ~SUPPORT
        return flags

    def _parse(args, kwargs):
        event = None
        for candidate in (kwargs.get("message"),
                          kwargs.get("event"),
                          kwargs.get("call")) + args:
            if candidate is not None and hasattr(
                    candidate, "sender_id"):
                event = candidate
                break
        flags = None
        for candidate in (kwargs.get("flags"),
                          kwargs.get("permissions"),
                          kwargs.get("security")) + args:
            if isinstance(candidate, int) and not isinstance(
                    candidate, bool):
                flags = candidate
                break
            if callable(candidate) and getattr(
                    candidate, "security", None):
                flags = candidate.security
                break
        return event, flags

    def _participant_flags(participant):
        if participant is None:
            return None
        if isinstance(participant, dict):
            inner = participant.get("participant") or participant
            ptype = str(inner.get("type")
                        or participant.get("type") or "")
            is_creator = bool(participant.get("is_creator")
                              or ptype in ("creator", "owner"))
            is_admin = bool(participant.get("is_admin")
                            or ptype == "admin" or is_creator)
            rights = inner.get("admin_rights") \
                or participant.get("admin_rights")
        else:
            ptype = str(getattr(
                getattr(participant, "participant", None),
                "type", "") or getattr(participant, "type", "")
                or "")
            is_creator = bool(
                getattr(participant, "is_creator", False)
                or getattr(participant, "creator", False)
                or ptype in ("creator", "owner"))
            is_admin = bool(
                getattr(participant, "is_admin", False)
                or ptype == "admin" or is_creator)
            rights = getattr(participant, "admin_rights", None)
        if is_creator:
            return GROUP_OWNER | GROUP_ADMIN_ANY | GROUP_MEMBER
        if is_admin or rights:
            flags = GROUP_ADMIN | GROUP_MEMBER
            for flag, right in _ADMIN_RIGHT_FLAGS.items():
                value = rights.get(right) \
                    if isinstance(rights, dict) \
                    else getattr(rights, right, False)
                if value or getattr(participant, right, False):
                    flags |= flag
            return flags
        return GROUP_MEMBER

    async def _resolve(self, chat_id, user_id):
        cache = SecurityChecker._hh_admin_cache
        key = (chat_id, user_id)
        try:
            client = self.client or _CLIENT
            participant = await asyncio.wait_for(
                client.get_permissions(chat_id, user_id),
                timeout=15)
            flags = _participant_flags(participant)
            if flags is None:
                flags = 0
        except Exception:
            flags = 0
        # A clear_cache() during the lookup invalidates it.
        if SecurityChecker._hh_admin_inflight.get(key) \
                is not asyncio.current_task():
            return flags
        now = time.monotonic()
        for stale in [k for k, (exp, _) in cache.items()
                      if exp <= now]:
            cache.pop(stale, None)
        while len(cache) >= 512:
            cache.pop(next(iter(cache)), None)
        cache[key] = (now + 60.0, flags)
        return flags

    async def _admin_flags(self, chat_id, user_id):
        key = (chat_id, user_id)
        cached = SecurityChecker._hh_admin_cache.get(key)
        if cached is not None:
            expires_at, flags = cached
            if expires_at > time.monotonic():
                return flags
            SecurityChecker._hh_admin_cache.pop(key, None)
        inflight = SecurityChecker._hh_admin_inflight
        task = inflight.get(key)
        if task is None:
            task = asyncio.ensure_future(
                _resolve(self, chat_id, user_id))
            inflight[key] = task

            def discard(completed, _key=key):
                if inflight.get(_key) is completed:
                    inflight.pop(_key, None)

            task.add_done_callback(discard)
        # One cancelled command must not cancel another
        # command's permission check sharing this lookup.
        return await asyncio.shield(task)

    async def check(self, *args, **kwargs):
        event, flags = _parse(args, kwargs)
        if flags is not None and flags & EVERYONE:
            return True
        sender_id = kwargs.get("user_id") \
            or kwargs.get("sender_id")
        if sender_id is None and event is not None:
            sender_id = getattr(event, "sender_id", None)
            if not sender_id:
                from_user = getattr(event, "from_user", None)
                sender_id = getattr(from_user, "id", None)
        try:
            sender_id = abs(int(sender_id)) if sender_id else 0
        except (TypeError, ValueError):
            sender_id = 0
        outgoing = bool(kwargs.get("outgoing")
                        or getattr(event, "outgoing", False))
        if not sender_id and not outgoing:
            return False
        if await original_check(self, *args, **kwargs):
            return True
        # Admin/owner fallback only when the event carried no
        # participant data at all (present-but-empty rights are
        # a definitive non-admin answer, not a lookup trigger).
        if flags is None or not flags & admin_required:
            return False
        chat_id = kwargs.get("chat_id")
        if chat_id is None and event is not None:
            chat_id = getattr(event, "chat_id", None)
        try:
            chat_id = int(chat_id or 0)
        except (TypeError, ValueError):
            return False
        if chat_id >= 0 or not sender_id:
            return False
        sender = getattr(event, "sender", None) \
            if event is not None else None
        if kwargs.get("participant") is not None \
                or kwargs.get("admin_rights") is not None \
                or kwargs.get("is_admin") is not None \
                or kwargs.get("is_creator") is not None \
                or getattr(sender, "participant", None) is not None \
                or getattr(sender, "admin_rights", None) is not None \
                or getattr(sender, "is_admin", None) is not None \
                or getattr(sender, "is_creator", None) is not None:
            return False
        resolved = await _admin_flags(self, chat_id, sender_id)
        return bool(flags & resolved & admin_required)

    def clear_cache(self):
        original_clear(self)
        SecurityChecker._hh_admin_cache.clear()
        SecurityChecker._hh_admin_inflight.clear()

    SecurityChecker.get_flags = get_flags
    SecurityChecker.check = check
    SecurityChecker.__call__ = check
    SecurityChecker.clear_cache = clear_cache
