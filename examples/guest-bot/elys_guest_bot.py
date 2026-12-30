# requires: elys
# ^ elys — фреймворк, его даёт compat-слой RCUB, в pip он
#   НЕ ставится (имена фреймворков из заголовка фильтруются).
#   Настоящие pip-зависимости пишутся так же, например
#   speedtest-cli или aiohttp>=3 — они встанут до загрузки.
# Elys: owner .elysping; guest/bot are the RCUB extension:
# @bot elyshello, /elysstart
from elys import loader, utils


@loader.tds
class ElysGuestBot(loader.Module):
    strings = {"name": "ElysGuestBot"}

    async def elyspingcmd(self, message):
        await utils.answer(message, "elys owner pong")

    @loader.guest_command("elyshello", alias=["elyshi"])
    async def guest_hello(self, message):
        await message.reply(
            f"elys guest hello {message.guest_args or 'world'}")

    @loader.bot_command("elysstart")
    async def bot_start(self, message):
        await message.reply("elys bot start")
