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

_HH_UNSET = object()


class _HikkaConfigValue(ConfigValue):
    """ConfigValue(option, default, doc, validator=...): the
    default is validated at construction (original raises on a
    bad default immediately instead of at first save).
    value=/folder= (Heroku form) are honored instead of being
    silently swallowed by **kw: value is the initial value
    (explicit None included), folder is the category name."""

    def __init__(self, *args, **kwargs):
        value = kwargs.pop("value", _HH_UNSET)
        self.folder = kwargs.pop("folder", None)
        super().__init__(*args, **kwargs)
        validator = kwargs.get("validator")
        if validator is None and len(args) > 3:
            validator = args[3]
        if validator is not None and self._default is not None \
                and not callable(self._default):
            self._default = validator.validate(self._default)
        if value is not _HH_UNSET:
            self.set_value(value)


class _HikkaModuleConfig(ModuleConfig):
    """Hikka ModuleConfig: missing key reads as None, get()
    returns default for a None value, plus the original method
    surface. Writing an unknown key still raises KeyError."""

    def __init__(self, *items, **kwargs):
        # Category bookkeeping for get_category/grouped_options:
        # ConfigCategory items and folder= on values name the
        # group each option belongs to.
        self._hh_categories = {}
        self._hh_option_categories = {}
        for item in items:
            if isinstance(item, ConfigCategory):
                self._hh_categories[item.name] = item
                for child in item.items or []:
                    key = getattr(child, "key", None)
                    if key:
                        self._hh_option_categories[key] = item.name
            elif isinstance(item, ConfigValue):
                folder = getattr(item, "folder", None)
                if folder:
                    self._hh_option_categories[item.key] = folder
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
        # Explicit None is a real value, not "missing": only an
        # unknown key falls back to default.
        if key not in self._values:
            return default
        return self._values[key].get_value()

    def get_category(self, key):
        name = self._hh_option_categories.get(key)
        return self._hh_categories.get(name) if name else None

    def grouped_options(self):
        import collections
        result = collections.OrderedDict()
        for option in self._values:
            category = self._hh_option_categories.get(option)
            result.setdefault(category, []).append(option)
        return result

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


