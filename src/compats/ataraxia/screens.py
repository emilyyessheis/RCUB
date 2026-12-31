# ------------------------------------------------------------------
# Screen helpers (ataraxia.inline.screens module-level surface)
# ------------------------------------------------------------------

def _screen_escape(value):
    return _html.escape(str(value), quote=False)


def _screen_attr(value):
    return _html.escape(str(value), quote=True)


def _screen_plural(count, forms):
    """forms: `one|few|many` (ru) or `one|many` (en), each with {}"""
    variants = str(forms).split("|")
    n = abs(int(count))
    if len(variants) >= 3:
        if n % 100 in range(11, 15):
            index = 2
        elif n % 10 == 1:
            index = 0
        else:
            index = 1 if n % 10 in (2, 3, 4) else 2
    else:
        index = 0 if n == 1 else len(variants) - 1
    return variants[index].format(count)


_SCREEN_BLOCK_RE = re.compile(
    r"(?:(?<!\n)\n+)?(</?(?:details|summary|table|tr|th|td|"
    r"blockquote|tg-button-row|img|h[1-6]|hr|pre|ul|ol|li)\b[^>]*>)\n*",
    re.IGNORECASE)
_SCREEN_PRE_RE = re.compile(r"(<pre\b[^>]*>.*?</pre>)",
                            re.IGNORECASE | re.DOTALL)
_SCREEN_TAG_RE = re.compile(r"<[^>]+>")


def _screen_to_rich(source):
    parts = _SCREEN_PRE_RE.split(
        _SCREEN_BLOCK_RE.sub(r"\1", str(source).strip("\n")))
    return "".join(
        part if index % 2 else part.replace("\n", "<br>")
        for index, part in enumerate(parts))


def _screen_strip_tags(text):
    return _html.unescape(_SCREEN_TAG_RE.sub("", str(text))).strip()


def _screen_to_plain(source, taps=None):
    """Readable Telegram HTML out of a rich screen: (text, keyboard
    rows built from the in-text tap buttons)."""
    text = _SCREEN_BLOCK_RE.sub(r"\n\1\n", str(source))
    text = re.sub(r"<br\s*/?>", "\n", text, flags=re.IGNORECASE)
    text = _html.unescape(_SCREEN_TAG_RE.sub("", text))
    text = re.sub(r"\n{3,}", "\n\n", text).strip()
    rows = []
    for data, btn in (taps or {}).items():
        if not isinstance(btn, dict):
            continue
        rows.append([{
            "text": btn.get("text", ""),
            "callback": btn.get("callback"),
            "args": btn.get("args") or (),
            "kwargs": btn.get("kwargs") or {},
            "data": data,
        }])
    return text, rows


def _screen_fit_keyboard(rows, markup):
    """Puts `rows` above `markup`, dropping what Telegram would
    not accept (100 buttons total)."""
    room = 100 - sum(len(row) for row in markup or [])
    fitted = []
    for row in rows or []:
        row = list(row)[:max(room, 0)]
        room -= len(row)
        if row:
            fitted.append(row)
    return fitted + list(markup or [])
