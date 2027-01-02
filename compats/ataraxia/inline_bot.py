# ------------------------------------------------------------------
# inline.bot facade (self.inline.bot) + answer_guest forwarding
# ------------------------------------------------------------------

def _bot_facade_class(botapi):
    class InlineBot:
        """Bot-API-shaped facade over the sidecar client proxy.
        Methods route through _CLIENT (Rust RPC); ones with no
        transport raise NotImplementedError naming the method."""

        parse_mode = "HTML"

        def __init__(self, inline_proxy):
            self._inline = inline_proxy
            self.username = inline_proxy.bot_username
            self._commands = []

        @property
        def id(self):
            return self._inline.bot_id

        @property
        def token(self):
            return os.environ.get("RCUB_INLINE_BOT_TOKEN", "")

        def __repr__(self):
            return "<InlineBot @%s (%s)>" % (self.username, self.id)

        @classmethod
        def create(cls, manager, client, token, me):
            return cls(_INLINE)

        def _kwargs(self, kwargs):
            kwargs = dict(kwargs)
            if kwargs.get("reply_markup") is not None:
                markup = kwargs.pop("reply_markup")
                rows = getattr(markup, "inline_keyboard", markup)
                kwargs.setdefault("buttons", rows)
            else:
                kwargs.pop("reply_markup", None)
            if kwargs.get("reply_to_message_id") is not None:
                kwargs.setdefault(
                    "reply_to", kwargs.pop("reply_to_message_id"))
            else:
                kwargs.pop("reply_to_message_id", None)
            if kwargs.get("disable_notification") is not None:
                kwargs.setdefault(
                    "silent", kwargs.pop("disable_notification"))
            else:
                kwargs.pop("disable_notification", None)
            if kwargs.get("protect_content") is not None:
                kwargs.setdefault(
                    "noforwards", kwargs.pop("protect_content"))
            else:
                kwargs.pop("protect_content", None)
            for key in ("business_connection_id", "message_thread_id",
                        "reply_parameters", "message_effect_id"):
                kwargs.pop(key, None)
            return kwargs

        async def invoke(self, request,
                         business_connection_id=None):
            return await _CLIENT(request)

        async def send_message(self, chat_id, text="", **kwargs):
            return await _CLIENT.send_message(
                chat_id, text, **self._kwargs(kwargs))

        async def send_rich_message(self, chat_id, html=None,
                                    **kwargs):
            return await _CLIENT.send_rich_message(
                chat_id, html=html, **self._kwargs(kwargs))

        async def edit_rich_message(self, chat_id, message_id=None,
                                    html=None, **kwargs):
            return await _CLIENT.edit_rich_message(
                chat_id, message_id, html=html,
                **self._kwargs(kwargs))

        async def get_rich_message(self, chat_id, message_id=None,
                                   **kwargs):
            return await _CLIENT.get_rich_message(
                chat_id, message_id, **kwargs)

        async def send_media_group(self, chat_id, media, **kwargs):
            files = [getattr(item, "media", item) for item in media]
            return await _CLIENT.send_album(
                chat_id, files, **self._kwargs(kwargs))

        async def get_file(self, file_id, **_):
            raise NotImplementedError(
                "inline.bot.get_file is not implemented in RCUB "
                "compat (no Bot API file transport)")

        async def download_file(self, file_path, destination=None,
                                **kwargs):
            return await _CLIENT.download_media(
                file_path, destination, **kwargs)

        async def download(self, file, destination=None, **kwargs):
            return await _CLIENT.download_media(
                file, destination, **kwargs)

        async def _send_media(self, kind, chat_id, file, **kwargs):
            sender = getattr(_CLIENT, "send_" + kind, None) or \
                _CLIENT.send_file
            caption = kwargs.pop("caption", None)
            if caption is not None:
                kwargs.setdefault("caption", caption)
            return await sender(chat_id, file,
                                **self._kwargs(kwargs))

        async def send_photo(self, chat_id, photo, **kwargs):
            return await self._send_media(
                "photo", chat_id, photo, **kwargs)

        async def send_document(self, chat_id, document, **kwargs):
            return await self._send_media(
                "document", chat_id, document, **kwargs)

        async def send_video(self, chat_id, video, **kwargs):
            return await self._send_media(
                "video", chat_id, video, **kwargs)

        async def send_animation(self, chat_id, animation, **kwargs):
            return await self._send_media(
                "animation", chat_id, animation, **kwargs)

        async def send_audio(self, chat_id, audio, **kwargs):
            return await self._send_media(
                "audio", chat_id, audio, **kwargs)

        async def send_voice(self, chat_id, voice, **kwargs):
            return await self._send_media(
                "voice", chat_id, voice, **kwargs)

        async def send_video_note(self, chat_id, video_note,
                                  **kwargs):
            return await self._send_media(
                "file", chat_id, video_note, **kwargs)

        async def send_sticker(self, chat_id, sticker, **kwargs):
            return await self._send_media(
                "sticker", chat_id, sticker, **kwargs)

        async def edit_message_text(self, text, chat_id=None,
                                    message_id=None,
                                    inline_message_id=None, **kwargs):
            return await _CLIENT.edit_message(
                chat_id, message_id or inline_message_id, text,
                **self._kwargs(kwargs))

        async def edit_message_caption(self, chat_id=None,
                                       message_id=None,
                                       inline_message_id=None,
                                       caption=None, **kwargs):
            return await _CLIENT.edit_message(
                chat_id, message_id or inline_message_id, caption,
                **self._kwargs(kwargs))

        async def edit_message_reply_markup(
                self, chat_id=None, message_id=None,
                inline_message_id=None, reply_markup=None, **kwargs):
            kwargs["reply_markup"] = reply_markup
            return await _CLIENT.edit_message(
                chat_id, message_id or inline_message_id, None,
                **self._kwargs(kwargs))

        async def edit_message_media(self, chat_id=None,
                                     message_id=None,
                                     inline_message_id=None,
                                     media=None, **kwargs):
            file = getattr(media, "media", media)
            return await _CLIENT.edit_message(
                chat_id, message_id or inline_message_id,
                kwargs.pop("caption", None), file=file,
                **self._kwargs(kwargs))

        async def delete_message(self, chat_id, message_id, **_):
            await _CLIENT.delete_messages(chat_id, [message_id])
            return True

        async def delete_messages(self, chat_id, message_ids, **_):
            await _CLIENT.delete_messages(chat_id, list(message_ids))
            return True

        async def forward_message(self, chat_id, from_chat_id,
                                  message_id, **kwargs):
            return await _CLIENT.forward_messages(
                chat_id, [message_id], from_peer=from_chat_id,
                **self._kwargs(kwargs))

        async def copy_message(self, chat_id, from_chat_id,
                               message_id, **kwargs):
            return await _CLIENT.forward_messages(
                chat_id, [message_id], from_peer=from_chat_id,
                drop_author=True, **self._kwargs(kwargs))

        async def send_chat_action(self, chat_id, action, **kwargs):
            async with _CLIENT.action(chat_id, action):
                pass
            return True

        async def pin_chat_message(self, chat_id, message_id,
                                   **kwargs):
            await _CLIENT.pin_message(chat_id, message_id)
            return True

        async def unpin_chat_message(self, chat_id,
                                     message_id=None, **kwargs):
            await _CLIENT.unpin_message(chat_id, message_id)
            return True

        def _honest(self, name):
            raise NotImplementedError(
                "inline.bot.%s is not implemented in RCUB compat "
                "(no Bot API transport for it)" % name)

        async def answer_callback_query(self, callback_query_id,
                                        **kwargs):
            self._honest("answer_callback_query")

        async def answer_inline_query(self, inline_query_id,
                                      results, **kwargs):
            self._honest("answer_inline_query")

        async def answer_guest_query(self, guest_query_id, result,
                                     **kwargs):
            self._honest("answer_guest_query")

        async def answer_web_app_query(self, web_app_query_id,
                                       result, **kwargs):
            self._honest("answer_web_app_query")

        async def set_my_commands(self, commands, **kwargs):
            self._commands = list(commands or [])
            return True

        async def get_my_commands(self, **kwargs):
            return list(self._commands)

        async def delete_my_commands(self, **kwargs):
            self._commands = []
            return True

        async def get_me(self, **_):
            me = await _CLIENT.get_me()
            return botapi["User"](
                id=getattr(me, "id", self.id), is_bot=True,
                first_name=getattr(me, "first_name", None),
                last_name=getattr(me, "last_name", None),
                username=getattr(me, "username", None)
                or self.username)

        async def me(self):
            return await self.get_me()

        async def get_chat(self, chat_id, **_):
            entity = await _CLIENT.get_entity(chat_id)
            return botapi["ChatFullInfo"](
                id=getattr(entity, "id", chat_id),
                type=getattr(entity, "type", None),
                title=getattr(entity, "title", None),
                username=getattr(entity, "username", None),
                first_name=getattr(entity, "first_name", None),
                last_name=getattr(entity, "last_name", None))

        async def get_chat_member(self, chat_id, user_id, **_):
            perms = await _CLIENT.get_permissions(chat_id, user_id)
            status = getattr(perms, "status", None) or "member"
            return botapi["ChatMember"](
                status=status,
                user=botapi["User"](id=user_id))

        async def ban_chat_member(self, chat_id, user_id, **kwargs):
            await _CLIENT.kick_participant(chat_id, user_id)
            return True

        async def unban_chat_member(self, chat_id, user_id,
                                    **kwargs):
            await _CLIENT.edit_permissions(
                chat_id, user_id, view_messages=True)
            return True

        async def restrict_chat_member(self, chat_id, user_id,
                                       permissions=None, **kwargs):
            await _CLIENT.edit_permissions(
                chat_id, user_id, **(permissions or {}))
            return True

        async def leave_chat(self, chat_id, **_):
            await _CLIENT.delete_dialog(chat_id)
            return True

    return InlineBot


def _patch_inline_bot(botapi):
    """Expand _INLINE.bot to the full facade (guarded: if the
    sidecar already ships an expanded bot, leave it alone)."""
    probe = _INLINE.bot if _INLINE.bot_username else None
    # The sidecar bot is a types.SimpleNamespace: it has the
    # methods, but type(probe) is immutable, so returning it as
    # the InlineBot class breaks tree completion (setattr on
    # SimpleNamespace). Only keep a real, patchable class.
    if probe is not None and hasattr(probe, "answer_callback_query") \
            and hasattr(probe, "send_photo") \
            and type(probe).__module__ != "types":
        return type(probe)
    InlineBot = _bot_facade_class(botapi)
    cache = {}

    def bot_property(self):
        if not self.bot_username:
            return None
        facade = cache.get("bot")
        if facade is None or facade.username != self.bot_username:
            facade = InlineBot(self)
            cache["bot"] = facade
        return facade

    type(_INLINE).bot = property(bot_property)
    return InlineBot


def _patch_answer_guest():
    """answer_guest(message, text, reply_markup, photo=/gif=/video=/
    title=/description=/ttl=/on_unload=/force_me=/always_allow=/
    disable_security=/show_caption_above_media=/
    disable_web_page_preview=): forward every kwarg to form()
    instead of dropping media/security/ttl."""
    if getattr(_INLINE, "_rcub_answer_guest_patched", False):
        return

    async def answer_guest(message, text=None, reply_markup=None,
                           **kwargs):
        if [kwargs.get(k) for k in ("photo", "gif", "video")].count(
                None) < 2:
            return False
        if text is None and not any(
                kwargs.get(k) for k in ("photo", "gif", "video")):
            return False
        if kwargs.get("disable_security") is None:
            kwargs["disable_security"] = not (
                kwargs.get("force_me") or kwargs.get("always_allow"))
        if kwargs.pop("disable_web_page_preview", True):
            kwargs.setdefault("link_preview", False)
        kwargs.pop("title", None)
        kwargs.pop("description", None)
        kwargs.pop("show_caption_above_media", None)
        return await _INLINE.form(
            text or "", message=message,
            reply_markup=reply_markup, **kwargs)

    _INLINE.answer_guest = answer_guest
    _INLINE._rcub_answer_guest_patched = True
