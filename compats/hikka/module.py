# ---------------------------------------------------------------------------
# Module surface: commands/watchers dicts, translator, ui, ...
# ---------------------------------------------------------------------------

def _hh_get_members(module, ending, attribute=None, strict=False):
    result = {}
    for method_name in dir(type(module)):
        if isinstance(getattr(type(module), method_name, None),
                      property):
            continue
        method = getattr(module, method_name, None)
        if not callable(method):
            continue
        matches_ending = (method_name == ending) if strict \
            else method_name.endswith(ending)
        matches_attr = bool(attribute
                            and getattr(method, attribute, False))
        if not matches_ending and not matches_attr:
            continue
        key = (method_name.rsplit(ending, maxsplit=1)[0]
               if matches_ending else method_name).lower()
        result[key or method_name.lower()] = method
    return result


class _CompatUI:
    def __init__(self, module):
        self.main = module

    def emoji(self, key):
        themes = getattr(self.main, "THEMES", None)
        config = getattr(self.main, "config", None) or {}
        theme = config.get("theme") if hasattr(config, "get") \
            else None
        if isinstance(themes, dict):
            theme_map = themes.get(theme) \
                or themes.get("default") or {}
            if isinstance(theme_map, dict) and key in theme_map:
                return str(theme_map[key])
        try:
            value = self.main.strings[key]
            if isinstance(value, str) and "emoji" in value:
                return value
        except Exception:
            pass
        return ""


def _hh_build_ui(module):
    module_obj = sys.modules.get(type(module).__module__)
    ui_cls = getattr(module_obj,
                     "%sUI" % type(module).__name__, None)
    if callable(ui_cls):
        try:
            return ui_cls(module)
        except Exception:
            pass
    return _CompatUI(module)


def _hh_patch_module_class(cls):
    if getattr(cls, "_hh_patched", False):
        return
    cls._hh_patched = True

    def members(ending, attribute=None, strict=False):
        def getter(self):
            return _hh_get_members(self, ending, attribute, strict)

        def setter(self, _value):
            pass

        return property(getter, setter)

    cls.commands = members("cmd", "is_command")
    cls.heroku_commands = members("cmd", "is_command")
    cls.inline_handlers = members("_inline_handler",
                                  "is_inline_handler")
    cls.heroku_inline_handlers = members("_inline_handler",
                                         "is_inline_handler")
    cls.callback_handlers = members("_callback_handler",
                                    "is_callback_handler")
    cls.heroku_callback_handlers = members("_callback_handler",
                                           "is_callback_handler")
    cls.watchers = members("watcher", "is_watcher", strict=True)
    cls.heroku_watchers = members("watcher", "is_watcher",
                                  strict=True)
    cls.aiogram_watchers = members("aiogram_watcher")

    def _translator_getter(self):
        return self.__dict__.get("_hh_translator",
                                 globals().get("_translator"))

    def _translator_setter(self, value):
        object.__setattr__(self, "_hh_translator", value)

    cls.translator = property(_translator_getter, _translator_setter)

    def _api_getter(self):
        # Module-assigned api (self.api = FHetaAPI(self)) wins;
        # otherwise self.api.call(request): raw TL via client.api
        if "_hh_api" in self.__dict__:
            return self.__dict__["_hh_api"]
        client = (self.__dict__.get("client")
                  or self.__dict__.get("_client")
                  or getattr(self, "client", None))
        return getattr(client, "api", None)

    def _api_setter(self, value):
        object.__setattr__(self, "_hh_api", value)

    if "api" not in cls.__dict__:
        cls.api = property(_api_getter, _api_setter)

    def _ui_getter(self):
        ui = self.__dict__.get("_hh_ui")
        if ui is None:
            ui = _hh_build_ui(self)
            object.__setattr__(self, "_hh_ui", ui)
        return ui

    def _ui_setter(self, value):
        object.__setattr__(self, "_hh_ui", value)

    cls.ui = property(_ui_getter, _ui_setter)

    def _allclients_getter(self):
        if "_hh_allclients" in self.__dict__:
            return self.__dict__["_hh_allclients"]
        ref = getattr(self, "allmodules", None)
        return getattr(ref, "allclients", []) or []

    if "allclients" not in cls.__dict__:
        def _allclients_setter(self, value):
            object.__setattr__(self, "_hh_allclients", value)

        cls.allclients = property(_allclients_getter,
                                  _allclients_setter)

    async def request_join(self, *args, **kwargs):
        return True

    async def async_init(self):
        return None

    cls.request_join = request_join
    cls.async_init = async_init

    def create_task(self, coroutine, *, name=None):
        """Module.create_task: tracked background task, cancelled
        on unload; creating one while unloading is an error
        instead of a leaked task running against a dead module."""
        if getattr(self, "_rcub_unloading", False) \
                or getattr(self, "_unloading", False):
            coroutine.close()
            raise RuntimeError("Module is unloading")
        tasks = self.__dict__.get("_managed_tasks")
        if tasks is None:
            tasks = set()
            self.__dict__["_managed_tasks"] = tasks
        task = asyncio.ensure_future(coroutine)
        if name is not None:
            try:
                task.set_name(name)
            except Exception:
                pass
        tasks.add(task)
        task.add_done_callback(tasks.discard)
        return task

    async def inline_ready(self):
        return None

    if "create_task" not in cls.__dict__:
        cls.create_task = create_task
    if "inline_ready" not in cls.__dict__:
        cls.inline_ready = inline_ready

    # Lifecycle defaults modules call via super(): without them
    # super().client_ready()/on_dlmod()/config_complete() raised
    # AttributeError. Only add what the class does not define.
    async def client_ready(self, client=None, db=None):
        return None

    async def on_dlmod(self):
        return None

    def config_complete(self):
        return None

    async def on_lib_update(self, *args, **kwargs):
        return None

    def init(self):
        return None

    for _name, _fn in (("client_ready", client_ready),
                       ("on_dlmod", on_dlmod),
                       ("config_complete", config_complete),
                       ("on_lib_update", on_lib_update),
                       ("init", init)):
        if _name not in cls.__dict__:
            setattr(cls, _name, _fn)
    if "hikka_commands" not in cls.__dict__:
        cls.hikka_commands = cls.commands
    cls._db_owner = property(
        lambda self: getattr(self, "name", type(self).__name__))
    cls._module_name = property(
        lambda self: getattr(self, "_rcub_stem", None)
        or getattr(self, "name", type(self).__name__))


