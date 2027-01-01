# FTG config: loader.ModuleConfig / loader.ConfigValue.
#
# Upstream FTG ModuleConfig is a plain dict built from
# ("KEY", default, doc) triples with getdoc()/getdef(); doc may
# be a callable evaluated lazily. Later FTG modules also use
# ConfigValue("key", default, doc, validator=...) items. Both
# forms are accepted here. When the sidecar config classes are
# present this subclasses them (so _BaseModule._bind_config,
# persistence and .cfg keep working); standalone it is a real
# dict-backed implementation of the same surface.

_ftg_ConfigValueBase = _ftg_g("ConfigValue") or object
_ftg_ModuleConfigBase = (
    _ftg_g("_HikkaModuleConfig") or _ftg_g("ModuleConfig")
    or dict)


class _FTGConfigValue(_ftg_ConfigValueBase):
    """ConfigValue(option, default, doc, validator=None).

    value=/folder= (later FTG/Heroku form) are honored: value is
    the initial value, folder the category name."""

    def __init__(self, option=None, default=None, doc=None,
                 validator=None, **kwargs):
        value = kwargs.pop("value", None)
        self.folder = kwargs.pop("folder", None)
        if option is None:
            option = kwargs.pop("key", None)
        if doc is None:
            doc = kwargs.pop("description", None)
        else:
            kwargs.pop("description", None)
        if _ftg_ConfigValueBase is object:
            self.key = option
            self.option = option
            self._default = default
            self._description = doc
            self.validator = validator
            self.hidden = bool(kwargs.pop("hidden", False))
            self.on_change = kwargs.pop("on_change", None)
            self._value = value
            self._ftg_has_value = "value" in kwargs or \
                value is not None
        else:
            super().__init__(
                option, default, doc, validator=validator,
                **{k: v for k, v in kwargs.items()
                   if k in ("hidden", "on_change", "show_if")})
            if value is not None:
                self.set_value(value)

    # The sidecar base already provides default/doc/value/
    # get_value/set_value; the standalone fallback needs them.
    if _ftg_ConfigValueBase is object:
        @property
        def default(self):
            return self._default() if callable(self._default) \
                else self._default

        def get_description(self, owner=None):
            raw = self._description
            if callable(raw):
                try:
                    raw = _ftg_call_with_arity(raw, owner)
                except Exception:
                    raw = None
            return str(raw or "")

        @property
        def description(self):
            return self.get_description()

        @description.setter
        def description(self, value):
            self._description = value

        @property
        def doc(self):
            return self.get_description() or "No description"

        @doc.setter
        def doc(self, value):
            self._description = value

        @property
        def is_secret(self):
            return bool(getattr(self.validator, "secret", False))

        def set_value(self, value):
            if self.validator is not None and hasattr(
                    self.validator, "validate"):
                value = self.validator.validate(value)
            self._value = value
            self._ftg_has_value = True

        def get_value(self):
            if getattr(self, "_ftg_has_value", False):
                return self._value
            return self.default

        @property
        def value(self):
            return self.get_value()

        @value.setter
        def value(self, new_value):
            self.set_value(new_value)


class _FTGConfigCategory:
    """ConfigCategory(name, *ConfigValue, doc=): named group."""

    def __init__(self, name="", *items, doc="No description",
                 **kwargs):
        sidecar = _ftg_g("ConfigCategory")
        self.name = str(name or "")
        self.items = [item for item in items
                      if isinstance(item, _FTGConfigValue)
                      or hasattr(item, "key")]
        self._doc = doc
        self._sidecar = None
        if sidecar is not None:
            try:
                self._sidecar = sidecar(
                    self.name, *self.items, doc=doc, **kwargs)
            except Exception:
                self._sidecar = None

    def getdoc(self):
        return self._doc() if callable(self._doc) else self._doc

    def _config_values(self):
        return list(self.items)


def _ftg_normalize_config_items(items):
    """Triples / ConfigValues / categories / one dict -> items.

    Returns (config_values, categories, docs, defaults) where
    docs/defaults keep the upstream triple bookkeeping."""
    values, categories, docs, defaults = [], [], {}, {}
    items = list(items)
    if len(items) == 1 and isinstance(items[0], dict):
        items = [part for key, value in items[0].items()
                 for part in (key, value, "")]
    index = 0
    while index < len(items):
        item = items[index]
        if isinstance(item, _FTGConfigCategory):
            categories.append(item)
            for child in item.items:
                docs[child.key] = getattr(
                    child, "_description", None)
                defaults[child.key] = getattr(
                    child, "_default", None)
            # Sidecar base understands its own ConfigCategory
            # (grouped .cfg UI); standalone keeps plain values.
            if item._sidecar is not None and \
                    _ftg_ModuleConfigBase is not dict:
                values.append(item._sidecar)
            else:
                values.extend(item.items)
            index += 1
        elif isinstance(item, _FTGConfigValue) or (
                hasattr(item, "key")
                and hasattr(item, "get_value")):
            values.append(item)
            docs[item.key] = getattr(item, "_description", None)
            defaults[item.key] = getattr(
                item, "_default", None)
            index += 1
        elif isinstance(item, str):
            default = items[index + 1] \
                if index + 1 < len(items) else None
            doc = items[index + 2] \
                if index + 2 < len(items) else ""
            values.append(_FTGConfigValue(item, default, doc))
            docs[item] = doc
            defaults[item] = default
            index += 3
        else:
            # UI items from the sidecar config (Buttons/Row/...)
            # pass through untouched when the base supports them.
            values.append(item)
            index += 1
    return values, categories, docs, defaults


class _FTGModuleConfig(_ftg_ModuleConfigBase):
    """FTG ModuleConfig: upstream triple form + ConfigValue
    items, getdoc()/getdef() with lazy callable docs.

    Unknown keys raise KeyError on []/getdoc/getdef (upstream
    dict semantics); get() falls back to its default."""

    def __init__(self, *items, **kwargs):
        values, categories, docs, defaults = \
            _ftg_normalize_config_items(items)
        self._ftg_categories = {c.name: c for c in categories}
        self._ftg_option_categories = {}
        for category in categories:
            for item in category.items:
                self._ftg_option_categories[item.key] = \
                    category.name
        for item in values:
            folder = getattr(item, "folder", None)
            if folder and hasattr(item, "key"):
                self._ftg_option_categories[item.key] = folder
        # Upstream attribute names.
        self._docstrings = dict(docs)
        self._defaults = dict(defaults)
        if _ftg_ModuleConfigBase is dict:
            dict.__init__(self)
            self._values = {}
            self._owner = None
            self._persist = None
            for item in values:
                if hasattr(item, "key"):
                    self._values[item.key] = item
            self._sync()
        else:
            super().__init__(*values, **kwargs)
            for key, doc in docs.items():
                self._docstrings.setdefault(key, doc)
            for key, default in defaults.items():
                self._defaults.setdefault(key, default)

    # -- upstream surface -------------------------------------
    def getdoc(self, key, message=None):
        if key not in self._docstrings and key not in \
                getattr(self, "_values", {}):
            raise KeyError(key)
        doc = self._docstrings.get(key)
        if doc is None:
            item = self._values.get(key)
            if item is not None and hasattr(
                    item, "get_description"):
                return item.get_description(
                    getattr(self, "_owner", None)) or ""
            return ""
        if callable(doc):
            try:
                doc = _ftg_call_with_arity(doc, message) \
                    if message is not None else doc()
            except TypeError:
                doc = doc()
            self._docstrings[key] = doc
        return doc or ""

    def getdef(self, key):
        if key in self._defaults:
            default = self._defaults[key]
            return default() if callable(default) else default
        item = getattr(self, "_values", {}).get(key)
        if item is None:
            raise KeyError(key)
        return item.default

    def get_category(self, key):
        name = self._ftg_option_categories.get(key)
        return self._ftg_categories.get(name) if name else None

    def grouped_options(self):
        import collections
        result = collections.OrderedDict()
        for key in self.keys():
            category = self._ftg_option_categories.get(key)
            result.setdefault(category, []).append(key)
        return result

    def change_validator(self, key, validator):
        item = getattr(self, "_values", {}).get(key)
        if item is not None:
            item.validator = validator
        return self

    def reload(self):
        sync = getattr(super(), "_sync", None) \
            if _ftg_ModuleConfigBase is not dict else None
        if callable(sync):
            sync()
        elif _ftg_ModuleConfigBase is dict:
            self._sync()
        return self

    def load_from_dict(self, data):
        for key, value in dict(data or {}).items():
            if key in getattr(self, "_values", {}):
                self[key] = value
        return self

    # -- dict semantics (upstream) ----------------------------
    def __getitem__(self, key):
        if key not in getattr(self, "_values", {}):
            raise KeyError(key)
        if _ftg_ModuleConfigBase is dict:
            return self._values[key].get_value()
        return super().__getitem__(key)

    def get(self, key, default=None):
        if key not in getattr(self, "_values", {}):
            return default
        return self[key]

    if _ftg_ModuleConfigBase is dict:
        def _sync(self):
            dict.clear(self)
            for key, item in self._values.items():
                dict.__setitem__(self, key, item.get_value())

        def bind_owner(self, owner):
            self._owner = owner
            return self

        def __setitem__(self, key, value):
            if key not in self._values:
                raise KeyError(key)
            self._values[key].set_value(value)
            dict.__setitem__(
                self, key, self._values[key].get_value())
            if self._persist is not None:
                try:
                    self._persist(self.to_dict())
                except Exception as exc:
                    _ftg_log("ftg config persist failed: %s"
                             % exc)

        def __contains__(self, key):
            return key in self._values

        def __iter__(self):
            return iter(list(self._values))

        def __len__(self):
            return len(self._values)

        def keys(self):
            return list(self._values)

        def items(self):
            return [(k, v.get_value())
                    for k, v in self._values.items()]

        def values(self):
            return [v.get_value()
                    for v in self._values.values()]

        def update(self, mapping=None, **kwargs):
            data = dict(mapping) if mapping else {}
            data.update(kwargs)
            for key, value in data.items():
                self[key] = value

        def to_dict(self):
            return {k: v.get_value()
                    for k, v in self._values.items()}

        def from_dict(self, data):
            return self.load_from_dict(data)


# Validators: reuse the sidecar facade when present (same
# classes Hikka modules get); standalone, small real validators
# so ConfigValue(validator=validators.Integer()) still works.
def _ftg_make_validators():
    existing = _ftg_g("validators")
    if existing is not None:
        return existing

    class ValidationError(Exception):
        pass

    class Validator:
        internal_id = "Validator"
        secret = False

        def __init__(self, default=None, doc=None, **kwargs):
            self.default = default
            self._doc = doc

        def validate(self, value):
            return value

        def to_storage(self, value):
            return value

        def to_python(self, value):
            return value

        def get_doc(self, *args, **kwargs):
            return self._doc or ""

    def _typed(name, convert, check):
        def validate(self, value):
            if value is None:
                return None
            try:
                value = convert(value)
            except Exception:
                raise ValidationError(
                    "%s expected, got %r" % (name, value))
            if check is not None and not check(value):
                raise ValidationError(
                    "%s expected, got %r" % (name, value))
            return value
        return type(name, (Validator,), {
            "internal_id": name, "validate": validate})

    Boolean = _typed("Boolean", bool, None)
    Integer = _typed("Integer", int, None)
    Float = _typed("Float", float, None)
    String = _typed("String", str, None)
    TelegramID = _typed("TelegramID", int, lambda v: v != 0)
    EntityLike = _typed("EntityLike", str, None)
    Emoji = _typed("Emoji", str, None)
    Link = _typed("Link", str,
                  lambda v: v.startswith(("http://", "https://",
                                          "tg://")))
    Placeholders = _typed("Placeholders", str, None)

    class RegExp(Validator):
        internal_id = "RegExp"

        def __init__(self, pattern="", flags=0, doc=None,
                     **kwargs):
            super().__init__(doc=doc)
            self.pattern = pattern
            self.flags = flags

        def validate(self, value):
            if value is None:
                return None
            if not re.search(self.pattern, str(value),
                             self.flags or 0):
                raise ValidationError(
                    "%r does not match %r" % (value, self.pattern))
            return value

    class Choice(Validator):
        internal_id = "Choice"

        def __init__(self, possible_values=(), doc=None,
                     **kwargs):
            super().__init__(doc=doc)
            self.possible_values = list(possible_values or ())

        def validate(self, value):
            if self.possible_values and \
                    value not in self.possible_values:
                raise ValidationError(
                    "%r not in %r" % (value, self.possible_values))
            return value

    class MultiChoice(Choice):
        internal_id = "MultiChoice"

        def validate(self, value):
            values = list(value or [])
            for item in values:
                super().validate(item)
            return values

    class Series(Validator):
        internal_id = "Series"

        def __init__(self, inner=None, doc=None, **kwargs):
            super().__init__(doc=doc)
            self.inner = inner

        def validate(self, value):
            values = list(value or [])
            if self.inner is not None and hasattr(
                    self.inner, "validate"):
                return [self.inner.validate(v) for v in values]
            return values

    class Union(Validator):
        internal_id = "Union"

        def __init__(self, *inners, doc=None, **kwargs):
            super().__init__(doc=doc)
            self.inners = inners

        def validate(self, value):
            errors = []
            for inner in self.inners:
                try:
                    return inner.validate(value)
                except Exception as exc:
                    errors.append(str(exc))
            raise ValidationError("; ".join(errors))

    class Hidden(Validator):
        internal_id = "Hidden"
        secret = True

    class Secret(Hidden):
        internal_id = "Secret"

    namespace = types.SimpleNamespace(
        ValidationError=ValidationError, Validator=Validator,
        Boolean=Boolean, Integer=Integer, Float=Float,
        String=String, Choice=Choice, MultiChoice=MultiChoice,
        Series=Series, RegExp=RegExp, Link=Link, Hidden=Hidden,
        Secret=Secret, TelegramID=TelegramID,
        EntityLike=EntityLike, Emoji=Emoji, Union=Union,
        Placeholders=Placeholders,
        RandomLink=Series, RandomLinkList=list)
    return namespace


_ftg_validators = _ftg_make_validators()


def _ftg_validators_attrs():
    attrs = {}
    for name in ("ValidationError", "Validator", "Boolean",
                 "Integer", "Float", "String", "Choice",
                 "MultiChoice", "Series", "RegExp", "Link",
                 "Hidden", "Secret", "TelegramID", "EntityLike",
                 "Emoji", "Union", "Placeholders", "RandomLink",
                 "RandomLinkList"):
        value = getattr(_ftg_validators, name, None) \
            or _ftg_g(name)
        if value is not None:
            attrs[name] = value
    attrs["validators"] = _ftg_validators
    attrs["ALLOWED_EMOJIS"] = set()
    attrs["ConfigAllowedTypes"] = (tuple, list, str, int, bool,
                                    type(None))
    attrs["logger"] = _ftg_logger("validators")
    return attrs
