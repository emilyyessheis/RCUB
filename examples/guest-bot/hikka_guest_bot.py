# requires: hikka
# ^ hikka — фреймворк, его даёт compat-слой RCUB, в pip он
#   НЕ ставится (имена фреймворков из заголовка фильтруются).
#   Настоящие pip-зависимости пишутся так же, например
#   speedtest-cli или aiohttp>=3 — они встанут до загрузки.
# Hikka: owner .hikkaping; guest/bot are the RCUB extension
# (upstream Hikka has no guest mode): @bot hikkahello, /hikkastart
from .. import loader, utils


@loader.tds
class HikkaGuestBot(loader.Module):
    strings = {"name": "HikkaGuestBot"}

    async def hikkapingcmd(self, message):
        await utils.answer(message, "hikka owner pong")

    @loader.guest_command("hikkahello", alias=["hikkahi"])
    async def guest_hello(self, message):
        await message.reply(
            f"hikka guest hello {message.guest_args or 'world'}")

    @loader.bot_command("hikkastart")
    async def bot_start(self, message):
        await message.reply("hikka bot start")
