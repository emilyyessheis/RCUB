# Ataraxia utils helpers: deprecated/duration/network/entity/platform/git.

def _deprecated_decorator(name):
    def decorator(func):
        logging.getLogger("ataraxia.security").debug(
            "Using deprecated decorator `%s`, which will have no "
            "effect", name)
        return func

    return decorator


def _duration(seconds):
    seconds = int(seconds or 0)
    days, seconds = divmod(seconds, 86400)
    hours, seconds = divmod(seconds, 3600)
    minutes, seconds = divmod(seconds, 60)
    parts = []
    if days:
        parts.append("%dd" % days)
    if hours:
        parts.append("%dh" % hours)
    if minutes:
        parts.append("%dm" % minutes)
    if seconds or not parts:
        parts.append("%ds" % seconds)
    return " ".join(parts)


def _network_attrs():
    """ataraxia.utils.network fetch_bytes/fetch_text over urllib
    with a size cap (upstream ResponseTooLargeError)."""
    class ResponseTooLargeError(Exception):
        pass

    def _fetch(url, limit, timeout, headers):
        import urllib.request
        request = urllib.request.Request(
            str(url), headers=headers or {"User-Agent": "RCUB"})
        with urllib.request.urlopen(request,
                                    timeout=timeout) as response:
            data = response.read(limit + 1)
        if len(data) > limit:
            raise ResponseTooLargeError(
                "response from %s exceeds %d bytes" % (url, limit))
        return data

    async def fetch_bytes(url, limit=10 * 1024 * 1024, timeout=30,
                          headers=None, **kwargs):
        return await asyncio.to_thread(
            _fetch, url, limit, timeout, headers)

    async def fetch_text(url, limit=10 * 1024 * 1024, timeout=30,
                         headers=None, encoding="utf-8", **kwargs):
        data = await fetch_bytes(url, limit, timeout, headers)
        return data.decode(encoding, "replace")

    return {"fetch_bytes": fetch_bytes, "fetch_text": fetch_text,
            "ResponseTooLargeError": ResponseTooLargeError}


def _entity_extra_attrs():
    async def bot_is_admin(client, chat_id, **kwargs):
        try:
            perms = await _CLIENT.get_permissions(
                chat_id, _INLINE.bot_id)
        except Exception:
            return False
        return bool(getattr(perms, "is_admin", None)
                    or getattr(perms, "admin", None)
                    or getattr(perms, "status", "") in (
                        "administrator", "creator"))

    async def wait_for_content_channel(db=None, timeout=30,
                                       **kwargs):
        deadline = time.time() + timeout
        while time.time() < deadline:
            channel_id = _DB.get(
                "ataraxia.forums", "channel_id", None) or _DB.get(
                    "elys.forums", "channel_id", None)
            if channel_id:
                return channel_id
            await asyncio.sleep(0.5)
        return None

    async def set_avatar(client, photo, **kwargs):
        raise NotImplementedError(
            "utils.set_avatar is not implemented in RCUB compat "
            "(no profile-photo RPC)")

    return {"bot_is_admin": bot_is_admin,
            "wait_for_content_channel": wait_for_content_channel,
            "set_avatar": set_avatar}


def _platform_extra_attrs():
    def env_flag(name, default=False):
        value = os.environ.get(str(name))
        if value is None:
            return default
        return value.strip().lower() in ("1", "true", "yes", "on")

    return {"env_flag": env_flag,
            "can_add_account": lambda *a, **k: False,
            "IS_DOCKER": os.path.exists("/.dockerenv")}


def _git_extra_attrs():
    async def is_up_to_date(*args, **kwargs):
        return True

    return {"get_branch": lambda: "main",
            "forget_up_to_date": lambda: None,
            "is_up_to_date_async": is_up_to_date}
