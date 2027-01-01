# --- _event_filters.find_failed_tag ----------------------------
def _heroku_find_failed_tag(m, func, *, mime_type, get_chat_id):
    """First watcher tag that rejects message `m`, else None.
    Mirrors upstream reverse_mapping semantics for the tags
    RCUB knows; unknown tags never fail the message."""
    tags = getattr(func, "__watcher_tags__", None) or {}
    if not isinstance(tags, dict):
        return None

    def _mime():
        try:
            return mime_type(m) or ""
        except Exception:
            return ""

    checks = {
        "out": lambda: getattr(m, "out", True),
        "in": lambda: not getattr(m, "out", True),
        "only_messages": lambda: getattr(m, "action", None)
        is None,
        "editable": lambda: (
            bool(getattr(m, "out", False))
            and not getattr(m, "fwd_from", False)
            and not getattr(m, "sticker", False)
            and not getattr(m, "via_bot_id", False)),
        "mention": lambda: bool(getattr(m, "mentioned", False)),
        "no_mention": lambda: not getattr(m, "mentioned", False),
        "only_bots": lambda: bool(getattr(
            getattr(m, "sender", None), "bot", False)),
        "no_bots": lambda: not getattr(
            getattr(m, "sender", None), "bot", False),
        "no_media": lambda: not getattr(m, "media", False),
        "only_media": lambda: bool(getattr(m, "media", False)),
        "only_photos": lambda: _mime().startswith("image/"),
        "only_videos": lambda: _mime().startswith("video/"),
        "only_audios": lambda: _mime().startswith("audio/"),
        "only_stickers": lambda: bool(getattr(m, "sticker", False)),
        "only_docs": lambda: bool(getattr(m, "document", False)),
        "only_inline": lambda: bool(getattr(m, "via_bot_id", False)),
        "no_inline": lambda: not getattr(m, "via_bot_id", False),
        "only_channels": lambda: bool(getattr(m, "is_channel", False)),
        "only_groups": lambda: bool(getattr(m, "is_group", False)),
        "only_pm": lambda: bool(getattr(m, "is_private", False)),
        "no_pm": lambda: not getattr(m, "is_private", False),
        "no_channels": lambda: not getattr(m, "is_channel", False),
        "no_groups": lambda: not getattr(m, "is_group", False),
        "only_forwards": lambda: bool(getattr(m, "fwd_from", False)),
        "no_forwards": lambda: not getattr(m, "fwd_from", False),
        "only_reply": lambda: bool(
            getattr(m, "reply_to_msg_id", None)
            or getattr(m, "is_reply", False)),
        "no_reply": lambda: not (
            getattr(m, "reply_to_msg_id", None)
            or getattr(m, "is_reply", False)),
    }
    for tag, wanted in tags.items():
        check = checks.get(tag)
        if check is None or not wanted:
            continue
        try:
            if not check():
                return tag
        except Exception:
            continue
    return None


