# pixelazer compat

Status: **stable** — no beta label. Not verified 100%:
no pixelazer upstream clone exists locally; coverage is
audited against the heroku surface + README claims and
proven on one real module (UsernameColor).

Pixelazer is a Heroku-line userbot framework, not a pip package:
`from pixelazer import loader, utils` must never go to pip
(blocked in `_install_for_missing_import`).

Surface: `pixelazer.loader/utils/security/validators/types/inline`
(+ geek/translations/main/version/libraries), the same shared
Hikka/Heroku surface via `_register_top_package("pixelazer", shared)`,
registered after hikka/heroku/elys so it carries the Hikka config
facade and utils fixes. `pixelazer.libraries` is a real package
exposing `import_lib`/`Library`. Unknown `pixelazer.*` submodules
are an honest `ImportError` (known tree in
`_StubFinder._PIXELAZER_KNOWN`), never invented stub classes.

Its TL fork imports as `pixelazertl` (distribution `pixelazer-tl`),
aliased onto the telethon stub/real package like herokutl/hikkatl/
ataraxiatl/elystl. Modules may also import `herokutl` directly
(e.g. UsernameColor, `# scope: heroku_min 2.0.0`).

Proven on the real UsernameColor module (@pixelazer_modules):
commands + aliases, config with validators, utils, client actions.
Regression tests: `pixelazer_compat_loads_username_color_surface`,
`pixelazer_compat_full_surface`.

Loaded by the sidecar from `compats/pixelazer/compat.py` (written by Rust from `src/compats/pixelazer/`).

2.4.26 audit: the Heroku-line tree is now complete —
`pixelazer.{log,strings,compat(.geek),database,pointers,
client,_internal,_local_storage,tl_cache,web}` and
`pixelazer.inline.{core,utils,form,gallery,list,
query_gallery,events,bot_pm,token_obtainment}` register
through the same code as hikka/heroku, plus
`log.PixelazerException` and `main.pixelazer` state.
Known limits: same as hikka/heroku (dispatcher internals,
inline token obtainment, web debugger); pixelazer-specific
API beyond the Heroku line, if any, is unverified without an
upstream clone. Sidecar note: `_PIXELAZER_KNOWN` in
pymodules.rs should list the new submodules so unknown-name
handling stays honest if registration order changes
(pre-registered modules resolve regardless).
