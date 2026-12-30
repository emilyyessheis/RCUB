# Ataraxia Screen + guest пример.
# Owner: .atascreen - Screen-форма (table/tap с kwargs/input/footer).
# Guest: @bot atascreenhello <имя> (нужен owner/sudo/admin или
# грант guest:atascreenhello, см. ../guest-bot/README.md).
# Bot: /atascreenstart в чате с inline-ботом.
from ataraxia import loader, utils
from ataraxia.inline.screens import Screen


@loader.tds
class AtaraxiaScreen(loader.Module):
    strings = {"name": "AtaraxiaScreen"}

    async def atascreencmd(self, message):
        screen = Screen()
        screen.add("<b>Ataraxia Screen</b>")
        screen.add(Screen.table(
            [["ключ", "значение"], ["пример", "screen"]], keys=True))
        screen.add(screen.row(
            screen.tap("Ещё", self._more, "tap-arg",
                       kwargs={"page": 2}),
            screen.copy("Копия", "ataraxia")))
        screen.keyboard([[
            screen.input("Ввести имя", self._typed, "имя",
                         "input-arg", kwargs={"kind": "name"}),
            screen.label("метка"),
        ]])
        screen.footer()
        await self.inline.form(
            "", message, rich_html=screen, force_me=True)

    async def _more(self, call, arg, page=None):
        screen = Screen()
        screen.toast = "страница %s" % page
        screen.add("tap: %s page=%s" % (arg, page))
        screen.footer("Закрыть")
        await self.inline.show(call, screen)

    async def _typed(self, call, typed, arg, kind=None):
        await call.edit("input: %s (%s, %s)" % (typed, arg, kind))

    @loader.guest_command("atascreenhello", alias=["atascreenhi"])
    async def guest_hello(self, message):
        await message.reply(
            "ataraxia screen guest hello %s"
            % (message.guest_args or "world"))

    @loader.bot_command("atascreenstart")
    async def bot_start(self, message):
        await message.reply("ataraxia screen bot start")
