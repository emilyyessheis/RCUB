# RCUB internal Hotaru compat (loader/.im), not a user module.
"""Hotaru compat inside RCUB loader.

Что внутри:
- Загрузчик .hmod: Classic (один .py с HOTARU = {...} первым statement)
  и SDK-пакеты (TAR.ZST / TAR.GZ / ZIP с hotaru.toml или manifest.json,
  многофайловые, Cogs в стиле hotaru_sdk через встроенный шим).
- Capability Consent: rich-форма с правами из манифеста
  (mt/state/net/files/shell/events), Подтвердить/Отмена.
  Без подтверждения модуль не активируется. Fail-closed.
- НЕ песочница: AST-проверка импортов/обходов по правам
  (эвристика, не изоляция), ctx.state (постоянное
  KV-пространство модуля), ctx.files (изолированная папка),
  ctx.net / ctx.shell только при выданных правах.
- Ядра-маршрутизаторы событий: Photo (параллельно), Xray
  (последовательно внутри чата), Router (распределение), Compat
  (чужие форматы манифеста). Формат .hkernel с подтверждением,
  15-секундным таймером и проверкой владельца, откат ядра.
- Бэкапы .hbk: собственный формат RCUB (HBKM1), НЕ совместим
  с апстримными HBK2/HBK3/HBK4 (те честно отклоняются).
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
import collections
import inspect
import shlex
import threading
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
from datetime import timedelta
from pathlib import Path
from typing import Any, Literal, Union, get_args, get_origin, get_type_hints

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
    # Dynamic-import / code-exec machinery is a capability bypass:
    # it needs the same consent as a host shell.
    "importlib": "shell", "ctypes": "shell", "multiprocessing": "shell",
    "pty": "shell", "runpy": "shell", "pkgutil": "shell",
    "code": "shell", "codeop": "shell",
}
# Bare names that defeat the import check (eval/exec/compile/
# __import__/globals...) require the shell capability too.
BLOCKED_NAMES = {
    "eval": "shell", "exec": "shell", "compile": "shell",
    "__import__": "shell", "globals": "shell", "vars": "shell",
}
# Dunder traversal out of the ctx surface (x.__class__.__subclasses__
# etc.) likewise.
BLOCKED_ATTRS = {
    "__class__", "__subclasses__", "__globals__", "__builtins__",
    "__import__", "__loader__", "__spec__", "__code__", "__closure__",
}
RESERVED_PACKAGE_NAMES = {
    "hotaru", "hotaru_sdk", "relay", "goygram",
    "sitecustomize", "usercustomize",
}
SDK_PACKAGE_ROOTS = {"src", "assets", "locales", "migrations", "wheels"}
MAX_PACKAGE_TOTAL = 256 * 1024 * 1024
MAX_PACKAGE_CODE = 64 * 1024 * 1024
MAX_PACKAGE_META = 8 * 1024 * 1024
MAX_PACKAGE_FILE = 64 * 1024 * 1024


def _safe_package_path(name: str, sdk: bool = False) -> str:
    """Upstream bundle.safe_path, adapted: SDK packages may only
    carry hotaru.toml/hotaru.lock plus src/assets/locales/
    migrations/wheels; classic bundles get the same traversal /
    reserved-name rules without the root restriction."""
    name = str(name).replace("\\", "/").lstrip("/")
    parts = name.split("/")
    if (len(name.encode()) > 255 or len(parts) > 24 or not name
            or any(not part or part in (".", "..")
                   or part.startswith(".") or ":" in part
                   or not part.isprintable() for part in parts)):
        raise ValueError(f"недопустимый путь в пакете: {name!r}")
    if parts[0].removesuffix(".py") in RESERVED_PACKAGE_NAMES:
        raise ValueError(f"зарезервированное имя в пакете: {name}")
    if sdk:
        if name not in ("hotaru.toml", "hotaru.lock"):
            if len(parts) < 2 or parts[0] not in SDK_PACKAGE_ROOTS:
                raise ValueError(f"неизвестный корень пакета: {name}")
            if parts[0] in ("src", "migrations") \
                    and not name.endswith(".py"):
                raise ValueError(f"ожидался .py: {name}")
            if parts[0] == "wheels" and (len(parts) != 2
                                         or not name.endswith(".whl")):
                raise ValueError(f"ожидался wheels/*.whl: {name}")
            if parts[0] == "locales" and (len(parts) != 2
                                          or not name.endswith(".json")):
                raise ValueError(f"ожидался locales/*.json: {name}")
    return name


def _validate_config_value(key, spec, value):
    """config_schema type validation/coercion. Raises ValueError
    with a user-facing message; tolerant of unknown spec shapes."""
    if not isinstance(spec, dict):
        return value
    kind = str(spec.get("type") or "").lower()
    choices = spec.get("choices") or spec.get("options")
    if choices is not None and value not in choices:
        raise ValueError(f"{key}: допустимые значения {list(choices)}")
    try:
        if kind in ("int", "integer"):
            if isinstance(value, bool):
                raise ValueError
            value = int(value)
        elif kind in ("float", "number"):
            value = float(value)
        elif kind in ("bool", "boolean"):
            if isinstance(value, str):
                low = value.strip().lower()
                if low in ("1", "true", "yes", "on"):
                    value = True
                elif low in ("0", "false", "no", "off"):
                    value = False
                else:
                    raise ValueError
            else:
                value = bool(value)
        elif kind in ("str", "string", "text"):
            value = str(value)
        elif kind in ("list", "array"):
            if not isinstance(value, list):
                raise ValueError
        elif kind in ("dict", "object"):
            if not isinstance(value, dict):
                raise ValueError
    except (TypeError, ValueError):
        raise ValueError(f"{key}: ожидался тип {kind or 'по схеме'}")
    for bound, is_min in (("min", True), ("minimum", True),
                          ("max", False), ("maximum", False)):
        limit = spec.get(bound)
        if isinstance(limit, (int, float)) \
                and isinstance(value, (int, float)) \
                and not isinstance(value, bool):
            if is_min and value < limit:
                raise ValueError(f"{key}: минимум {limit}")
            if not is_min and value > limit:
                raise ValueError(f"{key}: максимум {limit}")
    return value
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
    caps = [str(c).strip().lower() for c in _caps_raw if str(c).strip()]
    _unknown_caps = sorted(set(caps) - set(CAPABILITIES))
    if _unknown_caps:
        raise ValueError(
            "манифест: неизвестные capabilities "
            + ", ".join(_unknown_caps)
            + " (известны: " + ", ".join(sorted(CAPABILITIES)) + ")")
    caps = sorted(set(caps))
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
    """Fail-closed heuristic: импорты и обходы по правам.

    This is a consent gate, not a sandbox: it catches direct
    imports, dynamic import machinery (importlib/__import__/
    runpy), code execution (eval/exec/compile), globals()/vars()
    and dunder traversal (x.__class__...), plus getattr() with a
    literal banned attribute. Determined obfuscation (string
    building, chr() joins) can still evade static analysis; the
    consent form says so. Returns violation strings."""
    bad = []
    tree = ast.parse(source)

    def need(name, cap):
        if cap and cap not in capabilities:
            bad.append(f"{name} требует capability {cap}")

    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            for alias in node.names:
                need(alias.name.split(".")[0],
                     BLOCKED_IMPORTS.get(alias.name.split(".")[0]))
        elif isinstance(node, ast.ImportFrom) and node.module \
                and not node.level:
            root = node.module.split(".")[0]
            need(root, BLOCKED_IMPORTS.get(root))
            for alias in node.names:
                need(alias.name, BLOCKED_NAMES.get(alias.name))
        elif isinstance(node, ast.Name):
            need(node.id, BLOCKED_NAMES.get(node.id)
                 or ("files" if node.id == "open" else None))
        elif isinstance(node, ast.Attribute):
            if node.attr in BLOCKED_ATTRS:
                need(node.attr, "shell")
        elif isinstance(node, ast.Call) and isinstance(
                node.func, ast.Name) and node.func.id == "getattr" \
                and len(node.args) >= 2 and isinstance(
                node.args[1], ast.Constant) \
                and isinstance(node.args[1].value, str):
            attr = node.args[1].value
            if attr in BLOCKED_ATTRS or attr in BLOCKED_NAMES:
                need(f"getattr(..., {attr!r})", "shell")
        elif isinstance(node, ast.Constant) \
                and isinstance(node.value, str) \
                and node.value in BLOCKED_IMPORTS:
            # "os" as a bare literal is how __import__("os") and
            # importlib.import_module("os") start; flag only when
            # dynamic-import machinery is also present (checked
            # above via its own name), so plain strings in help
            # text stay legal. Handled by BLOCKED_NAMES/imports.
            pass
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
    if blob[:4] in (b"HBK2", b"HBK3", b"HBK4"):
        # Upstream backup (NaCl secretstream XChaCha20-Poly1305 +
        # AES-GCM manifest); RCUB has no libsodium dependency and
        # its registry/state layout differs, so say so plainly
        # instead of failing as "wrong password".
        raise ValueError(
            "это .hbk апстримного Hotaru (HBK2/HBK3/HBK4): RCUB "
            "его не восстанавливает, нужен сам Hotaru. Бэкапы "
            "RCUB имеют формат HBKM1 и обратно тоже не "
            "совместимы с апстримом")
    if not blob.startswith(b"HBKM1") or len(blob) < 5 + 16 + 16 + 32:
        raise ValueError("не .hbk бэкап Hotaru (RCUB)")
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
class SDKError(RuntimeError):
    pass


class ArgumentError(SDKError, ValueError):
    pass


class CheckFailed(SDKError, PermissionError):
    pass


class _CogCommand:
    def __init__(self, func, name=None, aliases=()):
        self.func, self.name = func, name or func.__name__
        self.aliases = tuple(aliases)


def _tag_sdk(func, kind, name=None, args=(), opts=None):
    func.__hotaru_sdk__ = (kind, name or func.__name__,
                           tuple(args), dict(opts or {}))
    return func


def _sdk_command(name=None, aliases=(), **kwargs):
    if callable(name):
        func, name = name, None
        func.__hotaru_command__ = _CogCommand(func, None, aliases)
        return _tag_sdk(func, "command", func.__name__,
                        opts={"aliases": tuple(aliases), **kwargs})
    aliases = tuple(aliases) + tuple(kwargs.get("alias") or ())
    def deco(func):
        func.__hotaru_command__ = _CogCommand(
            func, name or kwargs.get("name"), aliases)
        func.__hotaru_opts__ = kwargs
        return _tag_sdk(func, "command",
                        name or kwargs.get("name") or func.__name__,
                        opts={"aliases": aliases, **kwargs})
    return deco


def _sdk_watcher(name=None, **kwargs):
    if callable(name):
        name.__hotaru_watcher__ = name.__name__
        name.__hotaru_listener_event__ = kwargs.get("event", "message")
        return _tag_sdk(name, "watcher", name.__name__,
                        args=(kwargs.get("event", "message"),))
    def deco(func):
        func.__hotaru_watcher__ = name or func.__name__
        func.__hotaru_listener_event__ = kwargs.get("event", "message")
        return _tag_sdk(func, "watcher", name or func.__name__,
                        args=(kwargs.get("event", "message"),))
    return deco


def _sdk_task(interval=60.0, seconds=None, name=None, **kwargs):
    if callable(interval):
        func = interval
        func.__hotaru_task__ = 60.0
        return _tag_sdk(func, "task", func.__name__,
                        opts={"seconds": 60.0})
    secs = float(seconds if seconds is not None else interval)
    def deco(func):
        func.__hotaru_task__ = secs
        return _tag_sdk(func, "task", name or func.__name__,
                        opts={"seconds": secs})
    return deco


def _sdk_listener(event="message", name=None):
    def deco(func):
        func.__hotaru_watcher__ = name or func.__name__
        func.__hotaru_listener_event__ = event
        return _tag_sdk(func, "watcher", name or func.__name__,
                        args=(event,))
    return deco


def _sdk_named(kind):
    """group/subcommand/screen/subscribe/inline/bot_command/
    guest_command/service/error/before_invoke/after_invoke/
    callback: real tags the dispatcher collects and routes."""
    def factory(*args, **kwargs):
        name = kwargs.pop("name", None)
        if args and isinstance(args[0], str) and kind != "subscribe":
            # subcommand("parent") / service("name") /
            # group("name") / screen("name") positional forms
            if kind in ("subcommand",):
                pass  # args[0] is the parent, kept in args
            elif name is None:
                name, args = args[0], args[1:]
        if args and callable(args[0]) and len(args) == 1:
            func = args[0]
            setattr(func, "__hotaru_%s__" % kind, func.__name__)
            return _tag_sdk(func, kind, func.__name__, opts=kwargs)
        def deco(func):
            setattr(func, "__hotaru_%s__" % kind,
                    name or func.__name__)
            func.__hotaru_opts__ = kwargs
            return _tag_sdk(func, kind, name or func.__name__,
                            args=args, opts=kwargs)
        return deco
    return factory


def _rule(kind, value):
    def deco(func):
        func.__hotaru_rules__ = [
            *getattr(func, "__hotaru_rules__", []), (kind, value)]
        return func
    return deco


def _sdk_cooldown(rate, *, seconds):
    if rate < 1 or seconds <= 0:
        raise ValueError("Positive cooldown required")
    return _rule("cooldown", (int(rate), float(seconds)))


def _sdk_concurrency(limit):
    if limit < 1:
        raise ValueError("Positive concurrency required")
    return _rule("concurrency", threading.BoundedSemaphore(int(limit)))


def _sdk_check(predicate):
    return _rule("check", predicate)


def _sdk_owner_only():
    return _rule("check", lambda ctx: ctx.is_owner)


def _sdk_private_only():
    return _rule("check", lambda ctx: (ctx.chat_id or 0) > 0)


def _sdk_group_only():
    return _rule("check", lambda ctx: (ctx.chat_id or 0) < 0)


def _sdk_field(*, default=None, **kwargs):
    return default


class SdkConfig:
    """hotaru_sdk Config: typed fields filled from ctx.config."""
    def __init__(self, ctx):
        try:
            hints = get_type_hints(type(self))
        except Exception:
            hints = {}
        config = ctx.config if ctx is not None else {}
        for key in hints:
            setattr(self, key,
                    config.get(key, getattr(type(self), key, None)))


class Extension:
    def __init__(self, proxy, name):
        self._proxy, self.name = proxy, name

    async def call(self, method, value=""):
        return await self._proxy.call(self.name, method, value)

    def __getattr__(self, method):
        async def _call(value=""):
            return await self._proxy.call(self.name, method, value)
        return _call


class Extensions:
    """ctx.extensions / ctx.ext: services provided by other
    installed modules (@service) plus subscribe peek/ack queues."""
    def __init__(self, owner, module_id):
        self._owner, self._module_id = owner, module_id

    def has(self, name):
        return self._owner._hotaru_service(name) is not None

    def get(self, name):
        if not self.has(name):
            raise SDKError(f"Missing service {name}")
        return Extension(self, name)

    async def call(self, name, method, value=""):
        found = self._owner._hotaru_service(name)
        if found is None:
            raise SDKError(f"Missing service {name}")
        provider_id, func = found
        manifest = (self._owner._modules.get(provider_id)
                    or {}).get("manifest") or {}
        ctx = ModuleContext(
            self._owner, provider_id, None,
            manifest.get("capabilities") or [],
            manifest.get("lexicon") or {},
            config=await self._owner._module_config(provider_id))
        result = func(ctx, method, value) \
            if len(inspect.signature(func).parameters) >= 3 \
            else func(ctx, value)
        if inspect.isawaitable(result):
            result = await result
        return result

    async def peek(self, service, event):
        queue = self._owner._ext_queues.get(
            (self._module_id, str(event))) or []
        return queue[0] if queue else None

    async def ack(self, service, event, event_id):
        queue = self._owner._ext_queues.get(
            (self._module_id, str(event))) or []
        self._owner._ext_queues[(self._module_id, str(event))] = [
            item for item in queue if item.get("id") != event_id]


class ArgsTuple(tuple):
    """ctx.args: upstream tuple of words, but str()/split() keep
    the raw string so classic modules written against the old
    string ctx.args keep working."""
    def __new__(cls, raw=""):
        words = tuple(str(raw or "").split())
        obj = super().__new__(cls, words)
        obj._raw = str(raw or "")
        return obj

    def __str__(self):
        return self._raw

    def split(self, *args):
        return self._raw.split(*args)

    def strip(self, *args):
        return self._raw.strip(*args)

    def __bool__(self):
        return bool(self._raw)


async def _convert_arg(ctx, text, target):
    """Upstream hotaru_sdk._convert semantics."""
    if target in (str, Any, inspect.Parameter.empty):
        return text
    origin = get_origin(target)
    if origin is Union or str(origin) == "types.UnionType" \
            or origin is not None and type(None) in get_args(target) \
            and len(get_args(target)) > 1 and origin is Union:
        for option in get_args(target):
            if option is type(None):
                continue
            try:
                return await _convert_arg(ctx, text, option)
            except (ArgumentError, ValueError):
                continue
        raise ArgumentError(text)
    # X | Y union types
    import types as _types
    if isinstance(target, _types.UnionType):
        for option in get_args(target):
            if option is type(None):
                continue
            try:
                return await _convert_arg(ctx, text, option)
            except (ArgumentError, ValueError):
                continue
        raise ArgumentError(text)
    if origin is Literal:
        for option in get_args(target):
            if str(option) == text:
                return option
        raise ArgumentError(f"{text} ∉ {get_args(target)}")
    if target is timedelta:
        units = {"s": 1, "m": 60, "h": 3600, "d": 86400, "w": 604800}
        parts = re.findall(r"(\d+)([smhdw])", text)
        if not parts or "".join(n + u for n, u in parts) != text:
            raise ArgumentError(text)
        return timedelta(seconds=sum(
            int(n) * units[u] for n, u in parts))
    if target is bool:
        if text.lower() not in ("1", "0", "true", "false",
                                 "yes", "no", "on", "off"):
            raise ArgumentError(text)
        return text.lower() in ("1", "true", "yes", "on")
    if hasattr(target, "convert"):
        result = target.convert(ctx, text)
        return await result if inspect.isawaitable(result) else result
    return target(text)


async def _typed_args(func, ctx, raw_args):
    """Convert shlex words by annotations (upstream _args).
    Returns (args, kwargs) for params after ctx, or None when
    the handler uses the legacy (ctx, invocation) shape."""
    try:
        params = list(inspect.signature(func).parameters.values())
    except (TypeError, ValueError):
        return None
    rest = params[1:]
    if not rest:
        return [], {}
    if len(rest) == 1 and rest[0].name in (
            "invocation", "inv", "event", "message"):
        return None
    try:
        hints = get_type_hints(func)
    except Exception:
        hints = {}
    try:
        words = shlex.split(raw_args or "")
    except ValueError as exc:
        raise ArgumentError(str(exc))
    args, kwargs = [], {}
    for param in rest:
        target = hints.get(param.name, str)
        if param.kind == param.VAR_POSITIONAL:
            args.extend([await _convert_arg(ctx, word, target)
                         for word in words])
            words.clear()
            continue
        if param.kind == param.VAR_KEYWORD:
            continue
        if not words:
            if param.default is not param.empty:
                continue
            raise ArgumentError(param.name)
        if param.kind == param.KEYWORD_ONLY:
            kwargs[param.name] = await _convert_arg(
                ctx, " ".join(words), target)
            words.clear()
        else:
            args.append(await _convert_arg(
                ctx, words.pop(0), target))
    if words:
        raise ArgumentError(" ".join(words))
    return args, kwargs


class Cog:
    """hotaru_sdk Cog: подкласс без аргументов, self.module после
    add_cog, cog_load/cog_unload хуки."""

    def __init__(self, ctx=None):
        self.ctx = ctx
        self._module = None
        self._app = None

    @property
    def module(self):
        if self._module is None:
            raise SDKError("Cog has not been added to a Module")
        return self._module

    async def cog_load(self):
        pass

    async def cog_unload(self):
        pass


class SdkModule:
    """hotaru_sdk Module: cogs/services, setup/teardown.
    teardown() is the module's own hook; the loader calls
    cog_unload on cogs (reversed) before it, like upstream."""

    def __init__(self):
        self.cogs = {}
        self.services = {}
        self._locales = {}

    async def add_cog(self, cog):
        name = type(cog).__name__
        if name in self.cogs:
            raise SDKError("duplicate cog %s" % name)
        cog._module = self
        cog._app = self
        await cog.cog_load()
        self.cogs[name] = cog

    def get_cog(self, name):
        return self.cogs.get(name)

    async def setup(self):
        pass

    async def teardown(self):
        pass


class _SdkUi:
    """hotaru_sdk.ui minimal surface: View/Button containers whose
    bind() produces RCUB inline buttons when possible."""
    class Action:
        def __init__(self, label, style=None, row=0, callback=None):
            self.label, self.style = label, style
            self.row, self.callback = row, callback

    @staticmethod
    def button(*, label, style=None, row=0, callback=None):
        return _SdkUi.Action(label, style, row, callback)

    class View:
        def __init__(self, *actions):
            self.actions = list(actions)

        def add(self, action):
            self.actions.append(action)
            return self

        def bind(self, raw=None):
            return [[{"text": a.label,
                      "callback": a.callback or a.label}]
                    for a in self.actions]

    Pagination = View
    Confirmation = View
    Toggle = View
    Progress = View


def make_hotaru_sdk_shim() -> types.ModuleType:
    mod = types.ModuleType("hotaru_sdk")
    mod.__version__ = "1.0.0"
    mod.Cog = Cog
    mod.Module = SdkModule
    mod.Config = SdkConfig
    mod.field = _sdk_field
    mod.Extension = Extension
    mod.Extensions = Extensions
    mod.command = _sdk_command
    mod.watcher = _sdk_watcher
    mod.listener = _sdk_listener
    mod.task = _sdk_task
    mod.schedule = _sdk_task
    mod.cooldown = _sdk_cooldown
    mod.concurrency = _sdk_concurrency
    mod.check = _sdk_check
    mod.owner_only = _sdk_owner_only
    mod.private_only = _sdk_private_only
    mod.group_only = _sdk_group_only
    for kind in ("group", "subcommand", "screen", "subscribe",
                 "inline", "bot_command", "guest_command", "service",
                 "error", "before_invoke", "after_invoke"):
        setattr(mod, kind, _sdk_named(kind))
    mod.Context = ModuleContext
    mod.ModuleContext = ModuleContext
    mod.Attachment = Attachment
    mod.Invocation = types.SimpleNamespace
    mod.loop = _sdk_task
    mod.inline_handler = _sdk_named("inline")
    mod.callback_handler = _sdk_named("callback")
    mod.SDKError = SDKError
    mod.ArgumentError = ArgumentError
    mod.CheckFailed = CheckFailed
    mod.ui = _SdkUi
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

    def __init__(self, owner: "Hotaru", module_id: str,
                 capabilities=("state",)):
        self._owner, self._id = owner, module_id
        self._caps = tuple(capabilities or ())
        self._cache = None

    def _ensure(self):
        if "state" not in self._caps:
            raise PermissionError("нужна capability state")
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


class _TgGateway:
    """ctx.tg: every method requires the mt capability;
    download destinations are confined to the module folder;
    raw MTProto call() is honestly unavailable (no channel in
    the loader for arbitrary MTProto functions)."""
    def __init__(self, ctx):
        self._ctx = ctx
        self._owner = ctx._owner
        self._caps = ctx.capabilities

    def _require(self):
        if "mt" not in self._caps:
            raise PermissionError("нужна capability mt")

    async def send_message(self, chat_id: int, text: str, **kwargs):
        self._require()
        return await self._owner.client.send_message(
            chat_id, text, **kwargs)

    async def get_entity(self, peer):
        self._require()
        return await self._owner.client.get_entity(peer)

    async def get_messages(self, peer, **kwargs):
        self._require()
        return await self._owner.client.get_messages(peer, **kwargs)

    async def get_me(self):
        self._require()
        return await self._owner.client.get_me()

    async def edit_message(self, peer, message_id, text, **kwargs):
        self._require()
        return await self._owner.client.edit_message(
            peer, message_id, text, **kwargs)

    async def delete_messages(self, peer, message_ids, **kwargs):
        self._require()
        return await self._owner.client.delete_messages(
            peer, message_ids, **kwargs)

    async def send_file(self, peer, file, **kwargs):
        self._require()
        if isinstance(file, (str, os.PathLike)) \
                and Path(str(file)).is_file():
            resolved = Path(str(file)).resolve()
            if self._ctx.module_dir.resolve() not in resolved.parents:
                raise PermissionError(
                    "tg.send_file: локальный файл вне папки модуля")
            file = str(resolved)
        return await self._owner.client.send_file(peer, file, **kwargs)

    async def download_file(self, ref=None, destination=None, **kwargs):
        self._require()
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
        name = getattr(getattr(msg, "file", None), "name", None) \
            or "file.bin"
        path = self._ctx._confine_dest(destination, name)
        path.write_bytes(data)
        return str(path)

    download_media = download_file

    async def call(self, method: str, kwargs: dict | None = None):
        self._require()
        lowered = str(method).lower()
        if lowered.startswith(("auth.", "phone.", "payments.",
                               "wallet.")) or "secret" in lowered:
            raise PermissionError("метод запрещён политикой Hotaru")
        raise RuntimeError(
            "raw MTProto ctx.tg.call(%s) в RCUB недоступен: у "
            "loader нет канала произвольных MTProto-функций "
            "(upstream cap mt идёт через relay с blocklist). "
            "Доступны ctx.tg.send_message/edit_message/"
            "delete_messages/get_messages/get_entity/get_me/"
            "send_file/download_file и ctx.cap('fetch', ...)"
            % method)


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
        self._ext_queues: dict[tuple[str, str], list] = {}
        self._cooldowns: dict[tuple, collections.deque] = {}
        self._lifecycle: dict[str, list] = {}
        self._migrated: set[str] = set()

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

    def _module_brief(self, module_id: str) -> dict:
        entry = self._modules.get(module_id) or {}
        manifest = entry.get("manifest") or {}
        digest = ""
        module_dir = self._home() / "modules" / module_id
        if module_dir.is_dir():
            hasher = hashlib.sha256()
            for path in sorted(module_dir.rglob("*")):
                if path.is_file() and "files" not in path.parts \
                        and "workspace" not in path.parts:
                    hasher.update(str(
                        path.relative_to(module_dir)).encode())
                    hasher.update(path.read_bytes())
            digest = hasher.hexdigest()
        return {"module_id": module_id,
                "name": manifest.get("name"),
                "version": manifest.get("version"),
                "enabled": bool(entry.get("enabled")),
                "capabilities": list(
                    manifest.get("capabilities") or []),
                "commands": list(manifest.get("commands") or []),
                "digest": digest}

    def _hotaru_service(self, name: str):
        """(provider_id, func) for @service handlers, or None."""
        for module_id, entry in self._modules.items():
            if not entry.get("enabled"):
                continue
            try:
                handlers = self._load_module_code(module_id)
            except Exception:
                continue
            func = (handlers.get("__services__") or {}).get(
                str(name))
            if func is not None:
                return module_id, func
        return None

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
    def _unpack_bundle(self, data: bytes):
        """SDK-пакет TAR.ZST/TAR.GZ/ZIP -> (манифест, исходники,
        все файлы пакета {путь: bytes}).

        Whole package is preserved: assets/, locales/,
        migrations/, wheels/, hotaru.toml/hotaru.lock are kept,
        not just .py. Paths go through _safe_package_path
        (upstream bundle rules for SDK packages), symlinks and
        reserved names are rejected, code/meta/total limits
        enforced."""
        files: dict[str, bytes] = {}

        def _add(name, blob):
            if name.endswith("/"):
                return
            files[name] = blob
            if len(files) > MAX_FILES:
                raise ValueError("слишком много файлов в пакете")
            if len(blob) > MAX_PACKAGE_FILE:
                raise ValueError("файл в пакете слишком большой: "
                                 + name)
            if sum(len(v) for v in files.values()) \
                    > MAX_PACKAGE_TOTAL:
                raise ValueError("пакет слишком большой в распаковке")

        if data[:4] == b"PK\x03\x04":
            import zipfile
            with zipfile.ZipFile(io.BytesIO(data)) as zf:
                for info in zf.infolist():
                    if info.is_dir():
                        continue
                    # unix symlink entries carry S_IFLNK in the
                    # high external_attr bits
                    if (info.external_attr >> 16) & 0o170000 \
                            == 0o120000:
                        raise ValueError(
                            "symlink в пакете: " + info.filename)
                    _add(info.filename, zf.read(info.filename))
        else:
            raw = data
            if data[:4] == b"\x28\xb5\x2f\xfd":  # zstd magic
                try:
                    import zstandard
                except Exception:
                    raise ValueError(
                        "TAR.ZST: нужен пакет zstandard "
                        "(pip install zstandard), либо переупакуй "
                        "в .tar.gz/.zip")
                raw = zstandard.ZstdDecompressor().decompress(
                    data, max_output_size=MAX_PACKAGE_TOTAL)
            import tarfile
            with tarfile.open(fileobj=io.BytesIO(raw)) as tf:
                for member in tf.getmembers():
                    if member.issym() or member.islnk():
                        raise ValueError(
                            "link в пакете: " + member.name)
                    if not member.isfile():
                        continue
                    extracted = tf.extractfile(member)
                    if extracted:
                        _add(member.name, extracted.read())
        # strip a single wrapping top folder (repo tarballs)
        tops = {name.split("/")[0] for name in files}
        if len(tops) == 1 and not any(
                name.rsplit("/", 1)[-1] in (
                    "hotaru.toml", "manifest.json", "hotaru.json")
                and "/" not in name for name in files):
            top = next(iter(tops)) + "/"
            if any(name.startswith(top) and name[len(top):]
                   .rsplit("/", 1)[-1] in (
                       "hotaru.toml", "manifest.json")
                   for name in files):
                files = {name[len(top):]: blob
                         for name, blob in files.items()
                         if name.startswith(top)}
        manifest = None
        sdk_package = any(name.rsplit("/", 1)[-1] == "hotaru.toml"
                          for name in files)
        for name, blob in files.items():
            base = name.rsplit("/", 1)[-1]
            if base == "hotaru.toml":
                manifest = parse_hotaru_toml(
                    blob.decode("utf-8", "replace"))
            elif base in ("manifest.json", "hotaru.json") \
                    and manifest is None:
                manifest = build_manifest(json.loads(blob.decode()))
        if manifest is None:
            raise ValueError("в пакете нет hotaru.toml/manifest.json")
        seen = set()
        code_size = meta_size = 0
        clean: dict[str, bytes] = {}
        for name, blob in files.items():
            safe = _safe_package_path(name, sdk=sdk_package)
            if safe.casefold() in seen:
                raise ValueError("дубль пути в пакете: " + safe)
            seen.add(safe.casefold())
            if safe.startswith(("src/", "migrations/")) \
                    or safe.endswith(".py"):
                code_size += len(blob)
            elif not safe.startswith(("assets/", "wheels/")):
                meta_size += len(blob)
            clean[safe] = blob
        if code_size > MAX_PACKAGE_CODE:
            raise ValueError("код пакета больше лимита 64 МиБ")
        if meta_size > MAX_PACKAGE_META:
            raise ValueError("метаданные пакета больше лимита 8 МиБ")
        sources = {n: b.decode("utf-8", "replace")
                   for n, b in clean.items() if n.endswith(".py")
                   and not n.startswith("migrations/")}
        if not sources:
            raise ValueError("в пакете нет .py файлов")
        return manifest, sources, clean

    def _install_requires(self, manifest: dict) -> None:
        """Manifest requires -> pip via the sidecar installer.

        Bundled wheels/ in the package are preferred: a
        requirement satisfied by a bundled wheel is NOT pip
        installed (wheels are put on sys.path at load instead).
        Reserved names (hotaru/hotaru_sdk/relay/goygram/...)
        are refused. Anything actually pip-installed goes into
        the shared sidecar environment — recorded on the
        manifest entry and warned about in the consent form;
        there is no per-module venv in RCUB."""
        requires = [str(r) for r in manifest.get("requires") or []]
        if not requires:
            return
        module_dir = self._home() / "modules" / manifest["id"]
        wheel_names = {
            re.split(r"[-_]", path.name)[0].lower().replace("_", "-")
            for path in (module_dir / "wheels").glob("*.whl")} \
            if (module_dir / "wheels").is_dir() else set()
        todo = []
        for req in requires:
            name = re.split(r"[<>=!~\[; ]", req)[0].strip().lower() \
                .replace("_", "-")
            if name.replace("-", "_") in RESERVED_PACKAGE_NAMES:
                self.log.warning(
                    "Hotaru %s: reserved dependency refused: %s",
                    manifest["id"], req)
                continue
            if name in wheel_names:
                continue
            todo.append(req)
        if not todo:
            return
        installer = globals().get("_rcub_install_packages")
        if callable(installer):
            try:
                installer(todo)
                entry = self._modules.get(manifest["id"])
                if entry is not None:
                    entry["pip_installed"] = sorted(set(
                        entry.get("pip_installed") or []) | set(todo))
                self.log.warning(
                    "Hotaru %s: pip-installed into shared sidecar: "
                    "%s", manifest["id"], ", ".join(todo))
            except Exception as exc:
                self.log.warning(
                    "Hotaru %s: pip install failed: %s",
                    manifest["id"], exc)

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
            + f"<table bordered compact><tr><th>Право</th><th>Что даёт</th></tr>"
            f"{caps}</table>{warn}"
            f"<blockquote>⚠️ .hmod — обычный Python-код с твоими правами, "
            f"как .py модуль. Песочницы (namespace/seccomp, как в "
            f"апстримном Hotaru) в RCUB НЕТ: capability — "
            f"информирование и проверка известных обходов, не "
            f"изоляция; обфусцированный код может обойти "
            f"AST-проверку.</blockquote>"
            + ("<blockquote>⚠️ shell: команды выполняются на хосте "
               "с твоими правами, без jail и без запрета сети; "
               "ограничены только cwd (workspace модуля) и "
               "окружение (секреты RCUB не наследуются).</"
               "blockquote>"
               if "shell" in manifest["capabilities"] else "")
            + ("<blockquote>⚠️ pip-зависимости встанут в общий "
               "sidecar RCUB, не в изолированное окружение "
               "модуля.</blockquote>"
               if manifest.get("requires") else "")
            + f"<tg-button-row align=\"left\">{confirm}{cancel}</tg-button-row>")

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
                package_files = {"main.py": data}
            else:
                manifest, sources, package_files = \
                    self._unpack_bundle(data)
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
            "manifest": manifest, "sources": sources,
            "files": package_files, "signature": sig_state,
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
        for name, blob in (pending.get("files") or {}).items():
            try:
                safe = _safe_package_path(
                    name, sdk=any(
                        n.rsplit("/", 1)[-1] == "hotaru.toml"
                        for n in pending.get("files") or {}))
            except ValueError:
                continue
            target = module_dir / safe
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(blob)
        await asyncio.to_thread(self._install_requires, manifest)
        self._modules[manifest["id"]] = {
            "manifest": manifest, "enabled": True,
            "installed": int(time.time()),
        }
        await self._save_registry()
        try:
            await self._apply_migrations(manifest)
        except Exception as exc:
            self.log.warning("Hotaru migrations %s: %s",
                             manifest["id"], exc)
        self._migrated.add(manifest["id"])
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
            for q in _dir0.rglob("*.py")
            if "files" not in q.parts
            and "workspace" not in q.parts
            and "migrations" not in q.parts)) if _dir0.is_dir() else ()
        if _cache.get(module_id, (None,))[0] == _stamp:
            return _cache[module_id][1]
        manifest = entry["manifest"]
        if not entry.get("_requires_installed"):
            entry["_requires_installed"] = True
            self._install_requires(manifest)
        module_dir = _dir0
        # bundled wheels importable without pip (zipimport)
        wheels_dir = module_dir / "wheels"
        if wheels_dir.is_dir():
            for wheel in sorted(wheels_dir.glob("*.whl")):
                if str(wheel) not in sys.path:
                    sys.path.insert(0, str(wheel))
        namespace: dict[str, Any] = {
            "__name__": f"hotaru_{module_id}",
            "__package__": f"hotaru_{module_id}",
            "__file__": str(module_dir / "main.py"),
            "__path__": [str(module_dir), str(module_dir / "src")]}
        if "hotaru_sdk" not in sys.modules or not hasattr(
                sys.modules["hotaru_sdk"], "_rcub_hotaru_shim"):
            shim = make_hotaru_sdk_shim()
            shim._rcub_hotaru_shim = True
            sys.modules["hotaru_sdk"] = shim
            _prev = sys.modules.get("hotaru")
            if _prev is not None:
                for _k in ("utils", "loader", "inline", "Screen",
                           "InlineCall"):
                    if hasattr(_prev, _k) and not hasattr(shim, _k):
                        setattr(shim, _k, getattr(_prev, _k))
            sys.modules["hotaru"] = shim
            sys.modules["hotaru_sdk.ui"] = shim.ui
        for path in sorted(module_dir.rglob("*.py")):
            if "files" in path.parts or "workspace" in path.parts \
                    or "migrations" in path.parts:
                continue
            source = path.read_text(encoding="utf-8")
            violations = check_imports(source,
                                       manifest["capabilities"])
            if violations:
                raise PermissionError("; ".join(violations))
            exec(compile(source, str(path), "exec"), namespace)

        handlers: dict[str, Any] = {}
        groups: dict[str, Any] = {}
        subcommands: dict[tuple, Any] = {}
        watchers: dict[str, Any] = {}
        tasks: dict[str, tuple[float, Any]] = {}
        callbacks: dict[str, Any] = {}
        inlines: dict[str, Any] = {}
        screens: dict[str, Any] = {}
        services: dict[str, Any] = {}
        subscribes: list[tuple] = []
        hooks: dict[int, dict[str, Any]] = {}
        sdk_module = SdkModule()
        for value in list(namespace.values()):
            if isinstance(value, type) and issubclass(
                    value, SdkModule) and value is not SdkModule:
                try:
                    sdk_module = value()
                except Exception as exc:
                    raise RuntimeError(
                        "Hotaru Module %s init failed: %s"
                        % (value.__name__, exc))
        # package locales for ctx.t()
        locales = {}
        locales_dir = module_dir / "locales"
        if locales_dir.is_dir():
            for path in sorted(locales_dir.glob("*.json")):
                try:
                    locales[path.stem] = json.loads(
                        path.read_text(encoding="utf-8"))
                except Exception:
                    pass
        sdk_module._locales = locales

        lifecycle = []

        def _schedule(coro, label):
            async def _run():
                try:
                    await coro
                except Exception as exc:
                    self.log.warning(
                        "Hotaru %s %s failed: %s",
                        module_id, label, exc)
                    raise
            try:
                task = asyncio.get_running_loop().create_task(_run())
            except RuntimeError:
                asyncio.run(_run())
                return
            lifecycle.append(task)

        def collect(func, owner_obj=None):
            tag = getattr(func, "__hotaru_sdk__", None)
            marker = getattr(func, "__hotaru_command__", None)
            if marker:
                handlers[marker.name.lower()] = func
                for alias in marker.aliases:
                    handlers[str(alias).lower()] = func
            if not tag:
                wname = getattr(func, "__hotaru_watcher__", None)
                if wname:
                    watchers[str(wname).lower()] = (
                        getattr(func, "__hotaru_listener_event__",
                                "message"), func)
                interval = getattr(func, "__hotaru_task__", None)
                if interval:
                    tasks[func.__name__] = (float(interval), func)
                return
            kind, name, args, opts = tag
            key = str(name).lower()
            if kind == "command":
                handlers[key] = func
                for alias in opts.get("aliases") or ():
                    handlers[str(alias).lower()] = func
            elif kind == "group":
                groups[key] = func
                handlers[key] = func
            elif kind == "subcommand":
                parent = str(args[0]).lower() if args else ""
                subcommands[(parent, key)] = func
            elif kind in ("bot_command", "guest_command"):
                handlers[key] = func
            elif kind == "watcher":
                watchers[key] = (args[0] if args else "message",
                                 func)
            elif kind == "task":
                tasks[key] = (float(opts.get("seconds") or 60), func)
            elif kind == "subscribe":
                subscribes.append((
                    str(args[0]) if args else "",
                    str(args[1]) if len(args) > 1 else key,
                    float(opts.get("seconds") or 1), func))
            elif kind == "service":
                services[str(name)] = func
                sdk_module.services[str(name)] = func
            elif kind in ("error", "before_invoke", "after_invoke"):
                hook_kind = {"before_invoke": "before",
                             "after_invoke": "after"}.get(kind, kind)
                hooks.setdefault(id(owner_obj), {})[hook_kind] = func
            elif kind == "callback":
                callbacks[key] = func
            elif kind == "inline":
                inlines[key] = func
            elif kind == "screen":
                screens[key] = func

        cog_instances = []
        for value in list(namespace.values()):
            if isinstance(value, type) and issubclass(value, Cog) \
                    and value is not Cog:
                try:
                    instance = value()
                except Exception as exc:
                    raise RuntimeError(
                        "Hotaru Cog %s init failed: %s"
                        % (value.__name__, exc))
                cog_instances.append(instance)
                sdk_module.cogs[type(instance).__name__] = instance
                instance._module = sdk_module
                instance._app = sdk_module
                _schedule(instance.cog_load(),
                          "cog_load " + type(instance).__name__)
        for obj in [sdk_module, *cog_instances]:
            for attr in dir(obj):
                if attr in ("module", "cogs", "services"):
                    continue
                try:
                    func = getattr(obj, attr)
                except Exception:
                    continue
                if callable(func):
                    collect(func, obj)
        # classic namespace-level handlers + __command_meta__
        for name, func in list(namespace.items()):
            if not callable(func) or isinstance(func, type):
                continue
            collect(func, None)
            meta = getattr(func, "__command_meta__", None) or getattr(
                func, "_command_meta", None)
            if isinstance(meta, dict) and meta.get("name"):
                handlers.setdefault(str(meta["name"]).lower(), func)
        for value in list(namespace.values()):
            if isinstance(value, type) and value is not Cog \
                    and not issubclass(value, (Cog, SdkModule)) \
                    and getattr(value, "__module__", None) in (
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
                    meta = getattr(func, "__command_meta__", None) \
                        or getattr(func, "_command_meta", None)
                    if isinstance(meta, dict) and meta.get("name"):
                        handlers.setdefault(
                            str(meta["name"]).lower(), func)
        _schedule(sdk_module.setup(), "setup")
        # manifest-declared names resolved from namespace
        if manifest["commands"] == ["__sdk__"]:
            manifest["commands"] = sorted(
                name for name in handlers
                if not name.startswith("__")) or ["__sdk__"]
        for cmd in manifest["commands"]:
            if cmd not in handlers:
                for candidate in (f"command_{cmd}",
                                  f"command_{cmd.replace('-', '_')}",
                                  cmd):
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
                    watchers.setdefault(
                        str(wname).lower(),
                        ("message", namespace[candidate]))
        for tname, interval in (manifest.get("tasks") or {}).items():
            for candidate in (f"task_{tname}", tname):
                if callable(namespace.get(candidate)):
                    try:
                        tasks[str(tname)] = (
                            float(interval), namespace[candidate])
                    except Exception:
                        pass
        subscribers = {}
        for ename in manifest.get("subscribes") or []:
            for candidate in (f"on_{ename}", f"event_{ename}"):
                if callable(namespace.get(candidate)):
                    subscribers[str(ename)] = namespace[candidate]
        for _service, event_name, _secs, func in subscribes:
            subscribers.setdefault(event_name, func)
        for parent, _child in subcommands:
            if parent not in groups and parent not in handlers:
                raise RuntimeError(
                    f"Hotaru subcommand: unknown parent {parent}")
        handlers["__watchers__"] = watchers
        handlers["__tasks__"] = tasks
        handlers["__subscribers__"] = subscribers
        handlers["__subscribes__"] = subscribes
        handlers["__callbacks__"] = callbacks
        handlers["__inlines__"] = inlines
        handlers["__screens__"] = screens
        handlers["__services__"] = services
        handlers["__groups__"] = groups
        handlers["__subcommands__"] = subcommands
        handlers["__hooks__"] = hooks
        handlers["__locales__"] = locales
        handlers["__sdk_module__"] = sdk_module
        handlers["__cogs__"] = cog_instances
        self._lifecycle[module_id] = lifecycle
        _cache[module_id] = (_stamp, handlers)
        return handlers

    async def _await_lifecycle(self, module_id: str) -> None:
        """cog_load/setup are awaited before first dispatch;
        failures surface instead of being swallowed."""
        tasks = self._lifecycle.pop(module_id, [])
        for task in tasks:
            await task

    async def _unload_module_code(self, module_id: str) -> None:
        """Stop tasks, cog_unload (reversed), teardown, drop
        cached code. Errors are logged, unload still proceeds."""
        self._stop_tasks(module_id)
        cache = getattr(self, "_code_cache", None) or {}
        cached = cache.pop(module_id, (None, None))[1]
        self._lifecycle.pop(module_id, None)
        if not cached:
            return
        sdk_module = cached.get("__sdk_module__")
        for cog in reversed(cached.get("__cogs__") or []):
            try:
                result = cog.cog_unload()
                if inspect.isawaitable(result):
                    await result
            except Exception as exc:
                self.log.warning("Hotaru cog_unload %s: %s",
                                 module_id, exc)
        if sdk_module is not None:
            try:
                result = sdk_module.teardown()
                if inspect.isawaitable(result):
                    await result
            except Exception as exc:
                self.log.warning("Hotaru teardown %s: %s",
                                 module_id, exc)

    def _merged_lexicon(self, manifest, handlers):
        lexicon = dict(manifest.get("lexicon") or {})
        for lang, phrases in (handlers.get("__locales__")
                              or {}).items():
            merged = dict(lexicon.get(lang) or {})
            if isinstance(phrases, dict):
                merged.update(phrases)
            lexicon[lang] = merged
        return lexicon

    async def _make_ctx(self, event, module_id, manifest, handlers,
                        args="", command_name=""):
        attachment = reply_att = reply_msg = None
        if event is not None:
            attachment, reply_att, reply_msg = \
                await _resolve_attachments(event)
        cache = getattr(self, "_state_cache", None)
        if cache is None:
            cache = self._state_cache = {}
        if module_id not in cache:
            cache[module_id] = await self._state_all(module_id)
        return ModuleContext(
            self, module_id, event, manifest["capabilities"],
            self._merged_lexicon(manifest, handlers),
            attachment=attachment, args=args,
            config=await self._module_config(module_id),
            reply_attachment=reply_att, reply_message=reply_msg,
            command_name=command_name)

    async def _dispatch_sdk(self, event, module_id, manifest,
                            handlers, handler, ctx, raw_args,
                            invocation):
        """Upstream dispatcher semantics: rules (check/cooldown/
        concurrency incl. owner/private/group), before/after/
        error hooks, typed argument conversion."""
        rules = list(getattr(handler, "__hotaru_rules__", []))
        hooks = (handlers.get("__hooks__") or {}).get(
            id(getattr(handler, "__self__", None))) or {}
        acquired = []
        try:
            for rule, value in rules:
                if rule == "check":
                    outcome = value(ctx)
                    if inspect.isawaitable(outcome):
                        outcome = await outcome
                    if not outcome:
                        raise CheckFailed("check")
                elif rule == "concurrency":
                    if not value.acquire(False):
                        raise CheckFailed("concurrency")
                    acquired.append(value)
                elif rule == "cooldown":
                    count, duration = value
                    bucket = self._cooldowns.setdefault(
                        (module_id, handler.__qualname__,
                         ctx.chat_id, ctx.sender_id),
                        collections.deque())
                    now = time.monotonic()
                    while bucket and bucket[0] <= now - duration:
                        bucket.popleft()
                    if len(bucket) >= count:
                        raise CheckFailed("cooldown")
                    bucket.append(now)
                    if len(self._cooldowns) > 4096:
                        self._cooldowns.pop(
                            next(iter(self._cooldowns)))
            if "before" in hooks:
                result = hooks["before"](ctx)
                if inspect.isawaitable(result):
                    await result
            converted = None
            if getattr(handler, "__hotaru_sdk__", None):
                try:
                    converted = await _typed_args(
                        handler, ctx, raw_args)
                except (SDKError, ValueError, TypeError,
                        OverflowError) as exc:
                    raise ArgumentError(str(exc)) from exc
            if converted is not None:
                pos, named = converted
                result = handler(ctx, *pos, **named)
            else:
                try:
                    params = [
                        q for q in inspect.signature(handler)
                        .parameters.values()
                        if q.kind in (q.POSITIONAL_ONLY,
                                      q.POSITIONAL_OR_KEYWORD)]
                    var = any(
                        q.kind == q.VAR_POSITIONAL
                        for q in inspect.signature(handler)
                        .parameters.values())
                except (TypeError, ValueError):
                    params, var = [1, 2], False
                result = handler(ctx, invocation) \
                    if (var or len(params) >= 2) else handler(ctx)
            if inspect.isawaitable(result):
                result = await result
            if "after" in hooks:
                hook_result = hooks["after"](ctx)
                if inspect.isawaitable(hook_result):
                    await hook_result
            return result
        except Exception as exc:
            if "error" in hooks:
                result = hooks["error"](ctx, exc)
                if inspect.isawaitable(result):
                    result = await result
                return result
            if isinstance(exc, CheckFailed):
                return None
            if isinstance(exc, ArgumentError):
                text = "Проверь аргументы" \
                    if ctx.language == "ru" else "Check arguments"
                if event is not None:
                    await self._deliver(
                        event, f"{text} · {exc}", reply=False,
                        parse_mode=None)
                return None
            raise
        finally:
            for gate in acquired:
                gate.release()

    async def _run_module_command(self, event: Any, module_id: str,
                                  cmd: str, args: list[str]) -> None:
        entry = self._modules[module_id]
        manifest = entry["manifest"]
        handlers = self._load_module_code(module_id)
        await self._await_lifecycle(module_id)
        if module_id not in self._migrated:
            self._migrated.add(module_id)
            try:
                await self._apply_migrations(manifest)
            except Exception as exc:
                self.log.warning("Hotaru migrations %s: %s",
                                 module_id, exc)
        handler = handlers.get(cmd)
        if handler is None:
            await self.edit(event, f"У модуля нет хендлера {cmd}",
                            as_html=True)
            return
        raw_args = getattr(event, "args", None) or " ".join(args)
        raw_args = str(raw_args)
        # group/subcommand hierarchy: first word selects child
        if cmd in (handlers.get("__groups__") or {}):
            try:
                words = shlex.split(raw_args)
            except ValueError:
                words = raw_args.split()
            if words:
                child = (handlers.get("__subcommands__")
                         or {}).get((cmd, words[0].lower()))
                if child is not None:
                    handler = child
                    raw_args = raw_args.split(None, 1)[1] \
                        if len(raw_args.split(None, 1)) > 1 else ""
                    args = args[1:]
        ctx = await self._make_ctx(event, module_id, manifest,
                                   handlers, args=raw_args,
                                   command_name=cmd)
        invocation = types.SimpleNamespace(
            name=cmd, command=cmd, args=tuple(args),
            raw_args=raw_args, chat_id=event.chat_id,
            sender_id=getattr(event, "sender_id", None),
            message_id=getattr(event, "id", None),
            prefix=self._p(), attachment=ctx.attachment,
            reply_attachment=ctx.reply_attachment, ctx=ctx,
            source="command")
        result = await self._dispatch_sdk(
            event, module_id, manifest, handlers, handler, ctx,
            raw_args, invocation)
        if isinstance(result, str) and result:
            await self._deliver(event, result, reply=False)

    async def _route_screen_inline_callback(
            self, event, module_id, kind, name, payload=None):
        """Route collected @screen/@inline/@callback handlers.
        Screen/inline receive (ctx, invocation); callback the
        same with the callback payload. Returns handler result
        or None when the module has no such handler."""
        entry = self._modules.get(module_id)
        if not entry or not entry.get("enabled"):
            return None
        manifest = entry["manifest"]
        handlers = self._load_module_code(module_id)
        await self._await_lifecycle(module_id)
        store = {"screen": "__screens__", "inline": "__inlines__",
                 "callback": "__callbacks__"}[kind]
        handler = (handlers.get(store) or {}).get(str(name).lower())
        if handler is None:
            return None
        ctx = await self._make_ctx(event, module_id, manifest,
                                   handlers, command_name=name)
        invocation = types.SimpleNamespace(
            name=name, command=name, args=(), raw_args="",
            chat_id=getattr(event, "chat_id", None),
            sender_id=getattr(event, "sender_id", None),
            message_id=getattr(event, "id", None),
            prefix=self._p(), ctx=ctx, source=kind,
            payload=payload, arg=payload)
        result = await self._dispatch_sdk(
            event, module_id, manifest, handlers, handler, ctx,
            "", invocation)
        if isinstance(result, str) and result and event is not None:
            await self._deliver(event, result, reply=False)
        return result

    async def _module_config(self, module_id: str) -> dict[str, Any]:
        entry = self._modules.get(module_id) or {}
        schema = (entry.get("manifest") or {}).get("config_schema") or {}
        defaults = {}
        for key, spec in schema.items():
            defaults[key] = spec.get("default") if isinstance(spec, dict) else spec
        raw = await self._db_get_module("cfg_", module_id)
        saved = json.loads(raw) if raw else {}
        merged = {**defaults, **saved}
        for key, spec in schema.items():
            if key in merged:
                try:
                    merged[key] = _validate_config_value(
                        key, spec, merged[key])
                except ValueError:
                    merged[key] = defaults.get(key)
        return merged

    async def _module_config_save(self, module_id: str, config: dict) -> None:
        await self.db.db_set(self.name,
                             self._db_key("cfg_", module_id),
                             json.dumps(config, ensure_ascii=False))

    async def _apply_migrations(self, manifest: dict) -> None:
        """Classic manifest migrations (rename/set_default) plus
        upstream package migrations/*.py upgrade(ctx), tracked
        in state _sdk_migrations like upstream."""
        module_id = manifest["id"]
        state = await self._state_all(module_id)
        migrations = manifest.get("migrations") or {}
        if migrations:
            applied = state.get("__migrations__") or []
            for name, steps in migrations.items():
                if name in applied:
                    continue
                for step in steps if isinstance(steps, list) else []:
                    if isinstance(step, dict) and "rename" in step:
                        old, new_key = step["rename"]
                        if old in state:
                            state[new_key] = state.pop(old)
                    elif isinstance(step, dict) \
                            and "set_default" in step:
                        key, value = step["set_default"]
                        state.setdefault(key, value)
                applied.append(name)
            state["__migrations__"] = applied
            await self._state_save(module_id, state)
        migrations_dir = self._home() / "modules" / module_id \
            / "migrations"
        if not migrations_dir.is_dir():
            return
        done = set(state.get("_sdk_migrations") or [])
        cache = getattr(self, "_state_cache", None)
        if cache is None:
            cache = self._state_cache = {}
        cache[module_id] = state
        for path in sorted(migrations_dir.glob("*.py")):
            if path.name in done:
                continue
            source = path.read_text(encoding="utf-8")
            violations = check_imports(
                source, manifest["capabilities"])
            if violations:
                raise PermissionError("; ".join(violations))
            namespace = {"__name__": f"hotaru_migration_{path.stem}",
                         "__file__": str(path)}
            exec(compile(source, str(path), "exec"), namespace)
            upgrade = namespace.get("upgrade")
            if not callable(upgrade):
                raise RuntimeError(
                    f"миграция {path.name}: нет upgrade(ctx)")
            caps = list(manifest["capabilities"])
            if "state" not in caps:
                caps.append("state")
            ctx = ModuleContext(
                self, module_id, None, caps,
                manifest.get("lexicon") or {},
                config=await self._module_config(module_id))
            result = upgrade(ctx)
            if inspect.isawaitable(result):
                await result
            done.add(path.name)
            state = cache.get(module_id) or state
            state["_sdk_migrations"] = sorted(done)
            await self._state_save(module_id, state)

    async def _publish(self, source_id: str, event_name: str,
                       data: Any) -> int:
        delivered = 0
        for module_id, entry in self._modules.items():
            if module_id == source_id or not entry.get("enabled"):
                continue
            manifest = entry["manifest"]
            if "events" not in manifest["capabilities"]:
                continue
            try:
                handlers = self._load_module_code(module_id)
            except Exception:
                continue
            subscribed = event_name in (
                manifest.get("subscribes") or []) or any(
                ev == event_name for _svc, ev, _s, _f
                in handlers.get("__subscribes__") or [])
            if not subscribed:
                continue
            # peek/ack queue for @subscribe dispatch
            queue = self._ext_queues.setdefault(
                (module_id, event_name), [])
            queue.append({"id": len(queue) + int(time.time() * 1000),
                          "event": event_name, "data": data,
                          "source": source_id})
            try:
                handler = (handlers.get("__subscribers__")
                           or {}).get(event_name)
                # @subscribe handlers are driven by their poll
                # loop (peek/ack), not called directly here.
                direct = handler if event_name in (
                    manifest.get("subscribes") or []) else None
                if direct:
                    ctx = await self._make_ctx(
                        None, module_id, manifest, handlers)
                    result = direct(ctx, data)
                    if inspect.isawaitable(result):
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
        jobs = []
        for _name, (interval, func) in (
                handlers.get("__tasks__") or {}).items():
            # Upstream semantics: declared interval as-is
            # (no 10s clamp); only guard non-positive values.
            interval = float(interval)
            if interval <= 0:
                interval = 60.0
            async def _loop(func=func, interval=interval):
                while True:
                    await asyncio.sleep(interval)
                    try:
                        await self._await_lifecycle(module_id)
                        ctx = await self._make_ctx(
                            None, module_id, manifest, handlers)
                        result = func(ctx)
                        if inspect.isawaitable(result):
                            await result
                    except asyncio.CancelledError:
                        raise
                    except Exception as exc:
                        self.log.warning("Hotaru task %s: %s",
                                         module_id, exc)
            jobs.append(asyncio.create_task(_loop()))
        for service, event_name, seconds, func in (
                handlers.get("__subscribes__") or []):
            async def _sub_loop(service=service,
                                event_name=event_name,
                                seconds=max(float(seconds), 0.05),
                                func=func):
                while True:
                    await asyncio.sleep(seconds)
                    try:
                        await self._await_lifecycle(module_id)
                        ctx = await self._make_ctx(
                            None, module_id, manifest, handlers)
                        event = await ctx.ext.peek(service,
                                                   event_name)
                        if event:
                            result = func(ctx, event)
                            if inspect.isawaitable(result):
                                await result
                            await ctx.ext.ack(service, event_name,
                                              event["id"])
                    except asyncio.CancelledError:
                        raise
                    except Exception as exc:
                        self.log.warning(
                            "Hotaru subscribe %s: %s",
                            module_id, exc)
            jobs.append(asyncio.create_task(_sub_loop()))
        if jobs:
            self._task_jobs[module_id] = jobs

    def _stop_tasks(self, module_id: str) -> None:
        for job in self._task_jobs.pop(module_id, []):
            job.cancel()

    async def _run_watchers(self, event: Any) -> None:
        # Event type as far as RCUB event data allows.
        if getattr(event, "edited", False) or getattr(
                event, "is_edit", False):
            event_type = "edit"
        elif getattr(event, "action", None) is not None:
            event_type = "service"
        else:
            event_type = "message"
        for module_id, entry in self._modules.items():
            if not entry.get("enabled"):
                continue
            manifest = entry["manifest"]
            try:
                handlers = self._load_module_code(module_id)
                watchers = handlers.get("__watchers__") or {}
                if not watchers:
                    continue
                await self._await_lifecycle(module_id)
                for wanted, func in watchers.values():
                    if wanted not in ("message", event_type, "*",
                                      None):
                        continue
                    ctx = await self._make_ctx(
                        event, module_id, manifest, handlers)
                    ctx.invocation_source = event_type
                    result = func(ctx)
                    if inspect.isawaitable(result):
                        await result
            except Exception as exc:
                self.log.warning("Hotaru watcher %s: %s",
                                 module_id, exc)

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
                await self._unload_module_code(module_id)
                self._migrated.discard(module_id)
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
                parsed = json.loads(value)
            except Exception:
                parsed = value
            schema = (self._modules[module_id]["manifest"]
                      .get("config_schema") or {})
            if key in schema:
                try:
                    parsed = _validate_config_value(
                        key, schema[key], parsed)
                except ValueError as exc:
                    await self.edit(
                        event, f"❌ {html.escape(str(exc))}",
                        as_html=True)
                    return
            saved[key] = parsed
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
                await self._unload_module_code(module_id)
                del self._modules[module_id]
                import shutil as _shutil
                _shutil.rmtree(self._home() / "modules" / module_id,
                               ignore_errors=True)
            else:
                self._modules[module_id]["enabled"] = action == "enable"
                if action == "enable":
                    self._start_tasks(module_id)
                else:
                    await self._unload_module_code(module_id)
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
                graph_fields = [f for f in (
                    "children", "routes", "wasm", "decide",
                    "adapters", "formats", "python", "balance",
                    "fallback", "needs", "limits")
                    if kernel_doc.get(f)]
                if graph_fields or kernel_doc.get(
                        "kernel_api") == 1 and kernel_doc.get(
                        "id") not in KERNEL_MODES:
                    raise ValueError(
                        "это .hkernel апстримного Hotaru "
                        "(микроядро-граф: "
                        + ", ".join(graph_fields or ["kernel_api"])
                        + "): RCUB граф ядер не исполняет и молча "
                        "не мапит его в режим; поддерживаются "
                        "только режимы photo/xray/router/compat")
                order = str(kernel_doc.get("order") or "")
                mode = {"parallel": "photo", "per_chat": "xray",
                        "serial": "xray"}.get(order)
                if mode is None:
                    mode = kernel_doc["id"] \
                        if kernel_doc["id"] in KERNEL_MODES else None
                if mode is None:
                    raise ValueError(
                        "неизвестное ядро %s: поддерживаются "
                        "photo/xray/router/compat"
                        % kernel_doc["id"])
                manifest = {"id": str(kernel_doc["id"]),
                            "name": mode, "kernel": kernel_doc}
            else:
                if data[:4] in (b"PK\x03\x04",
                                b"\x28\xb5\x2f\xfd") \
                        or data[:2] == b"\x1f\x8b":
                    manifest, _sources, _files = \
                        self._unpack_bundle(data)
                else:
                    manifest = parse_classic_manifest(
                        data.decode("utf-8"))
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
                        try:
                            safe = _safe_package_path(name)
                        except ValueError:
                            continue
                        target = module_dir / safe
                        target.parent.mkdir(parents=True,
                                            exist_ok=True)
                        target.write_text(source, encoding="utf-8")
                for module_id, files in (payload.get("files") or {}).items():
                    if module_id not in restored:
                        continue
                    module_dir = self._home() / "modules" / module_id
                    module_dir.mkdir(parents=True, exist_ok=True)
                    for name, encoded in files.items():
                        try:
                            safe = _safe_package_path(name)
                            blob = base64.b64decode(encoded)
                        except Exception:
                            continue
                        target = module_dir / safe
                        target.parent.mkdir(parents=True,
                                            exist_ok=True)
                        target.write_bytes(blob)
                for module_id in restored:
                    await self._unload_module_code(module_id)
                    if restored[module_id].get("enabled"):
                        self._start_tasks(module_id)
                await self.edit(event, "✅ Бэкап восстановлен", as_html=True)
                return
        sources: dict[str, dict[str, str]] = {}
        files_b64: dict[str, dict[str, str]] = {}
        for module_id in self._modules:
            module_dir = self._home() / "modules" / module_id
            sources[module_id] = {}
            files_b64[module_id] = {}
            if module_dir.is_dir():
                for path in sorted(module_dir.rglob("*")):
                    if not path.is_file() \
                            or "files" in path.parts \
                            or "workspace" in path.parts:
                        continue
                    rel = str(path.relative_to(module_dir))
                    if path.suffix == ".py":
                        sources[module_id][rel] = path.read_text(
                            encoding="utf-8", errors="replace")
                    else:
                        files_b64[module_id][rel] = \
                            base64.b64encode(
                                path.read_bytes()).decode()
        payload = json.dumps(
            {"format": 2, "modules": self._modules,
             "sources": sources, "files": files_b64},
            ensure_ascii=False).encode()
        blob = hbk_encrypt(payload, password)
        path = self._home() / f"hotaru-{int(time.time())}.hbk"
        path.write_bytes(blob)
        await self.client.send_file(
            event.chat_id, str(path), force_document=True,
            caption="🔐 Hotaru backup RCUB (.hbk/HBKM1; с апстримным Hotaru не совместим)")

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
