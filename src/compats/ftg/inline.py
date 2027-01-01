# FTG inline: self.inline.form/gallery/list/query_gallery,
# InlineManager, inline types and mixin units.
#
# Upstream FTG (2019 tree) has no inline bot; later FTG
# modules use the inline surface Hikka inherited. The sidecar
# _InlineProxy already implements form/gallery/list/
# query_gallery over the kernel inline bot, so InlineManager
# subclasses it when present and otherwise proxies the shared
# _INLINE instance; with neither, form-like calls raise
# InlineDownError honestly instead of faking a form.

_ftg_InlineProxyBase = _ftg_g("_InlineProxy")


class _FTGInlineManagerFallback:
    """Proxy to the shared _INLINE instance (or honest-down)."""

    def __init__(self, inline=None):
        object.__setattr__(self, "_ftg_inline", inline)

    def _ftg_target(self):
        return object.__getattribute__(self, "_ftg_inline") \
            or _ftg_g("_INLINE")

    def __getattr__(self, name):
        if name.startswith("_ftg_"):
            raise AttributeError(name)
        target = self._ftg_target()
        if target is not None and hasattr(target, name):
            return getattr(target, name)
        if name in ("bot", "bot_username", "bot_id"):
            return None if name == "bot" else ""
        if name == "init_complete":
            return False
        raise AttributeError(name)

    def __setattr__(self, name, value):
        target = self._ftg_target()
        if target is not None and not name.startswith("_ftg_"):
            try:
                setattr(target, name, value)
                return
            except Exception:
                pass
        object.__setattr__(self, name, value)

    async def _ftg_call(self, name, *args, **kwargs):
        target = self._ftg_target()
        method = getattr(target, name, None) \
            if target is not None else None
        if method is None:
            raise _FTGInlineDownError(
                "inline.%s: inline bot is not available in "
                "this runtime" % name)
        return await _ftg_maybe_await(method(*args, **kwargs))

    async def form(self, *args, **kwargs):
        return await self._ftg_call("form", *args, **kwargs)

    async def gallery(self, *args, **kwargs):
        return await self._ftg_call("gallery", *args, **kwargs)

    async def list(self, *args, **kwargs):
        return await self._ftg_call("list", *args, **kwargs)

    async def query_gallery(self, *args, **kwargs):
        return await self._ftg_call(
            "query_gallery", *args, **kwargs)

    async def query(self, *args, **kwargs):
        return await self._ftg_call("query", *args, **kwargs)

    async def text(self, *args, **kwargs):
        return await self._ftg_call("text", *args, **kwargs)

    async def article(self, *args, **kwargs):
        return await self._ftg_call("article", *args, **kwargs)


if _ftg_InlineProxyBase is not None:
    class _FTGInlineManager(_ftg_InlineProxyBase):
        """InlineManager over the sidecar inline proxy; a new
        instance shares kernel state through _DB/_CLIENT."""

        def __init__(self, *args, **kwargs):
            super().__init__()

else:
    _FTGInlineManager = _FTGInlineManagerFallback


def _ftg_inline_type(name):
    existing = _ftg_g(name)
    if isinstance(existing, type):
        return existing
    return type(name, (object,), {
        "__doc__": "FTG inline %s (standalone fallback)." % name,
        "__init__": lambda self, *a, **k: (
            setattr(self, "_args", a),
            setattr(self, "_kwargs", k),
            [setattr(self, key, value)
             for key, value in k.items()]) and None,
    })


_FTGInlineMessage = _ftg_inline_type("InlineMessage")
_FTGInlineCall = _ftg_inline_type("InlineCall")
_FTGBotMessage = _ftg_inline_type("BotMessage")
_FTGBotInlineCall = _ftg_inline_type("BotInlineCall")
_FTGBotInlineMessage = _ftg_inline_type("BotInlineMessage")
_FTGInlineQuery = _ftg_inline_type("InlineQuery")
_FTGInlineUnit = _ftg_inline_type("InlineUnit")


class _FTGInlineResultsFallback(list):
    def add_article(self, *args, **kwargs):
        article = {"args": args}
        article.update(kwargs)
        self.append(article)
        return article


_FTGInlineResults = _ftg_g("InlineResults") \
    or _FTGInlineResultsFallback


class _FTGReplyMarkupFallback(list):
    """ReplyMarkup(rows): list of button rows."""


_FTGReplyMarkup = _ftg_g("HerokuReplyMarkup") \
    or _ftg_g("HikkaReplyMarkup") or _FTGReplyMarkupFallback


def _ftg_process_buttons(buttons=None, custom_map=None,
                         **kwargs):
    delegate = _ftg_g("_hh_process_buttons")
    if callable(delegate):
        return delegate(buttons, custom_map, **kwargs)
    if not buttons:
        return []
    if isinstance(buttons, dict):
        return [[buttons]]
    rows = []
    for row in buttons:
        if isinstance(row, dict):
            rows.append([row])
        elif isinstance(row, (list, tuple)):
            rows.append(list(row))
        else:
            rows.append([row])
    return rows


def _ftg_generate_markup(markup=None, custom_map=None, **kwargs):
    delegate = _ftg_g("_hh_generate_markup")
    if callable(delegate):
        return delegate(markup, custom_map, **kwargs)
    return _FTGReplyMarkup(
        _ftg_process_buttons(markup, custom_map, **kwargs))


def _ftg_sanitise_text(text):
    delegate = (_ftg_g("_UTILS_ATTRS") or {}).get(
        "sanitise_text")
    if callable(delegate):
        return delegate(text)
    return _ftg_escape_non_html(text)


def _ftg_inline_unit(name, global_name):
    existing = _ftg_g(global_name)
    if isinstance(existing, type):
        return existing

    class _Unit(_FTGInlineUnit):
        def __init__(self, manager=None, *args, **kwargs):
            self.manager = manager
            self.inline = manager
            for key, value in kwargs.items():
                setattr(self, key, value)

    _Unit.__name__ = name
    _Unit.__qualname__ = name
    return _Unit


_FTGInlineFormUnit = _ftg_inline_unit("Form", "_InlineFormUnit")
_FTGInlineGalleryUnit = _ftg_inline_unit(
    "Gallery", "_InlineGalleryUnit")
_FTGInlineListUnit = _ftg_inline_unit("List", "_InlineListUnit")
_FTGInlineQueryGalleryUnit = _ftg_inline_unit(
    "QueryGallery", "_InlineQueryGalleryUnit")
_FTGInlineEventsUnit = _ftg_inline_unit(
    "Events", "_InlineEventsUnit")
_FTGInlineBotPMUnit = _ftg_inline_unit(
    "BotPM", "_InlineBotPMUnit")
_FTGInlineTokenObtainmentUnit = _ftg_inline_unit(
    "TokenObtainment", "_InlineTokenObtainmentUnit")
_FTGInlineUtilsUnit = _ftg_inline_unit(
    "Utils", "_InlineUtilsUnit")


def _ftg_inline_types_attrs():
    return {
        "InlineMessage": _FTGInlineMessage,
        "InlineCall": _FTGInlineCall,
        "BotMessage": _FTGBotMessage,
        "BotInlineCall": _FTGBotInlineCall,
        "BotInlineMessage": _FTGBotInlineMessage,
        "InlineQuery": _FTGInlineQuery,
        "InlineUnit": _FTGInlineUnit,
        "InlineResults": _FTGInlineResults,
        "InlineManager": _FTGInlineManager,
        "ReplyMarkup": _FTGReplyMarkup,
        "HerokuReplyMarkup": _FTGReplyMarkup,
        "HikkaReplyMarkup": _FTGReplyMarkup,
        "FTGReplyMarkup": _FTGReplyMarkup,
        "InlineDownError": _FTGInlineDownError,
        "logger": _ftg_logger("inline.types"),
    }


def _ftg_inline_utils_attrs():
    inline = _ftg_g("_INLINE")
    return {
        "generate_markup": _ftg_generate_markup,
        "process_buttons": _ftg_process_buttons,
        "sanitise_text": _ftg_sanitise_text,
        "sanitize_text": _ftg_sanitise_text,
        "build_pagination": getattr(
            inline, "build_pagination", None),
        "check_inline_security": getattr(
            inline, "check_inline_security", None),
        "InlineUnit": _FTGInlineUnit,
        "Utils": _FTGInlineUtilsUnit,
        "ReplyMarkup": _FTGReplyMarkup,
        "HerokuReplyMarkup": _FTGReplyMarkup,
        "VALID_BUTTON_STYLES": {"danger", "primary", "success"},
        "logger": _ftg_logger("inline.utils"),
    }


def _ftg_inline_attrs():
    attrs = _ftg_inline_types_attrs()
    attrs.update({
        "Form": _FTGInlineFormUnit,
        "Gallery": _FTGInlineGalleryUnit,
        "List": _FTGInlineListUnit,
        "QueryGallery": _FTGInlineQueryGalleryUnit,
        "Events": _FTGInlineEventsUnit,
        "BotPM": _FTGInlineBotPMUnit,
        "TokenObtainment": _FTGInlineTokenObtainmentUnit,
        "Utils": _FTGInlineUtilsUnit,
        "generate_markup": _ftg_generate_markup,
        "process_buttons": _ftg_process_buttons,
        "sanitise_text": _ftg_sanitise_text,
        "sanitize_text": _ftg_sanitise_text,
        "logger": _ftg_logger("inline"),
    })
    return attrs
