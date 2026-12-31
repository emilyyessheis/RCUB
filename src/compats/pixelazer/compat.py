# Pixelazer compat: pixelazer.loader/utils/security/validators/types/inline.
#
# Pixelazer is a Heroku-line userbot framework, so its module surface
# is the shared Hikka/Heroku surface registered by
# _register_top_package (loader with tds/command/watcher/inline and
# callback handlers, ModuleConfig/ConfigValue with validators,
# utils.answer/get_args/run_sync/escape_html, security flags, types,
# inline forms with InlineCall, geek, translations, main, version).
# It registers after hikka/heroku/elys, so the shared attrs already
# carry the Hikka config facade and utils fixes.
#
# What this file adds on top, so the tree is complete and honest:
#   * pixelazer.libraries is a real package (not a stub that invents
#     attributes) exposing import_lib/Library like the other
#     Heroku-line frameworks, and is reachable as package attribute.
#   * Unknown pixelazer.* submodules are an honest ImportError
#     (known tree in _StubFinder._PIXELAZER_KNOWN), never a stub
#     class invented at import time.
#   * pixelazertl aliases the telethon stub/real package like
#     herokutl/hikkatl/ataraxiatl/elystl (sidecar TL aliasing).
#   * `pixelazer` is never a pip package: blocked in
#     _install_for_missing_import, `# requires: pixelazer` is a
#     framework declaration, not a dependency to install.
#
# Proven on the real UsernameColor module (@pixelazer_modules,
# `# scope: heroku_min 2.0.0`): loader.tds/Module/ModuleConfig/
# ConfigValue/validators/command(alias=...), utils.answer/get_args/
# run_sync/escape_html, herokutl + pixelazertl Message types,
# client.get_me/send_file. Regression test:
# pixelazer_compat_loads_username_color_surface +
# pixelazer_compat_full_surface.


class PixelazerException(Exception):
    """log.PixelazerException (Heroku-line log surface)."""

    @classmethod
    def from_exc_info(cls, *args, **kwargs):
        return cls("PixelazerException")


def register_pixelazer_compat(shared):
    _register_top_package("pixelazer", shared)
    # 2.4.26 audit: complete the Heroku-line tree. Pixelazer
    # previously lacked log/strings/compat/database/pointers/
    # client/_internal/_local_storage/tl_cache/web and
    # inline.{core,utils,form,gallery,list,query_gallery,
    # events,bot_pm,token_obtainment} that heroku modules (and
    # pixelazer modules written against the same surface)
    # import. The hikka compat registers exactly that tree.
    _hh_register_extra_submodules("pixelazer", shared)
    libraries = _make_module(
        "pixelazer.libraries", package=True,
        import_lib=_import_lib, Library=Library)
    package = sys.modules["pixelazer"]
    package.libraries = libraries
    shared["pixelazer.libraries"] = libraries
    log_mod = sys.modules.get("pixelazer.log")
    if log_mod is not None:
        log_mod.PixelazerException = PixelazerException
    main_mod = sys.modules.get("pixelazer.main")
    if main_mod is not None and hasattr(main_mod, "heroku"):
        main_mod.pixelazer = main_mod.heroku
