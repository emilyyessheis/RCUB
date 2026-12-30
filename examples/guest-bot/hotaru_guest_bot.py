# requires: hotaru
# ^ hotaru — фреймворк, его даёт compat-слой RCUB, в pip он
#   НЕ ставится (имена фреймворков из заголовка фильтруются).
#   Настоящие pip-зависимости пишутся так же, например
#   speedtest-cli или aiohttp>=3 — они встанут до загрузки.
# Hotaru (plain .py in modules_loaded): owner .hotaruping,
# guest @bot hotaruhello, bot /hotarustart.
# Inside a .hmod the same names go to the manifest instead:
#   "commands": ["hotaruping"], "guest_commands": ["hotaruhello"],
#   "bot_commands": ["hotarustart"]
# and handlers are @hotaru_sdk.guest_command("hotaruhello") /
# @hotaru_sdk.bot_command("hotarustart") on a Cog (or plain
# guest_command_hotaruhello / bot_command_hotarustart functions).
from hotaru import loader, utils


@loader.tds
class HotaruGuestBot(loader.Module):
    strings = {"name": "HotaruGuestBot"}

    async def hotarupingcmd(self, message):
        await utils.answer(message, "hotaru owner pong")

    @loader.guest_command("hotaruhello", alias=["hotaruhi"])
    async def guest_hello(self, message):
        await message.reply(
            f"hotaru guest hello {message.guest_args or 'world'}")

    @loader.bot_command("hotarustart")
    async def bot_start(self, message):
        await message.reply("hotaru bot start")
