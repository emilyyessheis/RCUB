# ------------------------------------------------------------------
# inline mixins + bot-update handler registry + FSM
# ------------------------------------------------------------------

def _bot_update_type_value(update_type):
    value = getattr(update_type, "value", update_type)
    return str(value)


def _register_bot_update_handler(handler_id, update_type=None,
                                 handler=None, **kwargs):
    """elys InlineManager.register_bot_update_handler(handler_id,
    update_type, handler). Also accepts the hikka-compat shape
    register_bot_update_handler(handler, update_type=...).
    Handlers land in _STATE.bot_update_handlers, which the
    sidecar fires for inline_query/callback_query/
    chosen_inline_result; other types stay registered-only."""
    if callable(handler_id) and handler is None:
        handler = handler_id
        handler_id = kwargs.get("handler_id") or uuid.uuid4().hex
        if update_type is None:
            update_type = kwargs.get("update_type") or \
                kwargs.get("types") or "inline_query"
    if handler is None or not callable(handler):
        logging.getLogger("elys.inline").warning(
            "register_bot_update_handler without callable handler "
            "(handler_id=%s)", handler_id)
        return None
    types_ = update_type if isinstance(
        update_type, (list, tuple, set)) else [update_type]
    values = [_bot_update_type_value(t) for t in types_ if t]
    valid = {member.value for member in BOT_UPDATE_TYPES}
    values = [v for v in values if v in valid]
    if not values:
        logging.getLogger("elys.inline").warning(
            "Unsupported bot update type: %s (handler_id=%s)",
            update_type, handler_id)
        return None
    _STATE.bot_update_handlers = [
        entry for entry in _STATE.bot_update_handlers
        if entry.get("id") != handler_id]
    _STATE.bot_update_handlers.append({
        "handler": handler, "module": "elys.inline",
        "name": str(handler_id), "types": values,
        "id": handler_id})
    return handler_id


def _unregister_bot_update_handler(handler_id):
    before = len(_STATE.bot_update_handlers)
    _STATE.bot_update_handlers = [
        entry for entry in _STATE.bot_update_handlers
        if entry.get("id") != handler_id]
    return len(_STATE.bot_update_handlers) != before


def _patch_inline_manager_surface():
    """self.inline is the _InlineProxy singleton: give it the
    elys manager methods it lacks (bot-update registry, FSM with
    upstream semantics), guarded so sidecar implementations win."""
    if not hasattr(_INLINE, "register_bot_update_handler"):
        _INLINE.register_bot_update_handler = \
            _register_bot_update_handler
    if not hasattr(_INLINE, "unregister_bot_update_handler"):
        _INLINE.unregister_bot_update_handler = \
            _unregister_bot_update_handler
    if not hasattr(_INLINE, "fsm"):
        _INLINE.fsm = _FSM_STATES
    if getattr(_INLINE, "_rcub_elys_fsm_patched", False):
        return

    def set_fsm_state(user, state=None, **kwargs):
        if not isinstance(user, (str, int)):
            logging.getLogger("elys.inline").error(
                "Invalid type for `user` in `set_fsm_state`. "
                "Expected `str` or `int`, got %s", type(user))
            return False
        if not isinstance(state, (str, bool)):
            logging.getLogger("elys.inline").error(
                "Invalid type for `state` in `set_fsm_state`. "
                "Expected `str` or `bool`, got %s", type(state))
            return False
        if state:
            _FSM_STATES[str(user)] = state
        else:
            _FSM_STATES.pop(str(user), None)
        return True

    def get_fsm_state(user, default=False, **kwargs):
        if not isinstance(user, (str, int)):
            logging.getLogger("elys.inline").error(
                "Invalid type for `user` in `get_fsm_state`. "
                "Expected `str` or `int`, got %s", type(user))
            return False
        return _FSM_STATES.get(str(user), default)

    _INLINE.set_fsm_state = set_fsm_state
    _INLINE.get_fsm_state = get_fsm_state
    _INLINE.ss = set_fsm_state
    _INLINE.gs = get_fsm_state
    _INLINE._rcub_elys_fsm_patched = True


def _elys_inline_classes():
    """elys.inline.{core,form,gallery,list,events,utils,bot_pm,
    token_obtainment} mixins bound to the _InlineProxy singleton,
    subclassing InlineUnit like upstream."""
    proxy = _INLINE
    _patch_inline_manager_surface()

    class Form(InlineUnit):
        form = staticmethod(proxy.form)

    class Gallery(InlineUnit):
        gallery = staticmethod(proxy.gallery)

    class ListGalleryHelper:
        def __init__(self, lst):
            self._list = list(lst or [])
            self._index = 0

        def __call__(self):
            if not self._list:
                return ""
            value = self._list[self._index % len(self._list)]
            self._index += 1
            return value

        def by_index(self, index):
            return self._list[index] if self._list else ""

    class List(InlineUnit):
        list = staticmethod(proxy.list)

    class QueryGallery(InlineUnit):
        query_gallery = staticmethod(proxy.query_gallery)
        gallery = staticmethod(proxy.gallery)

    class Events(InlineUnit):
        register_bot_update_handler = staticmethod(
            _register_bot_update_handler)
        unregister_bot_update_handler = staticmethod(
            _unregister_bot_update_handler)
        check_inline_security = staticmethod(
            proxy.check_inline_security)

    class Utils(InlineUnit):
        generate_markup = staticmethod(proxy.generate_markup)
        _generate_markup = staticmethod(proxy.generate_markup)
        process_buttons = staticmethod(proxy.generate_markup)
        sanitise_text = staticmethod(proxy.sanitise_text)
        sanitize_text = staticmethod(proxy.sanitise_text)
        build_pagination = staticmethod(proxy.build_pagination)
        check_inline_security = staticmethod(
            proxy.check_inline_security)

    class BotPM(InlineUnit):
        set_fsm_state = staticmethod(proxy.set_fsm_state)
        get_fsm_state = staticmethod(proxy.get_fsm_state)
        ss = staticmethod(proxy.set_fsm_state)
        gs = staticmethod(proxy.get_fsm_state)

    class TokenObtainment(InlineUnit):
        """Inline-bot token obtainment is Rust-owned in RCUB."""
        async def _create_bot(self, *args, **kwargs):
            raise NotImplementedError(
                "elys.inline.token_obtainment: inline bot token "
                "is owned by the RCUB kernel")

        _assert_token = _create_bot
        _reassert_token = _create_bot
        _dp_revoke_token = _create_bot
        _configure_inline_bot = _create_bot

        async def _check_bot(self, username, *args, **kwargs):
            return proxy.check_bot(username)

    class InlineManager(Form, Gallery, List, QueryGallery, Events,
                        Utils, BotPM, TokenObtainment):
        """Upstream InlineManager(client, db, allmodules); here
        construction returns the singleton proxy. Class-level
        registry/FSM helpers delegate to the same surface."""
        def __new__(cls, *args, **kwargs):
            return proxy

    return (Form, Gallery, List, QueryGallery, Events, Utils,
            BotPM, TokenObtainment, ListGalleryHelper, InlineManager)
