# ---------------------------------------------------------------------------
# Utils (hikka_compat/utils.py semantics)
# ---------------------------------------------------------------------------

def _hh_get_args_raw(message):
    # Original parses raw_text/text and drops the command word;
    # message.args is only a fallback for textless events (it
    # can be stale on replies/forwards/synthetic events).
    # A plain string is the command text itself.
    if isinstance(message, str):
        text = message
    else:
        text = getattr(message, "raw_text", None) \
            or getattr(message, "text", None) \
            or getattr(message, "message", "") or ""
    if str(text).strip():
        parts = str(text).strip().split(maxsplit=1)
        return parts[1].strip() if len(parts) > 1 else ""
    args = getattr(message, "args", None)
    return args.strip() if isinstance(args, str) else ""


def _hh_get_args(message):
    # Quoted arguments stay together (shlex), unbalanced quotes
    # fall back to a plain split.
    raw = _hh_get_args_raw(message)
    if not raw:
        return []
    import shlex
    try:
        parts = shlex.split(raw)
    except ValueError:
        parts = raw.split()
    return [item for item in parts if item]


def _hh_get_args_split_by(message, separator):
    raw = _hh_get_args_raw(message)
    if isinstance(separator, str):
        sections = raw.split(separator)
    else:
        sections = [raw]
        for sep in separator:
            sections = [part for section in sections
                        for part in section.split(sep)]
    return [part.strip() for part in sections if part.strip()]


def _hh_get_args_html(message):
    return _escape_html(_hh_get_args_raw(message))


def _hh_escape_non_html(text):
    """Strip every tag, then escape what is left (Hikka)."""
    return _escape_html(re.sub(r"<[^>]+>", "",
                               "" if text is None else str(text)))


def _hh_check_url(url):
    try:
        parsed = urlparse(str(url))
    except Exception:
        return False
    return bool(parsed.scheme and parsed.netloc)


def _hh_get_entity_url(entity, openmessage=False):
    if entity is None:
        return ""
    username = getattr(entity, "username", None)
    if username:
        return "tg://resolve?domain=%s" % username
    uid = entity if isinstance(entity, int) \
        else getattr(entity, "id", entity)
    if uid:
        return ("tg://openmessage?id=%s" % uid if openmessage
                else "tg://user?id=%s" % uid)
    return ""


def _hh_get_link(user):
    username = getattr(user, "username", None)
    if username:
        return "https://t.me/%s" % username
    uid = user if isinstance(user, int) else getattr(user, "id", user)
    return "tg://user?id=%s" % uid


def _hh_smart_split(text, entities=None, length=4096,
                    split_on=("\n", " "), min_length=1):
    """Generator splitting on newline/space boundaries. The old
    RCUB positional form smart_split(text, length) still works:
    an int second argument is the length, not entities."""
    if isinstance(entities, int) and not isinstance(entities, bool):
        length = entities
    del min_length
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


def _hh_placeholder_entry(value):
    if isinstance(value, dict):
        return value
    return {"module_name": None, "callback": value,
            "description": None}


def _hh_register_placeholder(placeholder, callback=None,
                             description=None, **kwargs):
    """utils.register_placeholder(name, callback, description):
    registry entry {module_name, callback, description}; also
    usable as a decorator register_placeholder(name)."""
    if callback is None:
        def decorator(func):
            _hh_register_placeholder(placeholder, func, description)
            return func
        return decorator
    owner = getattr(callback, "__self__", None)
    module_name = kwargs.get("module_name") \
        or getattr(owner, "_module_name", None) \
        or getattr(owner, "name", None) \
        or (type(owner).__name__ if owner is not None else None)
    _PLACEHOLDERS[str(placeholder)] = {
        "module_name": module_name,
        "callback": callback,
        "description": description,
    }
    return True


async def _hh_get_placeholders(data, custom_message=None):
    """async get_placeholders(data, custom_message): fill data
    with {placeholder} values the message actually references.
    With no message, fill every registered placeholder."""
    if not isinstance(data, dict):
        data = {}
    for placeholder, entry in list(_PLACEHOLDERS.items()):
        if custom_message is not None \
                and ("{%s}" % placeholder) not in str(custom_message):
            continue
        callback = _hh_placeholder_entry(entry)["callback"]
        try:
            value = callback(data)
        except TypeError:
            try:
                value = callback()
            except TypeError:
                continue
        value = await _maybe_await(value)
        data[placeholder] = str(value)
    return data


def _hh_unregister_placeholders(module_name=None, *args, **kwargs):
    removed = 0
    for name in list(_PLACEHOLDERS):
        entry = _hh_placeholder_entry(_PLACEHOLDERS[name])
        if module_name is None \
                or entry.get("module_name") == module_name \
                or name == module_name:
            del _PLACEHOLDERS[name]
            removed += 1
    return removed


def _hh_config_placeholders():
    if not _PLACEHOLDERS:
        return None
    return "\n".join(
        "{%s} - %s" % (
            name,
            _hh_placeholder_entry(entry).get("description")
            or "No docs")
        for name, entry in _PLACEHOLDERS.items())


def _hh_help_placeholders(module_name=None, module=None):
    prefix = "• "
    return [
        "%s {%s} - %s" % (
            prefix, name,
            _hh_placeholder_entry(entry).get("description")
            or "No docs")
        for name, entry in _PLACEHOLDERS.items()
        if module_name is None
        or _hh_placeholder_entry(entry).get("module_name")
        == module_name]


def _hh_get_placeholder(key, default=""):
    entry = _PLACEHOLDERS.get(key)
    if entry is None:
        return default
    callback = _hh_placeholder_entry(entry)["callback"]
    return callback if callback is not None else default


async def _hh_wait_for_content_channel(db, timeout=0):
    del timeout
    try:
        return db.get("heroku.forums", "channel_id", None)
    except Exception:
        return None


async def _hh_get_topic_id(db, topic_name):
    try:
        topics = db.get("heroku.forums", "topics", {}) or {}
    except Exception:
        return None
    if isinstance(topics, dict):
        if topic_name in topics:
            return topics[topic_name]
        for value in topics.values():
            if isinstance(value, dict) and topic_name in value:
                return value[topic_name]
    return None


def _hh_formatted_uptime():
    total = _utils_uptime()
    days, remainder = divmod(total, 86400)
    hours, remainder = divmod(remainder, 3600)
    minutes, seconds = divmod(remainder, 60)
    clock = "%d:%02d:%02d" % (hours, minutes, seconds)
    return "%d day(s), %s" % (days, clock) if days else clock


def _hh_get_cpu_usage():
    try:
        with open("/proc/loadavg", encoding="utf-8") as f:
            load = float(f.read().split()[0])
        cpus = os.cpu_count() or 1
        return "%.2f" % min(100.0, load / cpus * 100.0)
    except Exception:
        return "0.00"


def _hh_platform_name():
    import platform
    if "LAVHOST" in os.environ:
        return "lavHost %s" % os.environ["LAVHOST"]
    system = platform.system()
    if system == "Windows":
        return "Windows"
    if system == "Darwin":
        return "MacOS"
    if "DOCKER" in os.environ:
        return "Docker"
    return system or "VDS"


def _hh_git(args):
    try:
        import subprocess
        base = os.path.dirname(os.path.abspath(_DB_PATH))
        out = subprocess.run(
            ["git"] + args, cwd=base, capture_output=True,
            text=True, timeout=3)
        return out.stdout.strip() if out.returncode == 0 else ""
    except Exception:
        return ""


def _hh_get_git_hash():
    return _hh_git(["rev-parse", "HEAD"]) or False


_HH_ASCII_FACES = [
    "(•‿•)", "(◕‿◕)", "(¬‿¬)", "( ͡° ͜ʖ ͡°)", "¯\\_(ツ)_/¯",
    "(╯°□°）╯︵ ┻━┻", "(づ｡◕‿‿◕｡)づ", "(⌐■_■)", "ʕ•ᴥ•ʔ",
    "(☞ﾟヮﾟ)☞", "ᕙ(⇀‸↼‶)ᕗ", "(ง'̀-'́)ง",
]


class _AsciiFaces(list):
    """utils.ascii_faces: the face list; callable too, returning
    a random face like ascii_face() (both shapes appear in
    modules)."""

    def __call__(self):
        return random.choice(list(self))


def _hh_ascii_face():
    return random.choice(_HH_ASCII_FACES)


def _hh_chunks(lst, n):
    # Materialize once: the shim lambda re-listed the iterable
    # per slice, so generators produced empty chunks.
    items = list(lst)
    if not n or int(n) < 1:
        raise ValueError("chunk size must be positive")
    n = int(n)
    return [items[i:i + n] for i in range(0, len(items), n)]


def _hh_sanitise_text(text):
    if not text:
        return ""
    text = str(text).replace("\x00", "")
    text = re.sub(r"<tg-emoji[^>]*>(.*?)</tg-emoji>", r"\1",
                  text, flags=re.I | re.S)
    text = re.sub(r"</?emoji[^>]*>", "", text, flags=re.I)
    return text.strip()


def _hh_get_topic(message):
    reply = getattr(message, "reply_to", None)
    for value in (
            getattr(message, "reply_to_top_id", None),
            getattr(reply, "reply_to_top_id", None),
            getattr(message, "top_msg_id", None),
            getattr(message, "forum_topic", None),
            getattr(message, "topic_id", None),
            getattr(message, "reply_to_msg_id", None),
            getattr(reply, "reply_to_msg_id", None)):
        if value:
            return value
    form = getattr(message, "form", None)
    if isinstance(form, dict) and form.get("top_msg_id"):
        return form["top_msg_id"]
    return None


def _hh_get_message_link(message, chat=None):
    msg_id = getattr(message, "id", None) \
        or getattr(message, "message_id", None) or 0
    username = getattr(chat, "username", None) \
        or getattr(getattr(message, "chat", None), "username",
                   None) \
        or getattr(message, "chat_username", None)
    if username:
        return "https://t.me/%s/%s" % (username, msg_id)
    chat_id = getattr(message, "chat_id", None) or 0
    if isinstance(chat_id, int) and chat_id < -1000000000000:
        return "https://t.me/c/%s/%s" % (
            str(abs(chat_id))[3:], msg_id)
    return "tg://openmessage?user_id=%s&message_id=%s" % (
        chat_id, msg_id)


def _hh_get_entity_id(entity):
    if isinstance(entity, int):
        return entity
    if isinstance(entity, str):
        text = entity.strip().lstrip("@")
        return int(text) if text.lstrip("-").isdigit() else 0
    return getattr(entity, "id", 0) or 0


async def _hh_get_user(message):
    getter = getattr(message, "get_sender", None)
    if callable(getter):
        try:
            sender = await _maybe_await(getter())
            if sender is not None:
                return sender
        except Exception:
            pass
    return getattr(message, "sender", None)


async def _hh_get_target(message, args=None):
    """Original: reply sender first, then the first arg resolved
    via client.get_entity, else None (the shim returned the
    sender, breaking `if not target: return` guards)."""
    getter = getattr(message, "get_reply_message", None)
    if callable(getter):
        try:
            reply = await _maybe_await(getter())
        except Exception:
            reply = None
        if reply is not None:
            sender = await _hh_get_user(reply)
            if sender is not None:
                return sender
            sender_id = getattr(reply, "sender_id", None)
            if sender_id:
                return _entity_from_ref(sender_id)
    if args is None:
        args = _hh_get_args(message)
    if isinstance(args, str):
        args = args.split()
    if not args:
        return None
    token = str(args[0]).strip()
    client = getattr(message, "client", None) or _CLIENT
    get_entity = getattr(client, "get_entity", None)
    if callable(get_entity):
        try:
            entity = await _maybe_await(get_entity(token))
            if entity is not None:
                return entity
        except Exception:
            pass
    if token.lstrip("-").isdigit() or token.startswith("@"):
        return _entity_from_ref(token)
    return None


def _hh_get_kwargs():
    """Original returns the caller's locals (minus self), not
    just the parameter names."""
    frame = inspect.currentframe()
    try:
        caller = frame.f_back if frame is not None else None
        if caller is None:
            return {}
        return {key: value
                for key, value in caller.f_locals.items()
                if key != "self"}
    finally:
        del frame


def _hh_run_sync(func, *args, **kwargs):
    """Original returns a Future (run_in_executor), awaitable
    and .result()-able; the shim returned a coroutine."""
    try:
        loop = asyncio.get_running_loop()
    except RuntimeError:
        loop = asyncio.get_event_loop()
    if args or kwargs:
        import functools
        func = functools.partial(func, *args, **kwargs)
    return loop.run_in_executor(None, func)


async def _hh_answer(message, text="", **kwargs):
    """Hikka utils.answer: response= is a text alias,
    {placeholders} resolve, file= goes to answer_file,
    reply_markup= opens an inline form (edit when via bot)."""
    if "response" in kwargs and not text:
        text = kwargs.pop("response")
    else:
        kwargs.pop("response", None)
    text = "" if text is None else str(text)
    if "{" in text and _PLACEHOLDERS:
        try:
            values = await _hh_get_placeholders({}, text)
            for key, value in values.items():
                text = text.replace("{%s}" % key, value)
        except Exception:
            pass
    reply_markup = kwargs.pop("reply_markup", None)
    if reply_markup is None:
        reply_markup = kwargs.pop("buttons", None)
    else:
        kwargs.pop("buttons", None)
    parse_mode = kwargs.pop("parse_mode", "html")
    file = kwargs.pop("file", None)
    if file is not None:
        answer_file = _UTILS_ATTRS.get("answer_file")
        if answer_file is not None:
            return await answer_file(
                message, file, text, buttons=reply_markup,
                reply_markup=reply_markup, parse_mode=parse_mode,
                **kwargs)
    if reply_markup is not None:
        via_bot = getattr(message, "via_bot_id", None) or getattr(
            getattr(message, "message", None), "via_bot_id", None)
        if via_bot or isinstance(
                message, (InlineMessage, BotMessage)):
            edit = getattr(message, "edit", None)
            if callable(edit):
                return await edit(text, parse_mode=parse_mode,
                                  reply_markup=reply_markup,
                                  buttons=reply_markup, **kwargs)
        result = await _INLINE.form(
            text, message, _hh_prepare_buttons(reply_markup),
            parse_mode=parse_mode, **kwargs)
        if result:
            return result
        # Form refused (no chat): fall through to plain answer.
    answer = getattr(message, "answer", None)
    if callable(answer) and not isinstance(
            message, (InlineCall, BotInlineCall)):
        return await answer(text, parse_mode=parse_mode, **kwargs)
    edit = getattr(message, "edit", None)
    if callable(edit):
        return await edit(text, parse_mode=parse_mode, **kwargs)
    return None


def _hh_get_commit_url():
    commit = _hh_git(["rev-parse", "HEAD"])
    if not commit:
        return "Unknown"
    remote = _hh_git(["remote", "get-url", "origin"])
    if remote:
        url = remote[:-4] if remote.endswith(".git") else remote
        url = re.sub(r"^git@([^:]+):", r"https://\1/", url)
        if url.startswith("https://"):
            return "%s/commit/%s" % (url, commit)
    return "#%s" % commit[:7]


def _hh_get_git_status():
    if not _hh_git(["rev-parse", "--git-dir"]):
        return "Not a Git repo"
    porcelain = _hh_git(["status", "--porcelain"])
    if not porcelain:
        return "Clean"
    count = len([line for line in porcelain.splitlines()
                 if line.strip()])
    return "%s file(s) modified" % count


def _hh_is_up_to_date():
    status = _hh_git(["status", "-sb"])
    if not status:
        return True
    return "behind" not in status


def _hh_named_platform_emoji():
    name = _hh_platform_name()
    return {"Windows": "💻 ", "MacOS": "🍏 ",
            "Docker": "🐳 "}.get(name, "💎 ")


def _hh_get_disk_usage(path="."):
    try:
        import shutil
        usage = shutil.disk_usage(path)
        return round(usage.used / usage.total * 100, 2) \
            if usage.total else 0.0
    except Exception:
        return 0.0


def _hh_get_swap_usage():
    try:
        info = {}
        with open("/proc/meminfo", encoding="utf-8") as f:
            for line in f:
                key, _, rest = line.partition(":")
                info[key.strip()] = int(rest.split()[0])
        total = info.get("SwapTotal", 0)
        free = info.get("SwapFree", 0)
        return round((total - free) / total * 100, 2) \
            if total else 0.0
    except Exception:
        return 0.0


def _hh_get_ip_address():
    try:
        import socket
        sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        try:
            sock.connect(("8.8.8.8", 80))
            return sock.getsockname()[0]
        finally:
            sock.close()
    except Exception:
        return ""


def _hh_get_network_interfaces():
    try:
        import socket
        return {name: index for index, name
                in socket.if_nameindex()}
    except Exception:
        return {}


def _hh_is_serializable(value):
    try:
        json.dumps(value)
        return True
    except Exception:
        return False


def _hh_relocate_entities(entities, offset, text=None):
    result = []
    for entity in entities or []:
        if isinstance(entity, dict):
            entity = dict(entity)
            if isinstance(entity.get("offset"), (int, float)):
                entity["offset"] = entity["offset"] + offset
            result.append(entity)
        else:
            try:
                import copy as _copy
                entity = _copy.copy(entity)
                entity.offset = entity.offset + offset
            except Exception:
                pass
            result.append(entity)
    return result


def _hh_find_caller():
    frame = inspect.currentframe()
    try:
        caller = frame.f_back.f_back \
            if frame is not None and frame.f_back is not None \
            else None
        if caller is None:
            return None
        return types.SimpleNamespace(
            module=caller.f_globals.get("__name__"),
            function=caller.f_code.co_name,
            filename=caller.f_code.co_filename,
            lineno=caller.f_lineno)
    finally:
        del frame


def _hh_ensure_child_watcher():
    try:
        return asyncio.get_child_watcher()
    except Exception:
        return None


_HH_ATEXIT_HANDLERS = []


def _hh_atexit(func, *args, use_signal=None, **kwargs):
    """utils.atexit(func, use_signal=None, *args): register an
    exit/signal handler, tracked by owning module instance so
    unload can unregister it (a reloaded module must not fire
    the old instance's handler)."""
    if use_signal:
        import signal as _signal
        _signal.signal(
            use_signal, lambda *_: func(*args, **kwargs))
        return func
    import atexit as _atexit_mod
    import functools
    callback = functools.partial(func, *args, **kwargs)
    _atexit_mod.register(callback)
    owner = getattr(func, "__self__", None)
    if owner is not None:
        _HH_ATEXIT_HANDLERS.append((owner, callback))
    return func


def _hh_unregister_atexit(owner):
    import atexit as _atexit_mod
    removed = 0
    kept = []
    for entry_owner, callback in _HH_ATEXIT_HANDLERS:
        if entry_owner is owner:
            try:
                _atexit_mod.unregister(callback)
            except Exception:
                pass
            removed += 1
        else:
            kept.append((entry_owner, callback))
    _HH_ATEXIT_HANDLERS[:] = kept
    return removed


def _hh_merge(a, b, deep=True):
    """utils.merge(a, b, deep=True): merge a INTO b (mutates and
    returns b); a wins on conflicts, dicts merge recursively,
    lists union in order. The shim's shallow {**a, **b} had the
    winner backwards and dropped nested keys."""
    for key, a_value in dict(a).items():
        b_value = b.get(key)
        if key not in b:
            b[key] = a_value
        elif isinstance(a_value, dict) \
                and isinstance(b_value, dict) and deep:
            b[key] = _hh_merge(a_value, b_value, deep=deep)
        elif isinstance(a_value, list) \
                and isinstance(b_value, list):
            b[key] = list(dict.fromkeys(b_value + a_value))
        else:
            b[key] = a_value
    return b


def _hh_remove_html(text, escape=False, keep_emojis=False):
    raw = "" if text is None else str(text)
    if keep_emojis:
        cleaned = re.sub(
            r"</?(?!tg-emoji\b|emoji\b)[A-Za-z][^>]*>", "",
            raw, flags=re.IGNORECASE)
    else:
        cleaned = re.sub(r"<[^>]+>", "", raw)
    return _escape_html(cleaned) if escape else cleaned


def _hh_escape_quotes(text):
    return _escape_html("" if text is None else str(text)) \
        .replace('"', "&quot;").replace("'", "&#x27;")


def _hh_get_dir(mod=None):
    mod_file = getattr(mod, "__file__", None)
    if mod_file:
        return os.path.dirname(os.path.abspath(mod_file))
    return os.path.dirname(os.path.abspath(_DB_PATH))


def _hh_safe_getattr(obj, attr, default=None):
    try:
        return getattr(obj, attr, default)
    except Exception:
        return default


def _hh_normalize_prefixes(value):
    values = [value] if isinstance(value, str) else value or []
    return list(dict.fromkeys(
        p for p in values if isinstance(p, str) and p))


def _hh_format_prefixes(value):
    prefixes = _hh_normalize_prefixes(value)
    if not prefixes:
        return "."
    return prefixes[0] if len(prefixes) == 1 \
        else "[" + ", ".join(prefixes) + "]"


def _hh_get_prefix():
    try:
        prefixes = _DB.get("loader", "prefixes") \
            or _DB.get("rcub", "prefixes")
        if isinstance(prefixes, (list, tuple)) and prefixes:
            return str(prefixes[0])
        prefix = _DB.get("loader", "prefix")
        if prefix:
            return str(prefix)
    except Exception:
        pass
    return _PREFIX


def _hh_get_prefixes():
    try:
        prefixes = _DB.get("loader", "prefixes")
        if isinstance(prefixes, (list, tuple)) and prefixes:
            return [str(p) for p in prefixes]
    except Exception:
        pass
    return [_hh_get_prefix()]


def _hh_debug_placeholders(*args, **kwargs):
    return _hh_config_placeholders() or ""


def _hh_patch_utils_attrs():
    base = os.path.dirname(os.path.abspath(_DB_PATH))
    _UTILS_ATTRS.update({
        "get_args": _hh_get_args,
        "get_args_raw": _hh_get_args_raw,
        "get_args_split_by": _hh_get_args_split_by,
        "get_args_html": _hh_get_args_html,
        "escape_non_html": _hh_escape_non_html,
        "check_url": _hh_check_url,
        "is_url": _hh_check_url,
        "get_entity_url": _hh_get_entity_url,
        "get_link": _hh_get_link,
        "smart_split": _hh_smart_split,
        "register_placeholder": _hh_register_placeholder,
        "unregister_placeholders": _hh_unregister_placeholders,
        "unregister_placeholder": _hh_unregister_placeholders,
        "get_placeholders": _hh_get_placeholders,
        "get_placeholder": _hh_get_placeholder,
        "config_placeholders": _hh_config_placeholders,
        "help_placeholders": _hh_help_placeholders,
        "module_placeholders": _hh_help_placeholders,
        "wait_for_content_channel": _hh_wait_for_content_channel,
        "get_topic_id": _hh_get_topic_id,
        "formatted_uptime": _hh_formatted_uptime,
        "get_cpu_usage": _hh_get_cpu_usage,
        "get_platform_name": _hh_platform_name,
        "get_named_platform": _hh_platform_name,
        "get_platform_emoji": lambda: "🪐",
        "get_named_platform_emoji": _hh_named_platform_emoji,
        "get_git_hash": _hh_get_git_hash,
        "get_commit_url": _hh_get_commit_url,
        "get_git_status": _hh_get_git_status,
        "get_last_commit_message":
            lambda: _hh_git(["log", "-1", "--pretty=%s"]),
        "get_commit_count":
            lambda: int(_hh_git(["rev-list", "--count", "HEAD"])
                        or 0),
        "get_git_info": lambda: {
            "hash": _hh_get_git_hash(),
            "branch": _hh_git(["rev-parse", "--abbrev-ref",
                               "HEAD"]),
            "status": _hh_get_git_status(),
            "commit_url": _hh_get_commit_url()},
        "is_up_to_date": _hh_is_up_to_date,
        "BASEDIR": base,
        "USERS_DIR": base,
        "DOWNLOADS_DIR": os.path.join(base, "downloads"),
        # Surface that was missing or a silent stub:
        "import_lib": _import_lib,
        "answer": _hh_answer,
        "ascii_face": _hh_ascii_face,
        "ascii_faces": _AsciiFaces(_HH_ASCII_FACES),
        "chunks": _hh_chunks,
        "sanitise_text": _hh_sanitise_text,
        "sanitize_text": _hh_sanitise_text,
        "get_topic": _hh_get_topic,
        "get_message_link": _hh_get_message_link,
        "get_entity_id": _hh_get_entity_id,
        "get_user": _hh_get_user,
        "get_target": _hh_get_target,
        "get_kwargs": _hh_get_kwargs,
        "run_sync": _hh_run_sync,
        "get_disk_usage": _hh_get_disk_usage,
        "get_swap_usage": _hh_get_swap_usage,
        "get_ip_address": _hh_get_ip_address,
        "get_network_interfaces": _hh_get_network_interfaces,
        "is_serializable": _hh_is_serializable,
        "relocate_entities": _hh_relocate_entities,
        "find_caller": _hh_find_caller,
        "ensure_child_watcher": _hh_ensure_child_watcher,
        "atexit": _hh_atexit,
        "unregister_atexit": _hh_unregister_atexit,
        "merge": _hh_merge,
        "remove_html": _hh_remove_html,
        "escape_quotes": _hh_escape_quotes,
        "get_dir": _hh_get_dir,
        "safe_getattr": _hh_safe_getattr,
        "normalize_prefixes": _hh_normalize_prefixes,
        "format_prefixes": _hh_format_prefixes,
        "TAG_RE": re.compile(
            r"</?([a-zA-Z][a-zA-Z0-9\-]*)(?:\s[^<>]*)?>"),
        "TELEGRAM_HTML_TAGS": {
            "strong", "b", "em", "i", "tg-spoiler", "u", "del",
            "s", "blockquote", "code", "pre", "a", "tg-emoji",
            "emoji"},
        "get_prefix": _hh_get_prefix,
        "get_prefixes": _hh_get_prefixes,
        "debug_placeholders": _hh_debug_placeholders,
        # inline.utils names also ride _UTILS_ATTRS so the
        # relative `..inline.utils` module (registered by the
        # elys compat from _UTILS_ATTRS) carries them too.
        "InlineMarkupBuilder": _InlineMarkupBuilder,
        "VALID_BUTTON_STYLES": {"danger", "primary", "success"},
        "generate_markup": _hh_generate_markup,
        "process_buttons": _hh_process_buttons,
        "build_pagination": _INLINE.build_pagination,
        "check_inline_security": _INLINE.check_inline_security,
        # 2.4.26 audit: upstream utils defs that were missing.
        "set_avatar": _hh_set_avatar,
        "emoji_pattern": _HH_EMOJI_PATTERN,
        "FormattingEntity": _FormattingEntity,
        "fw_protect": _hh_fw_protect,
        "init_ts": int(time.time()),
        "logger": _HikkaLogger("utils"),
        "IS_DOCKER": "DOCKER" in os.environ,
        "IS_WINDOWS": sys.platform == "win32",
        "IS_MACOS": sys.platform == "darwin",
        "IS_WSL": "WSL_DISTRO_NAME" in os.environ,
        "IS_USERLAND": False,
        "IS_HIKKAHOST": False,
    })


