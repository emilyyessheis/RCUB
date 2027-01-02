# Complex Hikka synthetic: relative imports (incl. ..main,
# ..translations, ..inline.utils, ..database, ..pointers,
# ..inline.core), custom validators, db overloads, inline types,
# security groups, loop, super() lifecycle. Command: .complexhikka
from typing import NamedTuple

from .. import loader, security, utils, validators
from ..database import Database
from ..inline.core import InlineManager
from ..inline.types import BotMessage, InlineCall, InlineQuery
from ..inline.utils import (
    VALID_BUTTON_STYLES, InlineMarkupBuilder, process_buttons)
from ..main import heroku as main_heroku
from ..pointers import PointerList
from ..translations import MEME_LANGUAGES, Strings as TrStrings, fmt


class Item(NamedTuple):
    a: int
    b: str


@loader.tds
class HikkaComplex(loader.Module):
    """Complex Hikka synthetic checks."""

    strings = {
        "name": "HikkaComplex",
        "hello": "hello-complex",
        "grp_a": "1",
        "grp_b": "2",
    }
    strings_ru = {"hello": "privet-complex"}

    def __init__(self):
        self.config = loader.ModuleConfig(
            loader.ConfigValue(
                "doubled", 6, "custom validator",
                validator=validators.Validator(
                    lambda v: int(v) * 2, {"en": "double it"})),
            loader.ConfigValue(
                "pair", ["a", "b"], "fixed pair",
                validator=validators.Series(fixed_len=2)),
            loader.ConfigValue(
                "emoji", "👨‍👩‍👧", "one emoji",
                validator=validators.Emoji(length=1)),
        )

    async def client_ready(self, client, db):
        await super().client_ready(client, db)
        self.config_complete()

    async def on_dlmod(self, client=None, db=None):
        await super().on_dlmod()

    @loader.loop(interval=0, autostart=False)
    async def complexloop(self):
        pass

    @loader.watcher("only_pm", "out", regex="x")
    async def watcher(self, message):
        pass

    @security.owner
    async def complexhikkacmd(self, message):
        local_marker = "kw-ok"
        kwargs = utils.get_kwargs()
        self.db.set("tmpkey", 1)
        deleted = self.db.delete("tmpkey")
        pointer = self.db.pointer("items", [], item_type=Item)
        pointer.append({"a": 1, "b": "x"})
        reread = self.db.pointer("items", [], item_type=Item)
        self.db.set("scalar", 5)
        bucket = self.db[self.name]
        bucket.update({"bucket_key": 7})
        form = await utils.answer(
            message, "formtext",
            reply_markup=[{"text": "A", "url": "https://a.example"},
                          {"text": "B", "url": "https://b.example"}])
        gallery = await self.inline.gallery(
            message, "cap",
            [{"photo": "https://example.com/p.jpg",
              "text": "one"}])
        listing = await self.inline.list(
            message, ["a", "b"], "hdr")
        query = InlineQuery(query_id="qid", query="cmd arg",
                            offset="5", user_id=9)
        call = InlineCall("data", "unit1", self.inline,
                          chat_id=5, message_id=6,
                          from_user_id=9)
        bot_message = BotMessage(5, 6, self.inline, "unit1")
        builder = InlineMarkupBuilder()
        builder.add("One", url="https://example.com").row()
        builder.add("Two", callback=lambda c: None)
        group = security.SecurityGroup("g", [1], [{"p": 1}])
        loop_obj = type(self).__dict__["complexloop"]
        checks = {
            "custom_validator": self.config["doubled"] == 12
            and validators.Validator(
                lambda v: int(v) * 2).validate("3") == 6,
            "series_fixed": self.config["pair"] == ["a", "b"]
            and validators.Series().validate(
                x for x in "ab") == ["a", "b"],
            "emoji_grapheme": self.config["emoji"] == "👨‍👩‍👧",
            "strings_unknown": self.strings["nope"]
            == "Unknown strings: nope"
            and dict(self.strings("grp")) == {"a": "1", "b": "2"},
            "db_overloads": deleted
            and self.db.get("tmpkey") is None
            and isinstance(reread[0], Item)
            and reread[0].a == 1
            and self.db.pointer("scalar", 9) == 5
            and self.db.get("bucket_key") == 7,
            # Relative ..database/..inline.core resolve through
            # the shared rcub_modules tree (hikka facades), so
            # identity with loader.* is not required there.
            "loader_surface": loader.Database is not None
            and Database is not None
            and loader.InlineManager is not None
            and InlineManager is not None
            and loader.IMPORT_PIP_ALIASES["pil"] == "Pillow"
            and isinstance(loader.USER_INSTALL, bool)
            and bool(loader.VALID_APT_PACKAGES.search(
                "# packages: ffmpeg"))
            and bool(loader.VALID_APT_PACKAGES.search(
                "# scope: apt ffmpeg")),
            "utils": utils.chunks(
                (x for x in range(5)), 2) == [[0, 1], [2, 3], [4]]
            and isinstance(utils.ascii_faces, list)
            and utils.ascii_faces() in utils.ascii_faces
            and callable(utils.import_lib)
            and kwargs.get("local_marker") == "kw-ok"
            and utils.sanitise_text(
                "<tg-emoji emoji-id=1>🔥</tg-emoji> hi\x00")
            == "🔥 hi",
            "answer_form_flat_row": bool(form)
            and len(form.form.get("buttons") or []) == 1
            and len(form.form["buttons"][0]) == 2,
            "gallery_list": bool(gallery) and bool(listing),
            "inline_types": query.query_id == "qid"
            and query.query == "cmd arg"
            and query.args == "arg"
            and query.offset == "5"
            and query.from_user.id == 9
            and call.data == "data"
            and call.unit_id == "unit1"
            and call.message is not None
            and call.message.chat_id == 5
            and bot_message.chat_id == 5
            and bot_message.message_id == 6
            and bot_message.default_parse_mode == "html",
            "builder": builder.build()[0][0]["text"] == "One"
            and builder.build()[1][0]["text"] == "Two"
            and VALID_BUTTON_STYLES
            == {"danger", "primary", "success"}
            and isinstance(process_buttons(
                [[{"text": "B", "url": "https://x.example"}]]),
                list),
            "security": group.todict()["name"] == "g"
            and tuple(group)[1] == [1]
            and isinstance(security.groups, list)
            and isinstance(security.all_users, list),
            "main_translations": main_heroku.ready.is_set()
            and await main_heroku.web.get_url() is None
            and await main_heroku.save_client_session() is None
            and "uwu" in MEME_LANGUAGES
            and fmt("hi {name}", {"name": "x"}) == "hi x"
            and TrStrings(self)["hello"] in (
                "hello-complex", "privet-complex")
            and self.translator.raw_data is not None,
            "loop": loop_obj.interval == 0.1
            and await loop_obj.stop() is True,
            "allmodules": self.allmodules.record_module_error(
                "HikkaComplex", "test", "boom") is False
            and await self.allmodules.install_packages([]) is True
            and self.allmodules.update_modules_in_db() is True,
            "target_none": await utils.get_target(message) is None,
            "run_sync": await utils.run_sync(lambda: 42) == 42,
            "pointer_type": PointerList is not None,
        }
        await utils.answer(
            message,
            "complex-hikka:" + ",".join(
                "%s=%s" % (k, v) for k, v in checks.items()))
