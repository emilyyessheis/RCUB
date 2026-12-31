def _heroku_finish_surface():
    internal = _heroku_clone("heroku._internal")
    if internal is not None:
        internal.client_id_ctx = _HEROKU_CLIENT_ID_CTX
        internal.get_client_id = _heroku_get_client_id
        internal.set_client_id = _heroku_set_client_id
        internal.resolve_client_id = _heroku_resolve_client_id
        internal.client_id_override = _heroku_client_id_override
        internal.client_id_scope = _heroku_client_id_scope
        internal.tag_client_id = _heroku_tag_client_id
        internal.normalize_rich_html = _heroku_normalize_rich_html
        internal.auth_for_url = _heroku_auth_for_url
        internal.RedactingFormatter = _HerokuRedactingFormatter
        internal.PrivateRotatingFileHandler = \
            _HerokuPrivateRotatingFileHandler
        internal.install_task_tracking = \
            _heroku_install_task_tracking
        internal.get_branch_name = _heroku_get_branch_name
        for _name in ("check_commit_ancestor", "reset_to_master",
                      "restore_worktree"):
            setattr(internal, _name, _heroku_git_honest(_name))
    filters_mod = sys.modules.get("heroku._event_filters")
    if filters_mod is not None:
        filters_mod.find_failed_tag = _heroku_find_failed_tag
    # inline.tl was honest-missing; register the real surface.
    _make_module("heroku.inline.tl",
                 TelethonBot=_HerokuTelethonBot,
                 make_button=_heroku_make_button,
                 web_document=_heroku_web_document,
                 logger=globals().get("_HikkaLogger", lambda n: None)(
                     "inline.tl"))
    # loader stays the SAME object as hikka.loader (identity
    # parity); native/patched_import are heroku upstream names
    # added to the shared module.
    loader_mod = sys.modules.get("heroku.loader")
    if loader_mod is not None and not hasattr(
            loader_mod, "patched_import"):
        import builtins as _builtins
        _native = _builtins.__import__

        def _patched_import(name, *args, **kwargs):
            if name.startswith("hikkatl"):
                name = "herokutl" + name[len("hikkatl"):]
            elif name.startswith("hikka."):
                name = "heroku" + name[len("hikka"):]
            elif name == "hikka":
                name = "heroku"
            return _native(name, *args, **kwargs)

        loader_mod.native_import = _native
        loader_mod.patched_import = _patched_import
    main_mod = _heroku_clone("heroku.main")
    if main_mod is not None:
        if not hasattr(main_mod, "SESSION_LOST_ERRORS"):
            main_mod.SESSION_LOST_ERRORS = ()
        if not hasattr(main_mod, "generate_random_system_version"):
            def _gen_sys_version():
                return "%d.%d.%d.%d" % (
                    random.randint(6, 11), random.randint(0, 3),
                    random.randint(0, 9), random.randint(1000, 9999))
            main_mod.generate_random_system_version = _gen_sys_version
        if not hasattr(main_mod, "raise_auth"):
            def _raise_auth():
                raise _InteractiveAuthRequired()
            main_mod.raise_auth = _raise_auth
        if not hasattr(main_mod, "run_config"):
            def _run_config():
                raise NotImplementedError(
                    "heroku.main.run_config: configurator is "
                    "owned by the RCUB kernel")
            main_mod.run_config = _run_config
    log_mod = _heroku_clone("heroku.log")
    if log_mod is not None:
        if not hasattr(log_mod, "rotating_handler"):
            log_mod.rotating_handler = None
        if not hasattr(log_mod, "check_branch"):
            async def _check_branch(*args, **kwargs):
                return None
            log_mod.check_branch = _check_branch
    tl_mod = _heroku_clone("heroku.tl_cache")
    if tl_mod is not None:
        if not hasattr(tl_mod, "hashable"):
            tl_mod.hashable = globals().get("_hh_hashable")
        if not hasattr(tl_mod, "logger"):
            tl_mod.logger = globals().get(
                "_HikkaLogger", lambda n: None)("tl_cache")
        if not hasattr(tl_mod, "HerokuMessagePacker"):
            tl_mod.HerokuMessagePacker = globals().get(
                "SafeClientProxy")
    # utils submodule specifics on top of the shared surface.
    def _sub(name, **attrs):
        mod = sys.modules.get("heroku.utils." + name)
        if mod is None:
            return
        for key, value in attrs.items():
            if not hasattr(mod, key):
                setattr(mod, key, value)
        if not hasattr(mod, "parser"):
            mod.parser = "html"

    _sub("args", normalize_prefixes=_heroku_normalize_prefixes,
         format_prefixes=_heroku_format_prefixes,
         match_prefix=_heroku_match_prefix,
         user_prefixes=_heroku_user_prefixes)
    _sub("entity", TAG_RE=_TAG_RE,
         TELEGRAM_HTML_TAGS=set(_TELEGRAM_HTML_TAGS),
         is_private_asset_channel=_heroku_is_private_asset_channel)
    _sub("other", ALLOWED_IDS_CHANNEL="heroku_white",
         ALLOWED_IDS_MESSAGE=4, allowed_ids=_heroku_allowed_ids,
         _copy_tl=_heroku_copy_tl,
         custom_placeholders={})
    _sub("placeholders", LazyPlaceholderData=_LazyPlaceholderData,
         custom_placeholders={})
    _sub("messages",
         answer_with_media_fallback=_heroku_answer_with_media_fallback)
    _sub("grep", filter_rich_lines=_heroku_filter_rich_lines)
    _sub("rich",
         install_rich_message_support=_heroku_install_rich_message_support)
    _sub("heroku", version=_VERSION)
    for _name in _HEROKU_UTILS_SUBMODULES:
        _sub(_name)
    # validators module-level names (same fix as hikka; heroku
    # aliases the module, but set explicitly in case of clones).
    validators_mod = sys.modules.get("heroku.validators")
    if validators_mod is not None:
        if not hasattr(validators_mod, "ALLOWED_EMOJIS"):
            validators_mod.ALLOWED_EMOJIS = set()
        if not hasattr(validators_mod, "ConfigAllowedTypes"):
            validators_mod.ConfigAllowedTypes = (
                tuple, list, str, int, bool, type(None))
        if not hasattr(validators_mod, "LocalizedText"):
            validators_mod.LocalizedText = globals().get(
                "_LocalizedText")
    # inline form/gallery/token names heroku shares with hikka.
    form_mod = sys.modules.get("heroku.inline.form")
    if form_mod is not None:
        if not hasattr(form_mod, "Placeholder"):
            form_mod.Placeholder = globals().get("_FormPlaceholder")
        if not hasattr(form_mod, "VERIFICATION_EMOJIES"):
            form_mod.VERIFICATION_EMOJIES = list(
                globals().get("_VERIFICATION_EMOJIES", []))
    gallery_mod = sys.modules.get("heroku.inline.gallery")
    if gallery_mod is not None and not hasattr(
            gallery_mod, "ListGalleryHelper"):
        gallery_mod.ListGalleryHelper = globals().get(
            "_ListGalleryHelper")
    token_mod = sys.modules.get("heroku.inline.token_obtainment")
    if token_mod is not None and not hasattr(
            token_mod, "BOT_BASE_PATTERN"):
        token_mod.BOT_BASE_PATTERN = re.compile(
            r"@(\w+bot)\b", re.IGNORECASE)
    for _name in ("heroku.inline.core", "heroku.inline.types",
                  "heroku.translations", "heroku.types"):
        mod = sys.modules.get(_name)
        if mod is None:
            continue
        if _name.endswith("translations") and not hasattr(mod, "yaml"):
            try:
                import yaml as _yaml
                mod.yaml = _yaml
            except Exception:
                pass
        if _name.endswith("types"):
            if not hasattr(mod, "wrap"):
                mod.wrap = globals().get("_hh_types_wrap")
            if not hasattr(mod, "syncwrap"):
                mod.syncwrap = globals().get("_hh_types_syncwrap")
        if not hasattr(mod, "logger"):
            mod.logger = globals().get(
                "_HikkaLogger", lambda n: None)(_name)
