# pixelazer compat

Pixelazer compat: pixelazer.loader/utils/security/validators/types/inline
(+ geek/translations/main/version/libraries stubs), same shared
Hikka/Heroku surface via `_register_top_package("pixelazer", shared)`.
Pixelazer is a Heroku-line userbot framework, not a pip package:
`from pixelazer import loader, utils` must never go to pip
(blocked in `_install_for_missing_import`).

Its TL fork imports as `pixelazertl` (distribution `pixelazer-tl`),
aliased onto the telethon stub/real package like herokutl/hikkatl/
ataraxiatl/elystl. Modules may also import `herokutl` directly
(e.g. UsernameColor, `# scope: heroku_min 2.0.0`).

Loaded by the sidecar from `compats/pixelazer/compat.py` (written by Rust from `src/compats/pixelazer/`).
