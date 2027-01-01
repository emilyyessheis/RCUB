# requires: ftg
# ^ ftg — фреймворк, его даёт compat-слой RCUB, в pip он
#   НЕ ставится (имена фреймворков из заголовка фильтруются).
#   Настоящие pip-зависимости пишутся так же, например
#   speedtest-cli или aiohttp>=3 — они встанут до загрузки.
# FTG: owner .ftgping; guest/bot are the RCUB extension
# (upstream FTG has no guest mode): @bot ftghello, /ftgstart
from .. import loader, utils


@loader.tds
class FTGGuestBot(loader.Module):
    strings = {"name": "FTGGuestBot"}

    async def ftgpingcmd(self, message):
        await utils.answer(message, "ftg owner pong")

    @loader.guest_command("ftghello", alias=["ftghi"])
    async def guest_hello(self, message):
        await message.reply(
            f"ftg guest hello {message.guest_args or 'world'}")

    @loader.bot_command("ftgstart")
    async def bot_start(self, message):
        await message.reply("ftg bot start")
