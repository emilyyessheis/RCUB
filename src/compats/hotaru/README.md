# hotaru compat

Hotaru compat: hotaru/hotaru_sdk packages; loader.py is the
.hmod/.hkernel/.hbk loader (internal loader compat, not a user
module; installed .hmod modules are user modules in man/cfg).

Surface: classic HOTARU manifest + SDK hotaru.toml/manifest.json
packages (tar.zst/tar.gz/zip), Capability Consent form, ctx
(attachment/reply_attachment/reply_text/download_file/cap/net/
shell/files/state/config/respond/send_file), guest/bot commands
from the manifest, watchers/tasks/subscribes, config_schema,
lexicon descriptions (module + per-command, ru/en) shown in man
with version/developer from the manifest and type "Hotaru
module", never MCUB Kernel style.

Loaded by the sidecar from `compats/hotaru/compat.py` (written by
Rust from `src/compats/hotaru/`). Example: SamFiles-1.2.1 .hmod.
Known gaps: raw MTProto via ctx.tg.call is honestly unavailable;
capability consent is informing, not isolation (.hmod is plain
Python with owner rights).
