# ---------------------------------------------------------------------------
# Strings: external_strings, dict values by language, prefix
# groups, literal \n unescape, ua alias
# ---------------------------------------------------------------------------

def _hh_unescape(value):
    if isinstance(value, str) and "\\n" in value:
        return value.replace("\\n", "\n")
    return value


class _HikkaStrings(Strings):
    """translations.Strings(mod, translator) facade + Hikka
    unknown-key marker. The shim Strings(mod) treated the module
    object as a kernel and every key came back as itself;
    unknown keys returned the key (MCUB semantics) instead of
    "Unknown strings: <key>". Only Hikka/Heroku module strings
    get this class; MCUB strings keep shim semantics."""

    _hh_unknown_marker = True

    def __init__(self, mod=None, translator=None, **kwargs):
        self._mod = None
        self._translator = translator
        if mod is None or isinstance(mod, dict) or kwargs:
            super().__init__(mod, **kwargs)
            return
        raw = getattr(mod, "strings", None)
        if not isinstance(raw, dict):
            raw = {}
        extra = {}
        for lang in ("ru", "en", "uk", "ua", "de", "jp", "ja",
                     "uz", "kk", "be", "es", "fr", "it", "pt",
                     "tr"):
            table = getattr(mod, "strings_" + lang, None)
            if isinstance(table, dict) and table:
                extra["uk" if lang == "ua" else
                      "ja" if lang == "jp" else lang] = table
        lang = getattr(translator, "lang", None) \
            or getattr(translator, "_lang", None)
        super().__init__(
            raw, extra_locales=extra or None,
            name=raw.get("name") or type(mod).__name__,
            lang=lang)
        self._mod = mod

    def __getitem__(self, key):
        value = self._lookup(key)
        if value is not None:
            return value
        group = self._group(key) or self._prefix_group(key)
        if group is not None:
            return group
        return "Unknown strings: %s" % key

    def __call__(self, key, *args, **kwargs):
        value = self._lookup(key)
        if value is not None:
            if not args and not kwargs:
                return value
            try:
                return value.format(*args, **kwargs)
            except Exception:
                return value
        group = self._group(key) or self._prefix_group(key)
        if group is not None:
            return group
        return "Unknown strings: %s" % key

    def get(self, key, default=None):
        value = self._lookup(key)
        if value is not None:
            return value
        group = self._group(key) or self._prefix_group(key)
        if group is not None:
            return group
        return default if default is not None \
            else "Unknown strings: %s" % key


def _hh_patch_strings():
    if getattr(Strings, "_hh_patched", False):
        return
    Strings._hh_patched = True
    original_lookup = Strings._lookup
    original_call = Strings.__call__
    original_group = Strings._group

    def _group(self, key):
        group = original_group(self, key)
        if group is not None:
            table = self._group_table(key) or {}
            if "name" not in table:
                # _group() seeds the group with the module name,
                # which then leaked into dict(group) as a fake
                # "name" string.
                group._name = None
                group._flat.pop("name", None)
                group._sync()
        return group

    Strings._group = _group

    def _external(self):
        return self.__dict__.setdefault("_external_strings", {})

    Strings.external_strings = property(
        _external,
        lambda self, value: self.__dict__.__setitem__(
            "_external_strings", dict(value or {})))

    def _lookup(self, key):
        external = self.__dict__.get("_external_strings") or {}
        if key in external:
            return _hh_unescape(external[key])
        value = original_lookup(self, key)
        if value is None:
            # {"k": {"en": ..., "ru": ...}} language table: the
            # shim absorbed it as a group; pick the locale when
            # every group key is a language code.
            table = self._group_table(key) or {}
            langs = {"en", "ru", "uk", "ua", "de", "jp", "uz",
                     "kk", "be", "es", "fr", "it", "pt", "tr"}
            if table and set(table) <= langs:
                for locale in (self.locale, "ru", "en"):
                    if locale in table:
                        return _hh_unescape(table[locale])
                return next(iter(table.values()))
            return None
        return _hh_unescape(value)

    def _prefix_group(self, key):
        prefix = str(key) + "_"
        merged = {}
        for source in (self._flat,
                       self._nested.get(self.locale) or {}):
            for name, value in source.items():
                if name.startswith(prefix) \
                        and isinstance(value, str):
                    merged[name[len(prefix):]] = _hh_unescape(value)
        if not merged:
            return None
        group = Strings(name=self._name, lang=self.locale,
                        langpack=False)
        group._flat = merged
        if "name" not in merged:
            group._name = None
        group._sync()
        return group

    def __call__(self, key, *args, **kwargs):
        if self._lookup(key) is None:
            group = self._group(key) or _prefix_group(self, key)
            if group is not None:
                return group
        return original_call(self, key, *args, **kwargs)

    Strings._lookup = _lookup
    Strings.__call__ = __call__
    Strings._prefix_group = _prefix_group


def _hh_patch_build_strings():
    if getattr(_BaseModule, "_hh_strings_patched", False):
        return
    _BaseModule._hh_strings_patched = True
    original = _BaseModule._build_strings

    def _build_strings(self):
        strings = original(self)
        # Hikka spells Ukrainian strings_ua; shim _LANGS has uk.
        table = _class_attr(type(self), "strings_ua")
        if isinstance(table, dict) and table:
            strings._absorb_table("uk", table)
            strings._sync()
        if isinstance(self, (HikkaModule, Library)) \
                and type(strings) is Strings:
            # Hikka unknown-key marker without touching MCUB
            # module strings (ModuleBase keeps shim semantics).
            strings.__class__ = _HikkaStrings
            strings._mod = self
            strings._translator = globals().get("_translator")
        return strings

    _BaseModule._build_strings = _build_strings

    original_get_string = _BaseModule.get_string

    def get_string(self, key, *args, **kwargs):
        value = original_get_string(self, key, *args, **kwargs)
        if isinstance(value, str) \
                and value.startswith("Unknown strings: "):
            default = kwargs.get("default")
            return default if default is not None else key
        return value

    _BaseModule.get_string = get_string


