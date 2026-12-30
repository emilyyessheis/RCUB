# meta developer: @tsiklan
# requires: aiohttp

# name: Uploader
# author: @tsiklan
# version: 1.0.2
# description: Загрузка любого сообщения на хост по реплаю #slop

from __future__ import annotations

import html
import io
import json
import mimetypes
import os
import re
import time
from urllib.parse import quote, urlparse

from ataraxia import loader, utils

__version__ = (1, 0, 2)

def _aiohttp():
    import aiohttp
    return aiohttp

HOSTS = {
    "catbox": ("Catbox", "постоянно, до 200 МБ", 200 * 1024 * 1024),
    "pomf": ("Pomf.lain.la", "долго, до 1 ГБ", 1024 * 1024 * 1024),
    "x0": ("x0.at", "3-100 дней, до 1 ГБ", 1024 * 1024 * 1024),
    "envs": ("envs.sh", "30-365 дней, маленький лимит", 512 * 1024 * 1024),
    "ttm": ("ttm.sh", "долго, до 256 МБ", 256 * 1024 * 1024),
    "fileditch": ("FileDitch", "неопределённо, до 150 ГБ, режет exe/apk/py/sh", 150 * 1024 * 1024 * 1024),
    "buzz": ("Buzzheavier", "от 8 дней, растёт от скачиваний", 0),
    "pixeldrain": ("Pixeldrain", "60-120 дней без скачиваний", 20 * 1024 * 1024 * 1024),
    "custom": ("Свой URL", "как настроишь", 0),
}
AUTO = ["catbox", "pomf", "x0", "fileditch", "buzz", "pixeldrain", "ttm", "envs"]
URL_RE = re.compile(r"https?://[^\s\"'<>]+")

def _size(n):
    for unit in ("Б", "КБ", "МБ", "ГБ"):
        if n < 1024 or unit == "ГБ":
            return f"{n:.1f} {unit}" if unit != "Б" else f"{int(n)} Б"
        n /= 1024

def _url_from_text(text):
    text = (text or "").strip()
    try:
        data = json.loads(text)
        stack = [data]
        while stack:
            item = stack.pop(0)
            if isinstance(item, dict):
                for key in ("url", "link", "download_url", "downloadUrl", "file_url"):
                    value = item.get(key)
                    if isinstance(value, str) and value.startswith("http"):
                        return value
                stack.extend(item.values())
            elif isinstance(item, list):
                stack.extend(item)
            elif isinstance(item, str) and item.startswith("http"):
                return item
    except Exception:
        pass
    match = URL_RE.search(text)
    return match.group(0).rstrip(").,") if match else ""

@loader.tds
class Uploader(loader.Module):
    """Загрузка любого сообщения на хост по реплаю #slop"""

    version = (1, 0, 2)
    author = "@tsiklan"

    strings = {
        "name": "Uploader",
        "_cls_doc": "Upload any replied message to a host #slop",
        "_cmd_doc_upl": "Upload replied message to a host",
        "_cmd_doc_uplhosts": "Upload hosts list",
        "_cfg_host": "Host: auto tries long-retention hosts in order",
        "_cfg_custom_url": "Custom upload URL, POST multipart",
        "_cfg_custom_field": "File field name for custom URL",
        "_cfg_custom_token": "Token for custom URL, sent as Authorization Bearer",
        "_cfg_catbox_userhash": "Catbox userhash, optional, enables deletion",
    }
    strings_ru = {
        "_cls_doc": "Загрузка любого сообщения на хост по реплаю #slop",
        "_cmd_doc_upl": "Загрузить сообщение из реплая на хост",
        "_cmd_doc_uplhosts": "Список хостов загрузки",
        "_cfg_host": "Хост: auto пробует по очереди долгие хосты",
        "_cfg_custom_url": "Свой URL загрузки, POST multipart",
        "_cfg_custom_field": "Поле файла для своего URL",
        "_cfg_custom_token": "Токен для своего URL, уйдёт в Authorization Bearer",
        "_cfg_catbox_userhash": "Catbox userhash, необязательно, с ним можно удалять",
    }

    def __init__(self):
        self.config = loader.ModuleConfig(
            loader.ConfigValue(
                "host", "auto", lambda: self.strings["_cfg_host"],
                validator=loader.validators.Choice(choices=["auto"] + list(HOSTS)),
            ),
            loader.ConfigValue(
                "custom_url", "", lambda: self.strings["_cfg_custom_url"],
                validator=loader.validators.String(),
            ),
            loader.ConfigValue(
                "custom_field", "file", lambda: self.strings["_cfg_custom_field"],
                validator=loader.validators.String(),
            ),
            loader.ConfigValue(
                "custom_token", "", lambda: self.strings["_cfg_custom_token"],
                validator=loader.validators.String(),
            ),
            loader.ConfigValue(
                "catbox_userhash", "", lambda: self.strings["_cfg_catbox_userhash"],
                validator=loader.validators.String(),
            ),
        )

    def _cfg(self, key, default=""):
        try:
            value = self.config[key]
        except Exception:
            value = getattr(self.config, key, default)
        return default if value is None else value

    async def _reply(self, event):
        msg = getattr(event, "message", event)
        if isinstance(msg, str):
            msg = event
        getter = getattr(msg, "get_reply_message", None) or getattr(event, "get_reply_message", None)
        if getter:
            try:
                return await getter()
            except Exception:
                return None
        return None

    async def _edit(self, event, text):
        msg = getattr(event, "message", event)
        if isinstance(msg, str):
            msg = event
        try:
            return await msg.edit(text, parse_mode="html")
        except Exception:
            try:
                return await event.edit(text, parse_mode="html")
            except Exception:
                return None

    async def _payload(self, event, reply):
        media = getattr(reply, "media", None)
        text = getattr(reply, "raw_text", None) or getattr(reply, "message", None) or getattr(reply, "text", None) or ""
        if isinstance(text, object) and not isinstance(text, str):
            text = str(text)
        if media:
            client = getattr(event, "client", None) or getattr(reply, "client", None) or getattr(self, "client", None)
            data = None
            if client is not None:
                try:
                    data = await client.download_media(reply, file=bytes)
                except Exception:
                    data = None
            if not data:
                download = getattr(reply, "download_media", None)
                if download:
                    data = await download(file=bytes)
            if isinstance(data, (bytearray, memoryview)):
                data = bytes(data)
            if not data:
                raise RuntimeError("не удалось скачать медиа из реплая")
            name = ""
            file_obj = getattr(reply, "file", None)
            if file_obj is not None:
                name = getattr(file_obj, "name", "") or ""
                ext = getattr(file_obj, "ext", "") or ""
                mime = getattr(file_obj, "mime_type", "") or "application/octet-stream"
            else:
                ext, mime = "", "application/octet-stream"
            if not name:
                if not ext:
                    ext = mimetypes.guess_extension(mime) or ".bin"
                name = f"telegram_{getattr(reply, 'id', int(time.time()))}{ext}"
            return name, data, mime
        if text.strip():
            return f"message_{getattr(reply, 'id', int(time.time()))}.txt", text.encode(), "text/plain; charset=utf-8"
        raise RuntimeError("в реплае нет ни текста, ни медиа")

    async def _post(self, session, url, data=None, form=None, headers=None):
        async with session.post(url, data=form if form is not None else data, headers=headers) as resp:
            body = await resp.text(errors="replace")
            if resp.status >= 400:
                raise RuntimeError(f"HTTP {resp.status}: {body[:180]}")
            return body

    async def _upload_one(self, session, host, name, data, mime):
        safe = re.sub(r"[^A-Za-z0-9._-]+", "_", os.path.basename(name)) or "file.bin"
        if host == "catbox":
            form = _aiohttp().FormData()
            form.add_field("reqtype", "fileupload")
            userhash = str(self._cfg("catbox_userhash", "")).strip()
            if userhash:
                form.add_field("userhash", userhash)
            form.add_field("fileToUpload", data, filename=safe, content_type=mime)
            return _url_from_text(await self._post(session, "https://catbox.moe/user/api.php", form=form))
        if host == "pomf":
            form = _aiohttp().FormData()
            form.add_field("files[]", data, filename=safe, content_type=mime)
            return _url_from_text(await self._post(session, "https://pomf.lain.la/upload.php", form=form))
        if host in ("x0", "envs", "ttm"):
            url = {"x0": "https://x0.at/", "envs": "https://envs.sh/", "ttm": "https://ttm.sh/"}[host]
            form = _aiohttp().FormData()
            form.add_field("file", data, filename=safe, content_type=mime)
            if host != "x0":
                form.add_field("secret", "")
            return _url_from_text(await self._post(session, url, form=form))
        if host == "fileditch":
            form = _aiohttp().FormData()
            form.add_field("files[]", data, filename=safe, content_type=mime)
            return _url_from_text(await self._post(session, "https://new.fileditch.com/upload.php", form=form))
        if host == "buzz":
            async with session.put(f"https://w.buzzheavier.com/{quote(safe)}", data=data, headers={"Content-Type": mime}) as resp:
                body = await resp.text(errors="replace")
                if resp.status >= 400:
                    raise RuntimeError(f"HTTP {resp.status}: {body[:180]}")
                return _url_from_text(body)
        if host == "pixeldrain":
            async with session.put(f"https://pixeldrain.com/api/file/{quote(safe)}", data=data, headers={"Content-Type": mime}) as resp:
                body = await resp.text(errors="replace")
                if resp.status >= 400:
                    raise RuntimeError(f"HTTP {resp.status}: {body[:180]}")
                try:
                    file_id = json.loads(body).get("id", "")
                except Exception:
                    file_id = ""
                return f"https://pixeldrain.com/u/{file_id}" if file_id else _url_from_text(body)
        if host == "custom":
            url = str(self._cfg("custom_url", "")).strip()
            if not url.startswith(("https://", "http://")):
                raise RuntimeError("custom_url не задан в конфиге")
            field = str(self._cfg("custom_field", "file")).strip() or "file"
            token = str(self._cfg("custom_token", "")).strip()
            headers = {"Authorization": f"Bearer {token}"} if token else None
            form = _aiohttp().FormData()
            form.add_field(field, data, filename=safe, content_type=mime)
            return _url_from_text(await self._post(session, url, form=form, headers=headers))
        raise RuntimeError(f"неизвестный хост {host}")

    async def uplcmd(self, message):
        """Загрузить сообщение из реплая на хост"""
        event = message
        args = utils.get_args_raw(message)
        reply = await self._reply(event)
        if reply is None:
            await self._edit(event, "❌ Ответь командой на любое сообщение: текст, фото, видео, голос, файл, стикер.")
            return
        arg = (args or "").strip().lower()
        chosen = arg if arg in HOSTS or arg == "auto" else str(self._cfg("host", "auto")).lower()
        order = AUTO if chosen == "auto" else [chosen]
        await self._edit(event, "⏳ Скачиваю сообщение…")
        try:
            name, data, mime = await self._payload(event, reply)
        except Exception as exc:
            await self._edit(event, f"❌ {html.escape(str(exc))}")
            return
        errors = []
        try:
            _aiohttp()
        except Exception:
            await self._edit(event, "❌ Нет aiohttp: переустанови модуль, зависимость из # requires должна поставиться.")
            return
        timeout = _aiohttp().ClientTimeout(total=1800, connect=30, sock_read=300)
        headers = {"User-Agent": "Uploader/1.0.0 (@tsiklan)"}
        async with _aiohttp().ClientSession(timeout=timeout, headers=headers) as session:
            for host in order:
                limit = HOSTS[host][2]
                if limit and len(data) > limit:
                    errors.append(f"{HOSTS[host][0]}: файл больше лимита")
                    continue
                await self._edit(event, f"⏳ Гружу <code>{html.escape(name)}</code> ({_size(len(data))}) на <b>{HOSTS[host][0]}</b>…")
                try:
                    url = await self._upload_one(session, host, name, data, mime)
                    if not url:
                        raise RuntimeError("хост не вернул ссылку")
                    await self._edit(event, f"✅ <b>{HOSTS[host][0]}</b> · {html.escape(HOSTS[host][1])}\n📄 <code>{html.escape(name)}</code> · {_size(len(data))}\n🔗 {html.escape(url)}")
                    return
                except Exception as exc:
                    errors.append(f"{HOSTS[host][0]}: {exc}")
        await self._edit(event, "❌ Не загрузилось ни на один хост:\n" + "\n".join(f"• {html.escape(item)}" for item in errors))

    async def uplhostscmd(self, message):
        """Список хостов загрузки"""
        event = message
        lines = ["<b>Uploader · хосты</b>", "Команда ответом на сообщение, можно с хостом: <code>upl catbox</code>", ""]
        for key, (title, retention, _limit) in HOSTS.items():
            lines.append(f"• <code>{key}</code> — <b>{title}</b>, {retention}")
        lines.append("• <code>auto</code> — по очереди, пока не загрузится")
        lines.append("")
        lines.append("Свой хост: в конфиге <code>host=custom</code>, <code>custom_url</code>, поле файла <code>custom_field</code>.")
        await self._edit(event, "\n".join(lines))
