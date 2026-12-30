// author: @buthot
//! Python modules for RCUB: MCUB class-style modules + Hikka/Heroku compat.
//!
//! Rust spawns a `python3` sidecar. The shim script is embedded below as
//! [`SIDECAR_PY`] and written to `<dir>/.rcub_sidecar.py` on [`PyModules::start`].
//! Protocol is JSON-lines over the sidecar's stdin/stdout:
//!
//! * Rust -> sidecar: `{"type":"load_all"|"command"|"watcher"|"event"|
//!   "inline"|"callback"|"chosen"|"eval"|"set_language"|"ping", ...}`
//!   plus `{"type":"action_result","id":N,...}`. Command/watcher/event
//!   requests carry the full message dict as extra fields (`media`,
//!   `entities`, `sender`, `chat`, `reply_to`, `fwd_from`, `action`,
//!   `rich_message`, ... — the `message_json` shape from main.rs).
//! * sidecar -> Rust: `{"type":"ready","commands":[...],"modules":[...],
//!   "errors":[...]}` / `{"type":"result","text":...,"html":...,
//!   "results":[...],"outputs":[...],"actions":[...]}` /
//!   `{"type":"log","text":...}` / `{"type":"action","id":N,"action":{...}}`
//!
//! Client actions (`client.send_message`/`delete_messages`/`pin_message`/
//! `send_file`/`get_entity`/`iter_messages`/raw TL requests, ...) are RPC:
//! the sidecar sends an `action` line mid-handler and awaits the matching
//! `action_result`, which Rust produces by running the [`ActionHandler`]
//! given to [`PyModules::start_with_handler`] (main.rs wires it to the
//! grammers client). Module buttons travel as normalized rows on each
//! output; callback tokens resolve through [`PyModules::callback`].
//!
//! `dir` may be the modules directory itself or a root containing
//! `modules_loaded/`; in the latter case modules are loaded from there.
//! Module db + saved configs live in `<dir>/.rcub_db.json`.
//!
//! Environment read by the sidecar: `RCUB_PYTHON` (interpreter, Rust side),
//! `RCUB_PREFIX` (default `.`), `RCUB_LANG` (default `ru`),
//! `RCUB_OWNER_ID`, `RCUB_PY_TIMEOUT_SEC` (per-handler timeout, default 170),
//! `RCUB_LANGPACKS_DIR` (langpack YAML dir; auto-detected near the modules
//! dir / cwd when unset: `core/langpacks`, `original/core/langpacks`,
//! `langpacks`).

use serde_json::{json, Value};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;

const LOAD_TIMEOUT: Duration = Duration::from_secs(600);
const CALL_TIMEOUT: Duration = Duration::from_secs(180);
const PING_TIMEOUT: Duration = Duration::from_secs(5);

/// Executes one client action from a Python module against Telegram.
/// Input is the action object (`{"kind":"send_message","chat_id":...}`),
/// output is JSON handed back to the module (entity/message dicts, bool,
/// ...). Errors come back as Telethon-shaped exceptions in the module.
pub type ActionHandler = Arc<
    dyn Fn(Value) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send>>
        + Send
        + Sync,
>;

/// One normalized module button (MCUB `Button.inline/url/...`, Hikka
/// markup dicts and Telethon `Button` all land here).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PyButton {
    pub text: String,
    /// Callback token registered in the sidecar; resolve via
    /// [`PyModules::callback`]. At most 64 bytes, Bot-API safe.
    pub data: Option<String>,
    pub url: Option<String>,
    pub switch_inline: Option<String>,
    pub copy_text: Option<String>,
    pub style: Option<String>,
    pub icon: Option<String>,
    /// `callback|url|switch|copy|game|request_phone|request_location|
    /// request_poll|web_app|disabled|text|auth|buy|unknown`
    pub kind: Option<String>,
    /// Switch-inline in the current chat (`switch_inline_query_current_chat`)
    /// instead of the chat picker. MCUB `Button.switch` defaults to true.
    pub same_peer: bool,
    /// Rich-row alignment (`left|center|right`) when the button came from
    /// `Button.rich.row(...)`; same for every button of that row.
    pub align: Option<String>,
    pub web_app_url: Option<String>,
    pub request_title: Option<String>,
    pub quiz: bool,
    pub live_period: Option<i64>,
    pub resize: Option<bool>,
    pub selective: Option<bool>,
    /// Raw button JSON as sent by the sidecar (allow_user is enforced in
    /// the sidecar callback registry, not here).
    pub extra: Value,
}

/// One piece of handler output: an edit/reply/form the caller renders.
/// Client actions are *not* outputs — they already executed via RPC.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PyOutput {
    /// `edit` | `edit_rich` | `reply` | `inline_form` | `rich_form` |
    /// `inline` | `inline_temp` | `callback_answer` | `delete_form` |
    /// `live_edit` (already executed via RPC mid-handler; final text
    /// for pipeline/result consumers, renderers skip it)
    pub kind: String,
    pub chat_id: Option<i64>,
    pub html: String,
    pub text: String,
    pub buttons: Vec<Vec<PyButton>>,
    /// For `callback_answer`: toast text is in `text`.
    pub alert: bool,
    /// Raw module text before any HTML escaping (`text` is tag-stripped).
    pub raw_text: String,
    /// `html|markdown|none|auto` as the module asked (default `html`,
    /// the MCUB ClientProxy default). `html` is only pre-rendered for
    /// the html/auto cases; markdown/none must be parsed from `raw_text`.
    pub parse_mode: Option<String>,
    /// Serialized `formatting_entities` (`[{type,offset,length,...}]`,
    /// UTF-16 offsets), empty when the module passed none.
    pub entities: Value,
    /// Premium emoji found in the text (`tg-emoji` / `emoji` / href
    /// `tg://emoji` forms): `[{document_id,offset,length,fallback}]`
    /// with UTF-16 offsets into the plain text.
    pub premium_emoji: Value,
    /// `{msg_id, top_id, quote, quote_offset}` or null.
    pub reply_to: Value,
    pub link_preview: Option<bool>,
    pub silent: bool,
    /// Target message for edits (0/None = the command/form message).
    pub message_id: Option<i64>,
    /// Media payload for edit/reply/form (`file_*`, `media_kind`,
    /// `uploaded_token`, `webpage`, ...), null when text-only.
    pub file: Value,
    /// Rich payload for `edit_rich`/`rich_form` (`rich_html`,
    /// `rich_markdown`, `rich_message`, `rich_buttons`, `rtl`,
    /// `noautolink`, `fallback`, `files`), null otherwise.
    pub rich: Value,
    /// Form metadata: `form_id`, `ttl`, `allow_user`, `fields`,
    /// `auto_send`, `media`, ... as one JSON object (null if none).
    pub form: Value,
    /// Whole output JSON as sent by the sidecar, for fields not lifted
    /// into typed members above.
    pub extra: Value,
}

/// Running Python sidecar with the loaded user modules.
///
/// Requests are serialized through one mutex: the JSON-lines protocol has a
/// single in-flight request, so concurrent `dispatch`/`watcher` calls queue.
/// One Python-module command with its descriptions (doc/doc_ru/doc_en
/// from the @command decorator), for iload/man rendering.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PyCommandMeta {
    pub name: String,
    pub module: String,
    pub stem: String,
    pub channel: String,
    pub aliases: Vec<String>,
    pub doc: String,
    pub doc_ru: String,
    pub doc_en: String,
}

/// Command dispatch outcome: `found=false` = no such command in any
/// channel (caller may fall through to system/builtin), `denied=true`
/// = command exists but security/owner/permission gate refused it
/// (caller must NOT fall through: it would run the system namesake).
#[derive(Debug, Clone, Default)]
pub struct PyDispatch {
    pub found: bool,
    pub denied: bool,
    pub outputs: Vec<PyOutput>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PyModuleMeta {
    pub name: String,
    pub stem: String,
    pub author: String,
    pub version: String,
    pub description: String,
    pub banner: String,
    pub framework: String,
    pub style: String,
}

pub struct PyModules {
    inner: Arc<Mutex<Inner>>,
    commands: Arc<RwLock<Vec<String>>>,
    command_meta: Arc<RwLock<Vec<PyCommandMeta>>>,
    module_meta: Arc<RwLock<Vec<PyModuleMeta>>>,
    modules: Arc<RwLock<Vec<String>>>,
    load_errors: Arc<RwLock<Vec<String>>>,
    conflicts: Arc<RwLock<Vec<String>>>,
    watcher_count: Arc<RwLock<usize>>,
    event_handler_count: Arc<RwLock<usize>>,
    event_types: Arc<RwLock<Vec<String>>>,
    handler: Arc<RwLock<Option<ActionHandler>>>,
}

struct Inner {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    stdout: Option<BufReader<ChildStdout>>,
    modules_dir: PathBuf,
    base_dir: PathBuf,
    script: PathBuf,
    db: PathBuf,
    /// Per-instance sidecar env overrides (tests: fake pip via
    /// RCUB_PYTHON without mutating the process-global env, which
    /// parallel sidecar tests would inherit).
    env: Vec<(String, String)>,
}

impl PyModules {
    /// Write the shim to `<dir>/.rcub_sidecar.py`, spawn `python3` and load
    /// every `*.py` module from `dir` (or `dir/modules_loaded` if present).
    /// Per-file load errors do not fail startup; see [`PyModules::load_errors`].
    pub async fn start(dir: &str) -> Result<PyModules, String> {
        Self::start_with_handler(dir, None).await
    }

    /// Like [`PyModules::start`], with the client-action executor wired
    /// before modules load (their `on_load`/`client_ready` may already
    /// call `client.get_me()` etc.).
    pub async fn start_with_handler(
        dir: &str,
        handler: Option<ActionHandler>,
    ) -> Result<PyModules, String> {
        Self::start_with_env(dir, handler, Vec::new()).await
    }

    /// Like [`PyModules::start_with_handler`], with extra env vars
    /// set only for this sidecar process (and its respawns).
    pub async fn start_with_env(
        dir: &str,
        handler: Option<ActionHandler>,
        env: Vec<(String, String)>,
    ) -> Result<PyModules, String> {
        let base_dir = PathBuf::from(dir);
        // Sidecar + compat file sync in one blocking task: nine
        // sequential tokio::fs round-trips (each a blocking-pool
        // hop) sat in front of the python spawn on every restart.
        // Size pre-check skips reading a file that cannot match.
        let modules_dir = {
            let base_dir = base_dir.clone();
            tokio::task::spawn_blocking(move || {
                sync_sidecar_files(&base_dir)
            })
            .await
            .map_err(|e| format!("pymodules: sidecar sync task: {e}"))??
        };
        let script = base_dir.join(".rcub_sidecar.py");
        let db = base_dir.join(".rcub_db.json");
        let (child, stdin, stdout) =
            spawn_sidecar(&script, &modules_dir, &db, &env).await?;
        let this = PyModules {
            inner: Arc::new(Mutex::new(Inner {
                child: Some(child),
                stdin: Some(stdin),
                stdout: Some(stdout),
                modules_dir,
                base_dir: base_dir.clone(),
                script,
                db,
                env,
            })),
            commands: Arc::new(RwLock::new(Vec::new())),
            command_meta: Arc::new(RwLock::new(Vec::new())),
            module_meta: Arc::new(RwLock::new(Vec::new())),
            modules: Arc::new(RwLock::new(Vec::new())),
            load_errors: Arc::new(RwLock::new(Vec::new())),
            conflicts: Arc::new(RwLock::new(Vec::new())),
            watcher_count: Arc::new(RwLock::new(0)),
            event_handler_count: Arc::new(RwLock::new(0)),
            event_types: Arc::new(RwLock::new(Vec::new())),
            handler: Arc::new(RwLock::new(handler)),
        };
        this.load_all().await?;
        Ok(this)
    }

    /// Command names + aliases registered by Python modules, sorted.
    pub fn commands(&self) -> Vec<String> {
        self.commands.read().map(|v| v.clone()).unwrap_or_default()
    }

    /// Python-module commands with descriptions, sorted by name.
    pub fn command_meta(&self) -> Vec<PyCommandMeta> {
        self.command_meta.read().map(|v| v.clone()).unwrap_or_default()
    }

    pub fn module_meta(&self) -> Vec<PyModuleMeta> {
        self.module_meta.read().map(|v| v.clone()).unwrap_or_default()
    }

    /// Names of successfully loaded Python modules.
    pub fn modules(&self) -> Vec<String> {
        self.modules.read().map(|v| v.clone()).unwrap_or_default()
    }

    /// `"<file>: <error>"` lines from the last load, empty when clean.
    pub fn load_errors(&self) -> Vec<String> {
        self.load_errors
            .read()
            .map(|v| v.clone())
            .unwrap_or_default()
    }

    /// Duplicate-command conflicts from the last load
    /// ("command 'x' from A replaces B").
    pub fn conflicts(&self) -> Vec<String> {
        self.conflicts.read().map(|v| v.clone()).unwrap_or_default()
    }

    /// Watchers registered; with no newmessage/chataction event
    /// handlers either, main can skip watcher dispatch entirely.
    pub fn watcher_count(&self) -> usize {
        self.watcher_count.read().map(|v| *v).unwrap_or(0)
    }

    pub fn event_handler_count(&self) -> usize {
        self.event_handler_count.read().map(|v| *v).unwrap_or(0)
    }

    /// Canonical event types modules registered handlers for
    /// (`newmessage`, `messageedited`, `messagedeleted`, `chataction`,
    /// `raw`, ...), sorted. Lets main skip serializing updates nobody
    /// listens to (e.g. raw TL) — see [`PyModules::event`].
    pub fn event_types(&self) -> Vec<String> {
        self.event_types
            .read()
            .map(|v| v.clone())
            .unwrap_or_default()
    }

    /// Run a Python command handler. `name` without prefix, `args` is the
    /// text after the command, `text` the full message text. Returns the
    /// HTML the handler produced via edit/reply/send_message (joined with
    /// blank lines), or `None` when no such command / no output / the
    /// sidecar is dead. Handler exceptions come back as an error HTML text.
    pub async fn dispatch(
        &self,
        name: &str,
        args: &str,
        text: &str,
        chat_id: i64,
        sender_id: i64,
    ) -> Option<String> {
        self.dispatch_full(name, args, text, chat_id, sender_id, 0)
            .await
            .map(|outs| join_html(&outs))
            .filter(|s| !s.trim().is_empty())
    }

    /// Full command dispatch: outputs with buttons, `message_id` of the
    /// command message (modules delete/pin/edit it). `None` = no such
    /// command or sidecar dead; `Some(vec![])` = ran, produced no output
    /// (client actions may still have executed via RPC).
    pub async fn dispatch_full(
        &self,
        name: &str,
        args: &str,
        text: &str,
        chat_id: i64,
        sender_id: i64,
        message_id: i64,
    ) -> Option<Vec<PyOutput>> {
        self.dispatch_full_extra(
            name,
            args,
            text,
            chat_id,
            sender_id,
            message_id,
            json!({}),
        )
        .await
    }

    /// [`PyModules::dispatch_full`] with the full message dict attached:
    /// `extra` is the `message_json` shape (`media`/`photo`/`document`/…,
    /// `entities`, `sender`, `chat`, `reply_to`, `fwd_from`, `grouped_id`,
    /// `date`, `mentioned`, `via_bot_id`, `action`, `rich_message`,
    /// `is_channel`/`is_group`, …) so command handlers see
    /// `event.media`/`event.entities`/`event.get_reply_message()` exactly
    /// like watchers do. Core fields (`name`/`args`/`text`/`chat_id`/
    /// `sender_id`/`message_id`) win over `extra`; `outgoing` is taken
    /// from `extra` when present (admin/sudo copy commands), else true.
    pub async fn dispatch_full_extra(
        &self,
        name: &str,
        args: &str,
        text: &str,
        chat_id: i64,
        sender_id: i64,
        message_id: i64,
        extra: Value,
    ) -> Option<Vec<PyOutput>> {
        let status = self
            .dispatch_status_extra(name, args, text, chat_id, sender_id,
                                   message_id, extra)
            .await;
        if status.found {
            Some(status.outputs)
        } else {
            None
        }
    }

    /// [`PyModules::dispatch_full_extra`] with found/denied status, so
    /// py-first dispatch does not need the (stale, regex-blind)
    /// command-name cache as a gate.
    pub async fn dispatch_status_extra(
        &self,
        name: &str,
        args: &str,
        text: &str,
        chat_id: i64,
        sender_id: i64,
        message_id: i64,
        extra: Value,
    ) -> PyDispatch {
        if name.is_empty() {
            return PyDispatch::default();
        }
        let req = req_command_extra(name, args, text, chat_id, sender_id, message_id, &extra);
        match self.request(&req, CALL_TIMEOUT).await {
            Ok(v) => PyDispatch {
                // Old sidecars without the field: outputs = found.
                found: v.get("found").and_then(Value::as_bool)
                    .unwrap_or(true),
                denied: v.get("denied").and_then(Value::as_bool)
                    .unwrap_or(false),
                outputs: result_outputs(&v),
            },
            Err(e) => {
                eprintln!("[pymodules] dispatch {name}: {e}");
                PyDispatch::default()
            }
        }
    }

    /// Dispatch on an explicit channel: "command" (owner prefix,
    /// default), "guest" (@bot <cmd> guest mode) or "bot" (/cmd to
    /// the inline bot). Channels are isolated in the sidecar: a
    /// guest/bot-only handler never runs via the owner prefix and an
    /// owner command never runs via guest/bot (original registries:
    /// command_handlers / guest_handler / bot_command_handlers).
    pub async fn dispatch_channel(
        &self,
        channel: &str,
        name: &str,
        args: &str,
        text: &str,
        chat_id: i64,
        sender_id: i64,
        message_id: i64,
        extra: Value,
    ) -> PyDispatch {
        let mut extra = extra;
        extra["channel"] = json!(channel);
        self.dispatch_status_extra(name, args, text, chat_id, sender_id,
                                   message_id, extra).await
    }

    /// Offer a message to every Python watcher whose tags match.
    /// Returns one HTML string per watcher output (edit/reply/send).
    /// Direct Hotaru compat dispatch for `.im` (.hmod/.hkernel/.hbk):
    /// bypasses the command registry so a user module that happens to
    /// define `ld`/`hbackup` cannot steal package installation.
    pub async fn hotaru_compat(
        &self,
        name: &str,
        args: &str,
        text: &str,
        chat_id: i64,
        sender_id: i64,
        message_id: i64,
        extra: Value,
    ) -> Option<Vec<PyOutput>> {
        let mut req = req_command_extra(name, args, text, chat_id, sender_id, message_id, &extra);
        req["type"] = json!("hotaru_compat");
        match self.request(&req, CALL_TIMEOUT).await {
            Ok(v) => Some(result_outputs(&v)),
            Err(e) => {
                eprintln!("[pymodules] hotaru_compat {name}: {e}");
                None
            }
        }
    }

    pub async fn watcher(
        &self,
        text: &str,
        chat_id: i64,
        sender_id: i64,
        outgoing: bool,
    ) -> Vec<String> {
        self.watcher_full(text, chat_id, sender_id, outgoing, 0, json!({}))
            .await
            .into_iter()
            .map(|o| o.html)
            .filter(|s| !s.trim().is_empty())
            .collect()
    }

    /// Watchers with message metadata. `extra` may carry `grouped_id`,
    /// `reply_to_msg_id`, `fwd_from` (`{"channel_post":N,"from_id":ID}`),
    /// `is_channel`, `media` — passed through to the event object.
    pub async fn watcher_full(
        &self,
        text: &str,
        chat_id: i64,
        sender_id: i64,
        outgoing: bool,
        message_id: i64,
        extra: Value,
    ) -> Vec<PyOutput> {
        let mut req = req_watcher(text, chat_id, sender_id, outgoing);
        req["message_id"] = json!(message_id);
        if let (Some(obj), Some(extra)) = (req.as_object_mut(), extra.as_object()) {
            for (k, v) in extra {
                obj.insert(k.clone(), v.clone());
            }
        }
        match self.request(&req, CALL_TIMEOUT).await {
            Ok(v) => result_outputs(&v),
            Err(e) => {
                eprintln!("[pymodules] watcher: {e}");
                Vec::new()
            }
        }
    }

    /// Run the callback handler behind a button token (inline-bot
    /// callback_query `data`). Outputs are edits/toasts for the form.
    pub async fn callback(
        &self,
        token: &str,
        chat_id: i64,
        sender_id: i64,
        message_id: i64,
        inline_message_id: Option<&str>,
    ) -> Vec<PyOutput> {
        let req = json!({
            "type": "callback", "token": token, "chat_id": chat_id,
            "sender_id": sender_id, "message_id": message_id,
            "inline_message_id": inline_message_id,
        });
        match self.request(&req, CALL_TIMEOUT).await {
            Ok(v) => result_outputs(&v),
            Err(e) => {
                eprintln!("[pymodules] callback: {e}");
                Vec::new()
            }
        }
    }

    /// Run a module inline handler (`@inline` / `*_inline_handler`) for an
    /// inline query; outputs are the articles to answer with.
    pub async fn inline(
        &self,
        query: &str,
        chat_id: i64,
        sender_id: i64,
    ) -> Vec<PyOutput> {
        let req = json!({
            "type": "inline", "query": query, "chat_id": chat_id,
            "sender_id": sender_id,
        });
        match self.request(&req, CALL_TIMEOUT).await {
            Ok(v) => result_outputs(&v),
            Err(e) => {
                eprintln!("[pymodules] inline: {e}");
                Vec::new()
            }
        }
    }

    /// Chosen inline result for a `Button.input`/`inline_temp` temp:
    /// runs the registered handler with the typed text. `extra` may
    /// carry `temp_id`, `query`, `typed_text`, `inline_message_id`.
    pub async fn chosen(
        &self,
        chat_id: i64,
        sender_id: i64,
        message_id: i64,
        extra: Value,
    ) -> Vec<PyOutput> {
        let mut req = json!({
            "type": "chosen", "chat_id": chat_id,
            "sender_id": sender_id, "message_id": message_id,
        });
        if let (Some(obj), Some(extra)) = (req.as_object_mut(), extra.as_object()) {
            for (k, v) in extra {
                obj.insert(k.clone(), v.clone());
            }
        }
        match self.request(&req, CALL_TIMEOUT).await {
            Ok(v) => result_outputs(&v),
            Err(e) => {
                eprintln!("[pymodules] chosen: {e}");
                Vec::new()
            }
        }
    }

    /// Deliver a non-message update to module event handlers
    /// (`@event(...)` / `register.event(...)` / Hikka `@on` /
    /// `@raw_handler` / `client.on(events.X(...))`).
    ///
    /// `event_type` accepts the original aliases: `newmessage|message`,
    /// `messageedited|edited`, `messagedeleted|deleted`,
    /// `messageread|read`, `userupdate|user`, `chataction|action`,
    /// `joinrequest|request`, `album`, `inlinequery|inline`,
    /// `callbackquery|callback`, `raw|custom` (case-insensitive).
    /// `extra` is merged into the request; expected shapes:
    ///
    /// * edited/chataction/album: the full message dict (as in
    ///   [`PyModules::dispatch_full_extra`]); album adds
    ///   `messages: [message dict, ...]`, chataction adds
    ///   `action: "ChatAddUser"` or `action: {"type": "...",
    ///   "user_joined": true, "users": [...], "new_title": ...}`.
    /// * deleted: `{"deleted_ids": [..], "chat_id": ..,
    ///   "channel_id": ..}` (`channel_id` bare, for channel deletes).
    /// * read: `{"chat_id": .., "max_id": .., "inbox": true}`.
    /// * userupdate: `{"user_id": .., "chat_id": .., "typing": true}` /
    ///   `{"status": {...}}`.
    /// * joinrequest: `{"chat_id": .., "user_id": .., "sender": {...}}`.
    /// * inlinequery/callbackquery: `{"query"|"data": .., "sender_id": ..,
    ///   "chat_id": .., "message_id": .., "bot_client": true}`.
    /// * raw: `{"raw": {"__type__": "UpdateDeleteMessages", ...fields},
    ///   "chat_id": .., "sender_id": ..}` — handlers filter by TL type
    ///   name (`types=`); a `raw` block on any other event type also
    ///   fans out to raw handlers, like Telethon.
    ///
    /// New messages are the exception: send them through
    /// [`PyModules::watcher_full`] only — it already delivers to
    /// watchers *and* `newmessage` event handlers (plus `chataction`
    /// handlers when the message carries an `action`), so calling
    /// `event("newmessage", ...)` for the same update would double-fire.
    /// Pass `"bot_client": true` in `extra` for bot-client updates so
    /// `bot_client=True` registrations match (enforced only when the key
    /// is present). Outputs are handler edits/replies, as with watchers.
    pub async fn event(&self, event_type: &str, extra: Value) -> Vec<PyOutput> {
        let req = req_event(event_type, &extra);
        match self.request(&req, CALL_TIMEOUT).await {
            Ok(v) => result_outputs(&v),
            Err(e) => {
                eprintln!("[pymodules] event {event_type}: {e}");
                Vec::new()
            }
        }
    }

    /// Python evaluator (`.py`): runs `code` inside the sidecar with the
    /// original evaluator locals — `client`/`c`, `kernel`/`k`, `me`,
    /// `r` (reply message) + `r_text`/`r_html`, `m`/`event`, `bot`,
    /// `self`, `loader`, `utils`, `asyncio`, `telethon`, `Button`,
    /// `events`, `pipe_input`/`_`, `start_time`. Top-level `await` and
    /// `return` work; the last expression is the return value.
    ///
    /// `extra` is the command message dict (as in
    /// [`PyModules::dispatch_full_extra`]) plus optional `reply`
    /// (message dict of the replied-to message), `me` (entity dict) and
    /// `pipe_input`. Without `reply`, the sidecar fetches it via RPC
    /// when `reply_to_msg_id` is set; without `me` it calls `get_me`.
    ///
    /// Returns handler outputs (edits/replies the code itself made)
    /// followed by one `kind == "eval"` output whose `text` is
    /// stdout + formatted return value (or the traceback) and whose
    /// `extra` carries `stdout`, `result`, `has_return`, `error`,
    /// `traceback`, `elapsed_ms` for the caller's card design.
    pub async fn eval_py(&self, code: &str, extra: Value) -> Vec<PyOutput> {
        let req = req_eval(code, &extra);
        match self.request(&req, CALL_TIMEOUT).await {
            Ok(v) => result_outputs(&v),
            Err(e) => {
                eprintln!("[pymodules] eval: {e}");
                Vec::new()
            }
        }
    }

    /// Switch the sidecar language: langpack strings, module
    /// `self.strings` locales and `kernel.lang` follow, every module's
    /// `on_language_change(new_lang)` runs. Returns outputs those hooks
    /// produced (usually none). Also reloads langpack YAML from disk,
    /// so it doubles as `reloadlang` for Python modules.
    /// Switch the sidecar command prefix live: `_PREFIX`, kernel
    /// prefix/config and module `get_prefix()` follow without a
    /// sidecar restart, so Python modules see the new prefix.
    pub async fn set_prefix(&self, prefix: &str) {
        let req = json!({"type": "set_prefix", "prefix": prefix});
        if let Err(e) = self.request(&req, CALL_TIMEOUT).await {
            eprintln!("[pymodules] set_prefix {prefix}: {e}");
        }
    }

    pub async fn set_language(&self, lang: &str) -> Vec<PyOutput> {
        let req = json!({"type": "set_language", "lang": lang});
        match self.request(&req, CALL_TIMEOUT).await {
            Ok(v) => result_outputs(&v),
            Err(e) => {
                eprintln!("[pymodules] set_language {lang}: {e}");
                Vec::new()
            }
        }
    }

    /// True when the sidecar answers a ping.
    pub async fn ping(&self) -> bool {
        match self.request(&req_ping(), PING_TIMEOUT).await {
            Ok(v) => v.get("text").and_then(Value::as_str) == Some("pong"),
            Err(_) => false,
        }
    }

    /// Re-scan the modules directory and reload everything (respawning the
    /// sidecar first if it died). Returns the new command list.
    pub async fn reload(&self) -> Result<Vec<String>, String> {
        self.respawn_if_dead().await?;
        if let Err(first) = self.load_all().await {
            // Dead/desynced sidecar: respawn once and retry, so the
            // first .im after a sidecar crash installs instead of
            // rolling back and only the rollback reload resurrecting.
            eprintln!("[pymodules] reload failed ({first}); respawning");
            self.respawn_force().await?;
            self.load_all().await?;
        }
        Ok(self.commands())
    }

    async fn respawn_if_dead(&self) -> Result<(), String> {
        let mut inner = self.inner.lock().await;
        if inner.child.is_none() {
            // Archive unpacked over a live process: respawn must
            // pick up the new sidecar/compat generation, not the
            // files from process start.
            let _ = sync_sidecar_files(&inner.base_dir);
            let (child, stdin, stdout) =
                spawn_sidecar(&inner.script, &inner.modules_dir, &inner.db,
                              &inner.env).await?;
            inner.child = Some(child);
            inner.stdin = Some(stdin);
            inner.stdout = Some(stdout);
        }
        Ok(())
    }

    async fn respawn_force(&self) -> Result<(), String> {
        let mut inner = self.inner.lock().await;
        if let Some(mut child) = inner.child.take() {
            let _ = child.kill().await;
        }
        inner.stdin = None;
        inner.stdout = None;
        let _ = sync_sidecar_files(&inner.base_dir);
        let (child, stdin, stdout) =
            spawn_sidecar(&inner.script, &inner.modules_dir, &inner.db,
                              &inner.env).await?;
        inner.child = Some(child);
        inner.stdin = Some(stdin);
        inner.stdout = Some(stdout);
        Ok(())
    }

    async fn load_all(&self) -> Result<(), String> {
        let v = match self.request(&req_load_all(), LOAD_TIMEOUT).await {
            Ok(v) => v,
            Err(e) => {
                // Do not keep serving the previous registry in
                // man/addalias when the sidecar is gone.
                if let Ok(mut c) = self.commands.write() { c.clear(); }
                if let Ok(mut m) = self.command_meta.write() { m.clear(); }
                if let Ok(mut m) = self.modules.write() { m.clear(); }
                if let Ok(mut w) = self.watcher_count.write() { *w = 0; }
                return Err(e);
            }
        };
        if v.get("type").and_then(Value::as_str) != Some("ready") {
            return Err(format!("pymodules: expected ready, got {v}"));
        }
        self.apply_ready(&v);
        Ok(())
    }

    /// Refresh commands/module meta without reloading modules
    /// (Hotaru install/enable/remove syncs the sidecar registry).
    pub async fn refresh_meta(&self) {
        if let Ok(v) = self.request(
            &json!({"type": "meta"}), PING_TIMEOUT).await {
            if v.get("type").and_then(Value::as_str) == Some("ready") {
                self.apply_ready(&v);
            }
        }
    }

    fn apply_ready(&self, v: &Value) {
        if let Ok(mut c) = self.commands.write() {
            *c = str_array(v, "commands");
        }
        if let Ok(mut m) = self.command_meta.write() {
            *m = v.get("command_meta").and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(|e| {
                    let name = e.get("name")?.as_str()?.to_string();
                    let get = |k: &str| e.get(k).and_then(Value::as_str)
                        .unwrap_or_default().to_string();
                    Some(PyCommandMeta {
                        name, module: get("module"), stem: get("stem"),
                        channel: {
                            let c = get("channel");
                            if c.is_empty() { "command".into() } else { c }
                        },
                        aliases: e.get("alias").and_then(Value::as_array)
                            .map(|a| a.iter()
                                .filter_map(|x| x.as_str().map(str::to_string))
                                .collect())
                            .unwrap_or_default(),
                        doc: get("doc"),
                        doc_ru: get("doc_ru"), doc_en: get("doc_en"),
                    })
                }).collect())
                .unwrap_or_default();
        }
        if let Ok(mut m) = self.module_meta.write() {
            *m = v.get("module_meta").and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(|e| {
                    let get = |k: &str| e.get(k).and_then(Value::as_str)
                        .unwrap_or_default().to_string();
                    let name = get("name");
                    if name.is_empty() { return None; }
                    Some(PyModuleMeta {
                        name, stem: get("stem"), author: get("author"),
                        version: get("version"),
                        description: get("description"),
                        banner: get("banner"),
                        framework: get("framework"),
                        style: get("style"),
                    })
                }).collect())
                .unwrap_or_default();
        }
        if let Ok(mut m) = self.modules.write() {
            *m = str_array(v, "modules");
        }
        if let Ok(mut e) = self.load_errors.write() {
            *e = str_array(v, "errors");
        }
        if let Ok(mut e) = self.event_types.write() {
            *e = str_array(v, "events");
        }
        if let Ok(mut c) = self.conflicts.write() {
            *c = str_array(v, "conflicts");
        }
        if let Ok(mut w) = self.watcher_count.write() {
            *w = v.get("watchers").and_then(Value::as_u64).unwrap_or(0)
                as usize;
        }
        if let Ok(mut w) = self.event_handler_count.write() {
            *w = v.get("event_handlers").and_then(Value::as_u64)
                .unwrap_or(0) as usize;
        }
    }

    async fn request(&self, req: &Value, timeout: Duration) -> Result<Value, String> {
        let handler = self.handler.read().ok().and_then(|h| h.clone());
        let first = {
            let mut inner = self.inner.lock().await;
            request_locked(&mut inner, req, timeout, handler.as_ref()).await
        };
        match first {
            Err(e) if e.contains("sidecar is dead") => {
                // Nothing was sent: respawn, reload modules, retry once.
                // (A crash mid-handler is not retried: side effects.)
                self.respawn_if_dead().await?;
                if req.get("type").and_then(Value::as_str) != Some("load_all") {
                    Box::pin(self.load_all()).await?;
                }
                let mut inner = self.inner.lock().await;
                request_locked(&mut inner, req, timeout, handler.as_ref()).await
            }
            other => other,
        }
    }
}

/// Write the embedded sidecar + compat files when changed (so
/// bytecode caches stay valid), create base/modules dirs, return
/// the modules dir. Each compat is its own folder: compats/<name>/
/// next to the sidecar (sources src/compats/<name>/). Hotaru compat
/// lives there too, never as a HotaruMCUB.py user module.
fn sync_sidecar_files(base_dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(base_dir).map_err(|e| {
        format!("pymodules: cannot create {}: {e}", base_dir.display())
    })?;
    let modules_dir = resolve_modules_dir(base_dir);
    std::fs::create_dir_all(&modules_dir).map_err(|e| {
        format!("pymodules: cannot create {}: {e}", modules_dir.display())
    })?;
    let write_if_stale = |path: &Path, content: &str| -> Result<(), String> {
        let stale = match std::fs::metadata(path) {
            Ok(meta) if meta.len() == content.len() as u64 => {
                std::fs::read_to_string(path)
                    .map(|s| s != content)
                    .unwrap_or(true)
            }
            _ => true,
        };
        if stale {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    format!("pymodules: cannot create {}: {e}",
                            parent.display())
                })?;
            }
            std::fs::write(path, content).map_err(|e| {
                format!("pymodules: cannot write {}: {e}", path.display())
            })?;
        }
        Ok(())
    };
    // Stamp carries the embedded content hashes, never lengths
    // alone: a same-size edit (the common case in fast iteration)
    // used to leave the old sidecar/compat generation on the
    // device forever, and modules then silently failed to register
    // against a mismatched base class. v3 also records each synced
    // file's size+mtime_ns, so a restart where the generation is
    // unchanged only stats the files instead of reading+hashing
    // ~1.4 MB of sidecar+compats before the python spawn. Any
    // mismatch (new generation, edited/truncated/missing file)
    // falls into the full heal path, which re-hashes on disk.
    fn fnv(bytes: &[u8]) -> u64 {
        let mut h: u64 = 0xcbf29ce484222325;
        for b in bytes {
            h ^= *b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        h
    }
    fn file_stamp(path: &Path) -> Option<String> {
        let meta = std::fs::metadata(path).ok()?;
        let mtime_ns = meta.modified().ok()?
            .duration_since(std::time::UNIX_EPOCH).ok()?
            .as_nanos();
        Some(format!("{}:{}", meta.len(), mtime_ns))
    }
    // (disk path, embedded content) for the sidecar + every compat.
    let mut sync_files: Vec<(PathBuf, &str, String)> = vec![(
        base_dir.join(".rcub_sidecar.py"),
        SIDECAR_PY,
        format!("{:016x}", fnv(SIDECAR_PY.as_bytes())),
    )];
    for (rel, content) in COMPAT_FILES {
        sync_files.push((
            base_dir.join("compats").join(rel),
            content,
            format!("{:016x}", fnv(content.as_bytes())),
        ));
    }
    let stamp_path = base_dir.join(".rcub_sidecar.stamp");
    let stamp_ok = std::fs::read_to_string(&stamp_path)
        .map(|saved| {
            let mut parts = saved.trim().split(',');
            if parts.next() != Some("v3") {
                return false;
            }
            sync_files.iter().all(|(path, _content, hash)| {
                match parts.next() {
                    Some(entry) => {
                        let mut fields = entry.split(':');
                        fields.next() == Some(hash.as_str())
                            && file_stamp(path).as_deref()
                                == Some(&entry[hash.len() + 1..])
                    }
                    None => false,
                }
            }) && parts.next().is_none()
        })
        .unwrap_or(false);
    if !stamp_ok {
        let mut rewrote = false;
        for (path, content, hash) in &sync_files {
            // Heal only files whose on-disk hash differs; a stamp
            // format migration must not rewrite (and recompile)
            // the whole generation.
            let disk_ok = std::fs::read(path)
                .map(|b| format!("{:016x}", fnv(&b)) == *hash)
                .unwrap_or(false);
            if !disk_ok {
                write_if_stale(path, content)?;
                rewrote = true;
            }
        }
        if rewrote {
            // Bytecode of the previous generation must not shadow
            // the freshly synced sources (pyc validation is
            // mtime+size).
            let _ = std::fs::remove_dir_all(base_dir.join("__pycache__"));
            if let Ok(entries) = std::fs::read_dir(base_dir.join("compats")) {
                for entry in entries.flatten() {
                    let _ = std::fs::remove_dir_all(
                        entry.path().join("__pycache__"));
                }
            }
        }
        let mut stamp = String::from("v3");
        for (path, _content, hash) in &sync_files {
            stamp.push_str(&format!(
                ",{hash}:{}",
                file_stamp(path).unwrap_or_default()));
        }
        let _ = std::fs::write(&stamp_path, &stamp);
    }
    Ok(modules_dir)
}

fn resolve_modules_dir(base: &Path) -> PathBuf {
    let sub = base.join("modules_loaded");
    if sub.is_dir() {
        sub
    } else {
        base.to_path_buf()
    }
}

/// Langpack YAML dir for the sidecar (`core.langpacks` in modules):
/// next to the sidecar script / modules dir / cwd, in the layouts RCUB
/// ships (`core/langpacks`) and develops in (`original/core/langpacks`).
fn find_langpacks_dir(script: &Path, modules_dir: &Path) -> Option<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(parent) = script.parent() {
        roots.push(parent.to_path_buf());
    }
    roots.push(modules_dir.to_path_buf());
    if let Some(parent) = modules_dir.parent() {
        roots.push(parent.to_path_buf());
    }
    if let Ok(cwd) = std::env::current_dir() {
        roots.push(cwd);
    }
    for root in roots {
        for rel in ["core/langpacks", "original/core/langpacks", "langpacks"] {
            let dir = root.join(rel);
            if dir.join("ru.yaml").is_file() || dir.join("en.yaml").is_file() {
                return Some(dir);
            }
        }
    }
    None
}

async fn spawn_sidecar(
    script: &Path,
    modules_dir: &Path,
    db: &Path,
    env: &[(String, String)],
) -> Result<(Child, ChildStdin, BufReader<ChildStdout>), String> {
    // RCUB_PYTHON wins; else an activated venv's python (the
    // interpreter MCUB ran under, where the user pip-installed
    // module deps like py-tgcalls/ntgcalls) beats a bare PATH
    // python3 that cannot see the venv's site-packages. The
    // sidecar also appends venv/user site-packages to sys.path
    // for the not-activated case.
    let venv_python = env
        .iter()
        .find(|(k, _)| k == "VIRTUAL_ENV")
        .map(|(_, v)| v.clone())
        .or_else(|| std::env::var("VIRTUAL_ENV").ok())
        .and_then(|venv| {
            let root = Path::new(&venv);
            [root.join("bin").join("python3"),
             root.join("bin").join("python"),
             root.join("Scripts").join("python.exe")]
                .into_iter()
                .find(|p| p.is_file())
                .map(|p| p.to_string_lossy().into_owned())
        });
    let python = env
        .iter()
        .find(|(k, _)| k == "RCUB_PYTHON")
        .map(|(_, v)| v.clone())
        .or_else(|| std::env::var("RCUB_PYTHON").ok())
        .or(venv_python)
        .unwrap_or_else(|| "python3".to_string());
    let mut command = Command::new(&python);
    // Import the sidecar through importlib instead of running it as
    // __main__ script: SourceFileLoader then reuses __pycache__
    // bytecode across restarts (441 KB source parse on a phone was
    // a visible slice of Modules time). Cache invalidates itself on
    // mtime/size/python-version change.
    command
        .arg("-u")
        .arg("-c")
        .arg("import importlib.util,sys; p=sys.argv[1]; del sys.argv[1]; \
              spec=importlib.util.spec_from_file_location('__main__',p); \
              m=importlib.util.module_from_spec(spec); \
              sys.modules['__main__']=m; spec.loader.exec_module(m)")
        .arg(script)
        .arg(modules_dir)
        .arg(db);
    for (key, value) in env {
        command.env(key, value);
    }
    if std::env::var_os("RCUB_LANGPACKS_DIR").is_none() {
        if let Some(dir) = find_langpacks_dir(script, modules_dir) {
            command.env("RCUB_LANGPACKS_DIR", dir);
        }
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("pymodules: cannot spawn {python}: {e}"))?;
    let stdin = child.stdin.take().ok_or("pymodules: no sidecar stdin")?;
    let stdout = child.stdout.take().ok_or("pymodules: no sidecar stdout")?;
    if let Some(stderr) = child.stderr.take() {
        tokio::spawn(async move {
            let mut reader = BufReader::new(stderr);
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        // Terminal stays quiet like MCUB: drop known
                        // noise (cryptg hint, deprecation warnings,
                        // module info/loaded chatter), keep errors.
                        let t = line.trim();
                        let noisy = t.contains("cryptg is not installed")
                            || t.contains("DeprecationWarning")
                            || t.contains("UserWarning")
                            || t.starts_with("from .telegramclient")
                            || t.contains("] info:")
                            || t.starts_with("loaded ")
                            || t.contains("maxsplit");
                        if !noisy && !t.is_empty() {
                            eprint!("[py] {line}");
                        }
                    }
                }
            }
        });
    }
    Ok((child, stdin, BufReader::new(stdout)))
}

async fn request_locked(
    inner: &mut Inner,
    req: &Value,
    timeout: Duration,
    handler: Option<&ActionHandler>,
) -> Result<Value, String> {
    let result = request_inner(inner, req, timeout, handler).await;
    if result.is_err() {
        // A desynced or dead sidecar must not serve the next request;
        // reload() respawns it.
        if let Some(mut child) = inner.child.take() {
            let _ = child.kill().await;
        }
        inner.stdin = None;
        inner.stdout = None;
    }
    result
}

async fn request_inner(
    inner: &mut Inner,
    req: &Value,
    timeout: Duration,
    handler: Option<&ActionHandler>,
) -> Result<Value, String> {
    let stdin = inner.stdin.as_mut().ok_or("pymodules: sidecar is dead")?;
    let mut line = serde_json::to_string(req).map_err(|e| e.to_string())?;
    line.push('\n');
    stdin
        .write_all(line.as_bytes())
        .await
        .map_err(|e| format!("pymodules: write to sidecar: {e}"))?;
    stdin
        .flush()
        .await
        .map_err(|e| format!("pymodules: flush sidecar: {e}"))?;
    let stdout = inner.stdout.as_mut().ok_or("pymodules: sidecar is dead")?;
    let deadline = tokio::time::Instant::now() + timeout;
    let mut buf = String::new();
    loop {
        buf.clear();
        let read = tokio::time::timeout_at(deadline, stdout.read_line(&mut buf)).await;
        let n = match read {
            Err(_) => return Err(format!("pymodules: sidecar timeout after {timeout:?}")),
            Ok(Err(e)) => return Err(format!("pymodules: read from sidecar: {e}")),
            Ok(Ok(n)) => n,
        };
        if n == 0 {
            return Err("pymodules: sidecar exited".to_string());
        }
        let trimmed = buf.trim();
        if trimmed.is_empty() {
            continue;
        }
        let value: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(_) => {
                eprintln!("[py] {trimmed}");
                continue;
            }
        };
        match classify(&value) {
            Msg::Log(text) => {
                if !text.contains("] info:") && !text.starts_with("loaded ") {
                    eprintln!("[py] {text}");
                }
            }
            Msg::Ready | Msg::Result => return Ok(value),
            Msg::Action => {
                // Client action RPC: execute in Rust, answer in-band so
                // the module handler awaiting it can continue.
                let id = value.get("id").cloned().unwrap_or(Value::Null);
                let action = value.get("action").cloned().unwrap_or(Value::Null);
                let reply = match handler {
                    Some(h) => match tokio::time::timeout_at(
                        deadline, h(action)).await {
                        Ok(Ok(result)) => json!({
                            "type": "action_result", "id": id,
                            "ok": true, "result": result,
                        }),
                        Ok(Err(e)) => json!({
                            "type": "action_result", "id": id,
                            "ok": false, "error": e,
                        }),
                        Err(_) => return Err(format!(
                            "pymodules: sidecar timeout after {timeout:?}")),
                    },
                    None => json!({
                        "type": "action_result", "id": id, "ok": false,
                        "error": "RCUB_NO_CLIENT: no Telegram client wired",
                    }),
                };
                let stdin = inner.stdin.as_mut().ok_or("pymodules: sidecar is dead")?;
                let mut line = serde_json::to_string(&reply).map_err(|e| e.to_string())?;
                line.push('\n');
                stdin
                    .write_all(line.as_bytes())
                    .await
                    .map_err(|e| format!("pymodules: write action_result: {e}"))?;
                stdin
                    .flush()
                    .await
                    .map_err(|e| format!("pymodules: flush action_result: {e}"))?;
            }
            Msg::Other => eprintln!("[py] {trimmed}"),
        }
    }
}

#[derive(Debug, PartialEq)]
enum Msg {
    Ready,
    Result,
    Action,
    Log(String),
    Other,
}

fn classify(v: &Value) -> Msg {
    match v.get("type").and_then(Value::as_str) {
        Some("ready") => Msg::Ready,
        Some("result") => Msg::Result,
        Some("action") => Msg::Action,
        Some("log") => Msg::Log(
            v.get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        ),
        _ => Msg::Other,
    }
}

fn str_array(v: &Value, key: &str) -> Vec<String> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn result_html(v: &Value) -> Option<String> {
    let html = v.get("html").and_then(Value::as_str).unwrap_or_default();
    if !html.trim().is_empty() {
        return Some(html.to_string());
    }
    let text = v.get("text").and_then(Value::as_str).unwrap_or_default();
    if text.trim().is_empty() {
        None
    } else {
        Some(text.to_string())
    }
}

fn parse_buttons(v: Option<&Value>) -> Vec<Vec<PyButton>> {
    let Some(rows) = v.and_then(Value::as_array) else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|row| {
            // A row is either [button, ...] or a rich row object
            // {"align": "center", "buttons": [button, ...]}.
            let (buttons, align) = match row.as_array() {
                Some(buttons) => (buttons.clone(), None),
                None => (
                    row.get("buttons")?.as_array()?.clone(),
                    row.get("align").and_then(Value::as_str).map(str::to_string),
                ),
            };
            let parsed: Vec<PyButton> = buttons
                .iter()
                .filter_map(|b| {
                    let text = b.get("text")?.as_str()?.to_string();
                    let get = |k: &str| {
                        b.get(k)
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                    };
                    Some(PyButton {
                        text,
                        data: get("data"),
                        url: get("url"),
                        switch_inline: get("switch_inline"),
                        copy_text: get("copy_text"),
                        style: get("style"),
                        icon: get("icon").or_else(|| get("emoji_id")),
                        kind: get("kind"),
                        same_peer: b
                            .get("same_peer")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                        align: get("align").or_else(|| align.clone()),
                        web_app_url: get("web_app_url").or_else(|| {
                            b.get("web_app")
                                .and_then(|w| w.get("url"))
                                .and_then(Value::as_str)
                                .map(str::to_string)
                        }),
                        request_title: get("request_title"),
                        quiz: b.get("quiz").and_then(Value::as_bool).unwrap_or(false),
                        live_period: b.get("live_period").and_then(Value::as_i64),
                        resize: b.get("resize").and_then(Value::as_bool),
                        selective: b.get("selective").and_then(Value::as_bool),
                        extra: b.clone(),
                    })
                })
                .collect();
            (!parsed.is_empty()).then_some(parsed)
        })
        .collect()
}

fn result_outputs(v: &Value) -> Vec<PyOutput> {
    if let Some(outputs) = v.get("outputs").and_then(Value::as_array) {
        return outputs
            .iter()
            .map(|o| PyOutput {
                kind: o
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or("edit")
                    .to_string(),
                chat_id: o.get("chat_id").and_then(Value::as_i64),
                html: o
                    .get("html")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                text: o
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                buttons: parse_buttons(o.get("buttons")),
                alert: o.get("alert").and_then(Value::as_bool).unwrap_or(false),
                raw_text: o
                    .get("raw_text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                parse_mode: o
                    .get("parse_mode")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                entities: o.get("entities").cloned().unwrap_or(Value::Null),
                premium_emoji: o
                    .get("premium_emoji")
                    .cloned()
                    .unwrap_or(Value::Null),
                reply_to: o.get("reply_to").cloned().unwrap_or(Value::Null),
                link_preview: o.get("link_preview").and_then(Value::as_bool),
                silent: o.get("silent").and_then(Value::as_bool).unwrap_or(false),
                message_id: o.get("message_id").and_then(Value::as_i64),
                file: o.get("file").cloned().unwrap_or(Value::Null),
                rich: o.get("rich").cloned().unwrap_or(Value::Null),
                form: o.get("form").cloned().unwrap_or(Value::Null),
                extra: o.clone(),
            })
            .collect();
    }
    result_html(v)
        .map(|html| {
            vec![PyOutput {
                kind: "edit".to_string(),
                html,
                ..Default::default()
            }]
        })
        .unwrap_or_default()
}

fn join_html(outputs: &[PyOutput]) -> String {
    outputs
        .iter()
        .map(|o| o.html.as_str())
        .filter(|s| !s.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn result_texts(v: &Value) -> Vec<String> {
    let results: Vec<String> = str_array(v, "results")
        .into_iter()
        .filter(|s| !s.trim().is_empty())
        .collect();
    if !results.is_empty() {
        return results;
    }
    result_html(v).into_iter().collect()
}

fn req_load_all() -> Value {
    json!({"type": "load_all"})
}

fn req_ping() -> Value {
    json!({"type": "ping"})
}

fn req_command(name: &str, args: &str, text: &str, chat_id: i64, sender_id: i64) -> Value {
    json!({
        "type": "command",
        "name": name,
        "args": args,
        "text": text,
        "chat_id": chat_id,
        "sender_id": sender_id,
        "outgoing": true,
    })
}

fn req_watcher(text: &str, chat_id: i64, sender_id: i64, outgoing: bool) -> Value {
    json!({
        "type": "watcher",
        "text": text,
        "chat_id": chat_id,
        "sender_id": sender_id,
        "outgoing": outgoing,
    })
}

fn merge_extra(req: &mut Value, extra: &Value) {
    if let (Some(obj), Some(extra)) = (req.as_object_mut(), extra.as_object()) {
        for (k, v) in extra {
            obj.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
}

fn req_command_extra(
    name: &str,
    args: &str,
    text: &str,
    chat_id: i64,
    sender_id: i64,
    message_id: i64,
    extra: &Value,
) -> Value {
    let mut req = req_command(name, args, text, chat_id, sender_id);
    req["message_id"] = json!(message_id);
    if let Some(outgoing) = extra.get("outgoing").and_then(Value::as_bool) {
        req["outgoing"] = json!(outgoing);
    }
    merge_extra(&mut req, extra);
    req
}

fn req_event(event_type: &str, extra: &Value) -> Value {
    let mut req = json!({"type": "event", "event_type": event_type});
    merge_extra(&mut req, extra);
    req
}

fn req_eval(code: &str, extra: &Value) -> Value {
    let mut req = json!({"type": "eval", "code": code});
    merge_extra(&mut req, extra);
    req
}

/// Embedded Python shim: MCUB loader API + Hikka/Heroku compat, stdlib only.
/// Every compat in its own folder (src/compats/<name>/), mirrored
/// to compats/<name>/ next to the sidecar at runtime.
const COMPAT_FILES: &[(&str, &str)] = &[
    ("telethon/compat.py", include_str!("compats/telethon/compat.py")),
    (
        "telethon/tl_registry.py",
        include_str!("compats/telethon/tl_registry.py"),
    ),
    ("hikka/compat.py", include_str!("compats/hikka/compat.py")),
    ("heroku/compat.py", include_str!("compats/heroku/compat.py")),
    ("elys/compat.py", include_str!("compats/elys/compat.py")),
    ("pixelazer/compat.py", include_str!("compats/pixelazer/compat.py")),
    ("mcub/compat.py", include_str!("compats/mcub/compat.py")),
    ("ataraxia/compat.py", include_str!("compats/ataraxia/compat.py")),
    ("hotaru/compat.py", include_str!("compats/hotaru/compat.py")),
    ("hotaru/loader.py", include_str!("compats/hotaru/loader.py")),
    ("dragon/compat.py", include_str!("compats/dragon/compat.py")),
    ("tetko/compat.py", include_str!("compats/tetko/compat.py")),
];

/// Compat names embedded in the core, derived from COMPAT_FILES
/// (src/compats/<name>/ folders) in registry order, deduplicated.
/// This is the single source `.compats` lists from.
pub fn compat_names() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = Vec::new();
    for (rel, _) in COMPAT_FILES {
        let name = rel.split('/').next().unwrap_or(rel);
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

pub(crate) const SIDECAR_PY: &str = r##"# RCUB python sidecar shim (author: @buthot)
# Implements the MCUB loader API (core/lib/loader: base, decorators,
# module_config, register) and hikka_compat surface (fake hikka/heroku
# packages) so user modules from modules_loaded run under RCUB.
# Protocol: JSON-lines on stdin/stdout. Module prints become log lines.
import ast
import asyncio
import base64
import contextlib
import contextvars
import datetime
import html as _html
import importlib
import importlib.util
import inspect
import io
import json
import logging
import os
import pathlib
import random
import re
import sys
import tempfile
import time
import traceback
import types
import uuid
from urllib.parse import urlparse

_PROTO = sys.stdout
_MODULES_DIR = sys.argv[1] if len(sys.argv) > 1 else "modules_loaded"
_DB_PATH = sys.argv[2] if len(sys.argv) > 2 else ".rcub_db.json"
_PREFIX = os.environ.get("RCUB_PREFIX") or "."
_LANG = (os.environ.get("RCUB_LANG") or "ru").lower()
try:
    _HANDLER_TIMEOUT = float(os.environ.get("RCUB_PY_TIMEOUT_SEC") or 170)
except ValueError:
    _HANDLER_TIMEOUT = 170.0
_VERSION = "2.4.20"
_VERSION_TUPLE = (2, 4, 20)
_BOOT_TIMING = bool(os.environ.get("RCUB_BOOT_TIMING"))
_UNSET = object()


def _send(obj):
    try:
        payload = json.dumps(obj, ensure_ascii=False,
                             default=lambda v: _jsonable(v))
    except Exception:
        try:
            payload = json.dumps(_jsonable(obj), ensure_ascii=False)
        except Exception as e:
            # Resolve pending RPC with error instead of hanging 120s
            if isinstance(obj, dict) and obj.get("type") == "action":
                _resolve_rpc({"id": obj.get("id"), "ok": False,
                              "error": "RCUB_SERIALIZE: %s" % e})
            return
    try:
        _PROTO.write(payload + "\n")
        _PROTO.flush()
    except Exception:
        pass


def _log(text):
    _send({"type": "log", "text": str(text)})


def _refresh_sys_path():
    """Make already-installed packages visible to this interpreter.

    RCUB is a Rust binary: the sidecar is a bare `python3` from
    PATH, not the venv python MCUB ran under. A package installed
    into that venv (`pip install py-tgcalls` with .venv active,
    ntgcalls included), into --user site (invisible when
    PYTHONNOUSERSITE turns the user site off), or beside the
    modules therefore existed on disk while `import ntgcalls`
    raised ModuleNotFoundError. Append (never prepend: system
    packages keep winning, these only fill gaps) the user site
    and the version-matched site-packages of $VIRTUAL_ENV and of
    .venv/venv beside the modules dir, the db, the cwd and home
    (the MCUB install tip puts the venv in ~/.venv). Idempotent;
    called at startup and again before a missing-import pip
    retry, so a venv created or filled after startup counts too.
    """
    roots = []
    venv_env = os.environ.get("VIRTUAL_ENV")
    if venv_env:
        roots.append(venv_env)
    bases = [_MODULES_DIR,
             os.path.dirname(os.path.abspath(_MODULES_DIR)),
             os.path.dirname(os.path.abspath(_DB_PATH)),
             os.getcwd(), os.path.expanduser("~")]
    for base in bases:
        for name in (".venv", "venv"):
            roots.append(os.path.join(base, name))
    ver = "python%d.%d" % sys.version_info[:2]
    candidates = []
    try:
        import site
        candidates.append(site.getusersitepackages())
    except Exception:
        pass
    for root in roots:
        candidates.append(os.path.join(root, "lib", ver,
                                       "site-packages"))
        candidates.append(os.path.join(root, "lib64", ver,
                                       "site-packages"))
        candidates.append(os.path.join(root, "Lib", "site-packages"))
    have = {os.path.abspath(p) for p in sys.path if p}
    added = []
    for cand in candidates:
        try:
            cand = os.path.abspath(cand)
        except Exception:
            continue
        if cand in have or not os.path.isdir(cand):
            continue
        have.add(cand)
        sys.path.append(cand)
        added.append(cand)
    if added:
        importlib.invalidate_caches()
        _log("[deps] sys.path += %s (venv/user-site packages)"
             % ", ".join(added))
    return added


_refresh_sys_path()


class _LogStream(io.TextIOBase):
    """sys.stdout replacement: module prints become protocol log lines.

    Must look like a real text stream to arbitrary modules: some
    (e.g. speedtest-style code) call sys.stdout.fileno(), .buffer,
    .encoding or .isatty() at import/install time and crashed with
    AttributeError: '_LogStream' object has no attribute 'fileno'.
    fileno() returns the stderr fd, never the protocol stdout fd:
    a child process inheriting it writes to the terminal log
    instead of corrupting the JSON-lines protocol.
    """

    encoding = "utf-8"
    errors = "replace"
    name = "<stdout>"
    mode = "w"
    line_buffering = True

    def __init__(self):
        self._buf = ""
        self._buffer = _LogBuffer(self)

    @property
    def buffer(self):
        return self._buffer

    def write(self, data):
        if isinstance(data, (bytes, bytearray)):
            data = bytes(data).decode(self.encoding, self.errors)
        else:
            data = str(data)
        self._buf += data
        while "\n" in self._buf:
            line, self._buf = self._buf.split("\n", 1)
            if line.strip():
                _log(line)
        return len(data)

    def writelines(self, lines):
        for line in lines:
            self.write(line)

    def flush(self):
        if self._buf.strip():
            _log(self._buf)
        self._buf = ""

    def isatty(self):
        return False

    def fileno(self):
        try:
            return sys.stderr.fileno()
        except Exception:
            return 2

    def readable(self):
        return False

    def writable(self):
        return True

    def seekable(self):
        return False

    def close(self):
        # Modules must not close the shared log stream.
        self.flush()


class _LogBuffer(io.RawIOBase):
    """sys.stdout.buffer for modules writing bytes."""

    def __init__(self, parent):
        self._parent = parent

    def write(self, data):
        return self._parent.write(bytes(data))

    def flush(self):
        self._parent.flush()

    def fileno(self):
        return self._parent.fileno()

    def isatty(self):
        return False

    def readable(self):
        return False

    def writable(self):
        return True

    def seekable(self):
        return False


sys.stdout = _LogStream()
logging.basicConfig(level=logging.WARNING, stream=sys.stderr,
                    format="[py:%(name)s] %(message)s")


class _AwaitableNone:
    def __await__(self):
        yield from ()
        return None


class _ModuleLogger:
    """self.log: sync like logging, but also awaitable (some modules await it)."""

    def __init__(self, name):
        self._name = name

    def _emit(self, level, msg, args):
        try:
            text = str(msg) % args if args else str(msg)
        except Exception:
            text = str(msg)
        _log("[%s] %s: %s" % (self._name, level, text))
        return _AwaitableNone()

    def debug(self, msg, *a, **k):
        return self._emit("debug", msg, a)

    def info(self, msg, *a, **k):
        return self._emit("info", msg, a)

    def warning(self, msg, *a, **k):
        return self._emit("warning", msg, a)

    warn = warning

    def error(self, msg, *a, **k):
        return self._emit("error", msg, a)

    def critical(self, msg, *a, **k):
        return self._emit("critical", msg, a)

    def exception(self, msg, *a, **k):
        return self._emit("error", "%s\n%s" % (msg, traceback.format_exc()), a)


def _jsonable(value):
    if value is None or isinstance(value, (bool, int, float, str)):
        return value
    if isinstance(value, (list, tuple, set)):
        return [_jsonable(v) for v in value]
    if isinstance(value, dict):
        return {str(k): _jsonable(v) for k, v in value.items()}
    if isinstance(value, (bytes, bytearray)):
        return {"__bytes_b64__": base64.b64encode(bytes(value)).decode()}
    if isinstance(value, (datetime.datetime, datetime.date)):
        return value.isoformat()
    if isinstance(value, pathlib.PurePath):
        return str(value)
    if hasattr(value, "total_seconds"):
        return value.total_seconds()
    if isinstance(value, memoryview):
        return {"__bytes_b64__":
                base64.b64encode(value.tobytes()).decode()}
    if hasattr(value, "to_dict") and type(value).__name__ in (
            "_Media", "Photo", "Document", "Video", "Audio",
            "Voice", "Sticker", "Animation", "VideoNote"):
        return _jsonable(value.to_dict())
    return str(value)


def _dejsonable(value):
    if isinstance(value, dict):
        if set(value) == {"__bytes_b64__"}:
            try:
                return base64.b64decode(value["__bytes_b64__"])
            except Exception:
                return value
        return {k: _dejsonable(v) for k, v in value.items()}
    if isinstance(value, list):
        return [_dejsonable(v) for v in value]
    return value


_TAG_RE = re.compile(r"<[^>]+>")
_HTML_HINT_RE = re.compile(
    r"<(b|i|u|s|code|pre|a|blockquote|tg-emoji|emoji|spoiler|tg-spoiler|"
    r"strong|em|del|ins|h[1-6]|br|p|details|summary|tg-button)"
    r"(\s[^>]*)?/?>", re.I)


def _strip_html(text):
    return _html.unescape(_TAG_RE.sub("", _text_of(text)))


def _normalize_html(text):
    """Telethon-MCUB HTML dialect -> the html field Rust parses:
    <emoji document_id=X> becomes <tg-emoji emoji-id=X>, <spoiler>
    becomes <tg-spoiler>, <h1>..<h6> become bold blocks. The href
    premium form <a href="tg://emoji?id=X"> is left as is (it is in
    premium_emoji too); Rust decides tg-emoji vs downgrade."""
    text = re.sub(
        r"<emoji\s+[^>]*document_id=[\"']?(\d+)[\"']?[^>]*>",
        r'<tg-emoji emoji-id="\1">', text, flags=re.I)
    text = re.sub(r"</emoji\s*>", "</tg-emoji>", text, flags=re.I)
    text = re.sub(r"<spoiler(\s[^>]*)?>", r"<tg-spoiler\1>", text, flags=re.I)
    text = re.sub(r"</spoiler\s*>", "</tg-spoiler>", text, flags=re.I)
    text = re.sub(r"<h[1-6](\s[^>]*)?>", "<b>", text, flags=re.I)
    text = re.sub(r"</h[1-6]\s*>", "</b>\n", text, flags=re.I)
    return text


def _to_html(text):
    text = _text_of(text)
    if _HTML_HINT_RE.search(text):
        return _normalize_html(text)
    return _html.escape(text, quote=False)


def _escape_html(text):
    return _html.escape(_text_of(text), quote=False)


# --------------------------------------------------------------------------
# Message spec: one normalized shape for send/edit/reply/form/caption.
# The sidecar stops guessing: raw text + parse_mode + entities +
# premium_emoji + reply_to travel to Rust, which owns entity building.
# "html" stays as the back-compat pre-rendered field for html/auto.
# --------------------------------------------------------------------------

def _utf16_len(text):
    return len(str(text).encode("utf-16-le")) // 2


def _parse_mode_value(kwargs, default=None):
    """kwargs parse_mode -> html|markdown|none|auto. Not passed ->
    client default (html, MCUB ClientProxy); None -> none; () -> auto."""
    if "parse_mode" not in kwargs:
        if default is not None:
            return default
        return getattr(_STATE, "client_parse_mode", "html") or "html"
    value = kwargs.get("parse_mode")
    if value is None:
        return "none"
    if isinstance(value, (tuple, list)) and not value:
        return "auto"
    value = str(getattr(value, "value", value)).strip().lower()
    if value in ("md", "markdown", "markdownv2"):
        return "markdown"
    if value in ("html", "htm"):
        return "html"
    if value in ("none", "plain", "text", ""):
        return "none"
    if value == "auto":
        return "auto"
    return value


_PREMIUM_RE = re.compile(
    r"<tg-emoji\s+[^>]*emoji-id=[\"']?(\d+)[\"']?[^>]*>(.*?)</tg-emoji>"
    r"|<emoji\s+[^>]*document_id=[\"']?(\d+)[\"']?[^>]*>(.*?)</emoji>"
    r"|<a\s+[^>]*href=[\"']tg://emoji\?id=(\d+)[\"'][^>]*>(.*?)</a>",
    re.I | re.S)


def _premium_emoji(text):
    """Premium emoji in all three forms, offsets in UTF-16 units into
    the plain (tag-stripped) text, like Telegram entity offsets."""
    text = "" if text is None else str(text)
    found = []
    plain = []
    pos = 0
    for match in _PREMIUM_RE.finditer(text):
        plain.append(_strip_html(text[pos:match.start()]))
        doc_id = match.group(1) or match.group(3) or match.group(5)
        fallback = _strip_html(
            match.group(2) or match.group(4) or match.group(6) or "")
        offset = _utf16_len("".join(plain))
        found.append({"document_id": int(doc_id), "offset": offset,
                      "length": _utf16_len(fallback) or 2,
                      "fallback": fallback})
        plain.append(fallback)
        pos = match.end()
    return found


class _TLObject:
    """telethon.tl.tlobject.TLObject: base of every TL value the
    shim hands to modules (explicit Peer/User/Message/... classes
    and registry-created stub types alike), so
    isinstance(x, TLObject) holds in stub mode. CONSTRUCTOR_ID and
    _fields come from the generated TL registry
    (compats/telethon/tl_registry.py, layer 233) when it loads;
    unknown attributes are honest AttributeErrors, never invented
    truthy stubs. Binary TL serialization stays in the Rust core:
    __bytes__/_bytes raise instead of faking a payload."""

    CONSTRUCTOR_ID = 0
    SUBCLASS_OF_ID = 0
    _fields = ()

    def _tl_values(self):
        fields = type(self)._fields or ()
        values = {}
        for field in fields:
            if field in vars(self):
                values[field] = vars(self)[field]
            elif hasattr(type(self), field):
                values[field] = getattr(self, field)
        return values

    def to_dict(self):
        def conv(value):
            if isinstance(value, _TLObject):
                return value.to_dict()
            if isinstance(value, (list, tuple)):
                return [conv(v) for v in value]
            return value
        out = {"_": getattr(type(self), "_tl_name", type(self).__name__)}
        for field, value in self._tl_values().items():
            if value is not None:
                out[field] = conv(value)
        return out

    def stringify(self, indent=None):
        values = [(f, v) for f, v in self._tl_values().items()
                  if v is not None]
        if indent is None:
            return "%s(%s)" % (getattr(type(self), "_tl_name", type(self).__name__), ", ".join(
                "%s=%r" % item for item in values))
        pad = " " * indent
        lines = ["%s(" % getattr(type(self), "_tl_name", type(self).__name__)]
        lines.extend("%s%s=%r," % (pad, f, v) for f, v in values)
        lines.append(")")
        return "\n".join(lines)

    def __repr__(self):
        return self.stringify()

    def __eq__(self, other):
        if type(self) is not type(other):
            return NotImplemented
        if not type(self)._fields and not type(self).CONSTRUCTOR_ID:
            # Generic placeholder / unknown constructor: identity,
            # not "all empty objects are equal".
            return self is other
        return self._tl_values() == other._tl_values()

    def __hash__(self):
        if not type(self)._fields and not type(self).CONSTRUCTOR_ID:
            return object.__hash__(self)
        try:
            return hash((type(self).__name__,
                         tuple(sorted(self._tl_values().items()))))
        except TypeError:
            return object.__hash__(self)

    def __bytes__(self):
        raise NotImplementedError(
            "TL binary serialization is done by the RCUB core; "
            "pass the object to client(...) instead")

    _bytes = __bytes__


class _TLRequest(_TLObject):
    """telethon.tl.tlobject.TLRequest: base of tl.functions.*."""


TLObject = _TLObject
TLRequest = _TLRequest


def _tl_datetime(value):
    """Epoch int from Rust -> timezone-aware datetime (Telethon
    shape for Message.date/edit_date, Dialog.date, media date)."""
    if isinstance(value, (int, float)) and not isinstance(value, bool) \
            and value:
        return datetime.datetime.fromtimestamp(
            value, datetime.timezone.utc)
    return value


_ENTITY_FIELDS = {
    "MessageEntityCustomEmoji": ("offset", "length", "document_id"),
    "MessageEntityTextUrl": ("offset", "length", "url"),
    "MessageEntityMentionName": ("offset", "length", "user_id"),
    "InputMessageEntityMentionName": ("offset", "length", "user_id"),
    "MessageEntityPre": ("offset", "length", "language"),
    "MessageEntityBlockquote": ("offset", "length", "collapsed"),
    "MessageEntityBankCard": ("offset", "length"),
    "MessageEntityFormattedDate": (
        "offset", "length", "date", "relative", "short_time",
        "long_time", "short_date", "long_date", "day_of_week"),
    "MessageEntityDiffReplace": ("offset", "length", "old_text"),
    "MessageEntityDiffInsert": ("offset", "length"),
    "MessageEntityDiffDelete": ("offset", "length"),
    "MessageEntityTonAddress": ("offset", "length"),
}
_ENTITY_TYPE_NAMES = {
    "customemoji": "custom_emoji", "texturl": "text_url",
    "mentionname": "mention_name", "inputmentionname": "mention_name",
    "bankcard": "bank_card", "spoiler": "spoiler",
}


def _entity_type_name(name):
    raw = str(name or "")
    raw = re.sub(r"^MessageEntity", "", raw)
    raw = re.sub(r"^InputMessageEntity", "", raw)
    key = raw.replace("_", "").lower()
    if key in _ENTITY_TYPE_NAMES:
        return _ENTITY_TYPE_NAMES[key]
    return re.sub(r"(?<!^)(?=[A-Z])", "_", raw).lower()


class _MessageEntity(_TLObject):
    """Telethon MessageEntity* value (incoming and outgoing)."""

    _type = "unknown"
    _fields = ("offset", "length")

    def __init__(self, offset=0, length=0, *args, **fields):
        # Positional TL order: MessageEntityTextUrl(0, 5, url),
        # MessageEntityFormattedDate(0, 5, date), ...
        for field, value in zip(type(self)._fields[2:], args):
            fields.setdefault(field, value)
        self.offset = int(offset or 0)
        self.length = int(length or 0)
        self.document_id = fields.get("document_id")
        self.url = fields.get("url")
        self.user_id = fields.get("user_id")
        self.language = fields.get("language")
        self.collapsed = bool(fields.get("collapsed"))
        for key, value in fields.items():
            if not hasattr(self, key):
                setattr(self, key, value)
        for field in type(self)._fields:
            if field not in vars(self):
                setattr(self, field, None)

    @property
    def type(self):
        return self._type

    def to_dict(self):
        # Shim/Rust entity shape ({type, offset, length, ...}),
        # not the TLObject {"_": ...} shape: entity_json parsing
        # on the Rust side keys off "type".
        out = {"type": self._type, "offset": self.offset,
               "length": self.length}
        for key in ("document_id", "url", "user_id", "language",
                    "date", "old_text"):
            value = getattr(self, key, None)
            if value is not None:
                out[key] = value
        for key in ("collapsed", "relative", "short_time",
                    "long_time", "short_date", "long_date",
                    "day_of_week"):
            if getattr(self, key, None):
                out[key] = True
        return out


_ENTITY_CLASSES = {}


def _entity_class(type_name):
    cls_name = "MessageEntity" + "".join(
        part.capitalize() for part in str(type_name).split("_"))
    cls = _ENTITY_CLASSES.get(cls_name)
    if cls is None:
        cls = type(cls_name, (_MessageEntity,),
                   {"_type": _entity_type_name(type_name),
                    "_fields": _ENTITY_FIELDS.get(
                        cls_name, ("offset", "length")),
                    "__module__": "telethon.tl.types"})
        _ENTITY_CLASSES[cls_name] = cls
    return cls


for _ent_name in ("bold", "italic", "underline", "strike", "code", "pre",
                  "text_url", "url", "mention", "mention_name", "hashtag",
                  "cashtag", "bot_command", "email", "phone", "spoiler",
                  "custom_emoji", "blockquote", "bank_card", "unknown",
                  "formatted_date", "diff_insert", "diff_replace",
                  "diff_delete", "ton_address"):
    _entity_class(_ent_name)

# Input variant keeps its own class/identity (user_id is InputUser,
# not a bare long): isinstance checks must not see MentionName.
_ENTITY_CLASSES["InputMessageEntityMentionName"] = type(
    "InputMessageEntityMentionName", (_MessageEntity,),
    {"_type": "mention_name",
     "_fields": _ENTITY_FIELDS["InputMessageEntityMentionName"],
     "__module__": "telethon.tl.types"})


def _entity_from_dict(data):
    if isinstance(data, _MessageEntity):
        return data
    if not isinstance(data, dict):
        return None
    type_name = _entity_type_name(
        data.get("type") or data.get("__type__") or "unknown")
    fields = {k: v for k, v in data.items()
              if k not in ("type", "__type__", "offset", "length")}
    return _entity_class(type_name)(
        data.get("offset") or 0, data.get("length") or 0, **fields)


def _serialize_entity(entity):
    if entity is None:
        return None
    if isinstance(entity, _MessageEntity):
        return entity.to_dict()
    if isinstance(entity, dict):
        parsed = _entity_from_dict(entity)
        return parsed.to_dict() if parsed else None
    cls_name = type(entity).__name__
    fields = _ENTITY_FIELDS.get(cls_name, ("offset", "length"))
    values = {}
    args = getattr(entity, "_args", ()) or ()
    kwargs = getattr(entity, "_kwargs", {}) or {}
    for index, field in enumerate(fields):
        if field in kwargs:
            values[field] = kwargs[field]
        elif index < len(args):
            values[field] = args[index]
        else:
            values[field] = getattr(entity, field, None)
    out = {"type": _entity_type_name(
        getattr(entity, "_type", None) or cls_name),
        "offset": int(values.pop("offset") or 0),
        "length": int(values.pop("length") or 0)}
    for key, value in values.items():
        if value is not None:
            out[key] = _jsonable(value)
    return out


def _serialize_entities(entities):
    if not entities:
        return []
    return [e for e in (_serialize_entity(e) for e in entities) if e]


def _reply_to_spec(value, kwargs=None):
    """reply_to int|Message|header|dict + topic/quote kwargs ->
    {msg_id, top_id, quote, quote_offset} or None."""
    kwargs = kwargs or {}
    spec = {}
    if isinstance(value, dict):
        spec["msg_id"] = (value.get("msg_id") or value.get("reply_to_msg_id")
                          or value.get("id"))
        spec["top_id"] = (value.get("top_id")
                          or value.get("reply_to_top_id"))
        spec["quote"] = value.get("quote") or value.get("quote_text")
        spec["quote_offset"] = value.get("quote_offset")
    elif isinstance(value, int) and not isinstance(value, bool):
        spec["msg_id"] = value
    elif value is not None:
        msg_id = getattr(value, "reply_to_msg_id", None)
        if msg_id is None:
            msg_id = getattr(value, "id", None)
        spec["msg_id"] = msg_id
        spec["top_id"] = getattr(value, "reply_to_top_id", None)
        spec["quote"] = getattr(value, "quote_text", None)
        spec["quote_offset"] = getattr(value, "quote_offset", None)
        stub_kwargs = getattr(value, "_kwargs", None) or {}
        stub_args = getattr(value, "_args", None) or ()
        if stub_kwargs or stub_args:
            spec["msg_id"] = spec["msg_id"] or stub_kwargs.get(
                "reply_to_msg_id") or (stub_args[0] if stub_args else None)
            spec["top_id"] = spec["top_id"] or stub_kwargs.get(
                "reply_to_top_id")
            spec["quote"] = spec["quote"] or stub_kwargs.get("quote_text")
    if kwargs.get("reply_to_msg_id"):
        spec["msg_id"] = kwargs["reply_to_msg_id"]
    top = (kwargs.get("reply_to_top_id") or kwargs.get("top_id")
           or kwargs.get("comment_to") or kwargs.get("topic")
           or kwargs.get("message_thread_id"))
    if top:
        spec["top_id"] = top.id if hasattr(top, "id") else top
    if kwargs.get("quote"):
        spec["quote"] = kwargs["quote"]
    if kwargs.get("quote_offset") is not None:
        spec["quote_offset"] = kwargs["quote_offset"]
    spec = {k: v for k, v in spec.items() if v not in (None, 0, "")}
    for key in ("msg_id", "top_id", "quote_offset"):
        if key in spec:
            try:
                spec[key] = int(spec[key])
            except (TypeError, ValueError):
                spec.pop(key, None)
    return spec or None


def _schedule_value(value):
    if value is None:
        return None
    if isinstance(value, (int, float)):
        return int(value)
    if isinstance(value, datetime.timedelta):
        return int(time.time() + value.total_seconds())
    if isinstance(value, datetime.datetime):
        if value.tzinfo is None:
            value = value.replace(tzinfo=datetime.timezone.utc)
        return int(value.timestamp())
    return None


def _text_of(text):
    """Message-like -> its text. Modules pass the message object
    itself as caption/text (Telethon copies text+entities), or
    event.message (MCUB inner message); str() of the inner wrapper
    used to fall back to repr -> caption "Event(text=...)"."""
    if text is None or isinstance(text, str):
        return text or ""
    inner = getattr(text, "_event", None)
    if inner is not None and hasattr(inner, "text"):
        return inner.text or ""
    value = getattr(text, "text", None)
    if isinstance(value, str) and (
            hasattr(text, "chat_id") or hasattr(text, "sender_id")):
        return value
    value = getattr(text, "message", None)
    if isinstance(value, str) and hasattr(text, "chat_id"):
        return value
    if isinstance(text, (list, tuple)):
        return "\n".join(_text_of(item) for item in text if _text_of(item))
    return str(text)


def _msg_spec(text, kwargs=None, reply_default=None):
    """Normalized message fields shared by actions and outputs."""
    kwargs = kwargs or {}
    if not isinstance(text, (str, type(None))) and \
            not kwargs.get("formatting_entities") and \
            not kwargs.get("entities"):
        ents = getattr(getattr(text, "_event", text), "entities", None)
        if ents:
            kwargs = dict(kwargs, entities=ents)
    raw = _text_of(text)
    parse_mode = _parse_mode_value(kwargs)
    entities = _serialize_entities(
        kwargs.get("formatting_entities") or kwargs.get("entities"))
    if parse_mode in ("html", "auto"):
        rendered = _to_html(raw)
    else:
        rendered = _html.escape(raw, quote=False)
    reply_value = kwargs["reply_to"] if "reply_to" in kwargs else reply_default
    spec = {
        "text": _strip_html(raw) if parse_mode == "html" else raw,
        "raw_text": raw,
        "html": rendered,
        "parse_mode": parse_mode,
        "entities": entities,
        "premium_emoji": _premium_emoji(raw),
        "link_preview": kwargs.get("link_preview", True) is not False,
        "silent": bool(kwargs.get("silent")),
        "background": bool(kwargs.get("background")),
        "clear_draft": bool(kwargs.get("clear_draft")),
        "invert_media": bool(kwargs.get("invert_media")),
        "noforwards": bool(kwargs.get("noforwards")),
        "schedule": _schedule_value(kwargs.get("schedule")),
        "reply_to": _reply_to_spec(reply_value, kwargs),
        "reply_to_msg_id": (_reply_to_spec(reply_value, kwargs) or {})
        .get("msg_id"),
        "convert_emoji": kwargs.get(
            "convert_emoji", getattr(_STATE, "convert_emoji", None)),
    }
    if kwargs.get("send_as") is not None:
        spec["send_as"] = _peer_ref_fields(kwargs["send_as"])
    if kwargs.get("effect") is not None:
        spec["effect"] = _jsonable(kwargs["effect"])
    return spec


def _allow_spec(allow_user):
    """allow_user int|list|"all"|"owner"|None -> (allow_all, [ids]).
    "owner" is the force_me sentinel: only the owner may press, even
    before the owner id is known (-1 matches nobody, the owner check
    in _callback_allows lets the real owner through once learned)."""
    if allow_user == "all" or allow_user is True:
        return True, []
    if allow_user == "owner":
        return False, [getattr(_STATE, "owner_id", None) or -1]
    if allow_user is None or allow_user is False:
        return False, []
    if isinstance(allow_user, (list, tuple, set)):
        ids = []
        for item in allow_user:
            chat_id = _chat_id_from_ref(item)
            ids.append(abs(chat_id) if chat_id else item)
        return False, [int(i) for i in ids if isinstance(i, int)]
    chat_id = _chat_id_from_ref(allow_user)
    return False, [abs(chat_id)] if chat_id else []


def _allow_ids(value):
    """always_allow/allow_user value -> [ids], or None for "all"."""
    if value is True or value == "all":
        return None
    if value is None or value is False:
        return []
    _all, ids = _allow_spec(value)
    return None if _all else ids


def _resolve_allow_user(allow_user=None, always_allow=None,
                        disable_security=False, manual_security=False,
                        force_me=False, defaults=None):
    """Hikka inline security -> allow_user for the callback registry.

    force_me (button or form) wins over everything: owner only, never
    "all". disable_security / always_allow=True: anyone.
    always_allow=[ids]: those ids in addition to allow_user/owner.
    manual_security: the module checks the presser itself, so the
    platform does not block anyone unless the button/form named an
    explicit allow_user. Form-level values arrive via `defaults`;
    an explicit button allow_user beats a form allow_user."""
    defaults = defaults or {}
    if force_me or defaults.get("force_me"):
        return "owner"
    if disable_security or defaults.get("disable_security"):
        return "all"
    extra = []
    for value in (always_allow, defaults.get("always_allow")):
        ids = _allow_ids(value)
        if ids is None:
            return "all"
        extra.extend(ids)
    base = allow_user if allow_user is not None \
        else defaults.get("allow_user")
    if manual_security or defaults.get("manual_security"):
        if base is None:
            return "all"
    if base is None:
        return extra or None
    ids = _allow_ids(base)
    if ids is None:
        return "all"
    merged = list(dict.fromkeys(ids + extra))
    return merged or base


def _button_defaults_from(kwargs):
    """Security keys of inline.form/edit/reply -> defaults dict for
    every button of that form (None when the caller named none)."""
    keys = ("allow_user", "always_allow", "force_me",
            "manual_security", "disable_security", "on_unload")
    if not any(k in kwargs for k in keys):
        return None
    return {k: kwargs.get(k) for k in keys}


_MEDIA_ATTRIBUTE_TYPES = {
    "imagesize": "DocumentAttributeImageSize",
    "animated": "DocumentAttributeAnimated",
    "sticker": "DocumentAttributeSticker",
    "video": "DocumentAttributeVideo",
    "audio": "DocumentAttributeAudio",
    "filename": "DocumentAttributeFilename",
    "hasstickers": "DocumentAttributeHasStickers",
    "custom_emoji": "DocumentAttributeCustomEmoji",
}


def _tl_instance(cls_name, fields):
    """Registry TL class instance from a field dict, or a plain
    namespace before the stub registry is installed."""
    factory = globals().get("_tl_type_class")
    if factory is None:
        return types.SimpleNamespace(**fields)
    cls = factory(cls_name)
    return cls(**{k: v for k, v in fields.items()
                  if k in cls._fields or not cls._fields})


def _media_attributes(value):
    result = []
    for item in value or []:
        if isinstance(item, dict):
            cls_name = _MEDIA_ATTRIBUTE_TYPES.get(
                str(item.get("type") or "").lower())
            if cls_name:
                result.append(_tl_instance(
                    cls_name,
                    {k: v for k, v in item.items() if k != "type"}))
                continue
        result.append(item)
    return result


def _media_sizes(value):
    result = []
    for item in value or []:
        if isinstance(item, dict) and ("w" in item or "h" in item):
            result.append(_tl_instance("PhotoSize", {
                "type": item.get("type") or "s",
                "w": item.get("w") or 0, "h": item.get("h") or 0,
                "size": item.get("size") or 0}))
        else:
            result.append(item)
    return result


class _Media(_TLObject):
    """Incoming media object (photo/document/video/...). Dict-backed:
    every field Rust sends is an attribute; kind flags drive watcher
    tags and event.photo/video/... slots. Photo/Document also accept
    the Telethon TL positional form Document(id, access_hash,
    file_reference, date, mime_type, size, dc_id, attributes)."""

    _kind = "media"
    _fields = ("id", "access_hash", "file_reference", "date")
    # Identity semantics: media objects are handles, not values.
    __eq__ = object.__eq__
    __hash__ = object.__hash__

    def __init__(self, data=None, kind=None, *args, **fields):
        if isinstance(data, int) and not isinstance(data, bool):
            # TL positional construction (types.Document(5, 999, ...)):
            # the second positional landed in `kind`.
            positional = (data,) + ((kind,) if kind is not None else ()) \
                + args
            data = dict(zip(type(self)._fields, positional))
            data.update(fields)
            kind = None
        elif fields:
            data = dict(data) if isinstance(data, dict) else {}
            data.update(fields)
        data = data if isinstance(data, dict) else {}
        self.kind = kind or data.get("kind") or self._kind
        self.id = data.get("id") or 0
        self.access_hash = data.get("access_hash")
        file_reference = data.get("file_reference")
        if isinstance(file_reference, str):
            # Rust sends base64; Telethon exposes bytes. _data keeps
            # the original string for the media_ref round-trip.
            try:
                file_reference = base64.b64decode(file_reference)
            except Exception:
                pass
        self.file_reference = file_reference
        self.date = _tl_datetime(data.get("date"))
        self.dc_id = data.get("dc_id")
        self.mime_type = data.get("mime_type")
        self.size = data.get("size")
        self.name = data.get("name") or data.get("file_name")
        self.duration = data.get("duration")
        self.width = data.get("width") or data.get("w")
        self.height = data.get("height") or data.get("h")
        self.attributes = _media_attributes(data.get("attributes"))
        self.thumbs = _media_sizes(data.get("thumbs"))
        self.sizes = _media_sizes(data.get("sizes")) or self.thumbs
        self.alt = data.get("alt") or (data.get("sticker") or {}).get("alt")
        self.animated = bool(data.get("animated") or data.get("gif")
                             or (data.get("sticker") or {}).get("animated"))
        self.voice = bool(data.get("voice"))
        self.round = bool(data.get("round") or data.get("video_note"))
        self.spoiler = bool(data.get("spoiler"))
        self.title = data.get("title")
        self.performer = data.get("performer")
        self.url = data.get("url")
        self._data = data
        for key, value in data.items():
            if not hasattr(self, key):
                setattr(self, key, value)

    def to_dict(self):
        out = dict(self._data)
        for key in ("kind", "id", "access_hash", "dc_id",
                    "mime_type", "size", "name", "duration",
                    "width", "height", "alt", "title", "performer",
                    "url", "spoiler", "voice", "round", "animated"):
            value = getattr(self, key, None)
            if value is not None:
                out[key] = value
        ref = getattr(self, "file_reference", None)
        if isinstance(ref, (bytes, bytearray)):
            out["file_reference"] = base64.b64encode(
                bytes(ref)).decode()
        elif ref is not None:
            out["file_reference"] = ref
        if getattr(self, "attributes", None):
            try:
                out["attributes"] = [_serialize_attribute(a)
                                     for a in self.attributes]
            except Exception:
                pass
        return out

    def __bool__(self):
        return True

    def __repr__(self):
        return "%s(id=%r, kind=%r, name=%r)" % (
            type(self).__name__, self.id, self.kind, self.name)


class Photo(_Media):
    _kind = "photo"
    _fields = ("id", "access_hash", "file_reference", "date", "sizes",
               "dc_id", "video_sizes", "has_stickers")


class Document(_Media):
    _kind = "document"
    _fields = ("id", "access_hash", "file_reference", "date",
               "mime_type", "size", "dc_id", "attributes", "thumbs",
               "video_thumbs")


class Sticker(_Media):
    _kind = "sticker"


class Video(_Media):
    _kind = "video"


class Audio(_Media):
    _kind = "audio"


class Voice(_Media):
    _kind = "voice"


class Gif(_Media):
    _kind = "gif"


_MEDIA_CLASSES = {"photo": Photo, "document": Document, "sticker": Sticker,
                  "video": Video, "audio": Audio, "voice": Voice,
                  "gif": Gif, "animation": Gif, "webpage": _Media,
                  "media": _Media}


def _media_from_value(value):
    """Rust media block (dict) or legacy placeholder string -> _Media."""
    if value is None or value is False:
        return None
    if isinstance(value, _Media):
        return value
    if isinstance(value, dict):
        if isinstance(value.get("photo"), dict) and \
                value.get("kind") in (None, "photo"):
            value = value["photo"]
        elif isinstance(value.get("document"), dict) and \
                value.get("kind") in (None, "document"):
            value = value["document"]
        kind = str(value.get("kind") or value.get("type") or "media")
        return _MEDIA_CLASSES.get(kind, _Media)(value, kind)
    if isinstance(value, str) and value:
        kind = value if value in _MEDIA_CLASSES else "media"
        return _MEDIA_CLASSES[kind]({}, kind)
    return _Media({}, "media")


def _attr_field(media, cls_name, field):
    for attr in getattr(media, "attributes", None) or ():
        if type(attr).__name__ == cls_name:
            value = getattr(attr, field, None)
            if value is not None:
                return value
    return None


class File:
    """ataraxiatl.tl.custom.file.File / Telethon custom File:
    File(photo|document|message_media) -> name/size/mime_type/ext/
    title/performer/duration/width/height/id/emoji from the media
    and its document attributes. Also event.file."""

    def __init__(self, media=None):
        inner = media
        # MessageMedia* wrapper / Event -> the photo/document inside.
        for slot in ("document", "photo"):
            candidate = getattr(inner, slot, None)
            if isinstance(candidate, _Media):
                inner = candidate
                break
        self.media = inner
        self.id = getattr(inner, "id", None)
        self.name = getattr(inner, "name", None) or _attr_field(
            inner, "DocumentAttributeFilename", "file_name")
        self.mime_type = getattr(inner, "mime_type", None)
        self.size = getattr(inner, "size", None)
        self.duration = getattr(inner, "duration", None) \
            or _attr_field(inner, "DocumentAttributeAudio", "duration") \
            or _attr_field(inner, "DocumentAttributeVideo", "duration")
        self.width = getattr(inner, "width", None) \
            or _attr_field(inner, "DocumentAttributeVideo", "w") \
            or _attr_field(inner, "DocumentAttributeImageSize", "w")
        self.height = getattr(inner, "height", None) \
            or _attr_field(inner, "DocumentAttributeVideo", "h") \
            or _attr_field(inner, "DocumentAttributeImageSize", "h")
        self.title = getattr(inner, "title", None) or _attr_field(
            inner, "DocumentAttributeAudio", "title")
        self.performer = getattr(inner, "performer", None) \
            or _attr_field(inner, "DocumentAttributeAudio", "performer")
        self.emoji = getattr(inner, "alt", None) or _attr_field(
            inner, "DocumentAttributeSticker", "alt") or _attr_field(
            inner, "DocumentAttributeCustomEmoji", "alt")
        self.animated = bool(getattr(inner, "animated", False))
        name = self.name or ""
        self.ext = ("." + name.rsplit(".", 1)[-1].lower()
                    if "." in name else
                    ".jpg" if isinstance(inner, Photo) else None)

    def __bool__(self):
        return self.media is not None

    def __repr__(self):
        return "File(name=%r, size=%r, mime_type=%r)" % (
            self.name, self.size, self.mime_type)


_FileInfo = File


class WebPage(_TLObject):
    """tl.types.WebPage: url/photo/document/attributes/title/..."""

    _fields = ("id", "url", "display_url", "type", "site_name",
               "title", "description", "photo", "embed_url",
               "embed_type", "embed_width", "embed_height",
               "duration", "author", "document", "cached_page",
               "attributes")

    def __init__(self, data=None, **fields):
        data = dict(data) if isinstance(data, dict) else {}
        data.update(fields)
        self.id = data.get("id") or 0
        self.url = data.get("url")
        self.display_url = data.get("display_url") or self.url
        self.type = data.get("type")
        self.site_name = data.get("site_name")
        self.title = data.get("title")
        self.description = data.get("description")
        self.photo = _media_from_value(data.get("photo")) \
            if data.get("photo") else None
        self.document = _media_from_value(data.get("document")) \
            if data.get("document") else None
        self.author = data.get("author")
        self.duration = data.get("duration")
        self.embed_url = data.get("embed_url")
        self.attributes = [
            _tl_value_from_dict(a) if isinstance(a, dict) else a
            for a in (data.get("attributes") or [])]
        self._data = data


class MessageMediaPhoto(Photo):
    """tl.types.MessageMediaPhoto: .photo (Photo), .video (live
    photo Document or None), .spoiler/.ttl_seconds. Inherits Photo
    so legacy media.id/kind/name access keeps working."""

    _fields = ("spoiler", "photo", "ttl_seconds", "live_photo",
               "video")

    def __init__(self, data=None, kind=None, *args, **fields):
        _photo_obj = fields.get("photo")
        if _photo_obj is not None and not isinstance(
                _photo_obj, dict):
            _inner = _photo_obj.to_dict() if hasattr(
                _photo_obj, "to_dict") else {}
            super().__init__(_inner, "photo")
            self.photo = _photo_obj
            self.video = fields.get("video")
            self.spoiler = bool(fields.get("spoiler"))
            self.ttl_seconds = fields.get("ttl_seconds")
            self.live_photo = bool(fields.get("live_photo"))
            self._data = _inner
        elif isinstance(data, dict) and isinstance(
                data.get("photo"), dict):
            inner = data["photo"]
            video = data.get("video")
            super().__init__(inner, "photo")
            self.photo = Photo(inner, "photo")
            self.video = _media_from_value(video) if video else None
            self.spoiler = bool(data.get("spoiler"))
            self.ttl_seconds = data.get("ttl_seconds")
            self.live_photo = bool(data.get("live_photo") or video)
            self._data = inner
        else:
            super().__init__(data, kind or "photo", *args, **fields)
            self.photo = Photo(self._data, "photo")
            self.video = _media_from_value(fields.get("video")) \
                if fields.get("video") else None
            self.spoiler = bool(fields.get("spoiler", self.spoiler))
            self.ttl_seconds = fields.get("ttl_seconds")
            self.live_photo = bool(fields.get("live_photo"))


class MessageMediaDocument(Document):
    """tl.types.MessageMediaDocument: .document (Document)."""

    _fields = ("nopremium", "spoiler", "video", "round", "voice",
               "document", "alt_documents", "video_cover",
               "video_timestamp", "ttl_seconds")

    def __init__(self, data=None, kind=None, *args, **fields):
        _doc_obj = fields.get("document")
        if _doc_obj is not None and not isinstance(_doc_obj, dict):
            _inner = _doc_obj.to_dict() if hasattr(
                _doc_obj, "to_dict") else {}
            super().__init__(_inner, _inner.get("kind") or kind
                             or "document")
            self.document = _doc_obj
            self._data = _inner
        elif isinstance(data, dict) and isinstance(
                data.get("document"), dict):
            inner = data["document"]
            super().__init__(inner, inner.get("kind") or kind
                             or "document")
            self.document = Document(
                inner, inner.get("kind") or "document")
            self._data = inner
        else:
            super().__init__(data, kind, *args, **fields)
            self.document = Document(self._data, self.kind)
        self.ttl_seconds = fields.get("ttl_seconds") \
            if fields else (data.get("ttl_seconds")
                            if isinstance(data, dict) else None)


class MessageMediaWebPage(_Media):
    """tl.types.MessageMediaWebPage: .webpage (WebPage)."""

    _fields = ("force_large_media", "force_small_media", "manual",
               "safe", "webpage")

    def __init__(self, data=None, kind=None, *args, **fields):
        data = dict(data) if isinstance(data, dict) else {}
        super().__init__(data, "webpage")
        page = data.get("webpage")
        self.webpage = page if isinstance(page, WebPage) else \
            WebPage(page if isinstance(page, dict) else data)
        self.url = self.webpage.url
        self.force_large_media = bool(data.get("force_large_media"))
        self.force_small_media = bool(data.get("force_small_media"))


class MessageMediaPaidMedia(_Media):
    """tl.types.MessageMediaPaidMedia: .extended_media items each
    carry .media (MessageMediaPhoto/Document or preview)."""

    _fields = ("stars_amount", "extended_media")

    def __init__(self, data=None, kind=None, *args, **fields):
        data = dict(data) if isinstance(data, dict) else {}
        super().__init__(data, "paid_media")
        self.stars_amount = data.get("stars_amount")
        self.extended_media = []
        for item in data.get("extended_media") or []:
            if isinstance(item, dict):
                media = _message_media_from_value(
                    item.get("media") or item)
                self.extended_media.append(types.SimpleNamespace(
                    media=media,
                    w=item.get("w"), h=item.get("h"),
                    duration=item.get("duration")))
            else:
                self.extended_media.append(item)


def _message_media_from_value(value):
    """Rust media dict -> Telethon MessageMedia* wrapper (isinstance
    checks in modules must hold), inner Photo/Document inside."""
    if value is None or value is False:
        return None
    if isinstance(value, (MessageMediaPhoto, MessageMediaDocument,
                          MessageMediaWebPage,
                          MessageMediaPaidMedia)):
        return value
    if isinstance(value, _Media):
        if isinstance(value, Photo):
            return MessageMediaPhoto(value._data, "photo")
        return MessageMediaDocument(value._data, value.kind)
    if isinstance(value, dict):
        kind = str(value.get("kind") or value.get("type") or "media")
        if kind == "photo":
            return MessageMediaPhoto(value, "photo")
        if kind == "webpage":
            return MessageMediaWebPage(value)
        if kind in ("paid_media", "paid"):
            return MessageMediaPaidMedia(value)
        if kind in ("document", "sticker", "video", "audio",
                    "voice", "gif", "animation"):
            return MessageMediaDocument(value, kind)
        return _media_from_value(value)
    return _media_from_value(value)


class InputPeerUser(_TLObject):
    _fields = ("user_id", "access_hash")

    def __init__(self, user_id=0, access_hash=0):
        self.user_id = int(user_id or 0)
        self.access_hash = access_hash or 0
        self.kind = "user"

    @property
    def chat_id(self):
        return self.user_id


class InputPeerChat(_TLObject):
    _fields = ("chat_id",)

    def __init__(self, chat_id=0):
        # TL field is the bare id; marked form is derived where
        # the shim needs a dialog id (_chat_id_from_ref).
        self.chat_id = abs(int(chat_id or 0))
        self.kind = "chat"


class InputPeerChannel(_TLObject):
    _fields = ("channel_id", "access_hash")

    def __init__(self, channel_id=0, access_hash=0):
        self.channel_id = abs(int(channel_id or 0))
        self.access_hash = access_hash or 0
        self.kind = "channel"

    @property
    def chat_id(self):
        return int("-100" + str(self.channel_id)) if self.channel_id else 0


class InputPeerSelf(InputPeerUser):
    _fields = ()

    def __init__(self):
        super().__init__(getattr(_STATE, "owner_id", None) or 0)


class TotalList(list):
    """Telethon TotalList: get_messages/get_dialogs/get_participants/
    get_profile_photos/get_stories results carry .total (the full
    count, which may exceed len() when limit cut the page)."""

    def __init__(self, items=(), total=None):
        super().__init__(items)
        self.total = int(total) if total is not None else len(self)


class _AsyncIter:
    """Telethon iter_* result: async iterator with .total (known
    after the first fetch; the sidecar fetches one page per RPC, so
    it is set as soon as iteration starts)."""

    def __init__(self, coro_factory):
        self._factory = coro_factory
        self._items = None
        self._index = 0
        self.total = None

    def __aiter__(self):
        return self

    async def __anext__(self):
        if self._items is None:
            result = await self._factory()
            if isinstance(result, TotalList):
                self.total = result.total
                self._items = list(result)
            else:
                self._items = list(result or [])
                self.total = len(self._items)
        if self._index >= len(self._items):
            raise StopAsyncIteration
        item = self._items[self._index]
        self._index += 1
        return item

    async def collect(self):
        return [item async for item in self]


class Dialog:
    """iter_dialogs item: id is the marked chat id, entity is inside."""

    def __init__(self, data):
        if isinstance(data, dict) and isinstance(data.get("entity"), dict):
            entity_data = data["entity"]
            meta = data
        elif isinstance(data, dict):
            entity_data = data
            meta = {}
        else:
            entity_data = {}
            meta = {}
        self.entity = Entity.from_dict(entity_data)
        self.id = self.entity.chat_id
        self.name = meta.get("name") or self.entity.title \
            or self.entity.first_name or ""
        self.title = self.entity.title or self.name
        self.unread_count = meta.get("unread_count") or 0
        self.unread_mentions_count = meta.get("unread_mentions_count") or 0
        self.pinned = bool(meta.get("pinned"))
        self.archived = bool(meta.get("archived"))
        self.draft = meta.get("draft")
        self.date = _tl_datetime(meta.get("date"))
        self.message = _event_from_dict(meta["last_message"]) \
            if isinstance(meta.get("last_message"), dict) else None
        self.is_user = self.entity.kind == "user"
        self.is_group = self.entity.kind == "chat" or bool(
            getattr(self.entity, "megagroup", False))
        self.is_channel = self.entity.kind == "channel" and not self.is_group

    @property
    def input_entity(self):
        return self.entity.input_entity

    def __repr__(self):
        return "Dialog(id=%r, name=%r)" % (self.id, self.name)


class _Rights(_TLObject):
    _fields = ()

    def __init__(self, *args, **kwargs):
        for index, field in enumerate(self._fields):
            if field in kwargs:
                value = kwargs[field]
            elif index < len(args):
                value = args[index]
            else:
                value = None
            setattr(self, field, value)

    def to_dict(self):
        return {f: getattr(self, f) for f in self._fields
                if getattr(self, f) is not None}

    @classmethod
    def from_value(cls, value):
        if isinstance(value, cls):
            return value
        if isinstance(value, dict):
            return cls(**{k: v for k, v in value.items()
                          if k in cls._fields})
        return cls()


class ChatAdminRights(_Rights):
    _fields = ("change_info", "post_messages", "edit_messages",
               "delete_messages", "ban_users", "invite_users",
               "pin_messages", "add_admins", "anonymous", "manage_call",
               "other", "manage_topics", "post_stories", "edit_stories",
               "delete_stories", "manage_direct_messages",
               "manage_ranks", "manage_linked_peers",
               "manage_welcome_messages")


class ChatBannedRights(_Rights):
    _fields = ("until_date", "view_messages", "send_messages",
               "send_media", "send_stickers", "send_gifs", "send_games",
               "send_inline", "embed_links", "send_polls",
               "change_info", "invite_users", "pin_messages",
               "manage_topics", "send_photos", "send_videos",
               "send_roundvideos", "send_audios", "send_voices",
               "send_docs", "send_plain", "edit_rank",
               "send_reactions", "manage_linked_peers")


class ParticipantPermissions:
    """get_permissions result: is_creator/is_admin + rights."""

    def __init__(self, data=None):
        data = data if isinstance(data, dict) else {}
        participant = data.get("participant") or data
        self.participant = types.SimpleNamespace(**participant) \
            if isinstance(participant, dict) else participant
        ptype = str(participant.get("type") or data.get("type") or "")
        self.is_creator = bool(data.get("is_creator")
                               or ptype == "creator")
        self.is_admin = bool(data.get("is_admin") or self.is_creator
                             or ptype == "admin")
        self.admin_rights = ChatAdminRights.from_value(
            participant.get("admin_rights") or data.get("admin_rights"))
        self.banned_rights = ChatBannedRights.from_value(
            participant.get("banned_rights") or data.get("banned_rights"))
        self.rank = participant.get("rank") or data.get("rank")
        self._data = data


class _UploadedFile:
    """upload_file handle: pass back into send_file/raw requests."""

    def __init__(self, result, name=None):
        result = result if isinstance(result, dict) else {}
        self.token = (result.get("uploaded_token") or result.get("token")
                      or result.get("handle"))
        self.id = result.get("id") or 0
        self.name = result.get("name") or result.get("file_name") or name
        self.size = result.get("size")
        self.path = result.get("path")
        self._result = result

    def to_dict(self):
        return {"uploaded_token": self.token, "id": self.id,
                "name": self.name, "size": self.size, "path": self.path}

    def __bool__(self):
        return bool(self.token or self.path or self.id)

    def __repr__(self):
        return "InputFile(name=%r, size=%r)" % (self.name, self.size)


async def _maybe_await(value):
    if inspect.isawaitable(value):
        return await value
    return value


def _call_with_arity(func, *candidates):
    """Call func with as many of candidates as its signature accepts."""
    try:
        sig = inspect.signature(func)
    except (TypeError, ValueError):
        return func(*candidates)
    params = list(sig.parameters.values())
    if any(p.kind == inspect.Parameter.VAR_POSITIONAL for p in params):
        return func(*candidates)
    positional = [p for p in params if p.kind in (
        inspect.Parameter.POSITIONAL_ONLY,
        inspect.Parameter.POSITIONAL_OR_KEYWORD)]
    return func(*candidates[:len(positional)])


# --------------------------------------------------------------------------
# Database: one JSON file {"db": {owner: {key: value}}, "config": {...},
# "installed": [module names]}. Hikka-style sync get/set returns native
# objects; MCUB-style async db_get returns str|None like the original
# (non-str values are JSON-dumped), db_set stores the native value.
# --------------------------------------------------------------------------

class PointerList(list):
    def __init__(self, setter, initial=None):
        super().__init__(initial or [])
        self._setter = setter

    def _save(self):
        self._setter(list(self))

    @property
    def data(self):
        return list(self)

    @data.setter
    def data(self, value):
        list.clear(self)
        list.extend(self, value or [])
        self._save()

    def append(self, v):
        list.append(self, v); self._save()

    def extend(self, v):
        list.extend(self, v); self._save()

    def insert(self, i, v):
        list.insert(self, i, v); self._save()

    def remove(self, v):
        list.remove(self, v); self._save()

    def pop(self, i=-1):
        v = list.pop(self, i); self._save(); return v

    def clear(self):
        list.clear(self); self._save()

    def __setitem__(self, i, v):
        list.__setitem__(self, i, v); self._save()

    def __delitem__(self, i):
        list.__delitem__(self, i); self._save()

    def __iadd__(self, other):
        list.__iadd__(self, other); self._save(); return self

    def sort(self, **kwargs):
        list.sort(self, **kwargs); self._save()

    def reverse(self):
        list.reverse(self); self._save()

    def __imul__(self, n):
        list.__imul__(self, n); self._save(); return self


class PointerDict(dict):
    def __init__(self, setter, initial=None):
        super().__init__(initial or {})
        self._setter = setter

    def _save(self):
        self._setter(dict(self))

    @property
    def data(self):
        return dict(self)

    @data.setter
    def data(self, value):
        dict.clear(self)
        dict.update(self, value or {})
        self._save()

    def __setitem__(self, k, v):
        dict.__setitem__(self, k, v); self._save()

    def __delitem__(self, k):
        dict.__delitem__(self, k); self._save()

    def update(self, *a, **k):
        dict.update(self, *a, **k); self._save()

    def setdefault(self, k, default=None):
        v = dict.setdefault(self, k, default); self._save(); return v

    def pop(self, k, default=None):
        v = dict.pop(self, k, default); self._save(); return v

    def clear(self):
        dict.clear(self); self._save()

    def popitem(self):
        item = dict.popitem(self); self._save(); return item


class _DbBucket(dict):
    def __init__(self, db, owner):
        super().__init__(db._data["db"].get(owner) or {})
        self._db = db
        self._owner = owner

    def __setitem__(self, k, v):
        dict.__setitem__(self, k, v)
        self._db.set(self._owner, k, v)

    def __delitem__(self, k):
        dict.__delitem__(self, k)
        self._db.delete(self._owner, k)

    def update(self, *a, **k):
        other = dict(*a, **k)
        for key, value in other.items():
            self[key] = value

    def pop(self, k, default=None):
        if k in self:
            value = dict.pop(self, k)
            self._db.delete(self._owner, k)
            return value
        return default

    def clear(self):
        for key in list(self.keys()):
            del self[key]

    def setdefault(self, k, default=None):
        if k not in self:
            self[k] = default
        return self[k]


def _atomic_write_json(path, data, indent=None):
    """Crash-safe JSON write: tmp file in the same directory, fsync,
    0600 (db/config hold module secrets), os.replace, dir fsync."""
    tmp = path + ".tmp"
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            json.dump(data, f, ensure_ascii=False, indent=indent)
            f.flush()
            os.fsync(f.fileno())
        os.chmod(tmp, 0o600)
        os.replace(tmp, path)
    except Exception:
        try:
            os.unlink(tmp)
        except Exception:
            pass
        raise
    try:
        dir_fd = os.open(os.path.dirname(os.path.abspath(path)),
                         os.O_RDONLY)
        try:
            os.fsync(dir_fd)
        finally:
            os.close(dir_fd)
    except Exception:
        pass


class Database:
    def __init__(self, path):
        self._path = path
        self._defer = 0
        self._dirty = False
        self._dirty_configs = {}
        self._kernel_cache = None
        self._data = {"db": {}, "config": {}, "installed": []}
        try:
            with open(path, "r", encoding="utf-8") as f:
                raw = json.load(f)
            if isinstance(raw, dict):
                for key in self._data:
                    if isinstance(raw.get(key), type(self._data[key])):
                        self._data[key] = raw[key]
        except Exception:
            pass

    def begin_defer(self):
        self._defer += 1

    def flush_deferred(self):
        self._defer = max(0, self._defer - 1)
        if self._defer:
            return
        if self._dirty:
            self._dirty = False
            self._save_now()
        if self._dirty_configs:
            configs = self._dirty_configs
            self._dirty_configs = {}
            self._write_kernel_configs(configs)

    def _save(self):
        if self._defer:
            self._dirty = True
            return
        self._save_now()

    def _save_now(self):
        try:
            _atomic_write_json(self._path, _jsonable(self._data))
        except Exception as e:
            _log("db save failed: %s" % e)

    # hikka-style sync API
    def get(self, owner, key=None, default=None):
        if key is None:
            return _dejsonable(self._data["db"].get(owner, default))
        bucket = self._data["db"].get(owner) or {}
        if key in bucket:
            return _dejsonable(bucket[key])
        # After restart int keys came back as JSON strings.
        if str(key) in bucket:
            return _dejsonable(bucket[str(key)])
        return default

    def set(self, owner, key, value=None):
        # Keep native objects in memory (int dict keys, bytes,
        # tuples); _jsonable only at file write.
        if value is None and isinstance(key, dict):
            self._data["db"][owner] = key
        else:
            self._data["db"].setdefault(owner, {})[key] = value
        self._save()
        return True

    def delete(self, owner, key=None):
        bucket = self._data["db"].get(owner) or {}
        if key is None:
            self._data["db"].pop(owner, None)
        else:
            bucket.pop(key, None)
        self._save()
        return True

    def pointer(self, owner, key, default=None, item_type=None):
        value = self.get(owner, key, default)
        setter = lambda v: self.set(owner, key, v)
        if isinstance(value, dict):
            return PointerDict(setter, value)
        if isinstance(value, list):
            return PointerList(setter, value)
        if isinstance(default, dict):
            return PointerDict(setter, default)
        return PointerList(setter, default if isinstance(default, list) else [])

    def __getitem__(self, owner):
        return _DbBucket(self, owner)

    def __setitem__(self, owner, value):
        self.set(owner, value)

    def setdefault(self, owner, default=None):
        if owner not in self._data["db"]:
            self._data["db"][owner] = _jsonable(default or {})
            self._save()
        return _DbBucket(self, owner)

    def keys(self):
        return list(self._data["db"].keys())

    def save(self):
        self._save()
        return True

    # MCUB-style async API (db_get returns str|None, like the original)
    async def db_get(self, module, key, default=None):
        value = self.get(module, key, _UNSET)
        if value is _UNSET:
            return default
        if value is None or isinstance(value, str):
            return value
        return json.dumps(value, ensure_ascii=False)

    async def db_set(self, module, key, value):
        self.set(module, key, value)

    async def db_delete(self, module, key):
        self.delete(module, key)

    async def db_get_module_keys(self, module):
        return list((self._data["db"].get(module) or {}).keys())

    async def async_get(self, module, key, default=None):
        return self.get(module, key, default)

    async def async_set(self, module, key, value):
        self.set(module, key, value)

    # config + installed bookkeeping
    def _kernel_config_path(self):
        # Next to the sidecar db (the RCUB dir on device), not cwd:
        # cwd may differ from the install dir and polluted tests.
        return os.environ.get("RCUB_CONFIG") or os.path.join(
            os.path.dirname(os.path.abspath(_DB_PATH)), "config.json")

    def _kernel_config(self):
        # mtime-cached: get_config used to re-read+parse the whole
        # config.json for every module bind at startup.
        path = self._kernel_config_path()
        try:
            mtime = os.stat(path).st_mtime_ns
        except Exception:
            return {}
        if self._kernel_cache and self._kernel_cache[0] == mtime:
            return self._kernel_cache[1]
        try:
            with open(path, encoding="utf-8") as f:
                kernel = json.load(f)
            if not isinstance(kernel, dict):
                kernel = {}
        except Exception:
            kernel = {}
        self._kernel_cache = (mtime, kernel)
        return kernel

    def _kernel_config_fresh(self):
        # Whole-file writers must merge into what is on disk NOW,
        # not the mtime cache: a stale cached snapshot resurrects
        # keys Rust already changed (command_prefix "w" came back
        # this way after the base-prefix migration reset it).
        path = self._kernel_config_path()
        try:
            with open(path, encoding="utf-8") as f:
                kernel = json.load(f)
            if not isinstance(kernel, dict):
                kernel = {}
        except Exception:
            kernel = {}
        try:
            self._kernel_cache = (os.stat(path).st_mtime_ns, kernel)
        except Exception:
            self._kernel_cache = None
        return kernel

    def get_config(self, module):
        # Merge kernel config.json module_configs (what .cfg edits)
        # over the sidecar copy: they used to be separate stores, so
        # .cfg changes never reached modules (incl. Hotaru password).
        merged = dict(self._data["config"].get(module) or {})
        stored = ((self._kernel_config().get("module_configs") or {})
                  .get(module) or {})
        if isinstance(stored, dict):
            merged.update(stored)
        if module in self._dirty_configs:
            merged.update(self._dirty_configs[module])
        return merged

    def _write_kernel_configs(self, configs):
        try:
            path = self._kernel_config_path()
            kernel = dict(self._kernel_config_fresh())
            module_configs = dict(kernel.get("module_configs") or {})
            for module, data in configs.items():
                module_configs[module] = _jsonable(data)
            kernel["module_configs"] = module_configs
            _atomic_write_json(path, kernel, indent=2)
            self._kernel_cache = None
        except Exception:
            pass

    def set_config(self, module, data):
        data = _jsonable(data)
        # Steady-state restart: both stores already hold exactly
        # this data (every module bind republishes its config).
        # Skipping keeps flush_deferred from rewriting the whole
        # .rcub_db.json + config.json on every boot for nothing.
        kernel_stored = ((self._kernel_config()
                          .get("module_configs") or {}).get(module))
        sidecar_same = self._data["config"].get(module) == data
        kernel_same = kernel_stored == data
        if sidecar_same and kernel_same:
            return
        if not sidecar_same:
            self._data["config"][module] = data
            self._save()
        if kernel_same:
            return
        if self._defer:
            # Startup: one config.json rewrite for all modules at
            # flush, not one full read+write per module bind.
            self._dirty_configs[module] = data
        else:
            self._write_kernel_configs({module: data})

    def is_installed(self, module):
        return module in self._data["installed"]

    def mark_installed(self, module):
        if module not in self._data["installed"]:
            self._data["installed"].append(module)
            self._save()


_DB = Database(_DB_PATH)

# --------------------------------------------------------------------------
# Validators + ModuleConfig (module_config.py / hikka_compat validators)
# --------------------------------------------------------------------------

class ValidationError(Exception):
    pass


class Validator:
    internal_id = "Validator"
    secret = False

    def __init__(self, default=None, doc=None, internal_id=None):
        self.default = default
        self.doc = doc or {"en": ""}
        if internal_id:
            self.internal_id = internal_id

    def validate(self, value):
        return value

    def to_python(self, value):
        return self.validate(value)

    def to_storage(self, value):
        return _jsonable(value)

    @property
    def type_name(self):
        return getattr(self, "internal_id", type(self).__name__)


class Boolean(Validator):
    internal_id = "Boolean"

    def validate(self, value):
        if isinstance(value, bool):
            return value
        if isinstance(value, str):
            v = value.strip().lower()
            if v in ("true", "1", "yes", "on", "y"):
                return True
            if v in ("false", "0", "no", "off", "n"):
                return False
        if isinstance(value, (int, float)) and value in (0, 1):
            return bool(value)
        raise ValidationError("Expected boolean, got %s" % type(value).__name__)


class Integer(Validator):
    internal_id = "Integer"

    def __init__(self, default=None, min=None, max=None, **kw):
        super().__init__(default, doc=kw.get("doc"))
        self.min = min if min is not None else kw.get("minimum")
        self.max = max if max is not None else kw.get("maximum")
        self.minimum = self.min
        self.maximum = self.max
        self.digits = kw.get("digits")

    def validate(self, value):
        if value is None:
            raise ValidationError("Expected integer, got None")
        if isinstance(value, bool):
            raise ValidationError("Expected integer, got bool")
        if isinstance(value, float) and not value.is_integer():
            raise ValidationError("Expected integer, got non-integral float")
        try:
            val = int(value)
        except (TypeError, ValueError):
            raise ValidationError(
                "Expected integer, got %s" % type(value).__name__)
        if self.min is not None and val < self.min:
            raise ValidationError("Value must be >= %s" % self.min)
        if self.max is not None and val > self.max:
            raise ValidationError("Value must be <= %s" % self.max)
        if self.digits is not None and len(str(abs(val))) != self.digits:
            raise ValidationError(
                "Value must have exactly %s digits" % self.digits)
        return val


class Float(Validator):
    internal_id = "Float"

    def __init__(self, default=None, min=None, max=None, **kw):
        super().__init__(default, doc=kw.get("doc"))
        self.min = min if min is not None else kw.get("minimum")
        self.max = max if max is not None else kw.get("maximum")
        self.minimum = self.min
        self.maximum = self.max

    def validate(self, value):
        if value is None:
            raise ValidationError("Expected float, got None")
        if isinstance(value, bool):
            raise ValidationError("Expected float, got bool")
        try:
            val = float(value)
        except (TypeError, ValueError):
            raise ValidationError("Expected float, got %s" % type(value).__name__)
        if self.min is not None and val < self.min:
            raise ValidationError("Value must be >= %s" % self.min)
        if self.max is not None and val > self.max:
            raise ValidationError("Value must be <= %s" % self.max)
        return val


class String(Validator):
    internal_id = "String"

    def __init__(self, default="", min_len=None, max_len=None,
                 supports_placeholders=False, placeholder_scope=None, **kw):
        super().__init__(default, doc=kw.get("doc"))
        self.min_len = min_len
        self.max_len = max_len
        self.supports_placeholders = supports_placeholders
        self.placeholder_scope = placeholder_scope

    def validate(self, value):
        val = "" if value is None else str(value)
        if self.min_len is not None and len(val) < self.min_len:
            raise ValidationError("String length must be >= %s" % self.min_len)
        if self.max_len is not None and len(val) > self.max_len:
            raise ValidationError("String length must be <= %s" % self.max_len)
        return val


class Placeholders(String):
    internal_id = "Placeholders"

    def __init__(self, default="", min_len=None, max_len=None,
                 placeholder_scope="any", **kw):
        super().__init__(default, min_len, max_len, True, placeholder_scope)


class Link(String):
    internal_id = "Link"

    def __init__(self, default="", schemes=None,
                 require_netloc=True, **kw):
        super().__init__(default, **kw)
        self.schemes = tuple(s.lower() for s in schemes) if schemes else None
        self.require_netloc = require_netloc

    def validate(self, value):
        val = super().validate(value)
        if val is None:
            raise ValidationError("Expected URL, got None")
        val = val.strip()
        parsed = urlparse(val)
        if not parsed.scheme:
            raise ValidationError("Expected URL with scheme")
        if self.schemes and parsed.scheme.lower() not in self.schemes:
            raise ValidationError(
                "URL scheme must be one of: %s" % ", ".join(self.schemes))
        if self.require_netloc and not parsed.netloc:
            raise ValidationError("Expected URL with host")
        return val


class RegExp(String):
    internal_id = "RegExp"

    def __init__(self, pattern, default="", flags=0, fullmatch=False, **kw):
        if isinstance(default, int) and not isinstance(default, bool):
            # Hikka RegExp(pattern, flags): second positional is flags.
            flags, default = default, ""
        super().__init__(default, **kw)
        self.pattern = pattern.pattern if isinstance(pattern, re.Pattern) \
            else str(pattern)
        self.flags = pattern.flags if isinstance(pattern, re.Pattern) else flags
        self.fullmatch = fullmatch
        self.regex = pattern if isinstance(pattern, re.Pattern) \
            else re.compile(self.pattern, flags)

    def validate(self, value):
        val = super().validate(value)
        if val is None:
            raise ValidationError("Expected string, got None")
        ok = self.regex.fullmatch(val) if self.fullmatch \
            else self.regex.match(val)
        if not ok:
            raise ValidationError(
                "String must match regular expression: %s" % self.pattern)
        return val


class TelegramID(Integer):
    internal_id = "TelegramID"

    def __init__(self, default=0, min=None, max=None,
                 allow_zero=False, **kw):
        self.allow_zero = bool(allow_zero)
        super().__init__(default, min, max, **kw)

    def validate(self, value):
        val = super().validate(value)
        if val == 0 and not self.allow_zero:
            raise ValidationError("Telegram ID cannot be zero")
        return val


class NoneType(Validator):
    internal_id = "NoneType"

    def validate(self, value):
        if value is None:
            return None
        if isinstance(value, str) and value.strip().lower() in ("", "none", "null"):
            return None
        raise ValidationError("Expected None")


class Emoji(String):
    internal_id = "Emoji"

    def __init__(self, default="", min_count=1, max_count=None, **kw):
        super().__init__(default, **kw)
        self.min_count = min_count
        self.max_count = max_count
        self.length = kw.get("length")

    def validate(self, value):
        val = super().validate(value)
        if not val:
            raise ValidationError("Expected emoji, got empty string")
        if self.length is not None and len(val) != self.length:
            raise ValidationError(
                "Expected exactly %s emoji" % self.length)
        if self.min_count is not None and len(val) < self.min_count:
            raise ValidationError(
                "Expected at least %s emoji" % self.min_count)
        if self.max_count is not None and len(val) > self.max_count:
            raise ValidationError(
                "Expected at most %s emoji" % self.max_count)
        return val


class EntityLike(Validator):
    internal_id = "EntityLike"

    def __init__(self, default="", **kw):
        super().__init__(default, doc=kw.get("doc"))

    def validate(self, value):
        val = "" if value is None else str(value)
        if not val:
            raise ValidationError("Expected entity-like value, got empty")
        return val


class Choice(Validator):
    internal_id = "Choice"

    def __init__(self, choices=None, default=None, **kw):
        if choices is None:
            choices = kw.get("options") or []
        self.choices = list(choices)
        self.possible_values = self.choices
        super().__init__(
            default if default is not None
            else (self.choices[0] if self.choices else None),
            doc=kw.get("doc"))

        def _validate(value, _self=self):
            if value not in _self.choices:
                raise ValidationError("Value must be one of: %s"
                                      % ", ".join(map(str, _self.choices)))
            return value

        _validate.keywords = {"possible_values": self.possible_values}
        self.validate = _validate


class MultiChoice(Validator):
    internal_id = "MultiChoice"

    def __init__(self, choices=None, default=None, **kw):
        if choices is None:
            choices = kw.get("options") or kw.get("possible_values") or []
        self.choices = list(choices)
        self.possible_values = self.choices
        super().__init__(default or [], doc=kw.get("doc"))

        def _validate(value, _self=self):
            if not isinstance(value, (list, tuple, set)):
                value = [value]
            invalid = [v for v in value if v not in _self.choices]
            if invalid:
                raise ValidationError("Invalid choices: %s" % invalid)
            return list(value)

        _validate.keywords = {"possible_values": self.possible_values}
        self.validate = _validate


class Series(Validator):
    internal_id = "Series"

    def __init__(self, validator=None, default=None, min_len=None,
                 max_len=None, separator=None, **kw):
        if isinstance(validator, str):
            # Hikka Series(separator=",", validator=...): the first
            # positional argument is the separator, not a validator.
            if separator is None:
                separator = validator
            validator = kw.pop("validator", None)
        if validator is None:
            validator = kw.pop("validator", None)
        self.validator = validator
        self.min_len = min_len
        self.max_len = max_len
        self.separator = "," if separator is None else separator
        super().__init__(default if default is not None else [],
                         doc=kw.get("doc"))

    def validate(self, value):
        if isinstance(value, str):
            value = [v.strip() for v in value.split(self.separator)
                     if v.strip()] if self.separator else [value]
        if isinstance(value, (set, frozenset)):
            value = list(value)
        if not isinstance(value, (list, tuple)):
            raise ValidationError("Expected a list")
        result = list(value)
        if self.validator is not None:
            result = [self.validator.validate(v) for v in result]
        if self.min_len is not None and len(result) < self.min_len:
            raise ValidationError("At least %s items required" % self.min_len)
        if self.max_len is not None and len(result) > self.max_len:
            raise ValidationError("At most %s items allowed" % self.max_len)
        return result


class Union(Validator):
    internal_id = "Union"

    def __init__(self, *validators, default=_UNSET, **kw):
        if not validators:
            raise ValueError("Union requires at least one validator")
        self.validators = validators
        super().__init__(validators[0].default if default is _UNSET else default)

    def validate(self, value):
        errors = []
        for v in self.validators:
            try:
                return v.validate(value)
            except ValidationError as e:
                errors.append(str(e))
        raise ValidationError("Value must match one of: %s. Errors: %s" % (
            ", ".join(v.type_name for v in self.validators), "; ".join(errors)))


class Secret(Validator):
    internal_id = "Secret"
    secret = True


class Hidden(Validator):
    internal_id = "Hidden"
    secret = True

    def __init__(self, validator=None, default=None, **kw):
        self.validator = validator
        if default is None and validator is not None:
            default = validator.default
        super().__init__(default, doc=kw.get("doc"))

    def validate(self, value):
        if self.validator is None:
            return value
        return self.validator.validate(value)

    def to_python(self, value):
        if self.validator is None:
            return value
        return self.validator.to_python(value)

    def to_storage(self, value):
        if self.validator is None:
            return _jsonable(value)
        return self.validator.to_storage(value)


class List(Validator):
    internal_id = "List"

    def __init__(self, default=None, item_type=None, **kw):
        super().__init__(default or [])
        self.item_type = item_type

    def validate(self, value):
        if not isinstance(value, list):
            raise ValidationError("Expected list")
        result = list(value)
        if isinstance(self.item_type, Validator):
            result = [self.item_type.validate(v) for v in result]
        elif self.item_type is not None:
            for v in result:
                if not isinstance(v, self.item_type):
                    raise ValidationError(
                        "List items must be of type %s" % self.item_type.__name__)
        return result


class DictType(Validator):
    internal_id = "DictType"

    def __init__(self, default=None, key_type=None, value_type=None, **kw):
        super().__init__(default or {})
        self.key_type = key_type
        self.value_type = value_type

    def validate(self, value):
        if not isinstance(value, dict):
            raise ValidationError("Expected dictionary")
        return dict(value)


class RandomLinkList(list):
    def random(self):
        return random.choice(self) if self else None


class RandomLink(Series):
    internal_id = "RandomLink"

    def __init__(self, default=None, **kw):
        super().__init__(validator=Link(), default=default, min_len=1)

    def validate(self, value):
        return RandomLinkList(super().validate(value))


class validators:
    ValidationError = ValidationError
    Validator = Validator
    Boolean = Boolean
    Integer = Integer
    Float = Float
    String = String
    Choice = Choice
    MultiChoice = MultiChoice
    Series = Series
    RegExp = RegExp
    Link = Link
    Hidden = Hidden
    TelegramID = TelegramID
    EntityLike = EntityLike
    NoneType = NoneType
    Union = Union
    Emoji = Emoji
    RandomLink = RandomLink
    RandomLinkList = RandomLinkList
    Secret = Secret
    List = List
    DictType = DictType
    Placeholders = Placeholders


class ConfigValue:
    """MCUB: ConfigValue(key, default, description=..., validator=...)
    Hikka: ConfigValue(option, default, doc, validator=...)"""

    def __init__(self, key=None, default=None, description=None,
                 validator=None, doc=None, hidden=False, on_change=None,
                 show_if=True, option=None, **kw):
        if isinstance(description, Validator) and validator is None:
            validator, description = description, None
        if doc is not None and description is None:
            description = doc
        self.key = key if key is not None else option
        self.option = self.key
        if default is None and validator is not None:
            default = getattr(validator, "default", None)
        self._default = default
        self._description = description
        self.validator = validator or Validator(default)
        self.hidden = hidden
        self.on_change = on_change
        self._show_if = show_if
        self._value = _UNSET

    @property
    def default(self):
        return self._default() if callable(self._default) else self._default

    def get_description(self, owner=None):
        raw = self._description
        if callable(raw):
            try:
                raw = _call_with_arity(raw, owner)
            except Exception:
                raw = None
        return str(raw or "")

    @property
    def description(self):
        return self.get_description()

    @description.setter
    def description(self, value):
        self._description = value

    @property
    def doc(self):
        return self.get_description() or "No description"

    @doc.setter
    def doc(self, value):
        self._description = value

    @property
    def is_secret(self):
        return bool(getattr(self.validator, "secret", False))

    def is_visible(self, owner=None):
        raw = self._show_if
        if callable(raw):
            try:
                return bool(_call_with_arity(raw, owner))
            except Exception:
                return True
        return bool(raw)

    def set_value(self, value):
        self._value = self.validator.validate(value)

    def get_value(self):
        if self._value is _UNSET:
            default = self.default
            if isinstance(default, (list, dict)):
                import copy as _copy
                self._value = _copy.deepcopy(default)
                return self._value
            return default
        return self._value

    @property
    def value(self):
        return self.get_value()

    @value.setter
    def value(self, v):
        self.set_value(v)

    def set_no_raise(self, value, mark=True):
        try:
            self.set_value(value)
        except ValidationError:
            self._value = self.default

    def to_storage(self):
        return self.validator.to_storage(self.get_value())

    def from_storage(self, stored):
        self._value = self.validator.to_python(stored)


class _UiItem:
    ui_only = True
    ui_type = "ui"

    def __init__(self, *args, **kwargs):
        self.args = args
        self.kwargs = kwargs
        self.key = kwargs.get("key")
        self.items = kwargs.get("items") or (
            list(args[0]) if args and isinstance(args[0], (list, tuple)) else [])

    def _text(self, name):
        raw = self.kwargs.get(name)
        if callable(raw):
            try:
                raw = raw()
            except Exception:
                raw = None
        return str(raw or "")

    @property
    def button_text(self):
        return self._text("button_text") or self._text("text") \
            or self._text("title")

    @property
    def title(self):
        return self._text("title")

    @property
    def description(self):
        return self._text("description")

    @property
    def text(self):
        return self._text("text")

    def get_button_text(self, owner=None):
        return self.button_text

    def get_title(self, owner=None):
        return self.title

    def get_description(self, owner=None):
        return self.description

    def get_text(self, owner=None):
        return self.text

    def get_url(self, owner=None):
        return self._text("url")

    def is_visible(self, owner=None):
        return True

    async def trigger_on_click(self, owner=None, event=None):
        callback = self.kwargs.get("on_click") or self.kwargs.get("callback")
        if callable(callback):
            await _maybe_await(_call_with_arity(callback, owner, event))


class Buttons(_UiItem):
    ui_type = "buttons"


class Row(_UiItem):
    ui_type = "row"


class Divider(_UiItem):
    ui_type = "divider"


class Url(_UiItem):
    ui_type = "url"


class Callback(_UiItem):
    ui_type = "callback"


class Status(_UiItem):
    ui_type = "status"


class Notice(_UiItem):
    ui_type = "notice"


class Answer(_UiItem):
    ui_type = "answer"


class Group(_UiItem):
    ui_type = "group"

    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        if not self.items:
            self.items = [a for a in args if isinstance(a, (ConfigValue, _UiItem))]


class ModuleConfig(dict):
    """Dict-like config. Accepts ConfigValue/UI items, or the old Hikka
    triple form ModuleConfig("key", default, "doc", ...)."""

    def __init__(self, *items, on_change=None, version=None, migrate=None,
                 custom_handler=None, **kw):
        self._values = {}
        self._ui_items = {}
        self._group_items = {}
        self._order = []
        self._owner = None
        self._persist = None
        self._loading = False
        self.on_change = on_change
        self.version = version
        self.migrate = migrate
        self.custom_handler = custom_handler
        if items and not any(isinstance(i, (ConfigValue, _UiItem))
                             for i in items):
            triples = []
            for i in range(0, len(items) - 2, 3):
                triples.append(ConfigValue(items[i], items[i + 1],
                                           description=items[i + 2]))
            items = tuple(triples)
        for index, item in enumerate(items):
            self._register_item(item, index, self._order)
        dict.__init__(self)
        self._sync()

    def _register_item(self, item, index, order):
        if isinstance(item, _UiItem):
            key = item.key or "%s_%s" % (item.ui_type, index)
            item.key = key
            self._ui_items[key] = item
            order.append(key)
            if item.ui_type == "group":
                group_order = []
                self._group_items[key] = group_order
                for child_index, child in enumerate(item.items or []):
                    self._register_item(
                        child, "%s_%s" % (index, child_index), group_order)
            return
        if not isinstance(item, ConfigValue):
            raise TypeError("ModuleConfig accepts only ConfigValue or UI items")
        self._values[item.key] = item
        order.append(item.key)

    def _sync(self):
        dict.clear(self)
        for key, cv in self._values.items():
            dict.__setitem__(self, key, cv.get_value())

    def bind_owner(self, owner):
        self._owner = owner
        return self

    def set_custom_handler(self, callback):
        self.custom_handler = callback
        return self

    async def trigger_custom_handler(self, owner=None, event=None, data=None):
        if self.custom_handler is None:
            return None
        return await _maybe_await(
            _call_with_arity(self.custom_handler, owner, event, data))

    def set_on_change(self, key_or_callback, callback=None):
        if callback is None and (callable(key_or_callback)
                                 or key_or_callback is None):
            self.on_change = key_or_callback
            return self
        if key_or_callback not in self._values:
            raise KeyError("Unknown config key: %s" % key_or_callback)
        self._values[key_or_callback].on_change = callback
        return self

    def _refresh(self):
        # .cfg edits land in config.json (Rust); the live module
        # must see them without restart and must not clobber them
        # on its next write. Store read is mtime-cached in _DB.
        if self._loading or self._owner is None \
                or getattr(self, "_refreshing", False):
            return
        name = getattr(self._owner, "name", None)
        if not name:
            return
        try:
            stored = _DB.get_config(name)
        except Exception:
            return
        if not stored or stored == getattr(self, "_last_store", None):
            return
        self._refreshing = True
        try:
            self.from_dict(stored)
            self._last_store = dict(stored)
        except Exception:
            pass
        finally:
            self._refreshing = False

    def reset_to_defaults(self, *keys, trigger_on_change=True):
        for key in (keys or list(self._values)):
            if trigger_on_change:
                self[key] = self._values[key].default
            else:
                self._values[key].set_value(self._values[key].default)
        self._sync()
        if not trigger_on_change and self._persist is not None:
            try:
                self._persist(self.to_dict())
                self._last_store = self.to_dict()
            except Exception as e:
                _log("config persist failed: %s" % e)
        return self

    def _run_callbacks(self, key, old, new):
        cv = self._values[key]
        for callback, args in (
                (cv.on_change, (self._owner, old, new)),
                (self.on_change, (self._owner, key, old, new))):
            if not callable(callback):
                continue
            try:
                result = _call_with_arity(callback, *args)
                if inspect.isawaitable(result):
                    try:
                        asyncio.get_running_loop().create_task(result)
                    except RuntimeError:
                        result.close()
            except Exception as e:
                _log("config on_change %s failed: %s" % (key, e))

    def __getitem__(self, key):
        if key not in self._values:
            raise KeyError("Unknown config key: %s" % key)
        self._refresh()
        value = self._values[key].get_value()
        if isinstance(value, list) and not isinstance(
                value, PointerList):
            return PointerList(
                lambda v, _k=key: self.__setitem__(_k, v), value)
        if isinstance(value, dict) and not isinstance(
                value, PointerDict):
            return PointerDict(
                lambda v, _k=key: self.__setitem__(_k, v), value)
        return value

    def __setitem__(self, key, value):
        if key not in self._values:
            raise KeyError("Unknown config key: %s" % key)
        self._refresh()
        cv = self._values[key]
        old = cv.get_value()
        cv.set_value(value)
        dict.__setitem__(self, key, cv.get_value())
        if not self._loading:
            if self._persist is not None:
                try:
                    self._persist(self.to_dict())
                    self._last_store = self.to_dict()
                except Exception as e:
                    _log("config persist failed: %s" % e)
            self._run_callbacks(key, old, cv.get_value())
            hook = getattr(self._owner, "on_config_update", None)
            if callable(hook) and type(self._owner).__dict__.get(
                    "on_config_update") is not None:
                try:
                    result = hook(key, old, cv.get_value())
                    if inspect.isawaitable(result):
                        asyncio.get_running_loop().create_task(result)
                except Exception:
                    pass

    def __contains__(self, key):
        return key in self._values

    def __iter__(self):
        return iter(list(self._values))

    def __len__(self):
        return len(self._values)

    def set_no_raise(self, key, value, mark=True):
        if key not in self._values:
            return False
        try:
            self._values[key].set_value(value)
        except ValidationError:
            self._values[key]._value = self._values[key].default
        self._sync()
        if self._persist is not None:
            try:
                self._persist(self.to_dict())
                self._last_store = self.to_dict()
            except Exception as e:
                _log("config persist failed: %s" % e)
        return True

    def get(self, key, default=None):
        return self[key] if key in self._values else default

    def items(self):
        return [(k, cv.get_value()) for k, cv in self._values.items()]

    def keys(self):
        return list(self._values)

    def values(self):
        return [cv.get_value() for cv in self._values.values()]

    def update(self, mapping=None, **kwargs):
        data = dict(mapping) if mapping else {}
        data.update(kwargs)
        for key, value in data.items():
            self[key] = value

    def pop(self, key, *args):
        if key not in self._values:
            if args:
                return args[0]
            raise KeyError(key)
        value = self[key]
        self[key] = self._values[key].default
        return value

    def __delitem__(self, key):
        if key not in self._values:
            raise KeyError(key)
        self[key] = self._values[key].default

    def setdefault(self, key, default=None):
        if key not in self._values:
            return default
        current = self[key]
        if current is None and default is not None:
            self[key] = default
            return self[key]
        return current

    def popitem(self):
        if not self._values:
            raise KeyError("popitem(): dictionary is empty")
        key = next(reversed(list(self._values)))
        return key, self.pop(key)

    def ui_items(self):
        return [(k, self._values[k].get_value() if k in self._values
                 else self._ui_items[k]) for k in self._order]

    def group_items(self, key):
        return [(k, self._values[k].get_value())
                for k in self._group_items.get(key, []) if k in self._values]

    def get_button(self, key):
        item = self._ui_items.get(key)
        return item if getattr(item, "ui_type", None) == "buttons" else None

    def button_keys(self):
        return [k for k, v in self._ui_items.items()
                if v.ui_type == "buttons"]

    def row_keys(self):
        return [k for k, v in self._ui_items.items() if v.ui_type == "row"]

    def get_ui_item(self, key, ui_type=None):
        item = self._ui_items.get(key)
        if item is None or (ui_type and item.ui_type != ui_type):
            return None
        return item

    def to_dict(self):
        data = {k: cv.to_storage() for k, cv in self._values.items()}
        data["__mcub_config__"] = True
        if self.version is not None:
            data["__mcub_config_version__"] = self.version
        return data

    def from_dict(self, data):
        data = dict(data or {})
        if callable(self.migrate):
            try:
                migrated = _call_with_arity(
                    self.migrate, data, data.get("__mcub_config_version__"))
                if migrated is not None:
                    data = dict(migrated)
            except Exception as e:
                _log("config migrate failed: %s" % e)
        self._loading = True
        try:
            for key, cv in self._values.items():
                if key in data:
                    try:
                        cv.from_storage(data[key])
                    except Exception as e:
                        _log("config %s: saved value rejected (%s), "
                             "keeping default" % (key, e))
        finally:
            self._loading = False
        self._sync()

    @property
    def schema(self):
        result = []
        for key in self._order:
            if key in self._values:
                cv = self._values[key]
                result.append({
                    "key": cv.key,
                    "type": cv.validator.type_name.lower(),
                    "default": _jsonable(cv.default),
                    "description": cv.get_description(self._owner),
                    "hidden": cv.hidden or cv.is_secret,
                    "choices": getattr(cv.validator, "choices", None),
                    "min": getattr(cv.validator, "min", None),
                    "max": getattr(cv.validator, "max", None),
                })
            elif key in self._ui_items:
                item = self._ui_items[key]
                result.append({"key": key, "type": item.ui_type,
                               "default": None,
                               "description": item.description,
                               "hidden": False,
                               "button_text": item.button_text,
                               "title": item.title})
        return result


LibraryConfig = ModuleConfig

# --------------------------------------------------------------------------
# Langpacks (core/langpacks/*.yaml): system-module strings by section
# name (strings = {"name": "eval"}), __global__ groups (buttons/error/
# type_module/...) merged into every module, icons/material premium
# emoji. Loaded from RCUB_LANGPACKS_DIR or auto-detected near the
# modules dir / cwd; custom/ packs override bundled ones. PyYAML is
# used when importable, else a subset parser (nested maps, plain/
# quoted/block scalars — the langpack format) keeps it stdlib-only.
# --------------------------------------------------------------------------

_LANGPACKS = {}
_LANGPACKS_DIR = None
_PREMIUM_EMOJI_RE = re.compile(r"\[(\d+)\]\(([^()]*)\)")


def _langpacks_candidates():
    roots = []
    env_dir = os.environ.get("RCUB_LANGPACKS_DIR")
    if env_dir:
        roots.append(env_dir)
    here = os.path.dirname(os.path.abspath(__file__)) \
        if "__file__" in globals() else ""
    for base in (here, _MODULES_DIR,
                 os.path.dirname(os.path.abspath(_MODULES_DIR)),
                 os.path.dirname(os.path.abspath(_DB_PATH)), os.getcwd()):
        if base:
            roots.extend([os.path.join(base, "core", "langpacks"),
                          os.path.join(base, "original", "core",
                                       "langpacks"),
                          os.path.join(base, "langpacks"), base])
    seen = []
    for root in roots:
        if root and root not in seen:
            seen.append(root)
    return seen


def _yaml_scalar(value):
    value = value.strip()
    if len(value) >= 2 and value[0] == value[-1] == "'":
        return value[1:-1].replace("''", "'")
    if len(value) >= 2 and value[0] == value[-1] == '"':
        try:
            return json.loads(value)
        except Exception:
            return value[1:-1]
    if value in ("true", "True", "on", "yes"):
        return True
    if value in ("false", "False", "off", "no"):
        return False
    if value in ("null", "~", ""):
        return None
    try:
        return int(value)
    except ValueError:
        return value


def _parse_yaml_subset(text):
    """Nested string maps + block scalars; enough for langpacks."""
    root = {}
    stack = [(-1, root)]
    lines = text.splitlines()
    index = 0
    while index < len(lines):
        line = lines[index]
        index += 1
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        indent = len(line) - len(line.lstrip(" "))
        stripped = line.strip()
        match = re.match(r"^(?:'([^']+)'|\"([^\"]+)\"|([^:#][^:]*?))\s*:(?:\s+(.*))?$",
                         stripped)
        if not match:
            continue
        key = (match.group(1) or match.group(2)
               or match.group(3)).strip()
        value = match.group(4)
        while stack and indent <= stack[-1][0]:
            stack.pop()
        parent = stack[-1][1] if stack else root
        if value is None or value == "":
            child = {}
            parent[key] = child
            stack.append((indent, child))
        elif value[0] in "|>":
            block = []
            block_indent = None
            while index < len(lines):
                nxt = lines[index]
                if nxt.strip():
                    cur = len(nxt) - len(nxt.lstrip(" "))
                    if block_indent is None:
                        block_indent = cur
                    if cur < block_indent:
                        break
                    block.append(nxt[block_indent:])
                else:
                    block.append("")
                index += 1
            joined = ("\n" if value[0] == "|" else " ").join(
                block).rstrip("\n")
            parent[key] = joined if "-" in value else joined + "\n"
        else:
            # Quoted scalar may span lines until the closing quote;
            # plain scalar may continue on more-indented lines.
            parts = [value]
            quote = value[0] if value[:1] in ("'", '"') else None
            closed = quote is None or (
                len(value) >= 2 and value.endswith(quote))
            while index < len(lines):
                nxt = lines[index]
                if not closed:
                    parts.append(nxt.strip())
                    index += 1
                    if nxt.strip().endswith(quote):
                        closed = True
                        break
                    continue
                if not nxt.strip():
                    break
                cur = len(nxt) - len(nxt.lstrip(" "))
                if cur <= indent:
                    break
                parts.append(nxt.strip())
                index += 1
            parent[key] = _yaml_scalar(
                "\n".join(parts) if quote else " ".join(parts))
    return root


def _load_yaml_file(path, icon_syntax=False):
    try:
        with open(path, "r", encoding="utf-8-sig") as handle:
            text = handle.read()
    except Exception:
        return {}
    if icon_syntax:
        text = re.sub(
            r"^(\s*(?:[\w.-]+|'[^']+'|\"[^\"]+\")\s*:\s*)"
            r"((?:\[\d+\]\([^()\r\n]*\))+)(\s*(?:#.*)?)$",
            lambda m: m.group(1) + json.dumps(m.group(2),
                                              ensure_ascii=False)
            + m.group(3), text, flags=re.M)
    try:
        import yaml
        loader = getattr(yaml, "CSafeLoader", None) or yaml.SafeLoader
        data = yaml.load(text, Loader=loader) or {}
        return data if isinstance(data, dict) else {}
    except Exception:
        try:
            return _parse_yaml_subset(text)
        except Exception:
            return {}


def _render_premium_emoji(value):
    if isinstance(value, str):
        return _PREMIUM_EMOJI_RE.sub(
            lambda m: '<tg-emoji emoji-id="%s">%s</tg-emoji>'
            % (m.group(1), _html.escape(m.group(2))), value)
    if isinstance(value, dict):
        return {k: _render_premium_emoji(v) for k, v in value.items()}
    return value


def _is_global_marker(value):
    if isinstance(value, bool):
        return value
    if isinstance(value, str):
        return value.lower() in ("1", "true", "yes", "on")
    return value == 1


def _str_keys(value):
    if isinstance(value, dict):
        return {str(k).lower() if isinstance(k, bool) else str(k):
                _str_keys(v) for k, v in value.items()}
    if isinstance(value, list):
        return [_str_keys(v) for v in value]
    return value


def _merge_pack_data(locale_data, data):
    data = _str_keys(data or {})
    for module_name, strings in data.items():
        if isinstance(strings, dict):
            premium = _is_global_marker(strings.get("__premium_emoji__"))
            normalized = {
                k: _render_premium_emoji(v) if premium else v
                for k, v in strings.items() if k != "__premium_emoji__"}
            if _is_global_marker(normalized.get("__global__")):
                normalized.pop("__global__", None)
                globals_ = locale_data.setdefault("__global__", {})
                current = globals_.setdefault(module_name, {})
                if isinstance(current, dict):
                    current.update(normalized)
                else:
                    globals_[module_name] = normalized
                continue
            section = locale_data.setdefault(module_name, {})
            if not isinstance(section, dict):
                section = {}
                locale_data[module_name] = section
            for key, value in normalized.items():
                if isinstance(value, (str, dict)):
                    section[key] = value
        elif isinstance(strings, str):
            locale_data[module_name] = strings


def _langpack_files(directory):
    files = []
    try:
        names = sorted(os.listdir(directory))
    except Exception:
        return files
    for name in names:
        if name.endswith((".yaml", ".yml")):
            files.append(os.path.join(directory, name))
    custom = os.path.join(directory, "custom")
    try:
        for name in sorted(os.listdir(custom)):
            if name.endswith((".yaml", ".yml")):
                files.append(os.path.join(custom, name))
    except Exception:
        pass
    return files


def _langpack_cache_file(signature):
    # Parsed packs cached as JSON next to the sidecar db: YAML
    # parsing ru+en+uk+icons (~200 KB) on every restart cost far
    # more than one json.load. Signature (dir, locales, per-file
    # mtime_ns+size) is stored inside and verified, so an edited
    # or custom pack invalidates the cache by itself.
    digest = 0x811C9DC5
    for byte in json.dumps(signature, ensure_ascii=False).encode():
        digest = ((digest ^ byte) * 0x01000193) & 0xFFFFFFFF
    return os.path.join(
        os.path.dirname(os.path.abspath(_DB_PATH)),
        ".rcub_langpacks_%08x.json" % digest)


def _langpack_signature(directory, needed, paths):
    entries = []
    for path in paths:
        try:
            stat = os.stat(path)
            entries.append([path, stat.st_mtime_ns, stat.st_size])
        except Exception:
            entries.append([path, 0, 0])
    return [directory, sorted(needed), entries]


def _json_str_keys(value):
    if isinstance(value, dict):
        return all(isinstance(k, str) and _json_str_keys(v)
                   for k, v in value.items())
    if isinstance(value, list):
        return all(_json_str_keys(v) for v in value)
    return True


def get_langpacks(locale=None):
    global _LANGPACKS_DIR
    if not _LANGPACKS:
        for directory in _langpacks_candidates():
            files = _langpack_files(directory)
            if not files:
                continue
            # Only locales that can be read now: current + fallback
            # chain. Parsing all 5 packs (+icons per pack) at every
            # start was pure waste; set_language reloads its locale.
            needed = {_LANG, "ru", "en", "uk"}
            chosen = []
            for path in files:
                locale_name = os.path.splitext(
                    os.path.basename(path))[0]
                if locale_name not in needed \
                        and os.path.basename(
                            os.path.dirname(path)) != "custom":
                    continue
                chosen.append((locale_name, path))
            if not chosen:
                continue
            icon_files = []
            icons_dir = os.path.join(directory, "icons")
            try:
                for name in sorted(os.listdir(icons_dir)):
                    if name.endswith((".yaml", ".yml")):
                        icon_files.append(
                            os.path.join(icons_dir, name))
            except Exception:
                pass
            signature = _langpack_signature(
                directory, needed,
                icon_files + [path for _loc, path in chosen])
            cache_file = _langpack_cache_file(signature)
            try:
                with open(cache_file, encoding="utf-8") as handle:
                    cached = json.load(handle)
                if cached.get("sig") == signature \
                        and isinstance(cached.get("packs"), dict) \
                        and cached["packs"]:
                    _LANGPACKS.update(cached["packs"])
                    _LANGPACKS_DIR = directory
                    break
            except Exception:
                pass
            icon_packs = [_load_yaml_file(path, icon_syntax=True)
                          for path in icon_files]
            for locale_name, path in chosen:
                locale_data = _LANGPACKS.setdefault(locale_name, {})
                for icon_pack in icon_packs:
                    _merge_pack_data(locale_data, icon_pack)
                _merge_pack_data(locale_data, _load_yaml_file(path))
            if _LANGPACKS:
                _LANGPACKS_DIR = directory
                if _json_str_keys(_LANGPACKS):
                    try:
                        tmp = cache_file + ".tmp"
                        with open(tmp, "w", encoding="utf-8") as handle:
                            json.dump(
                                {"sig": signature,
                                 "packs": _LANGPACKS},
                                handle, ensure_ascii=False)
                        os.replace(tmp, cache_file)
                    except Exception:
                        pass
                break
    if locale and locale in _LANGPACKS:
        return {locale: _LANGPACKS[locale]}
    return _LANGPACKS


def clear_langpacks_cache():
    _LANGPACKS.clear()


def get_available_locales():
    # All locale names from filenames, not only the subset parsed
    # at boot (current + fallback).
    get_langpacks()
    names = set(_LANGPACKS)
    for directory in _langpacks_candidates():
        for path in _langpack_files(directory):
            names.add(os.path.splitext(os.path.basename(path))[0])
        if names:
            break
    return sorted(names)


def _merge_globals(locale_data, module_strings):
    global_strings = locale_data.get("__global__", {})
    if not isinstance(global_strings, dict):
        global_strings = {}
    if isinstance(module_strings, dict):
        result = dict(global_strings)
        for key, value in module_strings.items():
            global_value = result.get(key)
            if isinstance(global_value, dict):
                if isinstance(value, dict):
                    result[key] = {**global_value, **value}
                elif isinstance(value, str):
                    result[key] = {**global_value, "__value__": value}
                else:
                    result[key] = value
            else:
                result[key] = value
        return result
    return dict(global_strings)


def _langpack_section(packs, locale, module_name):
    """(locale_data, section) with base-lang + ru/en fallback."""
    locale_data = packs.get(locale, {})
    if module_name in locale_data:
        return locale_data, locale_data[module_name]
    lowered = str(module_name).lower()
    for key, value in locale_data.items():
        if str(key).lower() == lowered:
            return locale_data, value
    base_lang = locale_data.get("lang") or packs.get("ru", {}).get("lang")
    for candidate in (base_lang, "ru", "en"):
        if candidate and candidate != locale:
            data = packs.get(candidate, {})
            if module_name in data:
                return data, data[module_name]
            for key, value in data.items():
                if str(key).lower() == lowered:
                    return data, value
    return locale_data, None


def get_module_strings(module_name, locale="ru"):
    packs = get_langpacks()
    locale_data, section = _langpack_section(packs, locale, module_name)
    return _merge_globals(locale_data, section)


def get_kernel_strings(locale="ru"):
    return get_module_strings("kernel", locale)


def get_all_module_strings(module_name):
    packs = get_langpacks()
    result = {}
    for locale in get_available_locales():
        locale_data, section = _langpack_section(
            packs, locale, module_name)
        merged = _merge_globals(locale_data, section)
        if merged:
            result[locale] = merged
    return result

_LANGS = ("ru", "en", "uk", "linux", "rofl", "de", "es", "fr", "it",
          "pt", "tr", "uz", "kk")


class Strings(dict):
    """Module strings: own nested/flat tables over the langpack layer.

    ``strings = {"name": "eval"}`` pulls the ``eval`` section of the
    current langpack (plus ``__global__`` groups like ``buttons`` /
    ``error`` / ``type_module``) exactly like MCUB system modules;
    own keys always win. Groups are callable Strings themselves:
    ``self.strings("buttons")("back")``, ``self.strings["error"](
    "full_error", ...)``. Unknown keys return the key itself.
    Also accepts the original ``Strings(kernel, {...})`` call shape.
    """

    def __init__(self, raw=None, ui_texts=None, extra_locales=None,
                 name=None, lang=None, langpack=True):
        if raw is not None and not isinstance(raw, dict) \
                and isinstance(ui_texts, dict):
            # Strings(kernel, {...}) from mcub_utils.
            lang = lang or getattr(raw, "lang", None)
            raw, ui_texts = ui_texts, None
        self.locale = (lang or _LANG or "ru").lower()
        self._nested = {}
        self._flat = {}
        self._groups = {}
        self._name = name
        if not self._name and isinstance(raw, dict) \
                and isinstance(raw.get("name"), str):
            self._name = raw["name"]
        if langpack:
            self._absorb_langpack()
        self._absorb(raw)
        self._absorb(ui_texts)
        for locale, table in (extra_locales or {}).items():
            if isinstance(table, dict):
                self._absorb_table(locale, table)
        dict.__init__(self)
        self._sync()

    def _absorb_table(self, locale, table):
        nested = self._nested.setdefault(locale, {})
        for key, value in table.items():
            if isinstance(value, dict):
                group = self._groups.setdefault(locale, {}) \
                    .setdefault(key, {})
                group.update({k: str(v) for k, v in value.items()
                              if not isinstance(v, dict)})
            elif value is not None:
                nested[key] = str(value)

    def _absorb_langpack(self):
        if not self._name:
            return
        try:
            packs = get_langpacks()
        except Exception:
            return
        if not packs:
            return
        for locale, locale_data in packs.items():
            if not isinstance(locale_data, dict):
                continue
            _data, section = _langpack_section(
                {locale: locale_data}, locale, self._name)
            merged = _merge_globals(locale_data, section)
            if merged:
                self._absorb_table(locale, merged)

    def _absorb(self, source):
        if not isinstance(source, dict):
            return
        for key, value in source.items():
            if key in _LANGS and isinstance(value, dict):
                self._absorb_table(key, value)
            elif key == "name" and isinstance(value, str):
                self._name = value
                self._flat[key] = value
            elif isinstance(value, dict):
                # Flat group: locale-independent, stored under "".
                group = self._groups.setdefault("", {}).setdefault(key, {})
                group.update({k: str(v) for k, v in value.items()
                              if not isinstance(v, dict)})
            elif value is not None:
                self._flat[key] = str(value)

    def _fallback_locales(self):
        chain = []
        try:
            base = get_langpacks().get(self.locale, {}).get("lang")
        except Exception:
            base = None
        for locale in (base, "ru", "en", "uk"):
            if locale and locale != self.locale \
                    and locale not in chain:
                chain.append(locale)
        return chain

    def set_locale(self, lang):
        self.locale = (lang or "ru").lower()
        self._sync()
        return self

    @classmethod
    def validate(cls, strings_dict):
        problems = []
        if not isinstance(strings_dict, dict):
            return ["strings is not a dict"]
        for locale, table in strings_dict.items():
            if isinstance(table, dict):
                for key, value in table.items():
                    if not isinstance(value, (str, dict)):
                        problems.append(
                            "%s.%s is not a string" % (locale, key))
        return problems

    def _merged(self):
        merged = {}
        for locale in reversed(self._fallback_locales()):
            merged.update(self._nested.get(locale) or {})
        merged.update(self._flat)
        merged.update(self._nested.get(self.locale) or {})
        if self._name:
            merged.setdefault("name", self._name)
        return merged

    def _group_table(self, key):
        merged = {}
        for locale in reversed(self._fallback_locales()):
            merged.update((self._groups.get(locale) or {}).get(key)
                          or {})
        merged.update((self._groups.get("") or {}).get(key) or {})
        merged.update((self._groups.get(self.locale) or {}).get(key)
                      or {})
        return merged or None

    def _group(self, key):
        table = self._group_table(key)
        if table is None:
            return None
        group = Strings(name=self._name, lang=self.locale,
                        langpack=False)
        group._flat = dict(table)
        group._sync()
        return group

    def _sync(self):
        dict.clear(self)
        for locale, table in self._nested.items():
            if locale:
                dict.__setitem__(self, locale, table)
        for key, value in self._merged().items():
            if key not in self._nested:
                dict.__setitem__(self, key, value)
        for key in self._all_group_keys():
            if key not in self._merged():
                group = self._group(key)
                if group is not None:
                    dict.__setitem__(self, key, group)

    def _all_group_keys(self):
        keys = []
        for table in self._groups.values():
            for key in table:
                if key not in keys:
                    keys.append(key)
        return keys

    def _lookup(self, key):
        table = self._nested.get(self.locale) or {}
        if key in table:
            return table[key]
        if key in self._flat:
            return self._flat[key]
        for locale in self._fallback_locales():
            table = self._nested.get(locale) or {}
            if key in table:
                return table[key]
        if key == "name":
            return self._name
        return None

    def __getitem__(self, key):
        value = self._lookup(key)
        if value is not None:
            return value
        group = self._group(key)
        return group if group is not None else key

    def get(self, key, default=None):
        value = self._lookup(key)
        if value is not None:
            return value
        group = self._group(key)
        return group if group is not None else default

    def __call__(self, key, *args, **kwargs):
        raw = self._lookup(key)
        if raw is None:
            group = self._group(key)
            return group if group is not None else key
        if not args and not kwargs:
            return raw
        try:
            return raw.format(*args, **kwargs)
        except Exception:
            return raw

    def __contains__(self, key):
        return self._lookup(key) is not None \
            or self._group_table(key) is not None

    def __setitem__(self, key, value):
        self._flat[key] = str(value)
        dict.__setitem__(self, key, str(value))

    def keys(self):
        return list(self._merged())

    def items(self):
        return list(self._merged().items())

    @property
    def name(self):
        return self._name


# --------------------------------------------------------------------------
# Runtime state + output collector. edit/reply/send_message accumulate
# into the collector of the running handler; the result JSON carries the
# joined html/text plus the ordered actions list.
# --------------------------------------------------------------------------

class _State:
    def __init__(self):
        self.instances = []
        self.commands = {}
        self.bot_commands = {}
        self.guest_commands = {}
        self.aliases = {}
        self.bot_aliases = {}
        self.guest_aliases = {}
        self.hotaru_compat = None
        self.regex_commands = []
        self.watchers = []
        self.event_handlers = []
        self.inline_handlers = {}
        self.callbacks = {}
        self.callback_handlers = []
        self.bot_update_handlers = []
        self.inline_temps = {}
        self.entity_cache = {}
        self.asset_cache = {}
        self.client_parse_mode = "html"
        self.convert_emoji = None
        self.loop_tasks = []
        self.pending_actions = []
        self.pending_outputs = []
        self.config_schemas = {}
        self.pending_registrations = []
        self.current_module = None
        self.registration_conflicts = []
        self.registering_compat = False
        self.form_unload = {}
        self.suspended = []
        self.owner_id = None
        raw_owner = os.environ.get("RCUB_OWNER_ID")
        if raw_owner:
            try:
                self.owner_id = int(raw_owner)
            except ValueError:
                pass


_STATE = _State()
_CURRENT = contextvars.ContextVar("rcub_collector", default=None)
_BUTTON_DEFAULTS = contextvars.ContextVar(
    "rcub_button_defaults", default=None)

# --------------------------------------------------------------------------
# Client-action RPC: module code awaits _rpc({...}); Rust executes it on
# the real Telegram client and answers with an action_result line, which
# the stdin reader resolves into the waiting future. Errors surface as
# Telethon-shaped exceptions so module `except FloodWaitError` works.
# --------------------------------------------------------------------------

_RPC_SEQ = 0
_RPC_FUTURES = {}


class RPCError(Exception):
    def __init__(self, message="", seconds=0):
        super().__init__(message)
        self.message = str(message)
        self.seconds = seconds


class FloodWaitError(RPCError):
    pass


class FloodPremiumWaitError(FloodWaitError):
    pass


class SlowModeWaitError(FloodWaitError):
    pass


class RcubUnsupportedRawError(RPCError):
    pass


def _rpc_error_class(name):
    cls = _RPC_ERROR_CLASSES.get(name)
    if cls is None:
        cls = type(name, (RPCError,), {})
        _RPC_ERROR_CLASSES[name] = cls
    return cls


_RPC_ERROR_CLASSES = {"RPCError": RPCError, "FloodWaitError": FloodWaitError,
                      "FloodPremiumWaitError": FloodPremiumWaitError,
                      "SlowModeWaitError": SlowModeWaitError,
                      "RcubUnsupportedRawError": RcubUnsupportedRawError}
for _err_name in (
        "UsernameOccupiedError", "UsernameInvalidError",
        "UsernameNotOccupiedError", "UsernamePurchaseAvailableError",
        "ChannelsAdminPublicTooMuchError", "MessageIdInvalidError",
        "MsgIdInvalidError", "ChatWriteForbiddenError",
        "ChannelPrivateError", "UserBannedInChannelError",
        "ChatAdminRequiredError", "UserNotParticipantError",
        "MessageNotModifiedError", "PeerIdInvalidError",
        "ChatIdInvalidError", "UserIdInvalidError", "BotMethodInvalidError",
        "ChatSendMediaForbiddenError", "MediaCaptionTooLongError",
        "ServerError", "TimedOutError", "TimeoutError",
        "MediaEmptyError", "FileReferenceExpiredError"):
    _rpc_error_class(_err_name)


_FLOOD_SECONDS_RES = (
    re.compile(r"FLOOD_(?:PREMIUM_)?WAIT_(\d+)"),
    re.compile(r"SLOWMODE_WAIT_(\d+)"),
    re.compile(r"wait of (\d+) seconds", re.I),
    re.compile(r"retry_after[\"'=: ]+(\d+)", re.I),
    re.compile(r"seconds[\"'=: ]+(\d+)", re.I),
    re.compile(r"(?:flood|slow ?mode)[^0-9]{0,40}(\d+)\s*(?:s|sec)", re.I),
)


def _raise_rpc_error(error):
    text = str(error or "unknown RPC error")
    if "RCUB_UNSUPPORTED_RAW" in text:
        raise RcubUnsupportedRawError(text)
    if "RCUB_NO_CLIENT" in text:
        raise RPCError(text)
    upper = text.upper()
    if "FLOOD" in upper or "SLOWMODE" in upper or "SLOW_MODE" in upper \
            or "RETRY_AFTER" in upper or "WAIT OF" in upper:
        seconds = 0
        for pattern in _FLOOD_SECONDS_RES:
            match = pattern.search(text)
            if match:
                seconds = int(match.group(1))
                break
        if "SLOW" in upper:
            raise SlowModeWaitError(text, seconds=seconds)
        if "PREMIUM" in upper:
            raise FloodPremiumWaitError(text, seconds=seconds)
        raise FloodWaitError(text, seconds=seconds)
    code = re.search(r"\b([A-Z][A-Z0-9_]{3,})\b", text)
    if code:
        name = "".join(part.capitalize()
                       for part in code.group(1).split("_")) + "Error"
        raise _rpc_error_class(name)(text)
    raise RPCError(text)


async def _rpc(action):
    global _RPC_SEQ
    _RPC_SEQ += 1
    rpc_id = _RPC_SEQ
    future = asyncio.get_running_loop().create_future()
    _RPC_FUTURES[rpc_id] = future
    _send({"type": "action", "id": rpc_id, "action": action})
    try:
        reply = await asyncio.wait_for(future, timeout=120)
    finally:
        _RPC_FUTURES.pop(rpc_id, None)
    if not reply.get("ok"):
        _raise_rpc_error(reply.get("error"))
    return reply.get("result")


def _resolve_rpc(reply):
    future = _RPC_FUTURES.get(reply.get("id"))
    if future is not None and not future.done():
        future.set_result(reply)


_BUTTON_STYLES = ("primary", "success", "danger", "link")


def _button_style(value):
    if value is None:
        return None
    value = str(getattr(value, "value", value)).strip().lower()
    if value in _BUTTON_STYLES:
        return value
    if value:
        _log("button style %r is not valid, dropping it" % value)
    return None


def _button_icon(btn):
    for key in ("icon", "emoji_id", "icon_custom_emoji_id"):
        value = btn.get(key) if isinstance(btn, dict) \
            else getattr(btn, key, None)
        if value is not None:
            return str(getattr(value, "value", value))
    emoji = btn.get("emoji") if isinstance(btn, dict) \
        else getattr(btn, "emoji", None)
    if emoji is not None and str(emoji).isdigit():
        return str(emoji)
    return None



# --------------------------------------------------------------------------
# Callback / input-temp persistence across restart: form sessions are
# persisted by Rust (.rcub_forms.json), but button handler tokens lived
# only in sidecar memory, so every module-form button died on restart
# even though the form itself survived. Persist a resolvable handler
# descriptor (bound method / module function + JSON args) and rebind
# it to the fresh module instance after load_all. Closures/lambdas and
# non-JSON args cannot be persisted and keep the old behavior.
# --------------------------------------------------------------------------

_CALLBACK_STORE = None
_CALLBACK_DEFER = 0
_CALLBACK_DIRTY = False


def _callbacks_file():
    return os.path.join(os.path.dirname(os.path.abspath(_DB_PATH)),
                        ".rcub_callbacks.json")


def _callback_store():
    global _CALLBACK_STORE
    if _CALLBACK_STORE is None:
        _CALLBACK_STORE = {"callbacks": {}, "temps": {}}
        try:
            with open(_callbacks_file(), encoding="utf-8") as f:
                raw = json.load(f)
            if isinstance(raw, dict):
                for key in _CALLBACK_STORE:
                    if isinstance(raw.get(key), dict):
                        _CALLBACK_STORE[key] = raw[key]
        except Exception:
            pass
    return _CALLBACK_STORE


def _strict_jsonable(value):
    if value is None or isinstance(value, (str, int, float, bool)):
        return True
    if isinstance(value, (list, tuple)):
        return all(_strict_jsonable(v) for v in value)
    if isinstance(value, dict):
        return all(isinstance(k, str) and _strict_jsonable(v)
                   for k, v in value.items())
    return False


def _handler_descriptor(handler, module_name=""):
    func = getattr(handler, "__func__", handler)
    qual = getattr(func, "__qualname__", "") or ""
    if not qual or "<locals>" in qual or "<lambda>" in qual:
        return None
    self_obj = getattr(handler, "__self__", None)
    if self_obj is not None and hasattr(self_obj, "name"):
        return {"kind": "method", "module": module_name or "",
                "instance": getattr(self_obj, "name", ""),
                "stem": getattr(self_obj, "_rcub_stem", ""),
                "class": type(self_obj).__name__,
                "attr": qual.split(".")[-1]}
    return {"kind": "function", "module": module_name or "",
            "py_module": getattr(func, "__module__", ""),
            "qualname": qual}


def _resolve_handler(desc):
    if not isinstance(desc, dict):
        return None
    if desc.get("kind") == "method":
        candidates = list(_STATE.instances)
        if _STATE.hotaru_compat is not None:
            candidates.append(_STATE.hotaru_compat)
        # Strict identity: (stem|instance name) AND class. The old
        # or-chain matched any instance whose class was "Module"
        # (half the modules), so a restored button could invoke
        # another module's method after restart.
        matches = []
        for instance in candidates:
            stem_ok = bool(desc.get("stem")) and getattr(
                instance, "_rcub_stem", "") == desc.get("stem")
            name_ok = bool(desc.get("instance")) and getattr(
                instance, "name", "") == desc.get("instance")
            class_ok = not desc.get("class") or \
                type(instance).__name__ == desc.get("class")
            if (stem_ok or name_ok) and class_ok:
                handler = getattr(instance, desc.get("attr") or "",
                                  None)
                if callable(handler):
                    matches.append(handler)
        if len(matches) == 1:
            return matches[0]
        if len(matches) > 1:
            _log("callback restore ambiguous for %r, not restoring"
                 % (desc,))
        return None
    module = sys.modules.get(desc.get("py_module") or "")
    if module is None:
        return None
    obj = module
    for part in (desc.get("qualname") or "").split("."):
        obj = getattr(obj, part, None)
        if obj is None:
            return None
    return obj if callable(obj) else None


def _persist_callback(kind, token, entry, handler):
    desc = _handler_descriptor(handler, entry.get("module") or "")
    if desc is None:
        return
    args = list(entry.get("args") or ())
    kwargs = dict(entry.get("kwargs") or {})
    data = entry.get("data")
    if not (_strict_jsonable(args) and _strict_jsonable(kwargs)
            and _strict_jsonable(data)):
        return
    store = _callback_store()
    bucket = store.setdefault(kind, {})
    now = time.time()
    for old in [t for t, e in bucket.items()
                if e.get("expires_at") and e["expires_at"] < now]:
        bucket.pop(old, None)
    bucket[token] = {
        "handler": desc, "args": args, "kwargs": kwargs, "data": data,
        "module": entry.get("module") or "",
        "allow_all": bool(entry.get("allow_all")),
        "allow_users": list(entry.get("allow_users") or []),
        "allow_expires_at": entry.get("allow_expires_at"),
        "expires_at": entry.get("expires_at"),
        "form_id": entry.get("form_id"),
        "article": entry.get("article")
        if _strict_jsonable(entry.get("article")) else None,
    }
    if len(bucket) > 500:
        for old in sorted(bucket, key=lambda t: bucket[t].get(
                "expires_at") or 0)[:len(bucket) - 500]:
            bucket.pop(old, None)
    # During load_all every inline_temp registration rewrote the
    # whole store; defer to one write before "ready" (forms after
    # restart still see every persisted token).
    global _CALLBACK_DIRTY
    if _CALLBACK_DEFER:
        _CALLBACK_DIRTY = True
        return
    _write_callback_store()


def _write_callback_store():
    global _CALLBACK_DIRTY
    _CALLBACK_DIRTY = False
    try:
        path = _callbacks_file()
        tmp = path + ".tmp"
        with open(tmp, "w", encoding="utf-8") as f:
            json.dump(_callback_store(), f, ensure_ascii=False)
        os.replace(tmp, path)
    except Exception:
        pass


def _flush_callbacks():
    if _CALLBACK_DIRTY:
        _write_callback_store()


def _restore_callbacks():
    store = _callback_store()
    now = time.time()
    for kind, registry in (("callbacks", _STATE.callbacks),
                           ("temps", _STATE.inline_temps)):
        for token, saved in list((store.get(kind) or {}).items()):
            if token in registry:
                continue
            if saved.get("expires_at") and saved["expires_at"] < now:
                continue
            handler = _resolve_handler(saved.get("handler"))
            if handler is None:
                continue
            registry[token] = {
                "handler": handler,
                "args": tuple(saved.get("args") or ()),
                "kwargs": dict(saved.get("kwargs") or {}),
                "data": saved.get("data"),
                "module": saved.get("module") or "",
                "allow_all": bool(saved.get("allow_all")),
                "allow_users": list(saved.get("allow_users") or []),
                "allow_expires_at": saved.get("allow_expires_at"),
                "expires_at": saved.get("expires_at"),
                "on_unload": None, "form_id": saved.get("form_id"),
                "article": saved.get("article"),
            }

def _register_input_temp(handler, ttl=900, allow_user=None, allow_ttl=100,
                         article=None, data=None, module_name="",
                         on_unload=None, form_id=None, args=(),
                         kwargs=None):
    """Button.input / inline_temp registry: switch query is
    "<uuid> <placeholder>", the typed text comes back via chosen."""
    temp_id = uuid.uuid4().hex[:16]
    while temp_id in _STATE.inline_temps:
        temp_id = uuid.uuid4().hex[:16]
    allow_all, allow_ids = _allow_spec(allow_user)
    if not module_name:
        collector = _CURRENT.get()
        module_name = getattr(collector, "module_name", "") \
            or _STATE.current_module or ""
    _STATE.inline_temps[temp_id] = {
        "handler": handler, "article": article, "data": data,
        "args": tuple(args or ()), "kwargs": dict(kwargs or {}),
        "module": module_name, "allow_all": allow_all,
        "allow_users": allow_ids, "allow_ttl": allow_ttl,
        "expires_at": time.time() + ttl if ttl else None,
        "on_unload": on_unload, "form_id": form_id,
    }
    _persist_callback("temps", temp_id, _STATE.inline_temps[temp_id],
                      handler)
    return temp_id


def _normalize_button(btn):
    """One button in any module dialect -> normalized dict with kind:
    callback|url|switch|copy|game|request_phone|request_location|
    request_poll|web_app|disabled|text|auth|buy|unknown, plus
    same_peer/style/icon/align. Callable callbacks and input handlers
    register tokens/temps with allow_user enforced at press time."""
    if btn is None:
        return None
    if isinstance(btn, str):
        return {"text": btn, "kind": "callback",
                "data": "noop:" + uuid.uuid4().hex[:16]}
    if isinstance(btn, (list, tuple)):
        # (text, type, data[, hint]) loader spec, or (text, handler)
        if len(btn) >= 2 and callable(btn[1]):
            return _normalize_button(
                {"text": btn[0], "callback": btn[1]})
        if len(btn) >= 3:
            spec = {"text": btn[0], "type": btn[1], "data": btn[2]}
            if len(btn) > 3:
                spec["hint"] = btn[3]
            return _normalize_button(spec)
        if len(btn) == 1:
            return _normalize_button(btn[0])
        return None
    if not isinstance(btn, dict):
        return _normalize_button_object(btn)
    text = btn.get("text") or btn.get("label") or ""
    if not str(text):
        return None
    out = {"text": str(text)}
    style = _button_style(btn.get("style"))
    if style:
        out["style"] = style
    icon = _button_icon(btn)
    if icon:
        out["icon"] = icon
    if btn.get("align"):
        out["align"] = str(btn["align"])
    if btn.get("rich"):
        out["rich"] = True
    btype = str(btn.get("type") or "").lower()
    action = str(btn.get("action") or "").lower()
    defaults = _BUTTON_DEFAULTS.get() or {}
    allow_user = _resolve_allow_user(
        btn.get("allow_user"), btn.get("always_allow"),
        btn.get("disable_security"), btn.get("manual_security"),
        btn.get("force_me"), defaults)
    on_unload = btn.get("on_unload") or defaults.get("on_unload")
    form_id = defaults.get("form_id")
    ttl = btn.get("ttl") or defaults.get("ttl") or 900
    allow_ttl = btn.get("allow_ttl")
    if allow_ttl is None:
        allow_ttl = 0 if allow_user == "owner" else 100

    def callback_data():
        data = btn.get("data")
        if data is None:
            data = btn.get("callback_data")
        callback = btn.get("callback")
        if callback is None and callable(btn.get("handler")) \
                and btype in ("", "callback"):
            callback = btn["handler"]
        if callable(callback):
            return _register_callback(
                callback, tuple(btn.get("args") or ()),
                btn.get("kwargs"), data, ttl=ttl,
                allow_user=allow_user, allow_ttl=allow_ttl,
                on_unload=on_unload, form_id=form_id)
        if data is None and callback is not None:
            data = callback
        if isinstance(data, (bytes, bytearray)):
            try:
                return bytes(data).decode()
            except UnicodeDecodeError:
                return "b64:" + base64.b64encode(bytes(data)).decode()
        return None if data is None else str(data)

    # input: switch into inline mode, typed text -> handler
    hint = btn.get("input")
    if hint is None:
        hint = btn.get("hint")
    if btype == "input" or (hint is not None and callable(btn.get("handler"))):
        handler = btn.get("handler") or btn.get("callback")
        if callable(handler):
            temp_id = _register_input_temp(
                handler, ttl=ttl, allow_user=allow_user,
                allow_ttl=allow_ttl,
                article=btn.get("article"), data=btn.get("data"),
                on_unload=on_unload, form_id=form_id,
                args=tuple(btn.get("args") or ()),
                kwargs=dict(btn.get("kwargs") or {}))
            out.update({"kind": "switch", "same_peer": True,
                        "switch_inline": "%s %s" % (temp_id, hint or "")})
            return out
    if action in ("close", "unload"):
        out.update({"kind": "callback", "data": _register_callback(
            _close_form_handler, ttl=ttl, allow_user=allow_user,
            allow_ttl=allow_ttl, on_unload=on_unload,
            form_id=form_id)})
        return out
    if action == "answer":
        message = btn.get("message") or ""
        alert = bool(btn.get("alert"))

        async def answer_handler(call, _m=message, _a=alert):
            await call.answer(_m, alert=_a)

        out.update({"kind": "callback", "data": _register_callback(
            answer_handler, ttl=ttl, allow_user=allow_user,
            allow_ttl=allow_ttl, on_unload=on_unload,
            form_id=form_id)})
        return out
    url = btn.get("url")
    if btype == "url" or (url and btype in ("", "url_button")):
        out.update({"kind": "url", "url": str(url or "")})
        return out
    web_app = btn.get("web_app") or btn.get("webapp")
    if btype in ("web_app", "webapp") or web_app:
        web_url = web_app.get("url") if isinstance(web_app, dict) \
            else web_app
        out.update({"kind": "web_app", "web_app_url": str(web_url or ""),
                    "url": str(web_url or "")})
        return out
    switch_current = btn.get("switch_inline_query_current_chat")
    switch_query = btn.get("switch_inline_query")
    if switch_query is None:
        switch_query = btn.get("switch_inline")
    if switch_query is None and btype in ("switch", "switch_inline"):
        switch_query = btn.get("query") or ""
    if switch_query is None and btn.get("switch") is not None:
        switch_query = btn["switch"] if isinstance(btn["switch"], str) \
            else btn.get("query") or ""
    if switch_current is not None or switch_query is not None:
        same_peer = switch_current is not None or bool(
            btn.get("same_peer", True))
        query = switch_current if switch_current is not None \
            else switch_query
        if defaults and isinstance(query, str):
            _apply_defaults_to_temp(query.split(maxsplit=1)[0]
                                    if query else "", defaults)
        out.update({"kind": "switch", "switch_inline": str(query or ""),
                    "same_peer": same_peer})
        return out
    copy_text = btn.get("copy_text")
    if copy_text is None and btype == "copy":
        copy_text = btn.get("copy") or text
    if copy_text is None and btn.get("copy") is not None \
            and not callable(btn.get("copy")):
        copy_text = btn["copy"]
    if copy_text is not None:
        if isinstance(copy_text, dict):
            copy_text = copy_text.get("text") or ""
        out.update({"kind": "copy", "copy_text": str(copy_text)})
        return out
    if btype == "game" or btn.get("game"):
        out.update({"kind": "game", "data": callback_data()})
        return out
    if btype in ("phone", "request_phone") or btn.get("request_phone") \
            or btn.get("phone"):
        out.update({"kind": "request_phone",
                    "request_title": btn.get("request_title")})
        return out
    if btype in ("location", "request_location") \
            or btn.get("request_location") or btn.get("location"):
        out.update({"kind": "request_location",
                    "request_title": btn.get("request_title"),
                    "live_period": btn.get("live_period")})
        return out
    if btype in ("poll", "request_poll") or btn.get("request_poll"):
        out.update({"kind": "request_poll",
                    "request_title": btn.get("request_title"),
                    "quiz": bool(btn.get("quiz"))})
        return out
    if btype in ("disabled", "unknown") or btn.get("disabled"):
        out.update({"kind": "disabled"})
        return out
    if hint is not None:
        # input button without a handler: still open inline mode
        # with the hint instead of a dead noop callback.
        out.update({"kind": "switch", "same_peer": True,
                    "switch_inline": str(hint)})
        return out
    if btype == "text" or btn.get("resize") is not None \
            or btn.get("selective") is not None:
        if btn.get("data") is None and btn.get("callback") is None \
                and not callable(btn.get("handler")):
            out.update({"kind": "text",
                        "resize": btn.get("resize", True),
                        "selective": btn.get("selective", False)})
            return out
    data = callback_data()
    if defaults and isinstance(data, str):
        _apply_defaults_to_token(data, defaults)
    out.update({"kind": "callback",
                "data": data if data is not None
                else "noop:" + uuid.uuid4().hex[:16]})
    return out


def _normalize_button_object(btn):
    """Telethon layer-229 button / InlineButton / rich spec objects."""
    if hasattr(btn, "to_dict") and callable(btn.to_dict):
        try:
            as_dict = btn.to_dict()
        except Exception:
            as_dict = None
        if isinstance(as_dict, dict) and as_dict.get("text"):
            return _normalize_button(as_dict)
    text = getattr(btn, "text", None)
    if not isinstance(text, str) or not text:
        return None
    out = {"text": text}
    style_obj = getattr(btn, "style", None)
    style = None
    icon = None
    if style_obj is not None and not isinstance(style_obj, str):
        icon = getattr(style_obj, "icon", None)
        for flag, name in (("bg_primary", "primary"),
                           ("bg_success", "success"),
                           ("bg_danger", "danger")):
            if getattr(style_obj, flag, None):
                style = name
    else:
        style = _button_style(style_obj)
    if style:
        out["style"] = style
    icon = icon or _button_icon(btn)
    if icon:
        out["icon"] = str(icon)
    if getattr(btn, "align", None):
        out["align"] = str(btn.align)
    inner = getattr(btn, "type", None)
    src = inner if inner is not None and not isinstance(inner, str) else btn
    inner_name = type(src).__name__.lower() if src is not btn else ""
    data = getattr(src, "data", None)
    url = getattr(src, "url", None)
    query = getattr(src, "query", None)
    if query is None:
        query = getattr(src, "switch_inline", None)
    copy_text = getattr(src, "copy_text", None)
    if "webview" in inner_name or "webapp" in inner_name:
        out.update({"kind": "web_app", "web_app_url": str(url or ""),
                    "url": str(url or "")})
    elif url:
        out.update({"kind": "url", "url": str(url)})
    elif query is not None and ("switch" in inner_name or src is btn
                                and getattr(btn, "switch_inline", None)
                                is not None):
        out.update({"kind": "switch", "switch_inline": str(query),
                    "same_peer": bool(getattr(src, "same_peer", True))})
    elif copy_text is not None:
        out.update({"kind": "copy", "copy_text": str(copy_text)})
    elif "game" in inner_name or getattr(btn, "game", None):
        out.update({"kind": "game"})
    elif "phone" in inner_name or getattr(btn, "request_phone", None):
        out.update({"kind": "request_phone"})
    elif "location" in inner_name or getattr(btn, "request_location", None):
        out.update({"kind": "request_location",
                    "live_period": getattr(src, "live_period", None)})
    elif "poll" in inner_name or getattr(btn, "request_poll", None):
        out.update({"kind": "request_poll",
                    "quiz": bool(getattr(src, "quiz", False))})
    elif getattr(btn, "disabled", None) or "disabled" in inner_name:
        out.update({"kind": "disabled"})
    elif data is not None or callable(getattr(btn, "callback", None)) \
            or callable(getattr(btn, "handler", None)):
        return _normalize_button({
            "text": text, "data": data, "style": style, "icon": icon,
            "callback": getattr(btn, "callback", None),
            "handler": getattr(btn, "handler", None),
            "args": getattr(btn, "args", None),
            "kwargs": getattr(btn, "kwargs", None),
            "allow_user": getattr(btn, "allow_user", None),
            "always_allow": getattr(btn, "always_allow", None),
            "force_me": getattr(btn, "force_me", None),
            "manual_security": getattr(btn, "manual_security", None),
            "disable_security": getattr(btn, "disable_security", None),
            "on_unload": getattr(btn, "on_unload", None)})
    else:
        out.update({"kind": "text",
                    "resize": getattr(src, "resize", True),
                    "selective": getattr(src, "selective", False)})
    return out


async def _run_on_unload(form_id, call=None, func=None):
    """Fire a form's on_unload exactly once (close/delete/ttl)."""
    if func is None and form_id:
        func = _STATE.form_unload.pop(form_id, None)
    elif form_id:
        _STATE.form_unload.pop(form_id, None)
    if not callable(func):
        return
    try:
        await _maybe_await(_call_with_arity(func, call))
    except Exception:
        _log("form on_unload failed:\n%s" % traceback.format_exc())


async def _form_unload_timer(form_id, ttl, form_message):
    try:
        await asyncio.sleep(max(0.0, float(ttl)))
    except (TypeError, ValueError):
        return
    await _run_on_unload(form_id, form_message)


def _apply_defaults_to_token(token, defaults):
    """Button.inline pre-registers its token before the form exists;
    form-level force_me/always_allow/... must still govern it."""
    entry = _STATE.callbacks.get(token)
    if entry is None:
        return
    base = "all" if entry.get("allow_all") else (
        entry.get("allow_users") or None)
    resolved = _resolve_allow_user(base, defaults=defaults)
    allow_all, allow_ids = _allow_spec(resolved)
    entry["allow_all"] = allow_all
    entry["allow_users"] = allow_ids
    if resolved == "owner":
        entry["allow_expires_at"] = None
    if defaults.get("on_unload") and not entry.get("on_unload"):
        entry["on_unload"] = defaults["on_unload"]
    if defaults.get("form_id"):
        entry["form_id"] = defaults["form_id"]


def _apply_defaults_to_temp(temp_id, defaults):
    temp = _STATE.inline_temps.get(temp_id)
    if temp is None:
        return
    base = "all" if temp.get("allow_all") else (
        temp.get("allow_users") or None)
    resolved = _resolve_allow_user(base, defaults=defaults)
    allow_all, allow_ids = _allow_spec(resolved)
    temp["allow_all"] = allow_all
    temp["allow_users"] = allow_ids
    if defaults.get("on_unload") and not temp.get("on_unload"):
        temp["on_unload"] = defaults["on_unload"]
    if defaults.get("form_id"):
        temp["form_id"] = defaults["form_id"]


async def _close_form_handler(call):
    await call.delete()
    try:
        await call.answer()
    except Exception:
        pass


def _normalize_buttons(buttons):
    """Rows of buttons. A flat list is one button per row (original
    handlers/loader semantics); nested lists are rows; a rich row
    spec keeps its align. Callback data is capped at 64 bytes via
    the token registry (handler receives the original data)."""
    if not buttons:
        return []
    if isinstance(buttons, dict) and not buttons.get("text"):
        # reply_markup={"inline_keyboard": rows} / {"buttons": rows}
        for key in ("inline_keyboard", "buttons", "rows", "keyboard"):
            if buttons.get(key) is not None:
                buttons = buttons[key]
                break
    if not isinstance(buttons, (list, tuple, dict)):
        # Telethon markup object: .rows / .buttons / .inline_keyboard
        for attr in ("inline_keyboard", "rows", "buttons", "keyboard"):
            value = getattr(buttons, attr, None)
            if value is not None:
                buttons = value
                break
    if isinstance(buttons, dict) and buttons.get("__rich_row__"):
        buttons = [buttons]
    elif isinstance(buttons, dict) or not isinstance(buttons, (list, tuple)):
        buttons = [[buttons]]
    elif buttons and not isinstance(buttons[0], (list, tuple)) \
            and not (isinstance(buttons[0], dict)
                     and buttons[0].get("__rich_row__")):
        buttons = [[b] for b in buttons]
    # Raw TL ReplyInlineMarkup/KeyboardButtonRow unwrap
    def _unwrap_markup(value):
        if isinstance(value, (list, tuple)):
            return [_unwrap_markup(v) for v in value]
        rows_attr = getattr(value, "rows", None)
        if rows_attr is not None and type(value).__name__ in (
                "ReplyInlineMarkup", "ReplyKeyboardMarkup",
                "ReplyKeyboardHide", "ReplyKeyboardForceReply"):
            return _unwrap_markup(list(rows_attr))
        btns_attr = getattr(value, "buttons", None)
        if btns_attr is not None and type(value).__name__ == \
                "KeyboardButtonRow":
            return [_unwrap_markup(b) for b in btns_attr]
        return value
    buttons = _unwrap_markup(buttons)
    if buttons and not isinstance(buttons[0], (list, tuple)):
        buttons = [[b] for b in buttons]
    rows = []
    for row in buttons:
        align = None
        if isinstance(row, dict) and row.get("__rich_row__"):
            align = row.get("align")
            row = row.get("buttons") or []
        elif not isinstance(row, (list, tuple)):
            row = [row]
        normalized = [b for b in (_normalize_button(b) for b in row) if b]
        for btn in normalized:
            if align and not btn.get("align"):
                btn["align"] = align
            data = btn.get("data")
            if data and len(str(data).encode()) > 64:
                defaults = _BUTTON_DEFAULTS.get() or {}
                wrapped = _register_callback(
                    None, data=data, ttl=86400,
                    allow_user=_resolve_allow_user(
                        None, defaults=defaults)
                    if defaults else None,
                    on_unload=defaults.get("on_unload"),
                    form_id=defaults.get("form_id"))
                btn["data"] = wrapped
        if normalized:
            rows.append(normalized)
    return rows


def _normalize_buttons_with(buttons, defaults):
    if not defaults:
        return _normalize_buttons(buttons)
    token = _BUTTON_DEFAULTS.set(defaults)
    try:
        return _normalize_buttons(buttons)
    finally:
        _BUTTON_DEFAULTS.reset(token)


class Collector:
    def __init__(self):
        self.outputs = []
        self.actions = []
        self.closed = False
        self.module_name = ""

    def add(self, kind, text, chat_id=None, buttons=None, alert=False,
            **spec_kwargs):
        """spec_kwargs: parse_mode/entities/link_preview/silent/
        reply_to/message_id/file/rich/form/keep_text/url/cache_time.
        buttons=None means "not touched", [] means "remove buttons"."""
        defaults = spec_kwargs.pop("_button_defaults", None)
        spec = _msg_spec(text, spec_kwargs,
                         reply_default=spec_kwargs.get("_reply_default"))
        output = {
            "kind": kind,
            "chat_id": chat_id,
            "text": spec["text"],
            "raw_text": spec["raw_text"],
            "html": spec["html"],
            "parse_mode": spec["parse_mode"],
            "entities": spec["entities"],
            "premium_emoji": spec["premium_emoji"],
            "link_preview": spec["link_preview"],
            "silent": spec["silent"],
            "background": spec["background"],
            "clear_draft": spec["clear_draft"],
            "invert_media": spec["invert_media"],
            "noforwards": spec["noforwards"],
            "schedule": spec["schedule"],
            "reply_to": spec["reply_to"],
            "convert_emoji": spec["convert_emoji"],
            "buttons": _normalize_buttons_with(buttons, defaults),
            "buttons_set": buttons is not None,
            "alert": bool(alert),
            "message_id": spec_kwargs.get("message_id"),
            "file": spec_kwargs.get("file"),
            "rich": spec_kwargs.get("rich"),
            "form": spec_kwargs.get("form"),
            "keep_text": bool(spec_kwargs.get("keep_text")),
            "url": spec_kwargs.get("url"),
            "cache_time": spec_kwargs.get("cache_time"),
            "inline_message_id": spec_kwargs.get("inline_message_id"),
        }
        if "send_as" in spec:
            output["send_as"] = spec["send_as"]
        for key, value in spec_kwargs.items():
            if key not in output and not key.startswith("_") \
                    and key not in ("buttons", "reply_markup",
                                    "parse_mode", "entities",
                                    "formatting_entities",
                                    "rich_message", "rich_html",
                                    "rich_markdown", "rich_text",
                                    "rich_buttons", "rich_parse_mode",
                                    "rtl", "noautolink", "fallback",
                                    "rich_media", "file"):
                output[key] = _jsonable(value)
        if self.closed:
            # Background task writing after the result was sent:
            # queue for the next result instead of losing the output
            # (detached forms never reached Rust before).
            _STATE.pending_outputs.append(output)
            return len(_STATE.pending_outputs) - 1
        if spec_kwargs.get("_sealed"):
            output["_sealed"] = True
        if kind in ("edit", "live_edit") \
                and not spec_kwargs.get("new_output"):
            # Repeated edits of one message collapse in the result
            # (final text wins for pipeline/dispatch consumers);
            # live_edit markers are edits already executed via RPC
            # mid-handler, recorded only for that result shape and
            # skipped by the Rust renderers.
            for existing in self.outputs:
                if existing["kind"] == kind and \
                        not existing.get("_sealed") and \
                        existing.get("message_id") == output["message_id"]:
                    _keep_file = existing.get("file")
                    _keep_files = existing.get("files")
                    _keep_buttons = existing.get("buttons")
                    _keep_bset = existing.get("buttons_set")
                    existing.update(output)
                    if not output.get("file") and _keep_file:
                        existing["file"] = _keep_file
                    if not output.get("files") and _keep_files:
                        existing["files"] = _keep_files
                    if not output.get("buttons_set") and _keep_bset:
                        existing["buttons"] = _keep_buttons
                        existing["buttons_set"] = True
                    return self.outputs.index(existing)
        self.outputs.append(output)
        return len(self.outputs) - 1

    def replace(self, index, text, buttons=None, **spec_kwargs):
        if 0 <= index < len(self.outputs):
            spec = _msg_spec(text, spec_kwargs)
            output = self.outputs[index]
            output.update({
                "text": spec["text"], "raw_text": spec["raw_text"],
                "html": spec["html"], "parse_mode": spec["parse_mode"],
                "entities": spec["entities"],
                "premium_emoji": spec["premium_emoji"],
                "link_preview": spec["link_preview"],
            })
            if spec["reply_to"] is not None:
                output["reply_to"] = spec["reply_to"]
            if buttons is not None:
                output["buttons"] = _normalize_buttons_with(
                    buttons, spec_kwargs.pop("_button_defaults", None))
                output["buttons_set"] = True
            for key in ("file", "rich", "form", "message_id"):
                if spec_kwargs.get(key) is not None:
                    output[key] = spec_kwargs[key]

    def action(self, kind, **fields):
        entry = {"kind": kind}
        entry.update(_jsonable(fields))
        self.actions.append(entry)

    def result(self, found=True, denied=False):
        self.closed = True
        pending = _STATE.pending_actions
        _STATE.pending_actions = []
        queued = _STATE.pending_outputs
        _STATE.pending_outputs = []
        self.outputs = queued + self.outputs
        for output in self.outputs:
            output.pop("_sealed", None)
        return {
            "type": "result",
            "text": "\n\n".join(o["text"] for o in self.outputs),
            "html": "\n\n".join(o["html"] for o in self.outputs),
            "results": [o["html"] for o in self.outputs],
            "outputs": self.outputs,
            "buttons": self.outputs[-1]["buttons"] if self.outputs else [],
            "actions": self.actions + pending,
            "found": bool(found),
            "denied": bool(denied),
        }


def _empty_result(found=False, denied=False):
    return Collector().result(found=found, denied=denied)


class PeerUser(_TLObject):
    _fields = ("user_id",)

    def __init__(self, user_id=0):
        self.user_id = int(user_id or 0)


class PeerChat(_TLObject):
    _fields = ("chat_id",)

    def __init__(self, chat_id=0):
        self.chat_id = abs(int(chat_id or 0))


class PeerChannel(_TLObject):
    _fields = ("channel_id",)

    def __init__(self, channel_id=0):
        self.channel_id = abs(int(channel_id or 0))


def _marked_chat_id(bare_id, kind):
    bare_id = abs(int(bare_id or 0))
    if kind == "channel":
        return int("-100" + str(bare_id))
    if kind == "chat":
        return -bare_id
    return bare_id


def _bare_from_marked(chat_id):
    chat_id = int(chat_id or 0)
    if chat_id <= -1000000000000:
        return abs(chat_id) - 1000000000000, "channel"
    if chat_id < 0:
        return -chat_id, "chat"
    return chat_id, "user"


class Entity(_TLObject):
    """Telegram entity (user/chat/channel). Filled from Rust RPC results
    when available; bare-id construction keeps the old stub behavior.
    User/Chat/Channel accept the Telethon TL positional order
    (User(id, access_hash, first_name, ...), Channel(id, title,
    photo, date, access_hash, ...))."""

    _fields = ("id",)

    def __init__(self, entity_id=0, username=None, title=None,
                 first_name=None, chat_id=None, kind=None, **fields):
        if chat_id is not None and not entity_id:
            entity_id, kind = _bare_from_marked(chat_id)
        self.id = abs(int(entity_id or 0))
        self.username = username
        self.title = title or ""
        self.first_name = first_name or title or ""
        self.last_name = fields.get("last_name") or ""
        self.kind = kind or fields.get("kind") or (
            _bare_from_marked(chat_id)[1] if chat_id is not None else "user")
        self.chat_id = chat_id if chat_id is not None else _marked_chat_id(
            self.id, self.kind)
        self.access_hash = fields.get("access_hash")
        self.megagroup = bool(fields.get("megagroup")) or (
            self.kind == "channel" and fields.get("broadcast") is False
            and "megagroup" in fields)
        self.broadcast = bool(fields.get("broadcast"))
        self.gigagroup = bool(fields.get("gigagroup"))
        self.forum = bool(fields.get("forum"))
        self.bot = bool(fields.get("bot"))
        self.verified = bool(fields.get("verified"))
        self.premium = bool(fields.get("premium"))
        self.deleted = bool(fields.get("deleted"))
        self.participants_count = fields.get("participants_count")
        self.is_self = bool(fields.get("is_self")) or bool(
            _STATE.owner_id and self.id == _STATE.owner_id
            and self.kind == "user")
        self.phone = fields.get("phone")
        self.creator = bool(fields.get("creator"))
        self.scam = bool(fields.get("scam"))
        self.fake = bool(fields.get("fake"))
        self.restricted = bool(fields.get("restricted"))
        self.contact = bool(fields.get("contact"))
        self.mutual_contact = bool(fields.get("mutual_contact"))
        self.lang_code = fields.get("lang_code")
        self.usernames = fields.get("usernames") or []
        self.status = fields.get("status")
        self.about = fields.get("about")
        self.date = _tl_datetime(fields.get("date"))
        self.photo = fields.get("photo")
        self.left = bool(fields.get("left"))
        self.admin_rights = ChatAdminRights.from_value(
            fields.get("admin_rights")) \
            if fields.get("admin_rights") is not None else None
        self.banned_rights = ChatBannedRights.from_value(
            fields.get("banned_rights")) \
            if fields.get("banned_rights") is not None else None
        self.default_banned_rights = ChatBannedRights.from_value(
            fields.get("default_banned_rights")) \
            if fields.get("default_banned_rights") is not None else None
        self.participant = fields.get("participant")
        for key, value in fields.items():
            if not hasattr(self, key):
                setattr(self, key, value)
        if self.id:
            _STATE.entity_cache[self.chat_id] = self

    @classmethod
    def from_dict(cls, data):
        if isinstance(data, Entity):
            return data
        if not isinstance(data, dict):
            return _entity_from_ref(data)
        if isinstance(data.get("entity"), dict):
            data = data["entity"]
        cls = {"user": User, "chat": Chat,
               "channel": Channel}.get(data.get("kind"), cls)
        fields = {k: v for k, v in data.items() if k not in (
            "id", "username", "title", "first_name", "chat_id", "kind")}
        return cls(
            data.get("id") or 0, username=data.get("username"),
            title=data.get("title"), first_name=data.get("first_name"),
            chat_id=data.get("chat_id"), kind=data.get("kind"), **fields)

    @property
    def name(self):
        if self.kind == "user":
            return " ".join(p for p in (self.first_name, self.last_name)
                            if p) or self.username or str(self.id)
        return self.title or self.first_name or str(self.id)

    @property
    def peer_id(self):
        return {"user": PeerUser, "chat": PeerChat,
                "channel": PeerChannel}[self.kind](self.id)

    @property
    def input_entity(self):
        if self.kind == "channel":
            return InputPeerChannel(self.id, self.access_hash or 0)
        if self.kind == "chat":
            return InputPeerChat(self.id)
        return InputPeerUser(self.id, self.access_hash or 0)

    @property
    def mention(self):
        name = _escape_html(self.name)
        if self.kind == "user":
            return '<a href="tg://user?id=%s">%s</a>' % (self.id, name)
        if self.username:
            return '<a href="https://t.me/%s">%s</a>' % (
                self.username, name)
        return name

    def __eq__(self, other):
        return isinstance(other, Entity) and self.id == other.id \
            and self.kind == other.kind and self.id != 0

    def __hash__(self):
        return hash((self.kind, self.id))

    def __bool__(self):
        return self.id != 0

    def __str__(self):
        return self.name

    def __repr__(self):
        return "%s(id=%r, username=%r)" % (
            type(self).__name__, self.id, self.username)


def _entity_tl_init(entity, args, kwargs, kind):
    values = dict(zip(type(entity)._fields, args))
    values.update(kwargs)
    Entity.__init__(
        entity, values.pop("id", 0),
        username=values.pop("username", None),
        title=values.pop("title", None),
        first_name=values.pop("first_name", None),
        chat_id=values.pop("chat_id", None),
        kind=values.pop("kind", None) or kind, **values)


class User(Entity):
    _fields = (
        "id", "access_hash", "first_name", "last_name", "username",
        "phone", "photo", "status", "bot_info_version",
        "restriction_reason", "bot_inline_placeholder", "lang_code",
        "emoji_status", "usernames", "stories_max_id", "color",
        "profile_color", "bot_active_users", "bot_verification_icon",
        "send_paid_messages_stars", "linked_community_id", "self",
        "contact", "mutual_contact", "deleted", "bot",
        "bot_chat_history", "bot_nochats", "verified", "restricted",
        "min", "bot_inline_geo", "support", "scam", "apply_min_photo",
        "fake", "bot_attach_menu", "premium", "attach_menu_enabled",
        "bot_can_edit", "close_friend", "stories_hidden",
        "stories_unavailable", "contact_require_premium",
        "bot_business", "bot_has_main_app", "bot_forum_view",
        "bot_forum_can_manage_topics", "bot_can_manage_bots",
        "bot_guestchat", "bot_guard", "bot_forum_sidebar")

    def __init__(self, *args, **kwargs):
        _entity_tl_init(self, args, kwargs, "user")


class Chat(Entity):
    _fields = (
        "id", "title", "photo", "participants_count", "date",
        "version", "migrated_to", "admin_rights",
        "default_banned_rights", "creator", "left", "deactivated",
        "call_active", "call_not_empty", "noforwards")

    def __init__(self, *args, **kwargs):
        _entity_tl_init(self, args, kwargs, "chat")


class Channel(Entity):
    _fields = (
        "id", "title", "photo", "date", "access_hash", "username",
        "restriction_reason", "admin_rights", "banned_rights",
        "default_banned_rights", "participants_count", "usernames",
        "stories_max_id", "color", "profile_color", "emoji_status",
        "level", "subscription_until_date", "bot_verification_icon",
        "send_paid_messages_stars", "linked_monoforum_id",
        "linked_community_id", "pinned_msg_id", "creator", "left",
        "broadcast", "verified", "megagroup", "restricted",
        "signatures", "min", "scam", "has_link", "has_geo",
        "slowmode_enabled", "call_active", "call_not_empty", "fake",
        "gigagroup", "noforwards", "join_to_send", "join_request",
        "forum", "stories_hidden", "stories_hidden_min",
        "stories_unavailable", "signature_profiles", "autotranslation",
        "broadcast_messages_allowed", "monoforum", "forum_tabs",
        "in_news", "forum_sidebar")

    def __init__(self, *args, **kwargs):
        _entity_tl_init(self, args, kwargs, "channel")


def _stub_field(value, *names):
    kwargs = getattr(value, "_kwargs", None) or {}
    args = getattr(value, "_args", None) or ()
    for name in names:
        if kwargs.get(name) is not None:
            return kwargs[name]
        if getattr(value, name, None) is not None:
            return getattr(value, name)
    return args[0] if args else None


def _entity_from_ref(ref, chat_id=None):
    if isinstance(ref, Entity):
        return ref
    if isinstance(ref, Dialog):
        return ref.entity
    if isinstance(ref, dict):
        return Entity.from_dict(ref)
    if isinstance(ref, PeerUser):
        return User(ref.user_id, kind="user")
    if isinstance(ref, PeerChat):
        return Chat(ref.chat_id, kind="chat")
    if isinstance(ref, PeerChannel):
        return Channel(ref.channel_id, kind="channel")
    if isinstance(ref, (InputPeerUser, InputPeerChat, InputPeerChannel)):
        kind = ref.kind
        bare = _bare_from_marked(ref.chat_id)[0]
        cls = {"user": User, "chat": Chat, "channel": Channel}[kind]
        return cls(bare, kind=kind,
                   access_hash=getattr(ref, "access_hash", None))
    if isinstance(ref, int):
        return Entity(chat_id=chat_id if chat_id is not None else ref)
    if isinstance(ref, str):
        if ref in ("me", "self"):
            return Entity(_STATE.owner_id or 0, first_name="me")
        try:
            return Entity(chat_id=int(ref))
        except ValueError:
            return Entity(0, username=ref.lstrip("@"), title=ref)
    cls_name = type(ref).__name__
    if cls_name in ("InputPeerUser", "InputUser", "InputUserSelf",
                    "InputPeerSelf"):
        user_id = _STATE.owner_id if "Self" in cls_name else _stub_field(
            ref, "user_id", "id")
        return User(user_id or 0, kind="user",
                    access_hash=_stub_field(ref, "access_hash"))
    if cls_name in ("InputPeerChannel", "InputChannel"):
        return Channel(_stub_field(ref, "channel_id", "id") or 0,
                       kind="channel",
                       access_hash=_stub_field(ref, "access_hash"))
    if cls_name in ("InputPeerChat", "InputChat"):
        return Chat(_stub_field(ref, "chat_id", "id") or 0, kind="chat")
    entity_id = getattr(ref, "id", 0) or 0
    return Entity(entity_id,
                  username=getattr(ref, "username", None),
                  title=getattr(ref, "title", None),
                  first_name=getattr(ref, "first_name", None),
                  chat_id=chat_id if chat_id is not None
                  else getattr(ref, "chat_id", None),
                  kind=getattr(ref, "kind", None))


def _chat_id_from_ref(ref, default=None):
    """Marked (Bot-API dialog) chat id for a peer reference, or None
    when it is a username Rust must resolve."""
    if isinstance(ref, bool):
        return default
    if isinstance(ref, int):
        return ref
    if isinstance(ref, Entity):
        return ref.chat_id
    if isinstance(ref, Dialog):
        return ref.id
    if isinstance(ref, PeerUser):
        return ref.user_id
    if isinstance(ref, PeerChat):
        return -abs(ref.chat_id)
    if isinstance(ref, PeerChannel):
        return _marked_chat_id(ref.channel_id, "channel")
    if isinstance(ref, InputPeerChat):
        return -abs(ref.chat_id)
    if isinstance(ref, (InputPeerUser, InputPeerChannel)):
        return ref.chat_id
    if isinstance(ref, str):
        if ref in ("me", "self"):
            return _STATE.owner_id
        try:
            return int(ref)
        except ValueError:
            return default
    cls_name = type(ref).__name__
    if cls_name == "PeerUser":
        return _stub_field(ref, "user_id", "id") or default
    if cls_name == "PeerChat":
        chat_id = _stub_field(ref, "chat_id", "id")
        return -abs(chat_id) if chat_id else default
    if cls_name == "PeerChannel":
        channel_id = _stub_field(ref, "channel_id", "id")
        return _marked_chat_id(channel_id, "channel") \
            if channel_id else default
    if cls_name in ("InputUserSelf", "InputPeerSelf"):
        return _STATE.owner_id
    if cls_name in ("InputPeerUser", "InputUser"):
        return _stub_field(ref, "user_id", "id") or default
    if cls_name in ("InputPeerChannel", "InputChannel"):
        channel_id = _stub_field(ref, "channel_id", "id")
        return _marked_chat_id(channel_id, "channel") \
            if channel_id else default
    if cls_name in ("InputPeerChat", "InputChat"):
        chat_id = _stub_field(ref, "chat_id", "id")
        return -abs(chat_id) if chat_id else default
    chat_id = getattr(ref, "chat_id", None)
    if isinstance(chat_id, int) and chat_id:
        return chat_id
    entity_id = getattr(ref, "id", None)
    return entity_id if isinstance(entity_id, int) else default


_USERNAME_RE = re.compile(r"[A-Za-z][A-Za-z0-9_]{4,31}")


def _valid_username(raw):
    """Telethon username format after stripping @/t.me forms:
    [a-zA-Z][a-zA-Z0-9_]{4,31}, else None (no RPC may be spent)."""
    if not isinstance(raw, str):
        return None
    name = raw.strip()
    for prefix in ("https://t.me/", "http://t.me/",
                   "https://telegram.me/", "http://telegram.me/",
                   "t.me/", "telegram.me/"):
        if name.startswith(prefix):
            name = name[len(prefix):]
            break
    name = name.lstrip("@").split("/")[0].split("?")[0].split("#")[0]
    return name if _USERNAME_RE.fullmatch(name) else None


def _filter_name(value):
    """InputMessagesFilter* instance/class/str -> bare filter name
    Rust maps to the TL constructor (None = no filter)."""
    if value is None:
        return None
    name = value if isinstance(value, str) else type(value).__name__ \
        if not isinstance(value, type) else value.__name__
    name = name.removeprefix("InputMessagesFilter")
    return name or None


def _cannot_find(entity):
    return ValueError(
        'Cannot find any entity corresponding to "%s"' % (entity,))


def _peer_ref_fields(ref):
    """RPC peer selector: {"chat_id": marked} or {"username": name} or
    {"phone": ...} or {"invite_hash": ...}."""
    chat_id = _chat_id_from_ref(ref)
    if chat_id:
        fields = {"chat_id": chat_id}
        access_hash = getattr(ref, "access_hash", None)
        if access_hash:
            fields["access_hash"] = access_hash
        return fields
    if isinstance(ref, str) and ref.strip():
        text = ref.strip()
        invite = re.search(
            r"(?:t\.me/\+|t\.me/joinchat/|joinchat/)([A-Za-z0-9_-]+)", text)
        if invite:
            return {"invite_hash": invite.group(1)}
        if re.fullmatch(r"\+?\d[\d\s()-]{6,}\d", text):
            return {"phone": re.sub(r"[\s()-]", "", text)}
        username = _valid_username(text)
        if username:
            return {"username": username}
        # Not a username/phone/invite/id: Telethon raises locally,
        # never a contacts.resolveUsername RPC (USERNAME_INVALID).
        return {"invalid_entity": text}
    username = getattr(ref, "username", None)
    if username:
        valid = _valid_username(str(username))
        if valid:
            return {"username": valid}
        return {"invalid_entity": str(username)}
    return {"chat_id": chat_id or 0}


class _PatternMatch:
    """event.pattern_match: real re.Match when a pattern filter ran,
    else the command shape group(0)=text, group(1)=args."""

    def __init__(self, args, text, match=None):
        self._args = args
        self._text = text
        self._match = match

    def group(self, *index):
        if self._match is not None:
            return self._match.group(*(index or (0,)))
        if not index or index == (0,):
            return self._text
        if index == (1,):
            return self._args
        return None

    def groups(self):
        if self._match is not None:
            return self._match.groups()
        return (self._args,)

    def groupdict(self):
        return self._match.groupdict() if self._match else {}

    def span(self, index=0):
        return self._match.span(index) if self._match else (0, 0)

    def start(self, index=0):
        return self.span(index)[0]

    def end(self, index=0):
        return self.span(index)[1]


class _InnerMessage:
    """event.message in MCUB: the Message object; its .message is text."""

    def __init__(self, event):
        object.__setattr__(self, "_event", event)

    @property
    def message(self):
        return self._event.text

    def __getattr__(self, name):
        return getattr(object.__getattribute__(self, "_event"), name)

    def __setattr__(self, name, value):
        setattr(object.__getattribute__(self, "_event"), name, value)

    def __str__(self):
        return object.__getattribute__(self, "_event").text or ""

    def __repr__(self):
        return repr(object.__getattribute__(self, "_event"))


_ACTION_JOINED = ("ChatAddUser", "ChatJoinedByLink", "ChatJoinedByRequest",
                  "ChannelJoined", "joined", "user_joined", "add_user")
_ACTION_LEFT = ("ChatDeleteUser", "left", "user_left", "delete_user")
_ACTION_TITLE = ("ChatEditTitle", "title", "new_title")
_ACTION_PHOTO = ("ChatEditPhoto", "ChatDeletePhoto", "photo",
                 "new_photo")
_ACTION_PIN = ("PinMessage", "pin", "new_pin")


class _ChatAction:
    """Service-message action (Telethon ChatAction event fields):
    user_joined/user_left/new_title/new_photo/new_pin/added_by/
    kicked_by/users, truthy, str() is the action type name. Accepts
    a bare type string (grammers MessageAction debug name) or a dict
    from Rust with explicit fields."""

    def __init__(self, value):
        data = value if isinstance(value, dict) else {}
        self.type = str(data.get("type") or data.get("kind")
                        or (value if isinstance(value, str) else "")
                        or "unknown")
        self.users = data.get("users") or (
            [data["user_id"]] if data.get("user_id") else [])
        self.user_id = data.get("user_id") or (
            self.users[0] if self.users else None)
        self.added_by = data.get("added_by")
        self.kicked_by = data.get("kicked_by")
        self.new_title = data.get("new_title") or data.get("title")
        self.new_photo = data.get("new_photo") or data.get("photo")
        self.new_pin = data.get("new_pin") or data.get("pin")
        self.user_joined = bool(data.get("user_joined")) \
            or self.type in _ACTION_JOINED
        self.user_left = bool(data.get("user_left")) \
            or self.type in _ACTION_LEFT
        if self.type in _ACTION_TITLE and self.new_title is None:
            self.new_title = data.get("value") or ""
        if self.type in _ACTION_PHOTO and self.new_photo is None:
            self.new_photo = True
        if self.type in _ACTION_PIN and self.new_pin is None:
            self.new_pin = data.get("message_id") or True
        for key, item in data.items():
            if not hasattr(self, key):
                setattr(self, key, item)

    def __bool__(self):
        return True

    def __str__(self):
        return self.type

    def __repr__(self):
        return "ChatAction(%r)" % self.type


def _action_from_value(value):
    if value is None or value is False or value == "":
        return None
    if isinstance(value, _ChatAction):
        return value
    return _ChatAction(value)


def _namespace_from_dict(data):
    if isinstance(data, dict):
        return types.SimpleNamespace(
            **{k: _namespace_from_dict(v) for k, v in data.items()
               if k.isidentifier()})
    if isinstance(data, list):
        return [_namespace_from_dict(v) for v in data]
    return data


def _tl_value_from_dict(data):
    """Rust TL dict -> canonical TL object when it names a
    constructor (__type__/__stub__), Peer* for peer dicts, Event
    for message dicts, namespace otherwise."""
    if isinstance(data, list):
        return [_tl_value_from_dict(v) for v in data]
    if not isinstance(data, dict):
        return data
    type_name = data.get("__type__") or data.get("__stub__") \
        or data.get("type_name")
    peer_cls = {"PeerUser": PeerUser, "PeerChat": PeerChat,
                "PeerChannel": PeerChannel}.get(data.get("type"))
    if peer_cls is not None and "id" in data and not type_name:
        return peer_cls(data.get("id") or 0)
    if data.get("kind") in ("photo", "document", "sticker", "video",
                            "audio", "voice", "gif", "webpage",
                            "paid_media") and not (
            data.get("__type__") or data.get("__stub__")):
        return _message_media_from_value(data) \
            if data.get("kind") in ("webpage", "paid_media") \
            else _media_from_value(data)
    fields = {}
    for key, item in data.items():
        if key in ("__type__", "__stub__", "type_name", "__raw__"):
            continue
        if key == "fields" and isinstance(item, dict):
            for fkey, fvalue in item.items():
                fields[fkey] = _tl_value_from_dict(fvalue)
        elif key == "message" and isinstance(item, dict) \
                and ("text" in item or "chat_id" in item):
            fields[key] = _event_from_dict(item)
        elif key in ("document", "sticker", "music") \
                and isinstance(item, dict):
            fields[key] = Document(item, item.get("kind")
                                   or "document")
        elif key in ("photo", "video") and isinstance(item, dict):
            fields[key] = _media_from_value(item)
        elif key == "media" and isinstance(item, dict):
            fields[key] = _message_media_from_value(item)
        elif key == "webpage" and isinstance(item, dict):
            fields[key] = WebPage(item)
        elif key.isidentifier():
            fields[key] = _tl_value_from_dict(item)
    factory = globals().get("_tl_type_class")
    if type_name and factory is not None:
        cls = factory(str(type_name))
        if cls is Event:
            return _event_from_dict(data)
        obj = cls(**fields)
        obj.__tl_type__ = str(type_name)
        return obj
    return types.SimpleNamespace(**fields)


def _raw_update_from_value(value):
    """Raw TL update dict -> TL object of the named constructor
    (isinstance(update, types.UpdateNewMessage) holds), with
    __tl_type__ kept for shim consumers."""
    if not isinstance(value, dict):
        return value
    return _tl_value_from_dict(value)


class Event(_TLObject):
    """Message/event object handed to handlers (= types.Message and
    events.*.Event). edit of a real own message executes
    immediately via client-action RPC (intermediate edits are
    visible mid-handler, like Telethon); reply and edits that
    cannot go live accumulate into the handler result (rendered
    by Rust with buttons); delete/pin/forward/download execute
    immediately via client-action RPC. Also accepts the
    Telethon TL form Message(id, peer_id, date, message, ...) /
    Message(id=..., peer_id=..., message=..., out=...)."""

    _fields = (
        "id", "peer_id", "date", "message", "from_id",
        "from_boosts_applied", "from_rank", "saved_peer_id",
        "fwd_from", "via_bot_id", "via_business_bot_id",
        "guestchat_via_from", "reply_to", "media", "reply_markup",
        "entities", "views", "forwards", "replies", "edit_date",
        "post_author", "grouped_id", "reactions",
        "restriction_reason", "ttl_period", "quick_reply_shortcut_id",
        "effect", "factcheck", "report_delivery_until_date",
        "paid_message_stars", "suggested_post",
        "schedule_repeat_period", "summary_from_language",
        "rich_message", "out", "mentioned", "media_unread", "silent",
        "post", "from_scheduled", "legacy", "edit_hide", "pinned",
        "noforwards", "invert_media", "offline",
        "video_processing_pending", "paid_suggested_post_stars",
        "paid_suggested_post_ton")
    _tl_name = "Message"
    __eq__ = object.__eq__
    __hash__ = object.__hash__

    def __init__(self, text="", args="", chat_id=0, sender_id=0,
                 outgoing=True, collector=None, name="", message_id=0,
                 extra=None, **tl_kwargs):
        extra = dict(extra or {})
        if isinstance(text, int) and not isinstance(text, bool):
            # TL positional: Message(id, peer_id, date, message)
            tl_kwargs.setdefault("id", text)
            if args not in ("", None):
                tl_kwargs.setdefault("peer_id", args)
            if chat_id:
                tl_kwargs.setdefault("date", chat_id)
            if isinstance(sender_id, str) and sender_id:
                tl_kwargs.setdefault("message", sender_id)
            text, args, chat_id, sender_id = "", "", 0, 0
        if tl_kwargs:
            extra.update({k: v for k, v in tl_kwargs.items()
                          if k not in extra})
            if not text and isinstance(extra.get("message"), str):
                text = extra["message"]
            if not chat_id and extra.get("peer_id") is not None:
                chat_id = _chat_id_from_ref(extra["peer_id"]) or 0
            if not sender_id and extra.get("from_id") is not None:
                sender_id = _chat_id_from_ref(extra["from_id"]) or 0
            if "out" in extra:
                outgoing = bool(extra["out"])
            if not message_id and extra.get("id"):
                message_id = extra["id"]
        self.text = text or ""
        self.raw_text = extra.get("raw_text") or self.text
        self.args = args or ""
        self.chat_id = chat_id or extra.get("chat_id") or 0
        self.sender_id = sender_id or extra.get("sender_id") or 0
        self.from_id = PeerUser(self.sender_id) if self.sender_id else None
        self.out = bool(outgoing)
        self.outgoing = bool(outgoing)
        self.id = int(message_id or extra.get("message_id")
                      or extra.get("id") or 0)
        self.date = _tl_datetime(extra.get("date"))
        self.media = _message_media_from_value(extra.get("media"))
        self.noforwards = bool(extra.get("noforwards"))
        for slot in ("photo", "video", "document", "audio", "voice",
                     "sticker", "gif"):
            value = _media_from_value(extra.get(slot))
            if value is None and self.media is not None \
                    and self.media.kind == slot:
                value = self.media
            if value is None and self.media is not None:
                if slot == "document" and self.media.kind in (
                        "document", "sticker", "video", "audio", "voice",
                        "gif"):
                    value = self.media
                elif slot == "gif" and self.media.animated \
                        and self.media.kind in ("document", "gif"):
                    value = self.media
                elif slot == "voice" and self.media.voice:
                    value = self.media
            setattr(self, slot, value)
        if self.document is not None and not isinstance(
                self.document, Document):
            self.document = Document(self.document._data,
                                     self.document.kind)
        if self.photo is not None and not isinstance(self.photo, Photo):
            self.photo = Photo(self.photo._data, "photo")
        if self.media is None:
            for slot in ("photo", "video", "document", "audio", "voice",
                         "sticker", "gif"):
                if getattr(self, slot) is not None:
                    self.media = getattr(self, slot)
                    break
        self.file = File(self.media) if isinstance(
            self.media, (MessageMediaPhoto, MessageMediaDocument)) \
            else None
        self.action = _action_from_value(extra.get("action"))
        self.grouped_id = extra.get("grouped_id")
        fwd = extra.get("fwd_from")
        if isinstance(fwd, _TLObject):
            self.fwd_from = fwd
        elif isinstance(fwd, dict):
            self.fwd_from = _tl_instance("MessageFwdHeader", {
                "date": _tl_datetime(fwd.get("date")),
                "channel_post": fwd.get("channel_post"),
                "from_id": (PeerChannel(fwd["from_id"])
                            if fwd.get("from_kind") == "channel"
                            else PeerUser(fwd["from_id"]))
                if fwd.get("from_id") else None,
                "from_name": fwd.get("from_name")})
        else:
            self.fwd_from = None
        self.forward = self.fwd_from
        reply_obj = extra.get("reply_to") \
            if isinstance(extra.get("reply_to"), _TLObject) else None
        reply = extra.get("reply_to") if isinstance(
            extra.get("reply_to"), dict) else {}
        self.reply_to_msg_id = extra.get("reply_to_msg_id") \
            or reply.get("msg_id") or reply.get("reply_to_msg_id") \
            or getattr(reply_obj, "reply_to_msg_id", None)
        self.reply_to_top_id = extra.get("reply_to_top_id") \
            or reply.get("top_id") or reply.get("reply_to_top_id") \
            or getattr(reply_obj, "reply_to_top_id", None)
        self.reply_to = reply_obj or (
            _tl_instance("MessageReplyHeader", {
                "reply_to_msg_id": self.reply_to_msg_id,
                "reply_to_top_id": self.reply_to_top_id,
                "quote_text": reply.get("quote")
                or reply.get("quote_text"),
                "quote_offset": reply.get("quote_offset")})
            if self.reply_to_msg_id or self.reply_to_top_id else None)
        self.is_reply = bool(self.reply_to_msg_id)
        self.entities = [e for e in (
            _entity_from_dict(item)
            for item in (extra.get("entities") or [])) if e is not None]
        self.rich_message = _rich_from_value(extra.get("rich_message"))
        self.mentioned = bool(extra.get("mentioned"))
        self.via_bot_id = extra.get("via_bot_id")
        self.views = extra.get("views")
        self.forwards = extra.get("forwards")
        self.replies = extra.get("replies")
        self.reactions = extra.get("reactions")
        self.edit_date = _tl_datetime(extra.get("edit_date"))
        self.html_text = extra.get("html_text") \
            or extra.get("rich_html") \
            or _to_html(extra.get("text") or "")
        self.markdown_text = extra.get("markdown_text")
        self.pinned = bool(extra.get("pinned"))
        self.silent = bool(extra.get("silent"))
        self.post = bool(extra.get("post"))
        self.event_type = extra.get("event_type")
        self.deleted_ids = [int(i) for i in
                            (extra.get("deleted_ids") or [])
                            if isinstance(i, (int, float))]
        self.channel_id = extra.get("channel_id")
        self.user_id = extra.get("user_id") or self.sender_id or None
        self.query = extra.get("query")
        self.data = extra.get("data")
        self.inbox = extra.get("inbox")
        self.outbox = extra.get("outbox")
        self.max_id = extra.get("max_id")
        self.typing = bool(extra.get("typing"))
        self.status = _namespace_from_dict(extra.get("status"))
        raw_value = extra.get("raw") or extra.get("update") \
            or extra.get("original_update")
        self.raw = _raw_update_from_value(raw_value) \
            if raw_value is not None else None
        self.update = self.raw
        self.original_update = self.raw
        self.raw_type = extra.get("raw_type") or (
            getattr(self.raw, "__tl_type__", None)
            if self.raw is not None else None)
        album = extra.get("messages")
        self.messages = [_event_from_dict(m, collector)
                         for m in album if isinstance(m, dict)] \
            if isinstance(album, list) else []
        self.pattern_match = _PatternMatch(self.args, self.text)
        # EventProxy slice (P0-2): handlers never see the raw client.
        _proxy = globals().get("_ModuleClientProxy")
        self.client = _proxy("event") if _proxy is not None else _CLIENT
        self._client = self.client
        self._collector = collector if collector is not None else Collector()
        self._output_index = None
        self._name = name
        bare, kind = _bare_from_marked(self.chat_id)
        self.is_private = bool(extra["is_private"]) \
            if "is_private" in extra else kind == "user"
        self.is_channel = bool(extra.get("is_channel")) \
            or kind == "channel" or bool(self.channel_id)
        self.is_group = kind == "chat" or (
            kind == "channel" and bool(extra.get("is_group")))
        if self.is_group:
            self.is_channel = bool(extra.get("is_channel")) \
                and not extra.get("is_group")
        self.peer_id = {"user": PeerUser, "chat": PeerChat,
                        "channel": PeerChannel}[kind](bare)
        self.sender = Entity.from_dict(extra["sender"]) \
            if isinstance(extra.get("sender"), dict) \
            else User(self.sender_id, kind="user")
        self.chat = Entity.from_dict(extra["chat"]) \
            if isinstance(extra.get("chat"), dict) \
            else {"user": User, "chat": Chat,
                  "channel": Channel}[kind](chat_id=self.chat_id,
                                             kind=kind)
        action = self.action
        self.user_joined = bool(action and action.user_joined)
        self.user_left = bool(action and action.user_left)
        self.new_title = action.new_title if action else None
        self.new_photo = action.new_photo if action else None
        self.new_pin = action.new_pin if action else None
        self.added_by = action.added_by if action else None
        self.kicked_by = action.kicked_by if action else None
        self.users = action.users if action else []
        # Generic passthrough for event-specific fields Rust sends
        # (joinrequest/read/userupdate/...), never clobbering the
        # typed attributes above or protocol keys.
        for key, value in extra.items():
            if key in ("type", "name", "args", "text", "chat_id",
                       "sender_id", "message_id", "outgoing",
                       "event_type") or not key.isidentifier() \
                    or key.startswith("_") or hasattr(self, key):
                continue
            setattr(self, key, _namespace_from_dict(value))
        self.message = _InnerMessage(self)

    def no_owner(self):
        if _STATE.owner_id:
            return self.sender_id != _STATE.owner_id
        return not self.outgoing

    def get_entities_text(self, types_filter=None):
        """[(entity, substring)] with UTF-16 entity offsets."""
        wanted = None
        if types_filter is not None:
            if not isinstance(types_filter, (list, tuple, set)):
                types_filter = [types_filter]
            wanted = set()
            for item in types_filter:
                name = item if isinstance(item, str) \
                    else getattr(item, "__name__", str(item))
                wanted.add(_entity_type_name(name))
        encoded = self.text.encode("utf-16-le")
        result = []
        for entity in self.entities:
            if wanted is not None and entity.type not in wanted:
                continue
            start = entity.offset * 2
            end = start + entity.length * 2
            result.append((entity, encoded[start:end].decode(
                "utf-16-le", "replace")))
        return result

    def _output_kwargs(self, kwargs):
        kwargs = dict(kwargs)
        for collision in ("kind", "chat_id", "text", "alert"):
            kwargs.pop(collision, None)
        buttons = kwargs.pop("buttons", None)
        if buttons is None:
            buttons = kwargs.pop("reply_markup", None)
        else:
            kwargs.pop("reply_markup", None)
        if kwargs.pop("as_html", None):
            kwargs.setdefault("parse_mode", "html")
        defaults = _button_defaults_from(kwargs)
        if defaults is not None:
            for key in defaults:
                kwargs.pop(key, None)
            kwargs["_button_defaults"] = defaults
        rich_buttons = kwargs.pop("rich_buttons", None)
        if rich_buttons is not None and buttons is None:
            buttons = rich_buttons
        file = kwargs.pop("file", None)
        if isinstance(file, (list, tuple)):
            kwargs["files"] = [_media_payload(item, kwargs)
                               for item in file]
            kwargs["album"] = True
            if kwargs["files"]:
                kwargs["file"] = kwargs["files"][0]
        elif file is not None:
            kwargs["file"] = _media_payload(file, kwargs)
        return buttons, kwargs

    def _can_edit_live(self, spec):
        """True when edit() can execute on Telegram right now, the
        way Telethon/Hikka message.edit does. Collector outputs are
        only rendered after the handler returns and repeated edits
        collapse into one, so an intermediate edit (Speedtest
        strings["running"] before the long measurement) was never
        visible. Live edit is only for a real own message on the
        owner channel: guest/bot/incoming/synthetic messages keep
        the collector path their renderers expect, and a pending
        reply output (_output_index) is rewritten in place."""
        return bool(
            self.id and self.chat_id and self.outgoing
            and self._output_index is None
            and getattr(self, "channel", None) in (None, "command")
            and not spec.get("form") and not spec.get("rich")
            and not spec.get("keep_text")
            and not spec.get("inline_message_id"))

    async def _edit_live(self, text, buttons, spec):
        # Same action shape as Client.edit_message; Rust renders
        # buttons/media/premium exactly like the output path.
        action = {
            "kind": "edit_message", "chat_id": self.chat_id,
            "message_id": self.id, **_msg_spec(text, spec),
            "buttons": _normalize_buttons_with(
                buttons, spec.get("_button_defaults")),
            "buttons_set": buttons is not None,
        }
        if spec.get("file") is not None:
            action["file"] = spec["file"]
            action.update(spec["file"])
        for key, value in spec.items():
            if key not in action and not key.startswith("_") \
                    and key not in ("buttons", "reply_markup",
                                    "parse_mode", "entities",
                                    "formatting_entities"):
                action[key] = _jsonable(value)
        await _rpc(action)

    async def edit(self, text=None, *args, **kwargs):
        if args and text is None:
            text = args[0]
        buttons, spec = self._output_kwargs(kwargs)
        if text is None:
            # buttons/file-only edit: Telethon keeps text/caption
            text = kwargs.get("caption")
            if text is None:
                spec["keep_text"] = True
                text = self.text or ""
        spec.setdefault("message_id", self.id or None)
        if self._can_edit_live(spec):
            try:
                await self._edit_live(text, buttons, spec)
            except RPCError as e:
                if "RCUB_NO_CLIENT" not in str(e):
                    raise
                # No Telegram client wired (host tests/offline):
                # fall through to the collector output below.
            else:
                if not self._collector.closed:
                    # Already on Telegram; the marker only keeps
                    # the handler result/pipeline shape (final
                    # text, buttons) the collapsed edit output
                    # used to provide. Renderers skip it.
                    self._collector.add(
                        "live_edit", text, self.chat_id, buttons,
                        **spec)
                if not spec.get("keep_text"):
                    self.text = _text_of(text)
                    self.raw_text = _strip_html(self.text)
                return self
        if self._output_index is not None:
            self._collector.replace(
                self._output_index, text, buttons, **spec)
        else:
            self._output_index = self._collector.add(
                "edit", text, self.chat_id, buttons, **spec)
        if not spec.get("keep_text"):
            self.text = _text_of(text)
            self.raw_text = _strip_html(self.text)
        return self

    async def edit_rich(self, html=None, text=None, **kwargs):
        html = _screen_payload(html, kwargs)
        if isinstance(text, Screen):
            text = _screen_payload(text, kwargs)
            html = html or text
        buttons, spec = self._output_kwargs(kwargs)
        rich = _rich_payload(html=html, text=text, kwargs=kwargs)
        spec["rich"] = rich
        spec.setdefault("message_id", self.id or None)
        self._collector.add(
            "edit_rich", rich.get("rich_html") or rich.get("rich_markdown")
            or text or "", self.chat_id, buttons, **spec)
        return self

    async def reply(self, text="", *args, **kwargs):
        if args and not text:
            text = args[0]
        buttons, spec = self._output_kwargs(kwargs)
        if "reply_to" not in spec:
            spec["_reply_default"] = self.id or None
        if spec.get("file") is not None:
            spec["file"] = dict(spec["file"])
            spec["file"].setdefault("reply_to", _reply_to_spec(
                spec.get("reply_to") or self.id, spec))
        index = self._collector.add(
            "reply", text, self.chat_id, buttons, **spec)
        sent = Event(
            text=_text_of(text), chat_id=self.chat_id,
            sender_id=_STATE.owner_id or self.sender_id, outgoing=True,
            collector=self._collector)
        sent._output_index = index
        sent.reply_to_msg_id = self.id or None
        sent.is_reply = bool(self.id)
        return sent

    respond = reply

    async def answer(self, text="", *args, **kwargs):
        if self.outgoing:
            return await self.edit(text, *args, **kwargs)
        return await self.reply(text, *args, **kwargs)

    async def delete(self, *args, **kwargs):
        if getattr(self, "_output_index", None) is not None and not self.id:
            outputs = self._collector.outputs
            if 0 <= self._output_index < len(outputs):
                outputs[self._output_index]["kind"] = "delete_form"
                outputs[self._output_index]["text"] = ""
            return True
        if not self.id:
            return True
        return bool(await _rpc({
            "kind": "delete_messages", "chat_id": self.chat_id,
            "message_ids": [self.id],
            "revoke": kwargs.get("revoke", True) is not False}))

    async def pin(self, *args, **kwargs):
        return bool(await _rpc({
            "kind": "pin_message", "chat_id": self.chat_id,
            "message_id": self.id,
            "notify": bool(kwargs.get("notify")),
            "pm_oneside": bool(kwargs.get("pm_oneside"))}))

    async def unpin(self, *args, **kwargs):
        return bool(await _rpc({
            "kind": "unpin_message", "chat_id": self.chat_id,
            "message_id": self.id}))

    async def react(self, reaction=None, **kwargs):
        return await _CLIENT.send_reaction(
            self.chat_id, self.id, reaction, **kwargs)

    async def unreact(self, **kwargs):
        return await _CLIENT.send_reaction(self.chat_id, self.id, None)

    async def mark_read(self, **kwargs):
        return await _CLIENT.mark_read(
            self.chat_id, max_id=kwargs.get("max_id") or self.id)

    async def forward_to(self, entity, *args, **kwargs):
        result = await _rpc({
            "kind": "forward_messages",
            "from_chat_id": self.chat_id,
            "message_ids": [self.id],
            "drop_author": bool(kwargs.get("drop_author")),
            "drop_media_captions": bool(
                kwargs.get("drop_media_captions")),
            "silent": bool(kwargs.get("silent")),
            "background": bool(kwargs.get("background")),
            "schedule": _schedule_value(kwargs.get("schedule")),
            "noforwards": bool(kwargs.get("noforwards")),
            **_peer_ref_fields(entity)})
        messages = _messages_from_result(result, self._collector)
        return messages[0] if messages else self

    async def click(self, *args, **kwargs):
        self._collector.action(
            "click", chat_id=self.chat_id, message_id=self.id,
            index=args[0] if args else kwargs.get("index"),
            text=kwargs.get("text"), data=_jsonable(kwargs.get("data")))
        return None

    async def download_media(self, file=None, *args, **kwargs):
        return await _CLIENT.download_media(self, file, **kwargs)

    async def get_input_chat(self):
        chat = await self.get_chat()
        return chat.input_entity

    async def get_input_sender(self):
        sender = await self.get_sender()
        return sender.input_entity

    async def get_chat(self):
        try:
            return Entity.from_dict(await _rpc({
                "kind": "get_entity", "chat_id": self.chat_id}))
        except Exception:
            return self.chat

    async def get_sender(self):
        if not self.sender_id:
            return self.sender
        try:
            return Entity.from_dict(await _rpc({
                "kind": "get_entity", "chat_id": self.sender_id}))
        except Exception:
            return self.sender

    get_user = get_sender

    async def get_reply_message(self):
        if not self.reply_to_msg_id:
            return None
        result = await _rpc({
            "kind": "get_messages", "chat_id": self.chat_id,
            "message_ids": [self.reply_to_msg_id]})
        messages = _messages_from_result(result, self._collector)
        return messages[0] if messages else None

    async def get_buttons(self):
        return []

    def _tl_values(self):
        values = {}
        for field in type(self)._fields:
            if field == "message":
                values[field] = self.text
            elif field in vars(self):
                values[field] = vars(self)[field]
        return values

    def __getattr__(self, name):
        # Raw handlers get the Event wrapper; delegate update
        # fields (pts, pts_count, ...) to the TL update object.
        raw = vars(self).get("raw")
        if raw is not None and name in vars(raw):
            return vars(raw)[name]
        raise AttributeError(name)

    def __str__(self):
        return self.text or ""

    def __repr__(self):
        return "Event(text=%r, chat_id=%r, sender_id=%r)" % (
            self.text[:40], self.chat_id, self.sender_id)


Message = Event


def _event_from_dict(data, collector=None):
    if not isinstance(data, dict):
        return None
    event = Event(
        text=data.get("text") or "", chat_id=data.get("chat_id") or 0,
        sender_id=data.get("sender_id") or 0,
        outgoing=bool(data.get("outgoing")), collector=collector,
        message_id=data.get("id") or 0, extra=data)
    return event


def _messages_from_result(result, collector=None):
    if isinstance(result, dict):
        result = result.get("messages") or []
    return [e for e in (_event_from_dict(m, collector)
                        for m in (result or [])) if e is not None]


class InlineMessage(Event):
    """Inline form / callback call. answer() is the callback toast,
    edit() edits the form in place, delete() removes it."""

    def __init__(self, *args, data=None, inline_message_id=None,
                 unit_id=None, **kwargs):
        super().__init__(*args, **kwargs)
        self.data = data
        self.query = self.args
        self.inline_message_id = inline_message_id
        self.unit_id = unit_id
        self.form_id = unit_id
        self.builder = _ArticleBuilder(self._collector)
        self.from_user = self.sender
        self._answered = False
        # Elys InlineMessage surface: .form dict, ._units,
        # .inline_manager, .original_call on callback calls.
        self.form = {"id": unit_id} if unit_id else {}
        self._units = _INLINE._units if "_INLINE" in globals() else {}
        self.inline_manager = globals().get("_INLINE")
        self._message = None

    async def click(self, *args, **kwargs):
        self._collector.action(
            "click", chat_id=self.chat_id, message_id=self.id,
            inline_message_id=self.inline_message_id,
            index=args[0] if args else kwargs.get("index"),
            text=kwargs.get("text"), data=_jsonable(kwargs.get("data")),
            buttons=_normalize_buttons(getattr(self, "buttons", None) or []))
        return None

    @classmethod
    def from_event(cls, event, kernel=None):
        return event if isinstance(event, cls) else cls(
            text=getattr(event, "text", ""), chat_id=getattr(
                event, "chat_id", 0),
            sender_id=getattr(event, "sender_id", 0),
            collector=getattr(event, "_collector", None),
            message_id=getattr(event, "id", 0),
            data=getattr(event, "data", None),
            inline_message_id=getattr(event, "inline_message_id", None))

    async def answer(self, text="", *args, **kwargs):
        if isinstance(text, (list, tuple)):
            for article in text:
                if isinstance(article, dict):
                    self._collector.add(
                        "inline", article.get("text")
                        or article.get("title") or "", self.chat_id,
                        article.get("buttons"),
                        form={"article": _jsonable(article)})
            return True
        message = kwargs.get("message")
        if message is not None and not text:
            text = message
        buttons = kwargs.get("buttons")
        if buttons is None:
            buttons = kwargs.get("reply_markup")
        if buttons is not None or (
                self.inline_message_id is None and not self.id
                and not self.unit_id):
            defaults = _button_defaults_from(kwargs)
            spec = {"_button_defaults": defaults} if defaults else {}
            self._collector.add("inline", text, self.chat_id,
                                buttons, **spec)
            return True
        self._collector.add(
            "callback_answer", text, self.chat_id,
            alert=bool(kwargs.get("alert") or kwargs.get("show_alert")),
            url=kwargs.get("url"), cache_time=kwargs.get("cache_time"),
            inline_message_id=self.inline_message_id)
        self._answered = True
        return True

    answer_callback = answer

    async def edit(self, text=None, *args, **kwargs):
        buttons, spec = self._output_kwargs(kwargs)
        spec.setdefault("message_id", self.id or None)
        spec["inline_message_id"] = self.inline_message_id
        if text is None:
            spec["keep_text"] = True
            text = self.text
        self._collector.add("edit", text, self.chat_id, buttons, **spec)
        return self

    async def edit_rich(self, html=None, text=None, **kwargs):
        unit = self._units.get(getattr(self, "unit_id", None)) or {}
        form = unit.get("form") or {}
        for key in ("force_me", "always_allow", "allow_user",
                    "manual_security", "disable_security"):
            if key not in kwargs and form.get(key):
                kwargs[key] = form[key]
        html = _screen_payload(html, kwargs)
        if isinstance(text, Screen):
            text = _screen_payload(text, kwargs)
            html = html or text
        buttons, spec = self._output_kwargs(kwargs)
        rich = _rich_payload(html=html, text=text, kwargs=kwargs)
        spec["rich"] = rich
        spec.setdefault("message_id", self.id or None)
        spec["inline_message_id"] = self.inline_message_id
        self._collector.add(
            "edit_rich", rich.get("rich_html")
            or rich.get("rich_markdown") or text or "",
            self.chat_id, buttons, **spec)
        return self

    async def reply(self, text="", *args, **kwargs):
        buttons, spec = self._output_kwargs(kwargs)
        self._collector.add(
            "reply", text, self.chat_id, buttons, new_output=True, **spec)
        return self

    async def delete(self, *args, **kwargs):
        self._collector.add(
            "delete_form", "", self.chat_id,
            message_id=self.id or None,
            inline_message_id=self.inline_message_id)
        await _run_on_unload(
            getattr(self, "unit_id", None)
            or getattr(self, "form_id", None), self,
            getattr(self, "_on_unload", None))
        return True

    async def unload(self, *args, **kwargs):
        return await self.delete(*args, **kwargs)


# Elys/Hikka inline types (elys/inline/types.py): distinct classes,
# not one alias. InlineCall/BotInlineCall are callback calls
# (answer = toast), BotInlineMessage/BotMessage are bot-sent
# messages (answer = send), InlineQuery answers inline queries.
ElysReplyMarkup = list
ELYS_VERSION = (0, 1, 1)
import enum as _enum_mod
class BotUpdateType(str, _enum_mod.Enum):
    Message = "message"
    EditedMessage = "edited_message"
    ChannelPost = "channel_post"
    EditedChannelPost = "edited_channel_post"
    InlineQuery = "inline_query"
    CallbackQuery = "callback_query"
    ChosenInlineResult = "chosen_inline_result"
    ShippingQuery = "shipping_query"
    PreCheckoutQuery = "pre_checkout_query"
    Poll = "poll"
    PollAnswer = "poll_answer"
    MyChatMember = "my_chat_member"
    ChatMember = "chat_member"
    ChatJoinRequest = "chat_join_request"
    MessageReaction = "message_reaction"
    MessageReactionCount = "message_reaction_count"
    ChatBoost = "chat_boost"
    RemovedChatBoost = "removed_chat_boost"
BOT_UPDATE_TYPES = BotUpdateType


class InlineUnit:
    """Base of upstream inline mixins (Form/Gallery/List/Utils)."""


class InlineCall(InlineMessage):
    """Callback query call: answer(text, show_alert=) is the toast,
    edit() edits the form, .data is the callback data."""


class BotInlineMessage(InlineMessage):
    """Message sent by the inline bot in a chat (not via inline
    query): answer() sends a new message, edit() edits it."""

    async def answer(self, text="", *args, **kwargs):
        buttons = kwargs.get("buttons")
        if buttons is None:
            buttons = kwargs.get("reply_markup")
        self._collector.add("reply", text, self.chat_id, buttons,
                            new_output=True)
        return True

    async def answer_photo(self, photo, caption=None, **kwargs):
        buttons = kwargs.get("buttons") or kwargs.get("reply_markup")
        self._collector.add(
            "reply", caption or "", self.chat_id, buttons,
            new_output=True,
            file=_media_payload(photo, kwargs, "photo"),
            media=_media_payload(photo, kwargs, "photo"),
            media_kind="photo")
        return True


class BotMessage(BotInlineMessage):
    """Plain bot message proxy (elys BotMessage)."""


class BotInlineCall(BotInlineMessage):
    """Callback call on a bot-sent message: answer() is the toast."""

    async def answer(self, text="", *args, **kwargs):
        return await InlineMessage.answer(self, text, *args, **kwargs)


class InlineResults(list):
    """Inline query results container (builder.answer payload)."""


class InlineQuery(InlineMessage):
    """Inline query event: .query/.args text, .builder.article(),
    await .answer(results) / .e400()... error articles."""

    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        self.query = self.args or self.text or ""

    async def answer(self, results=None, cache_time=0, **kwargs):
        if results is None:
            results = kwargs.get("results") or []
        if isinstance(results, dict):
            results = [results]
        for article in results or []:
            if isinstance(article, dict):
                self._collector.add(
                    "inline", article.get("text")
                    or article.get("title") or "", self.chat_id,
                    article.get("buttons"),
                    form={"article": _jsonable(article),
                          "cache_time": cache_time})
        return True

    async def rich_article(self, title, html=None, **kwargs):
        article = self.builder.rich_article(
            title, html=html, text=kwargs.pop("markdown", None),
            description=kwargs.get("description"),
            buttons=kwargs.get("buttons"))
        return await self.answer([article])

    async def _error_article(self, code, title):
        return await self.answer([self.builder.article(
            title=title, text="<b>%s</b>" % title,
            description=str(code))])

    async def e400(self):
        return await self._error_article(400, "Bad request")

    async def e403(self):
        return await self._error_article(403, "Forbidden")

    async def e404(self):
        return await self._error_article(404, "Not found")

    async def e426(self):
        return await self._error_article(426, "Upgrade required")

    async def e500(self):
        return await self._error_article(500, "Internal error")


class _ArticleBuilder:
    def __init__(self, collector):
        self._collector = collector

    def article(self, title="", text="", description="", buttons=None,
                **kwargs):
        article = {"title": title, "text": text or title,
                   "description": description,
                   "buttons": buttons if buttons is not None
                   else kwargs.get("reply_markup"),
                   "url": kwargs.get("url"),
                   "thumb": _jsonable(kwargs.get("thumb")),
                   "parse_mode": _parse_mode_value(kwargs)}
        if any(k.startswith("rich") for k in kwargs):
            article["rich"] = _rich_payload(
                html=kwargs.get("rich_html") or kwargs.get("rich_text"),
                text=kwargs.get("rich_markdown"), kwargs=kwargs)
        return article

    def rich_article(self, title="", html=None, text=None,
                     description="", buttons=None, **kwargs):
        return {"title": title, "text": text or title,
                "description": description,
                "buttons": buttons if buttons is not None
                else kwargs.get("reply_markup"),
                "rich": _rich_payload(html=html, text=text, kwargs=kwargs)}

    def photo(self, *args, **kwargs):
        return {"title": kwargs.get("title", ""),
                "text": kwargs.get("text", ""),
                "media": _media_payload(
                    args[0] if args else kwargs.get("photo"), kwargs),
                "media_kind": "photo",
                "description": kwargs.get("description", ""),
                "buttons": kwargs.get("buttons")}

    def document(self, *args, **kwargs):
        result = self.photo(*args, **kwargs)
        result["media_kind"] = "document"
        return result

    def game(self, *args, **kwargs):
        return {"title": kwargs.get("title", ""),
                "text": kwargs.get("text", ""), "game": True,
                "description": kwargs.get("description", ""),
                "buttons": kwargs.get("buttons")}


_IMPORTED_LIBS = {}
_LIBRARIES = []
_IMPORT_LOCKS = {}


def _ssrf_check_url(url):
    """https-only fetch guard: no credentials, no localhost/private/
    loopback/link-local/reserved hosts (IP literal or DNS result).
    Raises ImportError; returns parsed URL. DNS is resolved here so
    redirects can be re-checked with the same function."""
    import ipaddress
    import socket
    parsed = urlparse(str(url))
    if parsed.scheme != "https" or not parsed.hostname:
        raise ImportError("import_lib requires an https URL: %s" % url)
    if parsed.username or parsed.password:
        raise ImportError("import_lib URL must not carry credentials")
    host = parsed.hostname.rstrip(".").lower()
    if host in ("localhost",) or host.endswith(
            (".localhost", ".local", ".internal", ".home", ".lan")):
        raise ImportError("import_lib refuses local host: %s" % host)

    def _check_ip(text):
        try:
            ip = ipaddress.ip_address(text)
        except ValueError:
            return False
        # 198.18.0.0/15 is benchmarking space, also the fake-IP
        # range proxy/VPN DNS returns for public names; blocking it
        # would break every import_lib behind such a VPN.
        if ip in ipaddress.ip_network("198.18.0.0/15"):
            return True
        if (ip.is_private or ip.is_loopback or ip.is_link_local
                or ip.is_multicast or ip.is_reserved
                or ip.is_unspecified):
            raise ImportError(
                "import_lib refuses non-public address: %s" % text)
        return True

    if _check_ip(host):
        return parsed
    if re.fullmatch(r"[0-9a-fx.]+", host) and any(
            c.isdigit() for c in host) and "." not in host.strip("0123456789"):
        # Decimal/hex encoded IP (2130706433, 0x7f000001): refuse
        # instead of letting the resolver reinterpret it.
        raise ImportError("import_lib refuses encoded IP host: %s" % host)
    try:
        infos = socket.getaddrinfo(host, 443, proto=socket.IPPROTO_TCP)
    except Exception:
        return parsed  # let the fetch itself report DNS failure
    for info in infos:
        _check_ip(info[4][0])
    return parsed


def _download_https(url, timeout=30, max_bytes=5 * 1024 * 1024):
    """GET https with SSRF re-check on every redirect and a size cap."""
    import urllib.request

    class _GuardedRedirect(urllib.request.HTTPRedirectHandler):
        def redirect_request(self, req, fp, code, msg, headers, newurl):
            _ssrf_check_url(newurl)
            return super().redirect_request(
                req, fp, code, msg, headers, newurl)

    _ssrf_check_url(url)
    opener = urllib.request.build_opener(_GuardedRedirect())
    request = urllib.request.Request(
        url, headers={"User-Agent": "RCUB/2.4.20"})
    with opener.open(request, timeout=timeout) as response:
        _ssrf_check_url(response.geturl())
        data = response.read(max_bytes + 1)
    if len(data) > max_bytes:
        raise ImportError("import_lib: library too large (>%s bytes)"
                          % max_bytes)
    return data.decode("utf-8")


async def _import_lib(url, name=None, suspend_on_error=False,
                      _did_requirements=False):
    """MCUB/Hikka import_lib: download a .py library over https
    (SSRF-guarded), exec it as heroku.libraries.<uuid5(url)> so
    relative imports (`from .. import loader`) resolve, and return
    an instantiated loader.Library subclass (internal_init + init
    called, config hydrated, registered in allmodules.libraries
    with version dedup). A plain module without a Library subclass
    is returned as a module (MCUB style). Cached by URL."""
    url = re.sub(
        r"(https://raw\.githubusercontent\.com/[^/]+/[^/]+)"
        r"/refs/heads/([^/]+)/", r"\1/\2/", str(url).strip())
    if url in _IMPORTED_LIBS:
        cached = _IMPORTED_LIBS[url]
        if suspend_on_error and isinstance(cached, types.ModuleType):
            raise SelfSuspend(
                "Required library is not available or is "
                "corrupted: %s" % url)
        return cached
    lock = _IMPORT_LOCKS.setdefault(url, asyncio.Lock())
    async with lock:
        if url in _IMPORTED_LIBS:
            return _IMPORTED_LIBS[url]
        try:
            return await _import_lib_locked(
                url, name, _did_requirements, suspend_on_error)
        except Exception as e:
            if suspend_on_error and not isinstance(e, SelfSuspend):
                raise SelfSuspend(
                    "Required library is not available or is "
                    "corrupted: %s" % url) from e
            raise


async def _import_lib_locked(url, name, _did_requirements,
                             suspend_on_error=False):
    # _download_https SSRF-checks (incl. DNS) in its thread; doing
    # it here too would block the event loop on getaddrinfo.
    code = await asyncio.to_thread(_download_https, url)
    for pkg_name in ("heroku", "heroku.libraries",
                     "hikka", "hikka.libraries"):
        pkg = sys.modules.get(pkg_name)
        if pkg is None:
            pkg = types.ModuleType(pkg_name)
            sys.modules[pkg_name] = pkg
        if not hasattr(pkg, "__path__"):
            pkg.__path__ = []
        pkg.__package__ = pkg_name
        if getattr(pkg, "__spec__", None) is None:
            pkg.__spec__ = importlib.util.spec_from_loader(
                pkg_name, loader=None, is_package=True)
    sys.modules["heroku"].libraries = sys.modules["heroku.libraries"]
    sys.modules["hikka"].libraries = sys.modules["hikka.libraries"]
    module_name = "heroku.libraries." + uuid.uuid5(
        uuid.NAMESPACE_URL, url).hex
    module = types.ModuleType(module_name)
    module.__file__ = url
    module.__package__ = "heroku.libraries"
    module.__spec__ = importlib.util.spec_from_loader(
        module_name, loader=None, origin=url)
    sys.modules[module_name] = module
    setattr(sys.modules["heroku.libraries"],
            module_name.rpartition(".")[2], module)
    try:
        exec(compile(code, url, "exec"), module.__dict__)
    except ImportError as e:
        sys.modules.pop(module_name, None)
        if _did_requirements:
            raise
        # Shared requires parser: framework names (pixelazer/
        # hikka/heroku/elys/ataraxia/hotaru) are filtered inside
        # _pip_install, commas/versions/comments handled there.
        requirements = _parse_requires_text(code)
        if requirements:
            installed = await asyncio.to_thread(
                _pip_install, requirements)
        else:
            installed = await asyncio.to_thread(
                _install_for_missing_import, e)
        if not installed:
            raise
        return await _import_lib_locked(url, name, True)
    except Exception:
        sys.modules.pop(module_name, None)
        raise
    library_cls = None
    invalid_cls = None
    for value in list(vars(module).values()):
        if inspect.isclass(value) and issubclass(value, Library) \
                and value is not Library \
                and getattr(value, "__module__", None) == module_name:
            if value.__name__.endswith("Lib"):
                library_cls = value
                break
            invalid_cls = invalid_cls or value
    if library_cls is None and invalid_cls is not None:
        sys.modules.pop(module_name, None)
        raise ImportError(
            "Invalid library. Classname %s does not end with 'Lib'"
            % invalid_cls.__name__)
    if library_cls is None:
        if suspend_on_error:
            sys.modules.pop(module_name, None)
            raise ImportError(
                "Invalid library. No Library subclass found")
        _IMPORTED_LIBS[url] = module
        _log("import_lib: %s (plain module) from %s"
             % (module_name, url))
        return module
    lib = library_cls()
    if not getattr(lib, "_rcub_setup", False):
        _BaseModule.__init__(lib)
    lib.source_url = url
    try:
        lib.internal_init()
    except Exception:
        sys.modules.pop(module_name, None)
        raise
    # Legacy Hikka library config: db[classname]["__config__"] +
    # env "ClassName.option" overrides, on top of sidecar config.
    config = lib.__dict__.get("_config")
    if isinstance(config, ModuleConfig):
        try:
            saved = _DB.get(type(lib).__name__, "__config__") or {}
            if isinstance(saved, str):
                try:
                    saved = json.loads(saved)
                except Exception:
                    saved = {}
            if not isinstance(saved, dict):
                saved = {}
            if saved:
                config.from_dict(saved)
            for option in list(config.keys()):
                if option in saved:
                    continue
                env_value = os.environ.get(
                    "%s.%s" % (type(lib).__name__, option))
                if env_value is not None:
                    config.set_no_raise(option, env_value)
            if not getattr(config, "_rcub_lib_persist", False):
                _prev_persist = config._persist
                _lib_cls_name = type(lib).__name__

                def _lib_persist(data, _prev=_prev_persist,
                                 _name=_lib_cls_name):
                    if _prev is not None:
                        _prev(data)
                    _DB.set(_name, "__config__", {
                        k: v for k, v in dict(data).items()
                        if not k.startswith("__mcub_config")})

                config._persist = _lib_persist
                config._rcub_lib_persist = True
        except Exception as e:
            _log("import_lib config hydrate failed: %s" % e)
    existing = next((item for item in _LIBRARIES
                     if getattr(item, "name", None) == lib.name), None)
    if existing is not None:
        old_version = getattr(existing, "version", None)
        new_version = getattr(lib, "version", None)
        if (not isinstance(old_version, tuple)
                and not isinstance(new_version, tuple)) or (
                isinstance(old_version, tuple)
                and isinstance(new_version, tuple)
                and old_version >= new_version):
            sys.modules.pop(module_name, None)
            _IMPORTED_LIBS[url] = existing
            return existing
    init = getattr(lib, "init", None)
    if callable(init):
        try:
            await _maybe_await(init())
        except Exception as e:
            sys.modules.pop(module_name, None)
            raise RuntimeError("Library init() failed") from e
    if existing is not None:
        on_update = getattr(existing, "on_lib_update", None)
        if callable(on_update):
            await _maybe_await(on_update(lib))
        _LIBRARIES[_LIBRARIES.index(existing)] = lib
        for _cached_url, _cached in list(_IMPORTED_LIBS.items()):
            if _cached is existing:
                _IMPORTED_LIBS[_cached_url] = lib
        for holder in list(_STATE.instances) + list(_LIBRARIES):
            for attr_name, value in list(vars(holder).items()):
                if value is existing:
                    setattr(holder, attr_name, lib)
    else:
        _LIBRARIES.append(lib)
    _IMPORTED_LIBS[url] = lib
    _log("import_lib: %s (%s) from %s"
         % (type(lib).__name__, lib.name, url))
    return lib


def _register_callback(handler, args=(), kwargs=None, data=None,
                       module_name="", ttl=900, allow_user=None,
                       allow_ttl=100, on_unload=None, form_id=None):
    token = "cb:" + uuid.uuid4().hex
    allow_all, allow_ids = _allow_spec(allow_user)
    _STATE.callbacks[token] = {
        "handler": handler,
        "args": tuple(args or ()),
        "kwargs": dict(kwargs or {}),
        "data": data,
        "module": module_name,
        "allow_all": allow_all,
        "allow_users": allow_ids,
        "allow_expires_at": time.time() + allow_ttl
        if allow_ids and allow_ttl else None,
        "expires_at": time.time() + ttl if ttl else None,
        "on_unload": on_unload, "form_id": form_id,
    }
    _persist_callback("callbacks", token, _STATE.callbacks[token],
                      handler)
    return token


def _callback_allows(entry, sender_id):
    if entry is None:
        return False
    if entry.get("allow_all"):
        return True
    if _STATE.owner_id and sender_id == _STATE.owner_id:
        return True
    if not _STATE.owner_id and not entry.get("allow_users"):
        return False  # fail-closed until owner is known
    expires = entry.get("allow_expires_at")
    if expires and expires < time.time():
        return False
    return sender_id in (entry.get("allow_users") or [])


def _tg_button_tag(text, type_, attrs, style=None):
    style_attr = ' style="%s"' % _html.escape(str(style), quote=True) \
        if style else ""
    attr_text = "".join(
        ' %s="%s"' % (key, _html.escape(str(value), quote=True))
        for key, value in attrs.items() if value is not None)
    return '<tg-button type="%s"%s%s>%s</tg-button>' % (
        type_, attr_text, style_attr,
        _html.escape(str(text), quote=True))


class _ButtonFactory:
    def __init__(self, owner=None):
        self._owner = owner

    @property
    def _module_name(self):
        return getattr(self._owner, "name", "") or ""

    def inline(self, text, handler=None, data=None, args=(), kwargs=None,
               ttl=900, style=None, icon=None, html_tag=False,
               allow_user=None, allow_ttl=100, **kw):
        if "callback" in kw and handler is None:
            handler = kw.pop("callback")
        allow_user = _resolve_allow_user(
            allow_user, kw.get("always_allow"),
            kw.get("disable_security"), kw.get("manual_security"),
            kw.get("force_me"))
        if allow_user == "owner":
            allow_ttl = 0
        token = None
        if callable(handler):
            token = _register_callback(
                handler, args, kwargs, data, self._module_name, ttl,
                allow_user=allow_user, allow_ttl=allow_ttl,
                on_unload=kw.get("on_unload"))
        elif handler is not None:
            token = str(handler)
        elif data is not None:
            token = data.decode() if isinstance(data, (bytes, bytearray)) \
                else str(data)
        if html_tag:
            return _tg_button_tag(
                text, "callback_data", {"data": token or ""},
                _button_style(style))
        return {"text": str(text), "kind": "callback", "data": token,
                "style": _button_style(style), "icon": icon}

    callback = inline
    callback_button = inline

    def url(self, text, url, style=None, icon=None, html_tag=False, **kw):
        if html_tag:
            return _tg_button_tag(text, "url", {"url": url},
                                  _button_style(style))
        return {"text": str(text), "kind": "url", "url": str(url),
                "style": _button_style(style), "icon": icon}

    def switch_inline(self, text, query="", same_peer=True, style=None,
                      icon=None, html_tag=False, **kw):
        if html_tag:
            type_ = "switch_inline_query_current_chat" if same_peer \
                else "switch_inline_query"
            return _tg_button_tag(text, type_, {"query": query},
                                  _button_style(style))
        return {"text": str(text), "kind": "switch",
                "switch_inline": str(query or ""),
                "same_peer": bool(same_peer),
                "style": _button_style(style), "icon": icon}

    switch = switch_inline

    def text(self, text, resize=True, selective=False, style=None,
             icon=None, **kw):
        return {"text": str(text), "kind": "text", "resize": resize,
                "selective": selective, "style": _button_style(style),
                "icon": icon}

    def copy(self, text="Copy", copy_text=None, style=None, icon=None,
             html_tag=False, **kw):
        if copy_text is None:
            copy_text = text
        if html_tag:
            return _tg_button_tag(text, "copy_text", {"text": copy_text},
                                  _button_style(style))
        return {"text": str(text), "kind": "copy",
                "copy_text": str(copy_text),
                "style": _button_style(style), "icon": icon}

    def game(self, text="Play Game", game=None, style=None, icon=None,
             **kw):
        return {"text": str(text), "kind": "game", "game": True,
                "style": _button_style(style), "icon": icon}

    def request_phone(self, text="Share phone", request_title=None,
                      style=None, icon=None, **kw):
        return {"text": str(text), "kind": "request_phone",
                "request_title": request_title,
                "style": _button_style(style), "icon": icon}

    def request_location(self, text="Share location", request_title=None,
                         live_period=None, style=None, icon=None, **kw):
        return {"text": str(text), "kind": "request_location",
                "request_title": request_title,
                "live_period": live_period,
                "style": _button_style(style), "icon": icon}

    def request_poll(self, text="Create Poll", request_title=None,
                     quiz=False, style=None, icon=None, **kw):
        return {"text": str(text), "kind": "request_poll",
                "request_title": request_title, "quiz": bool(quiz),
                "style": _button_style(style), "icon": icon}

    def unknown(self, data=None, text="Button", style=None, icon=None,
                **kw):
        if isinstance(data, str) and text == "Button" and kw.get("label"):
            text = kw["label"]
        return {"text": str(text), "kind": "disabled",
                "style": _button_style(style), "icon": icon}

    def auth(self, text, url=None, style=None, icon=None, **kw):
        return {"text": str(text), "kind": "auth", "url": url,
                "style": _button_style(style), "icon": icon}

    def buy(self, text="Buy", style=None, icon=None, **kw):
        return {"text": str(text), "kind": "buy",
                "style": _button_style(style), "icon": icon}

    def web_app(self, text, url, style=None, icon=None, **kw):
        return {"text": str(text), "kind": "web_app",
                "web_app_url": str(url), "url": str(url),
                "style": _button_style(style), "icon": icon}

    def input(self, text, handler=None, placeholder="", ttl=900,
              allow_user=None, allow_ttl=100, article=None, data=None,
              style=None, icon=None, **kw):
        """Switch-inline input: user types, handler(event, typed, data)
        runs when the offered result is chosen (see _handle_chosen)."""
        if not callable(handler):
            raise TypeError("Button.input handler must be callable")
        allow_user = _resolve_allow_user(
            allow_user, kw.get("always_allow"),
            kw.get("disable_security"), kw.get("manual_security"),
            kw.get("force_me"))
        temp_id = _register_input_temp(
            handler, ttl=ttl, allow_user=allow_user, allow_ttl=allow_ttl,
            article=article, data=data, module_name=self._module_name,
            on_unload=kw.get("on_unload"))
        query = "%s %s" % (temp_id, placeholder or "")
        return {"text": str(text), "kind": "switch",
                "switch_inline": query, "same_peer": True,
                "style": _button_style(style), "icon": icon}

    def close(self, event=None, text=None, handler=None, icon=None,
              style=None, allow_user=None, allow_ttl=100, **kw):
        """close(event, text=None, handler=None); the legacy
        close("Label") / close(handler=...) shapes still work."""
        if isinstance(event, str) and text is None:
            text, event = event, None
        if callable(event) and handler is None:
            handler, event = event, None
        label = text or kw.get("label") or "🙈 Close"
        if allow_user is None and event is not None:
            allow_user = getattr(event, "sender_id", None) or None
        return self.inline(
            label, handler or _close_form_handler, icon=icon, style=style,
            allow_user=allow_user, allow_ttl=allow_ttl, **kw)

    def with_icon(self, btn, icon):
        if isinstance(btn, dict):
            btn = dict(btn)
            btn["icon"] = icon
            return btn
        return btn

    def style(self, btn, style):
        if isinstance(btn, dict):
            btn = dict(btn)
            btn["style"] = _button_style(style)
            return btn
        return btn

    @property
    def rich(self):
        return _RichButtonFactory(self._owner)


class _RichButtonFactory:
    """Button.rich: page-button specs with original validation."""

    _STYLES = frozenset({"primary", "danger", "success", "link"})
    _ALIGNMENTS = frozenset({"left", "center", "right"})

    def __init__(self, owner=None):
        self._owner = owner
        self._plain = _ButtonFactory(owner)

    def _check(self, text, style, icon=None):
        if not isinstance(text, str) or not text:
            raise ValueError("rich button text must be a non-empty string")
        if icon is not None:
            raise ValueError("rich page buttons do not support icon")
        if style is not None and str(style).lower() not in self._STYLES:
            raise ValueError("rich button style must be one of %s"
                             % sorted(self._STYLES))
        return str(style).lower() if style else None

    def inline(self, text, handler=None, args=(), kwargs=None, ttl=900,
               allow_user=None, allow_ttl=100, data=None, icon=None,
               style=None, html_tag=False, **kw):
        style = self._check(text, style, icon)
        if not callable(handler):
            raise TypeError("handler must be callable")
        allow_user = _resolve_allow_user(
            allow_user, kw.get("always_allow"),
            kw.get("disable_security"), kw.get("manual_security"),
            kw.get("force_me"))
        if allow_user == "owner":
            allow_ttl = 0
        token = _register_callback(
            handler, args, kwargs, data,
            getattr(self._owner, "name", "") or "", ttl,
            allow_user=allow_user, allow_ttl=allow_ttl,
            on_unload=kw.get("on_unload"))
        if html_tag:
            return _tg_button_tag(text, "callback_data",
                                  {"data": token}, style)
        return {"text": text, "kind": "callback", "data": token,
                "style": style, "rich": True}

    callback = inline

    def _page(self, text, kind, style, html_tag, **fields):
        style = self._check(text, style)
        if html_tag:
            type_map = {"url": "url", "disabled": "disabled",
                        "copy": "copy_text", "game": "game",
                        "switch": "switch_inline_query_current_chat"
                        if fields.get("same_peer", True)
                        else "switch_inline_query"}
            attrs = {}
            if kind == "url":
                attrs["url"] = fields.get("url")
            elif kind == "copy":
                attrs["text"] = fields.get("copy_text")
            elif kind == "switch":
                attrs["query"] = fields.get("switch_inline")
            return _tg_button_tag(text, type_map.get(kind, kind),
                                  attrs, style)
        spec = {"text": text, "kind": kind, "style": style, "rich": True}
        spec.update(fields)
        return spec

    def url(self, text, url, style=None, html_tag=False, **kw):
        if not str(url).startswith(("https://", "tg://")):
            raise ValueError("rich url button needs https:// or tg:// url")
        return self._page(text, "url", style, html_tag, url=str(url))

    def text(self, text, resize=True, selective=False, style=None,
             html_tag=False, **kw):
        if resize is not True or selective is not False:
            raise ValueError(
                "rich text buttons are display-only; use normal "
                "buttons= for resize/selective")
        return self._page(text, "disabled", style, html_tag)

    def switch(self, text, query="", same_peer=True, style=None,
               html_tag=False, **kw):
        return self._page(text, "switch", style, html_tag,
                          switch_inline=str(query or ""),
                          same_peer=bool(same_peer))

    switch_inline = switch

    def copy(self, text="Copy", copy_text=None, style=None,
             html_tag=False, **kw):
        return self._page(
            text, "copy", style, html_tag,
            copy_text=str(text if copy_text is None else copy_text))

    def game(self, text="Play Game", style=None, html_tag=False, **kw):
        return self._page(text, "game", style, html_tag, game=True)

    def unknown(self, text="Unsupported", style=None, html_tag=False,
                **kw):
        return self._page(text, "disabled", style, html_tag)

    def input(self, text, handler=None, placeholder="", ttl=900,
              allow_user=None, allow_ttl=100, article=None, data=None,
              style=None, html_tag=False, **kw):
        button = self._plain.input(
            text, handler, placeholder=placeholder, ttl=ttl,
            allow_user=allow_user, allow_ttl=allow_ttl, article=article,
            data=data, style=style, **kw)
        return self.switch(text, button["switch_inline"], same_peer=True,
                           style=style, html_tag=html_tag)

    def close(self, event=None, text=None, handler=None, style=None,
              allow_user=None, allow_ttl=100, html_tag=False, **kw):
        if isinstance(event, str) and text is None:
            text, event = event, None
        if allow_user is None and event is not None:
            allow_user = getattr(event, "sender_id", None) or None
        return self.inline(
            text or "🙈 Close", handler or _close_form_handler,
            style=style, allow_user=allow_user, allow_ttl=allow_ttl,
            html_tag=html_tag, **kw)

    def row(self, *buttons, align="center"):
        if align not in self._ALIGNMENTS:
            raise ValueError(
                "rich button row align must be left, center or right")
        if not buttons:
            raise ValueError("rich button row cannot be empty")
        if len(buttons) > 8:
            raise ValueError("rich button rows support at most 8 buttons")
        return {"__rich_row__": True, "align": align,
                "buttons": list(buttons)}

    def request_phone(self, *args, **kwargs):
        raise NotImplementedError(
            "Rich PageButtons cannot request phone; use normal "
            "buttons=[self.Button.request_phone(...)]")

    def request_location(self, *args, **kwargs):
        raise NotImplementedError(
            "Rich PageButtons cannot request location; use normal "
            "buttons=[self.Button.request_location(...)]")

    def request_poll(self, *args, **kwargs):
        raise NotImplementedError(
            "Rich PageButtons cannot request polls; use normal "
            "buttons=[self.Button.request_poll(...)]")

    def with_icon(self, *args, **kwargs):
        raise NotImplementedError("Rich PageButtons do not support icons")

    def style(self, button, style):
        style = self._check(
            button.get("text") if isinstance(button, dict) else "x", style)
        if isinstance(button, dict):
            button = dict(button)
            button["style"] = style
            return button
        return button


class _RichBlock:
    """One incoming pageBlock*/richText* node: fields as attributes,
    nested dicts as _RichBlock, ``__tl_type__`` is the TL constructor."""

    def __init__(self, data):
        data = data if isinstance(data, dict) else {}
        fields = data.get("fields") if isinstance(
            data.get("fields"), dict) else data
        self.__tl_type__ = (data.get("__stub__") or data.get("__type__")
                            or data.get("type") or "PageBlockUnsupported")
        self._data = data
        for key, value in fields.items():
            if key in ("__stub__", "__type__", "type", "fields",
                       "args", "kwargs", "module"):
                continue
            setattr(self, key, _rich_node(value))

    def plain_text(self):
        return _rich_plain_text(self._data)

    def to_dict(self):
        """Telethon TLObject.to_dict form: {"_": "PageBlockPhoto",
        "photo_id": ...} recursively (modules walk it for refs)."""
        def convert(value):
            if isinstance(value, _RichBlock):
                return value.to_dict()
            if isinstance(value, dict):
                fields = value.get("fields") if isinstance(
                    value.get("fields"), dict) else value
                name = value.get("__stub__") or value.get("__type__") \
                    or value.get("type")
                out = {"_": name} if name else {}
                for k, v in fields.items():
                    if k not in ("__stub__", "__type__", "type",
                                 "fields", "args", "kwargs", "module"):
                        out[k] = convert(v)
                return out
            if isinstance(value, list):
                return [convert(v) for v in value]
            return value
        return convert(self._data)

    def __repr__(self):
        return "%s(%s)" % (self.__tl_type__,
                           ", ".join(sorted(vars(self))))


def _rich_node(value):
    if isinstance(value, dict):
        if value.get("__stub__") or value.get("__type__") \
                or str(value.get("type", "")).startswith(
                    ("PageBlock", "Text", "Page", "InputRich")):
            return _RichBlock(value)
        return types.SimpleNamespace(
            **{k: _rich_node(v) for k, v in value.items()})
    if isinstance(value, list):
        return [_rich_node(v) for v in value]
    return value


def _rich_plain_text(value):
    if value is None:
        return ""
    if isinstance(value, str):
        return value
    if isinstance(value, _RichBlock):
        return value.plain_text()
    if isinstance(value, list):
        return "".join(_rich_plain_text(v) for v in value)
    if isinstance(value, dict):
        fields = value.get("fields") if isinstance(
            value.get("fields"), dict) else value
        parts = []
        for key in ("text", "texts", "blocks", "items", "caption",
                    "title", "source", "alt", "author"):
            if key in fields:
                parts.append(_rich_plain_text(fields[key]))
        return "".join(parts)
    return str(getattr(value, "text", "") or "")


class _RichMessage:
    """Incoming rich_message: .blocks (list of _RichBlock), .photos/
    .documents/.users, .rtl/.noautolink, .html when the sender gave
    raw HTML, .present when Rust only flagged existence."""

    def __init__(self, data=None):
        self.present = data is not None and data is not False
        self.html = None
        self.markdown = None
        self.blocks = []
        self.photos = []
        self.documents = []
        self.users = []
        self.rtl = False
        self.noautolink = False
        self._data = data
        if isinstance(data, str):
            self.html = data
        elif isinstance(data, list):
            self.blocks = [_RichBlock(b) if isinstance(b, dict) else b
                           for b in data]
        elif isinstance(data, dict):
            fields = data.get("fields") if isinstance(
                data.get("fields"), dict) else data
            self.html = fields.get("html") or fields.get("rich_html")
            self.markdown = fields.get("markdown") \
                or fields.get("rich_markdown")
            self.blocks = [_RichBlock(b) if isinstance(b, dict) else b
                           for b in (fields.get("blocks") or [])]
            self.photos = [
                Photo(v, "photo") if isinstance(v, dict) else v
                for v in (fields.get("photos") or [])]
            self.documents = [
                Document(v, v.get("kind") or "document")
                if isinstance(v, dict) else v
                for v in (fields.get("documents") or [])]
            self.users = fields.get("users") or []
            self.rtl = bool(fields.get("rtl"))
            self.noautolink = bool(fields.get("noautolink"))

    def plain_text(self):
        if self.blocks:
            return "\n".join(b.plain_text() for b in self.blocks
                             if isinstance(b, _RichBlock))
        return _strip_html(self.html or self.markdown or "")

    def to_dict(self):
        return _serialize_rich_message(self)

    def __bool__(self):
        return self.present


def _rich_from_value(value):
    if value is None or value is False:
        return None
    if isinstance(value, _RichMessage):
        return value
    return _RichMessage(value)


class _RichPrebuilt:
    """richparser.html_to_input_rich_message result: raw HTML plus a
    mutable .blocks list modules may insert PageBlockPhoto/Document
    into (man/evaluator banner pattern). Serializes with both, so
    Rust renders the HTML and can place the extra blocks."""

    def __init__(self, html=None, markdown=None, blocks=None,
                 photos=None, documents=None, users=None, rtl=False,
                 noautolink=False, files=None):
        self.html = html
        self.markdown = markdown
        self.blocks = list(blocks or [])
        self.photos = list(photos or [])
        self.documents = list(documents or [])
        self.users = list(users or [])
        self.rtl = bool(rtl)
        self.noautolink = bool(noautolink)
        self.files = list(files or [])


def _serialize_rich_node(value):
    if isinstance(value, _RichBlock):
        return _serialize_rich_node(value._data)
    if isinstance(value, _RichMessage):
        return _serialize_rich_message(value)
    if isinstance(value, _RichPrebuilt):
        return _serialize_rich_message(value)
    if isinstance(value, dict):
        if isinstance(value.get("fields"), dict) and (
                value.get("__stub__") or value.get("__type__")):
            return {"__stub__": value.get("__stub__")
                    or value.get("__type__"),
                    "fields": {str(k): _serialize_rich_node(v)
                               for k, v in value["fields"].items()}}
        return {str(k): _serialize_rich_node(v)
                for k, v in value.items()}
    if isinstance(value, (list, tuple)):
        return [_serialize_rich_node(v) for v in value]
    cls_name = type(value).__name__
    if cls_name in _TL_TYPE_FIELDS or cls_name.startswith(
            ("PageBlock", "Page", "Text", "InputRich", "Rich")):
        # Compact complete form: named fields only, recursively.
        fields = _tl_fields_for(cls_name) \
            or getattr(type(value), "_fields", ()) or ()
        args = getattr(value, "_args", ()) or ()
        kwargs = getattr(value, "_kwargs", {}) or {}
        own = vars(value)
        out = {}
        for index, field in enumerate(fields):
            if field in kwargs:
                out[field] = _serialize_rich_node(kwargs[field])
            elif index < len(args):
                out[field] = _serialize_rich_node(args[index])
            elif field in own and own[field] is not None:
                out[field] = _serialize_rich_node(own[field])
            elif "_args" not in own \
                    and getattr(value, field, None) is not None:
                out[field] = _serialize_rich_node(
                    getattr(value, field))
        for key, item in kwargs.items():
            if key not in out:
                out[key] = _serialize_rich_node(item)
        if not fields and not out:
            for key, item in own.items():
                if not key.startswith("_") and key not in ("id", "text"):
                    out[key] = _serialize_rich_node(item)
        return {"__stub__": cls_name, "fields": out}
    return _raw_value(value)


def _serialize_rich_message(value):
    """rich_message= value -> full JSON for Rust.

    Prebuilt TL objects become {"__stub__": "InputRichMessage",
    "fields": {"blocks": [{"__stub__": "PageBlockParagraph",
    "fields": {"text": {"__stub__": "TextPlain",
    "fields": {"text": "..."}}}}, ...], "photos": [...],
    "documents": [...], "users": [...], "rtl": false,
    "noautolink": false}, "args": [...], "kwargs": {...}} — every
    nested block/text/caption/cell named by the TL field tables.
    HTML/markdown variants keep {"html"|"markdown", "files", ...}.
    A bare block list becomes {"blocks": [...]}."""
    if value is None:
        return None
    if isinstance(value, (str,)):
        return value
    if isinstance(value, _RichPrebuilt):
        out = {"__stub__": "InputRichMessage",
               "fields": {
                   "rtl": value.rtl, "noautolink": value.noautolink,
                   "blocks": [_serialize_rich_node(b)
                              for b in value.blocks],
                   "photos": _serialize_rich_node(value.photos),
                   "documents": _serialize_rich_node(value.documents),
                   "users": _serialize_rich_node(value.users)}}
        if value.html:
            out["html"] = value.html
            out["fields"]["html"] = value.html
        if value.markdown:
            out["markdown"] = value.markdown
            out["fields"]["markdown"] = value.markdown
        if value.files:
            out["files"] = _serialize_rich_node(value.files)
        return out
    if isinstance(value, _RichMessage):
        if value.html and not value.blocks:
            return {"html": value.html, "rtl": value.rtl,
                    "noautolink": value.noautolink}
        if value.markdown and not value.blocks:
            return {"markdown": value.markdown, "rtl": value.rtl,
                    "noautolink": value.noautolink}
        return {"__stub__": "InputRichMessage",
                "fields": {
                    "rtl": value.rtl, "noautolink": value.noautolink,
                    "blocks": [_serialize_rich_node(b)
                               for b in value.blocks],
                    "photos": _serialize_rich_node(value.photos),
                    "documents": _serialize_rich_node(value.documents),
                    "users": _serialize_rich_node(value.users)}}
    if isinstance(value, (list, tuple)):
        return {"__stub__": "InputRichMessage",
                "fields": {"blocks": [_serialize_rich_node(b)
                                      for b in value]}}
    if isinstance(value, dict):
        return _serialize_rich_node(value)
    return _raw_value(value)


def _validate_rich_blocks(value, for_inline=False):
    """Original inline rule: no PageBlockThinking/Unsupported in
    prebuilt blocks for inline forms (recursive)."""
    if not for_inline:
        return
    seen = []

    def visit(node):
        if isinstance(node, dict):
            name = node.get("__stub__") or node.get("__type__") \
                or node.get("type")
            if name:
                seen.append(str(name))
            for item in node.values():
                visit(item)
        elif isinstance(node, (list, tuple)):
            for item in node:
                visit(item)
        elif node is not None:
            seen.append(type(node).__name__)
            for attr in ("blocks", "items", "cover"):
                visit(getattr(node, attr, None))

    visit(value)
    for name in seen:
        if name in ("PageBlockThinking", "PageBlockUnsupported"):
            raise ValueError(
                "%s is not allowed in inline rich_message" % name)


_RICH_TEXT_TAGS = {
    "TextBold": "b", "TextItalic": "i", "TextUnderline": "u",
    "TextStrike": "s", "TextFixed": "code", "TextSpoiler": "tg-spoiler",
    "TextMarked": "mark", "TextSubscript": "sub",
    "TextSuperscript": "sup",
}
_RICH_BLOCK_TAGS = {
    "PageBlockTitle": "h1", "PageBlockSubtitle": "h2",
    "PageBlockHeader": "h2", "PageBlockSubheader": "h3",
    "PageBlockHeading1": "h1", "PageBlockHeading2": "h2",
    "PageBlockHeading3": "h3", "PageBlockHeading4": "h4",
    "PageBlockHeading5": "h5", "PageBlockHeading6": "h6",
    "PageBlockParagraph": "p", "PageBlockFooter": "footer",
    "PageBlockKicker": "p",
}


def _rich_text_to_html(value):
    if value is None:
        return ""
    if isinstance(value, str):
        return _escape_html(value)
    if isinstance(value, list):
        return "".join(_rich_text_to_html(v) for v in value)
    if isinstance(value, _RichBlock):
        value = value._data
    if not isinstance(value, dict):
        return _escape_html(getattr(value, "text", "") or "")
    name = value.get("__stub__") or value.get("__type__") \
        or value.get("type") or ""
    fields = value.get("fields") if isinstance(
        value.get("fields"), dict) else value
    inner = _rich_text_to_html(fields.get("text")) \
        if "text" in fields else ""
    if name == "TextEmpty":
        return ""
    if name == "TextPlain":
        return _escape_html(fields.get("text") or "")
    if name == "TextConcat":
        return "".join(_rich_text_to_html(t)
                       for t in (fields.get("texts") or []))
    if name in _RICH_TEXT_TAGS:
        tag = _RICH_TEXT_TAGS[name]
        return "<%s>%s</%s>" % (tag, inner, tag)
    if name == "TextUrl":
        return '<a href="%s">%s</a>' % (
            _html.escape(str(fields.get("url") or ""), quote=True),
            inner)
    if name == "TextEmail":
        return '<a href="mailto:%s">%s</a>' % (
            _html.escape(str(fields.get("email") or ""), quote=True),
            inner)
    if name == "TextPhone":
        return '<a href="tel:%s">%s</a>' % (
            _html.escape(str(fields.get("phone") or ""), quote=True),
            inner)
    if name == "TextMentionName":
        return '<a href="tg://user?id=%s">%s</a>' % (
            fields.get("user_id") or 0, inner)
    if name == "TextCustomEmoji":
        return '<tg-emoji emoji-id="%s">%s</tg-emoji>' % (
            fields.get("document_id") or 0,
            _escape_html(fields.get("alt") or ""))
    if name == "TextMath":
        return "<code>%s</code>" % _escape_html(
            fields.get("source") or "")
    if name == "TextImage":
        return '<a href="tg://document?id=%s"></a>' % (
            fields.get("document_id") or 0)
    if name == "TextButton":
        return _page_button_tag(fields, inner)
    return inner


def _stub_name_fields(value):
    if isinstance(value, _RichBlock):
        value = value._data
    if not isinstance(value, dict):
        return "", {}
    name = value.get("__stub__") or value.get("__type__") \
        or value.get("type") or ""
    fields = value.get("fields") if isinstance(
        value.get("fields"), dict) else value
    return name, fields


def _rich_style_name(style):
    name, fields = _stub_name_fields(style)
    if isinstance(style, str):
        return style
    for key in ("primary", "danger", "success", "link"):
        if fields.get(key):
            return key
    return None


def _page_button_tag(fields, inner_html=None):
    """Prebuilt TextButton/PageButton fields -> <tg-button> tag."""
    if inner_html is None:
        inner_html = _rich_text_to_html(fields.get("text"))
    type_name, type_fields = _stub_name_fields(fields.get("type"))
    style = _rich_style_name(fields.get("style"))
    style_attr = ' style="%s"' % style if style else ""
    def tag(type_, attrs):
        attr_text = "".join(
            ' %s="%s"' % (k, _html.escape(str(v), quote=True))
            for k, v in attrs.items() if v is not None)
        return '<tg-button type="%s"%s%s>%s</tg-button>' % (
            type_, attr_text, style_attr, inner_html)
    if "Callback" in type_name:
        data = type_fields.get("data") or ""
        if isinstance(data, (bytes, bytearray)):
            data = bytes(data).decode("utf-8", "replace")
        return tag("callback_data", {"data": data})
    if "Url" in type_name and "Auth" not in type_name:
        return tag("url", {"url": type_fields.get("url") or ""})
    if "WebView" in type_name:
        return tag("web_app", {"url": type_fields.get("url") or ""})
    if "SwitchInline" in type_name:
        return tag(
            "switch_inline_query_current_chat"
            if type_fields.get("same_peer")
            else "switch_inline_query",
            {"query": type_fields.get("query") or ""})
    if "Copy" in type_name:
        return tag("copy_text",
                   {"text": type_fields.get("copy_text") or ""})
    if "Game" in type_name:
        return tag("game", {})
    return tag("disabled", {})


def _rich_block_to_html(block):
    if isinstance(block, _RichBlock):
        block = block._data
    if not isinstance(block, dict):
        return ""
    name = block.get("__stub__") or block.get("__type__") \
        or block.get("type") or ""
    fields = block.get("fields") if isinstance(
        block.get("fields"), dict) else block
    text_html = _rich_text_to_html(fields.get("text"))
    caption = fields.get("caption")
    caption_html = ""
    if isinstance(caption, dict):
        cap_fields = caption.get("fields") if isinstance(
            caption.get("fields"), dict) else caption
        caption_html = _rich_text_to_html(cap_fields.get("text"))
    if name in _RICH_BLOCK_TAGS:
        tag = _RICH_BLOCK_TAGS[name]
        return "<%s>%s</%s>" % (tag, text_html, tag)
    if name == "PageBlockPreformatted":
        return "<pre>%s</pre>" % text_html
    if name == "PageBlockDivider":
        return "<hr>"
    if name in ("PageBlockBlockquote", "PageBlockPullquote"):
        return "<blockquote>%s</blockquote>" % text_html
    if name == "PageBlockBlockquoteBlocks":
        inner = "".join(_rich_block_to_html(b)
                        for b in (fields.get("blocks") or []))
        return "<blockquote%s>%s</blockquote>" % (
            " expandable" if fields.get("collapsed") else "", inner)
    if name in ("PageBlockList", "PageBlockOrderedList"):
        tag = "ol" if name == "PageBlockOrderedList" else "ul"
        items = []
        for item in fields.get("items") or []:
            if isinstance(item, dict):
                item_fields = item.get("fields") if isinstance(
                    item.get("fields"), dict) else item
                if item_fields.get("blocks"):
                    items.append("<li>%s</li>" % "".join(
                        _rich_block_to_html(b)
                        for b in item_fields["blocks"]))
                else:
                    items.append("<li>%s</li>" % _rich_text_to_html(
                        item_fields.get("text")))
        return "<%s>%s</%s>" % (tag, "".join(items), tag)
    if name == "PageBlockDetails":
        inner = "".join(_rich_block_to_html(b)
                        for b in (fields.get("blocks") or []))
        return "<details%s><summary>%s</summary>%s</details>" % (
            " open" if fields.get("open") else "",
            _rich_text_to_html(fields.get("title")), inner)
    if name == "PageBlockTable":
        rows = []
        for row in fields.get("rows") or []:
            row_fields = row.get("fields") if isinstance(
                row, dict) and isinstance(row.get("fields"), dict) \
                else row if isinstance(row, dict) else {}
            cells = []
            for cell in row_fields.get("cells") or []:
                cell_fields = cell.get("fields") if isinstance(
                    cell, dict) and isinstance(
                        cell.get("fields"), dict) \
                    else cell if isinstance(cell, dict) else {}
                tag = "th" if cell_fields.get("header") else "td"
                cells.append("<%s>%s</%s>" % (
                    tag, _rich_text_to_html(cell_fields.get("text")),
                    tag))
            rows.append("<tr>%s</tr>" % "".join(cells))
        title = _rich_text_to_html(fields.get("title"))
        return "%s<table>%s</table>" % (
            "<p>%s</p>" % title if title else "", "".join(rows))
    if name in ("PageBlockPhoto", "PageBlockVideo", "PageBlockAudio",
                "PageBlockDocument"):
        kind = name[len("PageBlock"):].lower()
        media_id = fields.get(kind + "_id") or fields.get("photo_id") \
            or fields.get("document_id") or 0
        return '<a href="tg://%s?id=%s">%s</a>' % (
            kind, media_id, caption_html)
    if name in ("PageBlockCollage", "PageBlockSlideshow",
                "PageBlockCover"):
        inner = "".join(_rich_block_to_html(b) for b in
                        (fields.get("items")
                         or [fields.get("cover")]))
        return inner + caption_html
    if name == "PageBlockMath":
        return "<pre>%s</pre>" % _escape_html(
            fields.get("source") or "")
    if name == "PageBlockAnchor":
        return '<a name="%s"></a>' % _html.escape(
            str(fields.get("name") or ""), quote=True)
    if name == "PageBlockAuthorDate":
        return "<p>%s</p>" % _rich_text_to_html(fields.get("author"))
    if name == "PageBlockButtonRow":
        align = fields.get("align") or "center"
        if align not in ("left", "center", "right"):
            align = "center"
        buttons = []
        for btn in fields.get("buttons") or []:
            _name, btn_fields = _stub_name_fields(btn)
            buttons.append(_page_button_tag(btn_fields))
        if not buttons:
            return ""
        return '<tg-button-row align="%s">%s</tg-button-row>' % (
            align, "".join(buttons))
    return text_html


def rich_message_to_html(rich_message):
    """telethon.extensions.html.rich_message_to_html equivalent."""
    message = _rich_from_value(rich_message)
    if message is None:
        return ""
    if message.html:
        return message.html
    return "\n".join(_rich_block_to_html(b) for b in message.blocks)


def message_to_html(message):
    rich = getattr(message, "rich_message", None)
    if rich:
        return rich_message_to_html(rich)
    return getattr(message, "html_text", None) \
        or _to_html(getattr(message, "text", "") or "")


def _html_to_input_rich_message(html=None, photos=None, documents=None,
                                users=None, rtl=False, noautolink=False,
                                **kwargs):
    return _RichPrebuilt(
        html=html, photos=photos, documents=documents, users=users,
        rtl=rtl or kwargs.get("rich_rtl"),
        noautolink=noautolink or kwargs.get("rich_noautolink"),
        files=kwargs.get("files"))


def _parse_rich_html(html):
    return [_RichBlock({
        "__stub__": "PageBlockParagraph",
        "fields": {"text": {"__stub__": "TextPlain",
                            "fields": {"text": _strip_html(html or "")}}}})]


def _rich_payload(html=None, text=None, kwargs=None, for_inline=False):
    kwargs = kwargs or {}
    raw_rich = kwargs.get("rich_message")
    _validate_rich_blocks(raw_rich, for_inline=for_inline)
    rich_message = _serialize_rich_message(raw_rich) \
        if raw_rich is not None else None
    files = kwargs.get("files") or kwargs.get("rich_media")
    rich_html = html or kwargs.get("rich_html") \
        or kwargs.get("rich_text")
    rich_html = _screen_payload(rich_html, kwargs)
    if isinstance(text, Screen):
        text = _screen_payload(text, kwargs)
        rich_html = rich_html or text
    rich_markdown = kwargs.get("rich_markdown") \
        or kwargs.get("markdown_text") \
        or (text if kwargs.get("rich_parse_mode") == "markdown"
            or kwargs.get("markdown") else None)
    if isinstance(rich_message, dict):
        # Prebuilt HTML/markdown variants: surface them at top level
        # too, so Rust renders even without decoding the stub.
        rich_html = rich_html or rich_message.get("html") \
            or (rich_message.get("fields") or {}).get("html")
        rich_markdown = rich_markdown or rich_message.get("markdown") \
            or (rich_message.get("fields") or {}).get("markdown")
    blocks = []
    if isinstance(rich_message, dict):
        blocks = (rich_message.get("fields") or {}).get("blocks") \
            or rich_message.get("blocks") or []
    rich_buttons = _normalize_buttons(kwargs.get("rich_buttons"))
    if rich_buttons:
        if not rich_html:
            raise ValueError(
                "rich_buttons require HTML rich_text, not rich_message")
        rich_html = rich_html + "\n" + _rich_buttons_html(rich_buttons)
    files_payload = _rich_files_payload(files)
    if isinstance(rich_message, dict):
        fields = rich_message.get("fields") or {}
        for kind, key in (("photo", "photos"), ("document", "documents")):
            for item in fields.get(key) or []:
                _name, item_fields = _stub_name_fields(item)
                media_id = item_fields.get("id")
                if media_id:
                    files_payload.append({
                        "ref": str(media_id),
                        "media_kind": kind,
                        "media_ref": {
                            "kind": kind,
                            "id": media_id,
                            "access_hash":
                                item_fields.get("access_hash") or 0,
                            "file_reference":
                                item_fields.get("file_reference") or [],
                        },
                    })
    return {
        "rich_blocks_html": "\n".join(
            _rich_block_to_html(b) for b in blocks) or None,
        "rich_html": rich_html,
        "rich_markdown": rich_markdown,
        "rich_message": rich_message,
        "rich_blocks": blocks,
        "rich_parse_mode": kwargs.get("rich_parse_mode")
        or ("markdown" if kwargs.get("markdown") else "html"),
        "rich_buttons": rich_buttons,
        "rtl": bool(kwargs.get("rtl") or kwargs.get("rich_rtl")),
        "noautolink": bool(kwargs.get("noautolink")
                           or kwargs.get("rich_noautolink")),
        "fallback": kwargs.get("fallback", True) is not False,
        "fallback_text": kwargs.get("fallback_text"),
        "files": files_payload,
    }


def _rich_buttons_html(rows):
    """Normalized rich_buttons rows -> <tg-button-row> HTML
    (core/lib/rich_buttons.py render_rich_buttons)."""
    out = []
    for row in rows or []:
        if isinstance(row, dict):
            align = row.get("align") or "center"
            buttons = row.get("buttons") or []
        else:
            align = "center"
            buttons = row
        tags = []
        for btn in buttons:
            if not isinstance(btn, dict):
                continue
            kind = btn.get("kind") or "callback"
            style = btn.get("style")
            if kind == "callback":
                tags.append(_tg_button_tag(
                    btn.get("text") or "", "callback_data",
                    {"data": btn.get("data") or ""}, style))
            elif kind == "url":
                tags.append(_tg_button_tag(
                    btn.get("text") or "", "url",
                    {"url": btn.get("url") or ""}, style))
            elif kind == "copy":
                tags.append(_tg_button_tag(
                    btn.get("text") or "", "copy_text",
                    {"text": btn.get("copy_text") or ""}, style))
            elif kind == "switch":
                tags.append(_tg_button_tag(
                    btn.get("text") or "",
                    "switch_inline_query_current_chat"
                    if btn.get("same_peer", True)
                    else "switch_inline_query",
                    {"query": btn.get("switch_inline") or ""}, style))
            elif kind == "game":
                tags.append(_tg_button_tag(
                    btn.get("text") or "", "game", {}, style))
            else:
                tags.append(_tg_button_tag(
                    btn.get("text") or "", "disabled", {}, style))
        if tags:
            out.append('<tg-button-row align="%s">%s</tg-button-row>'
                       % (align, "".join(tags)))
    return "\n".join(out)


def _rich_files_payload(files):
    if not files:
        return []
    if isinstance(files, dict):
        items = list(files.items())
    elif isinstance(files, (list, tuple)):
        items = [(None, item) for item in files]
    else:
        items = [(None, files)]
    payload = []
    for key, item in items:
        if isinstance(item, (list, tuple)) and len(item) == 2 \
                and key is None:
            key, item = item
        entry = _media_payload(item, {})
        if key is not None:
            entry["ref"] = str(key)
        payload.append(entry)
    return payload



def buttons_is_empty(buttons):
    return not buttons


def _esc_html(v):
    return str(v).replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")


def _esc_attr(v):
    return _esc_html(v).replace('"', "&quot;")


_CELL_SAFE_TAGS = frozenset((
    "b", "strong", "i", "em", "u", "s", "del", "strike", "code",
    "tg-spoiler", "spoiler", "sub", "sup", "mark"))


def _sanitize_cell_html(value):
    """Table cell: module-composed safe inline fragments (tg-emoji,
    b/code/a...) pass through, everything else is escaped text, so
    a checked username cannot inject markup and composed cells do
    not show raw &lt;tg-emoji...&gt; in the rich form."""
    text = str(value)
    out = []
    pos = 0
    for match in re.finditer(r"<(/?)([a-zA-Z][a-zA-Z0-9-]*)((?:\s[^>]*)?)(/?)>", text):
        out.append(_esc_html(text[pos:match.start()]))
        pos = match.end()
        closing, name, attrs = match.group(1), match.group(2).lower(), match.group(3)
        if name in _CELL_SAFE_TAGS and not attrs.strip():
            out.append("<%s%s>" % (closing, name))
        elif name in ("tg-emoji", "emoji"):
            if closing:
                out.append("</tg-emoji>")
            else:
                id_match = re.search(
                    r"(?:emoji-id|document_id|id)\s*=\s*[\"']?(\d+)", attrs)
                if id_match:
                    out.append('<tg-emoji emoji-id="%s">' % id_match.group(1))
        elif name == "a":
            if closing:
                out.append("</a>")
            else:
                href = re.search(r"href\s*=\s*[\"']([^\"']+)[\"']", attrs)
                if href and href.group(1).startswith(
                        ("https://", "http://", "tg://")):
                    out.append('<a href="%s">' % _esc_attr(href.group(1)))
        elif name == "br":
            out.append("<br/>")
        else:
            out.append(_esc_html(match.group(0)))
    out.append(_esc_html(text[pos:]))
    return "".join(out)


class Screen:
    """Ataraxia inline screen (ataraxia.inline.screens.Screen):
    rich HTML page built with add()/table()/row(), callback taps in
    self.taps (data -> {text, callback, args, force_me, style,
    emoji_id}), toast shown on show(), footer() close keyboard."""

    def __init__(self, premium=None):
        if premium is None:
            premium = os.environ.get("RCUB_PREMIUM", "1") not in (
                "0", "false", "False", "")
        self.premium = bool(premium)
        self.taps = {}
        self.toast = None
        self.alert = False
        self.notice = None
        self._parts = []
        self._keyboard = None
        self._footer_added = False

    def add(self, part):
        if part is None:
            return self
        self._parts.append(str(part))
        return self

    def keyboard(self, keyboard):
        self._keyboard = keyboard
        self._footer_added = False
        return self

    def footer(self, close_text="Close"):
        # Working Close row (audit 11 P0): footer() alone sets
        # the keyboard, after keyboard(rows) it appends the
        # Close row instead of clobbering the rows. Returns the
        # footer rows for keyboard(rows + footer()) style; that
        # later keyboard() call wins and resets the flag.
        rows = [[{"text": close_text, "action": "close",
                  "style": "danger"}]]
        if not getattr(self, "_footer_added", False):
            if self._keyboard:
                self._keyboard = list(self._keyboard) + rows
            else:
                self._keyboard = rows
            self._footer_added = True
        return rows

    @staticmethod
    def table(rows, keys=False, **kwargs):
        out = ["<table>"]
        for row in rows or []:
            cells = list(row) if isinstance(row, (list, tuple)) else [row]
            out.append("<tr>")
            for i, cell in enumerate(cells):
                tag = "th" if keys and i == 0 else "td"
                # Safe inline fragments a module composed itself
                # (tg-emoji, b, code, a) pass through sanitized;
                # everything else is escaped, so a checked
                # username cannot inject rich HTML and composed
                # cells never show raw &lt;tg-emoji&gt;.
                cell_text = _sanitize_cell_html(cell)
                out.append("<%s>%s</%s>" % (tag, cell_text, tag))
            out.append("</tr>")
        out.append("</table>")
        return "".join(out)

    @staticmethod
    def row(*buttons, align=None, **kwargs):
        align_attr = ' align="%s"' % _esc_attr(align) if align else ""
        return "<tg-button-row%s>%s</tg-button-row>" % (
            align_attr, "".join(str(b) for b in buttons))

    # --- full ataraxia Screen surface ---
    @property
    def body(self):
        return self._parts

    @property
    def markup(self):
        return self._keyboard or []

    @property
    def source(self):
        return self.html()

    def warn(self, text):
        self.notice = str(text)
        return self.add("<blockquote>%s</blockquote>"
                        % _esc_html(text))

    def _icon_value(self, name):
        try:
            packs = get_langpacks()
        except Exception:
            packs = {}
        for locale in (getattr(_STATE, "language", None), "en", "ru"):
            section = (packs.get(locale) or {}).get("material_emoji") \
                or {}
            value = section.get(str(name))
            if value:
                return str(value)
        return ""

    def icon(self, name):
        value = self._icon_value(name)
        match = _PREMIUM_EMOJI_RE.fullmatch(value.strip()) \
            if value else None
        if match and self.premium:
            return ('<tg-emoji emoji-id="%s">%s</tg-emoji>'
                    % (match.group(1), _esc_html(match.group(2))))
        return self.fallback(name)

    def fallback(self, name):
        value = self._icon_value(name)
        match = _PREMIUM_EMOJI_RE.fullmatch(value.strip()) \
            if value else None
        return match.group(2) if match else value

    def t(self, key, default=None):
        try:
            packs = get_langpacks()
        except Exception:
            packs = {}
        for locale in (getattr(_STATE, "language", None), "en", "ru"):
            for section in (packs.get(locale) or {}).values():
                if isinstance(section, dict) and key in section \
                        and isinstance(section[key], str):
                    return section[key]
        return default if default is not None else key

    def tap(self, label, callback, *args, style="link", icon=None,
            kwargs=None, **extra):
        data = "tap_" + "".join(
            random.choice("abcdefghijklmnopqrstuvwxyz0123456789")
            for _ in range(16))
        self.taps[data] = {"text": label, "callback": callback,
                           "args": args, "kwargs": kwargs or {},
                           "_callback_data": data, "style": style,
                           **extra}
        icon_attr = (' icon="%s"' % _esc_attr(str(icon))) if icon else ""
        return ('<tg-button type="callback_data" style="%s"%s '
                'data="%s">%s</tg-button>'
                % (_esc_attr(style), icon_attr, data,
                   _esc_html(label)))

    def copy(self, label, value, icon="copy"):
        icon_attr = (' icon="%s"' % _esc_attr(str(icon))) \
            if icon and str(icon).isdigit() else ""
        return ('<tg-button type="copy_text"%s text="%s">%s</tg-button>'
                % (icon_attr, _esc_attr(str(value)[:256]),
                   _esc_html(label)))

    def badge(self, text, style=None, icon=None):
        icon_attr = (' icon="%s"' % _esc_attr(str(icon))) if icon else ""
        style_attr = (' style="%s"' % _esc_attr(style)) if style else ""
        return ('<tg-button type="disabled"%s%s>%s</tg-button>'
                % (style_attr, icon_attr, _esc_html(text)))

    @staticmethod
    def details(summary, body, open=False):
        # summary is plain text (escaped); body is rich HTML the
        # module composed (add()/table()/tap() output), as in
        # quote() below - escaping it would break the screen.
        return ("<details%s><summary>%s</summary>%s</details>"
                % (" open" if open else "", _esc_html(summary), body))

    @staticmethod
    def quote(body, expandable=False):
        return ("<blockquote%s>%s</blockquote>"
                % (" expandable" if expandable else "", body))

    @staticmethod
    def image(url):
        return '<img src="%s"/>' % _esc_attr(url)

    def key(self, label, icon=None, style=None):
        # No callback: a disabled label key, not a pressable noop.
        btn = {"text": label, "disabled": True}
        if style:
            btn["style"] = style
        if icon:
            btn["icon"] = icon
        return btn

    def button(self, label, callback, *args, style=None, icon=None,
               kwargs=None, **extra):
        btn = {"text": label, "callback": callback, "args": args,
               "kwargs": kwargs or {}, **extra}
        if style:
            btn["style"] = style
        if icon:
            btn["icon"] = icon
        return btn

    def input(self, label, handler, prompt, *args, style=None,
              icon=None, kwargs=None, **extra):
        btn = {"text": label, "input": prompt, "handler": handler,
               "args": args, "kwargs": kwargs or {}, **extra}
        if style:
            btn["style"] = style
        if icon:
            btn["icon"] = icon
        return btn

    def copy_button(self, label, value, icon="copy"):
        btn = {"text": label, "copy": str(value)[:256]}
        if icon and str(icon).isdigit():
            btn["icon"] = icon
        return btn

    @staticmethod
    def label(text):
        return {"text": text, "disabled": True}

    def back(self, callback, *args, kwargs=None):
        return {"text": "Back", "callback": callback, "args": args,
                "kwargs": kwargs or {}}

    def close(self):
        return {"text": "Close", "action": "close"}

    def pager(self, callback, page, pages, *args, kwargs=None):
        kw = dict(kwargs or {})
        pages = max(1, int(pages or 1))
        page = min(max(1, int(page or 1)), pages)
        return [
            {"text": "<", "callback": callback, "args": args,
             "kwargs": {**kw, "page": max(1, page - 1)},
             "disabled": page <= 1},
            {"text": "%s / %s" % (page, pages), "disabled": True},
            {"text": ">", "callback": callback, "args": args,
             "kwargs": {**kw, "page": min(pages, page + 1)},
             "disabled": page >= pages},
        ]

    @staticmethod
    def page(items, page, size):
        items = list(items)
        size = max(1, int(size or 1))
        pages = max(1, (len(items) + size - 1) // size)
        page = min(max(1, page), pages)
        return items[(page - 1) * size:page * size], page, pages

    def plain(self):
        return self.html(), self._keyboard or []

    def html(self):
        return "\n".join(part for part in self._parts if part)

    __str__ = html

    def register_taps(self, module_name=None, defaults=None):
        # Module ownership (audit 11 P1): taps must belong to the
        # module so unload cleans them and the persist descriptor
        # names it. Callers (form/show) rarely know it; the
        # running handler's collector / current_module does.
        if module_name is None:
            collector = _CURRENT.get()
            module_name = getattr(collector, "module_name", "") \
                or _STATE.current_module or ""
        for data, btn in list(self.taps.items()):
            callback = btn.get("callback")
            if not callable(callback):
                continue
            # tap-level security wins, form defaults (force_me/
            # always_allow of the form carrying the screen) fill
            # the rest - same resolution as ordinary buttons.
            if any(k in btn for k in ("force_me", "always_allow",
                                      "allow_user", "allow_users",
                                      "disable_security",
                                      "manual_security")):
                allow_user = btn.get("allow_user",
                                     btn.get("allow_users"))
                resolved = _resolve_allow_user(
                    allow_user, btn.get("always_allow"),
                    btn.get("disable_security"),
                    btn.get("manual_security"),
                    btn.get("force_me"), defaults)
                allow_all, allow_ids = _allow_spec(resolved)
            elif defaults:
                resolved = _resolve_allow_user(
                    None, defaults=defaults)
                if resolved is None:
                    allow_all, allow_ids = False, []
                else:
                    allow_all, allow_ids = _allow_spec(resolved)
            else:
                # No form defaults: owner-only, never allow_all.
                allow_all, allow_ids = False, []
            ttl = btn.get("ttl") or (defaults or {}).get("ttl") or 900
            _STATE.callbacks[data] = {
                "handler": callback,
                "args": tuple(btn.get("args") or ()),
                "kwargs": dict(btn.get("kwargs") or {}),
                "data": data,
                "module": module_name,
                "allow_all": allow_all,
                "allow_users": allow_ids,
                "allow_expires_at": None,
                "expires_at": time.time() + ttl if ttl else None,
                "on_unload": btn.get("on_unload")
                or (defaults or {}).get("on_unload"),
                "form_id": (defaults or {}).get("form_id"),
            }
            _persist_callback("callbacks", data, _STATE.callbacks[data],
                              callback)



def _screen_payload(value, kwargs=None):
    """Screen -> rich HTML string, registering taps with the
    caller's security defaults; non-Screen passes through.
    Keyboard is stashed into kwargs["buttons"] when empty so
    edit_rich(html=Screen) keeps footer/input rows."""
    if not isinstance(value, Screen):
        return value
    kwargs = kwargs if kwargs is not None else {}
    defaults = _button_defaults_from(kwargs)
    value.register_taps(defaults=defaults)
    if buttons_is_empty(kwargs.get("buttons")) \
            and buttons_is_empty(kwargs.get("reply_markup")) \
            and value._keyboard:
        kwargs["buttons"] = value._keyboard
    return value.html()

_NAV_SESSIONS = {}
_FSM_STATES = {}


def _sanitise_text(text):
    text = _text_of(text).replace("\x00", "")
    return re.sub(r"</?emoji(?:\s[^>]*)?>", "", text)


class _InlineProxy:
    """self.inline / self.subinline. form() accepts both dialects:
    Hikka form(text, reply_markup=...|buttons=..., message=event,
    always_allow=, force_me=, manual_security=, disable_security=,
    on_unload=, ttl=) -> InlineMessage and
    MCUB form(chat_id|event, text, buttons=..., ttl=200, fields=...,
    media=..., allow_user=...) -> (True, message), or the form_id str
    when auto_send=False. rich_form likewise with rich_* payload.
    The form travels as a handler output; Rust renders it via the
    inline bot (form_id/ttl/allow_user/media in output.form)."""

    def __init__(self):
        self.bot_username = os.environ.get(
            "RCUB_INLINE_BOT_USERNAME") or ""
        self.init_complete = bool(self.bot_username)
        # Elys InlineManager state modules touch directly.
        self._units = {}
        self._custom_map = {}
        self._me = None

    @property
    def bot(self):
        return types.SimpleNamespace(
            username=self.bot_username, id=self.bot_id,
            send_message=_CLIENT.send_message,
            edit_message=_CLIENT.edit_message,
            send_rich_message=_CLIENT.send_rich_message,
            edit_rich_message=_CLIENT.edit_rich_message,
            get_rich_message=_CLIENT.get_rich_message,
            send_file=_CLIENT.send_file,
            send_document=_CLIENT.send_file,
            send_photo=_CLIENT.send_file,
            delete_messages=_CLIENT.delete_messages,
            get_me=_CLIENT.get_me)

    async def __call__(self, event=None, query="", *args, **kwargs):
        # MCUB ModuleBase.inline(chat_id, title, fields=None,
        # buttons=None, auto_send=True, ttl=200, reply_to=None):
        # int chat_id + title means form, not an inline query.
        if isinstance(event, int) and query:
            fields = args[0] if len(args) > 0 else kwargs.pop("fields", None)
            buttons = args[1] if len(args) > 1 else kwargs.pop("buttons", None)
            if len(args) > 2:
                kwargs.setdefault("auto_send", args[2])
            if len(args) > 3:
                kwargs.setdefault("ttl", args[3])
            if len(args) > 4:
                kwargs.setdefault("reply_to", args[4])
            return await self.form(
                event, query, buttons=buttons, fields=fields, **kwargs)
        action = {"kind": "inline_query", "query": str(query or "")}
        if event is not None:
            action.update(_peer_ref_fields(event))
        result = await _rpc(action)
        return result or []

    def _form_args(self, args, kwargs, rich=False):
        """Both dialects by argument TYPES, not MCUB position only:
        Hikka form(text, message, reply_markup) / form(text, chat_id,
        markup) -> InlineMessage; MCUB form(chat_id|event, text,
        buttons) -> (True, message). Kwargs text/message/chat_id/
        buttons/reply_markup work in either dialect."""
        chat_id = kwargs.get("chat_id")
        text = kwargs.get("text")
        message = kwargs.get("message")
        if message is None:
            message = kwargs.get("event")
        buttons = kwargs.get("buttons")
        if buttons is None:
            buttons = kwargs.get("reply_markup")
        mcub_style = False
        rest = list(args)
        if rest and isinstance(rest[0], Event):
            message = rest.pop(0)
            mcub_style = True
            if rest:
                text = rest.pop(0)
            if rest and buttons is None:
                buttons = rest.pop(0)
        elif rest and isinstance(rest[0], int) \
                and not isinstance(rest[0], bool):
            chat_id = rest.pop(0)
            mcub_style = True
            if rest:
                text = rest.pop(0)
            if rest and buttons is None:
                buttons = rest.pop(0)
        elif rest:
            text = rest.pop(0)
            if rest:
                candidate = rest.pop(0)
                if isinstance(candidate, Event):
                    message = candidate
                elif isinstance(candidate, int) \
                        and not isinstance(candidate, bool):
                    chat_id = candidate
                elif buttons is None:
                    buttons = candidate
            if rest and buttons is None:
                buttons = rest.pop(0)
        if isinstance(message, int) and not isinstance(message, bool):
            if chat_id is None:
                chat_id = message
            message = None
        if isinstance(chat_id, Event):
            message, chat_id = chat_id, chat_id.chat_id
        if isinstance(message, Event) and not chat_id:
            chat_id = message.chat_id
        return mcub_style, chat_id, "" if text is None else text, \
            buttons, message

    def screen(self, premium=None):
        return Screen(premium=premium)

    async def show(self, call, screen, **kwargs):
        """Ataraxia inline.show(call, screen): edit the form in
        place to the screen, toast as callback answer. The new
        screen inherits the original form's security defaults
        (force_me/always_allow/allow_user) unless overridden."""
        defaults = _button_defaults_from(kwargs) or {}
        unit = self._units.get(getattr(call, "unit_id", None)) or {}
        form = unit.get("form") or {}
        for key in ("force_me", "always_allow", "allow_user",
                    "manual_security", "disable_security"):
            if key not in defaults and form.get(key):
                defaults[key] = form[key]
                kwargs.setdefault(key, form[key])
        if form.get("form_id"):
            defaults.setdefault("form_id", form["form_id"])
        if form.get("ttl"):
            defaults.setdefault("ttl", form["ttl"])
        if isinstance(screen, Screen):
            screen.register_taps(defaults=defaults or None)
            html_text = screen.html()
            toast = screen.toast
            keyboard = screen._keyboard
        else:
            html_text, toast, keyboard = str(screen), None, None
        result = await call.edit_rich(
            html=html_text, buttons=keyboard, **kwargs)
        if toast:
            await call.answer(toast)
        return result

    async def form(self, *args, **kwargs):
        return await self._form(False, args, kwargs)

    async def rich_form(self, *args, **kwargs):
        return await self._form(True, args, kwargs)

    async def _form(self, rich, args, kwargs):
        # Ataraxia: form("", message, rich_html=Screen, force_me=True);
        # Screen also positional / text= / reply_markup=. Taps are
        # registered below, once form security defaults are known,
        # so force_me/always_allow govern tap buttons too.
        screen_objs = []

        def take_screen(scr):
            screen_objs.append(scr)
            kwargs["rich_html"] = scr.html()
            if buttons_is_empty(kwargs.get("buttons")) \
                    and scr._keyboard:
                kwargs["buttons"] = scr._keyboard
            return True

        screen_obj = kwargs.get("rich_html") or kwargs.get("rich_text")
        if isinstance(screen_obj, Screen):
            rich = take_screen(screen_obj)
        if isinstance(kwargs.get("text"), Screen):
            rich = take_screen(kwargs.pop("text"))
        args = list(args)
        for index, arg in enumerate(args):
            if isinstance(arg, Screen):
                rich = take_screen(arg)
                args[index] = ""
        if isinstance(kwargs.get("reply_markup"), Screen):
            rich = take_screen(kwargs.pop("reply_markup"))
        mcub_style, chat_id, text, buttons, message = self._form_args(
            tuple(args), kwargs, rich)
        if not chat_id:
            # Hikka: no message/chat -> False, never a detached form
            # in pending_outputs. MCUB dialect reports (False, None).
            return (False, None) if mcub_style else False
        collector = _CURRENT.get()
        if isinstance(message, Event):
            collector = message._collector
        if collector is None:
            collector = Collector()
            detached = True
        else:
            detached = False
        media = kwargs.get("media")
        media_kind = kwargs.get("media_type") or kwargs.get("media_kind")
        for alias in ("photo", "video", "audio", "voice", "sticker",
                      "gif", "animation", "document"):
            if media is None and kwargs.get(alias) is not None:
                media = kwargs[alias]
                media_kind = media_kind or alias
        form_id = "form_" + uuid.uuid4().hex[:16]
        ttl = kwargs.get("ttl", 200)
        if ttl is None:
            ttl = 3600
        defaults = _button_defaults_from(kwargs) or {}
        defaults["form_id"] = form_id
        defaults["ttl"] = ttl
        # Hikka default allow: the sender of the message the form
        # answers (plus always_allow), not owner-only.
        effective_allow = kwargs.get("allow_user")
        if effective_allow is None and isinstance(message, Event) \
                and message.sender_id:
            effective_allow = message.sender_id
            defaults.setdefault("allow_user", effective_allow)
        resolved_allow = _resolve_allow_user(
            effective_allow, kwargs.get("always_allow"),
            kwargs.get("disable_security"),
            kwargs.get("manual_security"), kwargs.get("force_me"))
        allow_all, allow_ids = _allow_spec(resolved_allow)
        for scr in screen_objs:
            scr.register_taps(defaults=defaults)
        # -1 is the unknown-owner force_me sentinel: sidecar buttons
        # enforce it; Rust only needs the force_me flag + known id.
        allow_ids = [i for i in allow_ids if i and i > 0]
        form = {
            "form_id": form_id,
            "ttl": ttl,
            "allow_user": "all" if allow_all else allow_ids or None,
            "always_allow": _jsonable(kwargs.get("always_allow")),
            "force_me": bool(kwargs.get("force_me")),
            "manual_security": bool(kwargs.get("manual_security")),
            "disable_security": bool(kwargs.get("disable_security")),
            "on_unload": callable(kwargs.get("on_unload")),
            "fields": _jsonable(kwargs.get("fields")),
            "auto_send": kwargs.get("auto_send", True) is not False,
            "media": (_media_payload(media[0], kwargs, media_kind)
                      if isinstance(media, (list, tuple)) and media
                      else _media_payload(media, kwargs, media_kind)
                      if media is not None else None),
            "files": [_media_payload(m, kwargs, media_kind)
                      for m in media]
            if isinstance(media, (list, tuple)) and len(media) > 1
            else None,
            "album": bool(isinstance(media, (list, tuple))
                          and len(media) > 1),
            "media_kind": media_kind,
            "reply_to": _reply_to_spec(
                kwargs.get("reply_to")
                or (message.id if isinstance(message, Event) else None),
                kwargs),
            "silent": bool(kwargs.get("silent")),
            "location": _jsonable(kwargs.get("location")),
            "mime_type": kwargs.get("mime_type"),
        }
        spec = {k: kwargs[k] for k in (
            "parse_mode", "formatting_entities", "entities",
            "link_preview", "silent", "background", "invert_media",
            "schedule", "convert_emoji") if k in kwargs}
        spec["form"] = form
        spec["reply_to"] = form["reply_to"]
        spec["_button_defaults"] = defaults
        if rich:
            if kwargs.get("rich_buttons") \
                    and kwargs.get("rich_message") is not None:
                raise ValueError(
                    "rich_buttons require HTML rich_text, "
                    "not rich_message")
            spec["rich"] = _rich_payload(
                html=kwargs.get("rich_html") or kwargs.get("rich_text")
                or (text if kwargs.get("rich_parse_mode") != "markdown"
                    else None),
                text=text, kwargs=kwargs, for_inline=True)
        kind = "rich_form" if rich else "inline_form"
        collector.add(kind, text, chat_id, buttons, **spec)
        if detached:
            _STATE.pending_outputs.extend(collector.outputs)
        form_message = InlineMessage(
            text=_text_of(text), chat_id=chat_id or 0,
            collector=collector, unit_id=form_id,
            sender_id=getattr(message, "sender_id", 0) or 0)
        self._units[form_id] = {
            "id": form_id, "text": _text_of(text),
            "buttons": buttons, "chat": chat_id,
            "message_id": getattr(message, "id", None),
            "top_msg_id": getattr(message, "topic_id", None),
            "current_index": 0, "form": form}
        form_message.form = dict(self._units[form_id])
        on_unload = kwargs.get("on_unload")
        if callable(on_unload):
            _STATE.form_unload[form_id] = on_unload
            form_message._on_unload = on_unload
            if form["auto_send"] and ttl:
                try:
                    asyncio.get_running_loop().create_task(
                        _form_unload_timer(form_id, ttl, form_message))
                except RuntimeError:
                    pass
        if not form["auto_send"]:
            return form_id
        return (True, form_message) if mcub_style or rich else form_message

    # -- navigation sessions (gallery/list/text) --
    def _nav_register(self, session):
        session_id = "nav_" + uuid.uuid4().hex[:16]
        session["id"] = session_id
        session["expires_at"] = time.time() + (session.get("ttl") or 900)
        _NAV_SESSIONS[session_id] = session
        for key, value in list(_NAV_SESSIONS.items()):
            if value.get("expires_at", 0) < time.time():
                _NAV_SESSIONS.pop(key, None)
        return session_id

    def _nav_buttons(self, session, page, pages):
        rows = []
        if pages > 1:
            async def _nav(call, _page=None, _sid=session["id"]):
                await self._nav_show(call, _sid, _page)

            rows.append([
                {"text": "<", "callback": _nav,
                 "args": (max(0, page - 1),)},
                {"text": "%s/%s" % (page + 1, pages),
                 "disabled": True},
                {"text": ">", "callback": _nav,
                 "args": (min(pages - 1, page + 1),)},
            ])
        custom = session.get("custom_buttons") or []
        if custom:
            if isinstance(custom, dict) or (
                    custom and not isinstance(custom[0], (list, tuple))):
                custom = [custom]
            rows.extend(custom)
        reply_markup = session.get("reply_markup")
        if reply_markup:
            if isinstance(reply_markup, dict) or (
                    reply_markup
                    and not isinstance(reply_markup[0], (list, tuple))):
                reply_markup = [reply_markup]
            rows.extend(reply_markup)
        return rows

    def _nav_page(self, session, page):
        """(text, media, media_kind, buttons) for one nav page."""
        kind = session["kind"]
        if kind == "gallery":
            rows = session["rows"]
            page = min(max(0, page), len(rows) - 1)
            item = rows[page]
            media, media_kind, caption = None, None, ""
            if isinstance(item, dict):
                for alias in ("photo", "gif", "video", "file",
                              "document", "animation", "media"):
                    if item.get(alias) is not None:
                        media, media_kind = item[alias], alias
                        break
                caption = _text_of(item.get("text") or item.get("caption")
                              or item.get("title") or "")
            else:
                media = item
            text = session.get("caption") or session.get("text") or ""
            if isinstance(text, (list, tuple)):
                # Elys caption=[per-photo captions]
                text = text[page] if page < len(text) else ""
            if callable(text):
                try:
                    text = text(page, item)
                except TypeError:
                    text = text()
            text = _text_of(text)
            if caption:
                text = (text + "\n" + caption) if text else caption
            return page, text, media, media_kind, \
                self._nav_buttons(session, page, len(rows))
        if kind == "list":
            items = session["items"]
            per_page = session.get("per_page") or 5
            pages = max(1, (len(items) + per_page - 1) // per_page)
            page = min(max(0, page), pages - 1)
            chunk = items[page * per_page:(page + 1) * per_page]
            body = "\n".join("\u2022 %s" % item for item in chunk)
            title = session.get("text") or ""
            text = (title + "\n" + body) if title else body
            return page, text, None, None, \
                self._nav_buttons(session, page, pages)
        chunks = session["chunks"]
        page = min(max(0, page), len(chunks) - 1)
        return page, chunks[page], None, None, \
            self._nav_buttons(session, page, len(chunks))

    async def _nav_show(self, call, session_id, page):
        session = _NAV_SESSIONS.get(session_id)
        if session is None or session.get("expires_at", 0) < time.time():
            await call.answer("Expired", alert=True)
            return
        page, text, media, media_kind, buttons = self._nav_page(
            session, page or 0)
        session["page"] = page
        edit_kwargs = dict(session.get("security") or {})
        if media is not None:
            edit_kwargs["file"] = media
            edit_kwargs["media"] = _media_payload(
                media, {}, media_kind)
            edit_kwargs["media_kind"] = media_kind
        await call.edit(text, buttons=buttons, **edit_kwargs)

    async def _nav_form(self, session, message, chat_id, mcub_style,
                        kwargs):
        page, text, media, media_kind, buttons = self._nav_page(
            session, 0)
        form_kwargs = {k: v for k, v in kwargs.items()
                       if k not in ("rows", "items", "strings", "media",
                                    "caption", "custom_buttons",
                                    "next_handler", "preload",
                                    "per_page", "chars_per_page",
                                    "escape_html", "text", "message",
                                    "chat_id", "reply_markup",
                                    "buttons")}
        if media is not None:
            form_kwargs["media"] = media
            form_kwargs["media_kind"] = media_kind
        if mcub_style:
            return await self.form(chat_id, text, buttons=buttons,
                                   **form_kwargs)
        return await self.form(text, message if message is not None
                               else chat_id, buttons, **form_kwargs)

    @staticmethod
    def _nav_security(kwargs):
        return {k: kwargs[k] for k in (
            "allow_user", "always_allow", "force_me",
            "manual_security", "disable_security", "on_unload")
            if k in kwargs}

    async def text(self, *args, **kwargs):
        """MCUB text(chat_id, text, chars_per_page=1000) -> (ok, msg);
        Hikka text(text, message) / text(message, text) -> msg/False.
        Long text is paginated with [<] [>] navigation."""
        chars = kwargs.pop("chars_per_page", None)
        rest = list(args)
        if rest and isinstance(rest[-1], int) \
                and not isinstance(rest[-1], bool) and len(rest) >= 3:
            chars = rest.pop()
        mcub_style, chat_id, text, buttons, message = self._form_args(
            tuple(rest), kwargs)
        if rest and isinstance(rest[0], Event):
            mcub_style = False
        text = _text_of(text)
        if not text or not chat_id:
            return (False, None) if mcub_style else False
        chars = int(chars or 1000)
        if chars <= 0:
            chars = 1000
        chunks = _html_chunks(text, chars) or [text]
        session = {"kind": "text", "chunks": chunks, "page": 0,
                   "ttl": kwargs.get("ttl") or 900,
                   "reply_markup": buttons,
                   "security": self._nav_security(kwargs)}
        self._nav_register(session)
        return await self._nav_form(session, message, chat_id,
                                    mcub_style, kwargs)

    async def gallery(self, *args, **kwargs):
        """Hikka gallery(message, text, rows) -> InlineMessage/False;
        MCUB gallery(chat_id, title, rows) -> (ok, msg). Rows are
        capped at 10; navigation edits caption+media per page.
        caption (str|callable(page,item)), custom_buttons and
        reply_markup rows are appended under the nav row;
        next_handler/preload are accepted (rows are preloaded)."""
        rows = kwargs.get("rows")
        if rows is None:
            rows = kwargs.get("items")
        if rows is None:
            rows = kwargs.get("media")
        if rows is None:
            # Elys gallery(message=, next_handler=[urls]|callable,
            # caption=str|list|callable, custom_buttons=)
            rows = kwargs.get("next_handler")
        rest = list(args)
        # rows as the trailing list argument in either dialect
        if rows is None and rest and isinstance(rest[-1], (list, tuple)):
            rows = rest.pop()
        mcub_style, chat_id, text, buttons, message = self._form_args(
            tuple(rest), kwargs)
        if rest and isinstance(rest[0], Event):
            mcub_style = False
        if callable(rows):
            rows = rows()
            if inspect.isawaitable(rows):
                rows = await rows
        if isinstance(rows, (str, bytes)):
            rows = [rows]
        rows = list(rows or [])[:10]
        if not rows or not chat_id:
            return (False, None) if mcub_style else False
        session = {"kind": "gallery", "rows": rows, "page": 0,
                   "text": _text_of(text),
                   "caption": kwargs.get("caption"),
                   "custom_buttons": kwargs.get("custom_buttons"),
                   "reply_markup": buttons,
                   "ttl": kwargs.get("ttl") or 900,
                   "security": self._nav_security(kwargs)}
        self._nav_register(session)
        return await self._nav_form(session, message, chat_id,
                                    mcub_style, kwargs)

    async def list(self, *args, **kwargs):
        """Hikka list(message, strings, text?) / list(text, message,
        strings) / list(text=, message=, strings=) -> msg/False;
        MCUB list(chat_id, title, items) -> (ok, msg). Paginated,
        5 items per page (per_page= overrides)."""
        items = kwargs.get("strings")
        if items is None:
            items = kwargs.get("items")
        rest = list(args)
        mcub_style = bool(rest and isinstance(rest[0], int)
                          and not isinstance(rest[0], bool))
        message = kwargs.get("message") or kwargs.get("event")
        chat_id = kwargs.get("chat_id")
        text = kwargs.get("text") or ""
        buttons = kwargs.get("buttons") or kwargs.get("reply_markup")
        if rest and isinstance(rest[0], Event):
            message = rest.pop(0)
            if rest and isinstance(rest[0], (list, tuple)):
                items = rest.pop(0)
            if rest:
                text = rest.pop(0)
        elif mcub_style:
            chat_id = rest.pop(0)
            if rest:
                text = rest.pop(0)
            if rest and isinstance(rest[0], (list, tuple)):
                items = rest.pop(0)
        elif rest and isinstance(rest[0], str):
            text = rest.pop(0)
            if rest and isinstance(rest[0], (Event, int)):
                candidate = rest.pop(0)
                if isinstance(candidate, Event):
                    message = candidate
                else:
                    chat_id = candidate
            if rest and isinstance(rest[0], (list, tuple)):
                items = rest.pop(0)
        if isinstance(message, int) and not isinstance(message, bool):
            chat_id, message = chat_id or message, None
        if isinstance(message, Event) and not chat_id:
            chat_id = message.chat_id
        items = [str(item) for item in (items or [])]
        if not items or not chat_id:
            return (False, None) if mcub_style else False
        if kwargs.get("custom_buttons") is not None:
            extra = kwargs["custom_buttons"]
            buttons = (list(buttons) if isinstance(
                buttons, (list, tuple)) else []) + (
                list(extra) if isinstance(extra, (list, tuple))
                else [extra])
        session = {"kind": "list", "items": items, "page": 0,
                   "text": _text_of(text),
                   "per_page": kwargs.get("per_page") or 5,
                   "reply_markup": buttons,
                   "ttl": kwargs.get("ttl") or 900,
                   "security": self._nav_security(kwargs)}
        self._nav_register(session)
        return await self._nav_form(session, message, chat_id,
                                    mcub_style, kwargs)

    async def query(self, *args, **kwargs):
        """Hikka query(query, user_id, offset="", cache_time=300)."""
        query = kwargs.get("query") or ""
        user_id = kwargs.get("user_id")
        offset = kwargs.get("offset") or ""
        cache_time = kwargs.get("cache_time", 300)
        rest = list(args)
        if rest:
            query = rest.pop(0)
        if rest:
            user_id = rest.pop(0)
        if rest:
            offset = rest.pop(0)
        if rest:
            cache_time = rest.pop(0)
        result = await _rpc({
            "kind": "inline_query", "query": str(query or ""),
            "user_id": user_id, "offset": str(offset or ""),
            "cache_time": cache_time,
            "bot": kwargs.get("bot") or self.bot_username or None})
        return result or []

    async def query_gallery(self, query=None, items=None, *args,
                            **kwargs):
        """Elys query_gallery(query, items=[{title, description,
        next_handler, caption}]) -> answer the inline query with
        one article per gallery; pressing opens via form buttons
        is approximated by the article text/caption."""
        if items is None and args:
            items = args[0]
        articles = []
        for item in items or []:
            if not isinstance(item, dict):
                continue
            articles.append({
                "title": item.get("title") or "",
                "text": item.get("caption") or item.get("title") or "",
                "description": item.get("description") or "",
                "buttons": item.get("buttons")
                or item.get("reply_markup")})
        if isinstance(query, InlineMessage):
            return await query.answer(articles)
        collector = _CURRENT.get()
        if collector is None:
            return False
        for article in articles:
            collector.add("inline", article["text"], None,
                          article["buttons"],
                          form={"article": _jsonable(article)})
        return True

    def sanitise_text(self, text):
        return _sanitise_text(text)

    sanitize_text = sanitise_text

    def build_pagination(self, callback, total_pages, unit_id=None,
                         current_page=None, **kwargs):
        # Upstream: current_page is 1-based, callback args are
        # (number - 1,), current label is "· N ·".
        if current_page is None:
            unit = self._units.get(unit_id) or {}
            current_page = int(unit.get("current_index") or 0) + 1
        rows, row = [], []
        for number in range(1, max(0, int(total_pages or 0)) + 1):
            label = "\u00b7 %s \u00b7" % number \
                if number == current_page else str(number)
            row.append({"text": label, "callback": callback,
                        "args": (number - 1,)})
            if len(row) >= 8:
                rows.append(row)
                row = []
        if row:
            rows.append(row)
        return rows

    async def check_inline_security(self, func, user=None, **kwargs):
        user_id = user if isinstance(user, int) else getattr(
            user, "id", None) or getattr(user, "sender_id", None) \
            or kwargs.get("user_id") or 0
        event = Event(text="", chat_id=kwargs.get("chat_id") or user_id,
                      sender_id=user_id,
                      outgoing=bool(kwargs.get("outgoing")))
        return await SecurityChecker(_CLIENT, _DB).check(func, event)

    def check_bot(self, username=None):
        if not username:
            return bool(self.bot_username)
        return str(username).lstrip("@").lower() == \
            self.bot_username.lstrip("@").lower()

    def set_fsm_state(self, key, value=None, **kwargs):
        _FSM_STATES[key] = value
        return value

    def get_fsm_state(self, key, default=None):
        return _FSM_STATES.get(key, default)

    ss = set_fsm_state
    gs = get_fsm_state

    @property
    def bot_id(self):
        raw = os.environ.get("RCUB_INLINE_BOT_ID")
        if raw:
            try:
                return int(raw)
            except ValueError:
                pass
        # Rust learns the bot id after sidecar spawn (inline Ready)
        # and persists it in .rcub_inline_offset as "bot_id:offset"
        # next to the db; read it back instead of reporting 0.
        try:
            path = os.path.join(
                os.path.dirname(os.path.abspath(_DB_PATH)),
                ".rcub_inline_offset")
            with open(path, encoding="utf-8") as f:
                return int(f.read().strip().split(":", 1)[0])
        except Exception:
            return 0

    def generate_markup(self, buttons=None, markup_obj=None,
                        **kwargs):
        # Elys: generate_markup(markup_obj=[[{text, callback|url,
        # style, emoji_id, action, input}]]); Hikka positional.
        # Normalization registers callback tokens downstream, so
        # the returned markup is pressable, not dead.
        if buttons is None:
            buttons = markup_obj
        if isinstance(buttons, str):
            unit = self._units.get(buttons) or {}
            buttons = unit.get("buttons")
        rows = _normalize_buttons_with(
            buttons, _button_defaults_from(kwargs))
        if not rows:
            return None
        return {"inline_keyboard": rows}

    _generate_markup = generate_markup
    process_buttons = generate_markup

    async def answer_guest(self, message, text=None, **kwargs):
        return await self.form(text or "", message=message,
                               reply_markup=kwargs.get("reply_markup"))

    async def article(self, *args, **kwargs):
        """inline.article(title, text/description, buttons=) ->
        one inline article output; returns the InlineMessage."""
        title = kwargs.get("title") or (args[0] if args else "")
        text = kwargs.get("text") or kwargs.get("description") or \
            (args[1] if len(args) > 1 else title)
        buttons = kwargs.get("buttons") or kwargs.get("reply_markup")
        collector = _CURRENT.get() or Collector()
        article = {"title": str(title or ""), "text": _text_of(text),
                   "description": kwargs.get("description") or "",
                   "buttons": buttons,
                   "url": kwargs.get("url"),
                   "thumb": _jsonable(kwargs.get("thumb"))}
        collector.add("inline", article["text"], kwargs.get("chat_id"),
                      buttons, form={"article": _jsonable(article)})
        if _CURRENT.get() is None:
            _STATE.pending_outputs.extend(collector.outputs)
        return InlineMessage(text=article["text"],
                             chat_id=kwargs.get("chat_id") or 0,
                             collector=collector)


_INLINE = _InlineProxy()


def _file_fields(file, kwargs):
    """send_file payload: path / URL / bytes / file-like / upload
    handle / existing media / InputMediaWebPage."""
    kwargs = kwargs or {}
    name = kwargs.get("file_name")
    if file is None:
        return {}
    if isinstance(file, _UploadedFile):
        return {"uploaded_token": file.token, "uploaded_id": file.id,
                "file_path": file.path,
                "file_name": name or file.name, "file_size": file.size}
    if isinstance(file, dict) and (file.get("uploaded_token")
                                   or file.get("token")):
        return {"uploaded_token": file.get("uploaded_token")
                or file.get("token"),
                "file_name": name or file.get("name")}
    if isinstance(file, _Media):
        return {"media_ref": file.to_dict(),
                "file_name": name or file.name}
    if isinstance(file, Event):
        return {"media_ref": {"chat_id": file.chat_id,
                              "message_id": file.id,
                              "kind": file.media.kind if file.media
                              else None},
                "file_name": name}
    # Dragon _PyroMedia / Hotaru Attachment / Telethon event.file:
    # objects wrapping a media_ref or chat/message handle.
    _inner = getattr(file, "_media", None)
    if _inner is not None and not isinstance(file, (str, bytes)):
        _ref = _inner.to_dict() if hasattr(_inner, "to_dict") else {}
        for _k in ("chat_id", "message_id"):
            _v = getattr(file, _k, None)
            if _v:
                _ref[_k] = _v
        if _ref:
            return {"media_ref": _ref,
                    "file_name": name or getattr(file, "file_name", None)
                    or getattr(_inner, "name", None)}
    if type(file).__name__ in ("Attachment", "_Attachment", "File"):
        _ref = {}
        for _k in ("chat_id", "message_id", "id", "kind"):
            _v = getattr(file, _k, None)
            if _v:
                _ref[_k] = _v
        _mid = getattr(file, "message_id", None) or getattr(
            file, "id", None)
        if _mid:
            _ref["message_id"] = _mid
        if _ref.get("message_id"):
            return {"media_ref": _ref,
                    "file_name": name or getattr(file, "file_name", None)
                    or getattr(file, "name", None)}
        _path = getattr(file, "path", None) or getattr(
            file, "file_path", None)
        if _path:
            file = _path
    if isinstance(file, memoryview):
        return {"file_b64": base64.b64encode(file.tobytes()).decode(),
                "file_name": name or "file.bin"}
    if isinstance(file, str) and file.startswith("rcub:"):
        _parts = file.split(":")
        # rcub:<chat>:<msg>:<kind> handle from download_media
        try:
            return {"media_ref": {"chat_id": int(_parts[1]),
                                  "message_id": int(_parts[2]),
                                  "kind": _parts[3] if len(_parts) > 3
                                  else None},
                    "file_name": name}
        except Exception:
            pass
    # Raw TL Photo/Document/MessageMedia* objects by fields
    _cls = type(file).__name__
    if _cls in ("Photo", "Document", "MessageMediaPhoto",
                "MessageMediaDocument", "PhotoSize",
                "DocumentAttributeFilename"):
        _nested = getattr(file, "photo", None) or getattr(
            file, "document", None)
        _src = _nested if _nested is not None else file
        _ref = {"kind": "photo" if "Photo" in _cls else "document"}
        for _k in ("id", "access_hash", "file_reference", "dc_id"):
            _v = getattr(_src, _k, None)
            if _v is None and hasattr(_src, "_kwargs"):
                _v = _src._kwargs.get(_k)
            if _v is not None:
                _ref[_k] = base64.b64encode(_v).decode() \
                    if isinstance(_v, (bytes, bytearray)) else _v
        if _ref.get("id"):
            return {"media_ref": _ref, "file_name": name}
    if not isinstance(file, (str, os.PathLike, bytes, bytearray)) \
            and not hasattr(file, "read") \
            and not hasattr(file, "getvalue"):
        # Unknown object: honest error instead of fake repr path
        # (modules saw file_path="_PyroPhoto(...)" silently).
        if hasattr(file, "__fspath__"):
            file = os.fspath(file)
        else:
            raise TypeError(
                "unsupported file type %s: pass path/URL/bytes/"
                "file-like/media object" % type(file).__name__)
    cls_name = type(file).__name__
    if cls_name == "InputMediaWebPage":
        return {"webpage": {
            "url": _stub_field(file, "url"),
            "optional": bool(_stub_field(file, "optional")),
            "force_large_media": bool(
                _stub_field(file, "force_large_media")),
            "force_small_media": bool(
                _stub_field(file, "force_small_media"))}}
    if cls_name in ("InputMediaPhoto", "InputMediaDocument",
                    "InputMediaPhotoExternal",
                    "InputMediaDocumentExternal",
                    "InputMediaUploadedPhoto",
                    "InputMediaUploadedDocument", "InputPhoto",
                    "InputDocument"):
        return {"media_input": _raw_value(file), "file_name": name}
    if isinstance(file, (bytes, bytearray)):
        return {"file_b64": base64.b64encode(bytes(file)).decode(),
                "file_name": name or "file.bin"}
    if hasattr(file, "getvalue"):
        return {"file_b64": base64.b64encode(file.getvalue()).decode(),
                "file_name": name or getattr(file, "name", None)
                or "file.bin"}
    if hasattr(file, "read"):
        try:
            position = file.tell()
            file.seek(0)
        except Exception:
            position = None
        data = file.read()
        if position is not None:
            try:
                file.seek(position)
            except Exception:
                pass
        if isinstance(data, str):
            data = data.encode()
        return {"file_b64": base64.b64encode(data or b"").decode(),
                "file_name": name or getattr(file, "name", None)
                or "file.bin"}
    path = str(file or "")
    if path.startswith(("http://", "https://")):
        url_name = name or urlparse(path).path.rsplit("/", 1)[-1] or None
        return {"file_url": path, "file_name": url_name}
    return {"file_path": path,
            "file_name": name or os.path.basename(path) or None}


def _serialize_attribute(attribute):
    if isinstance(attribute, dict):
        return _jsonable(attribute)
    cls_name = type(attribute).__name__
    kind = re.sub(r"^DocumentAttribute", "", cls_name).lower()
    fields = {
        "video": ("duration", "w", "h", "preload_prefix_size",
                  "video_start_ts", "video_codec", "round_message",
                  "supports_streaming", "nosound"),
        "audio": ("duration", "title", "performer", "waveform",
                  "voice"),
        "sticker": ("alt", "stickerset", "mask_coords"),
        "customemoji": ("alt", "stickerset"),
        "filename": ("file_name",),
        "imagesize": ("w", "h"),
        "animated": (),
        "hasstickers": (),
    }.get(kind.replace("_", ""), ())
    args = getattr(attribute, "_args", ()) or ()
    kwargs = getattr(attribute, "_kwargs", {}) or {}
    out = {"type": kind}
    for index, field in enumerate(fields):
        value = kwargs.get(field)
        if value is None:
            value = getattr(attribute, field, None)
        if value is None and index < len(args):
            value = args[index]
        if value is not None:
            out[field] = _raw_value(value)
    for key, value in kwargs.items():
        if key not in out:
            out[key] = _raw_value(value)
    return out


def _seconds_of(value):
    if value is None or isinstance(value, bool):
        return value
    if hasattr(value, "total_seconds"):
        return int(value.total_seconds())
    if hasattr(value, "timestamp"):
        try:
            return int(value.timestamp())
        except Exception:
            return None
    return value


def _waveform_of(value):
    if value is None:
        return None
    if isinstance(value, (bytes, bytearray)):
        return base64.b64encode(bytes(value)).decode()
    if isinstance(value, (list, tuple)):
        return list(value)
    return _jsonable(value)


def _media_payload(file, kwargs=None, media_kind=None):
    """Full media block for send_file/edit/form: file fields +
    media_kind + attributes/thumb/mime/streaming/spoiler/ttl."""
    kwargs = kwargs or {}
    payload = _file_fields(file, kwargs)
    kind = media_kind or kwargs.get("media_kind") or "auto"
    if kwargs.get("voice_note"):
        kind = "voice"
    if kwargs.get("video_note"):
        kind = "video"
    payload.update({
        "media_kind": kind,
        "force_document": bool(kwargs.get("force_document")),
        "voice_note": bool(kwargs.get("voice_note")) or kind == "voice",
        "video_note": bool(kwargs.get("video_note")),
        "supports_streaming": kwargs.get("supports_streaming"),
        "mime_type": kwargs.get("mime_type"),
        "spoiler": bool(kwargs.get("spoiler")),
        "ttl": _seconds_of(kwargs.get("ttl")),
        "duration": _seconds_of(kwargs.get("duration")),
        "waveform": _waveform_of(kwargs.get("waveform")),
        "width": kwargs.get("width") or kwargs.get("w"),
        "height": kwargs.get("height") or kwargs.get("h"),
        "title": kwargs.get("title"),
        "performer": kwargs.get("performer"),
        "alt": kwargs.get("alt"),
        "attributes": [_serialize_attribute(a)
                       for a in (kwargs.get("attributes") or [])],
    })
    thumb = kwargs.get("thumb")
    if thumb is not None:
        payload["thumb"] = _file_fields(thumb, {})
    return payload


# Raw TL field table: positional args map to TL field order for the
# requests MCUB core + Эми's modules actually call (audits 04/09).
# Rust decodes kwargs by name; unknown requests still travel with
# args/kwargs and fail honestly as RCUB_UNSUPPORTED_RAW there.
_RAW_FIELDS = {
    ("account", "CheckUsernameRequest"): ("username",),
    ("account", "UpdateUsernameRequest"): ("username",),
    ("account", "UpdateProfileRequest"): ("first_name", "last_name",
                                         "about"),
    ("account", "UpdateStatusRequest"): ("offline",),
    ("account", "UpdateNotifySettingsRequest"): ("peer", "settings"),
    ("account", "ResetNotifySettingsRequest"): (),
    ("account", "GetNotifySettingsRequest"): ("peer",),
    ("bots", "CheckUsernameRequest"): ("username", "additional"),
    ("channels", "CheckUsernameRequest"): ("channel", "username"),
    ("channels", "UpdateUsernameRequest"): ("channel", "username"),
    ("channels", "CreateChannelRequest"): (
        "title", "about", "broadcast", "megagroup", "for_import",
        "geo_point", "address", "ttl_period", "forum"),
    ("channels", "DeleteChannelRequest"): ("channel",),
    ("channels", "InviteToChannelRequest"): ("channel", "users"),
    ("channels", "JoinChannelRequest"): ("channel",),
    ("channels", "LeaveChannelRequest"): ("channel",),
    ("channels", "EditTitleRequest"): ("channel", "title"),
    ("channels", "EditPhotoRequest"): ("channel", "photo"),
    ("channels", "EditAdminRequest"): ("channel", "user_id",
                                       "admin_rights", "rank"),
    ("channels", "EditBannedRequest"): ("channel", "participant",
                                        "banned_rights"),
    ("channels", "GetParticipantRequest"): ("channel", "participant"),
    ("channels", "GetParticipantsRequest"): ("channel", "filter",
                                             "offset", "limit", "hash"),
    ("channels", "GetFullChannelRequest"): ("channel",),
    ("channels", "ToggleAntiSpamRequest"): ("channel", "enabled"),
    ("channels", "DeleteHistoryRequest"): ("channel", "max_id",
                                           "for_everyone"),
    ("contacts", "ResolveUsernameRequest"): ("username",),
    ("contacts", "ResolvePhoneRequest"): ("phone",),
    ("contacts", "BlockRequest"): ("id", "my_stories_from"),
    ("contacts", "UnblockRequest"): ("id", "my_stories_from"),
    ("contacts", "SearchRequest"): ("q", "limit"),
    ("contacts", "DeleteContactsRequest"): ("id",),
    ("contacts", "GetBlockedRequest"): ("offset", "limit",
                                        "my_stories_from"),
    ("folders", "EditPeerFoldersRequest"): ("folder_peers",),
    ("messages", "CreateChatRequest"): ("users", "title", "ttl_period"),
    ("messages", "AddChatUserRequest"): ("chat_id", "user_id", "fwd_limit"),
    ("messages", "DeleteChatUserRequest"): ("chat_id", "user_id",
                                            "revoke_history"),
    ("messages", "ExportChatInviteRequest"): (
        "peer", "legacy_revoke_permanent", "request_needed",
        "expire_date", "usage_limit", "title"),
    ("messages", "CheckChatInviteRequest"): ("hash",),
    ("messages", "ImportChatInviteRequest"): ("hash",),
    ("messages", "GetStickerSetRequest"): ("stickerset", "hash"),
    ("messages", "GetCustomEmojiDocumentsRequest"): ("document_id",),
    ("messages", "SendReactionRequest"): ("peer", "msg_id", "reaction",
                                          "big", "add_to_recent"),
    ("messages", "GetFullChatRequest"): ("chat_id",),
    ("messages", "GetDiscussionMessageRequest"): ("peer", "msg_id"),
    ("messages", "GetHistoryRequest"): (
        "peer", "offset_id", "offset_date", "add_offset", "limit",
        "max_id", "min_id", "hash"),
    ("messages", "GetDialogsRequest"): (
        "offset_date", "offset_id", "offset_peer", "limit", "hash",
        "exclude_pinned", "folder_id"),
    ("messages", "GetCommonChatsRequest"): ("user_id", "max_id",
                                            "limit"),
    ("messages", "SendMessageRequest"): (
        "peer", "message", "no_webpage", "silent", "background",
        "clear_draft", "reply_to", "random_id", "reply_markup",
        "entities", "schedule_date", "send_as", "noforwards",
        "update_stickersets_order", "invert_media", "quick_reply_shortcut"),
    ("messages", "SendMediaRequest"): (
        "peer", "media", "message", "silent", "background", "clear_draft",
        "reply_to", "random_id", "reply_markup", "entities",
        "schedule_date", "send_as", "noforwards", "invert_media"),
    ("messages", "UploadMediaRequest"): ("peer", "media",
                                        "business_connection_id"),
    ("messages", "EditMessageRequest"): (
        "peer", "id", "no_webpage", "message", "media", "reply_markup",
        "entities", "schedule_date", "invert_media"),
    ("messages", "DeleteMessagesRequest"): ("id", "revoke"),
    ("messages", "DeleteHistoryRequest"): ("peer", "max_id", "just_clear",
                                           "revoke"),
    ("messages", "UnpinAllMessagesRequest"): ("peer", "top_msg_id"),
    ("messages", "UpdatePinnedMessageRequest"): ("peer", "id", "silent",
                                                 "unpin", "pm_oneside"),
    ("messages", "SetHistoryTTLRequest"): ("peer", "period"),
    ("messages", "CreateForumTopicRequest"): (
        "peer", "title", "icon_color", "icon_emoji_id", "random_id",
        "send_as"),
    ("messages", "EditForumTopicRequest"): (
        "peer", "topic_id", "title", "icon_emoji_id", "closed", "hidden"),
    ("messages", "GetForumTopicsRequest"): (
        "peer", "q", "offset_date", "offset_id", "offset_topic", "limit"),
    ("messages", "GetForumTopicsByIDRequest"): ("peer", "topics"),
    ("messages", "EditChatTitleRequest"): ("chat_id", "title"),
    ("messages", "EditChatAboutRequest"): ("peer", "about"),
    ("messages", "EditChatAdminRequest"): ("chat_id", "user_id",
                                           "is_admin"),
    ("messages", "EditChatPhotoRequest"): ("chat_id", "photo"),
    ("messages", "GetBotCallbackAnswerRequest"): (
        "peer", "msg_id", "data", "password"),
    ("messages", "SetBotCallbackAnswerRequest"): (
        "query_id", "message", "alert", "url", "cache_time"),
    ("messages", "EditInlineBotMessageRequest"): (
        "id", "no_webpage", "message", "media", "reply_markup",
        "entities", "invert_media", "rich_message"),
    ("messages", "ToggleDialogPinRequest"): ("peer", "pinned"),
    ("messages", "ReadHistoryRequest"): ("peer", "max_id"),
    ("messages", "GetMessagesViewsRequest"): ("peer", "id",
                                              "increment"),
    ("messages", "ForwardMessagesRequest"): (
        "from_peer", "id", "to_peer", "silent", "background",
        "with_my_score", "drop_author", "drop_media_captions",
        "random_id", "schedule_date", "send_as", "noforwards"),
    ("users", "GetSavedMusicRequest"): ("id", "offset", "limit",
                                         "hash"),
    ("users", "GetFullUserRequest"): ("id",),
    ("users", "GetUsersRequest"): ("id",),
    ("photos", "UploadProfilePhotoRequest"): ("file", "video",
                                              "video_start_ts", "bot"),
    ("photos", "DeletePhotosRequest"): ("id",),
    ("photos", "GetUserPhotosRequest"): ("user_id", "offset", "max_id",
                                         "limit"),
    ("help", "GetConfigRequest"): (),
    ("stickers", "GetStickerSetRequest"): ("stickerset", "hash"),
    ("functions", "PingRequest"): ("ping_id",),
}

_TL_TYPE_FIELDS = {
    "ChatAdminRights": ChatAdminRights._fields,
    "ChatBannedRights": ChatBannedRights._fields,
    "InputPeerNotifySettings": (
        "show_previews", "silent", "mute_until", "ios_sound",
        "android_sound", "other_sound", "stories_muted",
        "stories_hide_sender", "stories_ios_sound",
        "stories_android_sound", "stories_other_sound"),
    "ReactionEmoji": ("emoticon",),
    "ReactionCustomEmoji": ("document_id",),
    "ReactionPaid": (),
    "InputStickerSetId": ("id", "access_hash"),
    "InputStickerSetShortName": ("short_name",),
    "InputStickerSetAnimatedEmoji": (),
    "InputStickerSetDice": ("emoticon",),
    "InputFolderPeer": ("peer", "folder_id"),
    "InputChannel": ("channel_id", "access_hash"),
    "InputChannelEmpty": (),
    "InputUser": ("user_id", "access_hash"),
    "InputUserSelf": (),
    "InputPeerUser": ("user_id", "access_hash"),
    "InputPeerChat": ("chat_id",),
    "InputPeerChannel": ("channel_id", "access_hash"),
    "InputPeerSelf": (),
    "InputPeerEmpty": (),
    "InputNotifyPeer": ("peer",),
    "InputNotifyUsers": (),
    "InputNotifyChats": (),
    "InputMediaWebPage": ("url", "optional", "force_large_media",
                          "force_small_media"),
    "InputMediaPhoto": ("id", "spoiler", "ttl_seconds"),
    "InputMediaDocument": ("id", "spoiler", "ttl_seconds", "query"),
    "InputMediaPhotoExternal": ("url", "spoiler", "ttl_seconds"),
    "InputMediaDocumentExternal": ("url", "spoiler", "ttl_seconds"),
    "InputMediaUploadedPhoto": ("file", "stickers", "spoiler",
                                "ttl_seconds"),
    "InputMediaUploadedDocument": (
        "file", "mime_type", "attributes", "thumb", "stickers",
        "force_file", "spoiler", "ttl_seconds", "nosound_video"),
    "InputPhoto": ("id", "access_hash", "file_reference"),
    "InputDocument": ("id", "access_hash", "file_reference"),
    "InputFile": ("id", "parts", "name", "md5_checksum"),
    "InputFileBig": ("id", "parts", "name"),
    "InputWebDocument": ("url", "size", "mime_type", "attributes"),
    "InputChatUploadedPhoto": ("file", "video", "video_start_ts",
                               "video_emoji_markup"),
    "InputChatPhoto": ("id",),
    "InputReplyToMessage": (
        "reply_to_msg_id", "reply_to_peer_id", "quote_text",
        "quote_entities", "quote_offset", "reply_to_top_id"),
    "InputReplyToMonoForum": ("monoforum_peer_id",),
    "DocumentAttributeFilename": ("file_name",),
    "DocumentAttributeSticker": ("alt", "stickerset", "mask_coords"),
    "DocumentAttributeVideo": ("duration", "w", "h", "round_message",
                               "supports_streaming", "nosound"),
    "DocumentAttributeAudio": ("duration", "title", "performer",
                               "voice", "waveform"),
    "DocumentAttributeImageSize": ("w", "h"),
    "DocumentAttributeAnimated": (),
    "Poll": ("id", "question", "answers", "closed", "public_voters",
             "multiple_choice", "quiz", "close_period", "close_date"),
    "PollAnswer": ("text", "option"),
    "InputMediaPoll": ("poll", "correct_answers", "solution",
                       "solution_entities"),
    "KeyboardButtonSwitchInline": ("text", "query", "same_peer"),
    "ChannelParticipantsAdmins": (),
    "ChannelParticipantsBots": (),
    "ChannelParticipantsBanned": ("q",),
    "ChannelParticipantsKicked": ("q",),
    "ChannelParticipantsRecent": (),
    "ChannelParticipantsSearch": ("q",),
    "ChannelParticipantsContacts": ("q",),
    "ChannelParticipantsMentions": ("q", "top_msg_id"),
    # Rich page (inputRichMessage / pageBlock* / richText*): positional
    # args map to TL field order, nested blocks/texts serialize
    # recursively through _raw_value.
    "InputRichMessage": ("rtl", "noautolink", "blocks", "photos",
                         "documents", "users"),
    "InputRichMessageHTML": ("rtl", "noautolink", "html", "files"),
    "InputRichMessageMarkdown": ("rtl", "noautolink", "markdown",
                                 "files"),
    "InputRichFilePhoto": ("id", "photo"),
    "InputRichFileDocument": ("id", "document"),
    "RichMessage": ("rtl", "noautolink", "blocks", "photos",
                    "documents", "users"),
    "PageBlockUnsupported": (),
    "PageBlockTitle": ("text",),
    "PageBlockSubtitle": ("text",),
    "PageBlockAuthorDate": ("author", "published_date"),
    "PageBlockHeader": ("text",),
    "PageBlockSubheader": ("text",),
    "PageBlockParagraph": ("text",),
    "PageBlockPreformatted": ("text", "language"),
    "PageBlockFooter": ("text",),
    "PageBlockDivider": (),
    "PageBlockAnchor": ("name",),
    "PageBlockList": ("items",),
    "PageBlockBlockquote": ("text", "caption"),
    "PageBlockBlockquoteBlocks": ("blocks", "caption", "collapsed"),
    "PageBlockPullquote": ("text", "caption"),
    "PageBlockPhoto": ("photo_id", "caption", "url", "webpage_id",
                       "spoiler"),
    "PageBlockVideo": ("video_id", "caption", "spoiler"),
    "PageBlockCover": ("cover",),
    "PageBlockEmbed": ("url", "html", "poster_photo_id", "caption",
                       "full_width", "allow_scrolling", "w", "h"),
    "PageBlockEmbedPost": ("url", "webpage_id", "author_photo_id",
                           "author", "date", "blocks", "caption"),
    "PageBlockCollage": ("items", "caption"),
    "PageBlockSlideshow": ("items", "caption"),
    "PageBlockChannel": ("channel",),
    "PageBlockAudio": ("audio_id", "caption"),
    "PageBlockDocument": ("document_id", "caption", "spoiler"),
    "PageBlockKicker": ("text",),
    "PageBlockTable": ("title", "rows", "bordered", "striped"),
    "PageBlockOrderedList": ("items",),
    "PageBlockDetails": ("blocks", "title", "open"),
    "PageBlockRelatedArticles": ("title", "articles"),
    "PageBlockMap": ("geo", "zoom", "w", "h", "caption"),
    "InputPageBlockMap": ("geo", "zoom", "w", "h", "caption"),
    "PageBlockHeading1": ("text",),
    "PageBlockHeading2": ("text",),
    "PageBlockHeading3": ("text",),
    "PageBlockHeading4": ("text",),
    "PageBlockHeading5": ("text",),
    "PageBlockHeading6": ("text",),
    "PageBlockMath": ("source",),
    "PageBlockThinking": ("text",),
    "PageBlockButtonRow": ("align_left", "align_center",
                           "align_right", "buttons"),
    "PageButton": ("text", "type", "style"),
    "RichButtonStyle": ("bg_primary", "bg_danger", "bg_success",
                        "bg_link"),
    "PageCaption": ("text", "credit"),
    "PageListItemText": ("text", "checkbox", "checked"),
    "PageListItemBlocks": ("blocks", "checkbox", "checked"),
    "PageListOrderedItemText": ("num", "text", "checkbox", "checked"),
    "PageListOrderedItemBlocks": ("num", "blocks", "checkbox",
                                  "checked"),
    "PageTableRow": ("cells",),
    "PageTableCell": ("text", "header", "align_center", "align_right",
                      "valign_middle", "valign_bottom", "colspan",
                      "rowspan"),
    "PageRelatedArticle": ("url", "webpage_id", "title", "description",
                           "photo_id", "author", "published_date"),
    "TextEmpty": (),
    "TextPlain": ("text",),
    "TextBold": ("text",),
    "TextItalic": ("text",),
    "TextUnderline": ("text",),
    "TextStrike": ("text",),
    "TextFixed": ("text",),
    "TextSpoiler": ("text",),
    "TextMarked": ("text",),
    "TextSubscript": ("text",),
    "TextSuperscript": ("text",),
    "TextConcat": ("texts",),
    "TextUrl": ("text", "url", "webpage_id"),
    "TextEmail": ("text", "email"),
    "TextPhone": ("text", "phone"),
    "TextAnchor": ("text", "name"),
    "TextMentionName": ("text", "user_id"),
    "TextCustomEmoji": ("document_id", "alt"),
    "TextImage": ("document_id", "w", "h"),
    "TextMath": ("source",),
    "TextButton": ("text", "type", "style"),
    "GeoPoint": ("long", "lat", "access_hash", "accuracy_radius"),
    "InputGeoPoint": ("lat", "long", "accuracy_radius"),
}


def _raw_namespace(module):
    parts = str(module or "").split(".")
    if "functions" in parts:
        index = parts.index("functions")
        if index + 1 < len(parts):
            return parts[index + 1]
    return parts[-1] if parts else ""


def _stub_fields_dict(value):
    """Stub/real TLObject -> {field: raw_value} by field table."""
    cls_name = type(value).__name__
    namespace = _raw_namespace(type(value).__module__) \
        if ".functions" in type(value).__module__ else None
    fields = _tl_fields_for(cls_name, namespace) \
        or getattr(type(value), "_fields", ()) or ()
    args = getattr(value, "_args", ()) or ()
    kwargs = getattr(value, "_kwargs", {}) or {}
    own = vars(value)
    out = {}
    for index, field in enumerate(fields):
        if field in own and field not in ("_args", "_kwargs"):
            # Mutations after construction are the truth.
            out[field] = _raw_value(own[field])
        elif field in kwargs:
            out[field] = _raw_value(kwargs[field])
        elif index < len(args):
            out[field] = _raw_value(args[index])
        elif field in own and own[field] is not None:
            # __dict__ only: _Stub.__getattr__ invents a stub for any
            # missing attribute, which must not serialize as a field.
            out[field] = _raw_value(own[field])
        elif "_args" not in own \
                and getattr(value, field, None) is not None:
            out[field] = _raw_value(getattr(value, field))
    for key, item in kwargs.items():
        if key not in out:
            out[key] = _raw_value(item)
    if not out and not args and not kwargs:
        for key, item in vars(value).items():
            if not key.startswith("_"):
                out[key] = _raw_value(item)
    return out


def _raw_value(value):
    if value is None or isinstance(value, (bool, int, float, str)):
        return value
    if isinstance(value, (bytes, bytearray)):
        return {"__bytes_b64__": base64.b64encode(bytes(value)).decode()}
    if isinstance(value, Entity):
        return {"__entity__": value.chat_id,
                "access_hash": value.access_hash, "kind": value.kind}
    if isinstance(value, Dialog):
        return {"__entity__": value.id, "kind": value.entity.kind}
    if isinstance(value, (PeerUser, PeerChat, PeerChannel)):
        return {"__entity__": _chat_id_from_ref(value)}
    if isinstance(value, (InputPeerUser, InputPeerChat, InputPeerChannel)):
        return {"__entity__": _chat_id_from_ref(value),
                "access_hash": getattr(value, "access_hash", None),
                "kind": value.kind,
                "__stub__": type(value).__name__}
    if isinstance(value, Event):
        return {"__message__": value.id, "chat_id": value.chat_id}
    if isinstance(value, _UploadedFile):
        return {"__uploaded__": value.token, "uploaded_token": value.token,
                "id": value.id, "name": value.name, "path": value.path}
    if isinstance(value, _Media):
        return {"__media__": value.to_dict()}
    if isinstance(value, _MessageEntity):
        return {"__stub__": type(value).__name__,
                "fields": value.to_dict()}
    if isinstance(value, (ChatAdminRights, ChatBannedRights)):
        return {"__stub__": type(value).__name__,
                "fields": value.to_dict()}
    if isinstance(value, (list, tuple, set)):
        return [_raw_value(v) for v in value]
    if isinstance(value, dict):
        return {str(k): _raw_value(v) for k, v in value.items()}
    if isinstance(value, (datetime.datetime, datetime.date)):
        return _schedule_value(value) if isinstance(
            value, datetime.datetime) else value.isoformat()
    if isinstance(value, pathlib.PurePath):
        return str(value)
    cls_name = type(value).__name__
    if isinstance(value, _TLObject) \
            or cls_name in _TL_TYPE_FIELDS or cls_name in _ENTITY_FIELDS \
            or hasattr(value, "_args") or hasattr(value, "_kwargs") \
            or "telethon" in type(value).__module__ \
            or "herokutl" in type(value).__module__ \
            or "hikkatl" in type(value).__module__ \
            or "ataraxiatl" in type(value).__module__ \
            or "elystl" in type(value).__module__ \
            or "pixelazertl" in type(value).__module__:
        return {"__stub__": cls_name,
                "module": type(value).__module__,
                "args": [_raw_value(a)
                         for a in getattr(value, "_args", ()) or ()],
                "kwargs": {k: _raw_value(v) for k, v in
                           (getattr(value, "_kwargs", {}) or {}).items()},
                "fields": _stub_fields_dict(value)}
    return _jsonable(value)


def _raw_request_payload(request):
    """client(Request(...)) -> RPC action with positional args mapped
    to TL field names (kwargs win), namespace parsed exactly."""
    name = type(request).__name__
    module = type(request).__module__
    namespace = _raw_namespace(module)
    args = list(getattr(request, "_args", ()) or ())
    kwargs = dict(getattr(request, "_kwargs", {}) or {})
    if not args and not kwargs:
        # Real Telethon TLObject: fields are named attributes.
        fields = _tl_fields_for(name, namespace)
        for field in fields:
            if getattr(request, field, None) is not None:
                kwargs[field] = getattr(request, field)
        if not kwargs:
            kwargs = {k: v for k, v in vars(request).items()
                      if not k.startswith("_")}
    merged = {}
    fields = _tl_fields_for(name, namespace)
    for index, field in enumerate(fields):
        if index < len(args):
            merged[field] = args[index]
    merged.update(kwargs)
    for _k, _v in vars(request).items():
        if not _k.startswith("_"):
            merged[_k] = _v
    return {
        "kind": "raw",
        "request": name,
        "module": module,
        "namespace": namespace,
        "args": [_raw_value(a) for a in args],
        "kwargs": {k: _raw_value(v) for k, v in merged.items()},
        "fields": list(fields),
    }


def _participant_from_result(value):
    """channels participant dict -> namespace with real rights
    objects (ChatAdminRights/ChatBannedRights), like Telethon."""
    if not isinstance(value, dict):
        return value
    fields = {}
    for key, item in value.items():
        if key == "admin_rights" and isinstance(item, dict):
            fields[key] = ChatAdminRights.from_value(item)
        elif key == "banned_rights" and isinstance(item, dict):
            fields[key] = ChatBannedRights.from_value(item)
        elif key == "peer" and isinstance(item, dict):
            peer_cls = {"PeerUser": PeerUser, "PeerChat": PeerChat,
                        "PeerChannel": PeerChannel}.get(
                            item.get("type"), PeerUser)
            fields[key] = peer_cls(item.get("id") or 0)
        elif isinstance(item, (dict, list)):
            fields[key] = _raw_result(item)
        else:
            fields[key] = item
    return types.SimpleNamespace(**fields)


def _raw_result(result):
    """Wrap a raw-TL RPC result in Telethon-shaped objects: chats/
    users -> Entity, messages -> Event, documents -> Document,
    nested dicts -> namespace with __tl_type__."""
    if isinstance(result, list):
        return [_raw_result(item) for item in result]
    if not isinstance(result, dict):
        return result
    if result.get("__entity__") is not None or (
            result.get("chat_id") is not None
            and result.get("kind") in ("user", "chat", "channel")
            and "id" in result):
        return Entity.from_dict(result)
    fields = {}
    for key, value in result.items():
        if key in ("__raw__",):
            continue
        if key == "__type__":
            fields["__tl_type__"] = value
        elif key == "peer" and isinstance(value, dict):
            peer_cls = {"PeerUser": PeerUser, "PeerChat": PeerChat,
                        "PeerChannel": PeerChannel}.get(
                            value.get("type"), PeerUser)
            fields[key] = peer_cls(value.get("id") or 0)
        elif key in ("users", "chats") and isinstance(value, list):
            fields[key] = [Entity.from_dict(v) if isinstance(v, dict)
                           else v for v in value]
        elif key == "messages":
            fields[key] = _messages_from_result(value)
        elif key == "documents" and isinstance(value, list):
            fields[key] = [
                Document(v, v.get("kind") or "document")
                if isinstance(v, dict) else v for v in value]
        elif key == "photos" and isinstance(value, list):
            fields[key] = [
                Photo(v, "photo") if isinstance(v, dict) else v
                for v in value]
        elif key in ("document", "sticker", "photo", "video",
                     "music") and isinstance(value, dict):
            fields[key] = _media_from_value(value) \
                if key in ("photo", "video") else Document(
                    value, value.get("kind") or "document")
        elif key == "media" and isinstance(value, dict):
            fields[key] = _message_media_from_value(value)
        elif key in ("user", "chat", "channel") \
                and isinstance(value, dict):
            fields[key] = Entity.from_dict(value)
        elif key in ("my_results", "results") \
                and isinstance(value, list):
            fields[key] = [
                {"PeerUser": PeerUser, "PeerChat": PeerChat,
                 "PeerChannel": PeerChannel}.get(
                     v.get("type"), PeerUser)(v.get("id") or 0)
                if isinstance(v, dict) else v for v in value]
        elif key == "participants" and isinstance(value, list):
            fields[key] = [_participant_from_result(v)
                           for v in value]
        elif key == "participant" and isinstance(value, dict):
            fields[key] = _participant_from_result(value)
        elif isinstance(value, (dict, list)):
            fields[key] = _raw_result(value)
        else:
            fields[key] = value
    type_name = result.get("__type__") or result.get("__stub__")
    if type_name:
        cls = _tl_type_class(str(type_name))
        if cls is not Event:
            obj = cls(**{k: v for k, v in fields.items()
                         if k != "__tl_type__"})
            obj.__tl_type__ = str(type_name)
            return obj
    return types.SimpleNamespace(**fields)


# --------------------------------------------------------------------------
# MCUB contract foundations (audit_full/07 P0): real exception classes
# (except CallInsecure must work), core.lib.types markers for
# isinstance, core.lib.rich_buttons port, core.lib.time.cache.TTLCache,
# core_inline.handlers.InlineHandlers. Missing MCUB API must fail at
# import time, never as a truthy stub.
# --------------------------------------------------------------------------

class CallInsecure(Exception):
    """Raised when a module attempts to access protected core
    internals (core.lib.utils.exceptions.CallInsecure)."""

    def __init__(self, name, module_name=None):
        self.name = name
        self.module_name = module_name
        if module_name:
            message = ("Module '%s' attempted insecure access to '%s'"
                       % (module_name, name))
        else:
            message = "Insecure access to protected core attribute '%s'" % name
        super().__init__(message)


class CommandConflictError(Exception):
    def __init__(self, message, conflict_type=None, command=None):
        super().__init__(message)
        self.conflict_type = conflict_type
        self.command = command


class McubTelethonError(Exception):
    pass


class _KernelType:
    """core.lib.types.Kernel marker: isinstance(kernel, Kernel)."""


class _ClientType:
    """core.lib.types.Client marker: isinstance(client, Client)."""


class _RegisterType:
    """core.lib.types.Register marker."""


_RICH_BUTTON_STYLES = frozenset({"primary", "danger", "success", "link"})
_RICH_BUTTON_ALIGNMENTS = frozenset({"left", "center", "right"})
_RICH_BUTTON_ATTRS = {
    "callback_data": frozenset({"data", "requires-password"}),
    "url": frozenset({"url"}),
    "web_app": frozenset({"url"}),
    "switch_inline_query": frozenset({"query"}),
    "switch_inline_query_current_chat": frozenset({"query"}),
    "copy_text": frozenset({"text"}),
    "disabled": frozenset(),
    "game": frozenset(),
}


class RichCallbackButton:
    __slots__ = ("text", "token", "style")

    def __init__(self, text, token, style=None):
        self.text = text
        self.token = token
        self.style = style

    def __eq__(self, other):
        return (type(other) is RichCallbackButton
                and (self.text, self.token, self.style)
                == (other.text, other.token, other.style))

    def __repr__(self):
        return "RichCallbackButton(%r, %r, style=%r)" % (
            self.text, self.token, self.style)


class RichPageButton:
    __slots__ = ("text", "type", "attrs", "style")

    def __init__(self, text, type, attrs=None, style=None):
        self.text = text
        self.type = type
        self.attrs = attrs
        self.style = style

    def __eq__(self, other):
        return (type(other) is RichPageButton
                and (self.text, self.type, self.attrs, self.style)
                == (other.text, other.type, other.attrs, other.style))

    def __repr__(self):
        return "RichPageButton(%r, %r, attrs=%r, style=%r)" % (
            self.text, self.type, self.attrs, self.style)


class RichButtonRow:
    __slots__ = ("buttons", "align")

    def __init__(self, buttons, align="center"):
        self.buttons = tuple(buttons)
        self.align = align

    def __eq__(self, other):
        return (type(other) is RichButtonRow
                and self.buttons == other.buttons
                and self.align == other.align)

    def __repr__(self):
        return "RichButtonRow(%r, align=%r)" % (self.buttons, self.align)


def validate_rich_button(text, token, style=None):
    if not isinstance(text, str) or not text:
        raise ValueError("rich button text must be a non-empty string")
    if not isinstance(token, str) or not 1 <= len(token.encode("utf-8")) <= 64:
        raise ValueError("rich callback token must be 1..64 UTF-8 bytes")
    if style is not None and style not in _RICH_BUTTON_STYLES:
        raise ValueError(
            "rich button style must be one of: primary, danger, success, link")


def _render_rich_button_tag(button_type, text, attrs, style):
    style_attr = ' style="%s"' % _html.escape(style, quote=True) if style else ""
    attrs_html = "".join(
        ' %s="%s"' % (name, _html.escape(value, quote=True))
        for name, value in attrs.items())
    return '<tg-button type="%s"%s%s>%s</tg-button>' % (
        _html.escape(button_type, quote=True), attrs_html, style_attr,
        _html.escape(text, quote=True))


def render_rich_button(button):
    validate_rich_button(button.text, button.token, button.style)
    return _render_rich_button_tag(
        "callback_data", button.text, {"data": button.token}, button.style)


def validate_rich_page_button(button):
    validate_rich_button(button.text, "x", button.style)
    if button.type not in _RICH_BUTTON_ATTRS:
        raise ValueError(
            "unsupported rich page-button type: %s" % button.type)
    attrs = button.attrs or {}
    if not isinstance(attrs, dict) or set(attrs) - _RICH_BUTTON_ATTRS[button.type]:
        raise ValueError(
            "invalid attributes for rich page-button type: %s" % button.type)
    for name, value in attrs.items():
        if not isinstance(value, str):
            raise TypeError(
                "rich page-button attribute %s must be a string" % name)
    if button.type in ("url", "web_app"):
        if not attrs.get("url", "").startswith(("https://", "tg://")):
            raise ValueError("rich page-button URL must use https:// or tg://")
    if button.type == "callback_data":
        validate_rich_button(button.text, attrs.get("data", ""), button.style)


def render_rich_page_button(button):
    validate_rich_page_button(button)
    return _render_rich_button_tag(
        button.type, button.text, button.attrs or {}, button.style)


def normalize_rich_buttons(rich_buttons):
    """Normalize rich callback specs into validated page-button rows
    (port of core/lib/rich_buttons.py)."""
    if isinstance(rich_buttons, RichButtonRow):
        rows = [rich_buttons]
    elif isinstance(rich_buttons, (list, tuple)):
        if not rich_buttons:
            raise ValueError("rich_buttons cannot be empty")
        if all(isinstance(b, (RichCallbackButton, RichPageButton))
               for b in rich_buttons):
            rows = [RichButtonRow(tuple(rich_buttons))]
        else:
            rows = list(rich_buttons)
    else:
        raise TypeError("rich_buttons must be rich button specs or rows")
    normalized = []
    for row in rows:
        if isinstance(row, RichButtonRow):
            buttons, align = row.buttons, row.align
        elif isinstance(row, (list, tuple)):
            buttons, align = tuple(row), "center"
        else:
            raise TypeError("rich_buttons accepts only Button.rich.inline specs")
        if not buttons:
            raise ValueError("rich button rows cannot be empty")
        if len(buttons) > 8:
            raise ValueError("rich button rows support at most 8 buttons")
        if align not in _RICH_BUTTON_ALIGNMENTS:
            raise ValueError("rich button row align must be left, center or right")
        if not all(isinstance(b, (RichCallbackButton, RichPageButton))
                   for b in buttons):
            raise TypeError("rich_buttons accepts only Button.rich.inline specs")
        for button in buttons:
            if isinstance(button, RichCallbackButton):
                validate_rich_button(button.text, button.token, button.style)
            else:
                validate_rich_page_button(button)
        normalized.append(RichButtonRow(tuple(buttons), align=align))
    return normalized


def render_rich_buttons(rows):
    return "\n".join(
        '<tg-button-row align="%s">%s</tg-button-row>' % (
            _html.escape(row.align, quote=True),
            "".join(render_rich_button(b)
                    if isinstance(b, RichCallbackButton)
                    else render_rich_page_button(b) for b in row.buttons))
        for row in rows)


def append_rich_buttons(html, rich_buttons):
    if not isinstance(html, str):
        raise TypeError("rich_text must be a string when rich_buttons are used")
    return "%s\n%s" % (html, render_rich_buttons(
        normalize_rich_buttons(rich_buttons)))


class TTLCache:
    """core.lib.time.cache.TTLCache: bounded cache, lazy expiry."""

    def __init__(self, max_size=1000, ttl=300):
        self._max_size = max(1, int(max_size))
        self._ttl = ttl
        self._data = {}
        self._expires = {}

    def set(self, key, value, ttl=None):
        self._cleanup_expired()
        if key not in self._data and len(self._data) >= self._max_size:
            oldest = next(iter(self._data))
            self._data.pop(oldest, None)
            self._expires.pop(oldest, None)
        self._data[key] = value
        effective = self._ttl if ttl is None else ttl
        if effective:
            self._expires[key] = time.time() + float(effective)
        else:
            self._expires.pop(key, None)

    def get(self, key, default=None):
        exp = self._expires.get(key)
        if exp is not None and time.time() >= exp:
            self.delete(key)
            return default
        return self._data.get(key, default)

    def delete(self, key):
        self._expires.pop(key, None)
        self._data.pop(key, None)

    remove = delete

    def clear(self):
        self._data.clear()
        self._expires.clear()

    def size(self):
        self._cleanup_expired()
        return len(self._data)

    def _cleanup_expired(self):
        now = time.time()
        for key in [k for k, exp in self._expires.items() if now >= exp]:
            self.delete(key)

    def __contains__(self, key):
        return self.get(key, _UNSET) is not _UNSET

    def __len__(self):
        return self.size()


class InlineHandlers:
    """core_inline.handlers.InlineHandlers (form lookup slice).

    The original resolves rich-edit targets through
    kernel.cache.get(form_id); forms themselves are owned by Rust in
    RCUB, so only the lookup/registration surface is real here.
    Anything else raises AttributeError instead of stubbing."""

    BTN_URL_PREFIX = "tg://btn/"

    def __init__(self, kernel=None, bot_client=None):
        self.kernel = kernel
        self.bot_client = bot_client

    def _cache(self):
        kernel = self.kernel
        cache = getattr(kernel, "cache", None)
        if cache is None:
            cache = _KERNEL.cache
        return cache

    def get_inline_form(self, form_id):
        return self._cache().get(form_id)

    def register_inline_form(self, form_id, form_data, ttl=200):
        self._cache().set(form_id, form_data, ttl=ttl)
        return form_id

    store_inline_form = register_inline_form




def _inline_id_obj(dc_id, msg_id, access_hash, owner_id=None):
    types_mod = sys.modules.get("telethon.tl.types")
    name = ("InputBotInlineMessageID64" if owner_id is not None
            else "InputBotInlineMessageID")
    cls = getattr(types_mod, name, None) if types_mod else None
    fields = {"dc_id": dc_id, "id": msg_id, "access_hash": access_hash}
    if owner_id is not None:
        fields["owner_id"] = owner_id
    if cls is not None:
        try:
            return cls(**fields)
        except Exception:
            pass
    obj = types.SimpleNamespace(**fields)
    obj.__tl_type__ = name
    return obj


def _decode_bot_api_inline_message_id(value):
    """Bot API inline_message_id: urlsafe-base64 of
    struct "<iiiq" (dc_id, message_id, peer_id, access_hash)."""
    try:
        import struct
        raw = base64.urlsafe_b64decode(
            value + "=" * (-len(value) % 4))
        if len(raw) != 20:
            return None
        dc_id, msg_id, peer_id, access_hash = struct.unpack(
            "<iiiq", raw)
    except Exception:
        return None
    return _inline_id_obj(dc_id, msg_id, access_hash,
                          owner_id=peer_id)


def _normalize_inline_message_id(value):
    """core.lib.types.inline_message._normalize_inline_message_id:
    "dc:id:hash" -> InputBotInlineMessageID, "dc:owner:id:hash" ->
    InputBotInlineMessageID64, Bot API base64 -> 64-bit variant."""
    if value is None or not isinstance(value, str):
        return value
    parts = value.split(":")
    if len(parts) in (3, 4):
        try:
            numbers = [int(part) for part in parts]
        except ValueError:
            numbers = None
        if numbers is not None:
            if len(numbers) == 3:
                dc_id, msg_id, access_hash = numbers
                return _inline_id_obj(dc_id, msg_id, access_hash)
            dc_id, owner_id, msg_id, access_hash = numbers
            return _inline_id_obj(dc_id, msg_id, access_hash,
                                  owner_id=owner_id)
    return _decode_bot_api_inline_message_id(value) or value


def _serialize_inline_message_id(value):
    if value is None or isinstance(value, str):
        return value
    dc_id = getattr(value, "dc_id", None)
    msg_id = getattr(value, "id", None)
    access_hash = getattr(value, "access_hash", None)
    if dc_id is None or msg_id is None or access_hash is None:
        return value
    owner_id = getattr(value, "owner_id", None)
    if owner_id is not None:
        return "%s:%s:%s:%s" % (dc_id, owner_id, msg_id, access_hash)
    return "%s:%s:%s" % (dc_id, msg_id, access_hash)


def is_inline_message_id(value):
    return type(value).__name__ in (
        "InputBotInlineMessageID", "InputBotInlineMessageID64",
        "InputBotInlineMessageIDOld") or getattr(
            value, "__tl_type__", None) in (
                "InputBotInlineMessageID",
                "InputBotInlineMessageID64")

class _ClientProxy(_ClientType):
    """Telethon-shaped client backed by Rust RPC: every call executes on
    the real grammers client in main.rs and returns real ids/entities/
    messages. Unknown methods raise NotImplementedError instead of
    faking success with Entity(0)."""

    def __init__(self):
        self._warned = set()

    @property
    def tg_id(self):
        return _STATE.owner_id or 0

    @property
    def parse_mode(self):
        return _STATE.client_parse_mode

    @parse_mode.setter
    def parse_mode(self, value):
        _STATE.client_parse_mode = _parse_mode_value(
            {"parse_mode": value})

    def set_parse_mode(self, value):
        self.parse_mode = value
        return _STATE.client_parse_mode

    @property
    def convert_emoji(self):
        return _STATE.convert_emoji

    @convert_emoji.setter
    def convert_emoji(self, value):
        _STATE.convert_emoji = bool(value) if value is not None else None

    def _collector(self):
        return _CURRENT.get()

    async def send_message(self, entity, message="", *args, **kwargs):
        if args and not message:
            message = args[0]
        text = message or kwargs.get("caption") or ""
        file = kwargs.get("file")
        if file is not None:
            return await self.send_file(
                entity, file, caption=text, **{
                    k: v for k, v in kwargs.items()
                    if k not in ("file", "caption")})
        spec = _msg_spec(text, kwargs)
        result = await _rpc({
            "kind": "send_message", **_peer_ref_fields(entity),
            **spec,
            "buttons": _normalize_buttons(
                kwargs.get("buttons") or kwargs.get("reply_markup")),
            "buttons_set": kwargs.get("buttons") is not None
            or kwargs.get("reply_markup") is not None,
        })
        sent = _event_from_dict(result, self._collector())
        return sent or Event(text=_text_of(text),
                             chat_id=_chat_id_from_ref(entity) or 0,
                             collector=self._collector())

    async def send_album(self, entity, files, caption="",
                         **kwargs):
        return await self.send_file(
            entity, list(files), caption=caption, **kwargs)

    async def safe_send_message(self, entity, message="",
                                *args, **kwargs):
        # Telethon safe_send_message: split overlong text.
        text = _text_of(message or (args[0] if args else ""))
        if len(text) <= 4096:
            return await self.send_message(
                entity, text, **kwargs)
        sent = None
        for start in range(0, len(text), 4096):
            sent = await self.send_message(
                entity, text[start:start + 4096], **kwargs)
        return sent

    async def edit_message(self, entity, message=None, text=None,
                           *args, **kwargs):
        if isinstance(entity, Event) and message is None:
            entity, message = entity.chat_id, entity
        if text is None and isinstance(message, str):
            text, message = message, None
        if text is None and args:
            text = args[0]
        keep_text = False
        if text is None:
            text = kwargs.get("caption")
            if text is None:
                keep_text = True
                text = message.text if isinstance(message, Event) else ""
        message_id = message.id if isinstance(message, Event) else message
        spec = _msg_spec(text, kwargs)
        action = {
            "kind": "edit_message", **_peer_ref_fields(entity),
            "message_id": int(message_id or 0), **spec,
            "keep_text": keep_text,
            "buttons": _normalize_buttons(
                kwargs.get("buttons") or kwargs.get("reply_markup")),
            "buttons_set": kwargs.get("buttons") is not None
            or kwargs.get("reply_markup") is not None,
        }
        if kwargs.get("file") is not None:
            action["file"] = _media_payload(kwargs["file"], kwargs)
            action.update(action["file"])
        result = await _rpc(action)
        return _event_from_dict(result, self._collector()) or Event(
            text=_text_of(text), chat_id=_chat_id_from_ref(entity) or 0,
            message_id=int(message_id or 0), collector=self._collector())

    async def send_rich_message(self, entity, html=None, text=None,
                                **kwargs):
        rich = _rich_payload(html=html, text=text, kwargs=kwargs)
        spec = _msg_spec(html or text or "", kwargs)
        result = await _rpc({
            "kind": "send_rich_message", **_peer_ref_fields(entity),
            **spec, "rich": rich,
            "buttons": _normalize_buttons(
                kwargs.get("buttons") or kwargs.get("rich_buttons")),
        })
        return _event_from_dict(result, self._collector()) or Event(
            text=str(text or ""), chat_id=_chat_id_from_ref(entity) or 0,
            collector=self._collector())

    async def edit_rich_message(self, entity, message=None, html=None,
                                text=None, **kwargs):
        if isinstance(entity, Event) and message is None:
            entity, message = entity.chat_id, entity
        message_id = message.id if isinstance(message, Event) else message
        rich = _rich_payload(html=html, text=text, kwargs=kwargs)
        result = await _rpc({
            "kind": "edit_rich_message", **_peer_ref_fields(entity),
            "message_id": int(message_id or 0),
            "inline_message_id": kwargs.get("inline_message_id"),
            "rich": rich,
            "buttons": _normalize_buttons(
                kwargs.get("buttons") or kwargs.get("rich_buttons")),
            "link_preview": kwargs.get("link_preview", True) is not False,
        })
        return _event_from_dict(result, self._collector()) or Event(
            text=str(text or ""), chat_id=_chat_id_from_ref(entity) or 0,
            message_id=int(message_id or 0), collector=self._collector())

    async def get_rich_message(self, entity, message_id=None, **kwargs):
        result = await _rpc({
            "kind": "get_rich_message", **_peer_ref_fields(entity),
            "message_id": int(message_id or kwargs.get("id") or 0)})
        if isinstance(result, dict) and (
                result.get("rich_message") is not None
                or result.get("blocks") is not None):
            return _rich_from_value(
                result.get("rich_message") or result)
        return _raw_result(result)

    async def get_me(self):
        try:
            me = Entity.from_dict(await _rpc({"kind": "get_me"}))
            if me.id:
                _STATE.owner_id = me.id
            return me
        except Exception:
            return Entity(_STATE.owner_id or 0, first_name="me")

    async def get_entity(self, entity, *args, **kwargs):
        if isinstance(entity, (list, tuple)):
            return [await self.get_entity(item) for item in entity]
        if isinstance(entity, Entity) and entity.id \
                and (entity.username or entity.title
                     or entity.first_name):
            return entity
        if isinstance(entity, str) and entity in ("me", "self"):
            return await self.get_me()
        chat_id = _chat_id_from_ref(entity)
        if chat_id and chat_id in _STATE.entity_cache \
                and not kwargs.get("force"):
            cached = _STATE.entity_cache[chat_id]
            if cached.username or cached.title or cached.first_name:
                return cached
        fields = _peer_ref_fields(entity)
        if "invalid_entity" in fields:
            raise _cannot_find(entity)
        result = await _rpc({"kind": "get_entity", **fields})
        resolved = Entity.from_dict(result)
        if not resolved.id:
            raise _cannot_find(entity)
        return resolved

    async def get_input_entity(self, entity, *args, **kwargs):
        if isinstance(entity, (InputPeerUser, InputPeerChat,
                               InputPeerChannel)):
            return entity
        resolved = await self.get_entity(entity)
        return resolved.input_entity

    async def get_peer_id(self, entity, *args, **kwargs):
        chat_id = _chat_id_from_ref(entity)
        if chat_id:
            return chat_id
        return (await self.get_entity(entity)).chat_id

    async def get_messages(self, entity, *args, **kwargs):
        """Telethon get_messages: TotalList with .total; limit=0 is a
        count-only query (empty list, real total), filter/search/
        from_user/min_id/max_id/offset_date/reply_to go to the server
        (messages.search / getReplies), not a local substring scan."""
        ids = kwargs.get("ids")
        if ids is not None:
            single = isinstance(ids, int)
            result = await _rpc({
                "kind": "get_messages", **_peer_ref_fields(entity),
                "message_ids": [ids] if single else list(ids)})
            messages = _messages_from_result(result, self._collector())
            if single:
                return messages[0] if messages else None
            total = result.get("total") if isinstance(result, dict) \
                else None
            return TotalList(messages, total)
        if "limit" in kwargs:
            limit = kwargs.get("limit")
        elif args:
            limit = args[0]
        else:
            limit = 1
        # Telethon: limit=None means "all" (sidecar cap 1000/page RPC;
        # Rust paginates), limit=0 means count only.
        result = await _rpc({
            "kind": "iter_messages", **_peer_ref_fields(entity),
            "limit": None if limit is None else int(limit),
            "offset_id": int(kwargs.get("offset_id") or 0),
            "offset_date": _schedule_value(kwargs.get("offset_date")),
            "min_id": int(kwargs.get("min_id") or 0),
            "max_id": int(kwargs.get("max_id") or 0),
            "search": kwargs.get("search"),
            "filter": _filter_name(kwargs.get("filter")),
            "from_user": _peer_ref_fields(kwargs["from_user"])
            if kwargs.get("from_user") is not None else None,
            "reply_to": kwargs.get("reply_to"),
            "reverse": bool(kwargs.get("reverse"))})
        messages = _messages_from_result(result, self._collector())
        total = result.get("total") if isinstance(result, dict) else None
        return TotalList(messages, total)

    def iter_messages(self, entity, *args, **kwargs):
        if "limit" not in kwargs and not args:
            kwargs["limit"] = None
        return _AsyncIter(
            lambda: self.get_messages(entity, *args, **kwargs))

    async def get_dialogs(self, *args, **kwargs):
        limit = kwargs.get("limit")
        if limit is None and args:
            limit = args[0]
        result = await _rpc({
            "kind": "iter_dialogs",
            "limit": int(limit) if limit else 1000,
            "folder": kwargs.get("folder"),
            "folder_id": kwargs.get("folder_id"),
            "archived": kwargs.get("archived"),
            "offset_date": _schedule_value(kwargs.get("offset_date")),
            "offset_id": kwargs.get("offset_id"),
            "ignore_pinned": bool(kwargs.get("ignore_pinned"))})
        if isinstance(result, dict):
            items = result.get("dialogs") or result.get("items") or []
            total = result.get("total")
        else:
            items, total = result or [], None
        return TotalList([Dialog(d) for d in items], total)

    def iter_dialogs(self, *args, **kwargs):
        return _AsyncIter(lambda: self.get_dialogs(*args, **kwargs))

    async def get_participants(self, entity, *args, **kwargs):
        limit = kwargs.get("limit")
        if limit is None and args:
            limit = args[0]
        filter_value = kwargs.get("filter")
        filter_name = None
        if filter_value is not None:
            filter_name = filter_value if isinstance(filter_value, str) \
                else type(filter_value).__name__
        result = await _rpc({
            "kind": "iter_participants", **_peer_ref_fields(entity),
            "limit": int(limit) if limit else 1000,
            "search": kwargs.get("search"),
            "filter": filter_name,
            "aggressive": bool(kwargs.get("aggressive"))})
        if isinstance(result, dict):
            items = result.get("participants") or result.get("items") or []
            total = result.get("total")
        else:
            items, total = result or [], None
        participants = []
        for item in items:
            if isinstance(item, dict) and isinstance(
                    item.get("user"), dict):
                user = Entity.from_dict(item["user"])
                participant = item.get("participant") or {}
                user.participant = types.SimpleNamespace(
                    **participant) if isinstance(participant, dict) \
                    else participant
                user.is_creator = bool(
                    isinstance(participant, dict)
                    and participant.get("type") == "creator")
                user.is_admin = bool(
                    user.is_creator or isinstance(participant, dict)
                    and participant.get("type") == "admin")
            else:
                user = Entity.from_dict(item)
            participants.append(user)
        return TotalList(participants, total)

    def iter_participants(self, entity, *args, **kwargs):
        return _AsyncIter(
            lambda: self.get_participants(entity, *args, **kwargs))

    async def get_stories(self, entity, *args, **kwargs):
        """ataraxiatl get_stories: active (default), pinned=True,
        archived=True, or ids=[...]; TotalList[StoryItem|Skipped]."""
        ids = kwargs.get("ids")
        limit = kwargs.get("limit")
        if limit is None and args:
            limit = args[0]
        result = await _rpc({
            "kind": "get_stories", **_peer_ref_fields(entity),
            "limit": int(limit) if limit else None,
            "archived": bool(kwargs.get("archived")),
            "pinned": bool(kwargs.get("pinned")),
            "ids": [int(i) for i in ids] if ids else None})
        items = result.get("stories") if isinstance(result, dict) \
            else result
        stories = [_tl_value_from_dict(v) if isinstance(v, dict)
                   else v for v in (items or [])]
        total = result.get("total") if isinstance(result, dict) \
            else None
        return TotalList(stories, total)

    def iter_stories(self, entity, *args, **kwargs):
        return _AsyncIter(
            lambda: self.get_stories(entity, *args, **kwargs))

    async def get_saved_gifts(self, entity, *args, **kwargs):
        limit = kwargs.get("limit")
        if limit is None and args:
            limit = args[0]
        result = await _rpc({
            "kind": "get_saved_gifts", **_peer_ref_fields(entity),
            "limit": int(limit) if limit else None})
        items = result.get("gifts") if isinstance(result, dict) \
            else result
        gifts = [_tl_value_from_dict(v) if isinstance(v, dict)
                 else v for v in (items or [])]
        total = result.get("total") if isinstance(result, dict) \
            else None
        return TotalList(gifts, total)

    def iter_saved_gifts(self, entity, *args, **kwargs):
        return _AsyncIter(
            lambda: self.get_saved_gifts(entity, *args, **kwargs))

    async def get_permissions(self, entity, user=None, **kwargs):
        if user is None:
            user = kwargs.get("participant") or "me"
        result = await _rpc({
            "kind": "get_permissions", **_peer_ref_fields(entity),
            "user": _peer_ref_fields(user)
            if not isinstance(user, int) else {"chat_id": user},
            "user_id": _chat_id_from_ref(user)})
        if not isinstance(result, dict):
            raise RPCError("get_permissions: empty result")
        return ParticipantPermissions(result)

    async def edit_admin(self, entity, user, is_admin=True, title=None,
                         **kwargs):
        rights = kwargs.pop("admin_rights", None)
        if rights is None and kwargs:
            rights = {k: v for k, v in kwargs.items()
                      if k in ChatAdminRights._fields}
        return bool(await _rpc({
            "kind": "edit_admin", **_peer_ref_fields(entity),
            "user": _peer_ref_fields(user)
            if not isinstance(user, int) else {"chat_id": user},
            "user_id": _chat_id_from_ref(user),
            "is_admin": bool(is_admin), "title": title,
            "rank": title,
            "admin_rights": ChatAdminRights.from_value(rights).to_dict()
            if rights is not None else None}))

    async def edit_permissions(self, entity, user, until_date=None,
                               **kwargs):
        rights = kwargs.pop("banned_rights", None)
        if rights is None:
            # Telethon edit_permissions kwargs are *allowed* flags:
            # send_messages=False bans sending.
            rights = {}
            for key, value in kwargs.items():
                if key in ChatBannedRights._fields and key != "until_date":
                    rights[key] = not value if isinstance(value, bool) \
                        else value
        if until_date is not None:
            rights = dict(rights)
            rights["until_date"] = _schedule_value(until_date) \
                if not isinstance(until_date, int) else until_date
        return bool(await _rpc({
            "kind": "edit_permissions", **_peer_ref_fields(entity),
            "user": _peer_ref_fields(user)
            if not isinstance(user, int) else {"chat_id": user},
            "user_id": _chat_id_from_ref(user),
            "banned_rights": ChatBannedRights.from_value(rights).to_dict(),
            "until_date": rights.get("until_date")}))

    async def kick_participant(self, entity, user, **kwargs):
        return bool(await _rpc({
            "kind": "kick_participant", **_peer_ref_fields(entity),
            "user": _peer_ref_fields(user)
            if not isinstance(user, int) else {"chat_id": user},
            "user_id": _chat_id_from_ref(user)}))

    async def send_file(self, entity, file=None, *args, **kwargs):
        return await self._send_file_kind(entity, file, "auto",
                                          args, kwargs)

    async def _send_file_kind(self, entity, file, media_kind, args,
                              kwargs):
        kwargs = dict(kwargs)
        if file is None and args:
            file, args = args[0], args[1:]
        caption = kwargs.get("caption")
        if caption is None and args:
            caption = args[0]
        if caption is None:
            caption = kwargs.get("message") or ""
        if media_kind == "document":
            kwargs.setdefault("force_document", True)
        if media_kind == "voice":
            kwargs.setdefault("voice_note", True)
        spec = _msg_spec(caption, kwargs)
        if isinstance(file, (list, tuple)):
            captions = caption if isinstance(
                caption, (list, tuple)) else None
            if captions is not None:
                caption = captions[0] if captions else ""
                spec = _msg_spec(caption, kwargs)
            per_file_kwargs = {
                k: v for k, v in kwargs.items()
                if k not in ("file_name", "thumb", "attributes",
                             "duration", "width", "height", "title",
                             "performer")}
            files = []
            for index, item in enumerate(file):
                payload = _media_payload(item, per_file_kwargs,
                                         media_kind)
                if captions is not None and index < len(captions):
                    cap_spec = _msg_spec(captions[index], kwargs)
                    payload["caption_html"] = cap_spec["html"]
                    payload["caption_text"] = cap_spec["text"]
                    payload["caption_entities"] = cap_spec["entities"]
                files.append(payload)
            result = await _rpc({
                "kind": "send_file", **_peer_ref_fields(entity),
                "files": files, "album": True,
                "media_kind": media_kind,
                "caption_html": spec["html"], **spec,
                "buttons": _normalize_buttons(
                    kwargs.get("buttons")
                    or kwargs.get("reply_markup")),
                "buttons_set": kwargs.get("buttons") is not None
                or kwargs.get("reply_markup") is not None,
            })
            messages = _messages_from_result(result, self._collector())
            return messages or [Event(
                text=_text_of(caption),
                chat_id=_chat_id_from_ref(entity) or 0,
                collector=self._collector())]
        payload = _media_payload(file, kwargs, media_kind)
        result = await _rpc({
            "kind": "send_file", **_peer_ref_fields(entity),
            **payload, "caption_html": spec["html"], **spec,
            "buttons": _normalize_buttons(
                kwargs.get("buttons") or kwargs.get("reply_markup")),
            "buttons_set": kwargs.get("buttons") is not None
            or kwargs.get("reply_markup") is not None,
        })
        sent = _event_from_dict(result, self._collector())
        return sent or Event(text=_text_of(caption),
                             chat_id=_chat_id_from_ref(entity) or 0,
                             collector=self._collector())

    async def send_photo(self, entity, file=None, *args, **kwargs):
        return await self._send_file_kind(entity, file, "photo",
                                          args, kwargs)

    async def send_document(self, entity, file=None, *args, **kwargs):
        return await self._send_file_kind(entity, file, "document",
                                          args, kwargs)

    async def send_video(self, entity, file=None, *args, **kwargs):
        return await self._send_file_kind(entity, file, "video",
                                          args, kwargs)

    async def send_audio(self, entity, file=None, *args, **kwargs):
        return await self._send_file_kind(entity, file, "audio",
                                          args, kwargs)

    async def send_voice(self, entity, file=None, *args, **kwargs):
        return await self._send_file_kind(entity, file, "voice",
                                          args, kwargs)

    async def send_sticker(self, entity, file=None, *args, **kwargs):
        return await self._send_file_kind(entity, file, "sticker",
                                          args, kwargs)

    async def send_gif(self, entity, file=None, *args, **kwargs):
        return await self._send_file_kind(entity, file, "gif",
                                          args, kwargs)

    async def send_animation(self, entity, file=None, *args, **kwargs):
        return await self._send_file_kind(entity, file, "animation",
                                          args, kwargs)

    async def delete_messages(self, entity, message_ids=None, **kwargs):
        single = isinstance(message_ids, (int, Event))
        if single:
            message_ids = [message_ids]
        ids = [m.id if isinstance(m, Event) else int(m)
               for m in (message_ids or [])]
        result = await _rpc({
            "kind": "delete_messages", **_peer_ref_fields(entity),
            "message_ids": ids,
            "revoke": kwargs.get("revoke", True) is not False})
        if isinstance(result, list):
            return [types.SimpleNamespace(**item)
                    if isinstance(item, dict) else item
                    for item in result]
        return [types.SimpleNamespace(pts_count=1 if result else 0)
                for _ in ids]

    async def delete_dialog(self, entity, **kwargs):
        return bool(await _rpc({
            "kind": "delete_dialog", **_peer_ref_fields(entity),
            "revoke": kwargs.get("revoke", True) is not False}))

    async def pin_message(self, entity, message=None, **kwargs):
        message_id = message.id if isinstance(message, Event) else message
        return bool(await _rpc({
            "kind": "pin_message", **_peer_ref_fields(entity),
            "message_id": int(message_id or 0),
            "notify": bool(kwargs.get("notify")),
            "pm_oneside": bool(kwargs.get("pm_oneside"))}))

    async def unpin_message(self, entity, message=None, **kwargs):
        message_id = message.id if isinstance(message, Event) else message
        return bool(await _rpc({
            "kind": "unpin_message", **_peer_ref_fields(entity),
            "message_id": int(message_id or 0)}))

    async def unpin_all_messages(self, entity, **kwargs):
        return bool(await _rpc({
            "kind": "unpin_all_messages", **_peer_ref_fields(entity)}))

    async def forward_messages(self, entity, messages=None, from_peer=None,
                               **kwargs):
        single = isinstance(messages, (int, Event))
        if single:
            messages = [messages]
        ids = [m.id if isinstance(m, Event) else int(m)
               for m in (messages or [])]
        from_fields = _peer_ref_fields(from_peer) \
            if from_peer is not None else {}
        result = await _rpc({
            "kind": "forward_messages", **_peer_ref_fields(entity),
            "from_chat_id": from_fields.get("chat_id"),
            "from_username": from_fields.get("username"),
            "message_ids": ids,
            "drop_author": bool(kwargs.get("drop_author")),
            "drop_media_captions": bool(
                kwargs.get("drop_media_captions")),
            "silent": bool(kwargs.get("silent")),
            "background": bool(kwargs.get("background")),
            "schedule": _schedule_value(kwargs.get("schedule")),
            "noforwards": bool(kwargs.get("noforwards")),
            "comment_to": kwargs.get("comment_to")})
        forwarded = _messages_from_result(result, self._collector())
        if single:
            return forwarded[0] if forwarded else None
        return forwarded

    async def download_media(self, message, file=None, **kwargs):
        """Telethon download_media: message/Event, Photo/Document,
        MessageMedia* wrapper, story/gift/music media; file may be a
        path, bytes, or a file-like object; progress_callback(current,
        total) is called (awaited when async) while copying into a
        file-like. workers= is accepted (grammers downloads big
        files concurrently itself; the exact worker count is not
        controllable through the RPC)."""
        if file is None:
            file = kwargs.get("file")
        want_bytes = file is bytes or kwargs.get("as_bytes")
        file_like = hasattr(file, "write") and not isinstance(
            file, (str, pathlib.PurePath))
        path = str(file) if isinstance(
            file, (str, pathlib.PurePath)) else None
        progress = kwargs.get("progress_callback")
        media = None
        if isinstance(message, Event):
            action = {"kind": "download_media",
                      "chat_id": message.chat_id,
                      "message_id": message.id}
            media = message.media
            # Webpage/paid/rich media has no single downloadable
            # message media in grammers: hand Rust the inner ref.
            inner = getattr(media, "document", None) or getattr(
                media, "photo", None)
            if isinstance(media, (MessageMediaWebPage,
                                  MessageMediaPaidMedia)) \
                    and isinstance(inner, _Media):
                action["media_ref"] = inner.to_dict()
        elif isinstance(message, _Media):
            inner = getattr(message, "document", None) or getattr(
                message, "photo", None) or message
            action = {"kind": "download_media",
                      "chat_id": kwargs.get("chat_id"),
                      "message_id": kwargs.get("message_id"),
                      "media_ref": inner.to_dict()}
            media = inner
        elif isinstance(message, (Photo, Document)):
            action = {"kind": "download_media",
                      "media_ref": message.to_dict()}
            media = message
        elif getattr(message, "_data", None) is not None or \
                type(message).__name__ in ("Document", "Photo"):
            # Registry TL stub carrying fields but no _Media data:
            # only id/access_hash/file_reference can travel.
            ref = {"kind": "photo" if type(message).__name__
                   == "Photo" else "document",
                   "id": getattr(message, "id", None),
                   "access_hash": getattr(message, "access_hash", None),
                   "dc_id": getattr(message, "dc_id", None),
                   "size": getattr(message, "size", None),
                   "mime_type": getattr(message, "mime_type", None)}
            file_reference = getattr(message, "file_reference", None)
            if isinstance(file_reference, (bytes, bytearray)):
                ref["file_reference"] = base64.b64encode(
                    bytes(file_reference)).decode()
            action = {"kind": "download_media", "media_ref": ref}
            media = message
        else:
            action = {"kind": "download_media",
                      "chat_id": kwargs.get("chat_id"),
                      "message_id": int(message or 0)}
        tmp_path = None
        if file_like:
            fd, tmp_path = tempfile.mkstemp(prefix="rcub_dl_")
            os.close(fd)
            path = tmp_path
        action.update({
            "path": path, "want_bytes": bool(want_bytes),
            "thumb": _jsonable(kwargs.get("thumb"))
            if not isinstance(kwargs.get("thumb"), int)
            else kwargs.get("thumb"),
            "media_name": getattr(media, "name", None),
            "media_kind": getattr(media, "kind", None),
        })
        try:
            result = await _rpc(action)
            if isinstance(result, dict) and \
                    result.get("data_b64") is not None:
                data = base64.b64decode(result["data_b64"])
                if file_like:
                    file.write(data)
                    if progress is not None:
                        await _maybe_await(progress(len(data),
                                                    len(data)))
                    return file
                return data
            result_path = result.get("path") \
                if isinstance(result, dict) else result
            if file_like:
                if not result_path or not os.path.exists(result_path):
                    return None
                total = os.path.getsize(result_path)
                done = 0
                with open(result_path, "rb") as handle:
                    while True:
                        chunk = handle.read(1024 * 1024)
                        if not chunk:
                            break
                        file.write(chunk)
                        done += len(chunk)
                        if progress is not None:
                            await _maybe_await(progress(done, total))
                if hasattr(file, "flush"):
                    file.flush()
                return file
            if want_bytes and isinstance(result_path, str):
                with open(result_path, "rb") as handle:
                    data = handle.read()
                if progress is not None:
                    await _maybe_await(progress(len(data), len(data)))
                return data
            if progress is not None and isinstance(result_path, str) \
                    and os.path.exists(result_path):
                size = os.path.getsize(result_path)
                await _maybe_await(progress(size, size))
            return result_path
        finally:
            if tmp_path and os.path.exists(tmp_path):
                try:
                    os.remove(tmp_path)
                except OSError:
                    pass

    async def download_profile_photo(self, entity, file=None, **kwargs):
        want_bytes = file is bytes
        result = await _rpc({
            "kind": "download_profile_photo", **_peer_ref_fields(entity),
            "path": str(file) if isinstance(
                file, (str, pathlib.PurePath)) else None,
            "download_big": kwargs.get("download_big", True) is not False,
            "big": kwargs.get("download_big", True) is not False,
            "want_bytes": bool(want_bytes)})
        if isinstance(result, dict) and result.get("data_b64"):
            return base64.b64decode(result["data_b64"])
        if isinstance(result, dict):
            return result.get("path")
        return result

    async def get_profile_photos(self, entity, limit=None, **kwargs):
        result = await _rpc({
            "kind": "get_profile_photos", **_peer_ref_fields(entity),
            "limit": int(limit or kwargs.get("limit") or 0),
            "offset": int(kwargs.get("offset") or 0),
            "max_id": int(kwargs.get("max_id") or 0)})
        if isinstance(result, dict):
            items = result.get("photos") or []
            total = result.get("total")
        else:
            items, total = result or [], None
        return TotalList([_media_from_value(
            dict(item, kind="photo") if isinstance(item, dict) else item)
            for item in items], total)

    def iter_profile_photos(self, entity, limit=None, **kwargs):
        return _AsyncIter(
            lambda: self.get_profile_photos(entity, limit, **kwargs))

    async def upload_file(self, file, **kwargs):
        result = await _rpc({"kind": "upload_file",
                             **_file_fields(file, kwargs),
                             "file_name": kwargs.get("file_name")})
        return _UploadedFile(result, kwargs.get("file_name"))

    async def upload_files(self, files, **kwargs):
        return list(await asyncio.gather(*(
            self.upload_file(item, **kwargs) for item in files)))

    async def send_reaction(self, entity, message_id, reaction=None,
                            **kwargs):
        if isinstance(message_id, Event):
            entity, message_id = message_id.chat_id, message_id.id
        if reaction is None:
            payload = {"reaction": None, "remove": True}
        elif isinstance(reaction, int):
            payload = {"reaction": None, "custom_emoji_id": reaction}
        elif isinstance(reaction, (list, tuple)):
            payload = {"reactions": [_reaction_value(r) for r in reaction],
                       "reaction": _reaction_value(reaction[0])
                       if reaction else None}
        else:
            payload = {"reaction": _reaction_value(reaction)}
        return bool(await _rpc({
            "kind": "send_reaction", **_peer_ref_fields(entity),
            "message_id": int(message_id or 0),
            "big": bool(kwargs.get("big")),
            "add_to_recent": bool(kwargs.get("add_to_recent")),
            **payload}))

    async def mark_read(self, entity, **kwargs):
        message = kwargs.get("message")
        max_id = kwargs.get("max_id")
        if isinstance(message, Event):
            max_id = message.id
        elif isinstance(message, int):
            max_id = message
        return bool(await _rpc({
            "kind": "mark_read", **_peer_ref_fields(entity),
            "max_id": int(max_id) if max_id else None}))

    send_read_acknowledge = mark_read

    async def edit_folder(self, entity, folder=None, **kwargs):
        folder_id = folder if isinstance(folder, int) \
            else kwargs.get("folder_id", 1 if kwargs.get("archive")
                            else 0)
        return bool(await _rpc({
            "kind": "edit_folder", **_peer_ref_fields(entity),
            "folder_id": int(folder_id or 0)}))

    def action(self, entity, action="typing", **kwargs):
        client = self

        class _ActionContext:
            async def __aenter__(self):
                try:
                    await _rpc({
                        "kind": "send_typing",
                        **_peer_ref_fields(entity),
                        "action": str(action)})
                except Exception:
                    pass
                return self

            async def __aexit__(self, *exc):
                return False

        return _ActionContext()

    typing = action

    async def is_user_authorized(self):
        return True

    def is_connected(self):
        return True

    async def connect(self):
        return True

    async def disconnect(self):
        return True

    def add_event_handler(self, handler, event=None):
        canonical, filters = _event_spec(event)
        if canonical is None:
            # Bare @client.on(): new-message watcher (back-compat;
            # Telethon would assume Raw, modules here expect messages).
            _register_watcher(handler, {}, "client",
                              getattr(handler, "__name__", "handler"))
            return handler
        _register_event_handler(
            handler, canonical, filters, "client",
            getattr(handler, "__name__", "handler"))
        return handler

    def remove_event_handler(self, handler, event=None):
        _STATE.watchers = [w for w in _STATE.watchers
                           if w["handler"] is not handler]
        _STATE.event_handlers = [
            e for e in _STATE.event_handlers
            if e["handler"] is not handler]

    def on(self, event=None):
        def decorator(func):
            self.add_event_handler(func, event)
            return func
        return decorator

    async def __call__(self, request, *args, **kwargs):
        """Raw TL request: positional args mapped to TL fields by
        table, nested types serialized, Rust invokes on grammers."""
        result = await _rpc(_raw_request_payload(request))
        return _raw_result(result)

    def __getattr__(self, name):
        if name.startswith("_"):
            raise AttributeError(name)
        if name not in self._warned:
            self._warned.add(name)
            _log("client.%s is not implemented in RCUB sidecar" % name)

        async def stub(*args, **kwargs):
            raise NotImplementedError(
                "client.%s is not implemented in RCUB sidecar" % name)

        return stub


def _reaction_value(reaction):
    if reaction is None:
        return None
    if isinstance(reaction, int):
        return {"custom_emoji_id": reaction}
    cls_name = type(reaction).__name__
    if cls_name == "ReactionCustomEmoji":
        return {"custom_emoji_id": _stub_field(reaction, "document_id")}
    if cls_name == "ReactionEmoji":
        return _stub_field(reaction, "emoticon")
    if cls_name == "ReactionPaid":
        return {"paid": True}
    return str(reaction)


_CLIENT = _ClientProxy()


class _AllModules:
    @property
    def modules(self):
        return list(_STATE.instances)

    @property
    def commands(self):
        return {name: entry["handler"]
                for name, entry in _STATE.commands.items()}

    db = _DB
    _db = _DB
    client = _CLIENT
    inline = _INLINE

    @property
    def security(self):
        return SecurityChecker(_CLIENT, _DB)

    @property
    def libraries(self):
        return list(_LIBRARIES)

    @property
    def aliases(self):
        return dict(_STATE.aliases)

    @property
    def inline_handlers(self):
        return dict(_STATE.inline_handlers) \
            if hasattr(_STATE, "inline_handlers") else {}

    @property
    def watchers(self):
        return list(_STATE.watchers)

    @property
    def callback_handlers(self):
        return {entry["name"]: entry["handler"]
                for entry in _STATE.callback_handlers}

    @property
    def bot_update_handlers(self):
        return list(_STATE.bot_update_handlers)

    allclients = []
    fully_ready = True
    fully_loaded = True

    def lookup(self, name):
        lowered = str(name or "").lower()
        if lowered in ("loader", "hikka.loader", "heroku.loader"):
            return sys.modules.get("hikka.loader")
        for instance in list(_STATE.instances) + list(_LIBRARIES):
            candidates = [getattr(instance, "name", None),
                          type(instance).__name__]
            strings = getattr(type(instance), "strings", None)
            if isinstance(strings, dict):
                candidates.append(strings.get("name"))
            stem = getattr(instance, "_rcub_stem", None)
            candidates.append(stem)
            if any(isinstance(c, str) and c.lower() == lowered
                   for c in candidates):
                return instance
            if isinstance(instance, Library) and lowered.endswith("lib") \
                    is False and type(instance).__name__.lower() == \
                    lowered + "lib":
                return instance
        return None

    def get_prefix(self):
        return _PREFIX

    def get_prefixes(self, event=None):
        return [_PREFIX]

    async def load_module(self, *args, **kwargs):
        return False

    async def unload_module(self, name=None, *args, **kwargs):
        instance = name if isinstance(name, _BaseModule) \
            else self.lookup(str(name or ""))
        if instance is None:
            return False
        return await _unload_instance(instance)


_ALLMODULES = _AllModules()


class Register(_RegisterType):
    """Functional registration (register.command / kernel.register)."""

    def command(self, pattern, func=None, **kwargs):
        deco = self._command(pattern, "command", **kwargs)
        return deco(func) if callable(func) else deco

    def bot_command(self, pattern, func=None, **kwargs):
        deco = self._command(pattern, "bot", **kwargs)
        return deco(func) if callable(func) else deco

    def guest_command(self, pattern, func=None, **kwargs):
        deco = self._command(pattern, "guest", **kwargs)
        return deco(func) if callable(func) else deco

    def _command(self, pattern, channel, **kwargs):
        def decorator(func):
            if _STATE.current_module is None:
                _register_command(pattern, func, "runtime", kwargs,
                                  getattr(func, "security", 0),
                                  bool(getattr(func, "_mcub_owner",
                                               None)), channel=channel)
            else:
                _STATE.pending_registrations.append({
                    "kind": "command", "pattern": pattern, "func": func,
                    "meta": kwargs, "module": _STATE.current_module,
                    "channel": channel})
            return func
        return decorator

    def watcher(self, func=None, **tags):
        def decorator(f):
            if _STATE.current_module is None:
                _register_watcher(f, _tags_from_func(f, tags), "runtime",
                                  getattr(f, "__name__", "watcher"))
            else:
                _STATE.pending_registrations.append({
                    "kind": "watcher", "func": f, "tags": tags,
                    "module": _STATE.current_module})
            return f
        return decorator(func) if func is not None else decorator

    def event(self, event_type, *args, bot_client=False, **kwargs):
        canonical = _canonical_event_type(event_type)
        if canonical is None:
            raise ValueError(
                "Unknown event type: %r. Valid: %s"
                % (event_type, ", ".join(sorted(_EVENT_TYPE_ALIASES))))
        if canonical in ("inlinequery", "callbackquery") \
                and "pattern" not in kwargs and "data" not in kwargs:
            raise ValueError(
                "Refusing to register %r event handler without a "
                "pattern/data filter - it would fire on EVERY "
                "incoming update." % (event_type,))
        filters = dict(kwargs)
        if args and "pattern" not in filters and canonical in (
                "newmessage", "messageedited", "inlinequery",
                "callbackquery"):
            filters["pattern"] = args[0]
        if args and canonical == "raw" and "types" not in filters:
            filters["types"] = args

        def decorator(func):
            if _STATE.current_module is None:
                _register_event_handler(
                    func, canonical, filters, "runtime",
                    getattr(func, "__name__", "event"),
                    bot_client=bot_client)
            else:
                _STATE.pending_registrations.append({
                    "kind": "event", "func": func,
                    "event_type": canonical, "filters": filters,
                    "bot_client": bot_client,
                    "module": _STATE.current_module})
            return func
        return decorator

    def loop(self, interval=60, autostart=True, wait_before=False,
             module=None):
        def decorator(func):
            # Original: func(kernel); manual checker.start()/stop()
            # on the returned InfiniteLoop must work too.
            loop = InfiniteLoop(
                lambda _inst, _f=func: _call_with_arity(_f, _KERNEL),
                interval, autostart, wait_before)
            loop.module_instance = True
            loop._kernel = _KERNEL
            loop.kernel = _KERNEL
            _STATE.pending_registrations.append({
                "kind": "loop", "func": func, "interval": interval,
                "autostart": autostart, "wait_before": wait_before,
                "loop": loop,
                "module": _STATE.current_module})
            return loop
        return decorator

    def method(self, func=None):
        def decorator(f):
            _STATE.pending_registrations.append({
                "kind": "method", "func": f,
                "module": _STATE.current_module})
            return f
        return decorator(func) if func is not None else decorator

    def on_load(self, func=None):
        def decorator(f):
            _STATE.pending_registrations.append({
                "kind": "on_load", "func": f,
                "module": _STATE.current_module})
            return f
        return decorator(func) if func is not None else decorator

    def on_install(self, func=None):
        def decorator(f):
            _STATE.pending_registrations.append({
                "kind": "on_install", "func": f,
                "module": _STATE.current_module})
            return f
        return decorator(func) if func is not None else decorator

    def uninstall(self, func=None):
        return func if func is not None else (lambda f: f)

    def owner(self, func=None, only_admin=False):
        def decorator(f):
            f._mcub_owner = [{"only_admin": only_admin}]
            return f
        return decorator(func) if func is not None else decorator

    def inline_temp(self, handler=None, ttl=300, article=None, data=None,
                    allow_user=None, allow_ttl=100, **kwargs):
        """Register an inline_temp handler; returns its temp id (the
        switch query prefix), like kernel.register.inline_temp."""
        if handler is None:
            def decorator(f):
                _register_input_temp(
                    f, ttl=ttl, allow_user=allow_user,
                    allow_ttl=allow_ttl, article=article, data=data,
                    module_name=_STATE.current_module or "")
                return f
            return decorator
        return _register_input_temp(
            handler, ttl=ttl, allow_user=allow_user,
            allow_ttl=allow_ttl, article=article, data=data,
            module_name=_STATE.current_module or "")

    def get_commands(self):
        return {name: entry["handler"]
                for name, entry in _STATE.commands.items()}

    def get_watchers(self):
        return list(_STATE.watchers)

    def get_event_handlers(self):
        return list(_STATE.event_handlers)

    def unregister_event(self, handler):
        before = len(_STATE.event_handlers)
        _STATE.event_handlers = [
            e for e in _STATE.event_handlers
            if e["handler"] is not handler]
        return len(_STATE.event_handlers) != before

    def unregister_command(self, name):
        return _STATE.commands.pop(str(name).lower(), None) is not None

    def get_bot_commands(self):
        return {name: (name, entry["handler"])
                for name, entry in _STATE.bot_commands.items()}

    def get_guest_commands(self):
        out = {name: entry["handler"]
               for name, entry in _STATE.guest_commands.items()}
        for alias, target in _STATE.guest_aliases.items():
            entry = _STATE.guest_commands.get(target)
            if entry is not None:
                out[alias] = entry["handler"]
        return out

    def get_module_guest_commands(self, module_name, lang=None):
        out = []
        for name, entry in _STATE.guest_commands.items():
            if entry.get("module") != module_name:
                continue
            meta = entry.get("meta") or {}
            doc = meta.get("doc_%s" % lang) or meta.get("doc_en") \
                or meta.get("doc_ru") or meta.get("doc") or ""
            aliases = [a for a, t in _STATE.guest_aliases.items()
                       if t == name]
            out.append((name, str(doc), aliases))
        return out

    def unregister_bot_command(self, cmd):
        name = _normalize_command_name(cmd)
        _STATE.bot_aliases = {a: t for a, t in _STATE.bot_aliases.items()
                              if t != name and a != name}
        return _STATE.bot_commands.pop(name, None) is not None

    def unregister_guest_command(self, cmd):
        name = _normalize_command_name(cmd)
        if name in _STATE.guest_aliases:
            del _STATE.guest_aliases[name]
            return True
        _STATE.guest_aliases = {
            a: t for a, t in _STATE.guest_aliases.items() if t != name}
        return _STATE.guest_commands.pop(name, None) is not None

    def unregister_module_guest_commands(self, module_name):
        gone = [c for c, e in _STATE.guest_commands.items()
                if e.get("module") == module_name]
        for cmd in gone:
            _STATE.guest_commands.pop(cmd, None)
        _STATE.guest_aliases = {
            a: t for a, t in _STATE.guest_aliases.items()
            if t not in gone}
        return gone


_REGISTER = Register()


class _KernelCache(dict):
    """kernel.cache: dict + get/set(key, value, ttl=...) like the
    original cache; expiry checked lazily on get."""

    def __init__(self):
        super().__init__()
        self._expires = {}

    def get(self, key, default=None):
        exp = self._expires.get(key)
        if exp is not None and time.time() >= exp:
            self.pop(key, None)
            self._expires.pop(key, None)
            return default
        return super().get(key, default)

    def set(self, key, value, ttl=None, **kwargs):
        if ttl is None:
            ttl = kwargs.get("expire") or kwargs.get("timeout")
        self[key] = value
        if ttl:
            self._expires[key] = time.time() + float(ttl)
        else:
            self._expires.pop(key, None)
        return value

    def delete(self, key):
        self._expires.pop(key, None)
        return self.pop(key, None) is not None

    remove = delete


_SENSITIVE_CONFIG_KEYS = frozenset({
    "api_id", "api_hash", "phone", "inline_bot_token", "bot_token",
    "password", "session", "session_file", "auth_key",
    "module_configs", "owner_prefixes", "sudo", "admins", "support",
    "owner_id", "inline_bot_id", "web_password", "api_key",
})

_SYSTEM_MODULE_NAMES = (
    # Mirror of system.rs SYSTEM_MODULES (original system_modules.json).
    "MCUB_info", "api_protection", "command", "config", "evaluator",
    "installation", "loader", "log_bot", "man", "security_module",
    "settings", "switch_inline", "terminal", "tester", "tr",
    "translations", "updates", "userbot-backup",
)


class _KernelConfigDict(dict):
    """kernel.config: live view of config.json (audit P0-3).

    Reads refresh from the file Rust owns (mtime-cached in _DB);
    writes are tracked as dirty and only reach disk on
    kernel.save_config(), which merges them into the fresh file so
    module_configs and Rust-side edits are never clobbered."""

    def __init__(self):
        super().__init__()
        self._dirty = {}
        self._deleted = set()
        self._refresh()

    def _refresh(self):
        stored = _DB._kernel_config()
        merged = {
            "language": _LANG,
            "command_prefix": _PREFIX,
            "prefix": _PREFIX,
            "inline_bot_username": (
                os.environ.get("RCUB_INLINE_BOT_USERNAME") or ""),
        }
        if isinstance(stored, dict):
            merged.update(stored)
        for key in self._deleted:
            merged.pop(key, None)
        merged.update(self._dirty)
        dict.clear(self)
        dict.update(self, merged)

    def __getitem__(self, key):
        self._refresh()
        return dict.__getitem__(self, key)

    def get(self, key, default=None):
        self._refresh()
        return dict.get(self, key, default)

    def __contains__(self, key):
        self._refresh()
        return dict.__contains__(self, key)

    def keys(self):
        self._refresh()
        return dict.keys(self)

    def items(self):
        self._refresh()
        return dict.items(self)

    def values(self):
        self._refresh()
        return dict.values(self)

    def __iter__(self):
        self._refresh()
        return dict.__iter__(self)

    def __len__(self):
        self._refresh()
        return dict.__len__(self)

    def __setitem__(self, key, value):
        self._dirty[key] = _jsonable(value)
        self._deleted.discard(key)
        dict.__setitem__(self, key, self._dirty[key])

    def __delitem__(self, key):
        self._dirty.pop(key, None)
        self._deleted.add(key)
        dict.pop(self, key, None)

    def update(self, *args, **kwargs):
        for key, value in dict(*args, **kwargs).items():
            self[key] = value

    def pop(self, key, *args):
        value = self.get(key, _UNSET)
        if value is _UNSET:
            if args:
                return args[0]
            raise KeyError(key)
        del self[key]
        return value

    def setdefault(self, key, default=None):
        if key not in self:
            self[key] = default
        return dict.__getitem__(self, key)

    def save(self):
        """Merge dirty keys into fresh config.json atomically.
        Returns True; raises OSError on write failure (no silent
        success)."""
        # command_prefix/prefix/prefix_base_* are Rust-owned: the
        # sidecar only mirrors the prefix (RCUB_PREFIX/set_prefix),
        # it must never persist one. A dirty "w" flushed by any
        # module's save_config() resurrected the rolled-back
        # prefix in config.json and man rendered it again.
        for key in ("command_prefix", "prefix",
                    "prefix_base_v2", "prefix_base_v3",
                    "prefix_base_v4", "prefix_base_v5"):
            self._dirty.pop(key, None)
            self._deleted.discard(key)
        if not self._dirty and not self._deleted:
            return True
        path = _DB._kernel_config_path()
        fresh = dict(_DB._kernel_config_fresh())
        for key in self._deleted:
            fresh.pop(key, None)
        fresh.update(self._dirty)
        _atomic_write_json(path, fresh, indent=2)
        _DB._kernel_cache = None
        self._dirty = {}
        self._deleted = set()
        self._refresh()
        return True


class _BotClientProxy(_ClientType):
    """kernel.bot_client when an inline bot is configured.

    Honest slice: identity (get_me resolves the bot, not the owner)
    and inline-message edits (Rust executes those as the bot).
    Sending as the bot is not wired through the sidecar RPC, so it
    raises NotImplementedError instead of silently sending as the
    user. Use inline forms for bot-delivered messages."""

    def __init__(self, username):
        object.__setattr__(self, "_username", username)

    @property
    def username(self):
        return object.__getattribute__(self, "_username")

    async def get_me(self):
        return await _CLIENT.get_entity(self.username)

    async def edit_message(self, entity=None, message=None, text=None,
                           *args, **kwargs):
        if kwargs.get("inline_message_id") is None:
            raise NotImplementedError(
                "bot_client.edit_message needs inline_message_id in RCUB; "
                "plain bot edits are not wired through the sidecar")
        return await _CLIENT.edit_rich_message(
            entity or 0, message, text, *args, **kwargs)

    async def edit_rich_message(self, entity=None, message=None,
                                *args, **kwargs):
        if kwargs.get("inline_message_id") is None:
            raise NotImplementedError(
                "bot_client.edit_rich_message needs inline_message_id "
                "in RCUB")
        return await _CLIENT.edit_rich_message(
            entity or 0, message, *args, **kwargs)

    async def send_message(self, *args, **kwargs):
        raise NotImplementedError(
            "bot_client.send_message is not wired through the RCUB "
            "sidecar; use an inline/rich form (bot-delivered) or "
            "kernel.client (user-delivered)")

    send_file = send_message
    send_photo = send_message
    send_document = send_message

    async def __call__(self, request, *args, **kwargs):
        raise NotImplementedError(
            "raw bot_client requests are not wired through the RCUB "
            "sidecar; use kernel.client or an inline form edit")

    def __bool__(self):
        return True

    def __repr__(self):
        return "<BotClientProxy @%s>" % self.username


class _Kernel(_KernelType):
    VERSION = _VERSION
    version = _VERSION

    def __init__(self):
        self.config = _KernelConfigDict()
        self.custom_prefix = _PREFIX
        self.prefix = _PREFIX
        self.lang = _LANG
        self.client = _CLIENT
        self.db = _DB
        self.db_manager = _DB
        self.register = _REGISTER
        self.inline = _INLINE
        self.allmodules = _ALLMODULES
        self.logger = _ModuleLogger("kernel")
        self._bot_client = None
        self.command_handlers = {}
        self.aliases = {}
        self.modules = {}
        self.cache = _KernelCache()
        self.MODULES_LOADED_DIR = _MODULES_DIR
        self.MODULES_DIR = os.path.dirname(
            os.path.abspath(_MODULES_DIR))
        self.LOGS_DIR = os.path.join(self.MODULES_DIR, "logs")
        self.DB_FILE = _DB_PATH

    @property
    def CONFIG_FILE(self):
        return _DB._kernel_config_path()

    @property
    def inline_bot_username(self):
        return (self.config.get("inline_bot_username")
                or os.environ.get("RCUB_INLINE_BOT_USERNAME") or "")

    def is_bot_available(self):
        return bool(self.inline_bot_username)

    @property
    def bot_client(self):
        username = self.inline_bot_username
        if not username:
            return None
        if self._bot_client is None or \
                self._bot_client.username != username:
            self._bot_client = _BotClientProxy(username)
        return self._bot_client

    @property
    def inline_bot(self):
        return self.bot_client

    def is_admin(self, sender_id):
        try:
            sender_id = abs(int(sender_id))
        except (TypeError, ValueError):
            return False
        return sender_id == _STATE.owner_id or sender_id in \
            _security_db_list("sudo", _DB)

    is_sudo = is_admin

    def is_allow(self, sender_id):
        return self.is_admin(sender_id) or abs(int(sender_id or 0)) in \
            _security_db_list("support", _DB)

    async def handle_error(self, error, context=""):
        self.logger.error("%s: %r" % (context or "error", error))
        return False

    log_error = handle_error

    @property
    def ADMIN_ID(self):
        return _STATE.owner_id

    def get_prefix_for_sender(self, sender_id=None):
        return _PREFIX

    def lookup_module(self, name):
        return _ALLMODULES.lookup(name)

    async def db_get(self, module, key, default=None):
        return await _DB.db_get(module, key, default)

    async def db_set(self, module, key, value):
        await _DB.db_set(module, key, value)

    async def get_module_config(self, name):
        return _DB.get_config(name)

    async def save_module_config(self, name, data=None):
        if data is None:
            instance = _ALLMODULES.lookup(name)
            cfg = getattr(instance, "config", None) if instance else None
            data = cfg.to_dict() if cfg is not None else {}
        _DB.set_config(name, data)
        return True

    def store_module_config_schema(self, name, schema):
        _STATE.config_schemas[name] = schema
        return True

    def save_config(self):
        return self.config.save()

    @property
    def inline_form(self):
        return _INLINE.form

    @property
    def loaded_modules(self):
        return {i.name: i for i in _STATE.instances}

    @property
    def system_modules(self):
        return {name: types.SimpleNamespace(
                    name=name, system=True, _class_instance=None)
                for name in _SYSTEM_MODULE_NAMES}

    async def reply_with_html(self, event, text, **kwargs):
        return await event.reply(text, **kwargs)

    @property
    def strings(self):
        return Strings({"name": "kernel"}, lang=self.lang)

    def get_module_strings(self, module_name, locale=None):
        return Strings({"name": module_name},
                       lang=locale or self.lang)

    def get_kernel_strings(self, locale=None):
        return Strings({"name": "kernel"}, lang=locale or self.lang)

    def get_langpacks(self, locale=None):
        return get_langpacks(locale)

    def raw_text(self, message):
        if message is None:
            return ""
        return getattr(message, "raw_text", None) \
            or getattr(message, "text", "") or ""

    def html_text(self, message):
        if message is None:
            return ""
        return getattr(message, "html_text", None) \
            or self.raw_text(message)


_KERNEL = _Kernel()


# --------------------------------------------------------------------------
# Per-module isolation facades (audit_full/07 P0-2, original
# core/lib/loader/kernel_proxy.py). Modules never receive the shared
# _KERNEL/_CLIENT/_DB/_REGISTER objects: protected kernel registries
# and private names raise CallInsecure, db access is scoped to the
# module's own namespace, config writes are module-scoped until
# save_config(), dangerous client methods are denied.
# Documented RCUB deviations from the original proxy: client.on /
# add_event_handler / parse_mode stay available (RCUB watcher
# registration path + heroku ports), and a small set of shared
# loader namespaces is read-only readable (heroku.forums channel id,
# security sudo/support lists, loader prefixes) - writes still deny.
# --------------------------------------------------------------------------

PROTECTED_KERNEL_NAMES = frozenset({
    "loaded_modules", "system_modules", "command_handlers",
    "bot_command_handlers", "command_owners", "bot_command_owners",
    "command_metadata", "command_docs", "guest_handler",
    "guest_handler_owners", "guest_handler_docs",
    "guest_handler_aliases", "inline_handlers",
    "inline_handlers_owners", "callback_handlers",
    "callback_permissions", "inline_callback_map",
    "_inline_temp_map", "_inline_temp_uuids",
    "_class_module_instances", "_loader", "loader",
    "load_module_from_file", "load_system_modules",
    "load_user_modules", "reload_module", "unload_module",
    "unregister_module_commands", "current_loading_module",
    "error_load_modules", "_log", "_inline_cb_lock",
})

_CLIENT_DANGEROUS_METHODS = frozenset({
    "disconnect", "disconnect_coro", "reconnect", "connect",
    "run_until_disconnected", "logout", "log_out", "qr_login",
    "sign_out", "sign_in", "sign_up", "start", "send_code_request",
    "session", "session_name", "session_path", "api_id", "api_hash",
    "phone", "phone_code_hash", "authorization_key",
    "list_event_handlers", "protection_mode", "set_protection_mode",
    "set_protection_policy", "add_event_middleware",
    "remove_event_middleware", "add_request_middleware",
    "remove_request_middleware", "remove_module_handlers",
    "set_proxy", "set_receive_updates", "takeout", "end_takeout",
    "_client", "_session", "_sender", "_dc_id",
})

_DB_DANGEROUS_METHODS = frozenset({
    "close", "drop_db", "delete_db", "remove_db", "execute", "cur",
    "cursor", "conn", "connection", "_conn", "_cursor", "_close",
    "_data", "_path",
})

_SHARED_DB_READ_NAMESPACES = frozenset({
    "heroku.forums", "hikka.loader", "heroku.loader", "loader",
    "hikka.security", "heroku.security", "security",
    "core.security", "rcub.security", "ataraxia.security",
    "elys.security",
})


def _own_names(module_name, instance=None):
    names = {str(module_name or "").lower()}
    if instance is not None:
        names.add(str(getattr(instance, "name", "") or "").lower())
        names.add(type(instance).__name__.lower())
        names.add(str(getattr(instance, "_rcub_stem", "") or "").lower())
    names.discard("")
    return names


class _ConfigProxy:
    """kernel.config for user modules: reads fall through to the
    live kernel config (sensitive keys hidden), writes stay in a
    module-scoped override dict until kernel.save_config() flushes
    them to config.json (sensitive keys can never be written)."""

    def __init__(self, module_name):
        object.__setattr__(self, "_module_name", module_name)
        object.__setattr__(self, "_overrides", {})
        object.__setattr__(self, "_deleted", set())

    @property
    def module_name(self):
        return object.__getattribute__(self, "_module_name")

    def _deny(self, name):
        raise CallInsecure(name, self.module_name)

    def _merged(self):
        merged = {k: v for k, v in _KERNEL.config.items()
                  if k not in _SENSITIVE_CONFIG_KEYS}
        for key in object.__getattribute__(self, "_deleted"):
            merged.pop(key, None)
        merged.update(object.__getattribute__(self, "_overrides"))
        return merged

    def get(self, key, default=None):
        if key in _SENSITIVE_CONFIG_KEYS:
            return default
        return self._merged().get(key, default)

    def __getitem__(self, key):
        if key in _SENSITIVE_CONFIG_KEYS:
            self._deny("config[%r]" % key)
        return self._merged()[key]

    def __contains__(self, key):
        return key in self._merged()

    def __len__(self):
        return len(self._merged())

    def __iter__(self):
        return iter(self._merged())

    def keys(self):
        return self._merged().keys()

    def values(self):
        return self._merged().values()

    def items(self):
        return self._merged().items()

    def __setitem__(self, key, value):
        if key in _SENSITIVE_CONFIG_KEYS:
            self._deny("config[%r]" % key)
        object.__getattribute__(self, "_overrides")[key] = _jsonable(value)
        object.__getattribute__(self, "_deleted").discard(key)

    def __delitem__(self, key):
        if key in _SENSITIVE_CONFIG_KEYS:
            self._deny("config[%r]" % key)
        overrides = object.__getattribute__(self, "_overrides")
        if key in overrides:
            del overrides[key]
        elif key in _KERNEL.config:
            object.__getattribute__(self, "_deleted").add(key)
        else:
            raise KeyError(key)

    def update(self, *args, **kwargs):
        for key, value in dict(*args, **kwargs).items():
            self[key] = value

    def pop(self, key, *args):
        value = self.get(key, _UNSET)
        if value is _UNSET:
            if args:
                return args[0]
            raise KeyError(key)
        del self[key]
        return value

    def setdefault(self, key, default=None):
        if key not in self:
            self[key] = default
        return self[key]

    def clear(self):
        object.__getattribute__(self, "_overrides").clear()
        object.__getattribute__(self, "_deleted").clear()

    def flush(self):
        overrides = object.__getattribute__(self, "_overrides")
        deleted = object.__getattribute__(self, "_deleted")
        for key in list(overrides) + list(deleted):
            if key in _SENSITIVE_CONFIG_KEYS:
                self._deny("config[%r]" % key)
        for key in deleted:
            if key in _KERNEL.config:
                del _KERNEL.config[key]
        for key, value in overrides.items():
            _KERNEL.config[key] = value
        result = _KERNEL.save_config()
        overrides.clear()
        deleted.clear()
        return result

    def __repr__(self):
        return repr(self._merged())


class _ModuleDbProxy:
    """self.db scoped to the module namespace (own name / class
    name / file stem). Cross-module access raises CallInsecure;
    shared loader namespaces are read-only (see header)."""

    def __init__(self, module_name, instance=None):
        object.__setattr__(self, "_module_name", module_name)
        object.__setattr__(self, "_instance", instance)

    @property
    def module_name(self):
        return object.__getattribute__(self, "_module_name")

    def _deny(self, name):
        raise CallInsecure(name, self.module_name)

    def _is_own(self, owner):
        return str(owner or "").lower() in _own_names(
            self.module_name,
            object.__getattribute__(self, "_instance"))

    def _check_read(self, owner):
        if self._is_own(owner):
            return
        if str(owner or "").lower() in _SHARED_DB_READ_NAMESPACES:
            return
        self._deny("db[%r]" % (owner,))

    def _check_write(self, owner):
        if not self._is_own(owner):
            self._deny("db[%r]" % (owner,))

    def get(self, owner, key=None, default=None):
        # Scoped 1-arg form db.get("key") only when key omitted;
        # 2/3-arg form is (owner, key[, default]) and cross-module
        # access is checked, never reinterpreted as own key.
        if key is None:
            return _DB.get(self.module_name, owner, default)
        self._check_read(owner)
        return _DB.get(owner, key, default)

    def set(self, owner, key, value=_UNSET):
        # Scoped 2-arg form db.set("key", value); explicit
        # db.set(owner, key, None) writes None to owner (checked).
        if value is _UNSET:
            return _DB.set(self.module_name, owner, key)
        self._check_write(owner)
        return _DB.set(owner, key, value)

    def delete(self, owner, key=None):
        self._check_write(owner)
        return _DB.delete(owner, key)

    def pointer(self, owner, key, default=None, item_type=None):
        self._check_write(owner)
        return _DB.pointer(owner, key, default, item_type)

    def __getitem__(self, owner):
        self._check_read(owner)
        if self._is_own(owner):
            return _DB[owner]
        return dict(_DB.get(owner) or {})

    def __setitem__(self, owner, value):
        self._check_write(owner)
        _DB[owner] = value

    def setdefault(self, owner, default=None):
        self._check_write(owner)
        return _DB.setdefault(owner, default)

    def keys(self):
        bucket = _DB.get(self.module_name) or {}
        return list(bucket.keys()) if isinstance(bucket, dict) else []

    def save(self):
        return _DB.save()

    async def db_get(self, module, key, default=None):
        self._check_read(module)
        return await _DB.db_get(module, key, default)

    async def db_set(self, module, key, value):
        self._check_write(module)
        await _DB.db_set(module, key, value)

    async def db_delete(self, module, key):
        self._check_write(module)
        await _DB.db_delete(module, key)

    async def db_get_module_keys(self, module):
        self._check_read(module)
        return await _DB.db_get_module_keys(module)

    async def async_get(self, module, key, default=None):
        self._check_read(module)
        return await _DB.async_get(module, key, default)

    async def async_set(self, module, key, value):
        self._check_write(module)
        await _DB.async_set(module, key, value)

    def get_config(self, module):
        self._check_read(module)
        return _DB.get_config(module)

    def set_config(self, module, data):
        self._check_write(module)
        return _DB.set_config(module, data)

    def is_installed(self, module):
        self._check_read(module)
        return _DB.is_installed(module)

    def mark_installed(self, module):
        self._check_write(module)
        return _DB.mark_installed(module)

    def __getattr__(self, name):
        if name in _DB_DANGEROUS_METHODS or name.startswith("_"):
            self._deny(name)
        raise AttributeError(
            "db.%s is not available to modules in RCUB" % name)

    def __setattr__(self, name, value):
        self._deny(name)

    def __repr__(self):
        return "<DatabaseProxy module=%r>" % self.module_name


class _ModuleClientProxy(_ClientType):
    """self.client: Telethon-shaped RPC client minus session-
    destructive methods (original _CLIENT_DANGEROUS_METHODS, minus
    the RCUB watcher/parse-mode surface documented in the header)."""

    _ALLOWED_PRIVATE = frozenset({
        "_parse_message_text", "_get_response_message",
    })
    _SETTABLE = frozenset({"parse_mode", "convert_emoji", "tg_id"})

    def __init__(self, module_name):
        object.__setattr__(self, "_module_name", module_name)

    @property
    def module_name(self):
        return object.__getattribute__(self, "_module_name")

    def _deny(self, name):
        raise CallInsecure(name, self.module_name)

    def __getattribute__(self, name):
        if name in ("module_name", "_deny", "__class__", "__repr__",
                    "__dir__", "__call__", "_ALLOWED_PRIVATE",
                    "_SETTABLE"):
            return object.__getattribute__(self, name)
        if name in _CLIENT_DANGEROUS_METHODS:
            object.__getattribute__(self, "_deny")(name)
        if name.startswith("_") and name not in \
                object.__getattribute__(self, "_ALLOWED_PRIVATE"):
            if name.startswith("__") and name.endswith("__"):
                raise AttributeError(name)
            object.__getattribute__(self, "_deny")(name)
        return getattr(_CLIENT, name)

    async def __call__(self, request, *args, **kwargs):
        return await _CLIENT(request, *args, **kwargs)

    def __setattr__(self, name, value):
        if name in object.__getattribute__(self, "_SETTABLE"):
            setattr(_CLIENT, name, value)
            return
        object.__getattribute__(self, "_deny")(name)

    def __delattr__(self, name):
        object.__getattribute__(self, "_deny")(name)

    def __repr__(self):
        return "<ClientProxy module=%r>" % self.module_name


class _ModuleRegisterProxy(_RegisterType):
    """self.register / kernel.register: registration goes through
    the real register, but kernel backdoor and unregistering other
    modules' commands are denied. module_name may be a callable
    (functional style: resolved from the loading module)."""

    def __init__(self, module_name, instance=None):
        object.__setattr__(self, "_module_name", module_name)
        object.__setattr__(self, "_instance", instance)

    @property
    def module_name(self):
        name = object.__getattribute__(self, "_module_name")
        if callable(name):
            return name() or "runtime"
        return name

    def _deny(self, name):
        raise CallInsecure(name, self.module_name)

    def _is_own_entry(self, entry):
        if not isinstance(entry, dict):
            return False
        owner = str(entry.get("module") or "").lower()
        if owner in _own_names(
                self.module_name,
                object.__getattribute__(self, "_instance")):
            return True
        handler = entry.get("handler")
        instance = object.__getattribute__(self, "_instance")
        return instance is not None and \
            getattr(handler, "__self__", None) is instance

    def unregister_command(self, name):
        entry = _STATE.commands.get(str(name).lower())
        if entry is not None and not self._is_own_entry(entry):
            self._deny("unregister_command(%r)" % (name,))
        return _REGISTER.unregister_command(name)

    def unregister_event(self, handler):
        own = [e for e in _STATE.event_handlers
               if e.get("handler") is handler]
        if own and not any(self._is_own_entry(e) for e in own):
            self._deny("unregister_event")
        return _REGISTER.unregister_event(handler)

    def __getattribute__(self, name):
        if name in ("module_name", "_deny", "_is_own_entry",
                    "unregister_command", "unregister_event",
                    "__class__", "__repr__", "__dir__"):
            return object.__getattribute__(self, name)
        if name in ("kernel", "_kernel") or (
                name.startswith("_")
                and not (name.startswith("__") and name.endswith("__"))):
            object.__getattribute__(self, "_deny")(name)
        return getattr(_REGISTER, name)

    def __setattr__(self, name, value):
        object.__getattribute__(self, "_deny")(name)

    def __repr__(self):
        return "<ModuleRegisterProxy module=%r>" % self.module_name


class _ModuleAllModulesProxy:
    """self.allmodules without raw db/client backdoors."""

    def __init__(self, module_name, instance, db, client):
        object.__setattr__(self, "_module_name", module_name)
        object.__setattr__(self, "_instance", instance)
        object.__setattr__(self, "_db", db)
        object.__setattr__(self, "_client", client)

    @property
    def modules(self):
        return list(_STATE.instances)

    @property
    def commands(self):
        return {name: entry["handler"]
                for name, entry in _STATE.commands.items()}

    @property
    def db(self):
        return object.__getattribute__(self, "_db")

    @property
    def client(self):
        return object.__getattribute__(self, "_client")

    @property
    def inline(self):
        return _INLINE

    @property
    def libraries(self):
        return list(_LIBRARIES)

    @property
    def security(self):
        return SecurityChecker(self.client, self.db)

    def lookup(self, name):
        return _ALLMODULES.lookup(name)

    def get_prefix(self):
        return _PREFIX

    def get_prefixes(self, event=None):
        return [_PREFIX]

    async def load_module(self, *args, **kwargs):
        return False

    async def unload_module(self, name=None, *args, **kwargs):
        instance = object.__getattribute__(self, "_instance")
        target = name if isinstance(name, _BaseModule) else \
            _ALLMODULES.lookup(str(name or ""))
        if target is None or target is not instance:
            raise CallInsecure(
                "unload_module(%r)" % (name,),
                object.__getattribute__(self, "_module_name"))
        return await _unload_instance(target)


class _ModuleKernelProxy(_KernelType):
    """self.kernel: safe facade (original ModuleKernelProxy).
    Protected registries/private names raise CallInsecure; use
    lookup_module / loaded_modules_view / system_modules_view /
    loaded_module_names for read-only introspection."""

    _LOCAL = frozenset({
        "module_name", "is_protected", "lookup_module",
        "get_loaded_module", "iter_loaded_module_names",
        "loaded_module_names", "loaded_modules_view",
        "system_modules_view", "client", "bot_client", "inline_bot",
        "register", "db", "db_manager", "config", "allmodules",
        "aliases", "save_config", "db_get", "db_set", "db_delete",
        "get_module_config", "save_module_config",
        "store_module_config_schema", "_deny", "_check_own",
        "__class__", "__repr__", "__dir__",
    })

    def __init__(self, module_name, instance=None):
        object.__setattr__(self, "_module_name", module_name)
        object.__setattr__(self, "_instance", instance)
        object.__setattr__(self, "_state", {})
        object.__setattr__(self, "_client_proxy",
                           _ModuleClientProxy(module_name))
        object.__setattr__(self, "_db_proxy",
                           _ModuleDbProxy(module_name, instance))
        object.__setattr__(self, "_register_proxy",
                           _ModuleRegisterProxy(module_name, instance))
        object.__setattr__(self, "_config_proxy",
                           _ConfigProxy(module_name))
        object.__setattr__(self, "_allmodules_proxy",
                           _ModuleAllModulesProxy(
                               module_name, instance,
                               object.__getattribute__(self, "_db_proxy"),
                               object.__getattribute__(
                                   self, "_client_proxy")))

    @property
    def module_name(self):
        return object.__getattribute__(self, "_module_name")

    def is_protected(self, name):
        return name in PROTECTED_KERNEL_NAMES or name.startswith("_")

    def _deny(self, name):
        raise CallInsecure(name, self.module_name)

    def _check_own(self, name, what):
        if str(name or "").lower() not in _own_names(
                self.module_name,
                object.__getattribute__(self, "_instance")):
            self._deny("%s(%r)" % (what, name))

    @property
    def client(self):
        return object.__getattribute__(self, "_client_proxy")

    @property
    def bot_client(self):
        return _KERNEL.bot_client

    @property
    def inline_bot(self):
        return _KERNEL.bot_client

    @property
    def register(self):
        return object.__getattribute__(self, "_register_proxy")

    @property
    def db(self):
        return object.__getattribute__(self, "_db_proxy")

    @property
    def db_manager(self):
        return object.__getattribute__(self, "_db_proxy")

    @property
    def config(self):
        return object.__getattribute__(self, "_config_proxy")

    @property
    def allmodules(self):
        return object.__getattribute__(self, "_allmodules_proxy")

    @property
    def aliases(self):
        return types.MappingProxyType(dict(_STATE.aliases))

    def save_config(self):
        return object.__getattribute__(self, "_config_proxy").flush()

    async def db_get(self, module, key, default=None):
        self._check_own(module, "db_get")
        return await _DB.db_get(module, key, default)

    async def db_set(self, module, key, value):
        self._check_own(module, "db_set")
        await _DB.db_set(module, key, value)

    async def db_delete(self, module, key):
        self._check_own(module, "db_delete")
        await _DB.db_delete(module, key)

    async def get_module_config(self, name):
        self._check_own(name, "get_module_config")
        return _DB.get_config(name)

    async def save_module_config(self, name, data=None):
        self._check_own(name, "save_module_config")
        return await _KERNEL.save_module_config(name, data)

    def store_module_config_schema(self, name, schema):
        self._check_own(name, "store_module_config_schema")
        return _KERNEL.store_module_config_schema(name, schema)

    def lookup_module(self, name, all_loaded=False):
        return _ALLMODULES.lookup(name)

    get_loaded_module = lookup_module

    def iter_loaded_module_names(self):
        names = {i.name for i in _STATE.instances}
        names.update(_SYSTEM_MODULE_NAMES)
        return tuple(sorted(names))

    @property
    def loaded_module_names(self):
        return self.iter_loaded_module_names()

    @property
    def loaded_modules_view(self):
        return types.MappingProxyType(
            {i.name: i for i in _STATE.instances})

    @property
    def system_modules_view(self):
        return types.MappingProxyType(_KERNEL.system_modules)

    def __getattribute__(self, name):
        if name in object.__getattribute__(self, "_LOCAL"):
            return object.__getattribute__(self, name)
        if name in PROTECTED_KERNEL_NAMES or (
                name.startswith("_")
                and not (name.startswith("__") and name.endswith("__"))):
            object.__getattribute__(self, "_deny")(name)
        state = object.__getattribute__(self, "_state")
        if name in state:
            return state[name]
        return getattr(_KERNEL, name)

    def __setattr__(self, name, value):
        if name in PROTECTED_KERNEL_NAMES or (
                name.startswith("_")
                and not (name.startswith("__") and name.endswith("__"))):
            object.__getattribute__(self, "_deny")(name)
        object.__getattribute__(self, "_state")[name] = value

    def __delattr__(self, name):
        object.__getattribute__(self, "_deny")(name)

    def __repr__(self):
        return "<ModuleKernelProxy module=%r>" % self.module_name


def _module_facades(module_name, instance):
    """(kernel, client, db, register, allmodules) proxies for one
    module instance; kernel proxy owns the shared sub-proxies."""
    kernel = _ModuleKernelProxy(module_name, instance)
    return kernel, kernel.client, kernel.db, kernel.register, \
        kernel.allmodules



# --------------------------------------------------------------------------
# Decorators: MCUB (module_base) + Hikka (loader) + security
# --------------------------------------------------------------------------

def _mark(func, attr, value):
    if not hasattr(func, attr):
        setattr(func, attr, [])
    getattr(func, attr).append(value)
    return func


def _validate_doc_kwargs(kwargs):
    invalid = [k for k in kwargs if not k.startswith("doc_")]
    if invalid:
        raise TypeError("unexpected keyword argument %r" % invalid[0])
    return kwargs


def mcub_command(pattern=None, *, alias=None, doc=None, doc_ru=None,
                 doc_en=None, **doc_kwargs):
    meta = {"alias": alias, "doc": doc, "doc_ru": doc_ru, "doc_en": doc_en}
    meta.update(_validate_doc_kwargs(doc_kwargs))
    if callable(pattern):
        func = pattern
        return _mark(func, "_mcub_commands",
                     (_command_name_from_attr(func.__name__), meta))

    def decorator(func):
        name = pattern or _command_name_from_attr(func.__name__)
        return _mark(func, "_mcub_commands", (name, meta))
    return decorator


def mcub_bot_command(pattern=None, *, alias=None, doc=None, doc_ru=None,
                 doc_en=None, **doc_kwargs):
    meta = {"alias": alias, "doc": doc, "doc_ru": doc_ru, "doc_en": doc_en}
    meta.update(_validate_doc_kwargs(doc_kwargs))
    if callable(pattern):
        func = pattern
        return _mark(func, "_mcub_bot_commands",
                     (_command_name_from_attr(func.__name__), meta))

    def decorator(func):
        name = pattern or _command_name_from_attr(func.__name__)
        return _mark(func, "_mcub_bot_commands", (name, meta))
    return decorator


def mcub_guest_command(pattern=None, *, alias=None, doc=None, doc_ru=None,
                 doc_en=None, **doc_kwargs):
    meta = {"alias": alias, "doc": doc, "doc_ru": doc_ru, "doc_en": doc_en}
    meta.update(_validate_doc_kwargs(doc_kwargs))
    if callable(pattern):
        func = pattern
        return _mark(func, "_mcub_guest_commands",
                     (_command_name_from_attr(func.__name__), meta))

    def decorator(func):
        name = pattern or _command_name_from_attr(func.__name__)
        return _mark(func, "_mcub_guest_commands", (name, meta))
    return decorator


def mcub_inline(pattern=None):
    if callable(pattern):
        func = pattern
        return _mark(func, "_mcub_inline",
                     _command_name_from_attr(func.__name__))

    def decorator(func):
        return _mark(func, "_mcub_inline",
                     pattern or _command_name_from_attr(func.__name__))
    return decorator


def mcub_callback(func=None, *, ttl=900):
    def decorator(f):
        return _mark(f, "_mcub_callbacks", {"ttl": ttl})
    return decorator(func) if func is not None else decorator


def mcub_watcher(func=None, *, bot_client=False, **tags):
    def decorator(f):
        return _mark(f, "_mcub_watchers",
                     {"bot_client": bot_client, "tags": tags})
    return decorator(func) if func is not None else decorator


def mcub_loop(interval=60, autostart=True, wait_before=False):
    def decorator(func):
        return _mark(func, "_mcub_loops", {
            "interval": interval, "autostart": autostart,
            "wait_before": wait_before})
    return decorator


def mcub_event(event_type, *args, bot_client=False, **kwargs):
    def decorator(func):
        return _mark(func, "_mcub_events", {
            "event_type": event_type, "args": args,
            "bot_client": bot_client, "kwargs": kwargs})
    return decorator


def mcub_inline_temp(func=None, *, ttl=300, allow_user=None, allow_ttl=100,
                     article=None, data=None):
    def decorator(f):
        return _mark(f, "_mcub_inline_temp", {
            "ttl": ttl, "allow_user": allow_user, "allow_ttl": allow_ttl,
            "article": article, "data": data})
    return decorator(func) if func is not None else decorator


def _simple_marker(attr):
    def decorator_factory(func=None):
        def decorator(f):
            return _mark(f, attr, True)
        return decorator(func) if func is not None else decorator
    return decorator_factory


mcub_method = _simple_marker("_mcub_methods")
mcub_on_install = _simple_marker("_mcub_on_install")
mcub_on_uninstall = _simple_marker("_mcub_uninstall")


def mcub_owner_only(func=None, *, only_admin=False):
    def decorator(f):
        return _mark(f, "_mcub_owner", {"only_admin": only_admin})
    return decorator(func) if func is not None else decorator


def mcub_permissions(func=None, *, log_level="error", **perms):
    def decorator(f):
        return _mark(f, "_mcub_permissions",
                     {"log_level": log_level, **perms})
    return decorator(func) if func is not None else decorator


def mcub_error_handler(func=None, *, log_level="error", reraise=False,
                       message=None):
    def decorator(f):
        return _mark(f, "_mcub_error_handler", {
            "log_level": log_level, "reraise": reraise, "message": message})
    return decorator(func) if func is not None else decorator


# security flags (hikka_compat/security.py values)
OWNER = 1 << 0
SUDO = 1 << 1
SUPPORT = 1 << 2
GROUP_OWNER = 1 << 3
GROUP_ADMIN_ADD_ADMINS = 1 << 4
GROUP_ADMIN_CHANGE_INFO = 1 << 5
GROUP_ADMIN_BAN_USERS = 1 << 6
GROUP_ADMIN_DELETE_MESSAGES = 1 << 7
GROUP_ADMIN_PIN_MESSAGES = 1 << 8
GROUP_ADMIN_INVITE_USERS = 1 << 9
GROUP_ADMIN = 1 << 10
GROUP_MEMBER = 1 << 11
PM = 1 << 12
EVERYONE = 1 << 13
GROUP_ADMIN_ANY = (GROUP_ADMIN_ADD_ADMINS | GROUP_ADMIN_CHANGE_INFO
                   | GROUP_ADMIN_BAN_USERS | GROUP_ADMIN_DELETE_MESSAGES
                   | GROUP_ADMIN_PIN_MESSAGES | GROUP_ADMIN_INVITE_USERS
                   | GROUP_ADMIN)
DEFAULT_PERMISSIONS = OWNER
PUBLIC_PERMISSIONS = GROUP_OWNER | GROUP_ADMIN_ANY | GROUP_MEMBER | PM
ALL_PERMISSIONS = (1 << 14) - 1  # includes EVERYONE: unrestricted means everyone
BITMAP = {"OWNER": OWNER, "SUDO": SUDO, "SUPPORT": SUPPORT,
          "GROUP_OWNER": GROUP_OWNER,
          "GROUP_ADMIN_ADD_ADMINS": GROUP_ADMIN_ADD_ADMINS,
          "GROUP_ADMIN_CHANGE_INFO": GROUP_ADMIN_CHANGE_INFO,
          "GROUP_ADMIN_BAN_USERS": GROUP_ADMIN_BAN_USERS,
          "GROUP_ADMIN_DELETE_MESSAGES": GROUP_ADMIN_DELETE_MESSAGES,
          "GROUP_ADMIN_PIN_MESSAGES": GROUP_ADMIN_PIN_MESSAGES,
          "GROUP_ADMIN_INVITE_USERS": GROUP_ADMIN_INVITE_USERS,
          "GROUP_ADMIN": GROUP_ADMIN, "GROUP_MEMBER": GROUP_MEMBER,
          "PM": PM, "EVERYONE": EVERYONE}


def _sec(func, flags):
    func.security = getattr(func, "security", 0) | OWNER | flags
    return func


def sec_owner(func):
    return _sec(func, OWNER)


def sec_sudo(func):
    return _sec(func, SUDO)


def sec_support(func):
    return _sec(func, SUPPORT)


def sec_group_owner(func):
    return _sec(func, GROUP_OWNER)


def sec_group_admin(func):
    return _sec(func, GROUP_ADMIN)


def sec_group_member(func):
    return _sec(func, GROUP_MEMBER)


def sec_pm(func):
    return _sec(func, PM)


def sec_unrestricted(func):
    return _sec(func, ALL_PERMISSIONS)


def sec_inline_everyone(func):
    return _sec(func, EVERYONE)


class SecurityGroup:
    def __init__(self, name="", users=None, permissions=None):
        self.name = name
        self.users = users or []
        self.permissions = permissions or []


def _security_ids(value):
    """sudo/support list in any stored shape -> [int ids]."""
    ids = []
    if value is None:
        return ids
    if isinstance(value, dict):
        for key in ("id", "user_id", "tg_id"):
            if value.get(key) is not None:
                return _security_ids(value[key])
        for item in value.values():
            ids.extend(_security_ids(item))
        return ids
    if isinstance(value, (list, tuple, set)):
        for item in value:
            ids.extend(_security_ids(item))
        return ids
    if isinstance(value, str):
        for part in re.split(r"[\s,;]+", value.strip()):
            if part.isdigit() and int(part):
                ids.append(int(part))
        return ids
    if isinstance(value, (int, float)) and not isinstance(value, bool):
        return [int(value)] if value and value > 0 else []
    chat_id = _chat_id_from_ref(value)
    return [chat_id] if chat_id and chat_id > 0 else []


def _security_db_list(kind, db=None):
    """sudo/support ids from env + db buckets other loaders write:
    hikka.security/heroku.security/security/... x sudo/support."""
    ids = _security_ids(os.environ.get(
        "RCUB_%s_IDS" % kind.upper()))
    try:
        _cfg = _DB._kernel_config()
    except Exception:
        _cfg = {}
    if isinstance(_cfg, dict):
        for _k in (kind, kind + "_users", kind + "_ids",
                   "admins" if kind == "sudo" else kind):
            ids.extend(_security_ids(_cfg.get(_k)))
    db = db if db is not None else _DB
    owners = ("hikka.security", "heroku.security", "security",
              "core.security", "rcub.security", "hikka", "heroku",
              "hikka.loader", "loader", "ataraxia.security",
              "ataraxia.loader", "ataraxia", "elys.security",
              "elys.loader", "elys")
    keys = (kind, kind + "_users", kind + "_ids", kind + "_list")
    for owner in owners:
        try:
            bucket = db.get(owner)
        except Exception:
            bucket = None
        if isinstance(bucket, dict):
            for key in keys:
                ids.extend(_security_ids(bucket.get(key)))
            groups = bucket.get("groups")
            if isinstance(groups, dict):
                ids.extend(_security_ids(groups.get(kind)))
        for key in keys:
            try:
                ids.extend(_security_ids(db.get(owner, key)))
            except Exception:
                pass
    return list(dict.fromkeys(i for i in ids if i))


_ADMIN_RIGHT_FLAGS = {
    GROUP_ADMIN_ADD_ADMINS: "add_admins",
    GROUP_ADMIN_CHANGE_INFO: "change_info",
    GROUP_ADMIN_BAN_USERS: "ban_users",
    GROUP_ADMIN_DELETE_MESSAGES: "delete_messages",
    GROUP_ADMIN_PIN_MESSAGES: "pin_messages",
    GROUP_ADMIN_INVITE_USERS: "invite_users",
}


class SecurityChecker:
    """Hikka security check against what the event actually carries:
    sender id (owner/sudo/support), chat type (pm/group_member) and
    sender creator/admin_rights when Rust sent them. Unknown admin
    status fails closed; the owner (incl. outgoing) always passes."""

    def __init__(self, client=None, db=None, owner_id=None):
        self.client = client
        self.db = db
        self._owner = owner_id
        self._sudo = None
        self._support = None

    @property
    def owner(self):
        return self._owner or _STATE.owner_id

    @owner.setter
    def owner(self, value):
        self._owner = value

    @property
    def sudo(self):
        if self._sudo is not None:
            return list(self._sudo)
        return _security_db_list("sudo", self.db)

    @sudo.setter
    def sudo(self, value):
        self._sudo = _security_ids(value)

    @property
    def support(self):
        if self._support is not None:
            return list(self._support)
        return _security_db_list("support", self.db)

    @support.setter
    def support(self, value):
        self._support = _security_ids(value)

    @property
    def all_users(self):
        users = set(self.sudo) | set(self.support)
        if self.owner:
            users.add(abs(int(self.owner)))
        return list(users)

    @property
    def groups(self):
        result = []
        db = self.db if self.db is not None else _DB
        for owner in ("heroku.security", "hikka.security", "security",
                      "ataraxia.security", "elys.security"):
            try:
                bucket = db.get(owner, "config") or db.get(owner) or {}
            except Exception:
                bucket = {}
            raw = bucket.get("groups") if isinstance(bucket, dict) else None
            if isinstance(raw, list):
                for group in raw:
                    if isinstance(group, dict):
                        result.append(SecurityGroup(
                            group.get("name", ""),
                            _security_ids(group.get("users")),
                            group.get("permissions") or []))
                if result:
                    break
        return result

    def clear_cache(self):
        self._sudo = None
        self._support = None

    def get_flags(self, obj):
        """Hikka get_flags(user_id): flags OF THE USER (OWNER/SUDO/
        SUPPORT), not the id itself. A callable still yields its own
        .security bitmap (internal convenience)."""
        if callable(obj):
            return getattr(obj, "security", OWNER) or OWNER
        try:
            user_id = abs(int(obj))
        except (TypeError, ValueError):
            return getattr(obj, "security", 0) or 0
        flags = 0
        if self.owner and user_id == abs(int(self.owner)):
            flags |= OWNER | SUDO | SUPPORT
        if user_id in self.sudo:
            flags |= SUDO | SUPPORT
        if user_id in self.support:
            flags |= SUPPORT
        return flags

    async def check(self, message=None, func=None, *args, **kwargs):
        event = None
        for candidate in (kwargs.pop("message", None),
                          kwargs.pop("event", None),
                          kwargs.pop("call", None), message, func) + args:
            if candidate is not None and hasattr(candidate, "sender_id"):
                event = candidate
                break
        flags = None
        for candidate in (kwargs.pop("flags", None),
                          kwargs.pop("permissions", None),
                          kwargs.pop("security", None), func, message) + args:
            if isinstance(candidate, int) and not isinstance(
                    candidate, bool):
                flags = candidate
                break
            if callable(candidate) and getattr(
                    candidate, "security", None):
                flags = candidate.security
                break
        if flags is None:
            flags = OWNER | SUDO | SUPPORT
        if not flags:
            flags = OWNER
        if flags & EVERYONE:
            return True
        sender_id = kwargs.pop("user_id", None)
        if sender_id is None:
            sender_id = kwargs.pop("sender_id", None)
        if sender_id is None and event is not None:
            sender_id = getattr(event, "sender_id", None)
        sender_id = abs(int(sender_id)) if sender_id else 0
        owner_id = self.owner
        if owner_id and sender_id == abs(int(owner_id)):
            return True
        if event is not None and getattr(event, "outgoing", False):
            return True
        if flags & SUDO and sender_id in self.sudo:
            return True
        if flags & SUPPORT and sender_id in self.support:
            return True
        chat_id = kwargs.pop("chat_id", None)
        if chat_id is None and event is not None:
            chat_id = getattr(event, "chat_id", 0)
        chat_id = int(chat_id or 0)
        is_private = kwargs.pop("is_private", None)
        if is_private is None and event is not None:
            is_private = getattr(event, "is_private", None)
        if is_private is None:
            is_private = chat_id > 0
        if flags & PM and is_private:
            return True
        is_group = kwargs.pop("is_group", None)
        if is_group is None and event is not None:
            is_group = getattr(event, "is_group", None)
        if is_group is None:
            # Hikka: any negative chat_id counts for GROUP_MEMBER,
            # channels included (unrestricted must pass there);
            # admin/owner flags still need real rights below.
            is_group = chat_id < 0
        if flags & GROUP_MEMBER and is_group:
            return True
        sender = getattr(event, "sender", None) if event else None
        participant = kwargs.pop("participant", None) or getattr(
            sender, "participant", None)
        ptype = ""
        if isinstance(participant, dict):
            ptype = str(participant.get("type") or "")
        elif participant is not None:
            ptype = str(getattr(participant, "type", "") or "")
        is_creator = bool(
            kwargs.pop("is_creator", None)
            or kwargs.pop("group_owner", None)
            or getattr(sender, "creator", False)
            or getattr(sender, "is_creator", False)
            or ptype in ("creator", "owner"))
        if flags & GROUP_OWNER and is_group and is_creator:
            return True
        rights = kwargs.pop("admin_rights", None)
        if rights is None:
            rights = getattr(sender, "admin_rights", None)
        if rights is None and isinstance(participant, dict):
            rights = participant.get("admin_rights")

        def has_right(name):
            if isinstance(rights, dict):
                return bool(rights.get(name))
            return bool(getattr(rights, name, False))

        is_admin = bool(
            kwargs.pop("is_admin", None)
            or getattr(sender, "is_admin", False)
            or ptype == "admin" or is_creator
            or any(has_right(name)
                   for name in _ADMIN_RIGHT_FLAGS.values()))
        if flags & GROUP_ADMIN and is_group and is_admin:
            return True
        for flag, right in _ADMIN_RIGHT_FLAGS.items():
            if flags & flag and is_group and (
                    is_creator or has_right(right)):
                return True
        return False

    __call__ = check


# hikka loader decorators
def tds(cls):
    cls.__hikka_module__ = True
    return cls


def tag(*tags, **kwarg_tags):
    def inner(func):
        for name in tags:
            setattr(func, name, True)
        for name, value in kwarg_tags.items():
            setattr(func, name, value)
        return func
    return inner


def _hikka_decorator(attr, flag):
    def factory(*args, **kwargs):
        def decorator(func):
            setattr(func, attr, True)
            setattr(func, flag, True)
            setattr(func, "__command_kwargs__", dict(kwargs))
            for key, value in kwargs.items():
                try:
                    setattr(func, key, value)
                except (AttributeError, TypeError):
                    pass
            if args and isinstance(args[0], str):
                func.__explicit_name__ = args[0]
            return func
        if args and callable(args[0]):
            return decorator(args[0])
        return decorator
    return factory


hikka_command = _hikka_decorator("__hikka_command__", "is_command")
hikka_inline_handler = _hikka_decorator(
    "__hikka_inline_handler__", "is_inline_handler")
hikka_callback_handler = _hikka_decorator(
    "__hikka_callback_handler__", "is_callback_handler")
hikka_debug_method = _hikka_decorator(
    "__hikka_debug_method__", "is_debug_method")


def hikka_watcher(*args, **kwargs):
    positional = [a for a in args if isinstance(a, str)]

    def decorator(func):
        func.__hikka_watcher__ = True
        func.is_watcher = True
        merged = dict(kwargs)
        for name in positional:
            merged.setdefault(name, True)
        func.__watcher_kwargs__ = merged
        for key, value in merged.items():
            try:
                setattr(func, key, value)
            except (AttributeError, TypeError):
                pass
        return func
    if args and callable(args[0]):
        return decorator(args[0])
    return decorator


def hikka_on(event_type):
    def decorator(func):
        func.__hikka_on_event__ = event_type
        return func
    return decorator


def hikka_raw_handler(*updates):
    def decorator(func):
        func.is_raw_handler = True
        func.__raw_handler__ = True
        func.updates = updates
        return func
    return decorator


class InfiniteLoop:
    def __init__(self, func, interval=5, autostart=False,
                 wait_before=False, stop_clause=None):
        self.func = func
        self.interval = max(0.1, float(interval or 5))
        self.autostart = autostart
        self._wait_before = wait_before
        self._stop_clause = stop_clause
        self.module_instance = None
        self._kernel = None
        self.kernel = None
        self.status = False
        self.last_run = None
        self.last_error = None
        self.fail_count = 0
        self._task = None

    @property
    def is_running(self):
        return bool(self._task and not self._task.done()
                    and self.status)

    def restart(self, *args, **kwargs):
        self.stop()
        self.start(*args, **kwargs)

    def start(self, *args, **kwargs):
        if self._task is None or self._task.done():
            self._task = asyncio.ensure_future(
                self.actual_loop(*args, **kwargs))
            _STATE.loop_tasks.append(self._task)

    def stop(self, *args, **kwargs):
        self.status = False
        if self._task is not None:
            self._task.cancel()
            self._task = None

    async def actual_loop(self, *args, **kwargs):
        while self.module_instance is None:
            await asyncio.sleep(0.1)
        if isinstance(self._stop_clause, str) and self._stop_clause:
            try:
                self.module_instance.set(self._stop_clause, True)
            except Exception:
                pass
        self.status = True
        while self.status:
            if self._wait_before:
                await asyncio.sleep(self.interval)
            try:
                self.last_run = time.time()
                await _maybe_await(
                    self.func(self.module_instance, *args, **kwargs))
                self.last_error = None
                self.fail_count = 0
            except asyncio.CancelledError:
                break
            except Exception as e:
                self.last_error = e
                self.fail_count += 1
                if type(e).__name__ == "StopLoop":
                    break
                _log("loop %s failed:\n%s" % (
                    getattr(self.func, "__name__", "?"),
                    traceback.format_exc()))
            if not self._wait_before:
                await asyncio.sleep(self.interval)
        self.status = False


def hikka_loop(interval=5, autostart=False, wait_before=False,
               stop_clause=None):
    def wrapped(func):
        return InfiniteLoop(func, interval, autostart, wait_before,
                            stop_clause)
    return wrapped


class Placeholder:
    def __call__(self, func):
        meta = list(getattr(func, "__custom_placeholders__", []))
        meta.append({"key": func.__name__})
        func.__custom_placeholders__ = meta
        return func


hikka_placeholder = Placeholder()


# --------------------------------------------------------------------------
# Module base classes (MCUB ModuleBase, Hikka/Heroku loader.Module)
# --------------------------------------------------------------------------

def _class_attr(cls, name):
    for klass in cls.__mro__:
        if name in klass.__dict__:
            return klass.__dict__[name]
    return None


class _ArgsList(list):
    """Original args parser result: list with .args attribute."""
    @property
    def args(self):
        return list(self)


async def _animate(message, frames, interval=0.5, inline=False,
                   **kwargs):
    """Simple Hikka animate: edit the message through the frames,
    sleeping `interval` between them (frame may be text, a
    (text, delay) pair or {"text":..., "buttons":...})."""
    if isinstance(message, (list, tuple)) and isinstance(
            frames, Event):
        message, frames = frames, message
    if isinstance(frames, (str, dict)):
        frames = [frames]
    frames = list(frames or [])
    for index, frame in enumerate(frames):
        delay = interval
        edit_kwargs = dict(kwargs)
        if isinstance(frame, (list, tuple)) and len(frame) == 2 and \
                isinstance(frame[1], (int, float)):
            frame, delay = frame
        if isinstance(frame, dict):
            edit_kwargs.update({k: v for k, v in frame.items()
                                if k != "text"})
            frame = frame.get("text") or ""
        if isinstance(message, Event) and not isinstance(
                message, InlineMessage):
            # Live edit per frame (sleep below is between real
            # edits); sealed collector frames only rendered after
            # the handler, back-to-back, so nothing animated.
            buttons = edit_kwargs.pop("buttons", None)
            if buttons is None:
                buttons = edit_kwargs.pop("reply_markup", None)
            else:
                edit_kwargs.pop("reply_markup", None)
            if buttons is not None:
                edit_kwargs["buttons"] = buttons
            try:
                await message.edit(str(frame), **edit_kwargs)
            except Exception:
                pass
            if message.id and message._output_index is not None:
                # Collector fallback (no client): seal the frame
                # so the next one does not collapse into it.
                outputs = message._collector.outputs
                if 0 <= message._output_index < len(outputs):
                    outputs[message._output_index]["_sealed"] = True
                message._output_index = None
        elif isinstance(message, Event):
            buttons = edit_kwargs.pop("buttons", None)
            if buttons is None:
                buttons = edit_kwargs.pop("reply_markup", None)
            else:
                edit_kwargs.pop("reply_markup", None)
            message._collector.add(
                "edit", str(frame), message.chat_id, buttons,
                message_id=message.id or None, new_output=True,
                _sealed=True, **edit_kwargs)
            message.text = str(frame)
        elif callable(getattr(message, "edit", None)):
            await _maybe_await(message.edit(str(frame), **edit_kwargs))
        if index + 1 < len(frames) and delay:
            await asyncio.sleep(max(0.0, float(delay)))
    return message


class _BaseModule:
    name = "Unnamed"
    version = ""
    author = "unknown"
    description = {}
    dependencies = []
    banner_url = None
    strings = {}
    _ui_texts = {}
    config = None

    def __init__(self, kernel=None, client=None, register=None, *args, **kw):
        if getattr(self, "_rcub_setup", False):
            return
        self._rcub_setup = True
        self.inline = _INLINE
        self.subinline = _INLINE
        self.cache = _KERNEL.cache
        self._loops = []
        self._inline_temp_ids = {}
        self._watchers = []
        self._method_funcs = []
        self._on_install_funcs = []
        self._uninstall_funcs = []
        cls = type(self)
        raw_name = _class_attr(cls, "name")
        _library_base = globals().get("Library")
        if _library_base is not None and cls is not _library_base \
                and issubclass(cls, _library_base):
            raw_name = cls.__name__
        raw_strings = _class_attr(cls, "strings")
        if not raw_name or raw_name in ("Unnamed", "UnknownHikkaModule"):
            for _tbl in (raw_strings, _class_attr(cls, "strings_ru"),
                         _class_attr(cls, "strings_en")):
                if isinstance(_tbl, dict) and isinstance(
                        _tbl.get("name"), str) and _tbl["name"] not in (
                        "Unnamed", "UnknownHikkaModule"):
                    raw_name = _tbl["name"]; break
        if not raw_name or raw_name in ("Unnamed", "UnknownHikkaModule"):
            raw_name = getattr(_STATE, "current_module", None) or cls.__name__
        self.name = raw_name or cls.__name__
        # Per-module isolation facades (P0-2): never the shared
        # _KERNEL/_CLIENT/_DB/_REGISTER objects.
        (self.kernel, self.client, self.db, self.register,
         self.allmodules) = _module_facades(self.name, self)
        self._client = self.client
        self._register = self.register
        self._db = self.db
        self.security = SecurityChecker(self.client, self.db)
        self._security = self.security
        self.log = _ModuleLogger(self.name)
        self.logger = self.log
        if "_config" not in self.__dict__:
            raw_config = _class_attr(cls, "config")
            object.__setattr__(
                self, "_config",
                raw_config if isinstance(raw_config, ModuleConfig) else None)
        if "_strings_obj" not in self.__dict__:
            object.__setattr__(self, "_strings_obj", self._build_strings())
        self._bind_config()

    def __getattr__(self, name):
        # Complex modules touch self.inline/db/client in __init__
        # without super().__init__(): set up on first access.
        if name in ("inline", "subinline", "db", "client", "kernel",
                    "register", "allmodules", "security", "log",
                    "logger", "cache", "_loops", "_watchers",
                    "_method_funcs", "_on_install_funcs",
                    "_uninstall_funcs", "_inline_temp_ids"):
            if not self.__dict__.get("_rcub_setup"):
                _BaseModule.__init__(self)
            return self.__dict__[name]
        raise AttributeError(name)

    def _build_strings(self):
        cls = type(self)
        extra = {}
        for locale in _LANGS:
            table = _class_attr(cls, "strings_" + locale)
            if isinstance(table, dict):
                extra[locale] = table
        raw = _class_attr(cls, "strings")
        # strings = {"name": "eval"} names the langpack section;
        # otherwise the module name is tried as a section name.
        section = raw.get("name") if isinstance(raw, dict) else None
        return Strings(raw, _class_attr(cls, "_ui_texts"), extra,
                       name=section or getattr(self, "name", None))

    def _bind_config(self):
        config = self.__dict__.get("_config")
        if isinstance(config, ModuleConfig):
            # Loader binds twice per instance (__init__ + explicit
            # call after construction); the second bind with the
            # same owner and unchanged values is pure stat/merge
            # churn inside Modules startup.
            if getattr(config, "_rcub_bound_for", None) is self \
                    and getattr(config, "_rcub_bound_data", None) \
                    == config.to_dict():
                return
            config.bind_owner(self)
            saved = _DB.get_config(self.name)
            if saved:
                config.from_dict(saved)
            module_name = self.name
            config._persist = lambda data: _DB.set_config(module_name, data)
            try:
                # Publish defaults to kernel config.json so .cfg lists
                # this module with its keys even before first edit.
                data = config.to_dict()
                _DB.set_config(module_name, data)
                config._last_store = dict(data)
                config._rcub_bound_for = self
                config._rcub_bound_data = data
            except Exception:
                pass

    def __getattribute__(self, name):
        if name == "config":
            try:
                return object.__getattribute__(self, "_config")
            except AttributeError:
                pass
        if name == "strings":
            try:
                return object.__getattribute__(self, "_strings_obj")
            except AttributeError:
                pass
        return object.__getattribute__(self, name)

    def __setattr__(self, name, value):
        if name == "config":
            object.__setattr__(self, "_config", value)
            if getattr(self, "_rcub_setup", False):
                self._bind_config()
            return
        if name == "strings":
            if isinstance(value, Strings):
                object.__setattr__(self, "_strings_obj", value)
            elif isinstance(value, dict):
                object.__setattr__(self, "_strings_obj", Strings(
                    value, _class_attr(type(self), "_ui_texts"),
                    name=getattr(self, "name", None)))
            else:
                object.__setattr__(self, "_strings_obj", value)
            return
        object.__setattr__(self, name, value)

    # lifecycle (subclasses may override; loader calls these)
    async def on_load(self):
        for func in list(self._method_funcs):
            try:
                await _maybe_await(func(self))
            except Exception:
                self.log.error("@method %s failed:\n%s" % (
                    getattr(func, "__name__", "?"), traceback.format_exc()))

    async def on_install(self):
        for func in list(self._on_install_funcs):
            try:
                await _maybe_await(func(self))
            except Exception:
                self.log.error("@on_install %s failed:\n%s" % (
                    getattr(func, "__name__", "?"), traceback.format_exc()))

    async def on_unload(self):
        for func in list(self._uninstall_funcs):
            try:
                await _maybe_await(func(self))
            except Exception:
                pass

    async def on_reload(self):
        pass

    async def on_config_update(self, key, old_value, new_value):
        pass

    async def on_language_change(self, new_lang):
        pass

    def internal_init(self):
        if not getattr(self, "_rcub_setup", False):
            _BaseModule.__init__(self)
        self._bind_config()

    # helpers modules expect
    @property
    def tg_id(self):
        return getattr(self, "_tg_id", None) or _STATE.owner_id or 0

    @tg_id.setter
    def tg_id(self, value):
        object.__setattr__(self, "_tg_id", value)

    def get_prefix(self, event=None):
        return _PREFIX

    def get_prefixes(self, event=None):
        prefixes = [_PREFIX]
        for owner, key in (("hikka.loader", "prefixes"),
                           ("heroku.loader", "prefixes"),
                           ("loader", "prefixes"),
                           ("hikka.loader", "prefix")):
            value = _DB.get(owner, key)
            if isinstance(value, str):
                value = [value]
            for prefix in value or []:
                if isinstance(prefix, str) and prefix \
                        and prefix not in prefixes:
                    prefixes.append(prefix)
        return prefixes

    def get_string(self, key, *args, **kwargs):
        default = kwargs.pop("default", None)
        value = self.strings.get(key)
        if value is None:
            return default if default is not None else key
        if args or kwargs:
            try:
                return str(value).format(*args, **kwargs)
            except Exception:
                return str(value)
        return value

    async def animate(self, message, frames=None, interval=0.5,
                      inline=False, **kwargs):
        if frames is None and isinstance(message, (list, tuple)):
            raise TypeError("animate(message, frames) needs a message")
        if isinstance(frames, (int, float)):
            interval, frames = frames, kwargs.pop("frames", [])
        return await _animate(message, frames, interval=interval,
                              inline=inline, **kwargs)

    def get_lang(self):
        return _LANG

    @property
    def lang(self):
        return _LANG

    def args(self, event):
        raw = getattr(event, "args", "") or ""
        if not raw:
            text = getattr(event, "text", "") or ""
            raw = text.split(None, 1)[1] if " " in text else ""
        try:
            import shlex
            parts = shlex.split(raw)
        except ValueError:
            parts = raw.split()
        return _ArgsList(parts)

    def args_raw(self, event):
        return getattr(event, "args", "") or ""

    def args_html(self, event):
        return _escape_html(getattr(event, "args", "") or "")

    async def answer(self, event, text, **kwargs):
        return await event.answer(text, **kwargs)

    async def edit(self, event, text, **kwargs):
        if kwargs.pop("as_html", None):
            kwargs.setdefault("parse_mode", "html")
        if "reply_markup" in kwargs:
            kwargs["buttons"] = kwargs.pop("reply_markup")
        return await event.edit(text, **kwargs)

    async def reply(self, event, text, **kwargs):
        if kwargs.pop("as_html", None):
            kwargs.setdefault("parse_mode", "html")
        if "reply_markup" in kwargs:
            kwargs["buttons"] = kwargs.pop("reply_markup")
        return await event.reply(text, **kwargs)

    async def invoke(self, command, args="", message=None, **kwargs):
        """Hikka invoke(command, args="", message=None); the MCUB
        invoke(command, event, args) shape still works. With a
        message, the command runs in that chat/collector and the
        fake event is returned; without one, the result dict is."""
        event = message or kwargs.pop("event", None)
        if isinstance(args, Event):
            # invoke(cmd, event, "args")
            event, args = args, message if isinstance(message, str) \
                else kwargs.pop("args", "")
        if "args" in kwargs:
            args = kwargs.pop("args")
        command = str(command or "")
        if not args and " " in command.strip():
            command, args = command.strip().split(None, 1)
        args = "" if args is None else str(args)
        name = _normalize_command_name(command)
        entry = _STATE.commands.get(name) or _STATE.commands.get(
            _STATE.aliases.get(name, ""))
        if entry is None:
            return None
        shared = isinstance(event, Event)
        collector = Collector()
        ev = Event(
            text=_PREFIX + name + (" " + args if args else ""),
            args=args,
            chat_id=getattr(event, "chat_id", 0)
            or kwargs.get("chat_id", 0),
            sender_id=getattr(event, "sender_id", None)
            or _STATE.owner_id or 0,
            outgoing=getattr(event, "outgoing", True),
            collector=collector, name=name,
            message_id=getattr(event, "id", 0) or 0,
            extra={"is_private": getattr(event, "is_private", None),
                   "is_group": getattr(event, "is_group", None),
                   "is_channel": getattr(event, "is_channel", None)}
            if shared else None)
        await _invoke(entry["handler"], ev, collector, entry["module"],
                      report_error=True)
        if shared:
            for output in collector.outputs:
                output["_sealed"] = True
            event._collector.outputs.extend(collector.outputs)
            event._collector.actions.extend(collector.actions)
            return ev
        return collector.result()

    def inline_temp(self, func=None, ttl=300, allow_user=None,
                    allow_ttl=100, article=None, data=None):
        # Original ModuleBase.inline_temp(func, ...): registers the
        # bound handler and returns its temp id.
        if func is None:
            def decorator(f):
                temp_id = _register_input_temp(
                    _bound_temp(self, f), ttl=ttl, allow_user=allow_user,
                    allow_ttl=allow_ttl, article=article, data=data,
                    module_name=self.name)
                self._inline_temp_ids[
                    "%s:%s" % (self.name, f.__name__)] = temp_id
                return f
            return decorator
        handler = func
        if getattr(func, "__self__", None) is None:
            handler = _bound_temp(self, func)
        temp_id = _register_input_temp(
            handler, ttl=ttl, allow_user=allow_user,
            allow_ttl=allow_ttl, article=article, data=data,
            module_name=self.name)
        self._inline_temp_ids[
            "%s:%s" % (self.name, getattr(func, "__name__", ""))] = temp_id
        return temp_id

    def get_inline_temp_id(self, method_name, module_name=None):
        # Original: key = f"{module_name or self.name}:{method_name}".
        ids = getattr(self, "_inline_temp_ids", None) or {}
        key = "%s:%s" % (module_name or self.name, method_name)
        if key in ids:
            return ids[key]
        # Decorated handler registered under the instance name may
        # differ in case from the class name the module asks with.
        for stored, temp_id in ids.items():
            if stored.lower() == key.lower():
                return temp_id
        return None

    def lookup_module(self, module_name, all_loaded=False):
        return _ALLMODULES.lookup(module_name)

    def require_module(self, module_name, all_loaded=False):
        module = _ALLMODULES.lookup(module_name)
        if module is None:
            raise LookupError("Module %s is not loaded" % module_name)
        return module

    lookup = lookup_module

    def get(self, key, default=None):
        return _DB.get(self.name, key, default)

    def set(self, key, value):
        _DB.set(self.name, key, value)

    def pointer(self, key, default=None, item_type=None):
        return _DB.pointer(self.name, key, default, item_type)

    async def save_config(self):
        config = self.__dict__.get("_config")
        if isinstance(config, ModuleConfig):
            _DB.set_config(self.name, config.to_dict())

    def callback_button(self, text, handler, ttl=900, args=(),
                        kwargs=None, data=None, style=None, icon=None,
                        allow_user=None, allow_ttl=100, **kw):
        return _ButtonFactory(self).inline(
            text, handler, data=data, args=args, kwargs=kwargs, ttl=ttl,
            style=style, icon=icon, allow_user=allow_user,
            allow_ttl=allow_ttl)

    @property
    def Button(self):
        return _ButtonFactory(self)

    async def import_lib(self, url, name=None, suspend_on_error=False):
        return await _import_lib(
            url, name, suspend_on_error=suspend_on_error)

    def __repr__(self):
        return "<%s %s>" % (type(self).__name__, getattr(self, "name", "?"))


class ModuleBase(_BaseModule):
    """MCUB class-style module base."""

    _cmd_registry = []
    _inline_registry = []
    _callback_registry = []
    _watcher_registry = []
    _loop_registry = []
    _event_registry = []
    _method_registry = []
    _on_install_registry = []
    _uninstall_registry = []
    _bot_cmd_registry = []
    _guest_cmd_registry = []
    _owner_registry = []
    _permission_registry = []
    _error_handler_registry = []
    _inline_temp_registry = []

    def __init_subclass__(cls, **kwargs):
        super().__init_subclass__(**kwargs)
        for attr in ("_cmd_registry", "_inline_registry",
                     "_callback_registry", "_watcher_registry",
                     "_loop_registry", "_event_registry", "_method_registry",
                     "_on_install_registry", "_uninstall_registry",
                     "_bot_cmd_registry", "_guest_cmd_registry",
                     "_owner_registry", "_permission_registry",
                     "_error_handler_registry", "_inline_temp_registry"):
            setattr(cls, attr, [])
        for attr in list(cls.__dict__.values()):
            if not callable(attr):
                continue
            for pattern, meta in getattr(attr, "_mcub_commands", []):
                cls._cmd_registry.append((pattern, attr, meta))
            for pattern in getattr(attr, "_mcub_inline", []):
                cls._inline_registry.append((pattern, attr))
            for info in getattr(attr, "_mcub_callbacks", []):
                cls._callback_registry.append((attr, info["ttl"]))
            for info in getattr(attr, "_mcub_watchers", []):
                cls._watcher_registry.append(
                    (attr, info["bot_client"], info["tags"]))
            for info in getattr(attr, "_mcub_loops", []):
                cls._loop_registry.append(
                    (attr, info["interval"], info["autostart"],
                     info["wait_before"]))
            for info in getattr(attr, "_mcub_events", []):
                cls._event_registry.append(
                    (attr, info["event_type"], info["args"],
                     info["bot_client"], info["kwargs"]))
            if getattr(attr, "_mcub_methods", None):
                cls._method_registry.append(attr)
            for info in getattr(attr, "_mcub_inline_temp", []):
                cls._inline_temp_registry.append((attr, info))
            if getattr(attr, "_mcub_on_install", None):
                cls._on_install_registry.append(attr)
            if getattr(attr, "_mcub_uninstall", None):
                cls._uninstall_registry.append(attr)
            for pattern, meta in getattr(attr, "_mcub_bot_commands", []):
                cls._bot_cmd_registry.append((pattern, attr, meta))
            for pattern, meta in getattr(attr, "_mcub_guest_commands", []):
                cls._guest_cmd_registry.append((pattern, attr, meta))
            for info in getattr(attr, "_mcub_owner", []):
                cls._owner_registry.append((attr, info))
            for info in getattr(attr, "_mcub_permissions", []):
                cls._permission_registry.append((attr, info))
            for info in getattr(attr, "_mcub_error_handler", []):
                cls._error_handler_registry.append((attr, info))


class HikkaModule(_BaseModule):
    """Hikka/Heroku loader.Module."""

    strings = {"name": "UnknownHikkaModule"}
    strings_ru = {}
    strings_en = {}


class Library(_BaseModule):
    """Hikka/Heroku loader.Library: name is the class name (*Lib),
    internal_init() wires db/client/allmodules/inline/lookup, then
    import_lib runs init() and hydrates LibraryConfig."""

    strings = {"name": "UnknownLibrary"}

    def internal_init(self):
        if not getattr(self, "_rcub_setup", False):
            _BaseModule.__init__(self)
        self.name = type(self).__name__
        self._allmodules_ref = getattr(
            self, "allmodules", None) or _ALLMODULES
        self.lookup = self._allmodules_ref.lookup
        config = self.__dict__.get("_config")
        if isinstance(config, ModuleConfig):
            # Rebind under the class name even if __init__ bound the
            # config before the name was corrected.
            config._rcub_bound_for = None
        self._bind_config()

    @property
    def allclients(self):
        ref = getattr(self, "_allmodules_ref", None) or _ALLMODULES
        return getattr(ref, "allclients", []) or []

    def _lib_get(self, key, default=None):
        return _DB.get(type(self).__name__, key, default)

    def _lib_set(self, key, value):
        _DB.set(type(self).__name__, key, value)

    def _lib_pointer(self, key, default=None, item_type=None):
        return _DB.pointer(type(self).__name__, key, default,
                           item_type)


# --------------------------------------------------------------------------
# utils (hikka.utils / heroku.utils / mcub_utils.utils)
# --------------------------------------------------------------------------

def _event_args(event):
    args = getattr(event, "args", None)
    if isinstance(args, str):
        return args
    text = getattr(event, "text", "") or ""
    parts = text.split(maxsplit=1)
    return parts[1] if len(parts) > 1 else ""


async def _utils_answer(message, text="", **kwargs):
    if isinstance(message, Event):
        return await message.answer(text, **kwargs)
    collector = _CURRENT.get()
    if collector is not None:
        collector.add("reply", text, None, kwargs.get("buttons"))
    return message


async def _utils_answer_file(message, file=None, caption=None, **kwargs):
    if isinstance(message, Event) and file is not None:
        kwargs.setdefault("reply_to", message.id or None)
        return await _CLIENT.send_file(
            message.chat_id, file, caption=caption or "", **kwargs)
    if isinstance(message, Event):
        return await message.reply(caption or "[file]", **kwargs)
    return message


def _get_args(message):
    return _event_args(message).split()


def _get_args_raw(message):
    return _event_args(message)


def _get_args_split_by(message, separator):
    raw = _event_args(message)
    return raw.split(separator) if raw else []


def _mention(user, name=None):
    entity = _entity_from_ref(user)
    if name:
        entity.first_name = name
    return entity.mention


async def _get_user(message):
    if isinstance(message, Event):
        return message.sender
    return Entity(0)


async def _get_target(message, args=None):
    raw = args if args is not None else _event_args(message)
    token = (raw or "").strip().split()[0] if (raw or "").strip() else ""
    if not token and isinstance(message, Event):
        return message.sender
    return _entity_from_ref(token)


_PLACEHOLDERS = {}


def _register_placeholder(key, func=None, **kwargs):
    if func is not None:
        _PLACEHOLDERS[key] = func
    return func


def _smart_split(text, length=4096, **kwargs):
    text = str(text)
    return [text[i:i + length] for i in range(0, len(text), length)] or [""]


def _raw_stub(namespace, name, **kwargs):
    return _tl_function_class(namespace, name)(**kwargs)


async def _invite_inline_bot(client, peer):
    username = _INLINE.bot_username or os.environ.get(
        "RCUB_INLINE_BOT_USERNAME") or ""
    if not username:
        _log("invite_inline_bot: inline bot username unknown, skipping")
        return False
    try:
        bot = await _CLIENT.get_entity(username)
        await _CLIENT(_raw_stub(
            "channels", "InviteToChannelRequest",
            channel=peer, users=[bot]))
        return True
    except Exception as e:
        _log("invite_inline_bot failed: %s" % e)
        return False


async def _asset_channel(client, title, description="", *, channel=False,
                         silent=False, archive=False, invite_bot=False,
                         avatar=None, ttl=None, forum=False,
                         hide_general=False, _folder=None, **kwargs):
    """Hikka utils.asset_channel: find by title in dialogs or create,
    returns (peer, created). Cache 300s like the original."""
    del silent, avatar, _folder
    cached = _STATE.asset_cache.get(title)
    if cached and cached.get("exp", 0) > time.time():
        return cached.get("peer"), False
    try:
        async for dialog in _CLIENT.iter_dialogs():
            dialog_title = getattr(dialog, "title", None) or getattr(
                getattr(dialog, "entity", None), "title", None)
            if dialog_title != title:
                continue
            peer = getattr(dialog, "entity", None) or dialog
            _STATE.asset_cache[title] = {
                "peer": peer, "exp": time.time() + 300}
            if invite_bot:
                await _invite_inline_bot(client, peer)
            return peer, False
    except Exception as e:
        _log("asset_channel dialog search failed: %s" % e)
    result = await _CLIENT(_raw_stub(
        "channels", "CreateChannelRequest", title=title,
        about=description, megagroup=not channel, broadcast=channel,
        forum=forum))
    peer = None
    for attr in ("chats", "chat", "channel", "peer"):
        value = getattr(result, attr, None)
        if isinstance(value, list) and value:
            peer = value[0]
            break
        if value is not None:
            peer = value
            break
    if peer is None:
        raise RPCError("asset_channel: CreateChannel returned no chat")
    if invite_bot:
        await _invite_inline_bot(client, peer)
    if archive:
        try:
            await _CLIENT.edit_folder(peer, 1)
        except Exception:
            pass
    if ttl:
        try:
            await _CLIENT(_raw_stub(
                "messages", "SetHistoryTTLRequest", peer=peer,
                period=ttl))
        except Exception:
            pass
    if hide_general and forum:
        try:
            await _CLIENT(_raw_stub(
                "messages", "EditForumTopicRequest", peer=peer,
                topic_id=1, hidden=True))
        except Exception:
            pass
    _STATE.asset_cache[title] = {"peer": peer, "exp": time.time() + 300}
    return peer, True


async def _asset_forum_topic(client, db, peer, title, description=None,
                             icon_emoji_id=None, invite_bot=False,
                             **kwargs):
    del invite_bot
    entity = peer
    try:
        entity = await _CLIENT.get_entity(peer)
    except Exception:
        pass
    try:
        result = await _CLIENT(_raw_stub(
            "messages", "GetForumTopicsRequest", peer=entity,
            offset_date=0, offset_id=0, offset_topic=0, limit=100))
        for topic in getattr(result, "topics", []) or []:
            if getattr(topic, "title", None) == title:
                return topic
    except Exception:
        pass
    result = await _CLIENT(_raw_stub(
        "messages", "CreateForumTopicRequest", peer=entity, title=title,
        icon_emoji_id=icon_emoji_id,
        random_id=random.getrandbits(63)))
    topic_id = getattr(result, "id", None) or getattr(
        getattr(result, "topic", None), "id", None)
    topic = types.SimpleNamespace(id=topic_id, title=title, peer=entity)
    if description:
        try:
            await _CLIENT.send_message(entity, description,
                                       reply_to=topic_id)
        except Exception:
            pass
    return topic


async def _utils_dnd(client, peer, archive=True, **kwargs):
    settings = _tl_type_class("InputPeerNotifySettings")(
        show_previews=False, silent=True,
        mute_until=int(time.time()) + 365 * 24 * 3600)
    notify_peer = _tl_type_class("InputNotifyPeer")(peer=peer)
    await _CLIENT(_raw_stub(
        "account", "UpdateNotifySettingsRequest",
        peer=notify_peer, settings=settings))
    if archive:
        try:
            await _CLIENT.edit_folder(peer, 1)
        except Exception:
            pass
    return True


async def _run_sync(func, *args, **kwargs):
    import functools
    return await asyncio.get_running_loop().run_in_executor(
        None, functools.partial(func, *args, **kwargs))


# --- utils semantics (elys/utils/*.py __all__, Hikka/Heroku same) ---
_TG_HTML_TAGS = {
    "b", "strong", "i", "em", "u", "ins", "s", "strike", "del",
    "code", "pre", "a", "tg-emoji", "tg-spoiler", "spoiler",
    "blockquote", "br"}
_TAG_TOKEN_RE = re.compile(
    r"<(/?)([a-zA-Z][a-zA-Z0-9-]*)((?:\s[^<>]*)?)(/?)>")
_EMOJI_RE = re.compile(
    "[\U0001F000-\U0001FAFF\u2600-\u27BF\uFE0F\u200D"
    "\U0001F1E6-\U0001F1FF]+")


def _utils_remove_emoji(text):
    return _EMOJI_RE.sub("", str(text or ""))


def _utils_validate_html(html):
    """Drop broken/unknown tags, escape stray <>& in text, close
    tags left open. Telegram-supported tags pass through."""
    text = str(html or "")
    out, stack, pos = [], [], 0
    for match in _TAG_TOKEN_RE.finditer(text):
        out.append(_escape_html(text[pos:match.start()]))
        pos = match.end()
        closing, name, attrs, self_close = (
            match.group(1), match.group(2).lower(),
            match.group(3) or "", match.group(4))
        if name not in _TG_HTML_TAGS:
            continue
        if name == "br":
            out.append("<br>")
            continue
        if closing:
            if name in stack:
                while stack and stack[-1] != name:
                    out.append("</%s>" % stack.pop())
                stack.pop()
                out.append("</%s>" % name)
            continue
        if name == "a":
            href = re.search(
                r"href\s*=\s*(?:\"([^\"]*)\"|'([^']*)'|(\S+))",
                attrs)
            url = next((g for g in href.groups() if g), "") \
                if href else ""
            out.append('<a href="%s">' % _escape_html(url).replace(
                '"', "&quot;") if url else "<a>")
        elif name == "tg-emoji":
            emoji_id = re.search(r"emoji-id\s*=\s*[\"']?(\d+)",
                                 attrs)
            out.append('<tg-emoji emoji-id="%s">' % emoji_id.group(1)
                       if emoji_id else "<tg-emoji>")
        elif name == "code":
            lang = re.search(r"class\s*=\s*[\"']language-([\w+-]+)",
                             attrs)
            out.append('<code class="language-%s">' % lang.group(1)
                       if lang else "<code>")
        else:
            out.append("<%s>" % name)
        if self_close:
            out.append("</%s>" % name)
        else:
            stack.append(name)
    out.append(_escape_html(text[pos:]))
    while stack:
        out.append("</%s>" % stack.pop())
    return "".join(out)


def _utils_escape_non_html(text):
    """Escape everything except Telegram-supported tags."""
    text = _text_of(text)
    out, pos = [], 0
    for match in _TAG_TOKEN_RE.finditer(text):
        if match.group(2).lower() in _TG_HTML_TAGS:
            out.append(_escape_html(text[pos:match.start()]))
            out.append(match.group(0))
            pos = match.end()
    out.append(_escape_html(text[pos:]))
    return "".join(out)


def _utils_escape_quotes(text):
    return _escape_html(text).replace('"', "&quot;")


def _utils_get_lang_flag(code):
    code = [c for c in str(code or "").lower() if c.isalnum()]
    if len(code) == 2:
        return "".join(
            chr(ord(c.upper()) + (ord("\U0001F1E6") - ord("A")))
            for c in code)
    return str(code or "") if not code else "".join(code)


def _utils_mime_type(message):
    media = getattr(message, "media", None)
    for candidate in (media, getattr(message, "document", None),
                      getattr(media, "document", None)):
        mime = getattr(candidate, "mime_type", None)
        if mime:
            return str(mime)
    extra = getattr(message, "_extra", None) or {}
    if isinstance(extra, dict):
        media_dict = extra.get("media") or {}
        if isinstance(media_dict, dict) and media_dict.get(
                "mime_type"):
            return str(media_dict["mime_type"])
    return ""


def _utils_get_topic(message):
    form = getattr(message, "form", None)
    if isinstance(form, dict) and form.get("top_msg_id"):
        return form["top_msg_id"]
    topic = getattr(message, "topic_id", None) \
        or getattr(message, "reply_to_top_id", None)
    if topic:
        return topic
    reply_to = getattr(message, "reply_to", None)
    if reply_to is not None:
        if getattr(reply_to, "forum_topic", False):
            return getattr(reply_to, "reply_to_top_id", None) \
                or getattr(reply_to, "reply_to_msg_id", None)
        return getattr(reply_to, "top_msg_id", None)
    return None


async def _utils_get_topic_id(db, topic_name):
    try:
        cache = db.get("elys.forums", "forums_cache", {}) or {}
    except Exception:
        return None
    if not isinstance(cache, dict):
        return None
    for topics in cache.values():
        if isinstance(topics, dict) and topics.get(topic_name):
            return topics[topic_name]
    return None


def _utils_get_kwargs():
    frame = inspect.currentframe()
    try:
        caller = frame.f_back if frame else None
        if caller is None:
            return {}
        keys, _, _, values = inspect.getargvalues(caller)
        return {k: values[k] for k in keys if k != "self"}
    finally:
        del frame


def _utils_get_args_bool(message):
    result = []
    for arg in _get_args(message):
        lower = str(arg).lower()
        if lower in ("true", "yes", "1", "on"):
            result.append(True)
        elif lower in ("false", "no", "0", "off"):
            result.append(False)
    return result


def _utils_iter_attrs(obj):
    for name in dir(obj):
        try:
            yield name, getattr(obj, name)
        except Exception:
            continue


def _utils_check_url(url):
    try:
        return bool(urlparse(str(url)).netloc)
    except Exception:
        return False


def _utils_sanitise_text(text, **kwargs):
    return re.sub(r"</?emoji(?:\s[^>]*)?>", "", str(text or ""))


def _utils_format_file_size(size):
    try:
        size = float(size or 0)
    except (TypeError, ValueError):
        return "0 B"
    for unit in ("B", "KB", "MB", "GB", "TB"):
        if abs(size) < 1024 or unit == "TB":
            return "%s %s" % (
                int(size) if unit == "B" else round(size, 2), unit)
        size /= 1024
    return "%s TB" % round(size, 2)


def _utils_get_placeholders(module_name=None, *args, **kwargs):
    result = {}
    for key, func in list(_PLACEHOLDERS.items()):
        try:
            result[key] = func() if callable(func) else func
        except Exception:
            result[key] = ""
    return result


def _utils_unregister_placeholders(module_name=None, *args, **kw):
    removed = 0
    for key in list(_PLACEHOLDERS):
        if module_name is None or str(key).startswith(
                str(module_name)):
            del _PLACEHOLDERS[key]
            removed += 1
    return removed


def _rich_message_to_html(rich, *args, **kwargs):
    """elys.utils.rich.rich_message_to_html: dict/str rich payload
    -> HTML text (blocks joined, text fields escaped)."""
    if rich is None:
        return ""
    if isinstance(rich, str):
        return rich
    if isinstance(rich, dict):
        for key in ("html", "rich_html", "text", "markdown"):
            if isinstance(rich.get(key), str) and rich[key]:
                return rich[key]
        blocks = rich.get("blocks") or rich.get("items") or []
        return "\n".join(
            _rich_message_to_html(block) for block in blocks)
    if isinstance(rich, (list, tuple)):
        return "\n".join(_rich_message_to_html(x) for x in rich)
    text = getattr(rich, "text", None)
    return str(text) if text else ""


_BOOT_TS = time.time()


def _utils_uptime():
    return max(0, int(time.time() - _BOOT_TS))


def _utils_formatted_uptime():
    seconds = _utils_uptime()
    days, seconds = divmod(seconds, 86400)
    hours, seconds = divmod(seconds, 3600)
    minutes, seconds = divmod(seconds, 60)
    parts = []
    if days:
        parts.append("%dd" % days)
    if hours:
        parts.append("%dh" % hours)
    if minutes:
        parts.append("%dm" % minutes)
    parts.append("%ds" % seconds)
    return " ".join(parts)


def _utils_ram_mb():
    try:
        with open("/proc/self/status", encoding="utf-8") as f:
            for line in f:
                if line.startswith("VmRSS:"):
                    return int(line.split()[1]) / 1024
    except Exception:
        pass
    return 0.0



_UTILS_ATTRS = {
    "answer": _utils_answer,
    "answer_file": _utils_answer_file,
    "get_args": _get_args,
    "get_args_raw": _get_args_raw,
    "get_args_split_by": _get_args_split_by,
    "get_args_html": lambda m: _escape_html(_event_args(m)),
    "get_args_int": lambda m: [int(x) for x in _get_args(m)
                               if str(x).lstrip("-").isdigit()],
    "get_args_bool": _utils_get_args_bool,
    "get_kwargs": _utils_get_kwargs,
    "iter_attrs": _utils_iter_attrs,
    "validate_html": _utils_validate_html,
    "get_chat_id": lambda m: getattr(m, "chat_id", 0),
    "get_entity_id": lambda e: getattr(e, "id", 0),
    "escape_html": _escape_html,
    "escape_non_html": _utils_escape_non_html,
    "escape_quotes": _utils_escape_quotes,
    "remove_html": _strip_html,
    "remove_emoji": _utils_remove_emoji,
    "sanitize_text": _utils_sanitise_text,
    "sanitise_text": _utils_sanitise_text,
    "get_lang_flag": _utils_get_lang_flag,
    "ascii_face": lambda: "(\u2022\u203f\u2022)",
    "check_url": _utils_check_url,
    "is_url": _utils_check_url,
    "get_entity_url": lambda e, openmessage=False:
        "tg://user?id=%s" % getattr(e, "id", 0),
    "get_link": lambda u: "tg://user?id=%s" % getattr(u, "id", 0),
    "mention": _mention,
    "get_user": _get_user,
    "get_target": _get_target,
    "get_topic": _utils_get_topic,
    "get_topic_id": _utils_get_topic_id,
    "mime_type": _utils_mime_type,
    "get_message_link": lambda m, chat=None:
        "tg://openmessage?user_id=%s&message_id=%s" % (
            getattr(m, "chat_id", 0), getattr(m, "id", 0)),
    "has_media": lambda m: bool(getattr(m, "media", None)),
    "extract_urls": lambda t: re.findall(
        r"https?://[^\s<>\"']+", str(t or "")),
    "censor": lambda t, *a, **k: str(t or ""),
    "is_serializable": lambda v: _jsonable(v) is not None,
    "smart_split": _smart_split,
    "array_sum": lambda arrays: [item for arr in arrays for item in arr],
    "run_sync": _run_sync,
    "run_async": lambda func, *a, **k: asyncio.ensure_future(
        func(*a, **k)) if inspect.iscoroutinefunction(func)
        else func(*a, **k),
    "rand": lambda size: "".join(
        random.choice("abcdefghijklmnopqrstuvwxyz0123456789")
        for _ in range(size)),
    "chunks": lambda lst, n: [list(lst)[i:i + n]
                              for i in range(0, len(list(lst)), n)],
    "merge": lambda *dicts: {k: v for d in dicts if isinstance(
        d, dict) for k, v in d.items()},
    "format_file_size": _utils_format_file_size,
    "get_iso_time": lambda ts=None: datetime.datetime.fromtimestamp(
        ts or time.time(), datetime.timezone.utc).isoformat(),
    "safe_getattr": lambda obj, name, default=None: getattr(
        obj, name, default),
    "ensure_child_watcher": lambda: None,
    "atexit": lambda func, *a, **k: func,
    "get_hostname": lambda: __import__("socket").gethostname(),
    "resolve_domain": lambda domain: __import__(
        "socket").gethostbyname(str(domain)),
    "is_port_open": lambda host, port, timeout=2: _is_port_open(
        host, port, timeout),
    "get_network_interfaces": lambda: {},
    "get_version_raw": lambda: _VERSION,
    "get_base_dir": lambda: os.path.dirname(
        os.path.abspath(_DB_PATH)),
    "get_dir": lambda mod=None: os.path.dirname(
        os.path.abspath(_DB_PATH)),
    "register_placeholder": _register_placeholder,
    "unregister_placeholders": _utils_unregister_placeholders,
    "get_placeholder": lambda key, default="": _PLACEHOLDERS.get(
        key, default),
    "get_placeholders": _utils_get_placeholders,
    "config_placeholders": _utils_get_placeholders,
    "module_placeholders": _utils_get_placeholders,
    "help_placeholders": _utils_get_placeholders,
    "debug_placeholders": _utils_get_placeholders,
    "is_async_enabled": lambda: True,
    "get_loading_placeholder": lambda *a, **k: "\u23f3",
    "uptime": _utils_uptime,
    "formatted_uptime": _utils_formatted_uptime,
    "get_ram_usage": _utils_ram_mb,
    "get_ram_usage_system": _utils_ram_mb,
    "get_swap_usage": lambda: 0.0,
    "get_cpu_usage": lambda: "0%",
    "get_disk_usage": lambda path=".": 0.0,
    "get_ip_address": lambda: "",
    "get_platform_name": lambda: "RCUB",
    "get_named_platform": lambda: "RCUB",
    "get_platform_emoji": lambda: "",
    "get_named_platform_emoji": lambda: "",
    "get_git_info": lambda: {},
    "get_git_hash": lambda: False,
    "get_commit_url": lambda: "",
    "get_git_status": lambda: "",
    "get_last_commit_message": lambda: "",
    "get_commit_count": lambda: 0,
    "is_up_to_date": lambda: True,
    "relocate_entities": lambda entities, offset, text=None:
        entities,
    "find_caller": lambda: None,
    "dnd": _utils_dnd,
    "asset_channel": _asset_channel,
    "asset_forum_topic": _asset_forum_topic,
    "invite_inline_bot": _invite_inline_bot,
    "get_prefix": lambda *a, **k: _PREFIX,
    "get_prefixes": lambda *a, **k: [_PREFIX],
    "animate": _animate,
    "get_command_text": lambda event: getattr(event, "text", "") or "",
    "parse_arguments": lambda text, prefix=None:
        text.split(maxsplit=1)[1].split() if len(text.split(maxsplit=1)) > 1
        else [],
    "rich_message_to_html": _rich_message_to_html,
}


def _is_port_open(host, port, timeout=2):
    import socket
    try:
        with socket.create_connection((str(host), int(port)),
                                      timeout=timeout):
            return True
    except Exception:
        return False


# elys/utils/<sub>.py __all__ subsets for submodule mirrors.
_UTILS_SUBMODULES = {
    "args": ("iter_attrs", "validate_html", "get_kwargs", "get_args",
             "get_args_raw", "get_args_html", "get_args_split_by",
             "get_args_int", "get_args_bool"),
    "elys": ("get_version_raw", "get_base_dir", "get_dir"),
    "entity": ("get_lang_flag", "get_entity_url", "remove_emoji",
               "remove_html", "check_url", "get_link",
               "asset_channel", "asset_forum_topic", "get_topic_id",
               "get_target", "get_user", "get_chat_id",
               "get_entity_id", "escape_html", "escape_non_html",
               "escape_quotes", "relocate_entities", "find_caller",
               "dnd", "ascii_face"),
    "git": ("get_git_info", "get_git_hash", "get_commit_url",
            "get_git_status", "get_last_commit_message",
            "get_commit_count", "is_up_to_date"),
    "messages": ("get_topic", "mime_type", "get_message_link",
                 "smart_split", "array_sum", "answer", "answer_file",
                 "censor", "is_serializable", "extract_urls",
                 "has_media"),
    "network": ("get_hostname", "resolve_domain", "is_port_open",
                "get_network_interfaces"),
    "other": ("ensure_child_watcher", "rand", "invite_inline_bot",
              "run_sync", "run_async", "merge", "chunks", "atexit",
              "format_file_size", "is_url", "get_iso_time",
              "safe_getattr"),
    "placeholders": ("get_loading_placeholder", "is_async_enabled",
                     "register_placeholder", "get_placeholder",
                     "get_placeholders", "unregister_placeholders",
                     "config_placeholders", "module_placeholders",
                     "help_placeholders", "debug_placeholders"),
    "platform": ("get_named_platform", "get_named_platform_emoji",
                 "get_platform_emoji", "uptime", "formatted_uptime",
                 "get_ram_usage", "get_ram_usage_system",
                 "get_swap_usage", "get_cpu_usage", "get_ip_address",
                 "get_disk_usage"),
    "rich": ("rich_message_to_html",),
}


# --------------------------------------------------------------------------
# Fake packages in sys.modules: core.* (MCUB), hikka/heroku + relative
# imports (rcub_modules.*), telethon/herokutl/hikkatl stubs.
# --------------------------------------------------------------------------

class _StubMeta(type):
    def __getattr__(cls, name):
        # Nested invention only for generic (non-TL) stub classes;
        # TL classes answer honestly (CONSTRUCTOR_ID/_fields are
        # real attributes, typos are AttributeErrors).
        if name.startswith("_") or not getattr(cls, "_generic_stub",
                                               False):
            raise AttributeError(name)
        stub = _stub_class(cls.__module__, name)
        setattr(cls, name, stub)
        return stub


class _Stub(_TLObject, metaclass=_StubMeta):
    """Registry-created TL type/request (or generic fake-package
    placeholder). Fields default to None like Telethon; unknown
    attributes raise instead of inventing truthy stubs."""

    _generic_stub = False

    def __init__(self, *args, **kwargs):
        self._args = args
        self._kwargs = kwargs
        fields = type(self)._fields or ()
        for index, field in enumerate(fields):
            if field in kwargs:
                setattr(self, field, kwargs[field])
            elif index < len(args):
                setattr(self, field, args[index])
            else:
                setattr(self, field, None)
        for key, value in kwargs.items():
            if key not in vars(self):
                setattr(self, key, value)

    def __getattr__(self, name):
        if name.startswith("_") \
                or not getattr(type(self), "_generic_stub", False):
            raise AttributeError(
                "%s object has no attribute %r"
                % (type(self).__name__, name))
        return _Stub()

    def __bool__(self):
        return True

    def __str__(self):
        text = vars(self).get("text")
        return str(text) if text else self.stringify()


# --- TL constructor registry (compats/telethon/tl_registry.py) ---
# One canonical class per constructor across every alias top
# (telethon/herokutl/hikkatl/ataraxiatl/elystl/pixelazertl) and
# across types/tl.types: identity and isinstance hold in stub mode.
_TL_TOPS = ("telethon", "herokutl", "hikkatl", "ataraxiatl",
            "elystl", "pixelazertl")
_TL_REGISTRY = None
_TL_CLASSES = {}
_TL_EXPLICIT = {}


def _load_tl_registry():
    global _TL_REGISTRY
    if _TL_REGISTRY is not None:
        return _TL_REGISTRY
    registry = {"types": {}, "functions": {}, "namespaced": {},
                "namespaces": set()}
    try:
        path = os.path.join(_compat_dir(), "telethon",
                            "tl_registry.py")
        with open(path, encoding="utf-8") as f:
            code = f.read()
        namespace = {}
        exec(compile(code, path, "exec"), namespace)
        for line in namespace["TL_REGISTRY"].splitlines():
            parts = line.split(" ")
            if len(parts) < 3:
                continue
            kind = parts[0]
            if kind == "T":
                name, cid = parts[1], parts[2]
                fields = tuple(parts[3].split(",")) \
                    if len(parts) > 3 and parts[3] else ()
                registry["types"][name] = (int(cid, 16), fields)
            elif kind in ("F", "N"):
                ns, name, cid = parts[1], parts[2], parts[3]
                fields = tuple(parts[4].split(",")) \
                    if len(parts) > 4 and parts[4] else ()
                key = "functions" if kind == "F" else "namespaced"
                registry[key][(ns, name)] = (int(cid, 16), fields)
                if kind == "F" and ns != "-":
                    registry["namespaces"].add(ns)
    except Exception as e:
        _log("TL registry unavailable (%s); hand field tables only" % e)
    _TL_REGISTRY = registry
    return registry


def _tl_fields_for(name, namespace=None):
    """Field order for a TL constructor: registry (layer 233,
    Telethon __init__ order) wins over the hand tables."""
    registry = _load_tl_registry()
    if namespace is not None:
        entry = registry["functions"].get((namespace, name))
        if entry is not None:
            return entry[1]
        return _RAW_FIELDS.get((namespace, name)) or ()
    entry = registry["types"].get(name)
    if entry is not None:
        return entry[1]
    return _TL_TYPE_FIELDS.get(name) \
        or _ENTITY_FIELDS.get(name) or ()


def _make_tl_class(name, module, base, constructor_id, fields):
    return _StubMeta(name, (base,), {
        "__module__": module,
        "CONSTRUCTOR_ID": constructor_id,
        "_fields": tuple(fields),
        "_generic_stub": False,
    })


def _tl_type_class(name):
    """Canonical telethon.tl.types.<name> class (explicit shim
    classes win: Message is Event, User/Chat/Channel are Entity
    subclasses, MessageEntity* are _MessageEntity subclasses)."""
    if name in _TL_EXPLICIT:
        return _TL_EXPLICIT[name]
    if name in _ENTITY_CLASSES:
        return _ENTITY_CLASSES[name]
    key = ("types", name)
    cls = _TL_CLASSES.get(key)
    if cls is None:
        registry = _load_tl_registry()
        cid, fields = registry["types"].get(
            name, (0, _tl_fields_for(name)))
        cls = _make_tl_class(name, "telethon.tl.types", _Stub,
                             cid, fields)
        _TL_CLASSES[key] = cls
    return cls


def _tl_function_class(namespace, name):
    """Canonical telethon.tl.functions.<namespace>.<name> request
    class (TLRequest subclass, positional fields mapped)."""
    key = ("functions", namespace, name)
    cls = _TL_CLASSES.get(key)
    if cls is None:
        registry = _load_tl_registry()
        cid, fields = registry["functions"].get(
            (namespace, name),
            (0, _tl_fields_for(name, namespace)))
        module = "telethon.tl.functions" + (
            "." + namespace if namespace not in (None, "-") else "")
        cls = _make_tl_class(name, module, _TLRequest, cid, fields)
        # _Stub.__init__ does the field mapping; TLRequest is the
        # isinstance base modules check against.
        cls.__bases__ = (_Stub, _TLRequest)
        _TL_CLASSES[key] = cls
    return cls


def _tl_namespaced_type_class(namespace, name):
    key = ("namespaced", namespace, name)
    cls = _TL_CLASSES.get(key)
    if cls is None:
        registry = _load_tl_registry()
        cid, fields = registry["namespaced"].get((namespace, name),
                                                 (0, ()))
        cls = _make_tl_class(
            name, "telethon.tl.types." + namespace, _Stub, cid, fields)
        _TL_CLASSES[key] = cls
    return cls


def _stub_class(module, name):
    """Generic fake-package placeholder class, canonical per
    (module, name) so identity holds across alias tops."""
    rest = module
    for top in _TL_TOPS:
        if module == top or module.startswith(top + "."):
            rest = "telethon" + module[len(top):]
            break
    key = ("generic", rest, name)
    cls = _TL_CLASSES.get(key)
    if cls is None:
        cls = _StubMeta(name, (_Stub,), {
            "__module__": rest, "_fields": (),
            "_generic_stub": True})
        _TL_CLASSES[key] = cls
    return cls


def _tl_rest(module_name):
    """telethon-family module name -> path below the top
    ('' / 'tl.types' / 'tl.functions.channels' / ...), else None."""
    for top in _TL_TOPS:
        if module_name == top:
            return ""
        if module_name.startswith(top + "."):
            return module_name[len(top) + 1:]
    return None


_TL_EXPLICIT.update({
    "PeerUser": PeerUser, "PeerChat": PeerChat,
    "PeerChannel": PeerChannel, "User": User, "Chat": Chat,
    "Channel": Channel, "Message": Event,
    "ChatAdminRights": ChatAdminRights,
    "ChatBannedRights": ChatBannedRights,
    "InputPeerUser": InputPeerUser, "InputPeerChat": InputPeerChat,
    "InputPeerChannel": InputPeerChannel,
    "InputPeerSelf": InputPeerSelf,
    "Document": Document, "Photo": Photo, "WebPage": WebPage,
    "MessageMediaPhoto": MessageMediaPhoto,
    "MessageMediaDocument": MessageMediaDocument,
    "MessageMediaWebPage": MessageMediaWebPage,
    "MessageMediaPaidMedia": MessageMediaPaidMedia,
})


# Telethon submodules with a fixed, honest surface: unknown names
# raise AttributeError instead of inventing a stub class.
_TL_HONEST_RESTS = frozenset((
    "", "tl", "tl.custom", "custom", "utils", "sessions", "hints",
    "events", "extensions", "extensions.html",
    "extensions.markdown", "extensions.richparser",
    "tl.tlobject", "tl.custom.message", "tl.custom.button",
    "tl.custom.draft", "tl.custom.file", "custom.file",
))


class _StubModule(types.ModuleType):
    def __dir__(self):
        names = set(super().__dir__())
        rest = _tl_rest(self.__name__)
        if rest in ("tl.types", "types"):
            names.update(_load_tl_registry()["types"])
            names.update(_TL_EXPLICIT)
            names.update(_ENTITY_CLASSES)
        elif rest is not None and rest.startswith("tl.functions."):
            namespace = rest.split(".")[2]
            names.update(
                name for ns, name in
                _load_tl_registry()["functions"] if ns == namespace)
        return sorted(names)

    def __getattr__(self, name):
        if name.startswith("_"):
            raise AttributeError(name)
        rest = _tl_rest(self.__name__)
        if rest is not None:
            if rest in ("tl.types", "types"):
                cls = _tl_type_class(name)
                setattr(self, name, cls)
                return cls
            if rest == "tl.functions":
                registry = _load_tl_registry()
                if name in registry["namespaces"] or name in (
                        "auth", "account", "bots", "channels",
                        "chatlists", "contacts", "folders", "help",
                        "langpack", "messages", "payments", "phone",
                        "photos", "premium", "smsjobs", "stats",
                        "stickers", "stories", "updates", "upload",
                        "users"):
                    module = sys.modules.get(self.__name__ + "." + name)
                    if module is None:
                        module = _make_module(
                            self.__name__ + "." + name,
                            package=True, stub=True)
                    setattr(self, name, module)
                    return module
                cls = _tl_function_class("-", name)
                setattr(self, name, cls)
                return cls
            if rest.startswith("tl.functions."):
                namespace = rest.split(".")[2]
                cls = _tl_function_class(namespace, name)
                setattr(self, name, cls)
                return cls
            if rest.startswith("tl.types."):
                namespace = rest.split(".")[2]
                cls = _tl_namespaced_type_class(namespace, name)
                setattr(self, name, cls)
                return cls
            if rest in _TL_HONEST_RESTS:
                raise AttributeError(
                    "module %r has no attribute %r"
                    % (self.__name__, name))
        stub = _stub_class(self.__name__, name)
        setattr(self, name, stub)
        return stub


class _HonestModule(types.ModuleType):
    """Registered-but-unimplemented MCUB API (audit P0-1): importing
    the module works, touching any public name raises ImportError
    naming the missing API instead of returning a truthy stub."""

    def __getattr__(self, name):
        if name.startswith("_"):
            raise AttributeError(name)
        raise ImportError(
            "%s.%s is not implemented in RCUB (MCUB compat: no stub "
            "fallback; see audit_full/07-mcub-compat.md P0-1)"
            % (self.__name__, name))


def _make_module(name, package=False, stub=False, honest=False, **attrs):
    if honest:
        module = _HonestModule(name)
    elif stub:
        module = _StubModule(name)
    else:
        module = types.ModuleType(name)
    module.__file__ = "<rcub_sidecar %s>" % name
    module.__package__ = name if package else \
        name.rpartition(".")[0]
    try:
        module.__spec__ = importlib.util.spec_from_loader(
            name, loader=None, is_package=package)
        module.__spec__.submodule_search_locations = \
            [] if package else None
    except Exception:
        module.__spec__ = None
    if package:
        module.__path__ = []
    for key, value in attrs.items():
        setattr(module, key, value)
    sys.modules[name] = module
    if "." in name:
        parent_name, _, child = name.rpartition(".")
        parent = sys.modules.get(parent_name)
        if parent is not None:
            setattr(parent, child, module)
    return module


class _StubLoader:
    def create_module(self, spec):
        module = _StubModule(spec.name)
        module.__path__ = []
        module.__file__ = "<rcub_sidecar stub %s>" % spec.name
        return module

    def exec_module(self, module):
        pass


class _StubFinder:
    """Creates stub submodules for fake-package imports such as
    `from telethon.tl.functions.account import CheckUsernameRequest`
    or `from heroku.inline.types import InlineCall`."""

    _PREFIXES = ("telethon.", "herokutl.", "hikkatl.", "ataraxiatl.", "elystl.",
                 "pixelazertl.",
                 "hikka.", "heroku.", "hotaru.")

    # Known ataraxia tree (compats/ataraxia): anything else under
    # ataraxia. is an honest ImportError, not a silent stub
    # package whose attributes invent classes (audit 11 P2).
    _ATARAXIA_KNOWN = frozenset(
        "loader utils security validators types inline geek "
        "translations main version libraries inline.screens "
        "inline.types inline.manager".split())

    # Known elys tree (ZavozDevs/Elys elys/ + inline/ + utils/);
    # anything else under elys./rcub_modules. is an honest
    # ImportError instead of a silent stub package.
    _ELYS_KNOWN = frozenset(
        "loader utils security validators types inline database "
        "modules translations main version emojis geek libraries "
        "pointers log tl_cache configurator dispatcher qr "
        "_internal _types _local_storage secure mcub_compat "
        "langpacks inline.types inline.core inline.form "
        "inline.gallery inline.list inline.events inline.utils "
        "inline.query_gallery inline.bot_pm inline.tl "
        "inline.screens inline.manager "
        "inline.token_obtainment utils.args utils.elys "
        "utils.entity utils.git utils.messages utils.network "
        "utils.other utils.placeholders utils.platform utils.rich "
        "loaded".split())

    # Known pixelazer tree (Heroku-line framework surface registered
    # by compats/pixelazer): anything else under pixelazer. is an
    # honest ImportError, not an invented stub package.
    _PIXELAZER_KNOWN = frozenset(
        "loader utils security validators types inline geek "
        "translations main version libraries inline.types".split())

    def find_spec(self, fullname, path=None, target=None):
        if fullname in sys.modules:
            return None
        if fullname.startswith("rcub_modules.loaded."):
            _stem = fullname[len("rcub_modules.loaded."):]
            if "." not in _stem:
                for _ext in (".py", ".PY"):
                    _path = os.path.join(_MODULES_DIR, _stem + _ext)
                    if os.path.isfile(_path):
                        return importlib.util.spec_from_file_location(
                            fullname, _path)
            return None
        for top in ("elys.", "rcub_modules."):
            if fullname.startswith(top):
                if fullname[len(top):] in self._ELYS_KNOWN:
                    return importlib.util.spec_from_loader(
                        fullname, _StubLoader(), is_package=True)
                return None
        if fullname.startswith("pixelazer."):
            if fullname[len("pixelazer."):] in self._PIXELAZER_KNOWN:
                return importlib.util.spec_from_loader(
                    fullname, _StubLoader(), is_package=True)
            return None
        if fullname.startswith("ataraxia."):
            if fullname[len("ataraxia."):] in self._ATARAXIA_KNOWN:
                return importlib.util.spec_from_loader(
                    fullname, _StubLoader(), is_package=True)
            return None
        if fullname.startswith(self._PREFIXES):
            return importlib.util.spec_from_loader(
                fullname, _StubLoader(), is_package=True)
        return None


sys.meta_path.append(_StubFinder())


class _EventBuilder:
    """telethon.events.* builder: carries the filter kwargs
    (pattern/chats/blacklist_chats/from_users/incoming/outgoing/
    forwards/func, Raw types=, CallbackQuery data=) so client.on /
    register.event deliver by type instead of as plain watchers."""

    _event_type = "newmessage"

    _POSITIONAL = {
        "newmessage": ("chats", "blacklist_chats", "func", "pattern"),
        "messageedited": ("chats", "blacklist_chats", "func", "pattern"),
        "messagedeleted": ("chats", "blacklist_chats", "func"),
        "callbackquery": ("data", "pattern", "chats", "blacklist_chats",
                          "func"),
        "inlinequery": ("pattern", "func"),
        "chataction": ("chats", "func"),
        "userupdate": ("chats", "func"),
        "album": ("chats", "blacklist_chats", "func"),
    }

    def __init__(self, *args, **kwargs):
        self.args = args
        self.filters = dict(kwargs)
        _fields = self._POSITIONAL.get(self._event_type, ())
        for _i, _val in enumerate(args):
            if _i < len(_fields) and _fields[_i] not in self.filters \
                    and _val is not None:
                self.filters[_fields[_i]] = _val
        if args and self._event_type == "raw" \
                and "types" not in self.filters:
            self.filters["types"] = args
        for key, value in self.filters.items():
            setattr(self, key, value)

    def __repr__(self):
        return "events.%s(%r)" % (type(self).__name__, self.filters)


def _event_builder_class(name, event_type):
    return type(name, (_EventBuilder,),
                {"_event_type": event_type, "Event": Event,
                 "__module__": "telethon.events"})


_EVENT_BUILDERS = {
    name: _event_builder_class(name, event_type)
    for name, event_type in (
        ("NewMessage", "newmessage"),
        ("MessageEdited", "messageedited"),
        ("MessageDeleted", "messagedeleted"),
        ("MessageRead", "messageread"),
        ("ChatAction", "chataction"),
        ("UserUpdate", "userupdate"),
        ("Album", "album"),
        ("InlineQuery", "inlinequery"),
        ("CallbackQuery", "callbackquery"),
        ("JoinRequest", "joinrequest"),
        ("GuestMessage", "guestmessage"),
        ("Raw", "raw"),
    )
}


class StopPropagation(Exception):
    pass


class _TelethonButton:
    """Direct telethon.Button.* surface (same normalized dicts)."""

    _factory = None

    @classmethod
    def _f(cls):
        if cls._factory is None:
            cls._factory = _ButtonFactory(None)
        return cls._factory

    @staticmethod
    def inline(text, data=None, style=None, icon=None, **kw):
        return _TelethonButton._f().inline(
            text, data=data, style=style, icon=icon, **kw)

    callback = inline

    @staticmethod
    def url(text, url, style=None, icon=None, **kw):
        return _TelethonButton._f().url(text, url, style=style, icon=icon)

    @staticmethod
    def switch_inline(text, query="", same_peer=True, style=None,
                      icon=None, **kw):
        return _TelethonButton._f().switch_inline(
            text, query, same_peer=same_peer, style=style, icon=icon)

    @staticmethod
    def text(text, resize=True, selective=False, style=None, icon=None,
             **kw):
        return _TelethonButton._f().text(
            text, resize=resize, selective=selective, style=style,
            icon=icon)

    @staticmethod
    def copy(text="Copy", copy_text=None, style=None, icon=None, **kw):
        return _TelethonButton._f().copy(
            text, copy_text=copy_text, style=style, icon=icon)

    @staticmethod
    def game(text="Play Game", style=None, icon=None, **kw):
        return _TelethonButton._f().game(text, style=style, icon=icon)

    @staticmethod
    def request_phone(text="Share phone", request_title=None, style=None,
                      icon=None, **kw):
        return _TelethonButton._f().request_phone(
            text, request_title=request_title, style=style, icon=icon)

    @staticmethod
    def request_location(text="Share location", request_title=None,
                         live_period=None, style=None, icon=None, **kw):
        return _TelethonButton._f().request_location(
            text, request_title=request_title, live_period=live_period,
            style=style, icon=icon)

    @staticmethod
    def request_poll(text="Create Poll", request_title=None, quiz=False,
                     style=None, icon=None, **kw):
        return _TelethonButton._f().request_poll(
            text, request_title=request_title, quiz=quiz, style=style,
            icon=icon)

    @staticmethod
    def unknown(data=None, text="Button", style=None, icon=None, **kw):
        return _TelethonButton._f().unknown(
            data, text, style=style, icon=icon)

    @staticmethod
    def auth(text, url=None, style=None, icon=None, **kw):
        return _TelethonButton._f().auth(
            text, url=url, style=style, icon=icon)

    @staticmethod
    def buy(text="Buy", style=None, icon=None, **kw):
        return _TelethonButton._f().buy(text, style=style, icon=icon)

    @staticmethod
    def web_app(text, url, style=None, icon=None, **kw):
        return _TelethonButton._f().web_app(
            text, url, style=style, icon=icon)

    @staticmethod
    def from_array(buttons):
        return _normalize_buttons(buttons)


class _FloodWaitError(Exception):
    def __init__(self, seconds=0, *args):
        super().__init__(*args)
        self.seconds = seconds


class _ScamDetectionError(Exception):
    pass


class _ErrorModule(types.ModuleType):
    def __getattr__(self, name):
        if name.startswith("_"):
            raise AttributeError(name)
        cls = _rpc_error_class(name)
        setattr(self, name, cls)
        return cls


def _resolve_id(value):
    chat_id = _chat_id_from_ref(value)
    if chat_id is None:
        return (value, None)
    bare, kind = _bare_from_marked(chat_id)
    peer_cls = {"user": PeerUser, "chat": PeerChat,
                "channel": PeerChannel}[kind]
    return (bare, peer_cls)


def _utf16_to_index(text, offset):
    units = 0
    for index, char in enumerate(text):
        if units >= offset:
            return index
        units += 2 if ord(char) > 0xFFFF else 1
    return len(text)


_HTML_ENTITY_TAGS = {
    "b": "bold", "strong": "bold", "i": "italic", "em": "italic",
    "u": "underline", "ins": "underline", "s": "strike",
    "strike": "strike", "del": "strike", "code": "code",
    "pre": "pre", "blockquote": "blockquote",
    "tg-spoiler": "spoiler",
}


def _html_parse(text):
    """telethon.extensions.html.parse: (plain_text, entities)
    with UTF-16 offsets, MessageEntity* objects."""
    from html.parser import HTMLParser

    plain = []
    entities = []
    stack = []
    length = [0]

    class Parser(HTMLParser):
        def handle_starttag(self, tag, attrs):
            attrs = dict(attrs)
            if tag == "br":
                plain.append("\n")
                length[0] += 1
                return
            stack.append((tag, length[0], attrs))

        def handle_startendtag(self, tag, attrs):
            if tag == "br":
                plain.append("\n")
                length[0] += 1

        def handle_endtag(self, tag):
            for index in range(len(stack) - 1, -1, -1):
                if stack[index][0] == tag:
                    _, start, attrs = stack.pop(index)
                    break
            else:
                return
            span = length[0] - start
            if span <= 0:
                return
            if tag == "a":
                href = attrs.get("href") or ""
                match = re.match(r"tg://user\?id=(\d+)", href)
                if match:
                    entities.append(_entity_class("mention_name")(
                        start, span, user_id=int(match.group(1))))
                elif href:
                    entities.append(_entity_class("text_url")(
                        start, span, url=href))
                return
            if tag == "tg-emoji":
                emoji_id = attrs.get("emoji-id") or attrs.get("id")
                if emoji_id:
                    entities.append(_entity_class("custom_emoji")(
                        start, span, document_id=int(emoji_id)))
                return
            if tag == "span" and "tg-spoiler" in (
                    attrs.get("class") or ""):
                entities.append(_entity_class("spoiler")(start, span))
                return
            type_name = _HTML_ENTITY_TAGS.get(tag)
            if type_name:
                fields = {}
                if tag == "pre":
                    cls = attrs.get("class") or ""
                    match = re.search(r"language-([\w+-]+)", cls)
                    if match:
                        fields["language"] = match.group(1)
                if tag == "blockquote" and "expandable" in attrs:
                    fields["collapsed"] = True
                entities.append(_entity_class(type_name)(
                    start, span, **fields))

        def handle_data(self, data):
            plain.append(data)
            length[0] += _utf16_len(data)

    Parser(convert_charrefs=True).feed(str(text or ""))
    entities.sort(key=lambda e: (e.offset, -e.length))
    return "".join(plain), entities


def _html_unparse(text, entities=None):
    """telethon.extensions.html.unparse: plain + entities -> HTML."""
    text = _text_of(text)
    tags = {
        "bold": ("<b>", "</b>"), "italic": ("<i>", "</i>"),
        "underline": ("<u>", "</u>"), "strike": ("<s>", "</s>"),
        "code": ("<code>", "</code>"), "spoiler": (
            '<span class="tg-spoiler">', "</span>"),
        "blockquote": ("<blockquote>", "</blockquote>"),
    }
    spans = []
    for entity in entities or []:
        type_name = _entity_type_name(
            getattr(entity, "_type", None)
            or type(entity).__name__)
        start = _utf16_to_index(text, entity.offset)
        end = _utf16_to_index(text, entity.offset + entity.length)
        if type_name == "text_url":
            pair = ('<a href="%s">' % _escape_html(
                getattr(entity, "url", "") or ""), "</a>")
        elif type_name == "mention_name":
            pair = ('<a href="tg://user?id=%s">'
                    % getattr(entity, "user_id", 0), "</a>")
        elif type_name == "custom_emoji":
            pair = ('<tg-emoji emoji-id="%s">'
                    % getattr(entity, "document_id", 0), "</tg-emoji>")
        elif type_name == "pre":
            pair = ("<pre>", "</pre>")
        elif type_name in tags:
            pair = tags[type_name]
        else:
            continue
        spans.append((start, end, pair))
    result = _escape_html(text)
    # Insert on escaped text via index mapping of plain offsets.
    escaped_index = []
    pos = 0
    for char in text:
        escaped_index.append(pos)
        pos += len(_escape_html(char))
    escaped_index.append(pos)
    for start, end, (open_tag, close_tag) in sorted(
            spans, key=lambda s: (-s[0], s[1])):
        e_start, e_end = escaped_index[start], escaped_index[end]
        result = (result[:e_start] + open_tag + result[e_start:e_end]
                  + close_tag + result[e_end:])
    return result


_MARKDOWN_TOKENS = (
    (re.compile(r"```(\w*)\n?(.*?)```", re.S), "pre"),
    (re.compile(r"\*\*(.+?)\*\*", re.S), "bold"),
    (re.compile(r"__(.+?)__", re.S), "italic"),
    (re.compile(r"~~(.+?)~~", re.S), "strike"),
    (re.compile(r"`([^`]+)`"), "code"),
    (re.compile(r"\[([^\]]+)\]\(([^)]+)\)"), "text_url"),
)


def _markdown_parse(text):
    """telethon.extensions.markdown.parse subset: **bold**,
    __italic__, ~~strike~~, `code`, ```pre```, [text](url)."""
    text = _text_of(text)
    plain = []
    entities = []
    length = 0
    pos = 0
    while pos < len(text):
        best = None
        for pattern, type_name in _MARKDOWN_TOKENS:
            match = pattern.search(text, pos)
            if match and (best is None
                          or match.start() < best[0].start()):
                best = (match, type_name)
        if best is None:
            plain.append(text[pos:])
            break
        match, type_name = best
        plain.append(text[pos:match.start()])
        length += _utf16_len(text[pos:match.start()])
        inner = match.group(2) if type_name in ("pre", "text_url") \
            else match.group(1)
        fields = {}
        if type_name == "pre" and match.group(1):
            fields["language"] = match.group(1)
        if type_name == "text_url":
            inner = match.group(1)
            fields["url"] = match.group(2)
        entities.append(_entity_class(type_name)(
            length, _utf16_len(inner), **fields))
        plain.append(inner)
        length += _utf16_len(inner)
        pos = match.end()
    return "".join(plain), entities


def _markdown_unparse(text, entities=None):
    markers = {"bold": "**", "italic": "__", "strike": "~~",
               "code": "`"}
    text = _text_of(text)
    spans = []
    for entity in entities or []:
        type_name = _entity_type_name(
            getattr(entity, "_type", None)
            or type(entity).__name__)
        if type_name in markers:
            spans.append((_utf16_to_index(text, entity.offset),
                          _utf16_to_index(
                              text, entity.offset + entity.length),
                          markers[type_name], markers[type_name]))
        elif type_name == "text_url":
            spans.append((_utf16_to_index(text, entity.offset),
                          _utf16_to_index(
                              text, entity.offset + entity.length),
                          "[", "](%s)" % (entity.url or "")))
    for start, end, open_mark, close_mark in sorted(
            spans, key=lambda s: -s[0]):
        text = (text[:start] + open_mark + text[start:end]
                + close_mark + text[end:])
    return text


class _ParseMode:
    """utils.sanitize_parse_mode result: .parse/.unparse."""

    def __init__(self, mode):
        self.mode = mode

    def parse(self, text):
        if self.mode == "html":
            return _html_parse(text)
        if self.mode == "markdown":
            return _markdown_parse(text)
        return text, []

    def unparse(self, text, entities=None):
        if self.mode == "html":
            return _html_unparse(text, entities)
        if self.mode == "markdown":
            return _markdown_unparse(text, entities)
        return text


def _sanitize_parse_mode(mode):
    if mode is None or mode is False:
        return None
    if isinstance(mode, _ParseMode):
        return mode
    if callable(getattr(mode, "parse", None)):
        return mode
    name = str(mode).strip().lower()
    if name in ("html", "htm"):
        return _ParseMode("html")
    if name in ("markdown", "md"):
        return _ParseMode("markdown")
    if name in ("", "none", "text", "plain"):
        return None
    raise ValueError("unknown parse mode %r" % (mode,))


def _parse_phone(phone):
    cleaned = re.sub(r"[^\d+]", "", str(phone or ""))
    cleaned = ("+" if cleaned.startswith("+") else "") \
        + cleaned.replace("+", "")
    return cleaned or None


def _get_extension(media):
    name = getattr(media, "name", None) \
        or getattr(media, "file_name", None) or ""
    if "." in str(name):
        return "." + str(name).rsplit(".", 1)[-1].lower()
    mime = getattr(media, "mime_type", None) or ""
    return {"image/jpeg": ".jpg", "image/png": ".png",
            "video/mp4": ".mp4", "audio/mpeg": ".mp3",
            "audio/ogg": ".ogg", "application/pdf": ".pdf",
            "image/webp": ".webp", "image/gif": ".gif"}.get(mime, "")


def _split_text(text, entities=None, limit=4096):
    """utils.split_text: [(chunk, entities)] at word boundaries."""
    text = _text_of(text)
    if len(text) <= limit:
        return [(text, list(entities or []))]
    chunks = []
    rest = text
    offset = 0
    while len(rest) > limit:
        cut = rest.rfind("\n", 0, limit)
        if cut < limit // 2:
            cut = rest.rfind(" ", 0, limit)
        if cut <= 0:
            cut = limit
        chunk = rest[:cut]
        chunks.append((chunk, _entities_in_range(
            entities, offset, offset + _utf16_len(chunk))))
        offset += _utf16_len(rest[:cut + 1])
        rest = rest[cut + 1:] if rest[cut] in " \n" else rest[cut:]
    chunks.append((rest, _entities_in_range(
        entities, offset, offset + _utf16_len(rest))))
    return chunks


def _entities_in_range(entities, start, end):
    result = []
    for entity in entities or []:
        if start <= entity.offset < end:
            clone = type(entity)(
                entity.offset - start,
                min(entity.length, end - entity.offset),
                **{k: v for k, v in vars(entity).items()
                   if k not in ("offset", "length")})
            result.append(clone)
    return result


def _add_surrogate(text):
    return str(text or "").encode(
        "utf-16-le", "surrogatepass").decode(
        "utf-16-le", "surrogatepass")


def _del_surrogate(text):
    return "".join(char for char in str(text or "")
                   if not 0xD800 <= ord(char) <= 0xDFFF)


class _RichBuilder:
    """telethon.custom.RichBuilder (Telethon-MCUB helper):
    chainable rich-HTML builder, str() renders the HTML."""

    def __init__(self):
        self._parts = []

    def _add(self, html):
        self._parts.append(html)
        return self

    def h1(self, text):
        return self._add("<h1>%s</h1>" % _escape_html(text))

    def h2(self, text):
        return self._add("<h2>%s</h2>" % _escape_html(text))

    def h3(self, text):
        return self._add("<h3>%s</h3>" % _escape_html(text))

    def h4(self, text):
        return self._add("<h4>%s</h4>" % _escape_html(text))

    def h5(self, text):
        return self._add("<h5>%s</h5>" % _escape_html(text))

    def h6(self, text):
        return self._add("<h6>%s</h6>" % _escape_html(text))

    def p(self, text):
        return self._add("<p>%s</p>" % text)

    def pre(self, text, language=None):
        attr = ' class="language-%s"' % language if language else ""
        return self._add("<pre%s>%s</pre>" % (attr, _escape_html(text)))

    def quote(self, text, expandable=False):
        attr = " expandable" if expandable else ""
        return self._add(
            "<blockquote%s>%s</blockquote>" % (attr, text))

    blockquote = quote

    def details(self, summary, text, open=False):
        return self._add("<details%s><summary>%s</summary>%s</details>"
                         % (" open" if open else "",
                            _escape_html(summary), text))

    def ul(self, items):
        return self._add("<ul>%s</ul>" % "".join(
            "<li>%s</li>" % item for item in items))

    def ol(self, items):
        return self._add("<ol>%s</ol>" % "".join(
            "<li>%s</li>" % item for item in items))

    def checklist(self, items):
        lines = []
        for item in items:
            if isinstance(item, (tuple, list)):
                text, checked = item[0], bool(item[1]) \
                    if len(item) > 1 else False
            else:
                text, checked = item, False
            lines.append("[%s] %s" % ("x" if checked else " ", text))
        return self._add("<p>%s</p>" % "<br>".join(lines))

    def table(self, rows, headers=None):
        parts = ["<table>"]
        if headers:
            parts.append("<tr>%s</tr>" % "".join(
                "<th>%s</th>" % cell for cell in headers))
        for row in rows:
            parts.append("<tr>%s</tr>" % "".join(
                "<td>%s</td>" % cell for cell in row))
        parts.append("</table>")
        return self._add("".join(parts))

    def br(self):
        return self._add("<br>")

    def hr(self):
        return self._add("<hr>")

    def link(self, text, url):
        return '<a href="%s">%s</a>' % (
            _escape_html(url), _escape_html(text))

    def media(self, text, media_id, kind="media"):
        return self._add('<a href="tg://media?id=%s">%s</a>' % (
            _escape_html(str(media_id)), _escape_html(text)))

    @staticmethod
    def bold(text):
        return "<b>%s</b>" % text

    b = bold

    @staticmethod
    def italic(text):
        return "<i>%s</i>" % text

    i = italic

    @staticmethod
    def underline(text):
        return "<u>%s</u>" % text

    u = underline

    @staticmethod
    def strike(text):
        return "<s>%s</s>" % text

    s = strike

    @staticmethod
    def sub(text):
        return "<sub>%s</sub>" % text

    @staticmethod
    def sup(text):
        return "<sup>%s</sup>" % text

    @staticmethod
    def code(text):
        return "<code>%s</code>" % _escape_html(text)

    @staticmethod
    def spoiler(text):
        return '<span class="tg-spoiler">%s</span>' % text

    def __str__(self):
        return "".join(self._parts)

    __html__ = __str__


class _Draft:
    """telethon.custom.Draft shape (dialog draft)."""

    def __init__(self, text="", entities=None, date=None,
                 reply_to=None, **kwargs):
        self.text = text or ""
        self.raw_text = self.text
        self.entities = list(entities or [])
        self.date = _tl_datetime(date)
        self.reply_to = reply_to
        for key, value in kwargs.items():
            setattr(self, key, value)

    def __bool__(self):
        return bool(self.text)


class _MemorySession:
    def __init__(self, *args, **kwargs):
        self._args = args

    def save(self):
        return None


class _StringSession(_MemorySession):
    def __init__(self, session=""):
        self.session = session or ""

    def save(self):
        return self.session


class _SQLiteSession(_MemorySession):
    def __init__(self, session_id=""):
        self.session_id = session_id


class _TelegramClientStub:
    """telethon.TelegramClient in stub mode: construction is
    harmless (modules build one at import), using it fails
    honestly instead of inventing a working client. The module's
    own client (self.client) is the RCUB-backed one."""

    def __init__(self, *args, **kwargs):
        self._args = args
        self._kwargs = kwargs

    def _unavailable(self, *args, **kwargs):
        raise RuntimeError(
            "TelegramClient is not available in RCUB stub mode; "
            "use the module client (self.client) instead")

    start = connect = disconnect = run_until_disconnected = \
        _unavailable
    __call__ = _unavailable

    async def __aenter__(self):
        self._unavailable()

    async def __aexit__(self, *exc):
        return False


# Real Telethon is heavy (tl types/functions): importing it eagerly
# in _install_fake_packages taxed every restart even when no loaded
# module touches telethon/herokutl/... . Install lazy proxies
# instead; the first attribute access (or unknown-submodule import)
# loads the real package exactly as the eager path did, and a failed
# real import falls back to the stub packages below.
_TELETHON_PROXIES = {}
_TELETHON_LOADED = None
_TELETHON_FINDER = None
_TELETHON_TOPS = ("telethon", "herokutl", "hikkatl", "ataraxiatl",
                  "elystl", "pixelazertl")
_TELETHON_SUBS = ("events", "errors", "tl", "tl.types",
                  "tl.functions", "types", "utils", "extensions",
                  "extensions.html", "extensions.richparser")


class _LazyTelethonModule(types.ModuleType):
    def __getattr__(self, name):
        if name in ("__wrapped__", "__deepcopy__", "__getstate__",
                    "__setstate__", "__getinitargs__"):
            raise AttributeError(name)
        _load_real_telethon()
        target = sys.modules.get(self._target)
        if target is None:
            target = importlib.import_module(self._target)
        return getattr(target, name)


class _TelethonFinder:
    """Unknown telethon.* submodule import: load the real package
    first, then delegate to the real submodule (alias tops map onto
    telethon.*). Removed once the real package is loaded."""

    def find_spec(self, fullname, path=None, target=None):
        top = fullname.split(".", 1)[0]
        if top not in _TELETHON_TOPS or fullname in _TELETHON_PROXIES:
            return None
        loaded = _load_real_telethon()
        if loaded is None or getattr(loaded, "_rcub_stub", False):
            return None
        real_name = "telethon" + fullname[len(top):]
        try:
            module = importlib.import_module(real_name)
        except Exception:
            return None
        sys.modules[fullname] = module
        return module.__spec__


def _load_real_telethon():
    global _TELETHON_LOADED, _TELETHON_FINDER
    if _TELETHON_LOADED is not None:
        return _TELETHON_LOADED
    proxies = dict(_TELETHON_PROXIES)
    for name in proxies:
        sys.modules.pop(name, None)
    if _TELETHON_FINDER is not None:
        try:
            sys.meta_path.remove(_TELETHON_FINDER)
        except ValueError:
            pass
        _TELETHON_FINDER = None
    loaded = _import_real_telethon()
    if loaded is None:
        loaded = _install_telethon_stubs()
    _TELETHON_LOADED = loaded
    # Held proxy references (``import telethon`` at module top)
    # become the real module contents.
    for proxy in proxies.values():
        target = sys.modules.get(proxy._target)
        if target is None:
            try:
                target = importlib.import_module(proxy._target)
            except Exception:
                continue
        name, package = proxy.__name__, proxy.__package__
        proxy.__dict__.update(target.__dict__)
        proxy.__name__, proxy.__package__ = name, package
    return loaded


def _import_real_telethon():
    try:
        import telethon  # noqa: F401
        real = sys.modules["telethon"]
        for alias in ("herokutl", "hikkatl", "ataraxiatl", "elystl",
                      "pixelazertl"):
            sys.modules[alias] = real
            for sub in ("events", "errors", "tl", "tl.types",
                        "tl.functions", "types", "utils"):
                if "telethon." + sub in sys.modules:
                    sys.modules[alias + "." + sub] = \
                        sys.modules["telethon." + sub]
        # Upstream Telethon has no richparser (MCUB fork feature);
        # provide the shim one so modules building prebuilt rich
        # messages still serialize fully.
        try:
            import telethon.extensions.richparser  # noqa: F401
        except Exception:
            _make_module(
                "telethon.extensions.richparser",
                html_to_input_rich_message=_html_to_input_rich_message,
                parse_rich_html=_parse_rich_html)
        try:
            import telethon.extensions.html as _tl_html
            if not hasattr(_tl_html, "rich_message_to_html"):
                _tl_html.rich_message_to_html = rich_message_to_html
            if not hasattr(_tl_html, "message_to_html"):
                _tl_html.message_to_html = message_to_html
        except Exception:
            _make_module(
                "telethon.extensions.html",
                rich_message_to_html=rich_message_to_html,
                message_to_html=message_to_html)
        return real
    except Exception:
        return None


def _get_display_name(entity):
    if entity is None:
        return ""
    title = getattr(entity, "title", None)
    if title:
        return title
    name = " ".join(p for p in (getattr(entity, "first_name", None),
                                getattr(entity, "last_name", None)) if p)
    return name or getattr(entity, "username", None) or \
        _entity_from_ref(entity).name


def _get_input_user(entity):
    """ataraxiatl.utils.get_input_user: Entity/InputPeerUser ->
    InputUser(user_id, access_hash); self -> InputUserSelf."""
    if type(entity).__name__ in ("InputUser", "InputUserSelf"):
        return entity
    resolved = _entity_from_ref(entity)
    if resolved.is_self:
        return _tl_type_class("InputUserSelf")()
    return _tl_type_class("InputUser")(
        user_id=resolved.id, access_hash=resolved.access_hash or 0)


def _get_input_channel(entity):
    if type(entity).__name__ == "InputChannel":
        return entity
    resolved = _entity_from_ref(entity)
    return _tl_type_class("InputChannel")(
        channel_id=resolved.id,
        access_hash=resolved.access_hash or 0)


def _get_input_chat(entity):
    resolved = _entity_from_ref(entity)
    return _tl_type_class("InputChat")(chat_id=resolved.id)


def _install_telethon_stubs():
    """Canonical stub universe: one class per TL constructor
    (registry, layer 233) shared by every alias top and by
    types/tl.types; explicit shim classes (Message=Event,
    User/Chat/Channel, Peer*, entities, media) are the same
    objects modules receive from handlers. Unknown names in
    fixed-surface modules (utils/custom/events/...) raise
    AttributeError instead of inventing truthy stubs."""
    registry = _load_tl_registry()
    for name, cls in list(_TL_EXPLICIT.items()) \
            + list(_ENTITY_CLASSES.items()):
        entry = registry["types"].get(name)
        if entry is not None:
            cls.CONSTRUCTOR_ID = entry[0]
    tl_types = dict(_TL_EXPLICIT)
    tl_types.update(_ENTITY_CLASSES)

    def _unavailable_bot_file_id(*args, **kwargs):
        raise NotImplementedError(
            "bot file_id packing is not available in RCUB stub mode")

    utils_attrs = {
        "get_peer_id": lambda e: _chat_id_from_ref(e) or 0,
        "get_display_name": _get_display_name,
        "get_input_user": _get_input_user,
        "get_input_channel": _get_input_channel,
        "get_input_chat": _get_input_chat,
        "resolve_id": _resolve_id,
        "get_input_peer": lambda e: _entity_from_ref(e).input_entity,
        "get_input_entity": lambda e: _entity_from_ref(e).input_entity,
        "get_peer": lambda e: _entity_from_ref(e).peer_id,
        "parse_phone": _parse_phone,
        "sanitize_parse_mode": _sanitize_parse_mode,
        "is_list_like": lambda v: isinstance(v, (list, tuple, set)),
        "get_extension": _get_extension,
        "split_text": _split_text,
        "add_surrogate": _add_surrogate,
        "del_surrogate": _del_surrogate,
        "chunk_list": lambda lst, n: [
            list(lst)[i:i + n] for i in range(0, len(list(lst)), n)],
        "pack_bot_file_id": _unavailable_bot_file_id,
        "resolve_bot_file_id": _unavailable_bot_file_id,
    }
    custom_attrs = {
        "Message": Event, "Dialog": Dialog, "Draft": _Draft,
        "Button": _TelethonButton, "RichBuilder": _RichBuilder,
        "File": File,
    }
    import typing as _typing
    for top in _TELETHON_TOPS:
        _make_module(top, package=True, stub=True,
                     Button=_TelethonButton,
                     TelegramClient=_TelegramClientStub,
                     __version__=_VERSION + "+rcub-stub",
                     events=None, errors=None)
        _make_module(top + ".version", stub=True,
                     __version__=_VERSION + "+rcub-stub")
        _make_module(top + ".events", package=True, stub=True,
                     StopPropagation=StopPropagation,
                     **_EVENT_BUILDERS)
        errors_mod = _ErrorModule(top + ".errors")
        errors_mod.__path__ = []
        for _name, _cls in _RPC_ERROR_CLASSES.items():
            setattr(errors_mod, _name, _cls)
        sys.modules[top + ".errors"] = errors_mod
        setattr(sys.modules[top], "errors", errors_mod)
        _make_module(top + ".errors.common", stub=True,
                     ScamDetectionError=_ScamDetectionError,
                     RPCError=RPCError, FloodWaitError=FloodWaitError)
        _make_module(top + ".tl", package=True, stub=True,
                     TLObject=_TLObject, TLRequest=_TLRequest)
        _make_module(top + ".tl.tlobject", stub=True,
                     TLObject=_TLObject, TLRequest=_TLRequest)
        types_mod = _make_module(top + ".tl.types", package=True,
                                 stub=True, **tl_types)
        types_mod.__all__ = sorted(
            set(registry["types"]) | set(tl_types))
        _make_module(top + ".tl.functions", package=True, stub=True)
        for namespace in sorted(registry["namespaces"]):
            func_mod = _make_module(
                top + ".tl.functions." + namespace,
                package=True, stub=True)
            func_mod.__all__ = sorted(
                name for ns, name in registry["functions"]
                if ns == namespace)
        _make_module(top + ".tl.custom", package=True, stub=True,
                     **custom_attrs)
        _make_module(top + ".tl.custom.message", stub=True,
                     Message=Event)
        _make_module(top + ".tl.custom.button", stub=True,
                     Button=_TelethonButton)
        _make_module(top + ".tl.custom.draft", stub=True,
                     Draft=_Draft)
        _make_module(top + ".tl.custom.file", stub=True, File=File)
        _make_module(top + ".custom.file", stub=True, File=File)
        top_types_mod = _make_module(top + ".types", package=True,
                                     stub=True, **tl_types)
        top_types_mod.__all__ = types_mod.__all__
        _make_module(top + ".custom", package=True, stub=True,
                     **custom_attrs)
        _make_module(top + ".sessions", package=True, stub=True,
                     MemorySession=_MemorySession,
                     StringSession=_StringSession,
                     SQLiteSession=_SQLiteSession)
        _make_module(top + ".hints", stub=True,
                     Entity=_typing.Any, EntityLike=_typing.Any)
        _make_module(top + ".utils", package=True, stub=True,
                     **utils_attrs)
        _make_module(top + ".extensions", package=True, stub=True)
        _make_module(
            top + ".extensions.richparser", stub=True,
            html_to_input_rich_message=_html_to_input_rich_message,
            parse_rich_html=_parse_rich_html)
        _make_module(
            top + ".extensions.html", stub=True,
            rich_message_to_html=rich_message_to_html,
            message_to_html=message_to_html,
            parse=_html_parse, unparse=_html_unparse,
            CUSTOM_EMOJIS={})
        _make_module(
            top + ".extensions.markdown", stub=True,
            parse=_markdown_parse, unparse=_markdown_unparse)
    top = sys.modules["telethon"]
    top._rcub_stub = True
    return top

def _install_telethon():
    global _TELETHON_FINDER
    try:
        spec = importlib.util.find_spec("telethon")
    except Exception:
        spec = None
    if spec is None:
        _install_telethon_stubs()
        return
    if spec.submodule_search_locations is None:
        # Single-file telethon module: no submodules to proxy.
        _load_real_telethon()
        return
    for top in _TELETHON_TOPS:
        for sub in (None,) + _TELETHON_SUBS:
            name = top if sub is None else top + "." + sub
            proxy = _LazyTelethonModule(name)
            proxy._target = ("telethon" if sub is None
                             else "telethon." + sub)
            proxy.__path__ = []
            proxy.__package__ = (name if sub is None
                                 else name.rpartition(".")[0])
            proxy.__file__ = "<rcub lazy telethon %s>" % name
            _TELETHON_PROXIES[name] = proxy
            sys.modules[name] = proxy
            if sub is not None:
                parent = sys.modules.get(name.rpartition(".")[0])
                if parent is not None:
                    setattr(parent, name.rpartition(".")[2], proxy)
    _TELETHON_FINDER = _TelethonFinder()
    sys.meta_path.insert(0, _TELETHON_FINDER)


class LoadError(Exception):
    pass


class CoreOverwriteError(LoadError):
    pass


class CoreUnloadError(Exception):
    pass


class SelfUnload(Exception):
    pass


class SelfSuspend(Exception):
    pass


class StopLoop(Exception):
    pass



def _instances_for(mod):
    """types.get_*(mod) argument -> [module instances] (instance,
    class, name, python module, or None for everything loaded)."""
    if mod is None:
        return list(_STATE.instances)
    if isinstance(mod, _BaseModule):
        return [mod]
    if isinstance(mod, str):
        instance = _ALLMODULES.lookup(mod)
        return [instance] if instance is not None else []
    if inspect.isclass(mod):
        found = [i for i in _STATE.instances if isinstance(i, mod)]
        return found
    if isinstance(mod, types.ModuleType):
        return [i for i in _STATE.instances
                if type(i).__module__ == mod.__name__]
    return []


def _module_methods(mod):
    """(instance_or_None, attr_name, func, bound_or_func) for a
    types.get_* argument, including not-yet-registered classes."""
    instances = _instances_for(mod)
    if instances:
        for instance in instances:
            seen = set()
            for klass in type(instance).__mro__:
                if klass in (_BaseModule, ModuleBase, HikkaModule,
                             Library, object):
                    continue
                for attr_name, attr in klass.__dict__.items():
                    if attr_name in seen or not callable(attr):
                        continue
                    seen.add(attr_name)
                    yield instance, attr_name, attr, getattr(
                        instance, attr_name, attr)
        return
    if inspect.isclass(mod):
        for attr_name, attr in vars(mod).items():
            if callable(attr):
                yield None, attr_name, attr, attr
    elif isinstance(mod, types.ModuleType):
        for attr_name, attr in vars(mod).items():
            if callable(attr) and getattr(
                    attr, "__module__", None) == mod.__name__:
                yield None, attr_name, attr, attr


def _types_registry(mod, kind):
    result = {}
    names = set()
    for instance, attr_name, func, bound in _module_methods(mod):
        if instance is not None:
            names.add(instance.name)
        if kind == "commands":
            match = getattr(func, "is_command", False) or getattr(
                func, "_mcub_commands", None) or (
                attr_name.endswith("cmd") and len(attr_name) > 3
                and not attr_name.startswith("_"))
            keys = [attr_name]
            if attr_name.endswith("cmd") and len(attr_name) > 3:
                keys.append(attr_name[:-3])
            explicit = getattr(func, "__explicit_name__", None)
            if explicit:
                keys.append(str(explicit))
            for pattern, _meta in getattr(func, "_mcub_commands", []):
                keys.append(_normalize_command_name(pattern))
        elif kind == "inline":
            match = getattr(func, "is_inline_handler", False) or \
                getattr(func, "_mcub_inline", None) or \
                attr_name.endswith("_inline_handler")
            keys = [attr_name]
            if attr_name.endswith("_inline_handler"):
                keys.append(attr_name[:-len("_inline_handler")])
            for pattern in getattr(func, "_mcub_inline", []):
                keys.append(str(pattern).lower())
        elif kind == "callback":
            match = getattr(func, "is_callback_handler", False) or \
                getattr(func, "_mcub_callbacks", None) or \
                (attr_name.endswith("_callback_handler")
                 and len(attr_name) > len("_callback_handler")
                 and not attr_name.startswith("_"))
            keys = [attr_name]
            if attr_name.endswith("_callback_handler"):
                keys.append(attr_name[:-len("_callback_handler")])
        else:
            match = getattr(func, "is_watcher", False) or getattr(
                func, "_mcub_watchers", None) or attr_name == "watcher"
            keys = [attr_name]
        if match:
            for key in keys:
                if key:
                    result[key] = bound
    if mod is None:
        names = None
    # Merge the live registry (registered names/aliases may differ
    # from method names; runtime-registered handlers have no method).
    if kind == "commands":
        for name, entry in _STATE.commands.items():
            if names is None or entry.get("module") in names:
                result.setdefault(name, entry["handler"])
        for alias, name in _STATE.aliases.items():
            entry = _STATE.commands.get(name)
            if entry is not None and (
                    names is None or entry.get("module") in names):
                result.setdefault(alias, entry["handler"])
    elif kind == "inline":
        for name, entry in _STATE.inline_handlers.items():
            if names is None or entry.get("module") in names:
                result.setdefault(name, entry["handler"])
                if entry.get("name"):
                    result.setdefault(entry["name"], entry["handler"])
    elif kind == "callback":
        for entry in _STATE.callback_handlers:
            if names is None or entry.get("module") in names:
                result.setdefault(entry["name"], entry["handler"])
                if entry["name"].endswith("_callback_handler"):
                    result.setdefault(
                        entry["name"][:-len("_callback_handler")],
                        entry["handler"])
    else:
        for entry in _STATE.watchers:
            if names is None or entry.get("module") in names:
                result.setdefault(entry["name"], entry["handler"])
    return result


def _get_commands(mod=None):
    return _types_registry(mod, "commands")


def _get_inline_handlers(mod=None):
    return _types_registry(mod, "inline")


def _get_callback_handlers(mod=None):
    return _types_registry(mod, "callback")


def _get_watchers(mod=None):
    return _types_registry(mod, "watchers")


# --- loader extras (elys/loader.py, hikka/heroku same names) ---
def _ratelimit(func=None, *args, **kwargs):
    """@loader.ratelimit (bare, upstream) and @loader.ratelimit(5)
    both mark the command; dispatch enforces owner-only anyway,
    the flag is what modules/upstream check."""
    def mark(f):
        f.ratelimit = True
        if args:
            f.ratelimit_seconds = args[0]
        if kwargs:
            f.ratelimit_kwargs = kwargs
        return f
    return mark(func) if callable(func) else mark


def _need_update(*update_types, **kwargs):
    """Elys @loader.need_update("message", ...): bot-update
    handler, NOT a version check. Marks the method; registration
    collects it into _STATE.bot_update_handlers and inline/callback
    dispatch fires matching types. Bare form also accepted."""
    if len(update_types) == 1 and callable(update_types[0]):
        func = update_types[0]
        func.is_bot_update_handler = True
        func.bot_update_types = []
        func.id = uuid.uuid4().hex
        return func

    def inner(func):
        func.is_bot_update_handler = True
        func.bot_update_types = list(update_types)
        func.id = uuid.uuid4().hex
        return func
    return inner


class ConfigCategory(Group):
    """elys.types.ConfigCategory(name, *ConfigValue, doc=): a
    named config group; ModuleConfig registers its children."""

    def __init__(self, name="", *config_values, doc="No description",
                 **kwargs):
        values = [v for v in config_values
                  if isinstance(v, (ConfigValue, _UiItem))]
        super().__init__(*values, title=str(name or ""),
                         description=doc if isinstance(doc, str)
                         else "", **kwargs)
        self.name = str(name or "")
        self.items = values
        self._doc = doc

    def getdoc(self):
        return self._doc() if callable(self._doc) else self._doc

    def _config_values(self):
        return list(self.items)


class StringLoader:
    """elys.types.StringLoader(data, origin): source loader over a
    string (importlib SourceLoader shape)."""

    def __init__(self, data="", origin="<string>"):
        self.data = data.encode("utf-8") \
            if isinstance(data, str) else (data or b"")
        self.origin = origin

    def get_source(self, fullname=None):
        return self.data.decode("utf-8", "replace")

    def get_code(self, fullname=None):
        source = self.get_source(fullname)
        return compile(source, self.origin, "exec",
                       dont_inherit=True) if source else None

    def get_filename(self, *args, **kwargs):
        return self.origin

    def get_data(self, *args, **kwargs):
        return self.data


SUPPORTED_LANGUAGES = {
    "en": "\U0001F1EC\U0001F1E7 English",
    "ru": "\U0001F1F7\U0001F1FA \u0420\u0443\u0441\u0441\u043a\u0438\u0439",
    "uk": "\U0001F1FA\U0001F1E6 \u0423\u043a\u0440\u0430\u0457\u043d\u0441\u044c\u043a\u0438\u0439",
    "de": "\U0001F1E9\U0001F1EA Deutsch",
    "ja": "\U0001F1EF\U0001F1F5 \u65e5\u672c\u8a9e",
}
LANGUAGE_ALIASES = {"ua": "uk", "rus": "ru", "eng": "en"}


def _normalize_language(code):
    code = str(code or "").lower().replace("_", "-").split("-")[0]
    return LANGUAGE_ALIASES.get(code, code)


class Translator:
    """elys.translations.Translator(client, db) / external
    translator: gettext/getkey over RCUB langpacks, key fallback."""

    def __init__(self, client=None, db=None, *args, **kwargs):
        self.client = client
        self.db = db if db is not None else _DB
        self.lang = _LANG

    async def init(self, *args, **kwargs):
        return True

    def getkey(self, key, lang=None):
        strings = get_module_strings("kernel", lang or self.lang)
        value = strings.get(key)
        return value if value is not None else key

    def gettext(self, text, lang=None):
        return self.getkey(text, lang)

    def get(self, key, lang=None):
        return self.getkey(key, lang or self.lang)

    def getdict(self, key, **kwargs):
        return {lang: self.getkey(key, lang)
                for lang in SUPPORTED_LANGUAGES}

    async def load_module_translations(self, pack_url,
                                       cache_path=None):
        return False


ExternalTranslator = Translator
_translator = Translator()


def _translations_attrs():
    return {
        "Strings": Strings, "Translator": Translator,
        "ExternalTranslator": ExternalTranslator,
        "BaseTranslator": Translator, "translator": _translator,
        "SUPPORTED_LANGUAGES": SUPPORTED_LANGUAGES,
        "LANGUAGE_ALIASES": LANGUAGE_ALIASES,
        "normalize_language": _normalize_language,
        "normalize_language_token": _normalize_language,
        "iter_language_codes": lambda: list(SUPPORTED_LANGUAGES),
        "fmt": lambda text, *a, **k: str(text).format(*a, **k)
        if a or k else str(text),
    }


def _main_attrs(top):
    """<top>.main: main.elys.ready (set Event), main.__version__,
    BASE_PATH, get_config_key/save_config_key over kernel config."""
    ready = asyncio.Event()
    ready.set()
    elys_ns = types.SimpleNamespace(
        ready=ready, proxy=None, conn=None,
        api_token=types.SimpleNamespace(ID=0, HASH=""),
        save_client_session=lambda *a, **k: True)
    base = os.path.dirname(os.path.abspath(_DB_PATH))

    def get_config_key(key):
        if key in _SENSITIVE_CONFIG_KEYS:
            return False
        stored = _DB.get("rcub.main", key)
        if stored is not None:
            return stored
        config = _DB._kernel_config()
        value = config.get(key)
        return value if value is not None else False

    def save_config_key(key, value):
        if key in _SENSITIVE_CONFIG_KEYS:
            return False
        _DB.set("rcub.main", key, value)
        return True

    return {
        "elys": elys_ns, "__version__": _VERSION_TUPLE,
        "BASE_PATH": base, "SESSIONS_DIR": base,
        "LATIN_MOCK": {}, "get_config_key": get_config_key,
        "save_config_key": save_config_key,
        "get_app_name": lambda: "RCUB",
        "generate_app_name": lambda: "RCUB",
    }



def _compat_attrs():
    loader_attrs = {
        "Module": HikkaModule,
        "Library": Library,
        "tds": tds,
        "command": hikka_command,
        "watcher": hikka_watcher,
        "inline_handler": hikka_inline_handler,
        "callback_handler": hikka_callback_handler,
        "loop": hikka_loop,
        "tag": tag,
        "on": hikka_on,
        "raw_handler": hikka_raw_handler,
        "debug_method": hikka_debug_method,
        "placeholder": hikka_placeholder,
        "ModuleConfig": ModuleConfig,
        "LibraryConfig": ModuleConfig,
        "ConfigValue": ConfigValue,
        "validators": validators,
        "InfiniteLoop": InfiniteLoop,
        "LoadError": LoadError,
        "CoreOverwriteError": CoreOverwriteError,
        "CoreUnloadError": CoreUnloadError,
        "SelfUnload": SelfUnload,
        "SelfSuspend": SelfSuspend,
        "StopLoop": StopLoop,
        "VALID_PIP_PACKAGES": re.compile(
            r"^\s*# ?requires:(?: ?)((?:\S+ )*(?:\S+))\s*$",
            re.MULTILINE),
        "VALID_APT_PACKAGES": re.compile(
            r"^\s*# ?packages:(?: ?)((?:\S+ )*(?:\S+))\s*$",
            re.MULTILINE),
        "IMPORT_TO_PIP": {"PIL": "Pillow", "cv2": "opencv-python",
                          "sklearn": "scikit-learn",
                          "bs4": "beautifulsoup4", "yaml": "PyYAML",
                          "dotenv": "python-dotenv"},
        "USER_INSTALL": True,
        "import_lib": _import_lib,
        "Modules": _AllModules,
        "StringLoader": StringLoader,
        "Strings": Strings,
        "Translator": Translator,
        "JSONSerializable": (str, int, float, bool, list, dict,
                             type(None)),
        "ListLike": (list, set, tuple),
        "BotUpdateType": BOT_UPDATE_TYPES,
        "MODULES_NAME": "modules",
        "BASE_DIR": os.path.dirname(os.path.abspath(_DB_PATH)),
        "LOADED_MODULES_DIR": os.path.abspath(_MODULES_DIR),
        "LOADED_MODULES_PATH": pathlib.Path(
            os.path.abspath(_MODULES_DIR)),
        # Elys loader extras (elys/loader.py __all__)
        "need_update": _need_update,
        "ratelimit": _ratelimit,
        "owner": sec_owner, "sudo": sec_sudo, "support": sec_support,
        "group_owner": sec_group_owner, "group_admin": sec_group_admin,
        "group_admin_add_admins": lambda f: _sec(
            f, GROUP_ADMIN_ADD_ADMINS),
        "group_admin_change_info": lambda f: _sec(
            f, GROUP_ADMIN_CHANGE_INFO),
        "group_admin_ban_users": lambda f: _sec(f, GROUP_ADMIN_BAN_USERS),
        "group_admin_delete_messages": lambda f: _sec(
            f, GROUP_ADMIN_DELETE_MESSAGES),
        "group_admin_pin_messages": lambda f: _sec(
            f, GROUP_ADMIN_PIN_MESSAGES),
        "group_admin_invite_users": lambda f: _sec(
            f, GROUP_ADMIN_INVITE_USERS),
        "group_member": sec_group_member, "pm": sec_pm,
        "unrestricted": sec_unrestricted,
        "inline_everyone": sec_inline_everyone,
        "ConfigCategory": ConfigCategory,
        # Upstream Command is a typing alias for a handler callable.
        "Command": types.FunctionType,
        "InlineMessage": InlineMessage,
        "InlineCall": InlineCall,
        "get_commands": _get_commands,
        "get_inline_handlers": _get_inline_handlers,
        "get_callback_handlers": _get_callback_handlers,
        "get_watchers": _get_watchers,
        "guest_command": mcub_guest_command,
        "bot_command": mcub_bot_command,
        "get_guest_handlers": lambda mod=None: dict(_STATE.guest_commands),
        "get_bot_handlers": lambda mod=None: dict(_STATE.bot_commands),
    }
    security_attrs = {
        "owner": sec_owner,
        "sudo": sec_sudo,
        "support": sec_support,
        "group_owner": sec_group_owner,
        "group_admin": sec_group_admin,
        "group_admin_add_admins": lambda f: _sec(
            f, GROUP_ADMIN_ADD_ADMINS),
        "group_admin_change_info": lambda f: _sec(
            f, GROUP_ADMIN_CHANGE_INFO),
        "group_admin_ban_users": lambda f: _sec(f, GROUP_ADMIN_BAN_USERS),
        "group_admin_delete_messages": lambda f: _sec(
            f, GROUP_ADMIN_DELETE_MESSAGES),
        "group_admin_pin_messages": lambda f: _sec(
            f, GROUP_ADMIN_PIN_MESSAGES),
        "group_admin_invite_users": lambda f: _sec(
            f, GROUP_ADMIN_INVITE_USERS),
        "group_member": sec_group_member,
        "pm": sec_pm,
        "unrestricted": sec_unrestricted,
        "inline_everyone": sec_inline_everyone,
        "OWNER": OWNER, "SUDO": SUDO, "SUPPORT": SUPPORT,
        "GROUP_OWNER": GROUP_OWNER, "GROUP_ADMIN": GROUP_ADMIN,
        "GROUP_MEMBER": GROUP_MEMBER, "PM": PM, "EVERYONE": EVERYONE,
        "GROUP_ADMIN_ANY": GROUP_ADMIN_ANY,
        "GROUP_ADMIN_ADD_ADMINS": GROUP_ADMIN_ADD_ADMINS,
        "GROUP_ADMIN_CHANGE_INFO": GROUP_ADMIN_CHANGE_INFO,
        "GROUP_ADMIN_BAN_USERS": GROUP_ADMIN_BAN_USERS,
        "GROUP_ADMIN_DELETE_MESSAGES": GROUP_ADMIN_DELETE_MESSAGES,
        "GROUP_ADMIN_PIN_MESSAGES": GROUP_ADMIN_PIN_MESSAGES,
        "GROUP_ADMIN_INVITE_USERS": GROUP_ADMIN_INVITE_USERS,
        "DEFAULT_PERMISSIONS": DEFAULT_PERMISSIONS,
        "PUBLIC_PERMISSIONS": PUBLIC_PERMISSIONS,
        "ALL": ALL_PERMISSIONS, "BITMAP": BITMAP,
        "SecurityGroup": SecurityGroup,
        "SecurityChecker": SecurityChecker,
        "SecurityManager": SecurityChecker,
    }
    types_attrs = {
        "Module": HikkaModule,
        "Library": Library,
        "ModuleConfig": ModuleConfig,
        "LibraryConfig": ModuleConfig,
        "ConfigValue": ConfigValue,
        "ConfigCategory": ConfigCategory,
        "Command": types.FunctionType,
        "StringLoader": StringLoader,
        "JSONSerializable": (str, int, float, bool, list, dict,
                             type(None)),
        "ListLike": (list, set, tuple),
        "InlineMessage": InlineMessage,
        "InlineCall": InlineCall,
        "BotInlineCall": BotInlineCall,
        "BotInlineMessage": BotInlineMessage,
        "BotMessage": BotMessage,
        "InlineQuery": InlineQuery,
        "InlineUnit": InlineUnit,
        "ElysReplyMarkup": ElysReplyMarkup,
        "LoadError": LoadError,
        "CoreOverwriteError": CoreOverwriteError,
        "CoreUnloadError": CoreUnloadError,
        "SelfUnload": SelfUnload,
        "SelfSuspend": SelfSuspend,
        "StopLoop": StopLoop,
        "PointerDict": PointerDict,
        "PointerList": PointerList,
        "get_commands": _get_commands,
        "get_inline_handlers": _get_inline_handlers,
        "get_callback_handlers": _get_callback_handlers,
        "get_watchers": _get_watchers,
    }

    return loader_attrs, security_attrs, types_attrs


def _register_top_package(top, shared):
    loader_attrs, security_attrs, types_attrs = shared["_attrs"]
    _make_module(top, package=True)
    shared[top + ".loader"] = _make_module(
        top + ".loader", **loader_attrs)
    shared[top + ".utils"] = _make_module(top + ".utils",
                                          **_UTILS_ATTRS)
    shared[top + ".security"] = _make_module(top + ".security",
                                             **security_attrs)
    shared[top + ".validators"] = _make_module(
        top + ".validators", validators=validators,
        ValidationError=ValidationError, Validator=Validator,
        Boolean=Boolean, Integer=Integer, Float=Float, String=String,
        Choice=Choice, MultiChoice=MultiChoice, Series=Series,
        RegExp=RegExp, Link=Link, Hidden=Hidden,
        TelegramID=TelegramID, EntityLike=EntityLike,
        NoneType=NoneType, Union=Union, Emoji=Emoji,
        RandomLink=RandomLink, RandomLinkList=RandomLinkList, Secret=Secret, Placeholders=Placeholders)
    shared[top + ".types"] = _make_module(top + ".types",
                                          **types_attrs)
    shared[top + ".inline"] = _make_module(
        top + ".inline", package=True,
        InlineMessage=InlineMessage,
        InlineCall=InlineCall, BotMessage=BotMessage,
        BotInlineCall=BotInlineCall,
        BotInlineMessage=BotInlineMessage,
        InlineQuery=InlineQuery, InlineUnit=InlineUnit,
        InlineResults=InlineResults,
        ElysReplyMarkup=ElysReplyMarkup)
    _make_module(top + ".inline.types",
                 InlineCall=InlineCall,
                 InlineMessage=InlineMessage,
                 BotMessage=BotMessage,
                 BotInlineCall=BotInlineCall,
                 BotInlineMessage=BotInlineMessage,
                 InlineQuery=InlineQuery,
                 InlineUnit=InlineUnit,
                 InlineResults=InlineResults,
                 ElysReplyMarkup=ElysReplyMarkup)
    shared[top + ".geek"] = _make_module(
        top + ".geek", compat=lambda code: code)
    shared[top + ".translations"] = _make_module(
        top + ".translations", **_translations_attrs())
    shared[top + ".main"] = _make_module(
        top + ".main", **_main_attrs(top))
    shared[top + ".version"] = _make_module(
        top + ".version", __version__=_VERSION_TUPLE,
        version=_VERSION_TUPLE, branch="main",
        get_branch=lambda: "main")
    shared[top + ".loader"].security = shared[top + ".security"]
    shared[top + ".loader"].utils = shared[top + ".utils"]
    shared[top + ".loader"].types = shared[top + ".types"]
    package = sys.modules[top]
    package.loader = shared[top + ".loader"]
    package.utils = shared[top + ".utils"]
    package.security = shared[top + ".security"]
    package.validators = shared[top + ".validators"]
    package.types = shared[top + ".types"]
    package.inline = shared[top + ".inline"]
    package.translations = shared[top + ".translations"]
    package.main = shared[top + ".main"]
    package.version = shared[top + ".version"]
    package.geek = shared[top + ".geek"]


def _compat_dir():
    env = os.environ.get("RCUB_COMPATS_DIR")
    if env:
        return env
    here = os.path.dirname(os.path.abspath(__file__))
    candidate = os.path.join(here, "compats")
    if os.path.isdir(candidate):
        return candidate
    return os.path.join(
        os.path.dirname(os.path.abspath(_DB_PATH)), "compats")


def _load_compat(name, shared):
    """Each compat lives in its own folder: compats/<name>/compat.py
    next to the sidecar (sources: src/compats/<name>/). It is exec'd
    in the sidecar namespace and must define register_<name>_compat.
    """
    path = os.path.join(_compat_dir(), name, "compat.py")
    # SourceFileLoader.get_code reuses __pycache__ bytecode across
    # restarts; compile(source) re-parsed ~250 KB of compat code on
    # every boot (visible slice of Modules time on a phone).
    loader = importlib.machinery.SourceFileLoader(
        "rcub_compat_" + name, path)
    exec(loader.get_code("rcub_compat_" + name), globals())
    globals()["register_%s_compat" % name](shared)


def _install_fake_packages():
    shared = {"_attrs": _compat_attrs()}
    shared["utils_mod"] = _make_module("rcub_utils", **_UTILS_ATTRS)
    for name in ("telethon", "hikka", "heroku", "elys", "pixelazer",
                 "mcub", "ataraxia", "hotaru", "dragon", "tetko"):
        _load_compat(name, shared)
    # Relative imports (from .. import loader) land on
    # rcub_modules.loader: it must carry every framework's loader
    # attributes (elys Database, ataraxia Screen, InlineManager),
    # not just the generic mcub surface.
    # utils.rich etc as attributes of rcub_modules.utils
    _rel_utils = sys.modules.get("rcub_modules.utils")
    if _rel_utils is not None:
        for _name, _mod in list(sys.modules.items()):
            if _name.startswith("rcub_modules.utils."):
                setattr(_rel_utils, _name.rpartition(".")[2], _mod)
    _rel_loader = sys.modules.get("rcub_modules.loader")
    if _rel_loader is not None:
        for _fw in ("elys", "ataraxia", "hikka", "heroku", "hotaru"):
            _fw_loader = sys.modules.get(_fw + ".loader")
            if _fw_loader is None:
                continue
            for _k, _v in list(vars(_fw_loader).items()):
                if not hasattr(_rel_loader, _k):
                    setattr(_rel_loader, _k, _v)
    return shared["utils_mod"]



# --------------------------------------------------------------------------
# Loader + dispatch
# --------------------------------------------------------------------------

_WATCHER_TAG_NAMES = (
    "out", "incoming", "in", "only_pm", "no_pm", "only_groups",
    "no_groups", "only_channels", "no_channels", "only_media", "no_media",
    "only_photos", "no_photos", "only_videos", "no_videos", "only_audios",
    "no_audios", "only_docs", "no_docs", "only_stickers", "no_stickers",
    "only_forwards", "no_forwards", "only_reply", "no_reply", "regex",
    "startswith", "endswith", "contains", "from_id", "chat_id",
    "no_commands", "only_commands", "only_inline", "no_inline", "mention",
    "only_admin", "only_messages", "only_message",
    "no_mention", "editable", "filter", "chataction", "edited",
)


def _normalize_command_name(pattern):
    name = str(pattern).strip()
    if name.startswith("^"):
        name = name[1:]
    if name.endswith("$"):
        name = name[:-1]
    if name.startswith(_PREFIX) and len(name) > len(_PREFIX):
        name = name[len(_PREFIX):]
    elif len(name) > 1 and name[0] in ".!?/" and (
            name[1].isalnum() or name[1] == "_"):
        name = name[1:]
    return name.lower()


def _command_name_from_attr(attr_name):
    if attr_name.endswith("_cmd") and len(attr_name) > 4:
        return attr_name[:-4]
    if attr_name.endswith("cmd") and len(attr_name) > 3:
        return attr_name[:-3].rstrip("_")
    return attr_name


def _register_command(pattern, handler, module_name, meta=None,
                      security=0, owner_only=False, permission_tags=None,
                      channel="command", compat=None,
                      replace_compat_only=False, stem=None):
    if compat is None:
        compat = bool(getattr(_STATE, "registering_compat", False))
    if not isinstance(meta, dict):
        meta = {"doc": str(meta)} if meta is not None else {}
    else:
        meta = dict(meta)
    for _key in ("doc", "doc_ru", "doc_en"):
        if _key in meta and not isinstance(meta[_key], (str, dict)):
            meta[_key] = str(meta[_key])
    aliases = meta.get("alias") or meta.get("aliases") or []
    if isinstance(aliases, (str, int, float)):
        aliases = [aliases]
    elif isinstance(aliases, (list, tuple, set)):
        aliases = list(aliases)
    else:
        aliases = [aliases]
    aliases = [_normalize_command_name(a) for a in aliases]
    aliases = [a for a in aliases if a]
    meta["alias"] = aliases
    name = _normalize_command_name(pattern)
    if not name:
        return False
    entry = {"name": name, "handler": handler, "module": module_name,
             "meta": meta, "channel": channel, "security": security or 0,
             "owner_only": owner_only, "compat": bool(compat),
             "stem": stem or _STATE.current_module or module_name,
             "permission_tags": permission_tags or {}}
    if re.search(r"[|()\[\]+*?\\]", name):
        try:
            entry["regex"] = re.compile(name)
            if compat or replace_compat_only:
                _STATE.regex_commands = [
                    e for e in _STATE.regex_commands
                    if e.get("name") != name or not e.get("compat")]
                if any(e.get("name") == name
                       for e in _STATE.regex_commands):
                    return False
            else:
                _STATE.regex_commands = [
                    e for e in _STATE.regex_commands
                    if e.get("name") != name]
            _STATE.regex_commands.append(entry)
            return True
        except re.error as e:
            _log("bad command pattern %r: %s" % (pattern, e))
            return False
    registry = (_STATE.bot_commands if channel == "bot"
                else _STATE.guest_commands if channel == "guest"
                else _STATE.commands)
    old = registry.get(name)
    if old is not None and old.get("module") != module_name:
        if compat or (replace_compat_only and not old.get("compat")):
            _log("compat command %r from %s skipped: %s owns it" % (
                name, module_name, old.get("module")))
            return False
        conflict = ("command %r from %s replaces %s" % (
            name, module_name, old.get("module")))
        _log(conflict)
        _STATE.registration_conflicts.append(conflict)
    alias_registry = (_STATE.bot_aliases if channel == "bot"
                      else _STATE.guest_aliases if channel == "guest"
                      else _STATE.aliases)
    # Drop aliases that pointed at the replaced registration and
    # were not redeclared; otherwise a stale alias silently runs
    # the new module under the old module's alias.
    for alias, target in list(alias_registry.items()):
        if target == name and alias not in aliases:
            del alias_registry[alias]
    registry[name] = entry
    for alias in aliases:
        if alias == name or alias in registry:
            continue
        if compat and alias in alias_registry:
            continue
        alias_registry[alias] = name
    return True


def _register_watcher(handler, tags, module_name, name="watcher"):
    _STATE.watchers.append({"handler": handler, "tags": dict(tags or {}),
                            "module": module_name, "name": name})


_EVENT_TYPE_ALIASES = {
    "newmessage": "newmessage", "message": "newmessage",
    "messageedited": "messageedited", "edited": "messageedited",
    "messagedeleted": "messagedeleted", "deleted": "messagedeleted",
    "messageread": "messageread", "read": "messageread",
    "userupdate": "userupdate", "user": "userupdate",
    "chataction": "chataction", "action": "chataction",
    "joinrequest": "joinrequest", "request": "joinrequest",
    "album": "album",
    "inlinequery": "inlinequery", "inline": "inlinequery",
    "callbackquery": "callbackquery", "callback": "callbackquery",
    "guestmessage": "guestmessage", "guest": "guestmessage",
    "raw": "raw", "custom": "raw",
}


def _canonical_event_type(event_type):
    if event_type is None:
        return None
    if isinstance(event_type, _EventBuilder):
        return event_type._event_type
    if isinstance(event_type, type) and issubclass(
            event_type, _EventBuilder):
        return event_type._event_type
    name = getattr(event_type, "__name__", None) \
        or type(event_type).__name__ \
        if not isinstance(event_type, str) else event_type
    key = re.sub(r"[^a-z]", "", str(name).lower())
    return _EVENT_TYPE_ALIASES.get(key)


def _event_spec(event):
    """events.X(...) instance / class / string -> (canonical, filters)."""
    if event is None:
        return None, {}
    if isinstance(event, _EventBuilder):
        return event._event_type, dict(event.filters)
    canonical = _canonical_event_type(event)
    filters = {}
    if not isinstance(event, (str, type)):
        filters = dict(getattr(event, "_kwargs", {}) or {})
        args = getattr(event, "_args", ()) or ()
        if args and canonical == "raw":
            filters.setdefault("types", args)
        elif args and "pattern" not in filters:
            filters["pattern"] = args[0]
        # Real Telethon builder: filters in attributes
        for _k in ("pattern", "chats", "blacklist_chats",
                   "from_users", "incoming", "outgoing", "forwards",
                   "func", "types", "data", "inbox"):
            if _k not in filters:
                _v = getattr(event, _k, None)
                if _v is not None:
                    filters[_k] = _v
        if "pattern" in filters and hasattr(
                filters["pattern"], "pattern"):
            filters["pattern"] = filters["pattern"].pattern
    return canonical, filters


def _register_event_handler(handler, event_type, filters, module_name,
                            name="event", bot_client=False):
    canonical = _canonical_event_type(event_type)
    if canonical is None:
        raise ValueError("Unknown event type: %r" % (event_type,))
    filters = dict(filters or {})
    if canonical in ("inlinequery", "callbackquery") \
            and "pattern" not in filters and "data" not in filters:
        raise ValueError(
            "Refusing to register %r event handler without a "
            "pattern/data filter" % (event_type,))
    if module_name != "client" and name not in ("handler", "<lambda>"):
        for existing in _STATE.event_handlers:
            if existing["module"] == module_name \
                    and existing["name"] == name \
                    and existing["event_type"] == canonical \
                    and existing.get("filters") == filters:
                return existing
    entry = {"handler": handler, "event_type": canonical,
             "filters": filters, "module": module_name, "name": name,
             "bot_client": bool(bot_client)}
    _STATE.event_handlers.append(entry)
    return entry


def _id_matches(wanted, actual, entity=None):
    """Filter ref (int / Entity / Peer* / InputPeer* / username)
    against a marked id; username matches the known entity."""
    if wanted is None or actual is None:
        return False
    if isinstance(wanted, str) and not wanted.lstrip("-").isdigit():
        username = getattr(entity, "username", None)
        return bool(username) and wanted.lstrip("@").lower() \
            == str(username).lower()
    wanted_id = _chat_id_from_ref(wanted)
    if wanted_id is None:
        username = getattr(wanted, "username", None)
        entity_username = getattr(entity, "username", None)
        return bool(username and entity_username) \
            and str(username).lower() == str(entity_username).lower()
    try:
        wanted_id = int(wanted_id)
        actual = int(actual)
    except (TypeError, ValueError):
        return str(wanted_id) == str(actual)
    if wanted_id == actual:
        return True
    return _bare_from_marked(wanted_id)[0] \
        == _bare_from_marked(actual)[0]


def _event_filter_passes(event, entry, req):
    filters = entry.get("filters") or {}
    if "bot_client" in req and bool(req.get("bot_client")) \
            != bool(entry.get("bot_client")):
        return False
    # Telethon: incoming=False means outgoing-only (and vice versa).
    if "incoming" in filters \
            and bool(filters["incoming"]) == bool(event.outgoing):
        return False
    if "outgoing" in filters \
            and bool(filters["outgoing"]) != bool(event.outgoing):
        return False
    chats = filters.get("chats")
    if chats is not None:
        if not isinstance(chats, (list, tuple, set)):
            chats = [chats]
        if not any(_id_matches(c, event.chat_id, event.chat)
                   for c in chats):
            return False
    blacklist = filters.get("blacklist_chats")
    if blacklist is not None:
        if not isinstance(blacklist, (list, tuple, set)):
            blacklist = [blacklist]
        if any(_id_matches(c, event.chat_id, event.chat)
               for c in blacklist):
            return False
    from_users = filters.get("from_users")
    if from_users is not None:
        if not isinstance(from_users, (list, tuple, set)):
            from_users = [from_users]
        if not any(_id_matches(u, event.sender_id, event.sender)
                   for u in from_users):
            return False
    if "forwards" in filters:
        if bool(filters["forwards"]) != (event.fwd_from is not None):
            return False
    if "inbox" in filters and entry["event_type"] == "messageread":
        if bool(filters["inbox"]) != bool(event.inbox):
            return False
    if entry["event_type"] == "raw":
        types = filters.get("types")
        if types:
            if not isinstance(types, (list, tuple, set)):
                types = [types]
            names = {getattr(t, "__name__", str(t)) for t in types}
            raw_type = event.raw_type or ""
            if raw_type not in names and not any(
                    raw_type.endswith(name) or name.endswith(raw_type)
                    for name in names if raw_type):
                return False
    pattern = filters.get("pattern")
    if pattern is not None:
        if entry["event_type"] == "callbackquery":
            target = event.data
            if isinstance(target, bytes):
                target = target.decode("utf-8", "replace")
            target = str(target or "")
        elif entry["event_type"] == "inlinequery":
            target = str(event.query or event.text or "")
        else:
            target = event.text or ""
        try:
            if isinstance(pattern, bytes):
                pattern = pattern.decode("utf-8", "replace")
            elif not isinstance(pattern, str) \
                    and isinstance(getattr(pattern, "pattern", None),
                                   bytes):
                pattern = re.compile(
                    pattern.pattern.decode("utf-8", "replace"),
                    pattern.flags)
            match = re.match(pattern, target) \
                if isinstance(pattern, str) \
                else pattern.match(target)
        except Exception:
            return False
        if not match:
            return False
        event.pattern_match = _PatternMatch(event.args, target, match)
    data = filters.get("data")
    if data is not None and entry["event_type"] == "callbackquery":
        actual = event.data
        if isinstance(data, bytes) and isinstance(actual, str):
            actual = actual.encode()
        if isinstance(data, str) and isinstance(actual, bytes):
            actual = actual.decode("utf-8", "replace")
        if actual != data:
            return False
    return True


def _tags_from_func(func, explicit=None):
    tags = {}
    for name in _WATCHER_TAG_NAMES:
        if hasattr(func, name):
            tags[name] = getattr(func, name)
    tags.update(getattr(func, "__watcher_kwargs__", {}) or {})
    tags.update(explicit or {})
    return tags


def _bound(instance, func):
    def handler(event, _f=func, _i=instance):
        return _f(_i, event)
    handler.__name__ = getattr(func, "__name__", "handler")
    return handler


def _bound_temp(instance, func):
    # inline_temp chosen handler: (event, args, data) like original.
    def handler(event, args=None, data=None, _f=func, _i=instance):
        return _call_with_arity(
            lambda ev, a, d: _f(_i, ev, a, d), event, args, data) \
            if len(inspect.signature(_f).parameters) > 2 else _f(_i, event)
    handler.__name__ = getattr(func, "__name__", "handler")
    return handler


def _merged_aliases(func):
    out = []
    for a in (getattr(func, "alias", None), getattr(func, "aliases", None)):
        if isinstance(a, (list, tuple, set)):
            out.extend(a)
        elif a:
            out.append(a)
    return out or None


def _register_instance(instance):
    cls = type(instance)
    owner_names = {}
    permission_map = {}
    seen = set()
    funcs = []
    for klass in cls.__mro__:
        if klass in (_BaseModule, ModuleBase, HikkaModule, Library, object):
            continue
        for attr_name, attr in klass.__dict__.items():
            if attr_name in seen:
                continue
            seen.add(attr_name)
            if isinstance(attr, (staticmethod, classmethod)):
                attr = attr.__func__
            if isinstance(attr, InfiniteLoop):
                attr.module_instance = instance
                instance._loops.append(attr)
                if attr.autostart:
                    attr.start()
                continue
            if not callable(attr):
                continue
            funcs.append((attr_name, attr))
            for info in getattr(attr, "_mcub_owner", []):
                owner_names[attr_name] = info
            for info in getattr(attr, "_mcub_permissions", []):
                permission_map.setdefault(attr_name, {}).update(info)
    for attr_name, func in funcs:
        handler = _bound(instance, func)
        _doc_fallback = {}
        _raw_doc = getattr(func, "__doc__", None)
        if isinstance(_raw_doc, dict):
            _doc_fallback = {str(k): str(v) for k, v in _raw_doc.items()}
        elif isinstance(_raw_doc, str) and _raw_doc.strip():
            _first = _raw_doc.strip().splitlines()[0].strip()
            _doc_fallback = {"doc": _first, "doc_en": _first,
                             "doc_ru": _first}
        for _k in ("doc", "doc_ru", "doc_en"):
            _v = getattr(func, _k, None)
            if isinstance(_v, str) and _v:
                _doc_fallback[_k] = _v
        _cmd_base = attr_name[:-3] if attr_name.endswith("cmd") \
            and len(attr_name) > 3 else attr_name
        for _loc, _tbl_name in (("doc", "strings"),
                                ("doc_ru", "strings_ru"),
                                ("doc_en", "strings_en")):
            _tbl = _class_attr(cls, _tbl_name)
            if isinstance(_tbl, dict):
                _v = _tbl.get("_cmd_doc_" + _cmd_base) or \
                    _tbl.get("_cmd_doc_" + attr_name)
                if isinstance(_v, str) and _v:
                    _doc_fallback.setdefault(_loc, _v)
                    if _loc == "doc":
                        _doc_fallback.setdefault("doc_ru", _v)
                        _doc_fallback.setdefault("doc_en", _v)
        security = getattr(func, "security", 0)
        owner_only = attr_name in owner_names
        permission_tags = permission_map.get(attr_name)
        registered = False
        for pattern, meta in getattr(func, "_mcub_commands", []):
            _register_command(pattern, handler, instance.name,
                              {**_doc_fallback,
                               **{k: v for k, v in (meta or {}).items() if v}},
                              security, owner_only, permission_tags)
            registered = True
        for pattern, meta in getattr(func, "_mcub_bot_commands", []):
            _register_command(pattern, handler, instance.name,
                              {**_doc_fallback,
                               **{k: v for k, v in (meta or {}).items() if v}},
                              security, owner_only, permission_tags,
                              channel="bot")
            registered = True
        for pattern, meta in getattr(func, "_mcub_guest_commands", []):
            _register_command(pattern, handler, instance.name,
                              {**_doc_fallback,
                               **{k: v for k, v in (meta or {}).items() if v}},
                              security, owner_only, permission_tags,
                              channel="guest")
            registered = True
        for pattern in getattr(func, "_mcub_inline", []):
            _STATE.inline_handlers[str(pattern).lower()] = {
                "handler": handler, "module": instance.name,
                "name": attr_name, "security": security}
        for info in getattr(func, "_mcub_inline_temp", []):
            temp_id = _register_input_temp(
                handler, ttl=info.get("ttl") or 300,
                allow_user=info.get("allow_user"),
                allow_ttl=info.get("allow_ttl") or 100,
                article=info.get("article"), data=info.get("data"),
                module_name=instance.name)
            _STATE.inline_handlers[attr_name.lower()] = {
                "handler": handler, "module": instance.name,
                "name": attr_name, "security": security,
                "temp_id": temp_id}
            if not hasattr(instance, "_inline_temp_ids"):
                instance._inline_temp_ids = {}
            instance._inline_temp_ids[
                "%s:%s" % (instance.name, attr_name)] = temp_id
        for info in getattr(func, "_mcub_watchers", []):
            _register_watcher(handler, _tags_from_func(func, info["tags"]),
                              instance.name, attr_name)
        for info in getattr(func, "_mcub_events", []):
            filters = dict(info["kwargs"] or {})
            args = info.get("args") or ()
            canonical = _canonical_event_type(info["event_type"])
            if args and canonical == "raw":
                filters.setdefault("types", args)
            elif args and "pattern" not in filters:
                filters["pattern"] = args[0]
            try:
                _register_event_handler(
                    handler, info["event_type"], filters,
                    instance.name, attr_name,
                    bot_client=bool(info.get("bot_client")))
            except ValueError as e:
                _log("[%s] @event %s: %s"
                     % (instance.name, attr_name, e))
        for info in getattr(func, "_mcub_loops", []):
            loop = InfiniteLoop(func, info["interval"], info["autostart"],
                                info["wait_before"])
            loop.module_instance = instance
            instance._loops.append(loop)
            try:
                object.__setattr__(instance, attr_name, loop)
            except Exception:
                pass
            if info["autostart"]:
                loop.start()
        if getattr(func, "_mcub_methods", None):
            instance._method_funcs.append(func)
        if getattr(func, "_mcub_on_install", None):
            instance._on_install_funcs.append(func)
        if getattr(func, "_mcub_uninstall", None):
            instance._uninstall_funcs.append(func)
        # Hikka/Heroku discovery
        if not registered and (
                getattr(func, "is_command", False)
                or (attr_name.endswith("cmd") and len(attr_name) > 3
                    and not attr_name.startswith("_"))):
            explicit = getattr(func, "__explicit_name__", None)
            cmd_name = explicit or _command_name_from_attr(attr_name)
            meta = {"alias": _merged_aliases(func), **_doc_fallback}
            _register_command(cmd_name, handler, instance.name, meta,
                              security, owner_only, permission_tags)
        if getattr(func, "is_watcher", False) or attr_name == "watcher":
            if not getattr(func, "_mcub_watchers", None):
                _register_watcher(handler, _tags_from_func(func),
                                  instance.name, attr_name)
        if getattr(func, "is_inline_handler", False) or \
                attr_name.endswith("_inline_handler"):
            # Explicit @inline_handler("foo") name wins over the
            # method-name key (audit 11 P2).
            key = getattr(func, "__explicit_name__", None) or (
                attr_name[:-len("_inline_handler")]
                if attr_name.endswith("_inline_handler")
                else attr_name)
            _STATE.inline_handlers[key.lower()] = {
                "handler": handler, "module": instance.name,
                "name": attr_name, "security": security}
        if getattr(func, "is_callback_handler", False) or \
                (attr_name.endswith("_callback_handler")
                 and len(attr_name) > len("_callback_handler")
                 and not attr_name.startswith("_")):
            pattern = getattr(func, "pattern", None) \
                or getattr(func, "callback_pattern", None) \
                or getattr(func, "__pattern__", None)
            _STATE.callback_handlers.append({
                "handler": handler, "module": instance.name,
                "pattern": str(pattern) if pattern else None,
                "name": attr_name, "security": security})
        hikka_on = getattr(func, "__hikka_on_event__", None)
        if hikka_on is not None:
            canonical, filters = _event_spec(hikka_on)
            try:
                _register_event_handler(
                    handler, canonical or hikka_on, filters,
                    instance.name, attr_name)
            except ValueError as e:
                _log("[%s] @on %s: %s" % (instance.name, attr_name, e))
        if getattr(func, "is_raw_handler", False):
            updates = getattr(func, "updates", ()) or ()
            try:
                _register_event_handler(
                    handler, "raw",
                    {"types": updates} if updates else {},
                    instance.name, attr_name)
            except ValueError as e:
                _log("[%s] @raw_handler %s: %s"
                     % (instance.name, attr_name, e))
        if getattr(func, "is_bot_update_handler", False):
            _STATE.bot_update_handlers.append({
                "handler": handler, "module": instance.name,
                "name": attr_name,
                "types": list(getattr(
                    func, "bot_update_types", []) or []),
                "id": getattr(func, "id", None)})


def _apply_pending(module_stem):
    pending = list(_STATE.pending_registrations)
    _STATE.pending_registrations = []
    lifecycle = []
    for item in pending:
        kind = item["kind"]
        func = item["func"]
        if kind == "command":
            _register_command(
                item["pattern"], func, module_stem, item.get("meta"),
                getattr(func, "security", 0),
                bool(getattr(func, "_mcub_owner", None)),
                channel=item.get("channel") or "command")
        elif kind == "watcher":
            _register_watcher(func, _tags_from_func(func, item.get("tags")),
                              module_stem,
                              getattr(func, "__name__", "watcher"))
        elif kind == "event":
            try:
                _register_event_handler(
                    func, item["event_type"], item.get("filters"),
                    module_stem, getattr(func, "__name__", "event"),
                    bot_client=bool(item.get("bot_client")))
            except ValueError as e:
                _log("[%s] register.event: %s" % (module_stem, e))
        elif kind == "loop":
            loop = item.get("loop") or InfiniteLoop(
                lambda _inst, _f=func: _call_with_arity(_f, _KERNEL),
                item["interval"], item["autostart"],
                item["wait_before"])
            loop.module_instance = True
            loop._kernel = _KERNEL
            loop.kernel = _KERNEL
            if item["autostart"]:
                loop.start()
        elif kind in ("method", "on_load", "on_install"):
            lifecycle.append(item)
    return lifecycle


def _register_module_level_functions(module, stem):
    for attr_name, attr in list(vars(module).items()):
        if not callable(attr) or inspect.isclass(attr):
            continue
        if getattr(attr, "__module__", None) != module.__name__:
            continue
        registered = False
        for pattern, meta in getattr(attr, "_mcub_commands", []):
            _register_command(pattern, attr, stem, meta,
                              getattr(attr, "security", 0))
            registered = True
        for pattern, meta in getattr(attr, "_mcub_bot_commands", []):
            _register_command(pattern, attr, stem, meta,
                              getattr(attr, "security", 0), channel="bot")
            registered = True
        for pattern, meta in getattr(attr, "_mcub_guest_commands", []):
            _register_command(pattern, attr, stem, meta,
                              getattr(attr, "security", 0), channel="guest")
            registered = True
        if not registered and (
                getattr(attr, "is_command", False)
                or (attr_name.endswith("cmd") and len(attr_name) > 3
                    and not attr_name.startswith("_"))):
            doc = getattr(attr, "__doc__", None)
            meta = {"alias": _merged_aliases(attr)}
            if isinstance(doc, str) and doc.strip():
                first = doc.strip().splitlines()[0].strip()
                meta.update({"doc": first, "doc_ru": first,
                             "doc_en": first})
            _register_command(
                getattr(attr, "__explicit_name__", None)
                or _command_name_from_attr(attr_name),
                attr, stem, meta, getattr(attr, "security", 0))
        for info in getattr(attr, "_mcub_watchers", []):
            _register_watcher(attr, _tags_from_func(attr, info["tags"]),
                              stem, getattr(attr, "__name__", "watcher"))
        if getattr(attr, "is_watcher", False) or attr_name == "watcher":
            if not getattr(attr, "_mcub_watchers", None):
                _register_watcher(attr, _tags_from_func(attr), stem,
                                  attr_name)
        for info in getattr(attr, "_mcub_events", []):
            filters = dict(info["kwargs"] or {})
            args = info.get("args") or ()
            if args and _canonical_event_type(
                    info["event_type"]) == "raw":
                filters.setdefault("types", args)
            elif args and "pattern" not in filters:
                filters["pattern"] = args[0]
            try:
                _register_event_handler(
                    attr, info["event_type"], filters, stem,
                    getattr(attr, "__name__", "event"),
                    bot_client=bool(info.get("bot_client")))
            except ValueError as e:
                _log("[%s] @event: %s" % (stem, e))


def _subclass_method(instance, name):
    """Method only when a user class defines it (not the base stub)."""
    for klass in type(instance).__mro__:
        if klass in (_BaseModule, ModuleBase, HikkaModule, Library,
                     object):
            break
        if name in klass.__dict__:
            return getattr(instance, name)
    return None


async def _unload_instance(instance, suspend=False):
    """SelfUnload/SelfSuspend + unload_module: drop the module and
    every registry entry it owns (commands/aliases/watchers/inline/
    callback/event handlers, live callback tokens and input temps),
    stop its loops, run on_unload best-effort."""
    if instance is None or getattr(instance, "_rcub_unloading", False):
        return False
    instance._rcub_unloading = True
    name = getattr(instance, "name", "")
    names = {name, getattr(instance, "_rcub_stem", ""),
             type(instance).__name__} - {""}
    for loop in list(getattr(instance, "_loops", []) or []):
        try:
            loop.stop()
        except Exception:
            pass
    removed = {cmd for cmd, entry in _STATE.commands.items()
               if entry.get("module") in names}
    for cmd in removed:
        _STATE.commands.pop(cmd, None)
    for registry in (_STATE.bot_commands, _STATE.guest_commands):
        for cmd in [c for c, e in registry.items()
                    if e.get("module") in names]:
            registry.pop(cmd, None)
    _STATE.aliases = {a: c for a, c in _STATE.aliases.items()
                      if c not in removed}
    for _reg, _aliases in ((_STATE.bot_commands, "_STATE.bot_aliases"),
                           (_STATE.guest_commands,
                            "_STATE.guest_aliases")):
        _gone = {c for c, e in _reg.items()
                 if e.get("module") in names}
        setattr(_STATE, _aliases.split(".")[1], {
            a: c for a, c in getattr(
                _STATE, _aliases.split(".")[1]).items()
            if c not in _gone})
    _STATE.regex_commands = [
        e for e in _STATE.regex_commands if e.get("module") not in names]
    _STATE.watchers = [w for w in _STATE.watchers
                       if w.get("module") not in names]
    _STATE.event_handlers = [
        e for e in _STATE.event_handlers if e.get("module") not in names]
    _STATE.inline_handlers = {
        k: v for k, v in _STATE.inline_handlers.items()
        if v.get("module") not in names}
    _STATE.callback_handlers = [
        c for c in _STATE.callback_handlers
        if c.get("module") not in names]
    _STATE.callbacks = {
        k: v for k, v in _STATE.callbacks.items()
        if v.get("module") not in names}
    _STATE.inline_temps = {
        k: v for k, v in _STATE.inline_temps.items()
        if v.get("module") not in names}
    if instance in _STATE.instances:
        _STATE.instances.remove(instance)
    if suspend and instance not in _STATE.suspended:
        _STATE.suspended.append(instance)
    _KERNEL.command_handlers = {
        n: e["handler"] for n, e in _STATE.commands.items()}
    _KERNEL.aliases = dict(_STATE.aliases)
    _KERNEL.modules = {i.name: i for i in _STATE.instances}
    try:
        await _maybe_await(instance.on_unload())
    except (SelfUnload, SelfSuspend):
        pass
    except Exception:
        _log("[%s] on_unload failed:\n%s"
             % (name, traceback.format_exc()))
    _log("[%s] %s" % (name, "suspended" if suspend else "unloaded"))
    return True


async def _run_lifecycle(instance, stem, errors=None):
    """Hikka/MCUB lifecycle order: on_install (first time) ->
    on_dlmod -> config_complete -> on_load -> client_ready.
    SelfUnload/SelfSuspend at any stage removes the module."""
    stages = []
    if not _DB.is_installed(instance.name):
        stages.append(("on_install", instance.on_install, ()))
    on_dlmod = _subclass_method(instance, "on_dlmod")
    if on_dlmod is not None and not _DB.is_installed(instance.name):
        stages.append(("on_dlmod", on_dlmod, (instance.client, instance.db)))
    config_complete = _subclass_method(instance, "config_complete")
    if config_complete is not None:
        stages.append(("config_complete", config_complete, ()))
    stages.append(("on_load", instance.on_load, ()))
    client_ready = _subclass_method(instance, "client_ready")
    if client_ready is not None:
        stages.append(("client_ready", client_ready, (instance.client, instance.db)))
    for stage, func, candidates in stages:
        try:
            await _maybe_await(_call_with_arity(func, *candidates))
        except SelfUnload:
            await _unload_instance(instance)
            return False
        except SelfSuspend:
            await _unload_instance(instance, suspend=True)
            return False
        except Exception as e:
            _log("[%s] %s failed:\n%s"
                 % (instance.name, stage, traceback.format_exc()))
            if errors is not None:
                errors.append("%s.py: %s: %s: %s" % (
                    stem, stage, type(e).__name__, e))
        if stage == "on_install":
            _DB.mark_installed(instance.name)
    return True


# --------------------------------------------------------------------------
# pip dependencies: `# requires: pkg ...` / `# scope: pip pkg ...` headers
# and class `dependencies = [...]` (MCUB/Hikka syntax) install before the
# module execs; a ModuleNotFoundError for a third-party import installs
# and retries. RCUB_NO_PIP=1 disables installs (offline/tests).
#
# Framework names are NEVER pip packages here: pixelazer / hikka /
# heroku / elys / ataraxia / hotaru / dragon (+ their *tl forks,
# mcub, core shims, and pyrogram -- the Dragon compat adapter, not
# the real Pyrogram) are provided by the RCUB compat layer, so a
# module header like `# requires: pixelazer speedtest-cli` installs
# only speedtest-cli. Installing the framework name from PyPI would
# fetch an unrelated package (or fail and poison the negative
# cache).
# --------------------------------------------------------------------------

_REQUIRES_RE = re.compile(
    r"^#\s*(?:requires:|scope:\s*pip)\s*(.+?)\s*$", re.I)
_PIP_SPEC_RE = re.compile(r"^[A-Za-z0-9_.\-]+(\[[A-Za-z0-9_,.\-]+\])?"
                          r"([<>=!~]=?[^,;\s]+(,[<>=!~]=?[^,;\s]+)*)?$")
_FRAMEWORK_PACKAGES = frozenset({
    "pixelazer", "pixelazertl", "hikka", "hikkatl", "heroku",
    "herokutl", "elys", "elystl", "ataraxia", "ataraxiatl",
    "hotaru", "hotaru-sdk", "mcub", "core", "core-inline", "tetko",
    "tetko-userbot",
    "mcub-utils", "rcub-modules",
    "dragon", "dragon-userbot", "pyrogram", "telethon",
    "pixelazer-tl", "heroku-tl", "hikka-tl", "elys-tl",
    "ataraxia-tl", "hotaru-sdk",
})
_IMPORT_TO_PIP = {
    "PIL": "Pillow", "cv2": "opencv-python", "sklearn": "scikit-learn",
    "bs4": "beautifulsoup4", "yaml": "PyYAML", "dotenv": "python-dotenv",
    "dateutil": "python-dateutil", "Crypto": "pycryptodome",
    "speech_recognition": "SpeechRecognition", "gi": "PyGObject",
    "speedtest": "speedtest-cli", "ffmpeg": "ffmpeg-python",
    "git": "GitPython", "magic": "python-magic", "dns": "dnspython",
    "jwt": "PyJWT", "OpenSSL": "pyOpenSSL", "nacl": "PyNaCl",
    "socks": "PySocks", "yt_dlp": "yt-dlp", "usb": "pyusb",
    "wx": "wxPython", "Image": "Pillow", "pkg_resources": "setuptools",
    "google.generativeai": "google-generativeai",
    # Vplay & co: the module declares py-tgcalls and imports
    # pytgcalls and/or ntgcalls (py-tgcalls' native dependency)
    # directly. A missing ntgcalls must install py-tgcalls, which
    # pulls the matching ntgcalls, not a bare latest ntgcalls
    # that may not match the installed pytgcalls.
    "pytgcalls": "py-tgcalls", "ntgcalls": "py-tgcalls",
}
_PIP_TRIED = set()
_PIP_FAIL_TTL = 3600
_DIST_CACHE = None


def _norm_dist(name):
    # PEP 503: speedtest-cli == speedtest_cli == Speedtest-CLI.
    return re.sub(r"[-_.]+", "-", str(name)).lower()


def _spec_name(spec):
    return re.split(r"[\[<>=!~ ;]", str(spec), 1)[0]


def _is_framework_package(spec):
    return _norm_dist(_spec_name(spec)) in _FRAMEWORK_PACKAGES


# Distribution -> import names it provides (known ones only).
# py-tgcalls provides both pytgcalls and ntgcalls: a module that
# declares py-tgcalls and imports ntgcalls directly is satisfied
# by either being importable, and unsatisfied when neither is,
# whatever the dist metadata or the positive cache claims.
_PIP_TO_IMPORTS = {}
for _imp, _pip in _IMPORT_TO_PIP.items():
    _PIP_TO_IMPORTS.setdefault(_norm_dist(_pip), []).append(_imp)
_PIP_TO_IMPORTS[_norm_dist("py-tgcalls")] = ["pytgcalls", "ntgcalls"]
_PIP_TO_IMPORTS[_norm_dist("Pillow")] = ["PIL"]

# Import name written in a requires header -> providing
# distribution. ntgcalls is excluded: it is a real distribution
# and a version pin on it is not a py-tgcalls pin (the
# missing-import map above still sends a bare `import ntgcalls`
# failure to py-tgcalls).
_IMPORT_NAME_TO_PIP = {
    imp.lower(): pip for imp, pip in _IMPORT_TO_PIP.items()
    if imp != "ntgcalls"}


def _canonical_spec(spec):
    """`# requires: pytgcalls` -> py-tgcalls (a bare pytgcalls pip
    install finds nothing and poisons the negative cache)."""
    spec = str(spec).strip()
    name = _spec_name(spec)
    pip = _IMPORT_NAME_TO_PIP.get(name.lower())
    if not pip or _norm_dist(pip) == _norm_dist(name):
        return spec
    return pip + spec[len(name):]


def _find_spec_safe(name):
    try:
        return importlib.util.find_spec(name) is not None
    except Exception:
        return False


def _parse_requirement_line(line):
    """One requires payload -> pip specs.

    Handles commas, `name >= 1.0`, `name>=1.0, <2`, extras, quotes
    and a trailing `; marker` (marker dropped, package kept).
    Flags / URLs / bare versions are dropped with a log line, never
    silently and never passed to pip (one junk token used to fail
    the whole batch and poison the negative cache).
    """
    _raw = re.sub(r"(?<!\S)#.*$", "", str(line))
    line, _marker = (_raw.split(";", 1) + [""])[:2]
    if _marker.strip():
        # Evaluate the common environment markers instead of
        # dropping them and installing unconditionally.
        _m = re.search(
            r"python_version\s*(<=|>=|==|!=|<|>)\s*['\"]([0-9.]+)['\"]",
            _marker)
        if _m:
            import sys as _sys
            _cur = tuple(_sys.version_info[:2])
            _want = tuple(int(x) for x in _m.group(2).split(".")[:2])
            _ok = {"<": _cur < _want, "<=": _cur <= _want,
                   ">": _cur > _want, ">=": _cur >= _want,
                   "==": _cur == _want, "!=": _cur != _want}[_m.group(1)]
            if not _ok:
                return []
    # Commas inside extras (requests[security,socks]) are not
    # spec separators.
    line = re.sub(r"\[[^\]]*\]",
                  lambda m: m.group(0).replace(",", "\x00"), line)
    specs = []
    _toks = re.split(r"[\s,]+", line.strip())
    _skip_next = False
    for tok in _toks:
        tok = tok.replace("\x00", ",")
        tok = tok.strip("\"'")
        if not tok:
            continue
        if _skip_next:
            _skip_next = False
            continue
        if tok in ("-r", "--requirement", "-c", "--constraint",
                   "--index-url", "--extra-index-url", "-i",
                   "--find-links", "-f", "--target", "-t"):
            _log("[deps] ignored unsafe requirement %r" % tok)
            _skip_next = True
            continue
        if tok == "@":
            # Direct reference pkg @ https://... : drop the whole
            # spec, never install the bare name instead.
            if specs:
                specs.pop()
            _skip_next = True
            continue
        if tok.startswith("-") or "://" in tok or tok.startswith(
                ("git+", "hg+", "svn+", "bzr+")):
            _log("[deps] ignored unsafe requirement %r" % tok)
            continue
        if re.fullmatch(r"[<>=!~]=?[^,;\s]*", tok) or \
                re.fullmatch(r"[0-9][0-9A-Za-z.!+*]*", tok):
            # Operator / version fragment of `name >= 1.0` or
            # `name>=1.0, <2`: glue it onto the previous spec.
            if not specs:
                _log("[deps] ignored stray requirement %r" % tok)
            elif re.fullmatch(r"[<>=!~]=?[^,;\s]*", tok) and \
                    re.search(r"[<>=!~]=?[^,;\s]+$", specs[-1]):
                specs[-1] += "," + tok  # name>=1.0, <2
            elif re.fullmatch(r"[0-9][0-9A-Za-z.!+*]*", tok) and \
                    not re.search(r"[<>=!~]$", specs[-1]):
                _log("[deps] ignored stray requirement %r" % tok)
            else:
                specs[-1] += tok
            continue
        if _PIP_SPEC_RE.match(tok):
            specs.append(tok)
        else:
            _log("[deps] ignored invalid requirement %r" % tok)
    return [s for s in specs if _PIP_SPEC_RE.match(s)]


def _parse_requires_text(text):
    """All requires/scope-pip comments + class dependencies lists.

    Comments come from tokenize (whole file, any position, strings
    containing '# requires:' do not count), like the original MCUB
    parse_requires; a broken file falls back to a line regex over
    the comments tokenize managed to yield plus the raw text.
    """
    packages = []
    # Candidate gating, exact same result: a requires/scope comment
    # token must contain the marker substring, and a dependencies
    # assignment must match the assignment shape, so tokenize/AST
    # over the whole file (the dominant Modules startup cost on
    # big modules: tokenize+AST+compile was three full parses per
    # restart) only runs when its result can be non-empty. The
    # tokenize pass still keeps '# requires:' inside strings from
    # counting whenever a candidate exists anywhere.
    _req_candidate = re.search(
        r"#\s*(?:requires:|scope:\s*pip)", text, re.I)
    _dep_candidate = re.search(
        r"\bdependencies\s*(?::[^=\n]+)?=\s*[\[(]", text)
    if not _req_candidate and not _dep_candidate:
        return []
    comments = []
    _tokenize_ok = True
    if _req_candidate:
        try:
            import tokenize
            for tok in tokenize.generate_tokens(
                    io.StringIO(text).readline):
                if tok.type == tokenize.COMMENT:
                    comments.append(tok.string)
        except Exception:
            _tokenize_ok = False
    if _tokenize_ok:
        for comment in comments:
            match = _REQUIRES_RE.match(comment.strip())
            if match:
                packages.extend(_parse_requirement_line(match.group(1)))
    else:
        for line in text.splitlines():
            match = re.match(
                r"^\s*#\s*(?:requires:|scope:\s*pip)\s*(.+?)\s*$",
                line, re.I)
            if match:
                packages.extend(_parse_requirement_line(match.group(1)))
    # dependencies = [...] via AST so strings/comments mentioning
    # it do not count; regex only for unparseable files.
    _deps_found = False
    if _dep_candidate:
        try:
            import ast as _ast
            for _node in _ast.walk(_ast.parse(text)):
                _targets = []
                if isinstance(_node, _ast.Assign):
                    _targets = list(_node.targets)
                elif isinstance(_node, _ast.AnnAssign):
                    _targets = [_node.target]
                if any(isinstance(t, _ast.Name) and t.id == "dependencies"
                       or isinstance(t, _ast.Attribute)
                       and t.attr == "dependencies" for t in _targets):
                    _val = _node.value
                    if isinstance(_val, (_ast.List, _ast.Tuple)):
                        for _elt in _val.elts:
                            if isinstance(_elt, _ast.Constant) \
                                    and isinstance(_elt.value, str):
                                _deps_found = True
                                packages.extend(
                                    _parse_requirement_line(_elt.value))
        except Exception:
            pass
    if not _deps_found and not _tokenize_ok:
        for match in re.finditer(
                r"\bdependencies\s*(?::[^=\n]+)?=\s*[\[(]([^\])]*)[\])]",
                text, re.S):
            for item in re.findall(r"['\"]([^'\"]+)['\"]", match.group(1)):
                packages.extend(_parse_requirement_line(item))
    seen = []
    keys = set()
    for pkg in packages:
        pkg = _canonical_spec(pkg)
        key = _norm_dist(_spec_name(pkg)) + pkg[len(_spec_name(pkg)):]
        if key not in keys:
            keys.add(key)
            seen.append(pkg)
    return seen


def _deps_cache_path():
    return os.path.join(
        os.path.dirname(os.path.abspath(_DB_PATH)), ".rcub_deps.json")


def _load_dist_cache():
    global _DIST_CACHE
    if _DIST_CACHE is None:
        try:
            with open(_deps_cache_path(), encoding="utf-8") as f:
                _DIST_CACHE = json.load(f)
            if not isinstance(_DIST_CACHE, dict):
                _DIST_CACHE = {}
        except Exception:
            _DIST_CACHE = {}
    return _DIST_CACHE


_DIST_CACHE_DEFER = 0
_DIST_CACHE_DIRTY = False


def _save_dist_cache():
    global _DIST_CACHE_DIRTY
    if _DIST_CACHE is None:
        return
    if _DIST_CACHE_DEFER:
        _DIST_CACHE_DIRTY = True
        return
    try:
        cache_path = _deps_cache_path()
        tmp = cache_path + ".tmp.%d" % os.getpid()
        with open(tmp, "w", encoding="utf-8") as f:
            json.dump(_DIST_CACHE, f)
        os.replace(tmp, cache_path)
        os.chmod(cache_path, 0o600)
    except Exception:
        pass


def _pip_failed_recently(spec):
    entry = _load_dist_cache().get(_norm_dist(_spec_name(spec)))
    if not isinstance(entry, dict):
        return False
    try:
        failed_at = float(entry.get("failed_at") or 0)
    except (TypeError, ValueError):
        return False
    return 0 <= time.time() - failed_at < _PIP_FAIL_TTL


def _pip_mark_failed(packages, error=""):
    cache = _load_dist_cache()
    for spec in packages:
        cache[_norm_dist(_spec_name(spec))] = {
            "failed_at": time.time(), "error": str(error)[-500:]}
    _save_dist_cache()


def _pip_mark_ok(packages):
    cache = _load_dist_cache()
    for spec in packages:
        cache[_norm_dist(_spec_name(spec))] = True
    _save_dist_cache()


def _version_tuple(text):
    parts = []
    for piece in re.split(r"[.!+]", str(text)):
        match = re.match(r"\d+", piece)
        parts.append(int(match.group(0)) if match else 0)
        if not match or piece != match.group(0):
            break
    return tuple(parts) or (0,)


def _spec_satisfied(spec, installed_version):
    """Minimal >=/<=/>/</==/!=/~= check without packaging."""
    match = re.search(r"([<>=!~]=?)([^,;\s]+(?:,[<>=!~]=?[^,;\s]+)*)$",
                      spec)
    if not match:
        return True
    have = _version_tuple(installed_version)
    for clause in re.finditer(r"([<>=!~]=?)([^,;\s]+)",
                              match.group(1) + match.group(2)):
        op, want = clause.group(1), _version_tuple(
            clause.group(2).rstrip(".*"))
        size = max(len(have), len(want))
        left = have + (0,) * (size - len(have))
        right = want + (0,) * (size - len(want))
        ok = {">=": left >= right, "<=": left <= right,
              ">": left > right, "<": left < right,
              "==": left == right, "!=": left != right,
              "~=": left >= right and left[:max(1, size - 1)]
              == right[:max(1, size - 1)]}.get(op, True)
        if not ok:
            return False
    return True


def _dist_installed(spec):
    # Positive-result cache on disk: importlib.metadata scans every
    # installed distribution; doing that per module per restart was
    # a startup tax. A versioned spec is always rechecked against
    # the installed version (a stale positive must not satisfy
    # `pkg>=99`).
    #
    # Installed-but-invisible is the Vplay failure: the cache (or
    # dist metadata in a venv/user site this interpreter did not
    # have on sys.path) said py-tgcalls was installed while
    # `import ntgcalls` raised ModuleNotFoundError, so pip never
    # ran and the module died on every restart. For distributions
    # whose import names are known, import visibility is the
    # ground truth both ways: importable without dist-info
    # (manual / --target install of ntgcalls) counts as installed,
    # metadata with nothing importable does not, and a stale
    # positive cache entry is dropped instead of trusted.
    spec = _canonical_spec(spec)
    name = _spec_name(spec)
    cache = _load_dist_cache()
    versioned = bool(re.search(r"[<>=!~]", spec))
    imports = _PIP_TO_IMPORTS.get(_norm_dist(name), [])
    if imports and not versioned:
        # ALL known imports, not any: py-tgcalls with pytgcalls
        # present but ntgcalls missing (Vplay) is not installed.
        if all(_find_spec_safe(imp) for imp in imports):
            if cache.get(_norm_dist(name)) is not True:
                cache[_norm_dist(name)] = True
                _save_dist_cache()
            return True
        if cache.get(_norm_dist(name)) is True:
            cache.pop(_norm_dist(name), None)
            _save_dist_cache()
        return False
    if cache.get(_norm_dist(name)) is True and not versioned:
        return True
    try:
        import importlib.metadata
        dist = importlib.metadata.distribution(name)
    except Exception:
        if cache.get(_norm_dist(name)) is True:
            cache.pop(_norm_dist(name), None)
            _save_dist_cache()
        return False
    if versioned and not _spec_satisfied(spec, dist.version):
        return False
    if imports and not all(_find_spec_safe(imp) for imp in imports):
        # Metadata present, import invisible: partial install or
        # installed for another interpreter. Not installed here;
        # pip (force-reinstall after a no-op success) heals it.
        if cache.get(_norm_dist(name)) is True:
            cache.pop(_norm_dist(name), None)
            _save_dist_cache()
        return False
    if cache.get(_norm_dist(name)) is not True:
        cache[_norm_dist(name)] = True
        _save_dist_cache()
    return True


def _pip_strategies():
    """argv prefixes, first success wins (original MCUB order).

    Outside a venv --break-system-packages goes first: on
    externally-managed Python (Alpine/NoWeight, Debian, PEP 668)
    it is the only variant that works, elsewhere it is harmless.
    Then plain, then --user for read-only site-packages. Inside a
    venv both flags are invalid, so plain only.
    """
    base = [sys.executable, "-m", "pip", "install", "--quiet",
            "--disable-pip-version-check", "--no-warn-script-location"]
    if sys.prefix != getattr(sys, "base_prefix", sys.prefix):
        return [base]
    return [base + ["--break-system-packages"], base,
            base + ["--user"]]


def _pip_run(packages, extra=()):
    """One batch through every strategy. Returns (ok, last_output)."""
    import shutil
    import subprocess
    output = ""
    strategies = _pip_strategies()
    for index, argv in enumerate(strategies):
        try:
            proc = subprocess.run(
                argv + list(extra) + packages,
                capture_output=True, text=True, timeout=600)
        except Exception as e:
            output = str(e)
            continue
        output = (proc.stderr or "") + (proc.stdout or "")
        if proc.returncode == 0:
            return True, output
        if "No module named pip" in output:
            # ensurepip-less Python: fall back to a pip binary,
            # but only one for this interpreter. A pip3 belonging
            # to another python (Termux vs Alpine, venv vs system)
            # installs where this sidecar cannot see it; success
            # then got cached and the import stayed missing.
            for binary in ("pip3", "pip"):
                path = shutil.which(binary)
                if not path:
                    continue
                try:
                    ver = subprocess.run(
                        [path, "--version"], capture_output=True,
                        text=True, timeout=30)
                    match = re.search(r"\(python (\d+)\.(\d+)",
                                      ver.stdout or "")
                    if not match or (int(match.group(1)),
                                     int(match.group(2))) \
                            != sys.version_info[:2]:
                        _log("[deps] ignoring %s: not pip for "
                             "python %d.%d (%s)"
                             % (path, sys.version_info[0],
                                sys.version_info[1],
                                (ver.stdout or "").strip()))
                        continue
                    proc = subprocess.run(
                        [path, "install", "--quiet",
                         "--disable-pip-version-check",
                         "--no-warn-script-location",
                         "--break-system-packages"]
                        + list(extra) + packages,
                        capture_output=True, text=True, timeout=600)
                except Exception as e:
                    output = str(e)
                    continue
                output = (proc.stderr or "") + (proc.stdout or "")
                if proc.returncode == 0:
                    return True, output
            break
        if re.search(r"No matching distribution|Could not find a "
                     r"version|Invalid requirement|ERROR: Invalid",
                     output):
            break  # another strategy cannot fix a missing package
    return False, output


def _pip_verify(packages):
    """Specs this interpreter can actually use after a pip run:
    known import names importable, or metadata present, or the
    derived import name findable (stub/manual installs)."""
    _refresh_sys_path()
    importlib.invalidate_caches()
    verified = []
    for pkg in packages:
        if _dist_installed(pkg) or _find_spec_safe(
                _spec_name(pkg).replace("-", "_")):
            verified.append(pkg)
    return verified


def _pip_install(packages, force=False):
    """Install pip specs; framework names never reach pip.

    force (missing-import retry): exec just proved the import is
    missing, so an earlier "install" in this load that landed
    somewhere invisible must not block one more attempt.
    """
    wanted = []
    for pkg in packages or []:
        pkg = _canonical_spec(str(pkg).strip())
        if not pkg:
            continue
        if _is_framework_package(pkg):
            _log("[deps] %s is a framework provided by RCUB compat, "
                 "not a pip package; skipped" % _spec_name(pkg))
            continue
        if not _PIP_SPEC_RE.match(pkg):
            _log("[deps] ignored invalid requirement %r" % pkg)
            continue
        if pkg not in wanted:
            wanted.append(pkg)
    if not wanted:
        return False
    if os.environ.get("RCUB_NO_PIP"):
        _log("[deps] pip disabled (RCUB_NO_PIP), not installing %s"
             % " ".join(wanted))
        return False
    todo = []
    for pkg in wanted:
        if pkg in _PIP_TRIED and not force:
            _log("[deps] pip %s already tried in this load, skipped"
                 % pkg)
        elif _pip_failed_recently(pkg):
            # Even on force: exec proved the import missing, but a
            # pip run that failed minutes ago will fail again and
            # costs seconds on EVERY restart (Vplay/ntgcalls made
            # Modules 5.8 s). A manual install needs no pip at
            # all -- import visibility is checked before this.
            _log("[deps] pip %s skipped: install failed recently "
                 "(retry in <=%d min; reset: delete .rcub_deps.json)"
                 % (pkg, _PIP_FAIL_TTL // 60))
        else:
            todo.append(pkg)
    if not todo:
        return False
    _PIP_TRIED.update(todo)
    _log("pip install %s" % " ".join(todo))
    ok, output = _pip_run(todo)
    if ok:
        verified = _pip_verify(todo)
        if len(verified) < len(todo):
            # pip claims success but this interpreter cannot
            # import it: metadata satisfied pip while the package
            # files are missing/partial (or landed for another
            # python). One force-reinstall through this
            # interpreter's pip, then verify again. Never cache
            # an invisible install as ok: that cache entry is
            # what kept ntgcalls "installed" and missing forever.
            _log("[deps] pip ok but %s not importable by %s; "
                 "force-reinstalling"
                 % (", ".join(p for p in todo
                              if p not in verified),
                    sys.executable))
            ok, output = _pip_run(todo, ("--force-reinstall",))
            if ok:
                verified = _pip_verify(todo)
        if verified:
            _pip_mark_ok(verified)
        if len(verified) == len(todo):
            return True
        _log("[deps] pip installed %s but still not importable "
             "by %s (python %d.%d); not marking installed. "
             "Install into this python or its venv/user site."
             % (" ".join(todo), sys.executable,
                sys.version_info[0], sys.version_info[1]))
        return bool(verified)
    _log("pip install %s failed:\n%s"
         % (" ".join(todo), output[-2000:]))
    if len(todo) == 1:
        bare = _spec_name(todo[0])
        if bare != todo[0]:
            _log("[deps] %s failed, retrying unpinned %s"
                 % (todo[0], bare))
            ok, output = _pip_run([bare])
            if ok and _pip_verify([bare]):
                _pip_mark_ok([bare])
                return True
        _pip_mark_failed(todo, output)
        return False
    # One bad package must not poison the batch: retry singly and
    # negative-cache only the ones that really fail.
    installed_any = False
    for pkg in todo:
        ok, output = _pip_run([pkg])
        if ok and _pip_verify([pkg]):
            installed_any = True
            _pip_mark_ok([pkg])
            continue
        # A version pin with no wheel for this interpreter
        # (py-tgcalls==3.0.0 on Termux python3.14/aarch64) must
        # not kill the module when an unpinned install works:
        # retry the bare distribution once before giving up.
        bare = _spec_name(pkg)
        if bare != pkg:
            _log("[deps] %s failed/unusable, retrying unpinned %s"
                 % (pkg, bare))
            ok, output = _pip_run([bare])
            if ok and _pip_verify([bare]):
                installed_any = True
                _pip_mark_ok([bare])
                continue
        if ok:
            _log("[deps] pip installed %s but it is not "
                 "importable by %s; not marking installed"
                 % (pkg, sys.executable))
        else:
            _log("pip install %s failed:\n%s" % (pkg, output[-2000:]))
            _pip_mark_failed([pkg], output)
    if installed_any:
        importlib.invalidate_caches()
    return installed_any


_FRAMEWORK_CACHE = {}


def _scan_cache_path():
    return os.path.join(
        os.path.dirname(os.path.abspath(_DB_PATH)),
        ".rcub_scan_cache.json")


def _scan_module_deps(paths, prune=False):
    # Deps+framework scan, cached on disk by (mtime_ns, size):
    # tokenize+AST over every module file on every restart was
    # the single biggest slice of Modules time (a 1.3 MB module
    # alone cost over a second of scan on a phone). Unchanged
    # files are never re-read or re-parsed; a reinstall changes
    # mtime/size and rescans exactly that file. The same read
    # fills the framework cache, so _detect_framework does not
    # re-read 64 KB per instance either.
    cache = {}
    try:
        with open(_scan_cache_path(), encoding="utf-8") as f:
            raw_cache = json.load(f)
        if isinstance(raw_cache, dict) \
                and raw_cache.get("v") == 1 \
                and isinstance(raw_cache.get("files"), dict):
            cache = raw_cache["files"]
    except Exception:
        cache = {}
    result = {}
    dirty = False
    seen = set()
    for path in paths:
        key = os.path.abspath(path)
        seen.add(key)
        try:
            stat = os.stat(path)
            stamp = [stat.st_mtime_ns, stat.st_size]
        except Exception:
            result[path] = []
            continue
        entry = cache.get(key)
        if isinstance(entry, list) and len(entry) == 4 \
                and entry[0] == stamp[0] and entry[1] == stamp[1] \
                and isinstance(entry[2], list) \
                and isinstance(entry[3], str):
            _FRAMEWORK_CACHE[path] = entry[3]
            result[path] = list(entry[2])
            continue
        try:
            with open(path, "rb") as f:
                raw = f.read(2 * 1024 * 1024)
        except Exception:
            result[path] = []
            continue
        text = raw.decode("utf-8", "replace")
        framework = _detect_framework_src(text[:65536])
        packages = _parse_requires_text(text)
        _FRAMEWORK_CACHE[path] = framework
        result[path] = packages
        cache[key] = [stamp[0], stamp[1], packages, framework]
        dirty = True
    if prune:
        stale = [k for k in cache if k not in seen]
        for k in stale:
            del cache[k]
        dirty = dirty or bool(stale)
    if dirty:
        try:
            cache_path = _scan_cache_path()
            tmp = cache_path + ".tmp.%d" % os.getpid()
            with open(tmp, "w", encoding="utf-8") as f:
                json.dump({"v": 1, "files": cache}, f)
            os.replace(tmp, cache_path)
            os.chmod(cache_path, 0o600)
        except Exception:
            pass
    return result


def _module_dep_packages(path):
    return _scan_module_deps([path]).get(path, [])


_CODE_CACHE_USED = set()


def _code_cache_dir():
    return os.path.join(
        os.path.dirname(os.path.abspath(_DB_PATH)), ".rcub_pycache")


def _compile_module_cached(src, path):
    # Marshal cache keyed by sha256(path + source): compiling
    # every module from bytes on every restart was the second
    # big slice of Modules time. The hash makes a stale entry
    # impossible (any edit is a different key), unlike mtime+size
    # pyc validation, which executed the previous generation of
    # a same-size reinstall. Small files compile faster than
    # the cache IO, so they skip it.
    if len(src) < 16384:
        return compile(src, path, "exec", dont_inherit=True)
    import hashlib
    import marshal
    key = hashlib.sha256(
        path.encode("utf-8", "replace") + b"\0" + src).hexdigest()
    cache_path = os.path.join(
        _code_cache_dir(),
        "%d%d-%s.marshal" % (sys.version_info[0],
                             sys.version_info[1], key))
    _CODE_CACHE_USED.add(cache_path)
    try:
        with open(cache_path, "rb") as f:
            code = marshal.loads(f.read())
        if isinstance(code, types.CodeType):
            return code
    except Exception:
        pass
    code = compile(src, path, "exec", dont_inherit=True)
    try:
        os.makedirs(_code_cache_dir(), exist_ok=True)
        tmp = cache_path + ".tmp.%d" % os.getpid()
        with open(tmp, "wb") as f:
            f.write(marshal.dumps(code))
        os.replace(tmp, cache_path)
        os.chmod(cache_path, 0o600)
    except Exception:
        pass
    return code


def _prune_code_cache():
    # Entries this load did not use belong to removed/updated
    # modules; drop them so the cache stays one generation deep.
    try:
        for name in os.listdir(_code_cache_dir()):
            full = os.path.join(_code_cache_dir(), name)
            if name.endswith(".marshal") \
                    and full not in _CODE_CACHE_USED:
                try:
                    os.remove(full)
                except Exception:
                    pass
    except Exception:
        pass


def _install_packages(packages):
    """Install declared deps; returns specs still not installed."""
    global _DIST_CACHE_DEFER, _DIST_CACHE_DIRTY
    _refresh_sys_path()
    # One dist-cache write for the whole batch: _dist_installed
    # used to rewrite .rcub_deps.json per package per module.
    _DIST_CACHE_DEFER += 1
    try:
        missing = []
        seen = set()
        for pkg in packages or []:
            pkg = _canonical_spec(pkg)
            if pkg in seen:
                continue
            seen.add(pkg)
            if _is_framework_package(pkg):
                _log("[deps] %s is a framework provided by RCUB compat, "
                     "not a pip package; skipped" % _spec_name(pkg))
            elif not _dist_installed(pkg):
                missing.append(pkg)
        if missing:
            _pip_install(missing)
        return [pkg for pkg in missing if not _dist_installed(pkg)]
    finally:
        _DIST_CACHE_DEFER -= 1
        if not _DIST_CACHE_DEFER and _DIST_CACHE_DIRTY:
            _DIST_CACHE_DIRTY = False
            _save_dist_cache()


def _install_module_deps(path):
    return _install_packages(_module_dep_packages(path))


def _install_for_missing_import(error):
    full = str(getattr(error, "name", "") or "")
    if not full:
        return False
    parts = full.split(".")
    if parts[0] in sys.stdlib_module_names:
        return False
    if _is_framework_package(parts[0]) or parts[0] in (
            "telethon", "herokutl", "hikkatl", "elystl",
            "ataraxiatl", "pixelazertl",
            # Dragon compat owns top-level pyrogram.* and utils.*
            # (utils.misc/scripts/db): an unknown submodule is an
            # honest ImportError, never a pip install of the real
            # pyrogram/utils packages.
            "pyrogram", "utils"):
        return False
    # Installed but invisible beats pip: ntgcalls sitting in a
    # venv/user site this interpreter did not have on sys.path
    # (filled after startup, PYTHONNOUSERSITE, ...) only needs
    # the path refresh, not a reinstall.
    _refresh_sys_path()
    importlib.invalidate_caches()
    if _find_spec_safe(full):
        _log("[deps] %s found after sys.path refresh, no pip "
             "needed" % full)
        return True
    # Dotted map first (google.generativeai), then shorter
    # prefixes. ntgcalls/pytgcalls -> py-tgcalls (see map).
    # force: the deps phase may already have "installed" it into
    # an invisible place in this same load.
    if parts[0] == "ntgcalls":
        # Direct ntgcalls first: it is a real distribution and
        # `pip install ntgcalls` is what works on Termux, while
        # py-tgcalls may pin an ntgcalls with no wheel here.
        return _pip_install(["ntgcalls"], force=True) or \
            _pip_install(["py-tgcalls"], force=True)
    for size in range(len(parts), 0, -1):
        candidate = ".".join(parts[:size])
        if candidate in _IMPORT_TO_PIP:
            return _pip_install([_IMPORT_TO_PIP[candidate]],
                                force=True)
    return _pip_install([parts[0]], force=True)



def _hotaru_registry_nonempty():
    # Installed .hmod registry lives in the db; with none
    # installed, exec'ing the 128 KB loader + lifecycle on every
    # restart is pure tax. Unknown/corrupt registry loads the
    # compat as before: never lose installed modules to a guess.
    try:
        raw = _DB.get("Hotaru", "registry")
        if not raw:
            return False
        data = json.loads(raw) if isinstance(raw, str) else raw
        return bool(data)
    except Exception:
        return True


async def _load_hotaru_compat(errors):
    """Register Hotaru compat inside the loader (.hmod/.hkernel/.hbk
    handling for .im, unload via .um; no exposed Hotaru commands).
    Not a user module: no file
    in modules_loaded, not in the modules list. Registered after user
    modules, so a user command of the same name still wins in the
    registry; .im package install bypasses the registry entirely."""
    path = os.path.join(_compat_dir(), "hotaru", "loader.py")
    if not os.path.isfile(path):
        return
    try:
        await asyncio.to_thread(_install_module_deps, path)
        _STATE.pending_registrations = []
        _STATE.current_module = "Hotaru"
        spec = importlib.util.spec_from_file_location(
            "rcub_hotaru_compat", path)
        module = importlib.util.module_from_spec(spec)
        sys.modules["rcub_hotaru_compat"] = module
        spec.loader.exec_module(module)
        module._rcub_install_packages = _install_packages
        instance = module.Hotaru()
        if not getattr(instance, "_rcub_setup", False):
            _BaseModule.__init__(instance)
        instance._rcub_compat = True
        instance._me_id = _STATE.owner_id
        instance._bind_config()
        _STATE.instances.append(instance)
        _STATE.hotaru_compat = instance
        before = set(_STATE.commands)
        _STATE.registering_compat = True
        try:
            _register_instance(instance)
        finally:
            _STATE.registering_compat = False
        # No exposed Hotaru commands: install is .im, unload is
        # .um, list is .man. Control handlers stay reachable only
        # through the internal hotaru_compat request from Rust.
        for _ctl in ("hotaru", "ht", "ld", "hmods", "hkernel",
                     "hbackup", "hdash", "botfather", "hupdate",
                     "hcatalog"):
            _e = _STATE.commands.get(_ctl)
            if _e is not None and _e.get("module") == instance.name:
                del _STATE.commands[_ctl]
            if _STATE.aliases.get(_ctl) in ("hotaru", "ld", "hmods"):
                _STATE.aliases.pop(_ctl, None)
        for cmd, entry in _STATE.commands.items():
            if cmd not in before:
                entry["compat"] = True
        for registry in (_STATE.bot_commands, _STATE.guest_commands):
            for entry in registry.values():
                if entry.get("module") == instance.name:
                    entry["compat"] = True
        await _run_lifecycle(instance, "Hotaru", errors)
        # register.command() calls made from Hotaru lifecycle hooks.
        _STATE.registering_compat = True
        try:
            _apply_pending("Hotaru")
        finally:
            _STATE.registering_compat = False
        # Installed .hmod modules are user modules: register their
        # commands in the main registry (man/cfg/py-first dispatch),
        # not only via the compat watcher.
        for module_id, entry in list(
                getattr(instance, "_modules", {}).items()):
            if not entry.get("enabled"):
                continue
            manifest = entry.get("manifest") or {}
            display = str(manifest.get("name") or module_id)
            try:
                cfg_values = await instance._module_config(module_id)
                if cfg_values:
                    _DB.set_config(display, cfg_values)
            except Exception:
                pass
            for cmd in manifest.get("commands") or []:
                def _make_handler(mid=module_id, c=str(cmd).lower()):
                    async def _handler(event, _mid=mid, _cmd=c):
                        args = (event.args or "").split()
                        await instance._dispatch(event, _mid, _cmd, args)
                    return _handler
                aliases = [a for a, t in
                           (manifest.get("aliases") or {}).items()
                           if str(t).lower() == str(cmd).lower()]
                _d_ru, _d_en, _cmd_docs = _hotaru_lexicon_docs(manifest)
                _c_ru, _c_en = _cmd_docs.get(str(cmd).lower(), ["", ""])
                _register_command(
                    str(cmd), _make_handler(), display,
                    {"alias": aliases,
                     "doc": _c_en or _c_ru,
                     "doc_ru": _c_ru, "doc_en": _c_en},
                    replace_compat_only=True, stem=display)
            # Hotaru manifest bot_commands/guest_commands: same
            # handler closure, bot/guest channel registries.
            for _channel, _key in (("bot", "bot_commands"),
                                   ("guest", "guest_commands")):
                for cmd in manifest.get(_key) or []:
                    def _make_handler(mid=module_id, c=str(cmd).lower()):
                        async def _handler(event, _mid=mid, _cmd=c):
                            args = (event.args or "").split()
                            await instance._dispatch(event, _mid, _cmd, args)
                        return _handler
                    _d_ru, _d_en, _cmd_docs = \
                        _hotaru_lexicon_docs(manifest)
                    _c_ru, _c_en = _cmd_docs.get(
                        str(cmd).lower(), ["", ""])
                    _register_command(
                        str(cmd), _make_handler(), display,
                        {"doc": _c_en or _c_ru,
                         "doc_ru": _c_ru, "doc_en": _c_en},
                        replace_compat_only=True, stem=display,
                        channel=_channel)
        def _sync_hotaru_module(manifest, enabled):
            display = str(manifest.get("name") or manifest.get("id") or "")
            module_id = str(manifest.get("id") or "")
            for registry in (_STATE.commands, _STATE.bot_commands,
                             _STATE.guest_commands):
                for name in [n for n, e in registry.items()
                             if e.get("module") == display
                             and e.get("stem") == display]:
                    del registry[name]
            for alias in [a for a, target in _STATE.aliases.items()
                          if target in (manifest.get("commands") or [])]:
                _STATE.aliases.pop(alias, None)
            names = [str((e.get("manifest") or {}).get("name") or mid)
                     for mid, e in getattr(instance, "_modules", {}).items()
                     if e.get("enabled")]
            instance._rcub_user_module_names = names
            if not enabled:
                return
            for cmd in manifest.get("commands") or []:
                def _make_handler(mid=module_id, c=str(cmd).lower()):
                    async def _handler(event, _mid=mid, _cmd=c):
                        args = (event.args or "").split()
                        await instance._dispatch(event, _mid, _cmd, args)
                    return _handler
                aliases = [a for a, tg in
                           (manifest.get("aliases") or {}).items()
                           if str(tg).lower() == str(cmd).lower()]
                _d_ru, _d_en, _cmd_docs = _hotaru_lexicon_docs(manifest)
                _c_ru, _c_en = _cmd_docs.get(str(cmd).lower(), ["", ""])
                _register_command(
                    str(cmd), _make_handler(), display,
                    {"alias": aliases, "doc": _c_en or _c_ru,
                     "doc_ru": _c_ru, "doc_en": _c_en},
                    replace_compat_only=True, stem=display)
            for _channel, _key in (("bot", "bot_commands"),
                                   ("guest", "guest_commands"),
                                   ("inline", "inline_commands")):
                for cmd in manifest.get(_key) or []:
                    def _make_handler(mid=module_id, c=str(cmd).lower()):
                        async def _handler(event, _mid=mid, _cmd=c):
                            args = (event.args or "").split()
                            await instance._dispatch(event, _mid, _cmd, args)
                        return _handler
                    _register_command(
                        str(cmd), _make_handler(), display, {},
                        replace_compat_only=True, stem=display,
                        channel=_channel)
        instance._rcub_sync_hotaru_module = _sync_hotaru_module
        instance._rcub_user_module_names = [
            str((e.get("manifest") or {}).get("name") or mid)
            for mid, e in getattr(instance, "_modules", {}).items()
            if e.get("enabled")]
    except Exception as e:
        errors.append("hotaru_compat: %s: %s" % (type(e).__name__, e))
        _log("hotaru compat load failed:\n%s" % traceback.format_exc())
    finally:
        _STATE.current_module = None


async def _handle_hotaru_compat(req):
    instance = _STATE.hotaru_compat
    if instance is None:
        # Deferred at startup (no installed .hmod modules): the
        # first .im/.um touching Hotaru loads the compat now and
        # registers its commands; Rust refreshes meta after .im.
        await _load_hotaru_compat([])
        instance = _STATE.hotaru_compat
    if instance is None:
        return _empty_result(found=False)
    name = _normalize_command_name(req.get("name") or "")
    handler = None
    for attr_name in dir(instance):
        func = getattr(type(instance), attr_name, None)
        for pattern, _meta in getattr(func, "_mcub_commands", []):
            if _normalize_command_name(pattern) == name:
                handler = getattr(instance, attr_name)
                break
        if handler is not None:
            break
    if handler is None:
        return _empty_result(found=False)
    _learn_owner(req)
    args = req.get("args") or ""
    text = req.get("text") or (_PREFIX + name)
    collector = Collector()
    event = Event(text=text, args=args,
                  chat_id=int(req.get("chat_id") or 0),
                  sender_id=int(req.get("sender_id") or 0),
                  outgoing=bool(req.get("outgoing", True)),
                  collector=collector, name=name,
                  message_id=int(req.get("message_id") or 0), extra=req)
    await _invoke(handler, event, collector, "Hotaru",
                  report_error=True)
    return collector.result()


def _detect_framework(path):
    """Framework of a user module by its imports (man type line):
    dragon/hotaru/ataraxia/elys/pixelazer/heroku/hikka, else mcub.
    Dragon (pyrogram / utils.misc) is checked before hikka: a
    Dragon module that also mentions loader/utils is still Dragon."""
    cached = _FRAMEWORK_CACHE.get(path)
    if cached:
        return cached
    try:
        with open(path, encoding="utf-8", errors="replace") as _f:
            src = _f.read(65536)
    except Exception:
        return "mcub"
    return _detect_framework_src(src)


def _detect_framework_src(src):
    if "heroku_min" in src[:4096]:
        return "heroku"
    if "pixelazer_min" in src[:4096]:
        return "pixelazer"
    if re.search(r"(?m)^\s*(?:from|import)\s+core\.tetko\b", src) \
            or re.search(r"(?m)^\s*(?:from|import)\s+tetko\b", src):
        return "tetko"
    if re.search(r"(?m)^\s*(?:from|import)\s+pyrogram\b", src) \
            or re.search(
                r"(?m)^\s*from\s+utils\.(?:misc|scripts|db)\b", src) \
            or re.search(
                r"(?m)^\s*from\s+utils\s+import\s+.*"
                r"\b(?:misc|scripts|db)\b", src):
        return "dragon"
    # Telethon-fork imports name the framework even with the
    # relative Hikka form (XCdn: ataraxiatl + from .. import loader
    # is Ataraxia, not Hikka).
    for tl, fw in (("ataraxiatl", "ataraxia"), ("elystl", "elys"),
                   ("hikkatl", "hikka"), ("herokutl", "heroku"),
                   ("pixelazertl", "pixelazer")):
        if re.search(r"(?m)^\s*(?:from|import)\s+" + tl + r"\b", src):
            return fw
    for fw in ("hotaru", "ataraxia", "elys", "pixelazer",
               "heroku", "hikka"):
        if re.search(r"(?m)^\s*(?:from|import)\s+" + fw + r"\b", src) \
                or re.search(r"(?m)^\s*from\s+\.\.+\s+import\s+.*\b"
                             + fw + r"\b", src):
            return fw
    if "HOTARU" in src[:4096]:
        return "hotaru"
    if re.search(r"(?m)^\s*from\s+\.\.+\s+import\s+.*"
                 r"\b(loader|utils)\b", src):
        return "hikka"
    return "mcub"


def _hotaru_lexicon_docs(manifest):
    """(module_desc_ru, module_desc_en, {cmd: (ru, en)}) from the
    manifest lexicon (SamFiles: description only in lexicon)."""
    lex = manifest.get("lexicon") or {}
    def _loc(lang):
        table = lex.get(lang) if isinstance(lex, dict) else None
        return table if isinstance(table, dict) else {}
    ru, en = _loc("ru"), _loc("en")
    desc_ru = str(ru.get("description") or manifest.get("description") or "")
    desc_en = str(en.get("description") or manifest.get("description") or "")
    cmds = {}
    for lang, table in (("ru", ru), ("en", en)):
        for cmd, spec in (table.get("commands") or {}).items():
            text = spec.get("description") if isinstance(spec, dict) else spec
            slot = cmds.setdefault(str(cmd).lower(), ["", ""])
            slot[0 if lang == "ru" else 1] = str(text or "")
    return desc_ru, desc_en, cmds


def _meta_payload(commands, event_types, errors):
    command_meta = []
    for entry in (list(_STATE.commands.values())
                  + list(_STATE.bot_commands.values())
                  + list(_STATE.guest_commands.values())):
        meta = dict(entry.get("meta") or {})
        doc = meta.get("doc")
        if isinstance(doc, dict):
            for _k, _v in doc.items():
                meta.setdefault("doc_" + str(_k), _v)
            doc = doc.get("en") or doc.get("ru") or ""
        aliases = meta.get("alias") or meta.get("aliases") or []
        if isinstance(aliases, (str, int, float)):
            aliases = [aliases]
        elif not isinstance(aliases, (list, tuple, set)):
            aliases = [aliases]
        if entry.get("compat"):
            continue
        command_meta.append({
            "name": entry["name"],
            "module": entry["module"],
            "channel": entry.get("channel") or "command",
            "stem": entry.get("stem") or entry["module"],
            "doc": doc or "",
            "doc_ru": meta.get("doc_ru") or "",
            "doc_en": meta.get("doc_en") or "",
            "alias": [str(a) for a in aliases]})
    for _name, _entry in _STATE.inline_handlers.items():
        command_meta.append({
            "name": _name, "module": _entry.get("module") or "",
            "stem": _entry.get("stem") or _entry.get("module") or "",
            "channel": "inline", "doc": "", "doc_ru": "",
            "doc_en": "", "alias": []})
    for _entry in _STATE.regex_commands:
        command_meta.append({
            "name": _entry.get("name") or "",
            "module": _entry.get("module") or "",
            "stem": _entry.get("stem") or _entry.get("module") or "",
            "channel": "command", "doc": "", "doc_ru": "",
            "doc_en": "", "alias": []})
    module_meta = []
    for _i in _STATE.instances:
        if getattr(_i, "_rcub_compat", False):
            continue
        _desc = getattr(_i, "description", "") or ""
        if isinstance(_desc, dict):
            _desc = _desc.get("ru") or _desc.get("en") or ""
        _ver = getattr(_i, "version", "") or ""
        if isinstance(_ver, (list, tuple)):
            _ver = ".".join(str(x) for x in _ver)
        _author = str(getattr(_i, "author", "") or "")
        _banner = str(getattr(_i, "banner", "") or
                      getattr(_i, "banner_url", "") or "")
        if _author in ("", "unknown") or not _ver or not _banner:
            try:
                _src = open(os.path.join(
                    _MODULES_DIR,
                    (getattr(_i, "_rcub_stem", "") or _i.name) + ".py"),
                    encoding="utf-8", errors="ignore").read(8192)
                for _line in _src.splitlines():
                    _m = re.match(
                        r"#\s*meta\s+(developer|author|version|banner|pic)"
                        r"\s*:\s*(.+)$", _line.strip(), re.I)
                    if not _m:
                        continue
                    _k, _v = _m.group(1).lower(), _m.group(2).strip()
                    if _k in ("developer", "author") and \
                            _author in ("", "unknown"):
                        _author = _v
                    elif _k == "version" and not _ver:
                        _ver = _v
                    elif _k in ("banner", "pic") and not _banner:
                        _banner = _v
            except Exception:
                pass
        if _author in ("", "unknown"):
            _strings = getattr(type(_i), "strings", None)
            if isinstance(_strings, dict):
                _author = str(_strings.get("author") or _author)
        if not _desc:
            for _tbl_name in ("strings_ru", "strings", "strings_en"):
                _tbl = getattr(type(_i), _tbl_name, None)
                if isinstance(_tbl, dict) and _tbl.get("_cls_doc"):
                    _desc = str(_tbl["_cls_doc"]); break
        if not _desc:
            _desc = str(getattr(type(_i), "__doc__", "") or "").strip()
        module_meta.append({
            "name": _i.name,
            "stem": getattr(_i, "_rcub_stem", "") or _i.name,
            "author": _author,
            "version": str(_ver),
            "description": str(_desc),
            "banner": _banner,
            "framework": str(getattr(_i, "_rcub_framework", "")
                             or "mcub"),
            "style": ("library" if isinstance(_i, Library) else
                      "class" if isinstance(_i, ModuleBase) else
                      str(getattr(_i, "_rcub_style", "") or ""))})
    for _stem, _style in list(getattr(
            _STATE, "functional_styles", {}).items()):
        if not any(m["stem"].lower() == _stem.lower()
                   for m in module_meta):
            module_meta.append({
                "name": _stem, "stem": _stem, "author": "",
                "version": "", "description": "", "banner": "",
                "framework": "mcub", "style": _style})
    _hotaru = getattr(_STATE, "hotaru_compat", None)
    for _mid, _entry in list(
            getattr(_hotaru, "_modules", {}).items() if _hotaru else []):
        if not _entry.get("enabled"):
            continue
        _manifest = _entry.get("manifest") or {}
        _d_ru, _d_en, _ = _hotaru_lexicon_docs(_manifest)
        module_meta.append({
            "name": str(_manifest.get("name") or _mid),
            "stem": str(_manifest.get("name") or _mid),
            "author": str(_manifest.get("developer") or ""),
            "version": str(_manifest.get("version") or ""),
            "description": _d_ru or _d_en,
            "banner": str(_manifest.get("banner") or ""),
            "framework": "hotaru"})
    return {"type": "ready", "commands": commands,
            "command_meta": command_meta,
            "module_meta": module_meta,
            "modules": [i.name for i in _STATE.instances
                        if not getattr(i, "_rcub_compat", False)]
                       + list(getattr(_STATE.hotaru_compat,
                                      "_rcub_user_module_names", [])
                              or []),
            "events": event_types,
            "watchers": len(_STATE.watchers),
            "event_handlers": len(_STATE.event_handlers),
            "conflicts": list(_STATE.registration_conflicts),
            "errors": errors}



async def _load_all():
    _PIP_TRIED.clear()
    _CODE_CACHE_USED.clear()
    for task in _STATE.loop_tasks:
        task.cancel()
    _STATE.loop_tasks = []
    for instance in _STATE.instances:
        try:
            await _maybe_await(instance.on_unload())
        except Exception:
            pass
    _STATE.instances = []
    _STATE.suspended = []
    _STATE.commands = {}
    _STATE.bot_commands = {}
    _STATE.guest_commands = {}
    _STATE.aliases = {}
    _STATE.bot_aliases = {}
    _STATE.guest_aliases = {}
    _STATE.hotaru_compat = None
    _STATE.regex_commands = []
    _STATE.watchers = []
    _STATE.event_handlers = []
    _STATE.inline_handlers = {}
    _STATE.callbacks = {}
    _STATE.callback_handlers = []
    _STATE.bot_update_handlers = []
    _STATE.inline_temps = {}
    _STATE.pending_actions = []
    _STATE.registration_conflicts = []
    _STATE.registering_compat = False
    # Dragon compat: modules_help/pending handlers are rebuilt by
    # re-exec below; stale entries of removed modules must go.
    _dragon_reset_hook = globals().get("_dragon_reset")
    if _dragon_reset_hook is not None:
        _dragon_reset_hook()
    errors = []
    _DB.begin_defer()
    global _CALLBACK_DEFER
    _CALLBACK_DEFER += 1
    try:
        # Oldest first, newest last: with last-registration-wins a
        # module just installed via .im wins a duplicate command over
        # an older module, whatever their file names are. scandir
        # gives mtime from the directory entry: one stat per file,
        # not isfile+stat.
        entries = []
        with os.scandir(_MODULES_DIR) as scan:
            for entry in scan:
                try:
                    mtime = entry.stat().st_mtime_ns \
                        if entry.is_file() else 0
                except Exception:
                    mtime = 0
                entries.append((mtime, entry.name))
        files = [name for _mtime, name in sorted(entries)]
    except Exception as e:
        _CALLBACK_DEFER -= 1
        _flush_callbacks()
        _DB.flush_deferred()
        return {"type": "ready", "commands": [], "modules": [],
                "errors": ["%s: %s" % (_MODULES_DIR, e)]}
    dep_paths = [
        os.path.join(_MODULES_DIR, filename) for filename in files
        if filename.lower().endswith(".py")
        and not filename.startswith((".", "_"))
        and filename.lower() != "hotarumcub.py"]
    _deps_t0 = time.perf_counter() if _BOOT_TIMING else 0
    dep_packages = await asyncio.to_thread(
        _scan_module_deps, dep_paths, True)
    # All declared deps in ONE install pass before any exec:
    # per-module passes paid _refresh_sys_path + dist checks +
    # cache writes serially between modules.
    _all_packages = []
    for _pkgs in dep_packages.values():
        for _pkg in _pkgs:
            if _pkg not in _all_packages:
                _all_packages.append(_pkg)
    _still_missing_all = set()
    if _all_packages:
        try:
            _still_missing_all = set(await asyncio.to_thread(
                _install_packages, _all_packages))
        except Exception as e:
            _still_missing_all = set(_all_packages)
            _log("[deps] install failed: %s" % e)
    if _BOOT_TIMING:
        _log("[boot] deps scan+install %.0f ms"
             % ((time.perf_counter() - _deps_t0) * 1000))
    _exec_t0 = time.perf_counter() if _BOOT_TIMING else 0
    _deferred_lifecycle = []
    for filename in files:
        if not filename.lower().endswith(".py") or filename.startswith((".", "_")):
            continue
        if filename.lower() == "hotarumcub.py":
            # Legacy builtin module: Hotaru is loader compat now
            # (.im), never a user module.
            continue
        stem = filename[:-3]
        path = os.path.join(_MODULES_DIR, filename)
        mod_name = "rcub_modules.loaded." + stem
        _STATE.pending_registrations = []
        _STATE.current_module = stem
        _mod_t0 = time.perf_counter() if _BOOT_TIMING else 0
        packages = dep_packages.get(path) or []
        if packages:
            still_missing = [p for p in packages
                             if p in _still_missing_all
                             or _canonical_spec(p)
                             in _still_missing_all]
            if still_missing:
                # Log only, not load errors: the dep may be
                # optional, and a working module must not be
                # rolled back by .im for it. If it is imported,
                # exec fails below with the import name.
                _log("[deps] %s: не установлены %s (сброс "
                     "негативного кэша — удалить .rcub_deps.json)"
                     % (filename, ", ".join(still_missing)))
        module = None
        tried_imports = set()
        for attempt in range(5):
            try:
                # Dragon decorators/modules_help run at exec time;
                # a missing-import retry re-execs the file, so drop
                # the previous attempt's registrations first.
                _dragon_begin = globals().get("_dragon_begin_module")
                if _dragon_begin is not None:
                    _dragon_begin(stem)
                spec = importlib.util.spec_from_file_location(mod_name, path)
                module = importlib.util.module_from_spec(spec)
                module.__package__ = "rcub_modules.loaded"
                module.__path__ = [_MODULES_DIR]
                # MCUB functional style globals (per-module facades)
                _fac = _module_facades(stem, None)
                module.__dict__.setdefault("kernel", _fac[0])
                module.__dict__.setdefault("client", _fac[1])
                module.__dict__.setdefault("register", _fac[3])
                module.__dict__.setdefault("custom_prefix", _PREFIX)
                if _MODULES_DIR not in sys.path:
                    sys.path.append(_MODULES_DIR)
                sys.modules[mod_name] = module
                # Compile the bytes on disk, never exec_module:
                # its __pycache__ validation is mtime-seconds+size,
                # so a same-size reinstall within one second (or a
                # tar/cp -p copy) executed the previous generation
                # and the new module silently did not register.
                # _compile_module_cached keys its marshal cache by
                # sha256 of the source, so it cannot go stale.
                with open(path, "rb") as _fh:
                    _src = _fh.read()
                exec(_compile_module_cached(_src, path),
                     module.__dict__)
                break
            except ImportError as e:
                # Up to 4 missing-import installs per module (a
                # module with two undeclared deps used to die on
                # the second), each import name tried once.
                missing = str(getattr(e, "name", "") or "")
                if attempt < 4 and missing \
                        and missing not in tried_imports:
                    tried_imports.add(missing)
                    if await asyncio.to_thread(
                            _install_for_missing_import, e):
                        continue
                errors.append(
                    "%s: %s: %s" % (filename, type(e).__name__, e))
                _log("load %s failed:\n%s"
                     % (filename, traceback.format_exc()))
                module = None
                break
            except BaseException as e:
                # SystemExit/KeyboardInterrupt from module top level
                # must not kill the sidecar (every later module and
                # the install itself died with it).
                if isinstance(e, KeyboardInterrupt) and attempt == 0:
                    _log("load %s interrupted" % filename)
                errors.append(
                    "%s: %s: %s" % (filename, type(e).__name__, e))
                _log("load %s failed:\n%s"
                     % (filename, traceback.format_exc()))
                module = None
                break
        if module is None:
            _dragon_discard = globals().get("_dragon_discard")
            if _dragon_discard is not None:
                _dragon_discard(stem)
            continue
        instances = []
        _seen_classes = set()
        _skipped = []
        # Deepest subclass wins: a base module class defined in the
        # same file as its child must not instantiate as a second
        # module with conflicting commands.
        _candidates = []
        for _o in list(vars(module).values()):
            if inspect.isclass(_o) and _o not in _candidates:
                try:
                    if issubclass(_o, _BaseModule) and _o not in (
                            _BaseModule, ModuleBase, HikkaModule, Library):
                        _candidates.append(_o)
                except Exception:
                    pass
        _shadowed = set()
        for _o in _candidates:
            for _b in _o.__mro__[1:]:
                if _b in _candidates:
                    _shadowed.add(id(_b))
        _tds = [o for o in _candidates
                if o.__dict__.get("__hikka_module__")]
        if _tds:
            for _o in _candidates:
                if _o not in _tds and not (
                        inspect.isclass(_o)
                        and issubclass(_o, Library)):
                    _shadowed.add(id(_o))
        try:
            for _attr, obj in list(vars(module).items()):
                # Module-level ready instance: mod = MyMod()
                if isinstance(obj, _BaseModule) \
                        and type(obj) not in _seen_classes:
                    _seen_classes.add(type(obj))
                    try:
                        if not getattr(obj, "_rcub_setup", False):
                            _BaseModule.__init__(obj)
                        obj._rcub_stem = stem
                        obj._rcub_framework = _detect_framework(path)
                        obj._bind_config()
                        instances.append(obj)
                        _STATE.instances.append(obj)
                        _register_instance(obj)
                    except BaseException as e:
                        errors.append("%s: %s: %s" % (
                            filename, type(e).__name__, e))
                        _log("register %s instance failed:\n%s"
                             % (stem, traceback.format_exc()))
                    continue
                if not inspect.isclass(obj) or id(obj) in _seen_classes:
                    continue
                _seen_classes.add(id(obj))
                if obj in (_BaseModule, ModuleBase, HikkaModule, Library):
                    continue
                if id(obj) in _shadowed:
                    continue
                _obj_mod = getattr(obj, "__module__", None) or ""
                _own = _obj_mod == mod_name or _obj_mod.startswith(
                    "rcub_modules.loaded.")
                _is_sub = False
                try:
                    _is_sub = issubclass(obj, _BaseModule)
                except Exception:
                    _is_sub = False
                if not _is_sub:
                    # Duck-typed complex module: own class with
                    # *cmd handlers / strings but a base class the
                    # compat layer does not know (custom framework
                    # fork). Adopt it instead of silently skipping.
                    _cmds = [n for n in vars(obj)
                             if n.endswith("cmd") and len(n) > 3
                             and not n.startswith("_")]
                    if _own and _cmds:
                        try:
                            obj = type(obj.__name__, (obj, _BaseModule),
                                       {"__module__": mod_name})
                            _is_sub = True
                        except Exception:
                            _is_sub = False
                    if not _is_sub:
                        if _own and _cmds:
                            _skipped.append(
                                "%s (cmds %s, bases %s)" % (
                                    obj.__name__, ",".join(_cmds[:4]),
                                    ",".join(b.__name__
                                             for b in obj.__bases__)))
                        continue
                if not _own and not (
                        _attr.lower() == stem.lower()
                        or obj.__name__.lower() == stem.lower()):
                    # Imported subclass from another file: only the
                    # module's namesake is this file's module, the
                    # rest are helpers/libraries.
                    continue
                try:
                    # Arity by signature: an internal TypeError in
                    # __init__ must surface, not trigger a retry
                    # with kernel args that masks the real bug.
                    try:
                        _params = [q for q in inspect.signature(
                            obj).parameters.values()
                            if q.kind in (q.POSITIONAL_ONLY,
                                          q.POSITIONAL_OR_KEYWORD)
                            and q.default is q.empty]
                    except (TypeError, ValueError):
                        _params = []
                    if len(_params) >= 3:
                        instance = obj(_KERNEL, _CLIENT, _REGISTER)
                    elif len(_params) == 2:
                        instance = obj(_KERNEL, _CLIENT)
                    elif len(_params) == 1:
                        instance = obj(_KERNEL)
                    else:
                        instance = obj()
                except BaseException as e:
                    errors.append("%s: %s: %s" % (
                        filename, type(e).__name__, e))
                    _log("init %s.%s failed:\n%s"
                         % (stem, obj.__name__, traceback.format_exc()))
                    continue
                try:
                    if not getattr(instance, "_rcub_setup", False):
                        _BaseModule.__init__(instance)
                    instance._rcub_stem = stem
                    instance._rcub_framework = _detect_framework(path)
                    instance._bind_config()
                    instances.append(instance)
                    _STATE.instances.append(instance)
                    if isinstance(instance, Library):
                        try:
                            instance.internal_init()
                        except Exception:
                            pass
                        _LIBRARIES[:] = [x for x in _LIBRARIES
                                         if x.name != instance.name]
                        _LIBRARIES.append(instance)
                    else:
                        _register_instance(instance)
                except BaseException as e:
                    errors.append("%s: %s: %s" % (
                        filename, type(e).__name__, e))
                    _log("register %s.%s failed:\n%s"
                         % (stem, obj.__name__, traceback.format_exc()))
                    if instance in instances:
                        instances.remove(instance)
                    if instance in _STATE.instances:
                        _STATE.instances.remove(instance)
            _register_module_level_functions(module, stem)
            # Dragon (class-less Pyrogram) module: register its
            # @Client.on_message handlers and give it a synthetic
            # instance so it lands in man/modules like class-style
            # modules. No-op for non-Dragon files.
            _dragon_collect = globals().get(
                "_dragon_collect_module")
            if _dragon_collect is not None:
                _dragon_instance = _dragon_collect(module, stem)
                if _dragon_instance is not None \
                        and _dragon_instance not in instances:
                    instances.append(_dragon_instance)
                    if _dragon_instance not in _STATE.instances:
                        _STATE.instances.append(_dragon_instance)
            _pending_count = len(_STATE.pending_registrations)
            lifecycle = _apply_pending(stem)
            # Two-phase load: client_ready/on_load run after ALL
            # files are exec'd+registered, so lookup() of another
            # module does not depend on file order/mtime.
            _deferred_lifecycle.append(
                (stem, filename, list(instances), lifecycle, module))
            if not instances and not _pending_count and not callable(
                    vars(module).get("register")) and not any(
                    e.startswith(filename + ":") for e in errors):
                _classes = [o.__name__ for o in vars(module).values()
                            if inspect.isclass(o)]
                errors.append(
                    "%s: no module instance registered "
                    "(classes: %s%s)" % (
                        filename,
                        ",".join(_classes[:8]) or "none",
                        ("; skipped: " + "; ".join(_skipped[:4]))
                        if _skipped else ""))
                _log("load %s: no instance (classes %s skipped %s)"
                     % (filename, _classes, _skipped))
        except BaseException as e:
            # One broken module must not kill load_all for every file
            # after it (commands of all later modules went dead).
            errors.append("%s: %s: %s" % (filename, type(e).__name__, e))
            _log("load %s failed:\n%s"
                 % (filename, traceback.format_exc()))
        finally:
            _STATE.pending_registrations = []
            if _BOOT_TIMING:
                _ms = (time.perf_counter() - _mod_t0) * 1000
                if _ms >= 30:
                    _log("[boot] module %s %.0f ms" % (filename, _ms))
    if _BOOT_TIMING:
        _log("[boot] module exec+register %.0f ms"
             % ((time.perf_counter() - _exec_t0) * 1000))
    _life_t0 = time.perf_counter() if _BOOT_TIMING else 0
    for stem, filename, instances, lifecycle, module in \
            _deferred_lifecycle:
        _STATE.current_module = stem
        _STATE.pending_registrations = []
        try:
            if not instances:
                _reg = vars(module).get("register")
                if callable(_reg):
                    try:
                        _rp = list(inspect.signature(
                            _reg).parameters.values())
                        _style = ("kernel" if _rp and
                                  _rp[0].name == "kernel"
                                  else "client_old")
                    except Exception:
                        _style = "kernel"
                    if not hasattr(_STATE, "functional_styles"):
                        _STATE.functional_styles = {}
                    _STATE.functional_styles[stem] = _style
                    try:
                        await _maybe_await(_call_with_arity(
                            _reg, vars(module).get("kernel") or _KERNEL))
                    except BaseException as e:
                        errors.append("%s: register: %s: %s" % (
                            filename, type(e).__name__, e))
                    lifecycle.extend(_apply_pending(stem))
            for instance in instances:
                await _run_lifecycle(instance, stem, errors)
            for _round in range(4):
                if not _STATE.pending_registrations:
                    break
                lifecycle.extend(_apply_pending(stem))
            for item in lifecycle:
                if item["kind"] == "on_install" and _DB.is_installed(stem):
                    continue
                try:
                    await _maybe_await(
                        _call_with_arity(item["func"], _KERNEL))
                except BaseException as e:
                    errors.append("%s: %s: %s: %s" % (
                        filename, item["kind"], type(e).__name__, e))
                    _log("[%s] %s failed:\n%s" % (
                        stem, item["kind"], traceback.format_exc()))
                if item["kind"] == "on_install":
                    _DB.mark_installed(stem)
            if _STATE.pending_registrations:
                _apply_pending(stem)
            _dragon_collect = globals().get("_dragon_collect_module")
            if _dragon_collect is not None:
                _dragon_instance = _dragon_collect(module, stem)
                if _dragon_instance is not None \
                        and _dragon_instance not in _STATE.instances:
                    _STATE.instances.append(_dragon_instance)
        except BaseException as e:
            errors.append("%s: %s: %s" % (filename, type(e).__name__, e))
            _log("lifecycle %s failed:\n%s"
                 % (filename, traceback.format_exc()))
    if _BOOT_TIMING:
        _log("[boot] lifecycle %.0f ms"
             % ((time.perf_counter() - _life_t0) * 1000))
    _STATE.current_module = None
    _hotaru_t0 = time.perf_counter() if _BOOT_TIMING else 0
    if _hotaru_registry_nonempty():
        await _load_hotaru_compat(errors)
    elif _BOOT_TIMING:
        _log("[boot] hotaru compat deferred: no installed modules")
    if _BOOT_TIMING:
        _log("[boot] hotaru compat %.0f ms"
             % ((time.perf_counter() - _hotaru_t0) * 1000))
    _restore_callbacks()
    _prune_code_cache()
    _CALLBACK_DEFER -= 1
    _flush_callbacks()
    _DB.flush_deferred()
    _KERNEL.command_handlers = {
        name: entry["handler"] for name, entry in _STATE.commands.items()}
    _KERNEL.aliases = dict(_STATE.aliases)
    _KERNEL.modules = {i.name: i for i in _STATE.instances}
    commands = sorted(set(_STATE.commands) | set(_STATE.aliases)
                      | {e["name"] for e in _STATE.regex_commands})
    event_types = sorted({e["event_type"]
                          for e in _STATE.event_handlers})
    _log("loaded %d module(s), %d command(s), %d watcher(s), "
         "%d event handler(s), %d error(s)"
         % (len(_STATE.instances), len(commands), len(_STATE.watchers),
            len(_STATE.event_handlers), len(errors)))
    return _meta_payload(commands, event_types, errors)


def _html_chunks(text, chars):
    """Split HTML text into <=chars chunks without cutting tags
    or entities; open tags are closed at chunk end and reopened
    on the next chunk so every page is valid HTML."""
    text = str(text or "")
    if len(text) <= chars:
        return [text] if text else []
    tokens = re.findall(r"<[^>]+>|&[A-Za-z#0-9]+;|[^<&]+|.", text, re.S)
    chunks, cur, open_tags = [], "", []
    void = {"br", "img", "hr", "input", "meta", "link"}
    def closing(tags):
        return "".join("</%s>" % t for t in reversed(tags))
    def opening(tags):
        return "".join("<%s>" % t for t in tags)
    for tok in tokens:
        extra = len(closing(open_tags))
        if cur and len(cur) + len(tok) + extra > chars:
            chunks.append(cur + closing(open_tags))
            cur = opening(open_tags)
        if tok.startswith("<") and not tok.startswith("</") \
                and not tok.endswith("/>"):
            m = re.match(r"<([A-Za-z][A-Za-z0-9-]*)", tok)
            if m and m.group(1).lower() not in void:
                # split long text token handled below; tag fits
                cur += tok
                open_tags.append(m.group(1).lower())
                continue
        if tok.startswith("</"):
            m = re.match(r"</([A-Za-z][A-Za-z0-9-]*)", tok)
            if m and m.group(1).lower() in open_tags:
                while open_tags and open_tags[-1] != m.group(1).lower():
                    cur += "</%s>" % open_tags.pop()
                if open_tags:
                    open_tags.pop()
            cur += tok
            continue
        # plain text / entity: may need hard split
        while tok:
            room = chars - len(cur) - len(closing(open_tags))
            if room <= 0:
                chunks.append(cur + closing(open_tags))
                cur = opening(open_tags)
                room = chars - len(cur) - len(closing(open_tags))
                if room <= 0:
                    break
            cur += tok[:room]
            tok = tok[room:]
            if tok:
                chunks.append(cur + closing(open_tags))
                cur = opening(open_tags)
    if cur and cur != opening(open_tags):
        chunks.append(cur + closing(open_tags))
    return chunks


def _watcher_passes(event, tags):
    text = event.text or ""
    if tags.get("out") and not event.outgoing:
        return False
    if (tags.get("incoming") or tags.get("in")) and event.outgoing:
        return False
    if tags.get("only_pm") and not event.is_private:
        return False
    if tags.get("no_pm") and event.is_private:
        return False
    if tags.get("only_groups") and not event.is_group:
        return False
    if tags.get("no_groups") and event.is_group:
        return False
    if tags.get("only_channels") and not event.is_channel:
        return False
    if tags.get("no_channels") and event.is_channel:
        return False
    media_checks = {
        "only_media": event.media is not None,
        "only_photos": event.photo is not None,
        "only_videos": event.video is not None,
        "only_audios": event.audio is not None or event.voice is not None,
        "only_docs": event.document is not None,
        "only_stickers": event.sticker is not None,
        "only_forwards": event.fwd_from is not None,
        "only_reply": event.is_reply,
        "mention": event.mentioned,
        "chataction": event.action is not None,
    }
    for only, passed in media_checks.items():
        if tags.get(only) and not passed:
            return False
    for no_tag, passed in (
            ("no_media", event.media is not None),
            ("no_photos", event.photo is not None),
            ("no_videos", event.video is not None),
            ("no_audios", event.audio is not None
             or event.voice is not None),
            ("no_docs", event.document is not None),
            ("no_stickers", event.sticker is not None),
            ("no_forwards", event.fwd_from is not None),
            ("no_reply", event.is_reply),
            ("no_mention", event.mentioned)):
        if tags.get(no_tag) and passed:
            return False
    if tags.get("editable") and not event.outgoing:
        return False
    is_command = text.startswith(_PREFIX) or (
        text[:1] in (".", "!", "?", "/") and len(text) > 1)
    if tags.get("no_commands") and is_command:
        return False
    if tags.get("only_commands") and not is_command:
        return False
    if "regex" in tags:
        try:
            if not re.search(tags["regex"], text):
                return False
        except re.error:
            return False
    for key, check in (("startswith", str.startswith),
                       ("endswith", str.endswith)):
        if key in tags:
            value = tags[key]
            values = value if isinstance(value, (list, tuple)) else (value,)
            if not any(check(text, str(v)) for v in values):
                return False
    if "contains" in tags:
        _want = tags["contains"]
        _vals = _want if isinstance(_want, (list, tuple)) else (_want,)
        if not any(str(v) in text for v in _vals):
            return False
    if tags.get("edited") and not getattr(event, "_edited", False):
        return False
    _via = getattr(event, "via_bot_id", None) or getattr(
        event, "via_bot", None)
    if tags.get("only_inline") and not _via:
        return False
    if tags.get("no_inline") and _via:
        return False
    if tags.get("only_admin") and not (
            getattr(event, "is_admin", False)
            or getattr(event, "outgoing", False)):
        return False
    for _tag, _val, _ent in (("from_id", event.sender_id,
                              getattr(event, "sender", None)),
                             ("chat_id", event.chat_id,
                              getattr(event, "chat", None))):
        if _tag in tags and tags[_tag]:
            _want = tags[_tag]
            _vals = _want if isinstance(
                _want, (list, tuple, set)) else (_want,)
            if not any(_id_matches(v, _val, _ent) for v in _vals):
                return False
    return True


async def _invoke(handler, event, collector, module_name, report_error):
    """Run one handler; returns True when it raised
    StopPropagation (Telethon: stop the handler chain, not an
    error)."""
    if module_name:
        collector.module_name = module_name
    token = _CURRENT.set(collector)
    try:
        coro = _maybe_await(handler(event))
        if _HANDLER_TIMEOUT > 0:
            await asyncio.wait_for(coro, _HANDLER_TIMEOUT)
        else:
            await coro
    except StopPropagation:
        return True
    except (SelfUnload, SelfSuspend) as e:
        instance = _ALLMODULES.lookup(module_name)
        if instance is not None:
            await _unload_instance(
                instance, suspend=isinstance(e, SelfSuspend))
        else:
            _log("[%s] %s (no instance to unload)"
                 % (module_name, type(e).__name__))
    except asyncio.TimeoutError:
        _log("[%s] handler timed out after %ss"
             % (module_name, _HANDLER_TIMEOUT))
        if report_error:
            collector.add("edit", "❌ <b>Timeout</b> after %ss"
                          % int(_HANDLER_TIMEOUT), event.chat_id)
    except Exception as e:
        if type(e).__name__ == "StopPropagation":
            # Real-telethon StopPropagation class (real mode).
            return True
        if type(e).__name__ == "ContinuePropagation":
            # Pyrogram: continue with the next handler, no error.
            return False
        _log("[%s] handler failed:\n%s" % (module_name,
                                           traceback.format_exc()))
        if report_error == "alert":
            collector.add(
                "callback_answer",
                "❌ %s" % (str(e)[:180] or type(e).__name__),
                event.chat_id, alert=True,
                inline_message_id=getattr(event, "inline_message_id",
                                          None))
        elif report_error:
            collector.add(
                "edit",
                "❌ <b>Error:</b> <code>%s</code>"
                % _escape_html(str(e)[:500] or type(e).__name__),
                event.chat_id)
    finally:
        _CURRENT.reset(token)
    return False


def _learn_owner(req):
    if req.get("outgoing") and req.get("sender_id") \
            and not os.environ.get("RCUB_OWNER_ID"):
        _STATE.owner_id = int(req["sender_id"])


async def _handle_command(req):
    _learn_owner(req)
    if req.get("prefix"):
        _set_prefix(str(req["prefix"]))
    name = _normalize_command_name(req.get("name") or "")
    # Channel isolation (original: three separate registries). The
    # owner prefix must not reach guest/bot-only handlers, guest mode
    # must not reach owner/bot handlers, /bot must not reach either.
    channel = str(req.get("channel") or "command").lower()
    if channel not in ("command", "guest", "bot"):
        channel = "command"
    registry, alias_registry = (
        (_STATE.guest_commands, _STATE.guest_aliases)
        if channel == "guest" else
        (_STATE.bot_commands, _STATE.bot_aliases)
        if channel == "bot" else
        (_STATE.commands, _STATE.aliases))
    entry = registry.get(name)
    if entry is None and name in alias_registry:
        entry = registry.get(alias_registry[name])
    if entry is None and channel == "command":
        for candidate in _STATE.regex_commands:
            if candidate["regex"].fullmatch(name):
                entry = candidate
                break
    if entry is None:
        return _empty_result(found=False)
    sender_id = int(req.get("sender_id") or 0)
    args = req.get("args") or ""
    # Original event text per channel: guest handler sees
    # "<cmd> <args>" (mention stripped, dispatcher.py), bot handler
    # sees "/<cmd> <args>", owner sees "<prefix><cmd> <args>".
    if channel == "guest":
        text = (name + (" " + args if args else ""))
    elif channel == "bot":
        text = ("/" + name + (" " + args if args else ""))
    else:
        text = req.get("text") or (_PREFIX + name
                                   + (" " + args if args else ""))
    collector = Collector()
    event = Event(text=text, args=args, chat_id=int(req.get("chat_id") or 0),
                  sender_id=sender_id,
                  outgoing=bool(req.get("outgoing",
                                        channel == "command")),
                  collector=collector, name=name,
                  message_id=int(req.get("message_id") or 0), extra=req)
    event.channel = channel
    event.is_guest = channel == "guest"
    event.is_bot_command = channel == "bot"
    if channel == "guest":
        # dispatcher.py guest attrs; guest_command is the invoked
        # name (alias included, like the original resolve).
        event.guest_command = name
        event.guest_args = args
        event.guest_argv = args.split()
    if channel == "bot":
        event.bot_command = name
    security = entry.get("security") or 0
    if security and not await SecurityChecker(_CLIENT, _DB).check(
            event, flags=security):
        _log("command %s denied for %s (security %s)"
             % (name, sender_id, security))
        return _empty_result(found=True, denied=True)
    if entry.get("owner_only") and _STATE.owner_id and sender_id \
            and sender_id != _STATE.owner_id \
            and not event.outgoing:
        _log("command %s denied for %s (owner only)" % (name, sender_id))
        return _empty_result(found=True, denied=True)
    if entry.get("permission_tags") and not _watcher_passes(
            event, entry["permission_tags"]):
        return _empty_result(found=True, denied=True)
    await _invoke(entry["handler"], event, collector, entry["module"],
                  report_error=True)
    return collector.result()


async def _handle_watcher(req):
    _learn_owner(req)
    text = req.get("text") or ""
    main_collector = Collector()
    for watcher in list(_STATE.watchers):
        collector = Collector()
        event = Event(text=text, args="", chat_id=int(req.get("chat_id") or 0),
                      sender_id=int(req.get("sender_id") or 0),
                      outgoing=bool(req.get("outgoing")),
                      collector=collector,
                      message_id=int(req.get("message_id") or 0), extra=req)
        if not _watcher_passes(event, watcher["tags"]):
            continue
        filter_func = watcher["tags"].get("filter")
        if callable(filter_func):
            try:
                if not await _maybe_await(filter_func(event)):
                    continue
            except Exception:
                continue
        stopped = await _invoke(watcher["handler"], event, collector,
                                watcher["module"], report_error=False)
        main_collector.outputs.extend(collector.outputs)
        main_collector.actions.extend(collector.actions)
        if stopped:
            return main_collector.result()
    # New-message event handlers ride the watcher path (original:
    # watcher + register.event("newmessage") both see every message);
    # service messages additionally fan out to chataction handlers.
    types = ["newmessage"]
    if req.get("action"):
        types.append("chataction")
    await _deliver_event_handlers(req, types, main_collector)
    # Telethon Raw sees every update, including new messages:
    # Rust's watcher path carries no raw block, synthesize the
    # UpdateNewMessage/UpdateNewChannelMessage TL object here.
    if any(e["event_type"] == "raw" for e in _STATE.event_handlers):
        await _deliver_event_handlers(
            _synthetic_raw_req(req, edited=False), ["raw"],
            main_collector)
    return main_collector.result()


def _synthetic_raw_req(req, edited):
    chat_id = int(req.get("chat_id") or 0)
    channel = chat_id <= -1000000000000 or bool(req.get("channel_id"))
    if edited:
        update_type = "UpdateEditChannelMessage" if channel \
            else "UpdateEditMessage"
    else:
        update_type = "UpdateNewChannelMessage" if channel \
            else "UpdateNewMessage"
    message = {key: req[key] for key in (
        "text", "chat_id", "sender_id", "outgoing", "date", "media",
        "entities", "reply_to_msg_id", "grouped_id", "views",
        "forwards", "edit_date", "sender", "chat", "action")
        if key in req}
    message["id"] = req.get("message_id") or req.get("id") or 0
    raw_req = dict(req)
    raw_req["raw"] = {"__type__": update_type, "message": message,
                      "pts": req.get("pts") or 0,
                      "pts_count": req.get("pts_count") or 1}
    raw_req["raw_type"] = update_type
    return raw_req


async def _deliver_event_handlers(req, event_types, main_collector):
    for entry in list(_STATE.event_handlers):
        if entry["event_type"] not in event_types:
            continue
        collector = Collector()
        event = Event(
            text=req.get("text") or "", args=req.get("args") or "",
            chat_id=int(req.get("chat_id") or 0),
            sender_id=int(req.get("sender_id") or 0),
            outgoing=bool(req.get("outgoing")),
            collector=collector,
            message_id=int(req.get("message_id")
                           or req.get("id") or 0),
            extra=req)
        event.event_type = entry["event_type"]
        if not _event_filter_passes(event, entry, req):
            continue
        filter_func = (entry.get("filters") or {}).get("func")
        if callable(filter_func):
            try:
                if not await _maybe_await(filter_func(event)):
                    continue
            except Exception:
                continue
        stopped = await _invoke(entry["handler"], event, collector,
                                entry["module"], report_error=False)
        main_collector.outputs.extend(collector.outputs)
        main_collector.actions.extend(collector.actions)
        if stopped:
            break


async def _handle_event(req):
    """{"type":"event","event_type":..., ...message/update dict}:
    edited/deleted/chataction/read/userupdate/joinrequest/album/
    inlinequery/callbackquery/raw/guestmessage delivery. A raw block
    on a typed event also fans out to raw handlers (Telethon)."""
    _learn_owner(req)
    canonical = _canonical_event_type(req.get("event_type"))
    main_collector = Collector()
    if canonical is None:
        _log("unknown event_type: %r" % (req.get("event_type"),))
        return main_collector.result()
    req = dict(req)
    req["event_type"] = canonical
    types = [canonical]
    if canonical != "raw" and (req.get("raw") or req.get("update")
                               or req.get("raw_type")):
        types.append("raw")
    await _deliver_event_handlers(req, types, main_collector)
    if canonical == "messageedited":
        for watcher in list(_STATE.watchers):
            if not watcher["tags"].get("edited"):
                continue
            collector = Collector()
            event = Event(
                text=req.get("text") or "", args="",
                chat_id=int(req.get("chat_id") or 0),
                sender_id=int(req.get("sender_id") or 0),
                outgoing=bool(req.get("outgoing")),
                collector=collector,
                message_id=int(req.get("message_id")
                               or req.get("id") or 0), extra=req)
            event._edited = True
            if not _watcher_passes(event, watcher["tags"]):
                continue
            stopped = await _invoke(
                watcher["handler"], event, collector,
                watcher["module"], report_error=False)
            main_collector.outputs.extend(collector.outputs)
            main_collector.actions.extend(collector.actions)
            if stopped:
                break
    if canonical in ("messageedited", "newmessage") \
            and "raw" not in types and any(
                e["event_type"] == "raw"
                for e in _STATE.event_handlers):
        await _deliver_event_handlers(
            _synthetic_raw_req(req, edited=canonical == "messageedited"),
            ["raw"], main_collector)
    return main_collector.result()


_EVAL_NO_RETURN = object()


def _compile_eval_function(code):
    tree = ast.parse(code or "pass", mode="exec")
    body = list(tree.body)
    if body and isinstance(body[-1], ast.Expr):
        body[-1] = ast.copy_location(
            ast.Return(value=body[-1].value), body[-1])
    body.append(ast.Return(value=ast.Name(id="_NO_RETURN",
                                          ctx=ast.Load())))
    fn = ast.AsyncFunctionDef(
        name="__exec",
        args=ast.arguments(posonlyargs=[], args=[], vararg=None,
                           kwonlyargs=[], kw_defaults=[], kwarg=None,
                           defaults=[]),
        body=body, decorator_list=[])
    module = ast.Module(body=[fn], type_ignores=[])
    ast.fix_missing_locations(module)
    return compile(module, "<evaluator>", "exec")


def _format_eval_value(value):
    if isinstance(value, str):
        return value
    width = 1 if isinstance(
        value, (dict, list, tuple, set, frozenset)) else 88
    import pprint
    return pprint.pformat(value, width=width, compact=False,
                          sort_dicts=False)


class _EvalSelf:
    """`self` for .py when no evaluator module instance is loaded."""

    name = "evaluator"

    def __init__(self):
        self.client = _CLIENT
        self.kernel = _KERNEL
        self.db = _DB
        self.inline = _INLINE
        self.subinline = _INLINE
        self.allmodules = _ALLMODULES
        self.register = _REGISTER
        self.log = _ModuleLogger("evaluator")
        self.strings = Strings({"name": "eval"})
        self.config = {}

    @property
    def Button(self):
        return _ButtonFactory(self)

    def get_prefix(self, event=None):
        return _PREFIX

    def get_lang(self):
        return _LANG


async def _handle_eval(req):
    """{"type":"eval","code":..., ...message dict, "reply": {...},
    "me": {...}, "pipe_input": "..."} — original evaluator locals."""
    _learn_owner(req)
    code = _html.unescape(str(req.get("code") or "")).replace(
        "\u00a0", " ").strip()
    pipe_input = req.get("pipe_input") or ""
    if not code and pipe_input:
        code = str(pipe_input)
    collector = Collector()
    event = Event(
        text=req.get("text") or (_PREFIX + "py " + code),
        args=code, chat_id=int(req.get("chat_id") or 0),
        sender_id=int(req.get("sender_id") or 0),
        outgoing=bool(req.get("outgoing", True)),
        collector=collector,
        message_id=int(req.get("message_id") or req.get("id") or 0),
        extra=req)
    reply = _event_from_dict(req["reply"], collector) \
        if isinstance(req.get("reply"), dict) else None
    if reply is None and event.reply_to_msg_id:
        try:
            reply = await event.get_reply_message()
        except Exception:
            reply = None
    me = Entity.from_dict(req["me"]) \
        if isinstance(req.get("me"), dict) else None
    if me is None or not me.id:
        try:
            me = await _CLIENT.get_me()
        except Exception:
            me = Entity(_STATE.owner_id or 0, first_name="me")
    self_obj = _ALLMODULES.lookup("evaluator") \
        or _ALLMODULES.lookup("eval") or _EvalSelf()
    telethon_mod = sys.modules.get("telethon")
    local_vars = {
        "loader": sys.modules.get("hikka.loader"),
        "self": self_obj,
        "r_text": _KERNEL.raw_text(reply),
        "r_html": _KERNEL.html_text(reply),
        "r": reply,
        "c": _CLIENT,
        "m": event,
        "me": me,
        "start_time": time.time(),
        "kernel": _KERNEL,
        "k": _KERNEL,
        "client": _CLIENT,
        "bot": _KERNEL.bot_client or _INLINE.bot,
        "event": event,
        "utils": sys.modules.get("rcub_utils"),
        "asyncio": asyncio,
        "telethon": telethon_mod,
        "Button": getattr(telethon_mod, "Button", _TelethonButton),
        "events": getattr(telethon_mod, "events", None)
        or sys.modules.get("telethon.events"),
        "pipe_input": pipe_input,
        "_": pipe_input,
        "_NO_RETURN": _EVAL_NO_RETURN,
    }
    output = io.StringIO()
    return_val = _EVAL_NO_RETURN
    traceback_text = None
    token = _CURRENT.set(collector)
    try:
        async def run():
            with contextlib.redirect_stdout(output), \
                    contextlib.redirect_stderr(output):
                exec(_compile_eval_function(code), local_vars)
                return await local_vars["__exec"]()

        if _HANDLER_TIMEOUT > 0:
            return_val = await asyncio.wait_for(run(),
                                                _HANDLER_TIMEOUT)
        else:
            return_val = await run()
    except Exception:
        traceback_text = traceback.format_exc()
    finally:
        _CURRENT.reset(token)
    elapsed_ms = round((time.time() - local_vars["start_time"]) * 1000,
                       2)
    stdout_text = output.getvalue().rstrip("\n")
    has_return = return_val is not _EVAL_NO_RETURN \
        and return_val is not None
    result_text = _format_eval_value(return_val) if has_return else ""
    error = None
    if traceback_text:
        lines = [line for line in traceback_text.splitlines() if line]
        error = lines[-1] if lines else "Error"
        text = traceback_text.rstrip("\n")
    else:
        text = "\n".join(part for part in (stdout_text, result_text)
                         if part)
    collector.add(
        "eval", text, event.chat_id, parse_mode="none",
        message_id=event.id or None,
        stdout=stdout_text, result=result_text,
        has_return=has_return, error=error,
        traceback=traceback_text, elapsed_ms=elapsed_ms)
    return collector.result()


def _set_prefix(prefix):
    global _PREFIX
    if not prefix:
        return
    _PREFIX = prefix
    os.environ["RCUB_PREFIX"] = prefix
    try:
        _KERNEL.prefix = prefix
        _KERNEL.custom_prefix = prefix
        # Mirror only: writing kernel.config here marked
        # command_prefix dirty, and the next module save_config()
        # flushed that snapshot back over config.json, undoing
        # Rust-side prefix resets. Reads refresh from the file
        # Rust owns, which already carries the new prefix.
    except Exception:
        pass
    for instance in list(_STATE.instances):
        for attr in ("prefix", "custom_prefix"):
            if hasattr(instance, attr):
                try:
                    setattr(instance, attr, prefix)
                except Exception:
                    pass


async def _handle_set_prefix(req):
    _set_prefix(str(req.get("prefix") or ""))
    return {"type": "result", "outputs": []}


async def _handle_set_language(req):
    """{"type":"set_language","lang":"en"}: langpack reload + locale
    switch for module strings + on_language_change hooks."""
    global _LANG
    new_lang = str(req.get("lang") or _LANG or "ru").lower()
    _LANG = new_lang
    clear_langpacks_cache()
    get_langpacks()
    _KERNEL.lang = new_lang
    _KERNEL.config["language"] = new_lang
    collector = Collector()
    for instance in list(_STATE.instances):
        strings = instance.__dict__.get("_strings_obj")
        if isinstance(strings, Strings):
            strings.set_locale(new_lang)
        hook = None
        for klass in type(instance).__mro__:
            if klass in (_BaseModule, ModuleBase, HikkaModule,
                         Library):
                break
            if "on_language_change" in klass.__dict__:
                hook = getattr(instance, "on_language_change")
                break
        if hook is not None:
            event = Event(chat_id=0, sender_id=_STATE.owner_id or 0,
                          collector=collector)
            token = _CURRENT.set(collector)
            try:
                await _maybe_await(hook(new_lang))
            except Exception:
                _log("[%s] on_language_change failed:\n%s"
                     % (instance.name, traceback.format_exc()))
            finally:
                _CURRENT.reset(token)
    _log("language set to %s (locales: %s)"
         % (new_lang, ", ".join(get_available_locales())))
    return collector.result()


async def _handle_inline(req):
    query = (req.get("query") or req.get("text") or "").strip()
    parts = query.split(maxsplit=1)
    key = parts[0].lower() if parts else ""
    typed = parts[1] if len(parts) > 1 else ""
    sender_id = int(req.get("sender_id") or 0)
    temp = _STATE.inline_temps.get(parts[0]) if parts else None
    if temp is not None:
        # Button.input / inline_temp: answer the article now; the
        # handler runs on chosen (UpdateBotInlineSend), not on typing.
        collector = Collector()
        expired = temp.get("expires_at") \
            and temp["expires_at"] < time.time()
        allowed = temp.get("allow_all") \
            or sender_id in (temp.get("allow_users") or []) \
            or (_STATE.owner_id and sender_id == _STATE.owner_id)
        if expired or not allowed:
            collector.add(
                "inline", "Not allowed" if not allowed else "Expired",
                int(req.get("chat_id") or 0),
                form={"article": {"title": "Not allowed"
                                  if not allowed else "Expired",
                                  "text": "Not allowed"
                                  if not allowed else "Expired"},
                      "temp_id": parts[0], "denied": True})
            return collector.result()
        article = None
        if callable(temp.get("article")):
            try:
                _ev = InlineMessage(
                    text=query, args=typed,
                    chat_id=int(req.get("chat_id") or 0),
                    sender_id=sender_id, collector=collector)
                _ev.query = query
                article = await _maybe_await(_call_with_arity(
                    temp["article"], _ev, typed))
            except Exception:
                _log("inline_temp article failed:\n%s"
                     % traceback.format_exc())
        if not isinstance(article, dict):
            article = {"title": typed or "Send",
                       "text": typed or "Send",
                       "description": typed}
        collector.add(
            "inline_temp", article.get("text") or typed,
            int(req.get("chat_id") or 0), article.get("buttons"),
            form={"article": _jsonable(article), "temp_id": parts[0],
                  "typed_text": typed,
                  "allow_user": "all" if temp.get("allow_all")
                  else temp.get("allow_users") or None,
                  "ttl": temp.get("expires_at")})
        return collector.result()
    entry = _STATE.inline_handlers.get(key) \
        or _STATE.inline_handlers.get("")
    if entry is None:
        return _empty_result()
    collector = Collector()
    event = InlineQuery(
        text=query, args=typed,
        chat_id=int(req.get("chat_id") or 0),
        sender_id=sender_id, outgoing=False,
        collector=collector)
    if entry.get("security") and not await SecurityChecker(
            _CLIENT, _DB).check(event, flags=entry["security"]):
        _log("inline %s denied for %s" % (key, sender_id))
        return _empty_result()
    await _invoke(entry["handler"], event, collector, entry["module"],
                  report_error=False)
    await _fire_bot_update("inline_query", event, collector)
    return collector.result()


async def _fire_bot_update(update_type, event, collector):
    """Elys @loader.need_update handlers for bot update types the
    sidecar actually receives (inline_query/callback_query/
    chosen_inline_result). Other types have no Rust transport yet
    and stay registered-only."""
    for entry in list(_STATE.bot_update_handlers):
        types_ = entry.get("types") or []
        if types_ and update_type not in types_:
            continue
        await _invoke(entry["handler"], event, collector,
                      entry["module"], report_error=False)


async def _handle_chosen(req):
    """Chosen inline result for Button.input/inline_temp: Rust sends
    {type:"chosen", temp_id|query, typed_text, sender_id, chat_id,
    message_id, inline_message_id} on UpdateBotInlineSend /
    chosen_inline_result. Handler gets (event, typed_text, data)."""
    query = (req.get("query") or "").strip()
    parts = query.split(maxsplit=1)
    temp_id = req.get("temp_id") or (parts[0] if parts else "")
    typed = req.get("typed_text")
    if typed is None:
        typed = parts[1] if len(parts) > 1 else ""
    temp = _STATE.inline_temps.get(temp_id)
    collector = Collector()
    if temp is None or temp.get("handler") is None:
        event = BotInlineCall(
            text=typed, args=typed,
            chat_id=int(req.get("chat_id") or 0),
            sender_id=int(req.get("sender_id") or 0),
            outgoing=False, collector=collector,
            message_id=int(req.get("message_id") or 0),
            inline_message_id=req.get("inline_message_id"))
        await _fire_bot_update("chosen_inline_result", event,
                               collector)
        return collector.result()
    sender_id = int(req.get("sender_id") or 0)
    if temp.get("expires_at") and temp["expires_at"] < time.time():
        await _run_on_unload(temp.get("form_id"), None,
                             temp.get("on_unload"))
        return collector.result()
    if not temp.get("allow_all") \
            and sender_id not in (temp.get("allow_users") or []) \
            and sender_id != _STATE.owner_id:
        _log("inline_temp %s denied for %s" % (temp_id, sender_id))
        return collector.result()
    event = InlineMessage(
        text=typed, args=typed, chat_id=int(req.get("chat_id") or 0),
        sender_id=sender_id, outgoing=False, collector=collector,
        data=temp.get("data"),
        message_id=int(req.get("message_id") or 0),
        inline_message_id=req.get("inline_message_id"))

    async def call(ev):
        # Screen.input(..., *args, kwargs={...}): handler gets
        # (event, typed, *args, **kwargs). No args/kwargs keeps
        # the legacy (event, typed, data) arity-trimmed call.
        extra_args = tuple(temp.get("args") or ())
        extra_kwargs = dict(temp.get("kwargs") or {})
        if extra_args or extra_kwargs:
            result = temp["handler"](
                ev, typed, *extra_args, **extra_kwargs)
        else:
            result = _call_with_arity(
                temp["handler"], ev, typed, temp.get("data"))
        return await _maybe_await(result)

    await _invoke(call, event, collector, temp.get("module") or "",
                  report_error=False)
    return collector.result()


async def _handle_callback(req):
    token = req.get("token") or req.get("data") or ""
    entry = _STATE.callbacks.get(token)
    collector = Collector()
    sender_id = int(req.get("sender_id") or 0)
    chat_id = int(req.get("chat_id") or 0)

    def toast(text, alert=False):
        collector.add("callback_answer", text, chat_id, alert=alert,
                      inline_message_id=req.get("inline_message_id"))
        return collector.result()

    if entry is not None and entry.get("expires_at") \
            and entry["expires_at"] < time.time():
        _STATE.callbacks.pop(token, None)
        await _run_on_unload(entry.get("form_id"), None,
                             entry.get("on_unload"))
        return toast("⏳ Форма устарела, отправьте команду ещё раз")
    if entry is not None and not _callback_allows(entry, sender_id):
        return toast("⛔ Нет доступа к этой кнопке")
    data = entry.get("data") if entry else token
    event = InlineCall(
        text=req.get("text") or "", args="",
        chat_id=chat_id,
        sender_id=sender_id, outgoing=False,
        collector=collector, data=data,
        message_id=int(req.get("message_id") or 0),
        inline_message_id=req.get("inline_message_id"),
        unit_id=(entry or {}).get("form_id"))
    if entry is not None:
        event._on_unload = entry.get("on_unload")
    if entry is not None and entry.get("handler") is not None:
        handler = entry["handler"]
        extra_args = tuple(entry.get("args") or ())
        extra_kwargs = dict(entry.get("kwargs") or {})

        async def call(ev):
            if extra_args or extra_kwargs:
                call_kwargs = dict(extra_kwargs)
                if "data" not in call_kwargs and data is not None:
                    try:
                        params = inspect.signature(handler).parameters
                    except (TypeError, ValueError):
                        params = {}
                    if "data" in params or any(
                            p.kind == inspect.Parameter.VAR_KEYWORD
                            for p in params.values()):
                        call_kwargs["data"] = data
                result = handler(ev, *extra_args, **call_kwargs)
            else:
                result = _call_with_arity(handler, ev, data)
            return await _maybe_await(result)

        before = len(collector.outputs)
        await _invoke(call, event, collector, entry["module"],
                      report_error="alert")
        await _fire_bot_update("callback_query", event, collector)
        if len(collector.outputs) == before and not event._answered:
            collector.add("callback_answer", "", chat_id,
                          inline_message_id=req.get(
                              "inline_message_id"))
        return collector.result()
    if entry is not None:
        # Long-data wrapper token with no handler: data is the payload.
        event.data = data
    # Raw-data button: prefix-match @callback_handler registrations;
    # patternless handlers only get data no pattern claimed.
    matched = [c for c in _STATE.callback_handlers
               if c.get("pattern") and str(token).startswith(c["pattern"])]
    if not matched:
        matched = [c for c in _STATE.callback_handlers
                   if not c.get("pattern")]
    if not matched and str(token).startswith("cb:"):
        return toast("⏳ Форма устарела, отправьте команду ещё раз")
    for candidate in matched:
        if candidate.get("security") and not await SecurityChecker(
                _CLIENT, _DB).check(
                    event, flags=candidate["security"]):
            _log("callback %s denied for %s"
                 % (candidate.get("name"), sender_id))
            continue
        await _invoke(candidate["handler"], event, collector,
                      candidate["module"], report_error=False)
    return collector.result()


async def _main():
    _fake_t0 = time.perf_counter() if _BOOT_TIMING else 0
    _install_fake_packages()
    if _BOOT_TIMING:
        _log("[boot] fake packages+langpacks %.0f ms"
             % ((time.perf_counter() - _fake_t0) * 1000))
    queue = asyncio.Queue()
    loop = asyncio.get_running_loop()

    def reader():
        try:
            for raw in sys.stdin.buffer:
                line = raw.decode("utf-8", "replace").strip()
                if not line:
                    continue
                # action_result resolves the waiting RPC future directly;
                # queueing it behind the running handler would deadlock.
                if '"action_result"' in line:
                    try:
                        reply = json.loads(line)
                    except Exception:
                        reply = None
                    if reply is not None and \
                            reply.get("type") == "action_result":
                        loop.call_soon_threadsafe(_resolve_rpc, reply)
                        continue
                loop.call_soon_threadsafe(queue.put_nowait, line)
        except Exception:
            pass
        loop.call_soon_threadsafe(queue.put_nowait, None)

    import threading
    threading.Thread(target=reader, daemon=True).start()
    while True:
        line = await queue.get()
        if line is None:
            break
        try:
            req = json.loads(line)
        except Exception:
            _log("bad protocol line: %s" % line[:200])
            continue
        req_type = req.get("type")
        try:
            if req_type == "load_all":
                _send(await _load_all())
            elif req_type == "command":
                _send(await _handle_command(req))
            elif req_type == "hotaru_compat":
                _send(await _handle_hotaru_compat(req))
            elif req_type == "watcher":
                _send(await _handle_watcher(req))
            elif req_type == "event":
                _send(await _handle_event(req))
            elif req_type == "eval":
                _send(await _handle_eval(req))
            elif req_type == "set_prefix":
                _send(await _handle_set_prefix(req))
            elif req_type == "set_language":
                _send(await _handle_set_language(req))
            elif req_type == "inline":
                _send(await _handle_inline(req))
            elif req_type == "callback":
                _send(await _handle_callback(req))
            elif req_type == "chosen":
                _send(await _handle_chosen(req))
            elif req_type == "meta":
                _commands = sorted(set(_STATE.commands)
                                   | set(_STATE.aliases)
                                   | {e["name"] for e in
                                      _STATE.regex_commands})
                _events = sorted({e["event_type"] for e in
                                  _STATE.event_handlers})
                _send(_meta_payload(_commands, _events, []))
            elif req_type == "ping":
                _send({"type": "result", "text": "pong", "html": "pong",
                       "results": ["pong"], "actions": []})
            elif req_type == "shutdown":
                break
            else:
                _log("unknown request type: %r" % req_type)
                _send(_empty_result())
        except Exception:
            _log("request %s failed:\n%s" % (req_type,
                                             traceback.format_exc()))
            if req_type == "load_all":
                _send({"type": "ready", "commands": [], "modules": [],
                       "errors": ["sidecar load_all crashed"]})
            else:
                _send(_empty_result())
    for task in _STATE.loop_tasks:
        task.cancel()
    # The stdin reader thread blocks interpreter shutdown; exit hard.
    os._exit(0)


if __name__ == "__main__":
    asyncio.run(_main())
"##;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_requests_have_expected_shape() {
        assert_eq!(req_load_all(), json!({"type": "load_all"}));
        assert_eq!(req_ping(), json!({"type": "ping"}));
        let cmd = req_command("echo", "hi there", ".echo hi there", 555, 777);
        assert_eq!(cmd["type"], "command");
        assert_eq!(cmd["name"], "echo");
        assert_eq!(cmd["args"], "hi there");
        assert_eq!(cmd["text"], ".echo hi there");
        assert_eq!(cmd["chat_id"], 555);
        assert_eq!(cmd["sender_id"], 777);
        assert_eq!(cmd["outgoing"], true);
        let watch = req_watcher("hello", -100123, 888, false);
        assert_eq!(watch["type"], "watcher");
        assert_eq!(watch["text"], "hello");
        assert_eq!(watch["chat_id"], -100123);
        assert_eq!(watch["sender_id"], 888);
        assert_eq!(watch["outgoing"], false);
        let cmd_extra = req_command_extra(
            "probe", "", ".probe", 555, 777, 10,
            &json!({"media": {"kind": "photo", "id": 42},
                    "entities": [{"type": "bold", "offset": 0,
                                  "length": 6}],
                    "chat_id": 1, "outgoing": false}),
        );
        assert_eq!(cmd_extra["media"]["kind"], "photo");
        assert_eq!(cmd_extra["entities"][0]["type"], "bold");
        // Core fields win over extra; outgoing comes from extra.
        assert_eq!(cmd_extra["chat_id"], 555);
        assert_eq!(cmd_extra["message_id"], 10);
        assert_eq!(cmd_extra["outgoing"], false);
        let event = req_event(
            "deleted",
            &json!({"deleted_ids": [5, 6], "channel_id": 999}),
        );
        assert_eq!(event["type"], "event");
        assert_eq!(event["event_type"], "deleted");
        assert_eq!(event["deleted_ids"], json!([5, 6]));
        let eval = req_eval("1+1", &json!({"chat_id": 555}));
        assert_eq!(eval["type"], "eval");
        assert_eq!(eval["code"], "1+1");
        // Every request must be a single JSON line.
        for req in [req_load_all(), req_ping(), cmd, watch, cmd_extra, event, eval] {
            let line = serde_json::to_string(&req).unwrap();
            assert!(!line.contains('\n'));
            let back: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(back, req);
        }
    }

    #[test]
    fn protocol_responses_classify_and_extract() {
        let ready: Value = serde_json::from_str(
            r#"{"type":"ready","commands":["echo","hello"],"modules":["Echo"],"errors":["broken.py: RuntimeError: boom"]}"#,
        )
        .unwrap();
        assert_eq!(classify(&ready), Msg::Ready);
        assert_eq!(str_array(&ready, "commands"), vec!["echo", "hello"]);
        assert_eq!(str_array(&ready, "modules"), vec!["Echo"]);
        assert_eq!(str_array(&ready, "errors").len(), 1);
        assert!(str_array(&ready, "missing").is_empty());

        let result: Value = serde_json::from_str(
            r#"{"type":"result","text":"hi","html":"<b>hi</b>","results":["<b>hi</b>","two"],"actions":[]}"#,
        )
        .unwrap();
        assert_eq!(classify(&result), Msg::Result);
        assert_eq!(result_html(&result).as_deref(), Some("<b>hi</b>"));
        assert_eq!(result_texts(&result), vec!["<b>hi</b>", "two"]);

        let empty: Value =
            serde_json::from_str(r#"{"type":"result","text":"","html":"","results":[]}"#)
                .unwrap();
        assert_eq!(result_html(&empty), None);
        assert!(result_texts(&empty).is_empty());

        let log: Value =
            serde_json::from_str(r#"{"type":"log","text":"loaded 1 module"}"#).unwrap();
        assert_eq!(classify(&log), Msg::Log("loaded 1 module".to_string()));
        assert_eq!(classify(&json!({"type": "nope"})), Msg::Other);
        assert_eq!(classify(&json!({})), Msg::Other);
    }

    #[test]
    fn resolve_modules_dir_prefers_modules_loaded_subdir() {
        let base = std::env::temp_dir().join(format!(
            "rcub_pymodules_resolve_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        assert_eq!(resolve_modules_dir(&base), base);
        std::fs::create_dir_all(base.join("modules_loaded")).unwrap();
        assert_eq!(resolve_modules_dir(&base), base.join("modules_loaded"));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn sidecar_script_covers_mcub_and_hikka_surface() {
        for marker in [
            // Startup-cost guards: lazy real telethon, langpack
            // JSON cache, batched deps scan, deferred callbacks.
            "class _LogStream(io.TextIOBase):",
            "def fileno(self):",
            "class _LazyTelethonModule",
            "def _load_real_telethon",
            "def _langpack_cache_file",
            "def _scan_module_deps",
            "def _flush_callbacks",
            "class ModuleBase",
            "class HikkaModule",
            "class ModuleConfig",
            "class Boolean",
            "class Choice",
            "class Hidden",
            "def mcub_command",
            "def mcub_watcher",
            "def mcub_inline",
            "def mcub_callback",
            "sec_owner",
            "sec_sudo",
            "sec_support",
            "class SecurityChecker",
            "def _resolve_allow_user",
            "def _get_commands",
            "def _get_callback_handlers",
            "config_complete",
            "on_dlmod",
            "SelfUnload",
            "def get_prefixes",
            "def get_string",
            "async def animate",
            "sec_group_owner",
            "core.lib.loader.module_base",
            "rcub_modules.loaded",
            "_ui_texts",
            "async def db_get",
            "async def send_message",
            "async def get_me",
            "def iter_messages",
            "\"load_all\"",
            "\"command\"",
            "\"watcher\"",
            "\"ping\"",
            "\"ready\"",
            "\"result\"",
            "\"log\"",
            "\"chosen\"",
            "class _RichButtonFactory",
            "def _register_input_temp",
            "async def _asset_channel",
            "async def get_permissions",
            "async def send_animation",
            "_RAW_FIELDS",
            "premium_emoji",
            "parse_mode",
            "media_kind",
            "allow_user",
            "\"event\"",
            "\"eval\"",
            "\"set_language\"",
            "class _ChatAction",
            "def _register_event_handler",
            "def _serialize_rich_message",
            "def get_module_strings",
            "core.langpacks",
            "PageBlockParagraph",
            "_EVENT_BUILDERS",
            "class Screen",
            "_PIP_TO_IMPORTS[_norm_dist(\"Pillow\")] = [\"PIL\"]",
            "elys.database",
            "register_elys_compat",
            "class InlineCall(InlineMessage):",
            "class InlineQuery(InlineMessage):",
            "def _need_update",
            "def _ratelimit",
            "class ConfigCategory(Group):",
            "ataraxia.loader",
            "ataraxia.inline.screens",
            "register_dragon_compat",
            "modules_help",
            "hotaru_sdk",
            "core_inline.handlers",
            "def register_taps",
            "async def show",
        ] {
            assert!(SIDECAR_PY.contains(marker)
                || COMPAT_FILES.iter().any(|(_, c)| c.contains(marker)),
                "script missing {marker}");
        }
    }

    #[test]
    fn outputs_carry_spec_and_button_kinds() {
        let result: Value = serde_json::from_str(
            r#"{"type":"result","outputs":[{
                "kind":"reply","chat_id":5,"text":"hi","raw_text":"**hi**",
                "html":"**hi**","parse_mode":"markdown",
                "entities":[{"type":"bold","offset":0,"length":2}],
                "premium_emoji":[{"document_id":9,"offset":0,"length":2}],
                "reply_to":{"msg_id":7,"top_id":3},
                "link_preview":false,"silent":true,
                "buttons":[[{"text":"In","kind":"switch",
                             "switch_inline":"abc query","same_peer":true,
                             "align":"left","style":"primary"}],
                           {"align":"right","buttons":[
                             {"text":"P","kind":"request_phone"}]}]
            }]}"#,
        )
        .unwrap();
        let outputs = result_outputs(&result);
        assert_eq!(outputs.len(), 1);
        let out = &outputs[0];
        assert_eq!(out.kind, "reply");
        assert_eq!(out.parse_mode.as_deref(), Some("markdown"));
        assert_eq!(out.reply_to["msg_id"], 7);
        assert_eq!(out.premium_emoji[0]["document_id"], 9);
        assert_eq!(out.link_preview, Some(false));
        assert!(out.silent);
        assert_eq!(out.buttons.len(), 2);
        assert!(out.buttons[0][0].same_peer);
        assert_eq!(out.buttons[0][0].align.as_deref(), Some("left"));
        assert_eq!(out.buttons[1][0].kind.as_deref(), Some("request_phone"));
        assert_eq!(out.buttons[1][0].align.as_deref(), Some("right"));
    }

    fn python3_available() -> bool {
        std::process::Command::new("python3")
            .arg("--version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    #[tokio::test]
    async fn sidecar_loads_dispatches_and_watches() {
        if !python3_available() {
            return;
        }
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "rcub_pymodules_it_{}_{}",
            std::process::id(),
            nanos
        ));
        let modules = base.join("modules_loaded");
        std::fs::create_dir_all(&modules).unwrap();
        std::fs::write(
            modules.join("mcub_mod.py"),
            r#"
from core.lib.loader.module_base import ModuleBase, command, watcher
from core.lib.loader.module_config import ModuleConfig, ConfigValue, Choice

class McubMod(ModuleBase):
    name = "McubMod"
    config = ModuleConfig(
        ConfigValue("mode", "a", description="mode",
                    validator=Choice(choices=["a", "b"])))
    strings = {"ru": {"hi": "privet"}, "en": {"hi": "hi"}}
    _ui_texts = {"ru": {"ui": "ui-ru"}, "en": {"ui": "ui-en"}}

    @command("pmode", alias="pm")
    async def cmd_pmode(self, event):
        if event.args:
            self.config["mode"] = event.args
        await event.edit("mode=%s %s %s" % (
            self.config["mode"], self.strings["hi"], self.strings("ui")))

    @watcher(contains="watchme")
    async def on_watch(self, event):
        await event.reply("watched")
"#,
        )
        .unwrap();
        std::fs::write(
            modules.join("hikka_mod.py"),
            r#"
from .. import loader, utils, security

@loader.tds
class HikkaMod(loader.Module):
    strings = {"name": "HikkaMod", "hello": "hello {name}"}
    strings_ru = {"hello": "privet {name}"}

    def __init__(self):
        self.config = loader.ModuleConfig(
            loader.ConfigValue("greeting", "yo", "greeting",
                               validator=loader.validators.String()))

    async def client_ready(self, client, db):
        self.set("seen", 41)

    @security.owner
    async def hellocmd(self, message):
        await utils.answer(message, self.strings(
            "hello", name=self.config["greeting"]) + " " + str(self.get("seen")))
"#,
        )
        .unwrap();
        std::fs::write(modules.join("broken.py"), "raise RuntimeError('boom')\n")
            .unwrap();

        let py = PyModules::start(base.to_str().unwrap()).await.unwrap();
        assert!(base.join(".rcub_sidecar.py").exists());
        let commands = py.commands();
        for expected in ["pmode", "pm", "hello"] {
            assert!(commands.contains(&expected.to_string()),
                    "missing {expected} in {commands:?}");
        }
        assert_eq!(py.modules().len(), 2);
        assert_eq!(py.load_errors().len(), 1);
        assert!(py.ping().await);

        let out = py
            .dispatch("pmode", "", ".pmode", 555, 777)
            .await
            .expect("pmode output");
        assert!(out.contains("mode=a"), "got {out}");
        let out = py
            .dispatch("pm", "b", ".pm b", 555, 777)
            .await
            .expect("alias output");
        assert!(out.contains("mode=b"), "got {out}");
        let out = py
            .dispatch("hello", "", ".hello", 555, 777)
            .await
            .expect("hello output");
        assert!(out.contains("yo") && out.contains("41"), "got {out}");
        assert_eq!(py.dispatch("nosuch", "", ".nosuch", 555, 777).await, None);

        let watched = py.watcher("please watchme now", -100123, 888, false).await;
        assert_eq!(watched, vec!["watched".to_string()]);
        assert!(py.watcher("nothing here", -100123, 888, false).await.is_empty());

        // Config survives a reload (persisted in .rcub_db.json).
        py.reload().await.unwrap();
        let out = py
            .dispatch("pmode", "", ".pmode", 555, 777)
            .await
            .expect("pmode after reload");
        assert!(out.contains("mode=b"), "got {out}");

        drop(py);
        let _ = std::fs::remove_dir_all(&base);
    }
    #[tokio::test]
    async fn restart_caches_scan_and_compile_and_defers_hotaru() {
        if !python3_available() {
            return;
        }
        let base = temp_base("speedcache");
        let modules = base.join("modules_loaded");
        // >16 KB so the marshal compile cache engages; the
        // requires header engages the deps scan cache.
        let pad = format!("#{}\n", "x".repeat(20000));
        let make = |word: &str| format!(
            "# requires: pillow\n{pad}\
             from core.lib.loader.module_base import ModuleBase, command\n\
             class SpeedMod(ModuleBase):\n\
             \x20   name = \"SpeedMod\"\n\
             \x20   @command(\"speed\")\n\
             \x20   async def cmd_speed(self, event):\n\
             \x20       await event.edit(\"{word}\")\n");
        std::fs::write(modules.join("speed_mod.py"), make("alpha"))
            .unwrap();
        let env = vec![("RCUB_NO_PIP".to_string(), "1".to_string())];
        let start = |base: PathBuf, env: Vec<(String, String)>| async move {
            PyModules::start_with_env(
                base.to_str().unwrap(), None, env).await.unwrap()
        };
        let py = start(base.clone(), env.clone()).await;
        assert!(py.modules().contains(&"SpeedMod".to_string()),
                "modules {:?}", py.modules());
        // No installed .hmod modules: Hotaru compat is deferred,
        // not exec'd into the registry at startup.
        assert!(!py.modules().contains(&"Hotaru".to_string()));
        let out = py.dispatch("speed", "", ".speed", 555, 777)
            .await.expect("speed output");
        assert!(out.contains("alpha"), "got {out}");
        assert!(base.join(".rcub_scan_cache.json").exists());
        let marshal_count = std::fs::read_dir(base.join(".rcub_pycache"))
            .map(|entries| entries.flatten()
                .filter(|e| e.file_name().to_string_lossy()
                    .ends_with(".marshal"))
                .count())
            .unwrap_or(0);
        assert_eq!(marshal_count, 1);
        let stamp = std::fs::read_to_string(
            base.join(".rcub_sidecar.stamp")).unwrap();
        assert!(stamp.starts_with("v3,"), "stamp {stamp}");
        drop(py);
        // Warm restart: scan + compile come from the caches.
        let py = start(base.clone(), env.clone()).await;
        let out = py.dispatch("speed", "", ".speed", 555, 777)
            .await.expect("speed warm output");
        assert!(out.contains("alpha"), "got {out}");
        drop(py);
        // Same-size edit: the sha256-keyed compile cache must not
        // serve the previous generation.
        std::fs::write(modules.join("speed_mod.py"), make("omega"))
            .unwrap();
        let py = start(base.clone(), env).await;
        let out = py.dispatch("speed", "", ".speed", 555, 777)
            .await.expect("speed edited output");
        assert!(out.contains("omega"), "got {out}");
        drop(py);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn elys_compat_loads_upstream_module_surface() {
        if !python3_available() {
            return;
        }
        let base = temp_base("elys");
        let modules = base.join("modules_loaded");
        // ZavozDevs/Elys module patterns (elys/modules/*.py):
        // relative loader/utils/main/security/translations/version/
        // emojis, inline.types, database, inline.form, utils.rich;
        // absolute elys.inline.* / elys.database; elystl types.
        std::fs::write(
            modules.join("elys_mod.py"),
            r#"
from .. import loader, utils, main, security, translations, version, emojis
from ..inline.types import InlineCall, BotInlineCall, BotInlineMessage
from ..types import ElysReplyMarkup
from ..security import DEFAULT_PERMISSIONS, SecurityGroup
from ..loader import LOADED_MODULES_PATH
from ..version import __version__
from ..database import Database
from ..inline.form import Form
from ..utils.rich import rich_message_to_html
from elys.inline.gallery import Gallery
from elys.inline.list import List
from elys.inline.core import InlineManager, BotUpdateType
from elys.database import Database as AbsDatabase
from elystl.tl.types import Message
import elystl

@loader.tds
class ElysMod(loader.Module):
    strings = {"name": "ElysMod", "hi": "hi {}"}
    strings_ru = {"hi": "privet {}"}

    def __init__(self):
        self.config = loader.ModuleConfig(
            loader.ConfigCategory(
                "cat",
                loader.ConfigValue("greeting", "yo", "greeting",
                                   validator=loader.validators.String()),
                doc="category"),
            loader.ConfigValue("count", 3, "count",
                               validator=loader.validators.Integer(minimum=1)))

    @loader.command()
    @loader.ratelimit
    async def elyscmd(self, message: Message):
        db = Database(self._client)
        db.set("ElysMod", "k", 41)
        same = db is AbsDatabase(None) and db.get("ElysMod", "k") == 41
        await utils.answer(message, "elys:%s:%s:%s:%s:%s:%s" % (
            ".".join(map(str, __version__)), same,
            utils.validate_html("<b>x</b><script>y</script>"),
            utils.remove_emoji("a\U0001F600b"),
            utils.get_lang_flag("ru"),
            self.config["greeting"]))

    @loader.command()
    @loader.ratelimit(5)
    async def elysformcmd(self, message):
        markup = self.inline.generate_markup(markup_obj=[
            [{"text": "go", "callback": self._go, "args": (7,)},
             {"text": "site", "url": "https://example.com",
              "style": "primary", "emoji_id": "123"}],
            [{"text": "close", "action": "close"}]])
        form = await self.inline.form(
            "formtext", message, reply_markup=markup, force_me=True)
        await utils.answer(message, "form:%s:%s" % (
            bool(form), self.inline.sanitise_text(
                "<emoji id=1>x</emoji>y")))

    async def _go(self, call: InlineCall, value):
        await call.answer("went %s" % value)

    @loader.command()
    async def elysgallerycmd(self, message):
        ok = await self.inline.gallery(
            message=message,
            next_handler=["https://example.com/1.jpg",
                          "https://example.com/2.jpg"],
            caption=["one", "two"], force_me=True)
        await utils.answer(message, "gallery:%s" % bool(ok))

    @loader.command()
    async def elyslistcmd(self, message):
        ok = await self.inline.list(
            message, ["a", "b", "c", "d", "e", "f"])
        await utils.answer(message, "list:%s" % bool(ok))

    @loader.command()
    async def elysutilscmd(self, message):
        await utils.answer(message, "utils:%s:%s:%s:%s:%s" % (
            utils.get_args_bool(message),
            utils.check_url("https://x.y"),
            utils.escape_quotes('<a "b">'),
            utils.get_topic(message), main.elys.ready.is_set()))

    @loader.need_update("callback_query")
    async def on_bot_update(self, call):
        self.set("bot_update", (self.get("bot_update") or 0) + 1)

    @loader.inline_handler()
    async def elys_inline_handler(self, query):
        await query.answer([query.builder.article(
            title="t", text="article-text")])
"#,
        )
        .unwrap();
        let py = PyModules::start(base.to_str().unwrap()).await.unwrap();
        assert!(base.join("compats/elys/compat.py").exists());
        assert!(py.load_errors().is_empty(),
                "errors: {:?}", py.load_errors());
        for expected in ["elys", "elysform", "elysgallery",
                         "elyslist", "elysutils"] {
            assert!(py.commands().contains(&expected.to_string()),
                    "missing {expected} in {:?}", py.commands());
        }
        let out = py.dispatch("elys", "", ".elys", 555, 777)
            .await.expect("elys dead");
        assert!(out.contains("elys:2.4.20:True:"), "got {out}");
        assert!(out.contains("<b>x</b>y:ab:"), "got {out}");
        assert!(out.contains(":yo"), "got {out}");
        let outputs = py.dispatch_full(
            "elysform", "", ".elysform", 555, 777, 10).await
            .expect("elysform outputs");
        let form = outputs.iter()
            .find(|o| o.kind == "inline_form")
            .expect("inline form output");
        assert_eq!(form.buttons.len(), 2, "got {form:?}");
        assert_eq!(form.buttons[0][1].url.as_deref(),
                   Some("https://example.com"));
        let token = form.buttons[0][0].data.clone()
            .expect("callback token");
        let pressed = py.callback(&token, 555, 777, 10, None).await;
        assert!(pressed.iter().any(|o| o.kind == "callback_answer"
            && o.text.contains("went 7")), "got {pressed:?}");
        for (cmd, want) in [
            ("elysgallery", "one"),
            ("elyslist", "list:True"),
        ] {
            let out = py.dispatch(cmd, "", &format!(".{cmd}"), 555, 777)
                .await.unwrap_or_else(|| panic!("{cmd} dead"));
            assert!(out.contains(want), "{cmd}: got {out}");
        }
        let out = py.dispatch(
            "elysutils", "on off maybe", ".elysutils on off maybe",
            555, 777).await.expect("elysutils dead");
        assert!(out.contains("utils:[True, False]:True:"),
                "got {out}");
        assert!(out.contains(":None:True"), "got {out}");
        let articles = py.inline("elys", 555, 777).await;
        assert!(articles.iter().any(|o| o.html.contains("article-text")),
                "got {articles:?}");
        drop(py);
        // Database writes persist across sidecar restart.
        let db_text = std::fs::read_to_string(base.join(".rcub_db.json"))
            .unwrap_or_default();
        assert!(db_text.contains("\"k\": 41"), "db: {db_text}");
        assert!(db_text.contains("bot_update"), "db: {db_text}");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn pixelazer_compat_loads_username_color_surface() {
        if !python3_available() {
            return;
        }
        let base = temp_base("pixelazer");
        let modules = base.join("modules_loaded");
        // UsernameColor (@pixelazer_modules) surface: pixelazer is a
        // userbot framework, not a pip package.
        std::fs::write(
            modules.join("UsernameColor.py"),
            r#"
from herokutl.tl.types import Message
from pixelazertl.tl.types import Message as PixelMessage
from pixelazer import loader, utils
from pixelazer.inline.types import InlineCall

@loader.tds
class UsernameColor(loader.Module):
    strings = {"name": "UsernameColor", "hi": "hi {}"}
    strings_ru = {"hi": "privet {}"}

    def __init__(self):
        self.config = loader.ModuleConfig(
            loader.ConfigValue(
                "show_hash_info", True, lambda: "hash",
                validator=loader.validators.Boolean()),
            loader.ConfigValue(
                "default_min_len", 8, lambda: "min",
                validator=loader.validators.Integer(minimum=5, maximum=32)))

    @loader.command(alias="uc")
    async def ucolorcmd(self, message: Message):
        await utils.answer(message, "ucolor:" + utils.escape_html(
            " ".join(utils.get_args(message))))

    @loader.command(alias="ucg")
    async def ucolorgencmd(self, message: Message):
        value = await utils.run_sync(lambda: self.config["default_min_len"])
        await utils.answer(message, "ucolorgen:%s" % value)

    @loader.command(alias="ucl")
    async def ucolorlistcmd(self, message: Message):
        await utils.answer(message, "ucolorlist")
"#,
        )
        .unwrap();
        let py = PyModules::start(base.to_str().unwrap()).await.unwrap();
        assert!(base.join("compats/pixelazer/compat.py").exists());
        assert!(py.load_errors().is_empty(), "errors: {:?}", py.load_errors());
        for expected in ["ucolor", "ucolorgen", "ucolorlist",
                         "uc", "ucg", "ucl"] {
            assert!(py.commands().contains(&expected.to_string()),
                    "missing {expected} in {:?}", py.commands());
        }
        for (cmd, args, want) in [
            ("ucolor", "durov", "ucolor:durov"),
            ("uc", "durov", "ucolor:durov"),
            ("ucolorgen", "", "ucolorgen:8"),
            ("ucg", "", "ucolorgen:8"),
            ("ucolorlist", "", "ucolorlist"),
            ("ucl", "", "ucolorlist"),
        ] {
            let out = py.dispatch(cmd, args, &format!(".{cmd} {args}"), 555, 777)
                .await.unwrap_or_else(|| panic!("{cmd} dead"));
            assert!(out.contains(want), "{cmd}: got {out}");
        }
        drop(py);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn pixelazer_compat_full_surface() {
        if !python3_available() {
            return;
        }
        let base = temp_base("pixelazer-full");
        let modules = base.join("modules_loaded");
        // Full pixelazer tree: every documented submodule imports,
        // libraries is real, unknown submodules are honest errors,
        // watcher + inline handler + config facade all register.
        std::fs::write(
            modules.join("PixelFull.py"),
            r#"
from pixelazer import loader, utils, security, validators, types
from pixelazer import inline, geek, translations, main, version
from pixelazer import libraries
from pixelazer.inline.types import InlineCall
from pixelazer.libraries import import_lib, Library

try:
    import pixelazer.no_such_thing
    HONEST = "stub"
except ImportError:
    HONEST = "import-error"

@loader.tds
class PixelFull(loader.Module):
    strings = {"name": "PixelFull"}

    def __init__(self):
        self.config = loader.ModuleConfig(
            loader.ConfigValue(
                "mode", "a", lambda: "mode",
                validator=loader.validators.Choice(["a", "b"])))

    async def client_ready(self, client, db):
        self._ready = True

    @loader.command(alias="pf")
    async def pixelfullcmd(self, message):
        missing = self.config["nope"]
        await utils.answer(message, "pf:%s:%s:%s:%s" % (
            HONEST, missing, self.config["mode"],
            callable(import_lib) and Library is not None))

    @loader.watcher()
    async def watcher(self, message):
        pass

    @loader.inline_handler()
    async def inline_handler(self, query):
        pass
"#,
        )
        .unwrap();
        let py = PyModules::start(base.to_str().unwrap()).await.unwrap();
        assert!(py.load_errors().is_empty(), "errors: {:?}", py.load_errors());
        for expected in ["pixelfull", "pf"] {
            assert!(py.commands().contains(&expected.to_string()),
                    "missing {expected} in {:?}", py.commands());
        }
        let out = py.dispatch("pf", "", ".pf", 555, 777).await
            .expect("pf dead");
        assert!(out.contains("pf:import-error:None:a:True"),
                "got {out}");
        drop(py);
        let _ = std::fs::remove_dir_all(&base);
    }


    #[tokio::test]
    async fn media_caption_never_event_repr() {
        if !python3_available() { return; }
        std::env::set_var("RCUB_NO_PIP", "1");
        let base = temp_base("caption");
        let modules = base.join("modules_loaded");
        // MCUB: reply text is the inner message object, file attached.
        std::fs::write(modules.join("cap_mcub.py"), r#"
from core.lib.loader.module_base import ModuleBase, command
class CapMcub(ModuleBase):
    name = "CapMcub"
    @command("capmcub")
    async def cmd(self, event):
        await event.reply(event.message,
                          file="https://example.com/cat.gif")
        await event.reply(str(event.message))
"#).unwrap();
        // Hikka: answer_file caption is the message object.
        std::fs::write(modules.join("cap_hikka.py"), r#"
from .. import loader, utils
@loader.tds
class CapHikka(loader.Module):
    strings = {"name": "CapHikka"}
    async def caphikkacmd(self, message):
        await utils.answer_file(
            message, "https://example.com/cat.gif",
            caption=message.message)
        await utils.answer(message, message.message)
"#).unwrap();
        // Ataraxia (xcdn shape): client.send_file caption=event.
        std::fs::write(modules.join("cap_ataraxia.py"), r#"
from ataraxia import loader, utils
@loader.tds
class CapAtaraxia(loader.Module):
    strings = {"name": "CapAtaraxia"}
    async def capataraxiacmd(self, message):
        await self.client.send_file(
            message.chat_id, "https://example.com/cat.gif",
            caption=message)
        await message.reply(message.message,
                            file="https://example.com/cat.gif")
"#).unwrap();
        // Tetko: reply with file, text is inner message.
        std::fs::write(modules.join("cap_tetko.py"), r#"
from core.tetko import Module, command
class CapTetko(Module):
    name = "CapTetko"
    version = "1.0.0"
    author = "@tetko"
    description = "cap"
    @command(name="captetko", description="cap")
    async def cmd(self, event):
        await event.reply(event.message,
                          file="https://example.com/cat.gif")
"#).unwrap();
        // Dragon (pyrogram): reply_animation caption=message.
        std::fs::write(modules.join("cap_dragon.py"), r#"
from pyrogram import Client, filters
from utils.misc import modules_help, prefix
@Client.on_message(filters.command("capdragon", prefix) & filters.me)
async def cap_dragon(client, message):
    await client.send_animation(
        message.chat.id, "https://example.com/cat.gif",
        caption=message)
modules_help["capdragon"] = {"capdragon": "cap"}
"#).unwrap();
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let py = PyModules::start_with_handler(
            base.to_str().unwrap(), Some(fake_handler(Arc::clone(&seen))))
            .await.unwrap();
        assert!(py.load_errors().is_empty(),
                "errors: {:?}", py.load_errors());
        for cmd in ["capmcub", "caphikka", "capataraxia",
                    "captetko", "capdragon"] {
            let outs = py.dispatch_full(
                cmd, "", &format!(".{cmd}"), -1003716240073, 777, 10)
                .await.unwrap_or_else(|| panic!("{cmd} dead"));
            for out in &outs {
                assert!(!out.html.contains("Event(text="),
                        "{cmd} caption repr: {out:?}");
                assert!(!out.text.contains("Event(text="),
                        "{cmd} caption repr: {out:?}");
            }
        }
        let actions = seen.lock().unwrap().clone();
        for action in &actions {
            assert!(!action.to_string().contains("Event(text="),
                    "action caption repr: {action}");
        }
        assert!(actions.iter().any(|a|
            a.get("kind").and_then(Value::as_str) == Some("send_file")),
            "no send_file action: {actions:?}");
        drop(py);
        let _ = std::fs::remove_dir_all(&base);
    }


    #[tokio::test]
    async fn loop_kernel_pillow_and_store_regressions() {
        if !python3_available() { return; }
        std::env::set_var("RCUB_NO_PIP", "1");
        let base = temp_base("loop-pillow");
        let modules = base.join("modules_loaded");
        std::fs::write(modules.join("loop_mod.py"), r#"
from core.lib.loader.module_base import ModuleBase, command, loop
from core.lib.loader.module_config import ModuleConfig, ConfigValue, Choice

class LoopMod(ModuleBase):
    name = "LoopMod"
    config = ModuleConfig(
        ConfigValue("mode", validator=Choice(choices=["a", "b"])),
        ConfigValue("tags", ["x"]))
    seen = []

    @loop(interval=3600, autostart=False)
    async def heartbeat(self):
        LoopMod.seen.append("class-loop")

    @command("loopcheck")
    async def cmd(self, event):
        self.config["tags"].append("y")
        await event.edit("mode=%s tags=%s" % (
            self.config["mode"], self.config["tags"]))
"#).unwrap();
        std::fs::write(modules.join("kernel_loop.py"), r#"
from core.lib.loader.module_base import register, command

STATE = {"kernel": None, "runs": 0}

@register.loop(interval=3600, autostart=False)
async def heartbeat(kernel):
    STATE["kernel"] = kernel
    STATE["runs"] += 1

@command("kernelloop")
async def cmd(event):
    await heartbeat.func(None)
    heartbeat.start()
    heartbeat.stop()
    await event.edit("kernel=%s runs=%s start=%s" % (
        STATE["kernel"] is not None, STATE["runs"],
        callable(getattr(heartbeat, "start", None))))
"#).unwrap();
        std::fs::write(modules.join("db_mod.py"), r#"
from .. import loader, utils
@loader.tds
class DbMod(loader.Module):
    strings = {"name": "DbMod"}
    async def dbcheckcmd(self, message):
        self.db.set("DbMod", "chats", {123: "a", -100999: "b"})
        chats = self.db.get("DbMod", "chats")
        self.db.set("DbMod", "blob", b"hi")
        bucket = self.db["DbMod"]
        bucket.update({"extra": 1})
        popped = bucket.pop("extra")
        await utils.answer(message, "int=%s blob=%s pop=%s" % (
            chats.get(123), self.db.get("DbMod", "blob"), popped))
"#).unwrap();
        std::fs::write(modules.join("tetko_cfg.py"), r#"
from core.tetko import Module, command, watcher, callback, loop
class TetkoCfg(Module):
    name = "TetkoCfg"
    version = "1.0.0"
    author = "@tetko"
    description = "cfg"
    config = {"greeting": "hi", "n": 1}
    @command(name="tetcfg", description="cfg")
    async def cmd(self, event):
        self.config["n"] = 99
        self.cfg.delete("greeting")
        await event.edit("n=%s greet=%s" % (
            self.cfg.get("n"), self.cfg.get("greeting")))
    @watcher(only_pm=True)
    async def watch(self, event):
        pass
    @callback(pattern="foo:")
    async def cb(self, event):
        pass
    @loop(5)
    async def tick(self):
        pass
"#).unwrap();
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let py = PyModules::start_with_handler(
            base.to_str().unwrap(), Some(fake_handler(Arc::clone(&seen))))
            .await.unwrap();
        assert!(py.load_errors().is_empty(),
                "errors: {:?}", py.load_errors());
        for (cmd, want) in [
            ("loopcheck", "mode=a tags=['x', 'y']"),
            ("kernelloop", "kernel=True runs=1 start=True"),
            ("dbcheck", "int=a blob=b'hi' pop=1"),
            ("tetcfg", "n=99 greet=None"),
        ] {
            let out = py.dispatch(cmd, "", &format!(".{cmd}"), 555, 777)
                .await.unwrap_or_else(|| panic!("{cmd} dead"));
            assert!(out.contains(want), "{cmd}: got {out}");
        }
        drop(py);
        let _ = std::fs::remove_dir_all(&base);
    }


    #[tokio::test]
    async fn audit_regressions_all_compats() {
        if !python3_available() { return; }
        std::env::set_var("RCUB_NO_PIP", "1");
        let base = temp_base("audit-regressions");
        let modules = base.join("modules_loaded");
        // mcub: edit buttons-only keeps text, config dict protocol,
        // watcher only_inline, long callback owner-only
        std::fs::write(modules.join("audit_mcub.py"), r#"
from core.lib.loader.module_base import ModuleBase, command, watcher
from core.lib.loader.module_config import ModuleConfig, ConfigValue
class AuditMcub(ModuleBase):
    name = "AuditMcub"
    config = ModuleConfig(ConfigValue("a", 1), ConfigValue("b", 2))
    @command("auditmcub")
    async def cmd(self, event):
        await event.edit("keepme")
        await event.edit(buttons=[{"text": "x", "data": "y" * 100}])
        popped = self.config.pop("a")
        del self.config["b"]
        self.config.update(a=5)
        await event.reply("pop=%s a=%s b=%s" % (
            popped, self.config["a"], self.config["b"]))
    @watcher(only_inline=True)
    async def watch(self, event):
        await event.reply("inline-watcher")
"#).unwrap();
        // hikka: utils.answer file buttons/parse_mode, db.pointer kw
        std::fs::write(modules.join("audit_hikka.py"), r#"
from .. import loader, utils
@loader.tds
class AuditHikka(loader.Module):
    strings = {"name": "AuditHikka"}
    async def audithikkacmd(self, message):
        ptr = self.db.pointer("items", default=[])
        ptr.append("z")
        await utils.answer(message, "cap", file=b"img",
                           reply_markup=[[{"text": "go",
                                           "data": "go"}]],
                           parse_mode="markdown")
        await utils.answer(message, "ptr=%s" % list(ptr))
"#).unwrap();
        // dragon: InputMedia, video_note filter, copy entities
        std::fs::write(modules.join("audit_dragon.py"), r#"
from pyrogram import Client, filters
from pyrogram.types import InputMediaPhoto, InputMediaDocument
from utils.misc import modules_help
modules_help["AuditDragon"] = {"auditdragon": "check"}
@Client.on_message(filters.command("auditdragon", prefixes=".") & filters.me)
async def auditdragon(client, message):
    item = InputMediaPhoto(b"a", caption="cap A", has_spoiler=True)
    await client.send_media_group(
        message.chat.id,
        [item, InputMediaDocument(b"b", caption="cap B")])
    await message.reply("dragon ok %s %s" % (
        item.caption, hasattr(filters, "video_note")))
"#).unwrap();
        // telethon: raw markup buttons, media object resend, ttl
        std::fs::write(modules.join("audit_telethon.py"), r#"
import datetime
from core.lib.loader.module_base import ModuleBase, command
class AuditTelethon(ModuleBase):
    name = "AuditTelethon"
    @command("audittelethon")
    async def cmd(self, event):
        await self.client.send_file(
            event.chat_id, memoryview(b"data"), caption="mv",
            ttl=datetime.timedelta(seconds=60))
        await event.reply("telethon ok")
"#).unwrap();
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let py = PyModules::start_with_handler(
            base.to_str().unwrap(), Some(fake_handler(Arc::clone(&seen))))
            .await.unwrap();
        assert!(py.load_errors().is_empty(),
                "errors: {:?}", py.load_errors());
        for (cmd, want) in [
            ("auditmcub", "pop=1 a=5 b=2"),
            ("audithikka", "ptr=['z']"),
            ("auditdragon", "dragon ok cap A True"),
            ("audittelethon", "telethon ok"),
        ] {
            let out = py.dispatch(cmd, "", &format!(".{cmd}"), 555, 777)
                .await.unwrap_or_else(|| panic!("{cmd} dead"));
            assert!(out.contains(want), "{cmd}: got {out}");
            assert!(!out.contains("Event(text="), "{cmd}: {out}");
        }
        let _ = seen;
        drop(py);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn tetko_compat_full_surface() {
        if !python3_available() {
            return;
        }
        let base = temp_base("tetko-full");
        let modules = base.join("modules_loaded");
        // Canonical tetko-compat 0.9.1 module (docs/en/modules.md
        // full example shape) + every documented surface: cfg, db,
        // watcher, callback, loop, rate_limit both orders,
        // only_for, inline make_button/edit, kernel/context/
        // registry, shell/ui, exceptions, honest unknown submodule.
        std::fs::write(
            modules.join("TetkoFull.py"),
            r#"
# requires: tetko
from core.tetko import Module, command, watcher, callback, loop
from core.tetko import db_get, db_set, db_del, db_list, db_clear
from core.tetko import shell, ui, Context, Registry, Command
from core.tetko import ModuleConfig, Inline, InlineManager
from core.tetko.decorators import rate_limit
from core.tetko.exceptions import TetkoError, ModuleLoadError
from core.tetko.version_utils import check_compat, parse_version
from core.version import __version__ as kernel_version

try:
    import core.tetko.no_such_thing
    HONEST = "stub"
except ImportError:
    HONEST = "import-error"

class TetkoFull(Module):
    name = "TetkoFull"
    __compat__ = "0.9.1"
    version = "1.2.3"
    author = "@tetko"
    description = {"ru": "Tetko full ru", "en": "Tetko full en"}
    config = {"greeting": "Hello!", "threshold": 5}

    async def on_load(self):
        if db_get(self.name, "counter") is None:
            db_set(self.name, "counter", 0)
        self._loaded_flag = True

    @command(name="thello", aliases=["thi"], description="Say hi")
    async def hello_cmd(self, event, args):
        name = " ".join(args) if args else "world"
        await event.edit("thello:%s, %s!:%s:%s:%s" % (
            self.cfg.get("greeting"), name, HONEST,
            check_compat("0.9.1", "0.9.1"), kernel_version))

    @command(name="tcfg", description={"ru": "Cfg ru", "en": "Cfg en"})
    async def cfg_cmd(self, event):
        self.cfg.set("threshold", 10)
        self.cfg["extra"] = [1, 2]
        await event.edit("tcfg:%s:%s:%s:%s" % (
            self.cfg.get("threshold"), self.cfg["extra"],
            "extra" in self.cfg, self.cfg.all()["greeting"]))
        self.cfg.delete("extra")

    @command(name="tdb", description="Db")
    @rate_limit(count=10, seconds=60, ignore_owner=True)
    async def db_cmd(self, event):
        count = db_get(self.name, "counter", 0) + 1
        db_set(self.name, "counter", count)
        db_set(self.name, "tmp", 1)
        gone = db_del(self.name, "tmp")
        await event.edit("tdb:%s:%s:%s" % (
            count, gone, sorted(db_list(self.name).keys())))

    @rate_limit(count=1, seconds=60, ignore_owner=False)
    @command(name="trate", description="Rate")
    async def rate_cmd(self, event):
        await event.edit("trate:ok")

    @command(name="towner", only_for="owner", description="Owner")
    async def owner_cmd(self, event):
        await event.edit("towner:%s:%s:%s" % (
            self.kernel.context.prefix,
            self.kernel.registry.find_command("thello").name,
            self.kernel.registry.modules_count >= 1))

    @command(name="tmenu", description="Menu")
    async def menu_cmd(self, event, args):
        buttons = [[
            self.kernel.inline.make_button("Click", self._on_click),
            {"label": "edit", "kind": "switch_current",
             "query": "key "},
        ]]
        await self.kernel.inline.edit(event, "Menu", buttons)

    async def _on_click(self, event):
        await self.kernel.inline.edit(event, "Clicked", [])

    @command(name="tshell", description="Shell")
    async def shell_cmd(self, event):
        await event.edit(shell.wrap(["  status     ok"],
                                    cmd="tshell"), parse_mode="html")

    @watcher()
    async def on_message(self, event):
        if (event.raw_text or "") == "tetko-watch":
            await event.reply("twatch:seen")

    @callback()
    async def on_button(self, event):
        data = event.data.decode() if isinstance(event.data, bytes) \
            else event.data
        if data == "tetko-btn":
            await event.answer("tcallback:clicked")

    @loop(interval=3600, autostart=True)
    async def every_hour(self):
        self.log.debug("tick")
"#,
        )
        .unwrap();
        let py = PyModules::start(base.to_str().unwrap()).await.unwrap();
        assert!(base.join("compats/tetko/compat.py").exists());
        assert!(py.load_errors().is_empty(), "errors: {:?}", py.load_errors());
        for expected in ["thello", "thi", "tcfg", "tdb", "trate",
                         "towner", "tmenu", "tshell"] {
            assert!(py.commands().contains(&expected.to_string()),
                    "missing {expected} in {:?}", py.commands());
        }
        let meta = py.module_meta().into_iter()
            .find(|m| m.name == "TetkoFull")
            .expect("TetkoFull meta");
        assert_eq!(meta.framework, "tetko");
        assert_eq!(meta.author, "@tetko");
        assert_eq!(meta.version, "1.2.3");
        assert!(meta.description.contains("Tetko full"),
                "desc: {}", meta.description);
        for (cmd, args, want) in [
            ("thello", "durov",
             "thello:Hello!, durov!:import-error:True:0.0.10.0"),
            ("thi", "", "thello:Hello!, world!"),
            ("tcfg", "", "tcfg:10:[1, 2]:True:Hello!"),
            ("tdb", "", "tdb:1:True:['counter']"),
            ("towner", "", "towner:.:thello:True"),
        ] {
            let out = py.dispatch(cmd, args, &format!(".{cmd} {args}"),
                                  555, 777)
                .await.unwrap_or_else(|| panic!("{cmd} dead"));
            assert!(out.contains(want), "{cmd}: got {out}");
        }
        // rate_limit above @command: second call in the window is
        // refused with the TETKO text.
        let out = py.dispatch("trate", "", ".trate", 555, 777).await
            .expect("trate dead");
        assert!(out.contains("trate:ok"), "got {out}");
        let out = py.dispatch("trate", "", ".trate", 555, 777).await
            .expect("trate2 dead");
        assert!(out.contains("Слишком часто"), "got {out}");
        // Inline menu: make_button token handler + switch button.
        let outs = py.dispatch_full("tmenu", "", ".tmenu", 555, 777, 0)
            .await.expect("tmenu dead");
        let buttons: Vec<_> = outs.iter()
            .flat_map(|o| o.buttons.iter().flatten()).collect();
        assert_eq!(buttons.len(), 2, "buttons: {buttons:?}");
        let token = buttons[0].data.clone()
            .expect("make_button token");
        let outs = py.callback(&token, 555, 777, 0, None).await;
        assert!(outs.iter().any(|o| o.html.contains("Clicked")),
                "callback outs: {outs:?}");
        // Watcher + raw-data @callback.
        let outs = py.watcher("tetko-watch", 555, 888, false).await;
        assert!(outs.iter().any(|o| o.contains("twatch:seen")),
                "watcher: {outs:?}");
        let outs = py.callback("tetko-btn", 555, 777, 0, None).await;
        assert!(outs.iter().any(|o| o.text.contains("tcallback:clicked")),
                "raw callback: {outs:?}");
        // cfg persisted into module_configs (what .cfg edits).
        drop(py);
        let cfg_text = std::fs::read_to_string(base.join("config.json"))
            .unwrap_or_default();
        assert!(cfg_text.contains("\"threshold\": 10"),
                "config.json: {cfg_text}");
        // The shipped example loads and answers too.
        let example = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("examples/tetko/tetko_example.py");
        std::fs::copy(&example, modules.join("tetko_example.py"))
            .expect("copy tetko example");
        let py = PyModules::start(base.to_str().unwrap()).await.unwrap();
        assert!(py.load_errors().is_empty(),
                "example errors: {:?}", py.load_errors());
        let out = py.dispatch("thello", "durov", ".thello durov",
                              555, 777).await.expect("example thello");
        assert!(out.contains("Hello!, durov!"), "got {out}");
        let out = py.dispatch("tcounter", "", ".tcounter", 555, 777)
            .await.expect("example tcounter");
        assert!(out.contains("Counter: 1"), "got {out}");
        drop(py);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn dragon_compat_loads_canonical_module() {
        if !python3_available() {
            return;
        }
        std::env::set_var("RCUB_NO_PIP", "1");
        let base = temp_base("dragon");
        let modules = base.join("modules_loaded");
        // Canonical Dragon-Userbot module: class-less, pyrogram
        // decorators + utils.misc modules_help/prefix. pyrogram is
        // the compat adapter, never a pip package.
        std::fs::write(
            modules.join("dragon_example.py"),
            r#"
# requires: pyrogram
from pyrogram import Client, filters
from pyrogram.enums import ChatType, ParseMode
from pyrogram.errors import FloodWait
from pyrogram.types import (
    InlineKeyboardButton, InlineKeyboardMarkup, Message)
from utils.db import db
from utils.misc import modules_help, prefix
from utils.scripts import format_exc, import_library

json = import_library("json")

@Client.on_message(filters.command("example_edit", prefix) & filters.me)
async def handler(client: Client, message: Message):
    count = (db.get("example", "edits", 0) or 0) + 1
    db.set("example", "edits", count)
    try:
        from pyrogram.types import NoSuchType
        honest = "stub"
    except ImportError:
        honest = "import-error"
    await message.edit(
        "dragon:%s:%s:%s:%s:%s:%s:%s:%s" % (
            message.command, prefix, message.chat.type.value,
            message.from_user.id, count, honest,
            isinstance(message, Message),
            json.dumps({"ok": True})),
        parse_mode=ParseMode.HTML,
        reply_markup=InlineKeyboardMarkup([[
            InlineKeyboardButton("site", url="https://example.com")]]))

@Client.on_message(filters.command("example_send", prefix) & filters.me)
async def example_send(client: Client, message: Message):
    me = await client.get_me()
    sent = await client.send_message(message.chat.id, "sent-text")
    edited = await client.edit_message_text(
        message.chat.id, sent.id, "edited-sent")
    deleted = await client.delete_messages(
        message.chat.id, [sent.id])
    await message.reply("send:%s:%s:%s:%s" % (
        sent.id, me.username, edited.text, deleted))

@Client.on_message(filters.command("example_reply", prefix) & filters.me)
async def example_reply(client: Client, message: Message):
    reply = message.reply_to_message
    await message.edit("quoted:%s" % (
        reply.text if reply is not None else None))

@Client.on_message(filters.command("example_actions", prefix) & filters.me)
async def example_actions(client: Client, message: Message):
    pinned = await message.pin()
    reacted = await message.react("🔥")
    downloaded = await message.download()
    deleted = await message.delete()
    await message.edit("actions:%s:%s:%s:%s" % (
        pinned, reacted, downloaded, deleted))

@Client.on_message(filters.text & filters.private & ~filters.me)
async def watcher(client: Client, message: Message):
    await message.reply("dragon-watch:" + message.text)

@Client.on_edited_message(
    filters.command("example_edit", prefix) & filters.me)
async def edited_handler(client: Client, message: Message):
    await message.reply("dragon-edited:" + " ".join(message.command))

modules_help["example"] = {
    "example_edit [text]*": "edit doc",
    "example_send": "send doc",
    "example_reply [reply]*": "reply doc",
    "example_actions": "actions doc",
}
"#,
        )
        .unwrap();
        // Unknown pyrogram name: honest ImportError at load, and
        // (RCUB_NO_PIP aside) never a pip install of real pyrogram.
        std::fs::write(
            modules.join("dragon_broken.py"),
            "from pyrogram import NoSuchThing\n",
        )
        .unwrap();
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let py = PyModules::start_with_handler(
            base.to_str().unwrap(),
            Some(fake_handler(Arc::clone(&seen))),
        )
        .await
        .unwrap();
        assert!(base.join("compats/dragon/compat.py").exists());
        let errors = py.load_errors();
        assert_eq!(errors.len(), 1, "errors: {errors:?}");
        assert!(errors[0].contains("NoSuchThing"), "errors: {errors:?}");
        for expected in ["example_edit", "example_send",
                         "example_reply", "example_actions"] {
            assert!(py.commands().contains(&expected.to_string()),
                    "missing {expected} in {:?}", py.commands());
        }
        // Class-less module lands in man/modules via the synthetic
        // instance named after the modules_help key.
        assert!(py.modules().contains(&"example".to_string()),
                "modules: {:?}", py.modules());
        let meta = py.module_meta();
        let dragon_meta = meta.iter()
            .find(|m| m.name == "example")
            .unwrap_or_else(|| panic!("no example in {meta:?}"));
        assert_eq!(dragon_meta.framework, "dragon");
        assert_eq!(dragon_meta.stem, "dragon_example");
        let cmd_meta = py.command_meta();
        let edit_meta = cmd_meta.iter()
            .find(|m| m.name == "example_edit")
            .unwrap_or_else(|| panic!("no example_edit in {cmd_meta:?}"));
        assert_eq!(edit_meta.module, "example");
        assert_eq!(edit_meta.doc, "edit doc");

        let out = py
            .dispatch("example_edit", "a b", ".example_edit a b", 555, 777)
            .await
            .expect("example_edit output");
        assert!(out.contains(
            "dragon:['example_edit', 'a', 'b']:.:private:777:1:\
             import-error:True:{\"ok\": true}"),
            "got {out}");
        let outputs = py
            .dispatch_full("example_edit", "", ".example_edit", 555, 777, 10)
            .await
            .expect("example_edit outputs");
        assert!(outputs.iter().any(|o| o.buttons.iter().flatten()
            .any(|b| b.url.as_deref() == Some("https://example.com"))),
            "buttons: {outputs:?}");

        let out = py
            .dispatch("example_send", "", ".example_send", 555, 777)
            .await
            .expect("example_send output");
        assert!(out.contains("send:99:owner:edited-sent:True"),
                "got {out}");

        // reply_to_message is prefetched (fake get_messages).
        let outputs = py
            .dispatch_full_extra(
                "example_reply", "", ".example_reply", 555, 777, 10,
                json!({"reply_to_msg_id": 42}))
            .await
            .expect("example_reply outputs");
        assert!(outputs.iter().any(|o| o.html.contains(
            "quoted:hello history")), "outputs: {outputs:?}");

        let out = py
            .dispatch("example_actions", "", ".example_actions", 555, 777)
            .await
            .expect("example_actions output");
        assert!(out.contains("actions:True:True:True:True"),
                "got {out}");
        let kinds: Vec<String> = seen.lock().unwrap().iter()
            .map(|a| a.get("kind").and_then(Value::as_str)
                .unwrap_or("").to_string())
            .collect();
        for kind in ["pin_message", "send_reaction",
                     "delete_messages", "download_media",
                     "send_message", "edit_message", "get_me",
                     "get_messages"] {
            assert!(kinds.iter().any(|k| k == kind),
                    "missing RPC {kind} in {kinds:?}");
        }

        // Non-command handler rides the newmessage event channel.
        let watched = py.watcher("hi there", 555, 888, false).await;
        assert_eq!(watched, vec!["dragon-watch:hi there".to_string()]);
        // Own message does not pass ~filters.me.
        assert!(py.watcher("hi there", 555, 777, true).await.is_empty());

        // Edited command handler rides messageedited.
        let edited = py.event("messageedited", json!({
            "text": ".example_edit x", "chat_id": 555,
            "sender_id": 777, "outgoing": true, "message_id": 10,
        })).await;
        assert!(edited.iter().any(|o| o.html.contains(
            "dragon-edited:example_edit x")), "edited: {edited:?}");

        // Reload: no duplicate man entry, db counter persists,
        // broken module still one honest error.
        py.reload().await.unwrap();
        assert_eq!(py.module_meta().iter()
            .filter(|m| m.name == "example").count(), 1);
        assert_eq!(py.load_errors().len(), 1);
        let out = py
            .dispatch("example_edit", "", ".example_edit", 555, 777)
            .await
            .expect("example_edit after reload");
        assert!(out.contains(":3:import-error:"), "got {out}");

        drop(py);
        let _ = std::fs::remove_dir_all(&base);
    }


    #[tokio::test]
    async fn dragon_example_file_loads() {
        if !python3_available() {
            return;
        }
        let base = temp_base("dragon-example");
        let example = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("examples/dragon/dragon_example.py");
        std::fs::copy(&example,
            base.join("modules_loaded/dragon_example.py")).unwrap();
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let py = PyModules::start_with_handler(
            base.to_str().unwrap(),
            Some(fake_handler(Arc::clone(&seen))),
        )
        .await
        .unwrap();
        assert!(py.load_errors().is_empty(),
                "errors: {:?}", py.load_errors());
        assert!(py.modules().contains(&"example".to_string()),
                "modules: {:?}", py.modules());
        let out = py
            .dispatch("example_edit", "hi", ".example_edit hi", 555, 777)
            .await
            .expect("example_edit output");
        assert!(out.contains("dragon example"), "got {out}");
        assert!(out.contains("hi"), "got {out}");
        drop(py);
        let _ = std::fs::remove_dir_all(&base);
    }


    #[tokio::test]
    async fn xcdn_like_ataraxia_module() {
        if !python3_available() {
            return;
        }
        std::env::set_var("RCUB_NO_PIP", "1");
        std::env::set_var("RCUB_OWNER_ID", "777");
        let base = temp_base("xcdn-like");
        std::fs::write(
            base.join("modules_loaded/xcdn_like.py"),
            r#"
from .. import loader, utils
import ataraxiatl
from ataraxiatl import errors, types
from ataraxiatl.errors import FloodPremiumWaitError
from ataraxiatl.tl.custom.file import File
from ataraxiatl.tl.functions.users import GetSavedMusicRequest
from ataraxiatl.tl.types import (
    Document, MessageMediaDocument, MessageMediaPhoto,
    MessageMediaWebPage, Photo, StarGift, StoryItem,
)
from ataraxiatl.utils import get_input_user

assert issubclass(FloodPremiumWaitError, errors.FloodWaitError)
assert GetSavedMusicRequest is not None
assert StarGift is not None and StoryItem is not None

@loader.tds
class XCdnLikeMod(loader.Module):
    """XCdn-like description from the class docstring."""

    strings = {"name": "xcdn", "hello": "hello {name}"}

    @loader.command()
    async def xcdnlike(self, message):
        client = self.client
        parts = []
        # Invalid username: clean ValueError, no RPC at all.
        try:
            await client.get_entity("]÷,>#")
            parts.append("bad:no-error")
        except ValueError as exc:
            parts.append("bad:%s" % exc)
        try:
            await client.get_input_entity("@ab")
            parts.append("bad2:no-error")
        except ValueError as exc:
            parts.append("bad2:%s" % exc)
        ent = await client.get_entity("@durov")
        parts.append("ent:%s:%s" % (ent.id, ent.username))
        parts.append("input:%s" % type(get_input_user(ent)).__name__)
        # TotalList.total: count-only and page queries.
        found = await client.get_messages(ent, limit=0)
        parts.append("count:%s:%s" % (len(found), found.total))
        page = await client.get_messages(
            ent, limit=2, filter=types.InputMessagesFilterPhotos)
        parts.append("page:%s:%s" % (len(page), page.total))
        it = client.iter_messages(ent, limit=2)
        seen = [m.id async for m in it]
        parts.append("iter:%s:%s" % (seen, it.total))
        by_ids = await client.get_messages(ent, ids=[5, 6])
        parts.append("ids:%s:%s" % (len(by_ids), by_ids.total))
        dialogs = await client.get_dialogs(limit=5)
        parts.append("dialogs:%s" % dialogs.total)
        stories = await client.get_stories(ent)
        story = stories[0]
        parts.append("stories:%s:%s:%s:%s" % (
            stories.total, type(story).__name__,
            isinstance(story.media, MessageMediaPhoto),
            isinstance(story.music, Document)))
        gifts = await client.get_saved_gifts(ent)
        gift = gifts[0]
        parts.append("gifts:%s:%s:%s" % (
            gifts.total, gift.gift.slug,
            isinstance(gift.gift.sticker, Document)))
        # File / media wrappers from a fetched message.
        msg = page[0]
        parts.append("media:%s:%s:%s" % (
            isinstance(msg.media, MessageMediaPhoto),
            isinstance(msg.photo, Photo),
            msg.file.name if msg.file else None))
        doc = Document(
            id=11, access_hash=22, file_reference=b"ref", date=None,
            mime_type="audio/mpeg", size=123, dc_id=2,
            attributes=[])
        info = File(doc)
        parts.append("file:%s:%s" % (info.mime_type, info.size))
        parts.append("prefix:%s" % self.get_prefix())
        parts.append("strings:%s" % self.strings("hello", name="x"))
        parts.append("esc:%s" % utils.escape_html("<b>&"))
        await utils.answer(message, "xcdnlike:" + "|".join(parts))
"#,
        )
        .unwrap();
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen_handler = Arc::clone(&seen);
        let handler: ActionHandler = Arc::new(move |action: Value| {
            let seen = Arc::clone(&seen_handler);
            Box::pin(async move {
                seen.lock().unwrap().push(action.clone());
                let kind = action.get("kind")
                    .and_then(Value::as_str).unwrap_or("");
                Ok(match kind {
                    "get_me" => json!({"id": 777, "chat_id": 777,
                        "kind": "user", "username": "owner",
                        "first_name": "Owner"}),
                    "get_entity" => json!({"id": 4242,
                        "chat_id": 4242, "kind": "user",
                        "username": "durov", "first_name": "Pavel",
                        "access_hash": 999}),
                    "iter_messages" => {
                        if action.get("limit").and_then(Value::as_i64)
                            == Some(0)
                        {
                            json!({"messages": [], "total": 42})
                        } else {
                            json!({"messages": [
                                {"id": 5, "chat_id": 4242,
                                 "sender_id": 4242, "text": "pic",
                                 "media": {"kind": "photo", "id": 77,
                                    "access_hash": 1,
                                    "file_reference": "cmVm",
                                    "dc_id": 2,
                                    "sizes": [{"type": "x", "w": 10,
                                               "h": 10,
                                               "size": 100}],
                                    "photo": {"kind": "photo",
                                              "id": 77,
                                              "access_hash": 1,
                                              "file_reference": "cmVm",
                                              "dc_id": 2,
                                              "sizes": []}}},
                                {"id": 6, "chat_id": 4242,
                                 "sender_id": 777, "text": "second"}],
                                "total": 42})
                        }
                    }
                    "get_messages" => json!({"messages": [
                        {"id": 5, "chat_id": 4242, "text": "a"},
                        {"id": 6, "chat_id": 4242, "text": "b"}],
                        "total": 2}),
                    "iter_dialogs" => json!({"dialogs": [
                        {"id": 4242, "chat_id": 4242, "kind": "user",
                         "username": "durov"}], "total": 7}),
                    "get_stories" => json!({"stories": [{
                        "__type__": "StoryItem", "id": 3,
                        "date": 1700000000, "expire_date": 1700086400,
                        "noforwards": true,
                        "media": {"kind": "photo", "id": 88,
                            "access_hash": 2,
                            "file_reference": "cmVm", "dc_id": 2,
                            "sizes": [],
                            "photo": {"kind": "photo", "id": 88,
                                "access_hash": 2,
                                "file_reference": "cmVm", "dc_id": 2,
                                "sizes": []}},
                        "music": {"kind": "audio", "id": 99,
                            "access_hash": 3,
                            "file_reference": "cmVm", "dc_id": 2,
                            "mime_type": "audio/mpeg", "size": 10,
                            "attributes": []}}],
                        "total": 1}),
                    "get_saved_gifts" => json!({"gifts": [{
                        "__type__": "SavedStarGift", "date": 1700000000,
                        "gift": {"__type__": "StarGiftUnique",
                            "id": 1, "gift_id": 2, "title": "Gift",
                            "slug": "gift-1", "num": 1,
                            "attributes": [{
                                "__type__": "StarGiftAttributeModel",
                                "name": "Model",
                                "document": {"kind": "sticker",
                                    "id": 55, "access_hash": 4,
                                    "file_reference": "cmVm",
                                    "dc_id": 2,
                                    "mime_type": "application/x-tgsticker",
                                    "size": 10, "attributes": []}}],
                            "sticker": {"kind": "sticker", "id": 56,
                                "access_hash": 5,
                                "file_reference": "cmVm", "dc_id": 2,
                                "mime_type": "application/x-tgsticker",
                                "size": 10, "attributes": []}}}],
                        "total": 1}),
                    _ => json!(true),
                })
            })
        });
        let py = PyModules::start_with_handler(
            base.to_str().unwrap(), Some(handler))
            .await
            .unwrap();
        assert!(py.load_errors().is_empty(),
                "errors: {:?}", py.load_errors());
        let meta = py.module_meta();
        let xcdn = meta.iter().find(|m| m.name == "xcdn")
            .unwrap_or_else(|| panic!("no xcdn in {meta:?}"));
        assert_eq!(xcdn.framework, "ataraxia", "meta: {xcdn:?}");
        assert!(xcdn.description.contains("XCdn-like description"),
                "description: {xcdn:?}");
        assert!(xcdn.version.is_empty() || xcdn.version == "?.?.?",
                "invented version: {xcdn:?}");
        assert!(xcdn.author.is_empty()
                || xcdn.author.eq_ignore_ascii_case("unknown"),
                "invented author: {xcdn:?}");
        assert!(py.commands().iter().any(|c| c == "xcdnlike"),
                "commands: {:?}", py.commands());
        let out = py.dispatch(
            "xcdnlike", "", ".xcdnlike", 555, 777).await
            .expect("xcdnlike output");
        for needle in [
            "bad:Cannot find any entity corresponding to \"]÷,&gt;#\"",
            "bad2:Cannot find any entity corresponding to \"@ab\"",
            "ent:4242:durov",
            "input:InputUser",
            "count:0:42",
            "page:2:42",
            "iter:[5, 6]:42",
            "ids:2:2",
            "dialogs:7",
            "stories:1:StoryItem:True:True",
            "gifts:1:gift-1:True",
            "media:True:True:",
            "file:audio/mpeg:123",
            "strings:hello x",
            "esc:&amp;lt;b&amp;gt;&amp;amp;",
        ] {
            assert!(out.contains(needle),
                    "missing {needle:?} in {out}");
        }
        // The invalid usernames never reached RPC.
        let actions = seen.lock().unwrap().clone();
        assert!(!actions.iter().any(|a| {
            a.to_string().contains("]÷,>#")
                || a.get("username").and_then(Value::as_str)
                    == Some("ab")
        }), "invalid username reached RPC: {actions:?}");
        drop(py);
        let _ = std::fs::remove_dir_all(&base);
    }

    fn fake_handler(
        seen: Arc<std::sync::Mutex<Vec<Value>>>,
    ) -> ActionHandler {
        Arc::new(move |action: Value| {
            let seen = Arc::clone(&seen);
            Box::pin(async move {
                seen.lock().unwrap().push(action.clone());
                let kind = action.get("kind").and_then(Value::as_str).unwrap_or("");
                Ok(match kind {
                    "get_me" => json!({"id": 777, "chat_id": 777, "kind": "user",
                                       "username": "owner", "first_name": "Owner"}),
                    "get_entity" => json!({"id": 4242, "chat_id": -1004242,
                                           "kind": "channel", "username": "chan",
                                           "title": "Chan", "broadcast": true}),
                    "send_message" | "send_file" => json!({
                        "id": 99, "chat_id": action.get("chat_id").cloned().unwrap_or(json!(0)),
                        "sender_id": 777, "text": "sent", "outgoing": true}),
                    "iter_messages" | "get_messages" => json!({"messages": [
                        {"id": 5, "chat_id": -1004242, "sender_id": 4242,
                         "text": "hello history", "outgoing": false},
                        {"id": 6, "chat_id": -1004242, "sender_id": 777,
                         "text": "second", "outgoing": true}]}),
                    "iter_dialogs" | "iter_participants" => json!([
                        {"id": 4242, "chat_id": -1004242, "kind": "channel",
                         "title": "Chan"}]),
                    "raw" => match action.get("request").and_then(Value::as_str) {
                        Some("CheckUsernameRequest") => json!(true),
                        Some("ResolveUsernameRequest") => json!({
                            "__raw__": true,
                            "peer": {"type": "PeerUser", "id": 4242},
                            "users": [{"id": 4242, "chat_id": 4242,
                                       "kind": "user", "first_name": "Holder"}],
                            "chats": []}),
                        Some("CreateChannelRequest") => json!({
                            "__raw__": true,
                            "chats": [{"id": 555, "chat_id": -100555,
                                       "kind": "channel", "title": "New"}]}),
                        Some("GetDiscussionMessageRequest") => json!({
                            "__raw__": true,
                            "messages": [{"id": 7, "chat_id": -100999,
                                          "text": "disc", "sender_id": 4242}]}),
                        _ => json!(true),
                    },
                    _ => json!(true),
                })
            })
        })
    }

    fn temp_base(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "rcub_pymodules_{tag}_{}_{}",
            std::process::id(),
            nanos
        ));
        std::fs::create_dir_all(base.join("modules_loaded")).unwrap();
        base
    }

    #[tokio::test]
    async fn import_lib_returns_library_instance_and_plain_module() {
        if !python3_available() {
            return;
        }
        std::env::set_var("RCUB_NO_PIP", "1");
        let base = temp_base("importlib");
        std::fs::write(
            base.join("modules_loaded/lib_mod.py"),
            r#"
from core.lib.loader.module_base import ModuleBase, command
from heroku import loader

CODE = {
    "https://example.com/remote_lib.py": (
        "from .. import loader\n"
        "class RemoteLib(loader.Library):\n"
        "    version = (1, 0, 0)\n"
        "    strings = {'name': 'RemoteLib', 'hello': 'hi'}\n"
        "    config = loader.LibraryConfig(\n"
        "        loader.ConfigValue('enabled', True))\n"
        "    async def init(self):\n"
        "        self.ready = True\n"
        "    def hello(self):\n"
        "        return self.strings('hello')\n"
    ),
    "https://example.com/plain.py": (
        "def format_size(n):\n    return str(n) + ' B'\n"
    ),
}

class LibMod(ModuleBase):
    name = "LibMod"

    @command("libtest")
    async def cmd_lib(self, event):
        g = loader.import_lib.__globals__
        g["_DB"].set("RemoteLib", "__config__", {"enabled": False})
        orig = g["_download_https"]
        g["_download_https"] = lambda url: CODE[url]
        try:
            lib = await self.import_lib(
                "https://example.com/remote_lib.py")
            again = await self.import_lib(
                "https://example.com/remote_lib.py")
            plain = await self.import_lib(
                "https://example.com/plain.py")
            try:
                await self.import_lib(
                    "https://example.com/plain.py",
                    suspend_on_error=True)
                suspend = "no-error"
            except Exception as e:
                suspend = type(e).__name__
        finally:
            g["_download_https"] = orig
        await event.edit(
            "lib=%s name=%s ready=%s enabled=%s hello=%s same=%s "
            "lookup=%s libs=%s plain=%s suspend=%s mod=%s" % (
                type(lib).__name__, lib.name, lib.ready,
                lib.config["enabled"], lib.hello(), again is lib,
                self.allmodules.lookup("Remote") is lib,
                [x.name for x in self.allmodules.libraries],
                plain.format_size(3), suspend,
                type(lib).__module__.startswith("heroku.libraries.")))
"#,
        )
        .unwrap();
        let py = PyModules::start(base.to_str().unwrap()).await.unwrap();
        let out = py
            .dispatch("libtest", "", ".libtest", 555, 777)
            .await
            .expect("libtest output");
        for want in [
            "lib=RemoteLib", "name=RemoteLib", "ready=True",
            "enabled=False", "hello=hi", "same=True", "lookup=True",
            "libs=['RemoteLib']", "plain=3 B", "suspend=SelfSuspend",
            "mod=True",
        ] {
            assert!(out.contains(want), "missing {want} in {out}");
        }
        drop(py);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn hotaru_compat_and_installed_commands_work() {
        if !python3_available() {
            return;
        }
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "rcub_hotaru_it_{}_{}", std::process::id(), nanos));
        let modules = base.join("modules_loaded");
        std::fs::create_dir_all(&modules).unwrap();
        // Legacy builtin module file: must be skipped, not loaded.
        std::fs::write(modules.join("HotaruMCUB.py"),
            "raise RuntimeError('legacy module must not load')\n").unwrap();
        // Duplicate command: last installed module wins.
        std::fs::write(modules.join("aaa_dup.py"), r#"
from core.lib.loader.module_base import ModuleBase, command
class A(ModuleBase):
    name = "A"
    @command("dupcmd")
    async def cmd_dup(self, event):
        await event.edit("old")
"#).unwrap();
        std::fs::write(modules.join("zzz_dup.py"), r#"
from core.lib.loader.module_base import ModuleBase, command, bot_command
class Z(ModuleBase):
    name = "Z"
    @bot_command("bothcmd")
    async def bot_both(self, event):
        await event.edit("bot")
    @command("bothcmd")
    async def cmd_both(self, event):
        await event.edit("owner")
    @command("dupcmd")
    async def cmd_dup(self, event):
        await event.edit("new")
"#).unwrap();
        let py = PyModules::start(base.to_str().unwrap()).await.unwrap();
        for compat in ["telethon", "hikka", "heroku", "elys", "pixelazer", "mcub",
                       "ataraxia", "hotaru", "dragon", "tetko"] {
            assert!(base.join("compats").join(compat)
                        .join("compat.py").exists(),
                    "missing compats/{compat}/compat.py");
        }
        assert!(base.join("compats/hotaru/loader.py").exists());
        assert!(!modules.join("HotaruMCUB.py").exists()
            || py.load_errors().is_empty(),
            "legacy errors: {:?}", py.load_errors());
        assert!(!py.modules().iter().any(|m| m == "Hotaru"),
            "modules: {:?}", py.modules());
        for expected in ["dupcmd", "bothcmd"] {
            assert!(py.commands().contains(&expected.to_string()),
                "missing {expected} in {:?}", py.commands());
        }
        // No exposed Hotaru commands: .im installs, .um unloads.
        for gone in ["hotaru", "ht", "ld", "hmods", "hkernel",
                     "hbackup", "hdash", "botfather", "hupdate",
                     "hcatalog"] {
            assert!(!py.commands().contains(&gone.to_string()),
                "exposed Hotaru command {gone} in {:?}", py.commands());
            assert!(!py.command_meta().iter().any(|m| m.name == gone),
                "Hotaru command {gone} in man meta");
        }
        let out = py.dispatch("dupcmd", "", ".dupcmd", 555, 777)
            .await.expect("dupcmd");
        assert!(out.contains("new"), "got {out}");
        let out = py.dispatch("bothcmd", "", ".bothcmd", 555, 777)
            .await.expect("bothcmd");
        assert!(out.contains("owner"), "got {out}");
        // .hmods is not a command anymore; internal dispatch only.
        let out = py.dispatch("hmods", "", ".hmods", 555, 777).await;
        assert!(out.is_none(), "hmods must not dispatch: {out:?}");
        let outs = py.hotaru_compat("hmods", "", ".hmods", 555, 777, 1,
            json!({})).await.expect("hotaru compat dispatch");
        assert!(!outs.is_empty(), "compat hmods empty");
        // Reload keeps Hotaru commands unexposed.
        py.reload().await.unwrap();
        assert!(!py.commands().contains(&"ld".to_string()));
        assert!(!py.modules().iter().any(|m| m == "Hotaru"));
    }

    #[tokio::test]
    async fn hotaru_ld_reply_download_fallback_samfiles() {
        // .im on a classic .hmod reply: download_media(bytes)
        // returning b"" used to reach parse_classic_manifest and
        // surface as «Манифест: пустой модуль» for a good file
        // (SamFiles-1.2.1_0_lgyp.hmod). cmd_ld must fall back to
        // download_media(str path), and an all-empty download must
        // be an honest download error, never «пустой модуль».
        if !python3_available() {
            return;
        }
        std::env::set_var("RCUB_NO_PIP", "1");
        let file_name = "SamFiles-1.2.1_0_lgyp.hmod";
        let real = PathBuf::from(std::env::var("HOME").unwrap_or_default())
            .join("workspace/user/files").join(file_name);
        let source: Vec<u8> = std::fs::read(&real).unwrap_or_else(|_| {
            concat!(
                "HOTARU = {\"id\": \"samfiles\", \"name\": \"SamFiles\", ",
                "\"version\": \"1.2.1\", ",
                "\"commands\": [\"sam\", \"samget\", \"samdel\"], ",
                "\"capabilities\": [\"net\", \"files\", \"assets\", ",
                "\"state\", \"shell\"]}\n",
                "async def sam(ctx):\n    pass\n",
            ).as_bytes().to_vec()
        });
        let size = source.len() as i64;
        let fail_all = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let handler: ActionHandler = {
            let fail_all = Arc::clone(&fail_all);
            Arc::new(move |action: Value| {
                let fail_all = Arc::clone(&fail_all);
                let source = source.clone();
                Box::pin(async move {
                    let kind = action.get("kind")
                        .and_then(Value::as_str).unwrap_or("");
                    Ok(match kind {
                        "get_messages" => {
                            let doc = json!({
                                "kind": "document", "id": 4242,
                                "name": file_name, "file_name": file_name,
                                "size": size,
                                "mime_type": "application/octet-stream",
                                "attributes": [{"type": "filename",
                                                "file_name": file_name}],
                            });
                            json!({"messages": [{
                                "id": 42, "chat_id": 555,
                                "sender_id": 777, "text": "",
                                "outgoing": true,
                                "media": doc.clone(), "document": doc,
                            }]})
                        }
                        "download_media" => {
                            if action.get("want_bytes")
                                .and_then(Value::as_bool).unwrap_or(false)
                            {
                                // The reported bug: empty bytes.
                                json!({"data_b64": "", "size": 0,
                                       "path": "/tmp/rcub_empty.hmod"})
                            } else if let Some(path) = action.get("path")
                                .and_then(Value::as_str)
                            {
                                let bytes: &[u8] =
                                    if fail_all.load(
                                        std::sync::atomic::Ordering::Relaxed)
                                    { &[] } else { &source };
                                std::fs::write(path, bytes)
                                    .map_err(|e| e.to_string())?;
                                json!(path)
                            } else {
                                Value::Null
                            }
                        }
                        "get_me" => json!({"id": 777, "chat_id": 777,
                                           "kind": "user",
                                           "username": "owner"}),
                        _ => json!(true),
                    })
                })
            })
        };
        let base = temp_base("hotaru_ld");
        let py = PyModules::start_with_handler(
            base.to_str().unwrap(), Some(handler)).await.unwrap();
        let extra = json!({
            "id": 43, "chat_id": 555, "sender_id": 777,
            "text": ".im", "raw_text": ".im", "outgoing": true,
            "reply_to_msg_id": 42,
            "reply_to": {"msg_id": 42, "top_id": null},
        });
        let outs = py.hotaru_compat("ld", "", ".ld", 555, 777, 43,
            extra.clone()).await.expect("hotaru ld dispatch");
        let html = join_html(&outs);
        assert!(html.contains("SamFiles"),
                "consent form must name SamFiles, got {html}");
        assert!(!html.contains("пустой модуль"),
                "empty-bytes download leaked to manifest: {html}");
        // All download routes empty: honest error with attempts.
        fail_all.store(true, std::sync::atomic::Ordering::Relaxed);
        let outs = py.hotaru_compat("ld", "", ".ld", 555, 777, 43,
            extra).await.expect("hotaru ld dispatch (empty)");
        let html = join_html(&outs);
        assert!(html.contains("не удалось скачать"),
                "expected honest download error, got {html}");
        assert!(!html.contains("пустой модуль"),
                "empty download still blamed on manifest: {html}");
        drop(py);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn guest_bot_examples_all_frameworks() {
        if !python3_available() {
            return;
        }
        let base = temp_base("guestbot");
        let modules = base.join("modules_loaded");
        let examples = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("examples/guest-bot");
        for fw in ["mcub", "hikka", "heroku", "ataraxia", "elys",
                   "pixelazer", "hotaru"] {
            let src = examples.join(format!("{fw}_guest_bot.py"));
            std::fs::copy(&src, modules.join(format!("{fw}_guest_bot.py")))
                .unwrap_or_else(|e| panic!("copy {src:?}: {e}"));
        }
        let py = PyModules::start(base.to_str().unwrap()).await.unwrap();
        assert!(py.load_errors().is_empty(),
                "errors: {:?}", py.load_errors());
        for fw in ["mcub", "hikka", "heroku", "ataraxia", "elys",
                   "pixelazer", "hotaru"] {
            // Owner channel.
            let out = py.dispatch(&format!("{fw}ping"), "",
                                  &format!(".{fw}ping"), 555, 777)
                .await.unwrap_or_else(|| panic!("{fw} owner dead"));
            assert!(out.contains(&format!("{fw} owner pong")), "{fw}: {out}");
            // Guest channel, alias included.
            for name in [format!("{fw}hello"), format!("{fw}hi")] {
                let status = py.dispatch_channel(
                    "guest", &name, "durov", &format!("@bot {name} durov"),
                    -100, 888, 1, json!({"outgoing": false})).await;
                assert!(status.found, "{fw} guest {name} not found");
                let out = join_html(&status.outputs);
                assert!(out.contains(&format!("{fw} guest hello durov")),
                        "{fw} guest: {out}");
            }
            // Bot channel.
            let status = py.dispatch_channel(
                "bot", &format!("{fw}start"), "", &format!("/{fw}start"),
                888, 888, 1, json!({"outgoing": false})).await;
            assert!(status.found, "{fw} bot not found");
            assert!(join_html(&status.outputs)
                    .contains(&format!("{fw} bot start")));
            // Channel isolation: guest/bot names dead on owner
            // channel, owner name dead on guest/bot channels.
            assert_eq!(py.dispatch(&format!("{fw}hello"), "x",
                                   &format!(".{fw}hello x"), 555, 777).await,
                       None, "{fw} guest leaked to owner channel");
            assert_eq!(py.dispatch(&format!("{fw}start"), "",
                                   &format!(".{fw}start"), 555, 777).await,
                       None, "{fw} bot leaked to owner channel");
            for channel in ["guest", "bot"] {
                let status = py.dispatch_channel(
                    channel, &format!("{fw}ping"), "", "", -100, 888, 1,
                    json!({"outgoing": false})).await;
                assert!(!status.found,
                        "{fw} owner leaked to {channel} channel");
            }
            // Meta carries the channel for man/loader listings.
            let meta = py.command_meta();
            assert!(meta.iter().any(|m| m.name == format!("{fw}hello")
                                    && m.channel == "guest"),
                    "{fw} guest meta missing: {meta:?}");
            assert!(meta.iter().any(|m| m.name == format!("{fw}start")
                                    && m.channel == "bot"),
                    "{fw} bot meta missing: {meta:?}");
        }
        drop(py);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn ataraxia_screen_guest_compat() {
        if !python3_available() {
            return;
        }
        std::env::set_var("RCUB_NO_PIP", "1");
        std::env::set_var("RCUB_OWNER_ID", "777");
        let base = temp_base("ataraxia");
        let modules = base.join("modules_loaded");
        // Shipped example loads as-is.
        let example = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("examples/ataraxia-screen/ataraxia_screen.py");
        std::fs::copy(&example, modules.join("ataraxia_screen.py"))
            .unwrap();
        // Synthetic audit-11 module: loader surface, escaping,
        // tap/input kwargs, footer close, explicit inline name.
        std::fs::write(modules.join("ata_audit.py"), r#"
from ataraxia import loader, utils, security
from ataraxia.loader import (sudo, support, debug_method, placeholder,
    CoreOverwriteError, CoreUnloadError, VALID_PIP_PACKAGES,
    USER_INSTALL, ConfigCategory, Command, InlineMessage,
    guest_command, bot_command, get_watchers, get_guest_handlers,
    get_bot_handlers, ratelimit)
from ataraxia.validators import (MultiChoice, EntityLike, Union,
    RandomLink, Secret)
from ataraxia.inline import Screen, InlineCall, BotMessage
from ataraxia.inline.screens import Screen as Screen2
from ataraxia.inline.manager import InlineManager
from ..inline.screens import Screen as RelScreen
assert Screen is Screen2 is RelScreen
assert loader.security is security
assert loader.Screen is Screen
try:
    import ataraxia.nosuchthing
    raise AssertionError("unknown ataraxia.* must not stub")
except ImportError:
    pass
assert Screen.page([1, 2, 3], 1, 0) == ([1], 1, 3)
pager = Screen().pager(lambda c: None, 1, 3)
assert pager[0]["disabled"] and not pager[2]["disabled"]
assert Screen().key("k")["disabled"] is True

@loader.tds
class AtaAudit(loader.Module):
    strings = {"name": "AtaAudit"}

    async def _more(self, call, arg, page=None):
        scr = Screen()
        scr.toast = "toast page=%s" % page
        scr.add("more %s page=%s" % (arg, page))
        scr.footer("Закрыть")
        await self.inline.show(call, scr)

    async def _typed(self, call, typed, arg, kind=None):
        await call.edit("typed %s %s %s" % (typed, arg, kind))

    async def ataauditcmd(self, message):
        scr = Screen()
        scr.add(Screen.table([["user", "<script>x</script>"]],
                             keys=True))
        scr.add(scr.row(scr.tap("<b>more</b>", self._more, "A1",
                                kwargs={"page": 2})))
        scr.keyboard([[
            scr.input("name", self._typed, "hint", "I1",
                      kwargs={"kind": "name"}),
            scr.label("lbl"),
        ]])
        scr.footer()
        await self.inline.form("", message, rich_html=scr,
                               force_me=True)

    @loader.inline_handler("ataquery")
    async def whatever(self, query):
        return await self.inline.article(
            "ata", "ata inline answer")

    @loader.guest_command("atahello", alias=["atahi"])
    async def guest_hello(self, message):
        await message.reply(
            "ata guest %s" % (message.guest_args or "world"))

    @loader.bot_command("atastart")
    async def bot_start(self, message):
        await message.reply("ata bot start")
"#).unwrap();
        let py = PyModules::start(base.to_str().unwrap()).await.unwrap();
        assert!(py.load_errors().is_empty(),
                "errors: {:?}", py.load_errors());
        // Example owner + guest + bot channels. Rich form HTML
        // lives in output.rich.rich_html, not output.html.
        let rich_html = |outs: &[PyOutput]| outs.iter()
            .filter_map(|o| o.rich.get("rich_html")
                .and_then(Value::as_str).map(str::to_string))
            .collect::<Vec<_>>().join("\n");
        let outs = py.dispatch_full(
            "atascreen", "", ".atascreen", 555, 777, 10).await
            .expect("example screen");
        assert!(rich_html(&outs).contains("Ataraxia Screen"),
                "got {outs:?}");
        let status = py.dispatch_channel(
            "guest", "atascreenhi", "durov", "@bot atascreenhi durov",
            -100, 888, 1, json!({"outgoing": false})).await;
        assert!(status.found
            && join_html(&status.outputs).contains("guest hello durov"),
            "example guest: {:?}", status.outputs);
        // Audit module form: escaping, footer, label, input switch.
        let outputs = py.dispatch_full(
            "ataaudit", "", ".ataaudit", 555, 777, 10).await
            .expect("ataaudit outputs");
        let html = rich_html(&outputs);
        assert!(html.contains("&lt;script&gt;"), "unescaped: {html}");
        assert!(!html.contains("<script>"), "unescaped: {html}");
        let form = outputs.iter()
            .find(|o| !o.buttons.is_empty())
            .expect("screen form buttons");
        let flat: Vec<&PyButton> = form.buttons.iter().flatten().collect();
        assert!(flat.iter().any(|b| b.text == "Close"
            && b.kind.as_deref() == Some("callback")),
            "footer close missing: {flat:?}");
        assert!(flat.iter().any(|b| b.text == "lbl"
            && b.kind.as_deref() == Some("disabled")),
            "label not disabled: {flat:?}");
        // Tap token from rich HTML: kwargs reach the handler,
        // force_me form defaults deny a stranger.
        let tap = html.split("data=\"tap_").nth(1)
            .and_then(|rest| rest.split('"').next())
            .map(|rest| format!("tap_{rest}"))
            .expect("tap token in html");
        let denied = py.callback(&tap, 555, 888, 10, None).await;
        assert!(!join_html(&denied).contains("more A1"),
                "stranger pressed force_me tap: {denied:?}");
        let pressed = py.callback(&tap, 555, 777, 10, None).await;
        let pressed_html = format!("{}\n{}", join_html(&pressed),
                                   rich_html(&pressed));
        assert!(pressed_html.contains("more A1 page=2"),
                "tap kwargs lost: {pressed:?}");
        assert!(pressed.iter().any(|o| o.kind == "callback_answer"
            && o.text.contains("toast page=2")),
            "show toast missing: {pressed:?}");
        // Input temp: args/kwargs reach the chosen handler.
        let switch = flat.iter()
            .find(|b| b.kind.as_deref() == Some("switch"))
            .and_then(|b| b.switch_inline.clone())
            .expect("input switch button");
        let chosen = py.chosen(555, 777, 10, json!({
            "query": switch, "typed_text": "durov"})).await;
        assert!(join_html(&chosen).contains("typed durov I1 name"),
                "input args lost: {chosen:?}");
        // Explicit inline handler name.
        let inline = py.inline("ataquery", 555, 777).await;
        assert!(join_html(&inline).contains("ata inline answer"),
                "explicit inline name dead: {inline:?}");
        // Guest/bot channels + isolation.
        for name in ["atahello", "atahi"] {
            let status = py.dispatch_channel(
                "guest", name, "durov", &format!("@bot {name} durov"),
                -100, 888, 1, json!({"outgoing": false})).await;
            assert!(status.found
                && join_html(&status.outputs).contains("ata guest durov"),
                "guest {name}: {:?}", status.outputs);
        }
        let status = py.dispatch_channel(
            "bot", "atastart", "", "/atastart",
            888, 888, 1, json!({"outgoing": false})).await;
        assert!(status.found
            && join_html(&status.outputs).contains("ata bot start"));
        assert_eq!(py.dispatch("atahello", "x", ".atahello x", 555, 777)
            .await, None, "guest leaked to owner channel");
        drop(py);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn ataraxia_uploader_registers() {
        if !python3_available() {
            return;
        }
        std::env::set_var("RCUB_NO_PIP", "1");
        let base = temp_base("uploader");
        let modules = base.join("modules_loaded");
        let example = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("examples/ataraxia-uploader/Uploader.py");
        std::fs::copy(&example, modules.join("Uploader.py")).unwrap();
        let py = PyModules::start(base.to_str().unwrap()).await.unwrap();
        assert!(py.load_errors().is_empty(),
                "errors: {:?}", py.load_errors());
        assert!(py.modules().iter()
                    .any(|m| m.eq_ignore_ascii_case("Uploader")),
                "modules: {:?}", py.modules());
        for cmd in ["upl", "uplhosts"] {
            assert!(py.command_meta().iter().any(|m|
                        m.name == cmd
                        && m.stem.eq_ignore_ascii_case("Uploader")),
                    "command {cmd} missing: {:?}",
                    py.command_meta().iter()
                        .map(|m| &m.name).collect::<Vec<_>>());
        }
        let meta = py.module_meta().into_iter()
            .find(|m| m.stem.eq_ignore_ascii_case("Uploader"))
            .expect("Uploader module_meta");
        assert_eq!(meta.framework, "ataraxia");
        assert!(meta.author.contains("@tsiklan"),
                "author: {}", meta.author);
        assert_eq!(meta.version, "1.0.2");
        assert!(!meta.description.is_empty()
                && meta.description != "No description",
                "description: {}", meta.description);
        let outs = py.dispatch_full(
            "uplhosts", "", ".uplhosts", 555, 777, 10).await
            .expect("uplhosts outputs");
        assert!(join_html(&outs).contains("Catbox"),
                "uplhosts: {outs:?}");
        drop(py);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn requires_framework_filtered_and_pip_strategies() {
        if !python3_available() {
            return;
        }
        // Fake pip: fails PEP 668-style without
        // --break-system-packages, fails on badpkg-rcub, otherwise
        // drops a stub module into the fake site dir and logs argv.
        let base = temp_base("requires");
        let modules = base.join("modules_loaded");
        let fake = base.join("fake");
        let site = base.join("site");
        std::fs::create_dir_all(fake.join("pip")).unwrap();
        std::fs::create_dir_all(&site).unwrap();
        std::fs::write(fake.join("pip/__init__.py"), "").unwrap();
        std::fs::write(
            fake.join("pip/__main__.py"),
            r#"
import os, re, sys
argv = sys.argv[1:]
with open(os.environ["RCUB_FAKE_PIP_LOG"], "a") as f:
    f.write(" ".join(argv) + "\n")
pkgs = [a for a in argv if not a.startswith("-")
        and a not in ("install",)]
if "--break-system-packages" not in argv:
    print("error: externally-managed-environment", file=sys.stderr)
    sys.exit(1)
if any(p.startswith("badpkg-rcub") for p in pkgs):
    print("ERROR: No matching distribution found for badpkg-rcub",
          file=sys.stderr)
    sys.exit(1)
for pkg in pkgs:
    name = re.split(r"[\[<>=!~ ]", pkg, 1)[0]
    mod = {"speedtest-cli": "speedtest"}.get(
        name, name.replace("-", "_"))
    with open(os.path.join(os.environ["RCUB_FAKE_SITE"],
                           mod + ".py"), "w") as f:
        f.write("VALUE = %r\n" % name)
"#,
        )
        .unwrap();
        let wrapper = base.join("python-wrapper.sh");
        std::fs::write(
            &wrapper,
            format!(
                "#!/bin/sh\nPYTHONPATH=\"{}:{}:$PYTHONPATH\" \
                 RCUB_FAKE_PIP_LOG=\"{}\" RCUB_FAKE_SITE=\"{}\" \
                 exec python3 \"$@\"\n",
                fake.display(),
                site.display(),
                base.join("pip.log").display(),
                site.display()
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(
                &wrapper,
                std::fs::Permissions::from_mode(0o755),
            )
            .unwrap();
        }
        // Framework names in the header must never reach pip;
        // the real package after commas + trailing comment must.
        std::fs::write(
            modules.join("req_mod.py"),
            r#"
# Requires: pixelazer, hikka heroku elys ataraxia hotaru speedtest-cli # comment
import speedtest
from pixelazer import loader, utils

@loader.tds
class ReqMod(loader.Module):
    strings = {"name": "ReqMod"}
    async def reqcmd(self, message):
        await utils.answer(message, "req:" + speedtest.VALUE)
"#,
        )
        .unwrap();
        // No header, two missing imports: retry installs both.
        std::fs::write(
            modules.join("lazy_mod.py"),
            r#"
import rcub_fake_one
import rcub_fake_two
from .. import loader, utils

@loader.tds
class LazyMod(loader.Module):
    strings = {"name": "LazyMod"}
    async def lazycmd(self, message):
        await utils.answer(
            message,
            "lazy:" + rcub_fake_one.VALUE + "+" + rcub_fake_two.VALUE)
"#,
        )
        .unwrap();
        // One bad package in a batch must not block the good one.
        std::fs::write(
            modules.join("batch_mod.py"),
            r#"
# requires: rcub-fake-three badpkg-rcub
import rcub_fake_three
from .. import loader, utils

@loader.tds
class BatchMod(loader.Module):
    strings = {"name": "BatchMod"}
    async def batchcmd(self, message):
        await utils.answer(message, "batch:" + rcub_fake_three.VALUE)
"#,
        )
        .unwrap();
        let py = PyModules::start_with_env(
            base.to_str().unwrap(),
            None,
            vec![
                ("RCUB_PYTHON".into(),
                 wrapper.to_string_lossy().into_owned()),
                ("RCUB_NO_PIP".into(), String::new()),
            ],
        )
        .await
        .unwrap();
        let errors = py.load_errors();
        let mut outs = Vec::new();
        for cmd in ["req", "lazy", "batch"] {
            outs.push(
                py.dispatch(cmd, "", &format!(".{cmd}"), 555, 777)
                    .await
                    .unwrap_or_else(|| panic!("{cmd} dead: {errors:?}")),
            );
        }
        drop(py);
        assert!(errors.is_empty(), "errors: {errors:?}");
        assert!(outs[0].contains("req:speedtest-cli"), "{}", outs[0]);
        assert!(
            outs[1].contains("lazy:rcub_fake_one+rcub_fake_two"),
            "{}",
            outs[1]
        );
        assert!(outs[2].contains("batch:rcub-fake-three"), "{}", outs[2]);
        let log = std::fs::read_to_string(base.join("pip.log")).unwrap();
        for framework in ["pixelazer", "hikka", "heroku", "elys",
                          "ataraxia", "hotaru"] {
            assert!(
                !log.split_whitespace().any(|t| t == framework),
                "framework {framework} reached pip:\n{log}"
            );
        }
        assert!(log.contains("speedtest-cli"), "pip log:\n{log}");
        assert!(
            log.contains("--break-system-packages"),
            "pip log:\n{log}"
        );
        // Good package retried singly after the poisoned batch.
        assert!(
            log.lines().any(|l| l.contains("rcub-fake-three")
                && !l.contains("badpkg-rcub")),
            "pip log:\n{log}"
        );
        let cache =
            std::fs::read_to_string(base.join(".rcub_deps.json"))
                .unwrap_or_default();
        assert!(cache.contains("badpkg-rcub"), "cache: {cache}");
        assert!(!cache.contains("pixelazer"), "cache: {cache}");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn vplay_ntgcalls_installed_in_venv_and_user_site_visible() {
        if !python3_available() {
            return;
        }
        // Vplay regression: py-tgcalls/ntgcalls installed into a
        // venv (and a --user site hidden by PYTHONNOUSERSITE),
        // stale positive deps cache, pip disabled. The sidecar
        // is a bare python3, so without the sys.path refresh
        // `import ntgcalls` died with ModuleNotFoundError on
        // every restart despite being installed.
        let base = temp_base("vplay");
        let modules = base.join("modules_loaded");
        for minor in 8..=15 {
            let venv_site = base.join(format!(
                ".venv/lib/python3.{minor}/site-packages"));
            std::fs::create_dir_all(&venv_site).unwrap();
            std::fs::write(venv_site.join("ntgcalls.py"),
                           "VALUE = 'nt'\n").unwrap();
            std::fs::write(venv_site.join("pytgcalls.py"),
                           "VALUE = 'py'\n").unwrap();
            let user_site = base.join(format!(
                "home/.local/lib/python3.{minor}/site-packages"));
            std::fs::create_dir_all(&user_site).unwrap();
            std::fs::write(user_site.join("useronly_rcub.py"),
                           "VALUE = 'user'\n").unwrap();
        }
        std::fs::write(base.join(".rcub_deps.json"),
                       "{\"py-tgcalls\": true}").unwrap();
        std::fs::write(
            modules.join("vplay_mod.py"),
            r#"
# requires: py-tgcalls
import ntgcalls
import pytgcalls
from .. import loader, utils

@loader.tds
class VplayMod(loader.Module):
    strings = {"name": "VplayMod"}
    async def vplaycmd(self, message):
        await utils.answer(
            message,
            "vplay:" + ntgcalls.VALUE + "+" + pytgcalls.VALUE)
"#,
        )
        .unwrap();
        // Import name in the header canonicalizes to py-tgcalls.
        std::fs::write(
            modules.join("vplay2_mod.py"),
            r#"
# requires: pytgcalls
import ntgcalls
from .. import loader, utils

@loader.tds
class Vplay2Mod(loader.Module):
    strings = {"name": "Vplay2Mod"}
    async def vplay2cmd(self, message):
        await utils.answer(message, "vplay2:" + ntgcalls.VALUE)
"#,
        )
        .unwrap();
        // No header at all: missing-import path must find the
        // installed ntgcalls via sys.path refresh, not pip.
        std::fs::write(
            modules.join("lazy_nt_mod.py"),
            r#"
import ntgcalls
from .. import loader, utils

@loader.tds
class LazyNtMod(loader.Module):
    strings = {"name": "LazyNtMod"}
    async def lazyntcmd(self, message):
        await utils.answer(message, "lazynt:" + ntgcalls.VALUE)
"#,
        )
        .unwrap();
        std::fs::write(
            modules.join("user_mod.py"),
            r#"
import useronly_rcub
from .. import loader, utils

@loader.tds
class UserMod(loader.Module):
    strings = {"name": "UserMod"}
    async def useronlycmd(self, message):
        await utils.answer(message, "user:" + useronly_rcub.VALUE)
"#,
        )
        .unwrap();
        let py = PyModules::start_with_env(
            base.to_str().unwrap(),
            None,
            vec![
                ("RCUB_NO_PIP".into(), "1".into()),
                ("HOME".into(),
                 base.join("home").to_string_lossy().into_owned()),
                ("PYTHONNOUSERSITE".into(), "1".into()),
                ("VIRTUAL_ENV".into(),
                 base.join(".venv").to_string_lossy().into_owned()),
            ],
        )
        .await
        .unwrap();
        let errors = py.load_errors();
        let mut outs = Vec::new();
        for cmd in ["vplay", "vplay2", "lazynt", "useronly"] {
            outs.push(
                py.dispatch(cmd, "", &format!(".{cmd}"), 555, 777)
                    .await
                    .unwrap_or_else(|| panic!("{cmd} dead: {errors:?}")),
            );
        }
        drop(py);
        assert!(errors.is_empty(), "errors: {errors:?}");
        assert!(outs[0].contains("vplay:nt+py"), "{}", outs[0]);
        assert!(outs[1].contains("vplay2:nt"), "{}", outs[1]);
        assert!(outs[2].contains("lazynt:nt"), "{}", outs[2]);
        assert!(outs[3].contains("user:user"), "{}", outs[3]);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn vplay_partial_pytgcalls_without_ntgcalls_not_installed() {
        if !python3_available() {
            return;
        }
        // Vplay on device: pytgcalls importable, ntgcalls missing,
        // header pins py-tgcalls==3.0.0. any()-visibility called
        // that installed, pip never ran, module died every time.
        // Now: not installed, stale positive cache dropped, and
        // with pip disabled the load error names ntgcalls.
        let base = temp_base("vplaypartial");
        let modules = base.join("modules_loaded");
        for minor in 8..=15 {
            let venv_site = base.join(format!(
                ".venv/lib/python3.{minor}/site-packages"));
            std::fs::create_dir_all(&venv_site).unwrap();
            std::fs::write(venv_site.join("pytgcalls.py"),
                           "VALUE = 'py'\n").unwrap();
        }
        std::fs::write(base.join(".rcub_deps.json"),
                       "{\"py-tgcalls\": true}").unwrap();
        std::fs::write(
            modules.join("vplay_mod.py"),
            "# requires: py-tgcalls==3.0.0 yt-dlp\n\
             import ntgcalls\n\
             from .. import loader\n\
             class VplayMod(loader.Module):\n\
             \x20   strings = {\"name\": \"VplayMod\"}\n",
        )
        .unwrap();
        let py = PyModules::start_with_env(
            base.to_str().unwrap(),
            None,
            vec![
                ("RCUB_NO_PIP".into(), "1".into()),
                ("VIRTUAL_ENV".into(),
                 base.join(".venv").to_string_lossy().into_owned()),
            ],
        )
        .await
        .unwrap();
        let errors = py.load_errors();
        drop(py);
        assert!(errors.iter().any(|e| e.contains("ntgcalls")),
                "errors: {errors:?}");
        let cache = std::fs::read_to_string(base.join(".rcub_deps.json"))
            .unwrap_or_default();
        assert!(!cache.contains("\"py-tgcalls\": true"),
                "stale positive cache kept: {cache}");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn installed_module_commands_audit_cases() {
        if !python3_available() {
            return;
        }
        std::env::set_var("RCUB_NO_PIP", "1");
        let base = temp_base("audit");
        let modules = base.join("modules_loaded");
        // Written first = older: duplicate winner must be the newest
        // installed file, not the last alphabetically.
        std::fs::write(modules.join("zzz_old.py"), r#"
from core.lib.loader.module_base import ModuleBase, command
class Old(ModuleBase):
    name = "Old"
    @command("dup2", alias="da")
    async def cmd_dup(self, event):
        await event.edit("old-zzz")
"#).unwrap();
        std::fs::write(modules.join("aaa_new.py"), r#"
from core.lib.loader.module_base import ModuleBase, command
class New(ModuleBase):
    name = "New"
    @command("dup2")
    async def cmd_dup(self, event):
        await event.edit("new-aaa")
    @command("ld")
    async def cmd_ld(self, event):
        await event.edit("user-ld")
    @command("badalias", alias=123)
    async def cmd_bad(self, event):
        await event.edit("badalias-ok")
    @command
    async def barecmd(self, event):
        await event.edit("bare-ok")
    async def on_load(self):
        @self.register.command("latecmd")
        async def late(event):
            await event.edit("late-ok")
"#).unwrap();
        // Broken lifecycle must not kill modules loaded after it.
        std::fs::write(modules.join("broken_lifecycle.py"), r#"
from core.lib.loader.module_base import ModuleBase, command
class Broken(ModuleBase):
    name = "Broken"
    @command("brokencmd")
    async def cmd_b(self, event):
        await event.edit("broken-ok")
    async def on_load(self):
        raise RuntimeError("lifecycle boom")
"#).unwrap();
        std::fs::write(modules.join("later_mod.py"), r#"
from .. import loader, utils
async def foocmd(message):
    await utils.answer(message, "foo-ok")
async def hello_cmd(message):
    await utils.answer(message, "hello-ok")
@loader.tds
class Later(loader.Module):
    strings = {"name": "Later"}
    async def latercmd(self, message):
        await utils.answer(message, "later-ok")
"#).unwrap();
        // Bulk-written files share an mtime tick; make zzz_old
        // genuinely older, like a module installed before aaa_new.
        let _ = std::process::Command::new("touch")
            .args(["-d", "@1000000000"])
            .arg(modules.join("zzz_old.py")).status();
        let py = PyModules::start(base.to_str().unwrap()).await.unwrap();
        assert!(py.load_errors().iter()
            .any(|e| e.contains("broken_lifecycle.py")),
            "errors: {:?}", py.load_errors());
        for (cmd, want) in [
            ("dup2", "new-aaa"), ("ld", "user-ld"),
            ("badalias", "badalias-ok"), ("123", "badalias-ok"),
            ("bare", "bare-ok"), ("latecmd", "late-ok"),
            ("brokencmd", "broken-ok"), ("foo", "foo-ok"),
            ("hello", "hello-ok"), ("later", "later-ok"),
        ] {
            let out = py.dispatch(cmd, "", &format!(".{cmd}"), 555, 777)
                .await.unwrap_or_else(|| panic!("{cmd} dead"));
            assert!(out.contains(want), "{cmd}: got {out}");
        }
        // Stale alias of the replaced registration is gone.
        assert_eq!(py.dispatch("da", "", ".da", 555, 777).await, None);
        let status = py.dispatch_status_extra(
            "nosuchcmd", "", ".nosuchcmd", 555, 777, 1, json!({})).await;
        assert!(!status.found && !status.denied);
        // Direct Hotaru compat still installs packages even though a
        // user module owns the ld command name.
        let outs = py.hotaru_compat("hmods", "", ".hmods", 555, 777, 1,
            json!({})).await.expect("hotaru compat");
        assert!(!outs.is_empty());
        assert!(!py.conflicts().is_empty(),
            "dup2 conflict not reported");
        drop(py);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn form_callback_survives_sidecar_restart() {
        if !python3_available() {
            return;
        }
        std::env::set_var("RCUB_NO_PIP", "1");
        std::env::set_var("RCUB_OWNER_ID", "777");
        let base = temp_base("cbpersist");
        std::fs::write(
            base.join("modules_loaded/cb_mod.py"),
            r#"
from core.lib.loader.module_base import ModuleBase, command

class CbMod(ModuleBase):
    name = "CbMod"

    async def _cb(self, call, value):
        await call.answer("toast %s" % value)
        await call.edit("pressed %s" % value)

    @command("cbform")
    async def cmd_form(self, event):
        await self.subinline.form(
            event.chat_id, "pick", buttons=[[
                self.Button.inline("go", self._cb, args=(41,))]])
"#,
        )
        .unwrap();
        let token = {
            let py = PyModules::start(base.to_str().unwrap())
                .await.unwrap();
            let outputs = py.dispatch_full(
                "cbform", "", ".cbform", 555, 777, 10).await
                .expect("cbform outputs");
            let form = outputs.iter()
                .find(|o| !o.buttons.is_empty())
                .expect("form buttons");
            let token = form.buttons[0][0].data.clone()
                .expect("callback token");
            assert!(base.join(".rcub_callbacks.json").exists());
            drop(py);
            token
        };
        // Fresh sidecar process (restart): the old form button must
        // still resolve to the module handler with its args.
        let py = PyModules::start(base.to_str().unwrap()).await.unwrap();
        let pressed = py.callback(&token, 555, 777, 10, None).await;
        assert!(pressed.iter().any(|o| o.kind == "callback_answer"
            && o.text.contains("toast 41")), "got {pressed:?}");
        assert!(pressed.iter().any(|o| o.html.contains("pressed 41")),
            "got {pressed:?}");
        drop(py);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn sidecar_client_actions_buttons_and_callback() {
        if !python3_available() {
            return;
        }
        std::env::set_var("RCUB_NO_PIP", "1");
        let base = temp_base("actions");
        std::fs::write(
            base.join("modules_loaded/actions_mod.py"),
            r#"
# requires: pip
from core.lib.loader.module_base import ModuleBase, command

class ActionsMod(ModuleBase):
    name = "ActionsMod"

    async def _cb(self, call, value):
        await call.answer("toast %s" % value)
        await call.edit("pressed %s" % value, buttons=[[
            {"text": "again", "callback": self._cb, "args": (value + 1,)}]])

    @command("act")
    async def cmd_act(self, event):
        me = await self.client.get_me()
        ent = await self.client.get_entity("@channelname")
        sent = await self.client.send_message(-1004242, "to <b>chan</b>")
        history = [m.text async for m in
                   self.client.iter_messages(ent, limit=2)]
        await self.client.pin_message(ent, sent.id)
        await self.client.delete_messages(ent, [sent.id])
        await self.client.send_file(ent, b"hello", file_name="a.txt",
                                    caption="cap")
        try:
            await self.import_lib("http://example.com/lib.py")
            lib = "no-error"
        except ImportError:
            lib = "https-only"
        ok, _form = await self.subinline.form(
            event.chat_id, "pick", buttons=[[
                self.Button.inline("go", self._cb, args=(41,)),
                self.Button.url("site", "https://example.com")]])
        await event.edit("me=%s ent=%s sent=%s hist=%s lib=%s form=%s" % (
            me.username, ent.chat_id, sent.id, ",".join(history), lib, ok))
"#,
        )
        .unwrap();
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let py = PyModules::start_with_handler(
            base.to_str().unwrap(),
            Some(fake_handler(Arc::clone(&seen))),
        )
        .await
        .unwrap();
        assert!(py.load_errors().is_empty(), "{:?}", py.load_errors());
        let outputs = py
            .dispatch_full("act", "", ".act", 555, 777, 10)
            .await
            .expect("act outputs");
        let html = join_html(&outputs);
        assert!(html.contains("me=owner"), "got {html}");
        assert!(html.contains("ent=-1004242"), "got {html}");
        assert!(html.contains("sent=99"), "got {html}");
        assert!(html.contains("hist=hello history,second"), "got {html}");
        assert!(html.contains("lib=https-only"), "got {html}");
        assert!(html.contains("form=True"), "got {html}");
        let kinds: Vec<String> = seen
            .lock()
            .unwrap()
            .iter()
            .filter_map(|a| a.get("kind").and_then(Value::as_str).map(str::to_string))
            .collect();
        for expected in ["get_me", "get_entity", "send_message",
                         "iter_messages", "pin_message", "delete_messages",
                         "send_file"] {
            assert!(kinds.contains(&expected.to_string()),
                    "missing action {expected} in {kinds:?}");
        }
        // Buttons arrive normalized, not as [label] text.
        let form = outputs
            .iter()
            .find(|o| o.kind == "inline_form")
            .expect("inline_form output");
        assert_eq!(form.buttons.len(), 1);
        assert_eq!(form.buttons[0][0].text, "go");
        assert_eq!(form.buttons[0][1].url.as_deref(), Some("https://example.com"));
        let token = form.buttons[0][0].data.clone().expect("callback token");
        assert!(token.len() <= 64);
        let pressed = py.callback(&token, 555, 777, 10, None).await;
        assert!(pressed.iter().any(|o| o.kind == "callback_answer"
            && o.text.contains("toast 41")), "got {pressed:?}");
        assert!(pressed.iter().any(|o| o.html.contains("pressed 41")
            && !o.buttons.is_empty()), "got {pressed:?}");
        drop(py);
        let _ = std::fs::remove_dir_all(&base);
    }


    #[tokio::test]
    async fn complex_modules_register() {
        if !python3_available() {
            return;
        }
        std::env::set_var("RCUB_NO_PIP", "1");
        let base = temp_base("complex");
        let dir = base.join("modules_loaded");
        // Base + child + Library in one file, override, alias+aliases,
        // db own-namespace forms, sibling helper import.
        std::fs::write(dir.join("_helper.py"), "VALUE = 40\n").unwrap();
        std::fs::write(dir.join("Complex.py"), r#"
# meta developer: @devname
# meta banner: https://example.com/b.png
from .. import loader, utils
from ._helper import VALUE

class MyLib(loader.Library):
    strings = {"name": "MyLib"}
    async def libcmd(self, message):
        await utils.answer(message, "lib")

class Base(loader.Module):
    strings = {"name": "BaseName"}
    async def hellocmd(self, message):
        await utils.answer(message, "base")
    async def watcher(self, message):
        pass

@loader.tds
class Complex(Base):
    strings = {"name": "Complex", "_cmd_doc_hello": "hello doc"}
    async def hellocmd(self, message):
        self.db.set("k", VALUE + 2)
        await utils.answer(message, "child:%s" % self.db.get("k"))
    async def aliascmd(self, message):
        await utils.answer(message, "alias")
    aliascmd.alias = "al1"
    aliascmd.aliases = ["al2"]
"#).unwrap();
        // Functional MCUB style + injected globals.
        std::fs::write(dir.join("FuncStyle.py"), r#"
async def funccmd(event):
    await event.reply("func:%s" % custom_prefix)

def register(kernel):
    kernel.register.command("func", funccmd)
"#).unwrap();
        // Duck-typed class without base import.
        std::fs::write(dir.join("Duck.py"), r#"
class Duck:
    async def duckcmd(self, message):
        await message.reply("duck")
"#).unwrap();
        // Unnamed module must not collide as UnknownHikkaModule.
        std::fs::write(dir.join("NoName.py"), r#"
from .. import loader, utils
class NoName(loader.Module):
    async def nonamecmd(self, message):
        await utils.answer(message, "noname")
"#).unwrap();
        // Uploader itself (device bug regression).
        let upl = PathBuf::from(std::env::var("HOME").unwrap_or_default())
            .join("workspace/your_files/Uploader.py");
        if upl.exists() {
            std::fs::copy(&upl, dir.join("Uploader.py")).unwrap();
        }
        let py = PyModules::start(base.to_str().unwrap()).await.unwrap();
        assert!(py.load_errors().is_empty(), "{:?}", py.load_errors());
        let commands = py.commands();
        for expected in ["hello", "al1", "al2", "func", "duck",
                         "noname", "upl", "uplhosts"] {
            assert!(commands.contains(&expected.to_string()),
                    "missing {expected} in {commands:?}");
        }
        assert!(!commands.contains(&"lib".to_string()),
                "Library command leaked: {commands:?}");
        let out = py.dispatch("hello", "", ".hello", 555, 777)
            .await.expect("hello dead");
        assert!(out.contains("child:42"), "got {out}");
        let meta = py.module_meta();
        let complex = meta.iter().find(|m| m.name == "Complex")
            .expect("Complex meta");
        assert_eq!(complex.author, "@devname", "{complex:?}");
        assert!(complex.banner.contains("example.com"), "{complex:?}");
        let upl_meta = meta.iter().find(|m| m.name == "Uploader")
            .expect("Uploader meta");
        assert_eq!(upl_meta.author, "@tsiklan", "{upl_meta:?}");
        assert_eq!(upl_meta.version, "1.0.2", "{upl_meta:?}");
        drop(py);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn sidecar_loads_her_modules() {
        if !python3_available() {
            return;
        }
        let src = PathBuf::from(std::env::var("HOME").unwrap_or_default())
            .join("workspace/your_files");
        let names = ["Compliments.py", "UsernameChecker.py", "firstcomment.py",
                     "EmyShotGPT.py"];
        if !names.iter().all(|n| src.join(n).exists()) {
            return;
        }
        std::env::set_var("RCUB_NO_PIP", "1");
        let base = temp_base("her");
        for name in names {
            std::fs::copy(src.join(name), base.join("modules_loaded").join(name))
                .unwrap();
        }
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let py = PyModules::start_with_handler(
            base.to_str().unwrap(),
            Some(fake_handler(Arc::clone(&seen))),
        )
        .await
        .unwrap();
        assert!(py.load_errors().is_empty(), "{:?}", py.load_errors());
        let commands = py.commands();
        for expected in ["ilike", "cmp", "un", "uchk", "fchelp", "fcadd",
                         "fcdel", "fclist"] {
            assert!(commands.contains(&expected.to_string()),
                    "missing {expected} in {commands:?}");
        }
        // firstcomment help renders; fcadd resolves the channel via RPC.
        let out = py.dispatch_full("fchelp", "", ".fchelp", 555, 777, 10)
            .await.expect("fchelp");
        assert!(!join_html(&out).is_empty());
        let out = py.dispatch_full("fcadd", "@chan", ".fcadd @chan", 555, 777, 11)
            .await.expect("fcadd");
        assert!(!join_html(&out).is_empty(), "fcadd produced nothing");
        // Compliments panel is a form with real buttons.
        let out = py.dispatch_full("ilike", "all", ".ilike all", -1004242, 777, 12)
            .await.expect("ilike");
        let form = out.iter().find(|o| !o.buttons.is_empty());
        assert!(form.is_some(), "ilike buttons missing in {out:?}");
        let token = form.unwrap().buttons[0][0].data.clone().expect("token");
        let pressed = py.callback(&token, -1004242, 888, 12, None).await;
        assert!(!pressed.is_empty(), "compliment callback produced nothing");
        // UsernameChecker runs raw TL checks through the handler.
        let out = py.dispatch_full("un", "@somefreeuser", ".un @somefreeuser",
                                   555, 777, 13)
            .await.expect("un");
        assert!(!join_html(&out).is_empty(), "un produced nothing");
        let raw_requests: Vec<String> = seen
            .lock()
            .unwrap()
            .iter()
            .filter(|a| a.get("kind").and_then(Value::as_str) == Some("raw"))
            .filter_map(|a| a.get("request").and_then(Value::as_str).map(str::to_string))
            .collect();
        assert!(raw_requests.contains(&"CheckUsernameRequest".to_string()),
                "raw checks missing: {raw_requests:?}");
        // EmyShotGPT: command descriptions reach Rust, and gptrole
        // (get_inline_temp_id) no longer AttributeErrors.
        let meta = py.command_meta();
        let role = meta.iter().find(|m| m.name == "gptrole")
            .expect("gptrole meta");
        assert!(!role.doc_ru.is_empty() && !role.doc_en.is_empty(),
                "gptrole docs empty: {role:?}");
        let out = py.dispatch_full("gptrole", "", ".gptrole", 555, 777, 14)
            .await.expect("gptrole");
        let joined = join_html(&out);
        assert!(!joined.contains("get_inline_temp_id"),
                "gptrole still broken: {joined}");
        assert!(out.iter().any(|o| o.kind == "rich_form"
                                  || o.kind == "inline_form"
                                  || !o.html.is_empty()),
                "gptrole produced nothing: {out:?}");
        drop(py);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn sidecar_events_eval_langpack_and_rich() {
        if !python3_available() {
            return;
        }
        std::env::set_var("RCUB_NO_PIP", "1");
        // Langpack fixture: eval section + __global__ buttons group.
        let base = temp_base("events");
        let packs = base.join("core/langpacks");
        std::fs::create_dir_all(&packs).unwrap();
        std::fs::write(
            packs.join("ru.yaml"),
            "lang: ru\n\neval:\n  code: KodRU\n\nbuttons:\n  __global__: 1\n  back: BackRU\n",
        )
        .unwrap();
        std::fs::write(
            packs.join("en.yaml"),
            "lang: en\n\neval:\n  code: CodeEN\n\nbuttons:\n  __global__: 1\n  back: BackEN\n",
        )
        .unwrap();
        std::env::set_var("RCUB_LANG", "ru");
        std::fs::write(
            base.join("modules_loaded/probe.py"),
            r#"
from core.lib.loader.module_base import ModuleBase, command, event
from telethon.tl.types import (
    InputRichMessage, PageBlockParagraph, PageBlockPhoto,
    TextPlain, TextBold, TextConcat)

class Probe(ModuleBase):
    name = "Probe"
    strings = {"name": "eval", "mine": "own-{x}"}

    @command("probe")
    async def cmd_probe(self, event):
        await event.edit("media=%s ent=%s reply=%s rich=%s s=%s btn=%s" % (
            event.media.kind if event.media else None,
            [e.type for e in event.entities],
            event.reply_to_msg_id,
            event.rich_message.plain_text() if event.rich_message else None,
            self.strings["code"],
            self.strings("buttons")("back")))

    @command("richprobe")
    async def cmd_rich(self, event):
        page = InputRichMessage(blocks=[
            PageBlockParagraph(TextConcat(
                [TextPlain("hi "), TextBold(TextPlain("bold"))])),
            PageBlockPhoto(photo_id=111)], photos=[], documents=[])
        await event.edit_rich(rich_message=page)

    @event("messagedeleted")
    async def on_deleted(self, event):
        await event.reply("deleted %s ch=%s" % (
            event.deleted_ids, event.channel_id))

    @event("chataction")
    async def on_action(self, event):
        await event.reply("action %s joined=%s" % (
            event.action, event.user_joined))

    @event("messageedited", pattern=r"^edit (\w+)")
    async def on_edited(self, event):
        await event.reply("edited %s" % event.pattern_match.group(1))

    @event("raw", types=["UpdateDeleteMessages"])
    async def on_raw(self, event):
        await event.reply("raw %s %s" % (
            event.raw.__tl_type__, event.raw.messages))
"#,
        )
        .unwrap();
        let py = PyModules::start(base.to_str().unwrap()).await.unwrap();
        assert!(py.load_errors().is_empty(), "{:?}", py.load_errors());
        for expected in ["chataction", "messagedeleted", "messageedited", "raw"] {
            assert!(
                py.event_types().contains(&expected.to_string()),
                "missing event type {expected} in {:?}",
                py.event_types()
            );
        }

        // dispatch_full_extra: media/entities/reply/rich reach the
        // command handler; langpack section + global group resolve.
        let out = py
            .dispatch_full_extra(
                "probe", "", ".probe", 555, 777, 10,
                json!({
                    "media": {"kind": "photo", "id": 42},
                    "photo": {"kind": "photo", "id": 42},
                    "entities": [{"type": "bold", "offset": 0, "length": 6}],
                    "reply_to_msg_id": 9,
                    "rich_message": {"blocks": [{
                        "__stub__": "PageBlockParagraph",
                        "fields": {"text": {
                            "__stub__": "TextPlain",
                            "fields": {"text": "richhi"}}}}]},
                }),
            )
            .await
            .expect("probe outputs");
        let html = join_html(&out);
        assert!(html.contains("media=photo"), "got {html}");
        assert!(html.contains("ent=[&#x27;bold&#x27;]") || html.contains("bold"), "got {html}");
        assert!(html.contains("reply=9"), "got {html}");
        assert!(html.contains("rich=richhi"), "got {html}");
        assert!(html.contains("s=KodRU"), "got {html}");
        assert!(html.contains("btn=BackRU"), "got {html}");

        // Rich prebuilt blocks serialize fully with named fields.
        let out = py
            .dispatch_full("richprobe", "", ".richprobe", 555, 777, 11)
            .await
            .expect("richprobe outputs");
        let rich = &out[0].rich;
        let blocks = rich["rich_blocks"].as_array().expect("rich_blocks");
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0]["__stub__"], "PageBlockParagraph");
        assert_eq!(
            blocks[0]["fields"]["text"]["fields"]["texts"][1]["__stub__"],
            "TextBold"
        );
        assert_eq!(blocks[1]["fields"]["photo_id"], 111);

        // Event protocol: deleted / chataction / edited / raw.
        let out = py
            .event("deleted", json!({"deleted_ids": [5, 6],
                                     "chat_id": -100999,
                                     "channel_id": 999}))
            .await;
        assert!(join_html(&out).contains("deleted [5, 6] ch=999"),
                "got {out:?}");
        let out = py
            .event("chataction", json!({"chat_id": -1001,
                                        "sender_id": 888,
                                        "message_id": 3,
                                        "action": "ChatAddUser",
                                        "text": ""}))
            .await;
        assert!(join_html(&out).contains("joined=True"), "got {out:?}");
        let out = py
            .event("edited", json!({"chat_id": 555, "sender_id": 777,
                                    "message_id": 4,
                                    "text": "edit hello",
                                    "outgoing": true}))
            .await;
        assert!(join_html(&out).contains("edited hello"), "got {out:?}");
        let out = py
            .event("raw", json!({"chat_id": -100999,
                                 "raw": {"__type__": "UpdateDeleteMessages",
                                         "messages": [5, 6]}}))
            .await;
        assert!(join_html(&out).contains("raw UpdateDeleteMessages"),
                "got {out:?}");

        // Evaluator locals: me/r/r_text/bot/client/kernel/m.
        let out = py
            .eval_py(
                "print('out', me.id, r_text, bot is not None, client is c, kernel is k)\nx = 40\nx + 2",
                json!({"chat_id": 555, "sender_id": 777,
                       "message_id": 12, "outgoing": true,
                       "text": ".py ...",
                       "reply": {"id": 9, "chat_id": 555,
                                 "sender_id": 888, "text": "replytext"},
                       "me": {"id": 777, "chat_id": 777, "kind": "user",
                              "first_name": "Owner"}}),
            )
            .await;
        let eval_out = out.iter().find(|o| o.kind == "eval")
            .expect("eval output");
        assert_eq!(eval_out.extra["result"], "42");
        assert!(eval_out.extra["stdout"].as_str().unwrap()
                    .contains("out 777 replytext True True True"),
                "got {:?}", eval_out.extra);
        assert_eq!(eval_out.extra["error"], Value::Null);

        // Language switch reaches module strings.
        py.set_language("en").await;
        let out = py
            .dispatch_full("probe", "", ".probe", 555, 777, 13)
            .await
            .expect("probe after set_language");
        let html = join_html(&out);
        assert!(html.contains("s=CodeEN"), "got {html}");
        assert!(html.contains("btn=BackEN"), "got {html}");

        std::env::set_var("RCUB_LANG", "ru");
        drop(py);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn mcub_p0_isolation_config_rich_fcfg() {
        // audit_full/07 P0: honest imports, per-module isolation,
        // live kernel.config + save_config, atomic 0600 db/config.
        // Example shape: ModuleBase + @command + rich form + fcfg
        // config (ModuleConfig published to config.json).
        if !python3_available() {
            return;
        }
        std::env::set_var("RCUB_NO_PIP", "1");
        let base = temp_base("mcubp0");
        let modules = base.join("modules_loaded");
        std::fs::write(
            base.join("config.json"),
            r#"{"language":"en","command_prefix":".",
                "inline_bot_username":"rcubtestbot",
                "api_id":123,"api_hash":"SECRET_HASH",
                "module_configs":{}}"#,
        )
        .unwrap();
        std::fs::write(
            modules.join("victim.py"),
            r#"
from core.lib.loader.module_base import ModuleBase, command

class Victim(ModuleBase):
    name = "Victim"

    async def on_load(self):
        await self.db.db_set(self.name, "secret", "victim-secret")

    @command("victimcmd")
    async def cmd_victim(self, event):
        await event.edit("victim-ok")
"#,
        )
        .unwrap();
        std::fs::write(
            modules.join("probe_p0.py"),
            r#"
from core.lib.loader.module_base import ModuleBase, command
from core.lib.loader.module_config import (
    Choice, ConfigValue, ModuleConfig, String)
from core.lib.types import Kernel
from core.lib.utils.exceptions import CallInsecure

class ProbeP0(ModuleBase):
    name = "ProbeP0"
    config = ModuleConfig(
        ConfigValue("mode", "a", description="mode",
                    validator=Choice(choices=["a", "b"])),
        ConfigValue("label", "hi", description="label",
                    validator=String()))
    strings = {"en": {"hi": "hi"}, "ru": {"hi": "privet"}}

    async def _cb(self, call):
        await call.answer("rich-cb")

    @command("p0rich")
    async def cmd_rich(self, event):
        ok, form = await self.subinline.rich_form(
            event.chat_id, "<p>rich <b>body</b></p>",
            buttons=[[
                self.Button.rich.inline("Go", self._cb, style="primary"),
                self.Button.rich.url("Site", "https://example.com"),
                self.Button.rich.switch("Sw", "query")]])
        await event.edit("rich-ok=%s mode=%s" % (ok, self.config["mode"]))

    @command("p0probe")
    async def cmd_probe(self, event):
        out = []
        def check(label, fn):
            try:
                out.append("%s=%s" % (label, fn()))
            except CallInsecure:
                out.append("%s=insecure" % label)
            except Exception as e:
                out.append("%s=err:%s" % (label, type(e).__name__))
        async def acheck(label, coro_fn):
            try:
                out.append("%s=%s" % (label, await coro_fn()))
            except CallInsecure:
                out.append("%s=insecure" % label)
            except Exception as e:
                out.append("%s=err:%s" % (label, type(e).__name__))
        await self.db.db_set(self.name, "own", "mine")
        await acheck("own_db", lambda: self.db.db_get(self.name, "own"))
        await acheck("cross_db",
                     lambda: self.db.db_get("Victim", "secret"))
        await acheck("cross_kernel_db",
                     lambda: self.kernel.db_get("Victim", "secret"))
        check("cross_set", lambda: self.db.set("Victim", "x", 1))
        check("shared_read",
              lambda: self.db.get("heroku.forums", "channel_id", "none"))
        check("loaded", lambda: self.kernel.loaded_modules)
        check("handlers", lambda: self.kernel.command_handlers)
        check("loader", lambda: self.kernel._loader)
        check("view", lambda: "ProbeP0" in
              self.kernel.loaded_modules_view and "Victim" in
              self.kernel.loaded_modules_view)
        check("sysview", lambda: "config" in
              self.kernel.system_modules_view)
        check("aliases_ro", lambda: self.kernel.aliases.__setitem__(
            "x", "y"))
        check("disconnect", lambda: self.client.disconnect)
        check("session", lambda: self.client.session)
        check("unreg_other",
              lambda: self.register.unregister_command("victimcmd"))
        check("isinstance_kernel", lambda: isinstance(self.kernel, Kernel))
        check("cfg_lang", lambda: self.kernel.config.get("language"))
        check("cfg_bot", lambda: self.kernel.config.get(
            "inline_bot_username"))
        check("cfg_secret", lambda: self.kernel.config.get("api_hash"))
        check("cfg_secret_item",
              lambda: self.kernel.config["api_hash"])
        check("bot_user", lambda: self.kernel.bot_client.username)
        check("bot_avail", lambda: self.kernel.is_bot_available())
        # config write is module-scoped until save_config flushes it
        self.kernel.config["p0_key"] = "p0_value"
        self.kernel.config["command_prefix"] = "w"
        check("cfg_write", lambda: self.kernel.config.get("p0_key"))
        check("save", lambda: self.kernel.save_config())
        # honest imports (P0-1)
        def honest():
            from core_inline.api.inline import make_cb_button
            return make_cb_button
        check("honest_inline", honest)
        def honest2():
            from core.lib.loader.dispatcher import Dispatcher
            return Dispatcher
        check("honest_dispatcher", honest2)
        def rich_buttons():
            from core.lib.rich_buttons import (
                RichCallbackButton, append_rich_buttons)
            return append_rich_buttons(
                "<p>x</p>", [[RichCallbackButton("B", "tok")]])
        check("rich_buttons", lambda: "tg-button" in rich_buttons())
        def ttl():
            from core.lib.time.cache import TTLCache
            c = TTLCache(ttl=60)
            c.set("k", 7)
            return c.get("k")
        check("ttl", ttl)
        def inline_handlers():
            from core_inline.handlers import InlineHandlers
            self.kernel.cache.set("form_x", {"inline_message_id": "2:1:9"})
            h = InlineHandlers(self.kernel, self.kernel.bot_client)
            return h.get_inline_form("form_x")["inline_message_id"]
        check("inline_handlers", inline_handlers)
        def normalize():
            from core.lib.types.inline_message import (
                _normalize_inline_message_id,
                _serialize_inline_message_id)
            obj = _normalize_inline_message_id("2:4242:9")
            return _serialize_inline_message_id(obj)
        check("normalize_id", normalize)
        await event.edit(" ".join(out))
"#,
        )
        .unwrap();
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let py = PyModules::start_with_handler(
            base.to_str().unwrap(),
            Some(fake_handler(Arc::clone(&seen))),
        )
        .await
        .unwrap();
        assert!(py.load_errors().is_empty(), "{:?}", py.load_errors());

        // fcfg surface: defaults published into config.json.
        let cfg_text = std::fs::read_to_string(base.join("config.json"))
            .unwrap();
        let cfg: Value = serde_json::from_str(&cfg_text).unwrap();
        assert_eq!(cfg["module_configs"]["ProbeP0"]["mode"], "a",
                   "cfg: {cfg}");
        assert_eq!(cfg["api_hash"], "SECRET_HASH");

        // Rich form: kind + rich buttons survive to Rust outputs.
        let outs = py
            .dispatch_full("p0rich", "", ".p0rich", 555, 777, 10)
            .await
            .expect("p0rich outputs");
        let rich = outs.iter().find(|o| o.kind == "rich_form")
            .expect("rich_form output");
        assert_eq!(rich.buttons.len(), 1, "buttons: {:?}", rich.buttons);
        assert_eq!(rich.buttons[0].len(), 3);
        assert_eq!(rich.buttons[0][0].text, "Go");
        assert_eq!(rich.buttons[0][1].url.as_deref(),
                   Some("https://example.com"));
        assert!(join_html(&outs).contains("rich-ok=True mode=a"),
                "got {:?}", join_html(&outs));

        // Isolation / config / honest-import probes.
        let out = py
            .dispatch("p0probe", "", ".p0probe", 555, 777)
            .await
            .expect("p0probe output");
        for want in [
            "own_db=mine", "cross_db=insecure",
            "cross_kernel_db=insecure", "cross_set=insecure",
            "shared_read=none", "loaded=insecure",
            "handlers=insecure", "loader=insecure", "view=True",
            "sysview=True", "disconnect=insecure", "session=insecure",
            "unreg_other=insecure", "isinstance_kernel=True",
            "cfg_lang=en", "cfg_bot=rcubtestbot", "cfg_secret=None",
            "cfg_secret_item=insecure", "bot_user=rcubtestbot",
            "bot_avail=True", "cfg_write=p0_value", "save=True",
            "honest_inline=err:ImportError",
            "honest_dispatcher=err:ImportError",
            "rich_buttons=True", "ttl=7", "inline_handlers=2:1:9",
            "normalize_id=2:4242:9",
        ] {
            assert!(out.contains(want), "missing {want} in {out}");
        }
        assert!(!out.contains("victim-secret"), "leaked: {out}");
        assert!(!out.contains("SECRET_HASH"), "leaked: {out}");
        // Victim command survived the unregister attempt.
        let out = py.dispatch("victimcmd", "", ".victimcmd", 555, 777)
            .await.expect("victimcmd");
        assert!(out.contains("victim-ok"), "got {out}");

        // save_config really persisted, secrets/module_configs intact.
        let cfg: Value = serde_json::from_str(
            &std::fs::read_to_string(base.join("config.json")).unwrap())
            .unwrap();
        assert_eq!(cfg["p0_key"], "p0_value", "cfg: {cfg}");
        // Sidecar must never persist a prefix: Rust owns it, a
        // flushed "w" resurrects the rolled-back base prefix.
        assert_eq!(cfg["command_prefix"], ".", "cfg: {cfg}");
        assert_eq!(cfg["api_hash"], "SECRET_HASH");
        assert_eq!(cfg["module_configs"]["ProbeP0"]["mode"], "a");

        // fcfg edit (Rust writes module_configs) reaches the module
        // after reload; db/config files are 0600.
        let mut cfg = cfg;
        cfg["module_configs"]["ProbeP0"]["mode"] = json!("b");
        std::fs::write(base.join("config.json"),
                       serde_json::to_string(&cfg).unwrap()).unwrap();
        py.reload().await.unwrap();
        let outs = py
            .dispatch_full("p0rich", "", ".p0rich", 555, 777, 11)
            .await
            .expect("p0rich after fcfg edit");
        assert!(join_html(&outs).contains("mode=b"),
                "got {:?}", join_html(&outs));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for name in [".rcub_db.json", "config.json"] {
                let mode = std::fs::metadata(base.join(name)).unwrap()
                    .permissions().mode() & 0o777;
                assert_eq!(mode, 0o600, "{name} mode {mode:o}");
            }
        }
        drop(py);
        let _ = std::fs::remove_dir_all(&base);
    }
    #[tokio::test]
    async fn hikka_form_gallery_list_import_lib_audit_p0() {
        if !python3_available() {
            return;
        }
        std::env::set_var("RCUB_NO_PIP", "1");
        std::env::set_var("RCUB_OWNER_ID", "777");
        let base = temp_base("auditp0");
        std::fs::write(
            base.join("modules_loaded/audit_p0.py"),
            r#"
import urllib.request
from .. import loader, utils
from ..inline.types import InlineMessage

LIB = (
    "from .. import loader\n"
    "class FooLib(loader.Library):\n"
    "    strings = {'name': 'FooLib'}\n"
    "    version = (1, 0, 0)\n"
    "    async def init(self):\n"
    "        self.inited = True\n"
    "    def hello(self):\n"
    "        return 'lib-hello'\n"
)

class _Resp:
    def __init__(self, url):
        self._url = url
    def __enter__(self):
        return self
    def __exit__(self, *a):
        return False
    def geturl(self):
        return self._url
    def read(self, n=-1):
        return LIB.encode()

class _Opener:
    def open(self, req, timeout=None):
        return _Resp(req.full_url)

urllib.request.build_opener = lambda *a, **k: _Opener()

@loader.tds
class AuditP0(loader.Module):
    strings = {"name": "AuditP0"}

    async def _cb(self, call):
        await call.answer("pressed")

    async def formcmd(self, message):
        # Canonical Hikka positional form(text, message, markup).
        form = await self.inline.form(
            "pos-form", message,
            [[{"text": "B", "callback": self._cb}]])
        no_msg = await self.inline.form("nowhere")
        await message.edit("form=%s no_msg=%s" % (
            type(form).__name__, no_msg))

    async def gallerycmd(self, message):
        await self.inline.gallery(message, "cap", [
            {"photo": "https://example.com/1.jpg", "text": "one"},
            {"photo": "https://example.com/2.jpg", "text": "two"}])

    async def listcmd(self, message):
        await self.inline.list(
            message, ["a", "b", "c", "d", "e", "f"], "hdr")

    async def checkcmd(self, message):
        v = loader.validators
        results = [
            v.Series().validate("a,b") == ["a", "b"],
            v.Series(validator=v.Integer()).validate("1,2") == [1, 2],
            v.RegExp(r"\d+").validate("123abc") == "123abc",
            v.Boolean().validate("y") is True,
            v.EntityLike().validate("me") == "me",
            v.Link().validate("tg://user?id=1").startswith("tg://"),
            v.MultiChoice(["a"]).validate("a") == ["a"],
            v.String().validate(None) == "",
            v.Hidden().validate([1]) == [1],
            v.Choice(["a"]).possible_values == ["a"],
        ]
        for bad in (lambda: v.Float(minimum=5).validate(1),
                    lambda: v.TelegramID().validate(0),
                    lambda: v.Boolean().validate(2),
                    lambda: v.Integer(digits=3).validate(12),
                    lambda: v.Emoji(length=1).validate("ab")):
            try:
                bad()
                results.append(False)
            except v.ValidationError:
                results.append(True)
        checker = self.security
        flags_ok = checker.get_flags(777) & 1 == 1 \
            and checker.get_flags(999) == 0
        lib = await self.import_lib("https://93.184.215.14/foo.py")
        ssrf = []
        for url in ("https://127.0.0.1/x.py", "https://10.0.0.5/x.py",
                    "https://localhost/x.py",
                    "https://169.254.169.254/latest"):
            try:
                await self.import_lib(url)
                ssrf.append(False)
            except ImportError:
                ssrf.append(True)
        await message.edit(
            "validators=%s flags=%s lib=%s/%s/%s ssrf=%s lookup=%s" % (
                all(results), flags_ok, type(lib).__name__,
                lib.hello(), lib.inited, all(ssrf),
                self.lookup("foolib") is lib))

    @loader.guest_command("p0guest")
    async def guest_p0(self, message):
        await utils.answer(message, "guest-ok")
"#,
        )
        .unwrap();
        std::fs::write(
            base.join("modules_loaded/audit_p0_elys.py"),
            r#"
from elys import loader, utils

@loader.tds
class AuditP0Elys(loader.Module):
    strings = {"name": "AuditP0Elys"}

    @loader.guest_command("p0elys")
    async def guest_elys(self, message):
        await utils.answer(message, "elys-guest-ok")

    async def elyscmd(self, message):
        from elys.database import Database
        db = Database(None)
        db.set("AuditP0Elys", "k", 42)
        await message.edit("elys-db=%s guest=%s" % (
            db.get("AuditP0Elys", "k"),
            "p0elys" in loader.get_guest_handlers()))
"#,
        )
        .unwrap();
        let py = PyModules::start(base.to_str().unwrap()).await.unwrap();
        let outs = py.dispatch_full("form", "", ".form", 555, 888, 1)
            .await.expect("form outputs");
        assert!(outs.iter().any(|o| o.kind == "inline_form"
            && o.text.contains("pos-form")
            && o.buttons.iter().flatten().any(|b| b.text == "B")),
            "positional form: {outs:?}");
        assert!(join_html(&outs).contains("form=InlineMessage no_msg=False"),
            "form return: {:?}", join_html(&outs));
        let outs = py.dispatch_full("gallery", "", ".gallery", 555, 888, 2)
            .await.expect("gallery outputs");
        let gallery = outs.iter().find(|o| !o.buttons.is_empty())
            .expect("gallery nav buttons");
        assert!(gallery.text.contains("one"), "gallery: {gallery:?}");
        let next = gallery.buttons[0][2].data.clone()
            .expect("gallery next token");
        let pressed = py.callback(&next, 555, 888, 2, None).await;
        assert!(pressed.iter().any(|o| o.text.contains("two")),
            "gallery page 2: {pressed:?}");
        let outs = py.dispatch_full("list", "", ".list", 555, 888, 3)
            .await.expect("list outputs");
        assert!(outs.iter().any(|o| o.text.contains("hdr")
            && o.text.contains("• a") && !o.text.contains("• f")),
            "list page 1: {outs:?}");
        let out = py.dispatch("check", "", ".check", 555, 777).await
            .expect("check output");
        assert!(out.contains(
            "validators=True flags=True lib=FooLib/lib-hello/True \
             ssrf=True lookup=True"), "check: {out}");
        let out = py.dispatch("elys", "", ".elys", 555, 777).await
            .expect("elys output");
        assert!(out.contains("elys-db=42 guest=True"), "elys: {out}");
        // Guest channel: registered via hikka/elys loader decorators,
        // reachable only on the guest channel.
        let guest = py.dispatch_channel(
            "guest", "p0guest", "", "@bot p0guest", 555, 999, 4, json!({}))
            .await;
        assert!(join_html(&guest.outputs).contains("guest-ok"),
            "guest: {:?}", guest.outputs);
        let elys_guest = py.dispatch_channel(
            "guest", "p0elys", "", "@bot p0elys", 555, 999, 5, json!({}))
            .await;
        assert!(join_html(&elys_guest.outputs).contains("elys-guest-ok"),
            "elys guest: {:?}", elys_guest.outputs);
        drop(py);
        let _ = std::fs::remove_dir_all(&base);
    }
    #[tokio::test]
    async fn sidecar_telethon_stub_tlobject_and_events() {
        if !python3_available() {
            return;
        }
        std::env::set_var("RCUB_NO_PIP", "1");
        let base = temp_base("tlstub");
        std::fs::write(
            base.join("modules_loaded/tlprobe.py"),
            r#"
from core.lib.loader.module_base import ModuleBase, command, event
from telethon import events, types, utils, custom
from telethon.tl import types as tl_types, functions, TLRequest
from telethon.tl.tlobject import TLObject
from telethon.tl.functions.channels import InviteToChannelRequest
from telethon.tl.functions.account import CheckUsernameRequest
from herokutl.tl.types import UpdateNewMessage as HerokuUpdate
from herokutl.tl.functions.channels import (
    InviteToChannelRequest as HerokuInvite)

class TlProbe(ModuleBase):
    name = "TlProbe"

    async def on_load(self):
        @self.client.on(events.NewMessage(incoming=False,
                                         pattern="stopme"))
        async def first(event: events.NewMessage.Event):
            await event.reply("first")
            raise events.StopPropagation

        @self.client.on(events.NewMessage(pattern="stopme"))
        async def second(event):
            await event.reply("second")

    @command("tlprobe")
    async def cmd_probe(self, event: events.NewMessage.Event):
        req = InviteToChannelRequest("chan", [1, 2])
        user = types.User(5, 999, "Ann")
        msg = types.Message(5, types.PeerUser(7), 1700000000, "hi")
        plain, entities = __import__(
            "telethon.extensions.html", fromlist=["parse"]).parse(
                "<b>hi</b> there")
        try:
            utils.totally_made_up
            honest = False
        except AttributeError:
            honest = True
        await event.edit(
            "ident=%s req=%s/%s cid=%s tlobj=%s user=%s/%s msg=%s/%s "
            "peer=%s html=%s/%s honest=%s custom=%s rich=%s" % (
                types.UpdateNewMessage is tl_types.UpdateNewMessage
                is HerokuUpdate
                and InviteToChannelRequest is HerokuInvite
                and functions.channels.InviteToChannelRequest
                is InviteToChannelRequest,
                req.channel, req.users,
                CheckUsernameRequest.CONSTRUCTOR_ID == 0x2714d86c,
                isinstance(req, TLRequest)
                and isinstance(types.PeerUser(1), TLObject)
                and isinstance(event, TLObject)
                and isinstance(event.sender, types.User),
                user.access_hash, user.first_name,
                msg.id, msg.text,
                types.PeerUser(1) == types.PeerUser(1)
                and types.PeerUser(1).to_dict()
                == {"_": "PeerUser", "user_id": 1},
                plain, type(entities[0]).__name__,
                honest,
                custom.Message is types.Message,
                "<h1>T</h1>" in str(custom.RichBuilder().h1("T"))))

    @event("raw", types=[types.UpdateDeleteMessages])
    async def on_raw(self, event):
        await event.reply("raw %s %s" % (
            isinstance(event.raw, types.UpdateDeleteMessages),
            event.raw.messages))

    @event("raw", types=[types.UpdateNewMessage],
           pattern="rawcheck")
    async def on_raw_new(self, event):
        await event.reply("rawnew %s %s" % (
            isinstance(event.raw, types.UpdateNewMessage),
            event.raw.message.text))
"#,
        )
        .unwrap();
        let py = PyModules::start(base.to_str().unwrap()).await.unwrap();
        assert!(py.load_errors().is_empty(), "{:?}", py.load_errors());
        assert!(base.join("compats/telethon/tl_registry.py").exists());
        let out = py.dispatch("tlprobe", "", ".tlprobe", 555, 777)
            .await.expect("tlprobe output");
        assert!(out.contains(
            "ident=True req=chan/[1, 2] cid=True tlobj=True \
             user=999/Ann msg=5/hi peer=True html=hi there/\
             MessageEntityBold honest=True custom=True rich=True"),
            "tlprobe: {out}");
        // incoming=False: only the outgoing copy reaches first;
        // StopPropagation keeps second from running at all.
        let watched = py.watcher("stopme", 555, 777, true).await;
        assert_eq!(watched, vec!["first".to_string()]);
        let watched = py.watcher("stopme", 555, 888, false).await;
        assert_eq!(watched, vec!["second".to_string()]);
        // Raw handler receives the TL object, not a namespace.
        let out = py.event("raw", json!({
            "chat_id": -100999,
            "raw": {"__type__": "UpdateDeleteMessages",
                    "messages": [5, 6]}})).await;
        assert!(join_html(&out).contains("raw True [5, 6]"),
                "raw: {out:?}");
        // Raw also sees new messages (synthesized update).
        let watched = py.watcher("rawcheck", 555, 888, false).await;
        assert_eq!(watched, vec!["rawnew True rawcheck".to_string()]);
        drop(py);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn utils_answer_intermediate_edit_is_live_not_collapsed() {
        if !python3_available() {
            return;
        }
        std::env::set_var("RCUB_NO_PIP", "1");
        // Speedtest shape: answer(running), long work, answer(done).
        // The running edit must reach Telegram (RPC) before the
        // handler continues, not collapse into the final output.
        let module = r#"
from heroku import loader, utils

class SpeedProbe(loader.Module):
    strings = {"name": "SpeedProbe", "running": "RUNNING",
               "done": "DONE"}

    async def speedcmd(self, message):
        message = await utils.answer(
            message, self.strings("running"))
        me = await self.client.get_me()
        await utils.answer(
            message,
            self.strings("done") + ":" + str(me.username))

    async def plaincmd(self, message):
        await utils.answer(message, self.strings("running"))
        await utils.answer(message, self.strings("done"))

    async def replyeditcmd(self, message):
        sent = await message.reply("draft")
        await sent.edit("final-reply")

    async def animatecmd(self, message):
        await utils.animate(message, ["F1", "F2"], interval=0.01)
"#;
        let base = temp_base("live-edit");
        std::fs::write(
            base.join("modules_loaded/speedprobe.py"), module)
            .unwrap();
        let seen = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let seen_handler = Arc::clone(&seen);
        let handler: ActionHandler = Arc::new(move |action: Value| {
            let seen = Arc::clone(&seen_handler);
            Box::pin(async move {
                let kind = action.get("kind")
                    .and_then(Value::as_str).unwrap_or("").to_string();
                // get_me proves ordering: it only reports
                // seen-running if the RUNNING edit RPC already
                // arrived before the handler asked.
                let running_seen = seen.lock().unwrap().iter().any(|a| {
                    a.get("kind").and_then(Value::as_str)
                        == Some("edit_message")
                        && a.get("text").and_then(Value::as_str)
                            == Some("RUNNING")
                });
                seen.lock().unwrap().push(action.clone());
                Ok(match kind.as_str() {
                    "get_me" => json!({
                        "id": 777, "chat_id": 777, "kind": "user",
                        "username": if running_seen {
                            "seen-running"
                        } else {
                            "not-seen"
                        },
                        "first_name": "Owner"}),
                    "edit_message" => json!({
                        "id": action.get("message_id").cloned()
                            .unwrap_or(json!(0)),
                        "chat_id": action.get("chat_id").cloned()
                            .unwrap_or(json!(0)),
                        "text": action.get("text").cloned()
                            .unwrap_or(json!("")),
                        "outgoing": true}),
                    _ => json!(true),
                })
            })
        });
        let py = PyModules::start_with_handler(
            base.to_str().unwrap(), Some(handler)).await.unwrap();
        assert!(py.load_errors().is_empty(), "{:?}", py.load_errors());
        let outputs = py.dispatch_full(
            "speed", "", ".speed", 555, 777, 10).await
            .expect("speed outputs");
        let edits: Vec<Value> = seen.lock().unwrap().iter()
            .filter(|a| a.get("kind").and_then(Value::as_str)
                == Some("edit_message"))
            .cloned().collect();
        let texts: Vec<&str> = edits.iter()
            .map(|a| a.get("text").and_then(Value::as_str)
                .unwrap_or(""))
            .collect();
        assert_eq!(texts, ["RUNNING", "DONE:seen-running"],
                   "live edits: {edits:?}");
        assert!(edits.iter().all(|a|
            a.get("chat_id").and_then(Value::as_i64) == Some(555)
            && a.get("message_id").and_then(Value::as_i64)
                == Some(10)),
            "edit targets: {edits:?}");
        assert!(!outputs.iter().any(|o| o.kind == "edit"),
                "live edits must not also render as outputs: \
                 {outputs:?}");
        // Result shape kept: one live_edit marker with the final
        // text (pipeline/dispatch consumers), renderers skip it.
        let markers: Vec<&PyOutput> = outputs.iter()
            .filter(|o| o.kind == "live_edit").collect();
        assert_eq!(markers.len(), 1, "markers: {outputs:?}");
        assert!(markers[0].text.contains("DONE:seen-running"),
                "marker: {:?}", markers[0]);
        // Editing a not-yet-sent reply still rewrites that pending
        // reply output instead of RPC-editing a synthetic message.
        let outputs = py.dispatch_full(
            "replyedit", "", ".replyedit", 555, 777, 11).await
            .expect("replyedit outputs");
        assert!(outputs.iter().any(|o| o.kind == "reply"
            && o.text.contains("final-reply")),
            "replyedit: {outputs:?}");
        // animate frames are live edits too, in frame order.
        let before = seen.lock().unwrap().len();
        py.dispatch_full("animate", "", ".animate", 555, 777, 12)
            .await.expect("animate outputs");
        let frames: Vec<String> = seen.lock().unwrap()[before..]
            .iter()
            .filter(|a| a.get("kind").and_then(Value::as_str)
                == Some("edit_message"))
            .map(|a| a.get("text").and_then(Value::as_str)
                .unwrap_or("").to_string())
            .collect();
        assert_eq!(frames, ["F1", "F2"], "animate frames");
        drop(py);
        let _ = std::fs::remove_dir_all(&base);

        // No client wired: edits fall back to the collector output
        // (host tests / offline), final text still delivered.
        let base = temp_base("live-edit-noclient");
        std::fs::write(
            base.join("modules_loaded/speedprobe.py"), module)
            .unwrap();
        let py = PyModules::start(base.to_str().unwrap())
            .await.unwrap();
        let outputs = py.dispatch_full(
            "plain", "", ".plain", 555, 777, 10).await
            .expect("plain outputs");
        assert!(outputs.iter().any(|o| o.kind == "edit"
            && o.text.contains("DONE")),
            "no-client fallback: {outputs:?}");
        drop(py);
        let _ = std::fs::remove_dir_all(&base);
    }

}
