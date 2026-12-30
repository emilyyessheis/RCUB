# Hotaru compat: hotaru/hotaru_sdk packages; loader.py is the .hmod/.hkernel/.hbk loader.
def register_hotaru_compat(shared):
    # hotaru / hotaru_sdk (Hotaru framework): Cog + decorators +
    # ctx surface; the loader Hotaru compat provides the
    # .hmod/.hkernel/.hbk loader, consent and kernels.
    hotaru_sdk = _make_module(
        "hotaru_sdk", Cog=HikkaModule, Module=HikkaModule,
        command=hikka_command, watcher=hikka_watcher,
        guest_command=mcub_guest_command, bot_command=mcub_bot_command,
        inline_handler=hikka_inline_handler,
        callback_handler=hikka_callback_handler, loop=hikka_loop,
        task=hikka_loop, ModuleConfig=ModuleConfig,
        ConfigValue=ConfigValue, validators=validators,
        Screen=Screen, InlineCall=InlineMessage)
    _make_module("hotaru", package=True, sdk=hotaru_sdk,
                 Cog=HikkaModule, Module=HikkaModule,
                 command=hikka_command, watcher=hikka_watcher,
                 guest_command=mcub_guest_command,
                 bot_command=mcub_bot_command,
                 loop=hikka_loop, Screen=Screen,
                 InlineCall=InlineMessage, utils=shared["ataraxia.utils"],
                 loader=shared["ataraxia.loader"])
    _make_module("hotaru.sdk", Cog=HikkaModule,
                 command=hikka_command, watcher=hikka_watcher,
                 guest_command=mcub_guest_command,
                 bot_command=mcub_bot_command,
                 loop=hikka_loop, Screen=Screen)
    _make_module("hotaru.inline", package=True, Screen=Screen,
                 InlineCall=InlineMessage)
    _make_module("hotaru.inline.screens", Screen=Screen)
    _make_module("hotaru.inline.types", InlineCall=InlineMessage)
