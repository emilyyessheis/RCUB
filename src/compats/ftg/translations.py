# FTG translations / main / version / configurator.
#
# translations.core.Translator is upstream: packs are channel
# ids whose pinned document is JSON {"language":..,"data":{..}}
# marked with the #ftgtrnsl1 hashtag; getkey() negotiates the
# preferred languages, gettext() falls back to the source.
# main.py upstream is the process entrypoint -- in RCUB that
# lifecycle is kernel-owned, so main.main/amain/run_config are
# honest NotImplementedError while MemoryHandler, argument
# parsing and command/incoming dispatch helpers really work.

_FTG_TRANSLATION_MAGIC = "#ftgtrnsl1"


class _FTGTranslator:
    def __init__(self, packs=None, languages=None):
        self._packs = list(packs or [])
        self._languages = list(languages or ["en"])
        self._data = {}

    @property
    def lang(self):
        return self._languages[0] if self._languages else "en"

    async def init(self, client=None):
        if client is None:
            client = _ftg_g("_CLIENT")
        self._data = {}
        if client is None:
            return self
        for pack in self._packs:
            try:
                messages = await _ftg_maybe_await(
                    client.get_messages(pack, 1))
                message = messages[0] if isinstance(
                    messages, (list, tuple)) else messages
            except Exception:
                _ftg_log("ftg translation pack %r not found"
                         % (pack,))
                continue
            if message is None or not getattr(
                    message, "document", None):
                continue
            text = getattr(message, "message", "") or ""
            found = _FTG_TRANSLATION_MAGIC in text
            if not found:
                for entity in getattr(
                        message, "entities", None) or []:
                    offset = getattr(entity, "offset", 0)
                    length = getattr(entity, "length", 0)
                    if text[offset:offset + length] == \
                            _FTG_TRANSLATION_MAGIC:
                        found = True
                        break
            if not found:
                continue
            try:
                raw = await _ftg_maybe_await(
                    message.download_media(bytes))
                parsed = json.loads(raw.decode("utf-8")
                                    if isinstance(raw, bytes)
                                    else raw)
                self._data.setdefault(
                    parsed["language"], {}).update(
                    parsed["data"])
            except Exception as exc:
                _ftg_log("ftg translation pack parse failed: %s"
                         % exc)
        return self

    def set_preferred_languages(self, languages):
        self._languages = list(languages or ["en"])
        return self

    def _ftg_negotiate(self, locales):
        for preferred in self._languages:
            if preferred in locales:
                return preferred
            base = str(preferred).split("-")[0].split("_")[0]
            for locale in locales:
                if str(locale).split("-")[0].split("_")[0] \
                        == base:
                    return locale
        return locales[0] if locales else None

    def getkey(self, key):
        locales = [locale for locale, strings
                   in self._data.items() if key in strings]
        if locales:
            locale = self._ftg_negotiate(locales)
            return self._data.get(locale, {}).get(key, False)
        # Kernel langpack layer (sidecar translator) second.
        translator = _ftg_g("_translator")
        getkey = getattr(translator, "getkey", None)
        if callable(getkey):
            try:
                value = getkey(key)
                if value:
                    return value
            except Exception:
                pass
        return False

    def gettext(self, english_text):
        return self.getkey(english_text) or english_text


def _ftg_translations_attrs():
    attrs = {
        "Translator": _FTGTranslator,
        "ExternalTranslator": _FTGTranslator,
        "BaseTranslator": _FTGTranslator,
        "Strings": _FTGStrings,
        "MAGIC": _FTG_TRANSLATION_MAGIC,
        "translator": _ftg_g("_translator"),
        "logger": _ftg_logger("translations"),
    }
    for name in ("SUPPORTED_LANGUAGES", "LANGUAGE_ALIASES",
                 "LANGUAGE_COMPAT_ALIASES", "MEME_LANGUAGES",
                 "normalize_language",
                 "normalize_language_token",
                 "iter_language_codes",
                 "get_language_pack_path"):
        value = _ftg_g(name)
        if value is not None:
            attrs[name] = value
    attrs.setdefault("SUPPORTED_LANGUAGES",
                     ["en", "ru", "uk", "de", "es", "fr"])
    attrs.setdefault("LANGUAGE_ALIASES", {"ua": "uk",
                                          "jp": "ja"})
    fmt = _ftg_g("_translations_fmt")
    attrs["fmt"] = fmt if callable(fmt) else (
        lambda text, *a, **k: str(text).format(*a, **k)
        if a or k else str(text))
    try:
        import yaml as _yaml
        attrs["yaml"] = _yaml
    except Exception:
        pass
    return attrs


# -- main ------------------------------------------------------
class _FTGMemoryHandler(logging.Handler):
    """main.MemoryHandler: two buffers, dumps(lvl) for .logs."""

    def __init__(self, target=None, capacity=500):
        super().__init__(0)
        self.target = target or logging.StreamHandler()
        self.capacity = capacity
        self.buffer = []
        self.handledbuffer = []
        self.lvl = logging.WARNING

    def setLevel(self, level):
        self.lvl = level

    def dump(self):
        return self.handledbuffer + self.buffer

    def dumps(self, lvl=0):
        formatter = getattr(self.target, "formatter", None) \
            or logging.Formatter(logging.BASIC_FORMAT)
        return [formatter.format(record) for record in
                (self.buffer + self.handledbuffer)
                if record.levelno >= lvl]

    def emit(self, record):
        if len(self.buffer) + len(self.handledbuffer) \
                >= self.capacity:
            if self.handledbuffer:
                del self.handledbuffer[0]
            else:
                del self.buffer[0]
        self.buffer.append(record)
        if record.levelno >= self.lvl and self.lvl >= 0:
            self.acquire()
            try:
                for precord in self.buffer:
                    self.target.handle(precord)
                self.handledbuffer = (
                    self.handledbuffer[
                        -(self.capacity - len(self.buffer)):]
                    + self.buffer)
                self.buffer = []
            finally:
                self.release()


async def _ftg_handle_command(modules, db, event):
    """main.handle_command over the FTG registry: prefix,
    blacklist/whitelist, dispatch. Kernel dispatch normally
    owns this; the helper stays functional for modules that
    call it directly."""
    prefix = "."
    if db is not None:
        try:
            prefix = db.get("friendly_telegram.main",
                            "command_prefix", False) or "."
        except Exception:
            prefix = "."
    message = getattr(event, "message", event)
    text = getattr(message, "message", "") or ""
    if not text.startswith(prefix):
        return None
    if getattr(event, "via_bot_id", None):
        return None
    blacklist = []
    whitelist = []
    if db is not None:
        try:
            blacklist = db.get("friendly_telegram.main",
                               "blacklist_chats", []) or []
            whitelist = db.get("friendly_telegram.main",
                               "whitelist_chats", []) or []
        except Exception:
            pass
    chat_id = _ftg_get_chat_id(message)
    if chat_id in blacklist or (whitelist
                                and chat_id not in whitelist):
        return None
    body = text[len(prefix):]
    if not body:
        return None
    command = body.split(maxsplit=1)[0]
    registry = modules or _ftg_allmodules
    name, func = registry.dispatch(command)
    if func is None:
        return None
    try:
        message.message = name + body[len(command):]
    except Exception:
        pass
    return await _ftg_maybe_await(func(message))


async def _ftg_handle_incoming(modules, db, event):
    message = getattr(event, "message", event)
    registry = modules or _ftg_allmodules
    results = []
    for func in registry.watchers:
        try:
            results.append(await _ftg_maybe_await(func(message)))
        except Exception as exc:
            _ftg_log("ftg watcher failed: %s" % exc)
    return results


def _ftg_parse_arguments(argv=None):
    import argparse
    parser = argparse.ArgumentParser(prog="friendly-telegram")
    parser.add_argument("--setup", "-s", action="store_true")
    parser.add_argument("--phone", "-p", action="append")
    parser.add_argument("--token", "-t", action="append",
                        dest="tokens")
    parser.add_argument("--heroku", action="store_true")
    parser.add_argument("--local-db", dest="local",
                        action="store_true")
    parser.add_argument("--web-only", dest="web_only",
                        action="store_true")
    parser.add_argument("--no-web", dest="web",
                        action="store_false")
    parser.add_argument("--heroku-web-internal",
                        dest="heroku_web_internal",
                        action="store_true")
    return parser.parse_args(argv)


def _ftg_get_phones(arguments=None):
    phones = set(getattr(arguments, "phone", None) or [])
    authtoken = os.environ.get("authorization_strings", False)
    if authtoken:
        try:
            authtoken = json.loads(authtoken)
        except Exception:
            authtoken = False
    return phones, authtoken


def _ftg_get_api_token():
    """Env-only: RCUB owns api credentials, FTG's api_token.py
    file is never read or invented here."""
    api_id = os.environ.get("api_id")
    api_hash = os.environ.get("api_hash")
    if api_id and api_hash:
        return types.SimpleNamespace(
            ID=int(api_id) if str(api_id).isdigit() else api_id,
            HASH=api_hash)
    return None


def _ftg_sigterm(signum=None, handler=None):
    raise SystemExit(143)


def _ftg_main_not_owned(name):
    def _raise(*args, **kwargs):
        raise NotImplementedError(
            "friendly_telegram.main.%s: process lifecycle is "
            "owned by the RCUB kernel" % name)
    return _raise


def _ftg_main_attrs():
    base = _ftg_get_base_dir()
    ready = asyncio.Event()
    ready.set()
    state = types.SimpleNamespace(
        ready=ready, proxy=None, conn=None,
        clients=[_ftg_g("_CLIENT")] if _ftg_g("_CLIENT")
        else [],
        sessions=[],
        arguments=types.SimpleNamespace(
            phone=None, qr_login=False, no_git=True))
    attrs = {
        "MemoryHandler": _FTGMemoryHandler,
        "handle_command": _ftg_handle_command,
        "handle_incoming": _ftg_handle_incoming,
        "run_config": _ftg_main_not_owned("run_config"),
        "parse_arguments": _ftg_parse_arguments,
        "get_phones": _ftg_get_phones,
        "get_api_token": _ftg_get_api_token,
        "sigterm": _ftg_sigterm,
        "main": _ftg_main_not_owned("main"),
        "amain": _ftg_main_not_owned("amain"),
        "ftg": state,
        "friendly_telegram": state,
        "ready": ready,
        "__version__": _ftg_version_tuple(),
        "BASE_DIR": base,
        "clients": state.clients,
        "sessions": [],
        "arguments": state.arguments,
        "web_available": False,
        "logger": _ftg_logger("main"),
    }
    try:
        import pathlib as _pathlib
        attrs["BASE_PATH"] = _pathlib.Path(base)
        attrs["CONFIG_PATH"] = _pathlib.Path(base) \
            / "config.json"
        attrs["SESSIONS_DIR"] = os.path.join(base, "sessions")
    except Exception:
        attrs["BASE_PATH"] = base
        attrs["CONFIG_PATH"] = os.path.join(base, "config.json")
    sidecar_main = _ftg_g("_main_attrs")
    if callable(sidecar_main):
        try:
            for key, value in sidecar_main(
                    "friendly_telegram").items():
                attrs.setdefault(key, value)
        except Exception:
            pass
    return attrs


def _ftg_version_attrs():
    version = _ftg_version_tuple()
    return {
        "__version__": version,
        "version": version,
        "branch": "main",
        "commit": "unknown",
        "commit_full": "unknown",
        "NO_GIT": True,
        "get_branch": lambda: "main",
        "logger": _ftg_logger("version"),
    }


# -- configurator / heroku deploy (honest) ---------------------
class _FTGTDialog:
    """configurator.TDialog: text menu/input fallback."""

    OK = True
    NOT_OK = False

    def __init__(self):
        self._title = ""

    def set_background_title(self, title):
        self._title = title

    def menu(self, title, choices):
        print(self._title)
        print(title)
        for index, (key, description) in enumerate(choices, 1):
            print(" %d. %s %s" % (index, key, description))
        while True:
            try:
                choice = int(input("Choice: "))
            except (ValueError, EOFError, KeyboardInterrupt):
                return self.NOT_OK, None
            if 1 <= choice <= len(choices):
                return self.OK, choices[choice - 1][0]

    def inputbox(self, query, init=""):
        try:
            return self.OK, input(query + " ")
        except (EOFError, KeyboardInterrupt):
            return self.NOT_OK, init

    def msgbox(self, msg):
        print(msg)
        return self.OK

    def yesno(self, question):
        try:
            answer = input(question + " [y/N] ")
        except (EOFError, KeyboardInterrupt):
            return self.NOT_OK
        return self.OK if answer.lower().startswith("y") \
            else self.NOT_OK


def _ftg_validate_value(value):
    """configurator.validate_value: literal-eval config text."""
    import ast as _ast
    if not isinstance(value, str):
        return value
    try:
        return _ast.literal_eval(value)
    except (ValueError, SyntaxError):
        return value


def _ftg_configurator_attrs():
    def _not_owned(name):
        def _raise(*args, **kwargs):
            raise NotImplementedError(
                "friendly_telegram.configurator.%s: "
                "configuration is owned by the RCUB kernel "
                "(.cfg / web panel)" % name)
        return _raise

    return {
        "TDialog": _FTGTDialog,
        "TITLE": "Friendly Telegram Configurator",
        "MODULES": None,
        "DB": None,
        "validate_value": _ftg_validate_value,
        "modules_config": _not_owned("modules_config"),
        "module_config": _not_owned("module_config"),
        "run": _not_owned("run"),
        "api_config": _not_owned("api_config"),
        "logging_config": _not_owned("logging_config"),
        "factory_reset_check": _not_owned(
            "factory_reset_check"),
        "main_config": _not_owned("main_config"),
        "logger": _ftg_logger("configurator"),
    }


def _ftg_heroku_deploy_attrs():
    def _not_owned(name):
        def _raise(*args, **kwargs):
            raise NotImplementedError(
                "friendly_telegram.heroku.%s: Heroku deploy "
                "is not part of RCUB" % name)
        return _raise

    return {
        "publish": _not_owned("publish"),
        "get_app": _not_owned("get_app"),
        "get_repo": _not_owned("get_repo"),
        "logger": _ftg_logger("heroku"),
    }
