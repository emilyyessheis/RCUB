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


