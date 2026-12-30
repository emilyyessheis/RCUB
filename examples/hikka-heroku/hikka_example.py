# Hikka example: loader/validators/utils surface (audit_full/08).
# Relative imports, @loader.tds, strings + strings_ru/ua,
# ModuleConfig with Hikka validators, placeholder, watcher,
# inline/callback handlers. Command: .hikkacheck a | b
import re

from .. import loader, security, utils


@loader.tds
class HikkaExample(loader.Module):
    """Hikka loader/validators/utils example."""

    strings = {
        "name": "HikkaExample",
        "hello": {"en": "hello-en", "ru": "hello-ru"},
        "btn_ok": "OK",
        "btn_no": "NO",
        "nl": r"line1\nline2",
    }
    strings_ru = {"hello": "privet-ru"}
    strings_ua = {"hello": "pryvit-ua"}

    def __init__(self):
        self.config = loader.ModuleConfig(
            loader.ConfigValue(
                "tags", ["a", "b"], "comma tags",
                validator=loader.validators.Series(
                    ",", validator=loader.validators.String())),
            loader.ConfigValue(
                "mode", "fast", "mode doc",
                validator=loader.validators.Choice(
                    ["fast", "slow"])),
            loader.ConfigValue(
                "pattern", "123abc", "regexp doc",
                validator=loader.validators.RegExp(
                    r"\d+", re.IGNORECASE, {"en": "digits first"})),
            loader.ConfigValue(
                "owner_id", 777, "owner id",
                validator=loader.validators.TelegramID()),
            loader.ConfigValue(
                "count", 123, "three digits",
                validator=loader.validators.Integer(digits=3)),
            loader.ConfigValue(
                "ratio", 1.5, "ratio",
                validator=loader.validators.Float(minimum=1.0)),
            loader.ConfigValue(
                "flag", True, "flag",
                validator=loader.validators.Boolean()),
        )

    async def client_ready(self, client, db):
        self.strings.external_strings = {"ext": "external-ok"}
        self.set("ready", True)

    @loader.placeholder
    async def hikka_ph(self, data=None):
        return "ph-value"

    @loader.watcher("only_pm")
    async def watcher(self, message):
        pass

    @loader.inline_handler()
    async def hikka_inline_handler(self, query):
        pass

    @loader.callback_handler()
    async def hikka_callback_handler(self, call):
        pass

    @loader.command(ru_doc="проверка hikka", en_doc="hikka check")
    @security.owner
    async def hikkacheckcmd(self, message):
        args = utils.get_args_split_by(message, "|")
        placeholders = await utils.get_placeholders(
            {}, "{hikka_ph}")
        checks = {
            "series": self.config["tags"] == ["a", "b"]
            and loader.validators.Series().validate("x,y")
            == ["x", "y"],
            "choice": self.config["mode"] == "fast"
            and self.config.getdoc("mode") == "mode doc"
            and self.config.getdef("mode") == "fast",
            "regexp": self.config["pattern"] == "123abc",
            "missing": self.config["nope"] is None
            and self.config.get("nope", "D") == "D",
            "args": args == ["a", "b"],
            "split": list(utils.smart_split(
                "hello world foo", length=5))
            == ["hello", "world", "foo"],
            "escape": utils.escape_non_html("<b>x</b> & y")
            == "x &amp; y",
            "url": utils.check_url("https://example.com")
            and not utils.check_url("tg:foo"),
            "entity": utils.get_entity_url(
                type("E", (), {"username": "durov", "id": 1})())
            == "tg://resolve?domain=durov",
            "strings": self.strings["ext"] == "external-ok"
            and self.strings("btn")["ok"] == "OK"
            and "\n" in self.strings["nl"],
            "placeholder": placeholders.get("hikka_ph")
            == "ph-value",
            "commands": "hikkacheck" in self.commands
            and "hikkacheck" in self.heroku_commands,
            "lookup": self.lookup("hikkaexample") is self
            and self.lookup("loader") is not None,
            "ready": bool(self.get("ready")),
        }
        await utils.answer(
            message,
            "hikka:" + ",".join(
                "%s=%s" % (k, v) for k, v in checks.items()))
