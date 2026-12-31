# Heroku compat: heroku.loader/utils/security/validators/types/inline.
#
# Audit: audit_full/10-heroku.md (+ 08-hikka-loader.md). In the
# original MCUB there is ONE compat layer: the canonical fake
# package is `heroku`, `hikka` is an alias of the same module
# objects. RCUB registers hikka first (compats/hikka/compat.py
# carries the shared implementation: config/validators facades,
# loader surface, utils semantics, allmodules, honest
# submodules), so here heroku.* aliases those SAME objects:
# sys.modules["heroku.loader"] is sys.modules["hikka.loader"],
# monkeypatching/identity behave like the original. Heroku-only
# names (HerokuReplyMarkup, heroku.libraries, main.heroku,
# log.HerokuException, ftg/tgcalls) are registered by the hikka
# compat under both tops.


def register_heroku_compat(shared):
    if "hikka.loader" not in sys.modules:
        # Standalone load without hikka first: fall back to the
        # shared registration, then alias below still applies
        # for whatever exists.
        _hh_patch_shared(shared)
        _register_top_package("heroku", shared)
        _hh_register_extra_submodules("heroku", shared)
        _hh_alias_ftg()
        _heroku_register_own_tree()
        return
    for name, module in list(sys.modules.items()):
        if name == "hikka" or name.startswith("hikka."):
            sys.modules["heroku" + name[len("hikka"):]] = module
    for key in list(shared):
        if key.startswith("hikka."):
            shared["heroku" + key[len("hikka"):]] = shared[key]
    package = sys.modules.get("heroku")
    if package is not None:
        for child in ("loader", "utils", "security", "validators",
                      "types", "inline", "translations", "main",
                      "version", "geek", "libraries", "log",
                      "strings", "compat"):
            module = sys.modules.get("heroku." + child)
            if module is not None:
                setattr(package, child, module)
    _heroku_register_own_tree()


# 2.4.26 audit: heroku-only tree that hikka does not have.
# heroku.utils is a package upstream (utils/args.py etc.), so
# `from heroku.utils.args import get_args` must resolve; each
# submodule carries the shared utils surface (superset of the
# upstream split, same objects). Internal-only modules
# (dispatcher/configurator/qr/_reference_finder/_types) are
# honest-missing instead of ModuleNotFoundError/stub inventions.
_HEROKU_UTILS_SUBMODULES = (
    "args", "entity", "git", "grep", "heroku", "messages",
    "network", "other", "placeholders", "platform", "rich")

_HEROKU_ALL_TAGS = [
    "no_commands", "only_commands", "out", "in", "only_messages",
    "editable", "no_media", "only_media", "only_photos",
    "only_videos", "only_audios", "only_docs", "only_stickers",
    "only_inline", "only_channels", "only_groups", "only_pm",
    "no_pm", "no_channels", "no_groups", "no_inline",
    "no_stickers", "no_docs", "no_audios", "no_videos",
    "no_photos", "no_forwards", "no_reply", "no_mention",
    "mention", "only_reply", "only_forwards", "startswith",
    "endswith", "contains", "regex", "filter", "from_id",
    "chat_id", "thumb_url", "alias", "aliases",
]


def _heroku_register_own_tree():
    for sub in _HEROKU_UTILS_SUBMODULES:
        _make_module("heroku.utils." + sub, **_UTILS_ATTRS)
    utils_mod = sys.modules.get("heroku.utils")
    if utils_mod is not None:
        for sub in _HEROKU_UTILS_SUBMODULES:
            setattr(utils_mod, sub,
                    sys.modules.get("heroku.utils." + sub))
    _make_module("heroku._event_filters",
                 ALL_TAGS=list(_HEROKU_ALL_TAGS))
    _heroku_finish_surface()
    for name in ("dispatcher", "configurator", "qr",
                 "_reference_finder", "_types"):
        _make_module("heroku." + name, honest=True)
    package = sys.modules.get("heroku")
    if package is not None:
        for child in ("_internal", "_local_storage", "tl_cache",
                      "web", "database", "pointers", "client",
                      "_event_filters"):
            module = sys.modules.get("heroku." + child)
            if module is not None:
                setattr(package, child, module)


# ---------------------------------------------------------------------------
# Completion pass: heroku-only surface upstream has and hikka does
# not. heroku.* aliases hikka.* objects for the shared tree, so
# heroku-only names go on shallow clones of the aliased modules
# (heroku._internal/main/log/tl_cache/loader): identity of the
# shared loader/utils/security/validators/types/inline tree is
# untouched, and hikka.* does not grow heroku-only names.
# ---------------------------------------------------------------------------

def _heroku_clone(name):
    """Shallow-clone sys.modules[name] under the same name so
    heroku-only attrs do not leak into the hikka alias."""
    mod = sys.modules.get(name)
    if mod is None:
        return None
    if getattr(mod, "_rcub_heroku_clone", False):
        return mod
    clone = types.ModuleType(name)
    clone.__dict__.update(vars(mod))
    clone._rcub_heroku_clone = True
    sys.modules[name] = clone
    parent_name, _, child = name.rpartition(".")
    parent = sys.modules.get(parent_name)
    if parent is not None:
        setattr(parent, child, clone)
    return clone


# --- _internal: client-id context + rich html + git helpers ----
_HEROKU_CLIENT_ID_CTX = contextvars.ContextVar(
    "heroku_client_id", default=None)


def _heroku_get_client_id():
    return _HEROKU_CLIENT_ID_CTX.get()


def _heroku_set_client_id(client_id):
    if isinstance(client_id, int):
        _HEROKU_CLIENT_ID_CTX.set(client_id)


def _heroku_resolve_client_id(instance, path):
    value = instance
    for attr in path.split("."):
        value = getattr(value, attr, None)
        if value is None:
            return None
    return value if isinstance(value, int) else None


@contextlib.contextmanager
def _heroku_client_id_override(client_id):
    token = _HEROKU_CLIENT_ID_CTX.set(client_id)
    try:
        yield
    finally:
        try:
            _HEROKU_CLIENT_ID_CTX.reset(token)
        except ValueError:
            pass


@contextlib.contextmanager
def _heroku_client_id_scope(client_id):
    if not isinstance(client_id, int):
        yield
        return
    with _heroku_client_id_override(client_id):
        yield


def _heroku_tag_client_id(path):
    def decorator(func):
        if asyncio.iscoroutinefunction(func):
            async def async_wrapper(self, *args, **kwargs):
                with _heroku_client_id_scope(
                        _heroku_resolve_client_id(self, path)):
                    return await func(self, *args, **kwargs)
            async_wrapper.__name__ = getattr(func, "__name__", "wrapper")
            return async_wrapper

        def wrapper(self, *args, **kwargs):
            with _heroku_client_id_scope(
                    _heroku_resolve_client_id(self, path)):
                return func(self, *args, **kwargs)
        wrapper.__name__ = getattr(func, "__name__", "wrapper")
        return wrapper
    return decorator


_EMOJI_OPEN_RE = re.compile(
    r"<emoji\s+document_id\s*=\s*[\"']?(\d+)[\"']?\s*>",
    re.IGNORECASE)


def _heroku_normalize_rich_html(html_text):
    if not isinstance(html_text, str):
        return html_text
    html_text = _EMOJI_OPEN_RE.sub(
        r'<tg-emoji emoji-id="\1">', html_text)
    return re.sub(r"</emoji\s*>", "</tg-emoji>", html_text,
                  flags=re.IGNORECASE)


def _heroku_auth_for_url(url, auth, trusted_url):
    """Upstream _internal.auth_for_url: credentials only for the
    exact trusted origin+path prefix."""
    from urllib.parse import unquote, urlsplit
    validate = globals().get("_hh_validate_url")
    if validate is None:
        return None
    target = validate(url)
    if not auth or not trusted_url:
        return None
    trusted = validate(trusted_url)
    if (target.hostname, target.port or 443) != (
            trusted.hostname, trusted.port or 443):
        return None
    path = unquote(target.path)
    root = unquote(trusted.path).rstrip("/") + "/"
    if (".." in path.split("/") or "%" in path or "\\" in path
            or not path.startswith(root)):
        return None
    return tuple(auth.split(":", 1))


class _HerokuRedactingFormatter:
    """_internal.RedactingFormatter: logging.Formatter that runs
    records through redact(). Built lazily on logging import."""

    def __new__(cls, *args, **kwargs):
        import logging as _logging
        redact = globals().get("_hh_redact") or (lambda t: t)

        class _Fmt(_logging.Formatter):
            def format(self, record):
                return redact(super().format(record))

        return _Fmt(*args, **kwargs)


class _HerokuPrivateRotatingFileHandler:
    """_internal.PrivateRotatingFileHandler: rotating handler
    that chmods the log file 0600."""

    def __new__(cls, filename, *args, **kwargs):
        from logging.handlers import RotatingFileHandler
        handler = RotatingFileHandler(filename, *args, **kwargs)
        try:
            os.chmod(filename, 0o600)
        except Exception:
            pass
        return handler


_HEROKU_BG_TASKS = set()


def _heroku_track_task(task):
    _HEROKU_BG_TASKS.add(task)
    task.add_done_callback(_HEROKU_BG_TASKS.discard)
    return task


def _heroku_install_task_tracking():
    """Wrap asyncio.create_task so background tasks are tracked
    (upstream _internal.install_task_tracking). Idempotent."""
    if getattr(asyncio, "_rcub_heroku_tracking", False):
        return
    orig = asyncio.create_task

    def create_task(coro, **kwargs):
        return _heroku_track_task(orig(coro, **kwargs))

    asyncio.create_task = create_task
    asyncio._rcub_heroku_tracking = True


def _heroku_git_honest(name):
    def _raise(*args, **kwargs):
        raise NotImplementedError(
            "heroku._internal.%s: git worktree management is "
            "owned by the RCUB kernel updater" % name)
    _raise.__name__ = name
    return _raise


def _heroku_get_branch_name(repo_path):
    try:
        with open(os.path.join(repo_path, ".git", "HEAD")) as fh:
            head = fh.read().strip()
        if head.startswith("ref: refs/heads/"):
            return head[len("ref: refs/heads/"):]
    except Exception:
        pass
    return None


# --- _event_filters.find_failed_tag ----------------------------
def _heroku_find_failed_tag(m, func, *, mime_type, get_chat_id):
    """First watcher tag that rejects message `m`, else None.
    Mirrors upstream reverse_mapping semantics for the tags
    RCUB knows; unknown tags never fail the message."""
    tags = getattr(func, "__watcher_tags__", None) or {}
    if not isinstance(tags, dict):
        return None

    def _mime():
        try:
            return mime_type(m) or ""
        except Exception:
            return ""

    checks = {
        "out": lambda: getattr(m, "out", True),
        "in": lambda: not getattr(m, "out", True),
        "only_messages": lambda: bool(getattr(m, "message", True)),
        "editable": lambda: (
            not getattr(m, "out", False)
            and not getattr(m, "fwd_from", False)
            and not getattr(m, "sticker", False)
            and not getattr(m, "via_bot_id", False)),
        "no_media": lambda: not getattr(m, "media", False),
        "only_media": lambda: bool(getattr(m, "media", False)),
        "only_photos": lambda: _mime().startswith("image/"),
        "only_videos": lambda: _mime().startswith("video/"),
        "only_audios": lambda: _mime().startswith("audio/"),
        "only_stickers": lambda: bool(getattr(m, "sticker", False)),
        "only_docs": lambda: bool(getattr(m, "document", False)),
        "only_inline": lambda: bool(getattr(m, "via_bot_id", False)),
        "no_inline": lambda: not getattr(m, "via_bot_id", False),
        "only_channels": lambda: bool(getattr(m, "is_channel", False)),
        "only_groups": lambda: bool(getattr(m, "is_group", False)),
        "only_pm": lambda: bool(getattr(m, "is_private", False)),
        "no_pm": lambda: not getattr(m, "is_private", False),
        "no_channels": lambda: not getattr(m, "is_channel", False),
        "no_groups": lambda: not getattr(m, "is_group", False),
        "only_forwards": lambda: bool(getattr(m, "fwd_from", False)),
        "no_forwards": lambda: not getattr(m, "fwd_from", False),
        "only_reply": lambda: bool(
            getattr(m, "reply_to_msg_id", None)
            or getattr(m, "is_reply", False)),
        "no_reply": lambda: not (
            getattr(m, "reply_to_msg_id", None)
            or getattr(m, "is_reply", False)),
    }
    for tag, wanted in tags.items():
        check = checks.get(tag)
        if check is None or not wanted:
            continue
        try:
            if not check():
                return tag
        except Exception:
            continue
    return None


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


# --- utils submodule specifics ---------------------------------
def _heroku_normalize_prefixes(value):
    if value is None:
        return ["."]
    if isinstance(value, str):
        return [value] if value else ["."]
    out = [str(v) for v in value if str(v)]
    return out or ["."]


def _heroku_format_prefixes(value):
    return " ".join("`%s`" % p
                    for p in _heroku_normalize_prefixes(value))


def _heroku_match_prefix(text, prefixes, translation=None):
    for prefix in sorted(_heroku_normalize_prefixes(prefixes),
                         key=len, reverse=True):
        if text.startswith(prefix):
            return prefix
    return None


def _heroku_user_prefixes(db, namespace, user_id=None, self_id=None):
    try:
        value = db.get(namespace, "prefixes", None)
    except Exception:
        value = None
    return _heroku_normalize_prefixes(value)


_TELEGRAM_HTML_TAGS = {
    "b", "strong", "i", "em", "u", "ins", "s", "strike", "del",
    "code", "pre", "a", "tg-emoji", "tg-spoiler", "blockquote",
    "span",
}
_TAG_RE = re.compile(r"</?([a-zA-Z][a-zA-Z0-9\-]*)(?:\s[^<>]*)?>")


def _heroku_is_private_asset_channel(entity):
    return bool(getattr(entity, "megagroup", False)
                and not getattr(entity, "username", None))


class _LazyPlaceholderData(dict):
    """utils.placeholders.LazyPlaceholderData: dict whose values
    may be callables resolved on access."""

    def __getitem__(self, key):
        value = super().__getitem__(key)
        return value() if callable(value) else value

    def get(self, key, default=None):
        try:
            return self[key]
        except KeyError:
            return default


def _heroku_answer_with_media_fallback(*args, **kwargs):
    raise NotImplementedError(
        "heroku.utils.messages.answer_with_media_fallback: use "
        "utils.answer with media= in RCUB")


def _heroku_filter_rich_lines(lines, *args, **kwargs):
    return [line for line in lines if str(line).strip()]


def _heroku_install_rich_message_support(*args, **kwargs):
    return False


def _heroku_copy_tl(o, **kwargs):
    import copy as _copy
    clone = _copy.copy(o)
    for key, value in kwargs.items():
        setattr(clone, key, value)
    return clone


def _heroku_allowed_ids(*args, **kwargs):
    return []


def _heroku_finish_surface():
    internal = _heroku_clone("heroku._internal")
    if internal is not None:
        internal.client_id_ctx = _HEROKU_CLIENT_ID_CTX
        internal.get_client_id = _heroku_get_client_id
        internal.set_client_id = _heroku_set_client_id
        internal.resolve_client_id = _heroku_resolve_client_id
        internal.client_id_override = _heroku_client_id_override
        internal.client_id_scope = _heroku_client_id_scope
        internal.tag_client_id = _heroku_tag_client_id
        internal.normalize_rich_html = _heroku_normalize_rich_html
        internal.auth_for_url = _heroku_auth_for_url
        internal.RedactingFormatter = _HerokuRedactingFormatter
        internal.PrivateRotatingFileHandler = \
            _HerokuPrivateRotatingFileHandler
        internal.install_task_tracking = \
            _heroku_install_task_tracking
        internal.get_branch_name = _heroku_get_branch_name
        for _name in ("check_commit_ancestor", "reset_to_master",
                      "restore_worktree"):
            setattr(internal, _name, _heroku_git_honest(_name))
    filters_mod = sys.modules.get("heroku._event_filters")
    if filters_mod is not None:
        filters_mod.find_failed_tag = _heroku_find_failed_tag
    # inline.tl was honest-missing; register the real surface.
    _make_module("heroku.inline.tl",
                 TelethonBot=_HerokuTelethonBot,
                 make_button=_heroku_make_button,
                 web_document=_heroku_web_document,
                 logger=globals().get("_HikkaLogger", lambda n: None)(
                     "inline.tl"))
    # loader stays the SAME object as hikka.loader (identity
    # parity); native/patched_import are heroku upstream names
    # added to the shared module.
    loader_mod = sys.modules.get("heroku.loader")
    if loader_mod is not None and not hasattr(
            loader_mod, "patched_import"):
        import builtins as _builtins
        _native = _builtins.__import__

        def _patched_import(name, *args, **kwargs):
            if name.startswith("hikkatl"):
                name = "herokutl" + name[len("hikkatl"):]
            elif name.startswith("hikka."):
                name = "heroku" + name[len("hikka"):]
            elif name == "hikka":
                name = "heroku"
            return _native(name, *args, **kwargs)

        loader_mod.native_import = _native
        loader_mod.patched_import = _patched_import
    main_mod = _heroku_clone("heroku.main")
    if main_mod is not None:
        if not hasattr(main_mod, "SESSION_LOST_ERRORS"):
            main_mod.SESSION_LOST_ERRORS = ()
        if not hasattr(main_mod, "generate_random_system_version"):
            def _gen_sys_version():
                return "%d.%d.%d.%d" % (
                    random.randint(6, 11), random.randint(0, 3),
                    random.randint(0, 9), random.randint(1000, 9999))
            main_mod.generate_random_system_version = _gen_sys_version
        if not hasattr(main_mod, "raise_auth"):
            def _raise_auth():
                raise _InteractiveAuthRequired()
            main_mod.raise_auth = _raise_auth
        if not hasattr(main_mod, "run_config"):
            def _run_config():
                raise NotImplementedError(
                    "heroku.main.run_config: configurator is "
                    "owned by the RCUB kernel")
            main_mod.run_config = _run_config
    log_mod = _heroku_clone("heroku.log")
    if log_mod is not None:
        if not hasattr(log_mod, "rotating_handler"):
            log_mod.rotating_handler = None
        if not hasattr(log_mod, "check_branch"):
            async def _check_branch(*args, **kwargs):
                return None
            log_mod.check_branch = _check_branch
    tl_mod = _heroku_clone("heroku.tl_cache")
    if tl_mod is not None:
        if not hasattr(tl_mod, "hashable"):
            tl_mod.hashable = globals().get("_hh_hashable")
        if not hasattr(tl_mod, "logger"):
            tl_mod.logger = globals().get(
                "_HikkaLogger", lambda n: None)("tl_cache")
        if not hasattr(tl_mod, "HerokuMessagePacker"):
            tl_mod.HerokuMessagePacker = globals().get(
                "SafeClientProxy")
    # utils submodule specifics on top of the shared surface.
    def _sub(name, **attrs):
        mod = sys.modules.get("heroku.utils." + name)
        if mod is None:
            return
        for key, value in attrs.items():
            if not hasattr(mod, key):
                setattr(mod, key, value)
        if not hasattr(mod, "parser"):
            mod.parser = "html"

    _sub("args", normalize_prefixes=_heroku_normalize_prefixes,
         format_prefixes=_heroku_format_prefixes,
         match_prefix=_heroku_match_prefix,
         user_prefixes=_heroku_user_prefixes)
    _sub("entity", TAG_RE=_TAG_RE,
         TELEGRAM_HTML_TAGS=set(_TELEGRAM_HTML_TAGS),
         is_private_asset_channel=_heroku_is_private_asset_channel)
    _sub("other", ALLOWED_IDS_CHANNEL="heroku_white",
         ALLOWED_IDS_MESSAGE=4, allowed_ids=_heroku_allowed_ids,
         _copy_tl=_heroku_copy_tl,
         custom_placeholders={})
    _sub("placeholders", LazyPlaceholderData=_LazyPlaceholderData,
         custom_placeholders={})
    _sub("messages",
         answer_with_media_fallback=_heroku_answer_with_media_fallback)
    _sub("grep", filter_rich_lines=_heroku_filter_rich_lines)
    _sub("rich",
         install_rich_message_support=_heroku_install_rich_message_support)
    _sub("heroku", version=_VERSION)
    for _name in _HEROKU_UTILS_SUBMODULES:
        _sub(_name)
    # validators module-level names (same fix as hikka; heroku
    # aliases the module, but set explicitly in case of clones).
    validators_mod = sys.modules.get("heroku.validators")
    if validators_mod is not None:
        if not hasattr(validators_mod, "ALLOWED_EMOJIS"):
            validators_mod.ALLOWED_EMOJIS = set()
        if not hasattr(validators_mod, "ConfigAllowedTypes"):
            validators_mod.ConfigAllowedTypes = (
                tuple, list, str, int, bool, type(None))
        if not hasattr(validators_mod, "LocalizedText"):
            validators_mod.LocalizedText = globals().get(
                "_LocalizedText")
    # inline form/gallery/token names heroku shares with hikka.
    form_mod = sys.modules.get("heroku.inline.form")
    if form_mod is not None:
        if not hasattr(form_mod, "Placeholder"):
            form_mod.Placeholder = globals().get("_FormPlaceholder")
        if not hasattr(form_mod, "VERIFICATION_EMOJIES"):
            form_mod.VERIFICATION_EMOJIES = list(
                globals().get("_VERIFICATION_EMOJIES", []))
    gallery_mod = sys.modules.get("heroku.inline.gallery")
    if gallery_mod is not None and not hasattr(
            gallery_mod, "ListGalleryHelper"):
        gallery_mod.ListGalleryHelper = globals().get(
            "_ListGalleryHelper")
    token_mod = sys.modules.get("heroku.inline.token_obtainment")
    if token_mod is not None and not hasattr(
            token_mod, "BOT_BASE_PATTERN"):
        token_mod.BOT_BASE_PATTERN = re.compile(
            r"@(\w+bot)\b", re.IGNORECASE)
    for _name in ("heroku.inline.core", "heroku.inline.types",
                  "heroku.translations", "heroku.types"):
        mod = sys.modules.get(_name)
        if mod is None:
            continue
        if _name.endswith("translations") and not hasattr(mod, "yaml"):
            try:
                import yaml as _yaml
                mod.yaml = _yaml
            except Exception:
                pass
        if _name.endswith("types"):
            if not hasattr(mod, "wrap"):
                mod.wrap = globals().get("_hh_types_wrap")
            if not hasattr(mod, "syncwrap"):
                mod.syncwrap = globals().get("_hh_types_syncwrap")
        if not hasattr(mod, "logger"):
            mod.logger = globals().get(
                "_HikkaLogger", lambda n: None)(_name)
