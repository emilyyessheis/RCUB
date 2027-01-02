def _hh_convert_button(button):
    """aiogram/pydantic button object -> dict (the shim dropped
    model_dump buttons entirely)."""
    if isinstance(button, (dict, str, list, tuple)) \
            or button is None:
        return button
    for method_name in ("model_dump", "dict", "to_python",
                        "to_dict"):
        method = getattr(button, method_name, None)
        if not callable(method):
            continue
        try:
            data = method(exclude_none=True) \
                if method_name in ("model_dump", "dict") \
                else method()
        except TypeError:
            try:
                data = method()
            except Exception:
                continue
        except Exception:
            continue
        if isinstance(data, dict) and data.get("text") is not None:
            return {k: v for k, v in data.items() if v is not None}
    text = getattr(button, "text", None)
    if text is None:
        return button
    data = {"text": text}
    for attr in ("url", "data", "callback_data",
                 "switch_inline_query",
                 "switch_inline_query_current_chat", "web_app",
                 "copy_text", "style", "emoji_id"):
        value = getattr(button, attr, None)
        if value is not None:
            data[attr] = value
    return data


def _hh_prepare_buttons(buttons, flat_as_row=True):
    """Convert button objects and, for the Hikka dialect, treat
    a flat list as ONE row (original _normalize_markup); the
    shim renders flat lists as a column (MCUB semantics)."""
    if buttons is None:
        return None
    markup_rows = None
    if isinstance(buttons, dict):
        for key in ("inline_keyboard", "buttons", "rows",
                    "keyboard"):
            if buttons.get(key) is not None:
                markup_rows = buttons[key]
                break
        if markup_rows is None:
            return _hh_convert_button(buttons)
        buttons = markup_rows
    else:
        for attr in ("inline_keyboard", "buttons", "rows",
                     "keyboard"):
            value = getattr(buttons, attr, None)
            if value is not None and not isinstance(
                    buttons, (list, tuple)):
                buttons = value
                break
    if isinstance(buttons, _InlineMarkupBuilder):
        buttons = buttons.build()
    if not isinstance(buttons, (list, tuple)):
        return _hh_convert_button(buttons)
    if buttons and not isinstance(buttons[0], (list, tuple)):
        converted = [_hh_convert_button(b) for b in buttons]
        return [converted] if flat_as_row else converted
    return [[_hh_convert_button(b) for b in row]
            if isinstance(row, (list, tuple))
            else [_hh_convert_button(row)]
            for row in buttons]


def _hh_generate_markup(markup=None, custom_map=None,
                        inline_proxy=None, unit_id=None, **kwargs):
    """inline.utils.generate_markup -> {"inline_keyboard": rows}
    with pressable callback tokens, or None for empty."""
    if markup is None:
        markup = kwargs.get("markup_obj")
    if isinstance(markup, str):
        unit = _INLINE._units.get(markup) or {}
        markup = unit.get("buttons")
    rows = _normalize_buttons_with(
        _hh_prepare_buttons(markup),
        _button_defaults_from(kwargs))
    if not rows:
        return None
    return {"inline_keyboard": rows}


class _MarkupRows(list):
    """process_buttons result: rows list (Hikka) that also
    answers markup-dict access (the relative tree shares
    rcub_modules.inline.utils)."""

    def get(self, key, default=None):
        return list(self) if key == "inline_keyboard" else default

    def __getitem__(self, key):
        if key == "inline_keyboard":
            return list(self)
        return super().__getitem__(key)

    def keys(self):
        return ["inline_keyboard"]

    def items(self):
        return [("inline_keyboard", list(self))]


def _hh_process_buttons(buttons=None, custom_map=None,
                        inline_proxy=None, unit_id=None, ttl=3600,
                        **kwargs):
    """inline.utils.process_buttons -> normalized rows list
    (original return shape, markup-dict access kept)."""
    if buttons is None:
        return _MarkupRows()
    return _MarkupRows(_normalize_buttons_with(
        _hh_prepare_buttons(buttons),
        _button_defaults_from(kwargs)))


class _InlineMarkupBuilder:
    """inline.utils.InlineMarkupBuilder (original semantics):
    add(text, callback=, url=, input=) appends to the current
    row, row() starts a new row, build() -> list of rows.
    The RCUB row-list form add(btn, btn) / row(btn...) and
    InlineMarkupBuilder(rows) keep working."""

    def __init__(self, buttons=None):
        self._buttons = []
        if buttons:
            for row in buttons:
                self._buttons.append(
                    list(row) if isinstance(row, (list, tuple))
                    else [row])
        self.rows = self._buttons

    def add(self, *args, **kwargs):
        if args and isinstance(args[0], str):
            button = {"text": args[0]}
            callback = kwargs.pop("callback", None)
            if len(args) > 1 and callback is None:
                callback = args[1]
            if callback is not None:
                button["callback"] = callback
            for key in ("url", "input"):
                if kwargs.get(key):
                    button[key] = kwargs.pop(key)
            button.update(kwargs)
            if not self._buttons:
                self._buttons.append([])
            self._buttons[-1].append(button)
            return self
        if not self._buttons:
            self._buttons.append([])
        self._buttons[-1].extend(
            _hh_convert_button(b) for b in args)
        return self

    def row(self, *buttons):
        self._buttons.append(
            [_hh_convert_button(b) for b in buttons])
        return self

    def build(self):
        return [list(row) for row in self._buttons if row]

    def markup(self):
        return _hh_generate_markup(self.build())

    __call__ = build

    def __iter__(self):
        return iter(self.build())

    def __repr__(self):
        return "<InlineMarkupBuilder buttons=%s>" % len(
            self._buttons)


def _hh_patch_inline_types():
    """Dual-mode constructors for InlineMessage/BotMessage/
    InlineCall/BotInlineCall/InlineQuery: the Hikka positional
    forms used to land in Event.text/chat_id and lose
    query_id/unit_id/from_user entirely."""
    if getattr(InlineMessage, "_hh_patched", False):
        return
    InlineMessage._hh_patched = True
    original_init = InlineMessage.__init__

    def _finish(self, inline_proxy=None, unit_id=None,
                chat_id=None, message_id=None):
        self._inline_proxy = inline_proxy or _INLINE
        self.inline_manager = self._inline_proxy
        if unit_id is not None:
            self.unit_id = unit_id
            self.form_id = unit_id
        if chat_id:
            self.chat_id = chat_id
        if message_id:
            self.id = int(message_id)
        form = dict(getattr(self, "form", None) or {})
        if self.unit_id:
            form.setdefault("uid", self.unit_id)
            form.setdefault("id", self.unit_id)
        if self.inline_message_id:
            form.setdefault("message", self.inline_message_id)
        self.form = form
        self._units = _INLINE._units
        if not hasattr(self, "original_call"):
            self.original_call = None

    def message_init(self, *args, **kwargs):
        # Hikka: InlineMessage(inline_message_id, unit_id,
        # inline_proxy, chat_id=None, message_id=None, event=)
        if args and isinstance(args[0], str) and (
                len(args) > 1 or "unit_id" in kwargs
                or "inline_proxy" in kwargs) and not any(
                key in kwargs for key in
                ("text", "chat_id", "sender_id", "collector")):
            inline_message_id = args[0]
            unit_id = args[1] if len(args) > 1 \
                else kwargs.pop("unit_id", None)
            proxy = args[2] if len(args) > 2 \
                else kwargs.pop("inline_proxy", None)
            chat_id = args[3] if len(args) > 3 \
                else kwargs.pop("chat_id", None)
            message_id = args[4] if len(args) > 4 \
                else kwargs.pop("message_id", None)
            event = kwargs.pop("event", None)
            kwargs.pop("inline_message_id", None)
            original_init(
                self, text=getattr(event, "text", "") or "",
                chat_id=chat_id or getattr(event, "chat_id", 0),
                sender_id=getattr(event, "sender_id", 0),
                message_id=message_id or getattr(event, "id", 0),
                inline_message_id=inline_message_id,
                unit_id=unit_id, **kwargs)
            self._event = event
            _finish(self, proxy, unit_id, chat_id, message_id)
            return
        proxy = kwargs.pop("inline_proxy", None)
        event = kwargs.pop("event", None)
        original_init(self, *args, **kwargs)
        self._event = event
        _finish(self, proxy, kwargs.get("unit_id"),
                kwargs.get("chat_id"), kwargs.get("message_id"))

    InlineMessage.__init__ = message_init
    InlineMessage.default_parse_mode = property(
        lambda self: getattr(self, "_default_parse_mode", "html"),
        lambda self, value: setattr(
            self, "_default_parse_mode", value))
    InlineMessage.message_id = property(
        lambda self: self.id,
        lambda self, value: setattr(self, "id", int(value or 0)))

    async def unload(self, *args, **kwargs):
        # Original unload drops the unit, delete removes the
        # message; the shim made unload delete the form.
        await _run_on_unload(
            getattr(self, "unit_id", None)
            or getattr(self, "form_id", None), self,
            getattr(self, "_on_unload", None))
        unit_id = getattr(self, "unit_id", None)
        if unit_id:
            _INLINE._units.pop(unit_id, None)
        return True

    InlineMessage.unload = unload

    def bot_message_init(self, *args, **kwargs):
        # Hikka: BotMessage(chat_id, message_id, inline_proxy,
        # unit_id="")
        if len(args) >= 2 and isinstance(args[0], int) \
                and isinstance(args[1], int) and not any(
                key in kwargs for key in ("text", "collector")):
            chat_id, message_id = args[0], args[1]
            proxy = args[2] if len(args) > 2 \
                else kwargs.pop("inline_proxy", None)
            unit_id = args[3] if len(args) > 3 \
                else kwargs.pop("unit_id", "")
            original_init(self, text=kwargs.pop("text", ""),
                          chat_id=chat_id,
                          message_id=message_id,
                          unit_id=unit_id or None, **kwargs)
            _finish(self, proxy, unit_id or None, chat_id,
                    message_id)
            return
        message_init(self, *args, **kwargs)

    BotMessage.__init__ = bot_message_init
    BotInlineMessage.__init__ = bot_message_init

    def call_init(self, *args, **kwargs):
        # Hikka: InlineCall(call_data, unit_id, inline_proxy,
        # original_call=, inline_message_id=, chat_id=,
        # message_id=, from_user_id=)
        if args and not any(key in kwargs for key in
                            ("text", "collector")) and (
                len(args) > 1 or "unit_id" in kwargs
                or "original_call" in kwargs
                or "inline_proxy" in kwargs):
            data = args[0]
            unit_id = args[1] if len(args) > 1 \
                else kwargs.pop("unit_id", None)
            proxy = args[2] if len(args) > 2 \
                else kwargs.pop("inline_proxy", None)
            original_call = kwargs.pop("original_call", None)
            inline_message_id = kwargs.pop(
                "inline_message_id", None)
            chat_id = kwargs.pop("chat_id", None)
            message_id = kwargs.pop("message_id", None)
            from_user_id = kwargs.pop("from_user_id", None)
            from_user = kwargs.pop("from_user", None)
            original_init(
                self, text="", chat_id=chat_id or 0,
                sender_id=from_user_id
                or getattr(from_user, "id", 0) or 0,
                message_id=message_id or 0, data=data,
                inline_message_id=inline_message_id,
                unit_id=unit_id, **kwargs)
            self.original_call = original_call
            if from_user is not None:
                self.from_user = from_user
            _finish(self, proxy, unit_id, chat_id, message_id)
            self.message = BotMessage(
                chat_id, message_id, proxy, unit_id or "") \
                if chat_id and message_id else None
            return
        message_init(self, *args, **kwargs)
        if self.chat_id and self.id:
            bot_message = BotMessage(
                self.chat_id, self.id, _INLINE,
                self.unit_id or "")
            bot_message.text = self.text
            bot_message.raw_text = self.raw_text
            self.message = bot_message
        else:
            self.message = None

    InlineCall.__init__ = call_init
    BotInlineCall.__init__ = call_init

    async def call_answer(self, text="", *args, **kwargs):
        # Callback answer is a toast (original returns None);
        # buttons must not turn it into an inline article.
        kwargs.pop("buttons", None)
        kwargs.pop("reply_markup", None)
        if isinstance(text, (list, tuple)):
            text = ""
        self._collector.add(
            "callback_answer", text, self.chat_id,
            alert=bool(kwargs.get("alert")
                       or kwargs.get("show_alert")),
            url=kwargs.get("url"),
            cache_time=kwargs.get("cache_time"),
            inline_message_id=self.inline_message_id)
        self._answered = True
        return None

    InlineCall.answer = call_answer
    BotInlineCall.answer = call_answer

    def query_init(self, *args, **kwargs):
        # Hikka: InlineQuery(query_id, query, offset, user_id)
        query_id = kwargs.pop("query_id", None)
        query = kwargs.pop("query", None)
        offset = kwargs.pop("offset", "")
        user_id = kwargs.pop("user_id", None)
        from_user = kwargs.pop("from_user", None)
        inline_query = kwargs.pop("inline_query", None)
        if args and query is None and (
                len(args) > 1 or query_id is not None
                or user_id is not None):
            query_id = args[0] if query_id is None else query_id
            query = args[1] if len(args) > 1 else ""
            if len(args) > 2:
                offset = args[2]
            if len(args) > 3:
                user_id = args[3]
            args = ()
        if query is not None:
            text = str(query)
            parts = text.split(maxsplit=1)
            original_init(
                self, text=text,
                args=parts[1] if len(parts) > 1 else "",
                sender_id=user_id
                or getattr(from_user, "id", 0) or 0, **kwargs)
            self.query = text
        else:
            original_init(self, *args, **kwargs)
            # Original: .query is the full query text, .args the
            # tail after the handler name (dispatch passes both).
            self.query = self.text or self.args or ""
        self.query_id = query_id
        if query_id is not None:
            self.id = query_id
        self.offset = offset or ""
        self.inline_query = inline_query if inline_query \
            is not None else self
        if from_user is not None:
            self.from_user = from_user
        elif user_id:
            self.from_user = _entity_from_ref(user_id)
        _finish(self, None, None, None, None)

    InlineQuery.__init__ = query_init

    async def query_answer(self, results=None, cache_time=300,
                           **kwargs):
        if results is None:
            results = kwargs.get("results") or []
        if isinstance(results, dict):
            results = [results]
        for article in results or []:
            if isinstance(article, dict):
                article = dict(article)
                if not article.get("text") \
                        and article.get("message"):
                    article["text"] = article["message"]
                if not article.get("buttons") \
                        and article.get("reply_markup"):
                    article["buttons"] = article["reply_markup"]
                if not article.get("thumb") \
                        and article.get("thumbnail_url"):
                    article["thumb"] = article["thumbnail_url"]
                self._collector.add(
                    "inline", article.get("text")
                    or article.get("title") or "", self.chat_id,
                    _hh_prepare_buttons(article.get("buttons")),
                    form={"article": _jsonable(article),
                          "cache_time": cache_time})
        return True

    InlineQuery.answer = query_answer

    def _error(code, title):
        async def handler(self):
            return await self.answer(
                [self.builder.article(
                    title=title, text="<b>%s</b>" % title,
                    description=str(code))], cache_time=0)
        return handler

    InlineQuery.e400 = _error(400, "Bad request")
    InlineQuery.e403 = _error(403, "Forbidden")
    InlineQuery.e404 = _error(404, "Not found")
    InlineQuery.e426 = _error(426, "Upgrade required")
    InlineQuery.e500 = _error(500, "Internal error")

    async def rich_article(self, title, html=None, markdown=None,
                           rich_message=None, description=None,
                           buttons=None, **options):
        """InlineQuery.rich_article: rich_message html/markdown
        attrs are None-aware (an object carrying both attrs with
        one None used to render the title), id= is preserved,
        unknown options are a TypeError, and no content at all
        is a ValueError instead of a title-only article."""
        article_id = options.pop("id", None)
        if options:
            raise TypeError(
                "Unexpected article option: %s"
                % next(iter(options)))
        if rich_message is not None:
            rich_html = getattr(rich_message, "html", None)
            rich_markdown = getattr(rich_message, "markdown",
                                    None)
            if rich_html is None and rich_markdown is None \
                    and isinstance(rich_message, str):
                rich_html = rich_message
            if html is None:
                html = rich_html
            if markdown is None:
                markdown = rich_markdown
        if html is None and markdown is None:
            raise ValueError(
                "One of html, markdown or rich_message is "
                "required")
        article = self.builder.rich_article(
            title, html=html, text=markdown,
            description=description,
            buttons=_hh_prepare_buttons(buttons)
            if buttons is not None else None,
            rich_markdown=markdown)
        article["message"] = str(
            html if html is not None else markdown)
        article["parse_mode"] = "html" if html is not None \
            else "markdown"
        if article_id is not None:
            article["id"] = article_id
        return await self.answer([article])

    InlineQuery.rich_article = rich_article

    async def bot_answer(self, text, **kwargs):
        bot = getattr(self, "inline_manager", None)
        bot = getattr(bot, "bot", None) if bot is not None \
            else None
        if bot is not None and hasattr(bot, "send_message"):
            return await bot.send_message(
                self.chat_id, text, **kwargs)
        return await _CLIENT.send_message(
            self.chat_id, text, **kwargs)

    async def bot_answer_photo(self, photo, caption=None,
                               reply_markup=None, **kwargs):
        if reply_markup is not None:
            kwargs.setdefault(
                "buttons", _hh_prepare_buttons(reply_markup))
        return await _CLIENT.send_file(
            self.chat_id, photo, caption=caption, **kwargs)

    BotMessage.answer = bot_answer
    BotMessage.answer_photo = bot_answer_photo
    BotInlineMessage.answer_photo = bot_answer_photo

    def add_article(self, title="", text=None, description="",
                    thumb=None, reply_markup=None, **kwargs):
        article = {
            "title": title,
            "text": text or kwargs.get("message") or title,
            "message": text or kwargs.get("message") or title,
            "description": description,
            "thumb": thumb or kwargs.get("thumbnail_url"),
            "thumbnail_url": thumb
            or kwargs.get("thumbnail_url"),
            "buttons": reply_markup or kwargs.get("buttons"),
            "reply_markup": reply_markup
            or kwargs.get("buttons"),
            "url": kwargs.get("url"),
        }
        self.append(article)
        return self

    InlineResults.add_article = add_article
    InlineResults.add_photo = add_article
    InlineResults.add_document = add_article

    original_article = _ArticleBuilder.article

    def article(self, title="", text="", description="",
                buttons=None, **kwargs):
        result = original_article(
            self, title=title,
            text=text or kwargs.get("message") or "",
            description=description,
            buttons=buttons if buttons is not None
            else kwargs.get("reply_markup"), **kwargs)
        result["message"] = result.get("text") or title
        result["reply_markup"] = result.get("buttons")
        result["thumbnail_url"] = result.get("thumb") \
            or kwargs.get("thumbnail_url")
        if result.get("thumb") is None:
            result["thumb"] = result["thumbnail_url"]
        return result

    _ArticleBuilder.article = article


def _hh_patch_inline_proxy():
    """_INLINE: bot namespace completeness, _bot/manager,
    init_complete from bot_id too, correct sanitise_text,
    check_inline_security from_user extraction, Hikka-dialect
    flat-button rows + aiogram conversion in form/gallery/list."""
    if getattr(_InlineProxy, "_hh_patched", False):
        return
    _InlineProxy._hh_patched = True

    def bot_getter(self):
        async def edit_message_text(chat_id=None, message_id=None,
                                    text="", **kwargs):
            return await _CLIENT.edit_message(
                chat_id, message_id, text, **kwargs)

        async def edit_message_reply_markup(
                chat_id=None, message_id=None, reply_markup=None,
                **kwargs):
            return await _CLIENT.edit_message(
                chat_id, message_id, kwargs.pop("text", ""),
                buttons=_hh_prepare_buttons(reply_markup),
                **kwargs)

        async def edit_message(*args, **kwargs):
            inline_id = kwargs.get("inline_message_id")
            args = list(args)
            if inline_id is None and args and \
                    _is_inline_message_id(args[0]):
                inline_id = args.pop(0)
            if inline_id is not None:
                text = kwargs.pop("text", None)
                if text is None and args:
                    text = args[-1] if len(args) > 1 else args[0]
                return await _edit_inline_message(
                    inline_id, text, kwargs)
            return await _CLIENT.edit_message(*args, **kwargs)

        return types.SimpleNamespace(
            username=self.bot_username, id=self.bot_id,
            send_message=_CLIENT.send_message,
            edit_message=edit_message,
            edit_message_text=edit_message_text,
            edit_message_reply_markup=edit_message_reply_markup,
            send_rich_message=_CLIENT.send_rich_message,
            edit_rich_message=_CLIENT.edit_rich_message,
            get_rich_message=_CLIENT.get_rich_message,
            send_file=_CLIENT.send_file,
            send_document=_CLIENT.send_file,
            send_photo=_CLIENT.send_file,
            delete_messages=_CLIENT.delete_messages,
            get_me=_CLIENT.get_me)

    _InlineProxy.bot = property(bot_getter)
    _InlineProxy._bot = property(bot_getter)
    _InlineProxy.manager = property(lambda self: self)
    _InlineProxy.init_complete = property(
        lambda self: bool(self.bot_username or self.bot_id
                          or getattr(self, "_init_complete",
                                     False)),
        lambda self, value: setattr(self, "_init_complete",
                                    bool(value)))
    _InlineProxy.sanitise_text = lambda self, text: \
        _hh_sanitise_text(text)
    _InlineProxy.sanitize_text = _InlineProxy.sanitise_text

    async def check_inline_security(self, func, user=None,
                                    **kwargs):
        user_id = None
        if isinstance(user, int):
            user_id = user
        elif user is not None:
            from_user = getattr(user, "from_user", None)
            user_id = getattr(from_user, "id", None) \
                or getattr(user, "sender_id", None) \
                or kwargs.get("user_id")
        event = Event(
            text="", chat_id=kwargs.get("chat_id") or user_id or 0,
            sender_id=user_id or 0,
            outgoing=bool(kwargs.get("outgoing")))
        return await SecurityChecker(_CLIENT, _DB).check(
            func, event)

    _InlineProxy.check_inline_security = check_inline_security

    original_form = _InlineProxy.form
    original_gallery = _InlineProxy.gallery
    original_list = _InlineProxy.list

    async def form(self, *args, **kwargs):
        # Hikka dialect only (text first / reply_markup=): flat
        # button list is one row, aiogram objects convert. MCUB
        # form(chat_id|event, text, buttons=flat) keeps column.
        hikka_style = bool(args and isinstance(args[0], str)) \
            or "reply_markup" in kwargs
        if hikka_style:
            args = list(args)
            if len(args) > 2 and args[2] is not None:
                args[2] = _hh_prepare_buttons(args[2])
            args = tuple(args)
            for key in ("reply_markup", "buttons"):
                if kwargs.get(key) is not None:
                    kwargs[key] = _hh_prepare_buttons(kwargs[key])
        return await original_form(self, *args, **kwargs)

    async def gallery(self, *args, **kwargs):
        if kwargs.get("custom_buttons") is not None:
            kwargs["custom_buttons"] = _hh_prepare_buttons(
                kwargs["custom_buttons"])
        return await original_gallery(self, *args, **kwargs)

    async def list_(self, *args, **kwargs):
        if kwargs.get("custom_buttons") is not None:
            kwargs["custom_buttons"] = _hh_prepare_buttons(
                kwargs["custom_buttons"])
        return await original_list(self, *args, **kwargs)

    _InlineProxy.form = form
    _InlineProxy.gallery = gallery
    _InlineProxy.list = list_


