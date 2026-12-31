class _SecurityRecord:
    """loader.security record types (EventSecurityMeta /
    SecurityChatRules / SecurityChatDecision / SecurityChats /
    SecurityHandler): plain attribute records with upstream
    field defaults where known."""

    _fields = ()

    def __init__(self, *args, **kwargs):
        for index, field in enumerate(self._fields):
            if index < len(args):
                setattr(self, field, args[index])
            elif field in kwargs:
                setattr(self, field, kwargs.pop(field))
            else:
                setattr(self, field, None)
        for key, value in kwargs.items():
            setattr(self, key, value)

    def __repr__(self):
        inner = ", ".join(
            "%s=%r" % (f, getattr(self, f, None))
            for f in self._fields)
        return "%s(%s)" % (type(self).__name__, inner)


class _EventSecurityMeta(_SecurityRecord):
    _fields = ("chat_id", "user_id", "raw_text", "message_id")

    def __init__(self, *args, **kwargs):
        _SecurityRecord.__init__(self, *args, **kwargs)
        if self.raw_text is None:
            self.raw_text = ""


class _SecurityChatRules(_SecurityRecord):
    _fields = ("chat_id", "rules", "enabled")


class _SecurityChatDecision(_SecurityRecord):
    _fields = ("allowed", "reason", "chat_id", "user_id")


class _SecurityChats(_SecurityRecord):
    _fields = ("chats",)


class _SecurityHandler(_SecurityRecord):
    _fields = ("handler", "permissions")
