# RCUB internal Hotaru compat (loader/.im), not a user module.
"""Hotaru compat inside RCUB loader.

Что внутри:
- Загрузчик .hmod: Classic (один .py с HOTARU = {...} первым statement)
  и SDK-пакеты (TAR.ZST / TAR.GZ / ZIP с hotaru.toml или manifest.json,
  многофайловые, Cogs в стиле hotaru_sdk через встроенный шим).
- Capability Consent: rich-форма с правами из манифеста
  (mt/state/net/files/shell/events), Подтвердить/Отмена.
  Без подтверждения модуль не активируется. Fail-closed.
- Песочница: AST-проверка импортов по правам, ctx.state (постоянное
  KV-пространство модуля), ctx.files (изолированная папка),
  ctx.net / ctx.shell только при выданных правах.
- Ядра-маршрутизаторы событий: Photo (параллельно), Xray
  (последовательно внутри чата), Router (распределение), Compat
  (чужие форматы манифеста). Формат .hkernel с подтверждением,
  15-секундным таймером и проверкой владельца, откат ядра.
- Бэкапы .hbk: потоковое шифрование паролем владельца, backup now,
  восстановление ответом на файл.
- Панель hdash (rich-форма; Cloudflare Tunnel — если cloudflared есть),
  BotFather: проверка inline-бота и максимум автоматизации, доступной
  из MCUB (Mini App BotFather и Telegram Serverless из MCUB недоступны).
- Проверка обновлений MCUB-fork с формой Подтвердить/Пропустить.

Установка .hmod/.hkernel/.hbk: ответь .im на файл.
Выгрузка модуля: .um <имя>. Отдельных Hotaru-команд нет.
"""
from __future__ import annotations

import ast
import asyncio
import base64
import hashlib
import hmac
import html
import io
import json
import os
import re
import secrets
import sys
import tempfile
import time
import types
from pathlib import Path
from typing import Any

# aiohttp/tarfile/zipfile are heavy imports paid on every restart
# although Hotaru only needs them for net/.hmod-unpack commands:
# load them lazily on first use instead of at loader exec.
aiohttp = None  # type: ignore
_aiohttp_tried = False


def _get_aiohttp():
    global aiohttp, _aiohttp_tried
    if not _aiohttp_tried:
        _aiohttp_tried = True
        try:
            import aiohttp as _aiohttp
            aiohttp = _aiohttp
        except Exception:
            aiohttp = None
    return aiohttp

from core.lib.loader.module_base import ModuleBase, command, watcher
from core.lib.loader.module_config import (
    Boolean, Choice, ConfigValue, Group, ModuleConfig, Secret, String,
)
from core.lib.types import Event

CAPABILITIES = {
    "mt": "Прямые MTProto-вызовы через ctx.tg",
    "state": "Постоянное хранилище модуля (KV)",
    "net": "Исходящий интернет (HTTP)",
    "files": "Изолированная папка файлов модуля",
    "shell": "Выполнение shell-команд",
    "events": "Публикация/подписка на события между модулями",
    "inline": "Inline-формы и inline-запросы",
    "modules": "Управление модулями Hotaru",
    "assets": "Загрузка/скачивание ассетов",
    "forum": "Темы форума (topics)",
    "logs": "Запись в лог",
    "fetch": "Чтение сущностей/сообщений",
}
KERNEL_MODES = ("photo", "xray", "router", "compat")
MAX_HMOD_BYTES = 512 * 1024 * 1024
MAX_FILES = 10000
BLOCKED_IMPORTS = {
    "os": "shell", "sys": "shell", "subprocess": "shell",
    "socket": "net", "urllib": "net", "requests": "net",
    "aiohttp": "net", "shutil": "files", "pathlib": "files",
    "open": "files",
}
CONTROL_COMMANDS = {"ld", "hkernel", "hbackup", "hdash", "hotaru", "hmods", "hcatalog", "botfather", "hupdate", "ht"}


# ---------------------------------------------------------------- manifest
def parse_classic_manifest(source: str) -> dict[str, Any]:
    """Classic .hmod: первый statement — HOTARU = {...} литеральный dict."""
    tree = ast.parse(source.lstrip("\ufeff"))
    body = [n for n in tree.body if not (
        isinstance(n, ast.ImportFrom) and n.module == "__future__")]
    if not body:
        raise ValueError("пустой модуль")
    first = body[0]
    if isinstance(first, ast.Expr) and isinstance(first.value, ast.Constant) \
            and isinstance(first.value.value, str) and len(body) > 1:
        first = body[1]
    _is_hotaru = (
        isinstance(first, ast.Assign) and len(first.targets) == 1
        and isinstance(first.targets[0], ast.Name)
        and first.targets[0].id == "HOTARU") or (
        isinstance(first, ast.AnnAssign)
        and isinstance(first.target, ast.Name)
        and first.target.id == "HOTARU" and first.value is not None)
    if not _is_hotaru:
        raise ValueError("HOTARU must be the first statement")
    raw = ast.literal_eval(first.value)
    return build_manifest(raw)


def _norm_config_schema(schema):
    if isinstance(schema, dict):
        return schema
    out = {}
    for item in schema or []:
        if isinstance(item, dict) and item.get("name"):
            out[str(item["name"])] = item
        elif isinstance(item, (list, tuple)) and item:
            out[str(item[0])] = {"default": item[1] if len(item) > 1 else None}
    return out


def build_manifest(raw: Any) -> dict[str, Any]:
    if not isinstance(raw, dict):
        raise ValueError("манифест должен быть dict")
    mid = str(raw.get("id") or "").strip()
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]*", mid) \
            or ".." in mid or len(mid) > 64:
        raise ValueError("манифест: плохой id")
    version = str(raw.get("version") or "").strip()
    if not version:
        raise ValueError("манифест: нет version")
    commands = []
    _extra_aliases = {}
    for _c in raw.get("commands") or []:
        if isinstance(_c, dict):
            _n = str(_c.get("name") or _c.get("command") or "").strip().lower()
            if _n:
                commands.append(_n)
                for _a in _c.get("aliases") or []:
                    _extra_aliases[str(_a).lower()] = _n
        else:
            commands.append(str(_c).strip().lower())
    if not commands or any(" " in c or not c for c in commands):
        raise ValueError("манифест: commands должны быть списком без пробелов")
    if CONTROL_COMMANDS & set(commands):
        raise ValueError("kernel control command is reserved")
    _aliases = {**_extra_aliases,
                **{str(k).lower(): str(v).lower()
                   for k, v in (raw.get("aliases") or {}).items()}}
    if CONTROL_COMMANDS & set(_aliases):
        raise ValueError("kernel control alias is reserved")
    for _a, _t in _aliases.items():
        if _t not in commands:
            raise ValueError(f"манифест: alias {_a} -> нет команды {_t}")
    _caps_raw = raw.get("capabilities") or []
    if isinstance(_caps_raw, str):
        _caps_raw = [_caps_raw]
    caps = [str(c).strip().lower() for c in _caps_raw
            if str(c).strip().lower() in CAPABILITIES]
    return {
        "id": mid, "version": version,
        "name": str(raw.get("name") or mid),
        "developer": str(raw.get("developer") or raw.get("author") or "")[:128],
        "description": str(raw.get("description") or ""),
        "commands": commands, "capabilities": caps,
        "watchers": [str(w.get("name") or "") if isinstance(w, dict)
                     else str(w) for w in raw.get("watchers") or []
                     if not isinstance(w, dict) or w.get("name")],
        "aliases": _aliases,
        "requires": [str(r) for r in (
            [raw["requires"]] if isinstance(raw.get("requires"), str)
            else raw.get("requires") or [])],
        "lexicon": raw.get("lexicon") or raw.get("translations") or {},
        "config_schema": _norm_config_schema(raw.get("config_schema")),
        "rise": str(raw.get("rise") or ""), "fade": str(raw.get("fade") or ""),
        "tasks": raw.get("tasks") or {},
        "subscribes": [str(x) for x in raw.get("subscribes") or []],
        "signature": str(raw.get("signature") or ""),
        "migrations": raw.get("migrations") or {},
        "source": raw.get("source") or {},
        "banner": str(raw.get("banner") or ""),
        "after": [str(x) for x in raw.get("after") or []],
        "inline_commands": [str(x.get("name") or x.get("command") or "").lower() if isinstance(x, dict) else str(x).lower() for x in raw.get("inline_commands") or []],
        "bot_commands": [str(x.get("name") or x.get("command") or "").lower()
                         if isinstance(x, dict) else str(x).lower()
                         for x in raw.get("bot_commands") or []],
        "guest_commands": [str(x.get("name") or x.get("command") or "").lower()
                           if isinstance(x, dict) else str(x).lower()
                           for x in raw.get("guest_commands") or []],
        "entrypoint": str(raw.get("entrypoint") or ""),
        "template_fields": raw.get("template_fields") or [],
        "extensions": raw.get("extensions") or {},
    }


def parse_hotaru_toml(text: str) -> dict[str, Any]:
    try:
        import tomllib
        raw = tomllib.loads(text)
    except Exception:
        raw = {}
        section: dict[str, Any] = raw
        for line in text.splitlines():
            line = line.strip()
            if not line or line.startswith("#"):
                continue
            if line.startswith("[") and line.endswith("]"):
                section = raw.setdefault(line[1:-1].strip(), {})
                continue
            if "=" in line:
                key, value = [p.strip() for p in line.split("=", 1)]
                try:
                    section[key] = ast.literal_eval(value)
                except Exception:
                    section[key] = value.strip("\"'")
    merged = dict(raw.get("module") or raw.get("hotaru") or {})
    # Upstream SDK hotaru.toml: [package]/[permissions]/[config]/
    # [dependencies]/[extensions]; commands synthesized from
    # decorators at load, placeholder here for manifest validation.
    pkg = raw.get("package") or {}
    if pkg:
        merged.setdefault("id", pkg.get("id"))
        merged.setdefault("name", pkg.get("name"))
        merged.setdefault("version", pkg.get("version"))
        merged.setdefault("developer", pkg.get("author"))
        merged.setdefault("banner", pkg.get("banner"))
        merged.setdefault("after", pkg.get("after") or [])
        merged.setdefault("entrypoint", pkg.get("entrypoint"))
        perms = raw.get("permissions") or {}
        merged.setdefault("capabilities",
                          [k for k, v in perms.items() if v])
        merged.setdefault("commands", ["__sdk__"])
        merged.setdefault("config_schema", raw.get("config") or {})
        merged.setdefault("extensions", raw.get("extensions") or {})
        deps = raw.get("dependencies") or {}
        merged.setdefault("requires",
                          [f"{k}{v}" if isinstance(v, str) and v[:1] in "<>=!~"
                           else str(k) for k, v in deps.items()]
                          if isinstance(deps, dict) else deps)
        for _k in ("guest_commands", "bot_commands", "inline_commands",
                   "watchers", "tasks", "description", "capabilities",
                   "commands", "aliases", "subscribes"):
            if pkg.get(_k) is not None:
                merged.setdefault(_k, pkg[_k])
    for key, value in raw.items():
        if isinstance(value, (str, list)) and key not in merged:
            merged[key] = value
    # [[cogs.commands]] / [[commands]] SDK tables + [lexicon.*]
    _cog_cmds = []
    _cogs_raw = raw.get("cogs") or []
    if isinstance(_cogs_raw, dict):
        _cogs_raw = [_cogs_raw]
    for _cog in _cogs_raw:
        if isinstance(_cog, dict):
            _cc = _cog.get("commands") or []
            _cog_cmds += [_cc] if isinstance(_cc, dict) else _cc
    _cog_cmds += raw.get("commands") if isinstance(
        raw.get("commands"), list) else []
    if _cog_cmds and merged.get("commands") in (None, ["__sdk__"]):
        merged["commands"] = _cog_cmds
    if isinstance(raw.get("lexicon"), dict):
        merged.setdefault("lexicon", raw["lexicon"])
    if isinstance(raw.get("watchers"), list):
        merged.setdefault("watchers", raw["watchers"])
    return build_manifest(merged)


def check_imports(source: str, capabilities: list[str]) -> list[str]:
    """Fail-closed: импорты по правам. Возвращает список нарушений."""
    bad = []
    tree = ast.parse(source)
    for node in ast.walk(tree):
        names = []
        if isinstance(node, ast.Import):
            names = [a.name.split(".")[0] for a in node.names]
        elif isinstance(node, ast.ImportFrom) and node.module:
            names = [node.module.split(".")[0]]
        elif isinstance(node, ast.Name) and node.id == "open":
            names = ["open"]
        for name in names:
            need = BLOCKED_IMPORTS.get(name)
            if need and need not in capabilities:
                bad.append(f"{name} требует capability {need}")
    return sorted(set(bad))


def verify_signature(manifest: dict, sources: dict[str, str]) -> str:
    """Подпись пакета: sha256 по исходникам, сверка с manifest.signature.
    Возвращает: 'none' | 'ok' | 'bad'."""
    sig = str(manifest.get("signature") or "").strip().lower()
    if not sig:
        return "none"
    digest = hashlib.sha256()
    for name in sorted(sources):
        digest.update(name.encode())
        digest.update(sources[name].encode())
    return "ok" if hmac.compare_digest(sig, digest.hexdigest()) else "bad"


def module_docs(manifest: dict) -> str:
    lines = [f"# {manifest['name']} v{manifest['version']}",
             f"id: {manifest['id']}",
             f"developer: {manifest.get('developer') or '-'}",
             "", "## Commands"]
    lines += [f"- {c}" for c in manifest["commands"]]
    lines += ["", "## Capabilities"]
    lines += [f"- {c}: {CAPABILITIES[c]}" for c in manifest["capabilities"]] or ["- none"]
    if manifest.get("watchers"):
        lines += ["", "## Watchers"] + [f"- {w}" for w in manifest["watchers"]]
    if manifest.get("tasks"):
        lines += ["", "## Tasks"] + [f"- {k}: every {v}s" for k, v in manifest["tasks"].items()]
    if manifest.get("config_schema"):
        lines += ["", "## Config"] + [f"- {k}" for k in manifest["config_schema"]]
    return "\n".join(lines)


# ---------------------------------------------------------------- .hbk crypto
def _keystream(key: bytes, nonce: bytes, length: int) -> bytes:
    out = bytearray()
    counter = 0
    while len(out) < length:
        out += hmac.new(key, nonce + counter.to_bytes(8, "big"),
                        hashlib.sha256).digest()
        counter += 1
    return bytes(out[:length])


def hbk_encrypt(data: bytes, password: str) -> bytes:
    """HBK-MCUB1: потоковое шифрование чанками, HMAC-аутентификация."""
    salt = secrets.token_bytes(16)
    key = hashlib.scrypt(password.encode(), salt=salt, n=16384, r=8, p=1,
                         dklen=32)
    nonce = secrets.token_bytes(16)
    body = bytearray()
    chunk_size = 1024 * 1024
    for i in range(0, max(len(data), 1), chunk_size):
        chunk = data[i:i + chunk_size]
        stream = _keystream(key, nonce + (i // chunk_size).to_bytes(4, "big"),
                            len(chunk))
        body += bytes(a ^ b for a, b in zip(chunk, stream))
    tag = hmac.new(key, nonce + bytes(body), hashlib.sha256).digest()
    return b"HBKM1" + salt + nonce + tag + bytes(body)


def hbk_decrypt(blob: bytes, password: str) -> bytes:
    if not blob.startswith(b"HBKM1") or len(blob) < 5 + 16 + 16 + 32:
        raise ValueError("не .hbk бэкап Hotaru")
    salt, nonce, tag = blob[5:21], blob[21:37], blob[37:69]
    body = blob[69:]
    key = hashlib.scrypt(password.encode(), salt=salt, n=16384, r=8, p=1,
                         dklen=32)
    expected = hmac.new(key, nonce + body, hashlib.sha256).digest()
    if not hmac.compare_digest(tag, expected):
        raise ValueError("неверный пароль или бэкап повреждён")
    out = bytearray()
    chunk_size = 1024 * 1024
    for i in range(0, len(body), chunk_size):
        chunk = body[i:i + chunk_size]
        stream = _keystream(key, nonce + (i // chunk_size).to_bytes(4, "big"),
                            len(chunk))
        out += bytes(a ^ b for a, b in zip(chunk, stream))
    return bytes(out)


# ---------------------------------------------------------------- SDK shim
class _CogCommand:
    def __init__(self, func, name=None, aliases=()):
        self.func, self.name = func, name or func.__name__
        self.aliases = tuple(aliases)


def _sdk_command(name=None, aliases=(), **kwargs):
    if callable(name):
        func, name = name, None
        func.__hotaru_command__ = _CogCommand(func, None, aliases)
        return func
    aliases = tuple(aliases) + tuple(kwargs.get("alias") or ())
    def deco(func):
        func.__hotaru_command__ = _CogCommand(
            func, name or kwargs.get("name"), aliases)
        func.__hotaru_opts__ = kwargs
        return func
    return deco


def _sdk_watcher(name=None, **kwargs):
    if callable(name):
        name.__hotaru_watcher__ = name.__name__
        return name
    def deco(func):
        func.__hotaru_watcher__ = name or func.__name__
        return func
    return deco


def _sdk_task(interval=60.0, seconds=None, name=None, **kwargs):
    if callable(interval):
        func = interval
        func.__hotaru_task__ = 60.0
        return func
    def deco(func):
        func.__hotaru_task__ = float(seconds if seconds is not None
                                     else interval)
        return func
    return deco


def _sdk_listener(event="message", name=None):
    def deco(func):
        func.__hotaru_watcher__ = name or func.__name__
        func.__hotaru_listener_event__ = event
        return func
    return deco


def _sdk_named(kind):
    def factory(name=None, **kwargs):
        def deco(func):
            setattr(func, "__hotaru_%s__" % kind,
                    name or func.__name__)
            func.__hotaru_opts__ = kwargs
            return func
        return deco
    return factory


class Cog:
    """hotaru_sdk Cog: подкласс без аргументов, self.module после
    add_cog, cog_load/cog_unload хуки."""

    def __init__(self, ctx=None):
        self.ctx = ctx
        self._module = None

    @property
    def module(self):
        if self._module is None:
            raise RuntimeError("Cog is not added to a Module")
        return self._module

    async def cog_load(self):
        pass

    async def cog_unload(self):
        pass


class SdkModule:
    """hotaru_sdk Module: cogs/services, setup/teardown."""

    def __init__(self):
        self.cogs = {}
        self.services = {}

    async def add_cog(self, cog):
        name = type(cog).__name__
        if name in self.cogs:
            raise RuntimeError("duplicate cog %s" % name)
        cog._module = self
        self.cogs[name] = cog
        await cog.cog_load()

    def get_cog(self, name):
        return self.cogs.get(name)

    async def setup(self):
        pass

    async def teardown(self):
        for cog in list(self.cogs.values()):
            await cog.cog_unload()


def make_hotaru_sdk_shim() -> types.ModuleType:
    mod = types.ModuleType("hotaru_sdk")
    mod.Cog = Cog
    mod.Module = SdkModule
    mod.command = _sdk_command
    mod.watcher = _sdk_watcher
    mod.listener = _sdk_listener
    mod.task = _sdk_task
    mod.schedule = _sdk_task
    for kind in ("group", "subcommand", "screen", "subscribe",
                 "inline", "bot_command", "guest_command", "service", "error",
                 "before_invoke", "after_invoke", "cooldown",
                 "concurrency", "check", "owner_only", "private_only",
                 "group_only", "field"):
        setattr(mod, kind, _sdk_named(kind))
    mod.Context = ModuleContext
    mod.ModuleContext = ModuleContext
    mod.Attachment = Attachment
    mod.Invocation = types.SimpleNamespace
    mod.loop = _sdk_task
    mod.inline_handler = _sdk_named("inline")
    mod.callback_handler = _sdk_named("callback")
    mod.SDKError = RuntimeError
    mod.ArgumentError = ValueError
    mod.CheckFailed = PermissionError
    return mod


# ---------------------------------------------------------------- ctx
class _StatePointer:
    def __init__(self, ns, key, default=None):
        self._ns, self._key, self._default = ns, key, default

    @property
    def value(self):
        return self._ns.get_sync(self._key, self._default)

    @value.setter
    def value(self, v):
        self._ns.set_sync(self._key, v)


class _Awaitable:
    def __init__(self, value):
        self._value = value
    def __await__(self):
        yield from ()
        return self._value
    def __bool__(self):
        return bool(self._value)
    def __eq__(self, other):
        return self._value == other
    def __repr__(self):
        return repr(self._value)
    def __str__(self):
        return str(self._value)
    def __int__(self):
        return int(self._value)
    def __float__(self):
        return float(self._value)
    def __len__(self):
        return len(self._value)
    def __iter__(self):
        return iter(self._value)
    def __getitem__(self, key):
        return self._value[key]
    def __contains__(self, key):
        return key in self._value
    def __add__(self, other):
        return self._value + other
    def __radd__(self, other):
        return other + self._value
    def __hash__(self):
        return hash(self._value)


class StateNamespace:
    """Upstream ctx.state is synchronous KV; async get/set kept
    for Hotaru-era modules."""

    def __init__(self, owner: "Hotaru", module_id: str):
        self._owner, self._id = owner, module_id
        self._cache = None

    def _ensure(self):
        if self._cache is None:
            self._cache = dict(
                getattr(self._owner, "_state_cache", {}).get(self._id)
                or {})
        return self._cache

    def get_sync(self, key: str, default=None):
        return self._ensure().get(key, default)

    def set_sync(self, key: str, value: Any) -> None:
        data = self._ensure()
        data[key] = value
        cache = getattr(self._owner, "_state_cache", None)
        if cache is None:
            cache = self._owner._state_cache = {}
        cache[self._id] = data
        try:
            asyncio.get_running_loop().create_task(
                self._owner._state_save(self._id, dict(data)))
        except RuntimeError:
            pass

    def delete_sync(self, key: str) -> None:
        data = self._ensure()
        data.pop(key, None)
        cache = getattr(self._owner, "_state_cache", None)
        if cache is None:
            cache = self._owner._state_cache = {}
        cache[self._id] = data
        try:
            asyncio.get_running_loop().create_task(
                self._owner._state_save(self._id, dict(data)))
        except RuntimeError:
            pass

    def __contains__(self, key):
        return key in self._ensure()

    def all(self):
        return dict(self._ensure())

    def clear(self):
        for key in list(self._ensure()):
            self.delete_sync(key)
        return _Awaitable(None)

    def update(self, values):
        for key, value in dict(values).items():
            self.set_sync(key, value)
        return _Awaitable(None)

    def keys(self):
        return list(self._ensure().keys())

    def pointer(self, key: str, default=None):
        return _StatePointer(self, key, default)

    # sync surface (upstream); returned value is also awaitable so
    # modules written as `await ctx.state.get(...)` work too.
    def get(self, key, default=None):
        return _Awaitable(self.get_sync(key, default))

    def set(self, key, value):
        self.set_sync(key, value)
        return _Awaitable(value)

    def delete(self, key):
        self.delete_sync(key)
        return _Awaitable(None)

    async def aget(self, key: str, default=None):
        data = await self._owner._state_all(self._id)
        return data.get(key, default)

    async def aset(self, key: str, value: Any) -> None:
        data = await self._owner._state_all(self._id)
        data[key] = value
        await self._owner._state_save(self._id, data)

    async def adelete(self, key: str) -> None:
        data = await self._owner._state_all(self._id)
        data.pop(key, None)
        await self._owner._state_save(self._id, data)


class HtmlHelper:
    escape = staticmethod(html.escape)
    bold = staticmethod(lambda v: f"<b>{html.escape(str(v))}</b>")
    italic = staticmethod(lambda v: f"<i>{html.escape(str(v))}</i>")
    code = staticmethod(lambda v: f"<code>{html.escape(str(v))}</code>")
    quote = staticmethod(
        lambda v: f"<blockquote>{html.escape(str(v))}</blockquote>")
    link = staticmethod(
        lambda text, url: f'<a href="{html.escape(str(url), quote=True)}">'
        f"{html.escape(str(text))}</a>")
    mention = staticmethod(
        lambda text, user_id: f'<a href="tg://user?id={int(user_id)}">'
        f"{html.escape(str(text))}</a>")
    pre = staticmethod(lambda v: f"<pre>{html.escape(str(v))}</pre>")
    spoiler = staticmethod(
        lambda v: f"<tg-spoiler>{html.escape(str(v))}</tg-spoiler>")
    strike = staticmethod(lambda v: f"<s>{html.escape(str(v))}</s>")
    underline = staticmethod(lambda v: f"<u>{html.escape(str(v))}</u>")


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
        base = self._ctx.files_dir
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
    def __init__(self, ctx):
        self._ctx = ctx
    async def run_full(self, cmd, timeout=60, cwd=None, env=None):
        if "shell" not in self._ctx.capabilities:
            raise PermissionError("нужна capability shell")
        full_env = {**os.environ, **(env or {})} if env else None
        if isinstance(cmd, (list, tuple)):
            proc = await asyncio.create_subprocess_exec(
                *[str(c) for c in cmd], stdout=asyncio.subprocess.PIPE,
                stderr=asyncio.subprocess.PIPE, cwd=cwd, env=full_env)
        else:
            proc = await asyncio.create_subprocess_shell(
                str(cmd), stdout=asyncio.subprocess.PIPE,
                stderr=asyncio.subprocess.PIPE, cwd=cwd, env=full_env)
        try:
            out, err = await asyncio.wait_for(
                proc.communicate(), timeout=float(timeout or 60))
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
        self.state = StateNamespace(owner, module_id)
        self.html = HtmlHelper()
        self.tg = _TgGateway(owner, self.capabilities)
        self.attachment = attachment
        self.reply_attachment = reply_attachment
        self.attachments = [a for a in (attachment, reply_attachment)
                            if a is not None]
        self._reply_message = reply_message
        self.args = args or ""
        self.raw_args = self.args
        self.argv = self.args.split()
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
        self.lang = "ru"
        self.client = getattr(owner, "client", None)
        self.kernel = getattr(owner, "kernel", None)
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

    def t(self, key: str, default: str | None = None, **params) -> str:
        for lang in (self.lang, "ru", "en"):
            flat = self._lexicon.get(lang) or {}
            if not isinstance(flat, dict):
                continue
            text = flat.get(key)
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
        path = Path(str(dest))
        if path.is_dir() or str(dest).endswith(("/", "\\")):
            path = path / (name or "file.bin")
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        return str(path)

    download_media = download_file

    async def cap(self, name: str, payload: dict | None = None, **kwargs):
        """Единый capability-вызов Hotaru: ctx.cap("net"|"shell"|
        "fetch"|"files"|"state"|"assets"|"logs", {...})."""
        payload = {**(payload or {}), **kwargs}
        name = str(name).lower()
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
        if name in ("fetch", "mt", "tg"):
            if name != "fetch" and "mt" not in self.capabilities:
                raise PermissionError("нужна capability mt")
            return await self._cap_fetch(payload)
        if name == "files":
            op = payload.pop("op", "list")
            func = getattr(self.files, op, None)
            if func is None:
                raise ValueError(f"files op {op} не поддерживается")
            result = func(**payload)
            return await result if asyncio.iscoroutine(result) else result
        if name == "state":
            op = payload.pop("op", "get")
            if op == "get":
                return self.state.get_sync(payload.get("key"),
                                           payload.get("default"))
            if op == "set":
                self.state.set_sync(payload.get("key"), payload.get("value"))
                return payload.get("value")
            if op == "delete":
                self.state.delete_sync(payload.get("key"))
                return None
            raise ValueError(f"state op {op} не поддерживается")
        if name == "assets":
            op = payload.pop("op", "download")
            if op in ("download", "download_file"):
                return await self.download_file(payload, **payload) \
                    if False else await self.download_file(
                        {"chat_id": payload.get("chat_id", self.chat_id),
                         "id": payload.get("id")},
                        destination=payload.get("destination"))
            raise ValueError(f"assets op {op} не поддерживается")
        if name == "logs":
            self.log(payload.get("message", ""))
            return None
        if name == "events":
            return await self.publish(payload.get("event", ""),
                                      payload.get("data"))
        raise ValueError(f"capability {name} не поддерживается в RCUB")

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


class _TgGateway:
    def __init__(self, owner: "Hotaru", capabilities):
        self._owner, self._caps = owner, tuple(capabilities or ())

    async def send_message(self, chat_id: int, text: str, **kwargs):
        return await self._owner.client.send_message(chat_id, text, **kwargs)

    async def get_entity(self, peer):
        return await self._owner.client.get_entity(peer)

    async def get_messages(self, peer, **kwargs):
        return await self._owner.client.get_messages(peer, **kwargs)

    async def get_me(self):
        return await self._owner.client.get_me()

    async def edit_message(self, peer, message_id, text, **kwargs):
        return await self._owner.client.edit_message(
            peer, message_id, text, **kwargs)

    async def delete_messages(self, peer, message_ids, **kwargs):
        return await self._owner.client.delete_messages(
            peer, message_ids, **kwargs)

    async def send_file(self, peer, file, **kwargs):
        return await self._owner.client.send_file(peer, file, **kwargs)

    async def download_file(self, ref=None, destination=None, **kwargs):
        if isinstance(ref, Attachment):
            msg = ref.message
        elif isinstance(ref, dict):
            chat_id = ref.get("chat_id") or kwargs.get("chat_id")
            mid = ref.get("id") or ref.get("message_id")
            msg = await self._owner.client.get_messages(
                chat_id, ids=int(mid))
        elif isinstance(ref, int):
            msg = await self._owner.client.get_messages(
                kwargs.get("chat_id"), ids=int(ref))
        else:
            msg = ref
        data = await _download_message_bytes(msg)
        if destination is None or destination is bytes:
            return data
        if hasattr(destination, "write"):
            destination.write(data)
            return destination
        path = Path(str(destination))
        if path.is_dir():
            _name = getattr(getattr(msg, "file", None), "name", None) \
                or "file.bin"
            path = path / _name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        return str(path)

    download_media = download_file

    async def call(self, method: str, kwargs: dict | None = None):
        if "mt" not in self._caps:
            raise PermissionError("нужна capability mt")
        lowered = method.lower()
        if lowered.startswith(("auth.", "phone.")) or "secret" in lowered:
            raise PermissionError("метод запрещён политикой Hotaru")
        raise RuntimeError(
            "raw MTProto из MCUB-модуля недоступен, используй ctx.reply/"
            "ctx.tg.send_message")


class Hotaru(ModuleBase):
    name = "Hotaru"
    version = "1.1.0"
    author = "@emyshot"
    dependencies: list[str] = []
    description = {
        "ru": "Hotaru в MCUB: .hmod/.hkernel, Capability Consent, ядра, .hbk бэкапы",
        "en": "Hotaru port for MCUB",
    }

    config = ModuleConfig(
        Group("Hotaru", [
            ConfigValue("kernel_mode", "photo",
                        description="Ядро маршрутизации: photo/xray/router/compat",
                        validator=Choice(choices=list(KERNEL_MODES))),
            ConfigValue("backup_password", "",
                        description="Пароль .hbk бэкапов (скрыт)",
                        validator=Secret()),
            ConfigValue("enabled", True, description="Включить Hotaru",
                        validator=Boolean()),
        ], description="Hotaru compat", key="hotaru_settings", button_text="Hotaru"),
    )

    def __init__(self, *args: Any, **kwargs: Any) -> None:
        super().__init__(*args, **kwargs)
        self._me_id: Any = None
        self._modules: dict[str, dict[str, Any]] = {}
        self._pending: dict[str, dict[str, Any]] = {}
        self._chat_locks: dict[int, asyncio.Lock] = {}
        self._router_counter = 0
        self._seen: dict[tuple[Any, Any], float] = {}
        self._kernel_backup: str | None = None
        self._task_jobs: dict[str, list[asyncio.Task]] = {}

    async def on_load(self) -> None:
        await super().on_load()
        try:
            self.kernel.store_module_config_schema(self.name, self.config)
        except Exception:
            pass
        if self._me_id is None:
            # Owner id is already known to the loader; a get_me RPC
            # here was a network roundtrip inside Modules startup.
            raw = os.environ.get("RCUB_OWNER_ID") or ""
            self._me_id = int(raw) if raw.isdigit() else None
        if self._me_id is None:
            try:
                me = await self.client.get_me()
                self._me_id = getattr(me, "id", None)
            except Exception:
                pass
        await self._load_registry()
        for module_id in list(self._modules):
            self._start_tasks(module_id)
        self.log.info("Hotaru loaded, modules=%d", len(self._modules))

    # ------------------------------------------------------------ helpers
    def _p(self) -> str:
        try:
            prefix = self.get_prefix()
        except Exception:
            prefix = None
        if prefix and len(str(prefix)) <= 3 and " " not in str(prefix):
            return str(prefix)
        try:
            prefix = self.kernel.config.get("command_prefix")
        except Exception:
            prefix = None
        return str(prefix) if prefix else "."

    def _is_owner(self, event: Any) -> bool:
        msg = getattr(event, "message", event)
        if bool(getattr(msg, "out", False)):
            return True
        sender = getattr(event, "sender_id", None) or getattr(msg, "sender_id", None)
        return self._me_id is not None and sender == self._me_id

    def _home(self) -> Path:
        path = Path.home() / "HotaruMCUB"  # legacy data dir, keep registry
        path.mkdir(parents=True, exist_ok=True)
        return path

    async def _deliver(self, event: Any, text: str, reply: bool, **kwargs):
        if event is None:
            raise RuntimeError("ctx без сообщения: task/publish")
        file = kwargs.pop("file", None)
        buttons = kwargs.pop("buttons", None)
        send_new = bool(kwargs.pop("send_new", False))
        kwargs.pop("rich", None)
        kwargs.pop("output", None)
        _pm = kwargs.pop("parse_mode", "html")
        parse_mode = str(_pm).lower() if _pm is not None else None
        as_html = parse_mode in ("html", "rich")
        _reply_to = kwargs.pop("reply_to", None)
        if _reply_to is None and reply:
            _reply_to = getattr(event, "id", None)
        if file is not None:
            # file errors surface; never silently drop the file
            return await self.client.send_file(
                event.chat_id, file, caption=text,
                reply_to=_reply_to, buttons=buttons,
                parse_mode=parse_mode, **kwargs)
        try:
            if send_new:
                return await self.client.send_message(
                    event.chat_id, text,
                    parse_mode=parse_mode, buttons=buttons,
                    reply_to=_reply_to, **kwargs)
            if reply:
                return await self.reply(
                    event, text, as_html=as_html, buttons=buttons,
                    **kwargs)
            return await self.edit(
                event, text, as_html=as_html, buttons=buttons,
                **kwargs)
        except Exception:
            if reply or send_new:
                raise
            return await self.client.send_message(
                event.chat_id, text, parse_mode=parse_mode,
                buttons=buttons, **kwargs)

    def _rich_button(self, label: str, callback: Any, args: tuple = (),
                     style: str = "link") -> str:
        try:
            return self.Button.rich.inline(
                label, callback, args=args, ttl=900,
                allow_user=self._me_id, allow_ttl=900,
                style=style, html_tag=True)
        except Exception:
            return f"<tg-badge>{html.escape(label)}</tg-badge>"

    async def _show_form(self, event: Any, text: str) -> None:
        try:
            success, _msg = await self.subinline.rich_form(
                event.chat_id, text, ttl=900,
                reply_to=getattr(getattr(event, "message", None), "id", None))
        except Exception:
            success = False
        if success:
            try:
                await event.delete()
            except Exception:
                pass
        else:
            await self.edit(event, text, as_html=True)

    async def _cb_answer(self, call: Any, text: str = "") -> None:
        try:
            await call.answer(text)
        except Exception:
            pass

    async def _refresh(self, call: Any, text: str) -> None:
        try:
            await call.edit_rich(html=text)
        except Exception as exc:
            if "not modified" not in str(exc).lower():
                self.log.warning("Hotaru refresh failed: %s", exc)

    # ------------------------------------------------------------ registry/state
    async def _load_registry(self) -> None:
        try:
            raw = await self.db.db_get(self.name, "registry")
            self._modules = json.loads(raw) if raw else {}
        except Exception:
            self._modules = {}

    async def _save_registry(self) -> None:
        await self.db.db_set(self.name, "registry",
                             json.dumps(self._modules, ensure_ascii=False))

    @staticmethod
    def _db_key(prefix: str, module_id: str) -> str:
        # Plain truncation collided ids sharing a 58-char prefix
        # (manifest ids may be 64 chars); hash the full id instead.
        key = f"{prefix}{module_id}"
        if len(key) <= 64:
            return key
        digest = hashlib.sha256(module_id.encode()).hexdigest()[:12]
        return f"{prefix}{module_id[:64 - len(prefix) - 13]}~{digest}"

    async def _db_get_module(self, prefix: str, module_id: str):
        raw = await self.db.db_get(self.name,
                                   self._db_key(prefix, module_id))
        if not raw and len(f"{prefix}{module_id}") > 64:
            # Pre-hash builds stored long ids under the truncated key.
            raw = await self.db.db_get(
                self.name, f"{prefix}{module_id}"[:64])
        return raw

    async def _state_all(self, module_id: str) -> dict[str, Any]:
        raw = await self._db_get_module("state_", module_id)
        return json.loads(raw) if raw else {}

    async def _state_save(self, module_id: str, data: dict) -> None:
        await self.db.db_set(self.name,
                             self._db_key("state_", module_id),
                             json.dumps(data, ensure_ascii=False))

    # ------------------------------------------------------------ install
    def _unpack_bundle(self, data: bytes) -> tuple[dict, dict[str, str]]:
        """SDK-пакет TAR.ZST/TAR.GZ/ZIP -> (манифест, {путь: исходник})."""
        files: dict[str, bytes] = {}
        if data[:4] == b"PK\x03\x04":
            import zipfile
            with zipfile.ZipFile(io.BytesIO(data)) as zf:
                names = zf.namelist()
                if len(names) > MAX_FILES:
                    raise ValueError("слишком много файлов в пакете")
                for name in names:
                    if name.endswith("/") or ".." in name.split("/"):
                        continue
                    info = zf.getinfo(name)
                    if info.file_size > 64 * 1024 * 1024:
                        raise ValueError("файл в пакете слишком большой")
                    files[name] = zf.read(name)
                    if sum(len(v) for v in files.values()) > 256 * 1024 * 1024:
                        raise ValueError("пакет слишком большой в распаковке")
        else:
            raw = data
            if data[:4] == b"\x28\xb5\x2f\xfd":  # zstd magic
                try:
                    import zstandard
                except Exception:
                    raise ValueError(
                        "TAR.ZST: нужен пакет zstandard в Termux "
                        "(pip install zstandard), либо переупакуй в .tar.gz/.zip")
                raw = zstandard.ZstdDecompressor().decompress(
                    data, max_output_size=256 * 1024 * 1024)
            import tarfile
            with tarfile.open(fileobj=io.BytesIO(raw)) as tf:
                members = tf.getmembers()
                if len(members) > MAX_FILES:
                    raise ValueError("слишком много файлов в пакете")
                for member in members:
                    if not member.isfile() or ".." in member.name.split("/"):
                        continue
                    if member.size > 64 * 1024 * 1024:
                        raise ValueError("файл в пакете слишком большой")
                    extracted = tf.extractfile(member)
                    if extracted:
                        files[member.name] = extracted.read()
                        if sum(len(v) for v in files.values()) > 256 * 1024 * 1024:
                            raise ValueError("пакет слишком большой в распаковке")
        manifest = None
        for name, blob in files.items():
            base = name.rsplit("/", 1)[-1]
            if base == "hotaru.toml":
                manifest = parse_hotaru_toml(blob.decode("utf-8", "replace"))
            elif base in ("manifest.json", "hotaru.json"):
                manifest = build_manifest(json.loads(blob.decode()))
        if manifest is None:
            raise ValueError("в пакете нет hotaru.toml/manifest.json")
        sources = {n: b.decode("utf-8", "replace")
                   for n, b in files.items() if n.endswith(".py")}
        if not sources:
            raise ValueError("в пакете нет .py файлов")
        return manifest, sources

    def _install_requires(self, manifest: dict) -> None:
        """Manifest requires -> pip via the sidecar installer.

        The installer filters framework names (hotaru/hikka/...:
        provided by RCUB compat, never pip) and invalid specs.
        Standalone (no sidecar hook) it is a no-op.
        """
        requires = [str(r) for r in manifest.get("requires") or []]
        installer = globals().get("_rcub_install_packages")
        if requires and callable(installer):
            try:
                installer(requires)
            except Exception:
                pass

    def _consent_form(self, token: str, manifest: dict,
                      violations: list[str]) -> str:
        caps = "".join(
            f"<tr><td valign=\"middle\">{html.escape(c)}</td>"
            f"<td valign=\"middle\">{html.escape(CAPABILITIES[c])}</td></tr>"
            for c in manifest["capabilities"]) or \
            "<tr><td>—</td><td>прав не запрошено</td></tr>"
        warn = ""
        if violations:
            warn = ("<blockquote>⚠️ Код просит больше, чем манифест: "
                    + html.escape("; ".join(violations))
                    + ". Установка заблокирована (fail-closed).</blockquote>")
        confirm = self._rich_button("Подтвердить", self._cb_install_confirm,
                                    (token,), "success")
        cancel = self._rich_button("Отмена", self._cb_install_cancel,
                                   (token,), "danger")
        return (
            f"<p>🔥 <b>Hotaru · Capability Consent</b></p><hr/>"
            f"<p><b>{html.escape(manifest['name'])}</b> "
            f"<code>{html.escape(manifest['id'])}</code> · "
            f"v{html.escape(manifest['version'])}"
            + (f" · {html.escape(manifest['developer'])}"
               if manifest["developer"] else "")
            + f"<br/>Команды: "
            + ", ".join(f"<code>{self._p()}{html.escape(c)}</code>"
                        for c in manifest["commands"])
            + (f"<br/>pip-зависимости: "
               + ", ".join(f"<code>{html.escape(str(r))}</code>"
                           for r in manifest.get("requires") or [])
               if manifest.get("requires") else "")
            + "</p>"
            f"<table bordered compact><tr><th>Право</th><th>Что даёт</th></tr>"
            f"{caps}</table>{warn}"
            f"<blockquote>⚠️ .hmod — обычный Python-код с твоими правами, "
            f"как .py модуль. Capability — информирование, не изоляция.</blockquote>"
            f"<tg-button-row align=\"left\">{confirm}{cancel}</tg-button-row>")

    async def _stage_install(self, event: Any, data: bytes,
                             file_name: str) -> None:
        if not data:
            # Empty download, not an empty module: say so instead of
            # feeding b"" to the manifest parser («пустой модуль»).
            await self.edit(
                event,
                f"❌ Файл {html.escape(file_name)} пустой (0 байт) — "
                "скачивание не дало данных, манифест не читал. "
                "Перешли файл заново и повтори установку.",
                as_html=True)
            return
        if len(data) > MAX_HMOD_BYTES:
            await self.edit(event, "Файл больше лимита 512 МБ", as_html=True)
            return
        try:
            if file_name.endswith((".hmod", ".py")) and \
                    data[:4] not in (b"PK\x03\x04", b"\x28\xb5\x2f\xfd") and \
                    not data[:2] == b"\x1f\x8b":
                source = data.decode("utf-8")
                manifest = parse_classic_manifest(source)
                sources = {"main.py": source}
            else:
                manifest, sources = self._unpack_bundle(data)
        except Exception as exc:
            await self.edit(event, f"❌ Манифест: {html.escape(str(exc)[:500])}",
                            as_html=True)
            return
        violations: list[str] = []
        for source in sources.values():
            violations += check_imports(source, manifest["capabilities"])
        sig_state = verify_signature(manifest, sources)
        if sig_state == "bad":
            violations.append("подпись пакета не совпадает (signature)")
        token = secrets.token_hex(8)
        self._pending[token] = {
            "manifest": manifest, "sources": sources, "signature": sig_state,
            "violations": sorted(set(violations)),
            "created": time.time(),
        }
        await self._show_form(
            event, self._consent_form(token, manifest,
                                      sorted(set(violations))))

    async def _cb_install_confirm(self, call: Any, token: str) -> None:
        await self._cb_answer(call, "Устанавливаю…")
        pending = self._pending.pop(token, None)
        if not pending:
            await self._refresh(call, "<p>Запрос устарел, установи заново.</p>")
            return
        if pending["violations"]:
            await self._refresh(
                call, "<p>❌ Заблокировано: код просит права сверх манифеста.</p>")
            return
        manifest = pending["manifest"]
        module_dir = self._home() / "modules" / manifest["id"]
        module_dir.mkdir(parents=True, exist_ok=True)
        for name, source in pending["sources"].items():
            rel = Path(name)
            if rel.is_absolute() or ".." in rel.parts:
                continue
            target = module_dir / rel
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(source, encoding="utf-8")
        await asyncio.to_thread(self._install_requires, manifest)
        self._modules[manifest["id"]] = {
            "manifest": manifest, "enabled": True,
            "installed": int(time.time()),
        }
        await self._save_registry()
        await self._apply_migrations(manifest)
        self._start_tasks(manifest["id"])
        _sync = getattr(self, "_rcub_sync_hotaru_module", None)
        if _sync:
            _sync(manifest, True)
        await self._refresh(
            call,
            f"<p>✅ <b>{html.escape(manifest['name'])}</b> установлен. "
            f"Команды: " + ", ".join(
                f"<code>{self._p()}{html.escape(c)}</code>"
                for c in manifest["commands"]) + "</p>")

    async def _cb_install_cancel(self, call: Any, token: str) -> None:
        await self._cb_answer(call, "Отменено")
        self._pending.pop(token, None)
        await self._refresh(call, "<p>Установка отменена.</p>")

    # ------------------------------------------------------------ runtime
    def _load_module_code(self, module_id: str) -> dict[str, Any]:
        entry = self._modules[module_id]
        _cache = getattr(self, "_code_cache", None)
        if _cache is None:
            _cache = self._code_cache = {}
        _dir0 = self._home() / "modules" / module_id
        _stamp = tuple(sorted(
            (str(q.relative_to(_dir0)), q.stat().st_mtime_ns,
             q.stat().st_size)
            for q in _dir0.rglob("*.py"))) if _dir0.is_dir() else ()
        if _cache.get(module_id, (None,))[0] == _stamp:
            return _cache[module_id][1]
        manifest = entry["manifest"]
        if not entry.get("_requires_installed"):
            entry["_requires_installed"] = True
            self._install_requires(manifest)
        module_dir = self._home() / "modules" / module_id
        namespace: dict[str, Any] = {
            "__name__": f"hotaru_{module_id}",
            "__package__": f"hotaru_{module_id}",
            "__file__": str(module_dir / "main.py"),
            "__path__": [str(module_dir)]}
        if "hotaru_sdk" not in sys.modules or not hasattr(
                sys.modules["hotaru_sdk"], "_rcub_hotaru_shim"):
            shim = make_hotaru_sdk_shim()
            shim._rcub_hotaru_shim = True
            sys.modules["hotaru_sdk"] = shim
            # from hotaru import Cog, command must get SDK, not
            # the Hikka surface registered by compat.
            _prev = sys.modules.get("hotaru")
            if _prev is not None:
                for _k in ("utils", "loader", "inline", "Screen",
                           "InlineCall"):
                    if hasattr(_prev, _k) and not hasattr(shim, _k):
                        setattr(shim, _k, getattr(_prev, _k))
            sys.modules["hotaru"] = shim
        for path in sorted(module_dir.rglob("*.py")):
            source = path.read_text(encoding="utf-8")
            violations = check_imports(source, manifest["capabilities"])
            if violations:
                raise PermissionError("; ".join(violations))
            exec(compile(source, str(path), "exec"), namespace)
        handlers: dict[str, Any] = {}
        watchers: dict[str, Any] = {}
        tasks: dict[str, tuple[float, Any]] = {}
        callbacks: dict[str, Any] = {}
        inlines: dict[str, Any] = {}
        screens: dict[str, Any] = {}
        checks: dict[str, Any] = {}
        _sdk_module = SdkModule()
        for _value in list(namespace.values()):
            if isinstance(_value, type) and issubclass(
                    _value, SdkModule) and _value is not SdkModule:
                try:
                    _sdk_module = _value()
                except Exception as _e:
                    raise RuntimeError(
                        "Hotaru Module %s init failed: %s"
                        % (_value.__name__, _e))
        for value in list(namespace.values()):
            if isinstance(value, type) and issubclass(value, Cog) \
                    and value is not Cog:
                try:
                    instance = value()
                except Exception as _e:
                    raise RuntimeError(
                        "Hotaru Cog %s init failed: %s"
                        % (value.__name__, _e))
                # cog_load/setup lifecycle (sync collect: run
                # coroutine to completion if no running loop,
                # else schedule)
                try:
                    _sdk_module.cogs[type(instance).__name__] = instance
                    instance._module = _sdk_module
                    _res = instance.cog_load()
                    if asyncio.iscoroutine(_res):
                        try:
                            asyncio.get_running_loop().create_task(_res)
                        except RuntimeError:
                            asyncio.run(_res)
                except Exception:
                    pass
                for attr in dir(instance):
                    if attr == "module":
                        continue
                    try:
                        func = getattr(instance, attr)
                    except Exception:
                        continue
                    marker = getattr(func, "__hotaru_command__", None)
                    wname = getattr(func, "__hotaru_watcher__", None)
                    if wname:
                        watchers[str(wname).lower()] = func
                    interval = getattr(func, "__hotaru_task__", None)
                    if interval:
                        tasks[attr] = (float(interval), func)
                    if marker:
                        handlers[marker.name.lower()] = func
                        for alias in marker.aliases:
                            handlers[str(alias).lower()] = func
                    for _kind in ("bot_command", "guest_command",
                                  "subcommand", "group"):
                        _bname = getattr(func, "__hotaru_%s__" % _kind, None)
                        if _bname:
                            handlers[str(_bname).lower()] = func
                    for _kind, _store in (
                            ("callback", callbacks),
                            ("inline", inlines),
                            ("screen", screens)):
                        _bname = getattr(func, "__hotaru_%s__" % _kind, None)
                        if _bname:
                            _store[str(_bname).lower()] = func
                    if getattr(func, "__hotaru_owner_only__", None):
                        checks[attr] = "owner_only"
                    if getattr(func, "__hotaru_check__", None):
                        checks[attr] = func
        for value in list(namespace.values()):
            if isinstance(value, type) and value is not Cog and \
                    getattr(value, "__module__", None) in (
                        namespace["__name__"], "__main__", None):
                try:
                    inst = value()
                except Exception:
                    continue
                for attr in dir(inst):
                    if attr == "module":
                        continue
                    try:
                        func = getattr(inst, attr, None)
                    except Exception:
                        continue
                    meta = getattr(func, "__command_meta__", None) or getattr(
                        func, "_command_meta", None)
                    if isinstance(meta, dict) and meta.get("name"):
                        handlers.setdefault(str(meta["name"]).lower(), func)
        for _name, _func in list(namespace.items()):
            if not callable(_func):
                continue
            _m = getattr(_func, "__hotaru_command__", None)
            if _m:
                handlers.setdefault(_m.name.lower(), _func)
            _w = getattr(_func, "__hotaru_watcher__", None)
            if _w:
                watchers.setdefault(str(_w).lower(), _func)
            _t = getattr(_func, "__hotaru_task__", None)
            if _t:
                tasks.setdefault(_name, (float(_t), _func))
            for _kind, _store in (("callback", callbacks),
                                  ("inline", inlines),
                                  ("screen", screens)):
                _b = getattr(_func, "__hotaru_%s__" % _kind, None)
                if _b:
                    _store.setdefault(str(_b).lower(), _func)
        # setup() lifecycle
        try:
            _res = _sdk_module.setup()
            if asyncio.iscoroutine(_res):
                try:
                    asyncio.get_running_loop().create_task(_res)
                except RuntimeError:
                    asyncio.run(_res)
        except Exception:
            pass
        for cmd in manifest["commands"]:
            if cmd not in handlers:
                for candidate in (f"command_{cmd}", f"command_{cmd.replace('-', '_')}", cmd):
                    if callable(namespace.get(candidate)):
                        handlers[cmd] = namespace[candidate]
                        break
        for _key in ("bot_commands", "guest_commands"):
            for cmd in manifest.get(_key) or []:
                cmd = str(cmd).lower()
                if cmd not in handlers:
                    for candidate in (f"bot_command_{cmd}",
                                      f"guest_command_{cmd}",
                                      f"command_{cmd}", cmd):
                        if callable(namespace.get(candidate)):
                            handlers[cmd] = namespace[candidate]
                            break
        for alias, target in manifest["aliases"].items():
            if target in handlers:
                handlers[alias] = handlers[target]
        for wname in manifest.get("watchers") or []:
            for candidate in (f"watcher_{wname}", wname):
                if callable(namespace.get(candidate)):
                    watchers[str(wname).lower()] = namespace[candidate]
        for tname, interval in (manifest.get("tasks") or {}).items():
            for candidate in (f"task_{tname}", tname):
                if callable(namespace.get(candidate)):
                    try:
                        tasks[str(tname)] = (float(interval), namespace[candidate])
                    except Exception:
                        pass
        subscribers = {}
        for ename in manifest.get("subscribes") or []:
            for candidate in (f"on_{ename}", f"event_{ename}"):
                if callable(namespace.get(candidate)):
                    subscribers[str(ename)] = namespace[candidate]
        handlers["__watchers__"] = watchers
        handlers["__tasks__"] = tasks
        handlers["__subscribers__"] = subscribers
        handlers["__callbacks__"] = callbacks
        handlers["__inlines__"] = inlines
        handlers["__screens__"] = screens
        handlers["__checks__"] = checks
        handlers["__sdk_module__"] = _sdk_module
        _cache[module_id] = (_stamp, handlers)
        return handlers

    async def _run_module_command(self, event: Any, module_id: str,
                                  cmd: str, args: list[str]) -> None:
        entry = self._modules[module_id]
        manifest = entry["manifest"]
        handlers = self._load_module_code(module_id)
        handler = handlers.get(cmd)
        if handler is None:
            await self.edit(event, f"У модуля нет хендлера {cmd}", as_html=True)
            return
        attachment, reply_att, reply_msg = \
            await _resolve_attachments(event)
        config = await self._module_config(module_id)
        cache = getattr(self, "_state_cache", None)
        if cache is None:
            cache = self._state_cache = {}
        if module_id not in cache:
            cache[module_id] = await self._state_all(module_id)
        raw_args = getattr(event, "args", None) or " ".join(args)
        ctx = ModuleContext(self, module_id, event,
                            manifest["capabilities"], manifest["lexicon"],
                            attachment=attachment, args=str(raw_args),
                            config=config, reply_attachment=reply_att,
                            reply_message=reply_msg, command_name=cmd)
        invocation = types.SimpleNamespace(
            name=cmd, command=cmd, args=tuple(args),
            raw_args=str(raw_args), chat_id=event.chat_id,
            sender_id=getattr(event, "sender_id", None),
            message_id=getattr(event, "id", None),
            prefix=self._p(), attachment=attachment,
            reply_attachment=reply_att, ctx=ctx)
        import inspect
        try:
            params = [q for q in inspect.signature(handler).parameters.values()
                      if q.kind in (q.POSITIONAL_ONLY, q.POSITIONAL_OR_KEYWORD)]
            var = any(q.kind == q.VAR_POSITIONAL
                      for q in inspect.signature(handler).parameters.values())
        except (TypeError, ValueError):
            params, var = [1, 2], False
        result = handler(ctx, invocation) if (var or len(params) >= 2) else handler(ctx)
        if asyncio.iscoroutine(result):
            result = await result
        if isinstance(result, str) and result:
            await self._deliver(event, result, reply=False)


    async def _module_config(self, module_id: str) -> dict[str, Any]:
        entry = self._modules.get(module_id) or {}
        schema = (entry.get("manifest") or {}).get("config_schema") or {}
        defaults = {}
        for key, spec in schema.items():
            defaults[key] = spec.get("default") if isinstance(spec, dict) else spec
        raw = await self._db_get_module("cfg_", module_id)
        saved = json.loads(raw) if raw else {}
        return {**defaults, **saved}

    async def _module_config_save(self, module_id: str, config: dict) -> None:
        await self.db.db_set(self.name,
                             self._db_key("cfg_", module_id),
                             json.dumps(config, ensure_ascii=False))

    async def _apply_migrations(self, manifest: dict) -> None:
        migrations = manifest.get("migrations") or {}
        if not migrations:
            return
        state = await self._state_all(manifest["id"])
        applied = state.get("__migrations__") or []
        for name, steps in migrations.items():
            if name in applied:
                continue
            for step in steps if isinstance(steps, list) else []:
                if isinstance(step, dict) and "rename" in step:
                    old, new = step["rename"]
                    if old in state:
                        state[new] = state.pop(old)
                elif isinstance(step, dict) and "set_default" in step:
                    key, value = step["set_default"]
                    state.setdefault(key, value)
            applied.append(name)
        state["__migrations__"] = applied
        await self._state_save(manifest["id"], state)

    async def _publish(self, source_id: str, event_name: str, data: Any) -> int:
        delivered = 0
        for module_id, entry in self._modules.items():
            if module_id == source_id or not entry.get("enabled"):
                continue
            manifest = entry["manifest"]
            if "events" not in manifest["capabilities"]:
                continue
            if event_name not in (manifest.get("subscribes") or []):
                continue
            try:
                handlers = self._load_module_code(module_id)
                handler = (handlers.get("__subscribers__") or {}).get(event_name)
                if handler:
                    ctx = ModuleContext(
                        self, module_id, None,
                        manifest["capabilities"], manifest["lexicon"],
                        config=await self._module_config(module_id))
                    result = handler(ctx, data)
                    if asyncio.iscoroutine(result):
                        await result
                    delivered += 1
            except Exception as exc:
                self.log.warning("Hotaru publish %s -> %s: %s",
                                 event_name, module_id, exc)
        return delivered

    def _start_tasks(self, module_id: str) -> None:
        self._stop_tasks(module_id)
        entry = self._modules.get(module_id) or {}
        manifest = entry.get("manifest") or {}
        if not entry.get("enabled"):
            return
        try:
            handlers = self._load_module_code(module_id)
        except Exception:
            return
        if not (handlers.get("__tasks__")):
            return
        jobs = []
        for _name, (interval, func) in (handlers.get("__tasks__") or {}).items():
            interval = max(10.0, float(interval))
            async def _loop(func=func, interval=interval):
                while True:
                    await asyncio.sleep(interval)
                    try:
                        ctx = ModuleContext(
                            self, module_id, None,
                            manifest["capabilities"], manifest["lexicon"],
                            config=await self._module_config(module_id))
                        result = func(ctx)
                        if asyncio.iscoroutine(result):
                            await result
                    except asyncio.CancelledError:
                        raise
                    except Exception as exc:
                        self.log.warning("Hotaru task %s: %s", module_id, exc)
            jobs.append(asyncio.create_task(_loop()))
        self._task_jobs[module_id] = jobs

    def _stop_tasks(self, module_id: str) -> None:
        for job in self._task_jobs.pop(module_id, []):
            job.cancel()

    async def _run_watchers(self, event: Any) -> None:
        for module_id, entry in self._modules.items():
            if not entry.get("enabled"):
                continue
            manifest = entry["manifest"]
            try:
                handlers = self._load_module_code(module_id)
                if not (handlers.get("__watchers__")):
                    continue
                att, reply_att, reply_msg = \
                    await _resolve_attachments(event)
                config = await self._module_config(module_id)
                for func in (handlers.get("__watchers__") or {}).values():
                    ctx = ModuleContext(self, module_id, event,
                                        manifest["capabilities"],
                                        manifest["lexicon"],
                                        attachment=att, config=config,
                                        reply_attachment=reply_att,
                                        reply_message=reply_msg)
                    result = func(ctx)
                    if asyncio.iscoroutine(result):
                        await result
            except Exception as exc:
                self.log.warning("Hotaru watcher %s: %s", module_id, exc)

    async def _dispatch(self, event: Any, module_id: str, cmd: str,
                        args: list[str]) -> None:
        entry = self._modules.get(module_id)
        if not entry or not entry.get("enabled"):
            return
        mode = str(self.config.get("kernel_mode") or "photo")
        if mode == "xray":
            lock = self._chat_locks.setdefault(event.chat_id, asyncio.Lock())
            async with lock:
                await self._run_module_command(event, module_id, cmd, args)
        elif mode == "router":
            self._router_counter += 1
            await self._run_module_command(event, module_id, cmd, args)
        else:  # photo / compat: await, иначе вывод/ошибки теряются
            await self._run_module_command(event, module_id, cmd, args)

    @watcher(no_forwards=True)
    async def _watch_hotaru_commands(self, event: Any) -> None:
        # Commands dispatch through the main registry only; this
        # watcher runs module watchers for non-command messages.
        if not self.config.get("enabled"):
            return
        msg = getattr(event, "message", event)
        if getattr(msg, "via_bot_id", None):
            return
        text = (getattr(msg, "message", None) or getattr(msg, "raw_text", "")
                or "").strip()
        prefix = self._p()
        if text.startswith(prefix) and not text.startswith(prefix * 2):
            body = text[len(prefix):].strip()
            cmd = body.split()[0].lower() if body else ""
            known = cmd in CONTROL_COMMANDS or any(
                e.get("enabled") and (cmd in e["manifest"]["commands"]
                                      or cmd in e["manifest"]["aliases"])
                for e in self._modules.values())
            if known:
                return
        if self._is_owner(event):
            await self._run_watchers(event)

    # ------------------------------------------------------------ commands
    def _dashboard(self) -> str:
        mode = str(self.config.get("kernel_mode") or "photo")
        rows = "".join(
            f"<tr><td valign=\"middle\"><b>{html.escape(e['manifest']['name'])}</b> "
            f"<code>{html.escape(mid)}</code></td>"
            f"<td valign=\"middle\">v{html.escape(e['manifest']['version'])} · "
            f"{'вкл' if e.get('enabled') else 'выкл'}</td></tr>"
            for mid, e in self._modules.items()) or \
            "<tr><td>—</td><td>модулей нет, ответь на .hmod командой im</td></tr>"
        p = self._p()
        return (
            f"<p>🔥 <b>Hotaru в MCUB</b> · ядро <b>{html.escape(mode)}</b></p><hr/>"
            f"<table bordered compact><tr><th>Модуль</th><th>Версия</th></tr>"
            f"{rows}</table>"
            f"<p><code>{p}im</code> ответом на .hmod/.hkernel/.hbk · "
            f"<code>{p}um &lt;имя&gt;</code> выгрузить · "
            f"<code>{p}man</code> список модулей</p>")

    @command("hotaru", alias=["ht"], doc_ru="Панель Hotaru в MCUB")
    async def cmd_hotaru(self, event: Event) -> None:
        await self._show_form(event, self._dashboard())

    @command("ld", doc_ru="Установить .hmod/.hkernel ответом на файл или по URL")
    async def cmd_ld(self, event: Event) -> None:
        args = self.args_raw(event).strip()
        if args.startswith("http"):
            aiohttp = _get_aiohttp()
            if aiohttp is None:
                await self.edit(event, "aiohttp не установлен", as_html=True)
                return
            if not args.startswith("https://"):
                await self.edit(event, "Только https URL", as_html=True)
                return
            try:
                _validate_fetch_url(args)
            except ValueError as exc:
                await self.edit(event, "🚫 %s" % html.escape(str(exc)),
                                as_html=True)
                return
            async with _pinned_session(aiohttp, 60) as session:
                async with session.get(args) as resp:
                    if resp.status != 200:
                        await self.edit(event, "❌ HTTP %s" % resp.status, as_html=True)
                        return
                    data = b""
                    async for chunk in resp.content.iter_chunked(262144):
                        data += chunk
                        if len(data) > MAX_HMOD_BYTES:
                            await self.edit(event, "Файл больше лимита 512 МБ", as_html=True)
                            return
            _name = args.split("?")[0].split("#")[0].rsplit("/", 1)[-1]
            if _name.lower().endswith(".hkernel"):
                await self._stage_kernel(event, data, _name)
            elif _name.lower().endswith(".hbk"):
                await self.edit(event, "❌ .hbk по URL не восстанавливается, ответь на файл: <code>%sim</code>" % self._p(), as_html=True)
            else:
                await self._stage_install(event, data, _name)
            return
        if not event.is_reply:
            await self.edit(
                event, f"Ответь на файл .hmod/.hkernel: <code>{self._p()}im</code>",
                as_html=True)
            return
        reply = await event.get_reply_message()
        if reply is None or not getattr(reply, "document", None):
            await self.edit(event, "Нужен файл в реплае", as_html=True)
            return
        file_name = next((getattr(a, "file_name", None)
                          for a in reply.document.attributes or []
                          if getattr(a, "file_name", None)), None) \
            or getattr(reply.document, "name", None) \
            or getattr(reply.document, "file_name", None) \
            or getattr(getattr(reply, "file", None), "name", None) \
            or "module.hmod"
        size = getattr(reply.document, "size", 0) \
            or getattr(getattr(reply, "file", None), "size", 0) or 0
        if size > MAX_HMOD_BYTES:
            await self.edit(event, "Файл больше лимита 512 МБ", as_html=True)
            return
        try:
            data = await _download_message_bytes(
                reply, file_name, size, strict_size=True)
        except Exception as exc:
            await self.edit(
                event, f"❌ {html.escape(str(exc)[:600])}", as_html=True)
            return
        if file_name.endswith(".hkernel"):
            await self._stage_kernel(event, data, file_name)
        else:
            await self._stage_install(event, data, file_name)

    def _resolve_module_id(self, wanted: str):
        wanted = str(wanted or "").strip()
        for mid, entry in self._modules.items():
            manifest = entry.get("manifest") or {}
            if wanted.lower() in (mid.lower(),
                                  str(manifest.get("name") or "").lower(),
                                  str(manifest.get("id") or "").lower()):
                return mid
        return None

    @command("hmods", doc_ru="Внутренний Hotaru: remove/enable/disable (выгрузка — .um)")
    async def cmd_hmods(self, event: Event) -> None:
        args = self.args_raw(event).strip().split()
        if len(args) >= 2 and args[0] in ("config", "reload", "docs"):
            action = args[0]
            module_id = self._resolve_module_id(args[1])
            if module_id is None:
                await self.edit(event, "Нет такого модуля", as_html=True)
                return
            manifest = self._modules[module_id]["manifest"]
            if action == "reload":
                self._start_tasks(module_id)
                await self.edit(event, f"♻️ {html.escape(module_id)} перезагружен из файла (hot-reload)", as_html=True)
                return
            if action == "docs":
                await self.edit(event, f"<pre>{html.escape(module_docs(manifest))}</pre>", as_html=True)
                return
            cfg = await self._module_config(module_id)
            schema = manifest.get("config_schema") or {}
            rows = "".join(
                f"<tr><td>{html.escape(str(k))}</td><td>{html.escape(str(cfg.get(k)))}</td>"
                f"<td>{html.escape(str((v or {}).get('description', '') if isinstance(v, dict) else ''))}</td></tr>"
                for k, v in schema.items()) or "<tr><td>—</td><td>config_schema пуста</td><td></td></tr>"
            await self._show_form(event,
                f"<p>⚙️ <b>{html.escape(manifest['name'])}</b> · настройки</p><hr/>"
                f"<table bordered compact><tr><th>Ключ</th><th>Значение</th><th>Описание</th></tr>{rows}</table>"
                f"<p>Менять: <code>{self._p()}cfg {html.escape(str(manifest.get('name') or module_id))}</code></p>")
            return
        if len(args) >= 4 and args[0] == "set":
            module_id, key = self._resolve_module_id(args[1]), args[2]
            value = " ".join(args[3:])
            if module_id is None:
                await self.edit(event, "Нет такого модуля", as_html=True)
                return
            raw = await self._db_get_module("cfg_", module_id)
            saved = json.loads(raw) if raw else {}
            try:
                saved[key] = json.loads(value)
            except Exception:
                saved[key] = value
            await self.db.db_set(self.name,
                                 self._db_key("cfg_", module_id),
                                 json.dumps(saved, ensure_ascii=False))
            await self.edit(event, f"✅ {html.escape(module_id)}.{html.escape(key)} = {html.escape(value)}", as_html=True)
            return
        if len(args) == 2 and args[0] in ("remove", "enable", "disable"):
            action = args[0]
            module_id = self._resolve_module_id(args[1])
            if module_id is None:
                await self.edit(event, "Нет такого модуля", as_html=True)
                return
            _manifest = self._modules[module_id]["manifest"]
            if action == "remove":
                self._stop_tasks(module_id)
                del self._modules[module_id]
                import shutil as _shutil
                _shutil.rmtree(self._home() / "modules" / module_id,
                               ignore_errors=True)
            else:
                self._modules[module_id]["enabled"] = action == "enable"
                if action == "enable":
                    self._start_tasks(module_id)
                else:
                    self._stop_tasks(module_id)
            _sync = getattr(self, "_rcub_sync_hotaru_module", None)
            if _sync:
                _sync(_manifest, action == "enable")
            await self._save_registry()
            await self.edit(event, f"✅ {action} {html.escape(module_id)}",
                            as_html=True)
            return
        await self._show_form(event, self._dashboard())

    # ------------------------------------------------------------ kernels
    async def _stage_kernel(self, event: Any, data: bytes,
                            file_name: str) -> None:
        if not data:
            await self.edit(
                event,
                f"❌ Файл {html.escape(file_name)} пустой (0 байт) — "
                "скачивание не дало данных.",
                as_html=True)
            return
        try:
            # Upstream .hkernel is a JSON document, not Python:
            # {id, version, kernel_api:1, order|children+routes}.
            kernel_doc = None
            try:
                kernel_doc = json.loads(data.decode("utf-8"))
            except Exception:
                kernel_doc = None
            if isinstance(kernel_doc, dict) and kernel_doc.get("id"):
                order = str(kernel_doc.get("order") or "")
                mode = {"parallel": "photo", "per_chat": "xray",
                        "serial": "xray"}.get(order)
                if mode is None:
                    mode = kernel_doc["id"] if kernel_doc["id"] in KERNEL_MODES else (
                        "router" if kernel_doc.get("children") else "photo")
                manifest = {"id": str(kernel_doc["id"]),
                            "name": mode, "kernel": kernel_doc}
            else:
                manifest, _sources = self._unpack_bundle(data) \
                    if data[:4] in (b"PK\x03\x04", b"\x28\xb5\x2f\xfd") \
                    or data[:2] == b"\x1f\x8b" else (
                        parse_classic_manifest(data.decode("utf-8")), {})
            mode = str(manifest.get("name") or "").lower()
            if mode not in KERNEL_MODES:
                mode = next((m for m in KERNEL_MODES
                             if m in manifest["id"].lower()), "photo")
        except Exception as exc:
            await self.edit(event, f"❌ .hkernel: {html.escape(str(exc)[:300])}",
                            as_html=True)
            return
        token = secrets.token_hex(8)
        self._pending[token] = {"kernel_mode": mode, "created": time.time(),
                                "owner": self._me_id}
        confirm = self._rich_button("Подтвердить ядро",
                                    self._cb_kernel_confirm, (token,),
                                    "success")
        cancel = self._rich_button("Отмена", self._cb_install_cancel,
                                   (token,), "danger")
        await self._show_form(
            event,
            f"<p>🛡 <b>Установка ядра {html.escape(mode)}</b></p>"
            f"<p>Подтверди в течение 15 секунд. Текущее ядро сохранится "
            f"для отката в конфиге Hotaru.</p>"
            f"<tg-button-row align=\"left\">{confirm}{cancel}</tg-button-row>")

    async def _cb_kernel_confirm(self, call: Any, token: str) -> None:
        await self._cb_answer(call, "Ядро…")
        pending = self._pending.pop(token, None)
        if not pending or time.time() - pending["created"] > 15:
            await self._refresh(
                call, "<p>❌ 15 секунд истекли, установи ядро заново.</p>")
            return
        if pending.get("owner") != self._me_id:
            await self._refresh(call, "<p>❌ Проверка владельца не пройдена.</p>")
            return
        self._kernel_backup = str(self.config.get("kernel_mode") or "photo")
        self.config["kernel_mode"] = pending["kernel_mode"]
        await self.kernel.save_module_config(
            self.name,
            {k: v for k, v in self.config.to_dict().items() if v is not None})
        await self._refresh(
            call, f"<p>✅ Ядро: <b>{html.escape(pending['kernel_mode'])}</b></p>")

    @command("hkernel", doc_ru="Ядро: photo/xray/router/compat/rollback")
    async def cmd_hkernel(self, event: Event) -> None:
        arg = self.args_raw(event).strip().lower()
        if arg in KERNEL_MODES:
            self._kernel_backup = str(self.config.get("kernel_mode") or "photo")
            self.config["kernel_mode"] = arg
            await self.kernel.save_module_config(
                self.name,
                {k: v for k, v in self.config.to_dict().items()
                 if v is not None})
            await self.edit(event, f"✅ Ядро маршрутизации: <b>{arg}</b>",
                            as_html=True)
            return
        if arg == "rollback" and self._kernel_backup:
            self.config["kernel_mode"] = self._kernel_backup
            await self.edit(
                event, f"↩️ Откат ядра: <b>{self._kernel_backup}</b>",
                as_html=True)
            return
        await self.edit(
            event,
            "Ядра: <b>photo</b> параллельно · <b>xray</b> последовательно "
            "внутри чата · <b>router</b> распределение · <b>compat</b> чужие "
            f"форматы. Сейчас: <b>{self.config.get('kernel_mode')}</b>",
            as_html=True)

    # ------------------------------------------------------------ backup
    @command("hbackup", doc_ru="hbackup now — .hbk; ответом на .hbk — восстановление")
    async def cmd_hbackup(self, event: Event) -> None:
        password = str(self.config.get("backup_password") or "")
        if not password:
            await self.edit(
                event, "Задай пароль бэкапа в конфиге Hotaru (backup_password)",
                as_html=True)
            return
        if event.is_reply:
            reply = await event.get_reply_message()
            if reply is not None and getattr(reply, "document", None):
                try:
                    data = await _download_message_bytes(
                        reply,
                        getattr(reply.document, "name", None)
                        or "backup.hbk",
                        getattr(reply.document, "size", 0) or 0,
                        strict_size=True)
                    plain = hbk_decrypt(data, password)
                    payload = json.loads(plain.decode())
                except Exception as exc:
                    await self.edit(event, f"❌ {html.escape(str(exc))}",
                                    as_html=True)
                    return
                restored = {}
                for module_id, entry in (payload.get("modules") or {}).items():
                    if not isinstance(entry, dict):
                        continue
                    try:
                        manifest = build_manifest(entry.get("manifest") or {})
                    except Exception:
                        continue
                    if manifest["id"] != module_id:
                        continue
                    restored[module_id] = {
                        "manifest": manifest,
                        "enabled": bool(entry.get("enabled", True)),
                        "installed": int(entry.get("installed") or time.time())}
                self._modules = restored
                _sync = getattr(self, "_rcub_sync_hotaru_module", None)
                if _sync:
                    for _e in restored.values():
                        _sync(_e["manifest"], bool(_e.get("enabled")))
                await self._save_registry()
                for module_id, sources in (payload.get("sources") or {}).items():
                    if module_id not in restored:
                        continue
                    module_dir = self._home() / "modules" / module_id
                    module_dir.mkdir(parents=True, exist_ok=True)
                    for name, source in sources.items():
                        rel = Path(name)
                        if rel.is_absolute() or ".." in rel.parts or rel.suffix != ".py":
                            continue
                        target = module_dir / rel
                        target.parent.mkdir(parents=True, exist_ok=True)
                        target.write_text(source, encoding="utf-8")
                await self.edit(event, "✅ Бэкап восстановлен", as_html=True)
                return
        sources: dict[str, dict[str, str]] = {}
        for module_id in self._modules:
            module_dir = self._home() / "modules" / module_id
            sources[module_id] = {
                p.name: p.read_text(encoding="utf-8", errors="replace")
                for p in module_dir.glob("*.py")}
        payload = json.dumps(
            {"format": 1, "modules": self._modules, "sources": sources},
            ensure_ascii=False).encode()
        blob = hbk_encrypt(payload, password)
        path = self._home() / f"hotaru-{int(time.time())}.hbk"
        path.write_bytes(blob)
        await self.client.send_file(
            event.chat_id, str(path), force_document=True,
            caption="🔐 Hotaru backup (.hbk, потоковое шифрование)")

    # ------------------------------------------------------------ dash/botfather/update
    @command("hdash", doc_ru="Панель Hotaru")
    async def cmd_hdash(self, event: Event) -> None:
        import shutil as _shutil
        tunnel = "cloudflared найден — туннель возможен" \
            if _shutil.which("cloudflared") else \
            "cloudflared нет в Termux (pkg install cloudflared для туннеля)"
        backups = sorted(self._home().glob("hotaru-*.hbk"))
        tasks = sum(len(v) for v in self._task_jobs.values())
        await self._show_form(
            event,
            self._dashboard()
            + f"<p>📊 Модулей: <b>{len(self._modules)}</b> · активных задач: "
              f"<b>{tasks}</b> · бэкапов .hbk: <b>{len(backups)}</b></p>"
            + f"<p>🕸 Singularity/Telegram Serverless из MCUB недоступен: "
              f"это инфраструктура Hotaru+GoyGram. Панель здесь — rich-форма; "
              f"{html.escape(tunnel)}.</p>")

    @command("botfather", doc_ru="Проверка inline-бота и BotFather")
    async def cmd_botfather(self, event: Event) -> None:
        arg = self.args_raw(event).strip().lower()
        if arg == "inline":
            await self.edit(event,
                "В @BotFather: /setinline → выбери бота MCUB → задай placeholder. "
                "Затем перезапусти MCUB, чтобы inline-формы подхватились.", as_html=True)
            return
        if arg == "commands":
            cmds = ["im - Установить модуль (.hmod/.hkernel/.hbk ответом на файл)",
                    "um - Выгрузить модуль по имени",
                    "man - Список модулей"]
            await self.edit(event, "<pre>" + html.escape("\n".join(cmds)) + "</pre>",
                            as_html=True)
            return
        available = False
        username = None
        try:
            info = self.kernel.register.get_use_bot()
            available = bool(info.get("available"))
            username = info.get("username")
        except Exception:
            pass
        await self._show_form(
            event,
            f"<p>🤖 <b>BotFather / inline-бот</b></p><hr/>"
            f"<p>Inline-бот MCUB: <b>{'доступен' if available else 'не настроен'}</b>"
            + (f" @{html.escape(str(username))}" if username else "")
            + "</p><p>Автоматизация через Mini App BotFather и Telegram "
              "Serverless из MCUB недоступна — это возможности Hotaru на "
              "GoyGram. В MCUB бот настраивается его собственным механизмом; "
              "rich-формы Hotaru работают через этого бота.</p>"
              f"<p>Диалог с @BotFather вручную по шагам: "
              f"команды для /setcommands: <code>{self._p()}im</code>, "
              f"<code>{self._p()}um</code>, <code>{self._p()}man</code>. "
              f"Ничего молча не отправляю BotFather без твоего подтверждения.</p>")

    @command("hupdate", doc_ru="Проверка обновлений MCUB-fork")
    async def cmd_hupdate(self, event: Event) -> None:
        aiohttp = _get_aiohttp()
        if aiohttp is None:
            await self.edit(event, "aiohttp не установлен", as_html=True)
            return
        try:
            async with _pinned_session(aiohttp, 30) as session:
                async with session.get(
                        "https://api.github.com/repos/hairpin01/"
                        "MCUB-fork/commits/main") as resp:
                    data = await resp.json()
            sha = str(data.get("sha") or "")[:7]
            message = html.escape(
                str((data.get("commit") or {}).get("message") or "")[:200])
        except Exception as exc:
            await self.edit(event, f"❌ Проверка: {html.escape(str(exc)[:300])}",
                            as_html=True)
            return
        confirm = self._rich_button("Подтвердить", self._cb_update_confirm,
                                    (sha,), "success")
        skip = self._rich_button("Пропустить", self._cb_install_cancel,
                                 ("update",), "danger")
        await self._show_form(
            event,
            f"<p>⬆️ <b>MCUB-fork main</b> <code>{sha}</code></p>"
            f"<blockquote>{message}</blockquote>"
            f"<p>Обновление самого MCUB делается его механизмом в Termux; "
            f"здесь — подтверждение и напоминание сделать бэкап "
            f"(<code>{self._p()}backup</code>).</p>"
            f"<tg-button-row align=\"left\">{confirm}{skip}</tg-button-row>")

    async def _cb_update_confirm(self, call: Any, sha: str) -> None:
        await self._cb_answer(call, "Подтверждено")
        await self._refresh(
            call,
            f"<p>✅ Обновление до <code>{html.escape(sha)}</code> подтверждено. "
            f"Сначала бэкап, потом обновление MCUB в Termux его способом.</p>")


    @command("hcatalog", doc_ru="Каталог Classic-модулей Hotaru (GitHub)")
    async def cmd_hcatalog(self, event: Event) -> None:
        arg = self.args_raw(event).strip()
        if arg.startswith("http"):
            await self.cmd_ld(event)
            return
        aiohttp = _get_aiohttp()
        if aiohttp is None:
            await self.edit(event, "aiohttp не установлен", as_html=True)
            return
        try:
            async with _pinned_session(aiohttp, 30) as session:
                async with session.get(
                        "https://api.github.com/repos/HotaruProject/Hotaru/"
                        "git/trees/main?recursive=1") as resp:
                    data = await resp.json()
            paths = [str(t.get("path")) for t in data.get("tree") or []
                     if str(t.get("path", "")).endswith((".hmod", ".py"))
                     and ("module" in str(t.get("path", "")).lower()
                          or "constellation" in str(t.get("path", "")).lower())][:30]
        except Exception as exc:
            await self.edit(event, f"❌ Каталог: {html.escape(str(exc)[:300])}",
                            as_html=True)
            return
        rows = "".join(f"<tr><td><code>{html.escape(x)}</code></td></tr>"
                       for x in paths) or \
            "<tr><td>В репозитории Hotaru готовых .hmod не нашлось — ставь по URL: " \
            f"<code>{self._p()}im https://…/module.hmod</code></td></tr>"
        await self._show_form(event,
            f"<p>📦 <b>Каталог Hotaru</b></p><hr/>"
            f"<table bordered compact>{rows}</table>"
            f"<p>Установка по прямой ссылке: <code>{self._p()}im https://…</code> "
            f"— дальше Capability Consent, без подтверждения ничего не встанет.</p>")
