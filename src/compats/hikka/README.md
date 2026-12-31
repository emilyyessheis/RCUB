# hikka compat — stable

Hikka compat: hikka.loader/utils/security/validators/types/inline
(+ log/strings/compat.geek/inline.utils/main.heroku honest
submodules). Shared Hikka/Heroku implementation lives here
(audit_full/08 + 10): config/validators facades, loader surface
(Safe*Proxy, Placeholder, HerokuReplyMarkup, security constants),
decorator doc/kwargs mapping, Module commands/watchers/translator/
ui, allmodules alias/dispatch/register_module, utils semantics
(smart_split generator, placeholders registry, get_args_*),
strings external/dict-values/prefix-groups. heroku.* aliases the
same module objects (see ../heroku/compat.py).

Loaded by the sidecar from `compats/hikka/compat.py` (written by
Rust from `src/compats/hikka/`). Examples + synthetic test:
`examples/hikka-heroku/`.

Status: stable (2026-12-30 audit: validators/types/loader/security/utils/inline/db surface completed, synthetic complex modules pass; honest remainders in PARITY.md).

2.4.26 audit (vs hikka clone, def-level diff + import probe of
upstream core modules): added `log.HikkaException/
TelegramLogsHandler/getlines/override_text/init`,
`_internal.{redact,register_secret(s),private_write,
validate_url,fetch_text,die,get_startup_callback,
print_banner}` (die honestly raises: lifecycle is Rust-owned),
`_local_storage.LocalStorage` + size caps,
`types/loader.HikkaReplyMarkup/DragonModule/InlineDownError`,
`loader.translatable_docstring/en_keys/ru_keys`,
`utils.set_avatar/emoji_pattern/FormattingEntity/fw_protect/
IS_*`, `main.CONFIG_PATH/SuperList/InteractiveAuthRequired/
gen_port/IS_*`, `validators.ALLOWED_EMOJIS/
ConfigAllowedTypes/LocalizedText`, database/pointers
middleware + nested pointer classes + `NoAssetsChannel/
NoContentChannel`, `compat.pyroproxy.PyroProxyClient`
(`compat.dragon` stays importable but honest-errors on access:
the Dragon-Userbot compat was removed from RCUB,
`types.DragonModule` remains only as the upstream marker), `web.debugger.
WebDebugger` (honest: no server), and the inline mixin
submodules `inline.{form,gallery,list,query_gallery,events,
bot_pm,token_obtainment}` delegating to the live inline
proxy. Relative `..log` keeps `HerokuException/
HikkaException` after the elys compat re-registers it.
Known limits: `dispatcher/configurator/qr` internals are not
module surface (ImportError), inline token obtainment and
web debugger are Rust-owned/absent, `set_avatar` needs a
client `edit_profile` the proxy may not expose (honest
NotImplementedError), TelegramLogsHandler buffers only.
