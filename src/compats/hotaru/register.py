def register_hotaru_compat(shared):
    # hotaru / hotaru_sdk (Hotaru framework): Cog + decorators +
    # ctx surface; the loader Hotaru compat provides the
    # .hmod/.hkernel/.hbk loader, consent and kernels.
    def command(name=None, aliases=(), **kwargs):
        deco = hikka_command(name, aliases=aliases, **kwargs) \
            if not callable(name) else None
        if callable(name):
            func = hikka_command(name)
            return _tag(func, "command", func.__name__,
                        opts={"aliases": tuple(aliases)})
        def wrap(func):
            func = deco(func)
            return _tag(func, "command",
                        name or kwargs.get("name") or func.__name__,
                        opts={"aliases": tuple(aliases), **kwargs})
        return wrap

    def watcher(name=None, **kwargs):
        if callable(name):
            func = hikka_watcher(name)
            return _tag(func, "watcher", func.__name__,
                        args=(kwargs.get("event", "message"),))
        deco = hikka_watcher(name, **kwargs)
        def wrap(func):
            func = deco(func)
            return _tag(func, "watcher", name or func.__name__,
                        args=(kwargs.get("event", "message"),))
        return wrap

    def listener(event="message", name=None):
        def deco(func):
            func = hikka_watcher(func)
            func.__hotaru_listener_event__ = event
            return _tag(func, "watcher", name or func.__name__,
                        args=(event,))
        return deco

    def task(interval=60.0, seconds=None, name=None, **kwargs):
        secs = float(seconds if seconds is not None else interval) \
            if not callable(interval) else 60.0
        if callable(interval):
            func = hikka_loop(interval)
            return _tag(func, "task", func.__name__,
                        opts={"seconds": secs})
        deco = hikka_loop(secs)
        def wrap(func):
            func = deco(func)
            return _tag(func, "task", name or func.__name__,
                        opts={"seconds": secs})
        return wrap

    ui = _make_module(
        "hotaru_sdk.ui",
        button=lambda *, label, style=None, row=0, callback=None:
            _UiAction(label, style, row, callback),
        Action=_UiAction, View=_UiView, Pagination=_UiView,
        Confirmation=_UiView, Toggle=_UiView, Progress=_UiView)
    sdk_attrs = dict(
        __version__="1.0.0",
        Cog=HikkaModule, Module=HikkaModule,
        Config=_SdkConfig, field=_field,
        Extension=_Extension, Extensions=_Extensions,
        command=command, watcher=watcher, listener=listener,
        task=task, schedule=task, loop=task,
        group=_named("group"), subcommand=_named("subcommand"),
        screen=_named("screen"), subscribe=_named("subscribe"),
        inline=_named("inline"), service=_named("service"),
        error=_named("error"), before_invoke=_named("before_invoke"),
        after_invoke=_named("after_invoke"),
        cooldown=_cooldown, concurrency=_concurrency, check=_check,
        owner_only=lambda: _rule(
            "check", lambda ctx: ctx.is_owner),
        private_only=lambda: _rule(
            "check", lambda ctx: (ctx.chat_id or 0) > 0),
        group_only=lambda: _rule(
            "check", lambda ctx: (ctx.chat_id or 0) < 0),
        guest_command=mcub_guest_command,
        bot_command=mcub_bot_command,
        inline_handler=hikka_inline_handler,
        callback_handler=hikka_callback_handler,
        ModuleConfig=ModuleConfig, ConfigValue=ConfigValue,
        validators=validators, Screen=Screen,
        InlineCall=InlineMessage, ui=ui,
        SDKError=_SDKError, ArgumentError=_ArgumentError,
        CheckFailed=_CheckFailed)
    hotaru_sdk = _make_module("hotaru_sdk", **sdk_attrs)
    _make_module("hotaru", package=True, sdk=hotaru_sdk, ui=ui,
                 Cog=HikkaModule, Module=HikkaModule,
                 Config=_SdkConfig, field=_field,
                 command=command, watcher=watcher,
                 listener=listener,
                 group=sdk_attrs["group"],
                 subcommand=sdk_attrs["subcommand"],
                 screen=sdk_attrs["screen"],
                 subscribe=sdk_attrs["subscribe"],
                 service=sdk_attrs["service"],
                 cooldown=_cooldown, concurrency=_concurrency,
                 check=_check,
                 owner_only=sdk_attrs["owner_only"],
                 private_only=sdk_attrs["private_only"],
                 group_only=sdk_attrs["group_only"],
                 guest_command=mcub_guest_command,
                 bot_command=mcub_bot_command,
                 loop=task, task=task, Screen=Screen,
                 InlineCall=InlineMessage,
                 utils=shared["ataraxia.utils"],
                 loader=shared["ataraxia.loader"])
    _make_module("hotaru.sdk", **sdk_attrs)
    _make_module("hotaru.inline", package=True, Screen=Screen,
                 InlineCall=InlineMessage)
    _make_module("hotaru.inline.screens", Screen=Screen)
    _make_module("hotaru.inline.types", InlineCall=InlineMessage)
