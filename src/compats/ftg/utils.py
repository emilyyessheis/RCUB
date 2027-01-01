# FTG utils: upstream friendly-telegram/utils.py surface with
# upstream semantics (get_args -> False on empty text, answer
# -> list of messages, get_chat_id strips the -100 channel
# prefix, get_target -> user id), plus the later-FTG helpers
# modules import (get_args_html, smart_split, placeholders,
# ...), delegated to the sidecar _UTILS_ATTRS where they exist.
# This builds FTG's own utils module dict; _UTILS_ATTRS itself
# is never mutated, so hikka/heroku utils keep their semantics.


def _ftg_message_text(message):
    if isinstance(message, str):
        return message
    for attr in ("message", "raw_text", "text"):
        value = getattr(message, attr, None)
        if isinstance(value, str) and value:
            return value
    args = getattr(message, "args", None)
    if isinstance(args, str) and args:
        name = getattr(message, "name", None) or "command"
        return "%s %s" % (name, args)
    return ""


def _ftg_get_args(message):
    """Upstream: shlex-split command text, drop the command
    word; False when there is no text at all."""
    text = _ftg_message_text(message)
    if not text:
        return False
    import shlex
    try:
        parts = shlex.split(text)
    except ValueError:
        parts = text.split()
    return [part for part in parts if part][1:]


def _ftg_get_args_raw(message):
    """Upstream: raw text after the command word; False when
    there is no text, "" when there are no arguments."""
    text = _ftg_message_text(message)
    if not text:
        return False
    parts = text.split(maxsplit=1)
    return parts[1] if len(parts) > 1 else ""


def _ftg_get_args_split_by(message, sep):
    raw = _ftg_get_args_raw(message)
    if not raw:
        return []
    if isinstance(sep, (list, tuple)):
        sections = [raw]
        for separator in sep:
            sections = [part for section in sections
                        for part in section.split(separator)]
    else:
        sections = raw.split(sep)
    return [section.strip() for section in sections
            if section.strip()]


def _ftg_get_entity_id(entity):
    """Upstream: single-attr peer objects (PeerUser(user_id=..))
    yield that attr; entities yield .id."""
    if entity is None:
        return None
    if isinstance(entity, int):
        return entity
    attrs = getattr(entity, "__dict__", None)
    if isinstance(attrs, dict) and len(attrs) == 1:
        return next(iter(attrs.values()))
    for attr in ("user_id", "chat_id", "channel_id", "id"):
        value = getattr(entity, attr, None)
        if value is not None:
            return value
    return None


def _ftg_get_chat_id(message):
    """Upstream: chat id without -100 for channels."""
    to_id = getattr(message, "to_id", None)
    if to_id is not None:
        if hasattr(to_id, "user_id"):
            chat_id = getattr(message, "chat_id", None)
            return chat_id if chat_id is not None \
                else to_id.user_id
        entity_id = _ftg_get_entity_id(to_id)
        if entity_id is not None:
            return entity_id
    chat_id = getattr(message, "chat_id", None)
    if isinstance(chat_id, int):
        text = str(chat_id)
        if text.startswith("-100") and len(text) > 4:
            return int(text[4:])
        return chat_id
    peer = getattr(message, "peer_id", None)
    return _ftg_get_entity_id(peer)


def _ftg_escape_html(text):
    return str(text).replace("&", "&amp;") \
        .replace("<", "&lt;").replace(">", "&gt;")


def _ftg_escape_quotes(text):
    return _ftg_escape_html(text).replace('"', "&quot;")


def _ftg_escape_non_html(text):
    return _ftg_escape_html(
        re.sub(r"<[^>]+>", "", "" if text is None else str(text)))


def _ftg_remove_html(text, escape=False, keep_emojis=False):
    stripped = re.sub(r"<[^>]+>", "",
                      "" if text is None else str(text))
    return _ftg_escape_html(stripped) if escape else stripped


def _ftg_get_base_dir():
    db_path = _ftg_g("_DB_PATH")
    if db_path:
        return os.path.dirname(os.path.abspath(db_path))
    return os.getcwd()


def _ftg_get_dir(mod=None):
    if mod is None:
        return _ftg_get_base_dir()
    path = mod if isinstance(mod, str) else getattr(
        mod, "__file__", None)
    if not path:
        return _ftg_get_base_dir()
    return os.path.abspath(os.path.dirname(os.path.abspath(path)))


async def _ftg_get_user(message):
    """Upstream: sender entity via client, searching dialogs /
    participants when the session cache misses."""
    client = getattr(message, "client", None) \
        or _ftg_g("_CLIENT")
    sender = getattr(message, "sender", None)
    if sender is not None:
        return sender
    from_id = getattr(message, "from_id", None)
    if from_id is None:
        from_id = getattr(message, "sender_id", None)
    if client is None or from_id is None:
        return None
    try:
        return await _ftg_maybe_await(client.get_entity(from_id))
    except Exception:
        pass
    to_id = getattr(message, "to_id", None)
    try:
        if to_id is not None and hasattr(to_id, "user_id"):
            if hasattr(client, "get_dialogs"):
                await _ftg_maybe_await(client.get_dialogs())
            return await _ftg_maybe_await(
                client.get_entity(from_id))
        if to_id is not None and hasattr(
                client, "iter_participants"):
            async for user in client.iter_participants(to_id):
                if getattr(user, "id", None) == from_id:
                    return user
    except Exception:
        return None
    return None


def _ftg_run_sync(func, *args, **kwargs):
    """Upstream: run blocking func in an executor, return the
    awaitable future."""
    import functools
    try:
        loop = asyncio.get_running_loop()
    except RuntimeError:
        loop = asyncio.get_event_loop()
    return loop.run_in_executor(
        None, functools.partial(func, *args, **kwargs))


def _ftg_run_async(*args, **kwargs):
    """Upstream run_async(loop, coro) blocks; later form
    run_async(func, *a) schedules coroutine functions."""
    delegate = (_ftg_g("_UTILS_ATTRS") or {}).get("run_async")
    if callable(delegate):
        return delegate(*args, **kwargs)
    if args and isinstance(args[0], asyncio.AbstractEventLoop):
        return asyncio.run_coroutine_threadsafe(
            args[1], args[0]).result()
    if args and callable(args[0]):
        result = args[0](*args[1:], **kwargs)
        import inspect as _inspect
        if _inspect.isawaitable(result):
            return asyncio.ensure_future(result)
        return result
    return None


def _ftg_censor(obj, to_censor=None, replace_with=None):
    delegate = (_ftg_g("_UTILS_ATTRS") or {}).get("censor")
    if callable(delegate):
        return delegate(obj, to_censor, replace_with)
    if to_censor is None:
        to_censor = ["phone"]
    if replace_with is None:
        replace_with = "redacted_{count}_chars"
    seen = set()

    def walk(value):
        if id(value) in seen:
            return value
        seen.add(id(value))
        if isinstance(value, dict):
            for key in list(value):
                if key in to_censor and value[key] is not None:
                    value[key] = replace_with.format(
                        count=len(str(value[key])))
                else:
                    value[key] = walk(value[key])
            return value
        if hasattr(value, "__dict__"):
            for key, item in list(vars(value).items()):
                try:
                    if key in to_censor and item is not None:
                        setattr(value, key, replace_with.format(
                            count=len(str(item))))
                    elif not key.startswith("_"):
                        setattr(value, key, walk(item))
                except Exception:
                    pass
        return value

    return walk(obj)


async def _ftg_answer(message, response, **kwargs):
    """Upstream answer(): edit own message / reply otherwise,
    split >4096 chars with [continued], return list of the
    resulting messages. Non-text responses go through
    edit(file=)/send_file like upstream."""
    asfile = kwargs.pop("asfile", False)
    if "reply_markup" in kwargs and "buttons" not in kwargs:
        kwargs["buttons"] = kwargs.pop("reply_markup")
    else:
        kwargs.pop("reply_markup", None)
    if isinstance(response, str) and not asfile:
        chunks = []
        text = response
        while len(text) > 4096:
            chunks.append(text[:4096])
            text = "[continued]\n" + text[4096:]
        chunks.append(text)
        outgoing = getattr(message, "outgoing", None)
        if outgoing is None:
            from_id = getattr(message, "from_id", None) \
                or getattr(message, "sender_id", None)
            state = _ftg_g("_STATE")
            outgoing = bool(from_id) and from_id == getattr(
                state, "owner_id", None)
        ret = []
        first, rest = chunks[0], chunks[1:]
        if outgoing and hasattr(message, "edit"):
            result = await _ftg_maybe_await(
                message.edit(first, **kwargs))
        elif hasattr(message, "reply"):
            result = await _ftg_maybe_await(
                message.reply(first, **kwargs))
        elif hasattr(message, "answer"):
            result = await _ftg_maybe_await(
                message.answer(first, **kwargs))
        else:
            raise TypeError(
                "utils.answer: message has no edit/reply")
        ret.append(result if result is not None else message)
        for chunk in rest:
            if hasattr(message, "respond"):
                result = await _ftg_maybe_await(
                    message.respond(chunk, **kwargs))
            elif hasattr(message, "reply"):
                result = await _ftg_maybe_await(
                    message.reply(chunk, **kwargs))
            else:
                result = await _ftg_maybe_await(
                    message.answer(chunk, **kwargs))
            ret.append(result if result is not None else message)
        return ret
    # Message / media response.
    client = getattr(message, "client", None) \
        or _ftg_g("_CLIENT")
    if hasattr(response, "message") and hasattr(
            message, "respond"):
        if hasattr(message, "edit"):
            await _ftg_maybe_await(
                message.edit("<b>Loading message...</b>"))
        result = await _ftg_maybe_await(
            message.respond(response, **kwargs))
        if hasattr(message, "delete"):
            await _ftg_maybe_await(message.delete())
        return [result if result is not None else message]
    if getattr(message, "media", None) is not None and \
            hasattr(message, "edit"):
        result = await _ftg_maybe_await(
            message.edit(file=response, **kwargs))
        return [result if result is not None else message]
    if client is not None and hasattr(client, "send_file"):
        if hasattr(message, "edit"):
            await _ftg_maybe_await(
                message.edit("<b>Loading media...</b>"))
        result = await _ftg_maybe_await(client.send_file(
            getattr(message, "chat_id", None), response,
            reply_to=getattr(message, "reply_to_msg_id", None)
            or getattr(message, "id", None), **kwargs))
        if hasattr(message, "delete"):
            await _ftg_maybe_await(message.delete())
        return [result]
    raise TypeError(
        "utils.answer: cannot send non-text response without "
        "a client")


async def _ftg_get_target(message, arg_no=0):
    """Upstream: target user id from mention entity / arg /
    reply / PM peer, or None."""
    for entity in getattr(message, "entities", None) or []:
        user_id = getattr(entity, "user_id", None)
        if user_id is not None and type(entity).__name__ == \
                "MessageEntityMentionName":
            return user_id
    args = _ftg_get_args(message)
    user = None
    if args and len(args) > arg_no:
        user = args[arg_no]
    elif getattr(message, "is_reply", False) and hasattr(
            message, "get_reply_message"):
        reply = await _ftg_maybe_await(
            message.get_reply_message())
        return getattr(reply, "from_id", None) \
            or getattr(reply, "sender_id", None)
    elif hasattr(getattr(message, "to_id", None), "user_id"):
        user = message.to_id.user_id
    else:
        return None
    if isinstance(user, int):
        return user
    if isinstance(user, str) and user.lstrip("-").isdigit():
        return int(user)
    client = getattr(message, "client", None) \
        or _ftg_g("_CLIENT")
    if client is None or not hasattr(client, "get_entity"):
        return None
    try:
        entity = await _ftg_maybe_await(client.get_entity(user))
    except Exception:
        return None
    return getattr(entity, "id", None)


# -- later-FTG helpers ----------------------------------------
def _ftg_get_args_html(message):
    raw = _ftg_get_args_raw(message)
    return _ftg_escape_html(raw or "")


def _ftg_get_args_int(message):
    args = _ftg_get_args(message) or []
    return [int(arg) for arg in args
            if str(arg).lstrip("-").isdigit()]


def _ftg_check_url(url):
    try:
        from urllib.parse import urlparse
        parsed = urlparse(str(url))
    except Exception:
        return False
    return bool(parsed.scheme and parsed.netloc)


def _ftg_get_entity_url(entity, openmessage=False):
    if entity is None:
        return ""
    username = getattr(entity, "username", None)
    if username:
        return "tg://resolve?domain=%s" % username
    uid = entity if isinstance(entity, int) else getattr(
        entity, "id", entity)
    if uid:
        return ("tg://openmessage?id=%s" % uid if openmessage
                else "tg://user?id=%s" % uid)
    return ""


def _ftg_get_link(user):
    username = getattr(user, "username", None)
    if username:
        return "https://t.me/%s" % username
    uid = user if isinstance(user, int) else getattr(
        user, "id", user)
    return "tg://user?id=%s" % uid


def _ftg_mention(user, name=None):
    delegate = (_ftg_g("_UTILS_ATTRS") or {}).get("mention")
    if callable(delegate):
        return delegate(user, name)
    uid = user if isinstance(user, int) else getattr(
        user, "id", user)
    label = name or getattr(user, "first_name", None) \
        or str(uid)
    return '<a href="tg://user?id=%s">%s</a>' % (
        uid, _ftg_escape_html(label))


def _ftg_smart_split(text, entities=None, length=4096,
                     split_on=("\n", " "), min_length=1):
    delegate = _ftg_g("_hh_smart_split")
    if callable(delegate):
        yield from delegate(text, entities, length, split_on,
                            min_length)
        return
    if isinstance(entities, int) and not isinstance(
            entities, bool):
        length = entities
    text = "" if text is None else str(text)
    if not text:
        yield ""
        return
    if not length or length < 1:
        length = 4096
    remaining = text
    while remaining:
        if len(remaining) <= length:
            yield remaining
            break
        chunk = remaining[:length]
        cut = max(chunk.rfind(split_on[0]),
                  chunk.rfind(split_on[-1]))
        if cut <= 0:
            cut = length
        yield remaining[:cut]
        remaining = remaining[cut:].lstrip()


def _ftg_chunks(lst, n):
    items = list(lst)
    return [items[i:i + n] for i in range(0, len(items), n)]


def _ftg_merge(*dicts):
    result = {}
    for item in dicts:
        if isinstance(item, dict):
            result.update(item)
    return result


def _ftg_rand(size):
    import random
    import string
    alphabet = string.ascii_lowercase + string.digits
    return "".join(random.choice(alphabet)
                   for _ in range(int(size)))


def _ftg_format_file_size(size):
    try:
        size = float(size)
    except (TypeError, ValueError):
        return "0 B"
    for unit in ("B", "KB", "MB", "GB", "TB"):
        if abs(size) < 1024 or unit == "TB":
            return "%.1f %s" % (size, unit) \
                if unit != "B" else "%d B" % size
        size /= 1024.0
    return "%.1f TB" % size


def _ftg_get_prefix(*args, **kwargs):
    return _ftg_g("_PREFIX") or "."


def _ftg_get_prefixes(*args, **kwargs):
    return [_ftg_get_prefix()]


def _ftg_utils_attrs():
    # Later-FTG extras from the sidecar first, upstream FTG
    # names override with upstream semantics.
    attrs = dict(_ftg_g("_UTILS_ATTRS") or {})
    attrs.update({
        "get_args": _ftg_get_args,
        "get_args_raw": _ftg_get_args_raw,
        "get_args_split_by": _ftg_get_args_split_by,
        "get_chat_id": _ftg_get_chat_id,
        "get_entity_id": _ftg_get_entity_id,
        "escape_html": _ftg_escape_html,
        "escape_quotes": _ftg_escape_quotes,
        "get_base_dir": _ftg_get_base_dir,
        "get_dir": _ftg_get_dir,
        "get_user": _ftg_get_user,
        "run_sync": _ftg_run_sync,
        "run_async": _ftg_run_async,
        "censor": _ftg_censor,
        "answer": _ftg_answer,
        "get_target": _ftg_get_target,
        "get_args_html": _ftg_get_args_html,
        "get_args_int": _ftg_get_args_int,
        "escape_non_html": _ftg_escape_non_html,
        "remove_html": _ftg_remove_html,
        "check_url": _ftg_check_url,
        "is_url": _ftg_check_url,
        "get_entity_url": _ftg_get_entity_url,
        "get_link": _ftg_get_link,
        "mention": _ftg_mention,
        "smart_split": _ftg_smart_split,
        "chunks": _ftg_chunks,
        "merge": _ftg_merge,
        "rand": _ftg_rand,
        "format_file_size": _ftg_format_file_size,
        "get_prefix": _ftg_get_prefix,
        "get_prefixes": _ftg_get_prefixes,
        "BASEDIR": _ftg_get_base_dir(),
        "BASE_DIR": _ftg_get_base_dir(),
        "parser": "html",
        "logger": _ftg_logger("utils"),
    })
    attrs.setdefault("answer_file", None)
    if attrs["answer_file"] is None:
        async def answer_file(message, file=None, caption=None,
                              **kwargs):
            return await _ftg_answer(
                message, file if file is not None else caption,
                **kwargs)
        attrs["answer_file"] = answer_file
    return attrs
