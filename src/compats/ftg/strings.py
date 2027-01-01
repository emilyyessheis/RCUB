# FTG strings: module.strings dict + translations.Strings.
#
# Upstream FTG strings are a plain dict on the class
# ({"name": ..., "pong": ...}), copied and translated by
# loader.Modules.send_config_one via babel.getkey(). Later FTG
# modules use strings_ru/strings_en tables and callable
# strings("key", *args). _FTGStrings covers both: subclass of
# the sidecar Strings when present (langpack layer included),
# plain dict-backed standalone. Unknown keys read as
# "Unknown strings: <key>" (later-FTG/Hikka marker) instead of
# crashing a command on a typo'd key; .get() keeps dict
# default semantics.

_ftg_StringsBase = _ftg_g("Strings") or dict
_FTG_STRING_LOCALES = ("ru", "en", "uk", "ua", "de", "jp", "ja",
                       "uz", "kk", "be", "es", "fr", "it", "pt",
                       "tr")


class _FTGStrings(_ftg_StringsBase):
    """Strings(dict) / Strings(module, translator=None)."""

    def __init__(self, mod=None, translator=None, **kwargs):
        self._ftg_mod = None
        self._ftg_translator = translator
        raw, extra, name = {}, {}, None
        if isinstance(mod, dict):
            raw = dict(mod)
            name = raw.get("name")
            for locale in _FTG_STRING_LOCALES:
                table = kwargs.pop("strings_" + locale, None)
                if isinstance(table, dict) and table:
                    extra[locale] = table
        elif mod is not None:
            # Module instance/class: own tables win, locale
            # tables ride along as extra locales.
            raw_attr = getattr(mod, "strings", None)
            if isinstance(raw_attr, dict):
                raw = dict(raw_attr)
            name = raw.get("name") or getattr(
                mod, "name", None) or type(mod).__name__
            for locale in _FTG_STRING_LOCALES:
                table = getattr(mod, "strings_" + locale, None)
                if isinstance(table, dict) and table:
                    extra["uk" if locale == "ua" else
                          "ja" if locale == "jp" else locale] = \
                        table
            self._ftg_mod = mod
        if kwargs.get("extra_locales"):
            extra.update(kwargs.pop("extra_locales"))
        name = kwargs.pop("name", None) or name
        lang = kwargs.pop("lang", None) or getattr(
            translator, "lang", None) or getattr(
            translator, "_lang", None)
        if _ftg_StringsBase is dict:
            dict.__init__(self)
            self._ftg_raw = {str(k): v for k, v in raw.items()}
            self._ftg_extra = extra
            self._ftg_name = name
            self.locale = (lang or _ftg_g("_LANG") or "en").lower()
            self._ftg_sync()
        else:
            super().__init__(
                raw, kwargs.pop("ui_texts", None),
                extra_locales=extra or None, name=name,
                lang=lang)

    # -- standalone dict backing ------------------------------
    if _ftg_StringsBase is dict:
        def _ftg_merged(self):
            merged = {}
            for locale in ("en", "ru", self.locale):
                table = self._ftg_extra.get(locale)
                if isinstance(table, dict):
                    merged.update(table)
            merged.update(self._ftg_raw)
            table = self._ftg_extra.get(self.locale)
            if isinstance(table, dict):
                merged.update(table)
            if self._ftg_name:
                merged.setdefault("name", self._ftg_name)
            return merged

        def _ftg_sync(self):
            dict.clear(self)
            for key, value in self._ftg_merged().items():
                dict.__setitem__(self, key, value)

        def _lookup(self, key):
            value = self._ftg_merged().get(key)
            return None if value is None else str(value) \
                if not isinstance(value, dict) else value

        def __setitem__(self, key, value):
            self._ftg_raw[str(key)] = value
            dict.__setitem__(self, key, value)

        def keys(self):
            return list(self._ftg_merged())

        def items(self):
            return list(self._ftg_merged().items())

        def set_locale(self, lang):
            self.locale = (lang or "en").lower()
            self._ftg_sync()
            return self

        @property
        def name(self):
            return self._ftg_name

    # -- shared surface ---------------------------------------
    def _ftg_lookup(self, key):
        lookup = getattr(super(), "_lookup", None) \
            if _ftg_StringsBase is not dict else self._lookup
        if callable(lookup):
            try:
                return lookup(key)
            except Exception:
                return None
        value = dict.get(self, key)
        return value

    def __getitem__(self, key):
        value = self._ftg_lookup(key)
        if value is not None:
            return value
        group = None
        group_fn = getattr(super(), "_group", None) \
            if _ftg_StringsBase is not dict else None
        if callable(group_fn):
            try:
                group = group_fn(key)
            except Exception:
                group = None
        if group is not None:
            return group
        return "Unknown strings: %s" % key

    def get(self, key, default=None):
        value = self._ftg_lookup(key)
        return value if value is not None else default

    def __call__(self, key, *args, **kwargs):
        value = self._ftg_lookup(key)
        if value is None:
            return "Unknown strings: %s" % key
        if not args and not kwargs:
            return value
        try:
            return str(value).format(*args, **kwargs)
        except Exception:
            return value

    def __contains__(self, key):
        return self._ftg_lookup(key) is not None

    def copy(self):
        return _FTGStrings(
            {key: self._ftg_lookup(key) for key in self.keys()
             if self._ftg_lookup(key) is not None})


def _ftg_build_strings(instance):
    """Module._build_strings for FTG instances: class tables
    (strings + strings_<locale>) into _FTGStrings."""
    cls = type(instance)
    raw = None
    for klass in cls.__mro__:
        if "strings" in klass.__dict__:
            raw = klass.__dict__["strings"]
            break
    extra = {}
    for locale in _FTG_STRING_LOCALES:
        for klass in cls.__mro__:
            table = klass.__dict__.get("strings_" + locale)
            if isinstance(table, dict) and table:
                extra[locale] = table
                break
    ui_texts = None
    for klass in cls.__mro__:
        if "_ui_texts" in klass.__dict__:
            ui_texts = klass.__dict__["_ui_texts"]
            break
    name = None
    if isinstance(raw, dict):
        name = raw.get("name")
    name = name or getattr(instance, "name", None) \
        or cls.__name__
    if _ftg_StringsBase is dict:
        return _FTGStrings(
            raw if isinstance(raw, dict) else {},
            name=name, extra_locales=extra or None)
    return _FTGStrings(
        raw if isinstance(raw, dict) else {},
        ui_texts=ui_texts, extra_locales=extra or None,
        name=name)
