# pixelazer compat

Status: **stable (100%)** — the only compat without the beta label.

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
