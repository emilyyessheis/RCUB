// author: @buthot
// RCUB inline / rich forms: Rust port of MCUB-fork (testing) `core_inline/`,
// `core/lib/loader/inline.py`, `core/lib/rich_buttons.py` and
// `core/lib/types/inline_message.py`. Design, form ids (`form_<16 hex>`),
// callback conventions and user-facing texts follow the original.
//
// Transport is the Telegram Bot API over a `curl` subprocess (no extra
// crates): getMe, sendMessage, editMessageText, answerInlineQuery,
// answerCallbackQuery, getUpdates long-poll, etc. On top of that this
// module owns the MTProto half (grammers, TL layer 233): rich HTML ->
// native PageBlock conversion, `messages.sendMessage`/`editMessage`/
// `editInlineBotMessage` with `rich_message`, rich inline results and
// rich-file upload, plus BotFather provisioning (`bots.createBot` /
// `bots.exportBotToken` first, BotFather dialog fallback, Bot API
// configure; `/setinline` + `/setinlinefeedback` have no API and go
// through the dialog like the original).
//
// Wiring (parent): `mod inline;` plus, when `inline_bot_token` is set,
// build ONE shared state and spawn the shared loop, e.g.
// `let shared = InlineShared::arc(owner_id);`
// `let _bot = shared.spawn_bot(token, username, tx);`
// (equivalently `spawn_inline_bot_shared(token, username, tx, shared.clone())`
// or `run_inline_bot_shared(...)` awaited in a task). Keep the same
// `Arc<InlineShared>` in command handlers: `shared.create_form(session)`
// registers a form whose `form_...` query is auto-answered ONLY to
// admins/allowed users/the form owner/its allow-list,
// `shared.make_callback_button(...)` registers an allow-checked callback,
// and `shared.register_inline_handler(...)` annotates inline queries.
// Handle `InlineEvent`s from the channel: `CallbackQuery` (already
// allow-checked; denied presses arrive as `CallbackDenied` and were
// answered with the no-access text), `InlineQuery` (non-form),
// `BotCommand` (`/start` etc. sent to the bot), `GuestQuery`
// (answer via `BotApiClient::answer_guest_query`/`answer_guest_text`),
// `ChosenInlineResult`, `Message`, `Ready`, `Error`.
// Rich forms: `session.to_input_rich_message(&files, RichOptions::default())`
// then `mtproto_edit_inline_rich_message(&client, &inline_id, rich, fallback,
// session.keyboard.as_ref().and_then(|kb| kb.to_reply_markup()))`.
// Provisioning: `provision_bot(Some(&user_client), ProvisionOptions::default())`
// and persist the returned token/username to config.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;

/// Live Bot API curl children. A getUpdates long-poll curl orphaned
/// by process exit (`.restart` = exit 42) keeps holding the bot's
/// update stream server-side for up to ~40 s: the new process gets
/// 409 Conflict, backs off, and every inline form looks dead after
/// restart. Track pids so restart/stop can kill them first.
static CURL_PIDS: Mutex<Vec<u32>> = Mutex::new(Vec::new());

fn curl_pid_register(pid: u32) {
    if let Ok(mut pids) = CURL_PIDS.lock() {
        pids.push(pid);
    }
}

fn curl_pid_unregister(pid: u32) {
    if let Ok(mut pids) = CURL_PIDS.lock() {
        pids.retain(|p| *p != pid);
    }
}

/// Kill every in-flight Bot API curl (restart/stop path).
///
/// Direct `kill(2)` syscall, NOT an external `kill` binary: on the
/// device (Termux/Alpine) `kill` may exist only as a shell builtin,
/// so `Command::new("kill")` failed silently, the orphaned
/// getUpdates curl kept the bot stream for its full --max-time
/// (~40 s), and the new process sat in suppressed 409s with dead
/// forms. Also wait (bounded) for the children to actually die so
/// their sockets close before run.sh respawns us into the race.
pub fn kill_bot_api_children() {
    let pids: Vec<u32> = CURL_PIDS
        .lock()
        .map(|mut p| std::mem::take(&mut *p))
        .unwrap_or_default();
    if pids.is_empty() {
        return;
    }
    for pid in &pids {
        kill_pid(*pid, 9);
    }
    // SIGKILL delivery is async; poll existence for up to ~500 ms.
    for _ in 0..50 {
        if pids.iter().all(|pid| !pid_alive(*pid)) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    eprintln!(
        " [inline] killed {} bot api curl child(ren) before exit",
        pids.len()
    );
}

#[cfg(unix)]
fn kill_pid(pid: u32, sig: i32) {
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    // SAFETY: plain kill(2) on a pid we spawned and registered.
    unsafe {
        kill(pid as i32, sig);
    }
}

#[cfg(not(unix))]
fn kill_pid(pid: u32, _sig: i32) {
    let _ = std::process::Command::new("kill")
        .arg("-9")
        .arg(pid.to_string())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

#[cfg(unix)]
fn pid_alive(pid: u32) -> bool {
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    // SAFETY: signal 0 only probes existence.
    if unsafe { kill(pid as i32, 0) } != 0 {
        return false;
    }
    // A zombie child already closed its sockets; do not burn the
    // whole death-wait on it (tokio reaps it, exit reparents it).
    if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        if stat.rsplit(") ").next().is_some_and(|rest| rest.starts_with('Z')) {
            return false;
        }
    }
    true
}

#[cfg(not(unix))]
fn pid_alive(_pid: u32) -> bool {
    false
}

/// Default form TTL in seconds for direct `create_inline_form(ttl=3600)`.
pub const DEFAULT_FORM_TTL: u64 = 3600;
/// Default TTL of the module-facing `subinline.form`/`rich_form` (200s in
/// the original) — use this in wiring, not `DEFAULT_FORM_TTL`.
pub const DEFAULT_MODULE_FORM_TTL: u64 = 200;
/// Live rich forms stream for as long as generation runs and keep
/// working buttons (Stop/Steer/Actions) afterwards; the 200s module
/// default expired mid-generation. Live/rich forms live a day;
/// explicit ttl=0 (never) is preserved.
pub const LIVE_FORM_TTL: u64 = 86400;
pub fn live_form_ttl(requested: u64) -> u64 {
    if requested == 0 { 0 } else { requested.max(LIVE_FORM_TTL) }
}
/// Default temporary-callback TTL in seconds (`register_inline_callback(ttl=900)`).
pub const DEFAULT_CALLBACK_TTL: u64 = 900;
/// Prefix of the "why no access" denial callback (`why_inline:<token>`).
pub const INLINE_DENIAL_CALLBACK_PREFIX: &str = "why_inline:";
/// `tg://btn/<id>` link prefix used by inline-temp articles in the original.
pub const BTN_URL_PREFIX: &str = "tg://btn/";
/// Bot API base; a `/test` suffix is appended for the test backend.
pub const BOT_API_BASE: &str = "https://api.telegram.org/bot";

const NO_ACCESS_TEXT: &str = "Простите, но у вас нету доступа!";
const FORM_NOT_FOUND_TEXT: &str = "Фopмa нe нaйдeнa или иcтeклa";
const FORM_EXPIRED_TEXT: &str = "Фopмa нe нaйдeнa";

pub type InlineResult<T> = Result<T, InlineError>;

/// Process-wide MTProto inline-bot client, mirrored from
/// `InlineShared::set_bot_client` for call sites that only hold the
/// user client (module action executor): inline rich edits must be
/// issued by the bot account, the user account gets
/// BOT_METHOD_INVALID / MESSAGE_ID_INVALID (original `_inline_client`).
static MTPROTO_BOT_CLIENT: Mutex<Option<grammers_client::Client>> =
    Mutex::new(None);

pub fn mtproto_bot_client() -> Option<grammers_client::Client> {
    MTPROTO_BOT_CLIENT.lock().ok().and_then(|c| c.clone())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineError {
    /// curl could not be spawned / exited non-zero / produced no JSON.
    Transport(String),
    /// Bot API answered `{"ok": false, ...}`.
    Api {
        error_code: i64,
        description: String,
        retry_after: Option<u64>,
    },
    /// Local validation failed (button, rich row, callback data, ...).
    Invalid(String),
    /// Form / callback entry missing or expired.
    NotFound(String),
}

impl std::fmt::Display for InlineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            InlineError::Transport(s) => write!(f, "inline bot transport error: {s}"),
            InlineError::Api {
                error_code,
                description,
                ..
            } => write!(f, "Bot API error {error_code}: {description}"),
            InlineError::Invalid(s) => write!(f, "invalid inline data: {s}"),
            InlineError::NotFound(s) => write!(f, "not found: {s}"),
        }
    }
}
impl std::error::Error for InlineError {}

fn invalid<T>(msg: impl Into<String>) -> InlineResult<T> {
    Err(InlineError::Invalid(msg.into()))
}

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

static TOKEN_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Random hex string of `bytes * 2` chars (uuid4-hex style in the original).
/// Reads /dev/urandom; falls back to time/pid/counter mixing.
pub fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    let filled = std::fs::File::open("/dev/urandom")
        .and_then(|mut f| {
            use std::io::Read;
            f.read_exact(&mut buf)
        })
        .is_ok();
    if !filled {
        let mut state = unix_now()
            ^ ((std::process::id() as u64) << 32)
            ^ TOKEN_COUNTER.fetch_add(0x9e37_79b9_7f4a_7c15, Ordering::Relaxed);
        for b in buf.iter_mut() {
            // xorshift64*
            state ^= state >> 12;
            state ^= state << 25;
            state ^= state >> 27;
            *b = (state.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 56) as u8;
        }
    }
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

/// `form_<16 hex>` — same shape as `_make_form_id()` in the original.
pub fn new_form_id() -> String {
    format!("form_{}", random_hex(8))
}

/// 32-hex callback token, same shape as `uuid.uuid4().hex` in the original.
pub fn new_callback_token() -> String {
    random_hex(16)
}

pub fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub fn escape_html_attr(s: &str) -> String {
    escape_html(s).replace('"', "&quot;")
}

/// Auto-patch a module's rich HTML without touching the module:
/// fragments a module composed itself but that arrived escaped
/// (`&lt;tg-emoji emoji-id=&quot;1&quot;&gt;🔗&lt;/tg-emoji&gt;`,
/// e.g. through a table cell) are unescaped back for a whitelist of
/// safe inline tags only; anything else stays escaped text. When
/// the account has no Premium, premium emoji (tg-emoji / emoji /
/// tg://emoji href) degrade to their plain fallback emoji in any
/// case, so rich forms never show raw tags or lose the emoji.
pub fn patch_module_rich_html(html: &str, premium: bool) -> String {
    let unescaped = unescape_safe_rich_tags(html);
    if premium {
        unescaped
    } else {
        downgrade_premium_emoji_html(&unescaped)
    }
}

fn unescape_safe_rich_tags(html: &str) -> String {
    const SAFE: &[&str] = &[
        "b", "strong", "i", "em", "u", "s", "del", "strike", "code",
        "tg-spoiler", "spoiler", "sub", "sup", "mark",
    ];
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(pos) = rest.find("&lt;") {
        out.push_str(&rest[..pos]);
        let tail = &rest[pos + 4..];
        let Some(end) = tail.find("&gt;") else {
            out.push_str("&lt;");
            rest = tail;
            continue;
        };
        let inner = &tail[..end];
        let decoded = decode_html_entities(inner);
        let body = decoded.trim();
        let closing = body.starts_with('/');
        let name: String = body
            .trim_start_matches('/')
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect::<String>()
            .to_ascii_lowercase();
        let replacement: Option<String> = if SAFE.contains(&name.as_str())
            && (body == name || body == format!("/{name}"))
        {
            Some(format!("<{body}>"))
        } else if (name == "tg-emoji" || name == "emoji") && !closing {
            let id = ["emoji-id=\"", "document_id=\"", "id=\""]
                .iter()
                .find_map(|key| {
                    let start = body.find(key)? + key.len();
                    let value = &body[start..];
                    let stop = value.find('"')?;
                    Some(&value[..stop])
                })
                .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()));
            id.map(|id| format!("<tg-emoji emoji-id=\"{id}\">"))
        } else if (name == "tg-emoji" || name == "emoji") && closing {
            Some("</tg-emoji>".to_string())
        } else if name == "a" && !closing {
            let href = body.find("href=\"").and_then(|start| {
                let value = &body[start + 6..];
                value.find('"').map(|stop| &value[..stop])
            });
            href.filter(|href| {
                href.starts_with("https://")
                    || href.starts_with("http://")
                    || href.starts_with("tg://")
            })
            .map(|href| format!("<a href=\"{}\">", escape_html_attr(href)))
        } else if name == "a" && closing {
            Some("</a>".to_string())
        } else if name == "br" {
            Some("<br/>".to_string())
        } else {
            None
        };
        match replacement {
            Some(tag) => {
                out.push_str(&tag);
                rest = &tail[end + 4..];
            }
            None => {
                out.push_str("&lt;");
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

/// tg-emoji / emoji / tg://emoji href -> inner plain fallback emoji.
pub fn downgrade_premium_emoji_html(html: &str) -> String {
    let mut out = html.to_string();
    for (open, close) in [("<tg-emoji", "</tg-emoji>"), ("<emoji", "</emoji>")] {
        loop {
            let Some(start) = out.find(open) else { break };
            let Some(tag_end) = out[start..].find('>') else { break };
            out.replace_range(start..start + tag_end + 1, "");
            if let Some(close_pos) = out[start..].find(close) {
                out.replace_range(start + close_pos..start + close_pos + close.len(), "");
            }
        }
    }
    loop {
        let Some(start) = out.find("<a href=\"tg://emoji?id=") else { break };
        let Some(tag_end) = out[start..].find('>') else { break };
        out.replace_range(start..start + tag_end + 1, "");
        if let Some(close_pos) = out[start..].find("</a>") {
            out.replace_range(start + close_pos..start + close_pos + 4, "");
        }
    }
    out
}

/// Decode the HTML entities Telegram texts actually carry.
pub fn decode_html_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let tail = &rest[pos..];
        let Some(end) = tail.find(';') else {
            out.push_str(tail);
            return out;
        };
        if end > 10 {
            out.push('&');
            rest = &tail[1..];
            continue;
        }
        let ent = &tail[1..end];
        let decoded: Option<String> = match ent {
            "amp" => Some("&".into()),
            "lt" => Some("<".into()),
            "gt" => Some(">".into()),
            "quot" => Some("\"".into()),
            "apos" | "#39" => Some("'".into()),
            "nbsp" => Some("\u{00a0}".into()),
            _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                u32::from_str_radix(&ent[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
                    .map(|c| c.to_string())
            }
            _ if ent.starts_with('#') => ent[1..]
                .parse::<u32>()
                .ok()
                .and_then(char::from_u32)
                .map(|c| c.to_string()),
            _ => None,
        };
        match decoded {
            Some(d) => {
                out.push_str(&d);
                rest = &tail[end + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Strip HTML tags to plain text (`<br>`/block ends become newlines).
/// Premium-emoji tags keep their inner fallback emoji.
pub fn html_to_plain(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(pos) = rest.find('<') {
        out.push_str(&rest[..pos]);
        let tail = &rest[pos..];
        let Some(end) = tail.find('>') else {
            out.push_str(tail);
            return decode_html_entities(&out);
        };
        let tag = tail[1..end].trim().to_ascii_lowercase();
        let name = tag
            .trim_start_matches('/')
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or("");
        if name == "br"
            || (tag.starts_with('/')
                && matches!(
                    name,
                    "p" | "div" | "blockquote" | "li" | "h1" | "h2" | "h3" | "h4" | "tr"
                ))
        {
            out.push('\n');
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    let text = decode_html_entities(&out);
    // Collapse the blank lines block tags tend to leave behind.
    let mut lines: Vec<&str> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() && lines.last().map(|l: &&str| l.trim().is_empty()) == Some(true)
        {
            continue;
        }
        lines.push(line);
    }
    lines.join("\n").trim().to_string()
}

/// Rich HTML -> HTML Telegram actually accepts in a plain message /
/// Bot API article. Bot API has no rich_message in inline results, and
/// feeding it `<details>/<p>/<tg-pill>/<summary>` makes it reject the
/// whole text ("can't parse entities"); the old retry then stripped
/// parse_mode and shipped the raw tags to the chat. Convert instead:
/// details -> expandable blockquote, summary -> bold header line,
/// paragraphs/headings/lists -> newlines, pills/badges/mark/cite and
/// other rich-only tags -> their inner text, tg-button -> inner text
/// (real buttons travel in the keyboard). Supported tags (b/i/u/s/
/// code/pre/blockquote/a/tg-emoji/tg-spoiler) pass through, nesting is
/// repaired, blockquotes never nest.
pub fn rich_html_to_plain_html(html: &str) -> String {
    fn push_nl(out: &mut String) {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
    }
    fn push_text(out: &mut String, text: &str) {
        // Escape bare '&' that is not an entity; keep entities as-is.
        let mut rest = text;
        while let Some(pos) = rest.find('&') {
            out.push_str(&rest[..pos]);
            let tail = &rest[pos..];
            let entity_len = tail[1..]
                .find(';')
                .filter(|end| {
                    *end <= 10
                        && tail[1..=*end]
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '#')
                })
                .map(|end| end + 2);
            match entity_len {
                Some(len) => {
                    out.push_str(&tail[..len]);
                    rest = &tail[len..];
                }
                None => {
                    out.push_str("&amp;");
                    rest = &tail[1..];
                }
            }
        }
        out.push_str(rest);
    }
    let mut out = String::with_capacity(html.len());
    // (source tag name, emitted closing tag if any)
    let mut stack: Vec<(String, Option<&'static str>)> = Vec::new();
    let mut quote_depth = 0usize;
    let mut link_depth = 0usize;
    let mut rest = html;
    while let Some(pos) = rest.find('<') {
        push_text(&mut out, &rest[..pos]);
        let tail = &rest[pos..];
        // Find the tag end, respecting quoted attribute values.
        let mut quote: Option<char> = None;
        let mut tag_end = None;
        for (i, c) in tail.char_indices().skip(1) {
            match quote {
                Some(q) if c == q => quote = None,
                Some(_) => {}
                None if c == '"' || c == '\'' => quote = Some(c),
                None if c == '>' => {
                    tag_end = Some(i);
                    break;
                }
                None if c == '<' => break,
                None => {}
            }
        }
        let Some(tag_end) = tag_end else {
            // Not a tag: literal '<'.
            out.push_str("&lt;");
            rest = &tail[1..];
            continue;
        };
        let inner = &tail[1..tag_end];
        let closing = inner.starts_with('/');
        let body = inner.trim_start_matches('/').trim();
        let self_closing = body.ends_with('/');
        let name: String = body
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect::<String>()
            .to_ascii_lowercase();
        if name.is_empty() {
            out.push_str("&lt;");
            rest = &tail[1..];
            continue;
        }
        let attrs = parse_tag_attrs(&body[name.len()..]);
        rest = &tail[tag_end + 1..];
        if closing {
            if let Some(idx) = stack.iter().rposition(|(n, _)| *n == name) {
                while stack.len() > idx {
                    let (open_name, emitted) = stack.pop().unwrap();
                    if let Some(close) = emitted {
                        out.push_str(close);
                        if close == "</blockquote>" {
                            quote_depth = quote_depth.saturating_sub(1);
                        }
                        if close == "</a>" {
                            link_depth = link_depth.saturating_sub(1);
                        }
                    }
                    match open_name.as_str() {
                        "summary" | "p" | "div" | "li" | "tr" | "h1" | "h2"
                        | "h3" | "h4" | "h5" | "h6" | "footer" | "header"
                        | "section" | "article" | "table" | "ul" | "ol" => {
                            push_nl(&mut out)
                        }
                        "td" | "th" => out.push_str(" | "),
                        _ => {}
                    }
                }
            }
            continue;
        }
        let stack_before = stack.len();
        match name.as_str() {
            "br" => out.push('\n'),
            "hr" => {
                push_nl(&mut out);
                out.push_str("———\n");
            }
            "img" => {
                if let Some(alt) = attr(&attrs, "alt").filter(|a| !a.is_empty()) {
                    push_text(&mut out, alt);
                }
            }
            "details" => {
                push_nl(&mut out);
                if quote_depth == 0 {
                    out.push_str("<blockquote expandable>");
                    quote_depth += 1;
                    stack.push((name, Some("</blockquote>")));
                } else {
                    stack.push((name, None));
                }
            }
            "summary" => {
                out.push_str("<b>");
                stack.push((name, Some("</b>")));
            }
            "blockquote" => {
                push_nl(&mut out);
                if quote_depth == 0 {
                    if attrs.iter().any(|(k, _)| k == "expandable") {
                        out.push_str("<blockquote expandable>");
                    } else {
                        out.push_str("<blockquote>");
                    }
                    quote_depth += 1;
                    stack.push((name, Some("</blockquote>")));
                } else {
                    stack.push((name, None));
                }
            }
            "p" | "div" | "footer" | "header" | "section" | "article"
            | "table" | "ul" | "ol" | "tr" => {
                push_nl(&mut out);
                stack.push((name, None));
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                push_nl(&mut out);
                out.push_str("<b>");
                stack.push((name, Some("</b>")));
            }
            "li" => {
                push_nl(&mut out);
                out.push_str("• ");
                stack.push((name, None));
            }
            "b" | "strong" | "tg-button" | "tg-pill" | "tg-badge" => {
                out.push_str("<b>");
                stack.push((name, Some("</b>")));
            }
            "i" | "em" | "cite" => {
                out.push_str("<i>");
                stack.push((name, Some("</i>")));
            }
            "u" | "ins" => {
                out.push_str("<u>");
                stack.push((name, Some("</u>")));
            }
            "s" | "del" | "strike" => {
                out.push_str("<s>");
                stack.push((name, Some("</s>")));
            }
            "code" => {
                // <pre class=language-..> already emitted <code>;
                // a nested <code> would double it.
                if stack.iter().any(|(n, e)| n == "pre"
                    && e.map(|c| c.contains("</code>")).unwrap_or(false)) {
                    stack.push((name, None));
                } else {
                    out.push_str("<code>");
                    stack.push((name, Some("</code>")));
                }
            }
            "pre" => {
                match attr(&attrs, "class")
                    .filter(|c| c.starts_with("language-"))
                {
                    Some(class) => {
                        out.push_str(&format!(
                            "<pre><code class=\"{}\">",
                            escape_html_attr(class)
                        ));
                        stack.push((name, Some("</code></pre>")));
                    }
                    None => {
                        out.push_str("<pre>");
                        stack.push((name, Some("</pre>")));
                    }
                }
            }
            "a" => {
                let href = attr(&attrs, "href").unwrap_or("");
                let emoji_id = href
                    .strip_prefix("tg://emoji?id=")
                    .map(|id| id.split('&').next().unwrap_or("").trim())
                    .filter(|id| {
                        !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())
                    });
                if let Some(id) = emoji_id {
                    out.push_str(&format!("<tg-emoji emoji-id=\"{id}\">"));
                    stack.push((name, Some("</tg-emoji>")));
                } else if link_depth == 0
                    && !href.is_empty()
                    && !href.starts_with("tg://btn/")
                    && (href.starts_with("https://")
                        || href.starts_with("http://")
                        || href.starts_with("tg://")
                        || href.starts_with("mailto:")
                        || href.starts_with("tel:"))
                {
                    out.push_str(&format!(
                        "<a href=\"{}\">",
                        escape_html_attr(href)
                    ));
                    link_depth += 1;
                    stack.push((name, Some("</a>")));
                } else {
                    stack.push((name, None));
                }
            }
            "tg-emoji" | "emoji" => {
                let id = attr(&attrs, "emoji-id")
                    .or_else(|| attr(&attrs, "document_id"))
                    .or_else(|| attr(&attrs, "id"))
                    .filter(|id| {
                        !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())
                    });
                match id {
                    Some(id) => {
                        out.push_str(&format!("<tg-emoji emoji-id=\"{id}\">"));
                        stack.push((name, Some("</tg-emoji>")));
                    }
                    None => stack.push((name, None)),
                }
            }
            "tg-spoiler" | "spoiler" => {
                out.push_str("<tg-spoiler>");
                stack.push((name, Some("</tg-spoiler>")));
            }
            "time" => {
                match attr(&attrs, "datetime") {
                    Some(dt) => out.push_str(&format!(
                        "<tg-time unix=\"{}\">",
                        escape_html_attr(dt)
                    )),
                    None => out.push_str("<tg-time>"),
                }
                stack.push((name, Some("</tg-time>")));
            }
            _ => {
                if !self_closing {
                    stack.push((name, None));
                }
            }
        }
        if self_closing && stack.len() > stack_before {
            if let Some((_, emitted)) = stack.pop() {
                if let Some(close) = emitted {
                    out.push_str(close);
                }
            }
        }
    }
    push_text(&mut out, rest);
    while let Some((_, emitted)) = stack.pop() {
        if let Some(close) = emitted {
            out.push_str(close);
        }
    }
    // Collapse 3+ newlines (outside <pre> content this is cosmetic;
    // rich generators do not put blank-line runs inside pre).
    let mut collapsed = String::with_capacity(out.len());
    let mut newlines = 0usize;
    for c in out.chars() {
        if c == '\n' {
            newlines += 1;
            if newlines <= 2 {
                collapsed.push(c);
            }
        } else {
            newlines = 0;
            collapsed.push(c);
        }
    }
    collapsed.trim().to_string()
}

/// Bot API-safe HTML for `text` (rich tags converted, premium href ->
/// tg-emoji), capped at `limit` chars: overlong texts degrade to
/// truncated plain text instead of a parse/length error.
pub fn bot_safe_html(text: &str, limit: usize) -> String {
    let converted = rich_html_to_plain_html(&bot_html(text));
    if converted.chars().count() <= limit {
        return converted;
    }
    let plain = html_to_plain(&converted);
    let mut truncated: String = plain.chars().take(limit.saturating_sub(1)).collect();
    truncated.push('…');
    escape_html(&truncated)
}

// ---------------------------------------------------------------------------
// Buttons (core_inline/api/inline.py: InlineButton / InlineKeyboard)
// ---------------------------------------------------------------------------

/// Button colour style. `Link` exists only in rich page buttons
/// (`rich_buttons.py`); Bot API keyboards accept primary/success/danger,
/// so `Link` is omitted from Bot API JSON instead of failing the request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ButtonStyle {
    Primary,
    Success,
    Danger,
    Link,
}

impl ButtonStyle {
    pub fn as_str(&self) -> &'static str {
        match self {
            ButtonStyle::Primary => "primary",
            ButtonStyle::Success => "success",
            ButtonStyle::Danger => "danger",
            ButtonStyle::Link => "link",
        }
    }
    pub fn parse(s: &str) -> Option<ButtonStyle> {
        match s.trim().to_ascii_lowercase().as_str() {
            "primary" => Some(ButtonStyle::Primary),
            "success" => Some(ButtonStyle::Success),
            "danger" => Some(ButtonStyle::Danger),
            "link" => Some(ButtonStyle::Link),
            _ => None,
        }
    }
    fn bot_api(self) -> Option<&'static str> {
        match self {
            ButtonStyle::Link => None,
            other => Some(other.as_str()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ButtonKind {
    Callback { data: String },
    Url { url: String },
    WebApp { url: String },
    /// `switch_inline_query` (choose a chat) or, when `current_chat`,
    /// `switch_inline_query_current_chat` (the Hikka `input` button).
    SwitchInline { query: String, current_chat: bool },
    CopyText { text: String },
    CallbackGame,
    /// Reply-keyboard only in Bot API; kept for dict parity with the original.
    RequestContact,
    RequestLocation,
    /// Rich page buttons only; rendered as a disabled rich button.
    Disabled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InlineButton {
    pub text: String,
    pub kind: ButtonKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<ButtonStyle>,
    /// Premium (custom) emoji id shown before the label
    /// (`icon_custom_emoji_id` in Bot API, `icon=` in Telethon-MCUB).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emoji_id: Option<String>,
}

impl InlineButton {
    fn new(text: impl Into<String>, kind: ButtonKind) -> InlineButton {
        InlineButton {
            text: text.into(),
            kind,
            style: None,
            emoji_id: None,
        }
    }
    pub fn callback(text: impl Into<String>, data: impl Into<String>) -> InlineButton {
        Self::new(text, ButtonKind::Callback { data: data.into() })
    }
    pub fn url(text: impl Into<String>, url: impl Into<String>) -> InlineButton {
        Self::new(text, ButtonKind::Url { url: url.into() })
    }
    pub fn web_app(text: impl Into<String>, url: impl Into<String>) -> InlineButton {
        Self::new(text, ButtonKind::WebApp { url: url.into() })
    }
    /// Switch to inline mode in another chat (`switch_inline_query`).
    pub fn switch_inline(text: impl Into<String>, query: impl Into<String>) -> InlineButton {
        Self::new(
            text,
            ButtonKind::SwitchInline {
                query: query.into(),
                current_chat: false,
            },
        )
    }
    /// Switch to inline mode in the current chat.
    pub fn switch_current(text: impl Into<String>, query: impl Into<String>) -> InlineButton {
        Self::new(
            text,
            ButtonKind::SwitchInline {
                query: query.into(),
                current_chat: true,
            },
        )
    }
    /// Hikka-style `input` button: inserts `@bot <query>` in the current chat.
    pub fn input(text: impl Into<String>, query: impl Into<String>) -> InlineButton {
        Self::switch_current(text, query)
    }
    pub fn copy(text: impl Into<String>, copy_text: impl Into<String>) -> InlineButton {
        Self::new(
            text,
            ButtonKind::CopyText {
                text: copy_text.into(),
            },
        )
    }
    pub fn game(text: impl Into<String>) -> InlineButton {
        Self::new(text, ButtonKind::CallbackGame)
    }
    pub fn disabled(text: impl Into<String>) -> InlineButton {
        Self::new(text, ButtonKind::Disabled)
    }
    /// "✖️ Close" button with `close` data, as `CodeInline.close()` in the original.
    pub fn close() -> InlineButton {
        Self::callback("✖️ Close", "close")
    }

    pub fn with_style(mut self, style: ButtonStyle) -> InlineButton {
        self.style = Some(style);
        self
    }
    pub fn with_emoji(mut self, emoji_id: impl Into<String>) -> InlineButton {
        self.emoji_id = Some(emoji_id.into());
        self
    }

    pub fn callback_data(&self) -> Option<&str> {
        match &self.kind {
            ButtonKind::Callback { data } => Some(data),
            _ => None,
        }
    }

    pub fn validate(&self) -> InlineResult<()> {
        if self.text.is_empty() {
            return invalid("button text must be a non-empty string");
        }
        match &self.kind {
            ButtonKind::Callback { data } => {
                if data.is_empty() || data.len() > 64 {
                    return invalid("callback data must be 1..64 UTF-8 bytes");
                }
            }
            ButtonKind::Url { url } | ButtonKind::WebApp { url } => {
                if !(url.starts_with("https://") || url.starts_with("tg://")) {
                    return invalid("button URL must use https:// or tg://");
                }
            }
            ButtonKind::CopyText { text } => {
                if text.is_empty() || text.chars().count() > 256 {
                    return invalid("copy text must be 1..256 characters");
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Bot API `InlineKeyboardButton` JSON.
    pub fn to_json(&self) -> Value {
        let mut obj = Map::new();
        obj.insert("text".into(), json!(self.text));
        match &self.kind {
            ButtonKind::Callback { data } => {
                obj.insert("callback_data".into(), json!(data));
            }
            ButtonKind::Url { url } => {
                obj.insert("url".into(), json!(url));
            }
            ButtonKind::WebApp { url } => {
                obj.insert("web_app".into(), json!({"url": url}));
            }
            ButtonKind::SwitchInline {
                query,
                current_chat,
            } => {
                let key = if *current_chat {
                    "switch_inline_query_current_chat"
                } else {
                    "switch_inline_query"
                };
                obj.insert(key.into(), json!(query));
            }
            ButtonKind::CopyText { text } => {
                obj.insert("copy_text".into(), json!({"text": text}));
            }
            ButtonKind::CallbackGame => {
                obj.insert("callback_game".into(), json!({}));
            }
            ButtonKind::RequestContact => {
                obj.insert("request_contact".into(), json!(true));
            }
            ButtonKind::RequestLocation => {
                obj.insert("request_location".into(), json!(true));
            }
            ButtonKind::Disabled => {
                // No Bot API equivalent; a no-op callback keeps the layout.
                obj.insert("callback_data".into(), json!("null"));
            }
        }
        if let Some(style) = self.style.and_then(ButtonStyle::bot_api) {
            obj.insert("style".into(), json!(style));
        }
        if let Some(emoji) = &self.emoji_id {
            obj.insert("icon_custom_emoji_id".into(), json!(emoji));
        }
        Value::Object(obj)
    }

    /// Parse every dict shape the original accepts: MCUB canonical
    /// (`{"text","type","data"|"url"|"query",...}`), Bot API
    /// (`callback_data`, `switch_inline_query[_current_chat]`, `copy_text`)
    /// and Hikka style (`switch`/`input`/`hint`/`same_peer`, `copy`).
    pub fn from_json(v: &Value) -> Option<InlineButton> {
        let obj = v.as_object()?;
        let text = obj
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("Button")
            .to_string();
        let style = obj
            .get("style")
            .and_then(Value::as_str)
            .and_then(ButtonStyle::parse);
        let emoji_id = ["emoji_id", "icon_custom_emoji_id", "icon", "emoji"]
            .iter()
            .find_map(|k| obj.get(*k))
            .and_then(|e| match e {
                Value::String(s) if !s.is_empty() => Some(s.clone()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            });
        let get_str = |keys: &[&str]| -> Option<String> {
            keys.iter()
                .find_map(|k| obj.get(*k))
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        let b_type = obj
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();

        let kind = if b_type == "copy" || obj.contains_key("copy") || obj.contains_key("copy_text")
        {
            let copy = match obj.get("copy").or_else(|| obj.get("copy_text")) {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Object(o)) => o
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                _ => String::new(),
            };
            ButtonKind::CopyText { text: copy }
        } else if let Some(q) = get_str(&["switch_inline_query_current_chat"]) {
            ButtonKind::SwitchInline {
                query: q,
                current_chat: true,
            }
        } else if let Some(q) = get_str(&["switch_inline_query"]) {
            ButtonKind::SwitchInline {
                query: q,
                current_chat: false,
            }
        } else {
            match b_type.as_str() {
                "url" => ButtonKind::Url {
                    url: get_str(&["url", "data"]).unwrap_or_default(),
                },
                "web_app" | "webapp" => ButtonKind::WebApp {
                    url: get_str(&["url", "data"]).unwrap_or_default(),
                },
                "switch" | "input" => {
                    let hint = get_str(&["hint", "input"]);
                    let query = get_str(&["query", "switch"]).unwrap_or_default();
                    let same_peer = obj
                        .get("same_peer")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                        || hint.is_some();
                    ButtonKind::SwitchInline {
                        query: hint.unwrap_or(query),
                        current_chat: same_peer,
                    }
                }
                "phone" | "request_contact" => ButtonKind::RequestContact,
                "location" | "request_location" => ButtonKind::RequestLocation,
                "game" => ButtonKind::CallbackGame,
                "disabled" => ButtonKind::Disabled,
                "callback" | "" => {
                    // No explicit type: detect from keys, like the original.
                    if b_type.is_empty() && obj.contains_key("url") {
                        ButtonKind::Url {
                            url: get_str(&["url"]).unwrap_or_default(),
                        }
                    } else if b_type.is_empty()
                        && (obj.contains_key("switch") || obj.contains_key("input"))
                    {
                        let hint = get_str(&["hint", "input"]);
                        ButtonKind::SwitchInline {
                            query: hint
                                .clone()
                                .unwrap_or_else(|| get_str(&["query", "switch"]).unwrap_or_default()),
                            current_chat: hint.is_some()
                                || obj
                                    .get("same_peer")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false),
                        }
                    } else {
                        ButtonKind::Callback {
                            data: get_str(&["callback_data", "data"]).unwrap_or_default(),
                        }
                    }
                }
                _ => return None,
            }
        };
        Some(InlineButton {
            text,
            kind,
            style,
            emoji_id,
        })
    }

    /// Rich page-button equivalent (`<tg-button ...>`), see `rich_buttons.py`.
    pub fn to_rich(&self) -> RichButton {
        let kind = match &self.kind {
            ButtonKind::Callback { data } => RichButtonKind::Callback {
                data: data.clone(),
                requires_password: false,
            },
            ButtonKind::Url { url } => RichButtonKind::Url { url: url.clone() },
            ButtonKind::WebApp { url } => RichButtonKind::WebApp { url: url.clone() },
            ButtonKind::SwitchInline {
                query,
                current_chat,
            } => {
                if *current_chat {
                    RichButtonKind::SwitchCurrent {
                        query: query.clone(),
                    }
                } else {
                    RichButtonKind::SwitchInline {
                        query: query.clone(),
                    }
                }
            }
            ButtonKind::CopyText { text } => RichButtonKind::CopyText { text: text.clone() },
            ButtonKind::CallbackGame => RichButtonKind::Game,
            ButtonKind::Disabled => RichButtonKind::Disabled,
            // No rich equivalent; keep a disabled placeholder with the label.
            ButtonKind::RequestContact | ButtonKind::RequestLocation => RichButtonKind::Disabled,
        };
        RichButton {
            text: self.text.clone(),
            kind,
            style: self.style,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InlineKeyboard {
    pub rows: Vec<Vec<InlineButton>>,
}

impl InlineKeyboard {
    pub fn new() -> InlineKeyboard {
        InlineKeyboard { rows: Vec::new() }
    }
    pub fn row(mut self, buttons: Vec<InlineButton>) -> InlineKeyboard {
        self.rows.push(buttons);
        self
    }
    pub fn add(mut self, button: InlineButton, new_row: bool) -> InlineKeyboard {
        if new_row || self.rows.is_empty() {
            self.rows.push(vec![button]);
        } else if let Some(last) = self.rows.last_mut() {
            last.push(button);
        }
        self
    }
    /// Flat list -> one button per row (the original `_normalize_buttons`).
    pub fn from_flat(buttons: Vec<InlineButton>) -> InlineKeyboard {
        InlineKeyboard {
            rows: buttons.into_iter().map(|b| vec![b]).collect(),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.rows.iter().all(|r| r.is_empty())
    }
    pub fn validate(&self) -> InlineResult<()> {
        for row in &self.rows {
            for btn in row {
                btn.validate()?;
            }
        }
        Ok(())
    }
    pub fn callback_datas(&self) -> Vec<&str> {
        self.rows
            .iter()
            .flatten()
            .filter_map(InlineButton::callback_data)
            .collect()
    }
    /// Bot API markup JSON. Empty rows are dropped, so an empty keyboard
    /// serializes as `{"inline_keyboard": []}` — the explicit empty markup
    /// that REMOVES buttons on edit (omitting `reply_markup` keeps them).
    pub fn to_json(&self) -> Value {
        json!({
            "inline_keyboard": self.rows.iter()
                .filter(|row| !row.is_empty())
                .map(|row| row.iter().map(InlineButton::to_json).collect::<Vec<_>>())
                .collect::<Vec<_>>()
        })
    }
    /// The explicit empty markup that clears buttons on edit.
    pub fn empty_markup_json() -> Value {
        json!({"inline_keyboard": []})
    }
    /// Accept `[[btn, ...], ...]`, `[btn, ...]` (flat) or a markup object.
    pub fn from_json(v: &Value) -> Option<InlineKeyboard> {
        if let Some(markup) = v.get("inline_keyboard") {
            return Self::from_json(markup);
        }
        let arr = v.as_array()?;
        if arr.is_empty() {
            return Some(InlineKeyboard::new());
        }
        if arr.iter().any(Value::is_array) {
            // Rows, with bare button objects as their own row (mixed form
            // the original `_parse_json_buttons` accepts).
            let rows = arr
                .iter()
                .map(|item| match item.as_array() {
                    Some(row) => row.iter().filter_map(InlineButton::from_json).collect(),
                    None => InlineButton::from_json(item).into_iter().collect(),
                })
                .collect();
            Some(InlineKeyboard { rows })
        } else {
            Some(InlineKeyboard::from_flat(
                arr.iter().filter_map(InlineButton::from_json).collect(),
            ))
        }
    }
}

/// Parse the JSON-string button form (`_parse_json_buttons` in the original).
pub fn parse_buttons_json(s: &str) -> InlineResult<InlineKeyboard> {
    let v: Value = serde_json::from_str(s)
        .map_err(|e| InlineError::Invalid(format!("buttons JSON: {e}")))?;
    if v.is_object() {
        if let Some(btn) = InlineButton::from_json(&v) {
            return Ok(InlineKeyboard::from_flat(vec![btn]));
        }
        return invalid("buttons JSON object is not a button");
    }
    InlineKeyboard::from_json(&v).ok_or_else(|| InlineError::Invalid("buttons JSON shape".into()))
}

// ---------------------------------------------------------------------------
// Rich page buttons (core/lib/rich_buttons.py)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RichAlign {
    Left,
    Center,
    Right,
}

impl RichAlign {
    pub fn as_str(&self) -> &'static str {
        match self {
            RichAlign::Left => "left",
            RichAlign::Center => "center",
            RichAlign::Right => "right",
        }
    }
    pub fn parse(s: &str) -> Option<RichAlign> {
        match s.trim().to_ascii_lowercase().as_str() {
            "left" => Some(RichAlign::Left),
            "center" => Some(RichAlign::Center),
            "right" => Some(RichAlign::Right),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RichButtonKind {
    Callback {
        data: String,
        #[serde(default)]
        requires_password: bool,
    },
    Url {
        url: String,
    },
    WebApp {
        url: String,
    },
    SwitchInline {
        query: String,
    },
    SwitchCurrent {
        query: String,
    },
    CopyText {
        text: String,
    },
    Disabled,
    Game,
}

impl RichButtonKind {
    fn type_name(&self) -> &'static str {
        match self {
            RichButtonKind::Callback { .. } => "callback_data",
            RichButtonKind::Url { .. } => "url",
            RichButtonKind::WebApp { .. } => "web_app",
            RichButtonKind::SwitchInline { .. } => "switch_inline_query",
            RichButtonKind::SwitchCurrent { .. } => "switch_inline_query_current_chat",
            RichButtonKind::CopyText { .. } => "copy_text",
            RichButtonKind::Disabled => "disabled",
            RichButtonKind::Game => "game",
        }
    }
    fn attrs(&self) -> Vec<(&'static str, String)> {
        match self {
            RichButtonKind::Callback {
                data,
                requires_password,
            } => {
                let mut a = vec![("data", data.clone())];
                if *requires_password {
                    a.push(("requires-password", "true".into()));
                }
                a
            }
            RichButtonKind::Url { url } | RichButtonKind::WebApp { url } => {
                vec![("url", url.clone())]
            }
            RichButtonKind::SwitchInline { query }
            | RichButtonKind::SwitchCurrent { query } => vec![("query", query.clone())],
            RichButtonKind::CopyText { text } => vec![("text", text.clone())],
            RichButtonKind::Disabled | RichButtonKind::Game => Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RichButton {
    pub text: String,
    pub kind: RichButtonKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<ButtonStyle>,
}

impl RichButton {
    pub fn callback(text: impl Into<String>, data: impl Into<String>) -> RichButton {
        RichButton {
            text: text.into(),
            kind: RichButtonKind::Callback {
                data: data.into(),
                requires_password: false,
            },
            style: None,
        }
    }
    pub fn with_style(mut self, style: ButtonStyle) -> RichButton {
        self.style = Some(style);
        self
    }
    pub fn validate(&self) -> InlineResult<()> {
        if self.text.is_empty() {
            return invalid("rich button text must be a non-empty string");
        }
        match &self.kind {
            RichButtonKind::Callback { data, .. } => {
                if data.is_empty() || data.len() > 64 {
                    return invalid("rich callback token must be 1..64 UTF-8 bytes");
                }
            }
            RichButtonKind::Url { url } | RichButtonKind::WebApp { url } => {
                if !(url.starts_with("https://") || url.starts_with("tg://")) {
                    return invalid("rich page-button URL must use https:// or tg://");
                }
            }
            _ => {}
        }
        Ok(())
    }
    /// `<tg-button type="..." ...>text</tg-button>`
    pub fn render(&self) -> InlineResult<String> {
        self.validate()?;
        let mut out = format!("<tg-button type=\"{}\"", self.kind.type_name());
        for (name, value) in self.kind.attrs() {
            out.push_str(&format!(" {name}=\"{}\"", escape_html_attr(&value)));
        }
        if let Some(style) = self.style {
            out.push_str(&format!(" style=\"{}\"", style.as_str()));
        }
        out.push_str(&format!(">{}</tg-button>", escape_html(&self.text)));
        Ok(out)
    }
    pub fn to_inline_button(&self) -> InlineButton {
        let kind = match &self.kind {
            RichButtonKind::Callback { data, .. } => ButtonKind::Callback { data: data.clone() },
            RichButtonKind::Url { url } => ButtonKind::Url { url: url.clone() },
            RichButtonKind::WebApp { url } => ButtonKind::WebApp { url: url.clone() },
            RichButtonKind::SwitchInline { query } => ButtonKind::SwitchInline {
                query: query.clone(),
                current_chat: false,
            },
            RichButtonKind::SwitchCurrent { query } => ButtonKind::SwitchInline {
                query: query.clone(),
                current_chat: true,
            },
            RichButtonKind::CopyText { text } => ButtonKind::CopyText { text: text.clone() },
            RichButtonKind::Game => ButtonKind::CallbackGame,
            RichButtonKind::Disabled => ButtonKind::Disabled,
        };
        InlineButton {
            text: self.text.clone(),
            kind,
            style: self.style,
            emoji_id: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RichButtonRow {
    pub buttons: Vec<RichButton>,
    #[serde(default = "default_align")]
    pub align: RichAlign,
}
fn default_align() -> RichAlign {
    RichAlign::Center
}

impl RichButtonRow {
    pub fn new(buttons: Vec<RichButton>) -> RichButtonRow {
        RichButtonRow {
            buttons,
            align: RichAlign::Center,
        }
    }
    pub fn validate(&self) -> InlineResult<()> {
        if self.buttons.is_empty() {
            return invalid("rich button rows cannot be empty");
        }
        if self.buttons.len() > 8 {
            return invalid("rich button rows support at most 8 buttons");
        }
        for b in &self.buttons {
            b.validate()?;
        }
        Ok(())
    }
    pub fn render(&self) -> InlineResult<String> {
        self.validate()?;
        let mut out = format!("<tg-button-row align=\"{}\">", self.align.as_str());
        for b in &self.buttons {
            out.push_str(&b.render()?);
        }
        out.push_str("</tg-button-row>");
        Ok(out)
    }
}

/// Render rich rows exactly like `render_rich_buttons()` (newline-joined).
pub fn render_rich_buttons(rows: &[RichButtonRow]) -> InlineResult<String> {
    if rows.is_empty() {
        return invalid("rich_buttons cannot be empty");
    }
    let mut parts = Vec::with_capacity(rows.len());
    for row in rows {
        parts.push(row.render()?);
    }
    Ok(parts.join("\n"))
}

/// Append rich rows to HTML rich text (`append_rich_buttons()`).
pub fn append_rich_buttons(html: &str, rows: &[RichButtonRow]) -> InlineResult<String> {
    Ok(format!("{html}\n{}", render_rich_buttons(rows)?))
}

/// Convert a plain keyboard to rich rows (one row per keyboard row).
pub fn keyboard_to_rich_rows(kb: &InlineKeyboard) -> Vec<RichButtonRow> {
    kb.rows
        .iter()
        .filter(|r| !r.is_empty())
        .map(|r| RichButtonRow::new(r.iter().map(InlineButton::to_rich).collect()))
        .collect()
}

// ---------------------------------------------------------------------------
// Rich form HTML -> text + buttons
// ---------------------------------------------------------------------------

/// Result of splitting rich HTML into message text and its page buttons,
/// so the same form can be sent as a plain Bot API article + keyboard
/// when rich_message is unavailable.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RichForm {
    /// HTML with `<tg-button[-row]>` markup removed (premium emoji kept).
    pub text_html: String,
    /// Tag-stripped text.
    pub plain_text: String,
    pub rich_rows: Vec<RichButtonRow>,
    /// The same buttons as a Bot API keyboard.
    pub keyboard: InlineKeyboard,
}

fn parse_tag_attrs(tag_inner: &str) -> Vec<(String, String)> {
    // tag_inner: everything between `<tg-button` and `>`
    let mut attrs = Vec::new();
    let bytes = tag_inner.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i] as char).is_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let name_start = i;
        while i < bytes.len()
            && ((bytes[i] as char).is_ascii_alphanumeric() || bytes[i] == b'-' || bytes[i] == b'_')
        {
            i += 1;
        }
        if i == name_start {
            i += 1;
            continue;
        }
        let name = tag_inner[name_start..i].to_ascii_lowercase();
        while i < bytes.len() && (bytes[i] as char).is_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && (bytes[i] as char).is_whitespace() {
                i += 1;
            }
            if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let quote = bytes[i];
                i += 1;
                let v_start = i;
                while i < bytes.len() && bytes[i] != quote {
                    i += 1;
                }
                value = tag_inner[v_start..i].to_string();
                if i < bytes.len() {
                    i += 1;
                }
            } else {
                let v_start = i;
                while i < bytes.len() && !(bytes[i] as char).is_whitespace() {
                    i += 1;
                }
                value = tag_inner[v_start..i].to_string();
            }
        }
        attrs.push((name, decode_html_entities(&value)));
    }
    attrs
}

fn attr<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(n, _)| n == name)
        .map(|(_, v)| v.as_str())
}

fn rich_button_from_tag(attrs: &[(String, String)], inner_html: &str) -> Option<RichButton> {
    let text = html_to_plain(inner_html);
    if text.is_empty() {
        return None;
    }
    let style = attr(attrs, "style").and_then(ButtonStyle::parse);
    let kind = match attr(attrs, "type").unwrap_or("callback_data") {
        "callback_data" | "callback" => RichButtonKind::Callback {
            data: attr(attrs, "data").unwrap_or("").to_string(),
            requires_password: attr(attrs, "requires-password")
                .map(|v| v != "false")
                .unwrap_or(false),
        },
        "url" => RichButtonKind::Url {
            url: attr(attrs, "url").unwrap_or("").to_string(),
        },
        "web_app" => RichButtonKind::WebApp {
            url: attr(attrs, "url").unwrap_or("").to_string(),
        },
        "switch_inline_query" => RichButtonKind::SwitchInline {
            query: attr(attrs, "query").unwrap_or("").to_string(),
        },
        "switch_inline_query_current_chat" => RichButtonKind::SwitchCurrent {
            query: attr(attrs, "query").unwrap_or("").to_string(),
        },
        "copy_text" => RichButtonKind::CopyText {
            text: attr(attrs, "text").unwrap_or("").to_string(),
        },
        "disabled" => RichButtonKind::Disabled,
        "game" => RichButtonKind::Game,
        _ => return None,
    };
    Some(RichButton { text, kind, style })
}

/// Extract `<tg-button-row>`/`<tg-button>` page buttons from rich HTML.
/// Standalone buttons (outside a row) each become their own row.
/// `tg://btn/<data>` links are left in the text (inline-temp articles).
pub fn parse_rich_form(html: &str) -> RichForm {
    let mut text_html = String::with_capacity(html.len());
    let mut rows: Vec<RichButtonRow> = Vec::new();
    let mut rest = html;
    loop {
        let row_pos = rest.find("<tg-button-row");
        let btn_pos = rest.find("<tg-button");
        // `<tg-button` also matches the row tag; prefer the earlier real hit.
        let (pos, is_row) = match (row_pos, btn_pos) {
            (Some(r), Some(b)) if r <= b => (r, true),
            (Some(r), None) => (r, true),
            (_, Some(b)) => (b, false),
            (None, None) => break,
        };
        text_html.push_str(&rest[..pos]);
        let tail = &rest[pos..];
        let Some(tag_end) = tail.find('>') else {
            text_html.push_str(tail);
            rest = "";
            break;
        };
        let open_tag = &tail[..=tag_end];
        if is_row {
            let attrs = parse_tag_attrs(&open_tag["<tg-button-row".len()..open_tag.len() - 1]);
            let align = attr(&attrs, "align")
                .and_then(RichAlign::parse)
                .unwrap_or(RichAlign::Center);
            let after = &tail[tag_end + 1..];
            let close = after.find("</tg-button-row>");
            let inner = match close {
                Some(c) => &after[..c],
                None => after,
            };
            let buttons = extract_tg_buttons(inner);
            if !buttons.is_empty() {
                rows.push(RichButtonRow { buttons, align });
            }
            rest = match close {
                Some(c) => &after[c + "</tg-button-row>".len()..],
                None => "",
            };
        } else {
            // Standalone <tg-button> is an inline page button inside
            // the text (man module names, copy badges), not a keyboard
            // row: original richparser emits TextButton in place.
            // Extracting it deleted the label from the plain/Bot API
            // text ("▫️ : .ping" with an empty module name). Keep the
            // label in text_html; only <tg-button-row> becomes rows.
            let after = &tail[tag_end + 1..];
            let close = after.find("</tg-button>");
            let inner = match close {
                Some(c) => &after[..c],
                None => after,
            };
            text_html.push_str(inner);
            rest = match close {
                Some(c) => &after[c + "</tg-button>".len()..],
                None => "",
            };
        }
    }
    text_html.push_str(rest);
    let text_html = text_html.trim().to_string();
    let keyboard = InlineKeyboard {
        rows: rows
            .iter()
            .map(|r| r.buttons.iter().map(RichButton::to_inline_button).collect())
            .collect(),
    };
    RichForm {
        plain_text: html_to_plain(&text_html),
        text_html,
        rich_rows: rows,
        keyboard,
    }
}

fn extract_tg_buttons(inner: &str) -> Vec<RichButton> {
    let mut buttons = Vec::new();
    let mut rest = inner;
    while let Some(pos) = rest.find("<tg-button") {
        if rest[pos..].starts_with("<tg-button-row") {
            break;
        }
        let tail = &rest[pos..];
        let Some(tag_end) = tail.find('>') else { break };
        let open_tag = &tail[..=tag_end];
        let attrs = parse_tag_attrs(&open_tag["<tg-button".len()..open_tag.len() - 1]);
        let after = &tail[tag_end + 1..];
        let close = after.find("</tg-button>");
        let btn_inner = match close {
            Some(c) => &after[..c],
            None => after,
        };
        if let Some(btn) = rich_button_from_tag(&attrs, btn_inner) {
            buttons.push(btn);
        }
        rest = match close {
            Some(c) => &after[c + "</tg-button>".len()..],
            None => "",
        };
    }
    buttons
}

/// Premium emoji ids referenced by `<tg-emoji emoji-id="...">` and
/// `tg://emoji?id=...` hrefs, in order of appearance.
pub fn extract_premium_emoji_ids(html: &str) -> Vec<String> {
    let mut ids = Vec::new();
    for marker in ["emoji-id=\"", "emoji-id='", "document_id=\"", "document_id='", "tg://emoji?id="] {
        let mut rest = html;
        while let Some(pos) = rest.find(marker) {
            let tail = &rest[pos + marker.len()..];
            let id: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !id.is_empty() && !ids.contains(&id) {
                ids.push(id);
            }
            rest = tail;
        }
    }
    ids
}

// ---------------------------------------------------------------------------
// Inline message id encode/decode (core/lib/types/inline_message.py)
// ---------------------------------------------------------------------------

/// MTProto `InputBotInlineMessageID` / `...ID64` plus the Bot API form.
/// MCUB positional serialization: `dc:id:access_hash` (32-bit) or
/// `dc:owner_id:id:access_hash` (64-bit) — field count picks the variant,
/// guessing owner_id=0 yields MESSAGE_ID_INVALID in the original too.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct InlineMessageId {
    pub dc_id: i32,
    pub owner_id: Option<i64>,
    pub id: i64,
    pub access_hash: i64,
    /// Bot API peer field (negative channel id / owner user id) when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_id: Option<i64>,
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn b64url_encode(data: &[u8]) -> String {
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [
            chunk[0] as u32,
            *chunk.get(1).unwrap_or(&0) as u32,
            *chunk.get(2).unwrap_or(&0) as u32,
        ];
        let n = (b[0] << 16) | (b[1] << 8) | b[2];
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        if chunk.len() > 1 {
            out.push(B64[(n >> 6) as usize & 63] as char);
        }
        if chunk.len() > 2 {
            out.push(B64[n as usize & 63] as char);
        }
    }
    out
}

fn b64url_decode(s: &str) -> Option<Vec<u8>> {
    let mut vals = Vec::with_capacity(s.len());
    for c in s.trim_end_matches('=').bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        };
        vals.push(v as u32);
    }
    let mut out = Vec::new();
    for chunk in vals.chunks(4) {
        if chunk.len() == 1 {
            return None;
        }
        let mut n = 0u32;
        for i in 0..4 {
            n = (n << 6) | chunk.get(i).copied().unwrap_or(0);
        }
        out.push((n >> 16) as u8);
        if chunk.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(n as u8);
        }
    }
    Some(out)
}

impl InlineMessageId {
    pub fn new(dc_id: i32, owner_id: Option<i64>, id: i64, access_hash: i64) -> InlineMessageId {
        InlineMessageId {
            dc_id,
            owner_id,
            id,
            access_hash,
            peer_id: None,
        }
    }

    /// MCUB positional form (`_serialize_inline_message_id`).
    pub fn serialize(&self) -> String {
        match self.owner_id {
            Some(owner) => format!("{}:{}:{}:{}", self.dc_id, owner, self.id, self.access_hash),
            None => format!("{}:{}:{}", self.dc_id, self.id, self.access_hash),
        }
    }

    /// Bot API `inline_message_id`: urlsafe-base64 of
    /// `struct.pack("<iiiq", dc_id, message_id, peer_id, access_hash)`.
    pub fn encode_bot_api(&self) -> InlineResult<String> {
        let peer = self.peer_id.or(self.owner_id).unwrap_or(0);
        let peer32 = i32::try_from(peer)
            .map_err(|_| InlineError::Invalid(format!("peer_id {peer} does not fit Bot API id")))?;
        let msg32 = i32::try_from(self.id)
            .map_err(|_| InlineError::Invalid(format!("message id {} does not fit Bot API id", self.id)))?;
        let mut buf = Vec::with_capacity(20);
        buf.extend_from_slice(&self.dc_id.to_le_bytes());
        buf.extend_from_slice(&msg32.to_le_bytes());
        buf.extend_from_slice(&peer32.to_le_bytes());
        buf.extend_from_slice(&self.access_hash.to_le_bytes());
        Ok(b64url_encode(&buf))
    }

    /// Parse either MCUB positional form or the Bot API base64 form
    /// (`_normalize_inline_message_id`). Bot API ids always become the
    /// 64-bit variant: the peer field is the owner id for private chats
    /// and the (negative) channel id otherwise.
    pub fn parse(value: &str) -> Option<InlineMessageId> {
        let parts: Vec<&str> = value.split(':').collect();
        if parts.len() == 3 || parts.len() == 4 {
            let nums: Option<Vec<i64>> = parts.iter().map(|p| p.parse::<i64>().ok()).collect();
            if let Some(nums) = nums {
                return Some(if nums.len() == 3 {
                    InlineMessageId {
                        dc_id: nums[0] as i32,
                        owner_id: None,
                        id: nums[1],
                        access_hash: nums[2],
                        peer_id: None,
                    }
                } else {
                    InlineMessageId {
                        dc_id: nums[0] as i32,
                        owner_id: Some(nums[1]),
                        id: nums[2],
                        access_hash: nums[3],
                        peer_id: Some(nums[1]),
                    }
                });
            }
        }
        let raw = b64url_decode(value)?;
        // Bot API ids as original handlers.py: 24 bytes "<iqiq"
        // (InputBotInlineMessageID64: dc, owner_id, id, access_hash) or
        // 20 bytes "<iqq" (dc, id64 = msg|peer<<32, access_hash).
        let (dc_id, id, peer, access_hash) = if raw.len() == 24 {
            (
                i32::from_le_bytes(raw[0..4].try_into().ok()?),
                i32::from_le_bytes(raw[12..16].try_into().ok()?) as i64,
                i64::from_le_bytes(raw[4..12].try_into().ok()?),
                i64::from_le_bytes(raw[16..24].try_into().ok()?),
            )
        } else if raw.len() == 20 {
            let packed = i64::from_le_bytes(raw[4..12].try_into().ok()?);
            (
                i32::from_le_bytes(raw[0..4].try_into().ok()?),
                (packed & 0xffff_ffff) as i32 as i64,
                (packed >> 32) as i32 as i64,
                i64::from_le_bytes(raw[12..20].try_into().ok()?),
            )
        } else {
            return None;
        };
        Some(InlineMessageId {
            dc_id,
            owner_id: Some(peer),
            id,
            access_hash,
            peer_id: Some(peer),
        })
    }
}

pub fn is_inline_message_id(value: &str) -> bool {
    InlineMessageId::parse(value).is_some()
}

// ---------------------------------------------------------------------------
// Callback data parsing
// ---------------------------------------------------------------------------

/// Built-in service callbacks handled by `process_callback_query`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceCallback {
    ShowTraceback,
    FindSimilar,
    MuteError,
    InlineDenial,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallbackData {
    pub raw: String,
    /// Text before the first `:` (or the whole data when there is none).
    pub prefix: String,
    /// `:`-separated parts after the prefix.
    pub parts: Vec<String>,
}

impl CallbackData {
    pub fn parse(raw: &str) -> CallbackData {
        let mut split = raw.split(':');
        let prefix = split.next().unwrap_or("").to_string();
        CallbackData {
            raw: raw.to_string(),
            prefix,
            parts: split.map(str::to_string).collect(),
        }
    }
    pub fn arg(&self, i: usize) -> Option<&str> {
        self.parts.get(i).map(String::as_str)
    }
    pub fn service(&self) -> Option<ServiceCallback> {
        match self.prefix.as_str() {
            "show_tb" => Some(ServiceCallback::ShowTraceback),
            "find_similar" => Some(ServiceCallback::FindSimilar),
            "mute_err" => Some(ServiceCallback::MuteError),
            "why_inline" => Some(ServiceCallback::InlineDenial),
            _ => None,
        }
    }
    /// A bare 32-hex token is an auto-generated temporary callback
    /// (`register_inline_callback`), resolved via `CallbackRegistry`.
    pub fn is_token(&self) -> bool {
        self.raw.len() == 32 && self.raw.bytes().all(|b| b.is_ascii_hexdigit())
    }
}

pub fn parse_callback_data(raw: &str) -> CallbackData {
    CallbackData::parse(raw)
}

/// Join `prefix:arg:...`, enforcing Telegram's 64-byte callback limit.
pub fn make_callback_data(prefix: &str, args: &[&str]) -> InlineResult<String> {
    let mut data = prefix.to_string();
    for arg in args {
        data.push(':');
        data.push_str(arg);
    }
    if data.is_empty() || data.len() > 64 {
        return invalid("callback data must be 1..64 UTF-8 bytes");
    }
    Ok(data)
}

// ---------------------------------------------------------------------------
// Who may press a button (`_callback_entry_allows_user`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AllowUser {
    /// `"all"` in the original.
    All(AllMarker),
    Only(i64),
    List(Vec<i64>),
    /// `allow_user=None` in the original: nobody via the entry itself
    /// (the form owner / admins are checked separately).
    Nobody,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AllMarker {
    #[serde(rename = "all")]
    All,
}

impl AllowUser {
    pub fn all() -> AllowUser {
        AllowUser::All(AllMarker::All)
    }
    pub fn only(user_id: i64) -> AllowUser {
        AllowUser::Only(user_id)
    }
    pub fn list(ids: Vec<i64>) -> AllowUser {
        AllowUser::List(ids)
    }
    pub fn allows(&self, user_id: i64) -> bool {
        match self {
            AllowUser::All(_) => true,
            AllowUser::Only(id) => *id == user_id,
            AllowUser::List(ids) => ids.contains(&user_id),
            AllowUser::Nobody => false,
        }
    }
}

impl Default for AllowUser {
    fn default() -> Self {
        AllowUser::Nobody
    }
}

// ---------------------------------------------------------------------------
// Form sessions (create_inline_form / InlineMessage edit-in-place)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaType {
    Photo,
    Video,
    Document,
    Gif,
    Audio,
    Voice,
    Sticker,
}

impl MediaType {
    pub fn parse(s: &str) -> MediaType {
        match s.trim().to_ascii_lowercase().as_str() {
            "video" => MediaType::Video,
            "document" | "file" => MediaType::Document,
            "gif" | "animation" | "mpeg4_gif" => MediaType::Gif,
            "audio" => MediaType::Audio,
            "voice" => MediaType::Voice,
            "sticker" => MediaType::Sticker,
            _ => MediaType::Photo,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaRef {
    /// Public URL or Bot API file_id.
    pub url: String,
    #[serde(default = "default_media_type")]
    pub media_type: MediaType,
}
fn default_media_type() -> MediaType {
    MediaType::Photo
}

/// One inline form session: id, owner, who may press, timeout, and where
/// the sent message lives so edits happen in place instead of resending.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FormSession {
    pub id: String,
    pub owner_id: Option<i64>,
    #[serde(default)]
    pub allow: AllowUser,
    pub text: String,
    #[serde(default = "default_parse_mode")]
    pub parse_mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyboard: Option<InlineKeyboard>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<MediaRef>,
    /// Rich HTML source when the form is a rich form; buttons inside it
    /// are mirrored into `keyboard` for the Bot API fallback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rich_text: Option<String>,
    /// Rich Markdown source (`rich_form(rich_parse_mode="markdown")`);
    /// mutually exclusive with `rich_text` in practice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rich_markdown: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rich_rtl: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rich_noautolink: bool,
    /// Rich-file specs from the module payload (`files`/`rich_media`):
    /// uploaded by the inline bot when the rich result is answered, so
    /// the `InputPhoto`/`InputDocument` refs belong to the bot account
    /// (a userbot upload is not interchangeable, original man banner).
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub rich_files: Value,
    pub created_at: u64,
    pub ttl_secs: u64,
    /// Bot API inline_message_id once the result was chosen/sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inline_message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<i64>,
    /// Free-form module state attached to the form.
    #[serde(default)]
    pub data: Value,
}
fn default_parse_mode() -> String {
    "HTML".into()
}


/// Bot API HTML: href premium emoji (`tg://emoji?id=`, the userbot
/// form) becomes `<tg-emoji emoji-id=>`, the only custom-emoji form
/// Bot API accepts in message text.
pub fn bot_html(text: &str) -> String {
    // Scan `<a ...>` tags (any attribute order/quoting: href='tg://…',
    // extra attrs) instead of one exact spelling — a missed href form
    // reaches Bot API as a tg:// link, which it rejects, and the retry
    // then strips the premium emoji to plain text.
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    loop {
        let Some(start) = rest.find("<a").filter(|&i| {
            rest[i + 2..].starts_with(|c: char| c.is_whitespace() || c == '>')
        }) else {
            out.push_str(rest);
            break;
        };
        let tail = &rest[start..];
        let Some(tag_end) = tail.find('>') else {
            out.push_str(rest);
            break;
        };
        let attrs = parse_tag_attrs(&tail[2..tag_end]);
        let emoji_id = attr(&attrs, "href")
            .and_then(|href| href.strip_prefix("tg://emoji?id="))
            .map(|id| id.split('&').next().unwrap_or("").trim().to_string())
            .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()));
        let Some(id) = emoji_id else {
            out.push_str(&rest[..start + tag_end + 1]);
            rest = &tail[tag_end + 1..];
            continue;
        };
        let inner_start = tag_end + 1;
        let Some(close) = tail[inner_start..].find("</a>") else {
            out.push_str(rest);
            break;
        };
        let inner = &tail[inner_start..inner_start + close];
        out.push_str(&rest[..start]);
        out.push_str(&format!("<tg-emoji emoji-id=\"{id}\">{inner}</tg-emoji>"));
        rest = &tail[inner_start + close + 4..];
    }
    out
}

impl FormSession {
    pub fn new(text: impl Into<String>) -> FormSession {
        FormSession {
            id: new_form_id(),
            owner_id: None,
            allow: AllowUser::Nobody,
            text: text.into(),
            parse_mode: default_parse_mode(),
            keyboard: None,
            media: None,
            rich_text: None,
            rich_markdown: None,
            rich_rtl: false,
            rich_noautolink: false,
            rich_files: Value::Null,
            created_at: unix_now(),
            ttl_secs: DEFAULT_FORM_TTL,
            inline_message_id: None,
            chat_id: None,
            message_id: None,
            data: Value::Null,
        }
    }

    /// Rich form: keep the original HTML as `rich_text` (design
    /// unchanged, `<tg-button>` rows stay page buttons inside it).
    /// `text` is the plain/Bot API fallback with the rows extracted;
    /// `keyboard` stays empty here — it is reserved for the explicit
    /// `buttons=` reply markup, exactly like the original
    /// `rich_form(buttons=..., rich_text=...)`. The Bot API fallback
    /// merges the extracted page rows back into its keyboard
    /// (`fallback_keyboard`), so no button is lost either way.
    pub fn rich(rich_html: impl Into<String>) -> FormSession {
        let html = rich_html.into();
        let parsed = parse_rich_form(&html);
        let mut session = FormSession::new(if parsed.text_html.is_empty() {
            html.clone()
        } else {
            parsed.text_html
        });
        session.rich_text = Some(html);
        session
    }

    pub fn is_rich(&self) -> bool {
        self.rich_text.is_some() || self.rich_markdown.is_some()
    }

    /// Keyboard for the plain/Bot API rendering: explicit buttons plus
    /// the `<tg-button-row>` page buttons extracted from the rich HTML
    /// (rows already present verbatim are not duplicated).
    pub fn fallback_keyboard(&self) -> Option<InlineKeyboard> {
        let mut rows: Vec<Vec<InlineButton>> = self
            .keyboard
            .as_ref()
            .map(|kb| kb.rows.clone())
            .unwrap_or_default();
        if let Some(html) = &self.rich_text {
            for row in parse_rich_form(html).keyboard.rows {
                if !row.is_empty() && !rows.contains(&row) {
                    rows.push(row);
                }
            }
        }
        let kb = InlineKeyboard { rows };
        if kb.is_empty() { None } else { Some(kb) }
    }

    pub fn with_owner(mut self, owner_id: i64) -> FormSession {
        self.owner_id = Some(owner_id);
        self
    }
    pub fn with_allow(mut self, allow: AllowUser) -> FormSession {
        self.allow = allow;
        self
    }
    pub fn with_keyboard(mut self, keyboard: InlineKeyboard) -> FormSession {
        self.keyboard = Some(keyboard);
        self
    }
    pub fn with_media(mut self, url: impl Into<String>, media_type: MediaType) -> FormSession {
        self.media = Some(MediaRef {
            url: url.into(),
            media_type,
        });
        self
    }
    pub fn with_ttl(mut self, ttl_secs: u64) -> FormSession {
        self.ttl_secs = ttl_secs;
        self
    }

    pub fn expires_at(&self) -> u64 {
        self.created_at.saturating_add(self.ttl_secs)
    }
    pub fn is_expired(&self, now: u64) -> bool {
        self.ttl_secs > 0 && now >= self.expires_at()
    }
    /// Extend the session from now (edit-in-place flows keep forms alive).
    pub fn touch(&mut self, ttl_secs: u64) {
        self.created_at = unix_now();
        self.ttl_secs = ttl_secs;
    }

    /// Apply an in-place edit of the form message (MCUB-fork PR#68):
    /// the new text/keyboard replace the old ones, but the unit's
    /// security settings and TTL are inherited, not reset to
    /// defaults. `allow: None` keeps the existing allow-list
    /// (disable_security/always_allow/force_me as resolved when the
    /// form was created); `ttl_secs: None` keeps the existing TTL
    /// duration and restarts it from the edit, exactly like the
    /// edited buttons' callback entries upstream
    /// (`expires_at = now + unit.ttl`). Explicit `allow`/`ttl_secs`
    /// are the edit-level overrides (`call.edit(disable_security=
    /// False)` etc. resolved by the Python side). Owner, media and
    /// message binding always survive an edit.
    ///
    /// `text: None` keeps the text, `keyboard: None` keeps the
    /// buttons (`buttons=` not passed), `Some(empty)` removes them.
    /// `rich_text: None` leaves the rich source alone,
    /// `Some(None)` clears it (plain edit of a rich form),
    /// `Some(Some(html))` replaces it (rich edit).
    #[allow(clippy::too_many_arguments)]
    pub fn apply_edit(
        &mut self,
        text: Option<String>,
        keyboard: Option<InlineKeyboard>,
        rich_text: Option<Option<String>>,
        allow: Option<AllowUser>,
        ttl_secs: Option<u64>,
    ) {
        if let Some(text) = text {
            self.text = text;
        }
        if let Some(kb) = keyboard {
            self.keyboard = if kb.is_empty() { None } else { Some(kb) };
        }
        match rich_text {
            Some(Some(html)) => {
                self.rich_text = Some(html);
                self.rich_markdown = None;
            }
            // Plain edit: no longer a rich form in either dialect.
            Some(None) => {
                self.rich_text = None;
                self.rich_markdown = None;
            }
            None => {}
        }
        if let Some(allow) = allow {
            self.allow = allow;
        }
        // Inherited TTL duration, restarted at the edit; an
        // explicit TTL replaces the duration. ttl 0 = never
        // expires, before and after the edit.
        self.touch(ttl_secs.unwrap_or(self.ttl_secs));
    }
    /// Owner always may press; everyone else needs the allow list.
    pub fn allows(&self, user_id: i64) -> bool {
        self.owner_id == Some(user_id) || self.allow.allows(user_id)
    }
    pub fn has_callback(&self, data: &str) -> bool {
        self.fallback_keyboard()
            .map(|kb| kb.callback_datas().contains(&data))
            .unwrap_or(false)
    }

    /// Bot API inline result answering the `form_...` query.
    pub fn to_inline_result(&self) -> Value {
        let mut result = match &self.media {
            Some(media) => media_result(
                &self.id,
                &media.url,
                media.media_type,
                &bot_html(&self.text),
                "Media",
                Some(&self.parse_mode),
            ),
            None => article_result(
                &self.id,
                "Inline Form",
                &bot_html(&self.text),
                None,
                Some(&self.parse_mode),
                None,
            ),
        };
        if let Some(kb) = self.fallback_keyboard() {
            result["reply_markup"] = kb.to_json();
        }
        result
    }

    /// Where an edit goes: the inline message if known, else chat+message.
    pub fn edit_target(&self) -> Option<EditTarget> {
        if let Some(id) = &self.inline_message_id {
            return Some(EditTarget::InlineMessage(id.clone()));
        }
        match (self.chat_id, self.message_id) {
            (Some(chat_id), Some(message_id)) => {
                Some(EditTarget::ChatMessage { chat_id, message_id })
            }
            _ => None,
        }
    }
}

/// Thread-safe form session store with expiry and inline-id waiters
/// (`register_inline_id_waiter` / `wait_inline_id` in the original).
#[derive(Default)]
pub struct FormStore {
    forms: Mutex<HashMap<String, FormSession>>,
    waiters: Mutex<HashMap<String, Vec<tokio::sync::oneshot::Sender<String>>>>,
    persist_lock: Mutex<()>,
    // Captured once at construction: reading the env on every
    // persist let parallel tests (and any env change) redirect a
    // live store's file mid-flight.
    persist_path: Option<std::path::PathBuf>,
}

/// Forms survive a restart: sessions are persisted to
/// `.rcub_forms.json` (atomic tmp+rename) on every mutation and
/// reloaded (unexpired only) at startup, so cfg/man/module form
/// buttons keep working after `.restart` instead of dying with the
/// old process. RCUB_FORMS_FILE overrides the path; empty disables.
fn forms_file() -> Option<std::path::PathBuf> {
    match std::env::var("RCUB_FORMS_FILE") {
        Ok(v) if v.is_empty() => None,
        Ok(v) => Some(std::path::PathBuf::from(v)),
        Err(_) if cfg!(test) => None,
        Err(_) => Some(std::path::PathBuf::from(".rcub_forms.json")),
    }
}

impl FormStore {
    pub fn new() -> FormStore {
        Self::with_file(forms_file())
    }

    fn with_file(path: Option<std::path::PathBuf>) -> FormStore {
        let store = FormStore { persist_path: path, ..Default::default() };
        store.load_persisted();
        store
    }

    fn load_persisted(&self) {
        let Some(path) = &self.persist_path else { return };
        let Ok(raw) = std::fs::read_to_string(&path) else { return };
        let list = match serde_json::from_str::<Vec<FormSession>>(&raw) {
            Ok(list) => list,
            Err(e) => {
                eprintln!(" [inline] {} unreadable ({e}); old forms dropped",
                          path.display());
                return;
            }
        };
        let now = unix_now();
        if let Ok(mut forms) = self.forms.lock() {
            for session in list {
                if !session.is_expired(now) {
                    forms.insert(session.id.clone(), session);
                }
            }
        }
    }

    fn persist(&self) {
        let Some(path) = &self.persist_path else { return };
        // Serialize writers and snapshot under the same lock, so a
        // stale snapshot can never rename over a newer one; unique
        // tmp per writer so concurrent persists cannot tear JSON.
        let Ok(_guard) = self.persist_lock.lock() else { return };
        let list: Vec<FormSession> = match self.forms.lock() {
            Ok(forms) => forms.values().cloned().collect(),
            Err(_) => return,
        };
        if let Ok(raw) = serde_json::to_string(&list) {
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let tmp = path.with_extension(format!(
                "json.tmp.{}-{}", std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)));
            if std::fs::write(&tmp, raw).is_ok() {
                // Form texts/callbacks are owner data: 0600.
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(
                        &tmp, std::fs::Permissions::from_mode(0o600));
                }
                if std::fs::rename(&tmp, path).is_err() {
                    let _ = std::fs::remove_file(&tmp);
                }
            }
        }
    }

    /// Insert a session, returns its id (the inline query text).
    pub fn create(&self, session: FormSession) -> String {
        let id = session.id.clone();
        self.purge_expired();
        if let Ok(mut forms) = self.forms.lock() {
            forms.insert(id.clone(), session);
        }
        self.persist();
        id
    }

    pub fn create_form(
        &self,
        text: impl Into<String>,
        keyboard: Option<InlineKeyboard>,
        owner_id: Option<i64>,
        allow: AllowUser,
        ttl_secs: u64,
    ) -> String {
        let mut session = FormSession::new(text)
            .with_allow(allow)
            .with_ttl(ttl_secs);
        session.owner_id = owner_id;
        session.keyboard = keyboard;
        self.create(session)
    }

    pub fn get(&self, form_id: &str) -> Option<FormSession> {
        let mut forms = self.forms.lock().ok()?;
        let session = forms.get(form_id)?.clone();
        if session.is_expired(unix_now()) {
            forms.remove(form_id);
            drop(forms);
            self.persist();
            return None;
        }
        Some(session)
    }

    pub fn update<F: FnOnce(&mut FormSession)>(&self, form_id: &str, f: F) -> bool {
        let done = if let Ok(mut forms) = self.forms.lock() {
            if let Some(session) = forms.get_mut(form_id) {
                f(session);
                true
            } else { false }
        } else { false };
        if done { self.persist(); }
        done
    }

    pub fn remove(&self, form_id: &str) -> Option<FormSession> {
        let removed = self.forms.lock().ok()?.remove(form_id);
        if removed.is_some() { self.persist(); }
        removed
    }

    pub fn len(&self) -> usize {
        self.forms.lock().map(|f| f.len()).unwrap_or(0)
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn purge_expired(&self) -> usize {
        let now = unix_now();
        if let Ok(mut forms) = self.forms.lock() {
            let before = forms.len();
            forms.retain(|_, s| !s.is_expired(now));
            return before - forms.len();
        }
        0
    }

    /// The live form whose keyboard carries this callback data, if any.
    pub fn find_by_callback(&self, data: &str) -> Option<FormSession> {
        let now = unix_now();
        let forms = self.forms.lock().ok()?;
        forms
            .values()
            .find(|s| !s.is_expired(now) && s.has_callback(data))
            .cloned()
    }

    /// The live form bound to this Bot API inline_message_id, if any
    /// (edit outputs from chosen/callback handlers identify the
    /// form by its inline message, not by form id).
    pub fn find_by_inline_message_id(
        &self,
        inline_message_id: &str,
    ) -> Option<FormSession> {
        let now = unix_now();
        let forms = self.forms.lock().ok()?;
        forms
            .values()
            .find(|s| {
                !s.is_expired(now)
                    && s.inline_message_id.as_deref() == Some(inline_message_id)
            })
            .cloned()
    }

    /// Record an in-place edit on the stored session (PR#68):
    /// new text/keyboard, inherited allow-list and TTL duration
    /// (see `FormSession::apply_edit`). Without this the session
    /// kept the pre-edit keyboard, so edited buttons were unknown
    /// to `callback_access`/`find_by_callback` and non-privileged
    /// users on the form's allow-list (second player, always_allow
    /// friend) were denied by the kernel gate. An expired form is
    /// not resurrected by an edit. Returns false when no live
    /// session carries this id.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_edit(
        &self,
        form_id: &str,
        text: Option<String>,
        keyboard: Option<InlineKeyboard>,
        rich_text: Option<Option<String>>,
        allow: Option<AllowUser>,
        ttl_secs: Option<u64>,
    ) -> bool {
        let done = if let Ok(mut forms) = self.forms.lock() {
            match forms.get_mut(form_id) {
                Some(session) if !session.is_expired(unix_now()) => {
                    session.apply_edit(text, keyboard, rich_text, allow, ttl_secs);
                    true
                }
                Some(_) => {
                    forms.remove(form_id);
                    false
                }
                None => false,
            }
        } else { false };
        if done { self.persist(); }
        done
    }

    /// `apply_edit` addressed by inline_message_id instead of
    /// form id; false when no live session is bound to it.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_edit_by_inline_message_id(
        &self,
        inline_message_id: &str,
        text: Option<String>,
        keyboard: Option<InlineKeyboard>,
        rich_text: Option<Option<String>>,
        allow: Option<AllowUser>,
        ttl_secs: Option<u64>,
    ) -> bool {
        let Some(session) = self.find_by_inline_message_id(inline_message_id)
        else { return false };
        self.apply_edit(&session.id, text, keyboard, rich_text, allow, ttl_secs)
    }

    /// Any live form with this callback data allows the user.
    /// Generic data (cfg_close etc.) exists on many forms; picking
    /// an arbitrary first form denied the owner on a live form.
    pub fn callback_form_allows(&self, data: &str, user_id: i64) -> (bool, bool) {
        let now = unix_now();
        let Ok(forms) = self.forms.lock() else { return (false, false) };
        let mut known = false;
        for s in forms.values() {
            if !s.is_expired(now) && s.has_callback(data) {
                known = true;
                if s.allows(user_id) {
                    return (true, true);
                }
            }
        }
        (known, false)
    }

    /// Record where the form was sent and wake `wait_inline_id` waiters.
    pub fn set_inline_message_id(&self, form_id: &str, inline_message_id: &str) {
        self.update(form_id, |s| {
            s.inline_message_id = Some(inline_message_id.to_string());
        });
        if let Ok(mut waiters) = self.waiters.lock() {
            if let Some(senders) = waiters.remove(form_id) {
                for tx in senders {
                    let _ = tx.send(inline_message_id.to_string());
                }
            }
        }
    }

    /// Future resolving to the inline_message_id once the form is chosen.
    /// Resolves immediately when already known.
    pub fn wait_inline_id(
        &self,
        form_id: &str,
    ) -> tokio::sync::oneshot::Receiver<String> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        if let Some(session) = self.get(form_id) {
            if let Some(id) = session.inline_message_id {
                let _ = tx.send(id);
                return rx;
            }
        }
        if let Ok(mut waiters) = self.waiters.lock() {
            waiters.entry(form_id.to_string()).or_default().push(tx);
        }
        rx
    }
}

/// Field validation for forms (`create_form_with_validation` in the original).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormField {
    pub name: String,
    /// text | email | phone | number | url
    #[serde(default = "default_field_type", rename = "type")]
    pub field_type: String,
    #[serde(default)]
    pub required: bool,
}
fn default_field_type() -> String {
    "text".into()
}

pub fn validate_form_fields(
    fields: &[FormField],
    data: &Map<String, Value>,
) -> (bool, Vec<String>) {
    let mut errors = Vec::new();
    for field in fields {
        let value = data
            .get(&field.name)
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if field.required && value.is_empty() {
            errors.push(format!("Field '{}' is required", field.name));
            continue;
        }
        if value.is_empty() {
            continue;
        }
        let bad = match field.field_type.as_str() {
            "email" => !value.contains('@'),
            "phone" => !value.trim_start_matches('+').bytes().all(|b| b.is_ascii_digit()),
            "number" => value
                .trim_start_matches('-')
                .replace('.', "")
                .bytes()
                .any(|b| !b.is_ascii_digit()),
            "url" => !(value.starts_with("http://") || value.starts_with("https://")),
            _ => false,
        };
        if bad {
            let label = match field.field_type.as_str() {
                "email" => "email format",
                "phone" => "phone format",
                "number" => "number format",
                "url" => "URL format",
                _ => "format",
            };
            errors.push(format!("Invalid {label} for '{}'", field.name));
        }
    }
    (errors.is_empty(), errors)
}

// ---------------------------------------------------------------------------
// Registries: inline handlers + temporary callbacks
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InlineHandlerInfo {
    /// First word of the inline query, lowercase (`kernel.inline_handlers` key).
    pub pattern: String,
    pub module: Option<String>,
    pub doc: String,
}

/// `register_inline_handler(pattern, handler)` registry. Handlers are named
/// (module command names) because Rust closures cannot cross to the parent
/// event loop; the matched name rides on `InlineQueryEvent::handler`.
#[derive(Default)]
pub struct InlineHandlerRegistry {
    handlers: Mutex<HashMap<String, InlineHandlerInfo>>,
}

impl InlineHandlerRegistry {
    pub fn new() -> InlineHandlerRegistry {
        InlineHandlerRegistry::default()
    }
    pub fn register(&self, pattern: &str, module: Option<&str>, doc: &str) {
        let pattern = pattern.trim().to_ascii_lowercase();
        if pattern.is_empty() {
            return;
        }
        if let Ok(mut map) = self.handlers.lock() {
            map.insert(
                pattern.clone(),
                InlineHandlerInfo {
                    pattern,
                    module: module.map(str::to_string),
                    doc: doc.to_string(),
                },
            );
        }
    }
    pub fn unregister(&self, pattern: &str) {
        if let Ok(mut map) = self.handlers.lock() {
            map.remove(&pattern.trim().to_ascii_lowercase());
        }
    }
    /// `unregister_module_inline_handlers(module_name)`.
    pub fn unregister_module(&self, module: &str) {
        if let Ok(mut map) = self.handlers.lock() {
            map.retain(|_, info| info.module.as_deref() != Some(module));
        }
    }
    pub fn list(&self) -> Vec<InlineHandlerInfo> {
        let mut out: Vec<InlineHandlerInfo> = self
            .handlers
            .lock()
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default();
        out.sort_by(|a, b| a.pattern.cmp(&b.pattern));
        out
    }
    /// Match a raw inline query: first word is the pattern, rest is args.
    pub fn match_query(&self, query: &str) -> Option<(InlineHandlerInfo, String)> {
        let mut parts = query.trim().splitn(2, char::is_whitespace);
        let cmd = parts.next()?.to_ascii_lowercase();
        let args = parts.next().unwrap_or("").trim().to_string();
        let info = self.handlers.lock().ok()?.get(&cmd)?.clone();
        Some((info, args))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallbackEntry {
    pub token: String,
    /// Named handler the parent dispatches to (module callback name).
    pub handler: String,
    #[serde(default)]
    pub args: Value,
    #[serde(default)]
    pub allow: AllowUser,
    pub owner_id: Option<i64>,
    pub module: Option<String>,
    /// Unix seconds; `None` = never expires (original `ttl=0`).
    pub expires_at: Option<u64>,
}

impl CallbackEntry {
    pub fn is_expired(&self, now: u64) -> bool {
        self.expires_at.map(|e| now >= e).unwrap_or(false)
    }
    pub fn allows(&self, user_id: i64) -> bool {
        self.owner_id == Some(user_id) || self.allow.allows(user_id)
    }
}

/// Temporary callback tokens (`kernel.inline_callback_map` in the original):
/// button data is a bare token, the real handler/args/allow-list live here.
#[derive(Default)]
pub struct CallbackRegistry {
    entries: Mutex<HashMap<String, CallbackEntry>>,
}

impl CallbackRegistry {
    pub fn new() -> CallbackRegistry {
        CallbackRegistry::default()
    }

    /// Register and return the token to put in `callback_data`.
    /// Pass an empty `token` to generate one (uuid4-hex shape).
    pub fn register(
        &self,
        token: &str,
        handler: &str,
        args: Value,
        allow: AllowUser,
        owner_id: Option<i64>,
        module: Option<&str>,
        ttl_secs: u64,
    ) -> String {
        self.purge_expired();
        let token = if token.is_empty() {
            new_callback_token()
        } else {
            token.to_string()
        };
        let entry = CallbackEntry {
            token: token.clone(),
            handler: handler.to_string(),
            args,
            allow,
            owner_id,
            module: module.map(str::to_string),
            expires_at: if ttl_secs == 0 {
                None
            } else {
                Some(unix_now().saturating_add(ttl_secs))
            },
        };
        if let Ok(mut map) = self.entries.lock() {
            map.insert(token.clone(), entry);
        }
        token
    }

    /// `make_cb_button(...)`: register a callback and build its button.
    pub fn make_button(
        &self,
        text: &str,
        handler: &str,
        args: Value,
        allow: AllowUser,
        owner_id: Option<i64>,
        ttl_secs: u64,
    ) -> InlineButton {
        let token = self.register("", handler, args, allow, owner_id, None, ttl_secs);
        InlineButton::callback(text, token)
    }

    /// Resolve callback data to its entry; expired entries are dropped.
    pub fn resolve(&self, data: &str) -> Option<CallbackEntry> {
        let mut map = self.entries.lock().ok()?;
        let entry = map.get(data)?.clone();
        if entry.is_expired(unix_now()) {
            map.remove(data);
            return None;
        }
        Some(entry)
    }

    pub fn unregister_module(&self, module: &str) {
        if let Ok(mut map) = self.entries.lock() {
            map.retain(|_, e| e.module.as_deref() != Some(module));
        }
    }
    pub fn purge_expired(&self) -> usize {
        let now = unix_now();
        if let Ok(mut map) = self.entries.lock() {
            let before = map.len();
            map.retain(|_, e| !e.is_expired(now));
            return before - map.len();
        }
        0
    }
    pub fn len(&self) -> usize {
        self.entries.lock().map(|m| m.len()).unwrap_or(0)
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Answer to a `form_...` inline query, decided by
/// `InlineShared::form_query_answer`. The polling loop sends `Allowed`
/// and `NotFound` results as-is; `Denied` carries a generic no-access
/// article that does not reveal whether the form exists.
#[derive(Debug, Clone, PartialEq)]
pub enum FormQueryAnswer {
    /// Not a `form_...` query at all — the caller handles it.
    NotForm,
    /// Admin/allowed user, form owner, or form allow-list: the Bot API
    /// result, plus the session itself when it is a rich form (the
    /// polling loop answers those over MTProto as the bot account —
    /// Bot API `answerInlineQuery` has no rich_message, which is why
    /// rich forms used to arrive as plain articles).
    Allowed(Value, Option<FormSession>),
    /// Stranger (or unknown form + stranger): generic denial article.
    Denied(Value),
    /// Admin/allowed user, but the form is gone/expired.
    NotFound(Value),
}

impl FormQueryAnswer {
    pub fn result(&self) -> Option<&Value> {
        match self {
            FormQueryAnswer::NotForm => None,
            FormQueryAnswer::Allowed(v, _)
            | FormQueryAnswer::Denied(v)
            | FormQueryAnswer::NotFound(v) => Some(v),
        }
    }
    pub fn is_denied(&self) -> bool {
        matches!(self, FormQueryAnswer::Denied(_))
    }
}

/// Whether a button press may run its handler
/// (`InlineShared::callback_access`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallbackAccess {
    /// Admin/allowed user, entry owner/allow-list, or form owner/allow.
    Allowed,
    /// A registered entry/form exists and this user is not on it.
    Denied,
    /// No registered entry or form carries this data (legacy raw data
    /// from the Python shim). Delivered to the caller unless
    /// `set_strict_callbacks(true)` was set.
    Unknown,
}

/// Everything the polling loop and command handlers share: form store,
/// inline-handler and callback registries, plus who counts as
/// admin/allowed for auto-answered forms and button presses.
///
/// Build one `Arc` and keep it everywhere:
/// `let shared = InlineShared::arc(owner_id);`
/// `shared.spawn_bot(token, username, tx);`
#[derive(Default)]
pub struct InlineShared {
    pub forms: FormStore,
    pub inline_handlers: InlineHandlerRegistry,
    pub callbacks: CallbackRegistry,
    admins: Mutex<HashSet<i64>>,
    owner_id: Mutex<i64>,
    allowed_users: Mutex<HashSet<i64>>,
    strict_callbacks: Mutex<bool>,
    bot_username: Mutex<Option<String>>,
    /// True after the first successful getUpdates: only then can a
    /// form query actually be answered by this process. Form sends
    /// wait on it instead of burning their retries right after a
    /// restart while polling is still coming up.
    poll_ready: AtomicBool,
    /// MTProto client logged in AS the inline bot (original
    /// `kernel.bot_client`): the only transport that can answer an
    /// inline query with `inputBotInlineMessageRichMessage` and edit
    /// inline messages with `rich_message`. Bot API polling alone
    /// silently downgrades every rich form to a plain article.
    bot_client: Mutex<Option<grammers_client::Client>>,
}

/// Live admin+sudo ids from config.json (same path rule as main).
fn live_role_ids() -> HashSet<i64> {
    let path = std::env::var("RCUB_CONFIG")
        .unwrap_or_else(|_| "config.json".to_string());
    let Ok(raw) = std::fs::read_to_string(path) else {
        return HashSet::new();
    };
    let Ok(config) = serde_json::from_str::<Value>(&raw) else {
        return HashSet::new();
    };
    let mut ids = HashSet::new();
    for key in ["admins", "sudo"] {
        if let Some(list) = config.get(key).and_then(|v| v.as_array()) {
            for item in list {
                if let Some(id) = item.as_i64()
                    .or_else(|| item.as_str().and_then(|s| s.parse().ok()))
                {
                    ids.insert(id);
                }
            }
        }
    }
    ids
}

impl InlineShared {
    pub fn new() -> InlineShared {
        InlineShared { forms: FormStore::new(), ..Default::default() }
    }
    /// Shared state with `owner_id` as the (first) admin — the usual
    /// wiring: the userbot owner may fetch any form and press any button.
    pub fn with_owner(owner_id: i64) -> InlineShared {
        let shared = InlineShared::new();
        shared.set_owner(owner_id);
        shared
    }
    /// Authenticated account id; replaces any stale configured
    /// owner so a wrong owner_id in config keeps no privilege.
    pub fn set_owner(&self, owner_id: i64) {
        if owner_id != 0 {
            if let Ok(mut slot) = self.owner_id.lock() {
                *slot = owner_id;
            }
            self.add_admin(owner_id);
        }
    }
    pub fn owner_id(&self) -> i64 {
        self.owner_id.lock().map(|v| *v).unwrap_or(0)
    }
    /// `Arc` ready to hand to `run_inline_bot_shared`/`spawn_bot` and to
    /// keep in command handlers.
    pub fn arc(owner_id: i64) -> Arc<InlineShared> {
        Arc::new(InlineShared::with_owner(owner_id))
    }
    pub fn with_admins(self, ids: impl IntoIterator<Item = i64>) -> InlineShared {
        for id in ids {
            self.add_admin(id);
        }
        self
    }
    pub fn add_admin(&self, user_id: i64) {
        if user_id != 0 {
            if let Ok(mut set) = self.admins.lock() {
                set.insert(user_id);
            }
        }
    }
    pub fn remove_admin(&self, user_id: i64) {
        if let Ok(mut set) = self.admins.lock() {
            set.remove(&user_id);
        }
    }
    /// Grant a non-admin user form/callback access (`allow_user` at the
    /// shared level; per-form/per-button lists live on the entries).
    pub fn allow_user(&self, user_id: i64) {
        if user_id != 0 {
            if let Ok(mut set) = self.allowed_users.lock() {
                set.insert(user_id);
            }
        }
    }
    pub fn deny_user(&self, user_id: i64) {
        if let Ok(mut set) = self.allowed_users.lock() {
            set.remove(&user_id);
        }
    }
    pub fn is_admin(&self, user_id: i64) -> bool {
        if user_id == 0 {
            return false;
        }
        if user_id == self.owner_id() {
            return true;
        }
        // Roles are read live from config.json: a revoked
        // admin/sudo loses inline privilege immediately, a newly
        // added one gains it, no restart either way. The startup
        // set alone kept revoked users privileged until restart.
        if live_role_ids().contains(&user_id) {
            return true;
        }
        cfg!(test)
            && self
                .admins
                .lock()
                .map(|set| set.contains(&user_id))
                .unwrap_or(false)
    }
    /// Admin or explicitly allowed — may fetch any `form_...` result and
    /// press any registered button (original `check_admin` + grants).
    pub fn is_allowed_user(&self, user_id: i64) -> bool {
        self.is_admin(user_id)
            || (user_id != 0
                && self
                    .allowed_users
                    .lock()
                    .map(|set| set.contains(&user_id))
                    .unwrap_or(false))
    }
    /// Strict mode: presses whose data is in neither registry are denied
    /// too, instead of being delivered as legacy raw data. Turn on once
    /// every button is registered through `make_callback_button`/forms.
    pub fn set_strict_callbacks(&self, strict: bool) {
        if let Ok(mut flag) = self.strict_callbacks.lock() {
            *flag = strict;
        }
    }
    pub fn strict_callbacks(&self) -> bool {
        self.strict_callbacks.lock().map(|f| *f).unwrap_or(false)
    }
    /// Bot username for `/cmd@bot` filtering; the polling loop fills it
    /// from getMe, wiring may set it earlier.
    pub fn set_bot_username(&self, username: Option<String>) {
        // None/empty never clears a known username: boot wiring
        // re-sets the config value after modules load, and when
        // config has a token but no username that None used to
        // wipe the name getMe had already filled — every form
        // then fell back to plain with no placeholder.
        let Some(username) = username
            .map(|u| u.trim().trim_start_matches('@').to_string())
            .filter(|u| !u.is_empty())
        else { return };
        if let Ok(mut slot) = self.bot_username.lock() {
            *slot = Some(username);
        }
    }
    pub fn bot_username(&self) -> Option<String> {
        self.bot_username.lock().ok().and_then(|u| u.clone())
    }
    pub fn set_poll_ready(&self) {
        self.poll_ready.store(true, Ordering::Relaxed);
    }
    pub fn poll_ready(&self) -> bool {
        self.poll_ready.load(Ordering::Relaxed)
    }
    /// Register the MTProto bot client (see `bot_client` field).
    pub fn set_bot_client(&self, client: grammers_client::Client) {
        if let Ok(mut slot) = MTPROTO_BOT_CLIENT.lock() {
            *slot = Some(client.clone());
        }
        if let Ok(mut slot) = self.bot_client.lock() {
            *slot = Some(client);
        }
    }
    pub fn bot_client(&self) -> Option<grammers_client::Client> {
        self.bot_client.lock().ok().and_then(|c| c.clone())
    }

    /// Answer a rich `form_...` query over MTProto as the bot:
    /// `messages.setInlineBotResults` with an
    /// `inputBotInlineMessageRichMessage` result — the original
    /// `event.builder.article(rich_text=...)` path. Explicit
    /// `buttons=` travel as reply_markup; `<tg-button>` rows stay
    /// page buttons inside the rich message. Err = caller falls back
    /// to the Bot API article and logs the reason (original: plain
    /// article only when the rich builder is unavailable).
    pub async fn answer_rich_form_query(
        &self,
        query_id: &str,
        session: &FormSession,
    ) -> InlineResult<()> {
        let client = self.bot_client().ok_or_else(|| {
            InlineError::Transport(
                "MTProto inline bot client is not running".into(),
            )
        })?;
        let query_id: i64 = query_id.trim().parse().map_err(|_| {
            InlineError::Invalid(format!("inline query id {query_id:?} is not numeric"))
        })?;
        let files = rich_files_from_payload(&client, &session.rich_files).await?;
        let options = RichOptions {
            rtl: session.rich_rtl,
            noautolink: session.rich_noautolink,
        };
        let rich = build_input_rich_message(
            session.rich_text.as_deref(),
            session.rich_markdown.as_deref(),
            None,
            &files,
            options,
        )?;
        let markup = session
            .keyboard
            .as_ref()
            .and_then(|kb| kb.to_reply_markup());
        let result = rich_inline_result(
            &session.id,
            Some("Inline Form"),
            None,
            rich,
            markup,
        )?;
        mtproto_set_inline_bot_results(
            &client,
            query_id,
            vec![result],
            0,
            true,
            None,
            None,
        )
        .await?;
        Ok(())
    }

    // -- convenience wrappers so main/handlers touch one object ---------

    /// Register a form session; returns the `form_<id>` query text.
    pub fn create_form(&self, session: FormSession) -> String {
        self.forms.create(session)
    }
    pub fn create_text_form(
        &self,
        text: impl Into<String>,
        keyboard: Option<InlineKeyboard>,
        owner_id: Option<i64>,
        allow: AllowUser,
        ttl_secs: u64,
    ) -> String {
        self.forms
            .create_form(text, keyboard, owner_id, allow, ttl_secs)
    }
    pub fn register_inline_handler(&self, pattern: &str, module: Option<&str>, doc: &str) {
        self.inline_handlers.register(pattern, module, doc);
    }
    /// Register a temporary callback; returns the token for callback_data.
    #[allow(clippy::too_many_arguments)]
    pub fn register_callback(
        &self,
        handler: &str,
        args: Value,
        allow: AllowUser,
        owner_id: Option<i64>,
        module: Option<&str>,
        ttl_secs: u64,
    ) -> String {
        self.callbacks
            .register("", handler, args, allow, owner_id, module, ttl_secs)
    }
    /// Register a callback and build its allow-checked button in one call.
    pub fn make_callback_button(
        &self,
        text: &str,
        handler: &str,
        args: Value,
        allow: AllowUser,
        owner_id: Option<i64>,
        ttl_secs: u64,
    ) -> InlineButton {
        self.callbacks
            .make_button(text, handler, args, allow, owner_id, ttl_secs)
    }
    /// Drop a module's inline handlers + callback tokens (unload/reload).
    pub fn unregister_module(&self, module: &str) {
        self.inline_handlers.unregister_module(module);
        self.callbacks.unregister_module(module);
    }
    /// Purge expired forms and callback tokens; returns (forms, callbacks).
    pub fn purge_expired(&self) -> (usize, usize) {
        (self.forms.purge_expired(), self.callbacks.purge_expired())
    }

    // -- access decisions used by the polling loop (pure, testable) -----

    /// Decide a `form_...` inline query. Only admins/allowed users, the
    /// form owner and the form allow-list get the real result; everyone
    /// else gets a generic denial that does not confirm the form exists
    /// (original: `check_admin` runs before the `form_` branch).
    pub fn form_query_answer(&self, query: &str, user_id: i64) -> FormQueryAnswer {
        let query = query.trim();
        if !query.starts_with("form_") {
            return FormQueryAnswer::NotForm;
        }
        let privileged = self.is_allowed_user(user_id);
        match self.forms.get(query) {
            Some(session) if privileged || session.allows(user_id) => {
                let rich = session.is_rich().then(|| session.clone());
                FormQueryAnswer::Allowed(session.to_inline_result(), rich)
            }
            Some(_) => FormQueryAnswer::Denied(denial_article(query)),
            None if privileged => FormQueryAnswer::NotFound(article_result(
                query,
                FORM_NOT_FOUND_TEXT,
                &format!(
                    "<tg-emoji emoji-id=\"5767151002666929821\">🚫</tg-emoji> \
                     <b>{FORM_EXPIRED_TEXT}</b>\n<i>ID: <code>{}</code></i>",
                    escape_html(query)
                ),
                None,
                Some("HTML"),
                None,
            )),
            None => FormQueryAnswer::Denied(denial_article(query)),
        }
    }

    /// Decide a button press: admin/allowed always; otherwise the
    /// callback entry's owner/allow-list OR the owning form's
    /// owner/allow-list (either grant is enough, like the original
    /// entry-or-permissions check). Known-but-not-allowed is `Denied`.
    pub fn callback_access(&self, data: &str, user_id: i64) -> CallbackAccess {
        if self.is_allowed_user(user_id) {
            return CallbackAccess::Allowed;
        }
        let entry = self.callbacks.resolve(data);
        let (form_known, form_allows) =
            self.forms.callback_form_allows(data, user_id);
        if entry.as_ref().map(|e| e.allows(user_id)).unwrap_or(false)
            || form_allows
        {
            return CallbackAccess::Allowed;
        }
        if entry.is_some() || form_known {
            CallbackAccess::Denied
        } else {
            CallbackAccess::Unknown
        }
    }

    /// Spawn the shared polling loop on this state.
    pub fn spawn_bot(
        self: &Arc<Self>,
        token: String,
        username: Option<String>,
        tx: mpsc::UnboundedSender<InlineEvent>,
    ) -> tokio::task::JoinHandle<InlineResult<()>> {
        spawn_inline_bot_shared(token, username, tx, Arc::clone(self))
    }
}

/// Generic no-access inline article; intentionally identical whether the
/// form exists or not.
fn denial_article(query: &str) -> Value {
    article_result(
        query,
        NO_ACCESS_TEXT,
        &format!("<b>{NO_ACCESS_TEXT}</b>"),
        None,
        Some("HTML"),
        None,
    )
}

// ---------------------------------------------------------------------------
// Inline result builders (core_inline/api/core.py)
// ---------------------------------------------------------------------------

pub fn input_message_content(text: &str, parse_mode: Option<&str>) -> Value {
    let text = if parse_mode.is_some_and(|m| m.eq_ignore_ascii_case("html")) {
        bot_safe_html(text, 4096)
    } else {
        text.to_string()
    };
    // Forms are UI, not posts: a repo link in the header must
    // not unfold into a giant GitHub preview card.
    let mut content = json!({
        "message_text": text,
        "link_preview_options": {"is_disabled": true},
    });
    if let Some(mode) = parse_mode {
        content["parse_mode"] = json!(mode);
    }
    content
}

pub fn article_result(
    id: &str,
    title: &str,
    text: &str,
    description: Option<&str>,
    parse_mode: Option<&str>,
    keyboard: Option<&InlineKeyboard>,
) -> Value {
    let mut result = json!({
        "type": "article",
        "id": if id.is_empty() { new_callback_token() } else { id.to_string() },
        "title": title,
        "input_message_content": input_message_content(text, parse_mode),
    });
    match description {
        Some(d) => result["description"] = json!(d),
        None if !text.is_empty() => {
            result["description"] = json!(html_to_plain(text).chars().take(200).collect::<String>())
        }
        None => {}
    }
    if let Some(kb) = keyboard {
        if !kb.is_empty() {
            result["reply_markup"] = kb.to_json();
        }
    }
    result
}

/// Photo/video/document/gif/audio/voice/sticker result by URL or file_id.
pub fn media_result(
    id: &str,
    url: &str,
    media_type: MediaType,
    caption: &str,
    title: &str,
    parse_mode: Option<&str>,
) -> Value {
    let id = if id.is_empty() {
        new_callback_token()
    } else {
        id.to_string()
    };
    let caption_owned;
    let caption = if parse_mode.is_some_and(|m| m.eq_ignore_ascii_case("html")) {
        caption_owned = bot_safe_html(caption, 1024);
        &caption_owned
    } else {
        caption
    };
    let mut result = match media_type {
        MediaType::Photo => json!({
            "type": "photo", "id": id, "photo_url": url, "thumbnail_url": url,
            "title": title, "caption": caption,
        }),
        MediaType::Video => json!({
            "type": "video", "id": id, "video_url": url, "mime_type": "video/mp4",
            "thumbnail_url": url, "title": title, "caption": caption,
        }),
        MediaType::Document => json!({
            "type": "document", "id": id, "document_url": url,
            "mime_type": "application/octet-stream", "title": title, "caption": caption,
        }),
        MediaType::Gif => json!({
            "type": "mpeg4_gif", "id": id, "mpeg4_url": url, "thumbnail_url": url,
            "title": title, "caption": caption,
        }),
        MediaType::Audio => json!({
            "type": "audio", "id": id, "audio_url": url, "title": title, "caption": caption,
        }),
        MediaType::Voice => json!({
            "type": "voice", "id": id, "voice_url": url, "title": title, "caption": caption,
        }),
        MediaType::Sticker => json!({
            "type": "sticker", "id": id, "sticker_file_id": url,
        }),
    };
    if let Some(mode) = parse_mode {
        if media_type != MediaType::Sticker {
            result["parse_mode"] = json!(mode);
        }
    }
    result
}

pub fn location_result(id: &str, latitude: f64, longitude: f64, title: &str) -> Value {
    json!({
        "type": "location",
        "id": if id.is_empty() { new_callback_token() } else { id.to_string() },
        "latitude": latitude, "longitude": longitude, "title": title,
    })
}

pub fn venue_result(
    id: &str,
    latitude: f64,
    longitude: f64,
    title: &str,
    address: &str,
) -> Value {
    json!({
        "type": "venue",
        "id": if id.is_empty() { new_callback_token() } else { id.to_string() },
        "latitude": latitude, "longitude": longitude,
        "title": title, "address": address,
    })
}

pub fn contact_result(id: &str, phone_number: &str, first_name: &str) -> Value {
    json!({
        "type": "contact",
        "id": if id.is_empty() { new_callback_token() } else { id.to_string() },
        "phone_number": phone_number, "first_name": first_name,
    })
}

/// Inline poll result builder (`api/core.py` poll dict): Bot API wants
/// the `poll: {...}` wrapper (`InputPollMessageContent`) plus a title;
/// a flat `question`/`options` result is rejected by Telegram.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PollResultBuilder {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    /// Result title; defaults to the question.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    pub question: String,
    pub options: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_anonymous: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_multiple_answers: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub correct_option_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explanation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_period: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close_date: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyboard: Option<InlineKeyboard>,
}

impl PollResultBuilder {
    pub fn new(question: impl Into<String>, options: Vec<String>) -> PollResultBuilder {
        PollResultBuilder {
            question: question.into(),
            options,
            ..Default::default()
        }
    }
    pub fn id(mut self, id: impl Into<String>) -> PollResultBuilder {
        self.id = id.into();
        self
    }
    pub fn title(mut self, title: impl Into<String>) -> PollResultBuilder {
        self.title = title.into();
        self
    }
    pub fn anonymous(mut self, yes: bool) -> PollResultBuilder {
        self.is_anonymous = Some(yes);
        self
    }
    pub fn multiple_answers(mut self, yes: bool) -> PollResultBuilder {
        self.allow_multiple_answers = Some(yes);
        self
    }
    /// Quiz mode: index of the correct option.
    pub fn correct_option(mut self, index: i64) -> PollResultBuilder {
        self.correct_option_id = Some(index);
        self
    }
    pub fn keyboard(mut self, keyboard: InlineKeyboard) -> PollResultBuilder {
        self.keyboard = Some(keyboard);
        self
    }
    pub fn build(&self) -> Value {
        let mut poll = json!({
            "question": self.question,
            "options": self.options.iter().map(|o| json!({"text": o})).collect::<Vec<_>>(),
        });
        if let Some(v) = self.is_anonymous {
            poll["is_anonymous"] = json!(v);
        }
        if let Some(v) = self.allow_multiple_answers {
            poll["allows_multiple_answers"] = json!(v);
        }
        if let Some(v) = self.correct_option_id {
            poll["type"] = json!("quiz");
            poll["correct_option_id"] = json!(v);
        }
        if let Some(v) = &self.explanation {
            poll["explanation"] = json!(v);
        }
        if let Some(v) = self.open_period {
            poll["open_period"] = json!(v);
        }
        if let Some(v) = self.close_date {
            poll["close_date"] = json!(v);
        }
        let mut result = json!({
            "type": "poll",
            "id": if self.id.is_empty() { new_callback_token() } else { self.id.clone() },
            "title": if self.title.is_empty() { self.question.clone() } else { self.title.clone() },
            "poll": poll,
        });
        if let Some(kb) = &self.keyboard {
            if !kb.is_empty() {
                result["reply_markup"] = kb.to_json();
            }
        }
        result
    }
}

pub fn poll_result(id: &str, question: &str, options: &[&str], is_anonymous: bool) -> Value {
    PollResultBuilder::new(
        question,
        options.iter().map(|o| o.to_string()).collect(),
    )
    .id(id)
    .anonymous(is_anonymous)
    .build()
}

pub fn game_result(id: &str, game_short_name: &str) -> Value {
    json!({
        "type": "game",
        "id": if id.is_empty() { new_callback_token() } else { id.to_string() },
        "game_short_name": game_short_name,
    })
}

/// Sanitize HTML texts inside inline results built outside
/// `article_result`/`media_result` (module article dicts).
pub fn sanitize_inline_results(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let html_mode = map
                .get("parse_mode")
                .and_then(Value::as_str)
                .is_some_and(|m| m.eq_ignore_ascii_case("html"));
            Value::Object(
                map.iter()
                    .map(|(k, v)| {
                        let v = match (k.as_str(), v.as_str()) {
                            ("message_text", Some(text)) if html_mode => {
                                json!(bot_safe_html(text, 4096))
                            }
                            ("caption", Some(text)) if html_mode => {
                                json!(bot_safe_html(text, 1024))
                            }
                            _ => sanitize_inline_results(v),
                        };
                        (k.clone(), v)
                    })
                    .collect(),
            )
        }
        Value::Array(items) => {
            Value::Array(items.iter().map(sanitize_inline_results).collect())
        }
        other => other.clone(),
    }
}

/// Parse-error retry payload: texts become plain (tags stripped),
/// never raw HTML shipped without a parse mode.
pub fn plainify_inline_results(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(k, _)| k.as_str() != "parse_mode")
                .map(|(k, v)| {
                    let v = match (k.as_str(), v.as_str()) {
                        ("message_text" | "caption" | "text", Some(text)) => {
                            json!(html_to_plain(text))
                        }
                        _ => plainify_inline_results(v),
                    };
                    (k.clone(), v)
                })
                .collect(),
        ),
        Value::Array(items) => {
            Value::Array(items.iter().map(plainify_inline_results).collect())
        }
        other => other.clone(),
    }
}

/// Remove every `parse_mode` (original retry after "can't parse entities").
pub fn strip_parse_modes(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(k, _)| k.as_str() != "parse_mode")
                .map(|(k, v)| (k.clone(), strip_parse_modes(v)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(strip_parse_modes).collect()),
        other => other.clone(),
    }
}

// ---------------------------------------------------------------------------
// Bot API client over curl subprocess
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotUser {
    pub id: i64,
    pub username: Option<String>,
    pub first_name: String,
    #[serde(default)]
    pub is_bot: bool,
    #[serde(default)]
    pub supports_inline_queries: bool,
    /// Bot API 10.0 guest mode (`guest_message` updates).
    #[serde(default)]
    pub supports_guest_queries: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditTarget {
    ChatMessage { chat_id: i64, message_id: i64 },
    InlineMessage(String),
}

impl EditTarget {
    fn apply(&self, params: &mut Map<String, Value>) {
        match self {
            EditTarget::ChatMessage {
                chat_id,
                message_id,
            } => {
                params.insert("chat_id".into(), json!(chat_id));
                params.insert("message_id".into(), json!(message_id));
            }
            EditTarget::InlineMessage(id) => {
                params.insert("inline_message_id".into(), json!(id));
            }
        }
    }
}

/// Minimal Bot API client. The token travels in curl's stdin
/// config, never in argv or the environment, so it does not show
/// up in `ps` (an earlier sh+env version leaked it: sh expanded
/// the URL into curl's argv).
#[derive(Debug, Clone)]
pub struct BotApiClient {
    token: String,
    /// `https://api.telegram.org/bot<token>` (+ `/test` on the test backend).
    base_url: String,
    timeout_secs: u64,
}

/// True when a Bot API transport failure provably happened before
/// the request was sent, so replaying the POST cannot duplicate it
/// (MCUB-fork testing c3dbb75 `ClientConnectorError` retry): curl
/// exit 6 (couldn't resolve host) and 7 (failed to connect).
/// TLS errors (35/51/60), timeouts (28), empty replies (52) and
/// receive failures (56) are ambiguous or fatal — never retried.
pub fn is_pre_send_connect_error(error: &InlineError) -> bool {
    let InlineError::Transport(message) = error else {
        return false;
    };
    let Some(rest) = message.split("curl exit Some(").nth(1) else {
        return false;
    };
    let code: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    matches!(code.as_str(), "6" | "7")
}

/// `editMessageText` params (pure, testable): `keyboard: None` omits
/// `reply_markup` (buttons stay), `Some(empty)` emits the explicit empty
/// markup (buttons removed).
pub fn edit_message_text_params(
    target: &EditTarget,
    text: &str,
    parse_mode: Option<&str>,
    keyboard: Option<&InlineKeyboard>,
) -> Map<String, Value> {
    let mut params = Map::new();
    target.apply(&mut params);
    params.insert("text".into(), json!(text));
    params.insert("link_preview_options".into(),
                  json!({"is_disabled": true}));
    if let Some(mode) = parse_mode {
        params.insert("parse_mode".into(), json!(mode));
    }
    if let Some(kb) = keyboard {
        params.insert("reply_markup".into(), kb.to_json());
    }
    params
}

/// Fixed curl argv for Bot API calls: no URL, no token, no payload
/// (all three go through the stdin config below).
fn bot_api_curl_args(timeout_secs: u64) -> Vec<String> {
    // Connect gets a slice of the call budget, not a flat 10 s:
    // a 5 s answerInlineQuery used to be able to burn its whole
    // Telegram answer window (~10 s) in connect alone.
    let connect_secs = (timeout_secs / 4).clamp(2, 10);
    vec![
        "-q".into(),
        "-sS".into(),
        "--http1.1".into(),
        "--connect-timeout".into(),
        connect_secs.to_string(),
        "--max-time".into(),
        timeout_secs.to_string(),
        "--config".into(),
        "-".into(),
    ]
}

/// Escape a value for a double-quoted curl config string.
fn curl_config_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

/// curl config (stdin) for one Bot API call: the token-bearing URL
/// and the JSON payload live here, not in argv. `data-binary` with
/// a literal (non-@) value sends the string as-is.
fn bot_api_curl_config(url: &str, payload_json: &str) -> String {
    format!(
        "url = \"{}\"\nheader = \"Content-Type: application/json\"\ndata-binary = \"{}\"\n",
        curl_config_escape(url),
        curl_config_escape(payload_json),
    )
}

impl BotApiClient {
    pub fn new(token: impl Into<String>) -> BotApiClient {
        let token = token.into();
        BotApiClient {
            base_url: format!("{BOT_API_BASE}{token}"),
            token,
            timeout_secs: 35,
        }
    }
    pub fn test_backend(token: impl Into<String>) -> BotApiClient {
        let mut client = BotApiClient::new(token);
        client.base_url.push_str("/test");
        client
    }
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> BotApiClient {
        self.base_url = base_url.into();
        self
    }
    pub fn masked_token(&self) -> String {
        mask_token(&self.token)
    }

    /// Raw Bot API call; returns the `result` field.
    pub async fn call(&self, method: &str, params: Value) -> InlineResult<Value> {
        self.call_with_timeout(method, params, self.timeout_secs)
            .await
    }

    async fn call_with_timeout(
        &self,
        method: &str,
        params: Value,
        timeout_secs: u64,
    ) -> InlineResult<Value> {
        // Idempotent methods retry transient transport failures
        // (curl exit 35: TLS unexpected EOF on a flaky network/VPN)
        // on a fresh connection instead of surfacing the error and
        // stalling getUpdates polling. Non-idempotent sends are
        // never retried here (would duplicate messages).
        let idempotent = matches!(
            method,
            "getUpdates" | "getMe" | "deleteWebhook" | "getWebhookInfo"
        );
        let mut attempt = 0;
        loop {
            attempt += 1;
            let attempt_t0 = tokio::time::Instant::now();
            match self
                .call_once(method, params.clone(), timeout_secs)
                .await
            {
                // Retry only fast failures (TLS EOF / connect
                // reset): retrying a call that already burned
                // its full timeout just multiplies the stall
                // (getUpdates: 3 x 40 s blind before backoff).
                Err(InlineError::Transport(_))
                    if idempotent && attempt < 3
                        && attempt_t0.elapsed()
                            < Duration::from_secs(5) =>
                {
                    tokio::time::sleep(Duration::from_millis(
                        300 * attempt as u64,
                    ))
                    .await;
                }
                result => return result,
            }
        }
    }

    async fn call_once(
        &self,
        method: &str,
        params: Value,
        timeout_secs: u64,
    ) -> InlineResult<Value> {
        let url = format!("{}/{}", self.base_url.trim_end_matches('/'), method);
        let payload = serde_json::to_string(&params)
            .map_err(|e| InlineError::Transport(format!("encode params: {e}")))?;
        // Token-bearing URL + payload via stdin config, never argv
        // (ps) and never env (sh used to expand it into argv).
        let config = bot_api_curl_config(&url, &payload);
        let mut child = tokio::process::Command::new("curl")
            .kill_on_drop(true)
            .args(bot_api_curl_args(timeout_secs))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| InlineError::Transport(format!("spawn curl: {e}")))?;
        let curl_pid = child.id().unwrap_or(0);
        if curl_pid != 0 {
            curl_pid_register(curl_pid);
        }
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(config.as_bytes()).await;
            let _ = stdin.shutdown().await;
        }
        let output = tokio::time::timeout(
            Duration::from_secs(timeout_secs.saturating_add(10)),
            child.wait_with_output(),
        )
        .await;
        if curl_pid != 0 {
            curl_pid_unregister(curl_pid);
        }
        let output = output
            .map_err(|_| InlineError::Transport(format!("{method}: curl timed out")))?
            .map_err(|e| InlineError::Transport(format!("{method}: {e}")))?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let data: Value = serde_json::from_str(stdout.trim()).map_err(|_| {
            let stderr = String::from_utf8_lossy(&output.stderr);
            InlineError::Transport(format!(
                "{method}: curl exit {:?}, body: {} {}",
                output.status.code(),
                stdout.chars().take(200).collect::<String>(),
                stderr.chars().take(200).collect::<String>()
            ))
        })?;
        if data.get("ok").and_then(Value::as_bool) == Some(true) {
            return Ok(data.get("result").cloned().unwrap_or(Value::Null));
        }
        Err(InlineError::Api {
            error_code: data.get("error_code").and_then(Value::as_i64).unwrap_or(0),
            description: data
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("unknown Bot API error")
                .to_string(),
            retry_after: data
                .get("parameters")
                .and_then(|p| p.get("retry_after"))
                .and_then(Value::as_u64),
        })
    }

    pub async fn get_me(&self) -> InlineResult<BotUser> {
        let result = self.call("getMe", json!({})).await?;
        Ok(BotUser {
            id: result.get("id").and_then(Value::as_i64).unwrap_or(0),
            username: result
                .get("username")
                .and_then(Value::as_str)
                .map(str::to_string),
            first_name: result
                .get("first_name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            is_bot: result.get("is_bot").and_then(Value::as_bool).unwrap_or(false),
            supports_inline_queries: result
                .get("supports_inline_queries")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            supports_guest_queries: result
                .get("supports_guest_queries")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        })
    }

    /// Long-poll `getUpdates`; curl timeout covers the poll window.
    pub async fn get_updates(
        &self,
        offset: i64,
        timeout_secs: u64,
        allowed_updates: &[&str],
    ) -> InlineResult<Vec<Value>> {
        let params = json!({
            "offset": offset,
            "timeout": timeout_secs,
            "allowed_updates": allowed_updates,
        });
        let result = self
            .call_with_timeout("getUpdates", params, timeout_secs.saturating_add(5))
            .await?;
        Ok(result.as_array().cloned().unwrap_or_default())
    }

    pub async fn delete_webhook(&self, drop_pending_updates: bool) -> InlineResult<Value> {
        self.call(
            "deleteWebhook",
            json!({"drop_pending_updates": drop_pending_updates}),
        )
        .await
    }

    pub async fn send_message(
        &self,
        chat_id: i64,
        text: &str,
        parse_mode: Option<&str>,
        keyboard: Option<&InlineKeyboard>,
    ) -> InlineResult<Value> {
        let text = if parse_mode.is_some_and(|m| m.eq_ignore_ascii_case("html")) {
            bot_safe_html(text, 4096)
        } else {
            text.to_string()
        };
        let mut params = json!({"chat_id": chat_id, "text": text});
        if let Some(mode) = parse_mode {
            params["parse_mode"] = json!(mode);
        }
        if let Some(kb) = keyboard {
            if !kb.is_empty() {
                params["reply_markup"] = kb.to_json();
            }
        }
        self.call("sendMessage", params).await
    }

    /// Edit in place: same message, new text/keyboard (`editMessageText`).
    /// `keyboard: None` keeps the current buttons; `Some(&empty)` sends
    /// the explicit empty markup and REMOVES them (omitting reply_markup
    /// would keep the old keyboard). A "message is not modified" answer
    /// counts as success, like the original adapters swallow it.
    pub async fn edit_message_text(
        &self,
        target: &EditTarget,
        text: &str,
        parse_mode: Option<&str>,
        keyboard: Option<&InlineKeyboard>,
    ) -> InlineResult<Value> {
        let text = if parse_mode.is_some_and(|m| m.eq_ignore_ascii_case("html")) {
            bot_safe_html(text, 4096)
        } else {
            text.to_string()
        };
        let params = edit_message_text_params(target, &text, parse_mode, keyboard);
        match self.call("editMessageText", Value::Object(params)).await {
            Err(InlineError::Api { description, .. })
                if description.contains("message is not modified") =>
            {
                Ok(json!(true))
            }
            Err(InlineError::Api { description, .. })
                if description.to_ascii_lowercase().contains("can't parse")
                    || description.to_ascii_lowercase().contains("parse entities") =>
            {
                // Never ship raw HTML: retry as plain text.
                let plain = html_to_plain(&text);
                let params =
                    edit_message_text_params(target, &plain, None, keyboard);
                self.call("editMessageText", Value::Object(params)).await
            }
            other => other,
        }
    }

    /// Replace only the keyboard (`editMessageReplyMarkup`).
    /// `None` or an empty keyboard clears the buttons: the explicit
    /// `{"inline_keyboard": []}` markup is always sent.
    pub async fn edit_message_reply_markup(
        &self,
        target: &EditTarget,
        keyboard: Option<&InlineKeyboard>,
    ) -> InlineResult<Value> {
        let mut params = Map::new();
        target.apply(&mut params);
        params.insert(
            "reply_markup".into(),
            keyboard
                .map(|kb| kb.to_json())
                .unwrap_or_else(InlineKeyboard::empty_markup_json),
        );
        match self.call("editMessageReplyMarkup", Value::Object(params)).await {
            Err(InlineError::Api { description, .. })
                if description.contains("message is not modified") =>
            {
                Ok(json!(true))
            }
            other => other,
        }
    }

    /// Remove the buttons from a message, keeping its text.
    pub async fn remove_keyboard(&self, target: &EditTarget) -> InlineResult<Value> {
        self.edit_message_reply_markup(target, None).await
    }

    /// Answer a guest-mode query (Bot API 10.0 `answerGuestQuery`):
    /// posts `result` (one inline result, e.g. from `article_result`)
    /// into the chat that mentioned the bot. Returns `SentGuestMessage`
    /// (`inline_message_id` for later edits). Guest mode must be enabled
    /// for the bot in BotFather; one answer per query.
    pub async fn answer_guest_query(
        &self,
        guest_query_id: &str,
        result: Value,
    ) -> InlineResult<Value> {
        self.call_with_timeout(
            "answerGuestQuery",
            json!({"guest_query_id": guest_query_id,
                   "result": sanitize_inline_results(&result)}),
            5,
        )
        .await
    }

    /// Guest answer as a plain article with optional keyboard.
    pub async fn answer_guest_text(
        &self,
        guest_query_id: &str,
        title: &str,
        text: &str,
        parse_mode: Option<&str>,
        keyboard: Option<&InlineKeyboard>,
    ) -> InlineResult<Value> {
        let result = article_result("", title, text, None, parse_mode, keyboard);
        self.answer_guest_query(guest_query_id, result).await
    }

    pub async fn delete_message(&self, chat_id: i64, message_id: i64) -> InlineResult<Value> {
        self.call(
            "deleteMessage",
            json!({"chat_id": chat_id, "message_id": message_id}),
        )
        .await
    }

    /// Answer an inline query. HTML texts are sanitized first (rich
    /// tags converted); on a parse-entities error retry once with
    /// plain texts — never raw HTML without a parse mode.
    pub async fn answer_inline_query(
        &self,
        inline_query_id: &str,
        results: Vec<Value>,
        cache_time: u64,
        is_personal: bool,
        next_offset: Option<&str>,
    ) -> InlineResult<Value> {
        let build = |results: Vec<Value>| {
            let mut params = json!({
                "inline_query_id": inline_query_id,
                "results": results,
                "cache_time": cache_time,
                "is_personal": is_personal,
            });
            if let Some(offset) = next_offset {
                params["next_offset"] = json!(offset);
            }
            params
        };
        let results: Vec<Value> =
            results.iter().map(sanitize_inline_results).collect();
        // MCUB-fork testing c3dbb75: one retry after 0.3 s when the
        // connection failed BEFORE the request could be sent (curl
        // resolve/connect errors); never replay after an ambiguous
        // read/timeout error, never retry TLS failures. The
        // parse-entities fallback (plain texts, no parse_mode)
        // stays in the same loop, so connect-retry -> parse-error
        // still lands on the plain payload.
        let mut payload = build(results.clone());
        let mut retried_connection = false;
        let mut plainified = false;
        loop {
            match self
                .call_with_timeout(
                    "answerInlineQuery", payload.clone(), 5)
                .await
            {
                Err(error) if is_pre_send_connect_error(&error) => {
                    if retried_connection {
                        return Err(error);
                    }
                    retried_connection = true;
                    tokio::time::sleep(Duration::from_millis(300)).await;
                }
                Err(InlineError::Api { description, .. })
                    if !plainified
                        && (description
                            .to_ascii_lowercase()
                            .contains("can't parse")
                            || description
                                .to_ascii_lowercase()
                                .contains("parse entities")) =>
                {
                    plainified = true;
                    let plain: Vec<Value> =
                        results.iter().map(plainify_inline_results).collect();
                    payload = build(plain);
                }
                other => return other,
            }
        }
    }

    pub async fn answer_callback_query(
        &self,
        callback_query_id: &str,
        text: Option<&str>,
        show_alert: bool,
    ) -> InlineResult<Value> {
        let mut params = json!({
            "callback_query_id": callback_query_id,
            "show_alert": show_alert,
        });
        if let Some(text) = text {
            params["text"] = json!(text.chars().take(200).collect::<String>());
        }
        self.call_with_timeout("answerCallbackQuery", params, 5)
            .await
    }

    pub async fn set_my_commands(&self, commands: &[(&str, &str)]) -> InlineResult<Value> {
        self.call(
            "setMyCommands",
            json!({
                "commands": commands.iter()
                    .map(|(command, description)| json!({"command": command, "description": description}))
                    .collect::<Vec<_>>()
            }),
        )
        .await
    }

    pub async fn set_my_description(&self, description: &str) -> InlineResult<Value> {
        self.call("setMyDescription", json!({"description": description}))
            .await
    }

    pub async fn set_my_short_description(&self, description: &str) -> InlineResult<Value> {
        self.call(
            "setMyShortDescription",
            json!({"short_description": description}),
        )
        .await
    }
}

/// `_mask_token()` in the original: never log a whole token.
pub fn mask_token(token: &str) -> String {
    if token.len() <= 10 {
        return "***".into();
    }
    format!("{}...{}", &token[..6], &token[token.len() - 4..])
}

/// The inline bot identity from config (`inline_bot_token` /
/// `inline_bot_username`). Construct with `InlineBot::new(token, username)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InlineBot {
    pub token: String,
    pub username: Option<String>,
}

impl InlineBot {
    pub fn new(token: impl Into<String>, username: Option<String>) -> InlineBot {
        InlineBot {
            token: token.into(),
            username: username.map(|u| u.trim_start_matches('@').to_string()),
        }
    }

    pub fn client(&self) -> BotApiClient {
        BotApiClient::new(self.token.clone())
    }

    /// Validate the token via getMe and fill in the username.
    pub async fn get_me(&mut self) -> InlineResult<BotUser> {
        let me = self.client().get_me().await?;
        if self.username.is_none() {
            self.username = me.username.clone();
        }
        Ok(me)
    }

    /// Send a form straight to a chat via Bot API (`send_inline_form`).
    pub async fn send_form(&self, chat_id: i64, session: &FormSession) -> InlineResult<Value> {
        self.client()
            .send_message(
                chat_id,
                &session.text,
                Some(&session.parse_mode),
                session.keyboard.as_ref(),
            )
            .await
    }

    /// Edit a sent form in place and update the stored session text/buttons.
    /// `keyboard: None` keeps buttons; `Some(empty)` removes them.
    pub async fn edit_form_in_place(
        &self,
        store: &FormStore,
        form_id: &str,
        text: &str,
        keyboard: Option<InlineKeyboard>,
    ) -> InlineResult<Value> {
        let session = store
            .get(form_id)
            .ok_or_else(|| InlineError::NotFound(format!("form {form_id}")))?;
        let target = session
            .edit_target()
            .ok_or_else(|| InlineError::NotFound(format!("form {form_id} was not sent yet")))?;
        let result = self
            .client()
            .edit_message_text(
                &target,
                text,
                Some(&session.parse_mode),
                keyboard.as_ref().or(session.keyboard.as_ref()),
            )
            .await?;
        // Session follows the edit with allow/TTL inherited
        // (PR#68); keyboard None keeps the buttons, Some(empty)
        // removes them.
        store.apply_edit(
            form_id,
            Some(text.to_string()),
            keyboard,
            None,
            None,
            None,
        );
        Ok(result)
    }

    /// Remove a sent form's buttons in place (empty markup), keeping text.
    pub async fn remove_form_keyboard(
        &self,
        store: &FormStore,
        form_id: &str,
    ) -> InlineResult<Value> {
        let session = store
            .get(form_id)
            .ok_or_else(|| InlineError::NotFound(format!("form {form_id}")))?;
        let target = session
            .edit_target()
            .ok_or_else(|| InlineError::NotFound(format!("form {form_id} was not sent yet")))?;
        let result = self.client().remove_keyboard(&target).await?;
        store.update(form_id, |s| s.keyboard = None);
        Ok(result)
    }

    /// Poll updates and forward them as events (see `run_inline_bot`).
    pub async fn run(&self, tx: mpsc::UnboundedSender<InlineEvent>) -> InlineResult<()> {
        run_inline_bot(self.token.clone(), self.username.clone(), tx).await
    }

    /// Shared-state polling: auto-answered `form_...` (admin/allowed
    /// only), allow-checked callbacks, bot commands, guest queries.
    pub async fn run_shared(
        &self,
        tx: mpsc::UnboundedSender<InlineEvent>,
        shared: Arc<InlineShared>,
    ) -> InlineResult<()> {
        run_inline_bot_shared(self.token.clone(), self.username.clone(), tx, shared).await
    }

    pub fn spawn_shared(
        &self,
        tx: mpsc::UnboundedSender<InlineEvent>,
        shared: Arc<InlineShared>,
    ) -> tokio::task::JoinHandle<InlineResult<()>> {
        spawn_inline_bot_shared(self.token.clone(), self.username.clone(), tx, shared)
    }
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InlineQueryEvent {
    pub id: String,
    pub from_id: i64,
    pub from_username: Option<String>,
    pub query: String,
    pub offset: String,
    pub chat_type: Option<String>,
    /// Registered inline handler pattern that matched, when shared state
    /// was provided to the polling loop.
    pub handler: Option<String>,
    pub args: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallbackEvent {
    pub id: String,
    pub from_id: i64,
    pub from_username: Option<String>,
    pub data: String,
    pub parsed: CallbackData,
    pub inline_message_id: Option<String>,
    pub chat_id: Option<i64>,
    pub message_id: Option<i64>,
    /// Temporary-callback handler resolved from the registry, if any.
    pub handler: Option<String>,
    pub handler_args: Value,
    /// Form whose keyboard carries this callback data, if any.
    pub form_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChosenResultEvent {
    pub result_id: String,
    pub from_id: i64,
    pub query: String,
    pub inline_message_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BotMessageEvent {
    pub message_id: i64,
    pub chat_id: i64,
    pub from_id: Option<i64>,
    #[serde(default)]
    pub from_username: Option<String>,
    pub text: String,
    /// Parsed `/command` (lowercase, no slash/`@bot`), when the text is one.
    #[serde(default)]
    pub command: Option<String>,
    /// Text after the command ("" for a bare `/start`).
    #[serde(default)]
    pub args: String,
}

/// Guest text semantics (dispatcher.py `_strip_guest_mention` +
/// `guest_message_handler`): remove only the bot's own `@username`
/// mention (wherever it stands; unknown username: the leading
/// mention), first remaining word is the command (lowercased), the
/// rest is args verbatim — mentions inside args and inner
/// whitespace/newlines survive.
pub fn parse_guest_text(text: &str, bot_username: Option<&str>) -> (String, String) {
    let mut cleaned = text.to_string();
    match bot_username.map(|u| u.trim_start_matches('@')).filter(|u| !u.is_empty()) {
        Some(username) => {
            let needle = format!("@{}", username.to_ascii_lowercase());
            let lower = cleaned.to_ascii_lowercase();
            let mut out = String::new();
            let mut rest = lower.as_str();
            let mut orig = cleaned.as_str();
            while let Some(pos) = rest.find(&needle) {
                let before_ok = pos == 0
                    || !rest[..pos].chars().last().is_some_and(|c| c.is_alphanumeric() || c == '_');
                let after = &rest[pos + needle.len()..];
                let after_ok = !after.chars().next()
                    .is_some_and(|c| c.is_alphanumeric() || c == '_');
                if before_ok && after_ok {
                    out.push_str(&orig[..pos]);
                    orig = &orig[pos + needle.len()..];
                    rest = after;
                } else {
                    out.push_str(&orig[..pos + 1]);
                    orig = &orig[pos + 1..];
                    rest = &rest[pos + 1..];
                }
            }
            out.push_str(orig);
            cleaned = out;
        }
        None => {
            let trimmed = cleaned.trim_start();
            if let Some(after_at) = trimmed.strip_prefix('@') {
                let end = after_at.find(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .unwrap_or(after_at.len());
                cleaned = after_at[end..].to_string();
            }
        }
    }
    let cleaned = cleaned.trim();
    match cleaned.split_once(char::is_whitespace) {
        Some((cmd, args)) => (cmd.to_ascii_lowercase(), args.trim_start().to_string()),
        None => (cleaned.to_ascii_lowercase(), String::new()),
    }
}

/// A `/command` sent to the bot (`process_bot_command` in the original):
/// dispatch on `command` ("start", "profile", ...), reply via Bot API
/// `send_message(chat_id, ...)` or a form.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BotCommandEvent {
    pub command: String,
    pub args: String,
    pub message: BotMessageEvent,
}

impl BotCommandEvent {
    pub fn chat_id(&self) -> i64 {
        self.message.chat_id
    }
    pub fn from_id(&self) -> Option<i64> {
        self.message.from_id
    }
    pub fn is_start(&self) -> bool {
        self.command == "start"
    }
}

/// Guest-mode query (Bot API 10.0 `guest_message`): the bot was mentioned
/// in a chat it is not a member of. Answer ONCE with
/// `BotApiClient::answer_guest_query(guest_query_id, result)` /
/// `answer_guest_text(...)`; the returned `inline_message_id` edits it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GuestQueryEvent {
    pub guest_query_id: String,
    pub message_id: i64,
    pub chat_id: i64,
    pub from_id: Option<i64>,
    #[serde(default)]
    pub from_username: Option<String>,
    /// Who invoked the bot (`guest_bot_caller_user`), when present.
    #[serde(default)]
    pub caller_user_id: Option<i64>,
    /// Chat the bot was invoked from (`guest_bot_caller_chat`).
    #[serde(default)]
    pub caller_chat_id: Option<i64>,
    pub text: String,
    /// First word after the mention, lowercased — guest command name
    /// candidate (`@bot man args` -> "man"); "" when nothing follows.
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: String,
    /// Message this guest query replies to (follow-up semantics:
    /// replying to a guest answer re-runs its command, whole text
    /// becomes the args — dispatcher.py `_guest_reply_command`).
    #[serde(default)]
    pub reply_to_message_id: Option<i64>,
    #[serde(default)]
    pub reply_to_from_id: Option<i64>,
}

/// Parse `/start`, `/start@mcub_bot deep-link`, `/profile` into
/// (command, args). A `/cmd@other_bot` is rejected when `bot_username`
/// is known; without it any suffix is accepted (username not learned yet).
pub fn parse_bot_command(text: &str, bot_username: Option<&str>) -> Option<(String, String)> {
    let text = text.trim_start();
    let rest = text.strip_prefix('/')?;
    let (head, args) = match rest.split_once(char::is_whitespace) {
        Some((head, args)) => (head, args.trim().to_string()),
        None => (rest, String::new()),
    };
    let (command, suffix) = match head.split_once('@') {
        Some((command, suffix)) => (command, Some(suffix)),
        None => (head, None),
    };
    if command.is_empty()
        || !command
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return None;
    }
    if let (Some(suffix), Some(me)) = (suffix, bot_username) {
        if !suffix.eq_ignore_ascii_case(me.trim_start_matches('@')) {
            return None;
        }
    }
    Some((command.to_ascii_lowercase(), args))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum InlineEvent {
    /// getMe succeeded; polling is about to start.
    Ready {
        bot_id: i64,
        username: Option<String>,
    },
    InlineQuery(InlineQueryEvent),
    CallbackQuery(CallbackEvent),
    /// Pressed by a user outside the entry/form allow-list; the polling
    /// loop already answered with the no-access text.
    CallbackDenied(CallbackEvent),
    ChosenInlineResult(ChosenResultEvent),
    /// `/command` message to the bot (`/start` included) — dispatch it.
    BotCommand(BotCommandEvent),
    /// Guest-mode mention; answer via `answer_guest_query`.
    GuestQuery(GuestQueryEvent),
    Message(BotMessageEvent),
    /// Transport/API failure; polling continues with backoff.
    Error(String),
}

fn user_fields(from: Option<&Value>) -> (i64, Option<String>) {
    match from {
        Some(u) => (
            u.get("id").and_then(Value::as_i64).unwrap_or(0),
            u.get("username")
                .and_then(Value::as_str)
                .map(str::to_string),
        ),
        None => (0, None),
    }
}

/// Parse one Bot API update into an event. With `shared`, inline queries
/// are annotated with the matched handler and callbacks with the resolved
/// temporary handler / owning form. Pure: unit-testable, no I/O.
pub fn parse_update(update: &Value, shared: Option<&InlineShared>) -> Option<InlineEvent> {
    if let Some(q) = update.get("inline_query") {
        let (from_id, from_username) = user_fields(q.get("from"));
        let query = q
            .get("query")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let (handler, args) = match shared.and_then(|s| s.inline_handlers.match_query(&query)) {
            Some((info, args)) => (Some(info.pattern), args),
            None => (None, String::new()),
        };
        return Some(InlineEvent::InlineQuery(InlineQueryEvent {
            id: q.get("id").and_then(Value::as_str).unwrap_or("").to_string(),
            from_id,
            from_username,
            query,
            offset: q
                .get("offset")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            chat_type: q
                .get("chat_type")
                .and_then(Value::as_str)
                .map(str::to_string),
            handler,
            args,
        }));
    }
    if let Some(c) = update.get("callback_query") {
        let (from_id, from_username) = user_fields(c.get("from"));
        let data = c
            .get("data")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let message = c.get("message");
        let (handler, handler_args, form_id) = match shared {
            Some(s) => {
                let entry = s.callbacks.resolve(&data);
                (
                    entry.as_ref().map(|e| e.handler.clone()),
                    entry.map(|e| e.args).unwrap_or(Value::Null),
                    s.forms.find_by_callback(&data).map(|f| f.id),
                )
            }
            None => (None, Value::Null, None),
        };
        return Some(InlineEvent::CallbackQuery(CallbackEvent {
            id: c.get("id").and_then(Value::as_str).unwrap_or("").to_string(),
            from_id,
            from_username,
            parsed: CallbackData::parse(&data),
            data,
            inline_message_id: c
                .get("inline_message_id")
                .and_then(Value::as_str)
                .map(str::to_string),
            chat_id: message
                .and_then(|m| m.get("chat"))
                .and_then(|chat| chat.get("id"))
                .and_then(Value::as_i64),
            message_id: message
                .and_then(|m| m.get("message_id"))
                .and_then(Value::as_i64),
            handler,
            handler_args,
            form_id,
        }));
    }
    if let Some(r) = update.get("chosen_inline_result") {
        let (from_id, _) = user_fields(r.get("from"));
        return Some(InlineEvent::ChosenInlineResult(ChosenResultEvent {
            result_id: r
                .get("result_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            from_id,
            query: r
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            inline_message_id: r
                .get("inline_message_id")
                .and_then(Value::as_str)
                .map(str::to_string),
        }));
    }
    if let Some(m) = update.get("guest_message") {
        let (from_id, from_username) = user_fields(m.get("from"));
        let text = m
            .get("text")
            .or_else(|| m.get("caption"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let bot_username = shared.and_then(|s| s.bot_username());
        let (command, args) = parse_guest_text(&text, bot_username.as_deref());
        let guest_query_id = match m.get("guest_query_id") {
            Some(Value::String(v)) => v.clone(),
            Some(Value::Number(v)) => v.to_string(),
            _ => String::new(),
        };
        return Some(InlineEvent::GuestQuery(GuestQueryEvent {
            guest_query_id,
            message_id: m.get("message_id").and_then(Value::as_i64).unwrap_or(0),
            chat_id: m
                .get("chat")
                .and_then(|chat| chat.get("id"))
                .and_then(Value::as_i64)
                .unwrap_or(0),
            from_id: if from_id == 0 { None } else { Some(from_id) },
            from_username,
            caller_user_id: m
                .get("guest_bot_caller_user")
                .and_then(|u| u.get("id"))
                .and_then(Value::as_i64),
            caller_chat_id: m
                .get("guest_bot_caller_chat")
                .and_then(|c| c.get("id"))
                .and_then(Value::as_i64),
            text,
            command,
            args,
            reply_to_message_id: m.get("reply_to_message")
                .and_then(|r| r.get("message_id")).and_then(Value::as_i64),
            reply_to_from_id: m.get("reply_to_message")
                .and_then(|r| r.get("from")).and_then(|f| f.get("id"))
                .and_then(Value::as_i64),
        }));
    }
    if let Some(m) = update.get("message") {
        let (from_id, from_username) = user_fields(m.get("from"));
        let text = m
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let bot_username = shared.and_then(|s| s.bot_username());
        let (command, args) = match parse_bot_command(&text, bot_username.as_deref()) {
            Some((command, args)) => (Some(command), args),
            None => (None, String::new()),
        };
        let message = BotMessageEvent {
            message_id: m.get("message_id").and_then(Value::as_i64).unwrap_or(0),
            chat_id: m
                .get("chat")
                .and_then(|chat| chat.get("id"))
                .and_then(Value::as_i64)
                .unwrap_or(0),
            from_id: if from_id == 0 { None } else { Some(from_id) },
            from_username,
            text,
            command: command.clone(),
            args: args.clone(),
        };
        return Some(match command {
            Some(command) => InlineEvent::BotCommand(BotCommandEvent {
                command,
                args,
                message,
            }),
            None => InlineEvent::Message(message),
        });
    }
    None
}

/// getUpdates offset persistence: without it every restart polls
/// from offset 0, Telegram replays the last unconfirmed batch
/// (stale inline queries re-answered, old callbacks re-executed,
/// a 100-update batch flooding the event channel while the main
/// receiver is still starting), and a poison update in that batch
/// kills every restarted poller at the same place. Stored as
/// `bot_id:offset`; a different bot's offset is ignored (its
/// update ids are unrelated and could skip live updates).
/// RCUB_INLINE_OFFSET_FILE overrides the path; empty disables.
fn offset_file() -> Option<std::path::PathBuf> {
    match std::env::var("RCUB_INLINE_OFFSET_FILE") {
        Ok(v) if v.is_empty() => None,
        Ok(v) => Some(std::path::PathBuf::from(v)),
        Err(_) if cfg!(test) => None,
        Err(_) => Some(std::path::PathBuf::from(".rcub_inline_offset")),
    }
}

fn load_persisted_offset(path: &std::path::Path, bot_id: i64) -> i64 {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return 0;
    };
    let Some((id, offset)) = raw.trim().split_once(':') else {
        return 0;
    };
    if id.trim().parse::<i64>().ok() != Some(bot_id) {
        return 0;
    }
    offset.trim().parse::<i64>().unwrap_or(0).max(0)
}

fn save_persisted_offset(path: &std::path::Path, bot_id: i64, offset: i64) {
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    if std::fs::write(&tmp, format!("{bot_id}:{offset}")).is_ok()
        && std::fs::rename(&tmp, path).is_err()
    {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// Bound one in-loop answer attempt. The polling loop answers form
/// queries inline; an unbounded MTProto invoke (wedged bot session
/// after restart: pool runner dead, connection half-open) used to
/// hang the loop forever — no more getUpdates, no callbacks, no
/// log line, every form dead. Timeout = caller falls back/logs.
async fn poll_bounded<T>(
    limit: Duration,
    fut: impl std::future::Future<Output = T>,
) -> Option<T> {
    tokio::time::timeout(limit, fut).await.ok()
}

// ---------------------------------------------------------------------------
// Polling loop
// ---------------------------------------------------------------------------

/// Run the inline bot: getMe, deleteWebhook, then getUpdates long-poll,
/// forwarding every update as an `InlineEvent`. Returns `Ok(())` when the
/// receiver is dropped. API/transport failures are reported as
/// `InlineEvent::Error` and retried with backoff (409 conflict = another
/// poller instance, waits longer), mirroring the aiogram runtime.
pub async fn run_inline_bot(
    token: String,
    username: Option<String>,
    tx: mpsc::UnboundedSender<InlineEvent>,
) -> InlineResult<()> {
    run_inline_bot_inner(token, username, tx, None).await
}

/// Same loop with shared state:
/// - `form_...` inline queries are auto-answered from the form store
///   ONLY to admins/allowed users, the form owner and its allow-list
///   (strangers get a generic denial article that does not confirm the
///   form exists; answers are personal + uncached so a cached result
///   cannot leak to another user);
/// - button presses are allow-checked (entry/form owner+allow-list,
///   admins bypass): denied presses are answered with the no-access
///   text and reported as `CallbackDenied`, never as `CallbackQuery`;
/// - chosen results record the inline_message_id on the form (only for
///   a user who may fetch that form) and wake waiters;
/// - `/command` bot messages arrive as `BotCommand`, guest-mode
///   mentions as `GuestQuery`.
pub async fn run_inline_bot_shared(
    token: String,
    username: Option<String>,
    tx: mpsc::UnboundedSender<InlineEvent>,
    shared: Arc<InlineShared>,
) -> InlineResult<()> {
    run_inline_bot_inner(token, username, tx, Some(shared)).await
}

/// Spawn `run_inline_bot_shared` — the one-liner for main wiring:
/// `let _bot = spawn_inline_bot_shared(token, username, tx, shared.clone());`
pub fn spawn_inline_bot_shared(
    token: String,
    username: Option<String>,
    tx: mpsc::UnboundedSender<InlineEvent>,
    shared: Arc<InlineShared>,
) -> tokio::task::JoinHandle<InlineResult<()>> {
    tokio::spawn(run_inline_bot_shared(token, username, tx, shared))
}

async fn run_inline_bot_inner(
    token: String,
    username: Option<String>,
    tx: mpsc::UnboundedSender<InlineEvent>,
    shared: Option<Arc<InlineShared>>,
) -> InlineResult<()> {
    let client = BotApiClient::new(token);
    let mut backoff = Duration::from_secs(2);

    // getMe first: a bad token should fail fast, not poll forever.
    // deleteWebhook runs concurrently with the first getMe (polling
    // and a webhook cannot coexist; the original aiogram runtime
    // also drops the webhook on start): sequential curl round-trips
    // delayed form polling after every restart by a full RTT.
    // Failure is retried on a webhook-409 below.
    let mut webhook = Some(client.delete_webhook(false));
    let me = loop {
        let result = match webhook.take() {
            Some(delete) => {
                let (me, deleted) =
                    tokio::join!(client.get_me(), delete);
                if let Err(e) = deleted {
                    eprintln!(" [inline] deleteWebhook failed ({e}); will retry on conflict");
                }
                me
            }
            None => client.get_me().await,
        };
        match result {
            Ok(me) => break me,
            Err(InlineError::Api {
                error_code: 401, ..
            }) => {
                let _ = tx.send(InlineEvent::Error(
                    "inline bot token is invalid (401)".into(),
                ));
                return Err(InlineError::Api {
                    error_code: 401,
                    description: "Unauthorized".into(),
                    retry_after: None,
                });
            }
            Err(e) => {
                if tx.send(InlineEvent::Error(e.to_string())).is_err() {
                    return Ok(());
                }
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(Duration::from_secs(30));
            }
        }
    };
    backoff = Duration::from_secs(2);
    let ready_username = me.username.clone().or(username);
    if let Some(shared) = &shared {
        shared.set_bot_username(ready_username.clone());
    }
    if tx
        .send(InlineEvent::Ready {
            bot_id: me.id,
            username: ready_username.clone(),
        })
        .is_err()
    {
        return Ok(());
    }
    let allowed = [
        "inline_query",
        "callback_query",
        "chosen_inline_result",
        "message",
        // Bot API 10.0 guest mode; harmless when not enabled in BotFather.
        "guest_message",
    ];
    let offset_path = offset_file();
    let mut offset: i64 = offset_path
        .as_deref()
        .map(|path| load_persisted_offset(path, me.id))
        .unwrap_or(0);
    let mut saved_offset = offset;
    let mut announced_ready = false;
    // (kind, key) -> unix seconds, 2s dedup like `_dedup_runtime_event`.
    let mut seen: HashMap<String, u64> = HashMap::new();

    loop {
        if tx.is_closed() {
            return Ok(());
        }
        let updates = match client.get_updates(offset, if announced_ready { 25 } else { 1 }, &allowed).await {
            Ok(updates) => {
                backoff = Duration::from_secs(2);
                if let Some(shared) = &shared {
                    shared.set_poll_ready();
                }
                if !announced_ready {
                    announced_ready = true;
                    eprintln!(
                        " [inline] inline bot ready @{} (getUpdates polling, offset {offset})",
                        ready_username.as_deref().unwrap_or("?")
                    );
                }
                updates
            }
            Err(e) => {
                let wait = match &e {
                    InlineError::Api {
                        error_code: 409, ..
                    } => Duration::from_secs(1),
                    InlineError::Api {
                        retry_after: Some(secs),
                        ..
                    } => Duration::from_secs(*secs),
                    _ => backoff,
                };
                // A webhook left by another instance conflicts
                // forever; deleteWebhook at startup may have raced
                // the orphaned curl, so retry it here.
                if let InlineError::Api {
                    error_code: 409,
                    description,
                    ..
                } = &e
                {
                    if description.to_ascii_lowercase().contains("webhook") {
                        eprintln!(
                            " [inline] getUpdates webhook conflict; retrying deleteWebhook"
                        );
                        let _ = client.delete_webhook(false).await;
                    }
                }
                if tx.send(InlineEvent::Error(e.to_string())).is_err() {
                    return Ok(());
                }
                tokio::time::sleep(wait).await;
                backoff = (backoff * 2).min(Duration::from_secs(30));
                continue;
            }
        };

        for update in &updates {
            if let Some(id) = update.get("update_id").and_then(Value::as_i64) {
                offset = offset.max(id + 1);
            }
            let Some(event) = parse_update(update, shared.as_deref()) else {
                continue;
            };

            // Dedup repeated deliveries of the same query/callback.
            let dedup_key = match &event {
                InlineEvent::InlineQuery(q) => Some(format!("query:{}", q.id)),
                InlineEvent::CallbackQuery(c) => Some(format!("callback:{}", c.id)),
                InlineEvent::GuestQuery(g) if !g.guest_query_id.is_empty() => {
                    Some(format!("guest:{}", g.guest_query_id))
                }
                _ => None,
            };
            if let Some(key) = dedup_key {
                let now = unix_now();
                seen.retain(|_, t| now.saturating_sub(*t) < 2);
                if seen.insert(key, now).is_some() {
                    continue;
                }
            }

            if let (Some(shared), InlineEvent::InlineQuery(q)) = (&shared, &event) {
                match shared.form_query_answer(&q.query, q.from_id) {
                    FormQueryAnswer::NotForm => {}
                    FormQueryAnswer::Allowed(result, Some(session)) => {
                        // Answer in a spawned task: a slow rich
                        // answer (file upload, wedged MTProto
                        // session) must not stall getUpdates for
                        // every later query/callback behind it —
                        // that stall is what turned one slow form
                        // into BOT_RESPONSE_TIMEOUT for the next.
                        let shared = shared.clone();
                        let client = client.clone();
                        let query_id = q.id.clone();
                        tokio::spawn(async move {
                            // Rich form: MTProto answer as the bot
                            // account. Plain Bot API article only
                            // as a logged fallback when that really
                            // fails. Bounded well inside the ~10 s
                            // inline-query window: rich 4 s, then
                            // plain 4 s, never 8+10 past expiry.
                            let rich = poll_bounded(
                                Duration::from_secs(4),
                                shared.answer_rich_form_query(
                                    &query_id, &session),
                            )
                            .await;
                            match rich {
                                Some(Ok(())) => {}
                                other => {
                                    let why = match other {
                                        Some(Err(e)) => e.to_string(),
                                        _ => "MTProto answer timed out after 4s".into(),
                                    };
                                    eprintln!(
                                        " [inline] rich form {} MTProto answer failed ({why}); plain article fallback",
                                        session.id
                                    );
                                    let _ = poll_bounded(
                                        Duration::from_secs(4),
                                        client.answer_inline_query(
                                            &query_id, vec![result],
                                            0, true, None,
                                        ),
                                    )
                                    .await;
                                }
                            }
                        });
                        continue;
                    }
                    answer => {
                        if let Some(result) = answer.result() {
                            // Personal + uncached: a form result must
                            // never be served from cache to a
                            // different user. Spawned like the rich
                            // path so polling never waits on it.
                            let client = client.clone();
                            let query_id = q.id.clone();
                            let result = result.clone();
                            tokio::spawn(async move {
                                let _ = poll_bounded(
                                    Duration::from_secs(5),
                                    client.answer_inline_query(
                                        &query_id, vec![result],
                                        0, true, None,
                                    ),
                                )
                                .await;
                            });
                        }
                        continue;
                    }
                }
            }

            if let (Some(shared), InlineEvent::ChosenInlineResult(r)) = (&shared, &event) {
                if let Some(inline_id) = &r.inline_message_id {
                    if r.result_id.starts_with("form_") {
                        // Only a user who may fetch the form may bind its
                        // inline_message_id.
                        let may_bind = shared.is_allowed_user(r.from_id)
                            || shared
                                .forms
                                .get(&r.result_id)
                                .map(|f| f.allows(r.from_id))
                                .unwrap_or(false);
                        if may_bind {
                            shared
                                .forms
                                .set_inline_message_id(&r.result_id, inline_id);
                        }
                    }
                }
            }

            if let (Some(shared), InlineEvent::CallbackQuery(c)) = (&shared, &event) {
                let denied = match shared.callback_access(&c.data, c.from_id) {
                    CallbackAccess::Allowed => false,
                    CallbackAccess::Denied => true,
                    CallbackAccess::Unknown => shared.strict_callbacks(),
                };
                if denied {
                    let _ = poll_bounded(
                        Duration::from_secs(5),
                        client.answer_callback_query(
                            &c.id, Some(NO_ACCESS_TEXT), false,
                        ),
                    )
                    .await;
                    if tx.send(InlineEvent::CallbackDenied(c.clone())).is_err() {
                        return Ok(());
                    }
                    continue;
                }
            }

            if tx.send(event).is_err() {
                return Ok(());
            }
        }
        // Batch processed: persist the confirmed offset so a restart
        // does not replay it (see offset_file).
        if offset != saved_offset {
            if let Some(path) = &offset_path {
                save_persisted_offset(path, me.id, offset);
            }
            saved_offset = offset;
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// MTProto rich messages: PageBlock conversion + send/edit
// (Telethon-MCUB `richparser.html_to_input_rich_message`, MCUB
// `core/lib/types/inline_message.py::_build_input_rich_message` and
// `core/lib/loader/inline.py` rich-media handling)
//
// grammers-tl-types 0.12 ships TL layer 233, which already carries the
// whole rich schema (`inputRichMessage`, `pageBlock*`, `text*`,
// `inputBotInlineMessageRichMessage`, `messages.editInlineBotMessage`
// with `rich_message`, `bots.createBot`, ...), so no extra crates are
// needed: this section builds native PageBlocks client-side — exactly
// like the original, so MCUB-only tags (`<tg-pill>`, `<tg-badge>`,
// `<tg-button-row>`) survive instead of being dropped by Telegram's
// server-side HTML parser — and invokes them over the user/bot MTProto
// client the parent already owns.
// ---------------------------------------------------------------------------

use grammers_tl_types as tl;

/// Native TL page block (`pageBlock*`).
pub type TlPageBlock = tl::enums::PageBlock;

/// Rich message blocks -> HTML (Telethon `rich_message_to_html`):
/// a rich message carries no plain text/entities, so `html_text`
/// built from those alone is empty; serialize the blocks instead.
pub fn rich_message_to_html(message: &tl::enums::RichMessage) -> String {
    let tl::enums::RichMessage::Message(m) = message;
    m.blocks.iter().map(rich_block_to_html).collect::<Vec<_>>().join("\n")
}

fn rich_text_to_html(text: &TlRichText) -> String {
    use tl::enums::RichText as R;
    let wrap = |tag: &str, inner: &TlRichText| {
        format!("<{tag}>{}</{tag}>", rich_text_to_html(inner))
    };
    match text {
        R::TextEmpty => String::new(),
        R::TextPlain(p) => escape_html(&p.text),
        R::TextConcat(c) => c.texts.iter().map(rich_text_to_html).collect(),
        R::TextBold(t) => wrap("b", &t.text),
        R::TextItalic(t) => wrap("i", &t.text),
        R::TextUnderline(t) => wrap("u", &t.text),
        R::TextStrike(t) => wrap("s", &t.text),
        R::TextFixed(t) => wrap("code", &t.text),
        R::TextSpoiler(t) => wrap("tg-spoiler", &t.text),
        R::TextMarked(t) => wrap("mark", &t.text),
        R::TextSubscript(t) => wrap("sub", &t.text),
        R::TextSuperscript(t) => wrap("sup", &t.text),
        R::TextCustomEmoji(t) => format!(
            "<tg-emoji emoji-id=\"{}\">{}</tg-emoji>",
            t.document_id,
            escape_html(&t.alt)
        ),
        R::TextUrl(t) => format!(
            "<a href=\"{}\">{}</a>",
            escape_html_attr(&t.url),
            rich_text_to_html(&t.text)
        ),
        R::TextMentionName(t) => format!(
            "<a href=\"tg://user?id={}\">{}</a>",
            t.user_id,
            rich_text_to_html(&t.text)
        ),
        R::TextEmail(t) => format!(
            "<a href=\"mailto:{}\">{}</a>",
            escape_html_attr(&t.email),
            rich_text_to_html(&t.text)
        ),
        R::TextPhone(t) => format!(
            "<a href=\"tel:{}\">{}</a>",
            escape_html_attr(&t.phone),
            rich_text_to_html(&t.text)
        ),
        R::TextAnchor(t) => format!(
            "<a href=\"#{}\">{}</a>",
            escape_html_attr(&t.name),
            rich_text_to_html(&t.text)
        ),
        R::TextMath(t) => format!("<tg-math>{}</tg-math>", escape_html(&t.source)),
        R::TextButton(t) => rich_text_to_html(&t.text),
        R::TextImage(_) => String::new(),
        // Mention/hashtag/bot-command/cashtag/auto-*/date/diff/ton:
        // every remaining variant wraps a single RichText in `text`.
        other => {
            let inner = match other {
                R::TextMention(t) => Some(&t.text),
                R::TextHashtag(t) => Some(&t.text),
                R::TextBotCommand(t) => Some(&t.text),
                R::TextCashtag(t) => Some(&t.text),
                R::TextAutoUrl(t) => Some(&t.text),
                R::TextAutoEmail(t) => Some(&t.text),
                R::TextAutoPhone(t) => Some(&t.text),
                R::TextBankCard(t) => Some(&t.text),
                R::TextDate(t) => Some(&t.text),
                R::TextTonAddress(t) => Some(&t.text),
                _ => None,
            };
            inner.map(rich_text_to_html).unwrap_or_default()
        }
    }
}

fn rich_caption_to_html(caption: &tl::enums::PageCaption) -> String {
    let tl::enums::PageCaption::Caption(c) = caption;
    rich_text_to_html(&c.text)
}

fn rich_block_to_html(block: &TlPageBlock) -> String {
    use tl::enums::PageBlock as B;
    let para = |text: &TlRichText| format!("<p>{}</p>", rich_text_to_html(text));
    match block {
        B::Unsupported => String::new(),
        B::Divider => "<hr/>".to_string(),
        B::Paragraph(b) => para(&b.text),
        B::Title(b) => format!("<h1>{}</h1>", rich_text_to_html(&b.text)),
        B::Subtitle(b) => format!("<h2>{}</h2>", rich_text_to_html(&b.text)),
        B::Header(b) => format!("<h2>{}</h2>", rich_text_to_html(&b.text)),
        B::Subheader(b) => format!("<h3>{}</h3>", rich_text_to_html(&b.text)),
        B::Kicker(b) => para(&b.text),
        B::Footer(b) => para(&b.text),
        B::Heading1(b) => format!("<h1>{}</h1>", rich_text_to_html(&b.text)),
        B::Heading2(b) => format!("<h2>{}</h2>", rich_text_to_html(&b.text)),
        B::Heading3(b) => format!("<h3>{}</h3>", rich_text_to_html(&b.text)),
        B::Heading4(b) => format!("<h4>{}</h4>", rich_text_to_html(&b.text)),
        B::Heading5(b) => format!("<h5>{}</h5>", rich_text_to_html(&b.text)),
        B::Heading6(b) => format!("<h6>{}</h6>", rich_text_to_html(&b.text)),
        B::Thinking(b) => format!("<tg-thinking>{}</tg-thinking>", rich_text_to_html(&b.text)),
        B::Math(b) => format!("<tg-math-block>{}</tg-math-block>", escape_html(&b.source)),
        B::Preformatted(b) => format!("<pre>{}</pre>", rich_text_to_html(&b.text)),
        B::Blockquote(b) => {
            format!("<blockquote>{}</blockquote>", rich_text_to_html(&b.text))
        }
        B::Pullquote(b) => {
            format!("<blockquote>{}</blockquote>", rich_text_to_html(&b.text))
        }
        B::BlockquoteBlocks(b) => format!(
            "<blockquote>{}</blockquote>",
            b.blocks.iter().map(rich_block_to_html).collect::<Vec<_>>().join("\n")
        ),
        B::Details(b) => format!(
            "<details{}><summary>{}</summary>{}</details>",
            if b.open { " open" } else { "" },
            rich_text_to_html(&b.title),
            b.blocks.iter().map(rich_block_to_html).collect::<Vec<_>>().join("\n")
        ),
        B::List(b) => {
            let items: Vec<String> = b.items.iter().map(|item| match item {
                tl::enums::PageListItem::Text(t) => {
                    format!("<li>{}</li>", rich_text_to_html(&t.text))
                }
                tl::enums::PageListItem::Blocks(t) => format!(
                    "<li>{}</li>",
                    t.blocks.iter().map(rich_block_to_html).collect::<Vec<_>>().join("\n")
                ),
            }).collect();
            format!("<ul>{}</ul>", items.join(""))
        }
        B::OrderedList(b) => {
            let items: Vec<String> = b.items.iter().map(|item| match item {
                tl::enums::PageListOrderedItem::Text(t) => {
                    format!("<li>{}</li>", rich_text_to_html(&t.text))
                }
                tl::enums::PageListOrderedItem::Blocks(t) => format!(
                    "<li>{}</li>",
                    t.blocks.iter().map(rich_block_to_html).collect::<Vec<_>>().join("\n")
                ),
            }).collect();
            format!("<ol>{}</ol>", items.join(""))
        }
        B::Table(b) => {
            let rows: Vec<String> = b.rows.iter().map(|row| {
                let tl::enums::PageTableRow::Row(row) = row;
                let cells: Vec<String> = row.cells.iter().map(|cell| {
                    let tl::enums::PageTableCell::Cell(cell) = cell;
                    let tag = if cell.header { "th" } else { "td" };
                    let inner = cell.text.as_ref().map(rich_text_to_html).unwrap_or_default();
                    format!("<{tag}>{inner}</{tag}>")
                }).collect();
                format!("<tr>{}</tr>", cells.join(""))
            }).collect();
            format!("<table>{}</table>", rows.join(""))
        }
        B::ButtonRow(b) => {
            let buttons: Vec<String> = b.buttons.iter().map(|button| {
                let tl::enums::PageButton::Button(button) = button;
                rich_text_to_html(&button.text)
            }).collect();
            format!("<p>{}</p>", buttons.join(" | "))
        }
        B::Photo(b) => rich_caption_to_html(&b.caption),
        B::Video(b) => rich_caption_to_html(&b.caption),
        B::Audio(b) => rich_caption_to_html(&b.caption),
        B::Document(b) => rich_caption_to_html(&b.caption),
        B::Cover(b) => rich_block_to_html(&b.cover),
        B::Collage(b) => b.items.iter().map(rich_block_to_html).collect::<Vec<_>>().join("\n"),
        B::Slideshow(b) => b.items.iter().map(rich_block_to_html).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}
/// Native TL rich text node (`text*`).
pub type TlRichText = tl::enums::RichText;
/// Native TL input rich message (blocks / HTML / Markdown variants).
pub type TlInputRichMessage = tl::enums::InputRichMessage;
/// Native TL input peer for send/edit calls.
pub type TlInputPeer = tl::enums::InputPeer;
/// Native TL input user (bot identity for `bots.*` calls).
pub type TlInputUser = tl::enums::InputUser;

/// Global recursive block limit the original rich parser validates.
pub const RICH_MAX_BLOCKS: usize = 100;

/// `rtl` / `noautolink` flags of `inputRichMessage*`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RichOptions {
    #[serde(default)]
    pub rtl: bool,
    #[serde(default)]
    pub noautolink: bool,
}

/// One rich-media entry referenced from rich HTML as
/// `tg://photo?id=<id>` / `tg://video?id=<id>` / ... (`rich_media` /
/// `rich_files` in the original). The `id` is the string chosen by the
/// module, not a list index.
#[derive(Debug, Clone, PartialEq)]
pub enum RichFileKind {
    Photo(tl::enums::InputPhoto),
    Document(tl::enums::InputDocument),
}

#[derive(Debug, Clone, PartialEq)]
pub struct RichFile {
    pub id: String,
    pub kind: RichFileKind,
}

impl RichFile {
    pub fn photo(id: impl Into<String>, photo: tl::enums::InputPhoto) -> RichFile {
        RichFile {
            id: id.into(),
            kind: RichFileKind::Photo(photo),
        }
    }
    pub fn document(id: impl Into<String>, document: tl::enums::InputDocument) -> RichFile {
        RichFile {
            id: id.into(),
            kind: RichFileKind::Document(document),
        }
    }
    pub fn is_photo(&self) -> bool {
        matches!(self.kind, RichFileKind::Photo(_))
    }
    /// Telegram media id the PageBlock points at (`photo_id`/`document_id`).
    pub fn media_id(&self) -> i64 {
        match &self.kind {
            RichFileKind::Photo(tl::enums::InputPhoto::Photo(p)) => p.id,
            RichFileKind::Photo(_) => 0,
            RichFileKind::Document(tl::enums::InputDocument::Document(d)) => d.id,
            RichFileKind::Document(_) => 0,
        }
    }
    /// `inputRichFilePhoto` / `inputRichFileDocument` for the
    /// server-parsed HTML/Markdown variants.
    pub fn to_input_rich_file(&self) -> tl::enums::InputRichFile {
        match &self.kind {
            RichFileKind::Photo(photo) => {
                tl::enums::InputRichFile::Photo(tl::types::InputRichFilePhoto {
                    id: self.id.clone(),
                    photo: photo.clone(),
                })
            }
            RichFileKind::Document(document) => {
                tl::enums::InputRichFile::Document(tl::types::InputRichFileDocument {
                    id: self.id.clone(),
                    document: document.clone(),
                })
            }
        }
    }
}

/// Media kind of a rich reference / upload (`_infer_url_rich_media_type`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RichMediaKind {
    Photo,
    Video,
    Audio,
    Document,
}

impl RichMediaKind {
    pub fn parse(s: &str) -> Option<RichMediaKind> {
        match s.trim().to_ascii_lowercase().as_str() {
            "photo" => Some(RichMediaKind::Photo),
            "video" => Some(RichMediaKind::Video),
            "audio" => Some(RichMediaKind::Audio),
            "document" | "doc" | "file" => Some(RichMediaKind::Document),
            _ => None,
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            RichMediaKind::Photo => "photo",
            RichMediaKind::Video => "video",
            RichMediaKind::Audio => "audio",
            RichMediaKind::Document => "document",
        }
    }
    /// Infer from a URL/path extension, exactly like the original:
    /// image → photo, video/audio extensions → video/audio (uploaded as
    /// documents), everything else → document. An explicit kind wins;
    /// `"media"` means "infer".
    pub fn infer(source: &str, explicit: Option<RichMediaKind>) -> RichMediaKind {
        if let Some(kind) = explicit {
            return kind;
        }
        let clean = source
            .split(['?', '#'])
            .next()
            .unwrap_or(source)
            .to_ascii_lowercase();
        if [".jpg", ".jpeg", ".png", ".webp", ".gif"]
            .iter()
            .any(|ext| clean.ends_with(ext))
        {
            RichMediaKind::Photo
        } else if [".mp4", ".mov", ".m4v", ".webm", ".mkv"]
            .iter()
            .any(|ext| clean.ends_with(ext))
        {
            RichMediaKind::Video
        } else if [".mp3", ".ogg", ".oga", ".m4a", ".wav", ".flac"]
            .iter()
            .any(|ext| clean.ends_with(ext))
        {
            RichMediaKind::Audio
        } else {
            RichMediaKind::Document
        }
    }
}

// --- tiny HTML DOM (rich dialect only, no external parser crate) ---------

#[derive(Debug, Clone, PartialEq)]
enum RichChild {
    Text(String),
    Node(RichNode),
}

#[derive(Debug, Clone, PartialEq)]
struct RichNode {
    tag: String,
    attrs: Vec<(String, String)>,
    children: Vec<RichChild>,
}

impl RichNode {
    fn attr(&self, name: &str) -> Option<&str> {
        attr(&self.attrs, name)
    }
    fn has_attr(&self, name: &str) -> bool {
        self.attrs.iter().any(|(n, _)| n == name)
    }
    /// Boolean attribute value: bare/`""`/`true`/`1`/`yes`/`on` is true,
    /// `false`/`0`/`no`/`off` is false (so `open="false"` is NOT open).
    fn bool_attr(&self, name: &str) -> bool {
        match self.attr(name) {
            None => false,
            Some(v) => !matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "false" | "0" | "no" | "off"
            ),
        }
    }
    fn class_has(&self, class: &str) -> bool {
        self.attr("class")
            .map(|c| c.split_whitespace().any(|x| x == class))
            .unwrap_or(false)
    }
    fn text_content(&self) -> String {
        let mut out = String::new();
        for child in &self.children {
            match child {
                RichChild::Text(t) => out.push_str(t),
                RichChild::Node(n) => out.push_str(&n.text_content()),
            }
        }
        out
    }
    fn element_children(&self) -> Vec<&RichNode> {
        self.children
            .iter()
            .filter_map(|c| match c {
                RichChild::Node(n) => Some(n),
                RichChild::Text(_) => None,
            })
            .collect()
    }
}

const RICH_VOID_TAGS: &[&str] = &["br", "img", "hr", "input", "meta", "link", "wbr"];

fn parse_rich_html_dom(html: &str) -> Vec<RichChild> {
    // Stack of open elements; the bottom frame is the document root.
    let mut stack: Vec<RichNode> = vec![RichNode {
        tag: String::new(),
        attrs: Vec::new(),
        children: Vec::new(),
    }];
    let mut rest = html;
    while !rest.is_empty() {
        if let Some(stripped) = rest.strip_prefix("<!--") {
            rest = match stripped.find("-->") {
                Some(end) => &stripped[end + 3..],
                None => "",
            };
            continue;
        }
        if rest.starts_with('<') {
            let Some(tag_end) = rest.find('>') else {
                // Lone '<' with no close: literal text.
                stack
                    .last_mut()
                    .unwrap()
                    .children
                    .push(RichChild::Text(decode_html_entities(rest)));
                break;
            };
            let raw_tag = &rest[1..tag_end];
            rest = &rest[tag_end + 1..];
            let raw_tag = raw_tag.trim();
            if raw_tag.starts_with('!') || raw_tag.starts_with('?') {
                continue; // doctype / processing instruction
            }
            if let Some(close_name) = raw_tag.strip_prefix('/') {
                let name = close_name
                    .trim()
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                // Pop up to and including the matching open tag; a stray
                // close tag with no opener is ignored.
                if stack.iter().any(|n| n.tag == name) {
                    while stack.len() > 1 {
                        let node = stack.pop().unwrap();
                        let done = node.tag == name;
                        stack.last_mut().unwrap().children.push(RichChild::Node(node));
                        if done {
                            break;
                        }
                    }
                }
                continue;
            }
            let self_closing = raw_tag.ends_with('/');
            let raw_tag = raw_tag.trim_end_matches('/').trim_end();
            let name_end = raw_tag
                .find(|c: char| c.is_whitespace())
                .unwrap_or(raw_tag.len());
            let name = raw_tag[..name_end].to_ascii_lowercase();
            if name.is_empty() {
                continue;
            }
            let attrs = parse_tag_attrs(&raw_tag[name_end..]);
            let node = RichNode {
                tag: name.clone(),
                attrs,
                children: Vec::new(),
            };
            if self_closing || RICH_VOID_TAGS.contains(&name.as_str()) {
                stack.last_mut().unwrap().children.push(RichChild::Node(node));
            } else {
                stack.push(node);
            }
        } else {
            let end = rest.find('<').unwrap_or(rest.len());
            let text = decode_html_entities(&rest[..end]);
            if !text.is_empty() {
                stack.last_mut().unwrap().children.push(RichChild::Text(text));
            }
            rest = &rest[end..];
        }
    }
    while stack.len() > 1 {
        let node = stack.pop().unwrap();
        stack.last_mut().unwrap().children.push(RichChild::Node(node));
    }
    stack.pop().unwrap().children
}

// --- RichText (inline) conversion ------------------------------------------

struct RichCtx<'a> {
    files: &'a [RichFile],
    photos: Vec<tl::enums::InputPhoto>,
    documents: Vec<tl::enums::InputDocument>,
    block_count: usize,
}

impl<'a> RichCtx<'a> {
    fn new(files: &'a [RichFile]) -> RichCtx<'a> {
        RichCtx {
            files,
            photos: Vec::new(),
            documents: Vec::new(),
            block_count: 0,
        }
    }
    fn file(&self, id: &str) -> Option<&RichFile> {
        self.files.iter().find(|f| f.id == id)
    }
    fn register_file(&mut self, file: &RichFile) {
        match &file.kind {
            RichFileKind::Photo(photo) => {
                if !self.photos.contains(photo) {
                    self.photos.push(photo.clone());
                }
            }
            RichFileKind::Document(document) => {
                if !self.documents.contains(document) {
                    self.documents.push(document.clone());
                }
            }
        }
    }
    fn count_block(&mut self) -> InlineResult<()> {
        self.block_count += 1;
        if self.block_count > RICH_MAX_BLOCKS {
            return invalid(format!(
                "rich message exceeds the {RICH_MAX_BLOCKS}-block limit"
            ));
        }
        Ok(())
    }
}

fn rich_plain(text: impl Into<String>) -> TlRichText {
    let text = text.into();
    if text.is_empty() {
        tl::enums::RichText::TextEmpty
    } else {
        tl::enums::RichText::TextPlain(tl::types::TextPlain { text })
    }
}

/// Join inline nodes: empty → `textEmpty`, one → itself, many →
/// `textConcat` with adjacent plains merged.
fn rich_concat(parts: Vec<TlRichText>) -> TlRichText {
    let mut merged: Vec<TlRichText> = Vec::new();
    for part in parts {
        match part {
            tl::enums::RichText::TextEmpty => {}
            tl::enums::RichText::TextPlain(p) => {
                if p.text.is_empty() {
                    continue;
                }
                if let Some(tl::enums::RichText::TextPlain(prev)) = merged.last_mut() {
                    prev.text.push_str(&p.text);
                } else {
                    merged.push(tl::enums::RichText::TextPlain(p));
                }
            }
            tl::enums::RichText::TextConcat(c) => {
                for inner in c.texts {
                    // one level of flattening is enough: concat children
                    // produced here are never themselves concat-wrapped
                    // more than once
                    match inner {
                        tl::enums::RichText::TextPlain(p) => {
                            if let Some(tl::enums::RichText::TextPlain(prev)) = merged.last_mut()
                            {
                                prev.text.push_str(&p.text);
                                continue;
                            }
                            merged.push(tl::enums::RichText::TextPlain(p));
                        }
                        other => merged.push(other),
                    }
                }
            }
            other => merged.push(other),
        }
    }
    match merged.len() {
        0 => tl::enums::RichText::TextEmpty,
        1 => merged.pop().unwrap(),
        _ => tl::enums::RichText::TextConcat(tl::types::TextConcat { texts: merged }),
    }
}

fn rich_text_is_empty(text: &TlRichText) -> bool {
    match text {
        tl::enums::RichText::TextEmpty => true,
        tl::enums::RichText::TextPlain(p) => p.text.trim().is_empty(),
        tl::enums::RichText::TextConcat(c) => c.texts.iter().all(rich_text_is_empty),
        _ => false,
    }
}

/// Trim plain-text edges of an inline run (block boundaries).
fn rich_trim(text: TlRichText) -> TlRichText {
    match text {
        tl::enums::RichText::TextPlain(p) => rich_plain(p.text.trim().to_string()),
        tl::enums::RichText::TextConcat(c) => {
            let mut texts = c.texts;
            if let Some(tl::enums::RichText::TextPlain(first)) = texts.first_mut() {
                first.text = first.text.trim_start().to_string();
            }
            if let Some(tl::enums::RichText::TextPlain(last)) = texts.last_mut() {
                last.text = last.text.trim_end().to_string();
            }
            rich_concat(texts)
        }
        other => other,
    }
}

/// `ButtonStyle` → `richButtonStyle` flags (primary/danger/success/link).
pub fn rich_button_style(style: Option<ButtonStyle>) -> Option<tl::enums::RichButtonStyle> {
    let style = style?;
    Some(tl::enums::RichButtonStyle::Style(
        tl::types::RichButtonStyle {
            bg_primary: style == ButtonStyle::Primary,
            bg_danger: style == ButtonStyle::Danger,
            bg_success: style == ButtonStyle::Success,
            link: style == ButtonStyle::Link,
        },
    ))
}

/// `RichButtonKind` → TL `InlineButtonType` (page buttons, inline
/// `textButton`, reply-markup buttons all share it).
pub fn inline_button_type(kind: &RichButtonKind) -> tl::enums::InlineButtonType {
    use tl::enums::InlineButtonType as T;
    match kind {
        RichButtonKind::Callback {
            data,
            requires_password,
        } => T::Callback(tl::types::InlineButtonTypeCallback {
            requires_password: *requires_password,
            data: data.as_bytes().to_vec(),
        }),
        RichButtonKind::Url { url } => T::Url(tl::types::InlineButtonTypeUrl { url: url.clone() }),
        RichButtonKind::WebApp { url } => {
            T::WebView(tl::types::InlineButtonTypeWebView { url: url.clone() })
        }
        RichButtonKind::SwitchInline { query } => {
            T::SwitchInline(tl::types::InlineButtonTypeSwitchInline {
                same_peer: false,
                query: query.clone(),
                peer_types: None,
            })
        }
        RichButtonKind::SwitchCurrent { query } => {
            T::SwitchInline(tl::types::InlineButtonTypeSwitchInline {
                same_peer: true,
                query: query.clone(),
                peer_types: None,
            })
        }
        RichButtonKind::CopyText { text } => {
            T::Copy(tl::types::InlineButtonTypeCopy {
                copy_text: text.clone(),
            })
        }
        RichButtonKind::Disabled => T::Disabled,
        RichButtonKind::Game => T::Game,
    }
}

impl RichButton {
    /// Native `pageButton` for `pageBlockButtonRow`.
    pub fn to_page_button(&self) -> InlineResult<tl::enums::PageButton> {
        self.validate()?;
        Ok(tl::enums::PageButton::Button(tl::types::PageButton {
            text: rich_plain(self.text.clone()),
            r#type: inline_button_type(&self.kind),
            style: rich_button_style(self.style),
        }))
    }
}

impl RichButtonRow {
    /// Native `pageBlockButtonRow` with the row alignment flags.
    pub fn to_page_block(&self) -> InlineResult<TlPageBlock> {
        self.validate()?;
        let mut buttons = Vec::with_capacity(self.buttons.len());
        for button in &self.buttons {
            buttons.push(button.to_page_button()?);
        }
        Ok(tl::enums::PageBlock::ButtonRow(
            tl::types::PageBlockButtonRow {
                align_left: self.align == RichAlign::Left,
                align_center: self.align == RichAlign::Center,
                align_right: self.align == RichAlign::Right,
                buttons,
            },
        ))
    }
}

impl InlineButton {
    /// Native reply-markup button; `None` for request-contact/location,
    /// which have no inline-button TL type.
    pub fn to_keyboard_inline_button(&self) -> Option<tl::enums::KeyboardInlineButton> {
        let kind = match &self.kind {
            ButtonKind::RequestContact | ButtonKind::RequestLocation => return None,
            _ => self.to_rich().kind,
        };
        let style = match self.style {
            Some(ButtonStyle::Primary) | Some(ButtonStyle::Danger) | Some(ButtonStyle::Success) => {
                Some(tl::enums::KeyboardButtonStyle::Style(
                    tl::types::KeyboardButtonStyle {
                        bg_primary: self.style == Some(ButtonStyle::Primary),
                        bg_danger: self.style == Some(ButtonStyle::Danger),
                        bg_success: self.style == Some(ButtonStyle::Success),
                        icon: self.emoji_id.as_deref().and_then(|id| id.parse::<i64>().ok()),
                    },
                ))
            }
            // Link style is rich-only; a premium-emoji icon still fits.
            _ => self
                .emoji_id
                .as_deref()
                .and_then(|id| id.parse::<i64>().ok())
                .map(|icon| {
                    tl::enums::KeyboardButtonStyle::Style(tl::types::KeyboardButtonStyle {
                        bg_primary: false,
                        bg_danger: false,
                        bg_success: false,
                        icon: Some(icon),
                    })
                }),
        };
        Some(tl::enums::KeyboardInlineButton::Button(
            tl::types::KeyboardInlineButton {
                style,
                text: self.text.clone(),
                r#type: inline_button_type(&kind),
            },
        ))
    }
}

impl InlineKeyboard {
    /// Native `replyInlineMarkup` for MTProto send/edit calls.
    pub fn to_reply_markup(&self) -> Option<tl::enums::ReplyMarkup> {
        let rows: Vec<tl::enums::KeyboardInlineButtonRow> = self
            .rows
            .iter()
            .map(|row| {
                tl::enums::KeyboardInlineButtonRow::Row(tl::types::KeyboardInlineButtonRow {
                    buttons: row
                        .iter()
                        .filter_map(InlineButton::to_keyboard_inline_button)
                        .collect(),
                })
            })
            .filter(|row| match row {
                tl::enums::KeyboardInlineButtonRow::Row(r) => !r.buttons.is_empty(),
            })
            .collect();
        if rows.is_empty() {
            return None;
        }
        Some(tl::enums::ReplyMarkup::ReplyInlineMarkup(
            tl::types::ReplyInlineMarkup {
                force_reply: false,
                rows,
            },
        ))
    }
}

/// Page button straight from a `<tg-button>` DOM node: keeps rich inline
/// text inside the label and supports `data-base64` callback payloads
/// that are not valid UTF-8 (rich-HTML compatibility detail).
fn page_button_from_node(node: &RichNode, ctx: &mut RichCtx) -> InlineResult<tl::enums::PageButton> {
    let text = rich_trim(rich_text_from_children(&node.children, ctx)?);
    if rich_text_is_empty(&text) {
        return invalid("rich button text must be a non-empty string");
    }
    let style = rich_button_style(node.attr("style").and_then(ButtonStyle::parse));
    let button_type = node.attr("type").unwrap_or("callback_data");
    let kind = match button_type {
        "callback_data" | "callback" => {
            let data = if let Some(b64) = node.attr("data-base64") {
                b64url_decode(b64)
                    .ok_or_else(|| InlineError::Invalid("rich button data-base64 is invalid".into()))?
            } else {
                node.attr("data").unwrap_or("").as_bytes().to_vec()
            };
            if data.is_empty() || data.len() > 64 {
                return invalid("rich callback token must be 1..64 UTF-8 bytes");
            }
            tl::enums::InlineButtonType::Callback(tl::types::InlineButtonTypeCallback {
                requires_password: node
                    .attr("requires-password")
                    .map(|v| v != "false")
                    .unwrap_or(false),
                data,
            })
        }
        "url" | "web_app" => {
            let url = node.attr("url").unwrap_or("");
            if !(url.starts_with("https://")
                || url.starts_with("http://")
                || url.starts_with("tg://"))
            {
                return invalid("rich page-button URL must use http(s):// or tg://");
            }
            if button_type == "url" {
                tl::enums::InlineButtonType::Url(tl::types::InlineButtonTypeUrl {
                    url: url.to_string(),
                })
            } else {
                tl::enums::InlineButtonType::WebView(tl::types::InlineButtonTypeWebView {
                    url: url.to_string(),
                })
            }
        }
        "switch_inline_query" | "switch_inline_query_current_chat" => {
            tl::enums::InlineButtonType::SwitchInline(tl::types::InlineButtonTypeSwitchInline {
                same_peer: button_type == "switch_inline_query_current_chat",
                query: node.attr("query").unwrap_or("").to_string(),
                peer_types: None,
            })
        }
        "copy_text" => tl::enums::InlineButtonType::Copy(tl::types::InlineButtonTypeCopy {
            copy_text: node.attr("text").unwrap_or("").to_string(),
        }),
        "disabled" => tl::enums::InlineButtonType::Disabled,
        "game" => tl::enums::InlineButtonType::Game,
        other => return invalid(format!("unknown rich button type {other:?}")),
    };
    Ok(tl::enums::PageButton::Button(tl::types::PageButton {
        text,
        r#type: kind,
        style,
    }))
}

fn rich_text_from_children(children: &[RichChild], ctx: &mut RichCtx) -> InlineResult<TlRichText> {
    let mut parts = Vec::new();
    for child in children {
        match child {
            RichChild::Text(t) => parts.push(rich_plain(t.clone())),
            RichChild::Node(node) => parts.push(rich_text_from_node(node, ctx)?),
        }
    }
    Ok(rich_concat(parts))
}

fn rich_wrap(
    node: &RichNode,
    ctx: &mut RichCtx,
    make: impl Fn(TlRichText) -> TlRichText,
) -> InlineResult<TlRichText> {
    Ok(make(rich_text_from_children(&node.children, ctx)?))
}

/// `tg://<kind>?id=<id>` rich-media reference, if the URL is one.
fn parse_rich_media_ref(url: &str) -> Option<(String, String)> {
    let rest = url.strip_prefix("tg://")?;
    let (kind, query) = rest.split_once('?')?;
    if !matches!(kind, "photo" | "video" | "audio" | "document" | "media") {
        return None;
    }
    let id = query
        .split('&')
        .find_map(|pair| pair.strip_prefix("id="))?
        .to_string();
    Some((kind.to_string(), id))
}

fn rich_text_from_node(node: &RichNode, ctx: &mut RichCtx) -> InlineResult<TlRichText> {
    use tl::enums::RichText as R;
    match node.tag.as_str() {
        "br" => Ok(rich_plain("\n")),
        "wbr" => Ok(R::TextEmpty),
        "b" | "strong" => rich_wrap(node, ctx, |t| R::TextBold(Box::new(tl::types::TextBold { text: t }))),
        "i" | "em" => rich_wrap(node, ctx, |t| {
            R::TextItalic(Box::new(tl::types::TextItalic { text: t }))
        }),
        "u" | "ins" => rich_wrap(node, ctx, |t| {
            R::TextUnderline(Box::new(tl::types::TextUnderline { text: t }))
        }),
        "s" | "del" | "strike" => rich_wrap(node, ctx, |t| {
            R::TextStrike(Box::new(tl::types::TextStrike { text: t }))
        }),
        "code" | "kbd" | "samp" => rich_wrap(node, ctx, |t| {
            R::TextFixed(Box::new(tl::types::TextFixed { text: t }))
        }),
        "tg-spoiler" | "spoiler" => rich_wrap(node, ctx, |t| {
            R::TextSpoiler(Box::new(tl::types::TextSpoiler { text: t }))
        }),
        "mark" => rich_wrap(node, ctx, |t| {
            R::TextMarked(Box::new(tl::types::TextMarked { text: t }))
        }),
        "sub" => rich_wrap(node, ctx, |t| {
            R::TextSubscript(Box::new(tl::types::TextSubscript { text: t }))
        }),
        "sup" => rich_wrap(node, ctx, |t| {
            R::TextSuperscript(Box::new(tl::types::TextSuperscript { text: t }))
        }),
        "tg-math" | "math" => Ok(R::TextMath(tl::types::TextMath {
            source: node.text_content().trim().to_string(),
        })),
        // `<tg-emoji emoji-id="ID">alt</tg-emoji>` and the plain-HTML
        // spelling `<emoji document_id="ID">alt</emoji>`. A missing or
        // non-numeric id degrades to the alt text instead of failing
        // the whole rich message (downgrade chain of the original).
        "tg-emoji" | "emoji" => {
            let document_id = node
                .attr("emoji-id")
                .or_else(|| node.attr("document_id"))
                .or_else(|| node.attr("document-id"))
                .or_else(|| node.attr("id"))
                .and_then(|id| id.trim().parse::<i64>().ok());
            match document_id {
                Some(document_id) => Ok(R::TextCustomEmoji(tl::types::TextCustomEmoji {
                    document_id,
                    alt: node.text_content(),
                })),
                None => Ok(rich_plain(node.text_content())),
            }
        }
        // MCUB-only aliases: a disabled inline button with the pill style,
        // exactly what the original richparser emits (test_inline keeps
        // `InlineButtonTypeDisabled` in the rich dict for `<tg-pill>`).
        "tg-pill" | "tg-badge" => Ok(R::TextButton(Box::new(tl::types::TextButton {
            text: rich_trim(rich_text_from_children(&node.children, ctx)?),
            r#type: tl::enums::InlineButtonType::Disabled,
            style: rich_button_style(node.attr("style").and_then(ButtonStyle::parse)),
        }))),
        "tg-button" => {
            let button = page_button_from_node(node, ctx)?;
            match button {
                tl::enums::PageButton::Button(b) => {
                    Ok(R::TextButton(Box::new(tl::types::TextButton {
                        text: b.text,
                        r#type: b.r#type,
                        style: b.style,
                    })))
                }
            }
        }
        "a" => {
            let href = node.attr("href").unwrap_or("");
            let inner = rich_text_from_children(&node.children, ctx)?;
            if let Some(rest) = href.strip_prefix("tg://emoji?id=") {
                // Non-numeric id degrades to the alt/inner text, like tg-emoji.
                return Ok(
                    match rest.split('&').next().unwrap_or("").trim().parse::<i64>() {
                        Ok(document_id) => R::TextCustomEmoji(tl::types::TextCustomEmoji {
                            document_id,
                            alt: node.text_content(),
                        }),
                        Err(_) => inner,
                    },
                );
            }
            if let Some(rest) = href.strip_prefix("tg://user?id=") {
                let user_id: i64 = rest
                    .split('&')
                    .next()
                    .unwrap_or("")
                    .parse()
                    .map_err(|_| InlineError::Invalid("tg://user id must be numeric".into()))?;
                return Ok(R::TextMentionName(Box::new(tl::types::TextMentionName {
                    text: inner,
                    user_id,
                })));
            }
            if let Some(data) = href.strip_prefix(BTN_URL_PREFIX) {
                // inline-temp article convention: tg://btn/<callback data>
                return Ok(R::TextButton(Box::new(tl::types::TextButton {
                    text: inner,
                    r#type: tl::enums::InlineButtonType::Callback(
                        tl::types::InlineButtonTypeCallback {
                            requires_password: false,
                            data: data.as_bytes().to_vec(),
                        },
                    ),
                    style: None,
                })));
            }
            if let Some(email) = href.strip_prefix("mailto:") {
                return Ok(R::TextEmail(Box::new(tl::types::TextEmail {
                    text: inner,
                    email: email.to_string(),
                })));
            }
            if let Some(phone) = href.strip_prefix("tel:") {
                return Ok(R::TextPhone(Box::new(tl::types::TextPhone {
                    text: inner,
                    phone: phone.to_string(),
                })));
            }
            if let Some(anchor) = href.strip_prefix('#') {
                if !anchor.is_empty() {
                    return Ok(R::TextAnchor(Box::new(tl::types::TextAnchor {
                        text: inner,
                        name: anchor.to_string(),
                    })));
                }
            }
            if href.starts_with("https://")
                || href.starts_with("http://")
                || href.starts_with("tg://")
            {
                // Rich-media anchors keep their tg:// URL inline; a sole
                // media anchor in a paragraph becomes a media block in
                // the block pass.
                return Ok(R::TextUrl(Box::new(tl::types::TextUrl {
                    text: inner,
                    url: href.to_string(),
                    webpage_id: 0,
                })));
            }
            if href.is_empty() {
                return Ok(inner);
            }
            invalid(format!("unsupported rich link scheme in {href:?}"))
        }
        "img" => {
            // Inline image inside a paragraph: document-backed textImage
            // when the referenced file is known, alt text otherwise.
            if let Some((_, id)) = node.attr("src").and_then(parse_rich_media_ref) {
                if let Some(file) = ctx.file(&id).cloned() {
                    if file.is_photo() {
                        // textImage points at a document; a photo inline
                        // in a paragraph degrades to its alt text (a sole
                        // img becomes a PageBlockPhoto in the block pass).
                        return Ok(rich_plain(node.attr("alt").unwrap_or("").to_string()));
                    }
                    ctx.register_file(&file);
                    return Ok(R::TextImage(tl::types::TextImage {
                        document_id: file.media_id(),
                        w: node.attr("width").and_then(|v| v.parse().ok()).unwrap_or(0),
                        h: node.attr("height").and_then(|v| v.parse().ok()).unwrap_or(0),
                    }));
                }
            }
            Ok(rich_plain(node.attr("alt").unwrap_or("").to_string()))
        }
        // Transparent inline containers and anything unknown: keep the
        // inner rich text rather than dropping content.
        _ => rich_text_from_children(&node.children, ctx),
    }
}

// --- PageBlock (block) conversion ------------------------------------------

fn rich_caption(text: TlRichText) -> tl::enums::PageCaption {
    tl::enums::PageCaption::Caption(tl::types::PageCaption {
        text,
        credit: tl::enums::RichText::TextEmpty,
    })
}

/// Media block for a `tg://<kind>?id=<id>` reference. The referenced
/// file must be supplied in `files` (uploaded by the same account that
/// answers/sends, like the original warns) and its photo/document kind
/// must match the reference (`_validate_rich_files_refs`).
fn media_block(
    kind: &str,
    id: &str,
    caption: TlRichText,
    node: Option<&RichNode>,
    ctx: &mut RichCtx,
) -> InlineResult<TlPageBlock> {
    let file = ctx.file(id).cloned().ok_or_else(|| {
        InlineError::Invalid(format!(
            "rich media id {id:?} is referenced as {kind} but no rich file was supplied; \
             upload it first (upload_rich_file) and pass it in files"
        ))
    })?;
    let resolved = if file.is_photo() { "photo" } else { "document" };
    match kind {
        "photo" if !file.is_photo() => {
            return invalid(format!(
                "rich_media id {id:?} is referenced as photo but resolved as document"
            ));
        }
        "video" | "audio" | "document" if file.is_photo() => {
            return invalid(format!(
                "rich_media id {id:?} is referenced as {kind} but resolved as photo"
            ));
        }
        _ => {}
    }
    ctx.register_file(&file);
    ctx.count_block()?;
    let media_id = file.media_id();
    let caption = rich_caption(caption);
    let spoiler = node.map(|n| n.has_attr("spoiler") || n.class_has("spoiler")).unwrap_or(false);
    Ok(match kind {
        "photo" => tl::enums::PageBlock::Photo(tl::types::PageBlockPhoto {
            spoiler,
            photo_id: media_id,
            caption,
            url: None,
            webpage_id: None,
        }),
        "video" => tl::enums::PageBlock::Video(tl::types::PageBlockVideo {
            autoplay: node.map(|n| n.has_attr("autoplay")).unwrap_or(false),
            r#loop: node.map(|n| n.has_attr("loop")).unwrap_or(false),
            spoiler,
            video_id: media_id,
            caption,
        }),
        "audio" => tl::enums::PageBlock::Audio(tl::types::PageBlockAudio {
            audio_id: media_id,
            caption,
        }),
        // "document", and "media" resolved by the actual file kind
        _ if resolved == "photo" => tl::enums::PageBlock::Photo(tl::types::PageBlockPhoto {
            spoiler,
            photo_id: media_id,
            caption,
            url: None,
            webpage_id: None,
        }),
        _ => tl::enums::PageBlock::Document(tl::types::PageBlockDocument {
            document_id: media_id,
            caption,
        }),
    })
}

fn is_block_tag(tag: &str) -> bool {
    matches!(
        tag,
        "p" | "div"
            | "section"
            | "article"
            | "main"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "footer"
            | "blockquote"
            | "aside"
            | "cite"
            | "pre"
            | "ul"
            | "ol"
            | "table"
            | "hr"
            | "details"
            | "figure"
            | "img"
            | "video"
            | "audio"
            | "tg-button-row"
            | "tg-math-block"
            | "tg-thinking"
    )
}

fn blocks_from_children(children: &[RichChild], ctx: &mut RichCtx) -> InlineResult<Vec<TlPageBlock>> {
    let mut blocks: Vec<TlPageBlock> = Vec::new();
    let mut inline: Vec<RichChild> = Vec::new();

    fn flush(
        inline: &mut Vec<RichChild>,
        blocks: &mut Vec<TlPageBlock>,
        ctx: &mut RichCtx,
    ) -> InlineResult<()> {
        if inline.is_empty() {
            return Ok(());
        }
        let taken = std::mem::take(inline);
        // A paragraph consisting of a single rich-media anchor/img is a
        // media block, not a text link (`<a href="tg://video?id=clip">`).
        let elements: Vec<&RichNode> = taken
            .iter()
            .filter_map(|c| match c {
                RichChild::Node(n) => Some(n),
                RichChild::Text(t) if t.trim().is_empty() => None,
                RichChild::Text(_) => None,
            })
            .collect();
        let has_text = taken.iter().any(|c| matches!(c, RichChild::Text(t) if !t.trim().is_empty()));
        if !has_text && elements.len() == 1 && elements[0].tag == "tg-button" {
            blocks.extend(blocks_from_node(elements[0], ctx)?);
            return Ok(());
        }
        if !has_text && elements.len() == 1 {
            let node = elements[0];
            let reference = match node.tag.as_str() {
                "a" => node.attr("href").and_then(parse_rich_media_ref),
                "img" | "video" | "audio" => node.attr("src").and_then(parse_rich_media_ref),
                _ => None,
            };
            if let Some((kind, id)) = reference {
                let caption = if node.tag == "a" {
                    rich_trim(rich_text_from_children(&node.children, ctx)?)
                } else {
                    rich_plain(node.attr("alt").unwrap_or("").to_string())
                };
                blocks.push(media_block(&kind, &id, caption, Some(node), ctx)?);
                return Ok(());
            }
        }
        let text = rich_trim(rich_text_from_children(&taken, ctx)?);
        if !rich_text_is_empty(&text) {
            ctx.count_block()?;
            blocks.push(tl::enums::PageBlock::Paragraph(
                tl::types::PageBlockParagraph { text },
            ));
        }
        Ok(())
    }

    for child in children {
        match child {
            RichChild::Node(node) if is_block_tag(&node.tag) => {
                flush(&mut inline, &mut blocks, ctx)?;
                blocks.extend(blocks_from_node(node, ctx)?);
            }
            other => inline.push(other.clone()),
        }
    }
    flush(&mut inline, &mut blocks, ctx)?;
    Ok(blocks)
}

fn heading_block(level: u8, text: TlRichText) -> TlPageBlock {
    use tl::enums::PageBlock as B;
    match level {
        1 => B::Heading1(tl::types::PageBlockHeading1 { text }),
        2 => B::Heading2(tl::types::PageBlockHeading2 { text }),
        3 => B::Heading3(tl::types::PageBlockHeading3 { text }),
        4 => B::Heading4(tl::types::PageBlockHeading4 { text }),
        5 => B::Heading5(tl::types::PageBlockHeading5 { text }),
        _ => B::Heading6(tl::types::PageBlockHeading6 { text }),
    }
}

fn list_item_parts(node: &RichNode) -> (bool, bool, Vec<RichChild>) {
    // <li><input type="checkbox" checked> text</li> checklist form, plus
    // the data-checkbox/data-checked attribute spelling.
    let mut checkbox = node.has_attr("data-checkbox") || node.class_has("checkbox");
    let mut checked = node.has_attr("data-checked") || node.class_has("checked");
    let mut children = Vec::new();
    for child in &node.children {
        if let RichChild::Node(inner) = child {
            if inner.tag == "input"
                && inner.attr("type").map(|t| t.eq_ignore_ascii_case("checkbox")) == Some(true)
            {
                checkbox = true;
                checked = inner.has_attr("checked");
                continue;
            }
        }
        children.push(child.clone());
    }
    (checkbox, checked, children)
}

fn blocks_from_node(node: &RichNode, ctx: &mut RichCtx) -> InlineResult<Vec<TlPageBlock>> {
    use tl::enums::PageBlock as B;
    let inline_text = |ctx: &mut RichCtx| -> InlineResult<TlRichText> {
        Ok(rich_trim(rich_text_from_children(&node.children, ctx)?))
    };
    match node.tag.as_str() {
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            ctx.count_block()?;
            let level = node.tag[1..].parse::<u8>().unwrap_or(1);
            Ok(vec![heading_block(level, inline_text(ctx)?)])
        }
        "header" => {
            ctx.count_block()?;
            Ok(vec![B::Header(tl::types::PageBlockHeader {
                text: inline_text(ctx)?,
            })])
        }
        "footer" => {
            ctx.count_block()?;
            Ok(vec![B::Footer(tl::types::PageBlockFooter {
                text: inline_text(ctx)?,
            })])
        }
        "p" => blocks_from_children(&node.children, ctx),
        "div" | "section" | "article" | "main" => blocks_from_children(&node.children, ctx),
        "hr" => {
            ctx.count_block()?;
            Ok(vec![B::Divider])
        }
        "tg-math-block" => {
            ctx.count_block()?;
            Ok(vec![B::Math(tl::types::PageBlockMath {
                source: node.text_content().trim().to_string(),
            })])
        }
        "tg-thinking" => {
            // Draft-only block; validate_page_blocks(for_inline) rejects
            // it for inline results like the original.
            ctx.count_block()?;
            Ok(vec![B::Thinking(tl::types::PageBlockThinking {
                text: inline_text(ctx)?,
            })])
        }
        "pre" => {
            ctx.count_block()?;
            let language = node
                .attr("language")
                .or_else(|| node.attr("data-language"))
                .map(str::to_string)
                .or_else(|| {
                    node.attr("class").and_then(|class| {
                        class
                            .split_whitespace()
                            .find_map(|c| c.strip_prefix("language-"))
                            .map(str::to_string)
                    })
                })
                .or_else(|| {
                    node.element_children()
                        .iter()
                        .find(|c| c.tag == "code")
                        .and_then(|code| code.attr("class"))
                        .and_then(|class| {
                            class
                                .split_whitespace()
                                .find_map(|c| c.strip_prefix("language-"))
                                .map(str::to_string)
                        })
                })
                .unwrap_or_default();
            // Preformatted text is verbatim: no inline markup inside.
            let text = node.text_content();
            let text = text.strip_suffix('\n').unwrap_or(&text).to_string();
            Ok(vec![B::Preformatted(tl::types::PageBlockPreformatted {
                text: rich_plain(text),
                language,
            })])
        }
        "blockquote" => {
            ctx.count_block()?;
            // Docs: bare `<blockquote expandable>` is EXPANDED (the user
            // may collapse it); only `expandable="false"` (or an explicit
            // `collapsed`) starts collapsed. Do not invert the bare form
            // — original modules write exactly that.
            let collapsed = node.bool_attr("collapsed")
                || node
                    .attr("expandable")
                    .map(|v| {
                        matches!(
                            v.trim().to_ascii_lowercase().as_str(),
                            "false" | "0" | "no" | "off"
                        )
                    })
                    .unwrap_or(false);
            let mut caption = tl::enums::RichText::TextEmpty;
            let mut body: Vec<RichChild> = Vec::new();
            for child in &node.children {
                if let RichChild::Node(inner) = child {
                    if inner.tag == "cite" || inner.tag == "footer" {
                        caption = rich_trim(rich_text_from_children(&inner.children, ctx)?);
                        continue;
                    }
                }
                body.push(child.clone());
            }
            if node.class_has("pullquote") {
                let text = rich_trim(rich_text_from_children(&body, ctx)?);
                return Ok(vec![B::Pullquote(tl::types::PageBlockPullquote {
                    text,
                    caption,
                })]);
            }
            let has_blocks = body
                .iter()
                .any(|c| matches!(c, RichChild::Node(n) if is_block_tag(&n.tag)));
            if has_blocks {
                let blocks = blocks_from_children(&body, ctx)?;
                Ok(vec![B::BlockquoteBlocks(
                    tl::types::PageBlockBlockquoteBlocks { blocks, caption },
                )])
            } else {
                let text = rich_trim(rich_text_from_children(&body, ctx)?);
                Ok(vec![B::Blockquote(tl::types::PageBlockBlockquote {
                    collapsed,
                    text,
                    caption,
                })])
            }
        }
        "aside" => {
            // `<aside>text<cite>source</cite></aside>` is a pullquote with
            // a caption (updates/security cards of the original); it must
            // stay its own block, not merge into a neighbouring paragraph,
            // and the cite becomes the caption, not body text.
            ctx.count_block()?;
            let mut caption = tl::enums::RichText::TextEmpty;
            let mut body: Vec<RichChild> = Vec::new();
            for child in &node.children {
                if let RichChild::Node(inner) = child {
                    if inner.tag == "cite" || inner.tag == "footer" {
                        caption = rich_trim(rich_text_from_children(&inner.children, ctx)?);
                        continue;
                    }
                }
                body.push(child.clone());
            }
            let has_blocks = body
                .iter()
                .any(|c| matches!(c, RichChild::Node(n) if is_block_tag(&n.tag)));
            if has_blocks {
                let blocks = blocks_from_children(&body, ctx)?;
                Ok(vec![B::BlockquoteBlocks(
                    tl::types::PageBlockBlockquoteBlocks { blocks, caption },
                )])
            } else {
                let text = rich_trim(rich_text_from_children(&body, ctx)?);
                Ok(vec![B::Pullquote(tl::types::PageBlockPullquote {
                    text,
                    caption,
                })])
            }
        }
        "cite" => {
            // Standalone cite (outside aside/blockquote): a footer block.
            ctx.count_block()?;
            Ok(vec![B::Footer(tl::types::PageBlockFooter {
                text: inline_text(ctx)?,
            })])
        }
        "ul" | "ol" => {
            ctx.count_block()?;
            let ordered = node.tag == "ol";
            let mut text_items = Vec::new();
            let mut ordered_items = Vec::new();
            for item in node.element_children().into_iter().filter(|n| n.tag == "li") {
                let (checkbox, checked, children) = list_item_parts(item);
                let has_blocks = children
                    .iter()
                    .any(|c| matches!(c, RichChild::Node(n) if is_block_tag(&n.tag)));
                if ordered {
                    let value = item.attr("value").and_then(|v| v.parse::<i32>().ok());
                    if has_blocks {
                        ordered_items.push(tl::enums::PageListOrderedItem::Blocks(
                            tl::types::PageListOrderedItemBlocks {
                                checkbox,
                                checked,
                                num: None,
                                blocks: blocks_from_children(&children, ctx)?,
                                value,
                                r#type: None,
                            },
                        ));
                    } else {
                        ordered_items.push(tl::enums::PageListOrderedItem::Text(
                            tl::types::PageListOrderedItemText {
                                checkbox,
                                checked,
                                num: None,
                                text: rich_trim(rich_text_from_children(&children, ctx)?),
                                value,
                                r#type: None,
                            },
                        ));
                    }
                } else if has_blocks {
                    text_items.push(tl::enums::PageListItem::Blocks(
                        tl::types::PageListItemBlocks {
                            checkbox,
                            checked,
                            blocks: blocks_from_children(&children, ctx)?,
                        },
                    ));
                } else {
                    text_items.push(tl::enums::PageListItem::Text(
                        tl::types::PageListItemText {
                            checkbox,
                            checked,
                            text: rich_trim(rich_text_from_children(&children, ctx)?),
                        },
                    ));
                }
            }
            if ordered {
                Ok(vec![B::OrderedList(tl::types::PageBlockOrderedList {
                    reversed: node.has_attr("reversed"),
                    items: ordered_items,
                    start: node.attr("start").and_then(|v| v.parse::<i32>().ok()),
                    r#type: node.attr("type").map(str::to_string),
                })])
            } else {
                Ok(vec![B::List(tl::types::PageBlockList { items: text_items })])
            }
        }
        "table" => {
            ctx.count_block()?;
            let mut title = tl::enums::RichText::TextEmpty;
            let mut rows = Vec::new();
            fn collect_rows<'n>(node: &'n RichNode, out: &mut Vec<&'n RichNode>) {
                for child in node.element_children() {
                    match child.tag.as_str() {
                        "tr" => out.push(child),
                        "thead" | "tbody" | "tfoot" => collect_rows(child, out),
                        _ => {}
                    }
                }
            }
            for child in node.element_children() {
                if child.tag == "caption" {
                    title = rich_trim(rich_text_from_children(&child.children, ctx)?);
                }
            }
            let mut trs = Vec::new();
            collect_rows(node, &mut trs);
            for tr in trs {
                let mut cells = Vec::new();
                for cell in tr
                    .element_children()
                    .into_iter()
                    .filter(|n| n.tag == "th" || n.tag == "td")
                {
                    let align = cell.attr("align").unwrap_or("");
                    let valign = cell.attr("valign").unwrap_or("");
                    let text = rich_trim(rich_text_from_children(&cell.children, ctx)?);
                    cells.push(tl::enums::PageTableCell::Cell(tl::types::PageTableCell {
                        header: cell.tag == "th",
                        align_center: align.eq_ignore_ascii_case("center"),
                        align_right: align.eq_ignore_ascii_case("right"),
                        valign_middle: valign.eq_ignore_ascii_case("middle"),
                        valign_bottom: valign.eq_ignore_ascii_case("bottom"),
                        text: if rich_text_is_empty(&text) { None } else { Some(text) },
                        colspan: cell.attr("colspan").and_then(|v| v.parse::<i32>().ok()),
                        rowspan: cell.attr("rowspan").and_then(|v| v.parse::<i32>().ok()),
                    }));
                }
                rows.push(tl::enums::PageTableRow::Row(tl::types::PageTableRow { cells }));
            }
            Ok(vec![B::Table(tl::types::PageBlockTable {
                bordered: node.has_attr("bordered") || node.class_has("bordered"),
                striped: node.has_attr("striped") || node.class_has("striped"),
                compact: node.has_attr("compact") || node.class_has("compact"),
                title,
                rows,
            })])
        }
        "details" => {
            ctx.count_block()?;
            let mut title = tl::enums::RichText::TextEmpty;
            let mut body: Vec<RichChild> = Vec::new();
            for child in &node.children {
                if let RichChild::Node(inner) = child {
                    if inner.tag == "summary" {
                        title = rich_trim(rich_text_from_children(&inner.children, ctx)?);
                        continue;
                    }
                }
                body.push(child.clone());
            }
            Ok(vec![B::Details(tl::types::PageBlockDetails {
                open: node.bool_attr("open"),
                blocks: blocks_from_children(&body, ctx)?,
                title,
            })])
        }
        "figure" => {
            let mut caption = tl::enums::RichText::TextEmpty;
            let mut media: Option<&RichNode> = None;
            for child in node.element_children() {
                match child.tag.as_str() {
                    "figcaption" => {
                        caption = rich_trim(rich_text_from_children(&child.children, ctx)?);
                    }
                    "img" | "video" | "audio" => media = Some(child),
                    _ => {}
                }
            }
            match media {
                Some(media) => {
                    let (kind, id) = media
                        .attr("src")
                        .and_then(parse_rich_media_ref)
                        .ok_or_else(|| {
                            InlineError::Invalid(
                                "rich figure media must reference tg://<kind>?id=<id>".into(),
                            )
                        })?;
                    Ok(vec![media_block(&kind, &id, caption, Some(media), ctx)?])
                }
                None => blocks_from_children(&node.children, ctx),
            }
        }
        "img" | "video" | "audio" => {
            let src = node.attr("src").unwrap_or("");
            let (kind, id) = parse_rich_media_ref(src).ok_or_else(|| {
                InlineError::Invalid(format!(
                    "rich <{}> src must be tg://<kind>?id=<id> with a supplied rich file, got {src:?}",
                    node.tag
                ))
            })?;
            let caption = rich_plain(node.attr("alt").unwrap_or("").to_string());
            Ok(vec![media_block(&kind, &id, caption, Some(node), ctx)?])
        }
        "tg-button-row" => {
            ctx.count_block()?;
            let align = node
                .attr("align")
                .and_then(RichAlign::parse)
                .unwrap_or(RichAlign::Center);
            let buttons: Vec<tl::enums::PageButton> = node
                .element_children()
                .into_iter()
                .filter(|n| n.tag == "tg-button")
                .map(|n| page_button_from_node(n, ctx))
                .collect::<InlineResult<Vec<_>>>()?;
            if buttons.is_empty() {
                return invalid("rich button rows cannot be empty");
            }
            if buttons.len() > 8 {
                return invalid("rich button rows support at most 8 buttons");
            }
            Ok(vec![B::ButtonRow(tl::types::PageBlockButtonRow {
                align_left: align == RichAlign::Left,
                align_center: align == RichAlign::Center,
                align_right: align == RichAlign::Right,
                buttons,
            })])
        }
        "tg-button" => {
            ctx.count_block()?;
            Ok(vec![B::ButtonRow(tl::types::PageBlockButtonRow {
                align_left: false,
                align_center: true,
                align_right: false,
                buttons: vec![page_button_from_node(node, ctx)?],
            })])
        }
        _ => blocks_from_children(&node.children, ctx),
    }
}

/// Convert rich HTML to native PageBlocks (client-side parse, like
/// `richparser.parse_rich_html`). `files` resolves `tg://…?id=` media
/// references; referenced files are validated against the reference kind.
pub fn html_to_page_blocks(html: &str, files: &[RichFile]) -> InlineResult<Vec<TlPageBlock>> {
    let mut ctx = RichCtx::new(files);
    let dom = parse_rich_html_dom(html);
    let blocks = blocks_from_children(&dom, &mut ctx)?;
    if blocks.is_empty() {
        return invalid("rich HTML produced no page blocks");
    }
    Ok(blocks)
}

/// Convert rich HTML to a native `inputRichMessage` with the referenced
/// photos/documents attached (`html_to_input_rich_message`).
pub fn html_to_input_rich_message(
    html: &str,
    files: &[RichFile],
    options: RichOptions,
) -> InlineResult<TlInputRichMessage> {
    let mut ctx = RichCtx::new(files);
    let dom = parse_rich_html_dom(html);
    let blocks = blocks_from_children(&dom, &mut ctx)?;
    if blocks.is_empty() {
        return invalid("rich HTML produced no page blocks");
    }
    Ok(tl::enums::InputRichMessage::Message(
        tl::types::InputRichMessage {
            rtl: options.rtl,
            noautolink: options.noautolink,
            blocks,
            photos: if ctx.photos.is_empty() {
                None
            } else {
                Some(ctx.photos)
            },
            documents: if ctx.documents.is_empty() {
                None
            } else {
                Some(ctx.documents)
            },
            users: None,
        },
    ))
}

/// Server-parsed variant: raw HTML + `inputRichFile*` references.
/// Telegram's parser does not know `<tg-pill>`/`<tg-badge>` and drops
/// them, so prefer [`html_to_input_rich_message`] unless the markup must
/// go through the server exactly as written.
pub fn input_rich_message_html(
    html: &str,
    files: &[RichFile],
    options: RichOptions,
) -> TlInputRichMessage {
    tl::enums::InputRichMessage::Html(tl::types::InputRichMessageHtml {
        rtl: options.rtl,
        noautolink: options.noautolink,
        html: html.to_string(),
        files: if files.is_empty() {
            None
        } else {
            Some(files.iter().map(RichFile::to_input_rich_file).collect())
        },
    })
}

/// Server-parsed Markdown variant (`inputRichMessageMarkdown`).
pub fn input_rich_message_markdown(
    markdown: &str,
    files: &[RichFile],
    options: RichOptions,
) -> TlInputRichMessage {
    tl::enums::InputRichMessage::Markdown(tl::types::InputRichMessageMarkdown {
        rtl: options.rtl,
        noautolink: options.noautolink,
        markdown: markdown.to_string(),
        files: if files.is_empty() {
            None
        } else {
            Some(files.iter().map(RichFile::to_input_rich_file).collect())
        },
    })
}

/// `_build_input_rich_message`: prebuilt passes through, HTML is parsed
/// client-side into PageBlocks (media references resolved from `files`),
/// Markdown goes to the server variant.
pub fn build_input_rich_message(
    html: Option<&str>,
    markdown: Option<&str>,
    prebuilt: Option<TlInputRichMessage>,
    files: &[RichFile],
    options: RichOptions,
) -> InlineResult<TlInputRichMessage> {
    if let Some(prebuilt) = prebuilt {
        return Ok(prebuilt);
    }
    if let Some(html) = html {
        return html_to_input_rich_message(html, files, options);
    }
    if let Some(markdown) = markdown {
        return Ok(input_rich_message_markdown(markdown, files, options));
    }
    invalid("Either html, markdown or rich_message must be provided")
}

impl FormSession {
    /// Native rich message for this form (`rich_text` HTML, falling back
    /// to the plain form text as a paragraph).
    pub fn to_input_rich_message(
        &self,
        files: &[RichFile],
        options: RichOptions,
    ) -> InlineResult<TlInputRichMessage> {
        let html = self.rich_text.as_deref().unwrap_or(&self.text);
        html_to_input_rich_message(html, files, options)
    }
}

// --- PageBlock validation ---------------------------------------------------

fn nested_blocks(block: &TlPageBlock) -> Vec<&TlPageBlock> {
    use tl::enums::PageBlock as B;
    match block {
        B::Cover(c) => vec![&c.cover],
        B::EmbedPost(e) => e.blocks.iter().collect(),
        B::Collage(c) => c.items.iter().collect(),
        B::Slideshow(s) => s.items.iter().collect(),
        B::Details(d) => d.blocks.iter().collect(),
        B::BlockquoteBlocks(b) => b.blocks.iter().collect(),
        B::List(l) => l
            .items
            .iter()
            .flat_map(|item| match item {
                tl::enums::PageListItem::Blocks(b) => b.blocks.iter().collect::<Vec<_>>(),
                tl::enums::PageListItem::Text(_) => Vec::new(),
            })
            .collect(),
        B::OrderedList(l) => l
            .items
            .iter()
            .flat_map(|item| match item {
                tl::enums::PageListOrderedItem::Blocks(b) => b.blocks.iter().collect::<Vec<_>>(),
                tl::enums::PageListOrderedItem::Text(_) => Vec::new(),
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Recursive block count (the 100-block limit counts nested blocks too).
pub fn count_page_blocks(blocks: &[TlPageBlock]) -> usize {
    count_block_refs(&blocks.iter().collect::<Vec<_>>())
}

fn count_block_refs(blocks: &[&TlPageBlock]) -> usize {
    blocks
        .iter()
        .map(|b| 1 + count_block_refs(&nested_blocks(b)))
        .sum()
}

/// `_validate_prebuilt_rich_blocks`: `PageBlockThinking` /
/// `PageBlockUnsupported` anywhere in the tree are rejected for inline
/// results; button rows must hold 1..=8 buttons; total blocks ≤ 100.
pub fn validate_page_blocks(blocks: &[TlPageBlock], for_inline: bool) -> InlineResult<()> {
    validate_block_refs(&blocks.iter().collect::<Vec<_>>(), for_inline)
}

fn validate_block_refs(blocks: &[&TlPageBlock], for_inline: bool) -> InlineResult<()> {
    if count_block_refs(blocks) > RICH_MAX_BLOCKS {
        return invalid(format!(
            "rich message exceeds the {RICH_MAX_BLOCKS}-block limit"
        ));
    }
    for block in blocks {
        match block {
            tl::enums::PageBlock::Thinking(_) if for_inline => {
                return invalid("PageBlockThinking is unsupported in inline rich results");
            }
            tl::enums::PageBlock::Unsupported if for_inline => {
                return invalid("PageBlockUnsupported is unsupported in inline rich results");
            }
            tl::enums::PageBlock::ButtonRow(row) => {
                if row.buttons.is_empty() {
                    return invalid("rich button rows cannot be empty");
                }
                if row.buttons.len() > 8 {
                    return invalid("rich button rows support at most 8 buttons");
                }
            }
            _ => {}
        }
        validate_block_refs(&nested_blocks(block), for_inline)?;
    }
    Ok(())
}

/// Validate a whole input rich message (only the blocks variant can be
/// checked client-side; HTML/Markdown are validated by the server).
pub fn validate_input_rich_message(
    rich: &TlInputRichMessage,
    for_inline: bool,
) -> InlineResult<()> {
    if let tl::enums::InputRichMessage::Message(message) = rich {
        validate_page_blocks(&message.blocks, for_inline)?;
    }
    Ok(())
}

// --- MTProto transport -------------------------------------------------------

fn mtproto_error(error: grammers_mtsender::InvocationError) -> InlineError {
    match error {
        grammers_mtsender::InvocationError::Rpc(rpc) => InlineError::Api {
            error_code: rpc.code as i64,
            description: match rpc.value {
                Some(value) => format!("{}_{value}", rpc.name),
                None => rpc.name,
            },
            retry_after: None,
        },
        other => InlineError::Transport(format!("MTProto: {other}")),
    }
}

/// `_rich_message_unsupported`: the peer rejected `rich_message`.
pub fn rich_message_unsupported(error: &InlineError) -> bool {
    match error {
        InlineError::Api { description, .. } => description.contains("RICH_MESSAGE_UNSUPPORTED"),
        InlineError::Transport(text) => text.contains("RICH_MESSAGE_UNSUPPORTED"),
        _ => false,
    }
}

fn random_i64() -> i64 {
    // Parse as u64 and reinterpret the bits: parsing 16 hex digits
    // as i64 fails whenever the top nibble is >= 8, and the old
    // unwrap_or(1) turned ~half of all random_ids into 1, so the
    // next send failed with RANDOM_ID_DUPLICATE. Mix a counter so
    // rapid sends never repeat even if urandom is unavailable.
    let bits = u64::from_str_radix(&random_hex(8), 16).unwrap_or(0)
        ^ TOKEN_COUNTER
            .fetch_add(0x9e37_79b9_7f4a_7c15, Ordering::Relaxed)
            .wrapping_mul(0x2545_f491_4f6c_dd1d);
    let id = bits as i64;
    if id == 0 { 1 } else { id }
}

fn is_random_id_duplicate(error: &InlineError) -> bool {
    match error {
        InlineError::Api { description, .. } => {
            description.contains("RANDOM_ID_DUPLICATE")
        }
        InlineError::Transport(text) => text.contains("RANDOM_ID_DUPLICATE"),
        _ => false,
    }
}

impl InlineMessageId {
    /// Native `inputBotInlineMessageID` / `...ID64`; the stored variant
    /// is preserved (guessing `owner_id=0` yields MESSAGE_ID_INVALID).
    pub fn to_tl(&self) -> InlineResult<tl::enums::InputBotInlineMessageId> {
        match self.owner_id {
            Some(owner_id) => Ok(tl::enums::InputBotInlineMessageId::Id64(
                tl::types::InputBotInlineMessageId64 {
                    dc_id: self.dc_id,
                    owner_id,
                    id: i32::try_from(self.id).map_err(|_| {
                        InlineError::Invalid(format!(
                            "inline message id {} does not fit ID64",
                            self.id
                        ))
                    })?,
                    access_hash: self.access_hash,
                },
            )),
            None => Ok(tl::enums::InputBotInlineMessageId::Id(
                tl::types::InputBotInlineMessageId {
                    dc_id: self.dc_id,
                    id: self.id,
                    access_hash: self.access_hash,
                },
            )),
        }
    }
}

/// Options for [`mtproto_send_rich_message`].
#[derive(Debug, Clone, Default)]
pub struct RichSendOptions {
    pub silent: bool,
    pub no_webpage: bool,
    pub reply_to_msg_id: Option<i32>,
    pub reply_markup: Option<tl::enums::ReplyMarkup>,
}

/// Telegram caps the plain `message` field at 4096 chars. A man
/// page (50 modules) fallback is longer than that, so the rich
/// edit was rejected MESSAGE_TOO_LONG and pagination dropped to
/// the plain Bot API edit. The rich blocks carry the full page;
/// the fallback only serves non-rich clients, cap it (original
/// edit_rich sends message="" for the same reason).
pub fn rich_fallback_capped(text: &str) -> String {
    if text.chars().count() <= 4096 {
        return text.to_string();
    }
    text.chars().take(4095).collect::<String>() + "…"
}

/// `messages.sendMessage` with `rich_message` (user or bot client).
/// `fallback_text` is the plain `message` field clients without rich
/// support display.
pub async fn mtproto_send_rich_message(
    client: &grammers_client::Client,
    peer: TlInputPeer,
    rich: TlInputRichMessage,
    fallback_text: &str,
    options: RichSendOptions,
) -> InlineResult<tl::enums::Updates> {
    validate_input_rich_message(&rich, false)?;
    // RANDOM_ID_DUPLICATE: retry with a fresh random_id instead of
    // dropping the rich message to the plain fallback.
    let mut attempt = 0;
    loop {
        attempt += 1;
        let result = client
        .invoke(&tl::functions::messages::SendMessage {
            no_webpage: options.no_webpage,
            silent: options.silent,
            background: false,
            clear_draft: false,
            noforwards: false,
            update_stickersets_order: false,
            invert_media: false,
            allow_paid_floodskip: false,
            peer: peer.clone(),
            reply_to: options.reply_to_msg_id.map(|id| {
                tl::enums::InputReplyTo::Message(tl::types::InputReplyToMessage {
                    reply_to_msg_id: id,
                    top_msg_id: None,
                    reply_to_peer_id: None,
                    quote_text: None,
                    quote_entities: None,
                    quote_offset: None,
                    monoforum_peer_id: None,
                    todo_item_id: None,
                    poll_option: None,
                    quote_rich: None,
                })
            }),
            message: rich_fallback_capped(fallback_text),
            random_id: random_i64(),
            reply_markup: options.reply_markup.clone(),
            entities: None,
            schedule_date: None,
            schedule_repeat_period: None,
            send_as: None,
            quick_reply_shortcut: None,
            effect: None,
            allow_paid_stars: None,
            suggested_post: None,
            rich_message: Some(rich.clone()),
        })
        .await
        .map_err(mtproto_error);
        match result {
            Err(ref e) if attempt < 3 && is_random_id_duplicate(e) => continue,
            _ => return result,
        }
    }
}

/// `messages.editMessage` with `rich_message` — edit in place, same
/// message id, no resend.
pub async fn mtproto_edit_rich_message(
    client: &grammers_client::Client,
    peer: TlInputPeer,
    message_id: i32,
    rich: TlInputRichMessage,
    fallback_text: &str,
    reply_markup: Option<tl::enums::ReplyMarkup>,
) -> InlineResult<tl::enums::Updates> {
    validate_input_rich_message(&rich, false)?;
    client
        .invoke(&tl::functions::messages::EditMessage {
            no_webpage: true,
            invert_media: false,
            peer,
            id: message_id,
            message: Some(rich_fallback_capped(fallback_text)),
            media: None,
            reply_markup,
            entities: None,
            schedule_date: None,
            schedule_repeat_period: None,
            quick_reply_shortcut_id: None,
            rich_message: Some(rich),
        })
        .await
        .map_err(mtproto_error)
}

/// `messages.editInlineBotMessage` with `rich_message` — the rich edit
/// path for inline-form messages (`InlineMessage.edit_rich`).
pub async fn mtproto_edit_inline_rich_message(
    client: &grammers_client::Client,
    inline_message_id: &InlineMessageId,
    rich: TlInputRichMessage,
    fallback_text: &str,
    reply_markup: Option<tl::enums::ReplyMarkup>,
) -> InlineResult<bool> {
    validate_input_rich_message(&rich, true)?;
    client
        .invoke(&tl::functions::messages::EditInlineBotMessage {
            no_webpage: true,
            invert_media: false,
            id: inline_message_id.to_tl()?,
            message: Some(rich_fallback_capped(fallback_text)),
            media: None,
            reply_markup,
            entities: None,
            rich_message: Some(rich),
        })
        .await
        .map_err(mtproto_error)
}

/// `messages.getRichMessage`: fetch the rich payload of a message.
pub async fn mtproto_get_rich_message(
    client: &grammers_client::Client,
    peer: TlInputPeer,
    message_id: i32,
) -> InlineResult<tl::enums::messages::Messages> {
    client
        .invoke(&tl::functions::messages::GetRichMessage {
            peer,
            id: message_id,
        })
        .await
        .map_err(mtproto_error)
}

/// Native inline result carrying a rich message
/// (`inputBotInlineResult` + `inputBotInlineMessageRichMessage`), for
/// answering inline queries over MTProto as the bot account.
pub fn rich_inline_result(
    id: &str,
    title: Option<&str>,
    description: Option<&str>,
    rich: TlInputRichMessage,
    reply_markup: Option<tl::enums::ReplyMarkup>,
) -> InlineResult<tl::enums::InputBotInlineResult> {
    validate_input_rich_message(&rich, true)?;
    Ok(tl::enums::InputBotInlineResult::Result(
        tl::types::InputBotInlineResult {
            id: id.to_string(),
            r#type: "article".to_string(),
            title: title.map(str::to_string),
            description: description.map(str::to_string),
            url: None,
            thumb: None,
            content: None,
            send_message: tl::enums::InputBotInlineMessage::RichMessage(
                tl::types::InputBotInlineMessageRichMessage {
                    reply_markup,
                    rich_message: rich,
                },
            ),
        },
    ))
}

/// Plain native inline result (`inputBotInlineMessageText`), the
/// non-rich sibling of `rich_inline_result` for answering a mixed
/// inline-handler result list over MTProto in one
/// `setInlineBotResults` call. `text`/`entities` are already parsed.
pub fn plain_inline_result(
    id: &str,
    title: Option<&str>,
    description: Option<&str>,
    text: String,
    entities: Vec<tl::enums::MessageEntity>,
    reply_markup: Option<tl::enums::ReplyMarkup>,
) -> tl::enums::InputBotInlineResult {
    tl::enums::InputBotInlineResult::Result(tl::types::InputBotInlineResult {
        id: id.to_string(),
        r#type: "article".to_string(),
        title: title.map(str::to_string),
        description: description.map(str::to_string),
        url: None,
        thumb: None,
        content: None,
        send_message: tl::enums::InputBotInlineMessage::Text(
            tl::types::InputBotInlineMessageText {
                no_webpage: false,
                invert_media: false,
                message: text,
                entities: if entities.is_empty() {
                    None
                } else {
                    Some(entities)
                },
                reply_markup,
            },
        ),
    })
}

/// Rich-file specs (module payload shape: `ref`/`id`, `file_url`,
/// `file_path`, `file_b64`+`file_name`, or a `media_ref` with
/// id/access_hash/file_reference) -> uploaded `RichFile`s. Uploads go
/// through `client`, which must be the account that will send/answer
/// the rich message (bot for inline forms, user for chat rich).
pub async fn rich_files_from_payload(
    client: &grammers_client::Client,
    payload: &Value,
) -> InlineResult<Vec<RichFile>> {
    let mut files = Vec::new();
    let Some(list) = payload.as_array() else {
        return Ok(files);
    };
    for entry in list {
        let get = |key: &str| entry.get(key).and_then(Value::as_str);
        let id = get("ref").or_else(|| get("id")).unwrap_or("file").to_string();
        let kind = RichMediaKind::infer(
            get("file_path").or_else(|| get("file_url")).unwrap_or(""),
            get("media_kind").and_then(RichMediaKind::parse),
        );
        let file = if let Some(reference) =
            entry.get("media_ref").filter(|r| !r.is_null())
        {
            let doc_id = reference.get("id").and_then(Value::as_i64).unwrap_or(0);
            let access_hash = reference
                .get("access_hash")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let file_reference = match reference.get("file_reference") {
                Some(Value::Array(bytes)) => bytes
                    .iter()
                    .filter_map(Value::as_u64)
                    .map(|b| b as u8)
                    .collect(),
                Some(Value::String(text)) => text.as_bytes().to_vec(),
                _ => Vec::new(),
            };
            if reference.get("kind").and_then(Value::as_str) == Some("photo") {
                RichFile {
                    id: id.clone(),
                    kind: RichFileKind::Photo(tl::enums::InputPhoto::Photo(
                        tl::types::InputPhoto { id: doc_id, access_hash, file_reference },
                    )),
                }
            } else {
                RichFile {
                    id: id.clone(),
                    kind: RichFileKind::Document(tl::enums::InputDocument::Document(
                        tl::types::InputDocument { id: doc_id, access_hash, file_reference },
                    )),
                }
            }
        } else if let Some(url) = get("file_url") {
            upload_rich_file_url(client, &id, url, Some(kind)).await?
        } else if let Some(path) = get("file_path") {
            upload_rich_file(client, &id, std::path::Path::new(path), Some(kind)).await?
        } else if let Some(b64) = get("file_b64") {
            upload_rich_file_bytes(
                client,
                &id,
                get("file_name").unwrap_or("file.bin"),
                decode_base64(b64)?,
                kind,
            )
            .await?
        } else {
            continue;
        };
        files.push(file);
    }
    Ok(files)
}

fn decode_base64(text: &str) -> InlineResult<Vec<u8>> {
    let mut table = [255u8; 256];
    for (i, c) in b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
        .iter()
        .enumerate()
    {
        table[*c as usize] = i as u8;
    }
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let mut acc: u32 = 0;
    let mut bits = 0;
    for &c in text.as_bytes() {
        if c == b'=' || c.is_ascii_whitespace() {
            continue;
        }
        let v = table[c as usize];
        if v == 255 {
            return invalid("invalid base64 rich file payload");
        }
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Ok(out)
}

/// `messages.setInlineBotResults` (bot client answering an inline query).
#[allow(clippy::too_many_arguments)]
pub async fn mtproto_set_inline_bot_results(
    client: &grammers_client::Client,
    query_id: i64,
    results: Vec<tl::enums::InputBotInlineResult>,
    cache_time: i32,
    is_personal: bool,
    next_offset: Option<String>,
    switch_pm_text: Option<(&str, &str)>,
) -> InlineResult<bool> {
    client
        .invoke(&tl::functions::messages::SetInlineBotResults {
            gallery: false,
            private: is_personal,
            query_id,
            results,
            cache_time,
            next_offset,
            switch_pm: switch_pm_text.map(|(text, start_param)| {
                tl::enums::InlineBotSwitchPm::Pm(tl::types::InlineBotSwitchPm {
                    text: text.to_string(),
                    start_param: start_param.to_string(),
                })
            }),
            switch_webview: None,
        })
        .await
        .map_err(mtproto_error)
}

/// `messages.getInlineBotResults` (user client querying the inline bot,
/// the `subinline` form path).
pub async fn mtproto_get_inline_bot_results(
    client: &grammers_client::Client,
    bot: TlInputUser,
    peer: TlInputPeer,
    query: &str,
    offset: &str,
) -> InlineResult<tl::enums::messages::BotResults> {
    client
        .invoke(&tl::functions::messages::GetInlineBotResults {
            bot,
            peer,
            geo_point: None,
            query: query.to_string(),
            offset: offset.to_string(),
        })
        .await
        .map_err(mtproto_error)
}

/// `messages.sendInlineBotResult` (user client sending a chosen result).
pub async fn mtproto_send_inline_bot_result(
    client: &grammers_client::Client,
    peer: TlInputPeer,
    query_id: i64,
    result_id: &str,
    hide_via: bool,
) -> InlineResult<tl::enums::Updates> {
    // Same RANDOM_ID_DUPLICATE retry as the rich send: a duplicate
    // must not drop the form to the plain fallback.
    let mut attempt = 0;
    loop {
        attempt += 1;
        let result = client
        .invoke(&tl::functions::messages::SendInlineBotResult {
            silent: false,
            background: false,
            clear_draft: false,
            hide_via,
            peer: peer.clone(),
            reply_to: None,
            random_id: random_i64(),
            query_id,
            id: result_id.to_string(),
            schedule_date: None,
            send_as: None,
            quick_reply_shortcut: None,
            allow_paid_stars: None,
        })
        .await
        .map_err(mtproto_error);
        match result {
            Err(ref e) if attempt < 3 && is_random_id_duplicate(e) => continue,
            _ => return result,
        }
    }
}

// --- Rich file upload (`_upload_source_as_rich_file`) ------------------------

fn rich_mime_type(name: &str, kind: RichMediaKind) -> &'static str {
    let lower = name.to_ascii_lowercase();
    let ext = lower.rsplit('.').next().unwrap_or("");
    match ext {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "mp3" => "audio/mpeg",
        "ogg" | "oga" => "audio/ogg",
        "m4a" => "audio/mp4",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "pdf" => "application/pdf",
        _ => match kind {
            RichMediaKind::Photo => "image/jpeg",
            RichMediaKind::Video => "video/mp4",
            RichMediaKind::Audio => "audio/mpeg",
            RichMediaKind::Document => "application/octet-stream",
        },
    }
}

/// Upload bytes through `messages.uploadMedia` (peer = self, like the
/// original) and wrap the result as a rich file. Upload with the same
/// account that will answer/send the rich message: `InputPhoto` /
/// `InputDocument` are bound to the uploading account, otherwise
/// SetInlineBotResults fails with RICH_MESSAGE_PHOTO_INVALID.
pub async fn upload_rich_file_bytes(
    client: &grammers_client::Client,
    id: &str,
    name: &str,
    bytes: Vec<u8>,
    kind: RichMediaKind,
) -> InlineResult<RichFile> {
    if id.is_empty() {
        return invalid("rich_media spec requires a non-empty 'id'");
    }
    let size = bytes.len();
    let mut cursor = std::io::Cursor::new(bytes);
    let uploaded = client
        .upload_stream(&mut cursor, size, name.to_string())
        .await
        .map_err(|e| InlineError::Transport(format!("rich file upload: {e}")))?;
    let media = if kind == RichMediaKind::Photo {
        tl::enums::InputMedia::UploadedPhoto(tl::types::InputMediaUploadedPhoto {
            spoiler: false,
            live_photo: false,
            file: uploaded.raw,
            stickers: None,
            ttl_seconds: None,
            video: None,
        })
    } else {
        tl::enums::InputMedia::UploadedDocument(tl::types::InputMediaUploadedDocument {
            nosound_video: false,
            force_file: kind == RichMediaKind::Document,
            spoiler: false,
            file: uploaded.raw,
            thumb: None,
            mime_type: rich_mime_type(name, kind).to_string(),
            attributes: vec![tl::enums::DocumentAttribute::Filename(
                tl::types::DocumentAttributeFilename {
                    file_name: name.to_string(),
                },
            )],
            stickers: None,
            video_cover: None,
            video_timestamp: None,
            ttl_seconds: None,
        })
    };
    let uploaded_media = client
        .invoke(&tl::functions::messages::UploadMedia {
            business_connection_id: None,
            peer: tl::enums::InputPeer::PeerSelf,
            media,
        })
        .await
        .map_err(mtproto_error)?;
    match (kind, uploaded_media) {
        (
            RichMediaKind::Photo,
            tl::enums::MessageMedia::Photo(tl::types::MessageMediaPhoto {
                photo: Some(tl::enums::Photo::Photo(photo)),
                ..
            }),
        ) => Ok(RichFile::photo(
            id,
            tl::enums::InputPhoto::Photo(tl::types::InputPhoto {
                id: photo.id,
                access_hash: photo.access_hash,
                file_reference: photo.file_reference,
            }),
        )),
        (
            _,
            tl::enums::MessageMedia::Document(tl::types::MessageMediaDocument {
                document: Some(tl::enums::Document::Document(document)),
                ..
            }),
        ) if kind != RichMediaKind::Photo => Ok(RichFile::document(
            id,
            tl::enums::InputDocument::Document(tl::types::InputDocument {
                id: document.id,
                access_hash: document.access_hash,
                file_reference: document.file_reference,
            }),
        )),
        (RichMediaKind::Photo, _) => {
            invalid("rich_media photo upload did not return a photo")
        }
        _ => invalid("rich_media upload did not return a document"),
    }
}

/// Upload a local file as a rich file; kind inferred from the extension
/// when not given (referenced `tg://` type wins in the original — pass
/// it as `kind`).
pub async fn upload_rich_file(
    client: &grammers_client::Client,
    id: &str,
    path: &std::path::Path,
    kind: Option<RichMediaKind>,
) -> InlineResult<RichFile> {
    if path.is_dir() {
        return invalid(format!(
            "rich_media path is a directory: {}",
            path.display()
        ));
    }
    let bytes = tokio::fs::read(path)
        .await
        .map_err(|e| InlineError::Transport(format!("read {}: {e}", path.display())))?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "media".to_string());
    let kind = RichMediaKind::infer(&name, kind);
    upload_rich_file_bytes(client, id, &name, bytes, kind).await
}

/// Download a remote URL (curl, like the Bot API transport) and upload
/// it as a rich file — Telegram gets an uploaded file instead of an
/// external reference it has to fetch itself.
pub async fn upload_rich_file_url(
    client: &grammers_client::Client,
    id: &str,
    url: &str,
    kind: Option<RichMediaKind>,
) -> InlineResult<RichFile> {
    // The URL comes from module/form rich content and the body is
    // uploaded into the chat, so this is the classic SSRF exfil
    // shape: public addresses only, pinned DNS, every redirect hop
    // re-validated, https never downgrades (crate::fetch). Plain
    // http stays allowed for public media CDNs.
    let bytes = crate::fetch::fetch_bytes_async(
        url.to_string(),
        crate::fetch::FetchOpts::new(64 * 1024 * 1024, 30).allow_http(),
    )
    .await
    .map_err(|e| InlineError::Transport(format!("download rich media {url}: {e}")))?;
    let clean = url.split(['?', '#']).next().unwrap_or(url);
    let name = clean.rsplit('/').next().filter(|n| !n.is_empty()).unwrap_or("media");
    let kind = RichMediaKind::infer(url, kind);
    upload_rich_file_bytes(client, id, name, bytes, kind).await
}

// ---------------------------------------------------------------------------
// BotFather provisioning (core_inline/bot.py)
//
// What the APIs can do, in order of preference:
//   1. MTProto `bots.createBot` + `bots.exportBotToken` (layer 233) —
//      creates the bot with @BotFather as manager bot, no dialog.
//   2. MTProto `bots.getAdminedBots` + `bots.exportBotToken` — reuse an
//      existing bot with the requested username instead of creating one.
//   3. BotFather dialog over MTProto (`/newbot` → name → username →
//      parse the token reply) — the original flow, kept as fallback.
//   4. Bot API `getMe` validation for manual/config tokens.
// Configuration: Bot API setMyDescription/setMyShortDescription/
// setMyCommands plus MTProto `bots.setBotInfo`. `/setinline` and
// `/setinlinefeedback` still have no API equivalent (neither Bot API
// nor `bots.*` exposes the inline placeholder/feedback), so those two
// go through the BotFather dialog exactly like the original.
// ---------------------------------------------------------------------------

/// BotFather's username; resolved over MTProto for dialog/manager use.
pub const BOTFATHER_USERNAME: &str = "BotFather";
/// Inline placeholder the original sets via `/setinline`.
pub const INLINE_PLACEHOLDER: &str = "mcub@MCUB~$ ";
/// Display name used for a freshly created inline bot.
pub const INLINE_BOT_DISPLAY_NAME: &str = "MCUB Inline Bot";

/// Result of the provisioning flow (`BotProvisionResult`). The token is
/// redacted in `Debug` — never log a whole token.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotProvisionResult {
    pub success: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default)]
    pub created: bool,
    #[serde(default)]
    pub manual_required: bool,
    #[serde(default)]
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl std::fmt::Debug for BotProvisionResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BotProvisionResult")
            .field("success", &self.success)
            .field(
                "token",
                &self.token.as_deref().map(mask_token),
            )
            .field("username", &self.username)
            .field("created", &self.created)
            .field("manual_required", &self.manual_required)
            .field("message", &self.message)
            .field("error", &self.error)
            .finish()
    }
}

impl BotProvisionResult {
    fn ok(token: String, username: String, created: bool) -> BotProvisionResult {
        BotProvisionResult {
            success: true,
            message: if created {
                format!("Bot @{username} created and configured")
            } else {
                format!("Bot @{username} configured")
            },
            token: Some(token),
            username: Some(username),
            created,
            manual_required: false,
            error: None,
        }
    }
    fn err(error: impl Into<String>, manual_required: bool) -> BotProvisionResult {
        BotProvisionResult {
            success: false,
            token: None,
            username: None,
            created: false,
            manual_required,
            message: String::new(),
            error: Some(error.into()),
        }
    }
    pub fn masked_token(&self) -> Option<String> {
        self.token.as_deref().map(mask_token)
    }
}

/// Provisioning strategy (`provision_bot(mode=...)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProvisionMode {
    Auto,
    Manual,
    Config,
}

impl ProvisionMode {
    pub fn parse(s: &str) -> Option<ProvisionMode> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(ProvisionMode::Auto),
            "manual" => Some(ProvisionMode::Manual),
            "config" => Some(ProvisionMode::Config),
            _ => None,
        }
    }
}

/// Options for [`provision_bot`]. Persisting token/username to config is
/// the caller's job (the parent owns config.json), like `persist` in the
/// original only ran with a kernel bound.
#[derive(Debug, Clone)]
pub struct ProvisionOptions {
    pub mode: ProvisionMode,
    pub token: Option<String>,
    pub username: Option<String>,
    pub display_name: String,
    pub configure: bool,
    /// Try `bots.createBot` before the BotFather dialog (auto mode).
    pub prefer_mtproto_create: bool,
    /// In auto mode with an explicit username, reuse an admined bot with
    /// that username (`bots.getAdminedBots` + `bots.exportBotToken`).
    pub reuse_admined: bool,
    /// Overall wait for the BotFather token reply (original: 45 s).
    pub timeout_secs: u64,
    /// Per-step wait for a BotFather reply (original: 15 s).
    pub step_timeout_secs: u64,
}

impl Default for ProvisionOptions {
    fn default() -> ProvisionOptions {
        ProvisionOptions {
            mode: ProvisionMode::Auto,
            token: None,
            username: None,
            display_name: INLINE_BOT_DISPLAY_NAME.to_string(),
            configure: true,
            prefer_mtproto_create: true,
            reuse_admined: true,
            timeout_secs: 45,
            step_timeout_secs: 15,
        }
    }
}

/// Bot username rules: 5–32 chars of `[A-Za-z0-9_]`, ending in `bot`
/// (BotFather rejects anything else in the /newbot flow).
pub fn validate_bot_username(username: &str) -> InlineResult<String> {
    let username = username.trim().trim_start_matches('@');
    let valid_chars = username
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !(5..=32).contains(&username.len()) || !valid_chars {
        return invalid(format!(
            "invalid bot username {username:?}: 5-32 chars of [A-Za-z0-9_]"
        ));
    }
    if !username.to_ascii_lowercase().ends_with("bot") {
        return invalid(format!(
            "invalid bot username {username:?}: must end with 'bot'"
        ));
    }
    Ok(username.to_string())
}

/// `mcub_<8 lowercase alnum>_bot`, like `_resolve_username_for_creation`
/// in non-interactive mode.
pub fn generate_bot_username() -> String {
    const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let suffix: String = random_hex(8)
        .bytes()
        .take(8)
        .map(|b| ALPHABET[(b as usize) % ALPHABET.len()] as char)
        .collect();
    format!("mcub_{suffix}_bot")
}

/// Shape check for a bot token (`<digits>:<35-ish urlsafe chars>`).
pub fn is_bot_token_shape(token: &str) -> bool {
    let Some((id, secret)) = token.split_once(':') else {
        return false;
    };
    !id.is_empty()
        && id.bytes().all(|b| b.is_ascii_digit())
        && secret.len() >= 30
        && secret
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Extract `(token, username)` from a BotFather "Done!" reply. The token
/// is only accepted when the text mentions "token" (original guard
/// against picking up unrelated numbers).
pub fn parse_botfather_token_reply(text: &str) -> Option<(String, Option<String>)> {
    if !text.to_ascii_lowercase().contains("token") {
        return None;
    }
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut token: Option<String> = None;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i < bytes.len() && bytes[i] == b':' {
                let secret_start = i + 1;
                let mut j = secret_start;
                while j < bytes.len()
                    && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'-' || bytes[j] == b'_')
                {
                    j += 1;
                }
                if j - secret_start >= 30 {
                    token = Some(text[start..j].to_string());
                    break;
                }
            }
        } else {
            i += 1;
        }
    }
    let token = token?;
    let username = text
        .split("t.me/")
        .nth(1)
        .map(|tail| {
            tail.chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect::<String>()
        })
        .filter(|u| !u.is_empty())
        .or_else(|| {
            text.split('@').nth(1).map(|tail| {
                tail.chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect::<String>()
            })
        })
        .filter(|u| !u.is_empty());
    Some((token, username))
}

/// Classify a BotFather error reply: `Some("BOT_LIMIT")` for the
/// too-many-bots limit (checked before generic sorry/invalid, like the
/// original), `Some("BOTFATHER_ERROR")` for other rejections.
pub fn botfather_error_kind(text: &str) -> Option<&'static str> {
    // MCUB-fork testing 9402bc6 `_botfather_error`: bot-limit
    // phrasings first (incl. Russian), then generic rejections.
    // Word-ish matching for the generic set so a "Done!" text
    // mentioning e.g. "errors" in passing is not a rejection.
    let lowered = text.to_lowercase().replace('\u{2019}', "'");
    if lowered.contains("can't add more than")
        || lowered.contains("cannot add more than")
        || lowered.contains("delete one of your bots")
        || lowered.contains("too many bots")
        || lowered.contains("лимит ботов")
    {
        return Some("BOT_LIMIT");
    }
    let generic = [
        "sorry",
        "invalid",
        "error",
        "already taken",
        "too many attempts",
    ];
    let has_word = |word: &str| {
        lowered.match_indices(word).any(|(index, _)| {
            let before_ok = lowered[..index]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_alphanumeric());
            let after_ok = lowered[index + word.len()..]
                .chars()
                .next()
                .is_none_or(|c| !c.is_alphanumeric());
            before_ok && after_ok
        })
    };
    if generic.iter().any(|word| has_word(word)) {
        return Some("BOTFATHER_ERROR");
    }
    None
}

/// Does a BotFather reply look like the expected next prompt?
/// `kind`: "name" (after /newbot) or "username" (after the display
/// name). Substring match on the lowered reply, EN + RU phrasings
/// from MCUB-fork testing 9402bc6; anything else means the dialog
/// desynced and provisioning must stop instead of sending the next
/// step into the wrong prompt.
pub fn botfather_prompt_matches(kind: &str, text: &str) -> bool {
    let lowered = text.to_lowercase();
    let needles: &[&str] = match kind {
        "name" => &[
            "name for",
            "call it",
            "call your bot",
            "choose a name",
            "choose name",
            "назовём",
            "назовем",
            "имя для",
        ],
        "username" => &["username", "user name", "имя пользователя", "юзернейм"],
        _ => return true,
    };
    needles.iter().any(|needle| lowered.contains(needle))
}

/// Exact BotFather configure sequence (`_configure_bot_via_botfather`):
/// description, inline mode + placeholder, inline feedback enabled.
pub fn botfather_configure_steps(username: &str) -> Vec<String> {
    let username = username.trim_start_matches('@');
    vec![
        "/setdescription".to_string(),
        format!("@{username}"),
        "I'm a bot from MCUB for inline actions.".to_string(),
        "/setinline".to_string(),
        format!("@{username}"),
        INLINE_PLACEHOLDER.to_string(),
        "/setinlinefeedback".to_string(),
        format!("@{username}"),
        "Enabled".to_string(),
    ]
}

impl BotApiClient {
    pub async fn set_my_commands_lang(
        &self,
        commands: &[(&str, &str)],
        language_code: &str,
    ) -> InlineResult<Value> {
        self.call(
            "setMyCommands",
            json!({
                "scope": {"type": "default"},
                "language_code": language_code,
                "commands": commands.iter()
                    .map(|(command, description)| json!({"command": command, "description": description}))
                    .collect::<Vec<_>>()
            }),
        )
        .await
    }
}

/// Bot API half of `_configure_bot`: description, short description and
/// commands (en + ru), payloads identical to the original. Returns true
/// when at least the description was accepted.
pub async fn configure_inline_bot_api(token: &str) -> bool {
    let client = BotApiClient::new(token.to_string());
    let commands: [(&str, &str); 4] = [
        ("start", "start"),
        ("profile", "profile"),
        ("ping", "ping"),
        ("delete_mcub_bot", "remove bot from chat"),
    ];
    let ok_desc = client
        .set_my_description("MCUB inline bot for automation")
        .await
        .is_ok();
    let _ = client.set_my_short_description("MCUB inline assistant").await;
    let _ = client.set_my_commands_lang(&commands, "en").await;
    let _ = client.set_my_commands_lang(&commands, "ru").await;
    ok_desc
}

/// Validate a token via Bot API getMe (`_get_bot_identity`).
pub async fn bot_identity(token: &str) -> BotProvisionResult {
    let client = BotApiClient::new(token.to_string());
    match client.get_me().await {
        Ok(me) => match me.username {
            Some(username) => {
                let mut result = BotProvisionResult::ok(token.to_string(), username, false);
                result.message = format!("Token validated ({})", mask_token(token));
                result
            }
            None => BotProvisionResult::err("Bot has no username", true),
        },
        Err(error) => BotProvisionResult::err(format!("Token validation failed: {error}"), true),
    }
}

// --- MTProto bots.* provisioning ---------------------------------------------

fn tl_user_identity(user: &tl::enums::User) -> Option<(i64, Option<i64>, Option<String>)> {
    match user {
        tl::enums::User::User(u) => Some((u.id, u.access_hash, u.username.clone())),
        _ => None,
    }
}

fn input_user(id: i64, access_hash: Option<i64>) -> TlInputUser {
    tl::enums::InputUser::User(tl::types::InputUser {
        user_id: id,
        access_hash: access_hash.unwrap_or(0),
    })
}

/// Resolve @BotFather to a peer reference for dialog/manager calls.
pub async fn resolve_botfather(
    client: &grammers_client::Client,
) -> InlineResult<grammers_session::types::PeerRef> {
    let peer = client
        .resolve_username(BOTFATHER_USERNAME)
        .await
        .map_err(mtproto_error)?
        .ok_or_else(|| InlineError::NotFound("@BotFather".into()))?;
    peer.to_ref()
        .await
        .map_err(|e| InlineError::Transport(format!("resolve @BotFather: {e}")))?
        .ok_or_else(|| InlineError::NotFound("@BotFather peer reference".into()))
}

/// `bots.checkUsername`: is the username free for a new bot?
pub async fn mtproto_check_bot_username(
    client: &grammers_client::Client,
    username: &str,
) -> InlineResult<bool> {
    client
        .invoke(&tl::functions::bots::CheckUsername {
            additional: false,
            username: username.to_string(),
        })
        .await
        .map_err(mtproto_error)
}

/// `bots.exportBotToken`: current token of an owned bot
/// (`revoke=false`), or a fresh one (`revoke=true`).
pub async fn mtproto_export_bot_token(
    client: &grammers_client::Client,
    bot: TlInputUser,
    revoke: bool,
) -> InlineResult<String> {
    let exported = client
        .invoke(&tl::functions::bots::ExportBotToken { bot, revoke })
        .await
        .map_err(mtproto_error)?;
    match exported {
        tl::enums::bots::ExportedBotToken::Token(t) => Ok(t.token),
    }
}

/// `bots.getAdminedBots`: bots this account owns, as
/// `(id, access_hash, username)`.
pub async fn mtproto_admined_bots(
    client: &grammers_client::Client,
) -> InlineResult<Vec<(i64, Option<i64>, Option<String>)>> {
    let users = client
        .invoke(&tl::functions::bots::GetAdminedBots {})
        .await
        .map_err(mtproto_error)?;
    Ok(users.iter().filter_map(tl_user_identity).collect())
}

/// Create the bot via MTProto `bots.createBot` with @BotFather as the
/// manager bot, then export its token. No dialog needed when the server
/// accepts it; callers fall back to [`create_bot_via_botfather`].
pub async fn create_bot_via_mtproto(
    client: &grammers_client::Client,
    display_name: &str,
    username: &str,
) -> BotProvisionResult {
    let username = match validate_bot_username(username) {
        Ok(u) => u,
        Err(e) => return BotProvisionResult::err(e.to_string(), true),
    };
    match mtproto_check_bot_username(client, &username).await {
        Ok(true) => {}
        Ok(false) => {
            return BotProvisionResult::err(
                format!("USERNAME_OCCUPIED: @{username} is already taken"),
                true,
            );
        }
        Err(_) => {} // check is advisory; createBot gives the real answer
    }
    let manager = match resolve_botfather(client).await {
        Ok(peer_ref) => TlInputUser::from(peer_ref),
        Err(e) => return BotProvisionResult::err(e.to_string(), true),
    };
    let created = client
        .invoke(&tl::functions::bots::CreateBot {
            via_deeplink: false,
            name: display_name.to_string(),
            username: username.clone(),
            manager_id: manager,
        })
        .await;
    let created = match created {
        Ok(user) => user,
        Err(error) => {
            let mapped = mtproto_error(error);
            let text = mapped.to_string();
            if text.contains("TOO_MUCH") || text.contains("BOT_LIMIT") {
                return BotProvisionResult::err("BOT_LIMIT", false);
            }
            return BotProvisionResult::err(text, true);
        }
    };
    let Some((id, access_hash, actual_username)) = tl_user_identity(&created) else {
        return BotProvisionResult::err("bots.createBot returned no bot user", true);
    };
    match mtproto_export_bot_token(client, input_user(id, access_hash), false).await {
        Ok(token) => BotProvisionResult::ok(
            token,
            actual_username.unwrap_or(username),
            true,
        ),
        Err(e) => BotProvisionResult::err(
            format!("bot created but token export failed: {e}"),
            true,
        ),
    }
}

/// MTProto `bots.setBotInfo` (owner session): about + description.
/// Inline placeholder/feedback are not exposed here — see
/// [`configure_bot_via_botfather`].
pub async fn configure_bot_via_mtproto(
    client: &grammers_client::Client,
    bot: TlInputUser,
) -> InlineResult<bool> {
    client
        .invoke(&tl::functions::bots::SetBotInfo {
            bot: Some(bot),
            lang_code: String::new(),
            name: None,
            about: Some("MCUB inline assistant".to_string()),
            description: Some("MCUB inline bot for automation".to_string()),
        })
        .await
        .map_err(mtproto_error)
}

// --- BotFather dialog over MTProto -------------------------------------------

async fn botfather_send(
    client: &grammers_client::Client,
    botfather: grammers_session::types::PeerRef,
    text: &str,
) -> InlineResult<i32> {
    let message = client
        .send_message(botfather, text)
        .await
        .map_err(mtproto_error)?;
    Ok(message.id())
}

/// Incoming BotFather messages with id > `since_id`, oldest first.
async fn botfather_replies_since(
    client: &grammers_client::Client,
    botfather: grammers_session::types::PeerRef,
    since_id: i32,
    limit: usize,
) -> InlineResult<Vec<(i32, String)>> {
    let mut iter = client.iter_messages(botfather).limit(limit);
    let mut replies = Vec::new();
    loop {
        match iter.next().await {
            Ok(Some(message)) => {
                if message.id() <= since_id {
                    break;
                }
                if !message.outgoing() {
                    replies.push((message.id(), message.text().to_string()));
                }
            }
            Ok(None) => break,
            Err(error) => return Err(mtproto_error(error)),
        }
    }
    replies.reverse();
    Ok(replies)
}

/// Poll for the next BotFather reply after `since_id` (1.5 s interval,
/// like the original); `Ok(None)` on timeout.
pub async fn botfather_wait_reply(
    client: &grammers_client::Client,
    botfather: grammers_session::types::PeerRef,
    since_id: i32,
    timeout_secs: u64,
) -> InlineResult<Option<(i32, String)>> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_secs);
    loop {
        let replies = botfather_replies_since(client, botfather, since_id, 8).await?;
        if let Some(reply) = replies.into_iter().next() {
            return Ok(Some(reply));
        }
        if tokio::time::Instant::now() >= deadline {
            return Ok(None);
        }
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
}

/// One BotFather dialog step (MCUB-fork testing 9402bc6
/// `_send_botfather_step`): send, then wait for a FRESH incoming
/// reply (id > sent id, never our own message) before advancing.
/// A classified rejection (bot limit / invalid / already taken),
/// an unexpected prompt, or a timeout stops the dialog — the next
/// step is never sent into the wrong prompt. `Ok(reply_id)` on the
/// expected prompt; `Err(reason)` where reason is "BOT_LIMIT" or a
/// human-readable stop reason (reply text itself is not echoed:
/// it may carry a token).
async fn botfather_send_step(
    client: &grammers_client::Client,
    botfather: grammers_session::types::PeerRef,
    text: &str,
    prompt_kind: Option<&str>,
    timeout_secs: u64,
) -> Result<i32, String> {
    let sent_id = botfather_send(client, botfather, text)
        .await
        .map_err(|e| e.to_string())?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_secs);
    loop {
        let replies = botfather_replies_since(client, botfather, sent_id, 8)
            .await
            .map_err(|e| e.to_string())?;
        if !replies.is_empty() {
            let last_id = replies.iter().map(|(id, _)| *id).max().unwrap_or(sent_id);
            let response = replies
                .iter()
                .map(|(_, text)| text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            if let Some(kind) = botfather_error_kind(&response) {
                return Err(if kind == "BOT_LIMIT" {
                    "BOT_LIMIT".to_string()
                } else {
                    "BotFather rejected the request".to_string()
                });
            }
            if let Some(kind) = prompt_kind {
                if !botfather_prompt_matches(kind, &response) {
                    return Err("Unexpected BotFather prompt".to_string());
                }
            }
            return Ok(last_id);
        }
        if tokio::time::Instant::now() >= deadline {
            return Err("Timed out waiting for BotFather response".to_string());
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// Original `_create_via_botfather`: `/newbot` → display name → username,
/// then wait for the token reply. Only messages after the username was
/// sent are considered, so old "Done!" replies are never picked up.
/// Each step is gated on BotFather's fresh reply matching the
/// expected prompt (testing 9402bc6); a limit/rejection/desync
/// stops provisioning instead of blindly continuing.
pub async fn create_bot_via_botfather(
    client: &grammers_client::Client,
    display_name: &str,
    username: &str,
    timeout_secs: u64,
    step_timeout_secs: u64,
) -> BotProvisionResult {
    let username = match validate_bot_username(username) {
        Ok(u) => u,
        Err(e) => return BotProvisionResult::err(e.to_string(), true),
    };
    let botfather = match resolve_botfather(client).await {
        Ok(peer) => peer,
        Err(e) => return BotProvisionResult::err(e.to_string(), true),
    };
    let flow: InlineResult<BotProvisionResult> = async {
        for (message, prompt) in
            [("/newbot", "name"), (display_name, "username")]
        {
            if let Err(reason) = botfather_send_step(
                client,
                botfather,
                message,
                Some(prompt),
                step_timeout_secs,
            )
            .await
            {
                let manual = reason != "BOT_LIMIT";
                return Ok(BotProvisionResult::err(reason, manual));
            }
        }
        let username_msg_id = botfather_send(client, botfather, &username).await?;
        // _wait_for_bot_token: poll fresh replies until token+username,
        // a classified error, or the overall timeout.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_secs);
        let mut seen_id = username_msg_id;
        loop {
            let replies = botfather_replies_since(client, botfather, seen_id, 8).await?;
            for (id, text) in replies {
                seen_id = seen_id.max(id);
                if let Some(kind) = botfather_error_kind(&text) {
                    if kind == "BOT_LIMIT" {
                        return Ok(BotProvisionResult::err("BOT_LIMIT", false));
                    }
                    // A rejection with no token in it ends the flow; a
                    // "Done!" text never contains sorry/invalid/error.
                    // Reply text is not echoed (may carry a token).
                    if parse_botfather_token_reply(&text).is_none() {
                        return Ok(BotProvisionResult::err(
                            "BotFather rejected the request",
                            true,
                        ));
                    }
                }
                if let Some((token, actual_username)) = parse_botfather_token_reply(&text) {
                    // A token for a different bot than requested means
                    // the dialog desynced; never adopt it silently.
                    if let Some(actual) = &actual_username {
                        if !actual.eq_ignore_ascii_case(&username) {
                            return Ok(BotProvisionResult::err(
                                "BotFather returned a different bot username",
                                true,
                            ));
                        }
                    }
                    return Ok(BotProvisionResult::ok(
                        token,
                        actual_username.unwrap_or_else(|| username.clone()),
                        true,
                    ));
                }
            }
            if tokio::time::Instant::now() >= deadline {
                return Ok(BotProvisionResult::err(
                    "Timed out waiting for BotFather response",
                    true,
                ));
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }
    .await;
    match flow {
        Ok(result) => result,
        Err(error) => BotProvisionResult::err(error.to_string(), true),
    }
}

/// Original `_configure_bot_via_botfather`: description + `/setinline`
/// placeholder + `/setinlinefeedback` Enabled, waiting for BotFather's
/// fresh reply after every step. A rejection or step timeout stops
/// the sequence (testing 9402bc6) instead of sending the remaining
/// steps into a desynced dialog; the caller treats configure as
/// best-effort.
pub async fn configure_bot_via_botfather(
    client: &grammers_client::Client,
    username: &str,
    step_timeout_secs: u64,
) -> InlineResult<()> {
    let botfather = resolve_botfather(client).await?;
    for step in botfather_configure_steps(username) {
        botfather_send_step(client, botfather, &step, None, step_timeout_secs)
            .await
            .map_err(InlineError::Transport)?;
    }
    Ok(())
}

/// Universal provisioning (`provision_bot`): auto creates via
/// `bots.createBot` with BotFather-dialog fallback, manual/config
/// validate the given token. With `configure`, Bot API profile/commands
/// are set and — when a user client is available — the BotFather
/// inline/feedback steps run too. Persisting credentials is left to the
/// caller, which owns the config.
pub async fn provision_bot(
    user_client: Option<&grammers_client::Client>,
    options: ProvisionOptions,
) -> BotProvisionResult {
    let mut result = match options.mode {
        ProvisionMode::Config => {
            let Some(token) = options.token.clone().filter(|t| !t.is_empty()) else {
                let mut result = BotProvisionResult::err("Token is not configured", true);
                result.message = "No bot token in config".to_string();
                return result;
            };
            bot_identity(&token).await
        }
        ProvisionMode::Manual => {
            let Some(token) = options.token.clone().filter(|t| !t.is_empty()) else {
                return BotProvisionResult::err("Token is required for manual mode", true);
            };
            // Username mismatch is only a warning in the original; the
            // getMe username wins.
            bot_identity(&token).await
        }
        ProvisionMode::Auto => {
            let Some(client) = user_client else {
                return BotProvisionResult::err(
                    "BotFather client is required for auto mode",
                    true,
                );
            };
            let requested = match &options.username {
                Some(username) => match validate_bot_username(username) {
                    Ok(u) => u,
                    Err(e) => return BotProvisionResult::err(e.to_string(), true),
                },
                None => generate_bot_username(),
            };
            let mut created: Option<BotProvisionResult> = None;
            // Reuse an existing admined bot with this username first.
            if options.reuse_admined && options.username.is_some() {
                if let Ok(admined) = mtproto_admined_bots(client).await {
                    if let Some((id, access_hash, _)) = admined.iter().find(|(_, _, name)| {
                        name.as_deref()
                            .map(|n| n.eq_ignore_ascii_case(&requested))
                            .unwrap_or(false)
                    }) {
                        if let Ok(token) =
                            mtproto_export_bot_token(client, input_user(*id, *access_hash), false)
                                .await
                        {
                            created = Some(BotProvisionResult::ok(token, requested.clone(), false));
                        }
                    }
                }
            }
            if created.is_none() && options.prefer_mtproto_create {
                let attempt =
                    create_bot_via_mtproto(client, &options.display_name, &requested).await;
                if attempt.success
                    || attempt.error.as_deref() == Some("BOT_LIMIT")
                    || attempt
                        .error
                        .as_deref()
                        .map(|e| e.starts_with("USERNAME_OCCUPIED"))
                        .unwrap_or(false)
                {
                    created = Some(attempt);
                }
                // Any other MTProto failure falls through to the dialog.
            }
            match created {
                Some(result) => result,
                None => {
                    create_bot_via_botfather(
                        client,
                        &options.display_name,
                        &requested,
                        options.timeout_secs,
                        options.step_timeout_secs,
                    )
                    .await
                }
            }
        }
    };

    if !result.success {
        return result;
    }
    let (Some(token), Some(username)) = (result.token.clone(), result.username.clone()) else {
        return BotProvisionResult::err("Provisioning finished without token/username", true);
    };
    if options.configure {
        let _ = configure_inline_bot_api(&token).await;
        if let Some(client) = user_client {
            // /setinline + /setinlinefeedback have no API; BotFather only.
            let _ = configure_bot_via_botfather(client, &username, options.step_timeout_secs).await;
        }
    }
    result.message = if result.created {
        format!("Bot @{username} created and configured")
    } else {
        format!("Bot @{username} configured")
    };
    result
}

impl InlineBot {
    /// Provision this inline bot (see [`provision_bot`]) and adopt the
    /// resulting token/username.
    pub async fn provision(
        &mut self,
        user_client: Option<&grammers_client::Client>,
        options: ProvisionOptions,
    ) -> BotProvisionResult {
        let result = provision_bot(user_client, options).await;
        if result.success {
            if let Some(token) = &result.token {
                self.token = token.clone();
            }
            if result.username.is_some() {
                self.username = result.username.clone();
            }
        }
        result
    }

    /// Bot API profile/commands configure for the current token.
    pub async fn configure_api(&self) -> bool {
        configure_inline_bot_api(&self.token).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn button_json_all_kinds() {
        let cb = InlineButton::callback("OK", "data1")
            .with_style(ButtonStyle::Success)
            .with_emoji("5204110240752110921");
        let j = cb.to_json();
        assert_eq!(j["text"], "OK");
        assert_eq!(j["callback_data"], "data1");
        assert_eq!(j["style"], "success");
        assert_eq!(j["icon_custom_emoji_id"], "5204110240752110921");

        assert_eq!(
            InlineButton::url("Site", "https://example.com").to_json()["url"],
            "https://example.com"
        );
        assert_eq!(
            InlineButton::switch_inline("Go", "q").to_json()["switch_inline_query"],
            "q"
        );
        assert_eq!(
            InlineButton::input("Fill", "q").to_json()["switch_inline_query_current_chat"],
            "q"
        );
        assert_eq!(
            InlineButton::copy("Copy", "abc").to_json()["copy_text"]["text"],
            "abc"
        );
        // Link style is rich-only: omitted from Bot API JSON.
        let link = InlineButton::url("L", "https://example.com").with_style(ButtonStyle::Link);
        assert!(link.to_json().get("style").is_none());
    }

    #[test]
    fn button_from_dict_shapes() {
        let mcub = json!({"text": "A", "type": "callback", "data": "x", "style": "primary"});
        let b = InlineButton::from_json(&mcub).unwrap();
        assert_eq!(b.callback_data(), Some("x"));
        assert_eq!(b.style, Some(ButtonStyle::Primary));

        let hikka = json!({"text": "B", "input": "hello"});
        assert_eq!(
            InlineButton::from_json(&hikka).unwrap().kind,
            ButtonKind::SwitchInline {
                query: "hello".into(),
                current_chat: true
            }
        );

        let bot_api = json!({"text": "C", "switch_inline_query": "q", "icon_custom_emoji_id": "42"});
        let b = InlineButton::from_json(&bot_api).unwrap();
        assert_eq!(b.emoji_id.as_deref(), Some("42"));

        let copy = json!({"text": "D", "copy_text": {"text": "zzz"}});
        assert_eq!(
            InlineButton::from_json(&copy).unwrap().kind,
            ButtonKind::CopyText { text: "zzz".into() }
        );

        let kb = parse_buttons_json(
            r#"[[{"text":"1","type":"url","url":"https://e.com"}],{"text":"2","data":"d"}]"#,
        )
        .unwrap();
        assert_eq!(kb.rows.len(), 2);
        assert_eq!(kb.callback_datas(), vec!["d"]);
    }

    #[test]
    fn button_validation() {
        assert!(InlineButton::callback("x", "").validate().is_err());
        assert!(InlineButton::callback("x", "y".repeat(65)).validate().is_err());
        assert!(InlineButton::callback("x", "y".repeat(64)).validate().is_ok());
        assert!(InlineButton::url("x", "http://e.com").validate().is_err());
        assert!(InlineButton::url("x", "tg://resolve?domain=x").validate().is_ok());
    }

    #[test]
    fn rich_render_and_validate() {
        let rows = vec![RichButtonRow::new(vec![
            RichButton::callback("Yes", "tok1").with_style(ButtonStyle::Success),
            RichButton {
                text: "Site".into(),
                kind: RichButtonKind::Url {
                    url: "https://example.com".into(),
                },
                style: Some(ButtonStyle::Link),
            },
        ])];
        let html = render_rich_buttons(&rows).unwrap();
        assert_eq!(
            html,
            "<tg-button-row align=\"center\">\
             <tg-button type=\"callback_data\" data=\"tok1\" style=\"success\">Yes</tg-button>\
             <tg-button type=\"url\" url=\"https://example.com\" style=\"link\">Site</tg-button>\
             </tg-button-row>"
        );
        assert!(append_rich_buttons("<p>hi</p>", &rows)
            .unwrap()
            .starts_with("<p>hi</p>\n<tg-button-row"));
        let too_many = RichButtonRow::new(
            (0..9)
                .map(|i| RichButton::callback("b", format!("t{i}")))
                .collect(),
        );
        assert!(too_many.validate().is_err());
        assert!(RichButton::callback("", "x").validate().is_err());
        assert!(RichButton::callback("x", "").validate().is_err());
    }

    #[test]
    fn parse_rich_form_extracts_buttons() {
        let html = "<p><b>Title</b> &amp; text</p>\n\
            <tg-button-row align=\"left\">\
            <tg-button type=\"callback_data\" data=\"yes\" style=\"primary\">Yes</tg-button>\
            <tg-button type=\"url\" url=\"https://example.com\">Site</tg-button>\
            </tg-button-row>\n\
            <tg-button type=\"switch_inline_query_current_chat\" query=\"q1\">Fill</tg-button>";
        let form = parse_rich_form(html);
        // Only the row becomes keyboard; the standalone inline
        // tg-button keeps its label in the text (man module names).
        assert_eq!(form.rich_rows.len(), 1);
        assert_eq!(form.rich_rows[0].align, RichAlign::Left);
        assert_eq!(form.keyboard.rows.len(), 1);
        assert_eq!(form.keyboard.rows[0][0].callback_data(), Some("yes"));
        assert_eq!(form.keyboard.rows[0][0].style, Some(ButtonStyle::Primary));
        assert!(!form.text_html.contains("tg-button"));
        assert!(form.text_html.contains("Fill"), "{}", form.text_html);
        assert_eq!(form.plain_text, "Title & text\n\nFill");
        // Man line: module name survives as text, not an empty slot.
        let man = parse_rich_form(
            "<p>▫️ <tg-button type=\"callback\" style=\"success\" \
             data=\"man_open_tester\">tester</tg-button>: <code>.ping</code></p>");
        assert!(man.text_html.contains("tester"), "{}", man.text_html);
        assert!(man.plain_text.contains("tester: .ping"), "{}", man.plain_text);
        // Round-trip: rendering the parsed rows reproduces the markup.
        let rendered = render_rich_buttons(&form.rich_rows).unwrap();
        assert!(rendered.contains("align=\"left\""));
        assert!(rendered.contains("data=\"yes\""));
    }

    #[test]
    fn html_plain_and_emoji() {
        assert_eq!(
            html_to_plain("<blockquote>a<br>b</blockquote><p>c &lt;d&gt;</p>"),
            "a\nb\nc <d>"
        );
        let ids = extract_premium_emoji_ids(
            "<tg-emoji emoji-id=\"123\">x</tg-emoji> <a href=\"tg://emoji?id=456\">y</a>",
        );
        assert_eq!(ids, vec!["123", "456"]);
        assert_eq!(escape_html("<a>&"), "&lt;a&gt;&amp;");
    }

    #[test]
    fn rich_html_converts_to_bot_safe_html() {
        // The man/cfg shape that used to ship raw: details/summary/p/
        // tg-pill/cite/footer + href premium emoji.
        let rich = "<p><a href=\"tg://emoji?id=5332762073388578651\">🎮</a>  \
            <tg-pill style=\"danger\">System modules</tg-pill>: <code>18</code></p>\n\
            <details><summary>System</summary>\n\
            <p>▫️ <tg-button type=\"callback\" data=\"man_open_tester\">tester</tg-button>: \
            <code>.ping</code>, <code>.logs</code> (+2)</p>\n</details>\n\
            <blockquote expandable><i>No description</i><cite>Описание</cite></blockquote>\n\
            <footer><mark>note</mark></footer>";
        let out = bot_safe_html(rich, 4096);
        assert!(!out.contains("<details"), "{out}");
        assert!(!out.contains("<summary"), "{out}");
        assert!(!out.contains("<p>"), "{out}");
        assert!(!out.contains("tg-pill"), "{out}");
        assert!(!out.contains("tg-button"), "{out}");
        assert!(!out.contains("href=\"tg://emoji"), "{out}");
        assert!(out.contains("<tg-emoji emoji-id=\"5332762073388578651\">🎮</tg-emoji>"), "{out}");
        assert!(out.contains("<blockquote expandable><b>System</b>"), "{out}");
        assert!(out.contains("<code>.ping</code>"), "{out}");
        assert!(out.contains("Описание"), "{out}");
        // Article built from rich text carries no raw rich tags.
        let article = article_result("form_x", "Inline Form", rich, None, Some("HTML"), None);
        let text = article["input_message_content"]["message_text"].as_str().unwrap();
        assert!(!text.contains("<details"), "{text}");
        // Parse-error retry payload is plain, not raw HTML.
        let plain = plainify_inline_results(&json!([article]));
        let text = plain[0]["input_message_content"]["message_text"].as_str().unwrap();
        assert!(!text.contains('<'), "{text}");
        assert!(plain[0]["input_message_content"].get("parse_mode").is_none());
        // Nested blockquote/details never nest quotes.
        let nested = rich_html_to_plain_html(
            "<blockquote>a<details><summary>s</summary>b</details></blockquote>");
        assert_eq!(nested.matches("<blockquote").count(), 1, "{nested}");
        // Unclosed tags are closed, stray '<' escaped.
        assert_eq!(rich_html_to_plain_html("<b>x < y"), "<b>x &lt; y</b>");
        // Self-closing br must not pop the enclosing <b>.
        assert_eq!(rich_html_to_plain_html("<b>x<br/>y</b>"), "<b>x\ny</b>");
        // pre+language emits <code> once and closes both.
        assert_eq!(
            rich_html_to_plain_html(
                "<pre class=\"language-rust\"><code>fn main() {}</code></pre>"),
            "<pre><code class=\"language-rust\">fn main() {}</code></pre>");
        // Exotic href schemes drop the link, keep the text.
        assert_eq!(
            rich_html_to_plain_html("<a href=\"javascript:alert(1)\">x</a>"),
            "x");
    }

    #[test]
    fn inline_message_id_roundtrip() {
        let id64 = InlineMessageId::new(2, Some(12345), 678, -987654321);
        assert_eq!(id64.serialize(), "2:12345:678:-987654321");
        assert_eq!(InlineMessageId::parse("2:12345:678:-987654321"), Some({
            let mut expected = id64;
            expected.peer_id = Some(12345);
            expected
        }));

        let id32 = InlineMessageId::new(4, None, 42, 111);
        assert_eq!(id32.serialize(), "4:42:111");
        assert_eq!(InlineMessageId::parse("4:42:111"), Some(id32));

        // Bot API base64: "<iiiq" dc, msg, peer, access_hash.
        let encoded = id64.encode_bot_api().unwrap();
        let decoded = InlineMessageId::parse(&encoded).unwrap();
        assert_eq!(decoded.dc_id, 2);
        assert_eq!(decoded.id, 678);
        assert_eq!(decoded.owner_id, Some(12345));
        assert_eq!(decoded.access_hash, -987654321);
        assert_eq!(decoded.encode_bot_api().unwrap(), encoded);

        assert!(is_inline_message_id(&encoded));
        assert!(!is_inline_message_id("not an id!!"));
        assert_eq!(InlineMessageId::parse("1:2"), None);
    }

    #[test]
    fn callback_data_parsing() {
        let d = parse_callback_data("show_tb:abc123");
        assert_eq!(d.prefix, "show_tb");
        assert_eq!(d.arg(0), Some("abc123"));
        assert_eq!(d.service(), Some(ServiceCallback::ShowTraceback));
        assert_eq!(
            parse_callback_data("why_inline:tok").service(),
            Some(ServiceCallback::InlineDenial)
        );
        assert!(parse_callback_data(&"a".repeat(32)).is_token());
        assert!(!parse_callback_data("close").is_token());
        assert_eq!(
            make_callback_data("gallery", &["id1", "next"]).unwrap(),
            "gallery:id1:next"
        );
        assert!(make_callback_data("x", &[&"y".repeat(64)]).is_err());
    }

    #[test]
    fn allow_user_rules() {
        assert!(AllowUser::all().allows(7));
        assert!(AllowUser::only(7).allows(7));
        assert!(!AllowUser::only(7).allows(8));
        assert!(AllowUser::list(vec![1, 2]).allows(2));
        assert!(!AllowUser::Nobody.allows(1));
        // Owner always allowed on a form, others need the list.
        let form = FormSession::new("t").with_owner(10);
        assert!(form.allows(10));
        assert!(!form.allows(11));
        let form = form.with_allow(AllowUser::only(11));
        assert!(form.allows(11));
    }

    #[test]
    fn form_store_lifecycle() {
        let store = FormStore::new();
        let kb = InlineKeyboard::new().row(vec![InlineButton::callback("Go", "go_data")]);
        let id = store.create_form("hello", Some(kb), Some(10), AllowUser::Nobody, 3600);
        assert!(id.starts_with("form_") && id.len() == 21);
        let session = store.get(&id).unwrap();
        assert_eq!(session.text, "hello");
        assert_eq!(store.find_by_callback("go_data").unwrap().id, id);
        let result = session.to_inline_result();
        assert_eq!(result["type"], "article");
        assert_eq!(result["id"], id);
        assert_eq!(
            result["reply_markup"]["inline_keyboard"][0][0]["callback_data"],
            "go_data"
        );

        // Expired forms disappear.
        let mut old = FormSession::new("old").with_ttl(1);
        old.created_at = unix_now() - 10;
        let old_id = store.create(old);
        assert!(store.get(&old_id).is_none());

        // Edit-in-place target resolution.
        store.set_inline_message_id(&id, "AgAA_inline");
        assert_eq!(
            store.get(&id).unwrap().edit_target(),
            Some(EditTarget::InlineMessage("AgAA_inline".into()))
        );
        assert!(store.remove(&id).is_some());
        assert!(store.get(&id).is_none());
    }

    #[test]
    fn form_store_persists_across_restart() {
        let path = std::env::temp_dir().join(format!(
            "rcub_forms_test_{}.json", std::process::id()));
        let id = {
            let store = FormStore::with_file(Some(path.clone()));
            let kb = InlineKeyboard::new()
                .row(vec![InlineButton::callback("Cfg", "cfg_menu")]);
            let id = store.create_form(
                "cfg form", Some(kb), Some(10), AllowUser::only(10), 3600);
            store.set_inline_message_id(&id, "inline_after_restart");
            id
        };
        // New process: form + callback + edit target restored.
        let store = FormStore::with_file(Some(path.clone()));
        let session = store.get(&id).expect("form restored");
        assert_eq!(session.text, "cfg form");
        assert_eq!(store.find_by_callback("cfg_menu").unwrap().id, id);
        assert_eq!(session.edit_target(),
            Some(EditTarget::InlineMessage("inline_after_restart".into())));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn inline_offset_persists_across_restart() {
        let path = std::env::temp_dir().join(format!(
            "rcub_offset_test_{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        // No file yet: fresh poll from 0.
        assert_eq!(load_persisted_offset(&path, 777), 0);
        save_persisted_offset(&path, 777, 12345);
        // Same bot after restart: resume, no replayed batch.
        assert_eq!(load_persisted_offset(&path, 777), 12345);
        // Different bot: its update ids are unrelated, start fresh.
        assert_eq!(load_persisted_offset(&path, 888), 0);
        // Garbage never wedges polling.
        std::fs::write(&path, "junk").unwrap();
        assert_eq!(load_persisted_offset(&path, 777), 0);
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn poll_bounded_times_out_instead_of_hanging_loop() {
        // A wedged MTProto answer must surface as None (fallback),
        // not block getUpdates forever.
        let hung = poll_bounded(
            Duration::from_millis(20),
            std::future::pending::<()>(),
        )
        .await;
        assert!(hung.is_none());
        let done = poll_bounded(Duration::from_secs(5), async { 42 }).await;
        assert_eq!(done, Some(42));
    }

    #[cfg(unix)]
    #[test]
    fn random_i64_never_collapses_to_one() {
        // Regression: i64 hex parse failed for top nibble >= 8 and
        // unwrap_or(1) made ~half of random_ids equal to 1, causing
        // RANDOM_ID_DUPLICATE on form sends.
        let ids: std::collections::HashSet<i64> =
            (0..1000).map(|_| random_i64()).collect();
        assert!(ids.len() > 990, "random_ids repeat: {}", ids.len());
        assert!(!ids.contains(&0));
    }

    #[test]
    fn kill_bot_api_children_kills_registered_child() {
        // The restart path must kill the in-flight getUpdates curl
        // by syscall, without relying on an external `kill` binary.
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .expect("spawn sleep");
        curl_pid_register(child.id());
        kill_bot_api_children();
        let status = child.wait().expect("wait sleep");
        assert!(!status.success(), "sleep should have been killed");
    }

    #[tokio::test]
    async fn form_wait_inline_id() {
        let store = Arc::new(FormStore::new());
        let id = store.create_form("t", None, None, AllowUser::all(), 60);
        let rx = store.wait_inline_id(&id);
        let store2 = Arc::clone(&store);
        let id2 = id.clone();
        tokio::spawn(async move {
            store2.set_inline_message_id(&id2, "inline42");
        });
        assert_eq!(rx.await.unwrap(), "inline42");
        // Already known: resolves immediately.
        assert_eq!(store.wait_inline_id(&id).await.unwrap(), "inline42");
    }

    #[test]
    fn registries() {
        let shared = InlineShared::new();
        shared
            .inline_handlers
            .register("Catalog", Some("loader"), "browse modules");
        let (info, args) = shared
            .inline_handlers
            .match_query("catalog page 2")
            .unwrap();
        assert_eq!(info.pattern, "catalog");
        assert_eq!(args, "page 2");
        shared.inline_handlers.unregister_module("loader");
        assert!(shared.inline_handlers.match_query("catalog").is_none());

        let btn = shared.callbacks.make_button(
            "Save",
            "settings_save",
            json!({"id": 5}),
            AllowUser::only(10),
            Some(10),
            900,
        );
        let token = btn.callback_data().unwrap().to_string();
        assert_eq!(token.len(), 32);
        let entry = shared.callbacks.resolve(&token).unwrap();
        assert_eq!(entry.handler, "settings_save");
        assert_eq!(entry.args["id"], 5);
        assert!(entry.allows(10));
        assert!(!entry.allows(11));

        // Expired entries resolve to nothing.
        let dead = shared.callbacks.register(
            "deadtoken",
            "h",
            Value::Null,
            AllowUser::all(),
            None,
            None,
            1,
        );
        shared.callbacks.entries.lock().unwrap().get_mut(&dead).unwrap().expires_at =
            Some(unix_now() - 1);
        assert!(shared.callbacks.resolve(&dead).is_none());
    }

    #[test]
    fn parse_updates() {
        let shared = InlineShared::new();
        shared.inline_handlers.register("ping", None, "ping");
        let update = json!({
            "update_id": 1,
            "inline_query": {
                "id": "q1", "from": {"id": 10, "username": "emy"},
                "query": "ping now", "offset": ""
            }
        });
        match parse_update(&update, Some(&shared)).unwrap() {
            InlineEvent::InlineQuery(q) => {
                assert_eq!(q.from_id, 10);
                assert_eq!(q.handler.as_deref(), Some("ping"));
                assert_eq!(q.args, "now");
            }
            other => panic!("unexpected {other:?}"),
        }

        let token = shared.callbacks.register(
            "",
            "save",
            json!([1, 2]),
            AllowUser::all(),
            None,
            None,
            60,
        );
        let update = json!({
            "update_id": 2,
            "callback_query": {
                "id": "c1", "from": {"id": 10}, "data": token,
                "inline_message_id": "AgAA",
                "message": {"message_id": 7, "chat": {"id": -100}}
            }
        });
        match parse_update(&update, Some(&shared)).unwrap() {
            InlineEvent::CallbackQuery(c) => {
                assert_eq!(c.handler.as_deref(), Some("save"));
                assert_eq!(c.handler_args, json!([1, 2]));
                assert_eq!(c.chat_id, Some(-100));
                assert_eq!(c.inline_message_id.as_deref(), Some("AgAA"));
            }
            other => panic!("unexpected {other:?}"),
        }

        let update = json!({
            "update_id": 3,
            "chosen_inline_result": {
                "result_id": "form_abc", "from": {"id": 10},
                "query": "form_abc", "inline_message_id": "AgAB"
            }
        });
        match parse_update(&update, None).unwrap() {
            InlineEvent::ChosenInlineResult(r) => assert_eq!(r.result_id, "form_abc"),
            other => panic!("unexpected {other:?}"),
        }
        assert!(parse_update(&json!({"update_id": 4}), None).is_none());
    }

    #[test]
    fn shared_form_and_callback_access() {
        let shared = InlineShared::with_owner(10);
        shared.allow_user(20);
        let kb = InlineKeyboard::new().row(vec![InlineButton::callback("Go", "go_data")]);
        let form_id = shared.create_text_form(
            "secret",
            Some(kb),
            Some(30),
            AllowUser::only(40),
            DEFAULT_MODULE_FORM_TTL,
        );
        // Admin, allowed user, owner and allow-list get the real form.
        for uid in [10, 20, 30, 40] {
            assert!(
                matches!(
                    shared.form_query_answer(&form_id, uid),
                    FormQueryAnswer::Allowed(..)
                ),
                "uid {uid}"
            );
        }
        // Stranger: denied, and the denial does not leak the form text.
        let denied = shared.form_query_answer(&form_id, 99);
        assert!(denied.is_denied());
        assert!(!denied.result().unwrap().to_string().contains("secret"));
        // Unknown form: stranger gets the same denial, admin gets NotFound.
        assert!(shared.form_query_answer("form_deadbeef", 99).is_denied());
        assert!(matches!(
            shared.form_query_answer("form_deadbeef", 10),
            FormQueryAnswer::NotFound(_)
        ));
        assert_eq!(
            shared.form_query_answer("catalog", 10),
            FormQueryAnswer::NotForm
        );

        // Button presses: form allow-list works, stranger denied, admin ok.
        assert_eq!(shared.callback_access("go_data", 40), CallbackAccess::Allowed);
        assert_eq!(shared.callback_access("go_data", 30), CallbackAccess::Allowed);
        assert_eq!(shared.callback_access("go_data", 99), CallbackAccess::Denied);
        assert_eq!(shared.callback_access("go_data", 10), CallbackAccess::Allowed);
        // Registered callback entry allow-list.
        let btn = shared.make_callback_button(
            "Save",
            "save",
            Value::Null,
            AllowUser::only(50),
            None,
            900,
        );
        let token = btn.callback_data().unwrap().to_string();
        assert_eq!(shared.callback_access(&token, 50), CallbackAccess::Allowed);
        assert_eq!(shared.callback_access(&token, 99), CallbackAccess::Denied);
        // Unknown raw data is Unknown (strict mode denies it in the loop).
        assert_eq!(shared.callback_access("raw:legacy", 99), CallbackAccess::Unknown);
        assert!(!shared.strict_callbacks());
        shared.set_strict_callbacks(true);
        assert!(shared.strict_callbacks());
    }

    #[test]
    fn bot_username_none_never_wipes_known_and_sec_form_opens() {
        // Regression: boot wiring re-set the config username after
        // modules loaded; config with token but no username wiped
        // the name getMe had filled, so send_form saw no bot, sent
        // no "Open inline form..." placeholder and every form
        // (security included) fell back to plain text.
        let shared = InlineShared::with_owner(10);
        shared.set_bot_username(Some("@sisya_12bot".into()));
        shared.set_bot_username(None);
        shared.set_bot_username(Some("  ".into()));
        assert_eq!(shared.bot_username().as_deref(), Some("sisya_12bot"));
        // Security form (owner-only allow, ttl 600 like sec_form_cmd)
        // is answered to the owner as a real inline form article,
        // not a denial / not-found plain article.
        let kb = InlineKeyboard::new()
            .row(vec![InlineButton::callback("Close", "sec_close")]);
        let form_id = shared.create_text_form(
            "Security", Some(kb), Some(10), AllowUser::only(10), 600);
        match shared.form_query_answer(&form_id, 10) {
            FormQueryAnswer::Allowed(result, _) => {
                assert_eq!(result["id"], form_id);
                assert_eq!(result["title"], "Inline Form");
            }
            other => panic!("sec form must open for owner: {other:?}"),
        }
        assert!(shared.form_query_answer(&form_id, 99).is_denied());
    }

    #[test]
    fn edited_form_inherits_security_and_ttl() {
        // PR#68 (TicTacToe): form created disable_security=True
        // (allow All) with ttl 900; player 2 presses Play, the
        // handler edits the board in place. The edited buttons
        // must keep allow All and the unit TTL, not reset to
        // owner-only / the default callback TTL.
        let shared = InlineShared::with_owner(10);
        let kb = InlineKeyboard::new()
            .row(vec![InlineButton::callback("Play", "start_btn")]);
        let form_id = shared.create_text_form(
            "Waiting for player 2",
            Some(kb),
            Some(10),
            AllowUser::all(),
            900,
        );
        shared.forms.set_inline_message_id(&form_id, "1:2:3");
        // Age the session: without TTL inheritance/restart the
        // edited board would die 100 s after the edit.
        shared.forms.update(&form_id, |s| s.created_at = unix_now() - 800);

        let board = InlineKeyboard::new()
            .row(vec![InlineButton::callback(" ", "cell_0_0")]);
        assert!(shared.forms.apply_edit(
            &form_id,
            Some("Your turn".into()),
            Some(board),
            Some(None),
            None,
            None,
        ));
        let session = shared.forms.get(&form_id).unwrap();
        assert_eq!(session.text, "Your turn");
        assert_eq!(session.allow, AllowUser::all());
        assert_eq!(session.owner_id, Some(10));
        assert_eq!(session.ttl_secs, 900);
        assert!(session.expires_at() > unix_now() + 800);
        assert_eq!(session.inline_message_id.as_deref(), Some("1:2:3"));
        // Player 2 may press the edited board; the replaced Play
        // button is no longer a known form callback.
        assert_eq!(
            shared.callback_access("cell_0_0", 20),
            CallbackAccess::Allowed
        );
        assert_eq!(
            shared.forms.find_by_callback("cell_0_0").unwrap().id,
            form_id
        );
        assert!(shared.forms.find_by_callback("start_btn").is_none());

        // Second edit (next move) inherits again, addressed by
        // inline_message_id like chosen/callback edit outputs.
        let next = InlineKeyboard::new()
            .row(vec![InlineButton::callback("X", "cell_1_1")]);
        assert!(shared.forms.apply_edit_by_inline_message_id(
            "1:2:3",
            Some("Moved".into()),
            Some(next),
            Some(None),
            None,
            None,
        ));
        assert_eq!(
            shared.callback_access("cell_1_1", 20),
            CallbackAccess::Allowed
        );
        assert_eq!(shared.forms.get(&form_id).unwrap().ttl_secs, 900);
    }

    #[test]
    fn edited_form_always_allow_and_explicit_overrides() {
        // always_allow=[friend] resolved into the form allow-list;
        // edited buttons keep the friend, strangers stay denied.
        let shared = InlineShared::with_owner(10);
        let kb = InlineKeyboard::new()
            .row(vec![InlineButton::callback("Go", "step1")]);
        let form_id = shared.create_text_form(
            "Step 1",
            Some(kb),
            Some(10),
            AllowUser::list(vec![10, 20]),
            600,
        );
        let next = InlineKeyboard::new()
            .row(vec![InlineButton::callback("Next", "step2")]);
        assert!(shared.forms.apply_edit(
            &form_id,
            Some("Step 2".into()),
            Some(next),
            Some(None),
            None,
            None,
        ));
        assert_eq!(
            shared.callback_access("step2", 20),
            CallbackAccess::Allowed
        );
        assert_eq!(
            shared.callback_access("step2", 99),
            CallbackAccess::Denied
        );

        // Text-only edit (buttons not passed) keeps the keyboard
        // and the allow-list; TTL duration is inherited.
        assert!(shared.forms.apply_edit(
            &form_id,
            Some("Step 2 (renamed)".into()),
            None,
            Some(None),
            None,
            None,
        ));
        assert_eq!(
            shared.callback_access("step2", 20),
            CallbackAccess::Allowed
        );
        assert_eq!(shared.forms.get(&form_id).unwrap().ttl_secs, 600);

        // Explicit edit override (disable_security=False resolved
        // to owner-only, new ttl) replaces the inherited values.
        let closed = InlineKeyboard::new()
            .row(vec![InlineButton::callback("Closed", "step3")]);
        assert!(shared.forms.apply_edit(
            &form_id,
            Some("Closed".into()),
            Some(closed),
            Some(None),
            Some(AllowUser::only(10)),
            Some(120),
        ));
        assert_eq!(
            shared.callback_access("step3", 20),
            CallbackAccess::Denied
        );
        assert_eq!(
            shared.callback_access("step3", 10),
            CallbackAccess::Allowed
        );
        let session = shared.forms.get(&form_id).unwrap();
        assert_eq!(session.ttl_secs, 120);
        assert!(session.expires_at() <= unix_now() + 120);

        // Explicit empty keyboard removes the buttons.
        assert!(shared.forms.apply_edit(
            &form_id,
            Some("Done".into()),
            Some(InlineKeyboard::new()),
            Some(None),
            None,
            None,
        ));
        assert!(shared.forms.get(&form_id).unwrap().keyboard.is_none());
        assert!(shared.forms.find_by_callback("step3").is_none());

        // An expired form is not resurrected by an edit.
        let mut old = FormSession::new("old")
            .with_owner(10)
            .with_allow(AllowUser::all())
            .with_ttl(60);
        old.created_at = unix_now() - 120;
        let old_id = shared.forms.create(old);
        assert!(!shared.forms.apply_edit(
            &old_id,
            Some("zombie".into()),
            None,
            None,
            None,
            None,
        ));
        assert!(shared.forms.get(&old_id).is_none());
    }

    #[test]
    fn bot_command_and_guest_parse() {
        assert_eq!(
            parse_bot_command("/start", None),
            Some(("start".into(), "".into()))
        );
        assert_eq!(
            parse_bot_command("/start@mcub_bot deep link", Some("mcub_bot")),
            Some(("start".into(), "deep link".into()))
        );
        assert_eq!(parse_bot_command("/start@other_bot", Some("mcub_bot")), None);
        assert_eq!(parse_bot_command("start", None), None);
        assert_eq!(parse_bot_command("/", None), None);

        let shared = InlineShared::new();
        shared.set_bot_username(Some("mcub_bot".into()));
        let update = json!({
            "update_id": 5,
            "message": {"message_id": 1, "chat": {"id": 10}, "from": {"id": 10},
                        "text": "/start hello"}
        });
        match parse_update(&update, Some(&shared)).unwrap() {
            InlineEvent::BotCommand(cmd) => {
                assert!(cmd.is_start());
                assert_eq!(cmd.args, "hello");
                assert_eq!(cmd.chat_id(), 10);
            }
            other => panic!("unexpected {other:?}"),
        }
        let update = json!({
            "update_id": 6,
            "message": {"message_id": 2, "chat": {"id": 10}, "from": {"id": 10},
                        "text": "just text"}
        });
        assert!(matches!(
            parse_update(&update, Some(&shared)).unwrap(),
            InlineEvent::Message(_)
        ));

        let update = json!({
            "update_id": 7,
            "guest_message": {
                "message_id": 3, "chat": {"id": -100}, "from": {"id": 77},
                "guest_query_id": "gq1",
                "guest_bot_caller_user": {"id": 77},
                "guest_bot_caller_chat": {"id": -100},
                "text": "@mcub_bot man ping"
            }
        });
        match parse_update(&update, Some(&shared)).unwrap() {
            InlineEvent::GuestQuery(g) => {
                assert_eq!(g.guest_query_id, "gq1");
                assert_eq!(g.command, "man");
                assert_eq!(g.args, "ping");
                assert_eq!(g.caller_user_id, Some(77));
                assert_eq!(g.caller_chat_id, Some(-100));
            }
            other => panic!("unexpected {other:?}"),
        }
        // Mentions inside args survive; only the bot mention is cut,
        // inner whitespace is verbatim (dispatcher.py semantics).
        assert_eq!(
            parse_guest_text("@mcub_bot hello @durov  hi\nthere", Some("mcub_bot")),
            ("hello".into(), "@durov  hi\nthere".into()));
        assert_eq!(
            parse_guest_text("hello @mcub_bot world", Some("mcub_bot")),
            ("hello".into(), "world".into()));
        assert_eq!(
            parse_guest_text("@mcub_bot .man", Some("mcub_bot")),
            (".man".into(), "".into()));
        assert_eq!(parse_guest_text("@mcub_bot", Some("mcub_bot")),
                   ("".into(), "".into()));
        assert_eq!(
            parse_guest_text("@some_bot ping @durov", None),
            ("ping".into(), "@durov".into()));
    }

    #[test]
    fn empty_keyboard_clears_buttons() {
        let target = EditTarget::InlineMessage("AgAA".into());
        // None keeps buttons (no reply_markup key at all).
        let keep = edit_message_text_params(&target, "t", Some("HTML"), None);
        assert!(!keep.contains_key("reply_markup"));
        // Some(empty) sends the explicit empty markup that removes them.
        let empty = InlineKeyboard::new();
        let clear = edit_message_text_params(&target, "t", Some("HTML"), Some(&empty));
        assert_eq!(clear["reply_markup"], json!({"inline_keyboard": []}));
        assert_eq!(
            InlineKeyboard::empty_markup_json(),
            json!({"inline_keyboard": []})
        );
        // Rows of nothing also serialize empty, not [[]].
        let hollow = InlineKeyboard::new().row(vec![]);
        assert_eq!(hollow.to_json(), json!({"inline_keyboard": []}));
    }

    #[test]
    fn rich_parser_regressions() {
        // aside + cite: own pullquote block, cite is the caption.
        let blocks = html_to_page_blocks(
            "<p>before</p><aside>quoted <b>text</b><cite>URL</cite></aside><p>after</p>",
            &[],
        )
        .unwrap();
        assert_eq!(blocks.len(), 3);
        let tl::enums::PageBlock::Pullquote(pull) = &blocks[1] else {
            panic!("expected pullquote, got {:?}", blocks[1]);
        };
        assert!(format!("{:?}", pull.text).contains("quoted"));
        assert!(format!("{:?}", pull.caption).contains("URL"));
        assert!(!format!("{:?}", pull.text).contains("URL"));

        // blockquote expandable: bare = expanded, ="false" = collapsed.
        let blocks = html_to_page_blocks(
            "<blockquote expandable>a</blockquote>\
             <blockquote expandable=\"false\">b</blockquote>\
             <blockquote>c</blockquote>",
            &[],
        )
        .unwrap();
        let collapsed: Vec<bool> = blocks
            .iter()
            .map(|b| match b {
                tl::enums::PageBlock::Blockquote(q) => q.collapsed,
                other => panic!("expected blockquote, got {other:?}"),
            })
            .collect();
        assert_eq!(collapsed, vec![false, true, false]);

        // details open="false" is closed; bare open is open.
        let blocks = html_to_page_blocks(
            "<details open=\"false\"><summary>s</summary><p>x</p></details>\
             <details open><summary>s</summary><p>y</p></details>",
            &[],
        )
        .unwrap();
        let opens: Vec<bool> = blocks
            .iter()
            .map(|b| match b {
                tl::enums::PageBlock::Details(d) => d.open,
                other => panic!("expected details, got {other:?}"),
            })
            .collect();
        assert_eq!(opens, vec![false, true]);

        // <emoji document_id> works; non-numeric tg-emoji / tg://emoji
        // degrade to alt text instead of failing the whole parse.
        let blocks = html_to_page_blocks(
            "<p><emoji document_id=\"123\">⭐</emoji> \
             <tg-emoji emoji-id=\"nope\">🔥</tg-emoji> \
             <a href=\"tg://emoji?id=nah\">💧</a> tail</p>",
            &[],
        )
        .unwrap();
        assert_eq!(blocks.len(), 1);
        let rendered = format!("{:?}", blocks[0]);
        assert!(rendered.contains("TextCustomEmoji"), "{rendered}");
        assert!(rendered.contains("123"), "{rendered}");
        assert!(rendered.contains("🔥"), "{rendered}");
        assert!(rendered.contains("💧"), "{rendered}");
        assert!(rendered.contains("tail"), "{rendered}");
    }

    #[test]
    fn result_builders_and_strip() {
        let photo = media_result(
            "id1",
            "https://e.com/p.png",
            MediaType::Photo,
            "cap",
            "Media",
            Some("HTML"),
        );
        assert_eq!(photo["type"], "photo");
        assert_eq!(photo["photo_url"], "https://e.com/p.png");
        let stripped = strip_parse_modes(&json!({
            "input_message_content": {"message_text": "x", "parse_mode": "HTML"},
            "parse_mode": "HTML"
        }));
        assert!(stripped.get("parse_mode").is_none());
        assert!(stripped["input_message_content"].get("parse_mode").is_none());
        let poll = poll_result("", "Q?", &["a", "b"], true);
        assert_eq!(poll["type"], "poll");
        assert_eq!(poll["title"], "Q?");
        assert_eq!(poll["poll"]["question"], "Q?");
        assert_eq!(poll["poll"]["options"][1]["text"], "b");
        assert_eq!(poll["poll"]["is_anonymous"], true);
        assert!(poll.get("question").is_none());
        let quiz = PollResultBuilder::new("2+2?", vec!["3".into(), "4".into()])
            .correct_option(1)
            .multiple_answers(false)
            .build();
        assert_eq!(quiz["poll"]["type"], "quiz");
        assert_eq!(quiz["poll"]["correct_option_id"], 1);
    }

    #[test]
    fn rich_form_session() {
        let session = FormSession::rich(
            "<p>Hi</p><tg-button-row><tg-button type=\"callback_data\" data=\"ok\" \
             style=\"success\">OK</tg-button></tg-button-row>",
        );
        assert!(session.rich_text.as_deref().unwrap().contains("tg-button"));
        // Page buttons stay in the rich page; keyboard is only the
        // explicit reply markup. The plain fallback merges them back.
        assert!(session.keyboard.is_none());
        assert_eq!(
            session.fallback_keyboard().unwrap().callback_datas(),
            vec!["ok"]
        );
        assert!(session.has_callback("ok"));
        assert_eq!(session.text, "<p>Hi</p>");
        // Explicit buttons + page rows: both, no duplication.
        let session = session.with_keyboard(
            InlineKeyboard::new().row(vec![InlineButton::callback("Close", "close")]),
        );
        assert_eq!(
            session.fallback_keyboard().unwrap().callback_datas(),
            vec!["close", "ok"]
        );
        let result = session.to_inline_result();
        assert_eq!(
            result["reply_markup"]["inline_keyboard"][1][0]["callback_data"],
            "ok"
        );
    }

    #[test]
    fn patch_module_rich_html_unescapes_and_downgrades() {
        let raw = "<strong>&lt;tg-emoji emoji-id=&quot;5877465816030515018&quot;&gt;🔗&lt;/tg-emoji&gt; Username</strong> | &lt;code&gt;@plenes&lt;/code&gt; &lt;script&gt;x&lt;/script&gt;";
        let premium = patch_module_rich_html(raw, true);
        assert!(premium.contains(
            "<strong><tg-emoji emoji-id=\"5877465816030515018\">🔗</tg-emoji> Username</strong> | <code>@plenes</code>"),
            "{premium}");
        assert!(premium.contains("&lt;script&gt;"), "{premium}");
        let plain = patch_module_rich_html(raw, false);
        assert!(plain.contains("<strong>🔗 Username</strong>"), "{plain}");
        assert!(!plain.contains("tg-emoji"), "{plain}");
        let href = patch_module_rich_html(
            "<a href=\"tg://emoji?id=123\">🚫</a> Status", false);
        assert_eq!(href, "🚫 Status");
    }

    #[test]
    fn rich_message_blocks_serialize_to_html_text() {
        use grammers_tl_types::{enums as e, types as t};
        let message = e::RichMessage::Message(t::RichMessage {
            rtl: false,
            part: false,
            blocks: vec![
                e::PageBlock::Paragraph(t::PageBlockParagraph {
                    text: e::RichText::TextConcat(t::TextConcat {
                        texts: vec![
                            e::RichText::TextCustomEmoji(t::TextCustomEmoji {
                                document_id: 5877465816030515018,
                                alt: "🔗".into(),
                            }),
                            e::RichText::TextPlain(t::TextPlain {
                                text: " Username".into(),
                            }),
                        ],
                    }),
                }),
                e::PageBlock::Table(t::PageBlockTable {
                    bordered: false,
                    striped: false,
                    compact: false,
                    title: e::RichText::TextEmpty,
                    rows: vec![e::PageTableRow::Row(t::PageTableRow {
                        cells: vec![e::PageTableCell::Cell(t::PageTableCell {
                            header: true,
                            align_center: false,
                            align_right: false,
                            valign_middle: false,
                            valign_bottom: false,
                            text: Some(e::RichText::TextPlain(t::TextPlain {
                                text: "@plenes".into(),
                            })),
                            colspan: None,
                            rowspan: None,
                        })],
                    })],
                }),
            ],
            photos: Vec::new(),
            documents: Vec::new(),
        });
        let html = rich_message_to_html(&message);
        assert!(html.contains(
            "<tg-emoji emoji-id=\"5877465816030515018\">🔗</tg-emoji> Username"),
            "{html}");
        assert!(html.contains("<th>@plenes</th>"), "{html}");
    }

    #[test]
    fn href_premium_emoji_all_spellings() {
        for html in [
            "<a href=\"tg://emoji?id=123\">🎮</a>",
            "<a href='tg://emoji?id=123'>🎮</a>",
            "<a class=\"x\" href = \"tg://emoji?id=123&x=1\">🎮</a>",
        ] {
            assert_eq!(
                bot_html(html),
                "<tg-emoji emoji-id=\"123\">🎮</tg-emoji>",
                "{html}"
            );
            assert_eq!(
                rich_html_to_plain_html(html),
                "<tg-emoji emoji-id=\"123\">🎮</tg-emoji>",
                "{html}"
            );
        }
        // Ordinary links untouched.
        assert_eq!(
            bot_html("<a href='https://example.com'>x</a>"),
            "<a href='https://example.com'>x</a>"
        );
    }

    #[test]
    fn rich_form_query_carries_session_for_mtproto_answer() {
        let shared = InlineShared::with_owner(10);
        let session = FormSession::rich(
            "<p><a href='tg://emoji?id=123'>🎮</a> Hi</p>             <tg-button-row><tg-button type=\"callback_data\" data=\"ok\">OK</tg-button></tg-button-row>",
        )
        .with_owner(10)
        .with_allow(AllowUser::only(10));
        let form_id = shared.create_form(session);
        match shared.form_query_answer(&form_id, 10) {
            FormQueryAnswer::Allowed(result, Some(rich)) => {
                assert!(rich.is_rich());
                assert_eq!(rich.id, form_id);
                // Bot API fallback article: premium kept, page button
                // present as keyboard, no raw tg-button markup.
                let text = result["input_message_content"]["message_text"]
                    .as_str()
                    .unwrap();
                assert!(text.contains("tg-emoji"), "{text}");
                assert!(!text.contains("tg-button"), "{text}");
                assert_eq!(
                    result["reply_markup"]["inline_keyboard"][0][0]["callback_data"],
                    "ok"
                );
            }
            other => panic!("expected rich Allowed, got {other:?}"),
        }
    }

    #[test]
    fn token_masking_and_ids() {
        assert_eq!(mask_token("123456:ABCDEF"), "123456...CDEF");
        assert_eq!(mask_token("short"), "***");
        assert_eq!(new_callback_token().len(), 32);
        assert_ne!(new_callback_token(), new_callback_token());
        let bot = InlineBot::new("123:abc", Some("@mcub_bot".into()));
        assert_eq!(bot.username.as_deref(), Some("mcub_bot"));
        assert_eq!(bot.client().masked_token(), "***");
    }

    fn rich_photo_file(id: &str, media_id: i64) -> RichFile {
        RichFile::photo(
            id,
            tl::enums::InputPhoto::Photo(tl::types::InputPhoto {
                id: media_id,
                access_hash: 42,
                file_reference: vec![1, 2, 3],
            }),
        )
    }

    fn rich_document_file(id: &str, media_id: i64) -> RichFile {
        RichFile::document(
            id,
            tl::enums::InputDocument::Document(tl::types::InputDocument {
                id: media_id,
                access_hash: 43,
                file_reference: vec![4, 5],
            }),
        )
    }

    #[test]
    fn rich_fallback_capped_at_telegram_limit() {
        assert_eq!(rich_fallback_capped("hi"), "hi");
        let long = "x".repeat(5000);
        let capped = rich_fallback_capped(&long);
        assert_eq!(capped.chars().count(), 4096);
        assert!(capped.ends_with('…'));
    }

    #[test]
    fn rich_html_to_page_blocks() {
        let html = "<h1>Title</h1>\
            <p><b>bold</b> and <i>italic</i> <a href=\"https://example.com\">link</a> \
            <tg-emoji emoji-id=\"5204110240752110921\">⭐</tg-emoji> \
            <tg-pill style='success'>ok</tg-pill></p>\
            <blockquote expandable>quote</blockquote>\
            <pre language=\"python\">print(1)</pre>\
            <hr>\
            <tg-button-row align=\"right\">\
            <tg-button type=\"callback_data\" data=\"yes\" style=\"primary\">Yes</tg-button>\
            <tg-button type=\"url\" url=\"https://example.com\">Site</tg-button>\
            </tg-button-row>";
        let blocks = html_to_page_blocks(html, &[]).unwrap();
        assert_eq!(blocks.len(), 6);
        assert!(matches!(blocks[0], tl::enums::PageBlock::Heading1(_)));
        let tl::enums::PageBlock::Paragraph(paragraph) = &blocks[1] else {
            panic!("expected paragraph, got {:?}", blocks[1]);
        };
        let rendered = format!("{:?}", paragraph.text);
        assert!(rendered.contains("TextBold"), "{rendered}");
        assert!(rendered.contains("TextItalic"), "{rendered}");
        assert!(rendered.contains("TextUrl"), "{rendered}");
        assert!(rendered.contains("TextCustomEmoji"), "{rendered}");
        // tg-pill survives as a disabled inline button (original test).
        assert!(rendered.contains("TextButton"), "{rendered}");
        assert!(rendered.contains("Disabled"), "{rendered}");
        let tl::enums::PageBlock::Blockquote(quote) = &blocks[2] else {
            panic!("expected blockquote");
        };
        // Bare `expandable` = expanded, not collapsed.
        assert!(!quote.collapsed);
        let tl::enums::PageBlock::Preformatted(pre) = &blocks[3] else {
            panic!("expected preformatted");
        };
        assert_eq!(pre.language, "python");
        assert!(matches!(blocks[4], tl::enums::PageBlock::Divider));
        let tl::enums::PageBlock::ButtonRow(row) = &blocks[5] else {
            panic!("expected button row");
        };
        assert!(row.align_right && !row.align_center);
        assert_eq!(row.buttons.len(), 2);
        let tl::enums::PageButton::Button(first) = &row.buttons[0];
        match &first.r#type {
            tl::enums::InlineButtonType::Callback(cb) => {
                assert_eq!(cb.data, b"yes");
                assert!(!cb.requires_password);
            }
            other => panic!("expected callback button, got {other:?}"),
        }
        let style = format!("{:?}", first.style);
        assert!(style.contains("bg_primary: true"), "{style}");
        validate_page_blocks(&blocks, true).unwrap();
    }

    #[test]
    fn rich_html_lists_table_details_math() {
        let html = "<ul><li><input type=\"checkbox\" checked> done</li><li>todo</li></ul>\
            <ol start=\"3\" reversed><li>third</li></ol>\
            <table bordered><caption>Cap</caption>\
            <tr><th align=\"left\">A</th><th align=\"right\">B</th></tr>\
            <tr><td colspan=\"2\">wide</td></tr></table>\
            <details open><summary>More</summary><p>hidden</p></details>\
            <p>math <tg-math>x^2</tg-math></p>\
            <tg-math-block>\\int_0^1 x dx</tg-math-block>";
        let blocks = html_to_page_blocks(html, &[]).unwrap();
        assert_eq!(blocks.len(), 6);
        let tl::enums::PageBlock::List(list) = &blocks[0] else {
            panic!("expected list");
        };
        assert_eq!(list.items.len(), 2);
        match &list.items[0] {
            tl::enums::PageListItem::Text(item) => {
                assert!(item.checkbox && item.checked);
            }
            other => panic!("expected text item, got {other:?}"),
        }
        let tl::enums::PageBlock::OrderedList(ordered) = &blocks[1] else {
            panic!("expected ordered list");
        };
        assert!(ordered.reversed);
        assert_eq!(ordered.start, Some(3));
        let tl::enums::PageBlock::Table(table) = &blocks[2] else {
            panic!("expected table");
        };
        assert!(table.bordered);
        assert_eq!(table.rows.len(), 2);
        let tl::enums::PageBlock::Details(details) = &blocks[3] else {
            panic!("expected details");
        };
        assert!(details.open);
        assert_eq!(details.blocks.len(), 1);
        assert!(matches!(blocks[5], tl::enums::PageBlock::Math(_)));
        // details paragraph counts toward the recursive total
        assert_eq!(count_page_blocks(&blocks), 7);
    }

    #[test]
    fn rich_html_media_refs() {
        let files = vec![rich_photo_file("hero", 111), rich_document_file("clip", 222)];
        let html = "<img src=\"tg://photo?id=hero\"/>\
            <a href=\"tg://video?id=clip\">Video</a>\
            <p>text</p>";
        let rich = html_to_input_rich_message(html, &files, RichOptions::default()).unwrap();
        let tl::enums::InputRichMessage::Message(message) = rich else {
            panic!("expected blocks variant");
        };
        assert_eq!(message.blocks.len(), 3);
        match &message.blocks[0] {
            tl::enums::PageBlock::Photo(photo) => assert_eq!(photo.photo_id, 111),
            other => panic!("expected photo block, got {other:?}"),
        }
        match &message.blocks[1] {
            tl::enums::PageBlock::Video(video) => assert_eq!(video.video_id, 222),
            other => panic!("expected video block, got {other:?}"),
        }
        assert_eq!(message.photos.as_ref().unwrap().len(), 1);
        assert_eq!(message.documents.as_ref().unwrap().len(), 1);

        // Unknown reference and kind mismatch are hard errors.
        assert!(html_to_page_blocks("<img src=\"tg://photo?id=nope\"/>", &files).is_err());
        assert!(html_to_page_blocks("<img src=\"tg://photo?id=clip\"/>", &files).is_err());
        // External img src cannot become a block without an upload.
        assert!(html_to_page_blocks("<img src=\"https://example.com/x.png\"/>", &[]).is_err());
    }

    #[test]
    fn rich_thinking_rejected_for_inline_only() {
        let blocks = html_to_page_blocks("<tg-thinking>hmm</tg-thinking><p>x</p>", &[]).unwrap();
        assert!(matches!(blocks[0], tl::enums::PageBlock::Thinking(_)));
        assert!(validate_page_blocks(&blocks, false).is_ok());
        let error = validate_page_blocks(&blocks, true).unwrap_err();
        assert!(error.to_string().contains("PageBlockThinking"), "{error}");
        let rich = html_to_input_rich_message(
            "<tg-thinking>hmm</tg-thinking>",
            &[],
            RichOptions::default(),
        )
        .unwrap();
        assert!(rich_inline_result("1", Some("t"), None, rich, None).is_err());
    }

    #[test]
    fn rich_build_variants_and_serialization() {
        // HTML client-parsed, Markdown server variant, prebuilt passthrough.
        let rich = build_input_rich_message(
            Some("<p>hi</p>"),
            None,
            None,
            &[],
            RichOptions {
                rtl: true,
                noautolink: false,
            },
        )
        .unwrap();
        match &rich {
            tl::enums::InputRichMessage::Message(m) => {
                assert!(m.rtl);
                assert_eq!(m.blocks.len(), 1);
            }
            other => panic!("expected blocks variant, got {other:?}"),
        }
        let md = build_input_rich_message(None, Some("# hi"), None, &[], RichOptions::default())
            .unwrap();
        assert!(matches!(md, tl::enums::InputRichMessage::Markdown(_)));
        assert!(build_input_rich_message(None, None, None, &[], RichOptions::default()).is_err());

        // Blocks serialize to TL bytes with the right constructor id.
        use grammers_tl_types::Serializable;
        let blocks = html_to_page_blocks(
            "<tg-button-row><tg-button type=\"callback_data\" data=\"x\">Go</tg-button></tg-button-row>",
            &[],
        )
        .unwrap();
        let mut bytes = Vec::new();
        blocks[0].serialize(&mut |chunk| bytes.extend_from_slice(chunk));
        assert_eq!(
            u32::from_le_bytes(bytes[0..4].try_into().unwrap()),
            0x6d64_0318 // pageBlockButtonRow
        );
    }

    #[test]
    fn rich_button_and_keyboard_to_tl() {
        let row = RichButtonRow::new(vec![
            RichButton::callback("Yes", "tok").with_style(ButtonStyle::Success),
            RichButton {
                text: "Fill".into(),
                kind: RichButtonKind::SwitchCurrent { query: "q".into() },
                style: None,
            },
        ]);
        let block = row.to_page_block().unwrap();
        let tl::enums::PageBlock::ButtonRow(row) = block else {
            panic!("expected button row");
        };
        assert!(row.align_center);
        let tl::enums::PageButton::Button(second) = &row.buttons[1];
        match &second.r#type {
            tl::enums::InlineButtonType::SwitchInline(switch) => {
                assert!(switch.same_peer);
                assert_eq!(switch.query, "q");
            }
            other => panic!("expected switch inline, got {other:?}"),
        }

        let mut keyboard = InlineKeyboard::default();
        keyboard = keyboard.row(vec![
            InlineButton::callback("OK", "data").with_style(ButtonStyle::Primary),
            InlineButton::url("Site", "https://example.com"),
        ]);
        let markup = keyboard.to_reply_markup().unwrap();
        let tl::enums::ReplyMarkup::ReplyInlineMarkup(markup) = markup else {
            panic!("expected inline markup");
        };
        assert_eq!(markup.rows.len(), 1);
        // request-contact has no inline TL type and is dropped
        let mut contact = InlineKeyboard::default();
        contact = contact.row(vec![InlineButton {
            text: "Phone".into(),
            kind: ButtonKind::RequestContact,
            style: None,
            emoji_id: None,
        }]);
        assert!(contact.to_reply_markup().is_none());
    }

    #[test]
    fn rich_media_kind_infer() {
        assert_eq!(
            RichMediaKind::infer("https://e.com/a.PNG?x=1", None),
            RichMediaKind::Photo
        );
        assert_eq!(RichMediaKind::infer("clip.mp4", None), RichMediaKind::Video);
        assert_eq!(RichMediaKind::infer("song.ogg", None), RichMediaKind::Audio);
        assert_eq!(RichMediaKind::infer("doc.pdf", None), RichMediaKind::Document);
        assert_eq!(
            RichMediaKind::infer("doc.pdf", Some(RichMediaKind::Photo)),
            RichMediaKind::Photo
        );
        assert_eq!(RichMediaKind::parse("file"), Some(RichMediaKind::Document));
    }

    #[test]
    fn inline_message_id_to_tl() {
        let id64 = InlineMessageId::parse("2:777:123:999").unwrap();
        match id64.to_tl().unwrap() {
            tl::enums::InputBotInlineMessageId::Id64(id) => {
                assert_eq!(id.dc_id, 2);
                assert_eq!(id.owner_id, 777);
                assert_eq!(id.id, 123);
                assert_eq!(id.access_hash, 999);
            }
            other => panic!("expected ID64, got {other:?}"),
        }
        let id32 = InlineMessageId::parse("2:123:999").unwrap();
        assert!(matches!(
            id32.to_tl().unwrap(),
            tl::enums::InputBotInlineMessageId::Id(_)
        ));
    }

    #[test]
    fn botfather_reply_parsing() {
        let fake_token = format!("{}:{}", 123456789, "A".repeat(35));
        let text = format!(
            "Done! Congratulations on your new bot. You will find it at t.me/mcub_test_bot. \
             Use this token to access the HTTP API: {fake_token}"
        );
        let (token, username) = parse_botfather_token_reply(&text).unwrap();
        assert_eq!(token, fake_token);
        assert_eq!(username.as_deref(), Some("mcub_test_bot"));
        assert!(is_bot_token_shape(&token));
        // No "token" mention: not a token reply.
        assert!(parse_botfather_token_reply(&format!("hello {fake_token}")).is_none());
        assert!(!is_bot_token_shape("not-a-token"));

        assert_eq!(
            botfather_error_kind("Sorry, you can't add more than 20 bots."),
            Some("BOT_LIMIT")
        );
        assert_eq!(
            botfather_error_kind("Sorry, this username is invalid."),
            Some("BOTFATHER_ERROR")
        );
        assert_eq!(botfather_error_kind("Done!"), None);
        // testing 9402bc6 phrasings.
        assert_eq!(
            botfather_error_kind("Sorry, you cannot add more than 20 bots."),
            Some("BOT_LIMIT")
        );
        assert_eq!(
            botfather_error_kind("Too many bots. Delete one of your bots first."),
            Some("BOT_LIMIT")
        );
        assert_eq!(
            botfather_error_kind("Достигнут лимит ботов"),
            Some("BOT_LIMIT")
        );
        assert_eq!(
            botfather_error_kind("Sorry, this username is already taken."),
            Some("BOTFATHER_ERROR")
        );
        assert_eq!(
            botfather_error_kind("Too many attempts, try later."),
            Some("BOTFATHER_ERROR")
        );
        // Word boundaries: substrings inside other words don't count.
        assert_eq!(botfather_error_kind("No errors were found. Done!"), None);
        // Prompt gates.
        assert!(botfather_prompt_matches(
            "name",
            "Alright, a new bot. How are we going to call it?"
        ));
        assert!(botfather_prompt_matches(
            "username",
            "Good. Now let's choose a username for your bot."
        ));
        assert!(!botfather_prompt_matches(
            "username",
            "Alright, a new bot. How are we going to call it?"
        ));
        assert!(botfather_prompt_matches("other", "anything"));
    }

    #[test]
    fn pre_send_connect_error_classification() {
        let transport = |code: i32| {
            InlineError::Transport(format!(
                "answerInlineQuery: curl exit Some({code}), body:  "
            ))
        };
        // Resolve/connect failures: request never sent, safe retry.
        assert!(is_pre_send_connect_error(&transport(6)));
        assert!(is_pre_send_connect_error(&transport(7)));
        // TLS, timeout, empty reply, recv failure: never replay.
        for code in [28, 35, 47, 52, 56, 60] {
            assert!(!is_pre_send_connect_error(&transport(code)), "{code}");
        }
        assert!(!is_pre_send_connect_error(&InlineError::Transport(
            "spawn curl: No such file".into()
        )));
        assert!(!is_pre_send_connect_error(&InlineError::Api {
            error_code: 400,
            description: "Bad Request: can't parse entities".into(),
            retry_after: None,
        }));
    }

#[test]
    fn bot_api_curl_argv_has_no_token() {
        let token = "123456:SECRETtokenSECRETtokenSECRET";
        let url = format!("https://api.telegram.org/bot{token}/getUpdates");
        let payload = r#"{"offset":1,"text":"a\"b\\c\n☁"}"#;
        let args = bot_api_curl_args(35);
        for arg in &args {
            assert!(!arg.contains(token), "token in argv: {arg}");
            assert!(!arg.contains("api.telegram.org"), "url in argv: {arg}");
            assert!(!arg.contains("offset"), "payload in argv: {arg}");
        }
        assert!(args.iter().any(|a| a == "--config"));
        // Connect timeout scales with the call budget: a 5 s
        // answerInlineQuery must not spend 10 s connecting.
        let connect_of = |args: &[String]| {
            args.windows(2)
                .find(|w| w[0] == "--connect-timeout")
                .map(|w| w[1].clone())
        };
        assert_eq!(connect_of(&bot_api_curl_args(5)).as_deref(),
                   Some("2"));
        assert_eq!(connect_of(&bot_api_curl_args(35)).as_deref(),
                   Some("8"));
        // Token and payload live only in the stdin config, escaped
        // so curl's config parser restores them byte-for-byte.
        let config = bot_api_curl_config(&url, payload);
        assert!(config.contains(&format!("url = \"{url}\"")));
        assert!(config.contains(r#"data-binary = "{\"offset\":1"#));
        assert!(config.contains(r#"a\\\"b\\\\c\\n☁"#));
    }

    #[test]
    fn bot_username_rules() {
        assert_eq!(validate_bot_username("@mcub_test_bot").unwrap(), "mcub_test_bot");
        assert!(validate_bot_username("mcub_test").is_err()); // no bot suffix
        assert!(validate_bot_username("ab_bot").is_ok());
        assert!(validate_bot_username("abot").is_err()); // too short
        assert!(validate_bot_username("bad-name_bot").is_err());
        let generated = generate_bot_username();
        assert!(generated.starts_with("mcub_") && generated.ends_with("_bot"));
        assert_eq!(validate_bot_username(&generated).unwrap(), generated);
    }

    #[test]
    fn botfather_configure_steps_exact() {
        assert_eq!(
            botfather_configure_steps("@my_inline_bot"),
            vec![
                "/setdescription",
                "@my_inline_bot",
                "I'm a bot from MCUB for inline actions.",
                "/setinline",
                "@my_inline_bot",
                "mcub@MCUB~$ ",
                "/setinlinefeedback",
                "@my_inline_bot",
                "Enabled",
            ]
        );
    }

    #[tokio::test]
    async fn provision_without_token_or_client() {
        let manual = provision_bot(
            None,
            ProvisionOptions {
                mode: ProvisionMode::Manual,
                ..ProvisionOptions::default()
            },
        )
        .await;
        assert!(!manual.success);
        assert_eq!(manual.error.as_deref(), Some("Token is required for manual mode"));

        let config = provision_bot(
            None,
            ProvisionOptions {
                mode: ProvisionMode::Config,
                ..ProvisionOptions::default()
            },
        )
        .await;
        assert!(!config.success);
        assert_eq!(config.error.as_deref(), Some("Token is not configured"));

        let auto = provision_bot(None, ProvisionOptions::default()).await;
        assert!(!auto.success);
        assert_eq!(
            auto.error.as_deref(),
            Some("BotFather client is required for auto mode")
        );
        // Debug never prints a whole token.
        let result = BotProvisionResult::ok(
            format!("{}:{}", 123456789, "B".repeat(35)),
            "mcub_test_bot".into(),
            true,
        );
        let debug = format!("{result:?}");
        assert!(!debug.contains(&"B".repeat(35)), "{debug}");
    }

}
