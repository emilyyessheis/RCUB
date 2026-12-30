# telethon compat

Telethon/HikkaTL/HerokuTL/ElysTL/AtaraxiaTL compat.

Loaded by the sidecar from `compats/telethon/compat.py` (written by Rust from `src/compats/telethon/`).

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
