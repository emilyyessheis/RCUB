# ---------------------------------------------------------------------------
# Validators facade
# ---------------------------------------------------------------------------

class _HikkaRegExp(RegExp):
    """RegExp(pattern, flags=0, description=None): the third
    positional is the doc, not a default value."""

    def __init__(self, pattern, flags=0, description=None, **kw):
        # MCUB form RegExp(pattern, default, flags) vs Hikka
        # RegExp(pattern, flags, description): a str second arg
        # with an int third (or default=/fullmatch= kwargs) is
        # the MCUB default, otherwise it is the Hikka doc.
        if isinstance(flags, str) and (
                isinstance(description, int)
                or "default" in kw or "fullmatch" in kw):
            super().__init__(pattern, flags,
                             flags=description or 0, **kw)
            return
        if isinstance(flags, (dict, str)) and description is None:
            description, flags = flags, 0
        kw.setdefault("fullmatch", False)
        super().__init__(pattern, kw.pop("default", ""),
                         flags=flags or 0, **kw)
        if description is not None:
            self.doc = description if isinstance(description, dict) \
                else {"en": str(description)}


class _HikkaBoolean(Boolean):
    """Hikka Boolean: only 0/1 numbers, not any number (MCUB)."""

    def validate(self, value):
        if isinstance(value, (int, float)) \
                and not isinstance(value, bool) \
                and value not in (0, 1):
            raise ValidationError("Expected boolean")
        return super().validate(value)


class _HikkaString(String):
    """Hikka String: None -> "" (MCUB: None -> None)."""

    def validate(self, value):
        if value is None:
            return ""
        return super().validate(value)


class _HikkaMultiChoice(MultiChoice):
    """Hikka MultiChoice wraps a scalar and returns a list
    (MCUB: scalar raises, tuple/set preserved)."""

    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        choices = self.choices

        def _validate(value):
            if not isinstance(value, (list, tuple, set)):
                value = [value]
            invalid = [v for v in value if v not in choices]
            if invalid:
                raise ValidationError("Invalid choices: %s" % invalid)
            return list(value)

        _validate.keywords = {"possible_values": choices}
        self.validate = _validate


class _HikkaHidden(Hidden):
    """Hikka Hidden accepts any value (MCUB wraps String)."""

    def __init__(self, validator=None, default=None, **kw):
        Validator.__init__(self, default, doc=kw.get("doc"))
        self.validator = validator

    def validate(self, value):
        if self.validator is None:
            return value
        return self.validator.validate(value)


class _HikkaTelegramID(TelegramID):
    """Hikka TelegramID rejects zero by default (MCUB default=0
    implies allow_zero)."""

    def __init__(self, default=0, *args, **kwargs):
        super().__init__(default, *args, **kwargs)
        if not kwargs.get("allow_zero"):
            self.allow_zero = False


class _HikkaEntityLike(EntityLike):
    """Hikka EntityLike also accepts "me" (self)."""

    def validate(self, value):
        if isinstance(value, str) and value.strip().lower() in (
                "me", "self"):
            return value.strip()
        return super().validate(value)


class _HikkaSeries(Series):
    """Series(separator=",", *, validator=None, min_len=None,
    max_len=None): the shim Series takes validator first, so
    Series(",", validator=Integer()) died with "multiple values
    for argument 'validator'". MCUB Series(validator) positional
    still works."""

    def __init__(self, separator=",", *args, validator=None,
                 min_len=None, max_len=None, fixed_len=None,
                 default=None, **kw):
        if not isinstance(separator, str):
            # MCUB positional validator / default list.
            if validator is None and hasattr(separator, "validate"):
                validator, separator = separator, ","
            elif isinstance(separator, (list, tuple)):
                default, separator = list(separator), ","
        if args and validator is None:
            validator = args[0]
        if fixed_len is None:
            fixed_len = kw.pop("fixed_len", None)
        else:
            kw.pop("fixed_len", None)
        self.fixed_len = fixed_len
        super().__init__(validator=validator, default=default,
                         min_len=min_len, max_len=max_len,
                         separator=separator, **kw)

    def validate(self, value):
        # Original: any Iterable except bytes/dict is list-like
        # (the shim only took list/tuple/set, generators died);
        # fixed_len is an exact length requirement.
        if isinstance(value, str):
            result = [v.strip() for v in value.split(self.separator)
                      if v.strip()] if self.separator else [value]
        elif isinstance(value, (bytes, bytearray, dict)):
            raise ValidationError("Passed value must be list-like")
        else:
            try:
                result = list(value)
            except TypeError:
                raise ValidationError(
                    "Passed value must be list-like")
        if self.validator is not None:
            result = [self.validator.validate(v) for v in result]
        if self.fixed_len is not None \
                and len(result) != self.fixed_len:
            raise ValidationError(
                "Passed value must contain exactly %s items"
                % self.fixed_len)
        if self.min_len is not None and len(result) < self.min_len:
            raise ValidationError(
                "At least %s items required" % self.min_len)
        if self.max_len is not None and len(result) > self.max_len:
            raise ValidationError(
                "At most %s items allowed" % self.max_len)
        return result


def _hh_grapheme_len(text):
    """Approximate grapheme-cluster count (upstream Emoji uses
    the grapheme library): ZWJ sequences, skin tones, variation
    selectors, combining marks, keycaps and regional-indicator
    flag pairs each count as one emoji."""
    import unicodedata
    count = 0
    join_next = False
    regional_pending = False
    for char in str(text):
        code = ord(char)
        if code == 0x200D:  # ZWJ joins the next codepoint
            join_next = True
            continue
        if join_next:
            join_next = False
            continue
        if code in (0xFE0E, 0xFE0F, 0x20E3) \
                or 0x1F3FB <= code <= 0x1F3FF \
                or 0xE0020 <= code <= 0xE007F \
                or unicodedata.combining(char) \
                or unicodedata.category(char) in ("Mn", "Me"):
            continue
        if 0x1F1E6 <= code <= 0x1F1FF:  # regional indicator
            if regional_pending:
                regional_pending = False
                continue
            regional_pending = True
            count += 1
            continue
        regional_pending = False
        count += 1
    return count


def _hh_patch_validator_base():
    """Patch the shim Validator/Emoji in place (identity and
    isinstance for every subclass stay intact):

    * Validator(callable, doc, _internal_id) is the Heroku
      custom-validator form: validate() IS the callable. It used
      to be silently ignored (validate returned the raw value).
    * Validator({"en": doc}) / Validator("doc") positional doc.
    * MCUB Validator(default, doc=, internal_id=) and every
      subclass super().__init__(default, doc=...) keep working:
      only the exact base class treats a str/dict/callable first
      argument as doc/custom.
    * Emoji length counts grapheme clusters, not codepoints
      (a ZWJ family is one emoji)."""
    if getattr(Validator, "_hh_patched", False):
        return
    Validator._hh_patched = True
    if not hasattr(Validator, "secret"):
        Validator.secret = False
    original_init = Validator.__init__

    def __init__(self, *args, **kwargs):
        custom = kwargs.pop("validator", None)
        if not callable(custom):
            custom = None
        internal = kwargs.pop("_internal_id", None) \
            or kwargs.get("internal_id")
        if type(self) is Validator and args:
            first, rest = args[0], list(args[1:])
            if callable(first):
                custom = first
                doc = rest.pop(0) if rest else kwargs.get("doc")
                if rest and internal is None:
                    internal = rest.pop(0)
                kwargs["doc"] = doc
                if internal is not None:
                    kwargs["internal_id"] = internal
                args = (kwargs.pop("default", None),)
            elif isinstance(first, (dict, str)):
                doc = first
                if rest and internal is None \
                        and isinstance(rest[0], str):
                    internal = rest.pop(0)
                kwargs.setdefault("doc", doc)
                if internal is not None:
                    kwargs["internal_id"] = internal
                args = (kwargs.pop("default", None),)
        elif internal is not None:
            kwargs["internal_id"] = internal
        original_init(self, *args, **kwargs)
        if isinstance(getattr(self, "doc", None), str):
            self.doc = {"en": self.doc}
        self._custom_validate = custom

    def validate(self, value):
        custom = getattr(self, "_custom_validate", None)
        if custom is not None:
            return custom(value)
        return value

    Validator.__init__ = __init__
    Validator.validate = validate

    def emoji_validate(self, value):
        val = "" if value is None else str(value)
        if not val:
            raise ValidationError("Expected emoji, got empty string")
        # MCUB parity: letters/plain text are not emoji (Hikka
        # grapheme counting below still applies to real emoji).
        import unicodedata as _ud
        for _i, _ch in enumerate(val):
            if _ch.isspace():
                continue
            _code = ord(_ch)
            if (0x1F000 <= _code <= 0x1FAFF
                    or 0x2600 <= _code <= 0x27BF
                    or 0x2300 <= _code <= 0x23FF
                    or _code in (0xFE0E, 0xFE0F, 0x200D, 0x20E3,
                                 0x00A9, 0x00AE, 0x203C, 0x2049,
                                 0x2122, 0x2139, 0x3030, 0x303D)
                    or _ud.category(_ch) in ("Mn", "Me", "Cf")):
                continue
            if _ch in "0123456789#*" and "⃣" in val[_i:_i + 3]:
                continue
            raise ValidationError("Expected emoji characters only")
        count = _hh_grapheme_len(val)
        length = getattr(self, "length", None)
        if length is not None and count != length:
            raise ValidationError(
                "Expected exactly %s emoji" % length)
        min_count = getattr(self, "min_count", None)
        if min_count is not None and count < min_count:
            raise ValidationError(
                "Expected at least %s emoji" % min_count)
        max_count = getattr(self, "max_count", None)
        if max_count is not None and count > max_count:
            raise ValidationError(
                "Expected at most %s emoji" % max_count)
        return val

    Emoji.validate = emoji_validate


_VALIDATOR_DOCS = {
    "Boolean": "boolean value", "Integer": "integer value",
    "Float": "float value", "String": "string value",
    "Choice": "one of allowed values",
    "MultiChoice": "multiple allowed values",
    "Series": "series value", "RegExp": "regexp value",
    "Link": "url value", "Hidden": "hidden value",
    "TelegramID": "telegram id value",
    "EntityLike": "entity-like value", "NoneType": "null value",
    "Union": "union value", "Emoji": "emoji value",
    "RandomLink": "random link value",
}


def _hh_patch_validator_docs():
    for name, doc in _VALIDATOR_DOCS.items():
        cls = globals().get(name)
        if cls is None or getattr(cls, "_hh_doc_patched", False):
            continue
        original_init = cls.__init__

        def make_init(original, text):
            def __init__(self, *args, **kwargs):
                original(self, *args, **kwargs)
                if not getattr(self, "doc", None) \
                        or self.doc == {"en": ""}:
                    self.doc = {"en": text}
            return __init__

        cls.__init__ = make_init(original_init, doc)
        cls._hh_doc_patched = True


