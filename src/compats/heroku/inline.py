# --- inline.tl: TelethonBot wrapper + button/web_document ------
class _HerokuTelethonBot:
    """inline.tl.TelethonBot: callable client wrapper."""

    def __init__(self, client):
        self.client = client

    async def __call__(self, value):
        if hasattr(value, "__await__"):
            return await value
        return value

    def __getattr__(self, item):
        return getattr(self.client, item)


def _heroku_web_document(url, *, mime_type="image/jpeg",
                         width=128, height=128):
    if not url:
        return None
    return {"_": "inputWebDocument", "url": url, "size": 0,
            "mime_type": mime_type,
            "attributes": [{"_": "documentAttributeImageSize",
                            "w": width, "h": height}]}


def _heroku_make_button(*, text, style=None, icon=None, url=None,
                        data=None, switch_inline_query_current_chat=None,
                        switch_inline_query=None, web_app=None,
                        copy_text=None):
    """inline.tl.make_button: Bot-API-shaped button dict (the
    shape RCUB inline forms consume)."""
    button = {"text": text}
    if style:
        button["style"] = style
    if icon:
        button["icon_custom_emoji_id"] = icon
    if url is not None:
        button["url"] = url
    elif data is not None:
        button["callback_data"] = (
            data.decode() if isinstance(data, bytes) else data)
    elif switch_inline_query_current_chat is not None:
        button["switch_inline_query_current_chat"] = \
            switch_inline_query_current_chat
    elif switch_inline_query is not None:
        button["switch_inline_query"] = switch_inline_query
    elif web_app is not None:
        button["web_app"] = (
            web_app if isinstance(web_app, dict)
            else {"url": web_app})
    elif copy_text is not None:
        button["copy_text"] = {"text": copy_text}
    return button


