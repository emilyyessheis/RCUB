# hotaru compat

Hotaru compat: hotaru/hotaru_sdk packages; loader.py is the
.hmod/.hkernel/.hbk loader (internal loader compat, not a user
module; installed .hmod modules are user modules in man/cfg).

Surface: classic HOTARU manifest + SDK hotaru.toml/manifest.json
packages (tar.zst/tar.gz/zip), Capability Consent form, ctx
(attachment/reply_attachment/reply_text/download_file/cap/net/
shell/files/state/config/respond/send_file/asset/extensions),
guest/bot commands from the manifest, watchers/tasks/subscribes,
config_schema, lexicon descriptions (module + per-command, ru/en)
shown in man with version/developer from the manifest and type
"Hotaru module", never MCUB Kernel style.

Loaded by the sidecar from `compats/hotaru/compat.py` (written by
Rust from `src/compats/hotaru/`). Example: SamFiles-1.2.1 .hmod.

Structure: `compat.py` is a thin entry point exec'ing `sdk.py`
(hotaru/hotaru_sdk decorators and types) then `register.py`
(`register_hotaru_compat`) into the shared globals. The loader
stays a separately loaded module: `loader.py` is an entry shim
exec'ing, in original order, `packages.py` (manifest/package
validation, import checks, .hbk codec), `loader_sdk.py` (SDK
shim/dispatcher semantics), `state.py` (state namespace),
`context.py` (attachments/files/net/shell + ModuleContext),
`gateway.py` (ctx.tg gateway) and `dispatch.py` (the `Hotaru`
loader class). No imports between parts.

## Enforcement (2.4.26)

There is **no sandbox**: upstream Hotaru isolates each module in
Linux namespaces + seccomp; RCUB execs .hmod code in the sidecar
process with owner rights. Capability consent is informing plus
heuristic enforcement, not isolation, and the consent form says
so. What is enforced:

- Unknown capabilities in the manifest are rejected, not dropped.
- AST check covers direct imports plus dynamic-import/code-exec
  bypasses (`importlib`, `__import__`, `eval`/`exec`/`compile`,
  `globals`/`vars`, dunder traversal, literal `getattr` of banned
  attributes). Obfuscation can still evade static analysis.
- `ctx.client` / `ctx.kernel` are `None`; modules use `ctx.tg`
  (requires `mt`) and `ctx.cap(...)` (every capability except
  `logs` must be declared). `ctx.state` requires `state`,
  `ctx.files` requires `files`, `ctx.net` requires `net`.
- `download_file` destinations and local `send_file` paths are
  confined to the module folder (relative downloads land in
  `files/`).
- `ctx.shell` (requires `shell`) runs on the host with owner
  rights — no jail, no network ban — but with a clean
  environment (RCUB secrets/session vars are not inherited) and
  cwd confined to the module workspace. Consent warns explicitly.
- Package unpacking keeps the whole package (assets/, locales/,
  migrations/, wheels/, hotaru.toml/hotaru.lock) with upstream
  safe-path rules for SDK packages (roots, reserved names, no
  symlinks/links, code/meta/total limits). `ctx.asset()` reads
  package assets path-checked; package locales feed `ctx.t()`;
  `migrations/*.py` `upgrade(ctx)` runs once, tracked in state.
- Bundled `wheels/*.whl` are put on `sys.path` (zipimport) and
  satisfy requirements without pip. Remaining `requires` are
  pip-installed into the **shared sidecar** (no per-module venv),
  recorded on the registry entry and warned about in consent.
  Reserved dependency names (hotaru/hotaru_sdk/relay/goygram/…)
  are refused.

## SDK semantics (2.4.26)

Decorators tag handlers; the dispatcher applies them: `group` +
`subcommand` hierarchy, `check`/`owner_only`/`private_only`/
`group_only`, `cooldown`, `concurrency`, `before_invoke` /
`after_invoke` / `error` hooks per cog, typed argument
conversion by annotation (int/float/bool/timedelta/Union/
Literal/custom `convert`, shlex, upstream "Проверь аргументы"
errors), `service` providers reachable via
`ctx.extensions.get(name).call(method, value)`, `subscribe`
peek/ack polling, `screen`/`inline`/`callback` handler routing,
watcher event-type filtering (message/edit/service as far as
RCUB event data allows), tasks at their declared interval (no
10s clamp). `cog_load`/`setup` are awaited before first dispatch
with errors surfaced; unload/disable/remove/reload call
`cog_unload` (reversed) and `teardown`. `ctx.args` is a tuple of
words (`str(ctx.args)` is the raw string), `ctx.language` is the
configured language, `config_schema` values are type-validated
on read/write.

`cap()` supports net/shell/fetch/files/state/assets/logs/events
plus inline (query/send/form), modules (list/info/hashes/
unload/reload/reset; load requires owner consent via `.im`) and
forum (topics fetch/send/edit/delete; topic management only
where the RCUB client has a channel, otherwise an honest error).

## Known impossibilities

- Raw MTProto via `ctx.tg.call` / cap `mt` beyond fetch-level
  ops is honestly unavailable: the loader has no channel for
  arbitrary MTProto functions (upstream relay + blocklist does
  not exist in RCUB). The error names the available surface.
- `.hbk` backups are RCUB's own HBKM1 format. Upstream
  HBK2/HBK3/HBK4 backups (NaCl secretstream) are detected and
  rejected with a clear message; they do not cross-restore.
- Upstream `.hkernel` microkernel graph documents
  (children/routes/wasm/decide/…) are detected and rejected
  instead of being silently mapped to a mode; only the
  photo/xray/router/compat routing modes exist.
- No Ed25519 package signature verification (manifest sha256
  self-check only); no per-module venv; `ctx.event`/`ctx.message`
  still expose RCUB event objects to classic modules.
