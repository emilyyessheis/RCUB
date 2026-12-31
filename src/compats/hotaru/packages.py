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
