# ------------------------------------------------------------------
# inline.botapi objects
# ------------------------------------------------------------------

def _botapi_classes():
    class BotApiObject:
        _fields = ()
        _defaults = {}

        def __init_subclass__(cls, fields="", **kwargs):
            super().__init_subclass__(**kwargs)
            inherited = tuple(
                name for base in reversed(cls.__mro__[1:])
                for name in base.__dict__.get("_fields", ()))
            cls._fields = tuple(dict.fromkeys(
                (*inherited, *fields.split())))

        def __init__(self, **kwargs):
            for name in self._fields:
                setattr(self, name,
                        kwargs.pop(name, self._defaults.get(name)))
            for name, value in kwargs.items():
                setattr(self, name, value)
            self._bot = None

        @property
        def bot(self):
            if self._bot is None:
                raise RuntimeError(
                    "This object is not bound to a bot instance, "
                    "use `.as_(bot)`")
            return self._bot

        def as_(self, bot):
            self._bot = bot
            return self

        def __repr__(self):
            return "%s(%s)" % (type(self).__name__, ", ".join(
                "%s=%r" % (name, getattr(self, name))
                for name in self._fields
                if getattr(self, name, None) is not None))

    class User(BotApiObject, fields=(
            "id is_bot first_name last_name username language_code "
            "is_premium added_to_attachment_menu can_join_groups "
            "can_read_all_group_messages supports_inline_queries")):
        @property
        def full_name(self):
            return " ".join(filter(
                None, (self.first_name, self.last_name)))

        @property
        def url(self):
            return "tg://user?id=%s" % self.id

        def mention_html(self, name=None):
            return '<a href="%s">%s</a>' % (
                self.url, _screen_escape(name or self.full_name))

    class Chat(BotApiObject, fields=(
            "id type title username first_name last_name is_forum")):
        @property
        def full_name(self):
            if self.type == "private":
                return " ".join(filter(
                    None, (self.first_name, self.last_name)))
            return self.title or ""

    class ChatFullInfo(Chat, fields=(
            "description bio invite_link linked_chat_id "
            "has_protected_content accent_color_id "
            "max_reaction_count")):
        pass

    class ChatMember(BotApiObject, fields=(
            "status user until_date is_anonymous custom_title")):
        pass

    def _member(name, status):
        return type(name, (ChatMember,),
                    {"_defaults": {"status": status}})

    class MessageEntity(BotApiObject, fields=(
            "type offset length url user language custom_emoji_id "
            "unix_time date_time_format")):
        def extract_from(self, text):
            encoded = text.encode("utf-16-le")
            return encoded[self.offset * 2:
                           (self.offset + self.length) * 2].decode(
                               "utf-16-le")

    def _simple(name, fields, base=BotApiObject, defaults=None):
        attrs = {}
        if defaults:
            attrs["_defaults"] = defaults
        return type(name, (base,), attrs, fields=fields)

    Document = _simple(
        "Document",
        "file_id file_unique_id thumbnail file_name mime_type "
        "file_size")
    InputMedia = _simple(
        "InputMedia",
        "type media caption parse_mode caption_entities "
        "show_caption_above_media has_spoiler thumbnail")
    InlineQueryResult = _simple(
        "InlineQueryResult",
        "type id reply_markup input_message_content title "
        "description caption parse_mode caption_entities "
        "show_caption_above_media thumbnail_url thumbnail_width "
        "thumbnail_height")

    class Message(BotApiObject, fields=(
            "message_id message_thread_id from_user sender_chat date "
            "chat forward_origin is_topic_message reply_to_message "
            "via_bot edit_date media_group_id author_signature text "
            "entities caption caption_entities link_preview_options "
            "show_caption_above_media has_media_spoiler photo "
            "animation audio document sticker video video_note voice "
            "contact dice poll venue location new_chat_members "
            "left_chat_member reply_markup business_connection_id "
            "guest_query_id guest_bot_caller_user "
            "guest_bot_caller_chat")):
        _tl_entities = None

        @property
        def content_type(self):
            for name in ("text", "animation", "audio", "document",
                         "photo", "sticker", "video", "video_note",
                         "voice", "contact", "dice", "poll", "venue",
                         "location"):
                if getattr(self, name, None):
                    return name
            return "text"

        @property
        def html_text(self):
            return self.text or self.caption or ""

        @property
        def md_text(self):
            return self.text or self.caption or ""

        async def answer(self, text, **kwargs):
            return await self.bot.send_message(
                self.chat.id, text, **kwargs)

        async def reply(self, text, **kwargs):
            kwargs.setdefault("reply_to_message_id", self.message_id)
            return await self.bot.send_message(
                self.chat.id, text, **kwargs)

        async def edit_text(self, text, **kwargs):
            return await self.bot.edit_message_text(
                text, chat_id=self.chat.id,
                message_id=self.message_id, **kwargs)

        async def edit_caption(self, caption=None, **kwargs):
            return await self.bot.edit_message_caption(
                chat_id=self.chat.id, message_id=self.message_id,
                caption=caption, **kwargs)

        async def edit_reply_markup(self, reply_markup=None, **kwargs):
            return await self.bot.edit_message_reply_markup(
                chat_id=self.chat.id, message_id=self.message_id,
                reply_markup=reply_markup, **kwargs)

        async def delete(self, **_):
            return await self.bot.delete_message(
                self.chat.id, self.message_id)

        async def forward(self, chat_id, **kwargs):
            return await self.bot.forward_message(
                chat_id, self.chat.id, self.message_id, **kwargs)

        async def pin(self, disable_notification=None, **_):
            return await self.bot.pin_chat_message(
                self.chat.id, self.message_id,
                disable_notification=disable_notification)

        async def unpin(self, **_):
            return await self.bot.unpin_chat_message(
                self.chat.id, self.message_id)

    class CallbackQuery(BotApiObject, fields=(
            "id from_user message inline_message_id chat_instance "
            "data game_short_name")):
        async def answer(self, text=None, show_alert=None, url=None,
                         cache_time=None, **_):
            return await self.bot.answer_callback_query(
                self.id, text=text, show_alert=show_alert, url=url,
                cache_time=cache_time)

    class InlineQuery(BotApiObject, fields=(
            "id from_user query offset chat_type location")):
        async def answer(self, results, **kwargs):
            return await self.bot.answer_inline_query(
                self.id, results, **kwargs)

    class InlineKeyboardMarkup(BotApiObject,
                               fields="inline_keyboard"):
        def __init__(self, **kwargs):
            super().__init__(**kwargs)
            if self.inline_keyboard is None:
                self.inline_keyboard = []

    class BufferedInputFile:
        def __init__(self, file, filename):
            self.data = file
            self.filename = filename

    class FSInputFile:
        def __init__(self, path, filename=None):
            self.path = path
            self.filename = filename or os.path.basename(path)

    classes = {
        "BotApiObject": BotApiObject, "User": User, "Chat": Chat,
        "ChatFullInfo": ChatFullInfo, "ChatMember": ChatMember,
        "ChatMemberOwner": _member("ChatMemberOwner", "creator"),
        "ChatMemberAdministrator": _member(
            "ChatMemberAdministrator", "administrator"),
        "ChatMemberMember": _member("ChatMemberMember", "member"),
        "ChatMemberRestricted": _member(
            "ChatMemberRestricted", "restricted"),
        "ChatMemberLeft": _member("ChatMemberLeft", "left"),
        "ChatMemberBanned": _member("ChatMemberBanned", "kicked"),
        "MessageEntity": MessageEntity,
        "PhotoSize": _simple(
            "PhotoSize",
            "file_id file_unique_id width height file_size"),
        "Document": Document,
        "Video": _simple("Video",
                         "width height duration cover "
                         "start_timestamp", base=Document),
        "Animation": _simple("Animation", "width height duration",
                             base=Document),
        "Audio": _simple("Audio", "duration performer title",
                         base=Document),
        "Voice": _simple(
            "Voice",
            "file_id file_unique_id duration mime_type file_size"),
        "VideoNote": _simple(
            "VideoNote",
            "file_id file_unique_id length duration thumbnail "
            "file_size"),
        "File": _simple(
            "File", "file_id file_unique_id file_size file_path"),
        "Sticker": _simple(
            "Sticker",
            "file_id file_unique_id type width height is_animated "
            "is_video thumbnail emoji set_name custom_emoji_id "
            "file_size"),
        "Location": _simple(
            "Location",
            "latitude longitude horizontal_accuracy live_period "
            "heading proximity_alert_radius"),
        "Venue": _simple(
            "Venue",
            "location title address foursquare_id foursquare_type "
            "google_place_id google_place_type"),
        "Contact": _simple(
            "Contact",
            "phone_number first_name last_name user_id vcard"),
        "Dice": _simple("Dice", "emoji value"),
        "LinkPreviewOptions": _simple(
            "LinkPreviewOptions",
            "is_disabled url prefer_small_media prefer_large_media "
            "show_above_text"),
        "Message": Message,
        "MessageId": _simple("MessageId", "message_id"),
        "SentGuestMessage": _simple("SentGuestMessage",
                                    "inline_message_id"),
        "SentWebAppMessage": _simple("SentWebAppMessage",
                                     "inline_message_id"),
        "CallbackQuery": CallbackQuery,
        "InlineQuery": InlineQuery,
        "ChosenInlineResult": _simple(
            "ChosenInlineResult",
            "result_id from_user location inline_message_id query"),
        "WebAppInfo": _simple("WebAppInfo", "url"),
        "CopyTextButton": _simple("CopyTextButton", "text"),
        "DisabledButton": _simple("DisabledButton", ""),
        "CallbackGame": _simple("CallbackGame", ""),
        "SwitchInlineQueryChosenChat": _simple(
            "SwitchInlineQueryChosenChat",
            "query allow_user_chats allow_bot_chats "
            "allow_group_chats allow_channel_chats"),
        "InlineKeyboardButton": _simple(
            "InlineKeyboardButton",
            "text url callback_data web_app login_url "
            "switch_inline_query switch_inline_query_current_chat "
            "switch_inline_query_chosen_chat copy_text "
            "callback_game pay style icon_custom_emoji_id disabled"),
        "InlineKeyboardMarkup": InlineKeyboardMarkup,
        "KeyboardButton": _simple(
            "KeyboardButton",
            "text request_contact request_location request_poll "
            "web_app style icon_custom_emoji_id"),
        "ReplyKeyboardMarkup": _simple(
            "ReplyKeyboardMarkup",
            "keyboard is_persistent resize_keyboard "
            "one_time_keyboard input_field_placeholder selective"),
        "BotCommand": _simple("BotCommand", "command description"),
        "BufferedInputFile": BufferedInputFile,
        "FSInputFile": FSInputFile,
        "InputMedia": InputMedia,
        "InputMediaPhoto": _simple(
            "InputMediaPhoto", "", base=InputMedia,
            defaults={"type": "photo"}),
        "InputMediaVideo": _simple(
            "InputMediaVideo",
            "width height duration supports_streaming cover "
            "start_timestamp", base=InputMedia,
            defaults={"type": "video"}),
        "InputMediaAnimation": _simple(
            "InputMediaAnimation", "width height duration",
            base=InputMedia, defaults={"type": "animation"}),
        "InputMediaAudio": _simple(
            "InputMediaAudio", "duration performer title",
            base=InputMedia, defaults={"type": "audio"}),
        "InputMediaDocument": _simple(
            "InputMediaDocument",
            "disable_content_type_detection", base=InputMedia,
            defaults={"type": "document"}),
        "InputMessageContent": _simple("InputMessageContent", ""),
        "InputRichMessage": _simple(
            "InputRichMessage",
            "html markdown is_rtl skip_entity_detection blocks media"),
        "InlineQueryResult": InlineQueryResult,
    }
    classes["InputTextMessageContent"] = _simple(
        "InputTextMessageContent",
        "message_text parse_mode entities link_preview_options "
        "disable_web_page_preview",
        base=classes["InputMessageContent"])
    classes["InputRichMessageContent"] = _simple(
        "InputRichMessageContent", "rich_message",
        base=classes["InputMessageContent"])
    for name, fields, kind in (
            ("InlineQueryResultArticle", "url hide_url", "article"),
            ("InlineQueryResultPhoto",
             "photo_url photo_width photo_height", "photo"),
            ("InlineQueryResultGif",
             "gif_url gif_width gif_height gif_duration "
             "thumbnail_mime_type", "gif"),
            ("InlineQueryResultVideo",
             "video_url mime_type video_width video_height "
             "video_duration", "video"),
            ("InlineQueryResultAudio",
             "audio_url performer audio_duration", "audio"),
            ("InlineQueryResultDocument",
             "document_url mime_type", "document"),
            ("InlineQueryResultLocation",
             "latitude longitude horizontal_accuracy live_period "
             "heading proximity_alert_radius", "location")):
        classes[name] = _simple(name, fields, base=InlineQueryResult,
                                defaults={"type": kind})
    return classes
