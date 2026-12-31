# heroku compat — stable

Heroku compat: heroku.loader/utils/security/validators/types/inline.
One compat layer with Hikka (original MCUB): heroku.* aliases the
SAME module objects as hikka.* (identity/monkeypatch parity),
implementation in `../hikka/` (multi-file, see its README) (audit_full/10 + 08).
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

Completion pass (2.4.27): probe vs heroku clone — public defs
398/398, upstream core imports 68/68, 0 missing/honest.
Heroku-only names live on shallow clones of
`heroku._internal/main/log/tl_cache` so they do not leak into
hikka.*; the shared loader/utils/security/validators/types/
inline tree keeps identity with hikka.*. Implemented:
`_internal` client-id context (get/set/resolve/override/scope/
tag_client_id), normalize_rich_html, auth_for_url,
RedactingFormatter, PrivateRotatingFileHandler,
install_task_tracking, get_branch_name (git worktree ops
honest), `_event_filters.find_failed_tag`, `inline.tl`
TelethonBot/make_button/web_document (was honest),
`loader.native_import/patched_import` (hikkatl/hikka ->
herokutl/heroku rewriting), `main.SESSION_LOST_ERRORS/
generate_random_system_version/raise_auth/run_config`,
`log.check_branch/rotating_handler`, `tl_cache.hashable/
HerokuMessagePacker`, utils submodule specifics
(args prefixes, entity TAG_RE/TELEGRAM_HTML_TAGS, other
ALLOWED_IDS_*/_copy_tl, placeholders LazyPlaceholderData,
messages/grep/rich helpers), validators module-level names.

## File layout

Multi-file compat: `compat.py` is a thin entry that execs the
parts below in order into the sidecar globals (one shared
namespace, no imports between parts). Shared tree objects alias
hikka's; these files carry the heroku-only surface:

- `internal.py` — shallow clones, `_internal` client-id context,
  rich-html/auth helpers, log formatters, git helpers
- `event_filters.py` — `_event_filters.find_failed_tag`
- `inline.py` — `inline.tl` TelethonBot, button/web_document
- `utils.py` — utils submodule specifics (prefixes, placeholders)
- `surface.py` — `_heroku_finish_surface`: heroku-only names on
  the cloned main/log/tl_cache/_internal tree
- `register.py` — `register_heroku_compat` (hikka aliasing +
  own-tree registration), loaded last
