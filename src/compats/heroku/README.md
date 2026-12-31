# heroku compat — stable

Heroku compat: heroku.loader/utils/security/validators/types/inline.
One compat layer with Hikka (original MCUB): heroku.* aliases the
SAME module objects as hikka.* (identity/monkeypatch parity),
implementation in `../hikka/compat.py` (audit_full/10 + 08).
Heroku-only names: HerokuReplyMarkup, heroku.libraries,
main.heroku, log.HerokuException, ftg/tgcalls -> herokutl.

Loaded by the sidecar from `compats/heroku/compat.py` (written by
Rust from `src/compats/heroku/`). Examples + synthetic test:
`examples/hikka-heroku/`.

Status: stable (2026-12-30 audit: validators/types/loader/security/utils/inline/db surface completed, synthetic complex modules pass; honest remainders in PARITY.md).

2.4.26 audit (vs heroku clone): everything in the hikka
README addition applies (same objects), plus the heroku-only
tree: `heroku.utils.{args,entity,git,grep,heroku,messages,
network,other,placeholders,platform,rich}` submodules
(shared utils surface), `heroku._event_filters.ALL_TAGS`,
and honest-missing `heroku.{dispatcher,configurator,qr,
_reference_finder,_types}` + `heroku.inline.tl` instead of
stub inventions. `version.NO_GIT/check_branch`,
`main.Heroku`, `log.COMMON_ERRORS/INTERNET_ERRORS` present.
Known limits: same as hikka; `find_failed_tag` and the
dispatcher internals are not implemented (not module-facing
in upstream core modules).
