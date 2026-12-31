# Elys inline.tl surface.

def _inline_tl_attrs():
    class TelethonBot:
        """Bot facade delegating to the sidecar client proxy."""
        def __init__(self, client=None):
            self.client = client or _CLIENT

        async def __call__(self, value):
            if hasattr(value, "__await__"):
                return await value
            return await self.client(value)

        def __getattr__(self, item):
            return getattr(self.client, item)

        async def get_me(self):
            return await self.client.get_me()

        async def send_message(self, chat_id, text="", **kwargs):
            return await self.client.send_message(
                chat_id, text, **kwargs)

        async def send_rich_message(self, chat_id, html=None,
                                    **kwargs):
            return await self.client.send_rich_message(
                chat_id, html=html, **kwargs)

        async def edit_rich_message(self, chat_id, message_id=None,
                                    html=None, **kwargs):
            return await self.client.edit_rich_message(
                chat_id, message_id, html=html, **kwargs)

        async def send_document(self, chat_id, document, **kwargs):
            return await self.client.send_file(
                chat_id, document, **kwargs)

        async def send_photo(self, chat_id, photo, **kwargs):
            return await self.client.send_photo(
                chat_id, photo, **kwargs)

        async def send_audio(self, chat_id, audio, **kwargs):
            return await self.client.send_audio(
                chat_id, audio, **kwargs)

        async def delete_message(self, chat_id, message_id):
            return await self.client.delete_messages(
                chat_id, [message_id])

        async def answer_inline_query(self, *args, **kwargs):
            raise NotImplementedError(
                "elys.inline.tl.TelethonBot.answer_inline_query "
                "is not implemented in RCUB compat")

        async def edit_message_text(self, chat_id, message_id,
                                    text, **kwargs):
            return await self.client.edit_message(
                chat_id, message_id, text, **kwargs)

        async def edit_message_reply_markup(
                self, chat_id, message_id, reply_markup=None,
                **kwargs):
            return await self.client.edit_message(
                chat_id, message_id, None, buttons=reply_markup,
                **kwargs)

        async def edit_message_media(self, chat_id, message_id,
                                     media=None, **kwargs):
            return await self.client.edit_message(
                chat_id, message_id, kwargs.pop("caption", None),
                file=getattr(media, "media", media), **kwargs)

    def web_document(url, mime_type="image/jpeg", width=128,
                     height=128):
        if not url:
            return None
        return types.SimpleNamespace(
            url=url, size=0, mime_type=mime_type,
            attributes=[types.SimpleNamespace(w=width, h=height)])

    def make_button(text=None, style=None, icon=None, url=None,
                    data=None, switch_inline_query_current_chat=None,
                    switch_inline_query=None, web_app=None,
                    copy_text=None, **kwargs):
        button = {"text": text}
        if style:
            button["style"] = style
        if icon:
            button["icon"] = icon
        if url is not None:
            button["url"] = url
        elif data is not None:
            button["data"] = data
        elif switch_inline_query_current_chat is not None:
            button["switch_inline_query_current_chat"] = \
                switch_inline_query_current_chat
        elif switch_inline_query is not None:
            button["switch_inline_query"] = switch_inline_query
        elif web_app is not None:
            button["web_app"] = web_app
        elif copy_text is not None:
            button["copy"] = copy_text
        button.update(kwargs)
        return button

    return {"TelethonBot": TelethonBot, "web_document": web_document,
            "make_button": make_button}
