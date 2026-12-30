"""TetkoExample — tetko-compat 0.9.1 example for RCUB."""
from __future__ import annotations

from core.tetko import Module, command, watcher, callback, loop
from core.tetko import db_get, db_set
from core.tetko.decorators import rate_limit


class TetkoExample(Module):
    name = "TetkoExample"
    __compat__ = "0.9.1"
    version = "1.0.0"
    author = "@buthot"
    description = {"ru": "Пример TETKO-модуля", "en": "TETKO example"}

    config = {"greeting": "Hello!", "enabled": True}

    async def on_load(self):
        self.log.info("TetkoExample loaded")
        if db_get(self.name, "counter") is None:
            db_set(self.name, "counter", 0)

    async def on_unload(self):
        self.log.info("TetkoExample unloaded")

    @command(name="thello", aliases=["thi"], description="Say hi")
    async def hello_cmd(self, event, args):
        greeting = self.cfg.get("greeting", "Hello!")
        name = " ".join(args) if args else "world"
        await event.edit(f"{greeting}, {name}!")

    @command(name="tcounter", description="Counter")
    @rate_limit(count=10, seconds=60, ignore_owner=True)
    async def counter_cmd(self, event):
        count = db_get(self.name, "counter", 0) + 1
        db_set(self.name, "counter", count)
        await event.edit(f"Counter: {count}")

    @command(name="tmenu", description="Inline menu")
    async def menu_cmd(self, event, args):
        buttons = [[
            self.kernel.inline.make_button("Click", self._on_click),
        ]]
        await self.kernel.inline.edit(event, "Menu", buttons)

    async def _on_click(self, event):
        await self.kernel.inline.edit(event, "Clicked", [])

    @watcher()
    async def on_message(self, event):
        if (event.raw_text or "") == "tetko-spam":
            await event.delete()

    @callback()
    async def on_button(self, event):
        data = event.data.decode() if isinstance(event.data, bytes) \
            else event.data
        if data == "tetko-btn":
            await event.answer("Clicked")

    @loop(interval=3600, autostart=True)
    async def every_hour(self):
        self.log.debug("hour passed")
