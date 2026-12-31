# --- utils submodule specifics ---------------------------------
def _heroku_normalize_prefixes(value):
    if value is None:
        return ["."]
    if isinstance(value, str):
        return [value] if value else ["."]
    out = [str(v) for v in value if str(v)]
    return out or ["."]


def _heroku_format_prefixes(value):
    return " ".join("`%s`" % p
                    for p in _heroku_normalize_prefixes(value))


def _heroku_match_prefix(text, prefixes, translation=None):
    for prefix in sorted(_heroku_normalize_prefixes(prefixes),
                         key=len, reverse=True):
        if text.startswith(prefix):
            return prefix
    return None


def _heroku_user_prefixes(db, namespace, user_id=None, self_id=None):
    try:
        value = db.get(namespace, "prefixes", None)
    except Exception:
        value = None
    return _heroku_normalize_prefixes(value)


_TELEGRAM_HTML_TAGS = {
    "b", "strong", "i", "em", "u", "ins", "s", "strike", "del",
    "code", "pre", "a", "tg-emoji", "tg-spoiler", "blockquote",
    "span",
}
_TAG_RE = re.compile(r"</?([a-zA-Z][a-zA-Z0-9\-]*)(?:\s[^<>]*)?>")


def _heroku_is_private_asset_channel(entity):
    return bool(getattr(entity, "megagroup", False)
                and not getattr(entity, "username", None))


class _LazyPlaceholderData(dict):
    """utils.placeholders.LazyPlaceholderData: dict whose values
    may be callables resolved on access."""

    def __getitem__(self, key):
        value = super().__getitem__(key)
        return value() if callable(value) else value

    def get(self, key, default=None):
        try:
            return self[key]
        except KeyError:
            return default


def _heroku_answer_with_media_fallback(*args, **kwargs):
    raise NotImplementedError(
        "heroku.utils.messages.answer_with_media_fallback: use "
        "utils.answer with media= in RCUB")


def _heroku_filter_rich_lines(lines, *args, **kwargs):
    return [line for line in lines if str(line).strip()]


def _heroku_install_rich_message_support(*args, **kwargs):
    return False


def _heroku_copy_tl(o, **kwargs):
    import copy as _copy
    clone = _copy.copy(o)
    for key, value in kwargs.items():
        setattr(clone, key, value)
    return clone


def _heroku_allowed_ids(*args, **kwargs):
    return []


