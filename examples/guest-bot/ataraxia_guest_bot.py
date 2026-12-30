# requires: ataraxia
# ^ ataraxia — фреймворк, его даёт compat-слой RCUB, в pip он
#   НЕ ставится (имена фреймворков из заголовка фильтруются).
#   Настоящие pip-зависимости пишутся так же, например
#   speedtest-cli или aiohttp>=3 — они встанут до загрузки.
# Ataraxia: owner .ataraxiaping, guest @bot ataraxiahello, bot /ataraxiastart
from ataraxia import loader, utils


@loader.tds
class AtaraxiaGuestBot(loader.Module):
    strings = {"name": "AtaraxiaGuestBot"}

    async def ataraxiapingcmd(self, message):
        await utils.answer(message, "ataraxia owner pong")

    @loader.guest_command("ataraxiahello", alias=["ataraxiahi"])
    async def guest_hello(self, message):
        await message.reply(
            f"ataraxia guest hello {message.guest_args or 'world'}")

    @loader.bot_command("ataraxiastart")
    async def bot_start(self, message):
        await message.reply("ataraxia bot start")
