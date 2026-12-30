# Complex Heroku synthetic: absolute heroku imports (database,
# pointers, inline.core, client, log, _internal, _local_storage,
# web), types/exceptions fields, security module surface,
# aiogram-style buttons. Command: .complexheroku
from heroku import loader, security, types, utils, validators
from heroku._internal import fw_protect, restart
from heroku._local_storage import RemoteStorage
from heroku.client import CustomTelegramClient
from heroku.database import Database
from heroku.inline import utils as inline_utils
from heroku.inline.core import InlineManager
from heroku.log import HerokuException, logger
from heroku.main import heroku as main_heroku
from heroku.pointers import PointerDict, PointerList
from heroku.types import InlineResults
from heroku.web.core import Web


class AiogramButton:
    def model_dump(self, exclude_none=True):
        return {"text": "AG", "callback_data": "ag",
                "style": "danger"}


@loader.tds
class HerokuComplex(loader.Module):
    """Complex Heroku synthetic checks."""

    strings = {"name": "HerokuComplex", "hi": "hi-complex"}

    def __init__(self):
        self.config = loader.ModuleConfig(
            loader.ConfigValue(
                "custom", "x", "custom doc",
                validator=validators.Validator(
                    lambda v: str(v).upper(),
                    {"en": "upper"}, _internal_id="Upper")),
            loader.ConfigValue(
                "secret", "s3cret", "secret doc",
                validator=validators.Secret()),
        )

    async def client_ready(self, client, db):
        await super().client_ready(client, db)

    @security.owner
    async def complexherokucmd(self, message):
        markup = inline_utils.generate_markup([[AiogramButton()]])
        results = InlineResults()
        results.add_article(title="T", text="body",
                            thumb="https://example.com/t.jpg")
        record = types.CacheRecordEntity("key", {"id": 1}, 3600)
        perms = types.CacheRecordPerms("e", "u", {"admin": True},
                                       3600)
        channel = types.CacheRecordFullChannel(5, "full", 3600)
        user = types.CacheRecordFullUser(7, "full", 3600)
        try:
            raise loader.CoreOverwriteError(module="Foo")
        except loader.CoreOverwriteError as error:
            overwrite = error
        form = await self.inline.form(
            "flat", message,
            [{"text": "A", "url": "https://a.example"},
             {"text": "B", "url": "https://b.example"}])
        checks = {
            "custom_validator": self.config["custom"] == "X",
            "types_alias": isinstance(
                [[{"text": "x"}]], types.HerokuReplyMarkup)
            and isinstance(5, types.JSONSerializable)
            and isinstance(None, types.JSONSerializable)
            and isinstance([], types.ListLike)
            and isinstance(lambda: None, types.Command),
            "cache_records": record.entity == {"id": 1}
            and not record.expired
            and perms.perms == {"admin": True}
            and channel.channel_id == 5
            and user.user_id == 7
            and hash(record) == hash(
                types.CacheRecordEntity("key", {}, 1)),
            "exceptions": loader.LoadError("boom").error_message
            == "boom"
            and overwrite.module == "Foo"
            and overwrite.type == "module"
            and "will not be overwritten" in str(overwrite)
            and loader.CoreUnloadError("Foo").module == "Foo"
            and loader.SelfUnload("bye").error_message == "bye"
            and HerokuException.from_exc_info() is not None,
            "aiogram_button": bool(markup)
            and markup["inline_keyboard"][0][0]["text"] == "AG",
            "flat_row": bool(form)
            and len(form.form.get("buttons") or []) == 1
            and len(form.form["buttons"][0]) == 2,
            "inline_results": len(results) == 1
            and results[0]["message"] == "body"
            and results[0]["thumbnail_url"]
            == "https://example.com/t.jpg",
            "security_module": isinstance(security.groups, list)
            and isinstance(security.all_users, list)
            and isinstance(security.get_flags(777), int)
            and await security.check(
                lambda: None, message) in (True, False),
            "submodules": Database is not None
            and PointerList is not None
            and PointerDict is not None
            and InlineManager is not None
            and CustomTelegramClient is not None
            and await RemoteStorage().fetch() is None
            and await Web().get_url() is None
            and await fw_protect() is None
            and await restart() is False,
            "main_log": main_heroku.ready.is_set()
            and main_heroku.arguments.port == 0
            and hasattr(logger, "info")
            and hasattr(logger, "exception"),
            "strings_unknown": self.strings["nope"]
            == "Unknown strings: nope",
            "utils": callable(utils.import_lib)
            and utils.get_commit_url() != ""
            and utils.get_git_status() != ""
            and utils.get_named_platform_emoji() != "🪐",
        }
        await utils.answer(
            message,
            "complex-heroku:" + ",".join(
                "%s=%s" % (k, v) for k, v in checks.items()))
