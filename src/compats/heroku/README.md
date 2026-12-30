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
