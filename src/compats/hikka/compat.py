# Hikka/Heroku compat: loader/validators/utils/types/security/inline.
#
# Audit: audit_full/08-hikka-loader.md + 10-heroku.md. Most P0s of
# those audits (Series/RegExp/Float validators, security.check /
# get_flags, import_lib Library instances, lookup, find_spec) were
# already fixed in the sidecar shim itself; this file finishes the
# remaining loader/validators/utils surface in compats, where the
# dialect facades belong:
#
#   * loader.ModuleConfig/ConfigValue Hikka facade: cfg[missing]
#     is None (MCUB core.* config keeps KeyError), get() falls back
#     to default on None, getdoc/getdef/change_validator/reload/
#     load_from_dict, default validated at construction.
#   * validators.RegExp(pattern, flags, description) positional
#     description + real validator docs.
#   * loader: Safe*Proxy, Placeholder, HerokuReplyMarkup,
#     get_module_hash, set_session_access_hashes, security
#     constants (OWNER/SUDO/.../BITMAP) on loader itself.
#   * decorators: ru_doc/en_doc -> doc_ru/doc_en/__doc_ru__,
#     __inline_handler_kwargs__/__callback_handler_kwargs__,
#     __watcher_tags__, placeholder auto-registration.
#   * Module: commands/heroku_commands/inline_handlers/
#     callback_handlers/watchers (+heroku_*, aiogram_watchers),
#     translator, ui, allclients, request_join, async_init.
#   * allmodules: aliases add/remove, dispatch, get_classname,
#     register_module/load_module (real, from spec/source/file),
#     register/unregister_*, send_config_one/send_ready_one,
#     check_security, reload_translations, translator/bot_client/
#     secure_boot; commands include aliases.
#   * utils: smart_split generator (Hikka signature), escape_
#     non_html strips tags, get_args_raw/split_by/html, check_url
#     scheme+netloc, get_entity_url/get_link username forms,
#     placeholders registry (register/get/unregister/config/help),
#     BASEDIR/USERS_DIR/DOWNLOADS_DIR, wait_for_content_channel,
#     get_topic_id forums cache, real uptime/cpu/platform/git.
#   * Honest submodules instead of stub-finder inventions:
#     log.HerokuException, main.heroku dummy state (ready Event),
#     strings.Strings, compat.geek/geek.compat (real transform),
#     inline.utils (generate_markup/process_buttons/
#     InlineMarkupBuilder/sanitise_text), _internal,
#     _local_storage, tl_cache, web(.core); unknown hikka.* /
#     heroku.* is an ImportError, not a stub class.
#   * heroku.* aliases the SAME module objects as hikka.*
#     (original MCUB: one compat layer, two names), ftg/tgcalls
#     alias herokutl.
#
# Shared-attrs patching: hikka/heroku register before mcub, so
# mutating shared["_attrs"] + _UTILS_ATTRS also fixes the
# rcub_modules.* tree that relative imports (`from .. import
# loader, utils`) resolve to. MCUB modules importing through
# core.lib.loader.module_config keep the MCUB classes untouched.
#
# Second pass (task B): custom Validator(callable, doc) actually
# validates, Series fixed_len/iterables, Emoji grapheme length,
# typing-alias types (HerokuReplyMarkup/JSONSerializable/
# ListLike/Command), CacheRecord*/exception fields, SecurityGroup
# NamedTuple + live security.groups/all_users, loader.Database/
# InlineManager/IMPORT_PIP_ALIASES/USER_INSTALL/VALID_APT both
# forms, main.heroku state + _main_attrs/_translations_attrs
# wrappers (relative ..main/..translations), translations
# MEME_LANGUAGES/fmt(dict)/Strings(mod) + unknown marker for
# Hikka strings only, utils.answer response/reply_markup/
# placeholders, import_lib/ascii_faces/chunks/get_topic/
# get_target/get_kwargs/run_sync Future, inline type dual-mode
# constructors, InlineResults.add_article, call toast, unload
# != delete, flat buttons = one row in Hikka dialect, aiogram
# button conversion, Module/Library super() lifecycle defaults,
# InfiniteLoop stop_clause re-read, Database scalar/item_type
# pointer + scoped delete/pointer overloads, database/pointers/
# inline.core/client submodules.


# ---------------------------------------------------------------------------
# Config facade (hikka_compat/config.py semantics over MCUB classes)
# ---------------------------------------------------------------------------

class _HikkaConfigValue(ConfigValue):
    """ConfigValue(option, default, doc, validator=...): the
    default is validated at construction (original raises on a
    bad default immediately instead of at first save)."""

    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        validator = kwargs.get("validator")
        if validator is None and len(args) > 3:
            validator = args[3]
        if validator is not None and self._default is not None \
                and not callable(self._default):
            self._default = validator.validate(self._default)


class _HikkaModuleConfig(ModuleConfig):
    """Hikka ModuleConfig: missing key reads as None, get()
    returns default for a None value, plus the original method
    surface. Writing an unknown key still raises KeyError."""

    def __init__(self, *items, **kwargs):
        # Mixed form: "key", default, "doc" triples interleaved
        # with ConfigValue/UI items (Heroku modules do this; the
        # shim only accepts pure triples or pure ConfigValues).
        if any(isinstance(i, (ConfigValue, _UiItem))
               for i in items) and any(
                   isinstance(i, str) for i in items):
            converted, index = [], 0
            while index < len(items):
                item = items[index]
                if isinstance(item, str):
                    default = items[index + 1] \
                        if index + 1 < len(items) else None
                    doc = items[index + 2] \
                        if index + 2 < len(items) else None
                    converted.append(_HikkaConfigValue(
                        item, default, doc))
                    index += 3
                else:
                    converted.append(item)
                    index += 1
            items = tuple(converted)
        super().__init__(*items, **kwargs)

    def __getitem__(self, key):
        if key not in self._values:
            return None
        return self._values[key].get_value()

    def get(self, key, default=None):
        if key not in self._values:
            return default
        value = self._values[key].get_value()
        return default if value is None else value

    def getdoc(self, key, message=None):
        cv = self._values.get(key)
        if cv is None:
            return ""
        doc = cv.get_description(self._owner)
        if callable(doc):
            try:
                doc = doc(message)
            except TypeError:
                doc = doc()
        return doc or ""

    def getdef(self, key):
        cv = self._values.get(key)
        return cv.default if cv is not None else None

    def change_validator(self, key, validator):
        if key in self._values:
            self._values[key].validator = validator
        return self

    def reload(self):
        self._sync()
        return self

    def load_from_dict(self, data):
        for key, value in dict(data or {}).items():
            if key.startswith("__mcub_config"):
                continue
            if key in self._values:
                self.set_no_raise(key, value)
        self._sync()
        return self

    @property
    def schema(self):
        result = []
        for item in super().schema:
            cv = self._values.get(item.get("key"))
            if cv is not None:
                item = dict(item)
                # Original schema: a key without a validator (or
                # with a plain custom Validator) is "string", not
                # the shim's generic "validator".
                if cv.validator is None or getattr(
                        cv.validator, "internal_id",
                        None) == "Validator":
                    item["type"] = "string"
                item["secret"] = cv.is_secret
                possible = getattr(cv.validator, "possible_values",
                                   None)
                if possible is not None:
                    item["possible_values"] = list(possible)
                    item["choices"] = list(possible)
                separator = getattr(cv.validator, "separator", None)
                if separator is not None:
                    item["separator"] = separator
            result.append(item)
        return result


_HikkaLibraryConfig = _HikkaModuleConfig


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


# ---------------------------------------------------------------------------
# Loader surface: safe proxies, reply markup, cache records, misc
# ---------------------------------------------------------------------------

class _SafeProxy:
    """loader.Safe*Proxy: forwards attribute access/calls to the
    wrapped object (original _ProxyWrapper), remembering the
    origin/module info set via _set_module_info."""

    def __init__(self, target=None, *args, **kwargs):
        object.__setattr__(self, "_target", target)
        object.__setattr__(self, "_origin",
                           args[0] if args else kwargs.get("origin"))
        object.__setattr__(self, "_module_object", None)
        object.__setattr__(self, "_inline_object", None)
        object.__setattr__(self, "_user_id", None)

    def __getattr__(self, name):
        target = object.__getattribute__(self, "_target")
        if target is None:
            raise AttributeError(name)
        return getattr(target, name)

    def __setattr__(self, name, value):
        if name.startswith("_"):
            object.__setattr__(self, name, value)
            return
        target = object.__getattribute__(self, "_target")
        if target is None:
            object.__setattr__(self, name, value)
        else:
            setattr(target, name, value)

    def __call__(self, *args, **kwargs):
        target = object.__getattribute__(self, "_target")
        if target is None:
            raise TypeError("SafeProxy wraps nothing callable")
        return target(*args, **kwargs)

    def _set_module_info(self, module_object, inline_object,
                         user_id=None):
        object.__setattr__(self, "_module_object", module_object)
        object.__setattr__(self, "_inline_object", inline_object)
        object.__setattr__(self, "_user_id", user_id)
        return self

    def __repr__(self):
        return "<%s %r>" % (type(self).__name__,
                            object.__getattribute__(self, "_target"))


class SafeClientProxy(_SafeProxy):
    @property
    def tg_id(self):
        target = object.__getattribute__(self, "_target")
        return getattr(target, "tg_id", None) \
            or getattr(_CLIENT, "tg_id", None)

    @property
    def _bot(self):
        return getattr(_INLINE, "bot", None)

    @property
    def parse_mode(self):
        target = object.__getattribute__(self, "_target")
        return getattr(target, "parse_mode", "html")


class SafeDatabaseProxy(_SafeProxy):
    """Scoped when constructed with a module name:
    SafeDatabaseProxy(db, "Module").get("key") reads the module
    bucket instead of treating "key" as an owner."""

    def __init__(self, target=None, module_name=None, *args,
                 **kwargs):
        super().__init__(target if target is not None else _DB,
                         *args, **kwargs)
        object.__setattr__(
            self, "_module_name",
            module_name or kwargs.get("module_name"))

    def _scoped(self, owner, key):
        name = object.__getattribute__(self, "_module_name")
        if name and key is None:
            return name, owner
        return owner, key

    def get(self, owner, key=None, default=None):
        owner, key = self._scoped(owner, key)
        target = object.__getattribute__(self, "_target")
        return target.get(owner, key, default)

    def set(self, owner, key=None, value=None):
        name = object.__getattribute__(self, "_module_name")
        target = object.__getattribute__(self, "_target")
        if name and value is None:
            return target.set(name, owner, key)
        return target.set(owner, key, value)

    def delete(self, owner, key=None):
        owner, key = self._scoped(owner, key)
        target = object.__getattribute__(self, "_target")
        return target.delete(owner, key)

    def pointer(self, owner, key=None, default=None,
                item_type=None):
        target = object.__getattribute__(self, "_target")
        if key is None or not isinstance(key, str):
            name = object.__getattribute__(self, "_module_name")
            if name:
                # db.pointer("key", default=[]) keyword form:
                # default is the default, not item_type.
                return target.pointer(
                    name, owner,
                    key if key is not None else default,
                    item_type)
        return target.pointer(owner, key, default, item_type)


class SafeInlineProxy(_SafeProxy):
    @property
    def bot(self):
        return getattr(_INLINE, "bot", None)

    @property
    def _bot(self):
        return getattr(_INLINE, "bot", None)

    @property
    def bot_username(self):
        return getattr(_INLINE, "bot_username", "")

    @property
    def bot_id(self):
        return getattr(_INLINE, "bot_id", 0)


class SafeAllModulesProxy(_SafeProxy):
    def __init__(self, real_allmodules=None, safe_client=None,
                 safe_allclients=None, safe_db=None,
                 safe_inline=None, *args, **kwargs):
        super().__init__(real_allmodules or _ALLMODULES,
                         *args, **kwargs)
        object.__setattr__(self, "_safe_client", safe_client)
        object.__setattr__(self, "_safe_allclients",
                           safe_allclients or [])
        object.__setattr__(self, "_safe_db", safe_db)
        object.__setattr__(self, "_safe_inline", safe_inline)

    @property
    def client(self):
        return object.__getattribute__(self, "_safe_client") \
            or _CLIENT

    @property
    def allclients(self):
        return object.__getattribute__(self, "_safe_allclients")

    @property
    def db(self):
        return object.__getattribute__(self, "_safe_db") or _DB

    @property
    def inline(self):
        return object.__getattribute__(self, "_safe_inline") \
            or _INLINE


def _hh_typing_aliases():
    """types aliases are typing constructs upstream, not classes:
    isinstance(rows, HerokuReplyMarkup) must work for plain
    list-of-dict markups (a wrapper class made it always False)."""
    import collections.abc
    import typing
    return {
        "HerokuReplyMarkup": typing.Union[
            list, dict],
        "JSONSerializable": typing.Union[
            str, int, float, bool, list, dict, type(None)],
        "ListLike": typing.Union[list, set, tuple],
        # collections.abc.Callable: isinstance() works, unlike
        # subscripted typing.Callable[..., Awaitable[Any]].
        "Command": collections.abc.Callable,
    }


_HH_TYPING = _hh_typing_aliases()
HerokuReplyMarkup = _HH_TYPING["HerokuReplyMarkup"]


class _CacheRecordBase:
    """types.CacheRecord*: exp is a TTL in seconds from now;
    .expired/.ts and hash/eq by the cache key (original
    hikka_compat/types.py semantics)."""

    def _init_exp(self, exp):
        self._exp = round(time.time() + (exp or 0))
        self.ts = time.time()

    @property
    def expired(self):
        return self._exp < time.time()


class CacheRecordEntity(_CacheRecordBase):
    def __init__(self, hashable_entity=None, resolved_entity=None,
                 exp=0, **kwargs):
        import copy as _copy
        if "entity" in kwargs and resolved_entity is None:
            resolved_entity = kwargs["entity"]
        if "id" in kwargs and hashable_entity is None:
            hashable_entity = kwargs["id"]
        self.entity = _copy.deepcopy(resolved_entity)
        self._hashable_entity = _copy.deepcopy(hashable_entity)
        self.id = hashable_entity
        self._init_exp(kwargs.get("exp", exp))

    def __eq__(self, other):
        return hash(other) == hash(self)

    def __hash__(self):
        return hash(self._hashable_entity)

    def __str__(self):
        return "CacheRecordEntity of %s" % (self.entity,)


class CacheRecordPerms(_CacheRecordBase):
    def __init__(self, hashable_entity=None, hashable_user=None,
                 resolved_perms=None, exp=0, **kwargs):
        import copy as _copy
        if "perms" in kwargs and resolved_perms is None:
            resolved_perms = kwargs["perms"]
        self.perms = _copy.deepcopy(resolved_perms)
        self.admin_rights = kwargs.get("admin_rights")
        self._hashable_entity = _copy.deepcopy(hashable_entity)
        self._hashable_user = _copy.deepcopy(hashable_user)
        self.id = hashable_entity
        self._init_exp(kwargs.get("exp", exp))

    def __eq__(self, other):
        return hash(other) == hash(self)

    def __hash__(self):
        return hash((self._hashable_entity, self._hashable_user))

    def __str__(self):
        return "CacheRecordPerms of %s" % (self.perms,)


class CacheRecordFullChannel(_CacheRecordBase):
    def __init__(self, channel_id=None, full_channel=None, exp=0,
                 **kwargs):
        if "id" in kwargs and channel_id is None:
            channel_id = kwargs["id"]
        self.channel_id = channel_id
        self.id = channel_id
        self.full_channel = full_channel
        self.channel = kwargs.get("channel", full_channel)
        self._init_exp(kwargs.get("exp", exp))

    def __eq__(self, other):
        return hash(other) == hash(self)

    def __hash__(self):
        return hash(self.channel_id)

    def __str__(self):
        return "CacheRecordFullChannel of %s" % (self.channel_id,)


class CacheRecordFullUser(_CacheRecordBase):
    def __init__(self, user_id=None, full_user=None, exp=0,
                 **kwargs):
        if "id" in kwargs and user_id is None:
            user_id = kwargs["id"]
        self.user_id = user_id
        self.id = user_id
        self.full_user = full_user
        self.user = kwargs.get("user", full_user)
        self._init_exp(kwargs.get("exp", exp))

    def __eq__(self, other):
        return hash(other) == hash(self)

    def __hash__(self):
        return hash(self.user_id)

    def __str__(self):
        return "CacheRecordFullUser of %s" % (self.user_id,)


def _hh_security_group_class():
    """security.SecurityGroup is a NamedTuple upstream:
    tuple(group), unpacking and .todict() must work."""
    import collections
    base = collections.namedtuple(
        "SecurityGroup", ("name", "users", "permissions"),
        defaults=("", [], []))

    class SecurityGroup(base):
        __slots__ = ()

        def __new__(cls, name="", users=None, permissions=None):
            return super().__new__(
                cls, name, list(users or []),
                list(permissions or []))

        def todict(self):
            return {"name": self.name, "users": list(self.users),
                    "permissions": list(self.permissions)}

    return SecurityGroup


_HikkaSecurityGroup = _hh_security_group_class()


def _hh_get_module_hash(module):
    import hashlib
    origin = getattr(module, "__origin__", "") or ""
    if not origin:
        cls = module if inspect.isclass(module) else type(module)
        origin = "%s:%s" % (getattr(cls, "__module__", ""),
                            getattr(cls, "__name__", ""))
    return hashlib.sha1(str(origin).encode("utf-8", "replace")
                        ).hexdigest()[:12]


_SESSION_ACCESS_HASHES = []


def _hh_set_session_access_hashes(values):
    _SESSION_ACCESS_HASHES[:] = list(values or [])
    return True


class HerokuException(Exception):
    @classmethod
    def from_exc_info(cls, *args, **kwargs):
        return cls("HerokuException")


class _HikkaLogger:
    """log.logger: modules call logger.info/debug/exception;
    the old value was the bare _log function (no methods).
    Writes into the sidecar log channel."""

    def __init__(self, name="heroku"):
        self.name = name

    def _emit(self, level, msg, args):
        try:
            text = str(msg) % args if args else str(msg)
        except Exception:
            text = str(msg)
        _log("%s %s: %s" % (self.name, level, text))

    def debug(self, msg, *args, **kwargs):
        self._emit("DEBUG", msg, args)

    def info(self, msg, *args, **kwargs):
        self._emit("INFO", msg, args)

    def warning(self, msg, *args, **kwargs):
        self._emit("WARNING", msg, args)

    warn = warning

    def error(self, msg, *args, **kwargs):
        self._emit("ERROR", msg, args)

    def critical(self, msg, *args, **kwargs):
        self._emit("CRITICAL", msg, args)

    def exception(self, msg, *args, **kwargs):
        import traceback as _tb
        self._emit("ERROR", "%s\n%s" % (msg, _tb.format_exc()),
                   args)

    def getChild(self, name):
        return _HikkaLogger("%s.%s" % (self.name, name))

    def setLevel(self, level):
        return None

    def addHandler(self, handler):
        return None


class _HikkaRemoteStorage:
    """_local_storage.RemoteStorage: no remote storage service
    exists in RCUB; fetch/preload are honest async no-ops
    returning None (original stub semantics), not a proxy that
    invents attributes."""

    def __init__(self, *args, **kwargs):
        self.args = args
        self.kwargs = kwargs

    async def fetch(self, *args, **kwargs):
        return None

    async def preload(self, *args, **kwargs):
        return None


# ---------------------------------------------------------------------------
# 2.4.26 audit additions: names upstream modules import that were
# missing (probe of hikka/heroku core modules + def-level diff).
# Real implementations where compat-side possible, honest errors
# where the surface is Rust-owned.
# ---------------------------------------------------------------------------

class HikkaException(Exception):
    """log.HikkaException (hikka/log.py): carries message +
    full_stack + optional sysinfo; str() is the message."""

    def __init__(self, message="", full_stack="", sysinfo=None,
                 *args, **kwargs):
        self.message = str(message or "")
        self.full_stack = str(full_stack or "")
        self.sysinfo = sysinfo
        Exception.__init__(self, self.message)

    @classmethod
    def from_exc_info(cls, *args, **kwargs):
        return cls("HikkaException")


class InlineDownError(Exception):
    """heroku types/loader InlineDownError: inline bot is down."""


class NoAssetsChannel(Exception):
    """database.NoAssetsChannel (heroku/hikka database.py)."""


class NoContentChannel(Exception):
    """database.NoContentChannel (heroku database.py)."""


class DragonModule:
    """types.DragonModule marker (hikka/types.py): upstream
    marker class, kept so modules inheriting it still import.
    RCUB no longer ships a Dragon-Userbot compat; this is only
    the marker, it does not enable pyrogram modules."""

    strings = {"_cls_doc": "Module is running in compatibility "
                           "mode with Dragon, so it might be "
                           "unstable"}
    strings_ru = {"_cls_doc": "Модуль запущен в режиме "
                              "совместимости с Dragon, поэтому он "
                              "может быть нестабильным"}


class _TelegramLogsHandler:
    """log.TelegramLogsHandler: buffer-keeping logging handler.
    RCUB owns log dispatch (Rust), so emit() only buffers records
    (bounded) instead of sending them to Telegram; flush is a
    no-op. Not a fake sender."""

    def __init__(self, targets=None, capacity=7000, *args, **kwargs):
        self.targets = list(targets or [])
        self.capacity = int(capacity or 7000)
        self.buffer = []
        self.handledbuffer = []
        self.tg_buff = []
        self.force_send_all = False
        self.tg_level = 20
        self.ignore_common = False
        self.web_debugger = None
        self.level = 0

    def emit(self, record):
        self.buffer.append(record)
        overflow = len(self.buffer) + len(self.handledbuffer) \
            - self.capacity
        if overflow > 0:
            del self.buffer[:overflow]

    def handle(self, record):
        self.emit(record)
        return True

    def flush(self):
        return None

    def close(self):
        return None

    def setLevel(self, level):
        self.level = level

    def setFormatter(self, formatter):
        self.formatter = formatter


def _hh_log_getlines(filename, module_globals=None):
    """log.getlines: linecache.getlines (upstream only adds
    source recovery for hikka/dragon modules)."""
    import linecache
    return linecache.getlines(filename, module_globals)


def _hh_log_override_text(exception):
    """log.override_text: error-specific description or None."""
    name = type(exception).__name__
    if name in ("NetworkError", "ConnectionError", "TimeoutError",
                "OSError"):
        return ("✈️ <b>You have problems with internet "
                "connection on your server.</b>")
    return None


def _hh_log_init(*args, **kwargs):
    """log.init: RCUB owns logging setup; honest no-op returning
    the handler upstream would install."""
    return _TelegramLogsHandler((), 7000)


# _internal secret registry + redaction (heroku/_internal.py).
_HH_SECRETS = set()
_HH_SECRET_NAMES = re.compile(
    r"(api_hash|api_id|token|password|secret|session|auth)",
    re.IGNORECASE)


def _hh_register_secret(value):
    if isinstance(value, dict):
        for item in value.values():
            _hh_register_secret(item)
    elif isinstance(value, (list, tuple, set)):
        for item in value:
            _hh_register_secret(item)
    elif value is not None:
        text = str(value)
        if len(text) >= 4:
            _HH_SECRETS.add(text)


def _hh_register_secrets(data):
    if isinstance(data, dict):
        for key, value in data.items():
            if _HH_SECRET_NAMES.search(str(key)):
                _hh_register_secret(value)
            elif isinstance(value, (dict, list, tuple)):
                _hh_register_secrets(value)
    elif isinstance(data, (list, tuple)):
        for item in data:
            _hh_register_secrets(item)


def _hh_redact(text, heuristics=True):
    text = str(text)
    for secret in sorted(_HH_SECRETS, key=len, reverse=True):
        text = text.replace(secret, "[REDACTED]")
    if not heuristics:
        return text
    # Heuristics: long hex/base64-ish tokens and phone numbers.
    text = re.sub(r"\b[0-9a-fA-F]{32,}\b", "[REDACTED]", text)
    text = re.sub(r"\+\d[\d\s\-()]{8,}\d", "[REDACTED]", text)
    return text


def _hh_private_write(path, data):
    """_internal.private_write: atomic write, 0600, no symlink
    following (heroku/_internal.py semantics)."""
    import pathlib
    import tempfile
    path = pathlib.Path(path)
    if path.is_symlink():
        raise ValueError(
            "Refusing to write private data through a symlink")
    if isinstance(data, str):
        data = data.encode("utf-8")
    path.parent.mkdir(parents=True, exist_ok=True)
    fd, temporary = tempfile.mkstemp(
        prefix=".%s." % path.name, dir=str(path.parent))
    try:
        os.fchmod(fd, 0o600)
        with os.fdopen(fd, "wb") as handle:
            handle.write(data)
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(temporary, path)
    except BaseException:
        try:
            os.unlink(temporary)
        except OSError:
            pass
        raise
    return str(path)


def _hh_validate_url(url):
    """_internal.validate_url: http/https only, no credentials,
    no loopback/private literal hosts (SSRF guard)."""
    import ipaddress
    import urllib.parse
    parsed = urllib.parse.urlparse(str(url))
    if parsed.scheme not in ("http", "https"):
        raise ValueError("Only http/https URLs are allowed")
    if parsed.username or parsed.password:
        raise ValueError("URLs with credentials are not allowed")
    host = (parsed.hostname or "").lower()
    if not host or host in ("localhost",):
        raise ValueError("Local URLs are not allowed")
    try:
        address = ipaddress.ip_address(host)
    except ValueError:
        address = None
    if address is not None and (address.is_private
                                 or address.is_loopback
                                 or address.is_link_local
                                 or address.is_reserved):
        raise ValueError("Private/loopback URLs are not allowed")
    return str(url)


def _hh_fetch_text(url, *, auth=None, trusted_url=None,
                   max_size=5 * 1024 * 1024):
    """_internal.fetch_text: bounded http(s) GET as text.
    Redirects are re-validated by urllib's handler chain only
    for scheme; size is capped at max_size."""
    import urllib.request
    _hh_validate_url(url)
    request = urllib.request.Request(
        str(url), headers={"User-Agent": "RCUB-compat"})
    if auth:
        request.add_header("Authorization", str(auth))
    with urllib.request.urlopen(request, timeout=30) as response:
        _hh_validate_url(response.geturl())
        raw = response.read(max_size + 1)
    if len(raw) > max_size:
        raise ValueError("Response exceeds max_size")
    return raw.decode("utf-8", "replace")


def _hh_die():
    """_internal.die: process lifecycle is Rust-owned; a module
    must not kill the sidecar. Honest error, not sys.exit."""
    raise RuntimeError(
        "_internal.die is not available in RCUB compat; "
        "process lifecycle is owned by the RCUB kernel")


def _hh_get_startup_callback():
    """_internal.get_startup_callback: restart is Rust-owned;
    the callback honestly reports False (like _hh_restart)."""
    return lambda *_args, **_kwargs: False


def _hh_print_banner(banner=""):
    _log(str(banner or "RCUB"))


class _HikkaLocalStorage:
    """_local_storage.LocalStorage: file-backed key/value store
    under the RCUB data dir (upstream caches assets locally)."""

    MAX_FILESIZE = 10 * 1024 * 1024
    MAX_TOTALSIZE = 100 * 1024 * 1024

    def __init__(self, *args, **kwargs):
        base = os.path.dirname(os.path.abspath(_DB_PATH))
        self._dir = os.path.join(base, "local_storage")
        os.makedirs(self._dir, exist_ok=True)

    def _path(self, key):
        safe = re.sub(r"[^A-Za-z0-9_.-]", "_", str(key))
        return os.path.join(self._dir, safe)

    def store(self, key, data):
        if isinstance(data, str):
            data = data.encode("utf-8")
        if len(data) > self.MAX_FILESIZE:
            raise ValueError("File exceeds MAX_FILESIZE")
        _hh_private_write(self._path(key), data)
        return True

    def fetch(self, key, default=None):
        try:
            with open(self._path(key), "rb") as handle:
                return handle.read()
        except OSError:
            return default

    def remove(self, key):
        try:
            os.unlink(self._path(key))
            return True
        except OSError:
            return False


# pointers middleware classes (heroku/hikka pointers.py): the
# serializing middleware dict/list are PointerDict/PointerList
# with a middleware hook; nested variants wrap nested values.
class _BaseSerializingMiddlewareDict(PointerDict):
    pass


class _BaseSerializingMiddlewareList(PointerList):
    pass


class _NamedTupleMiddlewareDict(PointerDict):
    pass


class _NamedTupleMiddlewareList(PointerList):
    pass


class _NestedPointerDict(PointerDict):
    pass


class _NestedPointerList(PointerList):
    pass


class _LocalizedText(str):
    """validators.LocalizedText: str carrying .translations."""

    def __new__(cls, text="", translations=None):
        obj = str.__new__(cls, text)
        obj.translations = dict(translations or {})
        return obj


class _SuperList(list):
    """main.SuperList: attribute access fans out to items
    (await allclients.send_message(...) upstream pattern)."""

    def __getattribute__(self, attr):
        if attr.startswith("_") or hasattr(list, attr):
            return list.__getattribute__(self, attr)
        results = [getattr(obj, attr) for obj in self]
        if results and all(callable(r) for r in results):
            async def _fanout(*args, **kwargs):
                out = []
                for func in results:
                    value = func(*args, **kwargs)
                    if inspect.isawaitable(value):
                        value = await value
                    out.append(value)
                return out
            return _fanout
        return results


class _InteractiveAuthRequired(Exception):
    """main.InteractiveAuthRequired."""


def _hh_gen_port(cfg="port", no8080=False):
    """main.gen_port: random free port (8080 in Docker unless
    no8080), persisted via config key like upstream."""
    if "DOCKER" in os.environ and not no8080:
        return 8080
    import socket
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def _hh_translatable_docstring(cls):
    """loader.translatable_docstring: upstream rewrites command
    docstrings through the translator at config_complete time.
    RCUB strings already resolve per-language, so this is an
    identity decorator (documented, not a silent fake of a
    different behaviour)."""
    return cls


_HH_EN_KEYS = ("`qwertyuiop[]asdfghjkl;'zxcvbnm,./~@#$%^&"
               "QWERTYUIOP{}ASDFGHJKL:\"|ZXCVBNM<>?")
_HH_RU_KEYS = "ёйцукенгшщзхъфывапролджэячсмитьбю.Ё\"№;%:?ЙЦУКЕНГШЩЗХЪФЫВАПРОЛДЖЭ/ЯЧСМИТЬБЮ,"

_HH_EMOJI_PATTERN = re.compile(
    "[\U0001f600-\U0001f64f\U0001f300-\U0001f5ff"
    "\U0001f680-\U0001f6ff\U0001f1e0-\U0001f1ff]+")


class _FormattingEntity:
    """utils.FormattingEntity: (type, offset, length, extra)
    record upstream uses for entity formatting."""

    def __init__(self, type=None, offset=0, length=0, **kwargs):
        self.type = type
        self.offset = offset
        self.length = length
        for key, value in kwargs.items():
            setattr(self, key, value)

    def __repr__(self):
        return "FormattingEntity(%r, %r, %r)" % (
            self.type, self.offset, self.length)


async def _hh_set_avatar(client, peer, avatar):
    """utils.set_avatar: set entity avatar via the client proxy.
    Uses edit_profile(photo=...) when the proxy exposes it;
    otherwise honest NotImplementedError instead of False."""
    edit = getattr(client, "edit_profile", None)
    if edit is None:
        raise NotImplementedError(
            "utils.set_avatar: client proxy has no edit_profile "
            "in RCUB compat")
    result = edit(photo=avatar)
    if inspect.isawaitable(result):
        result = await result
    return bool(result)


class _PyroProxyClient:
    """compat.pyroproxy.PyroProxyClient: Pyrogram-shaped client
    over the RCUB client. Attribute access delegates to the
    wrapped client; construction never opens a connection."""

    def __init__(self, tl_client=None, *args, **kwargs):
        self.tl_client = tl_client

    def __getattr__(self, name):
        if self.tl_client is None:
            raise AttributeError(name)
        return getattr(self.tl_client, name)


class _WebDebugger:
    """web.debugger.WebDebugger: RCUB has no werkzeug debugger;
    surface is honest (no server, url None)."""

    def __init__(self, *args, **kwargs):
        self._url = None
        self.exceptions = {}
        self.pin = None
        self.port = 0

    async def get_url(self, *args, **kwargs):
        return None

    def stop(self):
        return None


# Inline mixin units (heroku/hikka inline/*.py): upstream
# InlineManager is composed of these; modules import the classes
# for isinstance/subclassing. Methods delegate to the live
# _INLINE proxy (the same object self.inline uses).
class _InlineFormUnit(InlineUnit):
    async def form(self, *args, **kwargs):
        return await _INLINE.form(*args, **kwargs)


class _InlineGalleryUnit(InlineUnit):
    async def gallery(self, *args, **kwargs):
        return await _INLINE.gallery(*args, **kwargs)


class _InlineListUnit(InlineUnit):
    async def list(self, *args, **kwargs):
        return await _INLINE.list(*args, **kwargs)


class _InlineQueryGalleryUnit(InlineUnit):
    async def query_gallery(self, *args, **kwargs):
        return await _INLINE.query_gallery(*args, **kwargs)


class _InlineEventsUnit(InlineUnit):
    """inline.events.Events: bot update handler registration."""

    def register_bot_update_handler(self, handler, *args, **kwargs):
        register = getattr(_INLINE, "register_bot_update_handler",
                           None)
        if register is None:
            raise NotImplementedError(
                "inline.events: bot update handlers are not "
                "available in RCUB compat")
        return register(handler, *args, **kwargs)


class _InlineBotPMUnit(InlineUnit):
    """inline.bot_pm.BotPM: FSM state in bot PM."""

    def set_fsm_state(self, key, value=None, **kwargs):
        return _INLINE.set_fsm_state(key, value, **kwargs)

    def get_fsm_state(self, key, default=None):
        return _INLINE.get_fsm_state(key, default)


class _InlineTokenObtainmentUnit(InlineUnit):
    """inline.token_obtainment.TokenObtainment: obtaining an
    inline bot token is Rust-owned in RCUB."""

    async def obtain_token(self, *args, **kwargs):
        raise NotImplementedError(
            "inline token obtainment is owned by the RCUB "
            "kernel, not available to modules")


class _InlineUtilsUnit(InlineUnit):
    """inline.utils.Utils mixin surface."""

    generate_markup = staticmethod(
        lambda *a, **k: _INLINE.generate_markup(*a, **k))
    sanitise_text = staticmethod(
        lambda *a, **k: _INLINE.sanitise_text(*a, **k))
    build_pagination = staticmethod(
        lambda *a, **k: _INLINE.build_pagination(*a, **k))
    check_inline_security = staticmethod(
        lambda *a, **k: _INLINE.check_inline_security(*a, **k))


class _HikkaWeb:
    """web.core.Web: RCUB has no web UI server; the surface is
    the original stub (async no-ops, get_url -> None)."""

    def __init__(self, *args, **kwargs):
        self.args = args
        self.kwargs = kwargs

    async def add_loader(self, *args, **kwargs):
        return None

    async def start_if_ready(self, *args, **kwargs):
        return None

    async def stop(self, *args, **kwargs):
        return None

    async def get_url(self, proxy_pass=False, *args, **kwargs):
        return None


class _HikkaMainState:
    """main.heroku / main.hikka dummy state (original
    fake_package): ready Event (set: the sidecar is up), web
    stub, arguments, save_client_session."""

    def __init__(self):
        self.ready = asyncio.Event()
        self.ready.set()
        self.web = _HikkaWeb()
        self.arguments = types.SimpleNamespace(
            port=0, proxy_pass=False)
        self.api_token = None
        self.proxy = None
        self.conn = None

    async def save_client_session(self, *args, **kwargs):
        return None


async def _hh_fw_protect(*args, **kwargs):
    return None


async def _hh_restart(*args, **kwargs):
    # A real restart is Rust-owned; from compat this honestly
    # does nothing and reports False instead of pretending.
    return False


def _hh_patch_exceptions():
    """LoadError/CoreOverwriteError/CoreUnloadError/SelfUnload/
    SelfSuspend carry fields upstream (error_message/_error,
    module/command/type/target). Patched in place so shim
    `except SelfUnload` and module-raised instances stay the
    same class."""
    if getattr(LoadError, "_hh_patched", False):
        return
    LoadError._hh_patched = True

    def load_init(self, error_message="", *args, **kwargs):
        if args and not error_message:
            error_message = args[0]
        self.error_message = str(error_message or "")
        self._error = self.error_message
        Exception.__init__(self, self.error_message)

    LoadError.__init__ = load_init
    LoadError.__str__ = lambda self: getattr(
        self, "error_message", "") or Exception.__str__(self)

    def overwrite_init(self, module=None, command=None, *args,
                       **kwargs):
        if args and module is None:
            module = args[0]
        module = kwargs.get("module", module)
        command = kwargs.get("command", command)
        self.module = module
        self.command = command
        self.type = "command" if command else "module"
        self.target = command if command else module
        self.error_message = "%s %s will not be overwritten" % (
            "Command" if command else "Module", self.target)
        self._error = self.error_message
        Exception.__init__(self, self.error_message)

    CoreOverwriteError.__init__ = overwrite_init
    CoreOverwriteError.__str__ = lambda self: getattr(
        self, "error_message", "") or Exception.__str__(self)

    def unload_init(self, module="", *args, **kwargs):
        module = kwargs.get("module", module)
        self.module = module
        self.error_message = (
            "Module %s will not be unloaded, because it's core"
            % module)
        self._error = self.error_message
        Exception.__init__(self, self.error_message)

    CoreUnloadError.__init__ = unload_init
    CoreUnloadError.__str__ = lambda self: getattr(
        self, "error_message", "") or Exception.__str__(self)

    for cls in (SelfUnload, SelfSuspend):
        cls.__init__ = load_init
        cls.__str__ = LoadError.__str__


def _hh_geek_compat(code):
    """geek.compat(code): GeekTG -> Hikka import rewrites
    (original hikka_compat/geek.py, verbatim rules)."""
    return "\n".join(
        re.sub(
            r"^( *)from \.\.inline import (.+)$",
            r"\1from ..inline.types import \2",
            re.sub(
                r"^( *)from \.\.inline import rand[^,]*$",
                r"\1from ..utils import rand",
                re.sub(
                    r"^( *)from \.\.inline import rand, ?(.+)$",
                    r"\1from ..inline.types import \2\n"
                    r"\1from ..utils import rand",
                    re.sub(
                        r"^( *)from \.\.inline import (.+), ?rand[^,]*$",
                        r"\1from ..inline.types import \2\n"
                        r"\1from ..utils import rand",
                        re.sub(
                            r"^( *)from \.\.inline import (.+), ?rand, ?(.+)$",
                            r"\1from ..inline.types import \2, \3\n"
                            r"\1from ..utils import rand",
                            line.replace(
                                "GeekInlineQuery", "InlineQuery"
                            ).replace("self.inline._bot",
                                      "self.inline.bot"),
                            flags=re.M),
                        flags=re.M),
                    flags=re.M),
                flags=re.M),
            flags=re.M)
        for line in str(code).splitlines())


# ---------------------------------------------------------------------------
# Utils (hikka_compat/utils.py semantics)
# ---------------------------------------------------------------------------

def _hh_get_args_raw(message):
    # Original parses raw_text/text and drops the command word;
    # message.args is only a fallback for textless events (it
    # can be stale on replies/forwards/synthetic events).
    text = getattr(message, "raw_text", None) \
        or getattr(message, "text", "") or ""
    if str(text).strip():
        parts = str(text).strip().split(maxsplit=1)
        return parts[1].strip() if len(parts) > 1 else ""
    args = getattr(message, "args", None)
    return args.strip() if isinstance(args, str) else ""


def _hh_get_args(message):
    return [item for item in _hh_get_args_raw(message).split()
            if item]


def _hh_get_args_split_by(message, separator):
    return [part.strip()
            for part in _hh_get_args_raw(message).split(separator)
            if part.strip()]


def _hh_get_args_html(message):
    return _escape_html(_hh_get_args_raw(message))


def _hh_escape_non_html(text):
    """Strip every tag, then escape what is left (Hikka)."""
    return _escape_html(re.sub(r"<[^>]+>", "",
                               "" if text is None else str(text)))


def _hh_check_url(url):
    try:
        parsed = urlparse(str(url))
    except Exception:
        return False
    return bool(parsed.scheme and parsed.netloc)


def _hh_get_entity_url(entity, openmessage=False):
    if entity is None:
        return ""
    username = getattr(entity, "username", None)
    if username:
        return "tg://resolve?domain=%s" % username
    uid = entity if isinstance(entity, int) \
        else getattr(entity, "id", entity)
    if uid:
        return ("tg://openmessage?id=%s" % uid if openmessage
                else "tg://user?id=%s" % uid)
    return ""


def _hh_get_link(user):
    username = getattr(user, "username", None)
    if username:
        return "https://t.me/%s" % username
    uid = user if isinstance(user, int) else getattr(user, "id", user)
    return "tg://user?id=%s" % uid


def _hh_smart_split(text, entities=None, length=4096,
                    split_on=("\n", " "), min_length=1):
    """Generator splitting on newline/space boundaries. The old
    RCUB positional form smart_split(text, length) still works:
    an int second argument is the length, not entities."""
    if isinstance(entities, int) and not isinstance(entities, bool):
        length = entities
    del min_length
    text = "" if text is None else str(text)
    if not text:
        yield ""
        return
    if not length or length < 1:
        length = 4096
    remaining = text
    while remaining:
        if len(remaining) <= length:
            yield remaining
            break
        chunk = remaining[:length]
        cut = max(chunk.rfind(split_on[0]),
                  chunk.rfind(split_on[-1]))
        if cut <= 0:
            cut = length
        yield remaining[:cut]
        remaining = remaining[cut:].lstrip()


def _hh_placeholder_entry(value):
    if isinstance(value, dict):
        return value
    return {"module_name": None, "callback": value,
            "description": None}


def _hh_register_placeholder(placeholder, callback=None,
                             description=None, **kwargs):
    """utils.register_placeholder(name, callback, description):
    registry entry {module_name, callback, description}; also
    usable as a decorator register_placeholder(name)."""
    if callback is None:
        def decorator(func):
            _hh_register_placeholder(placeholder, func, description)
            return func
        return decorator
    owner = getattr(callback, "__self__", None)
    module_name = kwargs.get("module_name") \
        or getattr(owner, "_module_name", None) \
        or getattr(owner, "name", None) \
        or (type(owner).__name__ if owner is not None else None)
    _PLACEHOLDERS[str(placeholder)] = {
        "module_name": module_name,
        "callback": callback,
        "description": description,
    }
    return True


async def _hh_get_placeholders(data, custom_message=None):
    """async get_placeholders(data, custom_message): fill data
    with {placeholder} values the message actually references.
    With no message, fill every registered placeholder."""
    if not isinstance(data, dict):
        data = {}
    for placeholder, entry in list(_PLACEHOLDERS.items()):
        if custom_message is not None \
                and ("{%s}" % placeholder) not in str(custom_message):
            continue
        callback = _hh_placeholder_entry(entry)["callback"]
        try:
            value = callback(data)
        except TypeError:
            try:
                value = callback()
            except TypeError:
                continue
        value = await _maybe_await(value)
        data[placeholder] = str(value)
    return data


def _hh_unregister_placeholders(module_name=None, *args, **kwargs):
    removed = 0
    for name in list(_PLACEHOLDERS):
        entry = _hh_placeholder_entry(_PLACEHOLDERS[name])
        if module_name is None \
                or entry.get("module_name") == module_name \
                or name == module_name:
            del _PLACEHOLDERS[name]
            removed += 1
    return removed


def _hh_config_placeholders():
    if not _PLACEHOLDERS:
        return None
    return "\n".join(
        "{%s} - %s" % (
            name,
            _hh_placeholder_entry(entry).get("description")
            or "No docs")
        for name, entry in _PLACEHOLDERS.items())


def _hh_help_placeholders(module_name=None, module=None):
    prefix = "• "
    return [
        "%s {%s} - %s" % (
            prefix, name,
            _hh_placeholder_entry(entry).get("description")
            or "No docs")
        for name, entry in _PLACEHOLDERS.items()
        if module_name is None
        or _hh_placeholder_entry(entry).get("module_name")
        == module_name]


def _hh_get_placeholder(key, default=""):
    entry = _PLACEHOLDERS.get(key)
    if entry is None:
        return default
    callback = _hh_placeholder_entry(entry)["callback"]
    return callback if callback is not None else default


async def _hh_wait_for_content_channel(db, timeout=0):
    del timeout
    try:
        return db.get("heroku.forums", "channel_id", None)
    except Exception:
        return None


async def _hh_get_topic_id(db, topic_name):
    try:
        topics = db.get("heroku.forums", "topics", {}) or {}
    except Exception:
        return None
    if isinstance(topics, dict):
        if topic_name in topics:
            return topics[topic_name]
        for value in topics.values():
            if isinstance(value, dict) and topic_name in value:
                return value[topic_name]
    return None


def _hh_formatted_uptime():
    total = _utils_uptime()
    days, remainder = divmod(total, 86400)
    hours, remainder = divmod(remainder, 3600)
    minutes, seconds = divmod(remainder, 60)
    clock = "%d:%02d:%02d" % (hours, minutes, seconds)
    return "%d day(s), %s" % (days, clock) if days else clock


def _hh_get_cpu_usage():
    try:
        with open("/proc/loadavg", encoding="utf-8") as f:
            load = float(f.read().split()[0])
        cpus = os.cpu_count() or 1
        return "%.2f" % min(100.0, load / cpus * 100.0)
    except Exception:
        return "0.00"


def _hh_platform_name():
    import platform
    if "LAVHOST" in os.environ:
        return "lavHost %s" % os.environ["LAVHOST"]
    system = platform.system()
    if system == "Windows":
        return "Windows"
    if system == "Darwin":
        return "MacOS"
    if "DOCKER" in os.environ:
        return "Docker"
    return system or "VDS"


def _hh_git(args):
    try:
        import subprocess
        base = os.path.dirname(os.path.abspath(_DB_PATH))
        out = subprocess.run(
            ["git"] + args, cwd=base, capture_output=True,
            text=True, timeout=3)
        return out.stdout.strip() if out.returncode == 0 else ""
    except Exception:
        return ""


def _hh_get_git_hash():
    return _hh_git(["rev-parse", "HEAD"]) or False


_HH_ASCII_FACES = [
    "(•‿•)", "(◕‿◕)", "(¬‿¬)", "( ͡° ͜ʖ ͡°)", "¯\\_(ツ)_/¯",
    "(╯°□°）╯︵ ┻━┻", "(づ｡◕‿‿◕｡)づ", "(⌐■_■)", "ʕ•ᴥ•ʔ",
    "(☞ﾟヮﾟ)☞", "ᕙ(⇀‸↼‶)ᕗ", "(ง'̀-'́)ง",
]


class _AsciiFaces(list):
    """utils.ascii_faces: the face list; callable too, returning
    a random face like ascii_face() (both shapes appear in
    modules)."""

    def __call__(self):
        return random.choice(list(self))


def _hh_ascii_face():
    return random.choice(_HH_ASCII_FACES)


def _hh_chunks(lst, n):
    # Materialize once: the shim lambda re-listed the iterable
    # per slice, so generators produced empty chunks.
    items = list(lst)
    if not n or int(n) < 1:
        raise ValueError("chunk size must be positive")
    n = int(n)
    return [items[i:i + n] for i in range(0, len(items), n)]


def _hh_sanitise_text(text):
    if not text:
        return ""
    text = str(text).replace("\x00", "")
    text = re.sub(r"<tg-emoji[^>]*>(.*?)</tg-emoji>", r"\1",
                  text, flags=re.I | re.S)
    text = re.sub(r"</?emoji[^>]*>", "", text, flags=re.I)
    return text.strip()


def _hh_get_topic(message):
    reply = getattr(message, "reply_to", None)
    for value in (
            getattr(message, "reply_to_top_id", None),
            getattr(reply, "reply_to_top_id", None),
            getattr(message, "top_msg_id", None),
            getattr(message, "forum_topic", None),
            getattr(message, "topic_id", None),
            getattr(message, "reply_to_msg_id", None),
            getattr(reply, "reply_to_msg_id", None)):
        if value:
            return value
    form = getattr(message, "form", None)
    if isinstance(form, dict) and form.get("top_msg_id"):
        return form["top_msg_id"]
    return None


def _hh_get_message_link(message, chat=None):
    msg_id = getattr(message, "id", None) \
        or getattr(message, "message_id", None) or 0
    username = getattr(chat, "username", None) \
        or getattr(getattr(message, "chat", None), "username",
                   None) \
        or getattr(message, "chat_username", None)
    if username:
        return "https://t.me/%s/%s" % (username, msg_id)
    chat_id = getattr(message, "chat_id", None) or 0
    if isinstance(chat_id, int) and chat_id < -1000000000000:
        return "https://t.me/c/%s/%s" % (
            str(abs(chat_id))[3:], msg_id)
    return "tg://openmessage?user_id=%s&message_id=%s" % (
        chat_id, msg_id)


def _hh_get_entity_id(entity):
    if isinstance(entity, int):
        return entity
    if isinstance(entity, str):
        text = entity.strip().lstrip("@")
        return int(text) if text.lstrip("-").isdigit() else 0
    return getattr(entity, "id", 0) or 0


async def _hh_get_user(message):
    getter = getattr(message, "get_sender", None)
    if callable(getter):
        try:
            sender = await _maybe_await(getter())
            if sender is not None:
                return sender
        except Exception:
            pass
    return getattr(message, "sender", None)


async def _hh_get_target(message, args=None):
    """Original: reply sender first, then the first arg resolved
    via client.get_entity, else None (the shim returned the
    sender, breaking `if not target: return` guards)."""
    getter = getattr(message, "get_reply_message", None)
    if callable(getter):
        try:
            reply = await _maybe_await(getter())
        except Exception:
            reply = None
        if reply is not None:
            sender = await _hh_get_user(reply)
            if sender is not None:
                return sender
            sender_id = getattr(reply, "sender_id", None)
            if sender_id:
                return _entity_from_ref(sender_id)
    if args is None:
        args = _hh_get_args(message)
    if isinstance(args, str):
        args = args.split()
    if not args:
        return None
    token = str(args[0]).strip()
    client = getattr(message, "client", None) or _CLIENT
    get_entity = getattr(client, "get_entity", None)
    if callable(get_entity):
        try:
            entity = await _maybe_await(get_entity(token))
            if entity is not None:
                return entity
        except Exception:
            pass
    if token.lstrip("-").isdigit() or token.startswith("@"):
        return _entity_from_ref(token)
    return None


def _hh_get_kwargs():
    """Original returns the caller's locals (minus self), not
    just the parameter names."""
    frame = inspect.currentframe()
    try:
        caller = frame.f_back if frame is not None else None
        if caller is None:
            return {}
        return {key: value
                for key, value in caller.f_locals.items()
                if key != "self"}
    finally:
        del frame


def _hh_run_sync(func, *args, **kwargs):
    """Original returns a Future (run_in_executor), awaitable
    and .result()-able; the shim returned a coroutine."""
    try:
        loop = asyncio.get_running_loop()
    except RuntimeError:
        loop = asyncio.get_event_loop()
    if args or kwargs:
        import functools
        func = functools.partial(func, *args, **kwargs)
    return loop.run_in_executor(None, func)


async def _hh_answer(message, text="", **kwargs):
    """Hikka utils.answer: response= is a text alias,
    {placeholders} resolve, file= goes to answer_file,
    reply_markup= opens an inline form (edit when via bot)."""
    if "response" in kwargs and not text:
        text = kwargs.pop("response")
    else:
        kwargs.pop("response", None)
    text = "" if text is None else str(text)
    if "{" in text and _PLACEHOLDERS:
        try:
            values = await _hh_get_placeholders({}, text)
            for key, value in values.items():
                text = text.replace("{%s}" % key, value)
        except Exception:
            pass
    reply_markup = kwargs.pop("reply_markup", None)
    if reply_markup is None:
        reply_markup = kwargs.pop("buttons", None)
    else:
        kwargs.pop("buttons", None)
    parse_mode = kwargs.pop("parse_mode", "html")
    file = kwargs.pop("file", None)
    if file is not None:
        answer_file = _UTILS_ATTRS.get("answer_file")
        if answer_file is not None:
            return await answer_file(
                message, file, text, buttons=reply_markup,
                reply_markup=reply_markup, parse_mode=parse_mode,
                **kwargs)
    if reply_markup is not None:
        via_bot = getattr(message, "via_bot_id", None) or getattr(
            getattr(message, "message", None), "via_bot_id", None)
        if via_bot or isinstance(
                message, (InlineMessage, BotMessage)):
            edit = getattr(message, "edit", None)
            if callable(edit):
                return await edit(text, parse_mode=parse_mode,
                                  reply_markup=reply_markup,
                                  buttons=reply_markup, **kwargs)
        result = await _INLINE.form(
            text, message, _hh_prepare_buttons(reply_markup),
            parse_mode=parse_mode, **kwargs)
        if result:
            return result
        # Form refused (no chat): fall through to plain answer.
    answer = getattr(message, "answer", None)
    if callable(answer) and not isinstance(
            message, (InlineCall, BotInlineCall)):
        return await answer(text, parse_mode=parse_mode, **kwargs)
    edit = getattr(message, "edit", None)
    if callable(edit):
        return await edit(text, parse_mode=parse_mode, **kwargs)
    return None


def _hh_get_commit_url():
    commit = _hh_git(["rev-parse", "HEAD"])
    if not commit:
        return "Unknown"
    remote = _hh_git(["remote", "get-url", "origin"])
    if remote:
        url = remote[:-4] if remote.endswith(".git") else remote
        url = re.sub(r"^git@([^:]+):", r"https://\1/", url)
        if url.startswith("https://"):
            return "%s/commit/%s" % (url, commit)
    return "#%s" % commit[:7]


def _hh_get_git_status():
    if not _hh_git(["rev-parse", "--git-dir"]):
        return "Not a Git repo"
    porcelain = _hh_git(["status", "--porcelain"])
    if not porcelain:
        return "Clean"
    count = len([line for line in porcelain.splitlines()
                 if line.strip()])
    return "%s file(s) modified" % count


def _hh_is_up_to_date():
    status = _hh_git(["status", "-sb"])
    if not status:
        return True
    return "behind" not in status


def _hh_named_platform_emoji():
    name = _hh_platform_name()
    return {"Windows": "💻 ", "MacOS": "🍏 ",
            "Docker": "🐳 "}.get(name, "💎 ")


def _hh_get_disk_usage(path="."):
    try:
        import shutil
        usage = shutil.disk_usage(path)
        return round(usage.used / usage.total * 100, 2) \
            if usage.total else 0.0
    except Exception:
        return 0.0


def _hh_get_swap_usage():
    try:
        info = {}
        with open("/proc/meminfo", encoding="utf-8") as f:
            for line in f:
                key, _, rest = line.partition(":")
                info[key.strip()] = int(rest.split()[0])
        total = info.get("SwapTotal", 0)
        free = info.get("SwapFree", 0)
        return round((total - free) / total * 100, 2) \
            if total else 0.0
    except Exception:
        return 0.0


def _hh_get_ip_address():
    try:
        import socket
        sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        try:
            sock.connect(("8.8.8.8", 80))
            return sock.getsockname()[0]
        finally:
            sock.close()
    except Exception:
        return ""


def _hh_get_network_interfaces():
    try:
        import socket
        return {name: index for index, name
                in socket.if_nameindex()}
    except Exception:
        return {}


def _hh_is_serializable(value):
    try:
        json.dumps(value)
        return True
    except Exception:
        return False


def _hh_relocate_entities(entities, offset, text=None):
    result = []
    for entity in entities or []:
        if isinstance(entity, dict):
            entity = dict(entity)
            if isinstance(entity.get("offset"), (int, float)):
                entity["offset"] = entity["offset"] + offset
            result.append(entity)
        else:
            try:
                import copy as _copy
                entity = _copy.copy(entity)
                entity.offset = entity.offset + offset
            except Exception:
                pass
            result.append(entity)
    return result


def _hh_find_caller():
    frame = inspect.currentframe()
    try:
        caller = frame.f_back.f_back \
            if frame is not None and frame.f_back is not None \
            else None
        if caller is None:
            return None
        return types.SimpleNamespace(
            module=caller.f_globals.get("__name__"),
            function=caller.f_code.co_name,
            filename=caller.f_code.co_filename,
            lineno=caller.f_lineno)
    finally:
        del frame


def _hh_ensure_child_watcher():
    try:
        return asyncio.get_child_watcher()
    except Exception:
        return None


def _hh_atexit(func, *args, **kwargs):
    import atexit as _atexit_mod
    _atexit_mod.register(func, *args, **kwargs)
    return func


def _hh_get_prefix():
    try:
        prefixes = _DB.get("loader", "prefixes") \
            or _DB.get("rcub", "prefixes")
        if isinstance(prefixes, (list, tuple)) and prefixes:
            return str(prefixes[0])
        prefix = _DB.get("loader", "prefix")
        if prefix:
            return str(prefix)
    except Exception:
        pass
    return _PREFIX


def _hh_get_prefixes():
    try:
        prefixes = _DB.get("loader", "prefixes")
        if isinstance(prefixes, (list, tuple)) and prefixes:
            return [str(p) for p in prefixes]
    except Exception:
        pass
    return [_hh_get_prefix()]


def _hh_debug_placeholders(*args, **kwargs):
    return _hh_config_placeholders() or ""


def _hh_patch_utils_attrs():
    base = os.path.dirname(os.path.abspath(_DB_PATH))
    _UTILS_ATTRS.update({
        "get_args": _hh_get_args,
        "get_args_raw": _hh_get_args_raw,
        "get_args_split_by": _hh_get_args_split_by,
        "get_args_html": _hh_get_args_html,
        "escape_non_html": _hh_escape_non_html,
        "check_url": _hh_check_url,
        "is_url": _hh_check_url,
        "get_entity_url": _hh_get_entity_url,
        "get_link": _hh_get_link,
        "smart_split": _hh_smart_split,
        "register_placeholder": _hh_register_placeholder,
        "unregister_placeholders": _hh_unregister_placeholders,
        "unregister_placeholder": _hh_unregister_placeholders,
        "get_placeholders": _hh_get_placeholders,
        "get_placeholder": _hh_get_placeholder,
        "config_placeholders": _hh_config_placeholders,
        "help_placeholders": _hh_help_placeholders,
        "module_placeholders": _hh_help_placeholders,
        "wait_for_content_channel": _hh_wait_for_content_channel,
        "get_topic_id": _hh_get_topic_id,
        "formatted_uptime": _hh_formatted_uptime,
        "get_cpu_usage": _hh_get_cpu_usage,
        "get_platform_name": _hh_platform_name,
        "get_named_platform": _hh_platform_name,
        "get_platform_emoji": lambda: "🪐",
        "get_named_platform_emoji": _hh_named_platform_emoji,
        "get_git_hash": _hh_get_git_hash,
        "get_commit_url": _hh_get_commit_url,
        "get_git_status": _hh_get_git_status,
        "get_last_commit_message":
            lambda: _hh_git(["log", "-1", "--pretty=%s"]),
        "get_commit_count":
            lambda: int(_hh_git(["rev-list", "--count", "HEAD"])
                        or 0),
        "get_git_info": lambda: {
            "hash": _hh_get_git_hash(),
            "branch": _hh_git(["rev-parse", "--abbrev-ref",
                               "HEAD"]),
            "status": _hh_get_git_status(),
            "commit_url": _hh_get_commit_url()},
        "is_up_to_date": _hh_is_up_to_date,
        "BASEDIR": base,
        "USERS_DIR": base,
        "DOWNLOADS_DIR": os.path.join(base, "downloads"),
        # Surface that was missing or a silent stub:
        "import_lib": _import_lib,
        "answer": _hh_answer,
        "ascii_face": _hh_ascii_face,
        "ascii_faces": _AsciiFaces(_HH_ASCII_FACES),
        "chunks": _hh_chunks,
        "sanitise_text": _hh_sanitise_text,
        "sanitize_text": _hh_sanitise_text,
        "get_topic": _hh_get_topic,
        "get_message_link": _hh_get_message_link,
        "get_entity_id": _hh_get_entity_id,
        "get_user": _hh_get_user,
        "get_target": _hh_get_target,
        "get_kwargs": _hh_get_kwargs,
        "run_sync": _hh_run_sync,
        "get_disk_usage": _hh_get_disk_usage,
        "get_swap_usage": _hh_get_swap_usage,
        "get_ip_address": _hh_get_ip_address,
        "get_network_interfaces": _hh_get_network_interfaces,
        "is_serializable": _hh_is_serializable,
        "relocate_entities": _hh_relocate_entities,
        "find_caller": _hh_find_caller,
        "ensure_child_watcher": _hh_ensure_child_watcher,
        "atexit": _hh_atexit,
        "get_prefix": _hh_get_prefix,
        "get_prefixes": _hh_get_prefixes,
        "debug_placeholders": _hh_debug_placeholders,
        # inline.utils names also ride _UTILS_ATTRS so the
        # relative `..inline.utils` module (registered by the
        # elys compat from _UTILS_ATTRS) carries them too.
        "InlineMarkupBuilder": _InlineMarkupBuilder,
        "VALID_BUTTON_STYLES": {"danger", "primary", "success"},
        "generate_markup": _hh_generate_markup,
        "process_buttons": _hh_process_buttons,
        "build_pagination": _INLINE.build_pagination,
        "check_inline_security": _INLINE.check_inline_security,
        # 2.4.26 audit: upstream utils defs that were missing.
        "set_avatar": _hh_set_avatar,
        "emoji_pattern": _HH_EMOJI_PATTERN,
        "FormattingEntity": _FormattingEntity,
        "fw_protect": _hh_fw_protect,
        "init_ts": int(time.time()),
        "logger": _HikkaLogger("utils"),
        "IS_DOCKER": "DOCKER" in os.environ,
        "IS_WINDOWS": sys.platform == "win32",
        "IS_MACOS": sys.platform == "darwin",
        "IS_WSL": "WSL_DISTRO_NAME" in os.environ,
        "IS_USERLAND": False,
        "IS_HIKKAHOST": False,
    })


# ---------------------------------------------------------------------------
# Decorators: doc mapping, per-kind kwargs, watcher tags, placeholder
# ---------------------------------------------------------------------------

def _hh_wrap_decorator(original, kind):
    """Wrap a shim hikka decorator so kwargs land in the
    original attribute names: __<kind>_kwargs__, ru_doc ->
    doc_ru/__doc_ru__, en_doc -> doc_en/__doc__ (registration
    reads doc/doc_ru/doc_en for .man)."""

    def factory(*args, **kwargs):
        def decorator(func):
            result = original(*args, **kwargs)(func) \
                if args or kwargs else original(func)
            func = result if callable(result) else func
            setattr(func, "__%s_kwargs__" % kind, dict(kwargs))
            if kind != "command":
                # __command_kwargs__ belongs to commands only; an
                # inline/callback decorator must not overwrite it.
                if "__command_kwargs__" in func.__dict__ \
                        and not getattr(func, "__hikka_command__",
                                        False):
                    del func.__dict__["__command_kwargs__"]
            if "ru_doc" in kwargs:
                func.__doc_ru__ = kwargs["ru_doc"]
                func.doc_ru = kwargs["ru_doc"]
            if "en_doc" in kwargs:
                func.doc_en = kwargs["en_doc"]
                if not func.__doc__:
                    func.__doc__ = kwargs["en_doc"]
            return func

        if args and callable(args[0]) and not kwargs:
            return decorator(args[0])
        return decorator

    return factory


def _hh_wrap_watcher(original):
    def factory(*args, **kwargs):
        def decorator(func):
            result = original(*args, **kwargs)(func) \
                if args or kwargs else original(func)
            func = result if callable(result) else func
            func.__watcher_tags__ = tuple(
                a for a in args if isinstance(a, str))
            return func

        if args and callable(args[0]) and not kwargs:
            return decorator(args[0])
        return decorator

    return factory


class _HikkaPlaceholder:
    """@loader.placeholder: method name becomes {name}; the
    callback is registered immediately and resolves the live
    module instance at call time (registration in the original
    happens at load, when the instance exists)."""

    def __call__(self, func=None, description=None):
        if func is None or isinstance(func, str):
            desc = func if isinstance(func, str) else description

            def decorator(fn):
                return self._register(fn, desc)

            return decorator
        return self._register(func, description)

    def _register(self, func, description=None):
        meta = list(getattr(func, "__custom_placeholders__", []))
        meta.append({"key": func.__name__,
                     "description": description})
        func.__custom_placeholders__ = meta
        func.is_placeholder = True

        async def callback(data=None, _func=func):
            for instance in list(_STATE.instances):
                bound = getattr(instance, _func.__name__, None)
                if bound is not None and getattr(
                        bound, "__func__", None) is _func:
                    try:
                        return await _maybe_await(bound(data))
                    except TypeError:
                        return await _maybe_await(bound())
            return ""

        callback.__name__ = func.__name__
        _PLACEHOLDERS[func.__name__] = {
            "module_name": None,
            "callback": callback,
            "description": description,
        }
        return func


_hh_placeholder = _HikkaPlaceholder()


async def _hh_stop_placeholder(*args, **kwargs):
    return True


# ---------------------------------------------------------------------------
# Module surface: commands/watchers dicts, translator, ui, ...
# ---------------------------------------------------------------------------

def _hh_get_members(module, ending, attribute=None, strict=False):
    result = {}
    for method_name in dir(type(module)):
        if isinstance(getattr(type(module), method_name, None),
                      property):
            continue
        method = getattr(module, method_name, None)
        if not callable(method):
            continue
        matches_ending = (method_name == ending) if strict \
            else method_name.endswith(ending)
        matches_attr = bool(attribute
                            and getattr(method, attribute, False))
        if not matches_ending and not matches_attr:
            continue
        key = (method_name.rsplit(ending, maxsplit=1)[0]
               if matches_ending else method_name).lower()
        result[key or method_name.lower()] = method
    return result


class _CompatUI:
    def __init__(self, module):
        self.main = module

    def emoji(self, key):
        themes = getattr(self.main, "THEMES", None)
        config = getattr(self.main, "config", None) or {}
        theme = config.get("theme") if hasattr(config, "get") \
            else None
        if isinstance(themes, dict):
            theme_map = themes.get(theme) \
                or themes.get("default") or {}
            if isinstance(theme_map, dict) and key in theme_map:
                return str(theme_map[key])
        try:
            value = self.main.strings[key]
            if isinstance(value, str) and "emoji" in value:
                return value
        except Exception:
            pass
        return ""


def _hh_build_ui(module):
    module_obj = sys.modules.get(type(module).__module__)
    ui_cls = getattr(module_obj,
                     "%sUI" % type(module).__name__, None)
    if callable(ui_cls):
        try:
            return ui_cls(module)
        except Exception:
            pass
    return _CompatUI(module)


def _hh_patch_module_class(cls):
    if getattr(cls, "_hh_patched", False):
        return
    cls._hh_patched = True

    def members(ending, attribute=None, strict=False):
        def getter(self):
            return _hh_get_members(self, ending, attribute, strict)

        def setter(self, _value):
            pass

        return property(getter, setter)

    cls.commands = members("cmd", "is_command")
    cls.heroku_commands = members("cmd", "is_command")
    cls.inline_handlers = members("_inline_handler",
                                  "is_inline_handler")
    cls.heroku_inline_handlers = members("_inline_handler",
                                         "is_inline_handler")
    cls.callback_handlers = members("_callback_handler",
                                    "is_callback_handler")
    cls.heroku_callback_handlers = members("_callback_handler",
                                           "is_callback_handler")
    cls.watchers = members("watcher", "is_watcher", strict=True)
    cls.heroku_watchers = members("watcher", "is_watcher",
                                  strict=True)
    cls.aiogram_watchers = members("aiogram_watcher")

    def _translator_getter(self):
        return globals().get("_translator")

    cls.translator = property(_translator_getter)

    def _ui_getter(self):
        ui = self.__dict__.get("_hh_ui")
        if ui is None:
            ui = _hh_build_ui(self)
            object.__setattr__(self, "_hh_ui", ui)
        return ui

    def _ui_setter(self, value):
        object.__setattr__(self, "_hh_ui", value)

    cls.ui = property(_ui_getter, _ui_setter)

    def _allclients_getter(self):
        ref = getattr(self, "allmodules", None)
        return getattr(ref, "allclients", []) or []

    if "allclients" not in cls.__dict__:
        cls.allclients = property(_allclients_getter)

    async def request_join(self, *args, **kwargs):
        return True

    async def async_init(self):
        return None

    cls.request_join = request_join
    cls.async_init = async_init

    # Lifecycle defaults modules call via super(): without them
    # super().client_ready()/on_dlmod()/config_complete() raised
    # AttributeError. Only add what the class does not define.
    async def client_ready(self, client=None, db=None):
        return None

    async def on_dlmod(self):
        return None

    def config_complete(self):
        return None

    async def on_lib_update(self, *args, **kwargs):
        return None

    def init(self):
        return None

    for _name, _fn in (("client_ready", client_ready),
                       ("on_dlmod", on_dlmod),
                       ("config_complete", config_complete),
                       ("on_lib_update", on_lib_update),
                       ("init", init)):
        if _name not in cls.__dict__:
            setattr(cls, _name, _fn)
    if "hikka_commands" not in cls.__dict__:
        cls.hikka_commands = cls.commands
    cls._db_owner = property(
        lambda self: getattr(self, "name", type(self).__name__))
    cls._module_name = property(
        lambda self: getattr(self, "_rcub_stem", None)
        or getattr(self, "name", type(self).__name__))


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


# ---------------------------------------------------------------------------
# allmodules: aliases/dispatch/register_*/load_module/...
# ---------------------------------------------------------------------------

async def _hh_load_source_module(source, stem, origin=""):
    """Exec module source as rcub_modules.loaded.<stem>,
    instantiate, register and run lifecycle (the _load_all
    per-file path, minus pip deps). Returns the instance(s)."""
    stem = re.sub(r"[^0-9A-Za-z_]+", "_", str(stem)).strip("_") \
        or "extmod"
    mod_name = "rcub_modules.loaded." + stem
    module = types.ModuleType(mod_name)
    module.__package__ = "rcub_modules.loaded"
    module.__file__ = origin or ("<%s>" % stem)
    module.__spec__ = importlib.util.spec_from_loader(
        mod_name, loader=None, origin=module.__file__)
    sys.modules[mod_name] = module
    previous_module = _STATE.current_module
    _STATE.current_module = stem
    _STATE.pending_registrations = []
    instances = []
    try:
        exec(compile(source, module.__file__, "exec"),
             module.__dict__)
        for obj in list(vars(module).values()):
            if not inspect.isclass(obj) \
                    or getattr(obj, "__module__", None) != mod_name \
                    or not issubclass(obj, _BaseModule) \
                    or obj in (_BaseModule, ModuleBase, HikkaModule,
                               Library):
                continue
            if issubclass(obj, Library):
                lib = obj()
                if not getattr(lib, "_rcub_setup", False):
                    _BaseModule.__init__(lib)
                lib.internal_init()
                if lib not in _LIBRARIES:
                    _LIBRARIES.append(lib)
                instances.append(lib)
                continue
            try:
                instance = obj()
            except TypeError:
                instance = obj(_KERNEL, _CLIENT, _REGISTER)
            if not getattr(instance, "_rcub_setup", False):
                _BaseModule.__init__(instance)
            instance._rcub_stem = stem
            instance._bind_config()
            # Reloading the same stem replaces the old instance.
            for old in [i for i in _STATE.instances
                        if getattr(i, "_rcub_stem", None) == stem
                        and i is not instance]:
                await _unload_instance(old)
            _STATE.instances.append(instance)
            _register_instance(instance)
            instances.append(instance)
        if "_register_module_level_functions" in globals():
            _register_module_level_functions(module, stem)
        lifecycle = _apply_pending(stem) \
            if "_apply_pending" in globals() else []
        errors = []
        for instance in instances:
            if not isinstance(instance, Library):
                await _run_lifecycle(instance, stem, errors)
        for _round in range(4):
            if not _STATE.pending_registrations:
                break
            lifecycle.extend(_apply_pending(stem))
        if errors:
            _log("register_module %s: %s" % (stem, errors))
    finally:
        _STATE.pending_registrations = []
        _STATE.current_module = previous_module
    return instances


async def _hh_register_module(spec=None, *args, **kwargs):
    """allmodules.register_module(spec): spec is a module spec
    (loader.get_source/get_data), a source string, a path, or
    None with origin=... Returns the instance or None."""
    origin = kwargs.get("origin") or getattr(spec, "origin", "") \
        or ""
    source = kwargs.get("source")
    if isinstance(spec, str):
        if "\n" in spec or "class " in spec:
            source = spec
        else:
            origin = origin or spec
    if source is None and spec is not None \
            and not isinstance(spec, str):
        loader_obj = getattr(spec, "loader", None)
        for getter, arg in (
                ("get_source", getattr(spec, "name", None)),
                ("get_data", getattr(spec, "origin", None)
                 or getattr(spec, "name", ""))):
            fn = getattr(loader_obj, getter, None)
            if fn is None:
                continue
            try:
                source = fn(arg)
            except Exception:
                source = None
            if source:
                break
    if isinstance(source, bytes):
        source = source.decode("utf-8", "replace")
    if not source and origin and os.path.isfile(origin):
        with open(origin, encoding="utf-8") as f:
            source = f.read()
    if not source:
        return _ALLMODULES.lookup(
            os.path.splitext(os.path.basename(origin))[0]) \
            if origin else None
    stem = kwargs.get("module_name") \
        or getattr(spec, "name", "") \
        or os.path.splitext(os.path.basename(origin))[0] \
        or "extmod"
    stem = str(stem).split(".")[-1]
    instances = await _hh_load_source_module(source, stem, origin)
    return instances[0] if instances else None


async def _hh_load_module(path=None, module_name=None, *args,
                          **kwargs):
    """allmodules.load_module(path, module_name): load a .py
    file (or source string) and return True/instance."""
    source = kwargs.get("source")
    origin = ""
    if isinstance(path, str) and ("\n" in path or "class " in path):
        source = path
    elif path:
        origin = str(path)
    if source is None and origin:
        if not os.path.isfile(origin):
            candidate = os.path.join(_MODULES_DIR, origin)
            origin = candidate if os.path.isfile(candidate) \
                else origin
        if not os.path.isfile(origin):
            return False
        with open(origin, encoding="utf-8") as f:
            source = f.read()
    if not source:
        return False
    stem = module_name or os.path.splitext(
        os.path.basename(origin))[0] or "extmod"
    instances = await _hh_load_source_module(source, stem, origin)
    return instances[0] if instances else False


def _hh_commands_with_aliases():
    result = {name: entry["handler"]
              for name, entry in _STATE.commands.items()}
    for alias, target in _STATE.aliases.items():
        entry = _STATE.commands.get(target)
        if entry is not None:
            result.setdefault(alias, entry["handler"])
    return result


def _hh_patch_allmodules(cls, restrict_aliases=False):
    if getattr(cls, "_hh_patched", False):
        return
    cls._hh_patched = True
    cls.commands = property(lambda self: _hh_commands_with_aliases())
    cls.aliases = property(lambda self: dict(_STATE.aliases))
    cls.translator = property(
        lambda self: globals().get("_translator"))
    cls.bot_client = property(
        lambda self: getattr(_KERNEL, "bot_client", None))
    cls.secure_boot = False
    if "allclients" not in cls.__dict__:
        cls.allclients = property(lambda self: [])
    if "inline_handlers" not in cls.__dict__:
        cls.inline_handlers = property(
            lambda self: dict(_STATE.inline_handlers))
    if "callback_handlers" not in cls.__dict__:
        cls.callback_handlers = property(lambda self: {
            entry["name"]: entry["handler"]
            for entry in _STATE.callback_handlers})
    if "watchers" not in cls.__dict__:
        cls.watchers = property(lambda self: list(_STATE.watchers))
    if "libraries" not in cls.__dict__:
        cls.libraries = property(lambda self: list(_LIBRARIES))

    def _own_command(self, command):
        if not restrict_aliases:
            return True
        entry = _STATE.commands.get(str(command).lower())
        owner = object.__getattribute__(self, "_instance") \
            if hasattr(self, "_instance") else None
        return entry is not None and owner is not None \
            and entry.get("module") == getattr(owner, "name", None)

    def add_alias(self, alias, command, *args):
        alias = str(alias).strip().lower().lstrip(".")
        command = str(command).strip().lower().lstrip(".")
        if not alias or not command:
            return False
        if command not in _STATE.commands:
            return False
        if not _own_command(self, command):
            return False
        _STATE.aliases[alias] = command
        return True

    def add_aliases(self, aliases):
        return sum(int(self.add_alias(alias, command))
                   for alias, command in (aliases or {}).items())

    def remove_alias(self, alias):
        alias = str(alias).strip().lower().lstrip(".")
        if alias not in _STATE.aliases:
            return False
        if restrict_aliases and not _own_command(
                self, _STATE.aliases[alias]):
            return False
        del _STATE.aliases[alias]
        return True

    def get_classname(self, module):
        if isinstance(module, str):
            found = _ALLMODULES.lookup(module)
            return type(found).__name__ if found else module
        return type(module).__name__

    def dispatch(self, command):
        command = str(command).strip().lower().lstrip(".")
        commands = _hh_commands_with_aliases()
        if command in commands:
            target = _STATE.aliases.get(command, command)
            return target, commands[command]
        return command, None

    async def register_all(self, no_external=False):
        del no_external
        return list(_STATE.instances)

    def register_commands(self, instance):
        count = 0
        for name, method in _hh_get_members(
                instance, "cmd", "is_command").items():
            _register_command(name, method,
                              getattr(instance, "name", "module"),
                              {}, getattr(method, "security", 0))
            count += 1
        return count

    def unregister_commands(self, instance, *args):
        removed = 0
        for name in list(_STATE.commands):
            if _STATE.commands[name].get("module") == getattr(
                    instance, "name", None):
                del _STATE.commands[name]
                removed += 1
        return removed

    def register_inline_stuff(self, instance):
        count = 0
        for name, method in _hh_get_members(
                instance, "_inline_handler",
                "is_inline_handler").items():
            _STATE.inline_handlers[name] = {
                "handler": method,
                "module": getattr(instance, "name", "module"),
                "name": name,
                "security": getattr(method, "security", 0)}
            count += 1
        return count

    def unregister_inline_stuff(self, instance, *args):
        removed = 0
        for name in list(_STATE.inline_handlers):
            if _STATE.inline_handlers[name].get("module") == \
                    getattr(instance, "name", None):
                del _STATE.inline_handlers[name]
                removed += 1
        return removed

    def register_watchers(self, instance):
        return len(_hh_get_members(instance, "watcher",
                                   "is_watcher", strict=True))

    def unregister_watchers(self, instance, *args):
        before = len(_STATE.watchers)
        _STATE.watchers = [
            w for w in _STATE.watchers
            if w.get("module") != getattr(instance, "name", None)]
        return before - len(_STATE.watchers)

    def register_raw_handlers(self, instance):
        return sum(
            1 for name in dir(instance)
            if callable(getattr(instance, name, None))
            and getattr(getattr(instance, name),
                        "is_raw_handler", False))

    def unregister_raw_handlers(self, instance, *args):
        return True

    def send_config_one(self, instance):
        config = getattr(instance, "config", None)
        if not config:
            return False
        saved = {}
        for owner in (getattr(instance, "name", None),
                      type(instance).__name__):
            if not owner:
                continue
            try:
                data = _DB.get(owner, "__config__", {}) or {}
            except Exception:
                data = {}
            if isinstance(data, dict):
                saved.update(data)
        for option in list(getattr(config, "_values", {}) or {}):
            env_key = "%s.%s" % (type(instance).__name__, option)
            if env_key in os.environ:
                saved[option] = os.environ[env_key]
        for option, value in saved.items():
            try:
                config.set_no_raise(option, value)
            except Exception:
                continue
        return True

    async def send_ready_one(self, instance, *args, **kwargs):
        try:
            await _maybe_await(_call_with_arity(
                instance.client_ready, _CLIENT, _DB))
        except Exception:
            return False
        return True

    async def check_security(self, message, func):
        checker = SecurityChecker(_CLIENT, _DB)
        return bool(await checker.check(func, message))

    async def reload_translations(self):
        try:
            clear_langpacks_cache()
        except Exception:
            pass
        return True

    cls.add_alias = add_alias
    cls.add_aliases = add_aliases
    cls.remove_alias = remove_alias
    cls.get_classname = get_classname
    cls.dispatch = dispatch
    cls.register_module = staticmethod(_hh_register_module)
    cls.load_module = staticmethod(_hh_load_module)
    cls.register_all = register_all
    cls.register_commands = register_commands
    cls.unregister_commands = unregister_commands
    cls.register_inline_stuff = register_inline_stuff
    cls.unregister_inline_stuff = unregister_inline_stuff
    cls.register_watchers = register_watchers
    cls.unregister_watchers = unregister_watchers
    cls.register_raw_handlers = register_raw_handlers
    cls.unregister_raw_handlers = unregister_raw_handlers
    cls.send_config_one = send_config_one
    cls.send_ready_one = send_ready_one
    cls.check_security = check_security
    cls.reload_translations = reload_translations

    def record_module_error(self, module, kind, error):
        entry = {"module": str(module), "kind": str(kind),
                 "error": str(error)}
        errors = getattr(_ALLMODULES, "_module_errors", None)
        if errors is None:
            errors = []
            _ALLMODULES._module_errors = errors
        errors.append(entry)
        del errors[:-50]
        _log("module error %s/%s: %s" % (module, kind, error))
        return False

    async def install_packages(self, packages):
        packages = [str(p) for p in (packages or []) if str(p)]
        if not packages:
            return True
        try:
            loop = asyncio.get_running_loop()
            return bool(await loop.run_in_executor(
                None, _pip_install, packages))
        except Exception:
            return False

    def update_modules_in_db(self):
        # The registry lives in the sidecar/Rust; there is no
        # separate modules table to sync from compat.
        return True

    cls.record_module_error = record_module_error
    cls.install_packages = install_packages
    cls.update_modules_in_db = update_modules_in_db


# ---------------------------------------------------------------------------
# InfiniteLoop / Database / inline types / security / main /
# translations: in-place dual-mode patches
# ---------------------------------------------------------------------------

def _hh_patch_infinite_loop():
    """interval=0 normalizes to 0.1 (was 5.0), stop() returns an
    awaitable, and stop_clause is re-read every iteration (the
    shim set it True once and never checked it again, so
    db-set False never stopped the loop)."""
    if getattr(InfiniteLoop, "_hh_patched", False):
        return
    InfiniteLoop._hh_patched = True
    original_init = InfiniteLoop.__init__
    original_loop = InfiniteLoop.actual_loop

    def __init__(self, func, interval=5, autostart=False,
                 wait_before=False, stop_clause=None):
        original_init(self, func, interval, autostart,
                      wait_before, stop_clause)
        try:
            value = float(interval)
        except (TypeError, ValueError):
            value = 0.1
        self.interval = max(0.1, value)

    async def _wait_stopped(self, task):
        if task is not None:
            try:
                await task
            except (asyncio.CancelledError, Exception):
                pass
        return True

    def stop(self, *args, **kwargs):
        self.status = False
        task = self._task
        if task is not None:
            task.cancel()
            self._task = None
        try:
            asyncio.get_running_loop()
        except RuntimeError:
            return None
        return asyncio.ensure_future(self._wait_stopped(task))

    async def actual_loop(self, *args, **kwargs):
        if not isinstance(self._stop_clause, str) \
                or not self._stop_clause:
            return await original_loop(self, *args, **kwargs)
        while self.module_instance is None:
            await asyncio.sleep(0.1)
        try:
            self.module_instance.set(self._stop_clause, True)
        except Exception:
            pass
        self.status = True
        while self.status:
            try:
                if self.module_instance.get(
                        self._stop_clause) is False:
                    break
            except Exception:
                pass
            if self._wait_before:
                await asyncio.sleep(self.interval)
            try:
                await _maybe_await(self.func(
                    self.module_instance, *args, **kwargs))
            except asyncio.CancelledError:
                break
            except Exception:
                if type(sys.exc_info()[1]).__name__ == "StopLoop":
                    break
                import traceback as _tb
                _log("loop %s failed:\n%s" % (
                    getattr(self.func, "__name__", "?"),
                    _tb.format_exc()))
            if not self._wait_before:
                await asyncio.sleep(self.interval)
        self.status = False

    InfiniteLoop.__init__ = __init__
    InfiniteLoop._wait_stopped = _wait_stopped
    InfiniteLoop.stop = stop
    InfiniteLoop.actual_loop = actual_loop
    InfiniteLoop.MIN_INTERVAL = 0.1


class _TypedPointerList(PointerList):
    """pointer(item_type=NamedTuple): items read back as the
    NamedTuple, stored as dicts/lists."""

    def __init__(self, setter, initial, item_type):
        self._item_type = item_type
        super().__init__(setter, [self._convert(v)
                                  for v in (initial or [])])

    def _convert(self, value):
        if isinstance(value, self._item_type):
            return value
        try:
            if isinstance(value, dict):
                return self._item_type(**value)
            if isinstance(value, (list, tuple)):
                return self._item_type(*value)
        except Exception:
            pass
        return value

    def _save(self):
        stored = []
        for value in list(self):
            if hasattr(value, "_asdict"):
                stored.append(value._asdict())
            elif isinstance(value, tuple):
                stored.append(list(value))
            else:
                stored.append(value)
        self._setter(stored)

    def append(self, value):
        list.append(self, self._convert(value))
        self._save()

    def extend(self, values):
        list.extend(self, [self._convert(v) for v in values])
        self._save()

    def insert(self, index, value):
        list.insert(self, index, self._convert(value))
        self._save()

    def __setitem__(self, index, value):
        if isinstance(index, slice):
            value = [self._convert(v) for v in value]
        else:
            value = self._convert(value)
        list.__setitem__(self, index, value)
        self._save()


class _TypedPointerDict(PointerDict):
    def __init__(self, setter, initial, item_type):
        self._item_type = item_type
        super().__init__(setter, {
            key: self._convert(value)
            for key, value in (initial or {}).items()})

    def _convert(self, value):
        if isinstance(value, self._item_type):
            return value
        try:
            if isinstance(value, dict):
                return self._item_type(**value)
            if isinstance(value, (list, tuple)):
                return self._item_type(*value)
        except Exception:
            pass
        return value

    def _save(self):
        stored = {}
        for key, value in dict(self).items():
            if hasattr(value, "_asdict"):
                stored[key] = value._asdict()
            elif isinstance(value, tuple):
                stored[key] = list(value)
            else:
                stored[key] = value
        self._setter(stored)

    def __setitem__(self, key, value):
        dict.__setitem__(self, key, self._convert(value))
        self._save()


def _hh_patch_database():
    """Database/_ModuleDbProxy/Pointer*/_DbBucket surface:
    scalar pointer, item_type, delete/pointer one-arg overloads,
    clear/update/values/items/contains, bucket mutations that
    persist, PointerList.sort/reverse/imul, PointerDict
    popitem/ior, process_db_autofix/preload."""
    if getattr(Database, "_hh_patched", False):
        return
    Database._hh_patched = True
    unset = object()

    def pointer(self, owner, key, default=None, item_type=None):
        value = self.get(owner, key, unset)
        setter = lambda v: self.set(owner, key, v)
        if value is unset:
            value = default
        if isinstance(value, dict):
            if item_type is not None:
                return _TypedPointerDict(setter, value, item_type)
            return PointerDict(setter, value)
        if isinstance(value, list):
            if item_type is not None:
                return _TypedPointerList(setter, value, item_type)
            return PointerList(setter, value)
        if isinstance(default, dict):
            if item_type is not None:
                return _TypedPointerDict(setter, default,
                                         item_type)
            return PointerDict(setter, default)
        if isinstance(default, list):
            if item_type is not None:
                return _TypedPointerList(setter, default,
                                         item_type)
            return PointerList(setter, default)
        # Scalar stored/default: return the scalar itself (the
        # shim returned an empty PointerList, losing the value).
        return value

    def clear(self, owner=None):
        if owner is None:
            self._data["db"] = {}
        else:
            self._data["db"].pop(owner, None)
        self._save()
        return True

    def update(self, owner, data=None):
        if data is None and isinstance(owner, dict):
            for name, bucket in owner.items():
                if isinstance(bucket, dict):
                    self._data["db"].setdefault(name, {}).update(
                        _jsonable(bucket))
        elif isinstance(data, dict):
            self._data["db"].setdefault(owner, {}).update(
                _jsonable(data))
        self._save()
        return True

    def values(self):
        return [self[owner] for owner in self.keys()]

    def items(self):
        return [(owner, self[owner]) for owner in self.keys()]

    def __contains__(self, owner):
        return owner in self._data["db"]

    def __delitem__(self, owner):
        self.delete(owner)

    def process_db_autofix(self, db_data=None):
        return db_data if db_data is not None else True

    async def preload(self, module=None, *keys):
        return None

    Database.pointer = pointer
    Database.clear = clear
    Database.update = update
    Database.values = values
    Database.items = items
    Database.__contains__ = __contains__
    Database.__delitem__ = __delitem__
    Database.process_db_autofix = process_db_autofix
    Database.preload = preload

    def bucket_update(self, *args, **kwargs):
        data = {}
        for arg in args:
            data.update(dict(arg))
        data.update(kwargs)
        for key, value in data.items():
            self[key] = value

    def bucket_pop(self, key, default=None):
        if key in self:
            value = dict.pop(self, key)
            self._db.delete(self._owner, key)
            return value
        return default

    def bucket_popitem(self):
        key, value = dict.popitem(self)
        self._db.delete(self._owner, key)
        return key, value

    def bucket_clear(self):
        for key in list(self):
            del self[key]

    def bucket_setdefault(self, key, default=None):
        if key not in self:
            self[key] = default
        return dict.__getitem__(self, key)

    _DbBucket.update = bucket_update
    _DbBucket.pop = bucket_pop
    _DbBucket.popitem = bucket_popitem
    _DbBucket.clear = bucket_clear
    _DbBucket.setdefault = bucket_setdefault

    def list_sort(self, *args, **kwargs):
        list.sort(self, *args, **kwargs)
        self._save()

    def list_reverse(self):
        list.reverse(self)
        self._save()

    def list_imul(self, n):
        list.__imul__(self, n)
        self._save()
        return self

    PointerList.sort = list_sort
    PointerList.reverse = list_reverse
    PointerList.__imul__ = list_imul

    def dict_popitem(self):
        item = dict.popitem(self)
        self._save()
        return item

    def dict_ior(self, other):
        dict.update(self, other)
        self._save()
        return self

    PointerDict.popitem = dict_popitem
    PointerDict.__ior__ = dict_ior

    original_delete = _ModuleDbProxy.delete
    original_pointer = _ModuleDbProxy.pointer

    def proxy_delete(self, owner, key=None):
        # db.delete("mykey") is the scoped Hikka form; it used
        # to deny as a cross-module access to owner "mykey".
        if key is None and not self._is_own(owner):
            return _DB.delete(self.module_name, owner)
        return original_delete(self, owner, key)

    def proxy_pointer(self, owner, key=None, default=None,
                      item_type=None):
        # db.pointer("key", []) / db.pointer("key", {}, item_type)
        if key is None or not isinstance(key, str):
            return _DB.pointer(
                self.module_name, owner,
                key if key is not None else default, item_type)
        return original_pointer(self, owner, key, default,
                                item_type)

    def proxy_clear(self, owner=None):
        if owner is None or self._is_own(owner):
            return _DB.clear(self.module_name)
        self._check_write(owner)
        return _DB.clear(owner)

    def proxy_update(self, owner, data=None):
        if data is None and isinstance(owner, dict):
            return _DB.update(self.module_name, owner)
        if data is not None and not self._is_own(owner) \
                and isinstance(data, dict) \
                and str(owner).lower() not in \
                _SHARED_DB_READ_NAMESPACES:
            # db.update("key", {...}) scoped form is ambiguous
            # with cross-module; only own-name form writes.
            self._check_write(owner)
        return _DB.update(owner, data)

    def proxy_values(self):
        bucket = _DB.get(self.module_name) or {}
        return list(bucket.values()) \
            if isinstance(bucket, dict) else []

    def proxy_items(self):
        bucket = _DB.get(self.module_name) or {}
        return list(bucket.items()) \
            if isinstance(bucket, dict) else []

    def proxy_contains(self, key):
        bucket = _DB.get(self.module_name) or {}
        return isinstance(bucket, dict) and key in bucket

    def proxy_delitem(self, key):
        if self._is_own(key):
            return _DB.clear(self.module_name)
        return _DB.delete(self.module_name, key)

    def proxy_autofix(self, db_data=None):
        return db_data if db_data is not None else True

    async def proxy_preload(self, module=None, *keys):
        return None

    _ModuleDbProxy.delete = proxy_delete
    _ModuleDbProxy.pointer = proxy_pointer
    _ModuleDbProxy.clear = proxy_clear
    _ModuleDbProxy.update = proxy_update
    _ModuleDbProxy.values = proxy_values
    _ModuleDbProxy.items = proxy_items
    _ModuleDbProxy.__contains__ = proxy_contains
    _ModuleDbProxy.__delitem__ = proxy_delitem
    _ModuleDbProxy.process_db_autofix = proxy_autofix
    _ModuleDbProxy.preload = proxy_preload


def _hh_convert_button(button):
    """aiogram/pydantic button object -> dict (the shim dropped
    model_dump buttons entirely)."""
    if isinstance(button, (dict, str, list, tuple)) \
            or button is None:
        return button
    for method_name in ("model_dump", "dict", "to_python",
                        "to_dict"):
        method = getattr(button, method_name, None)
        if not callable(method):
            continue
        try:
            data = method(exclude_none=True) \
                if method_name in ("model_dump", "dict") \
                else method()
        except TypeError:
            try:
                data = method()
            except Exception:
                continue
        except Exception:
            continue
        if isinstance(data, dict) and data.get("text") is not None:
            return {k: v for k, v in data.items() if v is not None}
    text = getattr(button, "text", None)
    if text is None:
        return button
    data = {"text": text}
    for attr in ("url", "data", "callback_data",
                 "switch_inline_query",
                 "switch_inline_query_current_chat", "web_app",
                 "copy_text", "style", "emoji_id"):
        value = getattr(button, attr, None)
        if value is not None:
            data[attr] = value
    return data


def _hh_prepare_buttons(buttons, flat_as_row=True):
    """Convert button objects and, for the Hikka dialect, treat
    a flat list as ONE row (original _normalize_markup); the
    shim renders flat lists as a column (MCUB semantics)."""
    if buttons is None:
        return None
    markup_rows = None
    if isinstance(buttons, dict):
        for key in ("inline_keyboard", "buttons", "rows",
                    "keyboard"):
            if buttons.get(key) is not None:
                markup_rows = buttons[key]
                break
        if markup_rows is None:
            return _hh_convert_button(buttons)
        buttons = markup_rows
    else:
        for attr in ("inline_keyboard", "buttons", "rows",
                     "keyboard"):
            value = getattr(buttons, attr, None)
            if value is not None and not isinstance(
                    buttons, (list, tuple)):
                buttons = value
                break
    if isinstance(buttons, _InlineMarkupBuilder):
        buttons = buttons.build()
    if not isinstance(buttons, (list, tuple)):
        return _hh_convert_button(buttons)
    if buttons and not isinstance(buttons[0], (list, tuple)):
        converted = [_hh_convert_button(b) for b in buttons]
        return [converted] if flat_as_row else converted
    return [[_hh_convert_button(b) for b in row]
            if isinstance(row, (list, tuple))
            else [_hh_convert_button(row)]
            for row in buttons]


def _hh_generate_markup(markup=None, custom_map=None,
                        inline_proxy=None, unit_id=None, **kwargs):
    """inline.utils.generate_markup -> {"inline_keyboard": rows}
    with pressable callback tokens, or None for empty."""
    if markup is None:
        markup = kwargs.get("markup_obj")
    if isinstance(markup, str):
        unit = _INLINE._units.get(markup) or {}
        markup = unit.get("buttons")
    rows = _normalize_buttons_with(
        _hh_prepare_buttons(markup),
        _button_defaults_from(kwargs))
    if not rows:
        return None
    return {"inline_keyboard": rows}


class _MarkupRows(list):
    """process_buttons result: rows list (Hikka) that also
    answers markup-dict access (Elys relative tree shares
    rcub_modules.inline.utils)."""

    def get(self, key, default=None):
        return list(self) if key == "inline_keyboard" else default

    def __getitem__(self, key):
        if key == "inline_keyboard":
            return list(self)
        return super().__getitem__(key)

    def keys(self):
        return ["inline_keyboard"]

    def items(self):
        return [("inline_keyboard", list(self))]


def _hh_process_buttons(buttons=None, custom_map=None,
                        inline_proxy=None, unit_id=None, ttl=3600,
                        **kwargs):
    """inline.utils.process_buttons -> normalized rows list
    (original return shape, markup-dict access kept)."""
    if buttons is None:
        return _MarkupRows()
    return _MarkupRows(_normalize_buttons_with(
        _hh_prepare_buttons(buttons),
        _button_defaults_from(kwargs)))


class _InlineMarkupBuilder:
    """inline.utils.InlineMarkupBuilder (original semantics):
    add(text, callback=, url=, input=) appends to the current
    row, row() starts a new row, build() -> list of rows.
    The RCUB row-list form add(btn, btn) / row(btn...) and
    InlineMarkupBuilder(rows) keep working."""

    def __init__(self, buttons=None):
        self._buttons = []
        if buttons:
            for row in buttons:
                self._buttons.append(
                    list(row) if isinstance(row, (list, tuple))
                    else [row])
        self.rows = self._buttons

    def add(self, *args, **kwargs):
        if args and isinstance(args[0], str):
            button = {"text": args[0]}
            callback = kwargs.pop("callback", None)
            if len(args) > 1 and callback is None:
                callback = args[1]
            if callback is not None:
                button["callback"] = callback
            for key in ("url", "input"):
                if kwargs.get(key):
                    button[key] = kwargs.pop(key)
            button.update(kwargs)
            if not self._buttons:
                self._buttons.append([])
            self._buttons[-1].append(button)
            return self
        if not self._buttons:
            self._buttons.append([])
        self._buttons[-1].extend(
            _hh_convert_button(b) for b in args)
        return self

    def row(self, *buttons):
        self._buttons.append(
            [_hh_convert_button(b) for b in buttons])
        return self

    def build(self):
        return [list(row) for row in self._buttons if row]

    def markup(self):
        return _hh_generate_markup(self.build())

    __call__ = build

    def __iter__(self):
        return iter(self.build())

    def __repr__(self):
        return "<InlineMarkupBuilder buttons=%s>" % len(
            self._buttons)


def _hh_patch_inline_types():
    """Dual-mode constructors for InlineMessage/BotMessage/
    InlineCall/BotInlineCall/InlineQuery: the Hikka positional
    forms used to land in Event.text/chat_id and lose
    query_id/unit_id/from_user entirely."""
    if getattr(InlineMessage, "_hh_patched", False):
        return
    InlineMessage._hh_patched = True
    original_init = InlineMessage.__init__

    def _finish(self, inline_proxy=None, unit_id=None,
                chat_id=None, message_id=None):
        self._inline_proxy = inline_proxy or _INLINE
        self.inline_manager = self._inline_proxy
        if unit_id is not None:
            self.unit_id = unit_id
            self.form_id = unit_id
        if chat_id:
            self.chat_id = chat_id
        if message_id:
            self.id = int(message_id)
        form = dict(getattr(self, "form", None) or {})
        if self.unit_id:
            form.setdefault("uid", self.unit_id)
            form.setdefault("id", self.unit_id)
        if self.inline_message_id:
            form.setdefault("message", self.inline_message_id)
        self.form = form
        self._units = _INLINE._units
        if not hasattr(self, "original_call"):
            self.original_call = None

    def message_init(self, *args, **kwargs):
        # Hikka: InlineMessage(inline_message_id, unit_id,
        # inline_proxy, chat_id=None, message_id=None, event=)
        if args and isinstance(args[0], str) and (
                len(args) > 1 or "unit_id" in kwargs
                or "inline_proxy" in kwargs) and not any(
                key in kwargs for key in
                ("text", "chat_id", "sender_id", "collector")):
            inline_message_id = args[0]
            unit_id = args[1] if len(args) > 1 \
                else kwargs.pop("unit_id", None)
            proxy = args[2] if len(args) > 2 \
                else kwargs.pop("inline_proxy", None)
            chat_id = args[3] if len(args) > 3 \
                else kwargs.pop("chat_id", None)
            message_id = args[4] if len(args) > 4 \
                else kwargs.pop("message_id", None)
            event = kwargs.pop("event", None)
            kwargs.pop("inline_message_id", None)
            original_init(
                self, text=getattr(event, "text", "") or "",
                chat_id=chat_id or getattr(event, "chat_id", 0),
                sender_id=getattr(event, "sender_id", 0),
                message_id=message_id or getattr(event, "id", 0),
                inline_message_id=inline_message_id,
                unit_id=unit_id, **kwargs)
            self._event = event
            _finish(self, proxy, unit_id, chat_id, message_id)
            return
        proxy = kwargs.pop("inline_proxy", None)
        event = kwargs.pop("event", None)
        original_init(self, *args, **kwargs)
        self._event = event
        _finish(self, proxy, kwargs.get("unit_id"),
                kwargs.get("chat_id"), kwargs.get("message_id"))

    InlineMessage.__init__ = message_init
    InlineMessage.default_parse_mode = property(
        lambda self: getattr(self, "_default_parse_mode", "html"),
        lambda self, value: setattr(
            self, "_default_parse_mode", value))
    InlineMessage.message_id = property(
        lambda self: self.id,
        lambda self, value: setattr(self, "id", int(value or 0)))

    async def unload(self, *args, **kwargs):
        # Original unload drops the unit, delete removes the
        # message; the shim made unload delete the form.
        await _run_on_unload(
            getattr(self, "unit_id", None)
            or getattr(self, "form_id", None), self,
            getattr(self, "_on_unload", None))
        unit_id = getattr(self, "unit_id", None)
        if unit_id:
            _INLINE._units.pop(unit_id, None)
        return True

    InlineMessage.unload = unload

    def bot_message_init(self, *args, **kwargs):
        # Hikka: BotMessage(chat_id, message_id, inline_proxy,
        # unit_id="")
        if len(args) >= 2 and isinstance(args[0], int) \
                and isinstance(args[1], int) and not any(
                key in kwargs for key in ("text", "collector")):
            chat_id, message_id = args[0], args[1]
            proxy = args[2] if len(args) > 2 \
                else kwargs.pop("inline_proxy", None)
            unit_id = args[3] if len(args) > 3 \
                else kwargs.pop("unit_id", "")
            original_init(self, text=kwargs.pop("text", ""),
                          chat_id=chat_id,
                          message_id=message_id,
                          unit_id=unit_id or None, **kwargs)
            _finish(self, proxy, unit_id or None, chat_id,
                    message_id)
            return
        message_init(self, *args, **kwargs)

    BotMessage.__init__ = bot_message_init
    BotInlineMessage.__init__ = bot_message_init

    def call_init(self, *args, **kwargs):
        # Hikka: InlineCall(call_data, unit_id, inline_proxy,
        # original_call=, inline_message_id=, chat_id=,
        # message_id=, from_user_id=)
        if args and not any(key in kwargs for key in
                            ("text", "collector")) and (
                len(args) > 1 or "unit_id" in kwargs
                or "original_call" in kwargs
                or "inline_proxy" in kwargs):
            data = args[0]
            unit_id = args[1] if len(args) > 1 \
                else kwargs.pop("unit_id", None)
            proxy = args[2] if len(args) > 2 \
                else kwargs.pop("inline_proxy", None)
            original_call = kwargs.pop("original_call", None)
            inline_message_id = kwargs.pop(
                "inline_message_id", None)
            chat_id = kwargs.pop("chat_id", None)
            message_id = kwargs.pop("message_id", None)
            from_user_id = kwargs.pop("from_user_id", None)
            from_user = kwargs.pop("from_user", None)
            original_init(
                self, text="", chat_id=chat_id or 0,
                sender_id=from_user_id
                or getattr(from_user, "id", 0) or 0,
                message_id=message_id or 0, data=data,
                inline_message_id=inline_message_id,
                unit_id=unit_id, **kwargs)
            self.original_call = original_call
            if from_user is not None:
                self.from_user = from_user
            _finish(self, proxy, unit_id, chat_id, message_id)
            self.message = BotMessage(
                chat_id, message_id, proxy, unit_id or "") \
                if chat_id and message_id else None
            return
        message_init(self, *args, **kwargs)
        if self.chat_id and self.id:
            bot_message = BotMessage(
                self.chat_id, self.id, _INLINE,
                self.unit_id or "")
            bot_message.text = self.text
            bot_message.raw_text = self.raw_text
            self.message = bot_message
        else:
            self.message = None

    InlineCall.__init__ = call_init
    BotInlineCall.__init__ = call_init

    async def call_answer(self, text="", *args, **kwargs):
        # Callback answer is a toast (original returns None);
        # buttons must not turn it into an inline article.
        kwargs.pop("buttons", None)
        kwargs.pop("reply_markup", None)
        if isinstance(text, (list, tuple)):
            text = ""
        self._collector.add(
            "callback_answer", text, self.chat_id,
            alert=bool(kwargs.get("alert")
                       or kwargs.get("show_alert")),
            url=kwargs.get("url"),
            cache_time=kwargs.get("cache_time"),
            inline_message_id=self.inline_message_id)
        self._answered = True
        return None

    InlineCall.answer = call_answer
    BotInlineCall.answer = call_answer

    def query_init(self, *args, **kwargs):
        # Hikka: InlineQuery(query_id, query, offset, user_id)
        query_id = kwargs.pop("query_id", None)
        query = kwargs.pop("query", None)
        offset = kwargs.pop("offset", "")
        user_id = kwargs.pop("user_id", None)
        from_user = kwargs.pop("from_user", None)
        inline_query = kwargs.pop("inline_query", None)
        if args and query is None and (
                len(args) > 1 or query_id is not None
                or user_id is not None):
            query_id = args[0] if query_id is None else query_id
            query = args[1] if len(args) > 1 else ""
            if len(args) > 2:
                offset = args[2]
            if len(args) > 3:
                user_id = args[3]
            args = ()
        if query is not None:
            text = str(query)
            parts = text.split(maxsplit=1)
            original_init(
                self, text=text,
                args=parts[1] if len(parts) > 1 else "",
                sender_id=user_id
                or getattr(from_user, "id", 0) or 0, **kwargs)
            self.query = text
        else:
            original_init(self, *args, **kwargs)
            # Original: .query is the full query text, .args the
            # tail after the handler name (dispatch passes both).
            self.query = self.text or self.args or ""
        self.query_id = query_id
        if query_id is not None:
            self.id = query_id
        self.offset = offset or ""
        self.inline_query = inline_query if inline_query \
            is not None else self
        if from_user is not None:
            self.from_user = from_user
        elif user_id:
            self.from_user = _entity_from_ref(user_id)
        _finish(self, None, None, None, None)

    InlineQuery.__init__ = query_init

    async def query_answer(self, results=None, cache_time=300,
                           **kwargs):
        if results is None:
            results = kwargs.get("results") or []
        if isinstance(results, dict):
            results = [results]
        for article in results or []:
            if isinstance(article, dict):
                article = dict(article)
                if not article.get("text") \
                        and article.get("message"):
                    article["text"] = article["message"]
                if not article.get("buttons") \
                        and article.get("reply_markup"):
                    article["buttons"] = article["reply_markup"]
                if not article.get("thumb") \
                        and article.get("thumbnail_url"):
                    article["thumb"] = article["thumbnail_url"]
                self._collector.add(
                    "inline", article.get("text")
                    or article.get("title") or "", self.chat_id,
                    _hh_prepare_buttons(article.get("buttons")),
                    form={"article": _jsonable(article),
                          "cache_time": cache_time})
        return True

    InlineQuery.answer = query_answer

    def _error(code, title):
        async def handler(self):
            return await self.answer(
                [self.builder.article(
                    title=title, text="<b>%s</b>" % title,
                    description=str(code))], cache_time=0)
        return handler

    InlineQuery.e400 = _error(400, "Bad request")
    InlineQuery.e403 = _error(403, "Forbidden")
    InlineQuery.e404 = _error(404, "Not found")
    InlineQuery.e426 = _error(426, "Upgrade required")
    InlineQuery.e500 = _error(500, "Internal error")

    def add_article(self, title="", text=None, description="",
                    thumb=None, reply_markup=None, **kwargs):
        article = {
            "title": title,
            "text": text or kwargs.get("message") or title,
            "message": text or kwargs.get("message") or title,
            "description": description,
            "thumb": thumb or kwargs.get("thumbnail_url"),
            "thumbnail_url": thumb
            or kwargs.get("thumbnail_url"),
            "buttons": reply_markup or kwargs.get("buttons"),
            "reply_markup": reply_markup
            or kwargs.get("buttons"),
            "url": kwargs.get("url"),
        }
        self.append(article)
        return self

    InlineResults.add_article = add_article
    InlineResults.add_photo = add_article
    InlineResults.add_document = add_article

    original_article = _ArticleBuilder.article

    def article(self, title="", text="", description="",
                buttons=None, **kwargs):
        result = original_article(
            self, title=title,
            text=text or kwargs.get("message") or "",
            description=description,
            buttons=buttons if buttons is not None
            else kwargs.get("reply_markup"), **kwargs)
        result["message"] = result.get("text") or title
        result["reply_markup"] = result.get("buttons")
        result["thumbnail_url"] = result.get("thumb") \
            or kwargs.get("thumbnail_url")
        if result.get("thumb") is None:
            result["thumb"] = result["thumbnail_url"]
        return result

    _ArticleBuilder.article = article


def _hh_patch_inline_proxy():
    """_INLINE: bot namespace completeness, _bot/manager,
    init_complete from bot_id too, correct sanitise_text,
    check_inline_security from_user extraction, Hikka-dialect
    flat-button rows + aiogram conversion in form/gallery/list."""
    if getattr(_InlineProxy, "_hh_patched", False):
        return
    _InlineProxy._hh_patched = True

    def bot_getter(self):
        async def edit_message_text(chat_id=None, message_id=None,
                                    text="", **kwargs):
            return await _CLIENT.edit_message(
                chat_id, message_id, text, **kwargs)

        async def edit_message_reply_markup(
                chat_id=None, message_id=None, reply_markup=None,
                **kwargs):
            return await _CLIENT.edit_message(
                chat_id, message_id, kwargs.pop("text", ""),
                buttons=_hh_prepare_buttons(reply_markup),
                **kwargs)

        return types.SimpleNamespace(
            username=self.bot_username, id=self.bot_id,
            send_message=_CLIENT.send_message,
            edit_message=_CLIENT.edit_message,
            edit_message_text=edit_message_text,
            edit_message_reply_markup=edit_message_reply_markup,
            send_rich_message=_CLIENT.send_rich_message,
            edit_rich_message=_CLIENT.edit_rich_message,
            get_rich_message=_CLIENT.get_rich_message,
            send_file=_CLIENT.send_file,
            send_document=_CLIENT.send_file,
            send_photo=_CLIENT.send_file,
            delete_messages=_CLIENT.delete_messages,
            get_me=_CLIENT.get_me)

    _InlineProxy.bot = property(bot_getter)
    _InlineProxy._bot = property(bot_getter)
    _InlineProxy.manager = property(lambda self: self)
    _InlineProxy.init_complete = property(
        lambda self: bool(self.bot_username or self.bot_id
                          or getattr(self, "_init_complete",
                                     False)),
        lambda self, value: setattr(self, "_init_complete",
                                    bool(value)))
    _InlineProxy.sanitise_text = lambda self, text: \
        _hh_sanitise_text(text)
    _InlineProxy.sanitize_text = _InlineProxy.sanitise_text

    async def check_inline_security(self, func, user=None,
                                    **kwargs):
        user_id = None
        if isinstance(user, int):
            user_id = user
        elif user is not None:
            from_user = getattr(user, "from_user", None)
            user_id = getattr(from_user, "id", None) \
                or getattr(user, "sender_id", None) \
                or kwargs.get("user_id")
        event = Event(
            text="", chat_id=kwargs.get("chat_id") or user_id or 0,
            sender_id=user_id or 0,
            outgoing=bool(kwargs.get("outgoing")))
        return await SecurityChecker(_CLIENT, _DB).check(
            func, event)

    _InlineProxy.check_inline_security = check_inline_security

    original_form = _InlineProxy.form
    original_gallery = _InlineProxy.gallery
    original_list = _InlineProxy.list

    async def form(self, *args, **kwargs):
        # Hikka dialect only (text first / reply_markup=): flat
        # button list is one row, aiogram objects convert. MCUB
        # form(chat_id|event, text, buttons=flat) keeps column.
        hikka_style = bool(args and isinstance(args[0], str)) \
            or "reply_markup" in kwargs
        if hikka_style:
            args = list(args)
            if len(args) > 2 and args[2] is not None:
                args[2] = _hh_prepare_buttons(args[2])
            args = tuple(args)
            for key in ("reply_markup", "buttons"):
                if kwargs.get(key) is not None:
                    kwargs[key] = _hh_prepare_buttons(kwargs[key])
        return await original_form(self, *args, **kwargs)

    async def gallery(self, *args, **kwargs):
        if kwargs.get("custom_buttons") is not None:
            kwargs["custom_buttons"] = _hh_prepare_buttons(
                kwargs["custom_buttons"])
        return await original_gallery(self, *args, **kwargs)

    async def list_(self, *args, **kwargs):
        if kwargs.get("custom_buttons") is not None:
            kwargs["custom_buttons"] = _hh_prepare_buttons(
                kwargs["custom_buttons"])
        return await original_list(self, *args, **kwargs)

    _InlineProxy.form = form
    _InlineProxy.gallery = gallery
    _InlineProxy.list = list_


class _LiveSecurityList(list):
    """Module-level security.groups/all_users/sudo_users/
    support_users: computed on every read (a boot-time snapshot
    would be empty/stale)."""

    def __init__(self, getter):
        super().__init__()
        self._getter = getter

    def _items(self):
        try:
            return list(self._getter())
        except Exception:
            return []

    def __iter__(self):
        return iter(self._items())

    def __len__(self):
        return len(self._items())

    def __getitem__(self, index):
        return self._items()[index]

    def __contains__(self, item):
        return item in self._items()

    def __bool__(self):
        return bool(self._items())

    def __repr__(self):
        return repr(self._items())

    def __eq__(self, other):
        return self._items() == list(other)


def _hh_security_module_attrs():
    def checker():
        return SecurityChecker(_CLIENT, _DB)

    async def check(func, event):
        return await checker().check(func, event)

    return {
        "SecurityGroup": _HikkaSecurityGroup,
        "groups": _LiveSecurityList(lambda: checker().groups),
        "all_users": _LiveSecurityList(
            lambda: checker().all_users),
        "sudo_users": _LiveSecurityList(lambda: checker().sudo),
        "support_users": _LiveSecurityList(
            lambda: checker().support),
        "owner_id": _LiveSecurityList(
            lambda: [checker().owner] if checker().owner
            else []),
        "clear_cache": lambda: checker().clear_cache(),
        "get_flags": lambda user_id: checker().get_flags(user_id),
        "check": check,
    }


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


# ---------------------------------------------------------------------------
# Shared patch + per-top registration
# ---------------------------------------------------------------------------

_HH_KNOWN_SUBMODULES = frozenset(
    "loader utils security validators types inline inline.types "
    "inline.utils inline.core inline.form inline.gallery "
    "inline.list inline.query_gallery inline.events "
    "inline.bot_pm inline.token_obtainment geek compat "
    "compat.geek compat.dragon compat.pyroproxy "
    "translations strings main version libraries log _internal "
    "_local_storage tl_cache web web.core web.debugger client "
    "database pointers".split())


def _hh_patch_stub_finder():
    """Unknown hikka.*/heroku.* -> ImportError (audit 10 P0-4:
    the stub finder masked missing submodules as working
    classes). Known tree + libraries.<uuid> still resolve."""
    finder_cls = globals().get("_StubFinder")
    if finder_cls is None or getattr(finder_cls, "_hh_patched",
                                     False):
        return
    finder_cls._hh_patched = True
    original = finder_cls.find_spec

    def find_spec(self, fullname, path=None, target=None):
        for top in ("hikka.", "heroku."):
            if fullname.startswith(top):
                rest = fullname[len(top):]
                if rest in _HH_KNOWN_SUBMODULES \
                        or rest.startswith("libraries."):
                    return original(self, fullname, path, target)
                return None
        return original(self, fullname, path, target)

    finder_cls.find_spec = find_spec
    # Relative imports resolve to rcub_modules.*: allow the
    # Hikka/Heroku-only submodules there too.
    known = getattr(finder_cls, "_ELYS_KNOWN", frozenset())
    finder_cls._ELYS_KNOWN = known | _HH_KNOWN_SUBMODULES


def _hh_patch_shared(shared):
    if shared.get("_hh_patched"):
        return
    shared["_hh_patched"] = True
    _hh_patch_validator_base()
    _hh_patch_validator_docs()
    _hh_patch_exceptions()
    _hh_patch_infinite_loop()
    _hh_patch_database()
    _hh_patch_inline_types()
    _hh_patch_inline_proxy()
    _hh_patch_main_translations()
    # SecurityChecker.groups resolves SecurityGroup from shim
    # globals at call time: point it at the NamedTuple facade.
    globals()["SecurityGroup"] = _HikkaSecurityGroup
    _hh_patch_utils_attrs()
    _hh_patch_module_class(HikkaModule)
    _hh_patch_module_class(Library)
    _hh_patch_strings()
    _hh_patch_build_strings()
    _hh_patch_allmodules(_AllModules)
    proxy_cls = globals().get("_ModuleAllModulesProxy")
    if proxy_cls is not None:
        _hh_patch_allmodules(proxy_cls, restrict_aliases=True)
    _hh_patch_stub_finder()
    # The elys compat re-registers rcub_modules.inline.utils
    # (relative imports) with its own process_buttons=dict-form;
    # restore the dual-shape Hikka one there so relative
    # `from ..inline.utils import process_buttons` works for
    # both dialects.
    if not getattr(_make_module, "_hh_wrapped", False):
        original_make = _make_module

        def make_module(name, *args, **kwargs):
            module = original_make(name, *args, **kwargs)
            if name.endswith("._internal"):
                # elys re-registers rcub_modules._internal after
                # hikka; relative `from .._internal import
                # redact/private_write/...` must keep working.
                for _key, _value in (
                        ("redact", _hh_redact),
                        ("register_secret", _hh_register_secret),
                        ("register_secrets", _hh_register_secrets),
                        ("private_write", _hh_private_write),
                        ("validate_url", _hh_validate_url),
                        ("fetch_text", _hh_fetch_text),
                        ("die", _hh_die),
                        ("get_startup_callback",
                         _hh_get_startup_callback),
                        ("print_banner", _hh_print_banner),
                        ("fw_protect", _hh_fw_protect),
                        ("restart", _hh_restart)):
                    if not hasattr(module, _key):
                        setattr(module, _key, _value)
            if name == "rcub_modules":
                _log_mod = sys.modules.get("rcub_modules.log")
                if _log_mod is not None:
                    module.log = _log_mod
            if name.endswith(".log") or name == "rcub_modules.log":
                # elys re-registers rcub_modules.log after hikka;
                # relative `from ..log import HerokuException`
                # must keep working for every dialect.
                if not hasattr(module, "HerokuException"):
                    module.HerokuException = HerokuException
                if not hasattr(module, "HikkaException"):
                    module.HikkaException = HikkaException
                _parent = sys.modules.get(
                    name.rpartition(".")[0])
                if _parent is not None:
                    _parent.log = module
            if name in ("rcub_modules.inline.utils",
                        "elys.inline.utils"):
                module.process_buttons = _hh_process_buttons
                module.generate_markup = _hh_generate_markup
                module.InlineMarkupBuilder = \
                    _InlineMarkupBuilder
                module.VALID_BUTTON_STYLES = {
                    "danger", "primary", "success"}
                module.sanitise_text = _hh_sanitise_text
                module.sanitize_text = _hh_sanitise_text
            return module

        make_module._hh_wrapped = True
        globals()["_make_module"] = make_module
    validators.RegExp = _HikkaRegExp
    validators.Series = _HikkaSeries
    validators.EntityLike = _HikkaEntityLike
    validators.Boolean = _HikkaBoolean
    validators.String = _HikkaString
    validators.MultiChoice = _HikkaMultiChoice
    validators.Hidden = _HikkaHidden
    validators.TelegramID = _HikkaTelegramID
    globals()["EntityLike"] = _HikkaEntityLike
    globals()["Boolean"] = _HikkaBoolean
    globals()["String"] = _HikkaString
    globals()["MultiChoice"] = _HikkaMultiChoice
    globals()["Hidden"] = _HikkaHidden
    globals()["TelegramID"] = _HikkaTelegramID
    # _register_top_package hardcodes the global RegExp into
    # every <top>.validators module; point it at the facade so
    # hikka/heroku/rcub_modules all get the Hikka signature.
    globals()["RegExp"] = _HikkaRegExp
    globals()["Series"] = _HikkaSeries

    loader_attrs, security_attrs, types_attrs = shared["_attrs"]
    loader_attrs.update({
        "ModuleConfig": _HikkaModuleConfig,
        "LibraryConfig": _HikkaLibraryConfig,
        "ConfigValue": _HikkaConfigValue,
        "SafeAllModulesProxy": SafeAllModulesProxy,
        "SafeClientProxy": SafeClientProxy,
        "SafeDatabaseProxy": SafeDatabaseProxy,
        "SafeInlineProxy": SafeInlineProxy,
        "Placeholder": _HikkaPlaceholder,
        "HerokuReplyMarkup": HerokuReplyMarkup,
        "get_module_hash": _hh_get_module_hash,
        "set_session_access_hashes": _hh_set_session_access_hashes,
        "command": _hh_wrap_decorator(hikka_command, "command"),
        "inline_handler": _hh_wrap_decorator(
            hikka_inline_handler, "inline_handler"),
        "callback_handler": _hh_wrap_decorator(
            hikka_callback_handler, "callback_handler"),
        "debug_method": _hh_wrap_decorator(
            hikka_debug_method, "debug_method"),
        "watcher": _hh_wrap_watcher(hikka_watcher),
        "placeholder": _hh_placeholder,
        # Upstream loader.__all__ surface that was missing:
        "Database": Database,
        "InlineManager": _InlineProxy,
        "SecurityGroup": _HikkaSecurityGroup,
        "InlineResults": InlineResults,
        "CacheRecordEntity": CacheRecordEntity,
        "CacheRecordPerms": CacheRecordPerms,
        "CacheRecordFullChannel": CacheRecordFullChannel,
        "CacheRecordFullUser": CacheRecordFullUser,
        "IMPORT_PIP_ALIASES": {
            "sklearn": "scikit-learn", "pil": "Pillow",
            "herokutl": "Heroku-TL-New",
            "markdown_it": "markdown-it-py"},
        "USER_INSTALL": "PIP_TARGET" not in os.environ
        and "VIRTUAL_ENV" not in os.environ,
        "VALID_APT_PACKAGES": re.compile(
            r"^\s*# ?(?:packages:|scope: apt)(?: ?)"
            r"((?:\S+ )*(?:\S+))\s*$", re.MULTILINE),
        "stop_placeholder": _hh_stop_placeholder,
        "JSONSerializable": _HH_TYPING["JSONSerializable"],
        "ListLike": _HH_TYPING["ListLike"],
        "Command": _HH_TYPING["Command"],
        # 2.4.26 audit additions.
        "HikkaReplyMarkup": HerokuReplyMarkup,
        "DragonModule": DragonModule,
        "InlineDownError": InlineDownError,
        "translatable_docstring": _hh_translatable_docstring,
        "en_keys": _HH_EN_KEYS,
        "ru_keys": _HH_RU_KEYS,
        "logger": _HikkaLogger("loader"),
        "MODULES_LANGPACKS_DIR": os.path.join(
            os.path.dirname(os.path.abspath(_DB_PATH)),
            "langpacks"),
        "MODULES_LANGPACKS_PATH": os.path.join(
            os.path.dirname(os.path.abspath(_DB_PATH)),
            "langpacks"),
    })
    security_attrs.update(_hh_security_module_attrs())
    security_attrs.setdefault("logger", _HikkaLogger("security"))
    for name in ("OWNER", "SUDO", "SUPPORT", "GROUP_OWNER",
                 "GROUP_ADMIN", "GROUP_MEMBER", "PM", "EVERYONE",
                 "ALL", "BITMAP", "DEFAULT_PERMISSIONS",
                 "PUBLIC_PERMISSIONS", "GROUP_ADMIN_ANY",
                 "GROUP_ADMIN_ADD_ADMINS",
                 "GROUP_ADMIN_CHANGE_INFO",
                 "GROUP_ADMIN_BAN_USERS",
                 "GROUP_ADMIN_DELETE_MESSAGES",
                 "GROUP_ADMIN_PIN_MESSAGES",
                 "GROUP_ADMIN_INVITE_USERS"):
        if name in security_attrs:
            loader_attrs[name] = security_attrs[name]
    types_attrs.update({
        "ModuleConfig": _HikkaModuleConfig,
        "LibraryConfig": _HikkaLibraryConfig,
        "ConfigValue": _HikkaConfigValue,
        "SafeAllModulesProxy": SafeAllModulesProxy,
        "SafeClientProxy": SafeClientProxy,
        "SafeDatabaseProxy": SafeDatabaseProxy,
        "SafeInlineProxy": SafeInlineProxy,
        "InlineProxy": SafeInlineProxy,
        "DbProxy": SafeDatabaseProxy,
        "HerokuReplyMarkup": HerokuReplyMarkup,
        "CacheRecord": CacheRecordEntity,
        "CacheRecordEntity": CacheRecordEntity,
        "CacheRecordPerms": CacheRecordPerms,
        "CacheRecordFullChannel": CacheRecordFullChannel,
        "CacheRecordFullUser": CacheRecordFullUser,
        "InlineResults": InlineResults,
        "SecurityGroup": _HikkaSecurityGroup,
        "JSONSerializable": _HH_TYPING["JSONSerializable"],
        "ListLike": _HH_TYPING["ListLike"],
        "Command": _HH_TYPING["Command"],
        "Database": Database,
        "Strings": _HikkaStrings,
        "HikkaReplyMarkup": HerokuReplyMarkup,
        "DragonModule": DragonModule,
        "InlineDownError": InlineDownError,
        "logger": _HikkaLogger("types"),
    })
    # validators surface additions (heroku/hikka validators.py).
    validators.ALLOWED_EMOJIS = set()
    validators.ConfigAllowedTypes = (tuple, list, str, int,
                                     bool, type(None))
    validators.LocalizedText = _LocalizedText
    validators.logger = _HikkaLogger("validators")


def _hh_inline_utils_attrs():
    return {
        "generate_markup": _hh_generate_markup,
        "process_buttons": _hh_process_buttons,
        "InlineMarkupBuilder": _InlineMarkupBuilder,
        "sanitise_text": _hh_sanitise_text,
        "sanitize_text": _hh_sanitise_text,
        "build_pagination": _INLINE.build_pagination,
        "check_inline_security": _INLINE.check_inline_security,
        "InlineUnit": InlineUnit,
        "VALID_BUTTON_STYLES": {"danger", "primary", "success"},
        "Utils": _InlineUtilsUnit,
        "HerokuReplyMarkup": HerokuReplyMarkup,
        "HikkaReplyMarkup": HerokuReplyMarkup,
        "TG_EMOJI_RE": re.compile(
            r"<emoji document_id=\d+>.*?</emoji>", re.DOTALL),
        "logger": _HikkaLogger("inline.utils"),
    }


class _DragonCompatRemoved(types.ModuleType):
    """hikka.compat.dragon after Dragon compat removal: import
    works (upstream tree), touching anything raises ImportError
    saying why, instead of a fake pyrogram surface."""

    def __getattr__(self, name):
        if name.startswith("_"):
            raise AttributeError(name)
        raise ImportError(
            "Dragon-Userbot compat was removed from RCUB: "
            "pyrogram modules no longer load (%s.%s)"
            % (self.__name__, name))


def _hh_register_extra_submodules(top, shared):
    """Honest submodules for one top (also mirrored under
    rcub_modules for relative imports)."""
    for prefix in (top, "rcub_modules"):
        if prefix == "rcub_modules" and top != "hikka":
            continue
        _make_module(prefix + ".libraries", package=True)
        _make_module(
            prefix + ".log",
            HerokuException=HerokuException,
            HikkaException=HikkaException,
            TelegramLogsHandler=_TelegramLogsHandler,
            getlines=_hh_log_getlines,
            override_text=_hh_log_override_text,
            init=_hh_log_init,
            old=_hh_log_getlines,
            COMMON_ERRORS=(),
            INTERNET_ERRORS=(),
            logger=_HikkaLogger(top))
        _make_module(prefix + ".strings", Strings=_HikkaStrings)
        _make_module(prefix + ".compat", package=True)
        _make_module(prefix + ".compat.geek",
                     compat=_hh_geek_compat)
        _make_module(prefix + ".geek", compat=_hh_geek_compat)
        _make_module(prefix + ".inline.utils",
                     **_hh_inline_utils_attrs())
        _make_module(
            prefix + ".inline.core",
            InlineManager=_InlineProxy,
            BotUpdateType=globals().get("BotUpdateType"),
            InlineMessage=InlineMessage, InlineCall=InlineCall,
            BotMessage=BotMessage,
            BotInlineCall=BotInlineCall,
            BotInlineMessage=BotInlineMessage,
            InlineQuery=InlineQuery, InlineUnit=InlineUnit,
            InlineResults=InlineResults)
        _make_module(
            prefix + ".database", Database=Database,
            PointerList=PointerList, PointerDict=PointerDict,
            NoAssetsChannel=NoAssetsChannel,
            NoContentChannel=NoContentChannel,
            BaseSerializingMiddlewareDict=
            _BaseSerializingMiddlewareDict,
            BaseSerializingMiddlewareList=
            _BaseSerializingMiddlewareList,
            NamedTupleMiddlewareDict=_NamedTupleMiddlewareDict,
            NamedTupleMiddlewareList=_NamedTupleMiddlewareList,
            NestedPointerDict=_NestedPointerDict,
            NestedPointerList=_NestedPointerList,
            logger=_HikkaLogger("database"))
        _make_module(
            prefix + ".pointers",
            PointerList=PointerList, PointerDict=PointerDict,
            BaseSerializingMiddlewareDict=
            _BaseSerializingMiddlewareDict,
            BaseSerializingMiddlewareList=
            _BaseSerializingMiddlewareList,
            NamedTupleMiddlewareDict=_NamedTupleMiddlewareDict,
            NamedTupleMiddlewareList=_NamedTupleMiddlewareList,
            NestedPointerDict=_NestedPointerDict,
            NestedPointerList=_NestedPointerList)
        _make_module(prefix + ".client",
                     CustomTelegramClient=SafeClientProxy,
                     TelegramClient=SafeClientProxy)
        _make_module(
            prefix + "._internal", package=True,
            fw_protect=_hh_fw_protect, restart=_hh_restart,
            redact=_hh_redact,
            register_secret=_hh_register_secret,
            register_secrets=_hh_register_secrets,
            private_write=_hh_private_write,
            validate_url=_hh_validate_url,
            fetch_text=_hh_fetch_text,
            die=_hh_die,
            get_startup_callback=_hh_get_startup_callback,
            print_banner=_hh_print_banner)
        _make_module(
            prefix + "._local_storage", package=True,
            RemoteStorage=_HikkaRemoteStorage,
            LocalStorage=_HikkaLocalStorage,
            MAX_FILESIZE=_HikkaLocalStorage.MAX_FILESIZE,
            MAX_TOTALSIZE=_HikkaLocalStorage.MAX_TOTALSIZE,
            logger=_HikkaLogger("_local_storage"))
        _make_module(prefix + ".tl_cache", package=True,
                     CustomTelegramClient=SafeClientProxy)
        _make_module(prefix + ".web", package=True,
                     Web=_HikkaWeb)
        _make_module(prefix + ".web.core", Web=_HikkaWeb)
        _make_module(prefix + ".web.debugger",
                     WebDebugger=_WebDebugger)
        # Dragon-Userbot compat was removed from RCUB: keep the
        # upstream module path importable, but any attribute
        # access fails honestly instead of faking a pyrogram
        # surface that is not there.
        _dragon_mod = _DragonCompatRemoved(prefix + ".compat.dragon")
        _dragon_mod.__file__ = "<rcub_sidecar %s>" % _dragon_mod.__name__
        _dragon_mod.__package__ = prefix + ".compat"
        sys.modules[_dragon_mod.__name__] = _dragon_mod
        _compat_pkg = sys.modules.get(prefix + ".compat")
        if _compat_pkg is not None:
            _compat_pkg.dragon = _dragon_mod
        _make_module(prefix + ".compat.pyroproxy",
                     PyroProxyClient=_PyroProxyClient)
        _make_module(prefix + ".inline.form",
                     Form=_InlineFormUnit, InlineUnit=InlineUnit,
                     logger=_HikkaLogger("inline.form"))
        _make_module(prefix + ".inline.gallery",
                     Gallery=_InlineGalleryUnit,
                     InlineUnit=InlineUnit,
                     logger=_HikkaLogger("inline.gallery"))
        _make_module(prefix + ".inline.list",
                     List=_InlineListUnit, InlineUnit=InlineUnit,
                     logger=_HikkaLogger("inline.list"))
        _make_module(prefix + ".inline.query_gallery",
                     QueryGallery=_InlineQueryGalleryUnit,
                     InlineUnit=InlineUnit,
                     logger=_HikkaLogger("inline.query_gallery"))
        _make_module(prefix + ".inline.events",
                     Events=_InlineEventsUnit,
                     InlineUnit=InlineUnit,
                     logger=_HikkaLogger("inline.events"))
        _make_module(prefix + ".inline.bot_pm",
                     BotPM=_InlineBotPMUnit,
                     InlineUnit=InlineUnit,
                     logger=_HikkaLogger("inline.bot_pm"))
        _make_module(
            prefix + ".inline.token_obtainment",
            TokenObtainment=_InlineTokenObtainmentUnit,
            InlineUnit=InlineUnit,
            logger=_HikkaLogger("inline.token_obtainment"))
        version_mod = sys.modules.get(prefix + ".version")
        if version_mod is not None:
            if not hasattr(version_mod, "NO_GIT"):
                version_mod.NO_GIT = True
            if not hasattr(version_mod, "check_branch"):
                async def _check_branch(*args, **kwargs):
                    return None
                version_mod.check_branch = _check_branch
        inline_types = sys.modules.get(prefix + ".inline.types")
        if inline_types is not None:
            inline_types.HerokuReplyMarkup = HerokuReplyMarkup
            inline_types.HikkaReplyMarkup = HerokuReplyMarkup
        main_mod = sys.modules.get(prefix + ".main")
        if main_mod is None:
            main_mod = _make_module(prefix + ".main",
                                    **_main_attrs(prefix))
        # _main_attrs wrapper already carries heroku/hikka/ready;
        # keep the same state object across tops.
        state = getattr(main_mod, "heroku", None)
        if state is not None:
            main_mod.hikka = state
            main_mod.ready = state.ready
    package = sys.modules.get(top)
    if package is not None:
        package.__version__ = _VERSION_TUPLE
        for child in ("libraries", "log", "strings", "compat",
                      "geek", "database", "pointers", "client",
                      "_internal", "_local_storage", "tl_cache",
                      "web"):
            setattr(package, child,
                    sys.modules.get("%s.%s" % (top, child)))
    inline_mod = sys.modules.get(top + ".inline")
    if inline_mod is not None:
        inline_mod.utils = sys.modules.get(top + ".inline.utils")
        inline_mod.core = sys.modules.get(top + ".inline.core")
        inline_mod.types = sys.modules.get(top + ".inline.types")
        for child in ("form", "gallery", "list", "query_gallery",
                      "events", "bot_pm", "token_obtainment"):
            setattr(inline_mod, child,
                    sys.modules.get("%s.inline.%s" % (top, child)))
        compat_mod = sys.modules.get(top + ".compat")
        if compat_mod is not None:
            compat_mod.dragon = sys.modules.get(
                top + ".compat.dragon")
            compat_mod.pyroproxy = sys.modules.get(
                top + ".compat.pyroproxy")
    loader_mod = sys.modules.get(top + ".loader")
    if loader_mod is not None:
        # loader.main/inline/translations/validators are real
        # module objects upstream, not namespaces.
        for child in ("main", "inline", "translations",
                      "validators"):
            module = sys.modules.get("%s.%s" % (top, child))
            if module is not None:
                setattr(loader_mod, child, module)
        # Later tops (rcub_modules relative imports) inherit
        # these through shared loader_attrs.
        loader_attrs = shared["_attrs"][0]
        for child in ("main", "inline", "translations",
                      "validators"):
            module = sys.modules.get("%s.%s" % (top, child))
            if module is not None:
                loader_attrs[child] = module


def _hh_alias_ftg():
    """ftg/tgcalls -> herokutl (original fake_package aliases)."""
    for alias in ("ftg", "tgcalls"):
        if alias in sys.modules:
            continue
        target = sys.modules.get("herokutl")
        if target is not None:
            sys.modules[alias] = target
        for name, module in list(sys.modules.items()):
            if name.startswith("herokutl."):
                sys.modules.setdefault(
                    alias + name[len("herokutl"):], module)


def register_hikka_compat(shared):
    _hh_patch_shared(shared)
    _register_top_package("hikka", shared)
    _hh_register_extra_submodules("hikka", shared)
    _hh_finish_surface("hikka")
    _hh_finish_surface("rcub_modules")
    _hh_alias_ftg()


# ---------------------------------------------------------------------------
# Completion pass: module-level names upstream core/public modules
# import that only existed on facade classes or not at all.
# validators.ALLOWED_EMOJIS/ConfigAllowedTypes/LocalizedText were
# set on the `validators` facade class, but upstream they live on
# the validators *module* (`from ..validators import ...`), so the
# import failed. Same class of gap for types.wrap/syncwrap,
# utils.parser, translations.yaml, log.rotating_handler,
# main.raise_auth/run_config, tl_cache.hashable/logger,
# inline.form.Placeholder/VERIFICATION_EMOJIES,
# inline.gallery.ListGalleryHelper, inline.core/types.logger and
# compat.pyroproxy.PROXY/PYRO_ERRORS/REVERSED_PROXY/logger.
# ---------------------------------------------------------------------------

class _FormPlaceholder:
    """inline.form.Placeholder marker (upstream empty class)."""


_VERIFICATION_EMOJIES = list(
    "👨‍🏫👩‍🏫👨‍🎤🧑‍🎤👩‍🎤👨‍🎓👩‍🎓👩‍🍳👩‍🌾👩‍⚕️🕵️‍♀️💂‍♀️👷‍♂️👮‍♂️👴🧑‍🦳👩‍🦳👱‍♀️👩‍🦰👨‍🦱👩‍⚖️🧙‍♂️🧝‍♀️🧛‍♀️"
    "🎅🧚‍♂️🙆‍♀️🙍‍♂️👩‍👦🧶🪢🪡🧵🩲👖👕👚🦺👗👙🩱👘🥻🩴🥿🧦🥾👟👞"
    "👢👡👠🪖👑💍👝👛👜💼🌂🥽🕶👓🧳🎒🐶🐱🐭🐹🐰🦊🐻🐷🐮"
    "🦁🐯🐨🐻‍❄️🐼🐽🐸🐵🙈🙉🙊🐒🦆🐥🐣🐤🐦🐧🐔🦅🦉🦇🐺🐗🐴"
    "🦄🐜🐞🐌🦋🐛🪱🐝🪰🪲🪳🦟🦗🕷🕸🐙🦕🦖🦎🐍🐢🦂🦑🦐🦞"
    "🦀🐡🐠🐟🐅🐊🦭🦈🐋🐳🐬🐆🦓🦍🦧🦣🐘🦛🐃🦬🦘🦒🐫🐪🦏"
    "🐂🐄🐎🐖🐏🐑🦙🐈🐕‍🦺🦮🐩🐕🦌🐐🐈‍⬛🪶🐓🦃🦤🦚🦜🦡🦨🦝🐇"
    "🕊🦩🦢🦫🦦🦥🐁🐀🐿🦔🌳🌲🌵🐲🐉🐾🎋🍂🍁🍄🐚🌾🪨💐🌷"
    "🥀🌺🌸🌻🌞🌜🌘🌗🌎🪐💫⭐️✨⚡️☄️💥☀️🌪🔥🌈🌤⛅️❄️⛄️🌊"
    "☂️🍏🍎🍐🍊🍋🍌🍉🥭🍑🍒🍈🫐🍓🍇🍍🥥🥝🍅🥑🥦🧔‍♂️"
)


class _ListGalleryHelper:
    """inline.gallery.ListGalleryHelper: cyclic list callable."""

    def __init__(self, lst):
        self.lst = lst
        self._current_index = -1

    def __call__(self):
        self._current_index += 1
        return self.lst[self._current_index % len(self.lst)]

    def by_index(self, index):
        return self.lst[index % len(self.lst)]


async def _hh_types_wrap(func):
    """types.wrap: await func(), suppress any exception -> None."""
    try:
        return await func()
    except Exception:
        return None


def _hh_types_syncwrap(func):
    """types.syncwrap: call func(), suppress any exception."""
    try:
        return func()
    except Exception:
        return None


def _hh_hashable(value):
    try:
        hash(value)
    except TypeError:
        return False
    return True


def _hh_raise_auth():
    """main.raise_auth: upstream raises InteractiveAuthRequired."""
    raise _InteractiveAuthRequired()


def _hh_run_config():
    """main.run_config: configurator is Rust-owned in RCUB."""
    raise NotImplementedError(
        "main.run_config: the configurator is owned by the RCUB "
        "kernel; edit config.json / use the web panel instead")


def _hh_allowed_emojis():
    """validators.ALLOWED_EMOJIS: upstream builds it from the
    emoji unicode dict; approximate with the verification set
    plus common emoji ranges present in module configs. The
    Emoji validator itself does not consult this set in RCUB."""
    return set(_VERIFICATION_EMOJIES)


def _hh_finish_surface(prefix):
    """Attach the completion-pass names to one registered top
    (hikka / rcub_modules; heroku aliases the same objects)."""
    def _set(mod_name, **attrs):
        mod = sys.modules.get(mod_name)
        if mod is None:
            return
        for key, value in attrs.items():
            if not hasattr(mod, key):
                setattr(mod, key, value)

    _set(prefix + ".validators",
         ALLOWED_EMOJIS=_hh_allowed_emojis(),
         ConfigAllowedTypes=(tuple, list, str, int, bool,
                             type(None)),
         LocalizedText=_LocalizedText,
         logger=_HikkaLogger("validators"))
    _set(prefix + ".types", wrap=_hh_types_wrap,
         syncwrap=_hh_types_syncwrap,
         logger=_HikkaLogger("types"))
    _set(prefix + ".utils", parser="html",
         logger=_HikkaLogger("utils"))
    # translations.yaml upstream is the yaml module re-export.
    try:
        import yaml as _yaml
    except Exception:
        _yaml = None
    if _yaml is not None:
        _set(prefix + ".translations", yaml=_yaml)
    _set(prefix + ".log", rotating_handler=None)
    _set(prefix + ".main", raise_auth=_hh_raise_auth,
         run_config=_hh_run_config)
    _set(prefix + ".tl_cache", hashable=_hh_hashable,
         logger=_HikkaLogger("tl_cache"))
    _set(prefix + ".inline.form", Placeholder=_FormPlaceholder,
         VERIFICATION_EMOJIES=list(_VERIFICATION_EMOJIES))
    _set(prefix + ".inline.gallery",
         ListGalleryHelper=_ListGalleryHelper)
    _set(prefix + ".inline.core", logger=_HikkaLogger("inline.core"))
    _set(prefix + ".inline.types",
         logger=_HikkaLogger("inline.types"))
    # pyroproxy maps are empty: RCUB has no pyrogram raw layer
    # (Dragon compat removed); PyroProxyClient stays the honest
    # entry point and raises on use.
    _set(prefix + ".compat.pyroproxy", PROXY={}, REVERSED_PROXY={},
         PYRO_ERRORS={}, logger=_HikkaLogger("compat.pyroproxy"))
