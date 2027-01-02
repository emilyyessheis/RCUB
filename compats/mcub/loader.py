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


# hairpin01 MCUB-fork testing port (72e36b0 "hui" / 5436089
# "meow", same kernel_proxy diff): read-only module-object
# proxies behind allmodules/lookup, plus the evaluator
# persistent `function` store. Upstream ModuleBase.allmodules
# and kernel.allmodules are the collection proxy below;
# RCUB's ModuleBase/kernel/allmodules facades live in
# pymodules.rs (_ModuleAllModulesProxy/_ModuleKernelProxy)
# and still return raw instances from lookup_module /
# allmodules.lookup / loaded_modules_view, so wiring these
# wrappers into those paths is a pymodules.rs change (see
# README residual). What is ported here is the kernel_proxy
# surface itself: get_allmodules_proxy + the proxy classes,
# importable from core.lib.loader.kernel_proxy.
#
# Security deviation from upstream, deliberately stricter:
# upstream _ModuleObjectProxy.kernel re-proxies with
# module_name=<registered name> on the allmodules path (the
# target's identity, so kernel.db_get/config own-checks pass
# as the target) and hands out the target's public db/client/
# register objects. Here kernel/client/db/register/allmodules
# resolve to the *caller's* facades, never the target's, so
# cross-module access stays owner-scoped (P0-2). Public
# attributes/methods of the target stay readable/callable
# (upstream semantics; a bound method still runs as the
# target), private names and any write raise CallInsecure.


class _McubModuleObjectProxy:
    """kernel_proxy._ModuleObjectProxy: read-only facade for
    a module exposed through allmodules/lookup_module."""

    __slots__ = ("_target", "_module_name", "_owner_name",
                 "_kernel_proxy")

    def __init__(self, target, module_name, owner_name=None):
        object.__setattr__(self, "_target", target)
        object.__setattr__(self, "_module_name", str(module_name))
        object.__setattr__(
            self, "_owner_name",
            str(owner_name or module_name or "module"))
        object.__setattr__(self, "_kernel_proxy", None)

    def __getattribute__(self, name):
        if name == "__class__":
            return object.__getattribute__(
                self, "_target").__class__
        if name == "__origin__":
            # No protection for __origin__ (FHeta Install reads
            # the looked-up module's origin URL): hand back the
            # target's origin, ensuring it is set first.
            target = object.__getattribute__(self, "_target")
            ensure = globals().get("_rcub_ensure_origin")
            if callable(ensure):
                try:
                    return ensure(target)
                except Exception:
                    pass
            return getattr(target, "__origin__", "<file>")
        if name.startswith("_"):
            raise CallInsecure(
                name, object.__getattribute__(self, "_owner_name"))
        if name in ("kernel", "client", "db", "register",
                    "allmodules"):
            kernel = object.__getattribute__(
                self, "_kernel_proxy")
            if kernel is None:
                kernel = _ModuleKernelProxy(
                    object.__getattribute__(self, "_owner_name"))
                object.__setattr__(self, "_kernel_proxy", kernel)
            return kernel if name == "kernel" else getattr(
                kernel, name)
        return getattr(
            object.__getattribute__(self, "_target"), name)

    def __setattr__(self, name, value):
        if name == "__origin__":
            setattr(object.__getattribute__(self, "_target"),
                    name, value)
            return
        raise CallInsecure(
            name, object.__getattribute__(self, "_owner_name"))

    def __delattr__(self, name):
        if name == "__origin__":
            try:
                delattr(object.__getattribute__(self, "_target"),
                        name)
            except AttributeError:
                pass
            return
        raise CallInsecure(
            name, object.__getattribute__(self, "_owner_name"))

    def __dir__(self):
        return sorted(
            name for name in dir(
                object.__getattribute__(self, "_target"))
            if not name.startswith("_")
            or name == "__origin__")

    def __repr__(self):
        return "<ModuleObjectProxy module=%r>" % (
            object.__getattribute__(self, "_module_name"),)


def _mcub_wrap_module_object(target, module_name=None,
                             owner_name=None):
    """Wrap a looked-up instance for another module, or None
    for no instance / a plain module object (e.g. the
    hikka.loader module _ALLMODULES.lookup("loader") returns:
    upstream allmodules never exposes the loader)."""
    if target is None or isinstance(target, types.ModuleType):
        return None
    if isinstance(target, _McubModuleObjectProxy):
        return target
    name = module_name or getattr(target, "name", None) \
        or type(target).__name__
    return _McubModuleObjectProxy(target, name, owner_name)


class _McubAllModulesProxy:
    """kernel_proxy._AllModulesProxy: read-only collection
    of proxied loaded module objects (lookup / [] / attribute
    access / keys / values / items / modules mapping)."""

    def __init__(self, owner_name):
        object.__setattr__(
            self, "_owner_name", str(owner_name or "module"))
        object.__setattr__(self, "_proxies", {})

    def _targets(self):
        seen = set()
        instances = list(getattr(_STATE, "instances", []) or [])
        instances += list(globals().get("_LIBRARIES") or [])
        for instance in instances:
            if instance is None or id(instance) in seen:
                continue
            seen.add(id(instance))
            name = getattr(instance, "name", None) \
                or type(instance).__name__
            yield str(name), instance

    def lookup(self, name):
        target = _ALLMODULES.lookup(str(name or ""))
        if target is None or isinstance(target, types.ModuleType):
            return None
        proxies = object.__getattribute__(self, "_proxies")
        proxy = proxies.get(id(target))
        if proxy is None:
            proxy = _mcub_wrap_module_object(
                target,
                owner_name=object.__getattribute__(
                    self, "_owner_name"))
            proxies[id(target)] = proxy
        return proxy

    def __getattribute__(self, name):
        if name.startswith("_"):
            raise AttributeError(name)
        return object.__getattribute__(self, name)

    def __getattr__(self, name):
        module = self.lookup(name)
        if module is None:
            raise AttributeError(
                "module %r is not loaded" % (name,))
        return module

    def __getitem__(self, name):
        module = self.lookup(name)
        if module is None:
            raise KeyError(name)
        return module

    def __iter__(self):
        return iter(self.keys())

    def __len__(self):
        targets = object.__getattribute__(self, "_targets")
        return sum(1 for _ in targets())

    def keys(self):
        targets = object.__getattribute__(self, "_targets")
        return [name for name, _ in targets()]

    def values(self):
        return [self[name] for name in self.keys()]

    def items(self):
        return [(name, self[name]) for name in self.keys()]

    @property
    def modules(self):
        return types.MappingProxyType(
            {name: self[name] for name in self.keys()})

    def __repr__(self):
        return "<AllModulesProxy owner=%r count=%d>" % (
            object.__getattribute__(self, "_owner_name"),
            len(self))


def _mcub_get_allmodules_proxy(kernel, owner_name):
    """kernel_proxy.get_allmodules_proxy(kernel, owner_name):
    build an all-modules view without exposing raw module
    objects. The kernel argument is accepted for upstream
    signature parity; RCUB's registry is sidecar-global, and
    the raw kernel is never retained or handed back."""
    if not owner_name:
        owner_name = getattr(kernel, "module_name", None) \
            or "module"
    return _McubAllModulesProxy(owner_name)


# Evaluator `function` store (5436089 core/modules/
# evaluator.py): persistent named async functions callable
# from .py code as function("name")(*args, **kwargs), with
# function.add/list/del. RCUB's evaluator analogue is
# _handle_eval in pymodules.rs, which builds the eval locals
# there; wiring is one line for the pymodules owner:
#     local_vars["function"] = \
#         await _mcub_eval_function_store(local_vars)
# Persistence mirrors upstream: the code dict lives under the
# "evaluator_functions" module-config key via the raw kernel
# (system-module trust; a user module's kernel proxy
# own-check would refuse that name, as upstream).


def _mcub_compile_function(code, name, with_arguments=False):
    import ast as _ast

    tree = _ast.parse(code or "pass", mode="exec")
    body = list(tree.body)
    if body and isinstance(body[-1], _ast.Expr):
        body[-1] = _ast.copy_location(
            _ast.Return(value=body[-1].value), body[-1])
    body.append(_ast.Return(
        value=_ast.Name(id="_NO_RETURN", ctx=_ast.Load())))
    fn = _ast.AsyncFunctionDef(
        name=name,
        args=_ast.arguments(
            posonlyargs=[], args=[],
            vararg=_ast.arg(arg="args") if with_arguments else None,
            kwonlyargs=[], kw_defaults=[],
            kwarg=_ast.arg(arg="kwargs") if with_arguments else None,
            defaults=[]),
        body=body, decorator_list=[])
    module = _ast.Module(body=[fn], type_ignores=[])
    _ast.fix_missing_locations(module)
    return compile(module, "<evaluator>", "exec")


class _McubEvalFunctionStore:
    """Persistent Python functions exposed to evaluator code
    as ``function`` (upstream _EvalFunctionStore)."""

    _CONFIG_KEY = "evaluator_functions"

    def __init__(self, kernel=None):
        self._kernel = kernel
        self._code = {}
        self._compiled = {}
        self._scope = contextvars.ContextVar(
            "evaluator_function_scope", default=None)

    def _get_kernel(self):
        return self._kernel or globals().get("_KERNEL")

    async def load(self):
        kernel = self._get_kernel()
        if kernel is None:
            return
        stored = await kernel.get_module_config(
            self._CONFIG_KEY, {})
        if not isinstance(stored, dict):
            return
        for name, code in stored.items():
            if not isinstance(name, str) \
                    or not isinstance(code, str):
                continue
            try:
                self._validate_name(name)
                compiled = _mcub_compile_function(
                    code, "__stored_function",
                    with_arguments=True)
            except (SyntaxError, ValueError):
                logger = getattr(kernel, "logger", None)
                if logger is not None:
                    logger.warning(
                        "evaluator: ignoring invalid stored "
                        "function %r", name)
                continue
            self._code[name] = code
            self._compiled[name] = compiled

    def bind(self, scope):
        self._scope.set(scope)

    def list(self):
        return list(self._code)

    async def add(self, name, code):
        self._validate_name(name)
        if not isinstance(code, str):
            raise TypeError("function code must be a string")
        compiled = _mcub_compile_function(
            code, "__stored_function", with_arguments=True)
        previous_code = self._code.get(name)
        previous_compiled = self._compiled.get(name)
        self._code[name] = code
        self._compiled[name] = compiled
        try:
            if not await self._save():
                raise RuntimeError(
                    "could not save evaluator function")
        except Exception:
            if previous_code is None:
                self._code.pop(name, None)
                self._compiled.pop(name, None)
            else:
                self._code[name] = previous_code
                self._compiled[name] = previous_compiled
            raise
        return self(name)

    async def delete(self, name):
        if name not in self._code:
            return False
        code = self._code.pop(name)
        compiled = self._compiled.pop(name)
        try:
            if not await self._save():
                raise RuntimeError(
                    "could not save evaluator functions")
        except Exception:
            self._code[name] = code
            self._compiled[name] = compiled
            raise
        return True

    def __getattr__(self, name):
        # function.del(...) cannot be parsed (keyword), but
        # getattr(function, "del")(...) remains usable.
        if name == "del":
            return self.delete
        raise AttributeError(name)

    def __call__(self, name):
        if name not in self._compiled:
            raise KeyError(
                "unknown evaluator function: %s" % (name,))
        compiled = self._compiled[name]

        async def invoke(*args, **kwargs):
            scope = dict(self._scope.get() or {})
            scope.setdefault(
                "_NO_RETURN", globals().get("_EVAL_NO_RETURN"))
            scope.update({
                "args": args, "kwargs": kwargs,
                "function": self})
            exec(compiled, scope)
            return await scope["__stored_function"](
                *args, **kwargs)

        return invoke

    async def _save(self):
        kernel = self._get_kernel()
        if kernel is None:
            return False
        return await kernel.save_module_config(
            self._CONFIG_KEY, dict(self._code))

    @staticmethod
    def _validate_name(name):
        import keyword as _keyword

        if not isinstance(name, str) \
                or not name.isidentifier() \
                or _keyword.iskeyword(name):
            raise ValueError(
                "function name must be a valid Python identifier")


_MCUB_EVAL_FUNCTION_STORE = None


async def _mcub_eval_function_store(local_vars=None):
    """Process-wide evaluator function store, loaded once;
    binds the current eval locals as the stored functions'
    scope when given."""
    global _MCUB_EVAL_FUNCTION_STORE
    if _MCUB_EVAL_FUNCTION_STORE is None:
        store = _McubEvalFunctionStore()
        await store.load()
        _MCUB_EVAL_FUNCTION_STORE = store
    if local_vars is not None:
        _MCUB_EVAL_FUNCTION_STORE.bind(local_vars)
    return _MCUB_EVAL_FUNCTION_STORE
