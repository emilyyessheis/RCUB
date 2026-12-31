# telethon compat

Telethon/HikkaTL/HerokuTL/ElysTL/AtaraxiaTL compat.

Loaded by the sidecar from `compats/telethon/compat.py` (written by Rust from `src/compats/telethon/`).

Structure: `compat.py` is a thin entry point exec'ing
`surface.py` (BinaryReader, username/tl_vars helpers, session
errors) then `register.py` (`register_telethon_compat`) into the
shared globals. `tl_registry.py` remains the lazily loaded
registry shim; its generated constructor data is split by
category into `tl_types.py` (`T` lines), `tl_namespaced.py`
(`N` lines) and `tl_functions.py` (`F` lines), concatenated
back into `TL_REGISTRY` by the shim. No imports between parts.

Stub mode (no real telethon installed): one canonical class per TL
constructor across all alias tops and `types`/`tl.types`, created
lazily from `tl_registry.py` (generated from grammers-tl-types
0.12 `tl/api.tl`, TL layer 233: constructor id + fields in
Telethon `__init__` order). `tl.types.*` are `TLObject`
subclasses, `tl.functions.*` are `TLRequest` subclasses with
positional fields mapped; explicit shim classes (`Message` =
event object, `User`/`Chat`/`Channel`, `Peer*`, `MessageEntity*`,
`Photo`/`Document`) are the same objects handlers receive.
Unknown names in fixed-surface modules (`utils`, `custom`,
`events`, ...) and unknown attributes on TL objects raise
`AttributeError` instead of inventing truthy stubs.

2.4.26 audit: import probe over every telethon/herokutl/
hikkatl/elystl/ataraxiatl name used by the cloned upstream
module sets found 11 missing fixed-surface names, now added
in compat.py for every alias top: `utils.get_username/
get_usernames`, `extensions.BinaryReader` (real
little-endian reader), `sessions.BinarySession` +
`sessions.binary` + `SessionDecryptError/
SessionKeyMissingError`, `tl.alltlobjects` (lazy registry
mapping), `tl.tlobject.tl_vars`, and `helpers`
(`generate_random_long` + surrogate/parse-mode helpers).
Probe now passes with zero missing names. Known limits:
stub mode has no raw MTProto transport (client invoke is
sidecar/Rust-owned), BinarySession is an in-memory stand-in
like MemorySession, and fork-specific TL additions beyond
the layer-233 registry are not reproduced.
