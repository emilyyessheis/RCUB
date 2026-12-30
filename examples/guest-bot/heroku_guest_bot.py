# requires: heroku
# ^ heroku — фреймворк, его даёт compat-слой RCUB, в pip он
#   НЕ ставится (имена фреймворков из заголовка фильтруются).
#   Настоящие pip-зависимости пишутся так же, например
#   speedtest-cli или aiohttp>=3 — они встанут до загрузки.
# Heroku: owner .herokuping; guest/bot are the RCUB extension
# (upstream Heroku has no guest mode): @bot herokuhello, /herokustart
from .. import loader, utils


@loader.tds
class HerokuGuestBot(loader.Module):
    strings = {"name": "HerokuGuestBot"}

    async def herokupingcmd(self, message):
        await utils.answer(message, "heroku owner pong")

    @loader.guest_command("herokuhello", alias=["herokuhi"])
    async def guest_hello(self, message):
        await message.reply(
            f"heroku guest hello {message.guest_args or 'world'}")

    @loader.bot_command("herokustart")
    async def bot_start(self, message):
        await message.reply("heroku bot start")
