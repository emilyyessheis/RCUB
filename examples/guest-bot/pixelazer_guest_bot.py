# requires: pixelazer
# ^ pixelazer — фреймворк, его даёт compat-слой RCUB, в pip он
#   НЕ ставится (имена фреймворков из заголовка фильтруются).
#   Настоящие pip-зависимости пишутся так же, например
#   speedtest-cli или aiohttp>=3 — они встанут до загрузки.
# Pixelazer: owner .pixelazerping; guest/bot are the RCUB extension:
# @bot pixelazerhello, /pixelazerstart
from pixelazer import loader, utils


@loader.tds
class PixelazerGuestBot(loader.Module):
    strings = {"name": "PixelazerGuestBot"}

    async def pixelazerpingcmd(self, message):
        await utils.answer(message, "pixelazer owner pong")

    @loader.guest_command("pixelazerhello", alias=["pixelazerhi"])
    async def guest_hello(self, message):
        await message.reply(
            f"pixelazer guest hello {message.guest_args or 'world'}")

    @loader.bot_command("pixelazerstart")
    async def bot_start(self, message):
        await message.reply("pixelazer bot start")
