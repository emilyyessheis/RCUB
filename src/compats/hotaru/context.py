def _coerce_downloaded(result: Any, fallback_path: str | None = None):
    """download_media result -> (bytes|None, why-not description).

    Telethon shape: bytes for download_media(bytes), a str path for
    download_media(path)/download_media(), None when there is no
    media. The RCUB RPC can also hand back a dict (data_b64/path).
    An empty bytes/str-path file is a failed download, not data:
    it used to flow into parse_classic_manifest and surface as the
    misleading «Манифест: пустой модуль» for a perfectly good .hmod.
    """
    if isinstance(result, (bytes, bytearray, memoryview)):
        data = bytes(result)
        return (data, "") if data else (None, "вернул 0 байт")
    if isinstance(result, dict):
        if result.get("data_b64") is not None:
            try:
                data = base64.b64decode(result["data_b64"])
            except Exception as exc:
                return None, f"data_b64 не декодируется: {exc}"
            return (data, "") if data else (None, "data_b64 пустой (0 байт)")
        for key in ("path", "file_path", "file"):
            if result.get(key):
                return _coerce_downloaded(str(result[key]), fallback_path)
        return None, "вернул dict без data_b64/path"
    if isinstance(result, (str, os.PathLike)):
        path = Path(result)
        try:
            if path.is_file():
                data = path.read_bytes()
                return (data, "") if data else (
                    None, f"файл {path} пустой (0 байт)")
        except Exception as exc:
            return None, f"не прочитался {path}: {exc}"
        return None, f"вернул путь {path}, но файла там нет"
    if result is None and fallback_path:
        # Downloader wrote the file but reported None: the file on
        # disk is the data, if it is really there and non-empty.
        return _coerce_downloaded(fallback_path)
    if result is None:
        return None, "вернул None"
    return None, f"вернул {type(result).__name__}, не bytes и не путь"


async def _download_message_bytes(message: Any, file_name: str = "",
                                  expected_size: int = 0,
                                  strict_size: bool = False) -> bytes:
    """Download a reply document reliably, or raise honestly.

    Attempts, in order: download_media(bytes); download_media(str
    unique-temp-path) and read the file; download_media() and read
    the returned path. Empty/truncated results fall through to the
    next attempt instead of reaching the manifest parser. With
    strict_size (documents, where size is exact) a size mismatch is
    a failed attempt too. Raises RuntimeError listing every attempt
    when nothing produced the file.
    """
    try:
        expected = int(expected_size or 0)
    except (TypeError, ValueError):
        expected = 0
    attempts: list[str] = []

    def _accept(data: bytes | None, why: str, label: str):
        if data:
            if strict_size and expected and len(data) != expected:
                attempts.append(
                    f"{label}: получено {len(data)} байт, "
                    f"ожидалось {expected}")
                return None
            return data
        attempts.append(f"{label}: {why or 'пустой результат'}")
        return None

    try:
        data, why = _coerce_downloaded(
            await message.download_media(bytes))
    except Exception as exc:
        data, why = None, f"{type(exc).__name__}: {exc}"
    got = _accept(data, why, "download_media(bytes)")
    if got is not None:
        return got

    suffix = Path(str(file_name or "")).suffix
    if not re.fullmatch(r"\.[A-Za-z0-9]{1,16}", suffix or ""):
        suffix = ".bin"
    fd, tmp_name = tempfile.mkstemp(prefix="rcub-hotaru-", suffix=suffix)
    os.close(fd)
    try:
        # Remove the placeholder: a file appearing at tmp_name then
        # proves the downloader really wrote it.
        os.unlink(tmp_name)
        try:
            data, why = _coerce_downloaded(
                await message.download_media(str(tmp_name)), tmp_name)
        except Exception as exc:
            data, why = _coerce_downloaded(None, tmp_name)
            if not data:
                why = f"{type(exc).__name__}: {exc}"
        got = _accept(data, why, "download_media(path)")
        if got is not None:
            return got
    finally:
        try:
            os.unlink(tmp_name)
        except OSError:
            pass

    try:
        data, why = _coerce_downloaded(await message.download_media())
    except Exception as exc:
        data, why = None, f"{type(exc).__name__}: {exc}"
    got = _accept(data, why, "download_media()")
    if got is not None:
        return got

    name = f" {file_name}" if file_name else ""
    size_note = f", размер в сообщении {expected} байт" if expected else ""
    raise RuntimeError(
        f"не удалось скачать файл{name} из реплая{size_note}: "
        + "; ".join(attempts))


class Attachment:
    """ctx.attachment: media of the command message or its reply."""
    def __init__(self, message, is_reply=False):
        self.message = message
        self.event = message
        self.is_reply = is_reply
        self.media = getattr(message, "media", None)
        f = getattr(message, "file", None)
        self.file = f
        self.name = getattr(f, "name", None) or getattr(message, "file_name", None)
        self.file_name = self.name
        self.mime_type = getattr(f, "mime_type", None)
        self.size = getattr(f, "size", None)
        self.ext = getattr(f, "ext", None) or (
            "." + self.name.rsplit(".", 1)[-1] if self.name and "." in self.name else None)
        self.id = getattr(message, "id", None)
        self.message_id = self.id
        self.media_id = getattr(self.media, "id", None)
        self.chat_id = getattr(message, "chat_id", None)
        self.caption = getattr(message, "raw_text", None) or ""
        self.grouped_id = getattr(message, "grouped_id", None)
        self.kind = getattr(self.media, "kind", None) or (
            "photo" if getattr(message, "photo", None) else
            "video_note" if getattr(message, "video_note", None) else
            "video" if getattr(message, "video", None) else
            "audio" if getattr(message, "audio", None) else
            "voice" if getattr(message, "voice", None) else
            "sticker" if getattr(message, "sticker", None) else
            "animation" if getattr(message, "animation", None) else
            "document" if getattr(message, "document", None) else "media")
        self.downloadable = self.kind not in (
            "webpage", "poll", "geo", "contact", "dice", "venue")
        for attr in ("width", "height", "duration"):
            setattr(self, attr, getattr(f, attr, None))
    def __bool__(self):
        return self.media is not None
    def get(self, key, default=None):
        return getattr(self, key, default)
    __getitem__ = get
    async def download(self, file=None):
        return await self.message.download_media(file)
    async def read(self):
        return await _download_message_bytes(
            self.message, self.name or "", self.size or 0)
    bytes = read


async def _resolve_attachment(event):
    att, _reply_att, _reply = await _resolve_attachments(event)
    return att


async def _resolve_attachments(event):
    """(attachment, reply_attachment, reply_message): attachment is
    the command message's own media, else the reply's (Hotaru);
    reply_attachment is always the reply's media or None."""
    if event is None:
        return None, None, None
    own = Attachment(event, is_reply=False) \
        if getattr(event, "media", None) else None
    if own is not None and not own.downloadable:
        own = None
    reply = None
    if getattr(event, "is_reply", False) or getattr(
            event, "reply_to_msg_id", None):
        try:
            reply = await event.get_reply_message()
        except Exception:
            reply = None
    reply_att = Attachment(reply, is_reply=True) \
        if reply is not None and getattr(reply, "media", None) else None
    return own or reply_att, reply_att, reply


class _Files:
    def __init__(self, ctx):
        self._ctx = ctx
    def _path(self, name):
        base = self._ctx.files_dir  # raises without files cap
        target = (base / str(name)).resolve()
        if base.resolve() not in target.parents and target != base.resolve():
            raise PermissionError("path outside module files")
        return target
    async def write(self, name, data):
        path = self._path(name); path.parent.mkdir(parents=True, exist_ok=True)
        if isinstance(data, str): data = data.encode()
        path.write_bytes(data); return str(path)
    async def read(self, name):
        return self._path(name).read_bytes()
    async def list(self):
        base = self._ctx.files_dir
        return [str(x.relative_to(base)) for x in base.rglob("*") if x.is_file()]
    async def delete(self, name):
        self._path(name).unlink(missing_ok=True)
    def path(self, name=""):
        return self._path(name) if name else self._ctx.files_dir
    def exists(self, name):
        return self._path(name).exists()
    async def stat(self, name):
        st = self._path(name).stat()
        return {"size": st.st_size, "mtime": st.st_mtime}
    async def mkdir(self, name):
        self._path(name).mkdir(parents=True, exist_ok=True)
        return str(self._path(name))
    async def append(self, name, data):
        path = self._path(name); path.parent.mkdir(parents=True, exist_ok=True)
        if isinstance(data, str): data = data.encode()
        with path.open("ab") as fh: fh.write(data)
        return str(path)


# ------------------------------------------------------------ SSRF guard
# Every outbound fetch (module ctx.net, .ld package URL, fixed GitHub
# checks) resolves through _PinnedResolver: the resolver itself
# rejects private/loopback/link-local/reserved answers, and aiohttp
# connects to exactly the addresses the resolver returned, so a
# redirect or a second DNS answer (rebinding) cannot swap in a LAN
# address. Owner escape hatch mirrors the Rust side:
# RCUB_ALLOW_PRIVATE_FETCH=1.

def _ip_is_public(text):
    import ipaddress
    try:
        ip = ipaddress.ip_address(str(text).split("%")[0])
    except ValueError:
        return False
    if isinstance(ip, ipaddress.IPv6Address) and ip.ipv4_mapped is not None:
        ip = ip.ipv4_mapped
    if isinstance(ip, ipaddress.IPv4Address) and ip in \
            ipaddress.ip_network("198.18.0.0/15"):
        return True  # fake-IP VPN DNS synthetic address, not a LAN host
    if (ip.is_private or ip.is_loopback or ip.is_link_local
            or ip.is_multicast or ip.is_reserved or ip.is_unspecified):
        return False
    # Ranges ipaddress flags inconsistently across versions:
    nets = ("100.64.0.0/10", "192.0.0.0/24", "192.0.2.0/24",
            "198.51.100.0/24", "203.0.113.0/24",  # 198.18/15 = fake-IP VPN DNS, allowed
            "2001:db8::/32", "64:ff9b::/96", "2001::/32", "2002::/16")
    return not any(ip in ipaddress.ip_network(n) for n in nets
                   if ip.version == ipaddress.ip_network(n).version)


def _allow_private_fetch():
    return os.environ.get("RCUB_ALLOW_PRIVATE_FETCH") in ("1", "true")


def _validate_fetch_url(url, allow_http=False):
    """Scheme/credentials/host-shape check; DNS is enforced by the
    pinned resolver at connect time (and on every redirect hop)."""
    from urllib.parse import urlparse
    parsed = urlparse(str(url).strip())
    schemes = ("https", "http") if allow_http else ("https",)
    if parsed.scheme not in schemes or not parsed.hostname:
        raise ValueError("URL must be %s" % "/".join(schemes))
    if parsed.username or parsed.password:
        raise ValueError("URL must not carry credentials")
    host = parsed.hostname.rstrip(".").lower()
    if host == "localhost" or host.endswith(
            (".localhost", ".local", ".internal", ".home.arpa")):
        raise ValueError("local host is not allowed: %s" % host)
    import ipaddress
    try:
        ip = ipaddress.ip_address(host)
    except ValueError:
        ip = None
    if ip is not None and not _allow_private_fetch() \
            and not _ip_is_public(host):
        raise ValueError("non-public address is not allowed: %s" % host)
    return parsed


def _pinned_session(aiohttp, timeout):
    import socket

    class _PinnedResolver(aiohttp.abc.AbstractResolver):
        async def resolve(self, host, port=0, family=socket.AF_INET):
            loop = asyncio.get_running_loop()
            infos = await loop.getaddrinfo(
                host, port, family=family, type=socket.SOCK_STREAM)
            out = []
            seen = set()
            for fam, _type, proto, _canon, sockaddr in infos:
                ip = sockaddr[0]
                if not _allow_private_fetch() and not _ip_is_public(ip):
                    raise ValueError(
                        "host %s resolves to non-public address %s; "
                        "blocked (SSRF guard)" % (host, ip))
                if (fam, ip) in seen:
                    continue
                seen.add((fam, ip))
                out.append({
                    "hostname": host, "host": ip, "port": sockaddr[1],
                    "family": fam, "proto": proto, "flags": 0,
                })
            if not out:
                raise ValueError("DNS lookup for %s returned nothing" % host)
            return out

        async def close(self):
            return None

    connector = aiohttp.TCPConnector(resolver=_PinnedResolver())
    return aiohttp.ClientSession(
        connector=connector,
        timeout=aiohttp.ClientTimeout(total=timeout))


class _Net:
    """ctx.net: callable (SamFiles: await ctx.net(url, headers=,
    timeout=, binary=True, max_bytes=) -> {status, body(b64 if
    binary else text), text, headers, truncated}) and
    fetch/get/post/put/delete/head with the same dict."""
    def __init__(self, ctx):
        self._ctx = ctx
    async def fetch(self, url, method="GET", **kw):
        if "net" not in self._ctx.capabilities:
            raise PermissionError("нужна capability net")
        aiohttp = _get_aiohttp()
        if aiohttp is None:
            raise RuntimeError("aiohttp не установлен")
        _validate_fetch_url(url, allow_http=True)
        timeout = float(kw.pop("timeout", 30) or 30)
        max_bytes = kw.pop("max_bytes", None)
        binary = bool(kw.pop("binary", False))
        body_file = kw.pop("body_file", None)
        kw.pop("connector", None)
        if body_file is not None:
            kw["data"] = Path(str(body_file)).read_bytes()
        elif "body" in kw:
            body = kw.pop("body")
            kw["data"] = body.encode() if isinstance(body, str) else body
        limit = int(max_bytes) if max_bytes else 32 * 1024 * 1024
        async with _pinned_session(aiohttp, timeout) as s:
            async with s.request(method, url, **kw) as r:
                chunks, total, truncated = [], 0, False
                async for chunk in r.content.iter_chunked(262144):
                    if total + len(chunk) > limit:
                        chunks.append(chunk[:limit - total])
                        total = limit
                        truncated = True
                        break
                    chunks.append(chunk)
                    total += len(chunk)
                raw = b"".join(chunks)
                text = raw.decode("utf-8", "replace")
                out = {"status": r.status, "text": text,
                       "body": base64.b64encode(raw).decode()
                       if binary else text,
                       "body_bytes": raw, "content": raw,
                       "headers": dict(r.headers),
                       "truncated": truncated, "url": str(r.url)}
                try: out["json"] = json.loads(text)
                except Exception: out["json"] = None
                return out
    __call__ = fetch
    get = fetch
    async def post(self, url, **kw):
        return await self.fetch(url, method="POST", **kw)
    async def put(self, url, **kw):
        return await self.fetch(url, method="PUT", **kw)
    async def delete(self, url, **kw):
        return await self.fetch(url, method="DELETE", **kw)
    async def head(self, url, **kw):
        return await self.fetch(url, method="HEAD", **kw)
    async def patch(self, url, **kw):
        return await self.fetch(url, method="PATCH", **kw)


class _Shell:
    """ctx.shell: host shell (NOT a jail — consent says so), but
    with a clean environment (no inherited RCUB secrets/session
    vars) and cwd confined to the module workspace."""
    def __init__(self, ctx):
        self._ctx = ctx

    def _workspace(self):
        path = self._ctx.module_dir / "workspace"
        path.mkdir(parents=True, exist_ok=True)
        return path

    async def run_full(self, cmd, timeout=60, cwd=None, env=None):
        if "shell" not in self._ctx.capabilities:
            raise PermissionError("нужна capability shell")
        workspace = self._workspace()
        if cwd:
            target = Path(str(cwd))
            if not target.is_absolute():
                target = workspace / target
            target = target.resolve()
            if workspace.resolve() not in target.parents \
                    and target != workspace.resolve():
                raise PermissionError(
                    "shell cwd вне workspace модуля")
            cwd = str(target)
        else:
            cwd = str(workspace)
        tmp = workspace / ".tmp"
        tmp.mkdir(parents=True, exist_ok=True)
        clean_env = {
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "HOME": str(workspace),
            "TMPDIR": str(tmp),
            "LANG": os.environ.get("LANG", "C.UTF-8"),
            "LC_ALL": os.environ.get("LC_ALL", "C.UTF-8"),
            "TERM": "dumb",
            "HOTARU_MODULE_ID": self._ctx.module_id,
        }
        for key, value in (env or {}).items():
            # Module-supplied vars are its own, but they may not
            # re-point HOME/TMPDIR out of the workspace.
            if str(key) not in ("HOME", "TMPDIR"):
                clean_env[str(key)] = str(value)
        timeout = min(float(timeout or 60), 300.0)
        if isinstance(cmd, (list, tuple)):
            proc = await asyncio.create_subprocess_exec(
                *[str(c) for c in cmd], stdout=asyncio.subprocess.PIPE,
                stderr=asyncio.subprocess.PIPE, cwd=cwd, env=clean_env)
        else:
            proc = await asyncio.create_subprocess_shell(
                str(cmd), stdout=asyncio.subprocess.PIPE,
                stderr=asyncio.subprocess.PIPE, cwd=cwd, env=clean_env)
        try:
            out, err = await asyncio.wait_for(
                proc.communicate(), timeout=timeout)
        except asyncio.TimeoutError:
            proc.kill()
            await proc.wait()
            raise
        stdout = out.decode("utf-8", "replace")
        stderr = err.decode("utf-8", "replace")
        return {"returncode": proc.returncode, "stdout": stdout[:8000],
                "stderr": stderr[:8000],
                "output": (stdout + stderr)[:8000]}

    async def run(self, cmd, timeout=60, **kw):
        return (await self.run_full(cmd, timeout=timeout, **kw))["output"]
    __call__ = run


def _message_dict(message):
    """Hotaru ctx.reply()/cap fetch message shape: plain dict."""
    if message is None:
        return {}
    f = getattr(message, "file", None)
    media = getattr(message, "media", None)
    kind = getattr(media, "kind", None) or (
        "photo" if getattr(message, "photo", None) else
        "document" if getattr(message, "document", None) else None)
    document = None
    if kind and kind != "photo":
        document = {
            "file_name": getattr(f, "name", None),
            "mime_type": getattr(f, "mime_type", None),
            "size": getattr(f, "size", None),
            "file_size": getattr(f, "size", None),
            "attributes": [],
        }
    out = {
        "id": getattr(message, "id", None),
        "message_id": getattr(message, "id", None),
        "chat_id": getattr(message, "chat_id", None),
        "sender_id": getattr(message, "sender_id", None),
        "text": getattr(message, "raw_text", None)
        or getattr(message, "text", None) or "",
        "date": str(getattr(message, "date", "") or ""),
        "media": {"kind": kind, "document": document,
                  "photo": bool(getattr(message, "photo", None)) or None}
        if media is not None else None,
        "document": document,
        "photo": ({"id": getattr(media, "id", None),
                   "kind": "photo"} if kind == "photo" else None),
        "caption": getattr(message, "raw_text", None)
        or getattr(message, "text", None) or "",
        "entities": getattr(message, "entities", None) or [],
        "grouped_id": getattr(message, "grouped_id", None),
        "reply_to": getattr(message, "reply_to_msg_id", None),
        "reply_to_msg_id": getattr(message, "reply_to_msg_id", None),
    }
    if document is not None and media is not None:
        document["attributes"] = [
            _serialize_attribute(a)
            for a in (getattr(media, "attributes", None) or [])] \
            if "_serialize_attribute" in globals() else []
    for label in ("video_note", "voice", "animation", "sticker",
                  "video", "audio", "gif"):
        if getattr(message, label, None) or kind == label:
            out[label] = document or True
    return out


class ModuleContext:
    """ctx как в Hotaru: cap/net/shell/files/state/config/tg/html,
    attachment/reply_attachment, reply()/reply_text(),
    download_file/send_file, respond(output=edit|reply|send)."""

    def __init__(self, owner: "Hotaru", module_id: str, event: Any,
                 capabilities: list[str], lexicon: dict,
                 attachment=None, args: str = "", config: dict | None = None,
                 reply_attachment=None, reply_message=None,
                 command_name: str = ""):
        self._owner = owner
        self.module_id = module_id
        self.event = event
        self.message = getattr(event, "message", event)
        self.capabilities = tuple(capabilities or ())
        self.message_id = getattr(event, "id", None) \
            or getattr(event, "message_id", None) or None
        self.reply_to_msg_id = getattr(event, "reply_to_msg_id", None)
        self.is_reply = bool(getattr(event, "is_reply", False)
                             or self.reply_to_msg_id)
        self.text = getattr(event, "raw_text", None) \
            or getattr(event, "text", None) or ""
        self.raw_text = self.text
        self.outgoing = bool(getattr(event, "out", False)
                             or getattr(event, "outgoing", False))
        for field in ("is_private", "is_group", "is_channel", "date",
                      "mentioned", "grouped_id", "via_bot_id"):
            setattr(self, field, getattr(event, field, None))
        self._lexicon = lexicon or {}
        self.state = StateNamespace(owner, module_id, capabilities)
        self.html = HtmlHelper()
        self.tg = _TgGateway(self)
        self.attachment = attachment
        self.reply_attachment = reply_attachment
        self.attachments = [a for a in (attachment, reply_attachment)
                            if a is not None]
        self._reply_message = reply_message
        self.raw_args = args or ""
        self.args = ArgsTuple(self.raw_args)
        self.argv = list(self.args)
        self.command = command_name
        self.prefix = owner._p() if hasattr(owner, "_p") else "."
        self.chat_id = getattr(event, "chat_id", None) or None
        self.sender_id = getattr(event, "sender_id", None) or None
        self.chat = getattr(event, "chat", None)
        self.sender = getattr(event, "sender", None)
        self.me_id = getattr(owner, "_me_id", None)
        self.owner_id = self.me_id
        self.is_owner = self.outgoing or (
            self.me_id is not None and self.sender_id == self.me_id)
        self.language = self._detect_language(owner, lexicon)
        self.lang = self.language
        # Neutralized: modules get ctx.tg / ctx.cap, never the
        # raw client/kernel (full account + loader access).
        self.client = None
        self.kernel = None
        self.extensions = Extensions(owner, module_id)
        self.ext = self.extensions
        self._config = config or {}
        self.files = _Files(self)
        self.net = _Net(self)
        self.shell = _Shell(self)

    @property
    def config(self):
        return dict(self._config)

    def __getitem__(self, key):
        return getattr(self, key)

    def get(self, key, default=None):
        return getattr(self, key, default)

    def __repr__(self):
        return (f"<Hotaru ctx {self.module_id} cmd={self.command!r} "
                f"chat={self.chat_id} msg={self.message_id}>")

    @staticmethod
    def _detect_language(owner, lexicon):
        for getter in (
                lambda: owner.config.get("language"),
                lambda: owner.kernel.config.get("language"),
                lambda: owner.kernel.config.get("lang"),
                lambda: os.environ.get("RCUB_LANGUAGE")):
            try:
                value = getter()
            except Exception:
                value = None
            if value:
                return str(value).lower()[:8]
        return "ru"

    @property
    def module_dir(self) -> Path:
        return self._owner._home() / "modules" / self.module_id

    @property
    def root(self) -> Path:
        return self.module_dir

    @property
    def workspace(self) -> Path:
        path = self.module_dir / "workspace"
        path.mkdir(parents=True, exist_ok=True)
        return path

    def asset(self, name: str) -> Path:
        """Upstream ctx.asset(): file under package assets/,
        path-checked, must exist."""
        base = (self.module_dir / "assets").resolve()
        path = (base / str(name)).resolve()
        if base not in path.parents or not path.is_file():
            raise FileNotFoundError(name)
        return path

    def _confine_dest(self, dest, name="file.bin") -> Path:
        """Download destination confined to the module folder:
        relative paths land in files/, absolute paths must
        already be inside the module dir."""
        base = self.module_dir.resolve()
        path = Path(str(dest))
        if not path.is_absolute():
            path = base / "files" / path
        path = path.resolve()
        if path.is_dir() or str(dest).endswith(("/", "\\")):
            path = path / Path(str(name or "file.bin")).name
        if base not in path.parents:
            raise PermissionError(
                "destination вне папки модуля: %s" % dest)
        path.parent.mkdir(parents=True, exist_ok=True)
        return path

    def t(self, key: str, default: str | None = None, **params) -> str:
        for lang in dict.fromkeys((self.language, "en", "ru")):
            flat = self._lexicon.get(lang) or {}
            if not isinstance(flat, dict):
                continue
            text = flat.get(key)
            if not isinstance(text, str) and "." in key:
                node = flat
                for part in key.split("."):
                    node = node.get(part) if isinstance(
                        node, dict) else None
                text = node if isinstance(node, str) else None
            if not isinstance(text, str):
                for cmd in (flat.get("commands") or {}).values():
                    if isinstance(cmd, dict) and key in cmd:
                        text = cmd[key]
                        break
            if isinstance(text, str):
                try:
                    return text.format(**params) if params else text
                except (KeyError, IndexError, ValueError):
                    return text
        text = default if default is not None else key
        try:
            return text.format(**params) if params else text
        except (KeyError, IndexError, ValueError):
            return text

    async def publish(self, event_name: str, data: Any = None) -> int:
        if "events" not in self.capabilities:
            raise PermissionError("нужна capability events")
        return await self._owner._publish(self.module_id, event_name, data)

    def config_get(self, key: str, default=None):
        return _Awaitable(self._config.get(key, default))

    async def config_set(self, key: str, value):
        schema = ((self._owner._modules.get(self.module_id)
                   or {}).get("manifest") or {}).get(
                       "config_schema") or {}
        if key in schema:
            value = _validate_config_value(key, schema[key], value)
        self._config[key] = value
        await self._owner._module_config_save(self.module_id, self._config)
        return value

    async def _reply_msg(self):
        if self._reply_message is not None:
            return self._reply_message
        if self.event is None:
            return None
        try:
            self._reply_message = await self.event.get_reply_message()
        except Exception:
            self._reply_message = None
        if self._reply_message is not None \
                and getattr(self._reply_message, "media", None) \
                and self.reply_attachment is None:
            self.reply_attachment = Attachment(self._reply_message,
                                               is_reply=True)
        return self._reply_message

    async def reply(self, text: str | None = None, **kwargs):
        """ctx.reply() -> dict реплай-сообщения; ctx.reply(text) ->
        отправить ответ."""
        if text is None and not kwargs:
            return _message_dict(await self._reply_msg())
        return await self._owner._deliver(
            self.event, str(text or ""), reply=True, **kwargs)

    async def reply_text(self) -> str:
        msg = await self._reply_msg()
        if msg is None:
            return ""
        return getattr(msg, "raw_text", None) \
            or getattr(msg, "text", None) or ""

    async def respond(self, text: str, **kwargs):
        output = str(kwargs.pop("output", "") or "").lower()
        if output == "reply":
            return await self._owner._deliver(
                self.event, str(text), reply=True, **kwargs)
        if output in ("send", "new", "message"):
            return await self._owner._deliver(
                self.event, str(text), reply=False, send_new=True, **kwargs)
        return await self._owner._deliver(
            self.event, str(text), reply=False, **kwargs)

    async def edit(self, text: str, **kwargs):
        kwargs.pop("output", None)
        return await self._owner._deliver(
            self.event, str(text), reply=False, **kwargs)

    async def delete(self):
        if self.event is None:
            raise RuntimeError("ctx без сообщения: task/publish")
        return await self.event.delete()

    async def send_file(self, file, caption: str = "", **kwargs):
        output = str(kwargs.pop("output", "") or "").lower()
        kwargs.pop("rich", None)
        # parse_mode preserved (None = plain caption)
        chat_id = kwargs.pop("chat_id", None) or self.chat_id
        if chat_id is None:
            raise RuntimeError("ctx без чата: task/publish")
        if output == "reply" and self.message_id:
            kwargs.setdefault("reply_to", self.message_id)
        if isinstance(file, (str, os.PathLike)) \
                and Path(str(file)).is_file():
            resolved = Path(str(file)).resolve()
            if self.module_dir.resolve() not in resolved.parents:
                raise PermissionError(
                    "send_file: локальный файл вне папки модуля")
            file = str(resolved)
        return await self._owner.client.send_file(
            chat_id, file, caption=caption, **kwargs)

    async def download_file(self, ref=None, destination=None, **kwargs):
        """ctx.download_file({chat_id, id}, destination=path) /
        (message|attachment|id). Пишет файл, возвращает путь;
        без destination возвращает bytes."""
        dest = destination or kwargs.pop("dest", None) \
            or kwargs.pop("path", None) or kwargs.pop("file", None)
        message = None
        chat_id, mid = kwargs.pop("chat_id", None) or self.chat_id, None
        if isinstance(ref, dict):
            chat_id = ref.get("chat_id") or ref.get("peer") or chat_id
            mid = ref.get("id") or ref.get("message_id")
        elif isinstance(ref, Attachment):
            message, mid = ref.message, ref.message_id
        elif ref is None:
            att = self.attachment or self.reply_attachment
            message = att.message if att else self.event
            mid = getattr(message, "id", None)
        elif isinstance(ref, int):
            mid = ref
        else:
            message, mid = ref, getattr(ref, "id", None)
            chat_id = getattr(ref, "chat_id", None) or chat_id
        if message is None or getattr(message, "id", None) != mid:
            known = [self.event, self._reply_message,
                     getattr(self.attachment, "message", None),
                     getattr(self.reply_attachment, "message", None)]
            message = next((m for m in known
                            if m is not None
                            and getattr(m, "id", None) == mid
                            and (not chat_id or getattr(
                                m, "chat_id", None) in (chat_id, None))),
                           None)
        if message is None:
            if not mid:
                raise ValueError("download_file: нет id сообщения")
            message = await self._owner.client.get_messages(
                chat_id, ids=int(mid))
            if message is None:
                raise ValueError(f"download_file: сообщение {mid} не найдено")
        name = getattr(getattr(message, "file", None), "name", None) or ""
        size = getattr(getattr(message, "file", None), "size", None) or 0
        data = await _download_message_bytes(message, name, size)
        if dest is None or dest is bytes:
            return data
        if hasattr(dest, "write"):
            dest.write(data)
            return dest
        path = self._confine_dest(dest, name or "file.bin")
        path.write_bytes(data)
        return str(path)

    download_media = download_file

    async def cap(self, name: str, payload: dict | None = None, **kwargs):
        """Единый capability-вызов Hotaru: ctx.cap("net"|"shell"|
        "fetch"|"files"|"state"|"assets"|"logs"|"events"|
        "inline"|"modules"|"forum"|"mt", {...}). Every capability
        except logs must be declared in the manifest."""
        payload = {**(payload or {}), **kwargs}
        name = str(name).lower()
        if name == "tg":
            name = "mt"
        if name not in CAPABILITIES:
            raise ValueError(f"неизвестная capability {name}")
        if name != "logs" and name not in self.capabilities:
            raise PermissionError(f"нужна capability {name}")
        if name == "net":
            return await self.net.fetch(
                payload.pop("url"), method=payload.pop("method", "GET"),
                **payload)
        if name == "shell":
            return await self.shell.run_full(
                payload.pop("command", payload.pop("cmd", "")),
                timeout=payload.pop("timeout", 60),
                cwd=payload.pop("cwd", None),
                env=payload.pop("env", None))
        if name in ("fetch", "mt"):
            if name == "mt" and payload.get("op") not in (
                    None, "message", "messages", "me", "self",
                    "entity", "chat", "user", "reply"):
                raise RuntimeError(
                    "raw MTProto (cap mt, op=%s) в RCUB недоступен: "
                    "loader не имеет канала произвольных MTProto-"
                    "вызовов; доступны fetch-операции message/"
                    "messages/me/entity и ctx.tg.*"
                    % payload.get("op"))
            return await self._cap_fetch(payload)
        if name == "files":
            op = payload.pop("op", "list")
            func = getattr(self.files, op, None)
            if func is None or op.startswith("_"):
                raise ValueError(f"files op {op} не поддерживается")
            result = func(**payload)
            return await result if inspect.isawaitable(result) else result
        if name == "state":
            op = payload.pop("op", "get")
            if op == "get":
                return self.state.get_sync(payload.get("key"),
                                           payload.get("default"))
            if op == "set":
                self.state.set_sync(payload.get("key"),
                                    payload.get("value"))
                return payload.get("value")
            if op == "delete":
                self.state.delete_sync(payload.get("key"))
                return None
            if op == "keys":
                return self.state.keys()
            if op == "all":
                return self.state.all()
            raise ValueError(f"state op {op} не поддерживается")
        if name == "assets":
            op = payload.pop("op", "download")
            if op in ("download", "download_file"):
                return await self.download_file(
                    {"chat_id": payload.get("chat_id", self.chat_id),
                     "id": payload.get("id")},
                    destination=payload.get("destination"))
            if op in ("read", "path", "list"):
                base = self.module_dir / "assets"
                if op == "list":
                    return [str(x.relative_to(base))
                            for x in base.rglob("*") if x.is_file()] \
                        if base.is_dir() else []
                path = self.asset(payload.get("name") or "")
                return path.read_bytes() if op == "read" else str(path)
            raise ValueError(f"assets op {op} не поддерживается")
        if name == "logs":
            self.log(payload.get("message", ""))
            return None
        if name == "events":
            return await self.publish(payload.get("event", ""),
                                      payload.get("data"))
        if name == "inline":
            return await self._cap_inline(payload)
        if name == "modules":
            return await self._cap_modules(payload)
        if name == "forum":
            return await self._cap_forum(payload)
        raise ValueError(f"capability {name} не поддерживается в RCUB")

    async def _cap_inline(self, payload: dict):
        """cap inline ops query/send/form (upstream relay shape),
        mapped onto the RCUB inline bot where a channel exists."""
        op = str(payload.get("op") or "")
        extra = payload.get("kwargs") or {}
        client = self._owner.client
        if op == "query":
            func = getattr(client, "inline_query", None)
            if func is None:
                raise RuntimeError(
                    "inline query: у клиента RCUB нет inline_query "
                    "канала для модулей")
            result = func(payload.get("bot") or payload.get("peer"),
                          payload.get("text") or "", **extra)
            return await result if inspect.isawaitable(result) else result
        if op == "send":
            peer = payload.get("peer") or self.chat_id
            return await client.send_message(
                peer, str(payload.get("text") or ""), **extra)
        if op == "form":
            if self.event is None:
                raise RuntimeError("inline form: нет сообщения-контекста")
            text = str(payload.get("text") or "")
            buttons = payload.get("buttons")
            return await self._owner._deliver(
                self.event, text, reply=False, buttons=buttons,
                **extra)
        raise ValueError(f"inline op {op} не поддерживается")

    async def _cap_modules(self, payload: dict):
        """cap modules ops list/info/hashes/unload/reload/reset.
        load goes through owner consent, never silently."""
        op = str(payload.get("op") or "")
        owner = self._owner
        if op == "list":
            return [owner._module_brief(mid)
                    for mid in sorted(owner._modules)]
        if op == "info":
            target = str(payload.get("module_id") or "")
            if target not in owner._modules:
                raise ValueError(f"нет модуля {target}")
            return owner._module_brief(target)
        if op == "hashes":
            out = {}
            for mid in owner._modules:
                brief = owner._module_brief(mid)
                if brief["digest"]:
                    out[mid] = brief["digest"]
            return out
        if op == "load":
            raise PermissionError(
                "modules load требует Capability Consent владельца: "
                "установка только через .im ответом на файл/URL")
        target = str(payload.get("module_id") or self.module_id)
        if target not in owner._modules:
            raise ValueError(f"нет модуля {target}")
        if op == "unload":
            await owner._unload_module_code(target)
            owner._modules[target]["enabled"] = False
            await owner._save_registry()
            return {"module_id": target, "action": "unloaded"}
        if op == "reload":
            await owner._unload_module_code(target)
            owner._modules[target]["enabled"] = True
            await owner._save_registry()
            owner._start_tasks(target)
            return {"module_id": target, "action": "reloaded"}
        if op == "reset":
            await owner._state_save(target, {})
            cache = getattr(owner, "_state_cache", None)
            if cache is not None:
                cache[target] = {}
            return {"module_id": target, "action": "reset"}
        raise ValueError(f"modules op {op} не поддерживается")

    async def _cap_forum(self, payload: dict):
        """cap forum: topic fetch/send via client channels that
        exist in RCUB; management ops fail honestly when the
        client proxy has no forum method."""
        op = str(payload.get("op") or "")
        client = self._owner.client
        chat_id = payload.get("chat_id") or payload.get("peer") \
            or self.chat_id
        if op in ("get_topics", "topics", "group"):
            func = getattr(client, "get_forum_topics", None) \
                or getattr(client, "get_topics", None)
            if func is None:
                raise RuntimeError(
                    "forum get_topics: у клиента RCUB нет канала "
                    "списка тем форума")
            result = func(chat_id,
                          limit=int(payload.get("limit") or 100))
            return await result if inspect.isawaitable(result) else result
        if op == "topic_id_of":
            msg = await client.get_messages(
                chat_id, ids=int(payload.get("message_id") or 0))
            reply = getattr(msg, "reply_to", None)
            return getattr(reply, "reply_to_top_id", None) \
                or getattr(msg, "reply_to_top_id", None)
        if op == "send":
            return await client.send_message(
                chat_id, str(payload.get("text") or ""),
                reply_to=int(payload.get("topic_id") or 0) or None)
        if op == "send_file":
            path = self._confine_dest(payload.get("path") or "",
                                      "file.bin") \
                if payload.get("path") else None
            return await client.send_file(
                chat_id, str(path),
                caption=str(payload.get("caption") or ""),
                reply_to=int(payload.get("topic_id") or 0) or None)
        if op == "edit":
            return await client.edit_message(
                chat_id, int(payload.get("message_id") or 0),
                str(payload.get("text") or ""))
        if op in ("delete", "delete_messages"):
            ids = payload.get("message_ids") or [
                payload.get("message_id")]
            return await client.delete_messages(
                chat_id, [int(i) for i in ids if i])
        if op in ("create_topic", "ensure_topic", "edit_topic",
                  "delete_topic", "ensure_group"):
            func = getattr(client, op, None) or getattr(
                client, "create_forum_topic", None) \
                if op in ("create_topic", "ensure_topic") else None
            if func is None:
                raise RuntimeError(
                    f"forum {op}: у клиента RCUB нет канала "
                    "управления темами форума")
            result = func(chat_id, **{
                k: v for k, v in payload.items()
                if k not in ("op", "chat_id", "peer")})
            return await result if inspect.isawaitable(result) else result
        raise ValueError(f"forum op {op} не поддерживается")

    async def _cap_fetch(self, payload: dict):
        op = str(payload.get("op") or "message")
        if op == "message":
            peer = payload.get("peer") or payload.get("chat_id") \
                or self.chat_id
            mid = payload.get("id") or payload.get("message_id")
            known = [self.event, self._reply_message]
            msg = next((m for m in known if m is not None
                        and getattr(m, "id", None) == mid), None)
            if msg is None and mid:
                msg = await self._owner.client.get_messages(
                    peer, ids=int(mid))
            return _message_dict(msg)
        if op == "messages":
            peer = payload.get("peer") or payload.get("chat_id") \
                or self.chat_id
            msgs = await self._owner.client.get_messages(
                peer, limit=int(payload.get("limit") or 20))
            return [_message_dict(m) for m in msgs or []]
        if op in ("me", "self"):
            me = await self._owner.client.get_me()
            return {"id": getattr(me, "id", None),
                    "username": getattr(me, "username", None),
                    "first_name": getattr(me, "first_name", None)}
        if op in ("entity", "chat", "user"):
            peer = payload.get("peer") or payload.get("chat_id") \
                or self.chat_id
            ent = await self._owner.client.get_entity(peer)
            return {"id": getattr(ent, "id", None),
                    "username": getattr(ent, "username", None),
                    "title": getattr(ent, "title", None),
                    "first_name": getattr(ent, "first_name", None)}
        if op == "reply":
            msg = await self._reply_msg()
            return _message_dict(msg)
        raise ValueError(f"fetch op {op} не поддерживается")

    def log(self, *args, level: str = "info", **kwargs):
        func = getattr(self._owner.log, level, self._owner.log.info)
        func("[%s] %s", self.module_id,
             " ".join(str(a) for a in args))

    @property
    def files_dir(self) -> Path:
        if "files" not in self.capabilities:
            raise PermissionError("нужна capability files")
        path = self._owner._home() / "modules" / self.module_id / "files"
        path.mkdir(parents=True, exist_ok=True)
        return path

    async def net_get(self, url: str) -> str:
        return (await self.net.fetch(url))["text"]
