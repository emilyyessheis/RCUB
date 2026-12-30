# Dragon-Userbot (Pyrogram) example module for RCUB.
# Commands: .example_edit [text], .example_send, .example_reply
# (prefix is the RCUB prefix, whatever utils.misc.prefix binds).
from pyrogram import Client, filters
from pyrogram.types import Message
from utils.db import db
from utils.misc import modules_help, prefix
from utils.scripts import format_exc, import_library

json = import_library("json")


@Client.on_message(filters.command("example_edit", prefix) & filters.me)
async def example_edit(client: Client, message: Message):
    count = (db.get("example", "edits", 0) or 0) + 1
    db.set("example", "edits", count)
    args = " ".join(message.command[1:]) or "no args"
    await message.edit(
        "<b>dragon example</b>\n"
        "args: <code>%s</code>\n"
        "chat: <code>%s</code> (%s)\n"
        "from: <code>%s</code>\n"
        "edits: <code>%s</code>"
        % (args, message.chat.id, message.chat.type.value,
           message.from_user.id if message.from_user else None,
           count))


@Client.on_message(filters.command("example_send", prefix) & filters.me)
async def example_send(client: Client, message: Message):
    me = await client.get_me()
    sent = await client.send_message(
        message.chat.id, "sent by dragon example for @%s"
        % (me.username or me.id))
    await message.reply("sent message id: %s" % sent.id)


@Client.on_message(filters.command("example_reply", prefix) & filters.me)
async def example_reply(client: Client, message: Message):
    reply = message.reply_to_message
    if reply is None:
        await message.edit("<b>Reply to a message first</b>")
        return
    try:
        text = reply.text or reply.caption or "<media>"
        await message.edit("quoted: <code>%s</code>" % text[:200])
    except Exception as e:
        await message.edit(
            "<code>%s</code>" % format_exc(e)[-500:])


modules_help["example"] = {
    "example_edit [text]*": "edit the command message (db counter)",
    "example_send": "send a message via client.send_message",
    "example_reply [reply]*": "show the quoted message text",
}
