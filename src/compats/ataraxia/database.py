# ------------------------------------------------------------------
# database: facade over the persisted sidecar db + asset channel
# ------------------------------------------------------------------

def _ataraxia_database_class():
    """ataraxia.database.Database(client): construction returns the
    sidecar _DB singleton, never a throwaway stub."""
    class AtaraxiaDatabase(Database):
        def __new__(cls, *args, **kwargs):
            return _DB

    AtaraxiaDatabase.__name__ = "Database"
    AtaraxiaDatabase.__qualname__ = "Database"
    return AtaraxiaDatabase


def _attach_db_asset_methods(owner_key):
    """store_asset/fetch_asset/ensure_content_channel/flush/update
    on the shared _DB instance (only where the sidecar does not
    already provide them). Assets live in the content channel
    recorded under <owner_key>.forums, upstream-style; without it
    the honest NoAssetsChannel/NoContentChannel is raised."""
    # Same exception classes the hikka compat registers on
    # rcub_modules.database (identity across dialects).
    no_assets = globals().get("NoAssetsChannel") or \
        type("NoAssetsChannel", (Exception,), {})
    no_content = globals().get("NoContentChannel") or \
        type("NoContentChannel", (Exception,), {})

    def _channel_and_topic():
        channel_id = _DB.get(owner_key + ".forums", "channel_id", None)
        if not channel_id:
            raise no_content(
                "Tried to save asset with non-existing content "
                "channel.")
        try:
            topic_id = _DB.get(
                owner_key + ".forums", "forums_cache", {})[
                    owner_key + "-userbot"]["Assets"]
        except (TypeError, KeyError):
            raise no_assets(
                "Tried to save asset to non-existing asset topic.")
        return channel_id, topic_id

    async def store_asset(message):
        channel_id, topic_id = _channel_and_topic()
        if isinstance(message, Event):
            sent = await _CLIENT.send_message(
                channel_id, message, reply_to=topic_id)
        else:
            sent = await _CLIENT.send_message(
                channel_id, file=message, force_document=True,
                message_thread_id=topic_id)
        return sent.id

    async def fetch_asset(asset_id):
        channel_id, topic_id = _channel_and_topic()
        asset = await _CLIENT.get_messages(
            channel_id, reply_to=topic_id, ids=[asset_id])
        if isinstance(asset, (list, tuple)):
            return asset[0] if asset else None
        return asset

    async def ensure_content_channel():
        channel_id = _DB.get(owner_key + ".forums", "channel_id", None)
        if channel_id:
            try:
                return await _CLIENT.get_entity(channel_id)
            except Exception:
                pass
        peer, _created = await _asset_channel(
            _CLIENT, owner_key + "-userbot", channel=True, forum=True)
        peer_id = getattr(peer, "id", None) or peer
        _DB.set(owner_key + ".forums", "channel_id", peer_id)
        return peer

    async def init():
        return None

    def flush():
        save = getattr(_DB, "save", None)
        return save() if callable(save) else True

    def update(*args, **kwargs):
        items = dict(*args, **kwargs)
        for owner, values in items.items():
            if isinstance(values, dict):
                for key, value in values.items():
                    _DB.set(owner, key, value)
            else:
                _DB.set(owner, values)

    for name, func in (("store_asset", store_asset),
                       ("fetch_asset", fetch_asset),
                       ("ensure_content_channel",
                        ensure_content_channel),
                       ("init", init), ("flush", flush),
                       ("update", update)):
        if not hasattr(_DB, name):
            setattr(_DB, name, func)
    return no_assets, no_content
