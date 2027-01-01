# Ataraxia compat (git.break.wtf/xenside/ataraxia, Hikka API):
# ataraxia.loader/utils/security/validators/types/inline + Screen.
# The loader core comes from the shared _register_top_package
# surface; these parts add the ataraxia-only tree on top:
# database/log/pointers/client/dispatcher, inline.{bot,botapi,
# convert,errors,events,form,guest,list,utils,screens,manager},
# utils.* submodules, Screen helpers, version/main identity and
# ataraxia security semantics (sudo/support deprecated no-op,
# ALL/BITMAP upstream values) scoped to the ataraxia modules so
# other frameworks keep the shared surface.
# Guest semantics stay RCUB's, not upstream's: guest_command is
# registered in the guest channel, but dispatch requires
# owner/sudo/admin or an explicit tsec grant guest:<cmd> (see
# examples/guest-bot/README.md) - documented incompatibility,
# not "guest for everyone".

import typing as _typing

_ATARAXIA_VERSION = "Ethene"
_ATARAXIA_LEGACY_VERSION = "Rise"
_ATARAXIA_LATIN_MOCK = [
    "Amor", "Arbor", "Astra", "Aurum", "Bellum", "Caelum",
    "Calor", "Candor", "Carpe", "Celer", "Certo", "Cibus",
    "Vita", "Vox", "Vultus", "Zephyrus", "Bimbalas", "Nywuctuu",
    "Anyone", "Draher", "Hackimo", "Silvyr",
]
