# ---------------------------------------------------------------------------
# Decorators: doc mapping, per-kind kwargs, watcher tags, placeholder
# ---------------------------------------------------------------------------

def _hh_wrap_decorator(original, kind):
    """Wrap a shim hikka decorator so kwargs land in the
    original attribute names: __<kind>_kwargs__, ru_doc ->
    doc_ru/__doc_ru__, en_doc -> doc_en/__doc__ (registration
    reads doc/doc_ru/doc_en for .man)."""

    def factory(*args, **kwargs):
        def decorator(func):
            result = original(*args, **kwargs)(func) \
                if args or kwargs else original(func)
            func = result if callable(result) else func
            setattr(func, "__%s_kwargs__" % kind, dict(kwargs))
            if kind != "command":
                # __command_kwargs__ belongs to commands only; an
                # inline/callback decorator must not overwrite it.
                if "__command_kwargs__" in func.__dict__ \
                        and not getattr(func, "__hikka_command__",
                                        False):
                    del func.__dict__["__command_kwargs__"]
            if "ru_doc" in kwargs:
                func.__doc_ru__ = kwargs["ru_doc"]
                func.doc_ru = kwargs["ru_doc"]
            if "en_doc" in kwargs:
                func.doc_en = kwargs["en_doc"]
                if not func.__doc__:
                    func.__doc__ = kwargs["en_doc"]
            return func

        if args and callable(args[0]) and not kwargs:
            return decorator(args[0])
        return decorator

    return factory


def _hh_wrap_watcher(original):
    def factory(*args, **kwargs):
        def decorator(func):
            result = original(*args, **kwargs)(func) \
                if args or kwargs else original(func)
            func = result if callable(result) else func
            func.__watcher_tags__ = tuple(
                a for a in args if isinstance(a, str))
            return func

        if args and callable(args[0]) and not kwargs:
            return decorator(args[0])
        return decorator

    return factory


class _HikkaPlaceholder:
    """@loader.placeholder: method name becomes {name}; the
    callback is registered immediately and resolves the live
    module instance at call time (registration in the original
    happens at load, when the instance exists)."""

    def __call__(self, func=None, description=None):
        if func is None or isinstance(func, str):
            desc = func if isinstance(func, str) else description

            def decorator(fn):
                return self._register(fn, desc)

            return decorator
        return self._register(func, description)

    def _register(self, func, description=None):
        meta = list(getattr(func, "__custom_placeholders__", []))
        meta.append({"key": func.__name__,
                     "description": description})
        func.__custom_placeholders__ = meta
        func.is_placeholder = True

        async def callback(data=None, _func=func):
            for instance in list(_STATE.instances):
                bound = getattr(instance, _func.__name__, None)
                if bound is not None and getattr(
                        bound, "__func__", None) is _func:
                    try:
                        return await _maybe_await(bound(data))
                    except TypeError:
                        return await _maybe_await(bound())
            return ""

        callback.__name__ = func.__name__
        _PLACEHOLDERS[func.__name__] = {
            "module_name": None,
            "callback": callback,
            "description": description,
        }
        return func


_hh_placeholder = _HikkaPlaceholder()


async def _hh_stop_placeholder(*args, **kwargs):
    return True


