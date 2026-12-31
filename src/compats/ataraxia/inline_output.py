# Ataraxia inline output/list/file-id surface.

def _output_classes():
    """ataraxia.utils.output Block/Output + deliver (executor and
    user modules render command output through these)."""
    import dataclasses as _dc
    import io as _io

    TEXT_LIMIT = 4096
    CAPTION_LIMIT = 1024
    PAGE_ROOM = 3900
    RICH_ROOM = 32000
    MIN_PAGE = 1000
    HEAD_LIMIT = 1500
    FILENAME = "command_result.txt"

    def length(text):
        return len(_screen_strip_tags(text))

    def fits(text, limit=TEXT_LIMIT):
        return length(text) < limit

    def utf16(text):
        return len(str(text).encode("utf-16-le")) // 2

    def rich_cost(text):
        return utf16(_screen_escape(text))

    def _cut(line, size, cost):
        start = 0
        while start < len(line):
            end = min(len(line), start + size)
            while (weight := cost(line[start:end])) > size \
                    and end - start > 1:
                end = start + max(1, (end - start) * size // weight)
            yield line[start:end], weight
            start = end

    @_dc.dataclass
    class Block:
        title: str
        text: str
        lang: str = ""
        emoji: tuple = (None, "")

    @_dc.dataclass
    class Output:
        plain: str
        head: list = _dc.field(default_factory=list)
        body: list = _dc.field(default_factory=list)
        footer: list = _dc.field(default_factory=list)

        def pages(self, size, cost=len):
            pages, page, room = [], [], size
            for block in self.body:
                buf, used = "", 0
                for line in block.text.splitlines(keepends=True):
                    for part, weight in _cut(line, size, cost):
                        if used + weight > room:
                            if buf:
                                page.append((block, buf.rstrip("\n")))
                            pages.append(page)
                            page, room, buf, used = [], size, "", 0
                        buf += part
                        used += weight
                if buf or not block.text:
                    page.append((block, buf.rstrip("\n")))
                    room -= used
            if page or not pages:
                pages.append(page)
            return pages

        def file_text(self, head=False):
            blocks = (self.head if head else []) + self.body
            if len(blocks) == 1:
                return blocks[0].text
            return "\n\n".join(
                "── %s ──\n%s" % (b.title, b.text) for b in blocks)

        @staticmethod
        def emoji(emoji, premium):
            emoji_id, char = emoji
            if premium and emoji_id:
                return ('<tg-emoji emoji-id="%s">%s</tg-emoji>'
                        % (emoji_id, char))
            return char

        def block(self, block, text, premium):
            title = " ".join(filter(None, [
                self.emoji(block.emoji, premium),
                "<b>%s</b>" % _screen_escape(block.title)]))
            cls = (' class="language-%s"' % _screen_escape(block.lang)
                   if block.lang else "")
            return "%s\n<pre><code%s>%s</code></pre>" % (
                title, cls, _screen_escape(text))

        def render(self, segments=None, *, premium=False,
                   head_limit=None, extra=""):
            parts = []
            for block in self.head:
                text = block.text
                if head_limit and len(text) > head_limit:
                    text = text[:head_limit] + "…"
                parts.append(self.block(block, text, premium))
            for block, text in (segments if segments is not None
                                else [(b, b.text) for b in self.body]):
                parts.append(self.block(block, text, premium))
            footer = "\n".join(
                "%s <b>%s:</b> <code>%s</code>" % (
                    self.emoji(emoji, premium),
                    _screen_escape(label), _screen_escape(value))
                for emoji, label, value in self.footer)
            if footer:
                parts.append(footer)
            if extra:
                parts.append(extra)
            return "\n".join(parts)

        def caption(self, premium):
            text = Output(self.plain, self.head, [],
                          self.footer).render(premium=premium)
            return text if fits(text, CAPTION_LIMIT) else None

    def is_premium(message):
        me = getattr(getattr(message, "client", None),
                     "ataraxia_me", None)
        if me is None:
            me = getattr(_CLIENT, "ataraxia_me", None)
        return bool(getattr(me, "premium", False))

    def pages(out, premium):
        fixed = length(out.render(
            [(b, "") for b in out.body[:1]], head_limit=HEAD_LIMIT))
        return [out.render(segments, premium=premium,
                           head_limit=HEAD_LIMIT)
                for segments in out.pages(
                    max(MIN_PAGE, PAGE_ROOM - fixed))]

    def rich_pages(out, premium):
        def page(segments):
            return _screen_to_rich(out.render(
                segments, premium=premium, head_limit=HEAD_LIMIT))
        fixed = utf16(page([(b, "") for b in out.body]))
        return [page(segments) for segments in out.pages(
            max(MIN_PAGE, RICH_ROOM - fixed), rich_cost)]

    async def send_file(message, out):
        caption = out.caption(is_premium(message))
        data = out.file_text(head=caption is None).encode("utf-8")
        buf = _io.BytesIO(data)
        buf.name = FILENAME
        sender = getattr(_CLIENT, "send_file", None)
        if sender is None:
            raise NotImplementedError(
                "ataraxia.utils.output.send_file: no file transport "
                "in RCUB compat")
        result = await sender(
            getattr(message, "peer_id", None)
            or getattr(message, "chat_id", None),
            buf, caption=caption,
            reply_to=getattr(message, "id", None)
            if not getattr(message, "out", True) else None)
        if getattr(message, "out", False):
            try:
                await message.delete()
            except Exception:
                pass
        return result

    async def _paged(inline, message, texts, **kwargs):
        if len(texts) > 50:
            return False
        try:
            return await inline.list(
                message, texts, quiet=True, **kwargs)
        except Exception:
            logging.getLogger("ataraxia.utils.output").exception(
                "Can't send output pages")
            return False

    async def deliver(message, out, inline):
        if getattr(message, "ataraxia_grepped", False) \
                or fits(out.plain):
            return await _UTILS_ATTRS["answer"](message, out.plain)
        if getattr(inline, "init_complete", False):
            premium = is_premium(message)
            form = await _paged(
                inline, message, rich_pages(out, premium),
                rich_html=True) or await _paged(
                    inline, message, pages(out, premium))
            if form:
                return form
        return await send_file(message, out)

    return {
        "Block": Block, "Output": Output, "deliver": deliver,
        "send_file": send_file, "pages": pages,
        "rich_pages": rich_pages, "fits": fits, "length": length,
        "utf16": utf16, "rich_cost": rich_cost,
        "is_premium": is_premium, "escape": _screen_escape,
        "to_rich": _screen_to_rich,
        "TEXT_LIMIT": TEXT_LIMIT, "CAPTION_LIMIT": CAPTION_LIMIT,
        "PAGE_ROOM": PAGE_ROOM, "RICH_ROOM": RICH_ROOM,
        "MIN_PAGE": MIN_PAGE, "HEAD_LIMIT": HEAD_LIMIT,
        "FILENAME": FILENAME,
    }


def _pages_class():
    """ataraxia.inline.list.Pages (upstream verbatim semantics)."""
    import contextlib as _ctx

    class Pages:
        def __init__(self, pages, *, markdown=False,
                     rich_html=False, buttons=None):
            self.pages, self.buttons = pages, buttons or []
            self.key = ("markdown" if markdown else
                        "rich_html" if rich_html else "text")

        def content(self, page):
            return {self.key: self.pages[page]}

        def markup(self, page):
            def move(label, target):
                if 0 <= target < len(self.pages):
                    return {"text": label, "callback": self.show,
                            "kwargs": {"page": target}}
                return {"text": "·", "disabled": True}
            nav = [move("‹", page - 1),
                   {"text": "%d / %d" % (page + 1, len(self.pages)),
                    "disabled": True},
                   move("›", page + 1)]
            return [*self.buttons,
                    *([nav] if len(self.pages) > 1 else []),
                    [{"text": "✕", "action": "close"}]]

        async def show(self, call, page=0):
            page = max(0, min(page, len(self.pages) - 1))
            await call.edit(**self.content(page),
                            reply_markup=self.markup(page))
            with _ctx.suppress(Exception):
                await call.answer()

    return Pages


def _file_id_codecs():
    """Bot API file_id encode/decode (upstream convert.py, pure
    python over the TL stub types)."""
    import base64 as _b64mod
    import struct as _struct

    WEB = 1 << 24
    REF = 1 << 25
    FILE_PHOTO = 2
    DOCUMENT_TYPES = {5, 8, 9, 10, 13, 17, 4, 3}

    def _b64(data):
        return _b64mod.urlsafe_b64encode(data).decode().rstrip("=")

    def _unb64(data):
        return _b64mod.urlsafe_b64decode(data + "=" * (-len(data) % 4))

    def _rle_encode(data):
        result, zeros = bytearray(), 0
        for byte in data:
            if not byte:
                zeros += 1
                if zeros == 255:
                    result += b"\0\xff"
                    zeros = 0
                continue
            if zeros:
                result += bytes((0, zeros))
                zeros = 0
            result.append(byte)
        if zeros:
            result += bytes((0, zeros))
        return bytes(result)

    def _rle_decode(data):
        result, i = bytearray(), 0
        while i < len(data):
            if data[i] == 0:
                if i + 1 >= len(data):
                    raise ValueError("bad rle")
                result += b"\0" * data[i + 1]
                i += 2
            else:
                result.append(data[i])
                i += 1
        return bytes(result)

    def _serialize_bytes(raw):
        raw = raw or b""
        if len(raw) < 254:
            head = bytes((len(raw),))
            pad = (-(len(head) + len(raw))) % 4
        else:
            head = b"\xfe" + len(raw).to_bytes(3, "little")
            pad = (-(len(head) + len(raw))) % 4
        return head + raw + b"\0" * pad

    def _read_bytes(data, offset):
        first = data[offset]
        if first == 254:
            size = int.from_bytes(data[offset + 1:offset + 4],
                                  "little")
            start = offset + 4
        else:
            size, start = first, offset + 1
        end = start + size
        pad = (-(start - offset + size)) % 4
        return data[start:end], end + pad

    def encode_file_id(media, file_type, thumb_size="x"):
        data = (_struct.pack(
                    "<ii", file_type | REF,
                    getattr(media, "dc_id", 0) or 0)
                + _serialize_bytes(
                    getattr(media, "file_reference", b"") or b"")
                + _struct.pack("<qq", media.id, media.access_hash))
        if file_type == FILE_PHOTO:
            data += _struct.pack(
                "<iii", 1, FILE_PHOTO,
                ord((thumb_size or "x")[:1]))
        return _b64(_rle_encode(data + bytes((54, 4))))

    def encode_file_unique_id(media_id):
        return _b64(_rle_encode(_struct.pack("<iq", 2, media_id)))

    def _parse(file_id):
        if not isinstance(file_id, str) \
                or not re.fullmatch(r"[\w-]{10,}", file_id):
            return None
        try:
            data = _rle_decode(_unb64(file_id))
        except Exception:
            return None
        if not data or data[-1] < 4:
            return None
        try:
            body = data[:-2]
            file_type, dc_id = _struct.unpack_from("<ii", body)
            offset = 8
            if file_type & WEB:
                return None
            reference = b""
            if file_type & REF:
                reference, offset = _read_bytes(body, offset)
            file_type &= ~(WEB | REF)
            media_id, access_hash = _struct.unpack_from(
                "<qq", body, offset)
            offset += 16
            thumb = "x"
            if offset + 12 <= len(body):
                kind, _ft, letter = _struct.unpack_from(
                    "<iii", body, offset)
                if kind == 1:
                    thumb = chr(letter)
        except Exception:
            return None
        return file_type, dc_id, reference, media_id, access_hash, \
            thumb

    def decode_file_id(file_id):
        parsed = _parse(file_id)
        if parsed is None:
            return None
        file_type, _dc, reference, media_id, access_hash, _t = parsed
        if file_type == FILE_PHOTO:
            cls = _tl_type("InputPhoto")
            media = cls(media_id, access_hash, reference) \
                if cls else types.SimpleNamespace(
                    id=media_id, access_hash=access_hash,
                    file_reference=reference)
            return media, file_type
        if file_type in DOCUMENT_TYPES:
            cls = _tl_type("InputDocument")
            media = cls(media_id, access_hash, reference) \
                if cls else types.SimpleNamespace(
                    id=media_id, access_hash=access_hash,
                    file_reference=reference)
            return media, file_type
        return None

    def decode_file_location(file_id):
        parsed = _parse(file_id)
        if parsed is None:
            return None
        file_type, dc_id, reference, media_id, access_hash, \
            thumb = parsed
        if file_type == FILE_PHOTO:
            cls = _tl_type("InputPhotoFileLocation")
            location = cls(media_id, access_hash, reference, thumb) \
                if cls else types.SimpleNamespace(
                    id=media_id, access_hash=access_hash,
                    file_reference=reference, thumb_size=thumb)
        elif file_type in DOCUMENT_TYPES:
            cls = _tl_type("InputDocumentFileLocation")
            location = cls(media_id, access_hash, reference, "") \
                if cls else types.SimpleNamespace(
                    id=media_id, access_hash=access_hash,
                    file_reference=reference, thumb_size="")
        else:
            return None
        return location, dc_id

    return {"encode_file_id": encode_file_id,
            "encode_file_unique_id": encode_file_unique_id,
            "decode_file_id": decode_file_id,
            "decode_file_location": decode_file_location,
            "DOCUMENT_TYPES": DOCUMENT_TYPES}
