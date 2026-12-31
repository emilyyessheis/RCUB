# ------------------------------------------------------------------
# inline.errors / inline.convert (pure-python parts)
# ------------------------------------------------------------------

def _inline_error_classes():
    class TelegramAPIError(Exception):
        def __init__(self, method=None, message=""):
            super().__init__(message)
            self.method = method
            self.message = message

        def __str__(self):
            return self.message or super().__str__()

    class TelegramRetryAfter(TelegramAPIError):
        def __init__(self, method=None, message="", retry_after=0):
            super().__init__(method, message)
            self.retry_after = retry_after

    classes = {"TelegramAPIError": TelegramAPIError,
               "TelegramRetryAfter": TelegramRetryAfter}
    for name in ("TelegramNetworkError", "TelegramBadRequest",
                 "TelegramNotFound", "TelegramUnauthorizedError",
                 "TelegramForbiddenError", "TelegramServerError"):
        classes[name] = type(name, (TelegramAPIError,), {})
    return classes


def _convert_attrs(botapi):
    """ataraxia.inline.convert: inline-message-id codecs and markup
    conversion that does not need TL objects; TL-shaped helpers
    raise honestly instead of inventing results."""
    import base64 as _b64mod
    import struct as _struct

    def _b64(data):
        return _b64mod.urlsafe_b64encode(data).decode().rstrip("=")

    def _unb64(data):
        return _b64mod.urlsafe_b64decode(
            data + "=" * (-len(data) % 4))

    def encode_inline_message_id(msg_id):
        dc_id = getattr(msg_id, "dc_id", 0)
        message_id = getattr(msg_id, "id", 0)
        access_hash = getattr(msg_id, "access_hash", 0)
        owner_id = getattr(msg_id, "owner_id", None)
        if owner_id is not None:
            raw = _struct.pack("<iiiq", dc_id, message_id, owner_id,
                               access_hash)
        else:
            raw = _struct.pack("<iiq", dc_id, message_id, access_hash)
        return _b64(raw)

    def decode_inline_message_id(value):
        try:
            raw = _unb64(str(value))
        except Exception:
            return None
        if len(raw) == 20:
            dc_id, message_id, owner_id, access_hash = \
                _struct.unpack("<iiiq", raw)
            return types.SimpleNamespace(
                dc_id=dc_id, id=message_id, owner_id=owner_id,
                access_hash=access_hash)
        if len(raw) == 16:
            dc_id, message_id, access_hash = _struct.unpack(
                "<iiq", raw)
            return types.SimpleNamespace(
                dc_id=dc_id, id=message_id, access_hash=access_hash)
        return None

    def markup_from_tl(markup):
        rows = getattr(markup, "rows", None)
        if rows is None:
            return markup
        out = []
        for row in rows:
            buttons = []
            for button in getattr(row, "buttons", row) or []:
                item = {"text": getattr(button, "text", "")}
                url = getattr(button, "url", None)
                data = getattr(button, "data", None)
                if url:
                    item["url"] = url
                elif data is not None:
                    item["data"] = data.decode(
                        "utf-8", "ignore") if isinstance(
                            data, (bytes, bytearray)) else data
                buttons.append(item)
            out.append(buttons)
        return out

    def _honest(name):
        def raiser(*args, **kwargs):
            raise NotImplementedError(
                "ataraxia.inline.convert.%s needs TL objects and "
                "is not implemented in RCUB compat" % name)
        return raiser

    attrs = {
        "encode_inline_message_id": encode_inline_message_id,
        "decode_inline_message_id": decode_inline_message_id,
        "markup_from_tl": markup_from_tl,
        "WEB_LOCATION_FLAG": 1 << 24,
        "FILE_REFERENCE_FLAG": 1 << 25,
        "PERSISTENT_ID_VERSION": 4,
        "PERSISTENT_ID_SUB_VERSION": 54,
        "FILE_THUMBNAIL": 0, "FILE_PHOTO": 2, "FILE_VOICE": 3,
        "FILE_VIDEO": 4, "FILE_DOCUMENT": 5, "FILE_STICKER": 8,
        "FILE_AUDIO": 9, "FILE_ANIMATION": 10,
        "FILE_VIDEO_NOTE": 13, "FILE_DOCUMENT_AS_FILE": 17,
    }
    for name in ("encode_file_id", "encode_file_unique_id",
                 "decode_file_id", "decode_file_location",
                 "user_from_tl", "chat_from_tl", "entities_from_tl",
                 "entities_to_tl", "button_style_to_tl",
                 "inline_button_to_tl", "markup_to_tl",
                 "message_from_tl", "map_error"):
        attrs[name] = _honest(name)
    return attrs
