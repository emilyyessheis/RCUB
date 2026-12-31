
# ---------------------------------------------------------------------------
# Completion pass: upstream MCUB surface that was honest-missing
# or absent but is implementable in the compat layer (pure
# builders/parsers/records, or mapping onto the live hikka compat
# objects). Kernel-internal areas (dispatcher/repository/archive/
# scheduler/web/system modules) stay honest-missing: Rust owns
# them. mcub_utils is an external upstream package; its pure
# submodules are implemented here from upstream usage.
# ---------------------------------------------------------------------------

import hashlib as _hashlib
import html as _html_mod
import platform as _platform_mod
import threading as _threading
import uuid as _uuid


# --- core_inline.api.inline: button builders -------------------
def _mcub_with_emoji(button, emoji):
    if emoji:
        button["emoji"] = emoji
    return button


def _mcub_get_button_emoji(btn):
    style = getattr(btn, "style", None)
    if style is not None and getattr(style, "icon", None):
        return str(style.icon)
    if isinstance(btn, dict):
        return btn.get("emoji")
    return getattr(btn, "emoji", None)


def _mcub_build_button_callback(text, data, emoji=None):
    return _mcub_with_emoji(
        {"text": text, "callback_data": data}, emoji)


def _mcub_build_button_url(text, url, emoji=None):
    return _mcub_with_emoji({"text": text, "url": url}, emoji)


def _mcub_build_button_copy(text, copy_text, emoji=None):
    return _mcub_with_emoji(
        {"text": text, "copy_text": {"text": copy_text}}, emoji)


def _mcub_build_button_switch(text, query, hint="", emoji=None,
                              same_peer=False):
    btn = {"text": text}
    if same_peer or hint:
        btn["switch_inline_query_current_chat"] = hint or query
    else:
        btn["switch_inline_query"] = query
    return _mcub_with_emoji(btn, emoji)


def _mcub_build_button_phone(text, emoji=None):
    return _mcub_with_emoji(
        {"text": text, "request_contact": True}, emoji)


def _mcub_build_button_location(text, emoji=None):
    return _mcub_with_emoji(
        {"text": text, "request_location": True}, emoji)


def _mcub_build_button_game(text, emoji=None):
    return _mcub_with_emoji(
        {"text": text, "callback_game": {}}, emoji)


class _McubInlineButton:
    """core_inline.api.InlineButton declarative button model."""

    def __init__(self, text, type="callback", data=None, url=None,
                 copy_text=None, query="", hint="", emoji=None,
                 same_peer=False):
        self.text = text
        self.type = type
        self.data = data
        self.url = url
        self.copy_text = copy_text
        self.query = query
        self.hint = hint
        self.emoji = emoji
        self.same_peer = same_peer

    @classmethod
    def callback(cls, text, data, *, emoji=None):
        return cls(text=text, type="callback", data=data, emoji=emoji)

    @classmethod
    def url_button(cls, text, url, *, emoji=None):
        return cls(text=text, type="url", url=url, emoji=emoji)

    @classmethod
    def copy(cls, text, copy_text, *, emoji=None):
        return cls(text=text, type="copy", copy_text=copy_text,
                   emoji=emoji)

    @classmethod
    def switch(cls, text, query, *, hint="", same_peer=False,
               emoji=None):
        return cls(text=text, type="switch", query=query, hint=hint,
                   same_peer=same_peer, emoji=emoji)

    @classmethod
    def phone(cls, text, *, emoji=None):
        return cls(text=text, type="phone", emoji=emoji)

    @classmethod
    def location(cls, text, *, emoji=None):
        return cls(text=text, type="location", emoji=emoji)

    @classmethod
    def game(cls, text, *, emoji=None):
        return cls(text=text, type="game", emoji=emoji)

    def to_dict(self):
        if self.type == "url":
            return _mcub_build_button_url(
                self.text, self.url or "", self.emoji)
        if self.type == "copy":
            return _mcub_build_button_copy(
                self.text, self.copy_text or self.text, self.emoji)
        if self.type == "switch":
            return _mcub_build_button_switch(
                self.text, self.query, self.hint, self.emoji,
                same_peer=self.same_peer)
        if self.type == "phone":
            return _mcub_build_button_phone(self.text, self.emoji)
        if self.type == "location":
            return _mcub_build_button_location(self.text, self.emoji)
        if self.type == "game":
            return _mcub_build_button_game(self.text, self.emoji)
        return _mcub_build_button_callback(
            self.text, self.data or self.text, self.emoji)


def _mcub_build_inline_button(btn):
    if btn is None:
        return None
    if isinstance(btn, _McubInlineButton):
        return btn.to_dict()
    if isinstance(btn, dict):
        if "text" not in btn:
            return None
        out = dict(btn)
        b_type = out.pop("type", None)
        if b_type == "url" and "url" not in out:
            out["url"] = out.pop("data", "")
        elif b_type == "copy" and "copy_text" not in out:
            out["copy_text"] = {"text": out.pop("data", out["text"])}
        elif b_type in (None, "callback") and "callback_data" not in out \
                and not any(k in out for k in (
                    "url", "switch_inline_query",
                    "switch_inline_query_current_chat", "web_app",
                    "copy_text", "request_contact",
                    "request_location", "callback_game")):
            out["callback_data"] = out.pop("data", out["text"])
        return out
    text = getattr(btn, "text", None)
    if text is None:
        return None
    data = getattr(btn, "data", None)
    if isinstance(data, bytes):
        data = data.decode("utf-8", "replace")
    return _mcub_build_button_callback(
        str(text), data or str(text), _mcub_get_button_emoji(btn))


def _mcub_build_inline_keyboard_row(buttons):
    return [b for b in (_mcub_build_inline_button(x)
                        for x in buttons) if b is not None]


def _mcub_build_inline_keyboard(buttons):
    rows = []
    for row in buttons or []:
        if isinstance(row, (list, tuple)):
            rows.append(_mcub_build_inline_keyboard_row(row))
        else:
            rows.append(_mcub_build_inline_keyboard_row([row]))
    return {"inline_keyboard": rows}


class _McubInlineKeyboard:
    """core_inline.api.InlineKeyboard builder."""

    def __init__(self, rows=None):
        self.rows = list(rows or [])

    def row(self, *buttons):
        self.rows.append(list(buttons))
        return self

    def add(self, button, *, new_row=False):
        if new_row or not self.rows:
            self.rows.append([button])
        else:
            self.rows[-1].append(button)
        return self

    def to_dict(self):
        return _mcub_build_inline_keyboard(self.rows)


# Callback registry lives in compat state, not on the kernel
# proxy (modules never see the raw kernel in RCUB).
_MCUB_INLINE_CALLBACKS = {}
_MCUB_INLINE_CB_LOCK = _threading.Lock()


def _mcub_register_inline_callback(kernel, callback, *, args=None,
                                   kwargs=None, ttl=900, token=None):
    if not callable(callback):
        raise TypeError("callback must be callable")
    with _MCUB_INLINE_CB_LOCK:
        now = time.time()
        for key in [k for k, v in _MCUB_INLINE_CALLBACKS.items()
                    if v.get("expires_at") and v["expires_at"] < now]:
            _MCUB_INLINE_CALLBACKS.pop(key, None)
        tok = token or _uuid.uuid4().hex
        _MCUB_INLINE_CALLBACKS[tok] = {
            "handler": callback, "args": list(args or []),
            "kwargs": dict(kwargs or {}),
            "expires_at": now + ttl if ttl else None,
        }
        return tok


def _mcub_cleanup_inline_callback_map(kernel=None):
    with _MCUB_INLINE_CB_LOCK:
        now = time.time()
        for key in [k for k, v in _MCUB_INLINE_CALLBACKS.items()
                    if v.get("expires_at") and v["expires_at"] < now]:
            _MCUB_INLINE_CALLBACKS.pop(key, None)


def _mcub_make_cb_button(kernel, text, callback, *, args=None,
                         kwargs=None, ttl=900, token=None,
                         icon=None, style=None):
    tok = _mcub_register_inline_callback(
        kernel, callback, args=args, kwargs=kwargs, ttl=ttl,
        token=token)
    button = {"text": text, "callback_data": tok}
    if icon:
        button["emoji"] = icon
    if style:
        button["style"] = style
    return button


class _McubCodeInline:
    """core_inline.api.CodeInline facade over the inline proxy."""

    def __init__(self, kernel, *, ttl=900):
        self.kernel = kernel
        self.ttl = ttl

    def keyboard(self):
        return _McubInlineKeyboard()

    def button(self, text, data=None, **kwargs):
        return _McubInlineButton.callback(text, data or text, **kwargs)

    def action(self, text, callback, *, args=None, kwargs=None,
               emoji=None):
        return _mcub_make_cb_button(
            self.kernel, text, callback, args=args, kwargs=kwargs,
            ttl=self.ttl, icon=emoji)

    def close(self, text="Close"):
        return _McubInlineButton.callback(text, "close")

    async def form(self, chat_id, text, buttons=None, **kwargs):
        inline = globals().get("_INLINE")
        if inline is None:
            raise NotImplementedError(
                "core_inline.api.CodeInline.form: inline proxy "
                "unavailable")
        rows = buttons.rows if isinstance(
            buttons, _McubInlineKeyboard) else buttons
        # _InlineProxy.form(text, chat_id, reply_markup=rows) is
        # its Hikka-dialect shape; CodeInline ttl governs the
        # form lifetime like it governs callback tokens.
        kwargs.setdefault("ttl", self.ttl)
        return await inline.form(
            text, chat_id, reply_markup=rows, **kwargs)


def _mcub_code_inline(kernel, *, ttl=900):
    return _McubCodeInline(kernel, ttl=ttl)


def _mcub_build_input_message_content(text, parse_mode=None,
                                      entities=None,
                                      disable_web_page_preview=False):
    content = {"message_text": text}
    if parse_mode:
        content["parse_mode"] = parse_mode
    if entities:
        content["entities"] = entities
    if disable_web_page_preview:
        content["disable_web_page_preview"] = True
    return content


def _mcub_add_inline_keyboard_to_result(result, buttons,
                                        parse_mode=None):
    result["reply_markup"] = _mcub_build_inline_keyboard(buttons)
    if parse_mode:
        result.setdefault("input_message_content", {})[
            "parse_mode"] = parse_mode
    return result


# --- core_inline.api.core: result builders ---------------------
def _mcub_result(kind, result_id=None, **fields):
    out = {"type": kind, "id": result_id or str(_uuid.uuid4())}
    out.update({k: v for k, v in fields.items() if v is not None})
    return out


def _mcub_build_result_text(title, text, description=None,
                            parse_mode="HTML", result_id=None):
    return _mcub_result(
        "article", result_id, title=title,
        input_message_content={"message_text": text or "",
                               "parse_mode": parse_mode},
        description=description if description is not None
        else (text[:200] if text else None))


def _mcub_build_result_media(kind, url_field, url, text, title,
                             description=None, parse_mode="HTML",
                             thumb_url=None, result_id=None,
                             mime_type=None):
    fields = {url_field: url, "thumbnail_url": thumb_url or url,
              "title": title, "caption": text,
              "parse_mode": parse_mode, "description": description}
    if mime_type:
        fields["mime_type"] = mime_type
    return _mcub_result(kind, result_id, **fields)


def _mcub_build_result_photo(photo_url, text, title,
                             description=None, parse_mode="HTML",
                             thumb_url=None, result_id=None):
    return _mcub_build_result_media(
        "photo", "photo_url", photo_url, text, title, description,
        parse_mode, thumb_url, result_id)


def _mcub_build_result_video(video_url, text, title,
                             mime_type="video/mp4", thumb_url=None,
                             description=None, parse_mode="HTML",
                             result_id=None):
    return _mcub_build_result_media(
        "video", "video_url", video_url, text, title, description,
        parse_mode, thumb_url, result_id, mime_type)


def _mcub_build_result_document(document_url, text, title,
                                mime_type="application/octet-stream",
                                description=None, parse_mode="HTML",
                                thumb_url=None, result_id=None):
    return _mcub_build_result_media(
        "document", "document_url", document_url, text, title,
        description, parse_mode, thumb_url, result_id, mime_type)


def _mcub_build_result_gif(gif_url, text, title, description=None,
                           parse_mode="HTML", thumb_url=None,
                           result_id=None):
    return _mcub_build_result_media(
        "gif", "gif_url", gif_url, text, title, description,
        parse_mode, thumb_url, result_id, "image/gif")


def _mcub_build_result_audio(audio_url, title, caption=None,
                             performer=None, duration=None,
                             parse_mode="HTML", result_id=None):
    return _mcub_result(
        "audio", result_id, audio_url=audio_url, title=title,
        caption=caption, performer=performer, duration=duration,
        parse_mode=parse_mode)


def _mcub_build_result_voice(voice_url, title, caption=None,
                             duration=None, parse_mode="HTML",
                             result_id=None):
    return _mcub_result(
        "voice", result_id, voice_url=voice_url, title=title,
        caption=caption, duration=duration, parse_mode=parse_mode)


def _mcub_build_result_sticker(sticker_file_id, result_id=None):
    return _mcub_result("sticker", result_id,
                        sticker_file_id=sticker_file_id)


def _mcub_build_result_game(game_short_name, result_id=None):
    return _mcub_result("game", result_id,
                        game_short_name=game_short_name)


def _mcub_build_result_location(latitude, longitude, title,
                                address=None, result_id=None):
    return _mcub_result(
        "location", result_id, latitude=latitude,
        longitude=longitude, title=title, address=address)


def _mcub_build_result_venue(latitude, longitude, title, address,
                             foursquare_id=None, result_id=None):
    return _mcub_result(
        "venue", result_id, latitude=latitude,
        longitude=longitude, title=title, address=address,
        foursquare_id=foursquare_id)


def _mcub_build_result_contact(phone_number, first_name,
                               last_name=None, result_id=None):
    return _mcub_result(
        "contact", result_id, phone_number=phone_number,
        first_name=first_name, last_name=last_name)


def _mcub_build_result_poll(question, options, result_id=None,
                            **kwargs):
    return _mcub_result("poll", result_id, question=question,
                        options=list(options), **kwargs)


def _mcub_build_result_article(title, text, description=None,
                               parse_mode="HTML", result_id=None,
                               **kwargs):
    out = _mcub_build_result_text(title, text, description,
                                  parse_mode, result_id)
    out.update(kwargs)
    return out


# --- core_inline.handlers inline-id waiters --------------------
_MCUB_INLINE_ID_WAITERS = {}


def _mcub_register_inline_id_waiter(kernel, form_id):
    loop = asyncio.get_event_loop()
    fut = loop.create_future()
    _MCUB_INLINE_ID_WAITERS[form_id] = fut
    return fut


def _mcub_resolve_inline_id_waiter(kernel, form_id, inline_id):
    fut = _MCUB_INLINE_ID_WAITERS.pop(form_id, None)
    if fut is not None and not fut.done():
        fut.set_result(inline_id)


async def _mcub_wait_inline_id(kernel, form_id, timeout=10.0):
    cache = getattr(kernel, "cache", None)

    def _cached():
        try:
            data = cache.get(form_id) if cache is not None else None
        except Exception:
            data = None
        return data.get("inline_message_id") if isinstance(
            data, dict) else None

    known = _cached()
    if known:
        return known
    fut = _mcub_register_inline_id_waiter(kernel, form_id)
    try:
        return await asyncio.wait_for(asyncio.shield(fut), timeout)
    except (asyncio.TimeoutError, asyncio.CancelledError):
        return _cached()
    finally:
        _MCUB_INLINE_ID_WAITERS.pop(form_id, None)
