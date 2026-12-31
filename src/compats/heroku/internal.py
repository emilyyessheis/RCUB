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


