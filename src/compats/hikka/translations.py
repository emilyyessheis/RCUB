def _hh_patch_main_translations():
    """Wrap _main_attrs/_translations_attrs so EVERY later top
    (hikka/heroku/elys/rcub_modules relative imports) carries
    the Hikka main/translations surface."""
    if getattr(_main_attrs, "_hh_wrapped", False):
        return
    original_main = _main_attrs
    original_translations = _translations_attrs
    state = _HikkaMainState()

    def main_attrs(top):
        attrs = dict(original_main(top))
        base = os.path.dirname(os.path.abspath(_DB_PATH))
        attrs.update({
            "heroku": state,
            "hikka": state,
            "pixelazer": state,
            "ready": state.ready,
            "BASE_DIR": base,
            "LATIN_MOCK": "abcdefghijklmnopqrstuvwxyz",
            # 2.4.26 audit: main.py surface modules read.
            "CONFIG_PATH": os.path.join(base, "config.json"),
            "SuperList": _SuperList,
            "InteractiveAuthRequired": _InteractiveAuthRequired,
            "gen_port": _hh_gen_port,
            "Hikka": type(state),
            "Heroku": type(state),
            "IS_DOCKER": "DOCKER" in os.environ,
            "IS_TERMUX": "TERMUX_VERSION" in os.environ,
            "IS_CODESPACES": "CODESPACES" in os.environ,
            "IS_RAILWAY": "RAILWAY_ENVIRONMENT" in os.environ,
            "IS_WSL": "WSL_DISTRO_NAME" in os.environ,
            "IS_GOORM": False,
            "IS_LAVHOST": False,
            "PREMIUM_BOT_USERNAME_ENDINGS": ("bot",),
        })
        original_get = attrs.get("get_config_key")

        def get_config_key(key, default=None, _orig=original_get):
            value = _orig(key) if _orig is not None else False
            if value is False or value is None:
                return default if default is not None else False
            return value

        attrs["get_config_key"] = get_config_key
        return attrs

    def translations_attrs():
        attrs = dict(original_translations())
        supported = dict(attrs.get("SUPPORTED_LANGUAGES") or {})
        if "uk" in supported:
            supported.setdefault("ua", supported["uk"])
        if "ja" in supported:
            supported.setdefault("jp", supported["ja"])
        attrs["SUPPORTED_LANGUAGES"] = supported
        attrs["MEME_LANGUAGES"] = {
            "leet": "🏴☠️ 1337", "uwu": "🏴☠️ UwU",
            "tiktok": "🏴☠️ TikTokKid", "neofit": "🏴☠️ Neofit"}
        attrs["Strings"] = _HikkaStrings

        def fmt(text, *args, **kwargs):
            # fmt("hi {name}", {"name": "x"}) and fmt(..., name=)
            if args and isinstance(args[0], dict) and not kwargs:
                return str(text).format(**args[0])
            if args or kwargs:
                return str(text).format(*args, **kwargs)
            return str(text)

        attrs["fmt"] = fmt
        attrs.setdefault("PACKS", {})
        attrs.setdefault("LANGUAGE_COMPAT_ALIASES",
                         {"ua": "uk", "jp": "ja"})
        attrs.setdefault(
            "get_language_pack_path",
            lambda lang="en": os.path.join(
                os.path.dirname(os.path.abspath(_DB_PATH)),
                "langpacks", "%s.yml" % lang))
        attrs.setdefault("logger", _HikkaLogger("translations"))
        return attrs

    main_attrs._hh_wrapped = True
    globals()["_main_attrs"] = main_attrs
    globals()["_translations_attrs"] = translations_attrs

    # Translator: raw_data + _lang alias (original stub surface)
    if not getattr(Translator, "_hh_patched", False):
        Translator._hh_patched = True
        Translator.raw_data = property(
            lambda self: {getattr(self, "lang", "en"): {}})
        Translator._lang = property(
            lambda self: getattr(self, "lang", "en"),
            lambda self, value: setattr(self, "lang", value))
        original_getdict = Translator.getdict

        def getdict(self, key, **kwargs):
            result = original_getdict(self, key)
            if kwargs:
                formatted = {}
                for lang, value in result.items():
                    try:
                        formatted[lang] = str(value).format(
                            **kwargs)
                    except Exception:
                        formatted[lang] = value
                return formatted
            return result

        Translator.getdict = getdict


