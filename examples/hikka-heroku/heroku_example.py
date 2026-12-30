# Heroku example: loader/validators/utils surface (audit_full/10).
# Absolute heroku imports, triple-form ModuleConfig, inline.utils,
# main.heroku dummy state, log.HerokuException, geek.compat,
# allmodules alias/dispatch/register_module. Command: .herokucheck
from heroku import geek, loader, security, utils, validators
from heroku.inline import utils as inline_utils
from heroku.log import HerokuException
from heroku.main import heroku as heroku_main
from heroku.types import HerokuReplyMarkup, SafeClientProxy


@loader.tds
class HerokuExample(loader.Module):
    """Heroku loader/validators/utils example."""

    strings = {"name": "HerokuExample", "hi": "heroku-hi"}

    def __init__(self):
        self.config = loader.ModuleConfig(
            "greeting", "yo", "greeting doc",
            loader.ConfigValue(
                "modes", ["a"], "modes doc",
                validator=validators.MultiChoice(["a", "b"])),
            loader.ConfigValue(
                "emoji", "🔥", "emoji doc",
                validator=validators.Emoji(length=1)),
            loader.ConfigValue(
                "link", "tg://user?id=1", "link doc",
                validator=validators.Link()),
            loader.ConfigValue(
                "secret", [1], "hidden doc",
                validator=validators.Hidden()),
            loader.ConfigValue(
                "either", 5, "union doc",
                validator=validators.Union(
                    validators.Integer(),
                    validators.String())),
        )

    async def client_ready(self, client, db):
        self.allmodules.add_alias("hchk", "herokucheck")

    @security.owner
    async def herokucheckcmd(self, message):
        markup = inline_utils.generate_markup(
            [[{"text": "B", "callback": lambda call: None}]])
        builder = inline_utils.InlineMarkupBuilder(
            [[{"text": "C", "url": "https://example.com"}]])
        dyn = await self.allmodules.register_module(
            "from .. import loader, utils\n"
            "@loader.tds\n"
            "class DynExample(loader.Module):\n"
            "    strings = {'name': 'DynExample'}\n"
            "    async def dynmodcmd(self, message):\n"
            "        await utils.answer(message, 'dyn-ok')\n",
            module_name="dyn_example")
        target, handler = self.allmodules.dispatch("hchk")
        checks = {
            "triple": self.config["greeting"] == "yo",
            "multichoice": validators.MultiChoice(
                ["a", "b"]).validate("a") == ["a"],
            "hidden": self.config["secret"] == [1],
            "markup": bool(markup and markup.get("inline_keyboard"))
            and bool(builder.build()),
            "main": heroku_main.ready.is_set(),
            "log": issubclass(HerokuException, Exception),
            "geek": "from ..utils import rand" in geek.compat(
                "from ..inline import rand, InlineQueryResultArticle"),
            "alias": target == "herokucheck" and handler is not None
            and "hchk" in self.allmodules.commands,
            "classname": self.allmodules.get_classname(self)
            == "HerokuExample",
            "dyn": dyn is not None
            and self.lookup("dynexample") is dyn,
            "types": isinstance([[{"text": "x"}]],
                                HerokuReplyMarkup)
            and SafeClientProxy(self.client) is not None,
            "owner_flag": bool(loader.OWNER),
            "utils": utils.get_args_raw(message) == ""
            and utils.BASEDIR != "",
        }
        await utils.answer(
            message,
            "heroku:" + ",".join(
                "%s=%s" % (k, v) for k, v in checks.items()))
