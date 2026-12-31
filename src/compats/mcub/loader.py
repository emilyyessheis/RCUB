# 2.4.26 audit additions (upstream def-level diff + import
# probe): kernel_proxy get_module_* helpers + EventProxy,
# loader.security record types, core.kernel.Kernel type,
# complete honest tree (core.modules.*, core.web.plugins.*,
# telegram_backend, hikka_compat.client), mcub_utils.utils
# submodules (security/arg_parser/tg_emoji honest, strings
# reload_packs/get_available_locales real).


class _McubEventProxy:
    """kernel_proxy.EventProxy: pass-through wrapper whose
    .client/._client is the per-module client proxy, never the
    raw client (upstream kernel_proxy.py semantics)."""

    def __init__(self, event, module_name=None, kernel=None):
        object.__setattr__(self, "_event", event)
        object.__setattr__(self, "_module_name", module_name)
        object.__setattr__(
            self, "_client_proxy",
            _ModuleClientProxy(module_name or "module"))

    def __getattribute__(self, name):
        if name in ("_event", "_module_name", "_client_proxy",
                    "__class__"):
            return object.__getattribute__(self, name)
        if name in ("client", "_client"):
            return object.__getattribute__(self, "_client_proxy")
        return getattr(object.__getattribute__(self, "_event"),
                       name)

    def __setattr__(self, name, value):
        if name in ("client", "_client"):
            raise CallInsecure(name, self._module_name)
        setattr(object.__getattribute__(self, "_event"),
                name, value)

    def __repr__(self):
        return repr(object.__getattribute__(self, "_event"))


def _mcub_wrap_event(event, module_name=None, kernel=None):
    if hasattr(event, "_client") or hasattr(event, "client"):
        return _McubEventProxy(event, module_name, kernel)
    return event


def _mcub_get_module_kernel(kernel, module_name, is_system=False):
    # RCUB never hands the raw kernel to module code, system or
    # not: the proxy is the documented surface (P0-2).
    return _ModuleKernelProxy(module_name)


def _mcub_get_module_client(kernel, module_name, is_system=False):
    return _ModuleClientProxy(module_name)


def _mcub_get_module_config(kernel, module_name, is_system=False):
    return _ConfigProxy(module_name)


def _mcub_get_module_db(kernel, module_name, is_system=False):
    return _ModuleDbProxy(module_name)


def _mcub_get_module_register(kernel, module_name,
                              is_system=False):
    return _ModuleRegisterProxy(module_name)
