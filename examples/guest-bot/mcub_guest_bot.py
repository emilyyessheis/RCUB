# requires: mcub
# ^ mcub — фреймворк, его даёт compat-слой RCUB, в pip он
#   НЕ ставится (имена фреймворков из заголовка фильтруются).
#   Настоящие pip-зависимости пишутся так же, например
#   speedtest-cli или aiohttp>=3 — они встанут до загрузки.
# MCUB (native): owner .mcubping, guest @bot mcubhello, bot /mcubstart
from core.lib.loader.module_base import (
    ModuleBase, bot_command, command, guest_command)


class McubGuestBot(ModuleBase):
    name = "McubGuestBot"
    version = "1.0.0"
    author = "@rootslop"
    description = {"ru": "Guest/bot пример MCUB", "en": "MCUB guest/bot example"}

    @command("mcubping", doc_ru="пинг владельца", doc_en="owner ping")
    async def cmd_ping(self, event):
        await event.edit("mcub owner pong")

    @guest_command("mcubhello", alias=["mcubhi"],
                   doc_ru="привет в guest-режиме", doc_en="guest hello")
    async def guest_hello(self, event):
        # event.guest_command / guest_args / guest_argv are set;
        # event.text == "mcubhello <args>" (mention stripped).
        await event.reply(
            f"mcub guest hello {event.guest_args or 'world'}")

    @bot_command("mcubstart", doc_ru="старт бота", doc_en="bot start")
    async def bot_start(self, event):
        # event.text == "/mcubstart <args>", event.bot_command set.
        await event.reply("mcub bot start")
