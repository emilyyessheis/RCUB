# hikka compat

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
