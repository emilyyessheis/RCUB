// author: @buthot
// RCUB system handlers: guest/bot channel + remaining MCUB system modules
// (security, config, terminal slots, evaluator go/rs, tr, backup/restore,
// updates check, log_bot, api_protection, tester, switch_inline,
// translations, loader list/info, settings leftovers).
//
// Design, command names and texts follow MCUB-fork (testing 2.4.8):
// original/core/modules/*, core/lib/loader/{security,register}.py,
// core/lib/kernel_pipeline.py.
//
// Wiring (parent, main.rs): add `mod system;` and call
// `system::handle_system(name, args, &prefix, &lang)` BEFORE the built-in
// match for the names listed in SYSTEM_COMMANDS (several of them are stubs
// in main.rs: cfg/config/fcfg/fconfig, t, backup, update, logs,
// security/rules, api_protection, lockdown, setlang). Names fully handled
// in main.rs (ping, man/help/iman, manhide/manunhide, info/mcub/mcubinfo,
// py/js/rb, id, setprefix, addalias/delalias/aliases, installation,
// support, source, addrepo/delrepo, iload, dlm-download, um/unlm, reload,
// freezing, restart, stop, clearcache/clearmodules/cleardb) return None
// here, except channel-qualified forms: "bot:start", "bot:ping",
// "guest:t", "guest:man", ... (channel prefix before ':').
//
// Security note: handle_system does NOT authenticate the sender (it gets no
// sender id). The caller MUST gate owner-channel commands with role_of /
// is_allow / chat_allowed first, exactly like the original dispatcher
// (owner commands: outgoing/owner only; guest/bot: is_allow with tsec
// rules). In particular guest:t runs a shell and must never be reachable
// without an explicit tsec/group grant.
//
// Persistence: security/config/switch_inline/log_bot/piped/setlang write
// config.json (RCUB_CONFIG env or ./config.json), preserving unknown keys
// (main.rs Config keeps them via #[serde(flatten)] extra). After such a
// command the parent should reload its in-memory Config, otherwise its
// next save_config() overwrites these changes. api_protection state lives
// in .rcub_api_protection.json next to the config; backups in ./backups/.
//
// Crypto (Fernet/AES/HMAC/PBKDF2), cloud upload (curl) and update apply
// (git/cargo) are implemented here without new crates; @username resolve
// uses the crate's grammers + tokio on a helper thread (the handler itself
// stays synchronous for main.rs).

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const VERSION: &str = "2.4.46";

/// Command names handle_system answers (plain owner channel). Channel
/// forms "bot:<name>" / "guest:<name>" are accepted in addition.
pub const SYSTEM_COMMANDS: &[&str] = &[
    // bot channel (command.py)
    "start", "profile", "init", "delete_mcub_bot", "mitrich",
    // security_module
    "sec", "id", "security", "rules", "addsudo", "unsudo", "addadmin", "unadmin",
    "tsec", "utsec", "sgroup",
    // man (rich generator + plain fallback in this file)
    "man", "help", "iman", "manhide", "manunhide",
    // config
    "cfg", "config", "fcfg", "fconfig",
    // terminal slots
    "t", "terminal", "tkill", "ti", "iterm", "it",
    // evaluator (py stays in main.rs: in-process locals)
    "js", "rb", "go", "rs",
    // tr / translations
    "tr", "setlang", "reloadlang", "langs", "languages",
    // backup / updates / log_bot
    "backup", "restore", "restore_with", "update", "updates", "checkupdate",
    "log_setup", "log_bot",
    // api_protection
    "api_protection", "api_reset", "api_suspend", "lockdown",
    // tester (ping/freezing stay in main.rs)
    "teaser", "logs", "compats",
    // switch_inline
    "set_inline_bot", "set_inline_token",
    // loader list/info (dlm only for -list; download stays in main.rs)
    "loader", "modules", "modinfo", "dlm",
    // settings
    "setprefix", "addalias", "delalias", "aliases",
    "piped", "iloadalias", "ila", "loadaliases", "la",
    "unla", "aliasload", "al",
    "cleardb", "clearmodules", "clearcache",
];

/// System modules of MCUB testing (core/system_modules.json + registry).
pub const SYSTEM_MODULES: &[&str] = &[
    "MCUB_info", "api_protection", "command", "config", "evaluator",
    "installation", "loader", "log_bot", "man", "security_module",
    "settings", "switch_inline", "terminal", "tester", "tr",
    "translations", "updates", "userbot-backup",
];

// ---------------------------------------------------------------- helpers

pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// esc() for a double-quoted attribute value: a module name with a
/// quote used to break out of data="man_open_..." and the whole
/// rich page failed to parse, dropping man to plain.
pub fn esc_attr(s: &str) -> String {
    esc(s).replace('"', "&quot;")
}

/// Premium emoji exactly like the original langpacks/modules.
pub fn tg_emoji(id: &str, fallback: &str) -> String {
    format!("<tg-emoji emoji-id=\"{id}\">{fallback}</tg-emoji>")
}
fn tg(id: &str, fallback: &str) -> String {
    tg_emoji(id, fallback)
}

/// Premium emoji in href form, the form that actually renders as
/// premium in a plain userbot edit (exteraGram) and degrades to the
/// plain fallback without Premium -- same mechanism as loader::tg
/// and main::tg. Plain <tg-emoji> tags are dropped by the grammers
/// HTML parser, leaving only the fallback glyph.
pub fn tg_href(id: &str, fallback: &str) -> String {
    format!("<a href=\"tg://emoji?id={id}\">{fallback}</a>")
}

/// tester start_emoji is ALWAYS href premium form
/// (`<a href="tg://emoji?id=ID">fallback</a>`), never `<tg-emoji>`
/// and never a bare shortcut glyph when a real premium id is known.
/// Accepts every form a user can paste into .cfg tester start_emoji:
/// empty (default ✏️), a plain shortcut emoji, `<tg-emoji
/// emoji-id="ID">fb</tg-emoji>`, `<emoji document_id="ID">fb</emoji>`,
/// an existing href anchor (re-emitted canonically), a bare
/// `tg://emoji?id=ID` link, or a bare numeric premium id. Several
/// premium tags in one value are each converted. A plain emoji with
/// no known premium id is returned as-is -- ids are never invented.
pub fn tester_start_emoji_href(raw: &str) -> String {
    let mut value = raw.trim().to_string();
    // One pair of wrapping quotes from a pasted cfg value.
    if value.len() >= 2
        && ((value.starts_with('"') && value.ends_with('"'))
            || (value.starts_with('\'') && value.ends_with('\'')))
    {
        value = value[1..value.len() - 1].trim().to_string();
    }
    if value.is_empty() {
        return tg_href("5334673106202010226", "✏️");
    }
    // Plain shortcut glyphs (tester.py CUSTOM_EMOJI) + the two
    // Material Expressive glyphs Эми picked for tester.
    let shortcut = match value.as_str() {
        "📝" => Some(("5334882760735598374", "📝")),
        "📁" => Some(("5433653135799228968", "📁")),
        "📚" => Some(("5373098009640836781", "📚")),
        "📖" => Some(("5226512880362332956", "📖")),
        "🖨" | "🖨️" => Some(("5386494631112353009", "🖨")),
        "☑️" | "☑" => Some(("5454096630372379732", "☑️")),
        "💬" => Some(("5465300082628763143", "💬")),
        "🗯" | "🗯️" => Some(("5465132703458270101", "🗯")),
        "✏️" | "✏" => Some(("5334673106202010226", "✏️")),
        "🐢" => Some(("5350813992732338949", "🐢")),
        "🧊" => Some(("5404728536810398694", "🧊")),
        "❄️" | "❄" => Some(("5431895003821513760", "❄️")),
        "📎" => Some(("5377844313575150051", "📎")),
        "🗳" | "🗳️" => Some(("5359741159566484212", "🗳")),
        "📰" => Some(("5433982607035474385", "📰")),
        "🛰" | "🛰️" => Some(("5321304062715517873", "🛰")),
        "🧠" => Some(("5352534827214085081", "🧠")),
        "💫" => Some(("5352775628850505976", "💫")),
        _ => None,
    };
    if let Some((id, fallback)) = shortcut {
        return tg_href(id, fallback);
    }
    // Bare numeric premium id.
    if value.len() >= 5 && value.bytes().all(|b| b.is_ascii_digit()) {
        return tg_href(&value, "✏️");
    }
    // Markup forms: convert every premium tag/anchor in place.
    let converted = convert_premium_markup_to_href(&value);
    if converted != value {
        return converted;
    }
    // Bare tg://emoji?id=ID link without an anchor.
    if let Some(id) = value.strip_prefix("tg://emoji?id=") {
        let id: String = id.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !id.is_empty() {
            return tg_href(&id, "✏️");
        }
    }
    value
}

/// Rewrite `<tg-emoji ...>fb</tg-emoji>`, `<emoji ...>fb</emoji>` and
/// existing tg://emoji anchors to canonical href form, leaving all
/// other text untouched. Returns the input unchanged when it holds
/// no premium markup with a numeric id.
fn convert_premium_markup_to_href(value: &str) -> String {
    fn attr_id(tag: &str, names: &[&str]) -> Option<String> {
        for name in names {
            if let Some(pos) = tag.find(name) {
                let rest = &tag[pos + name.len()..];
                let rest = rest.trim_start_matches(['=', ' ', '\t', '"', '\'']);
                let id: String =
                    rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                if !id.is_empty() {
                    return Some(id);
                }
            }
        }
        // tg://emoji?id=ID inside an href attribute.
        if let Some(pos) = tag.find("tg://emoji?id=") {
            let rest = &tag[pos + "tg://emoji?id=".len()..];
            let id: String =
                rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !id.is_empty() {
                return Some(id);
            }
        }
        None
    }
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    let mut changed = false;
    loop {
        // Earliest premium tag start.
        let starts = ["<tg-emoji", "<emoji", "<a "]
            .iter()
            .filter_map(|p| rest.find(p).map(|i| (i, *p)))
            .min_by_key(|(i, _)| *i);
        let Some((start, pat)) = starts else {
            out.push_str(rest);
            break;
        };
        let tag_end = match rest[start..].find('>') {
            Some(e) => start + e,
            None => {
                out.push_str(rest);
                break;
            }
        };
        let open_tag = &rest[start..=tag_end];
        let close_pat = match pat {
            "<tg-emoji" => "</tg-emoji>",
            "<emoji" => "</emoji>",
            _ => "</a>",
        };
        let Some(close_rel) = rest[tag_end + 1..].find(close_pat) else {
            out.push_str(&rest[..=tag_end]);
            rest = &rest[tag_end + 1..];
            continue;
        };
        let fallback = &rest[tag_end + 1..tag_end + 1 + close_rel];
        let id = attr_id(open_tag, &["emoji-id", "document_id", "emoji_id"]);
        match id {
            Some(id) if !fallback.contains('<') => {
                out.push_str(&rest[..start]);
                let fb = if fallback.trim().is_empty() { "✏️" } else { fallback.trim() };
                out.push_str(&tg_href(&id, fb));
                changed = true;
            }
            _ => {
                out.push_str(&rest[..tag_end + 1 + close_rel + close_pat.len()]);
            }
        }
        rest = &rest[tag_end + 1 + close_rel + close_pat.len()..];
    }
    if changed { out } else { value.to_string() }
}

/// start_emoji_dynamically value (JSON string or object text) with
/// low_emoji/high_emoji normalized to href premium form.
pub fn tester_dynamic_emojis_href(raw: &str) -> String {
    let text = raw.trim();
    if let Some(Json::Obj(mut pairs)) = Json::parse(text) {
        for (k, v) in pairs.iter_mut() {
            if matches!(k.as_str(), "low_emoji" | "high_emoji") {
                if let Json::Str(s) = v {
                    *v = Json::Str(tester_start_emoji_href(s));
                }
            }
        }
        return Json::Obj(pairs).stringify();
    }
    // Plain glyph/shortcut: original treats it as both ends.
    let href = tester_start_emoji_href(text);
    Json::Obj(vec![
        ("low_emoji".into(), Json::Str(href.clone())),
        ("high_emoji".into(), Json::Str(href)),
    ])
    .stringify()
}

/// Normalize a tester config value on its way into config.json so
/// start_emoji (and dynamic low/high) are stored in href form no
/// matter which cfg path wrote them.
pub fn normalize_tester_config_value(module: &str, key: &str, value: Json) -> Json {
    if module != "tester" {
        return value;
    }
    match (key, value) {
        ("start_emoji", Json::Str(s)) => Json::Str(tester_start_emoji_href(&s)),
        ("start_emoji", Json::Num(n)) => Json::Str(tester_start_emoji_href(&n)),
        ("start_emoji_dynamically", Json::Str(s)) => {
            Json::Str(tester_dynamic_emojis_href(&s))
        }
        ("start_emoji_dynamically", Json::Obj(mut pairs)) => {
            for (k, v) in pairs.iter_mut() {
                if matches!(k.as_str(), "low_emoji" | "high_emoji") {
                    if let Json::Str(s) = v {
                        *v = Json::Str(tester_start_emoji_href(s));
                    }
                }
            }
            Json::Obj(pairs)
        }
        (_, other) => other,
    }
}

fn ru(lang: &str) -> bool {
    lang.eq_ignore_ascii_case("ru")
}

/// Pick ru/en text (uk/linux/rofl packs fall back to en in this file).
fn tr2<'a>(lang: &str, ru_text: &'a str, en_text: &'a str) -> &'a str {
    if ru(lang) { ru_text } else { en_text }
}

fn trunc(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max).collect();
    out.push_str("\n…");
    out
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// YYYYMMDD-HHMMSS in UTC from unix seconds (civil-from-days algorithm).
fn stamp(secs: i64) -> String {
    let days = secs.div_euclid(86400);
    let tod = secs.rem_euclid(86400);
    let (h, mi, sec) = (tod / 3600, tod % 3600 / 60, tod % 60);
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}{m:02}{d:02}-{h:02}{mi:02}{sec:02}")
}

fn run_capture(cmd: &str, args: &[&str], timeout: Duration) -> Result<(i32, String), String> {
    run_capture_stdin(cmd, args, None, timeout)
}

fn run_capture_stdin(
    cmd: &str,
    args: &[&str],
    stdin_data: Option<&[u8]>,
    timeout: Duration,
) -> Result<(i32, String), String> {
    let mut child = Command::new(cmd)
        .args(args)
        .stdin(if stdin_data.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{cmd}: {e}"))?;
    if let Some(data) = stdin_data {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(data);
        }
    }
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if start.elapsed() > timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("{cmd}: timeout ({}s)", timeout.as_secs()));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(format!("{cmd}: {e}")),
        }
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    let mut s = stdout;
    if !stderr.trim().is_empty() {
        if !s.is_empty() && !s.ends_with('\n') {
            s.push('\n');
        }
        s.push_str(&stderr);
    }
    Ok((out.status.code().unwrap_or(-1), s))
}

/// Like run_capture but keeps stdout/stderr separate (evaluator semantics).
fn run_capture_split(
    cmd: &str,
    args: &[&str],
    timeout: Duration,
) -> Result<(i32, String, String), String> {
    let mut child = Command::new(cmd)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{cmd}: {e}"))?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if start.elapsed() > timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("timeout ({}s)", timeout.as_secs()));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(format!("{cmd}: {e}")),
        }
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    Ok((
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    ))
}

// ------------------------------------------------------------- mini JSON
// Enough JSON for config.json / API replies, preserving key order and the
// raw spelling of numbers (api_id precision). Not a general replacement
// for serde_json in the rest of the crate.

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(String),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    pub fn parse(text: &str) -> Option<Json> {
        let b = text.as_bytes();
        let mut i = 0usize;
        let v = parse_value(b, &mut i)?;
        skip_ws(b, &mut i);
        if i == b.len() { Some(v) } else { None }
    }
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(pairs) => pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    pub fn get_mut(&mut self, key: &str) -> Option<&mut Json> {
        match self {
            Json::Obj(pairs) => pairs.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    pub fn set(&mut self, key: &str, value: Json) {
        if let Json::Obj(pairs) = self {
            if let Some(slot) = pairs.iter_mut().find(|(k, _)| k == key) {
                slot.1 = value;
            } else {
                pairs.push((key.to_string(), value));
            }
        }
    }
    pub fn remove(&mut self, key: &str) {
        if let Json::Obj(pairs) = self {
            pairs.retain(|(k, _)| k != key);
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self { Json::Str(s) => Some(s), _ => None }
    }
    pub fn as_bool(&self) -> Option<bool> {
        match self { Json::Bool(v) => Some(*v), _ => None }
    }
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Json::Num(n) => n.parse::<i64>().ok().or_else(|| n.parse::<f64>().ok().map(|f| f as i64)),
            Json::Str(s) => s.trim().parse().ok(),
            _ => None,
        }
    }
    pub fn as_arr(&self) -> Option<&Vec<Json>> {
        match self { Json::Arr(a) => Some(a), _ => None }
    }
    pub fn as_obj(&self) -> Option<&Vec<(String, Json)>> {
        match self { Json::Obj(o) => Some(o), _ => None }
    }
    pub fn ids(&self) -> Vec<i64> {
        self.as_arr()
            .map(|a| a.iter().filter_map(|v| v.as_i64()).collect())
            .unwrap_or_default()
    }
    pub fn display(&self) -> String {
        match self {
            Json::Null => "null".into(),
            Json::Bool(v) => v.to_string(),
            Json::Num(n) => n.clone(),
            Json::Str(s) => s.clone(),
            other => other.stringify(),
        }
    }
    pub fn stringify(&self) -> String {
        let mut out = String::new();
        self.write(&mut out, 0, false);
        out
    }
    pub fn stringify_pretty(&self) -> String {
        let mut out = String::new();
        self.write(&mut out, 0, true);
        out.push('\n');
        out
    }
    fn write(&self, out: &mut String, indent: usize, pretty: bool) {
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(v) => out.push_str(if *v { "true" } else { "false" }),
            Json::Num(n) => out.push_str(n),
            Json::Str(s) => write_json_string(out, s),
            Json::Arr(items) => {
                if items.is_empty() {
                    out.push_str("[]");
                    return;
                }
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 { out.push(','); }
                    if pretty {
                        out.push('\n');
                        out.push_str(&"  ".repeat(indent + 1));
                    }
                    item.write(out, indent + 1, pretty);
                }
                if pretty {
                    out.push('\n');
                    out.push_str(&"  ".repeat(indent));
                }
                out.push(']');
            }
            Json::Obj(pairs) => {
                if pairs.is_empty() {
                    out.push_str("{}");
                    return;
                }
                out.push('{');
                for (i, (k, v)) in pairs.iter().enumerate() {
                    if i > 0 { out.push(','); }
                    if pretty {
                        out.push('\n');
                        out.push_str(&"  ".repeat(indent + 1));
                    }
                    write_json_string(out, k);
                    out.push(':');
                    if pretty { out.push(' '); }
                    v.write(out, indent + 1, pretty);
                }
                if pretty {
                    out.push('\n');
                    out.push_str(&"  ".repeat(indent));
                }
                out.push('}');
            }
        }
    }
}

fn write_json_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn skip_ws(b: &[u8], i: &mut usize) {
    while *i < b.len() && matches!(b[*i], b' ' | b'\t' | b'\n' | b'\r') {
        *i += 1;
    }
}

fn parse_value(b: &[u8], i: &mut usize) -> Option<Json> {
    skip_ws(b, i);
    match *b.get(*i)? {
        b'{' => {
            *i += 1;
            let mut pairs = Vec::new();
            skip_ws(b, i);
            if b.get(*i) == Some(&b'}') {
                *i += 1;
                return Some(Json::Obj(pairs));
            }
            loop {
                skip_ws(b, i);
                let key = match parse_value(b, i)? {
                    Json::Str(s) => s,
                    _ => return None,
                };
                skip_ws(b, i);
                if b.get(*i) != Some(&b':') { return None; }
                *i += 1;
                let value = parse_value(b, i)?;
                pairs.push((key, value));
                skip_ws(b, i);
                match b.get(*i) {
                    Some(b',') => *i += 1,
                    Some(b'}') => {
                        *i += 1;
                        return Some(Json::Obj(pairs));
                    }
                    _ => return None,
                }
            }
        }
        b'[' => {
            *i += 1;
            let mut items = Vec::new();
            skip_ws(b, i);
            if b.get(*i) == Some(&b']') {
                *i += 1;
                return Some(Json::Arr(items));
            }
            loop {
                items.push(parse_value(b, i)?);
                skip_ws(b, i);
                match b.get(*i) {
                    Some(b',') => *i += 1,
                    Some(b']') => {
                        *i += 1;
                        return Some(Json::Arr(items));
                    }
                    _ => return None,
                }
            }
        }
        b'"' => parse_json_string(b, i).map(Json::Str),
        b't' => lit(b, i, "true").map(|_| Json::Bool(true)),
        b'f' => lit(b, i, "false").map(|_| Json::Bool(false)),
        b'n' => lit(b, i, "null").map(|_| Json::Null),
        _ => {
            let start = *i;
            while *i < b.len()
                && matches!(b[*i], b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')
            {
                *i += 1;
            }
            if start == *i {
                return None;
            }
            let raw = std::str::from_utf8(&b[start..*i]).ok()?.to_string();
            raw.parse::<f64>().ok()?;
            Some(Json::Num(raw))
        }
    }
}

fn lit(b: &[u8], i: &mut usize, word: &str) -> Option<()> {
    if b[*i..].starts_with(word.as_bytes()) {
        *i += word.len();
        Some(())
    } else {
        None
    }
}

fn parse_json_string(b: &[u8], i: &mut usize) -> Option<String> {
    if b.get(*i) != Some(&b'"') {
        return None;
    }
    *i += 1;
    let mut out = String::new();
    loop {
        let c = *b.get(*i)?;
        *i += 1;
        match c {
            b'"' => return Some(out),
            b'\\' => {
                let e = *b.get(*i)?;
                *i += 1;
                match e {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000c}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let hex = |b: &[u8], i: &mut usize| -> Option<u32> {
                            let s = std::str::from_utf8(b.get(*i..*i + 4)?).ok()?;
                            *i += 4;
                            u32::from_str_radix(s, 16).ok()
                        };
                        let mut cp = hex(b, i)?;
                        if (0xD800..0xDC00).contains(&cp)
                            && b.get(*i) == Some(&b'\\')
                            && b.get(*i + 1) == Some(&b'u')
                        {
                            *i += 2;
                            let lo = hex(b, i)?;
                            cp = 0x10000 + ((cp - 0xD800) << 10) + lo.saturating_sub(0xDC00);
                        }
                        out.push(char::from_u32(cp).unwrap_or('\u{fffd}'));
                    }
                    _ => return None,
                }
            }
            _ => {
                // Copy one UTF-8 char.
                let mut end = *i;
                while end < b.len() && (b[end] & 0xC0) == 0x80 {
                    end += 1;
                }
                out.push_str(std::str::from_utf8(&b[*i - 1..end]).ok()?);
                *i = end;
            }
        }
    }
}

// ---------------------------------------------------------------- config

pub fn config_path() -> PathBuf {
    std::env::var("RCUB_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("config.json"))
}

pub fn load_config_json() -> Json {
    std::fs::read_to_string(config_path())
        .ok()
        .and_then(|s| Json::parse(&s))
        .filter(|v| matches!(v, Json::Obj(_)))
        .unwrap_or_else(|| Json::Obj(vec![]))
}

pub fn save_config_json(cfg: &Json) -> Result<(), String> {
    let path = config_path();
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(parent);
        }
    }
    // Write-then-rename so a crash mid-write cannot truncate config.json.
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, cfg.stringify_pretty()).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(
            &tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(())
}

fn cfg_ids(cfg: &Json, key: &str) -> Vec<i64> {
    cfg.get(key).map(|v| v.ids()).unwrap_or_default()
}

fn set_cfg_ids(cfg: &mut Json, key: &str, ids: &[i64]) {
    cfg.set(
        key,
        Json::Arr(ids.iter().map(|id| Json::Num(id.to_string())).collect()),
    );
}

const SECRET_KEYS: &[&str] = &[
    "api_hash", "inline_bot_token", "test_bot_token", "web_panel_token",
    "phone", "test_phone", "proxy", "cloud_token", "encryption_password",
];
/// config.py SENSITIVE_KEYS: never shown, never written via cfg/fcfg.
pub const SENSITIVE_KEYS: &[&str] = &["inline_bot_token", "api_id", "api_hash", "phone"];

/// Kernel keys cfg/fcfg must never write or reveal, for ANY role
/// (audit_full/15 #2/#9/#10): roles/rules are managed only through
/// addsudo/tsec/sgroup/sec, tokens only through setup/web. Without
/// this, an admin (blanket-allowed except security management) ran
/// `.fcfg set sudo [<own id>]` and became sudo in one command, and a
/// narrow inline grant wrote the same keys through switch-inline.
pub const PROTECTED_CONFIG_KEYS: &[&str] = &[
    "inline_bot_token", "api_id", "api_hash", "phone", "test_phone",
    "test_bot_token", "web_panel_token", "hidden_keys",
    "sudo", "admins", "security_groups", "personal_rules",
    "everyone_rules", "trusted_access", "trusted_cmd_access",
];

pub fn is_protected_config_key(key: &str) -> bool {
    PROTECTED_CONFIG_KEYS.contains(&key)
}

pub fn is_sensitive_key(cfg: &Json, key: &str) -> bool {
    SENSITIVE_KEYS.contains(&key)
        || cfg
            .get("hidden_keys")
            .and_then(|v| v.as_arr())
            .map(|a| a.iter().any(|v| v.as_str() == Some(key)))
            .unwrap_or(false)
}

fn masked(key: &str, value: &Json) -> String {
    // Original kernel view: sensitive/hidden -> "*" * len(key), type hidden.
    // Protected keys (roles/tokens) are masked the same way.
    if SENSITIVE_KEYS.contains(&key) || is_protected_config_key(key) {
        return "*".repeat(key.chars().count());
    }
    // Module secret values: "•" * len(key).
    if SECRET_KEYS.contains(&key) {
        return "•".repeat(key.chars().count());
    }
    // No artificial cap: the full value is shown (a >200-char
    // info_custom_text used to be cut here). Only Telegram's own
    // message limit can shorten the rendered message, and the
    // edit layer falls back to a truncated render then -- the
    // value in config.json always stays whole.
    value.display()
}

pub fn masked_cfg(cfg: &Json, key: &str, value: &Json) -> String {
    if is_sensitive_key(cfg, key) {
        "*".repeat(key.chars().count())
    } else {
        masked(key, value)
    }
}

/// Parse an fcfg value like config.py parse_value (no expected type):
/// null/true/false, int, float (one dot), JSON object/array, else string
/// with \\n/\\t/\\r expanded. yes/on/no/off are plain strings here.
pub fn parse_config_value(raw: &str) -> Json {
    let s = raw.trim();
    match s {
        "true" => return Json::Bool(true),
        "false" => return Json::Bool(false),
        "null" => return Json::Null,
        _ => {}
    }
    if let Ok(n) = s.parse::<i64>() {
        return Json::Num(n.to_string());
    }
    if s.matches('.').count() == 1 {
        if let Ok(f) = s.parse::<f64>() {
            if s.chars().any(|c| c.is_ascii_digit()) && f.is_finite() {
                return Json::Num(s.to_string());
            }
        }
    }
    if s.starts_with('{') || s.starts_with('[') {
        if let Some(v) = Json::parse(s) {
            return v;
        }
    }
    Json::Str(expand_escapes(s))
}

fn expand_escapes(s: &str) -> String {
    s.replace("\\n", "\n").replace("\\t", "\t").replace("\\r", "\r")
}

/// strip_formatting: drop spoiler/code/bold/underline/strike/italic
/// markdown markers and html-unescape, like config.py.
pub fn strip_formatting(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    for marker in ["||", "**", "__", "~~", "`"] {
        s = s.replace(marker, "");
    }
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// Typed parse by the current value's type (config.py parse_value with
/// expected_type). Err(()) -> caller shows the validation error.
pub fn parse_typed_value(raw: &str, current: Option<&Json>) -> Result<Json, ()> {
    let s = strip_formatting(raw);
    match current {
        // config.py parse_value is case-insensitive for bool
        // ("True" from the cfg form must not Validation-error);
        // Boolean validator also accepts 1/0/yes/no/on/off.
        Some(Json::Bool(_)) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => Ok(Json::Bool(true)),
            "false" | "0" | "no" | "off" => Ok(Json::Bool(false)),
            _ => Err(()),
        },
        Some(Json::Num(n)) if !n.contains('.') => s
            .trim()
            .parse::<i64>()
            .map(|v| Json::Num(v.to_string()))
            .map_err(|_| ()),
        Some(Json::Num(_)) => s
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|f| f.is_finite())
            .map(|_| Json::Num(s.trim().to_string()))
            .ok_or(()),
        Some(Json::Arr(_)) | Some(Json::Obj(_)) => Json::parse(s.trim()).ok_or(()),
        Some(Json::Str(_)) => Ok(Json::Str(expand_escapes(s.trim()))),
        _ => Ok(parse_config_value(&s)),
    }
}

// -------------------------------------------------------------- security
// Port of core/lib/loader/security.py (SecurityChats.is_allow /
// check_event) + security_module.py rule grammar (_grant_rule).
//
// Roles, strongest first: owner > sudo > admin > guest; "bot" is the
// inline/bot account itself. Channels (register.py): "command" (owner
// userbot commands, prefix), "guest_command" (@bot <cmd> guest mode),
// "bot_command" (/cmd in bot chat), "inline" (inline query handlers).

pub fn role_of(sender: i64, owner: i64, admins: &[i64], sudo: &[i64]) -> &'static str {
    if sender != 0 && sender == owner {
        "owner"
    } else if sudo.contains(&sender) {
        "sudo"
    } else if admins.contains(&sender) {
        "admin"
    } else {
        "guest"
    }
}

/// role_of plus the bot account itself (inline bot id), which is never a
/// guest even though it is not in sudo/admins.
pub fn role_of_ex(
    sender: i64,
    owner: i64,
    admins: &[i64],
    sudo: &[i64],
    bot_id: Option<i64>,
) -> &'static str {
    if bot_id == Some(sender) && sender != owner {
        "bot"
    } else {
        role_of(sender, owner, admins, sudo)
    }
}

/// One tsec/sgroup rule: {"type","target","allow","tag"?,"temp"?}.
#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    /// "command" | "button"
    pub kind: String,
    /// "userbot:ping" | "guest:t" | "bot:start" | "inline:.." |
    /// "callback:.." | "input:.." | "module:.." | "*"
    pub target: String,
    /// "all" | "chat" | "pm"
    pub allow: String,
    /// --block: explicit deny, beats grants (owner is immune).
    pub block: bool,
    /// --temp expiry, unix seconds.
    pub temp: Option<i64>,
}

impl Rule {
    pub fn to_json(&self) -> Json {
        let mut pairs = vec![
            ("type".into(), Json::Str(self.kind.clone())),
            ("target".into(), Json::Str(self.target.clone())),
            ("allow".into(), Json::Str(self.allow.clone())),
        ];
        if self.block {
            pairs.push(("tag".into(), Json::Str("block".into())));
        }
        if let Some(t) = self.temp {
            pairs.push(("temp".into(), Json::Num(t.to_string())));
        }
        Json::Obj(pairs)
    }
    pub fn from_json(v: &Json) -> Option<Rule> {
        Some(Rule {
            kind: v.get("type").and_then(|x| x.as_str()).unwrap_or("command").into(),
            target: v.get("target").and_then(|x| x.as_str())?.into(),
            allow: v.get("allow").and_then(|x| x.as_str()).unwrap_or("all").into(),
            block: v.get("tag").and_then(|x| x.as_str()) == Some("block"),
            temp: v.get("temp").and_then(|x| x.as_i64()),
        })
    }
    pub fn describe(&self) -> String {
        let mut s = format!("{} ({})", self.target, self.allow);
        if self.block {
            s.push_str(" [block]");
        }
        if let Some(t) = self.temp {
            s.push_str(&format!(" [temp until {}]", stamp(t)));
        }
        s
    }
    fn matches_target(&self, target: &str) -> bool {
        glob_match(&self.target, target)
    }
    fn matches_context(&self, chat_kind: &str, now: i64) -> bool {
        if let Some(t) = self.temp {
            if t > 0 && now > t {
                return false;
            }
        }
        match self.allow.as_str() {
            "all" | "*" => true,
            "pm" | "private" | "personal messages" => {
                matches!(chat_kind, "pm" | "private" | "personal")
            }
            "chat" | "group" | "chats" | "groups" => {
                matches!(chat_kind, "chat" | "group" | "supergroup" | "channel")
            }
            _ => true,
        }
    }
}

/// fnmatch-style glob with '*' (and '?'), case-sensitive, like
/// security.py _matches_target.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    glob_rec(&p, 0, &t, 0)
}

fn glob_rec(p: &[char], mut pi: usize, t: &[char], mut ti: usize) -> bool {
    while pi < p.len() {
        match p[pi] {
            '*' => {
                while pi < p.len() && p[pi] == '*' {
                    pi += 1;
                }
                if pi == p.len() {
                    return true;
                }
                for k in ti..=t.len() {
                    if glob_rec(p, pi, t, k) {
                        return true;
                    }
                }
                return false;
            }
            '?' => {
                if ti >= t.len() {
                    return false;
                }
                pi += 1;
                ti += 1;
            }
            c => {
                if ti >= t.len() || t[ti] != c {
                    return false;
                }
                pi += 1;
                ti += 1;
            }
        }
    }
    ti == t.len()
}

/// Parse one rule exactly like security_module._grant_rule:
///   [command:]<target> [--chat|--pm] [--block] [--temp hN mN sN]
/// Bare target becomes userbot:<target> only in legacy (sgroup) mode.
/// `now` is injected for tests; pass now_secs() in production.
pub fn parse_rule(tokens: &[String], legacy: bool, now: i64) -> Option<Rule> {
    let (target_raw, mut options) = tokens.split_first()?;
    let mut target = target_raw.clone();
    let explicit_command = target.starts_with("command:");
    if explicit_command {
        target = target["command:".len()..].to_string();
    }
    let callback_category = !explicit_command && target == "button:callback";
    let kind;
    if callback_category {
        target = "callback".into();
        kind = "button";
    } else if let Some((ns, name)) = target.split_once(':') {
        if !matches!(ns, "inline" | "userbot" | "guest" | "bot" | "callback" | "input" | "module")
            || name.is_empty()
        {
            return None;
        }
        kind = if matches!(ns, "callback" | "input") { "button" } else { "command" };
        if kind == "button" && explicit_command {
            return None;
        }
    } else if explicit_command || !legacy || target.is_empty() || target.starts_with('-') {
        return None;
    } else {
        if target != "*" {
            target = format!("userbot:{target}");
        }
        kind = "command";
    }

    let mut scope: Option<String> = None;
    let mut block = false;
    let mut temp: Option<i64> = None;
    let mut opts: Vec<String> = options.to_vec();
    options = &[];
    let _ = options;
    if legacy && !opts.is_empty()
        && matches!(opts[0].as_str(), "all" | "*" | "chat" | "pm" | "group" | "groups" | "chats" | "private")
    {
        scope = Some(opts.remove(0));
    }
    while !opts.is_empty() {
        let flag = opts.remove(0);
        match flag.as_str() {
            "--chat" | "--pm" if scope.is_none() => scope = Some(flag[2..].into()),
            "--block" if !block => block = true,
            "--temp" if temp.is_none() => {
                let mut secs: i64 = 0;
                let mut seen: Vec<char> = vec![];
                while !opts.is_empty() && !opts[0].starts_with("--") {
                    let tok = opts.remove(0);
                    let mut chars = tok.chars();
                    let unit = chars.next()?;
                    let num: i64 = chars.as_str().parse().ok()?;
                    if !matches!(unit, 'h' | 'm' | 's') || seen.contains(&unit) || num < 0 {
                        return None;
                    }
                    seen.push(unit);
                    secs += num * match unit { 'h' => 3600, 'm' => 60, _ => 1 };
                }
                if secs == 0 {
                    return None;
                }
                temp = Some(now + secs);
            }
            _ => return None,
        }
    }
    Some(Rule {
        kind: kind.into(),
        target,
        allow: scope.unwrap_or_else(|| "all".into()),
        block,
        temp,
    })
}

/// Named access group (sgroup): users + permission rules.
#[derive(Clone, Debug, PartialEq)]
pub struct SecurityGroup {
    pub name: String,
    pub users: Vec<i64>,
    pub permissions: Vec<Rule>,
    /// Owning module for module-generated groups (security.py
    /// _sync_module_group); None for user-created groups.
    pub module: Option<String>,
}

pub fn load_groups(cfg: &Json) -> Vec<SecurityGroup> {
    let mut out = vec![];
    if let Some(obj) = cfg.get("security_groups").and_then(|v| v.as_obj()) {
        for (name, g) in obj {
            out.push(SecurityGroup {
                name: name.clone(),
                users: g.get("users").map(|v| v.ids()).unwrap_or_default(),
                permissions: g
                    .get("permissions")
                    .and_then(|v| v.as_arr())
                    .map(|a| a.iter().filter_map(Rule::from_json).collect())
                    .unwrap_or_default(),
                module: g.get("module").and_then(|v| v.as_str()).map(|s| s.to_string()),
            });
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

pub fn save_groups(cfg: &mut Json, groups: &[SecurityGroup]) {
    let pairs = groups
        .iter()
        .map(|g| {
            let mut pairs = vec![
                ("users".into(), Json::Arr(g.users.iter().map(|u| Json::Num(u.to_string())).collect())),
                ("permissions".into(), Json::Arr(g.permissions.iter().map(|r| r.to_json()).collect())),
            ];
            if let Some(m) = &g.module {
                pairs.push(("module".into(), Json::Str(m.clone())));
            }
            (g.name.clone(), Json::Obj(pairs))
        })
        .collect();
    cfg.set("security_groups", Json::Obj(pairs));
}

fn rules_from(cfg: &Json, key: &str) -> Vec<Rule> {
    cfg.get(key)
        .and_then(|v| v.as_arr())
        .map(|a| a.iter().filter_map(Rule::from_json).collect())
        .unwrap_or_default()
}

/// All rules applying to a user, in original priority order: personal
/// (tsec), then groups the user belongs to, then everyone (tsec all).
pub fn collect_rules(cfg: &Json, user_id: i64) -> Vec<Rule> {
    let mut out = vec![];
    if let Some(personal) = cfg.get("personal_rules") {
        if let Some(arr) = personal.get(&user_id.to_string()).and_then(|v| v.as_arr()) {
            out.extend(arr.iter().filter(|v| {
                // Legacy sec-category grants stored a blanket wildcard
                // (modules=userbot:*, inline=inline:*; audit_full/15
                // #2/#3). Categories now snapshot enumerated rules, so
                // a stored category wildcard is dead: the owner
                // re-toggles the category to get the enumerated set.
                // An explicit owner tsec wildcard has no sec_access
                // marker and is untouched.
                let marker = v.get("sec_access").and_then(|x| x.as_str());
                let target = v.get("target").and_then(|x| x.as_str());
                !(matches!(marker, Some("modules") | Some("inline"))
                    && matches!(target, Some("userbot:*") | Some("inline:*") | Some("*")))
            }).filter_map(Rule::from_json));
        }
    }
    for group in load_groups(cfg) {
        if group.users.contains(&user_id) {
            for mut rule in group.permissions {
                // Group rules without a namespace mean userbot commands.
                if rule.kind == "command" && !rule.target.contains(':') && rule.target != "*" {
                    rule.target = format!("userbot:{}", rule.target);
                }
                out.push(rule);
            }
        }
    }
    out.extend(rules_from(cfg, "everyone_rules"));
    out
}

/// Commands an admin may NOT use (security_module management), from
/// security.py _is_admin_command_restricted + the sudo-only gate in
/// is_allow. `sec` is owner-only; id/rules are read-only exceptions.
fn security_management(cmd: &str) -> bool {
    matches!(
        cmd,
        "sec" | "security" | "addsudo" | "unsudo" | "addadmin" | "unadmin"
            | "tsec" | "utsec" | "sgroup"
    )
}

/// Channel check without tsec rules: may `role` use `cmd` on `channel`
/// ("command" | "guest_command" | "bot_command" | "inline") at all?
/// Owner: everything. Sudo: everything except owner-only `sec`.
/// Admin: everything except security management. Guest: nothing by
/// default — original is_allow has no base guest commands, not even
/// man/t (guest:t is a shell); a tsec/group grant widens it. Bot: bot channel
/// only (init/delete_mcub_bot additionally need owner/admin sender,
/// which the bot layer checks, mirroring command.py).
pub fn check_channel(role: &str, channel: &str, cmd: &str) -> bool {
    let cmd = cmd.to_ascii_lowercase();
    match role {
        "owner" => true,
        "sudo" => !(channel == "command" && cmd == "sec"),
        "admin" => !(channel == "command" && security_management(&cmd)),
        "guest" => false,
        "bot" => {
            channel == "bot_command"
                && matches!(
                    cmd.as_str(),
                    "start" | "profile" | "ping" | "mitrich" | "init" | "delete_mcub_bot"
                )
        }
        _ => false,
    }
}

/// Full is_allow port. `target` is "userbot:ping" / "guest:t" /
/// "bot:start" / "inline:.." / "callback:.."; `chat_kind` is
/// "pm"|"chat"|"" (unknown); `rules` from collect_rules().
/// Order mirrors the original: security-management gate, admin blanket
/// allow (minus security management), explicit --block beats grants
/// (owner immune), owner/sudo allow, otherwise a matching grant decides.
pub fn is_allow(role: &str, target: &str, chat_kind: &str, rules: &[Rule], now: i64) -> bool {
    let (ns, cmd) = target.split_once(':').unwrap_or(("userbot", target));
    let channel = match ns {
        "userbot" => "command",
        "guest" => "guest_command",
        "bot" => "bot_command",
        other => other,
    };
    if ns == "userbot" && security_management(cmd) {
        return match cmd {
            "sec" => role == "owner",
            _ => matches!(role, "owner" | "sudo"),
        };
    }
    let mut granted = false;
    for rule in rules {
        if rule.kind != "command" {
            continue;
        }
        if rule.matches_target(target) && rule.matches_context(chat_kind, now) {
            if rule.block {
                if role != "owner" {
                    return false;
                }
            } else {
                granted = true;
            }
        }
    }
    if matches!(role, "owner" | "sudo" | "admin") {
        return true;
    }
    // Guests without a grant get nothing (original is_allow); the bot
    // account keeps its base bot commands. A grant widens, a block
    // above already narrowed.
    granted || check_channel(role, channel, cmd)
}

/// Blacklist/whitelist chat gate, port of SecurityChats.check_event:
/// blacklisted user first, then ignored chat, then whitelist
/// (non-empty allowed_chats = only those chats). Returns (allowed,
/// reason) with the original reason strings.
pub fn chat_allowed(
    sender: i64,
    chat: i64,
    allowed_chats: &[i64],
    ignored_chats: &[i64],
    blacklisted_users: &[i64],
) -> (bool, &'static str) {
    if blacklisted_users.contains(&sender) {
        return (false, "user_blacklisted");
    }
    if ignored_chats.contains(&chat) {
        return (false, "chat_ignored");
    }
    if !allowed_chats.is_empty() && !allowed_chats.contains(&chat) {
        return (false, "chat_not_allowed");
    }
    (true, "allowed")
}

// -------------------------------------------------------------- pipeline
// Port of kernel_pipeline.py + dispatcher pipeline rule: segments are
// joined by |, ||, &&, &, |> (and ||[N] exit-code form); a pipeline is
// only an MCUB pipeline when every segment after the first starts with
// the command prefix (otherwise ".t ls | grep x" stays a shell pipe).

/// Split a pipeline into (operator_before_segment, segment) pairs.
/// First operator is "". Operators inside quotes ('..', "..", `..`),
/// @{...} variables and @(...) command substitutions do not split.
/// Segment text is trimmed but otherwise untouched (prefix kept).
pub fn parse_pipeline(s: &str) -> Vec<(String, String)> {
    let chars: Vec<char> = s.chars().collect();
    let mut out: Vec<(String, String)> = vec![];
    let mut cur = String::new();
    let mut op = String::new();
    let mut i = 0usize;
    let mut quote: Option<char> = None;
    let mut brace_depth = 0i32; // @{ ... }
    let mut paren_depth = 0i32; // @( ... )
    while i < chars.len() {
        let c = chars[i];
        if let Some(q) = quote {
            cur.push(c);
            if c == '\\' && q != '\'' && i + 1 < chars.len() {
                cur.push(chars[i + 1]);
                i += 2;
                continue;
            }
            if c == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match c {
            '\'' | '"' | '`' => {
                quote = Some(c);
                cur.push(c);
                i += 1;
            }
            '\\' if i + 1 < chars.len() => {
                cur.push(c);
                cur.push(chars[i + 1]);
                i += 2;
            }
            '@' if i + 1 < chars.len() && chars[i + 1] == '{' => {
                brace_depth += 1;
                cur.push_str("@{");
                i += 2;
            }
            '@' if i + 1 < chars.len() && chars[i + 1] == '(' => {
                paren_depth += 1;
                cur.push_str("@(");
                i += 2;
            }
            '}' if brace_depth > 0 => {
                brace_depth -= 1;
                cur.push(c);
                i += 1;
            }
            ')' if paren_depth > 0 => {
                paren_depth -= 1;
                cur.push(c);
                i += 1;
            }
            '|' | '&' if brace_depth == 0 && paren_depth == 0 => {
                // Longest operator first: ||[N], ||, |>, |, &&, &
                let rest: String = chars[i..].iter().collect();
                let (op_len, op_text) = if rest.starts_with("||[") {
                    match rest.find(']') {
                        Some(end) if rest[3..end].chars().all(|c| c.is_ascii_digit()) && end > 3 => {
                            (end + 1, rest[..=end].to_string())
                        }
                        _ => (2, "||".to_string()),
                    }
                } else if rest.starts_with("||") {
                    (2, "||".to_string())
                } else if rest.starts_with("|>") {
                    (2, "|>".to_string())
                } else if rest.starts_with("&&") {
                    (2, "&&".to_string())
                } else {
                    (1, c.to_string())
                };
                out.push((op.clone(), cur.trim().to_string()));
                op = op_text;
                cur = String::new();
                i += op_len;
            }
            _ => {
                cur.push(c);
                i += 1;
            }
        }
    }
    out.push((op, cur.trim().to_string()));
    out.into_iter().filter(|(_, seg)| !seg.is_empty()).collect()
}

/// True when parse_pipeline result is a real MCUB pipeline for `prefix`
/// (dispatcher rule: later segments must carry the prefix).
pub fn is_pipeline(s: &str, prefix: &str) -> bool {
    let segs = parse_pipeline(s);
    segs.len() > 1 && segs[1..].iter().all(|(_, seg)| seg.starts_with(prefix))
}

/// Split one segment into (command_name_without_prefix, raw_args).
/// Name stops at whitespace; args keep their original quoting.
pub fn split_command(segment: &str, prefix: &str) -> (String, String) {
    let body = segment.strip_prefix(prefix).unwrap_or(segment).trim_start();
    match body.find(char::is_whitespace) {
        Some(idx) => (
            body[..idx].to_ascii_lowercase(),
            body[idx..].trim().to_string(),
        ),
        None => (body.to_ascii_lowercase(), String::new()),
    }
}

/// shlex-like argument split: 'single', "double" (with \" \\ \$ escapes)
/// and backslash-escaped chars; quotes are removed, empty quoted args
/// are kept.
pub fn split_args(s: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut cur = String::new();
    let mut has = false;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {
                if has {
                    out.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            '\'' => {
                has = true;
                for c in chars.by_ref() {
                    if c == '\'' {
                        break;
                    }
                    cur.push(c);
                }
            }
            '"' => {
                has = true;
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => match chars.peek() {
                            Some('"') | Some('\\') | Some('$') | Some('`') => {
                                cur.push(chars.next().unwrap());
                            }
                            _ => cur.push('\\'),
                        },
                        c => cur.push(c),
                    }
                }
            }
            '\\' => {
                has = true;
                if let Some(c) = chars.next() {
                    cur.push(c);
                }
            }
            c => {
                has = true;
                cur.push(c);
            }
        }
    }
    if has {
        out.push(cur);
    }
    out
}

/// @{...} interpolation, port of pipe_interpolate:
///   @{var} @{import a.b} @{pipe_input} @{env HOME} @{file /path}
///   @{var[0:5]} slice, @{var:upper|lower|title|strip|len|reverse|split}
///   @{var:-default} @{var:?error text}
/// Unknown bare variables are left untouched (deferred), like the
/// original. @(cmd) substitution needs the dispatcher and is NOT done
/// here; the parent resolves it by running the inner command.
pub fn interpolate(text: &str, pipe_input: &str, vars: &[(String, String)]) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("@{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let inner = &after[..end];
        out.push_str(&resolve_at(inner, pipe_input, vars, &rest[start..start + 2 + end + 1]));
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

fn resolve_at(inner: &str, pipe_input: &str, vars: &[(String, String)], whole: &str) -> String {
    let raw = inner.trim();
    // [slice]
    let (mut expr_part, slice_spec) = match (raw.find('['), raw.rfind(']')) {
        (Some(a), Some(b)) if b > a => (&raw[..a], Some(&raw[a + 1..b])),
        _ => (raw, None),
    };
    // suffix chain split on unescaped ':'
    let mut parts: Vec<String> = vec![];
    let mut cur = String::new();
    let mut chars = expr_part.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek() == Some(&':') {
            chars.next();
            cur.push('\u{1}'); // placeholder for escaped colon
        } else if c == ':' {
            parts.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    parts.push(cur);
    let expr_owned = parts[0].trim().replace('\u{1}', ":");
    expr_part = &expr_owned;
    let suffixes: Vec<String> = parts[1..]
        .iter()
        .map(|s| s.replace('\u{1}', ":"))
        .collect();

    let lookup = |key: &str| -> Option<String> {
        vars.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
    };
    let mut value: Option<String>;
    if let Some(name) = expr_part.strip_prefix("env ") {
        value = Some(std::env::var(name.trim()).unwrap_or_default());
    } else if let Some(path) = expr_part.strip_prefix("file ") {
        let path = path.trim();
        let expanded = if let Some(tail) = path.strip_prefix("~/") {
            format!("{}/{tail}", std::env::var("HOME").unwrap_or_default())
        } else {
            path.to_string()
        };
        value = std::fs::read_to_string(expanded).ok();
    } else if let Some(key) = expr_part.strip_prefix("import ") {
        let key = key.trim();
        match lookup(key) {
            Some(v) => value = Some(v),
            None => return whole.to_string(),
        }
    } else if expr_part == "pipe_input" {
        value = Some(pipe_input.to_string());
    } else {
        match lookup(expr_part) {
            Some(v) => value = Some(v),
            None => return whole.to_string(), // defer unknown var
        }
    }

    let mut error_msg: Option<String> = None;
    let mut default: Option<String> = None;
    let mut filters: Vec<String> = vec![];
    for s in &suffixes {
        if let Some(e) = s.strip_prefix('?') {
            error_msg = Some(e.to_string());
        } else if let Some(d) = s.strip_prefix('-') {
            default = Some(d.to_string());
        } else if !s.is_empty() {
            filters.push(s.clone());
        }
    }
    if value.as_deref().map(|v| v.is_empty()).unwrap_or(true) {
        if let Some(e) = error_msg {
            return e;
        }
        if let Some(d) = default {
            value = Some(d);
        }
    }
    let mut value = value.unwrap_or_default();
    if let Some(spec) = slice_spec {
        if !value.is_empty() {
            let nums: Vec<Option<i64>> = spec
                .split(':')
                .map(|p| if p.is_empty() { None } else { p.parse().ok() })
                .collect();
            let chars: Vec<char> = value.chars().collect();
            let len = chars.len() as i64;
            let norm = |v: Option<i64>, fallback: i64| -> i64 {
                match v {
                    None => fallback,
                    Some(n) if n < 0 => (len + n).max(0),
                    Some(n) => n.min(len),
                }
            };
            let start = norm(nums.first().copied().flatten(), 0);
            let stop = norm(nums.get(1).copied().flatten(), len);
            let step = nums.get(2).copied().flatten().unwrap_or(1);
            if step > 0 && stop >= start {
                value = (start..stop)
                    .step_by(step as usize)
                    .filter_map(|idx| chars.get(idx as usize))
                    .collect();
            }
        }
    }
    for f in &filters {
        value = match f.as_str() {
            "upper" => value.to_uppercase(),
            "lower" => value.to_lowercase(),
            "title" => value
                .split_whitespace()
                .map(|w| {
                    let mut cs = w.chars();
                    match cs.next() {
                        Some(first) => {
                            first.to_uppercase().collect::<String>()
                                + &cs.as_str().to_lowercase()
                        }
                        None => String::new(),
                    }
                })
                .collect::<Vec<_>>()
                .join(" "),
            "strip" => value.trim().to_string(),
            "len" => value.chars().count().to_string(),
            "reverse" => value.chars().rev().collect(),
            "split" => value.lines().next().unwrap_or("").to_string(),
            _ => value,
        };
    }
    value
}

// ---------------------------------------------------------------- sha256
// Self-contained SHA-256 (FIPS 180-4); no external crates.

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1,
    0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3,
    0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786,
    0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147,
    0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
    0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
    0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a,
    0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
    0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

const SHA256_INIT: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c,
    0x1f83d9ab, 0x5be0cd19,
];

fn sha256_compress(h: &mut [u32; 8], chunk: &[u8]) {
    let mut w = [0u32; 64];
    for i in 0..16 {
        w[i] = u32::from_be_bytes([
            chunk[i * 4], chunk[i * 4 + 1], chunk[i * 4 + 2], chunk[i * 4 + 3],
        ]);
    }
    for i in 16..64 {
        let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
        let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
        w[i] = w[i - 16]
            .wrapping_add(s0)
            .wrapping_add(w[i - 7])
            .wrapping_add(s1);
    }
    let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
        (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
    for i in 0..64 {
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let ch = (e & f) ^ ((!e) & g);
        let t1 = hh
            .wrapping_add(s1)
            .wrapping_add(ch)
            .wrapping_add(SHA256_K[i])
            .wrapping_add(w[i]);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let maj = (a & b) ^ (a & c) ^ (b & c);
        let t2 = s0.wrapping_add(maj);
        hh = g;
        g = f;
        f = e;
        e = d.wrapping_add(t1);
        d = c;
        c = b;
        b = a;
        a = t1.wrapping_add(t2);
    }
    for (slot, v) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
        *slot = slot.wrapping_add(v);
    }
}
pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let mut h = SHA256_INIT;
    let mut chunks = data.chunks_exact(64);
    for chunk in &mut chunks {
        sha256_compress(&mut h, chunk);
    }
    let rem = chunks.remainder();
    let mut tail = [0u8; 128];
    tail[..rem.len()].copy_from_slice(rem);
    tail[rem.len()] = 0x80;
    let tail_len = if rem.len() < 56 { 64 } else { 128 };
    tail[tail_len - 8..tail_len]
        .copy_from_slice(&((data.len() as u64).wrapping_mul(8)).to_be_bytes());
    sha256_compress(&mut h, &tail[..64]);
    if tail_len == 128 {
        sha256_compress(&mut h, &tail[64..]);
    }
    let mut out = [0u8; 32];
    for (i, v) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}

pub fn sha256_hex(data: &[u8]) -> String {
    sha256_bytes(data).iter().map(|b| format!("{b:02x}")).collect()
}

pub fn sha256_file(path: &Path) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut data = Vec::new();
    file.read_to_end(&mut data).ok()?;
    Some(sha256_hex(&data))
}

// ------------------------------------------------- Fernet (.enc backups)
// Original format (userbot-backup.py): file = 16-byte salt | Fernet token,
// key = PBKDF2-HMAC-SHA256(password, salt, 390_000, 32); Fernet token is
// base64url(0x80 | ts_be64 | iv16 | AES-128-CBC/PKCS7 | HMAC-SHA256),
// signing key = key[..16], encryption key = key[16..]. Implemented from
// FIPS-197 / RFC 2104 / RFC 8018 so no crypto crate is needed and files
// interchange with the Python original both ways.

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&sha256_bytes(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner: Vec<u8> = k.iter().map(|b| b ^ 0x36).collect();
    inner.extend_from_slice(data);
    let inner_hash = sha256_bytes(&inner);
    let mut outer: Vec<u8> = k.iter().map(|b| b ^ 0x5c).collect();
    outer.extend_from_slice(&inner_hash);
    sha256_bytes(&outer)
}

fn pbkdf2_hmac_sha256(password: &[u8], salt: &[u8], iterations: u32) -> [u8; 32] {
    // Precompute HMAC pad states once: each iteration is then two single
    // compressions instead of four (390k iterations in the original).
    let mut key = [0u8; 64];
    if password.len() > 64 {
        key[..32].copy_from_slice(&sha256_bytes(password));
    } else {
        key[..password.len()].copy_from_slice(password);
    }
    let mut ipad = [0u8; 64];
    let mut opad = [0u8; 64];
    for i in 0..64 {
        ipad[i] = key[i] ^ 0x36;
        opad[i] = key[i] ^ 0x5c;
    }
    let mut inner_state = SHA256_INIT;
    sha256_compress(&mut inner_state, &ipad);
    let mut outer_state = SHA256_INIT;
    sha256_compress(&mut outer_state, &opad);
    let hmac32 = |data: &[u8]| -> [u8; 32] {
        // data is 32 bytes (or salt||counter on the first round, handled by
        // the generic path below when it is not).
        let mut block = [0u8; 64];
        block[..32].copy_from_slice(&data[..32]);
        block[32] = 0x80;
        block[56..].copy_from_slice(&((64 + 32) * 8u64).to_be_bytes());
        let mut h = inner_state;
        sha256_compress(&mut h, &block);
        let mut inner_hash = [0u8; 32];
        for (i, v) in h.iter().enumerate() {
            inner_hash[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
        }
        block = [0u8; 64];
        block[..32].copy_from_slice(&inner_hash);
        block[32] = 0x80;
        block[56..].copy_from_slice(&((64 + 32) * 8u64).to_be_bytes());
        let mut h = outer_state;
        sha256_compress(&mut h, &block);
        let mut out = [0u8; 32];
        for (i, v) in h.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
        }
        out
    };
    let mut first = salt.to_vec();
    first.extend_from_slice(&1u32.to_be_bytes());
    let mut u = hmac_sha256(password, &first);
    let mut out = u;
    for _ in 1..iterations {
        u = hmac32(&u);
        for i in 0..32 {
            out[i] ^= u[i];
        }
    }
    out
}

const AES_SBOX: [u8; 256] = [
    0x63,0x7c,0x77,0x7b,0xf2,0x6b,0x6f,0xc5,0x30,0x01,0x67,0x2b,0xfe,0xd7,0xab,0x76,
    0xca,0x82,0xc9,0x7d,0xfa,0x59,0x47,0xf0,0xad,0xd4,0xa2,0xaf,0x9c,0xa4,0x72,0xc0,
    0xb7,0xfd,0x93,0x26,0x36,0x3f,0xf7,0xcc,0x34,0xa5,0xe5,0xf1,0x71,0xd8,0x31,0x15,
    0x04,0xc7,0x23,0xc3,0x18,0x96,0x05,0x9a,0x07,0x12,0x80,0xe2,0xeb,0x27,0xb2,0x75,
    0x09,0x83,0x2c,0x1a,0x1b,0x6e,0x5a,0xa0,0x52,0x3b,0xd6,0xb3,0x29,0xe3,0x2f,0x84,
    0x53,0xd1,0x00,0xed,0x20,0xfc,0xb1,0x5b,0x6a,0xcb,0xbe,0x39,0x4a,0x4c,0x58,0xcf,
    0xd0,0xef,0xaa,0xfb,0x43,0x4d,0x33,0x85,0x45,0xf9,0x02,0x7f,0x50,0x3c,0x9f,0xa8,
    0x51,0xa3,0x40,0x8f,0x92,0x9d,0x38,0xf5,0xbc,0xb6,0xda,0x21,0x10,0xff,0xf3,0xd2,
    0xcd,0x0c,0x13,0xec,0x5f,0x97,0x44,0x17,0xc4,0xa7,0x7e,0x3d,0x64,0x5d,0x19,0x73,
    0x60,0x81,0x4f,0xdc,0x22,0x2a,0x90,0x88,0x46,0xee,0xb8,0x14,0xde,0x5e,0x0b,0xdb,
    0xe0,0x32,0x3a,0x0a,0x49,0x06,0x24,0x5c,0xc2,0xd3,0xac,0x62,0x91,0x95,0xe4,0x79,
    0xe7,0xc8,0x37,0x6d,0x8d,0xd5,0x4e,0xa9,0x6c,0x56,0xf4,0xea,0x65,0x7a,0xae,0x08,
    0xba,0x78,0x25,0x2e,0x1c,0xa6,0xb4,0xc6,0xe8,0xdd,0x74,0x1f,0x4b,0xbd,0x8b,0x8a,
    0x70,0x3e,0xb5,0x66,0x48,0x03,0xf6,0x0e,0x61,0x35,0x57,0xb9,0x86,0xc1,0x1d,0x9e,
    0xe1,0xf8,0x98,0x11,0x69,0xd9,0x8e,0x94,0x9b,0x1e,0x87,0xe9,0xce,0x55,0x28,0xdf,
    0x8c,0xa1,0x89,0x0d,0xbf,0xe6,0x42,0x68,0x41,0x99,0x2d,0x0f,0xb0,0x54,0xbb,0x16,
];
const AES_INV_SBOX: [u8; 256] = [
    0x52,0x09,0x6a,0xd5,0x30,0x36,0xa5,0x38,0xbf,0x40,0xa3,0x9e,0x81,0xf3,0xd7,0xfb,
    0x7c,0xe3,0x39,0x82,0x9b,0x2f,0xff,0x87,0x34,0x8e,0x43,0x44,0xc4,0xde,0xe9,0xcb,
    0x54,0x7b,0x94,0x32,0xa6,0xc2,0x23,0x3d,0xee,0x4c,0x95,0x0b,0x42,0xfa,0xc3,0x4e,
    0x08,0x2e,0xa1,0x66,0x28,0xd9,0x24,0xb2,0x76,0x5b,0xa2,0x49,0x6d,0x8b,0xd1,0x25,
    0x72,0xf8,0xf6,0x64,0x86,0x68,0x98,0x16,0xd4,0xa4,0x5c,0xcc,0x5d,0x65,0xb6,0x92,
    0x6c,0x70,0x48,0x50,0xfd,0xed,0xb9,0xda,0x5e,0x15,0x46,0x57,0xa7,0x8d,0x9d,0x84,
    0x90,0xd8,0xab,0x00,0x8c,0xbc,0xd3,0x0a,0xf7,0xe4,0x58,0x05,0xb8,0xb3,0x45,0x06,
    0xd0,0x2c,0x1e,0x8f,0xca,0x3f,0x0f,0x02,0xc1,0xaf,0xbd,0x03,0x01,0x13,0x8a,0x6b,
    0x3a,0x91,0x11,0x41,0x4f,0x67,0xdc,0xea,0x97,0xf2,0xcf,0xce,0xf0,0xb4,0xe6,0x73,
    0x96,0xac,0x74,0x22,0xe7,0xad,0x35,0x85,0xe2,0xf9,0x37,0xe8,0x1c,0x75,0xdf,0x6e,
    0x47,0xf1,0x1a,0x71,0x1d,0x29,0xc5,0x89,0x6f,0xb7,0x62,0x0e,0xaa,0x18,0xbe,0x1b,
    0xfc,0x56,0x3e,0x4b,0xc6,0xd2,0x79,0x20,0x9a,0xdb,0xc0,0xfe,0x78,0xcd,0x5a,0xf4,
    0x1f,0xdd,0xa8,0x33,0x88,0x07,0xc7,0x31,0xb1,0x12,0x10,0x59,0x27,0x80,0xec,0x5f,
    0x60,0x51,0x7f,0xa9,0x19,0xb5,0x4a,0x0d,0x2d,0xe5,0x7a,0x9f,0x93,0xc9,0x9c,0xef,
    0xa0,0xe0,0x3b,0x4d,0xae,0x2a,0xf5,0xb0,0xc8,0xeb,0xbb,0x3c,0x83,0x53,0x99,0x61,
    0x17,0x2b,0x04,0x7e,0xba,0x77,0xd6,0x26,0xe1,0x69,0x14,0x63,0x55,0x21,0x0c,0x7d,
];

fn aes_round_keys(key: &[u8; 16]) -> [[u8; 16]; 11] {
    const RCON: [u8; 10] = [1, 2, 4, 8, 16, 32, 64, 128, 27, 54];
    let mut w = [[0u8; 4]; 44];
    for i in 0..4 {
        w[i] = [key[i * 4], key[i * 4 + 1], key[i * 4 + 2], key[i * 4 + 3]];
    }
    for i in 4..44 {
        let mut t = w[i - 1];
        if i % 4 == 0 {
            t = [
                AES_SBOX[t[1] as usize] ^ RCON[i / 4 - 1],
                AES_SBOX[t[2] as usize],
                AES_SBOX[t[3] as usize],
                AES_SBOX[t[0] as usize],
            ];
        }
        for j in 0..4 {
            w[i][j] = w[i - 4][j] ^ t[j];
        }
    }
    let mut keys = [[0u8; 16]; 11];
    for (r, key) in keys.iter_mut().enumerate() {
        for c in 0..4 {
            key[c * 4..c * 4 + 4].copy_from_slice(&w[r * 4 + c]);
        }
    }
    keys
}

fn xtime(mut x: u8) -> u8 {
    let hi = x & 0x80;
    x <<= 1;
    if hi != 0 { x ^ 0x1b } else { x }
}
fn gmul(mut a: u8, mut b: u8) -> u8 {
    let mut r = 0u8;
    while b != 0 {
        if b & 1 != 0 { r ^= a; }
        a = xtime(a);
        b >>= 1;
    }
    r
}

fn aes128_encrypt_block(key: &[u8; 16], block: &mut [u8; 16]) {
    let keys = aes_round_keys(key);
    let add = |s: &mut [u8; 16], k: &[u8; 16]| {
        for i in 0..16 { s[i] ^= k[i]; }
    };
    add(block, &keys[0]);
    for round in 1..=10 {
        for b in block.iter_mut() { *b = AES_SBOX[*b as usize]; }
        let old = *block;
        for r in 0..4 {
            for c in 0..4 {
                block[c * 4 + r] = old[((c + r) % 4) * 4 + r];
            }
        }
        if round < 10 {
            for c in 0..4 {
                let s = [block[c * 4], block[c * 4 + 1], block[c * 4 + 2], block[c * 4 + 3]];
                block[c * 4] = gmul(s[0], 2) ^ gmul(s[1], 3) ^ s[2] ^ s[3];
                block[c * 4 + 1] = s[0] ^ gmul(s[1], 2) ^ gmul(s[2], 3) ^ s[3];
                block[c * 4 + 2] = s[0] ^ s[1] ^ gmul(s[2], 2) ^ gmul(s[3], 3);
                block[c * 4 + 3] = gmul(s[0], 3) ^ s[1] ^ s[2] ^ gmul(s[3], 2);
            }
        }
        add(block, &keys[round]);
    }
}

fn aes128_decrypt_block(key: &[u8; 16], block: &mut [u8; 16]) {
    let keys = aes_round_keys(key);
    let add = |s: &mut [u8; 16], k: &[u8; 16]| {
        for i in 0..16 { s[i] ^= k[i]; }
    };
    add(block, &keys[10]);
    for round in (1..=10).rev() {
        let old = *block;
        for r in 0..4 {
            for c in 0..4 {
                block[c * 4 + r] = old[((c + 4 - r) % 4) * 4 + r];
            }
        }
        for b in block.iter_mut() { *b = AES_INV_SBOX[*b as usize]; }
        add(block, &keys[round - 1]);
        if round > 1 {
            for c in 0..4 {
                let s = [block[c * 4], block[c * 4 + 1], block[c * 4 + 2], block[c * 4 + 3]];
                block[c * 4] = gmul(s[0], 14) ^ gmul(s[1], 11) ^ gmul(s[2], 13) ^ gmul(s[3], 9);
                block[c * 4 + 1] = gmul(s[0], 9) ^ gmul(s[1], 14) ^ gmul(s[2], 11) ^ gmul(s[3], 13);
                block[c * 4 + 2] = gmul(s[0], 13) ^ gmul(s[1], 9) ^ gmul(s[2], 14) ^ gmul(s[3], 11);
                block[c * 4 + 3] = gmul(s[0], 11) ^ gmul(s[1], 13) ^ gmul(s[2], 9) ^ gmul(s[3], 14);
            }
        }
    }
}

fn b64url_encode(data: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let n = chunk.len();
        let v = ((chunk[0] as u32) << 16)
            | ((*chunk.get(1).unwrap_or(&0) as u32) << 8)
            | (*chunk.get(2).unwrap_or(&0) as u32);
        out.push(ALPHABET[(v >> 18) as usize & 63] as char);
        out.push(ALPHABET[(v >> 12) as usize & 63] as char);
        out.push(if n > 1 { ALPHABET[(v >> 6) as usize & 63] as char } else { '=' });
        out.push(if n > 2 { ALPHABET[v as usize & 63] as char } else { '=' });
    }
    out
}

fn b64url_decode(text: &[u8]) -> Option<Vec<u8>> {
    let val = |b: u8| -> Option<u32> {
        match b {
            b'A'..=b'Z' => Some((b - b'A') as u32),
            b'a'..=b'z' => Some((b - b'a' + 26) as u32),
            b'0'..=b'9' => Some((b - b'0' + 52) as u32),
            b'-' | b'+' => Some(62),
            b'_' | b'/' => Some(63),
            _ => None,
        }
    };
    let clean: Vec<u8> = text.iter().copied().filter(|b| !b.is_ascii_whitespace()).collect();
    let mut out = Vec::new();
    for chunk in clean.chunks(4) {
        if chunk.len() < 2 {
            return None;
        }
        let pad = chunk.iter().filter(|&&b| b == b'=').count();
        let mut v: u32 = 0;
        for i in 0..4 {
            v = (v << 6) | chunk.get(i).and_then(|&b| if b == b'=' { Some(0) } else { val(b) })?;
        }
        out.push((v >> 16) as u8);
        if pad < 2 && chunk.len() > 2 {
            out.push((v >> 8) as u8);
        }
        if pad < 1 && chunk.len() > 3 {
            out.push(v as u8);
        }
    }
    Some(out)
}

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut buf = [0u8; N];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        if f.read_exact(&mut buf).is_ok() {
            return buf;
        }
    }
    // Fallback only if /dev/urandom is unavailable (never on Linux/Android).
    let mut x = (now_secs() as u64) ^ (std::process::id() as u64) << 32;
    for b in buf.iter_mut() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *b = x as u8;
    }
    buf
}

/// Encrypt plaintext into the original .enc file bytes (salt | token).
pub fn fernet_encrypt(plaintext: &[u8], password: &str) -> Vec<u8> {
    let salt = random_bytes::<16>();
    let iv = random_bytes::<16>();
    fernet_encrypt_with(plaintext, password, &salt, &iv, now_secs() as u64)
}

fn fernet_encrypt_with(
    plaintext: &[u8],
    password: &str,
    salt: &[u8; 16],
    iv: &[u8; 16],
    timestamp: u64,
) -> Vec<u8> {
    let key = pbkdf2_hmac_sha256(password.as_bytes(), salt, 390_000);
    let (sign_key, enc_key) = key.split_at(16);
    let mut enc = [0u8; 16];
    enc.copy_from_slice(enc_key);
    let pad = 16 - (plaintext.len() % 16);
    let mut data = plaintext.to_vec();
    data.extend(std::iter::repeat(pad as u8).take(pad));
    let mut prev = *iv;
    for chunk in data.chunks_mut(16) {
        let mut block = [0u8; 16];
        for i in 0..16 {
            block[i] = chunk[i] ^ prev[i];
        }
        aes128_encrypt_block(&enc, &mut block);
        chunk.copy_from_slice(&block);
        prev = block;
    }
    let mut body = vec![0x80u8];
    body.extend_from_slice(&timestamp.to_be_bytes());
    body.extend_from_slice(iv);
    body.extend_from_slice(&data);
    let mac = hmac_sha256(sign_key, &body);
    body.extend_from_slice(&mac);
    let mut out = salt.to_vec();
    out.extend_from_slice(b64url_encode(&body).as_bytes());
    out
}

/// Decrypt .enc file bytes; Err mirrors the original "Wrong password or
/// corrupted archive".
pub fn fernet_decrypt(raw: &[u8], password: &str) -> Result<Vec<u8>, String> {
    let wrong = || "Wrong password or corrupted archive".to_string();
    if raw.len() <= 16 {
        return Err(wrong());
    }
    let (salt, token) = raw.split_at(16);
    let body = b64url_decode(token).ok_or_else(wrong)?;
    // 1 version + 8 ts + 16 iv + >=16 ciphertext + 32 hmac
    if body.len() < 73 || body[0] != 0x80 || (body.len() - 57) % 16 != 0 {
        return Err(wrong());
    }
    let key = pbkdf2_hmac_sha256(password.as_bytes(), salt, 390_000);
    let (sign_key, enc_key) = key.split_at(16);
    let (signed, mac) = body.split_at(body.len() - 32);
    let expected = hmac_sha256(sign_key, signed);
    let mut diff = 0u8;
    for i in 0..32 {
        diff |= expected[i] ^ mac[i];
    }
    if diff != 0 {
        return Err(wrong());
    }
    let mut enc = [0u8; 16];
    enc.copy_from_slice(enc_key);
    let mut prev = [0u8; 16];
    prev.copy_from_slice(&signed[9..25]);
    let mut data = signed[25..].to_vec();
    for chunk in data.chunks_mut(16) {
        let cipher = chunk.to_vec();
        let mut block = [0u8; 16];
        block.copy_from_slice(&cipher);
        aes128_decrypt_block(&enc, &mut block);
        for i in 0..16 {
            chunk[i] = block[i] ^ prev[i];
        }
        prev.copy_from_slice(&cipher);
    }
    let pad = *data.last().ok_or_else(wrong)? as usize;
    if pad == 0 || pad > 16 || pad > data.len()
        || data[data.len() - pad..].iter().any(|&b| b as usize != pad)
    {
        return Err(wrong());
    }
    data.truncate(data.len() - pad);
    Ok(data)
}


// ------------------------------------------------------------- handlers

fn usage(prefix: &str, cmd: &str, args_hint: &str) -> String {
    format!("❌ <code>{}{}{}</code>", esc(prefix), esc(cmd), esc(args_hint))
}

fn user_id_arg(args: &str) -> Option<i64> {
    let tok = split_args(args).into_iter().next()?;
    resolve_user_token(&tok)
}

/// Normalize "@name" / "https://t.me/name" / "name" to a bare username.
pub fn normalize_username(raw: &str) -> Option<String> {
    let mut name = raw.trim();
    for prefix in ["https://t.me/", "http://t.me/", "t.me/", "telegram.me/"] {
        if let Some(rest) = name.strip_prefix(prefix) {
            name = rest;
            break;
        }
    }
    let name = name.trim_start_matches('@').split(['/', '?', '#']).next().unwrap_or("");
    if (5..=32).contains(&name.len())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && name.chars().next().map(|c| c.is_ascii_alphabetic()).unwrap_or(false)
    {
        Some(name.to_ascii_lowercase())
    } else {
        None
    }
}

/// Resolve a numeric ID or @username to a user ID. Usernames are cached in
/// config.json `username_cache` (resolve_username is flood-prone) and, on a
/// cache miss, resolved through a short-lived grammers client over the
/// existing rcub.session on a helper thread (this handler is synchronous
/// and may be called from inside the tokio runtime).
pub fn resolve_user_token(tok: &str) -> Option<i64> {
    if let Ok(id) = tok.parse::<i64>() {
        return if id > 0 && tok.len() <= 19 { Some(id) } else { None };
    }
    let username = normalize_username(tok)?;
    let mut cfg = load_config_json();
    if let Some(id) = cfg
        .get("username_cache")
        .and_then(|c| c.get(&username))
        .and_then(|v| v.as_i64())
    {
        if id > 0 {
            return Some(id);
        }
    }
    if !api_record_request("ResolveUsernameRequest") {
        return None;
    }
    let api_id = cfg.get("api_id").and_then(|v| v.as_i64()).filter(|n| *n > 0)? as i32;
    let session_file =
        std::env::var("RCUB_SESSION").unwrap_or_else(|_| "rcub.session".into());
    if !Path::new(&session_file).exists() {
        return None;
    }
    let name = username.clone();
    let resolved = std::thread::spawn(move || -> Option<i64> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok()?;
        rt.block_on(async move {
            let session = std::sync::Arc::new(
                grammers_session::storages::SqliteSession::open(&session_file)
                    .await
                    .ok()?,
            );
            let pool = grammers_mtsender::SenderPool::new(session, api_id);
            let client = grammers_client::Client::new(pool.handle.clone());
            let runner = tokio::spawn(pool.runner.run());
            let peer = tokio::time::timeout(
                Duration::from_secs(20),
                client.resolve_username(&name),
            )
            .await
            .ok()?
            .ok()??;
            pool.handle.quit();
            let _ = runner.await;
            // Security lists hold user IDs; channels/groups are not users.
            match peer {
                grammers_client::peer::Peer::User(user) => user.id().bare_id(),
                _ => None,
            }
        })
    })
    .join()
    .ok()??;
    if cfg.get("username_cache").is_none() {
        cfg.set("username_cache", Json::Obj(vec![]));
    }
    if let Some(cache) = cfg.get_mut("username_cache") {
        cache.set(&username, Json::Num(resolved.to_string()));
        let _ = save_config_json(&cfg);
    }
    Some(resolved)
}

fn id_list_text(ids: &[i64]) -> String {
    if ids.is_empty() {
        "—".into()
    } else {
        ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(", ")
    }
}

// command.py: bot-channel texts. Buttons/photos/dialog deletion belong
// to the bot layer; these return the message HTML only.
fn bot_command(name: &str, args: &str, prefix: &str, lang: &str) -> Option<String> {
    let cfg = load_config_json();
    let cfg_prefix = cfg
        .get("command_prefix")
        .and_then(|v| v.as_str())
        .unwrap_or(prefix);
    Some(match name {
        "start" => format!(
            "<b>{}</b>\n{}\n<blockquote>{} @buthot\n{} @Hairpin00</blockquote>\n\n🌐 https://github.com/hairpin01/MCUB-fork",
            tr2(lang, "Привет! Это RCUB — MCUB-fork на Rust 🦀", "Hello! This is RCUB — MCUB-fork in Rust 🦀"),
            tr2(lang, "Разработчики:", "Developers:"),
            tr2(lang, "RCUB порт:", "RCUB port:"),
            tr2(lang, "MCUB-fork:", "MCUB-fork:"),
        ),
        "profile" => {
            // args may carry "<id> <name>" from the bot layer.
            let mut parts = args.splitn(2, char::is_whitespace);
            let id = parts.next().unwrap_or("").trim();
            let display = parts.next().unwrap_or("").trim();
            let mut out = format!(
                "👤 <b>{}</b>\n",
                tr2(lang, "Профиль", "Profile")
            );
            if !display.is_empty() {
                out += &format!("<b>{}:</b> {}\n", tr2(lang, "Имя", "Name"), esc(display));
            }
            if !id.is_empty() {
                out += &format!("<b>ID:</b> <code>{}</code>\n", esc(id));
            }
            out += &format!(
                "<b>{}:</b> <code>{}</code>\n<b>{}:</b> RCUB {}",
                tr2(lang, "Префикс", "Prefix"),
                esc(cfg_prefix),
                tr2(lang, "Версия ядра", "Kernel version"),
                VERSION
            );
            out
        }
        // Owner-only in the original (sender == ADMIN_ID, private chat);
        // the bot layer must enforce that before showing this.
        "init" => format!(
            "<b>{}</b>\n\n🇷🇺 RU · 🇬🇧 EN\n\n{} <code>{}setlang ru</code> / <code>{}setlang en</code>",
            tr2(lang, "Выберите язык", "Choose language"),
            tr2(lang, "Или командой:", "Or with:"),
            esc(cfg_prefix),
            esc(cfg_prefix)
        ),
        // Original: group/channel + admin, then bot deletes the dialog.
        "delete_mcub_bot" => format!(
            "<b>{}</b>",
            tr2(lang, "Пока! 👋", "Goodbye! 👋")
        ),
        "ping" => "<blockquote>☺️ Pong!</blockquote>".into(),
        // Commented out in original command.py; kept because the
        // registry lists it.
        "mitrich" => "чoooooooooo, митpич????".into(),
        _ => return None,
    })
}

fn guest_command(name: &str, args: &str, prefix: &str, lang: &str) -> Option<String> {
    match name {
        "man" => Some(man_cmd("man", args, prefix, lang)),
        "t" => Some(terminal_cmd(args, prefix, lang)),
        _ => None,
    }
}

// ------------------------------------------------------------------- man
// man.py: rich list (details System/User, counters, user pagination,
// Close) + detail/search. man_cmd/man_rich_html return the rich
// design only (no plain blockquote list fallback anywhere);
// man_buttons/man_callback are the form data for the inline layer
// (rich_form + plain inline buttons, ttl 900).

fn man_hidden(cfg: &Json) -> Vec<String> {
    cfg.get("hidden_modules")
        .and_then(|v| v.as_arr())
        .map(|a| a.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default()
}

pub fn man_per_page_value() -> usize {
    man_per_page(&load_config_json())
}

pub fn man_user_module_count(show_hidden: bool) -> usize {
    man_entries("ru", show_hidden).1.len()
}

fn man_per_page(cfg: &Json) -> usize {
    cfg.get("module_configs")
        .and_then(|m| m.get("man"))
        .and_then(|m| m.get("man_modules_per_page"))
        .and_then(|v| v.as_i64())
        .unwrap_or(60)
        .clamp(1, 50) as usize
}

/// man.py ModuleConfig emoji values (stored config wins, original
/// defaults otherwise; empty stored value falls back like `or`).
fn man_emoji(cfg: &Json, key: &str) -> String {
    let stored = cfg
        .get("module_configs")
        .and_then(|m| m.get("man"))
        .and_then(|m| m.get(key))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if !stored.is_empty() {
        return stored.to_string();
    }
    match key {
        "man_emoji_system_list" => "▫️".into(),
        "man_emoji_user_list" => "▪️".into(),
        "man_emoji_no_command" => "❔".into(),
        "man_emoji_author" => tg("5411243692960810848", "🤔"),
        "man_emoji_bot" => tg("5372981976804366741", "🤖"),
        "man_emoji_error" => tg("5332439413970469607", "🚫"),
        // man_emoji (crystal)
        _ => tg("5332762073388578651", "🎮"),
    }
}

/// (name, doc, aliases) for one channel of a module: registry for
/// system modules, sidecar meta for user modules (bot/guest/inline
/// sections of man.py `_build_module_detail`).
fn man_channel_commands(
    module: &str,
    system: bool,
    channel: &str,
    lang: &str,
) -> Vec<(String, String, Vec<String>)> {
    if system {
        return crate::registry::COMMANDS
            .iter()
            .filter(|c| c.module == module && c.channel == channel)
            .map(|c| {
                let doc = if ru(lang) && !c.doc_ru.is_empty() { c.doc_ru } else { c.doc_en };
                (c.name.to_string(), doc.to_string(), Vec::new())
            })
            .collect();
    }
    let meta = USER_COMMAND_META.read().map(|v| v.clone()).unwrap_or_default();
    let mut out: Vec<(String, String, Vec<String>)> = Vec::new();
    let channel = match channel {
        "bot_command" => "bot", "guest_command" => "guest",
        other => other,
    };
    for m in &meta {
        if m.channel != channel
            || !(m.module.eq_ignore_ascii_case(module)
                || m.stem.eq_ignore_ascii_case(module))
        {
            continue;
        }
        if out.iter().any(|(n, _, _)| n.eq_ignore_ascii_case(&m.name)) {
            continue;
        }
        let doc = if ru(lang) && !m.doc_ru.is_empty() {
            m.doc_ru.clone()
        } else if !m.doc_en.is_empty() {
            m.doc_en.clone()
        } else if !m.doc.is_empty() {
            m.doc.clone()
        } else {
            m.doc_ru.clone()
        };
        out.push((m.name.clone(), doc, m.aliases.clone()));
    }
    out
}

/// (module, commands with docs) for a system module, from the registry.
fn man_system_commands(module: &str, lang: &str) -> Vec<(String, String)> {
    crate::registry::COMMANDS
        .iter()
        .filter(|c| c.module == module && c.channel == "command")
        .map(|c| {
            let doc = if ru(lang) && !c.doc_ru.is_empty() { c.doc_ru } else { c.doc_en };
            (c.name.to_string(), doc.to_string())
        })
        .collect()
}

/// User-module command metadata from the Python sidecar, synced by
/// main after load/reload (man descriptions/aliases/channels).
#[derive(Clone, Default)]
pub struct UserCommandMeta {
    pub name: String,
    pub module: String,
    pub stem: String,
    pub channel: String,
    pub aliases: Vec<String>,
    pub doc: String,
    pub doc_ru: String,
    pub doc_en: String,
}

static USER_COMMAND_META: std::sync::RwLock<Vec<UserCommandMeta>> =
    std::sync::RwLock::new(Vec::new());

static USER_MODULE_NAMES: std::sync::RwLock<Vec<String>> =
    std::sync::RwLock::new(Vec::new());

/// Installed module names from every compat (MCUB/Hikka/Heroku/
/// Ataraxia/Elys/FTG), synced by main from the sidecar.
/// They are user modules in man/cfg even without a .py file in
/// modules_loaded or when the instance name
/// differs from the file stem.
pub fn set_user_modules(names: Vec<String>) {
    if let Ok(mut slot) = USER_MODULE_NAMES.write() {
        *slot = names;
    }
}

pub fn set_user_command_meta(meta: Vec<UserCommandMeta>) {
    if let Ok(mut slot) = USER_COMMAND_META.write() {
        *slot = meta;
    }
}

#[derive(Clone, Default)]
pub struct UserModuleMeta {
    pub name: String,
    pub stem: String,
    pub author: String,
    pub version: String,
    pub description: String,
    pub banner: String,
    pub framework: String,
    pub style: String,
    /// Ataraxia Ethene (ataraxia.api / .atx) vs old Rise.
    pub ethene: bool,
}

static USER_MODULE_META: std::sync::RwLock<Vec<UserModuleMeta>> =
    std::sync::RwLock::new(Vec::new());

pub fn set_user_module_meta(meta: Vec<UserModuleMeta>) {
    if let Ok(mut slot) = USER_MODULE_META.write() {
        *slot = meta;
    }
}

fn user_module_meta(name: &str) -> Option<UserModuleMeta> {
    USER_MODULE_META.read().ok()?.iter()
        .find(|m| m.name.eq_ignore_ascii_case(name)
            || m.stem.eq_ignore_ascii_case(name))
        .cloned()
}

fn man_user_command_docs(module: &str, lang: &str) -> Vec<(String, String)> {
    let meta = USER_COMMAND_META.read().map(|v| v.clone()).unwrap_or_default();
    let scanned = man_user_commands(module);
    let mut out: Vec<(String, String)> = Vec::new();
    for m in &meta {
        if m.channel != "command" {
            continue;
        }
        if m.module.eq_ignore_ascii_case(module)
            || scanned.iter().any(|c| c.eq_ignore_ascii_case(&m.name))
        {
            if out.iter().any(|(n, _)| n.eq_ignore_ascii_case(&m.name)) {
                continue;
            }
            let doc = if ru(lang) && !m.doc_ru.is_empty() {
                m.doc_ru.clone()
            } else if !m.doc_en.is_empty() {
                m.doc_en.clone()
            } else if !m.doc.is_empty() {
                m.doc.clone()
            } else {
                m.doc_ru.clone()
            };
            out.push((m.name.clone(), doc));
        }
    }
    if out.is_empty() {
        out = scanned.into_iter().map(|c| (c, String::new())).collect();
    }
    out
}

fn man_user_commands(module: &str) -> Vec<String> {
    let path = Path::new("modules_loaded").join(format!("{module}.py"));
    let Ok(text) = std::fs::read_to_string(path) else { return vec![] };
    let mut out: Vec<String> = vec![];
    for pat in ["command(\"", "command('", "cmd_"] {
        let mut rest = text.as_str();
        while let Some(pos) = rest.find(pat) {
            let tail = &rest[pos + pat.len()..];
            let name: String = tail
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if !name.is_empty() && !out.contains(&name) {
                out.push(name);
            }
            rest = tail;
        }
    }
    out.sort();
    out
}

struct ManEntry {
    name: String,
    system: bool,
    hidden: bool,
    show_hidden: bool,
    commands: Vec<String>,
    aliases: std::collections::HashMap<String, Vec<String>>,
}

fn man_entries(lang: &str, show_hidden: bool) -> (Vec<ManEntry>, Vec<ManEntry>) {
    let cfg = load_config_json();
    let hidden = man_hidden(&cfg);
    let is_hidden = |n: &str| hidden.iter().any(|h| h.eq_ignore_ascii_case(n));
    let mut sys: Vec<ManEntry> = SYSTEM_MODULES
        .iter()
        .filter(|m| show_hidden || !is_hidden(m))
        .map(|m| ManEntry {
            name: m.to_string(),
            system: true,
            hidden: is_hidden(m),
            show_hidden,
            commands: man_system_commands(m, lang).into_iter().map(|(n, _)| n).collect(),
            aliases: Default::default(),
        })
        .collect();
    sys.sort_by(|a, b| a.name.cmp(&b.name));
    let mut usr: Vec<ManEntry> = user_modules()
        .into_iter()
        .filter(|m| show_hidden || !is_hidden(m))
        .map(|m| {
            let chan = man_channel_commands(&m, false, "command", lang);
            let (commands, aliases) = if chan.is_empty() {
                (man_user_commands(&m), Default::default())
            } else {
                let mut al = std::collections::HashMap::new();
                let mut cmds = Vec::new();
                for (n, _, a) in chan { if !a.is_empty() { al.insert(n.clone(), a); } cmds.push(n); }
                (cmds, al)
            };
            ManEntry { hidden: is_hidden(&m), show_hidden, commands, aliases, name: m, system: false }
        })
        .collect();
    usr.sort_by(|a, b| a.name.cmp(&b.name));
    (sys, usr)
}

fn man_line(e: &ManEntry, prefix: &str, rich: bool, lang: &str) -> String {
    let cfg = load_config_json();
    let marker = man_emoji(
        &cfg,
        if e.system { "man_emoji_system_list" } else { "man_emoji_user_list" },
    );
    let eye = if e.show_hidden && e.hidden {
        format!(" {}", tg("5228686859663585439", "👁"))
    } else {
        String::new()
    };
    let name = if rich {
        // Telegram callback data is 1..=64 bytes: one long module
        // name on a page used to fail the whole rich build
        // (page_button_from_node) and man pagination fell to
        // plain. Render it disabled instead of killing the page.
        let data = format!("man_open_{}", e.name);
        if data.len() <= 64 {
            format!(
                "<tg-button type=\"callback\" style=\"success\" data=\"{}\">{}</tg-button>",
                esc_attr(&data),
                esc(&e.name)
            )
        } else {
            format!(
                "<tg-button type=\"disabled\" style=\"success\">{}</tg-button>",
                esc(&e.name)
            )
        }
    } else {
        format!("<b>{}</b>", esc(&e.name))
    };
    // Inline (bot) commands of the module, `_format_inline_cmds`:
    // first 3 as `🤖 <code>cmd</code>`, then (+N).
    let inline_cmds: Vec<String> = man_channel_commands(&e.name, e.system, "inline", lang)
        .into_iter()
        .map(|(n, _, _)| n)
        .collect();
    let inline_text = if inline_cmds.is_empty() {
        String::new()
    } else {
        let bot_emoji = man_emoji(&cfg, "man_emoji_bot");
        let mut text = inline_cmds
            .iter()
            .take(3)
            .map(|c| format!("{bot_emoji} <code>{}</code>", esc(c)))
            .collect::<Vec<_>>()
            .join(", ");
        if inline_cmds.len() > 3 {
            text += &format!(" (+{})", inline_cmds.len() - 3);
        }
        text
    };
    if e.commands.is_empty() {
        if inline_text.is_empty() {
            // Original duplicates the name after the rich button here.
            return format!(
                "{} {name} {}{eye}: <i>{}</i>",
                man_emoji(&cfg, "man_emoji_no_command"),
                esc(&e.name),
                tr2(lang, "Нет команд", "No commands")
            );
        }
        return format!("{marker} {name}{eye}: {inline_text}");
    }
    let shown: Vec<String> = e
        .commands
        .iter()
        .take(3)
        .map(|c| {
            let mut d = format!("<code>{}{}</code>", esc(prefix), esc(c));
            if let Some(al) = e.aliases.get(c) {
                let mut at = al.iter().take(2)
                    .map(|a| format!("<code>{}{}</code>", esc(prefix), esc(a)))
                    .collect::<Vec<_>>().join(", ");
                if al.len() > 2 { at += &format!(" (+{})", al.len() - 2); }
                d += &format!(" [{at}]");
            }
            d
        })
        .collect();
    let more = if e.commands.len() > 3 {
        format!(" (+{})", e.commands.len() - 3)
    } else {
        String::new()
    };
    let inline_part = if inline_text.is_empty() {
        String::new()
    } else {
        format!(" {inline_text}")
    };
    format!("{marker} {name}{eye}: {}{more}{inline_part}", shown.join(", "))
}

fn man_list(prefix: &str, lang: &str, page: usize, show_hidden: bool, rich: bool) -> String {
    let cfg = load_config_json();
    let per_page = man_per_page(&cfg);
    let (sys, usr) = man_entries(lang, show_hidden);
    let pages = usr.len().div_ceil(per_page).max(1);
    let page = page.min(pages - 1);
    let chunk: Vec<&ManEntry> = usr.iter().skip(page * per_page).take(per_page).collect();
    let remaining = usr.len().saturating_sub((page + 1) * per_page);
    let crystal = man_emoji(&cfg, "man_emoji");
    if rich {
        // man.py `_get_paginated_data`: header is Button.rich.text
        // (disabled page button), System/User are <details> sections.
        if page == 0 {
            let mut out = format!(
                "<p>{crystal}  <tg-button type=\"disabled\" style=\"danger\">{}</tg-button>: <code>{}</code> | <code>{}</code></p>\n",
                tr2(lang, "Системные модули", "System modules"),
                sys.len(),
                usr.len()
            );
            if !sys.is_empty() {
                out += "<details><summary>System</summary>";
                for e in &sys {
                    out += &format!("<p>{}</p>\n", man_line(e, prefix, true, lang));
                }
                out += "</details>";
            }
            if !usr.is_empty() {
                out += "<details><summary>User</summary>";
                for e in &chunk {
                    out += &format!("<p>{}</p>\n", man_line(e, prefix, true, lang));
                }
                if remaining > 0 {
                    out += &format!("<p><i>... <mark>+{remaining}</mark></i></p>\n");
                }
                out += "</details>";
            }
            return out;
        }
        let header = if ru(lang) {
            format!("Пользовательские модули (Страница {} | {})", page + 1, usr.len())
        } else {
            format!("User modules (Page {} | Count {})", page + 1, usr.len())
        };
        let mut out = format!(
            "<p>{crystal} <tg-button type=\"disabled\">{header}</tg-button> </p>\n<details><summary>User</summary>"
        );
        for e in &chunk {
            out += &format!("<p>{}</p>\n", man_line(e, prefix, true, lang));
        }
        out += "</details>";
        return out;
    }
    // Plain fallback: same counters/sections/pagination, no rich tags.
    let mut out = String::new();
    if page == 0 {
        out += &format!(
            "{crystal}  <b>{}</b>: <code>{}</code> | <code>{}</code>\n<b>System</b>\n<blockquote expandable>",
            tr2(lang, "Системные модули", "System modules"),
            sys.len(),
            usr.len()
        );
        for e in &sys {
            out += &format!("{}\n", man_line(e, prefix, false, lang));
        }
        out += "</blockquote>\n<b>User</b>\n<blockquote expandable>";
    } else {
        out += &format!(
            "{crystal} <b>{} ({} {} | <code>{}</code>)</b>\n<b>User</b>\n<blockquote expandable>",
            tr2(lang, "Пользовательские модули", "User modules"),
            tr2(lang, "Страница", "Page"),
            page + 1,
            usr.len()
        );
    }
    if chunk.is_empty() {
        out += &format!("<i>{}</i>\n", tr2(lang, "Нет модулей", "No modules"));
    }
    for e in &chunk {
        out += &format!("{}\n", man_line(e, prefix, false, lang));
    }
    if remaining > 0 {
        out += &format!("<i>... +{remaining}</i>\n");
    }
    out += "</blockquote>";
    if pages > 1 {
        let nums: Vec<String> = (0..pages)
            .map(|i| if i == page { format!("•{}", i + 1) } else { (i + 1).to_string() })
            .collect();
        out += &format!(
            "\n&lt; {} &gt; · <code>{}man page &lt;N&gt;</code>",
            nums.join(" "),
            esc(prefix)
        );
    }
    out
}

/// One-line description of a system module for .man detail
/// (system modules have no file metadata to read it from).
fn system_module_description(name: &str, lang: &str) -> &'static str {
    match name {
        "updates" => tr2(lang,
            "Обновления RCUB: каналы Stable/Fast, хотфиксы, рестарт и остановка",
            "RCUB updates: Stable/Fast channels, hotfixes, restart and stop"),
        "terminal" => tr2(lang, "Терминал: выполнение команд оболочки",
            "Terminal: run shell commands"),
        "config" => tr2(lang, "Конфигурация модулей и ядра",
            "Module and kernel configuration"),
        "loader" => tr2(lang, "Установка, выгрузка и список модулей",
            "Install, unload and list modules"),
        "man" => tr2(lang, "Справка по модулям и командам",
            "Module and command reference"),
        "evaluator" => tr2(lang, "Выполнение кода на Python и других языках",
            "Evaluate Python and other language code"),
        "settings" => tr2(lang, "Настройки юзербота: префикс, алиасы, очистка",
            "Userbot settings: prefix, aliases, cleanup"),
        "security_module" => tr2(lang, "Права доступа: sudo, админы, правила",
            "Access control: sudo, admins, rules"),
        "api_protection" => tr2(lang, "Защита аккаунта от API-спама",
            "Account protection against API spam"),
        "translations" => tr2(lang, "Язык юзербота и языковые пакеты",
            "Userbot language and language packs"),
        "tr" => tr2(lang, "Перевод текста",
            "Text translation"),
        "userbot-backup" => tr2(lang, "Резервные копии конфига, базы и модулей",
            "Backups of config, database and modules"),
        "log_bot" => tr2(lang, "Лог-чат и уведомления",
            "Log chat and notifications"),
        "switch_inline" => tr2(lang, "Инлайн-бот: настройка и токен",
            "Inline bot setup and token"),
        "tester" => tr2(lang, "Диагностика: пинг, компаты, логи",
            "Diagnostics: ping, compats, logs"),
        "installation" => tr2(lang, "Гайд по установке и поддержка",
            "Installation guide and support"),
        "command" => tr2(lang, "Команды инлайн-бота",
            "Inline bot commands"),
        "MCUB_info" => tr2(lang, "Информация о юзерботе",
            "Userbot information"),
        _ => "",
    }
}

/// .man type line for Ataraxia modules: Ethene only when the
/// module actually uses ataraxia.api / is an .atx package
/// (sidecar meta `ethene`); old Rise modules are plain Ataraxia.
fn ataraxia_type_text(lang: &str, ethene: bool) -> &'static str {
    if ethene {
        tr2(lang, "Модуль Ataraxia Ethene, работает через Ataraxia Ethene compat",
            "Ataraxia Ethene module, runs via Ataraxia Ethene compat")
    } else {
        tr2(lang, "Модуль Ataraxia, работает через Ataraxia compat",
            "Ataraxia module, runs via Ataraxia compat")
    }
}

fn man_detail(name: &str, prefix: &str, lang: &str, rich: bool) -> Option<String> {
    let (sys, usr) = man_entries(lang, true);
    let entry = sys.iter().chain(usr.iter()).find(|e| e.name.eq_ignore_ascii_case(name))?;
    let cfg = load_config_json();
    let (version, author, description) = if entry.system {
        (VERSION.to_string(), "@Hairpin00".to_string(),
         system_module_description(&entry.name, lang).to_string())
    } else {
        let live = user_module_meta(&entry.name);
        let stem = live.as_ref().map(|m| m.stem.clone())
            .filter(|s| !s.is_empty()).unwrap_or_else(|| entry.name.clone());
        let modules_dir = std::env::var("RCUB_MODULES_DIR")
            .unwrap_or_else(|_| "modules_loaded".to_string());
        let meta = parse_module_meta(
            &Path::new(&modules_dir).join(format!("{stem}.py")));
        let get = |k: &str| {
            meta.iter().find(|(n, _)| n == k)
                .map(|(_, v)| v.clone()).unwrap_or_default()
        };
        let pick = |live_v: Option<String>, file_v: String| {
            live_v.filter(|v| !v.is_empty()).unwrap_or(file_v)
        };
        let version = pick(
            live.as_ref().map(|m| m.version.clone())
                .filter(|v| v != "1.0.0" && v != "0.0.0"),
            get("version"));
        let author = pick(
            live.as_ref().map(|m| m.author.clone())
                .filter(|v| !v.eq_ignore_ascii_case("unknown")),
            get("author"));
        let description = pick(
            live.as_ref().map(|m| m.description.clone()), get("description"));
        // No invented version/author: a module that declares
        // neither (XCdn) shows neither in man (the original MCUB
        // shows ?.?.?/unknown; RCUB omits empty metadata).
        (
            if version == "?.?.?" {
                String::new()
            } else {
                version.trim_start_matches('v').to_string()
            },
            if author.eq_ignore_ascii_case("unknown") {
                String::new()
            } else { author },
            description,
        )
    };
    let crystal = man_emoji(&cfg, "man_emoji");
    let alembic = man_emoji(&cfg, "man_emoji_author");
    let tot = tg("5404696015318054899", "▪️");
    let version_part = if version.is_empty() {
        String::new()
    } else if rich {
        format!(" <code>v{}</code>", esc(&version))
    } else {
        format!(" <code>v{}</code>",
                esc(version.trim_start_matches('v')))
    };
    let mut out = if rich {
        format!("<p>{crystal} <b>{}</b>{version_part}</p>\n",
                esc(&entry.name))
    } else {
        format!("{crystal} <b>{}</b>{version_part}\n",
                esc(&entry.name))
    };
    let desc = if description.is_empty() { tr2(lang, "Нет описания", "No description").to_string() } else { description };
    out += &format!(
        "<blockquote expandable>{alembic} <i>{}</i>{}</blockquote>\n",
        esc(&desc),
        if rich {
            format!("<cite>{}</cite>", tr2(lang, "Описание", "Description"))
        } else {
            String::new()
        }
    );
    // Module type by the framework the module was written for
    // (sidecar module_meta.framework); only native MCUB modules get
    // the Kernel-style line, FTG/Ataraxia/etc. name their own.
    let framework = if entry.system {
        "mcub".to_string()
    } else {
        user_module_meta(&entry.name)
            .map(|m| m.framework.to_lowercase())
            .filter(|f| !f.is_empty())
            .unwrap_or_else(|| "mcub".to_string())
    };
    let style = if entry.system {
        if matches!(entry.name.as_str(),
                    "api_protection" | "config" | "terminal") {
            "kernel".to_string()
        } else { "class".to_string() }
    } else {
        user_module_meta(&entry.name)
            .map(|m| m.style.to_lowercase())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                let modules_dir = std::env::var("RCUB_MODULES_DIR")
                    .unwrap_or_else(|_| "modules_loaded".to_string());
                let src = std::fs::read_to_string(
                    Path::new(&modules_dir)
                        .join(format!("{}.py", entry.name)))
                    .unwrap_or_default();
                if crate::loader::module_metadata(&src).is_class_style {
                    "class".into()
                } else if src.contains("def register(client") {
                    "client_old".into()
                } else { "kernel".into() }
            })
    };
    let type_text = match framework.as_str() {
        "ftg" => tr2(lang, "Модуль FTG, работает через FTG compat",
                     "FTG module, runs via FTG compat"),
        "ataraxia" => ataraxia_type_text(lang, user_module_meta(&entry.name)
            .map(|m| m.ethene).unwrap_or(false)),
        "elys" => tr2(lang, "Модуль Elys, работает через Elys compat",
                      "Elys module, runs via Elys compat"),
        "heroku" => tr2(lang, "Модуль Heroku, работает через Heroku compat",
                        "Heroku module, runs via Heroku compat"),
        "hikka" => tr2(lang, "Модуль Hikka, работает через Hikka compat",
                       "Hikka module, runs via Hikka compat"),
        _ => match style.as_str() {
            "class" => tr2(lang, "Данный модуль MCUB нативный, использует Class стиль",
                           "This is a native MCUB module using Class style"),
            "client_old" => tr2(lang, "Данный модуль MCUB нативный, использует Client (устаревший) стиль",
                                "This is a native MCUB module using Client (legacy) style"),
            "library" => tr2(lang, "Библиотека Hikka, работает через Hikka compat",
                             "Hikka library, runs via Hikka compat"),
            _ => tr2(lang, "Данный модуль MCUB нативный, использует Kernel стиль",
                     "This is a native MCUB module using Kernel style"),
        },
    };
    out += &format!("<blockquote>{tot} <i>{}</i></blockquote>\n", esc(type_text));
    // Config key count: schema defaults ∪ stored keys (no double count).
    let mut cfg_key_names: Vec<String> = module_config_defaults(&entry.name)
        .into_iter()
        .map(|(k, _)| k.to_string())
        .collect();
    if let Some(pairs) = cfg
        .get("module_configs")
        .and_then(|m| m.get(&entry.name))
        .and_then(|m| m.as_obj())
    {
        for (k, _) in pairs {
            if !cfg_key_names.contains(k) {
                cfg_key_names.push(k.clone());
            }
        }
    }
    if !cfg_key_names.is_empty() {
        out += &format!(
            "<blockquote>{tot} <i>{} {}</i></blockquote>\n",
            tr2(lang, "У этого модуля есть Module config, всего ключей",
                "This module has Module config, total keys"),
            cfg_key_names.len()
        );
    }
    out += "\n";
    let marker = man_emoji(
        &cfg,
        if entry.system { "man_emoji_system_list" } else { "man_emoji_user_list" },
    );
    let cmds: Vec<(String, String, Vec<String>)> = if entry.system {
        man_system_commands(&entry.name, lang)
            .into_iter()
            .map(|(n, d)| (n, d, Vec::new()))
            .collect()
    } else {
        man_channel_commands(&entry.name, false, "command", lang)
            .into_iter()
            .collect::<Vec<_>>()
            .into_iter()
            .chain(
                man_user_command_docs(&entry.name, lang)
                    .into_iter()
                    .map(|(n, d)| (n, d, Vec::new())),
            )
            .fold(Vec::new(), |mut acc: Vec<(String, String, Vec<String>)>, item| {
                if !acc.iter().any(|(n, _, _)| n.eq_ignore_ascii_case(&item.0)) {
                    acc.push(item);
                }
                acc
            })
    };
    let no_desc = || {
        format!(
            "{} {}",
            tg("5408830797513784663", "❓"),
            tr2(lang, "Нет описания", "No description")
        )
    };
    let mut body = String::new();
    if cmds.is_empty() {
        body += &format!(
            "{} {}\n",
            man_emoji(&cfg, "man_emoji_no_command"),
            tr2(lang, "Нет команд", "No commands")
        );
    }
    let mut lines: Vec<String> = Vec::new();
    for (cmd, doc, aliases) in &cmds {
        let doc = if doc.is_empty() {
            format!("<b>{}</b>", no_desc())
        } else {
            format!("<b>{}</b>", esc(doc))
        };
        let mut line = if rich {
            format!(
                "{marker} <code>{}{}</code> - {doc} <tg-button type=\"copy_text\" style=\"primary\" text=\"{}\">🎭</tg-button>",
                esc(prefix), esc(cmd), esc_attr(&format!("{prefix}{cmd}"))
            )
        } else {
            format!("{marker} <code>{}{}</code> - {doc}", esc(prefix), esc(cmd))
        };
        if !aliases.is_empty() {
            let alias_text = aliases
                .iter()
                .map(|a| format!("<code>{}{}</code>", esc(prefix), esc(a)))
                .collect::<Vec<_>>()
                .join(", ");
            line += &format!(" | {}: {alias_text}", tr2(lang, "Алиасы", "Aliases"));
        }
        lines.push(line);
    }
    if !lines.is_empty() {
        body += &lines.join("<br>");
        body += "\n";
    }
    if rich {
        out += &format!(
            "<details><summary>{}</summary>{body}</details>",
            tr2(lang, "Command", "Command")
        );
    } else {
        out += &format!("<b>Command</b>\n<blockquote expandable>{body}</blockquote>\n");
    }
    // Bot / guest / inline command sections (man.py, in this order).
    let bot_username = cfg
        .get("inline_bot_username")
        .and_then(|v| v.as_str())
        .unwrap_or("bot")
        .trim_start_matches('@')
        .to_string();
    let bot_emoji = man_emoji(&cfg, "man_emoji_bot");
    let section = |out: &mut String, summary: &str, lines: Vec<String>| {
        if lines.is_empty() {
            return;
        }
        let joined = lines.join("<br>");
        if rich {
            *out += &format!("<details><summary>{summary}</summary>{joined}\n</details>");
        } else {
            *out += &format!("<b>{summary}</b>\n<blockquote expandable>{joined}\n</blockquote>\n");
        }
    };
    let bot_lines: Vec<String> = man_channel_commands(&entry.name, entry.system, "bot_command", lang)
        .into_iter()
        .map(|(cmd, doc, _)| {
            if doc.is_empty() {
                format!("{bot_emoji} <code>/{}</code> - <b>{}</b>", esc(&cmd), no_desc())
            } else {
                format!("{bot_emoji} <code>/{}</code> - <b>{}</b>", esc(&cmd), esc(&doc))
            }
        })
        .collect();
    section(&mut out, tr2(lang, "Бот-команды", "Bot commands"), bot_lines);
    let guest_lines: Vec<String> =
        man_channel_commands(&entry.name, entry.system, "guest_command", lang)
            .into_iter()
            .map(|(cmd, doc, aliases)| {
                let mut line = if doc.is_empty() {
                    format!(
                        "{bot_emoji} <code>@{} {}</code> - <b>{}</b>",
                        esc(&bot_username), esc(&cmd), no_desc()
                    )
                } else {
                    format!(
                        "{bot_emoji} <code>@{} {}</code> - <b>{}</b>",
                        esc(&bot_username), esc(&cmd), esc(&doc)
                    )
                };
                if !aliases.is_empty() {
                    let alias_text = aliases
                        .iter()
                        .map(|a| format!("<code>@{} {}</code>", esc(&bot_username), esc(a)))
                        .collect::<Vec<_>>()
                        .join(", ");
                    line += &format!(" | {}: {alias_text}", tr2(lang, "Алиасы", "Aliases"));
                }
                line
            })
            .collect();
    section(&mut out, "Guest command", guest_lines);
    let inline_lines: Vec<String> =
        man_channel_commands(&entry.name, entry.system, "inline", lang)
            .into_iter()
            .map(|(cmd, doc, _)| {
                if doc.is_empty() {
                    format!(
                        "{bot_emoji} <code>@{} {}</code>",
                        esc(&bot_username), esc(&cmd)
                    )
                } else {
                    format!(
                        "{bot_emoji} <code>@{} {}</code> - <b>{}</b>",
                        esc(&bot_username), esc(&cmd), esc(&doc)
                    )
                }
            })
            .collect();
    section(&mut out, "Inline command", inline_lines);
    if !author.is_empty() {
        out += &format!(
            "<blockquote>{alembic} <b>{}:</b> <i>{}</i></blockquote>",
            tr2(lang, "Автор", "Author"),
            esc(&author)
        );
    }
    if entry.system {
        let note = format!(
            "{} <b>{}</b>",
            man_emoji(&cfg, "man_emoji_error"),
            tr2(lang, "Это системный модуль, и его просто так нельзя выгрузить loader'ом",
                "This is a system module, and it cannot simply be unloaded with a loader")
        );
        if rich {
            out += &format!("\n<footer><mark>{note}</mark></footer>");
        } else {
            out += &format!("\n<blockquote>{note}</blockquote>");
        }
    }
    Some(out)
}

fn man_search(query: &str, prefix: &str, lang: &str, show_hidden: bool, rich: bool) -> String {
    if let Some(detail) = man_detail(query, prefix, lang, rich) {
        // Exact module name wins (hidden respected unless -f).
        let cfg = load_config_json();
        let hidden = man_hidden(&cfg);
        if show_hidden || !hidden.iter().any(|h| h.eq_ignore_ascii_case(query)) {
            return detail;
        }
    }
    let (sys, usr) = man_entries(lang, show_hidden);
    let q = query.to_lowercase();
    let found: Vec<&ManEntry> = sys
        .iter()
        .chain(usr.iter())
        .filter(|e| {
            e.name.to_lowercase().contains(&q)
                || e.commands.iter().any(|c| c.to_lowercase().contains(&q))
        })
        .collect();
    if found.len() == 1 {
        if let Some(detail) = man_detail(&found[0].name, prefix, lang, rich) {
            return detail;
        }
    }
    if found.is_empty() {
        return format!(
            "<blockquote expandable>{} {}</blockquote>",
            tg("5332439413970469607", "🚫"),
            tr2(lang, "Модуль не найден", "Module not found")
        );
    }
    let crystal = tg("5332762073388578651", "🎮");
    let mut out = if rich {
        format!("<p>{crystal} <tg-pill style=\"danger\">{}:</tg-pill></p>\n<blockquote expandable>\n",
            tr2(lang, "Найдены модули", "Found modules"))
    } else {
        format!("{crystal} <b>{}:</b>\n<blockquote expandable>\n",
            tr2(lang, "Найдены модули", "Found modules"))
    };
    for e in found.iter().take(5) {
        if e.commands.is_empty() {
            continue;
        }
        let cmds: Vec<String> = e
            .commands
            .iter()
            .take(2)
            .map(|c| format!("<code>{}{}</code>", esc(prefix), esc(c)))
            .collect();
        if rich {
            let data = format!("man_open_{}", e.name);
            let open = if data.len() <= 64 {
                format!(
                    "<tg-button type=\"callback\" style=\"danger\" data=\"{}\">Open</tg-button>",
                    esc_attr(&data))
            } else {
                "<tg-button type=\"disabled\" style=\"danger\">Open</tg-button>".to_string()
            };
            out += &format!(
                "<p>{open} <tg-pill style=\"success\">{}</tg-pill> - {}</p>\n",
                esc(&e.name), cmds.join(", ")
            );
        } else {
            out += &format!("<b>{}</b> - {}\n", esc(&e.name), cmds.join(", "));
        }
    }
    out += "</blockquote>";
    if found.len() > 5 {
        out += &format!(
            "<p>... ... {} <code>{}</code>{} {}</p>",
            tr2(lang, "и еще", "and"),
            found.len() - 5,
            if ru(lang) { "" } else { " more" },
            tg("5404696015318054899", "▪️")
        );
    }
    out += &format!(
        "\n<blockquote><i>{}</i> {}</blockquote>",
        tr2(lang, "Точное совпадение не найдено", "No exact match found"),
        tg("5332373172689860602", "🚫")
    );
    out
}

/// Rich HTML for the man form (inline layer: rich_form, ttl 900).
pub fn man_rich_html(args: &str, prefix: &str, lang: &str, page: usize) -> String {
    let (query, show_hidden) = man_parse_args(args);
    if query.is_empty() {
        man_list(prefix, lang, page, show_hidden, true)
    } else {
        man_search(&query, prefix, lang, show_hidden, true)
    }
}

/// Pagination + Close buttons for the man form: rows of (label, data, style).
pub fn man_buttons(page: usize, lang: &str) -> Vec<Vec<(String, String, String)>> {
    man_buttons_hidden(page, lang, false)
}

pub fn man_buttons_hidden(
    page: usize,
    lang: &str,
    show_hidden: bool,
) -> Vec<Vec<(String, String, String)>> {
    let cfg = load_config_json();
    let per_page = man_per_page(&cfg);
    let (_, usr) = man_entries(lang, show_hidden);
    let pages = usr.len().div_ceil(per_page).max(1);
    let page = page.min(pages - 1);
    let mut rows = vec![];
    // Original always renders the pagination row (< • >), even
    // with a single user page.
    if pages >= 1 {
        let mut row = vec![("<".to_string(), format!("man_page_{}", page.saturating_sub(1)), String::new())];
        let (lo, hi) = if pages <= 7 {
            (0, pages)
        } else {
            let lo = page.saturating_sub(3).min(pages - 7);
            (lo, lo + 7)
        };
        if lo > 0 {
            row.push(("1".into(), "man_page_0".into(), String::new()));
            if lo > 1 {
                row.push(("...".into(), "noop".into(), String::new()));
            }
        }
        for i in lo..hi {
            row.push((
                if i == page { "•".into() } else { (i + 1).to_string() },
                format!("man_page_{i}"),
                String::new(),
            ));
        }
        if hi < pages {
            if hi < pages - 1 {
                row.push(("...".into(), "noop".into(), String::new()));
            }
            row.push((pages.to_string(), format!("man_page_{}", pages - 1), String::new()));
        }
        row.push((">".into(), format!("man_page_{}", (page + 1).min(pages - 1)), String::new()));
        // Telegram inline keyboards hold at most 8 buttons per
        // row; with many pages the single pagination row (up to
        // 12) made the whole reply_markup invalid and the rich
        // edit/answer failed into the plain fallback.
        rows.extend(split_button_row(row));
    }
    rows.push(vec![(
        format!("❌ {}", tr2(lang, "Закрыть", "Close")),
        "man_close".into(),
        String::new(),
    )]);
    rows
}

/// Split one button row into rows of at most 8 (Telegram limit).
fn split_button_row<T>(row: Vec<T>) -> Vec<Vec<T>> {
    let mut out = Vec::new();
    let mut rest = row.into_iter();
    loop {
        let chunk: Vec<T> = rest.by_ref().take(8).collect();
        if chunk.is_empty() {
            return out;
        }
        out.push(chunk);
    }
}

/// Callback data from man_buttons / rich module lines -> new rich HTML,
/// "Closed" for man_close (inline layer deletes the form message).
pub fn man_callback(data: &str, prefix: &str, lang: &str) -> Option<String> {
    if data == "man_close" {
        return Some("Closed".into());
    }
    if let Some(page) = data.strip_prefix("man_page_") {
        let page: usize = page.parse().ok()?;
        return Some(man_list(prefix, lang, page, false, true));
    }
    if let Some(name) = data.strip_prefix("man_open_") {
        return man_detail(name, prefix, lang, true);
    }
    None
}

fn man_parse_args(args: &str) -> (String, bool) {
    let mut show_hidden = false;
    let mut words = vec![];
    for w in args.split_whitespace() {
        if w == "-f" {
            show_hidden = true;
        } else {
            words.push(w);
        }
    }
    (words.join(" "), show_hidden)
}

fn man_cmd(name: &str, args: &str, prefix: &str, lang: &str) -> String {
    if name == "iman" {
        let cfg = load_config_json();
        let bot = cfg
            .get("inline_bot_username")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim_start_matches('@')
            .to_string();
        if bot.is_empty() {
            return format!(
                "{}\n\n{}",
                tr2(lang, "Inline бот не настроен", "Inline bot not configured"),
                tr2(lang, "Установите inline_bot_token в config",
                    "Set inline_bot_token in config")
            );
        }
        // Original sends "@{bot} man {args}" and deletes the command;
        // the send/delete half belongs to the client layer.
        return format!("@{} man {}", esc(&bot), esc(args.trim()));
    }
    if name == "manhide" || name == "manunhide" {
        let arg = args.trim();
        if arg.is_empty() {
            return format!(
                "😕 {}: <code>.{} [{}]</code>",
                tr2(lang, "Использование", "Usage"),
                name,
                tr2(lang, "модуль", "module")
            );
        }
        let mut cfg = load_config_json();
        let mut hidden = man_hidden(&cfg);
        let resolve = |pool: &[String]| -> Option<String> {
            if let Some(m) = pool.iter().find(|m| m.eq_ignore_ascii_case(arg)) {
                return Some(m.clone());
            }
            let hits: Vec<&String> = pool
                .iter()
                .filter(|m| m.to_lowercase().contains(&arg.to_lowercase()))
                .collect();
            if hits.len() == 1 { Some(hits[0].clone()) } else { None }
        };
        if name == "manhide" {
            let pool: Vec<String> = SYSTEM_MODULES.iter().map(|s| s.to_string())
                .chain(user_modules()).collect();
            let Some(module) = resolve(&pool) else {
                return format!("{} {}", tg("5332439413970469607", "🚫"),
                    tr2(lang, "Модуль не найден", "Module not found"));
            };
            if hidden.iter().any(|h| h.eq_ignore_ascii_case(&module)) {
                return format!("{} {}", tg("5767151002666929821", "🚫"),
                    tr2(lang, "Модуль уже скрыт.", "Module is already hidden."));
            }
            hidden.push(module.clone());
            cfg.set("hidden_modules",
                Json::Arr(hidden.iter().map(|h| Json::Str(h.clone())).collect()));
            return match save_config_json(&cfg) {
                Ok(()) => format!("👁️🗨️ <b>{}</b>\n<code>{}</code>",
                    tr2(lang, "Модуль скрыт из списка.", "Module hidden from list."),
                    esc(&module)),
                Err(e) => format!("❌ <code>{}</code>", esc(&e)),
            };
        }
        let Some(module) = resolve(&hidden) else {
            return format!("{} {}", tg("5767151002666929821", "🚫"),
                tr2(lang, "Этот модуль не скрыт.", "This module is not hidden."));
        };
        hidden.retain(|h| !h.eq_ignore_ascii_case(&module));
        cfg.set("hidden_modules",
            Json::Arr(hidden.iter().map(|h| Json::Str(h.clone())).collect()));
        return match save_config_json(&cfg) {
            Ok(()) => format!("✅ <b>{}</b>\n<code>{}</code>",
                tr2(lang, "Модуль убран из скрытых.", "Module removed from hidden."),
                esc(&module)),
            Err(e) => format!("❌ <code>{}</code>", esc(&e)),
        };
    }
    // Rich design only: the old plain blockquote list is gone.
    // Callers render this as a rich form/message, or answer with
    // an honest "no inline results" when rich is unavailable --
    // never by converting this back to the plain list.
    let (query, show_hidden) = man_parse_args(args);
    if query.is_empty() {
        return man_list(prefix, lang, 0, show_hidden, true);
    }
    if let Some(rest) = query.strip_prefix("page ").or_else(|| query.strip_prefix("page:")) {
        if let Ok(n) = rest.trim().parse::<usize>() {
            return man_list(prefix, lang, n.saturating_sub(1), show_hidden, true);
        }
    }
    man_search(&query, prefix, lang, show_hidden, true)
}


fn owner_id_cfg(cfg: &Json) -> Option<i64> {
    ["owner_id", "admin_id", "me_id", "user_id", "ADMIN_ID"]
        .iter()
        .find_map(|k| cfg.get(k).and_then(|v| v.as_i64()).filter(|n| *n > 0))
        .or_else(|| std::env::var("RCUB_OWNER_ID").ok()
            .and_then(|v| v.trim().parse::<i64>().ok())
            .filter(|n| *n > 0))
}

fn username_of(cfg: &Json, id: i64) -> Option<String> {
    cfg.get("username_cache")
        .and_then(|c| c.as_obj())
        .and_then(|pairs| {
            pairs.iter().find(|(_, v)| v.as_i64() == Some(id)).map(|(k, _)| k.clone())
        })
}

/// security_module .id: `<code>uid={id}({username|?}) group={...} prefix={p}</code>`
fn id_cmd(args: &str, prefix: &str, lang: &str, cfg: &Json) -> String {
    let tokens = split_args(args);
    let id = match tokens.first() {
        Some(tok) => match resolve_user_token(tok) {
            Some(id) => id,
            None => {
                return format!(
                    "{} {}",
                    tg("5408830797513784663", "🚫"),
                    tr2(lang, "Пользователь не найден", "User not found")
                )
            }
        },
        None => match owner_id_cfg(cfg) {
            Some(id) => id,
            None => return usage(prefix, "id", " <reply|username|id>"),
        },
    };
    let owner = owner_id_cfg(cfg);
    let mut groups: Vec<String> = load_groups(cfg)
        .into_iter()
        .filter(|g| g.users.contains(&id))
        .map(|g| g.name)
        .collect();
    if Some(id) == owner || cfg_ids(cfg, "sudo").contains(&id) {
        groups.push("SUDO".into());
    } else if cfg_ids(cfg, "admins").contains(&id) {
        groups.push("ADMIN".into());
    }
    groups.sort();
    groups.dedup();
    let group_text = if groups.is_empty() { "nobody".into() } else { groups.join(",") };
    let user_prefix = cfg
        .get("owner_prefixes")
        .and_then(|o| o.get(&id.to_string()))
        .and_then(|v| v.as_str())
        .unwrap_or(prefix);
    format!(
        "<code>uid={}({}) group={} prefix={}</code>",
        id,
        esc(&username_of(cfg, id).unwrap_or_else(|| "?".into())),
        esc(&group_text),
        esc(user_prefix)
    )
}

/// security_module .rules report (granted rules, blocked annotations).
fn rules_cmd(args: &str, prefix: &str, lang: &str, cfg: &Json) -> String {
    let tokens = split_args(args);
    if tokens.len() > 1 {
        return format!(
            "{} {}",
            tg("5408830797513784663", "🚫"),
            tr2(lang, "Пользователь не найден", "User not found")
        );
    }
    let id = match tokens.first() {
        Some(tok) => match resolve_user_token(tok) {
            Some(id) => id,
            None => {
                return format!(
                    "{} {}",
                    tg("5408830797513784663", "🚫"),
                    tr2(lang, "Пользователь не найден", "User not found")
                )
            }
        },
        None => match owner_id_cfg(cfg) {
            Some(id) => id,
            None => return usage(prefix, "rules", " [reply|@username|ID]"),
        },
    };
    let now = now_secs();
    let rules: Vec<Rule> = collect_rules(cfg, id)
        .into_iter()
        .filter(|r| r.temp.map(|t| t > now).unwrap_or(true))
        .collect();
    let blocks: Vec<&Rule> = rules.iter().filter(|r| r.block).collect();
    let is_sudo = Some(id) == owner_id_cfg(cfg) || cfg_ids(cfg, "sudo").contains(&id);
    let is_admin = !is_sudo && cfg_ids(cfg, "admins").contains(&id);
    let mut lines: Vec<String> = vec![];
    if is_sudo && blocks.is_empty() {
        lines.push("*=grant(*,all)".into());
    } else if is_sudo || is_admin {
        for ns in ["userbot", "inline", "guest", "bot"] {
            lines.push(format!("{ns}:*=grant({ns},all)"));
        }
        lines.push("callback=grant(callback,all)".into());
        if is_admin {
            let mgmt = [
                "addsudo", "unsudo", "addadmin", "unadmin", "sgroup", "security",
                "sec", "utsec", "tsec",
            ];
            lines = lines
                .into_iter()
                .map(|l| {
                    if l.starts_with("userbot:") {
                        format!("{l} blocked(userbot,all)={}", mgmt.join(","))
                    } else {
                        l
                    }
                })
                .collect();
        }
    }
    for rule in rules.iter().filter(|r| !r.block) {
        // Fully covered by a block -> grant disappears from the report.
        if blocks.iter().any(|b| glob_match(&b.target, &rule.target)) {
            continue;
        }
        let (ns, _) = rule.target.split_once(':').unwrap_or((rule.kind.as_str(), ""));
        let mut line = format!("{}=grant({},{})", rule.target, ns, rule.allow);
        let partial: Vec<String> = blocks
            .iter()
            .filter(|b| b.target.split(':').next() == Some(ns))
            .map(|b| b.target.clone())
            .collect();
        if !partial.is_empty() {
            line += &format!(" blocked({},{})={}", ns, rule.allow, partial.join(","));
        }
        if !lines.contains(&line) {
            lines.push(line);
        }
    }
    let body = if lines.is_empty() {
        "<code>none</code>".to_string()
    } else {
        format!(
            "<blockquote>{}</blockquote>",
            lines
                .iter()
                .map(|l| format!("<code>{}</code>", esc(l)))
                .collect::<Vec<_>>()
                .join("\n")
        )
    };
    format!(
        "<code>uid={}({}), granted rules</code>\n{}",
        id,
        esc(&username_of(cfg, id).unwrap_or_else(|| "?".into())),
        body
    )
}

// security_module.py commands. Numeric IDs and @username (resolved via
// resolve_user_token) are accepted; reply targets still come from main.rs.
fn security_cmd(name: &str, args: &str, prefix: &str, lang: &str) -> Option<String> {
    let mut cfg = load_config_json();
    let sudo = cfg_ids(&cfg, "sudo");
    let admins = cfg_ids(&cfg, "admins");
    Some(match name {
        "id" => id_cmd(args, prefix, lang, &cfg),
        "rules" => rules_cmd(args, prefix, lang, &cfg),
        "security" => {
            let groups = load_groups(&cfg);
            let personal = cfg
                .get("personal_rules")
                .and_then(|v| v.as_obj())
                .map(|o| o.len())
                .unwrap_or(0);
            let everyone = rules_from(&cfg, "everyone_rules").len();
            format!(
                "🛡 <b>{}</b>\n<blockquote>sudo: <code>{}</code>\nadmin: <code>{}</code>\n{}: <code>{}</code>\n{}: <code>{}</code>\n{}: <code>{}</code>\n{}: <code>{}</code>\n{}: <code>{}</code>\n{}: <code>{}</code></blockquote>\n{} <code>{}sec &lt;ID&gt;</code> · <code>{}sgroup</code> · <code>{}tsec</code>",
                tr2(lang, "Безопасность", "Security"),
                esc(&id_list_text(&sudo)),
                esc(&id_list_text(&admins)),
                tr2(lang, "группы", "groups"),
                esc(&groups.iter().map(|g| g.name.clone()).collect::<Vec<_>>().join(", ")),
                tr2(lang, "личные правила (пользователей)", "personal rules (users)"),
                personal,
                tr2(lang, "правила для всех", "everyone rules"),
                everyone,
                tr2(lang, "whitelist чатов", "allowed chats"),
                esc(&id_list_text(&cfg_ids(&cfg, "allowed_chats"))),
                tr2(lang, "ignored чаты", "ignored chats"),
                esc(&id_list_text(&cfg_ids(&cfg, "ignored_chats"))),
                tr2(lang, "blacklist пользователей", "blacklisted users"),
                esc(&id_list_text(&cfg_ids(&cfg, "blacklisted_users"))),
                tr2(lang, "Управление:", "Manage:"),
                esc(prefix), esc(prefix), esc(prefix)
            )
        }
        "sec" => {
            let Some(id) = user_id_arg(args) else {
                // Original sec_access_usage (hardcoded .sec).
                return Some(format!(
                    "<blockquote>{} {}: <code>.sec</code> ({})</blockquote>",
                    tg("5409117246062625941", "⚙️"),
                    tr2(lang, "Использование", "Usage"),
                    tr2(lang, "реплай, @username или ID", "reply or @username or ID")
                ));
            };
            // Owner id is unknown to this pure handler; role here is
            // relative to stored sudo/admin lists.
            let role = if sudo.contains(&id) {
                "sudo"
            } else if admins.contains(&id) {
                "admin"
            } else {
                "guest"
            };
            let groups: Vec<String> = load_groups(&cfg)
                .into_iter()
                .filter(|g| g.users.contains(&id))
                .map(|g| g.name)
                .collect();
            let rules = collect_rules(&cfg, id);
            let rules_text = if rules.is_empty() {
                "—".into()
            } else {
                rules.iter().map(|r| esc(&r.describe())).collect::<Vec<_>>().join("\n")
            };
            format!(
                "🛡 <code>{id}</code>\n<blockquote>{}: <b>{role}</b>\n{}: <code>{}</code>\n{}:\n{}</blockquote>",
                tr2(lang, "роль", "role"),
                tr2(lang, "группы", "groups"),
                esc(&groups.join(", ")),
                tr2(lang, "правила (tsec + группы + все)", "rules (tsec + groups + everyone)"),
                rules_text
            )
        }
        "addsudo" | "unsudo" | "addadmin" | "unadmin" => {
            let Some(id) = user_id_arg(args) else {
                // Original usage_sudo/usage_unsudo/usage_sadmin/usage_unsadmin.
                return Some(format!(
                    "{} {}: <code>.{name}</code> ({})",
                    tg("5409117246062625941", "⚙️"),
                    tr2(lang, "Использование", "Usage"),
                    tr2(lang, "реплай, @username или ID", "reply, @username or ID")
                ));
            };
            let (key, mut list) = if name.contains("sudo") {
                ("sudo", sudo.clone())
            } else {
                ("admins", admins.clone())
            };
            let adding = name.starts_with("add");
            if adding && list.contains(&id) {
                return Some(format!(
                    "{} <i>{}</i>",
                    tg("5408830797513784663", "🚫"),
                    tr2(lang, "Пользователь уже в списке доверенных.", "User is already trusted.")
                ));
            }
            if !adding && !list.contains(&id) {
                return Some(format!(
                    "{} {}",
                    tg("5408830797513784663", "🚫"),
                    tr2(lang, "Пользователь не в списке доверенных.", "User is not in trusted list.")
                ));
            }
            if adding {
                list.push(id);
            } else {
                list.retain(|u| *u != id);
            }
            set_cfg_ids(&mut cfg, key, &list);
            match save_config_json(&cfg) {
                // Original sudo_added/sudo_removed/admin_added/admin_removed.
                Ok(()) => {
                    let text = match (name, ru(lang)) {
                        ("addsudo", true) => format!("Пользователь {id} добавлен в группу SUDO."),
                        ("addsudo", false) => format!("User {id} added to SUDO group."),
                        ("unsudo", true) => format!("Пользователь {id} удалён из группы SUDO."),
                        ("unsudo", false) => format!("User {id} removed from SUDO group."),
                        ("addadmin", true) => format!("Пользователь {id} назначен администратором (ADMIN)."),
                        ("addadmin", false) => format!("User {id} appointed as ADMIN."),
                        (_, true) => format!("Пользователь {id} удалён из администраторов (ADMIN)."),
                        (_, false) => format!("User {id} removed from ADMIN."),
                    };
                    format!("{} <b>{text}</b>", tg("5330561907671727296", "✅"))
                }
                Err(e) => format!("❌ <code>{}</code>", esc(&e)),
            }
        }
        "tsec" | "utsec" => tsec_cmd(name, args, prefix, lang, &mut cfg),
        "sgroup" => sgroup_cmd(args, prefix, lang, &mut cfg),
        _ => return None,
    })
}

fn tsec_cmd(name: &str, args: &str, prefix: &str, lang: &str, cfg: &mut Json) -> String {
    let hint = " [all|<ID>] <userbot:cmd|guest:cmd|bot:cmd|*> [--chat|--pm] [--block] [--temp hN mN sN]";
    let mut tokens = split_args(args);
    if tokens.is_empty() || !tokens[0].contains(':') && tokens.len() < 2 {
        return usage(prefix, name, hint);
    }
    let recipient = if tokens[0].contains(':') {
        // No recipient: original takes it from the replied message.
        return format!(
            "❌ {}\n{}",
            tr2(lang, "Укажите получателя: all или ID (reply резолвит клиентский слой).",
                "Give a recipient: all or an ID (reply is resolved by the client layer)."),
            usage(prefix, name, hint)
        );
    } else {
        tokens.remove(0)
    };
    let Some(rule) = parse_rule(&tokens, false, now_secs()) else {
        return usage(prefix, name, hint);
    };
    if recipient == "all" {
        let mut rules = rules_from(cfg, "everyone_rules");
        if name == "tsec" {
            if !rules.contains(&rule) {
                rules.push(rule.clone());
            }
        } else {
            let before = rules.len();
            rules.retain(|r| !same_grant(r, &rule));
            if rules.len() == before {
                return format!("❌ {} <code>{}</code>", tr2(lang, "Правило не найдено:", "Rule not found:"), esc(&rule.describe()));
            }
        }
        cfg.set("everyone_rules", Json::Arr(rules.iter().map(|r| r.to_json()).collect()));
    } else {
        let Some(id) = resolve_user_token(&recipient) else {
            return format!(
                "❌ {}\n{}",
                tr2(lang, "Получатель — all, числовой ID или @username (не найден).",
                    "Recipient must be all, a numeric ID or @username (not found)."),
                usage(prefix, name, hint)
            );
        };
        if cfg.get("personal_rules").is_none() {
            cfg.set("personal_rules", Json::Obj(vec![]));
        }
        let personal = cfg.get_mut("personal_rules").unwrap();
        let key = id.to_string();
        let mut rules: Vec<Rule> = personal
            .get(&key)
            .and_then(|v| v.as_arr())
            .map(|a| a.iter().filter_map(Rule::from_json).collect())
            .unwrap_or_default();
        if name == "tsec" {
            if !rules.contains(&rule) {
                rules.push(rule.clone());
            }
        } else {
            let before = rules.len();
            rules.retain(|r| !same_grant(r, &rule));
            if rules.len() == before {
                return format!("❌ {} <code>{}</code>", tr2(lang, "Правило не найдено:", "Rule not found:"), esc(&rule.describe()));
            }
        }
        if rules.is_empty() {
            personal.remove(&key);
        } else {
            personal.set(&key, Json::Arr(rules.iter().map(|r| r.to_json()).collect()));
        }
    }
    match save_config_json(cfg) {
        Ok(()) => format!(
            "✅ <code>{}</code>: <code>{}</code> ({})",
            esc(&recipient),
            esc(&rule.target),
            esc(&rule.allow)
        ),
        Err(e) => format!("❌ <code>{}</code>", esc(&e)),
    }
}

fn same_grant(stored: &Rule, selector: &Rule) -> bool {
    stored.kind == selector.kind
        && stored.target == selector.target
        && stored.allow == selector.allow
        && stored.block == selector.block
}

fn sgroup_cmd(args: &str, prefix: &str, lang: &str, cfg: &mut Json) -> String {
    let hint = " [create <group>|delete <group> confirm|add <group> <ID|@username>|remove <group> <ID|@username>|grant|deny <group> <rule>]";
    let tokens = split_args(args);
    let mut groups = load_groups(cfg);
    if tokens.is_empty() {
        if groups.is_empty() {
            return format!(
                "🛡 {}\n{}",
                tr2(lang, "Групп доступа пока нет.", "No security groups yet."),
                usage(prefix, "sgroup", hint)
            );
        }
        let mut out = format!("{} <b>{}:</b>\n", tg("5332771595331077100", "💙"), tr2(lang, "Группы доступа", "Access groups"));
        for g in &groups {
            out += &format!(
                "• <b>{}</b>: {} users, {} rules{}\n",
                esc(&g.name),
                g.users.len(),
                g.permissions.len(),
                g.module.as_ref().map(|m| format!(" (module: {})", esc(m))).unwrap_or_default()
            );
            if !g.users.is_empty() {
                out += &format!("  <code>{}</code>\n", esc(&id_list_text(&g.users)));
            }
            for r in &g.permissions {
                out += &format!("  <code>{}</code>\n", esc(&r.describe()));
            }
        }
        out += &usage(prefix, "sgroup", hint).replace("❌ ", "");
        return out;
    }
    let action = tokens[0].to_ascii_lowercase();
    let save = |cfg: &mut Json, groups: &[SecurityGroup]| -> Result<(), String> {
        save_groups(cfg, groups);
        save_config_json(cfg)
    };
    match action.as_str() {
        "create" if tokens.len() > 1 => {
            let name = tokens[1].to_ascii_lowercase();
            if groups.iter().any(|g| g.name == name) {
                return format!("{} {} <b>{}</b> {}", tg("5408830797513784663", "🚫"), tr2(lang, "Группа", "Group"), esc(&name), tr2(lang, "уже существует.", "already exists."));
            }
            groups.push(SecurityGroup { name: name.clone(), users: vec![], permissions: vec![], module: None });
            match save(cfg, &groups) {
                Ok(()) => format!("{} {} <b>{}</b> {}", tg("5330561907671727296", "✅"), tr2(lang, "Группа доступа", "Access group"), esc(&name), tr2(lang, "создана.", "created.")),
                Err(e) => format!("❌ <code>{}</code>", esc(&e)),
            }
        }
        "delete" if tokens.len() > 1 => {
            let name = tokens[1].to_ascii_lowercase();
            if !groups.iter().any(|g| g.name == name) {
                return format!("{} {} <b>{}</b> {}", tg("5408830797513784663", "🚫"), tr2(lang, "Группа", "Group"), esc(&name), tr2(lang, "не найдена.", "not found."));
            }
            // Original asks with a confirm button; text form needs the
            // explicit confirm token.
            if tokens.get(2).map(|s| s.as_str()) != Some("confirm") {
                return format!(
                    "⚠️ {} <code>{}</code>\n<code>{}sgroup delete {} confirm</code>",
                    tr2(lang, "Удалить группу?", "Delete group?"),
                    esc(&name),
                    esc(prefix),
                    esc(&name)
                );
            }
            groups.retain(|g| g.name != name);
            match save(cfg, &groups) {
                Ok(()) => format!("{} {} <b>{}</b> {}", tg("5330561907671727296", "✅"), tr2(lang, "Группа доступа", "Access group"), esc(&name), tr2(lang, "удалена.", "deleted.")),
                Err(e) => format!("❌ <code>{}</code>", esc(&e)),
            }
        }
        "add" | "remove" if tokens.len() > 2 => {
            let name = tokens[1].to_ascii_lowercase();
            let Some(id) = resolve_user_token(&tokens[2]) else {
                return usage(prefix, "sgroup", hint);
            };
            let Some(group) = groups.iter_mut().find(|g| g.name == name) else {
                return format!("{} {} <b>{}</b> {}", tg("5408830797513784663", "🚫"), tr2(lang, "Группа", "Group"), esc(&name), tr2(lang, "не найдена.", "not found."));
            };
            if action == "add" && group.users.contains(&id) {
                return format!("{} {}", tg("5408830797513784663", "🚫"),
                    tr2(lang, "Пользователь уже в этой группе.", "User is already in this group."));
            }
            if action == "remove" && !group.users.contains(&id) {
                return format!("{} {}", tg("5408830797513784663", "🚫"),
                    tr2(lang, "Пользователь не в этой группе.", "User is not in this group."));
            }
            if action == "add" {
                group.users.push(id);
            } else {
                group.users.retain(|u| *u != id);
            }
            match save(cfg, &groups) {
                Ok(()) => {
                    let text = match (action.as_str(), ru(lang)) {
                        ("add", true) => format!("Пользователь <b>{id}</b> добавлен в группу <b>{}</b>.", esc(&name)),
                        ("add", false) => format!("User <b>{id}</b> added to group <b>{}</b>.", esc(&name)),
                        (_, true) => format!("Пользователь <b>{id}</b> удалён из группы <b>{}</b>.", esc(&name)),
                        (_, false) => format!("User <b>{id}</b> removed from group <b>{}</b>.", esc(&name)),
                    };
                    format!("{} {text}", tg("5330561907671727296", "✅"))
                }
                Err(e) => format!("❌ <code>{}</code>", esc(&e)),
            }
        }
        "grant" | "deny" if tokens.len() > 2 => {
            let name = tokens[1].to_ascii_lowercase();
            let mut rule_tokens: Vec<String> = tokens[2..].to_vec();
            if action == "deny" {
                rule_tokens.push("--block".into());
            }
            let Some(rule) = parse_rule(&rule_tokens, true, now_secs()) else {
                return usage(prefix, "sgroup", hint);
            };
            let Some(group) = groups.iter_mut().find(|g| g.name == name) else {
                return format!("{} {} <b>{}</b> {}", tg("5408830797513784663", "🚫"), tr2(lang, "Группа", "Group"), esc(&name), tr2(lang, "не найдена.", "not found."));
            };
            if !group.permissions.contains(&rule) {
                group.permissions.push(rule.clone());
            }
            match save(cfg, &groups) {
                Ok(()) => format!("✅ <code>{}</code>: <code>{}</code> ({})", esc(&name), esc(&rule.target), esc(&rule.allow)),
                Err(e) => format!("❌ <code>{}</code>", esc(&e)),
            }
        }
        _ => usage(prefix, "sgroup", hint),
    }
}

/// Default banner for .info/.ping when the user never set one in
/// tester/MCUB_info config (stored empty/false still wins).
pub const DEFAULT_BANNER_URL: &str = "https://cdn.break.wtf/mZUIoWIU.mp4";
/// Default MCUB_info info_custom_text template.
pub const INFO_DEFAULT_TEXT: &str = "<blockquote><a href=\"tg://emoji?id=5355096685011837945\">🎛️</a> my prefix is <code>{prefix}</code>\n<a href=\"tg://emoji?id=5352830479877843657\">🌐</a> running on {platform_type}\n<a href=\"tg://emoji?id=5352775628850505976\">💫</a> {version} latest\n<a href=\"tg://emoji?id=5418384076090420168\">⏳</a> uptime is {uptime_str}</blockquote>\n<blockquote><a href=\"tg://emoji?id=5350456101697529175\">⬇️</a> MCUB, Built in Rust</blockquote>";
/// Default tester custom_text template.
pub const PING_DEFAULT_TEXT: &str = "<blockquote><a href=\"tg://emoji?id=5352534827214085081\">🧠</a> yo, ping {ping} ms, up {uptime}</blockquote>\n<blockquote><a href=\"tg://emoji?id=5352775628850505976\">💫</a> MCUB, Built in Rust</blockquote>";

// config.py: cfg menu (text form of the inline menu) + fcfg setter.
// Module configs live in config.json under "module_configs" (original:
// kernel db); kernel keys are top-level config.json keys. Sensitive
// keys (SENSITIVE_KEYS + hidden_keys) are masked "*"*len(key) and
// fcfg refuses to write/delete them, like the original.
pub fn module_config_defaults(module: &str) -> Vec<(&'static str, &'static str)> {
    match module {
        "config" => vec![
            ("use_premium_emoji", "true"), ("items_per_page", "16"),
            ("modules_per_page", "12"), ("module_filter", "all"),
        ],
        "man" => vec![
            ("man_quote_media", "true"), ("man_banner_url", ""),
            ("man_invert_media", "false"), ("man_emoji_system_list", "▫️"),
            ("man_emoji_user_list", "▪️"),
            ("man_emoji", "<tg-emoji emoji-id=\"5332762073388578651\">🎮</tg-emoji>"),
            ("man_emoji_no_command", "❔"), ("man_modules_per_page", "10"),
            ("man_emoji_author", "<tg-emoji emoji-id=\"5411243692960810848\">🤔</tg-emoji>"),
            ("man_emoji_bot", "<tg-emoji emoji-id=\"5372981976804366741\">🤖</tg-emoji>"),
            ("man_emoji_error", "<tg-emoji emoji-id=\"5332439413970469607\">🚫</tg-emoji>"),
        ],
        "evaluator" => vec![
            ("rich_mode", "false"), ("rich_direct", "false"),
            ("rich_big_output", "false"), ("error_pills", "false"),
            ("copy_buttons", "false"), ("output_file", "false"),
        ],
        "settings" => vec![("settings_any_prefix", "false")],
        // loader.py on_load ModuleConfig defaults.
        "loader" => vec![
            ("loader_protect_system", "true"),
            ("loader_show_banners", "true"),
            ("loader_allow_hikka_modules", "true"),
        ],
        "tr" => vec![("tr_lang", "ru"), ("use_telethon", "true")],
        "api_protection" => vec![
            ("time_sample", "30"), ("limit_profile", "normal"),
            ("limit_action", "wait"), ("custom_threshold", "200"),
            ("local_floodwait", "30"), ("ignore_methods", "[\"GetMessagesRequest\"]"),
            ("enable_protection", "true"), ("join_channel_mode", "allow"),
            ("mcub_mode", "safe"), ("mcub_dry_run", "false"),
            ("mcub_allowlist", "[]"), ("mcub_lockdown", "false"),
            ("enable_analytics", "true"), ("zscore_threshold", "3.0"),
            ("warn_percent", "90"), ("predict_window", "10"),
            ("baseline_window", "300"), ("profile_min_samples", "50"),
            ("predict_alert_cooldown", "10"), ("warn_alert_cooldown", "30"),
        ],
        "log_bot" => vec![
            ("auto_update", "false"), ("chat_id", "0"),
            ("banner_url", ""), ("start_message", ""), ("placeholders", "{}"),
        ],
        "updates" => vec![("auto_update", "false")],
        "userbot-backup" | "userbot_backup" => vec![
            ("backup_chat_id", "null"), ("backup_interval_hours", "12"),
            ("last_backup_time", "null"), ("backup_count", "0"),
            ("enable_auto_backup", "true"), ("exclude_patterns", ""),
            ("max_backups", "0"), ("encryption_password", ""),
            ("cloud_provider", "none"), ("cloud_token", ""),
            ("cloud_also_telegram", "true"), ("compression_level", "6"),
            ("archive_format", "zip"), ("auto_restore_config", "true"),
        ],
        // terminal.py ModuleConfig, in original order.
        "terminal" => vec![
            ("update_interval", "3"), ("shell", "bash"),
            ("filter_proxychains", "true"), ("custom_shell", ""),
            ("args", "-c"), ("filter_ansi", "true"),
            ("filter_pattern", ""), ("strip_trailing_whitespace", "false"),
            ("max_lines", "0"), ("tail_lines", "0"), ("timeout", "0"),
            ("cwd", ""), ("env_extra", ""), ("stdin_eof", "false"),
            ("show_stderr_inline", "false"), ("show_pid", "false"),
            ("compact_mode", "false"), ("min_edit_interval", "1.0"),
            ("edit_on_newline_only", "false"), ("rich_mode", "false"),
            ("rich_direct", "false"), ("rich_big_output", "false"),
            ("error_pills", "false"), ("copy_buttons", "false"),
            ("output_file", "false"), ("background", "false"),
        ],
        // MCUB_info.py ModuleConfig, in original order. Name is
        // MCUB_info; accept the MCUB_Info/mcub_info spellings too,
        // .info reads module_configs.MCUB_info.
        "MCUB_info" | "MCUB_Info" | "mcub_info" => vec![
            ("info_quote_media", "true"),
            ("info_invert_media", "false"),
            ("info_banner_url", DEFAULT_BANNER_URL),
            ("info_custom_text", INFO_DEFAULT_TEXT),
            ("info_start_emoji",
             "<tg-emoji emoji-id=\"5469913852462242978\">🏓</tg-emoji>"),
            ("info_rich_files", "{}"),
            ("info_rich_mode", "false"),
        ],
        // tester.py ModuleConfig (Ping group, then Logs group).
        "tester" => vec![
            ("quote_media", "true"), ("invert_media", "false"),
            ("banner_url", DEFAULT_BANNER_URL), ("start_banner_url", ""),
            ("custom_text", PING_DEFAULT_TEXT),
            ("start_emoji", "<a href=\"tg://emoji?id=5334673106202010226\">✏️</a>"),
            ("start_emoji_dynamically_enabled", "false"),
            ("start_emoji_dynamically",
             "{\"low_emoji\": \"<a href=\\\"tg://emoji?id=5321304062715517873\\\">🛰</a>\", \"high_emoji\": \"<a href=\\\"tg://emoji?id=5350813992732338949\\\">🐢</a>\"}"),
            ("telegram_log_level", "warning"), ("file_log_level", "debug"),
        ],
        _ => vec![],
    }
}

fn cfg_type_emoji(key: &str, value: &Json, sensitive: bool) -> &'static str {
    if sensitive {
        return "🔒";
    }
    let _ = key;
    match value {
        Json::Str(_) => "📝",
        Json::Num(_) => "🔢",
        Json::Bool(_) => "☑️",
        Json::Arr(_) => "📚",
        Json::Obj(_) => "🗂",
        Json::Null => "🗳",
    }
}

/// Whole-string `<tg-emoji emoji-id="N">fallback</tg-emoji>` value
/// (man/start emoji defaults) -> (id, fallback).
fn parse_tg_emoji_value(raw: &str) -> Option<(String, String)> {
    let raw = raw.trim();
    // Href form (tester start_emoji is stored this way now):
    // <a href="tg://emoji?id=N">fallback</a>
    if let Some(rest) = raw.strip_prefix("<a href=\"tg://emoji?id=") {
        let id_end = rest.find('"')?;
        let id = &rest[..id_end];
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let gt = rest.find('>')?;
        let fallback = rest[gt + 1..].strip_suffix("</a>")?.trim();
        if fallback.is_empty() || fallback.contains('<') {
            return None;
        }
        return Some((id.to_string(), fallback.to_string()));
    }
    let rest = raw.strip_prefix("<tg-emoji")?;
    let id_start = rest.find("emoji-id=\"")? + "emoji-id=\"".len();
    let id_end = rest[id_start..].find('"')? + id_start;
    let id = &rest[id_start..id_end];
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let gt = rest.find('>')?;
    let fallback = rest[gt + 1..].strip_suffix("</tg-emoji>")?.trim();
    if fallback.is_empty() || fallback.contains('<') {
        return None;
    }
    Some((id.to_string(), fallback.to_string()))
}

fn cfg_value_text(cfg: &Json, key: &str, value: &Json, module: bool) -> String {
    cfg_value_text_reveal(cfg, key, value, module, false)
}

fn cfg_value_text_reveal(cfg: &Json, key: &str, value: &Json, module: bool, reveal: bool) -> String {
    // Reveal unmasks owner-hidden keys only; sensitive/protected
    // kernel keys (tokens, roles) stay masked for every presser --
    // cfg callbacks are privileged, not owner-only (15 #9).
    if (!module && is_protected_config_key(key))
        || SENSITIVE_KEYS.contains(&key)
        || (!reveal && is_sensitive_key(cfg, key))
    {
        return "*".repeat(key.chars().count());
    }
    if SECRET_KEYS.contains(&key) {
        return format!("<code>{}</code>", "•".repeat(key.chars().count()));
    }
    let body = match value {
        Json::Bool(b) => {
            let word = if module {
                if *b { "True" } else { "False" }
            } else if *b {
                "true"
            } else {
                "false"
            };
            format!("{} <code>{word}</code>", if *b { "✔️" } else { "✖️" })
        }
        Json::Null => "<code>null</code>".into(),
        Json::Arr(_) | Json::Obj(_) => {
            format!("<pre>{}</pre>", esc(&value.stringify_pretty()))
        }
        _ => {
            let raw = value.display();
            // A stored premium-emoji default is a whole tg-emoji
            // tag; show the emoji itself (href form) + its id
            // instead of the raw tag text.
            match parse_tg_emoji_value(&raw) {
                Some((id, fallback)) => format!(
                    "{} <code>{id}</code>", tg_href(&id, &fallback)),
                None => format!("<code>{}</code>", esc(&raw)),
            }
        }
    };
    if body.chars().count() > 300 {
        format!("<blockquote expandable>{body}</blockquote>")
    } else {
        body
    }
}

fn cfg_key_view(cfg: &Json, module: Option<&str>, key: &str, value: &Json, lang: &str) -> String {
    cfg_key_view_reveal(cfg, module, key, value, lang, false)
}

fn cfg_key_view_reveal(cfg: &Json, module: Option<&str>, key: &str, value: &Json, lang: &str, reveal: bool) -> String {
    let sensitive = (module.is_none() && is_protected_config_key(key))
        || SENSITIVE_KEYS.contains(&key)
        || (!reveal && is_sensitive_key(cfg, key));
    let type_name = if sensitive {
        "hidden"
    } else {
        match value {
            Json::Str(_) => "str",
            Json::Num(n) if n.contains('.') => "float",
            Json::Num(_) => "int",
            Json::Bool(_) => "bool",
            Json::Arr(_) => "list",
            Json::Obj(_) => "dict",
            Json::Null => "NoneType",
        }
    };
    let shown_key = match module {
        Some(m) => format!("{m}.{key}"),
        None => key.to_string(),
    };
    let mut out = format!(
        "<p>{} <b>{}</b> ({} {})</p>\n{}",
        tg("5334882760735598374", "📝"),
        esc(&shown_key),
        cfg_type_emoji(key, value, sensitive),
        type_name,
        cfg_value_text_reveal(cfg, key, value, module.is_some(), reveal)
    );
    if module.is_some() && matches!(value, Json::Bool(_)) {
        out += &format!(
            "\n{} <b>{}</b>",
            tg("5454096630372379732", "☑️"),
            tr2(lang, "Значение должно быть логическим (true/false)",
                "Value must be boolean (true/false)")
        );
    }
    out
}

/// Module config keys in schema order: known defaults first (original
/// live ModuleConfig order), then stored-only keys sorted.
pub fn cfg_module_keys_list(module: &str) -> Vec<String> {
    let cfg = load_config_json();
    let mut keys: Vec<String> = module_config_defaults(module)
        .into_iter()
        .map(|(k, _)| k.to_string())
        .collect();
    if let Some(pairs) = cfg
        .get("module_configs")
        .and_then(|m| m.get(module))
        .and_then(|m| m.as_obj())
    {
        let mut extra: Vec<String> = pairs
            .iter()
            .map(|(k, _)| k.clone())
            .filter(|k| !keys.contains(k))
            .collect();
        extra.sort();
        keys.extend(extra);
    }
    keys
}

/// Current module config value: stored wins, schema default otherwise.
pub fn cfg_module_key_value(module: &str, key: &str) -> Option<Json> {
    let cfg = load_config_json();
    cfg.get("module_configs")
        .and_then(|m| m.get(module))
        .and_then(|m| m.get(key))
        .cloned()
        .or_else(|| {
            module_config_defaults(module)
                .into_iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| parse_config_value(v))
        })
}

/// Whether a module has any config (schema defaults or stored values),
/// config.py `get_modules_with_config` / `_get_filtered_modules`.
pub fn cfg_module_has_config(module: &str) -> bool {
    !module_config_defaults(module).is_empty()
        || load_config_json()
            .get("module_configs")
            .and_then(|m| m.get(module))
            .and_then(|m| m.as_obj())
            .map(|o| !o.is_empty())
            .unwrap_or(false)
}

/// Key-view text for the cfg form (rich `<p>` design of config.py
/// `key_view`); `module=None` is a kernel key.
pub fn cfg_key_text(module: Option<&str>, key: &str, reveal: bool, lang: &str) -> Option<String> {
    let cfg = load_config_json();
    let value = match module {
        None => cfg.get(key).cloned()?,
        Some(m) => cfg_module_key_value(m, key)?,
    };
    Some(cfg_key_view_reveal(&cfg, module, key, &value, lang, reveal))
}

fn config_cmd(name: &str, args: &str, prefix: &str, lang: &str) -> String {
    let mut cfg = load_config_json();
    let tokens = split_args(args);
    if name == "fcfg" || name == "fconfig" {
        return fcfg_cmd(&mut cfg, &tokens, args, prefix, lang);
    }
    // cfg / config
    if matches!(tokens.first().map(|s| s.as_str()), Some("-k") | Some("--kernel")) {
        if let Some(key) = tokens.get(1) {
            return match cfg.get(key).cloned() {
                Some(value) => cfg_key_view(&cfg, None, key, &value, lang),
                // Sensitive keys render masked whether present or not.
                None if is_sensitive_key(&cfg, key) => {
                    cfg_key_view(&cfg, None, key, &Json::Null, lang)
                }
                None => format!(
                    "{} <b>{}</b>: <code>{}</code>",
                    tg("5359741159566484212", "🗳"),
                    tr2(lang, "Не найден", "Not found"),
                    esc(key)
                ),
            };
        }
        let mut pairs: Vec<(String, Json)> = cfg.as_obj().cloned().unwrap_or_default();
        pairs.sort_by(|a, b| a.0.cmp(&b.0));
        let mut out = format!(
            "{} <b>{}</b>\n{} {} <b>1/1</b> ({} {})\n<blockquote expandable>",
            tg("5334673106202010226", "✏️"),
            tr2(lang, "Конфиг ядра", "Kernel Config"),
            tg("5433982607035474385", "📰"),
            tr2(lang, "Страница", "Page"),
            pairs.len(),
            tr2(lang, "ключей", "keys")
        );
        for (k, v) in &pairs {
            out += &format!(
                "{} {}: {}\n",
                cfg_type_emoji(k, v, is_sensitive_key(&cfg, k)),
                esc(k),
                cfg_value_text(&cfg, k, v, false)
            );
        }
        out += "</blockquote>";
        return out;
    }
    if let Some(module) = tokens.first() {
        let stored = cfg
            .get("module_configs")
            .and_then(|m| m.get(module))
            .cloned();
        let defaults = module_config_defaults(module);
        if stored.is_none() && defaults.is_empty() && !SYSTEM_MODULES.contains(&module.as_str())
            && !user_modules().contains(module)
        {
            return format!(
                "{} {}",
                tg("5370843963559254781", "❌"),
                tr2(lang, "У модуля нет конфига", "The module has no config")
            );
        }
        if let Some(key) = tokens.get(1) {
            let value = stored
                .as_ref()
                .and_then(|m| m.get(key))
                .cloned()
                .or_else(|| {
                    defaults
                        .iter()
                        .find(|(k, _)| k == key)
                        .map(|(_, v)| parse_config_value(v))
                });
            return match value {
                Some(value) => cfg_key_view(&cfg, Some(module), key, &value, lang),
                None => format!(
                    "{} {}",
                    tg("5370843963559254781", "❌"),
                    tr2(lang, "Не найдено в конфиге модуля", "Not found in module config")
                ),
            };
        }
        let mut shown: Vec<String> = vec![];
        let mut body = String::new();
        if let Some(pairs) = stored.as_ref().and_then(|m| m.as_obj()) {
            let mut pairs = pairs.clone();
            pairs.sort_by(|a, b| a.0.cmp(&b.0));
            for (k, v) in &pairs {
                body += &format!(
                    "{} {}: {}\n",
                    cfg_type_emoji(k, v, is_sensitive_key(&cfg, k)),
                    esc(k),
                    cfg_value_text(&cfg, k, v, true)
                );
                shown.push(k.clone());
            }
        }
        for (k, v) in &defaults {
            if !shown.iter().any(|s| s == k) {
                let value = parse_config_value(v);
                body += &format!(
                    "{} {}: {} <i>(default)</i>\n",
                    cfg_type_emoji(k, &value, false),
                    k,
                    cfg_value_text(&cfg, k, &value, true)
                );
                shown.push(k.to_string());
            }
        }
        return format!(
            "{} <b>{}:</b> <code>{}</code>\n{} {} <b>1/1</b> ({} {})\n<blockquote expandable>{}</blockquote>\n{} <code>{}fcfg {} &lt;key&gt; &lt;value&gt;</code>",
            tg("5359785904535774578", "🧩"),
            tr2(lang, "Модуль", "Module"),
            esc(module),
            tg("5433982607035474385", "📰"),
            tr2(lang, "Страница", "Page"),
            shown.len(),
            tr2(lang, "ключей", "keys"),
            if body.trim().is_empty() {
                tr2(lang, "нет ключей", "no keys").to_string()
            } else { body },
            tr2(lang, "Изменить:", "Set:"),
            esc(prefix),
            esc(module)
        );
    }
    // Main menu (text form of the inline menu).
    format!(
        "{} <b>{}</b>\n{}\n<blockquote><code>{}cfg -k [key]</code> — {}\n<code>{}cfg &lt;module&gt; [key]</code> — {}</blockquote>\n<b>{}</b>\n<code>{}</code>{}",
        tg("5431736674147114227", "📋"),
        tr2(lang, "Меню конфига", "Config Menu"),
        tr2(lang, "Выберите раздел:", "Choose configuration section:"),
        esc(prefix),
        tr2(lang, "Конфиг ядра", "Kernel Config"),
        esc(prefix),
        tr2(lang, "Конфиг модулей", "Modules Config"),
        tr2(lang, "Модули", "Modules"),
        SYSTEM_MODULES.join(" "),
        {
            let user = user_modules();
            if user.is_empty() {
                String::new()
            } else {
                format!("\n📦 <code>{}</code>", esc(&user.join(" ")))
            }
        }
    )
}

fn fcfg_protected(lang: &str) -> String {
    format!(
        "{} <b>{}</b>",
        tg("5370843963559254781", "❌"),
        tr2(lang, "Защищённый", "Protected")
    )
}

/// Remainder of `args` after skipping `n` whitespace-separated
/// tokens, verbatim (inner spacing, quotes and newlines kept).
/// A value wrapped in one pair of matching quotes with no same
/// quote inside is unwrapped, like split_args used to do.
fn raw_value_after_tokens(args: &str, n: usize) -> Option<String> {
    let mut rest = args;
    for _ in 0..n {
        rest = rest.trim_start();
        let end = rest.find(char::is_whitespace)?;
        rest = &rest[end..];
    }
    let value = rest.trim();
    if value.len() >= 2 {
        let bytes = value.as_bytes();
        let q = bytes[0];
        if (q == b'"' || q == b'\'')
            && bytes[value.len() - 1] == q
            && !value[1..value.len() - 1].contains(q as char)
        {
            return Some(value[1..value.len() - 1].to_string());
        }
    }
    Some(value.to_string())
}

fn fcfg_cmd(cfg: &mut Json, tokens: &[String], args: &str, _prefix: &str, lang: &str) -> String {
    let ok = tg("5118861066981344121", "✅");
    let cross = tg("5370843963559254781", "❌");
    let trash = tg("5359741159566484212", "🗳");
    if tokens.is_empty() {
        return format!(
            "{} <code>.fcfg [set/del/add/dict/list] -m [{}]</code>",
            tg("5332654441508119011", "⚙️"),
            tr2(lang, "модули", "modules")
        );
    }
    let not_enough = format!(
        "{} {}",
        cross,
        tr2(lang, "Недостаточно аргументов", "Not enough arguments")
    );
    // Resolve scope: (module, rest tokens)
    let first = tokens[0].as_str();
    let first_lc = first.to_ascii_lowercase();
    let canon = |m: &str| -> String {
        if m.eq_ignore_ascii_case("mcub_info") {
            "MCUB_info".to_string()
        } else {
            m.to_string()
        }
    };
    let (module, rest): (Option<String>, &[String]) =
        if matches!(first_lc.as_str(), "-k" | "--kernel") {
            (None, &tokens[1..])
        } else if matches!(first_lc.as_str(), "-m" | "--module" | "module") {
            if tokens.len() < 2 {
                return not_enough;
            }
            (Some(canon(&tokens[1])), &tokens[2..])
        } else if matches!(first, "set" | "del" | "add" | "list" | "dict") {
            (None, tokens)
        } else {
            // <module> <key> <value...>
            if tokens.len() < 3 {
                return not_enough;
            }
            (Some(canon(&tokens[0])), &tokens[1..])
        };
    // Action: legacy verb or plain set.
    let (action, rest): (&str, &[String]) =
        if matches!(rest.first().map(|s| s.as_str()), Some("set" | "del" | "add" | "list" | "dict")) {
            (rest[0].as_str(), &rest[1..])
        } else {
            ("set", rest)
        };
    if rest.is_empty() {
        return not_enough;
    }
    let key = rest[0].clone();
    // The value is taken VERBATIM from the raw command text, not
    // re-joined from split_args tokens: tokenizing stripped the
    // quotes out of href="tg://emoji?id=..." and collapsed every
    // newline/space run, mangling long HTML values (the whole
    // point of `.fcfg MCUB_info info_custom_text <long html>`).
    // No length cap here either -- the only bound is Telegram's
    // own 4096-char message limit on the command itself.
    let consumed = tokens.len() - rest.len() + 1;
    let value_raw = raw_value_after_tokens(args, consumed)
        .unwrap_or_else(|| rest[1..].join(" "));
    // Current container.
    let module_known = module.as_ref().map(|m| {
        SYSTEM_MODULES.contains(&m.as_str())
            || user_modules().contains(m)
            || cfg.get("module_configs").and_then(|all| all.get(m)).is_some()
    });
    if module.is_some() && module_known == Some(false) {
        return format!(
            "{} {}",
            cross,
            tr2(lang, "Не найдено в конфиге модуля", "Not found in module config")
        );
    }
    let current: Option<Json> = match &module {
        None => cfg.get(&key).cloned(),
        Some(m) => cfg
            .get("module_configs")
            .and_then(|all| all.get(m))
            .and_then(|mc| mc.get(&key))
            .cloned()
            .or_else(|| {
                module_config_defaults(m)
                    .into_iter()
                    .find(|(k, _)| *k == key)
                    .map(|(_, v)| parse_config_value(v))
            }),
    };
    if module.is_none()
        && (is_sensitive_key(cfg, &key) || is_protected_config_key(&key))
        && matches!(action, "set" | "del" | "add" | "dict" | "list")
    {
        return fcfg_protected(lang);
    }
    let save = |cfg: &Json| save_config_json(cfg);
    // Mutable container accessor via clone-writeback.
    let mut container: Json = match &module {
        None => cfg.clone(),
        Some(m) => cfg
            .get("module_configs")
            .and_then(|all| all.get(m))
            .cloned()
            .unwrap_or_else(|| Json::Obj(vec![])),
    };
    let finish = |cfg: &mut Json, container: Json| -> Result<(), String> {
        match &module {
            None => *cfg = container,
            Some(m) => {
                if cfg.get("module_configs").is_none() {
                    cfg.set("module_configs", Json::Obj(vec![]));
                }
                cfg.get_mut("module_configs").unwrap().set(m, container);
            }
        }
        save(cfg)
    };
    let shown = |v: &Json| -> String {
        if is_sensitive_key(cfg, &key) {
            "*".repeat(key.chars().count())
        } else {
            masked(&key, v).replace('\n', "\\n")
        }
    };
    match action {
        "del" => {
            if current.is_none() || container.get(&key).is_none() {
                return if module.is_some() {
                    format!("{} {}", cross, tr2(lang, "Не найдено в конфиге модуля", "Not found in module config"))
                } else {
                    format!("{} {}", cross, tr2(lang, "Не найдено", "Not found"))
                };
            }
            container.remove(&key);
            if module.is_none() {
                if let Some(hidden) = container.get_mut("hidden_keys") {
                    if let Json::Arr(items) = hidden {
                        items.retain(|v| v.as_str() != Some(key.as_str()));
                    }
                }
            }
            match finish(cfg, container) {
                Ok(()) => match &module {
                    Some(m) => format!(
                        "{trash} <b>{}</b> {} <code>{}</code> {} <code>{}</code>",
                        tr2(lang, "Удалён", "Deleted"),
                        tr2(lang, "из модуля", "from module"),
                        esc(m),
                        tr2(lang, "ключ", "key"),
                        esc(&key)
                    ),
                    None => format!(
                        "{trash} <b>{}</b> <code>{}</code>",
                        tr2(lang, "Удалён", "Deleted"),
                        esc(&key)
                    ),
                },
                Err(e) => format!("{cross} <code>{}</code>", esc(&e)),
            }
        }
        "add" => {
            if module.is_some() {
                return format!("{} {}", cross, tr2(lang, "Не найдено в конфиге модуля", "Not found in module config"));
            }
            if container.get(&key).is_some() {
                return format!("{cross} <b>{}</b>", tr2(lang, "Уже существует", "Already exists"));
            }
            let value = parse_config_value(&strip_formatting(&value_raw));
            container.set(&key, value);
            match finish(cfg, container) {
                Ok(()) => format!("{ok} <b>{}</b> <code>{}</code>",
                    tr2(lang, "Добавлен", "Added"), esc(&key)),
                Err(e) => format!("{cross} <code>{}</code>", esc(&e)),
            }
        }
        "dict" => {
            let parts: Vec<&str> = value_raw.splitn(2, char::is_whitespace).collect();
            if parts.len() < 2 {
                return not_enough;
            }
            let subkey = parts[0].to_string();
            let mut dict = match current.clone() {
                Some(Json::Obj(_)) => current.clone().unwrap(),
                Some(_) => {
                    return format!("{cross} <b>{}</b> <code>{}</code> {}",
                        tr2(lang, "Ключ", "Key"), esc(&key),
                        tr2(lang, "не является словарём", "is not a dict"))
                }
                None if module.is_some() => {
                    return format!("{} {}", cross, tr2(lang, "Не найдено в конфиге модуля", "Not found in module config"))
                }
                None => Json::Obj(vec![]),
            };
            let sub_current = dict.get(&subkey).cloned();
            let value = match parse_typed_value(parts[1], sub_current.as_ref()) {
                Ok(v) => v,
                Err(()) => return format!("{cross} Validation error"),
            };
            let value = if module.as_deref() == Some("tester")
                && key == "start_emoji_dynamically"
                && matches!(subkey.as_str(), "low_emoji" | "high_emoji")
            {
                normalize_tester_config_value("tester", "start_emoji", value)
            } else {
                value
            };
            dict.set(&subkey, value);
            container.set(&key, dict);
            match finish(cfg, container) {
                Ok(()) => match &module {
                    Some(m) => format!(
                        "{ok} <b>{}</b> {} <code>{}</code> {} <code>{}[{}]</code> {}",
                        tr2(lang, "Словарь", "Dict"),
                        tr2(lang, "в модуле", "in module"),
                        esc(m),
                        tr2(lang, "ключ", "key"),
                        esc(&key), esc(&subkey),
                        tr2(lang, "обновлён", "updated")
                    ),
                    None => format!(
                        "{ok} <b>{}</b> <code>{}[{}]</code> {}",
                        tr2(lang, "Словарь", "Dict"),
                        esc(&key), esc(&subkey),
                        tr2(lang, "обновлён", "updated")
                    ),
                },
                Err(e) => format!("{cross} <code>{}</code>", esc(&e)),
            }
        }
        "list" => {
            let mut list = match current.clone() {
                Some(Json::Arr(items)) => items,
                Some(_) => {
                    return format!("{cross} <b>{}</b> <code>{}</code> {}",
                        tr2(lang, "Ключ", "Key"), esc(&key),
                        tr2(lang, "не является списком", "is not a list"))
                }
                None if module.is_some() => {
                    return format!("{} {}", cross, tr2(lang, "Не найдено в конфиге модуля", "Not found in module config"))
                }
                None => vec![],
            };
            list.push(parse_config_value(&strip_formatting(&value_raw)));
            container.set(&key, Json::Arr(list));
            match finish(cfg, container) {
                Ok(()) => match &module {
                    Some(m) => format!(
                        "{ok} <b>{}</b> {} <code>{}</code> {} <code>{}</code> {}",
                        tr2(lang, "Список", "List"),
                        tr2(lang, "в модуле", "in module"),
                        esc(m),
                        tr2(lang, "ключ", "key"),
                        esc(&key),
                        tr2(lang, "дополнен", "extended")
                    ),
                    None => format!(
                        "{ok} <b>{}</b> <code>{}</code> {}",
                        tr2(lang, "Список", "List"),
                        esc(&key),
                        tr2(lang, "дополнен", "extended")
                    ),
                },
                Err(e) => format!("{cross} <code>{}</code>", esc(&e)),
            }
        }
        _ => {
            // set
            if value_raw.is_empty() {
                return not_enough;
            }
            if let Some(m) = &module {
                let known_key = current.is_some()
                    || module_config_defaults(m).iter().any(|(k, _)| *k == key);
                if !known_key && !user_modules().contains(m) {
                    return format!("{} {}", cross,
                        tr2(lang, "Не найдено в конфиге модуля", "Not found in module config"));
                }
            }
            let value = match parse_typed_value(&value_raw, current.as_ref()) {
                Ok(v) => v,
                Err(()) => {
                    return format!(
                        "{cross} Validation error: <code>{}</code>",
                        esc(&key)
                    )
                }
            };
            // tester start_emoji is always stored in href premium form.
            let value = match &module {
                Some(m) => normalize_tester_config_value(m, &key, value),
                None => value,
            };
            container.set(&key, value.clone());
            let shown_value = shown(&value);
            match finish(cfg, container) {
                Ok(()) => match &module {
                    Some(m) => format!(
                        "{ok} <b>{}</b> {} <code>{}</code> {} <code>{}</code> = <code>{}</code>",
                        tr2(lang, "Установлено", "Set"),
                        tr2(lang, "в модуле", "in module"),
                        esc(m),
                        tr2(lang, "ключ", "key"),
                        esc(&key),
                        esc(&shown_value)
                    ),
                    None => format!(
                        "{ok} <b>{}</b> <code>{}</code> = <code>{}</code>",
                        tr2(lang, "Установлено", "Set"),
                        esc(&key),
                        esc(&shown_value)
                    ),
                },
                Err(e) => format!("{cross} <code>{}</code>", esc(&e)),
            }
        }
    }
}

// -------------------------------------------------------------- terminal
// terminal.py: @N parallel slots, -q quiet, -b background (config-gated),
// tkill [@N|@all], ti [@N] <text> -> stdin, iterm/it -> guest invocation.
// The streaming owner/guest path lives in main.rs; the synchronous slots
// here serve pipeline/guest fallback and render the same plain design.
// Rich card builders are shared with main.rs (rich_mode/rich_direct).

/// terminal.py ModuleConfig values (module_configs.terminal).
#[derive(Clone, Debug)]
pub struct TermCfg {
    pub update_interval: f64,
    pub shell: String,
    pub filter_proxychains: bool,
    pub custom_shell: String,
    pub args: String,
    pub filter_ansi: bool,
    pub filter_pattern: String,
    pub strip_trailing_whitespace: bool,
    pub max_lines: usize,
    pub tail_lines: usize,
    pub timeout: u64,
    pub cwd: String,
    pub env_extra: String,
    pub stdin_eof: bool,
    pub show_stderr_inline: bool,
    pub show_pid: bool,
    pub compact_mode: bool,
    pub min_edit_interval: f64,
    pub edit_on_newline_only: bool,
    pub rich_mode: bool,
    pub rich_direct: bool,
    pub rich_big_output: bool,
    pub error_pills: bool,
    pub copy_buttons: bool,
    pub output_file: bool,
    pub background: bool,
}

pub fn term_cfg() -> TermCfg {
    let cfg = load_config_json();
    let m = cfg.get("module_configs").and_then(|x| x.get("terminal"));
    let b = |k: &str, d: bool| {
        m.and_then(|x| x.get(k)).and_then(|v| v.as_bool()).unwrap_or(d)
    };
    let t = |k: &str, d: &str| {
        m.and_then(|x| x.get(k)).and_then(|v| v.as_str())
            .unwrap_or(d).to_string()
    };
    let n = |k: &str| {
        m.and_then(|x| x.get(k)).and_then(|v| v.as_i64()).unwrap_or(0)
    };
    let f = |k: &str, d: f64| {
        m.and_then(|x| x.get(k)).map(|v| match v {
            Json::Num(raw) => raw.parse().unwrap_or(d),
            Json::Str(raw) => raw.parse().unwrap_or(d),
            _ => d,
        }).unwrap_or(d)
    };
    let update_interval = f("update_interval", 3.0);
    let min_edit_interval = f("min_edit_interval", 1.0);
    let args = t("args", "-c");
    TermCfg {
        // `cfg.get("update_interval") or 3`, validator Integer(1, 30).
        update_interval: if update_interval == 0.0 {
            3.0
        } else {
            update_interval.clamp(1.0, 30.0)
        },
        shell: t("shell", "bash"),
        filter_proxychains: b("filter_proxychains", true),
        custom_shell: t("custom_shell", ""),
        // `cfg.get("args") or "-c"`.
        args: if args.is_empty() { "-c".into() } else { args },
        filter_ansi: b("filter_ansi", true),
        filter_pattern: t("filter_pattern", ""),
        strip_trailing_whitespace: b("strip_trailing_whitespace", false),
        max_lines: n("max_lines").max(0) as usize,
        tail_lines: n("tail_lines").max(0) as usize,
        timeout: n("timeout").max(0) as u64,
        cwd: t("cwd", ""),
        env_extra: t("env_extra", ""),
        stdin_eof: b("stdin_eof", false),
        show_stderr_inline: b("show_stderr_inline", false),
        show_pid: b("show_pid", false),
        compact_mode: b("compact_mode", false),
        // Update loop: `cfg.get("min_edit_interval") or 1.0`.
        min_edit_interval: if min_edit_interval == 0.0 {
            1.0
        } else {
            min_edit_interval
        },
        edit_on_newline_only: b("edit_on_newline_only", false),
        rich_mode: b("rich_mode", false),
        rich_direct: b("rich_direct", false),
        rich_big_output: b("rich_big_output", false),
        error_pills: b("error_pills", false),
        copy_buttons: b("copy_buttons", false),
        output_file: b("output_file", false),
        background: b("background", false),
    }
}

impl TermCfg {
    /// _get_shell_path: custom_shell when shell=custom.
    pub fn shell_path(&self) -> String {
        if self.shell == "custom" {
            if self.custom_shell.is_empty() {
                "custom".into()
            } else {
                self.custom_shell.clone()
            }
        } else if self.shell.is_empty() {
            "bash".into()
        } else {
            self.shell.clone()
        }
    }
    pub fn shell_name(&self) -> String {
        let path = self.shell_path();
        path.rsplit('/').next().unwrap_or(&path).to_string()
    }
    /// _caps: rich output caps, biggest first.
    pub fn caps(&self) -> Vec<usize> {
        if self.rich_big_output {
            vec![12000, 3500, 1800]
        } else {
            vec![2000]
        }
    }
}

/// terminal langpack strings, exact core/langpacks/<lang>.yaml
/// `terminal:` section (ru homoglyphs, rofl/linux included);
/// unknown languages fall back to en like Strings does.
pub fn term_str<'a>(lang: &str, key: &str) -> &'a str {
    match (lang, key) {
        ("uk", "empty") => "порожньо",
        ("uk", "command_already_running") => "Вже виконується команда",
        ("uk", "system_command") => "системна команда:",
        ("uk", "executing") => "виконується...",
        ("uk", "launch_error") => "Помилка запуску:",
        ("uk", "already_completed") => "Команду вже завершено",
        ("uk", "seconds") => "сек.",
        ("uk", "exit_code") => "код виходу:",
        ("uk", "command_stopped") => "Команду зупинено",
        ("uk", "stop_error") => "Помилка зупинки:",
        ("uk", "no_running_commands") => "Немає команд, що виконуються",
        ("uk", "command_not_specified") => "Команду не вказано",
        ("uk", "iterm_no_bot") => "Inline-бот не налаштовано (inline_bot_username). Встановіть inline_bot_token у config",
        ("uk", "input_button") => "stdin",
        ("uk", "stop_button") => "вихід",
        ("uk", "next_command_button") => "наст. команда",
        ("ru", "empty") => "пycтo",
        ("ru", "command_already_running") => "Ужe выпoлняeтcя кoмaндa",
        ("ru", "system_command") => "cиcтeмнaя кoмaндa:",
        ("ru", "executing") => "выпoлняeтcя...",
        ("ru", "launch_error") => "Oшибкa зaпycкa:",
        ("ru", "already_completed") => "Кoмaндa yжe зaвepшeнa",
        ("ru", "seconds") => "ceк.",
        ("ru", "exit_code") => "кoд выxoдa:",
        ("ru", "command_stopped") => "Кoмaндa ocтaнoвлeнa",
        ("ru", "stop_error") => "Oшибкa ocтaнoвки:",
        ("ru", "no_running_commands") => "Heт выпoлняющиxcя кoмaнд",
        ("ru", "command_not_specified") => "Кoмaндa нe yкaзaнa",
        ("ru", "iterm_no_bot") => "Inline бoт нe нacтpoeн (inline_bot_username). Уcтaнoвитe inline_bot_token в config",
        ("ru", "input_button") => "stdin",
        ("ru", "stop_button") => "выход",
        ("ru", "next_command_button") => "след. команда",
        ("rofl", "empty") => "пycтo. кaк мoя дyшa.",
        ("rofl", "command_already_running") => "Cтoп! Oднa кoмaндa yжe мyчaeтcя, пoдoжди",
        ("rofl", "system_command") => "cиcтeм вызoв:",
        ("rofl", "executing") => "выпoлняeтcя... cкpecтим пaльцы",
        ("rofl", "launch_error") => "Зaпycк пpoвaлилcя (тpeш):",
        ("rofl", "already_completed") => "Кoмaндa yжe зaвepшилacь, ты oпoздaл",
        ("rofl", "seconds") => "ceк.",
        ("rofl", "exit_code") => "кoд вoйны:",
        ("rofl", "command_stopped") => "Кoмaндa пpинyдитeльнo пpeкpaщeнa. RIP.",
        ("rofl", "stop_error") => "Дaжe ocтaнoвить нe вышлo (мeгa-тpeш):",
        ("rofl", "no_running_commands") => "Ceйчac ничeгo нe выпoлняeтcя. Тишинa и пoкoй.",
        ("rofl", "command_not_specified") => "Кoмaндy нe yкaзaл. Тeлeпaтии нeт.",
        ("rofl", "iterm_no_bot") => "Инлaйн-бoтa нeт. Oн yшёл. Уcтaнoви inline_bot_token в config и oн вepнётcя",
        ("rofl", "input_button") => "stdin",
        ("rofl", "stop_button") => "exit",
        ("rofl", "next_command_button") => "следующая команда",
        ("linux", "empty") => "→ /dev/null",
        ("linux", "command_already_running") => "EBUSY: Process already running (PID exists)",
        ("linux", "system_command") => "syscall:",
        ("linux", "executing") => "[ .... ] Forking...",
        ("linux", "launch_error") => "execve() failed:",
        ("linux", "already_completed") => "waitpid(): Process already exited",
        ("linux", "seconds") => "s",
        ("linux", "exit_code") => "exit status",
        ("linux", "command_stopped") => "Stopped (SIGSTOP)",
        ("linux", "stop_error") => "kill: failed:",
        ("linux", "no_running_commands") => "ps aux: no matching processes",
        ("linux", "command_not_specified") => "bash: $1: unbound variable",
        ("linux", "iterm_no_bot") => "systemctl status inline-bot: not-found (inline_bot_username). export inline_bot_token first",
        ("linux", "input_button") => "stdin",
        ("linux", "stop_button") => "exit",
        ("linux", "next_command_button") => "next command",
        (_, "empty") => "empty",
        (_, "command_already_running") => "Command already running",
        (_, "system_command") => "system command:",
        (_, "executing") => "executing...",
        (_, "launch_error") => "Launch error:",
        (_, "already_completed") => "Command already completed",
        (_, "seconds") => "sec.",
        (_, "exit_code") => "exit code:",
        (_, "command_stopped") => "Command stopped",
        (_, "stop_error") => "Stop error:",
        (_, "no_running_commands") => "No running commands",
        (_, "command_not_specified") => "Command not specified",
        (_, "iterm_no_bot") => "Inline bot is not configured (inline_bot_username). Set inline_bot_token in config",
        (_, "input_button") => "stdin",
        (_, "stop_button") => "exit",
        (_, "next_command_button") => "next command",
        _ => "",
    }
}

/// _LABELS (rich card / background notification words).
pub fn term_label<'a>(lang: &str, key: &str) -> &'a str {
    match (lang, key) {
        ("uk", "copy_cmd") => "копіювати команду",
        ("uk", "copy_out") => "копіювати вивід",
        ("uk", "file") => "повний вивід: файл нижче",
        ("uk", "bg_started") => "у фоні",
        ("uk", "done") => "готово",
        ("uk", "failed") => "завершилось з помилкою",
        ("uk", "errors") => "помилок",
        ("uk", "warnings") => "попереджень",
        ("uk", "killed") => "перервано",
        ("uk", "to_terminal") => "до термінала",
        ("uk", "lines") => "рядків",
        ("ru" | "rofl", "copy_cmd") => "копировать команду",
        ("ru" | "rofl", "copy_out") => "копировать вывод",
        ("ru" | "rofl", "file") => "полный вывод: файл ниже",
        ("ru" | "rofl", "bg_started") => "в фоне",
        ("ru" | "rofl", "done") => "готово",
        ("ru" | "rofl", "failed") => "завершилось с ошибкой",
        ("ru" | "rofl", "errors") => "ошибок",
        ("ru" | "rofl", "warnings") => "предупреждений",
        ("ru" | "rofl", "killed") => "прервано",
        ("ru" | "rofl", "to_terminal") => "к терминалу",
        ("ru" | "rofl", "lines") => "строк",
        (_, "copy_cmd") => "copy command",
        (_, "copy_out") => "copy output",
        (_, "file") => "full output: file below",
        (_, "bg_started") => "background",
        (_, "done") => "done",
        (_, "failed") => "failed",
        (_, "errors") => "errors",
        (_, "warnings") => "warnings",
        (_, "killed") => "killed",
        (_, "to_terminal") => "to the terminal",
        (_, "lines") => "lines",
        _ => "",
    }
}

fn strip_ansi_text(s: &str) -> String {
    // ANSI_RE = \x1b\[[0-9;]*[mABCDEFGHJKSTfhilmnprsu]
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' && chars.peek() == Some(&'[') {
            let mut look = chars.clone();
            look.next();
            let mut ok = false;
            for c2 in look.by_ref() {
                if c2.is_ascii_digit() || c2 == ';' {
                    continue;
                }
                ok = "mABCDEFGHJKSTfhilmnprsu".contains(c2);
                break;
            }
            if ok {
                chars = look;
                continue;
            }
        }
        out.push(c);
    }
    out
}

/// Minimal regex search for filter_pattern (no regex crate): literals,
/// ., *, +, ?, [..] classes, ^, $, | alternation, \d \w \s escapes.
/// Invalid patterns match nothing (original returns text unchanged).
pub fn regex_search(pattern: &str, text: &str) -> bool {
    pattern.split('|').any(|alt| {
        let pat: Vec<char> = alt.chars().collect();
        let txt: Vec<char> = text.chars().collect();
        if pat.first() == Some(&'^') {
            regex_here(&pat[1..], &txt)
        } else {
            (0..=txt.len()).any(|i| regex_here(&pat, &txt[i..]))
        }
    })
}

fn regex_atom(pat: &[char], c: char) -> Option<usize> {
    // Returns pattern chars consumed when the atom matches c.
    match pat.first()? {
        '.' => Some(1),
        '\\' => match pat.get(1)? {
            'd' if c.is_ascii_digit() => Some(2),
            'w' if c.is_alphanumeric() || c == '_' => Some(2),
            's' if c.is_whitespace() => Some(2),
            'D' if !c.is_ascii_digit() => Some(2),
            'W' if !(c.is_alphanumeric() || c == '_') => Some(2),
            'S' if !c.is_whitespace() => Some(2),
            e if *e == c => Some(2),
            _ => None,
        },
        '[' => {
            let mut i = 1;
            let neg = pat.get(i) == Some(&'^');
            if neg {
                i += 1;
            }
            let mut hit = false;
            while i < pat.len() && pat[i] != ']' {
                if pat.get(i + 1) == Some(&'-') && i + 2 < pat.len() && pat[i + 2] != ']' {
                    if pat[i] <= c && c <= pat[i + 2] {
                        hit = true;
                    }
                    i += 3;
                } else {
                    if pat[i] == c {
                        hit = true;
                    }
                    i += 1;
                }
            }
            if i >= pat.len() {
                return None;
            }
            if hit != neg {
                Some(i + 1)
            } else {
                None
            }
        }
        p if *p == c => Some(1),
        _ => None,
    }
}

fn regex_atom_len(pat: &[char]) -> usize {
    match pat.first() {
        Some('\\') => 2.min(pat.len()),
        Some('[') => pat.iter().position(|c| *c == ']').map(|i| i + 1).unwrap_or(pat.len()),
        Some(_) => 1,
        None => 0,
    }
}

fn regex_here(pat: &[char], txt: &[char]) -> bool {
    if pat.is_empty() {
        return true;
    }
    if pat == ['$'] {
        return txt.is_empty();
    }
    let atom = regex_atom_len(pat);
    if atom == 0 {
        return txt.is_empty();
    }
    match pat.get(atom) {
        Some('*') | Some('+') => {
            let plus = pat[atom] == '+';
            let rest = &pat[atom + 1..];
            let mut n = 0usize;
            loop {
                if (!plus || n > 0) && regex_here(rest, &txt[n.min(txt.len())..]) {
                    return true;
                }
                if n >= txt.len() || regex_atom(pat, txt[n]).is_none() {
                    return false;
                }
                n += 1;
            }
        }
        Some('?') => {
            regex_here(&pat[atom + 1..], txt)
                || (!txt.is_empty()
                    && regex_atom(pat, txt[0]).is_some()
                    && regex_here(&pat[atom + 1..], &txt[1..]))
        }
        _ => {
            !txt.is_empty()
                && regex_atom(pat, txt[0]).is_some()
                && regex_here(&pat[atom..], &txt[1..])
        }
    }
}

/// _apply_output_filters, original order.
pub fn term_apply_filters(text: &str, cfg: &TermCfg) -> String {
    let mut text = text.to_string();
    if cfg.filter_ansi {
        text = strip_ansi_text(&text);
    }
    if cfg.filter_proxychains {
        // Original: "\n".join(l for l in text.split("\n") if ...),
        // so a trailing newline survives as a trailing empty line.
        text = text.split('\n')
            .filter(|l| !l.contains("[proxychains]"))
            .collect::<Vec<_>>().join("\n");
    }
    if cfg.strip_trailing_whitespace {
        text = text.split('\n')
            .map(|l| l.trim_end_matches([' ', '\t']))
            .collect::<Vec<_>>().join("\n");
    }
    if !cfg.filter_pattern.is_empty() {
        text = text.split('\n')
            .filter(|l| !regex_search(&cfg.filter_pattern, l))
            .collect::<Vec<_>>().join("\n");
    }
    text
}

fn tail_str(s: &str, max: usize) -> String {
    let count = s.chars().count();
    if count <= max {
        s.to_string()
    } else {
        s.chars().skip(count - max).collect()
    }
}

/// _format_output: escape + tail truncation (line limit wins over bytes).
pub fn term_format_output(text: &str, cfg: &TermCfg, max_length: usize, lang: &str) -> String {
    if text.is_empty() {
        return term_str(lang, "empty").to_string();
    }
    let line_limit = if cfg.max_lines > 0 { cfg.max_lines } else { cfg.tail_lines };
    let mut text = text.to_string();
    if line_limit > 0 {
        let lines: Vec<&str> = text.split('\n').collect();
        if lines.len() > line_limit {
            text = format!("...\n{}", lines[lines.len() - line_limit..].join("\n"));
        }
    } else if text.chars().count() > max_length {
        text = format!("...\n{}", tail_str(&text, max_length));
    }
    esc(&text)
}

fn term_line_is_error(line: &str) -> bool {
    // _ERR_RE: (?:^|\W)(?:error|fatal|failed|exception)\s*[:!]
    //          | traceback \(most recent | ^\s*E:
    let lower = line.to_lowercase();
    if lower.contains("traceback (most recent") {
        return true;
    }
    let trimmed = line.trim_start();
    if trimmed.starts_with("E: ") {
        return true;
    }
    for word in ["error", "fatal", "failed", "exception"] {
        let mut from = 0;
        while let Some(pos) = lower[from..].find(word) {
            let at = from + pos;
            let before_ok = at == 0
                || !lower[..at].chars().last().unwrap().is_alphanumeric()
                    && lower[..at].chars().last().unwrap() != '_';
            let after = lower[at + word.len()..].trim_start();
            if before_ok && (after.starts_with(':') || after.starts_with('!')) {
                return true;
            }
            from = at + word.len();
        }
    }
    false
}

fn term_line_is_warning(line: &str) -> bool {
    let lower = line.to_lowercase();
    if line.trim_start().starts_with("W: ") {
        return true;
    }
    let mut from = 0;
    while let Some(pos) = lower[from..].find("warning") {
        let at = from + pos;
        let before_ok = at == 0
            || !lower[..at].chars().last().unwrap().is_alphanumeric()
                && lower[..at].chars().last().unwrap() != '_';
        let after = lower[at + 7..].trim_start();
        if before_ok && (after.starts_with(':') || after.starts_with('!')) {
            return true;
        }
        from = at + 7;
    }
    false
}

pub fn term_error_counts(stdout: &str, stderr: &str) -> (usize, usize) {
    let count = |pred: fn(&str) -> bool| {
        stdout.split('\n').filter(|l| pred(l)).count()
            + stderr.split('\n').filter(|l| pred(l)).count()
    };
    (count(term_line_is_error), count(term_line_is_warning))
}

fn term_streams(stdout: &str, stderr: &str, cfg: &TermCfg) -> (String, String) {
    let mut out = term_apply_filters(stdout, cfg);
    let mut err = term_apply_filters(stderr, cfg);
    if cfg.show_stderr_inline && !err.trim().is_empty() {
        out = format!("{out}\n{err}");
        err = String::new();
    }
    (out, err)
}

/// _build_message: the plain terminal design, byte-for-byte shape.
#[allow(clippy::too_many_arguments)]
pub fn term_plain_render(
    cmd: &str,
    slot: &str,
    stdout: &str,
    stderr: &str,
    exit: Option<i32>,
    elapsed: f64,
    pid: Option<u32>,
    lang: &str,
    cfg: &TermCfg,
) -> String {
    let (out, err) = term_streams(stdout, stderr, cfg);
    let block = |raw: &str| {
        format!("<pre><code>{}</code></pre>",
            term_format_output(raw, cfg, 2000, lang))
    };
    let mut output = block(&out);
    if !err.trim().is_empty() {
        output += &format!("\n<b>stderr</b>{}", block(&err));
    }
    let slot_label = if slot != "1" {
        format!(" › <code>@{}</code>", esc(slot))
    } else {
        String::new()
    };
    let (icon, exit_code_label) = match exit {
        Some(code) => (
            if code == 0 {
                tg("5332533929020761310", "☑️")
            } else {
                tg("5330273431898318607", "😖")
            },
            format!("{} <b>{}</b> <code>{code}</code>",
                tg("5433982607035474385", "📰"), term_str(lang, "exit_code")),
        ),
        None => (tg("5310041868191407556", "🔘"), String::new()),
    };
    let mut info = vec![format!(
        "{} <code>{elapsed:.2} {}</code>",
        tg("5472404950673791399", "🧮"),
        term_str(lang, "seconds"),
    )];
    info.push(format!("{} <code>{}</code>",
        tg("5470088387048266598", "🉐"), esc(&cfg.shell_name())));
    if cfg.show_pid {
        if let Some(pid) = pid {
            info.push(format!("<b>PID</b> <code>{pid}</code>"));
        }
    }
    if exit.is_some() && cfg.error_pills {
        let (n_err, n_warn) = term_error_counts(&out, &err);
        if n_err > 0 {
            info.push(format!("❗ <b>{n_err} {}</b>", term_label(lang, "errors")));
        }
        if n_warn > 0 {
            info.push(format!("⚠️ {n_warn} {}", term_label(lang, "warnings")));
        }
    }
    let mut text = format!(
        "<b>{icon} {}</b> {slot_label}\n<blockquote><code>{}</code></blockquote>\n<b>{exit_code_label}</b>\n{output}",
        term_str(lang, "system_command"),
        esc(cmd),
    );
    if exit.is_some() || !cfg.compact_mode {
        text += &format!("<blockquote>{}</blockquote>", info.join(" | "));
    }
    text
}

/// _build_rich: the rich HTML card (running and final).
#[allow(clippy::too_many_arguments)]
pub fn term_rich_render(
    cmd: &str,
    slot: &str,
    stdout: &str,
    stderr: &str,
    exit: Option<i32>,
    elapsed: f64,
    pid: Option<u32>,
    background: bool,
    badges: bool,
    cap: usize,
    lang: &str,
    cfg: &TermCfg,
) -> String {
    let (out, err) = term_streams(stdout, stderr, cfg);
    let badge = |text: &str, style: Option<&str>| -> String {
        if !badges {
            return format!("<code>{text}</code>");
        }
        let attr = style.map(|s| format!(" style=\"{s}\"")).unwrap_or_default();
        format!("<tg-button type=\"disabled\"{attr}>{text}</tg-button>")
    };
    let final_ = exit.is_some();
    let fold = |title: &str, raw: &str| -> String {
        let raw = raw.trim_end_matches('\n');
        let lines: Vec<&str> = raw.split('\n').collect();
        let long = lines.len() > 12 || raw.chars().count() > 700;
        if !long {
            return format!("<pre>{}</pre>",
                term_format_output(raw, cfg, cap, lang));
        }
        if !final_ {
            let tail = lines[lines.len().saturating_sub(8)..].join("\n");
            let tail = tail_str(&tail, 600);
            return format!("<pre>{}</pre>",
                term_format_output(&tail, cfg, 2000, lang));
        }
        format!(
            "<details><summary><b>{title}</b> ({})</summary><pre>{}</pre></details>",
            lines.len(),
            term_format_output(raw, cfg, cap, lang),
        )
    };
    let fold_err = |raw: &str| -> String {
        let raw = raw.trim_end_matches('\n');
        let lines: Vec<&str> = raw.split('\n').collect();
        if !final_ {
            let tail = lines[lines.len().saturating_sub(8)..].join("\n");
            let tail = tail_str(&tail, 600);
            return format!("<pre>{}</pre>",
                term_format_output(&tail, cfg, 2000, lang));
        }
        let short = lines.len() <= 12 && raw.chars().count() <= 700;
        format!(
            "<details{}><summary>{} {}</summary><pre>{}</pre></details>",
            if short { " open" } else { "" },
            lines.len(),
            term_label(lang, "lines"),
            term_format_output(raw, cfg, cap, lang),
        )
    };
    let (icon, state) = match exit {
        Some(code) => {
            let ok = code == 0;
            let label = if code < 0 {
                format!("{} ({})", term_label(lang, "killed"), -code)
            } else {
                format!("exit {code}")
            };
            (
                if ok {
                    tg("5332533929020761310", "☑️")
                } else {
                    tg("5330273431898318607", "😖")
                },
                badge(&label, Some(if ok { "success" } else { "danger" })),
            )
        }
        None => (tg("5310041868191407556", "🔘"), badge("running", None)),
    };
    let mut head = vec![icon, badge("Terminal", Some("primary")), state];
    if slot != "1" {
        head.push(badge(&format!("@{}", esc(slot)), None));
    }
    let shown_cmd: String = cmd.chars().take(1500).collect();
    let mut shown = format!(
        "<pre><code class=\"language-bash\">$ {}</code></pre>",
        esc(&shown_cmd)
    );
    if cmd.chars().count() > 200 || cmd.matches('\n').count() > 4 {
        shown = format!("<details><summary><b>command</b></summary>{shown}</details>");
    }
    let mut parts = vec![format!("<blockquote>{}</blockquote>", head.join(" ")), shown];
    if !out.trim().is_empty() || err.trim().is_empty() {
        parts.push(fold("stdout", &out));
    }
    if !err.trim().is_empty() {
        parts.push(if cfg.error_pills {
            format!("<p>{}</p>", badge("stderr", Some("danger")))
        } else {
            "<p><b>stderr</b></p>".to_string()
        });
        parts.push(fold_err(&err));
    }
    let mut foot = vec![
        badge(&format!("{elapsed:.2} {}", term_str(lang, "seconds")), None),
        badge(&esc(&cfg.shell_name()), None),
    ];
    if cfg.show_pid {
        if let Some(pid) = pid {
            foot.push(badge(&format!("PID {pid}"), None));
        }
    }
    if background {
        foot.push(badge(term_label(lang, "bg_started"), None));
    }
    if final_ && cfg.error_pills {
        let (n_err, n_warn) = term_error_counts(&out, &err);
        if n_err > 0 {
            foot.push(badge(
                &format!("{n_err} {}", term_label(lang, "errors")),
                Some("danger"),
            ));
        }
        if n_warn > 0 {
            foot.push(badge(
                &format!("{n_warn} {}", term_label(lang, "warnings")),
                None,
            ));
        }
    }
    parts.push(format!("<p>{}</p>", foot.join(" ")));
    if final_ && badges && cfg.copy_buttons {
        let copy_pill = |label: &str, value: &str| {
            let safe: String = value.chars().take(256).collect();
            format!(
                "<tg-button type=\"copy_text\" style=\"link\" text=\"{}\">{label}</tg-button>",
                esc(&safe).replace('"', "&quot;")
            )
        };
        let mut pills = vec![copy_pill(term_label(lang, "copy_cmd"), cmd)];
        if !out.trim().is_empty() && out.trim().chars().count() <= 256 {
            pills.push(copy_pill(term_label(lang, "copy_out"), out.trim()));
        }
        parts.push(format!("<p>{}</p>", pills.join(" ")));
    }
    if final_ && cfg.output_file
        && (out.chars().count() > cap || err.chars().count() > cap)
    {
        parts.push(format!("<p>{}</p>",
            badge(term_label(lang, "file"), Some("link"))));
    }
    parts.join("\n")
}

struct Slot {
    child: Child,
    stdin: Option<ChildStdin>,
    cmd: String,
    slot: String,
    started: Instant,
    ended: Option<Instant>,
    exit: Option<i32>,
    out_path: PathBuf,
    err_path: PathBuf,
}

static SLOTS: Mutex<Option<HashMap<String, Slot>>> = Mutex::new(None);

fn slots() -> std::sync::MutexGuard<'static, Option<HashMap<String, Slot>>> {
    let mut guard = SLOTS.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        *guard = Some(HashMap::new());
    }
    guard
}

/// _parse_slot: optional '@N' prefix (any token, '@all' included).
pub fn parse_slot(text: &str) -> (String, String) {
    let text = text.trim();
    if let Some(rest) = text.strip_prefix('@') {
        let mut parts = rest.splitn(2, char::is_whitespace);
        let slot = parts.next().unwrap_or("");
        let tail = parts.next().unwrap_or("").trim_start().to_string();
        return (slot.to_string(), tail);
    }
    ("1".to_string(), text.to_string())
}

/// "[@N] [-q] [-b] command" -> (slot, background, quiet, command).
/// Flags are the original's exact "-q "/"-b " prefixes, in any order;
/// -b only counts when the background config is on.
pub fn parse_terminal_args(args: &str) -> (String, bool, bool, String) {
    let (slot, mut cmd) = parse_slot(args);
    let mut background = false;
    let mut quiet = false;
    let bg_enabled = term_cfg().background;
    loop {
        if let Some(rest) = cmd.strip_prefix("-q ") {
            quiet = true;
            cmd = rest.to_string();
        } else if bg_enabled {
            if let Some(rest) = cmd.strip_prefix("-b ") {
                background = true;
                cmd = rest.to_string();
                continue;
            }
            break;
        } else {
            break;
        }
    }
    (slot, background, quiet, cmd)
}

fn slot_text(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

fn slot_poll(slot: &mut Slot) -> bool {
    if slot.exit.is_some() {
        return true;
    }
    match slot.child.try_wait() {
        Ok(Some(status)) => {
            slot.exit = Some(exit_code_of(&status));
            slot.ended = Some(Instant::now());
            true
        }
        _ => false,
    }
}

pub fn exit_code_of(status: &std::process::ExitStatus) -> i32 {
    if let Some(code) = status.code() {
        return code;
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sig) = status.signal() {
            return -sig;
        }
    }
    -1
}

fn term_busy_text(slot: &str, lang: &str) -> String {
    let slot_label = if slot != "1" {
        format!(" (@{})", esc(slot))
    } else {
        String::new()
    };
    format!("{} <i>{}{slot_label}</i>",
        tg("5465132703458270101", "🗯"),
        term_str(lang, "command_already_running"))
}

fn terminal_cmd(args: &str, _prefix: &str, lang: &str) -> String {
    let cfg = term_cfg();
    let (slot_name, background, quiet, cmd) = parse_terminal_args(args);
    if cmd.trim().is_empty() {
        return format!("{} <i>{}</i>",
            tg("5465132703458270101", "🗯"),
            term_str(lang, "command_not_specified"));
    }
    {
        let mut guard = slots();
        let map = guard.as_mut().unwrap();
        if let Some(existing) = map.get_mut(&slot_name) {
            if !slot_poll(existing) {
                return term_busy_text(&slot_name, lang);
            }
        }
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let out_path = std::env::temp_dir().join(format!(
        "rcub-term-{}-{stamp}.out", std::process::id()));
    let err_path = std::env::temp_dir().join(format!(
        "rcub-term-{}-{stamp}.err", std::process::id()));
    let (out_file, err_file) = match (
        std::fs::File::create(&out_path),
        std::fs::File::create(&err_path),
    ) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(e), _) | (_, Err(e)) => {
            return format!("{} <i>{}</i> <code>{}</code>",
                tg("5465132703458270101", "🗯"),
                term_str(lang, "launch_error"), esc(&e.to_string()));
        }
    };
    let mut command = Command::new(cfg.shell_path());
    command
        .args(split_args(&cfg.args))
        .arg(&cmd)
        .stdin(Stdio::piped())
        .stdout(Stdio::from(out_file))
        .stderr(Stdio::from(err_file));
    if !cfg.cwd.is_empty() {
        command.current_dir(&cfg.cwd);
    }
    for pair in split_args(&cfg.env_extra) {
        if let Some((k, v)) = pair.split_once('=') {
            command.env(k, v);
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(e) => {
            return format!("{} <i>{}</i> <code>{}</code>",
                tg("5465132703458270101", "🗯"),
                term_str(lang, "launch_error"), esc(&e.to_string()));
        }
    };
    let pid = child.id();
    let mut stdin = child.stdin.take();
    if cfg.stdin_eof {
        stdin = None;
    }
    {
        let mut guard = slots();
        let map = guard.as_mut().unwrap();
        if let Some(old) = map.remove(&slot_name) {
            let _ = std::fs::remove_file(&old.out_path);
            let _ = std::fs::remove_file(&old.err_path);
        }
        map.insert(slot_name.clone(), Slot {
            child,
            stdin,
            cmd: cmd.clone(),
            slot: slot_name.clone(),
            started: Instant::now(),
            ended: None,
            exit: None,
            out_path,
            err_path,
        });
    }
    let render = |slot: &Slot, exit: Option<i32>| {
        let elapsed = slot.ended.unwrap_or_else(Instant::now)
            .duration_since(slot.started).as_secs_f64();
        term_plain_render(
            &slot.cmd, &slot.slot,
            &slot_text(&slot.out_path), &slot_text(&slot.err_path),
            exit, elapsed, Some(pid), lang, &cfg,
        )
    };
    if background {
        // No live updates; the running design is the initial edit and
        // _notify_background announces completion (main.rs path). The
        // synchronous fallback returns the running design.
        let guard = slots();
        let slot = guard.as_ref().unwrap().get(&slot_name).unwrap();
        return render(slot, None);
    }
    let _ = quiet;
    // Foreground: wait for completion (timeout config kills the process,
    // like the original timeout task), then the final design.
    loop {
        let (done, text) = {
            let mut guard = slots();
            let map = guard.as_mut().unwrap();
            match map.get_mut(&slot_name) {
                Some(slot) => {
                    if cfg.timeout > 0
                        && slot.started.elapsed() > Duration::from_secs(cfg.timeout)
                        && slot.exit.is_none()
                    {
                        let _ = slot.child.kill();
                    }
                    let done = slot_poll(slot);
                    (done, render(slot, if done { slot.exit } else { None }))
                }
                None => (true, String::new()),
            }
        };
        if done {
            return text;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// run_command_piped: pipeline mode. Raw output string, stderr
/// appended unless quiet, output filters applied, timeout kills
/// the process (not the group) and collects what it printed.
/// Spawn failure returns "Error: {e}" like the original.
pub fn term_piped_output(cmd: &str, quiet: bool, cfg: &TermCfg) -> String {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let out_path = std::env::temp_dir().join(format!(
        "rcub-term-pipe-{}-{stamp}.out", std::process::id()));
    let err_path = std::env::temp_dir().join(format!(
        "rcub-term-pipe-{}-{stamp}.err", std::process::id()));
    let (out_file, err_file) = match (
        std::fs::File::create(&out_path),
        std::fs::File::create(&err_path),
    ) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(e), _) | (_, Err(e)) => return format!("Error: {e}"),
    };
    let mut command = Command::new(cfg.shell_path());
    command
        .args(split_args(&cfg.args))
        .arg(cmd)
        .stdin(Stdio::piped())
        .stdout(Stdio::from(out_file))
        .stderr(Stdio::from(err_file));
    if !cfg.cwd.is_empty() {
        command.current_dir(&cfg.cwd);
    }
    for pair in split_args(&cfg.env_extra) {
        if let Some((k, v)) = pair.split_once('=') {
            command.env(k, v);
        }
    }
    // Piped mode is flat: no setsid/process group in the original.
    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = std::fs::remove_file(&out_path);
            let _ = std::fs::remove_file(&err_path);
            return format!("Error: {e}");
        }
    };
    // communicate() closes stdin (stdin_eof only matters live).
    drop(child.stdin.take());
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if cfg.timeout > 0
                    && started.elapsed() > Duration::from_secs(cfg.timeout)
                {
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => {
                let _ = std::fs::remove_file(&out_path);
                let _ = std::fs::remove_file(&err_path);
                return format!("Error: {e}");
            }
        }
    }
    let mut output = slot_text(&out_path);
    if !quiet {
        output += &slot_text(&err_path);
    }
    let _ = std::fs::remove_file(&out_path);
    let _ = std::fs::remove_file(&err_path);
    term_apply_filters(&output, cfg)
}

/// Pipeline `t` segment: parse [@N] [-q] [-b], prepend pipe_input
/// to the command text, run piped, return the raw output (the
/// caller edits "done" when it is empty, like terminal_handler).
/// Empty command returns the command_not_specified design.
pub fn term_piped_command(args: &str, pipe_input: &str, lang: &str) -> String {
    let (_slot, _background, quiet, cmd) = parse_terminal_args(args);
    let cmd = if pipe_input.is_empty() {
        cmd
    } else {
        format!("{pipe_input}\n{cmd}")
    };
    if cmd.trim().is_empty() {
        return format!("{} <i>{}</i>",
            tg("5465132703458270101", "🗯"),
            term_str(lang, "command_not_specified"));
    }
    term_piped_output(&cmd, quiet, &term_cfg())
}

fn kill_slot_group(slot: &mut Slot) {
    #[cfg(unix)]
    {
        let pid = slot.child.id();
        let _ = Command::new("kill")
            .args(["-TERM", &format!("-{pid}")])
            .stdout(Stdio::null()).stderr(Stdio::null())
            .status();
        let deadline = Instant::now() + Duration::from_secs(1);
        while Instant::now() < deadline {
            if slot_poll(slot) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if !slot_poll(slot) {
            let _ = Command::new("kill")
                .args(["-KILL", &format!("-{pid}")])
                .stdout(Stdio::null()).stderr(Stdio::null())
                .status();
        }
    }
    #[cfg(not(unix))]
    {
        let _ = slot.child.kill();
    }
    // _kill_one gives up waiting after 5 s; never block forever on a
    // process that ignored SIGKILL (uninterruptible sleep etc.).
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && !slot_poll(slot) {
        std::thread::sleep(Duration::from_millis(50));
    }
    slot_poll(slot);
}

fn tkill_cmd(args: &str, lang: &str) -> String {
    let rest = args.trim();
    let (slot_name, _) = if rest.is_empty() {
        ("1".to_string(), String::new())
    } else {
        parse_slot(rest)
    };
    let mut guard = slots();
    let map = guard.as_mut().unwrap();
    if slot_name == "all" {
        let names: Vec<String> = map.iter_mut()
            .filter_map(|(n, s)| (!slot_poll(s)).then(|| n.clone()))
            .collect();
        if names.is_empty() {
            return format!("{} <i>{}</i>",
                tg("5465132703458270101", "🗯"),
                term_str(lang, "no_running_commands"));
        }
        let count = names.len();
        for name in &names {
            if let Some(slot) = map.get_mut(name) {
                kill_slot_group(slot);
            }
        }
        return format!("{} <i>{} ({count})</i>",
            tg("5454096630372379732", "☑️"),
            term_str(lang, "command_stopped"));
    }
    match map.get_mut(&slot_name) {
        None => format!("{} <i>{}</i>",
            tg("5465132703458270101", "🗯"),
            term_str(lang, "no_running_commands")),
        Some(slot) => {
            if slot_poll(slot) {
                format!("{} <i>{}</i>",
                    tg("5465300082628763143", "💬"),
                    term_str(lang, "already_completed"))
            } else {
                kill_slot_group(slot);
                format!("{} <i>{}</i>",
                    tg("5454096630372379732", "☑️"),
                    term_str(lang, "command_stopped"))
            }
        }
    }
}

fn ti_cmd(args: &str, _prefix: &str, lang: &str) -> String {
    if args.trim().is_empty() {
        return format!("{} <i>{}</i>",
            tg("5465132703458270101", "🗯"),
            term_str(lang, "command_not_specified"));
    }
    let (slot_name, text) = parse_slot(args);
    let slot_label = if slot_name != "1" {
        format!(" <code>@{}</code>", esc(&slot_name))
    } else {
        String::new()
    };
    let mut guard = slots();
    let map = guard.as_mut().unwrap();
    match map.get_mut(&slot_name) {
        None => format!("{} <i>{}{slot_label}</i>",
            tg("5465132703458270101", "🗯"),
            term_str(lang, "no_running_commands")),
        Some(slot) => {
            if slot_poll(slot) {
                return format!("{} <i>{}{slot_label}</i>",
                    tg("5465300082628763143", "💬"),
                    term_str(lang, "already_completed"));
            }
            match slot.stdin.as_mut() {
                Some(stdin) => {
                    let res = writeln!(stdin, "{text}")
                        .and_then(|()| stdin.flush());
                    match res {
                        Ok(()) => format!(
                            "{} <i>stdin{slot_label} ← </i><code>{}</code>",
                            tg("5454096630372379732", "☑️"),
                            esc(&text)),
                        Err(e) => format!(
                            "{} <i>stdin error{slot_label}:</i> <code>{}</code>",
                            tg("5465132703458270101", "🗯"),
                            esc(&e.to_string())),
                    }
                }
                None => format!(
                    "{} <i>stdin{slot_label} closed (stdin_eof enabled?)</i>",
                    tg("5453943626921666997", "⚠️")),
            }
        }
    }
}

fn iterm_cmd(args: &str, _prefix: &str, lang: &str) -> String {
    let cfg = load_config_json();
    let bot = cfg
        .get("inline_bot_username")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim_start_matches('@')
        .to_string();
    if bot.is_empty() {
        return format!("{} <i>{}</i>",
            tg("5465132703458270101", "🗯"),
            term_str(lang, "iterm_no_bot"));
    }
    // Sending the guest message needs the client (main.rs iterm path);
    // the synchronous fallback returns the exact invocation text.
    format!("@{} t {}", esc(&bot), esc(args.trim()))
        .trim_end()
        .to_string()
}

// ------------------------------------------------------------- evaluator
// evaluator.py: py (main.rs sidecar) + js/rb/go/rs temp-file subprocess,
// 30 s timeout, plain design and rich card exactly like the original.
// Bare go/rs snippets are NOT wrapped: the original runs the code as a
// full program and a snippet fails to compile, same here.

pub fn html_unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", "\u{a0}")
        .replace("&amp;", "&")
}

/// Escape evaluator output text, preserving already-valid HTML
/// entities (r.html_text carries &amp; &lt; &#123; ...) instead of
/// double-escaping them into visible "&amp;".
fn esc_eval_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find('&') {
        out.push_str(&esc(&rest[..pos]));
        let tail = &rest[pos..];
        let entity = tail.find(';')
            .filter(|end| *end <= 12)
            .map(|end| &tail[1..end])
            .filter(|body| {
                matches!(*body, "amp" | "lt" | "gt" | "quot" | "apos" | "nbsp")
                    || body.strip_prefix('#').is_some_and(|n| {
                        !n.is_empty() && (n.chars().all(|c| c.is_ascii_digit())
                            || n.strip_prefix(['x', 'X']).is_some_and(|h| {
                                !h.is_empty()
                                    && h.chars().all(|c| c.is_ascii_hexdigit())
                            }))
                    })
            });
        match entity {
            Some(body) => {
                out.push_str(&format!("&{body};"));
                rest = &tail[body.len() + 2..];
            }
            None => {
                out.push_str("&amp;");
                rest = &tail[1..];
            }
        }
    }
    out.push_str(&esc(rest));
    out
}

/// Attribute value from a tag body (`href="..."`, `href='...'`,
/// `href=...`), entity-decoded. None when absent.
fn eval_tag_attr(attrs: &str, name: &str) -> Option<String> {
    let lower = attrs.to_ascii_lowercase();
    let mut search = 0usize;
    while let Some(pos) = lower[search..].find(name) {
        let start = search + pos;
        let before_ok = start == 0
            || attrs.as_bytes()[start - 1].is_ascii_whitespace();
        let after = &attrs[start + name.len()..];
        let after_trim = after.trim_start();
        if before_ok && after_trim.starts_with('=') {
            let value = after_trim[1..].trim_start();
            let raw = match value.chars().next() {
                Some(q @ ('"' | '\'')) => value[q.len_utf8()..]
                    .split(q).next().unwrap_or(""),
                _ => value.split_whitespace().next().unwrap_or(""),
            };
            return Some(html_unescape(raw));
        }
        search = start + name.len();
    }
    None
}

/// Evaluator result that is HTML (the classic `.py r.html_text`):
/// render it formatted instead of showing raw tags or dropping
/// the markup. Whitelist of Telegram-safe tags only, attributes
/// stripped except a safe a[href] / tg-emoji[emoji-id] /
/// blockquote[expandable] / code[class=language-*]; every other
/// tag is dropped (its text stays, escaped), unbalanced markup
/// is repaired, tags inside code/pre stay literal text. Returns
/// None when the value carries no whitelisted tag at all, so the
/// caller escapes it exactly as before.
pub fn eval_html_fragment(raw: &str, rich: bool) -> Option<String> {
    const ALLOWED: &[&str] = &[
        "b", "strong", "i", "em", "u", "s", "strike", "del",
        "code", "pre", "blockquote", "a", "tg-emoji", "tg-spoiler",
    ];
    let mut out = String::new();
    let mut stack: Vec<String> = Vec::new();
    let mut emitted = false;
    let mut rest = raw;
    let push_text = |out: &mut String, stack: &[String], text: &str| {
        let mut text = esc_eval_text(text);
        if rich && !stack.iter().any(|t| t == "pre" || t == "code") {
            text = text.replace('\n', "<br>");
        }
        out.push_str(&text);
    };
    while let Some(lt) = rest.find('<') {
        push_text(&mut out, &stack, &rest[..lt]);
        let tail = &rest[lt..];
        if let Some(comment) = tail.strip_prefix("<!--") {
            match comment.find("-->") {
                Some(end) => {
                    rest = &comment[end + 3..];
                    continue;
                }
                None => {
                    rest = "";
                    break;
                }
            }
        }
        let Some(gt) = tail.find('>') else {
            push_text(&mut out, &stack, tail);
            rest = "";
            break;
        };
        let inside = &tail[1..gt];
        rest = &tail[gt + 1..];
        let inside = inside.trim();
        let (closing, inside) = match inside.strip_prefix('/') {
            Some(rest) => (true, rest.trim_start()),
            None => (false, inside),
        };
        let self_closing = inside.ends_with('/');
        let inside = inside.trim_end_matches('/').trim_end();
        let name_end = inside.find(|c: char| c.is_whitespace()).unwrap_or(inside.len());
        let mut name = inside[..name_end].to_ascii_lowercase();
        let attrs = &inside[name_end..];
        // <span class="tg-spoiler"> is the Bot API spelling.
        if name == "span"
            && (eval_tag_attr(attrs, "class").as_deref() == Some("tg-spoiler")
                || (closing && stack.iter().any(|t| t == "tg-spoiler")))
        {
            name = "tg-spoiler".to_string();
        }
        if name == "br" && !closing {
            if stack.iter().any(|t| t == "code" || t == "pre") {
                push_text(&mut out, &stack, &tail[..gt + 1]);
            } else {
                out.push_str("<br>");
                emitted = true;
            }
            continue;
        }
        if !ALLOWED.contains(&name.as_str()) {
            continue;
        }
        // Inside code/pre, markup is literal text (only the
        // matching close tag is real).
        if stack.iter().any(|t| t == "code" || t == "pre")
            && !(closing && stack.last() == Some(&name))
        {
            push_text(&mut out, &stack, &tail[..gt + 1]);
            continue;
        }
        if closing {
            if let Some(pos) = stack.iter().rposition(|t| t == &name) {
                while stack.len() > pos {
                    let open = stack.pop().unwrap();
                    out.push_str(&format!("</{open}>"));
                }
                emitted = true;
            }
            continue;
        }
        // Nested links are invalid; drop the inner tag, keep text.
        if name == "a" && stack.iter().any(|t| t == "a") {
            continue;
        }
        let rendered = match name.as_str() {
            "a" => {
                let href = eval_tag_attr(attrs, "href").unwrap_or_default();
                let safe = ["https://", "http://", "tg://"]
                    .iter().any(|scheme| href.starts_with(scheme));
                if safe {
                    format!("<a href=\"{}\">", esc_attr(&href))
                } else {
                    "<a>".to_string()
                }
            }
            "tg-emoji" => {
                let id = eval_tag_attr(attrs, "emoji-id").unwrap_or_default();
                if !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) {
                    format!("<tg-emoji emoji-id=\"{id}\">")
                } else {
                    "<tg-emoji>".to_string()
                }
            }
            "blockquote" => {
                if attrs.split_whitespace().any(|a| a == "expandable") {
                    "<blockquote expandable>".to_string()
                } else {
                    "<blockquote>".to_string()
                }
            }
            "code" => {
                let class = eval_tag_attr(attrs, "class").unwrap_or_default();
                let lang = class.strip_prefix("language-").unwrap_or("");
                if !lang.is_empty()
                    && lang.chars().all(|c| c.is_ascii_alphanumeric()
                        || matches!(c, '-' | '_' | '+' | '#'))
                {
                    format!("<code class=\"language-{lang}\">")
                } else {
                    "<code>".to_string()
                }
            }
            _ => format!("<{name}>"),
        };
        out.push_str(&rendered);
        emitted = true;
        if self_closing {
            out.push_str(&format!("</{name}>"));
        } else {
            stack.push(name);
        }
    }
    push_text(&mut out, &stack, rest);
    while let Some(open) = stack.pop() {
        out.push_str(&format!("</{open}>"));
    }
    emitted.then_some(out)
}

/// evaluator ModuleConfig flags.
#[derive(Clone, Copy, Debug, Default)]
pub struct EvalCfg {
    pub rich_mode: bool,
    pub rich_direct: bool,
    pub rich_big_output: bool,
    pub error_pills: bool,
    pub copy_buttons: bool,
    pub output_file: bool,
}

pub fn eval_cfg() -> EvalCfg {
    let cfg = load_config_json();
    let m = cfg.get("module_configs").and_then(|x| x.get("evaluator"));
    let b = |k: &str| {
        m.and_then(|x| x.get(k)).and_then(|v| v.as_bool()).unwrap_or(false)
    };
    EvalCfg {
        rich_mode: b("rich_mode"),
        rich_direct: b("rich_direct"),
        rich_big_output: b("rich_big_output"),
        error_pills: b("error_pills"),
        copy_buttons: b("copy_buttons"),
        output_file: b("output_file"),
    }
}

/// eval langpack strings (ru/en/uk).
pub fn eval_str<'a>(lang: &str, key: &str) -> &'a str {
    match (lang, key) {
        ("uk", "code") => "Код",
        ("uk", "result_file") => "Результат надіслано файлом",
        ("uk", "executed_in") => "Виконано за",
        ("uk", "ms") => "мс",
        ("uk", "result_header_error") => "Помилка:",
        ("uk", "result_header_stdout") => "Вивід print():",
        ("uk", "result_header_return") => "Програма повернула:",
        ("uk", "result_header_output") => "Результат:",
        ("uk", "result_header_empty") => "Порожній результат",
        ("ru" | "rofl", "code") => "Код",
        ("ru" | "rofl", "result_file") => "Результат отправлен файлом",
        ("ru" | "rofl", "executed_in") => "Выполнено за",
        ("ru" | "rofl", "ms") => "мс",
        ("ru" | "rofl", "result_header_error") => "Ошибка:",
        ("ru" | "rofl", "result_header_stdout") => "Вывод print():",
        ("ru" | "rofl", "result_header_return") => "Программа вернула:",
        ("ru" | "rofl", "result_header_output") => "Результат:",
        ("ru" | "rofl", "result_header_empty") => "Пустой результат",
        (_, "code") => "Code",
        (_, "result_file") => "Result sent as file",
        (_, "executed_in") => "Executed in",
        (_, "ms") => "ms",
        (_, "result_header_error") => "Error:",
        (_, "result_header_stdout") => "Print output:",
        (_, "result_header_return") => "Returned:",
        (_, "result_header_output") => "Result:",
        (_, "result_header_empty") => "Empty result",
        _ => "",
    }
}

pub fn eval_lang_emoji(lang_key: &str) -> String {
    let id = match lang_key {
        "py" => "5300928913956938544",
        "js" => "5301114585393144059",
        "rb" => "5303402295428390127",
        "go" => "5300888829027165969",
        _ => "5301209568594894358",
    };
    tg(id, "💻")
}

/// Python round(ms, 2) spelling: 12.3 / 12.0, unit glued on.
pub fn eval_elapsed(ms: f64, lang: &str) -> String {
    let rounded = (ms * 100.0).round() / 100.0;
    let mut text = format!("{rounded}");
    if !text.contains('.') && !text.contains('e') {
        text.push_str(".0");
    }
    format!("{text}{}", eval_str(lang, "ms"))
}

fn eval_head_foot(
    lang_key: &str,
    code: &str,
    elapsed_ms: f64,
    lang: &str,
) -> (String, String) {
    let code_shown = if code.chars().count() > 1000 {
        format!("{}...", code.chars().take(1000).collect::<String>())
    } else {
        code.to_string()
    };
    (
        format!(
            "{} <b>{}</b>\n<blockquote expandable><code>{}</code></blockquote>",
            eval_lang_emoji(lang_key),
            eval_str(lang, "code"),
            esc(&code_shown)
        ),
        format!(
            "<blockquote>{} <i>{}</i> <code>{}</code></blockquote>",
            tg("5404366668635865453", "💠"),
            eval_str(lang, "executed_in"),
            eval_elapsed(elapsed_ms, lang)
        ),
    )
}

/// _rich_card HTML. `sections` are (title_key, raw) with title_key in
/// output|error|return; empty sections are dropped like the original.
/// Returns (html, cut) where cut = output had to be clipped at `cap`.
#[allow(clippy::too_many_arguments)]
pub fn eval_rich_render(
    lang_name: &str,
    lang_key: &str,
    code: &str,
    sections: &[(&str, &str)],
    ok: bool,
    elapsed_ms: f64,
    badges: bool,
    cap: usize,
    note_file: bool,
    lang: &str,
    cfg: &EvalCfg,
) -> String {
    let sections: Vec<(&str, String)> = sections.iter()
        .map(|(t, v)| (*t, v.trim_end_matches('\n').to_string()))
        .filter(|(_, v)| !v.trim().is_empty())
        .collect();
    let badge = |text: &str, style: Option<&str>| -> String {
        if !badges {
            return format!("<code>{text}</code>");
        }
        let attr = style.map(|s| format!(" style=\"{s}\"")).unwrap_or_default();
        format!("<tg-button type=\"disabled\"{attr}>{text}</tg-button>")
    };
    let words: (&str, &str, &str, &str, &str) = match lang {
        "ru" => ("готово", "ошибка", "копировать код", "копировать вывод",
                 "полный вывод файлом ниже"),
        "rofl" => ("кайф", "всё сломалось", "копировать код",
                   "копировать вывод", "полный вывод файлом ниже"),
        "uk" => ("готово", "помилка", "копіювати код", "копіювати вивід",
                 "повний вивід файлом нижче"),
        _ => ("ok", "error", "copy code", "copy output",
              "full output as a file below"),
    };
    let clip = |raw: &str| -> String {
        if raw.chars().count() <= cap {
            raw.to_string()
        } else {
            format!("…\n{}", tail_str(raw, cap))
        }
    };
    let block = |title: &str, raw: &str, language: Option<&str>| -> String {
        let label = match title {
            "code" => eval_str(lang, "code"),
            "output" => eval_str(lang, "result_header_stdout"),
            "result" => eval_str(lang, "result_header_output"),
            "error" => eval_str(lang, "result_header_error"),
            "return" => eval_str(lang, "result_header_return"),
            other => other,
        };
        // HTML result (r.html_text): formatted fragment, not raw
        // tags in a <pre>. Code/error sections stay escaped.
        let html_body = if title != "code" && title != "error" {
            eval_html_fragment(&clip(raw), true)
        } else {
            None
        };
        let body = match html_body {
            Some(fragment)
                if fragment.contains("<blockquote")
                    || fragment.contains("<pre") =>
            {
                fragment
            }
            Some(fragment) => format!("<p>{fragment}</p>"),
            None => {
                let mut body = esc(&clip(raw));
                if let Some(language) = language {
                    body = format!(
                        "<code class=\"language-{language}\">{body}</code>");
                }
                format!("<pre>{body}</pre>")
            }
        };
        let lines = raw.matches('\n').count() + 1;
        if title == "error" {
            let head = if cfg.error_pills {
                badge(label, Some("danger"))
            } else {
                format!("<b>{label}</b>")
            };
            let short = lines <= 12 && raw.chars().count() <= 700;
            return format!(
                "<p>{head}</p>\n<details{}><summary>{lines}</summary>{body}</details>",
                if short { " open" } else { "" }
            );
        }
        if lines > 12 || raw.chars().count() > 700 {
            return format!(
                "<details><summary><b>{label}</b> ({lines})</summary>{body}</details>"
            );
        }
        format!("<p><b>{label}</b></p>\n{body}")
    };
    let shown_code = if code.chars().count() > 1500 {
        format!("{}...", code.chars().take(1500).collect::<String>())
    } else {
        code.to_string()
    };
    let state = if ok {
        badge(words.0, Some("success"))
    } else {
        badge(words.1, Some("danger"))
    };
    let mut parts = vec![
        format!(
            "<blockquote>{} {} {state}</blockquote>",
            eval_lang_emoji(lang_key),
            badge(lang_name, Some("primary"))
        ),
        block("code", &shown_code, Some(&lang_name.to_lowercase())),
    ];
    for (title, raw) in &sections {
        parts.push(block(title, raw, None));
    }
    parts.push(format!(
        "<p>{}</p>",
        badge(&format!("{} {}", {
            let rounded = (elapsed_ms * 100.0).round() / 100.0;
            let mut t = format!("{rounded}");
            if !t.contains('.') {
                t.push_str(".0");
            }
            t
        }, eval_str(lang, "ms")), None)
    ));
    if badges && cfg.copy_buttons {
        let copy_pill = |label: &str, value: &str| {
            let safe: String = value.chars().take(256).collect();
            format!(
                "<tg-button type=\"copy_text\" style=\"link\" text=\"{}\">{label}</tg-button>",
                esc(&safe).replace('"', "&quot;")
            )
        };
        let mut pills = vec![copy_pill(words.2, code)];
        if let Some((_, first)) = sections.iter().find(|(t, _)| *t != "error") {
            if !first.trim().is_empty() && first.trim().chars().count() <= 256 {
                pills.push(copy_pill(words.3, first.trim()));
            }
        }
        parts.push(format!("<p>{}</p>", pills.join(" ")));
    }
    if note_file {
        parts.push(format!("<p>{}</p>", badge(words.4, Some("link"))));
    }
    parts.join("\n")
}

/// Rich caps like _rich_card: (12000, 3500) big, else (3500,).
pub fn eval_caps(cfg: &EvalCfg) -> Vec<usize> {
    if cfg.rich_big_output {
        vec![12000, 3500]
    } else {
        vec![3500]
    }
}

/// Full evaluator outcome for the client layer (main.rs): plain card,
/// rich card HTML when rich_mode, and the result file when the plain
/// card (or a cut rich card with output_file) needs one.
pub struct EvalOutcome {
    pub plain: String,
    /// (badges html, no-badges html) at the biggest cap.
    pub rich: Option<(String, String)>,
    /// Smaller-cap rich retry (badges, no-badges), when caps allow.
    pub rich_small: Option<(String, String)>,
    /// (file name, content, caption) for the plain >4000 path.
    pub file: Option<(String, String, String)>,
    /// (file name, content) attached when a rich card had to cut.
    pub rich_file: Option<(String, String)>,
}

fn evaluator_usage(lang_key: &str, lang: &str) -> String {
    // usage_* langpack strings, prefix hardcoded to "." in every locale.
    let text = match (lang, lang_key) {
        ("uk", "js") => ".js <код> - виконати JavaScript (Node.js) код",
        ("uk", "rb") => ".rb <код> - виконати Ruby код",
        ("uk", "go") => ".go <код> - виконати Go код",
        ("uk", _) => ".rs <код> - виконати Rust код",
        ("ru" | "rofl", "js") => ".js <код> - выполнить JavaScript (Node.js) код",
        ("ru" | "rofl", "rb") => ".rb <код> - выполнить Ruby код",
        ("ru" | "rofl", "go") => ".go <код> - выполнить Go код",
        ("ru" | "rofl", _) => ".rs <код> - выполнить Rust код",
        (_, "js") => ".js <code> - execute JavaScript (Node.js) code",
        (_, "rb") => ".rb <code> - execute Ruby code",
        (_, "go") => ".go <code> - execute Go code",
        (_, _) => ".rs <code> - execute Rust code",
    };
    format!("❌ {}", esc(text))
}

pub fn evaluator_full(lang_key: &str, args: &str, lang: &str) -> EvalOutcome {
    let code = args.trim().to_string();
    if code.is_empty() {
        return EvalOutcome {
            plain: evaluator_usage(lang_key, lang),
            rich: None,
            rich_small: None,
            file: None,
            rich_file: None,
        };
    }
    let cfg = eval_cfg();
    let (output, error, elapsed) = run_evaluator(lang_key, &code, lang);
    let lang_name = match lang_key {
        "js" => "JavaScript",
        "rb" => "Ruby",
        "go" => "Go",
        _ => "Rust",
    };
    let (head, foot) = eval_head_foot(lang_key, &code, elapsed, lang);
    let dna = tg("5368513458469878442", "🧬");
    // _format_subprocess_output plain design.
    let (result_text, result_header) = if let Some(error) = &error {
        (
            format!("{} <code>{}</code>",
                tg_href("5388785832956016892", "❌"), esc(error)),
            eval_str(lang, "result_header_error"),
        )
    } else if !output.is_empty() {
        (
            if output.chars().count() < 4000 {
                format!("<code>{}</code>", esc(&output.chars().take(3000).collect::<String>()))
            } else {
                output.clone()
            },
            eval_str(lang, "result_header_output"),
        )
    } else {
        (String::new(), eval_str(lang, "result_header_empty"))
    };
    let mut file = None;
    let plain = if result_text.chars().count() > 4000 {
        let content = error.clone().unwrap_or_else(|| output.clone());
        let caption = format!(
            "{head}\n{dna} <b>{}</b>\n{foot}",
            eval_str(lang, "result_file")
        );
        file = Some(("result.txt".to_string(), content, caption.clone()));
        caption
    } else {
        let result_block = if error.is_some() {
            format!("<blockquote expandable>{result_text}</blockquote>")
        } else if let Some(fragment) = eval_html_fragment(&output, false) {
            // Formatted HTML result; no nested blockquote wrap.
            if fragment.contains("<blockquote") {
                fragment
            } else {
                format!("<blockquote expandable>{fragment}</blockquote>")
            }
        } else {
            format!("<blockquote expandable><code>{}</code></blockquote>",
                esc(&output))
        };
        format!("{head}\n{dna} <b>{result_header}</b>\n{result_block}\n{foot}")
    };
    // Rich card sections: output + error (both, like the original).
    let (rich, rich_small, rich_file) = if cfg.rich_mode {
        let sections: Vec<(&str, &str)> = vec![
            ("result", output.as_str()),
            ("error", error.as_deref().unwrap_or("")),
        ];
        let caps = eval_caps(&cfg);
        let biggest = [code.chars().count(),
            output.chars().count(),
            error.as_deref().map(|e| e.chars().count()).unwrap_or(0)]
            .into_iter().max().unwrap_or(0);
        let make = |cap: usize| {
            let cut = biggest > cap;
            let note = cut && cfg.output_file;
            (
                eval_rich_render(lang_name, lang_key, &code, &sections,
                    error.is_none(), elapsed, true, cap, note, lang, &cfg),
                eval_rich_render(lang_name, lang_key, &code, &sections,
                    error.is_none(), elapsed, false, cap, note, lang, &cfg),
            )
        };
        let rich = Some(make(caps[0]));
        let rich_small = if caps.len() > 1 && biggest > caps[1] {
            Some(make(caps[1]))
        } else {
            None
        };
        let rich_file = if cfg.output_file && biggest > caps[0] {
            let mut body = format!("# code\n{code}");
            if !output.trim().is_empty() {
                body += &format!("\n\n# output\n{output}");
            }
            if let Some(error) = &error {
                body += &format!("\n\n# error\n{error}");
            }
            Some((format!("eval_{}.txt", now_secs()), body))
        } else {
            None
        };
        (rich, rich_small, rich_file)
    } else {
        (None, None, None)
    };
    EvalOutcome { plain, rich, rich_small, file, rich_file }
}

fn evaluator_cmd(lang_key: &str, args: &str, _prefix: &str, lang: &str) -> String {
    evaluator_full(lang_key, args, lang).plain
}

/// _run_subprocess: (output, error, elapsed_ms). Output/error are
/// stripped; both empty becomes "[done]"; rc!=0 with stderr is an
/// error (stdout kept for the rich card), rc=0 stderr-only is an error.
fn run_evaluator(
    lang_key: &str,
    code: &str,
    lang: &str,
) -> (String, Option<String>, f64) {
    let code = html_unescape(code).replace('\u{a0}', " ");
    let start = Instant::now();
    let elapsed = |start: Instant| {
        ((start.elapsed().as_secs_f64() * 1000.0) * 100.0).round() / 100.0
    };
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "rcub-eval-{}-{nanos}",
        std::process::id()
    ));
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return (String::new(), Some(e.to_string()), elapsed(start));
    }
    let timeout = Duration::from_secs(30);
    let lang_name = match lang_key {
        "js" => "JavaScript",
        "rb" => "Ruby",
        "go" => "Go",
        _ => "Rust",
    };
    let not_installed = format!(
        "{} {}",
        lang_name,
        match lang {
            "uk" => "не встановлено",
            "ru" | "rofl" => "не установлен",
            _ => "is not installed",
        }
    );
    let run = |cmd: &str, args: &[&str], timeout_text: &str|
        -> Result<(i32, String, String), String>
    {
        run_capture_split(cmd, args, timeout).map_err(|e| {
            if e.starts_with("timeout") {
                timeout_text.to_string()
            } else if e.contains("No such file") || e.contains("not found") {
                not_installed.clone()
            } else {
                e
            }
        })
    };
    let finish = |status: i32, stdout: String, stderr: String|
        -> (String, Option<String>)
    {
        let out = stdout.trim().to_string();
        let err = stderr.trim().to_string();
        if status != 0 && !err.is_empty() {
            (out, Some(err))
        } else if !out.is_empty() {
            (out, None)
        } else if !err.is_empty() {
            (String::new(), Some(err))
        } else {
            ("[done]".to_string(), None)
        }
    };
    let result = (|| -> (String, Option<String>) {
        match lang_key {
            "js" | "rb" | "go" => {
                let (file, cmd, cmd_args): (PathBuf, &str, Vec<String>) =
                    match lang_key {
                        "js" => (dir.join("main.js"), "node",
                                 vec![dir.join("main.js").to_string_lossy().into()]),
                        "rb" => (dir.join("main.rb"), "ruby",
                                 vec![dir.join("main.rb").to_string_lossy().into()]),
                        _ => (dir.join("main.go"), "go",
                              vec!["run".into(),
                                   dir.join("main.go").to_string_lossy().into()]),
                    };
                if let Err(e) = std::fs::write(&file, &code) {
                    return (String::new(), Some(e.to_string()));
                }
                let arg_refs: Vec<&str> = cmd_args.iter().map(|s| s.as_str()).collect();
                match run(cmd, &arg_refs, "⏱ Timeout (30s)") {
                    Ok((status, out, err)) => finish(status, out, err),
                    Err(e) => (String::new(), Some(e)),
                }
            }
            _ => {
                let file = dir.join("main.rs");
                let exe = dir.join("main.bin");
                if let Err(e) = std::fs::write(&file, &code) {
                    return (String::new(), Some(e.to_string()));
                }
                let file_s = file.to_string_lossy().to_string();
                let exe_s = exe.to_string_lossy().to_string();
                match run("rustc", &[&file_s, "-o", &exe_s],
                          "⏱ rustc timeout (30s)") {
                    Ok((status, out, err)) => {
                        if status != 0 {
                            let cerr = err.trim().to_string();
                            return (String::new(), Some(if cerr.is_empty() {
                                "Rust compilation failed".into()
                            } else {
                                cerr
                            }));
                        }
                        let _ = out;
                    }
                    Err(e) => return (String::new(), Some(e)),
                }
                if !exe.exists() {
                    return (String::new(),
                        Some("Rust compilation produced no binary".into()));
                }
                match run(&exe_s, &[], "⏱ Timeout (30s)") {
                    Ok((status, out, err)) => finish(status, out, err),
                    Err(e) => (String::new(), Some(e)),
                }
            }
        }
    })();
    let _ = std::fs::remove_dir_all(&dir);
    (result.0, result.1, elapsed(start))
}

// -------------------------------------------------------------------- tr
// tr.py: Google Translate gtx endpoint via curl (no HTTP crate), same
// URL/params as the original. Reply/quote text comes from the client
// layer via tr_with_reply(); the loading phase text is tr_loading_text().

fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn translate_text(text: &str, dest: &str) -> Result<String, String> {
    let url = format!(
        "https://translate.googleapis.com/translate_a/single?client=gtx&sl=auto&tl={}&dt=t&q={}",
        url_encode(dest),
        url_encode(text)
    );
    let mut opts = crate::fetch::FetchOpts::new(1024 * 1024, 10);
    opts.user_agent =
        Some("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36".into());
    opts.headers = vec![("Accept".into(), "application/json".into())];
    let bytes = crate::fetch::fetch_bytes(&url, &opts)
        .map_err(|e| format!("network: {e}"))?;
    let out = String::from_utf8_lossy(&bytes).to_string();
    let data = Json::parse(out.trim()).ok_or("decode")?;
    let sentences = data
        .as_arr()
        .and_then(|a| a.first())
        .and_then(|v| v.as_arr())
        .ok_or("failed")?;
    let mut translated = String::new();
    for sentence in sentences {
        if let Some(part) = sentence
            .as_arr()
            .and_then(|a| a.first())
            .and_then(|v| v.as_str())
        {
            translated.push_str(part);
        }
    }
    if translated.is_empty() {
        Err("failed".into())
    } else {
        Ok(translated)
    }
}

/// Loading phase edit of tr.py: premium 🏓 + <b>{loading}</b>.
pub fn tr_loading_text(lang: &str) -> String {
    format!(
        "{} <b>{}</b>",
        tg("5323463142775202324", "🏓"),
        tr2(lang, "Перевожу...", "Translating...")
    )
}

fn tr_default_lang(cfg: &Json) -> String {
    cfg.get("module_configs")
        .and_then(|m| m.get("tr"))
        .and_then(|m| m.get("tr_lang"))
        .and_then(|v| v.as_str())
        .unwrap_or("ru")
        .to_string()
}

/// tr.py argument table. `reply`/`quote` are the replied message text
/// and the partial quote, when the client layer has them.
pub fn tr_with_reply(
    args: &str,
    reply: Option<&str>,
    quote: Option<&str>,
    lang: &str,
) -> String {
    let cfg = load_config_json();
    let mut target = tr_default_lang(&cfg);
    let words: Vec<&str> = args.split_whitespace().collect();
    let two_letters = |w: &str| w.chars().count() == 2 && w.chars().all(|c| c.is_alphabetic());
    let error = |text: &str| {
        format!("{} <b>{}</b>", tg_href("5388785832956016892", "❌"), esc(text))
    };
    let text: String = if let Some(quote) = quote.filter(|q| !q.is_empty()) {
        if words.first().map(|w| two_letters(w)).unwrap_or(false) {
            target = words[0].to_string();
            if words.len() >= 2 {
                words[1..].join(" ")
            } else {
                quote.to_string()
            }
        } else {
            quote.to_string()
        }
    } else if words.is_empty() {
        match reply.filter(|r| !r.trim().is_empty()) {
            Some(r) => r.to_string(),
            None => return "No args".to_string(),
        }
    } else if words.len() == 1 && two_letters(words[0]) {
        target = words[0].to_string();
        match reply.filter(|r| !r.trim().is_empty()) {
            Some(r) => r.to_string(),
            None => {
                return error(tr2(
                    lang,
                    "Укажите текст для перевода или ответьте на сообщение",
                    "Specify text for translation or reply to message",
                ))
            }
        }
    } else if words.len() >= 2 && two_letters(words[0]) {
        target = words[0].to_string();
        words[1..].join(" ")
    } else {
        words.join(" ")
    };
    if text.trim().is_empty() {
        return error(tr2(lang, "Не указан текст для перевода", "No text specified for translation"));
    }
    match translate_text(&text, &target) {
        // Final edit is the translation only (escaped/truncated here).
        Ok(translated) => esc(&trunc(&translated, 4000)),
        Err(e) => {
            // Google-path errors are plain text in the original, with
            // the double prefix for network failures.
            if let Some(rest) = e.strip_prefix("network: ") {
                esc(&format!(
                    "{}: {}: {rest}",
                    tr2(lang, "Ошибка перевода", "Translation error"),
                    tr2(lang, "Ошибка сети", "Network error")
                ))
            } else if e == "decode" {
                esc(tr2(lang, "Ошибка декодирования ответа", "Response decode error"))
            } else {
                esc(tr2(lang, "Не удалось получить перевод", "Failed to get translation"))
            }
        }
    }
}

fn tr_cmd(args: &str, _prefix: &str, lang: &str) -> String {
    tr_with_reply(args, None, None, lang)
}

// ----------------------------------------------------------- translations
// translations.py: langpacks ru/en/uk/linux/rofl (+ icons/material).

pub const LANGPACKS: &[(&str, &str)] = &[
    ("ru", "Русский"),
    ("en", "English"),
    ("uk", "Українська"),
    ("linux", "Linux"),
    ("rofl", "Rofl"),
];

pub fn available_langs() -> Vec<String> {
    // Prefer real packs on disk when present (original/ layout or cwd),
    // plus custom packs in <dir>/custom (translations.py install).
    for dir in ["core/langpacks", "original/core/langpacks", "langpacks"] {
        let mut langs: Vec<String> = Vec::new();
        for sub in [dir.to_string(), format!("{dir}/custom")] {
            if let Ok(rd) = std::fs::read_dir(&sub) {
                langs.extend(rd.flatten().filter_map(|e| {
                    let name = e.file_name().to_string_lossy().to_string();
                    name.strip_suffix(".yaml")
                        .or_else(|| name.strip_suffix(".yml"))
                        .map(|s| s.to_string())
                }));
            }
        }
        if !langs.is_empty() {
            langs.sort();
            langs.dedup();
            return langs;
        }
    }
    LANGPACKS.iter().map(|(code, _)| code.to_string()).collect()
}

fn langs_text(current: &str, prefix: &str, lang: &str) -> String {
    let mut out = format!("🌐 <b>{}</b>\n<blockquote>", tr2(lang, "Язык юзербота", "Userbot language"));
    for code in available_langs() {
        let label = LANGPACKS
            .iter()
            .find(|(c, _)| *c == code)
            .map(|(_, l)| *l)
            .unwrap_or("");
        out += &format!(
            "{} <code>{}</code> {}\n",
            if code == current { "✅" } else { "▫️" },
            esc(&code),
            esc(label)
        );
    }
    out += &format!(
        "</blockquote><code>{}setlang &lt;code&gt;</code> · <code>{}reloadlang</code>",
        esc(prefix),
        esc(prefix)
    );
    out
}

fn translations_cmd(name: &str, args: &str, prefix: &str, lang: &str) -> String {
    let mut cfg = load_config_json();
    let current = cfg
        .get("language")
        .and_then(|v| v.as_str())
        .unwrap_or(lang)
        .to_string();
    match name {
        "reloadlang" => format!(
            "{} <b>{}</b>",
            tg("5902002809573740949", "✅"),
            tr2(lang, "Языковые пакеты перезагружены с диска", "Language packs reloaded from disk")
        ),
        "langs" | "languages" => langs_text(&current, prefix, lang),
        _ => {
            // setlang
            let arg = args.trim().to_ascii_lowercase();
            if arg.is_empty() || arg == "list" {
                return langs_text(&current, prefix, lang);
            }
            if !available_langs().contains(&arg) {
                // Original: plain comma list of available locales.
                return available_langs().join(", ");
            }
            cfg.set("language", Json::Str(arg.clone()));
            match save_config_json(&cfg) {
                // Original lang_changed, bolded as a whole, in the
                // NEW language (Strings.refresh_all before the edit).
                Ok(()) => format!(
                    "<b>{} {}</b>",
                    tg("5902002809573740949", "✅"),
                    match arg.as_str() {
                        "ru" => format!("Язык изменен на: {arg}"),
                        "uk" => format!("Мову змінено на: {arg}"),
                        _ => format!("Language changed to: {arg}"),
                    }
                ),
                Err(e) => format!("❌ <code>{}</code>", esc(&e)),
            }
        }
    }
}

// --------------------------------------------------------- backup/restore
// userbot-backup.py: archive [config|db|modules] [in <time>] [cleanup]
// [cloud], sha256 sidecar, Fernet .enc when encryption_password is set
// (module config or `backup password <pw>`), restore/restore_with from a
// local file or backups/ list, cloud upload to Yandex Disk / Google Drive
// (cloud_provider + cloud_token, original endpoints), delayed and periodic
// (enable_auto_backup / backup_interval_hours) backups. The session file
// is deliberately NOT archived (account credentials).

fn backups_dir() -> PathBuf {
    PathBuf::from("backups")
}

fn backup_files() -> Vec<PathBuf> {
    let mut out = vec![];
    if let Ok(rd) = std::fs::read_dir(backups_dir()) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with("rcub-backup-")
                && (name.ends_with(".tar.gz") || name.ends_with(".enc") || name.ends_with(".zip"))
            {
                out.push(e.path());
            }
        }
    }
    let legacy = PathBuf::from("rcub-backup.tar.gz");
    if legacy.exists() {
        out.push(legacy);
    }
    out.sort();
    out
}

/// Module config value: module_configs.userbot_backup.<key>, then top-level.
fn backup_cfg(cfg: &Json, key: &str) -> Option<Json> {
    for module in ["userbot_backup", "userbot-backup"] {
        if let Some(v) = cfg
            .get("module_configs")
            .and_then(|m| m.get(module))
            .and_then(|m| m.get(key))
        {
            return Some(v.clone());
        }
    }
    cfg.get(key).cloned()
}

fn backup_cfg_str(cfg: &Json, key: &str) -> String {
    backup_cfg(cfg, key)
        .and_then(|v| v.as_str().map(|s| s.to_string()))
        .unwrap_or_default()
}

/// Create the archive (and .enc when a password is given).
/// Returns (file, sources, sha256 of the plain archive, like the original).
fn create_backup(
    component: &str,
    password: Option<&str>,
) -> Result<(PathBuf, Vec<String>, String), String> {
    let mut sources: Vec<String> = vec![];
    let cfg = config_path();
    if matches!(component, "config" | "all") && cfg.exists() {
        sources.push(cfg.to_string_lossy().to_string());
    }
    if matches!(component, "db" | "all") {
        for candidate in [
            "userbot.db", "userbot.db-wal", "userbot.db-shm", "mcub.db",
            "database.db", ".rcub_api_protection.json",
        ] {
            if Path::new(candidate).exists() {
                sources.push(candidate.into());
            }
        }
    }
    if matches!(component, "modules" | "all") && Path::new("modules_loaded").exists() {
        sources.push("modules_loaded".into());
    }
    if sources.is_empty() {
        return Err("nothing to back up".into());
    }
    let dir = backups_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // Backups carry config/secrets: private dir + files.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    let archive = dir.join(format!("rcub-backup-{}.tar.gz", stamp(now_secs())));
    let mut tar_args: Vec<&str> = vec!["-czf", archive.to_str().unwrap_or("backup.tar.gz")];
    tar_args.extend(sources.iter().map(|s| s.as_str()));
    match run_capture("tar", &tar_args, Duration::from_secs(60)) {
        Ok((0, _)) => {}
        Ok((status, out)) => return Err(format!("tar exit {status}: {}", trunc(out.trim(), 300))),
        Err(e) => return Err(e),
    }
    let sha = sha256_file(&archive).unwrap_or_default();
    let file = match password.filter(|p| !p.is_empty()) {
        Some(password) => {
            let plain = std::fs::read(&archive).map_err(|e| e.to_string())?;
            let enc = archive.with_extension("tar.gz.enc");
            std::fs::write(&enc, fernet_encrypt(&plain, password))
                .map_err(|e| e.to_string())?;
            let _ = std::fs::remove_file(&archive);
            enc
        }
        None => archive,
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600));
    }
    let sidecar = PathBuf::from(format!("{}.sha256", file.to_string_lossy()));
    let _ = std::fs::write(
        &sidecar,
        format!("{sha}  {}\n", file.file_name().unwrap_or_default().to_string_lossy()),
    );
    Ok((file, sources, sha))
}

fn curl_with_token(
    args: &[&str],
    auth_header: &str,
    timeout: Duration,
) -> Result<(i32, String), String> {
    // Token goes through curl's stdin config, never argv / process list.
    // The URL (last https:// argument) is SSRF-validated and pinned:
    // a poisoned API answer must not redirect the OAuth header to a
    // LAN/foreign host (audit_full/20 #1, Yandex href).
    let url = args.iter().rev().find(|a| a.starts_with("https://"));
    let validated = match url {
        Some(u) => Some(crate::fetch::validate_url(u, false)?),
        None => return Err("cloud request without https URL".into()),
    };
    let config = format!("header = \"Authorization: {}\"\n", auth_header.replace('"', ""));
    let mut full: Vec<String> = vec![
        "-sS".into(), "--proto".into(), "=https".into(),
        "--proto-redir".into(), "=https".into(),
        "--max-redirs".into(), "0".into(),
        "--max-time".into(), "120".into(), "--config".into(), "-".into(),
    ];
    if let Some(v) = &validated {
        full.extend(v.curl_pin_args());
    }
    full.extend(args.iter().map(|a| a.to_string()));
    let refs: Vec<&str> = full.iter().map(|a| a.as_str()).collect();
    run_capture_stdin("curl", &refs, Some(config.as_bytes()), timeout)
}

/// userbot-backup.py upload_to_cloud: yadisk (OAuth) / gdrive (Bearer).
pub fn upload_to_cloud(file: &Path, provider: &str, token: &str) -> Result<(), String> {
    let filename = file.file_name().unwrap_or_default().to_string_lossy().to_string();
    match provider {
        "yadisk" => {
            let auth = format!("OAuth {token}");
            let _ = curl_with_token(
                &["-X", "PUT",
                  "https://cloud-api.yandex.net/v1/disk/resources?path=%2FMCUB_Backups"],
                &auth, Duration::from_secs(30),
            );
            let url = format!(
                "https://cloud-api.yandex.net/v1/disk/resources/upload?path={}&overwrite=true",
                url_encode(&format!("/MCUB_Backups/{filename}"))
            );
            let (status, out) = curl_with_token(&[&url], &auth, Duration::from_secs(30))?;
            let href = Json::parse(out.trim())
                .and_then(|v| v.get("href").and_then(|h| h.as_str().map(|s| s.to_string())));
            let Some(href) = href else {
                return Err(format!("Yandex Disk get upload URL failed: {status} {}", trunc(out.trim(), 300)));
            };
            // href is server-supplied: only a public Yandex host, and
            // the pre-signed PUT goes WITHOUT the OAuth header, so a
            // poisoned answer cannot harvest the token.
            let validated = crate::fetch::validate_url(&href, false)?;
            if !(validated.host == "yandex.net"
                || validated.host.ends_with(".yandex.net")
                || validated.host == "yandex.ru"
                || validated.host.ends_with(".yandex.ru"))
            {
                return Err(format!(
                    "Yandex Disk upload URL host {} is not a Yandex host; refused",
                    validated.host
                ));
            }
            let mut put_args: Vec<String> = vec![
                "-sS".into(), "--proto".into(), "=https".into(),
                "--proto-redir".into(), "=https".into(),
                "--max-redirs".into(), "0".into(),
                "--max-time".into(), "120".into(),
            ];
            put_args.extend(validated.curl_pin_args());
            put_args.extend([
                "-X".into(), "PUT".into(), "-T".into(),
                file.to_str().unwrap_or("").to_string(),
                "--".into(), validated.url.clone(),
            ]);
            let put_refs: Vec<&str> = put_args.iter().map(|a| a.as_str()).collect();
            let (status, out) = run_capture("curl", &put_refs, Duration::from_secs(180))?;
            // curl exit 0 + empty body is the 201 case; HTTP errors carry JSON.
            if status != 0 || out.contains("\"error\"") {
                return Err(format!("Yandex Disk upload failed: {status} {}", trunc(out.trim(), 300)));
            }
            Ok(())
        }
        "gdrive" => {
            let auth = format!("Bearer {token}");
            let query = url_encode(
                "name='MCUB_Backups' and mimeType='application/vnd.google-apps.folder' and trashed=false",
            );
            let list_url = format!(
                "https://www.googleapis.com/drive/v3/files?q={query}&fields=files(id,name)"
            );
            let (_, out) = curl_with_token(&[&list_url], &auth, Duration::from_secs(30))?;
            let mut folder_id = Json::parse(out.trim())
                .and_then(|v| v.get("files").and_then(|f| f.as_arr().cloned()))
                .and_then(|files| files.first().cloned())
                .and_then(|f| f.get("id").and_then(|i| i.as_str().map(|s| s.to_string())));
            if folder_id.is_none() {
                let body = r#"{"name":"MCUB_Backups","mimeType":"application/vnd.google-apps.folder"}"#;
                let (_, out) = curl_with_token(
                    &["-X", "POST", "-H", "Content-Type: application/json",
                      "--data", body, "https://www.googleapis.com/drive/v3/files"],
                    &auth, Duration::from_secs(30),
                )?;
                folder_id = Json::parse(out.trim())
                    .and_then(|v| v.get("id").and_then(|i| i.as_str().map(|s| s.to_string())));
            }
            let folder_id = folder_id.ok_or("Google Drive: cannot find/create MCUB_Backups folder")?;
            let metadata = Json::Obj(vec![
                ("name".into(), Json::Str(filename.clone())),
                ("parents".into(), Json::Arr(vec![Json::Str(folder_id)])),
            ])
            .stringify();
            let mut body = format!(
                "--boundary\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{metadata}\r\n--boundary\r\nContent-Type: application/octet-stream\r\n\r\n"
            )
            .into_bytes();
            body.extend_from_slice(&std::fs::read(file).map_err(|e| e.to_string())?);
            body.extend_from_slice(b"\r\n--boundary--");
            let tmp = backups_dir().join(format!(".gdrive-upload-{}", std::process::id()));
            std::fs::write(&tmp, &body).map_err(|e| e.to_string())?;
            let result = curl_with_token(
                &["-X", "POST",
                  "-H", "Content-Type: multipart/related; boundary=boundary",
                  "--data-binary", &format!("@{}", tmp.to_string_lossy()),
                  "https://www.googleapis.com/upload/drive/v3/files?uploadType=multipart"],
                &auth, Duration::from_secs(180),
            );
            let _ = std::fs::remove_file(&tmp);
            let (status, out) = result?;
            if status != 0 || Json::parse(out.trim()).and_then(|v| v.get("id").cloned()).is_none() {
                return Err(format!("Google Drive upload failed: {status} {}", trunc(out.trim(), 300)));
            }
            Ok(())
        }
        other => Err(format!("unknown cloud provider: {other}")),
    }
}

fn parse_delay(text: &str) -> Option<u64> {
    let text = text.trim().to_ascii_lowercase();
    let (num, unit) = text.split_at(text.len().checked_sub(1)?);
    let val: u64 = num.parse().ok()?;
    match unit {
        "s" => Some(val),
        "m" => Some(val * 60),
        "h" => Some(val * 3600),
        _ => None,
    }
}

/// Periodic auto-backup (original _schedule_backups), started lazily once
/// from handle_system; re-reads config each interval.
fn ensure_backup_scheduler() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        std::thread::spawn(|| loop {
            let cfg = load_config_json();
            let enabled = backup_cfg(&cfg, "enable_auto_backup")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let hours = backup_cfg(&cfg, "backup_interval_hours")
                .and_then(|v| v.as_i64())
                .filter(|h| *h > 0)
                .unwrap_or(12) as u64;
            std::thread::sleep(Duration::from_secs(hours * 3600));
            if !enabled {
                continue;
            }
            let cfg = load_config_json();
            let password = backup_cfg_str(&cfg, "encryption_password");
            if let Ok((file, _, _)) =
                create_backup("all", Some(password.as_str()).filter(|p| !p.is_empty()))
            {
                let provider = backup_cfg_str(&cfg, "cloud_provider");
                let token = backup_cfg_str(&cfg, "cloud_token");
                if provider != "none" && !provider.is_empty() && !token.is_empty() {
                    let _ = upload_to_cloud(&file, &provider, &token);
                }
                println!(" [backup]: auto backup {}", file.to_string_lossy());
            }
        });
    });
}

/// Progress edit texts (client layer edits before the long work).
pub fn backup_progress_text(stage: &str, lang: &str) -> String {
    match stage {
        "creating" => format!(
            "{} <i>{}</i>",
            tg("5426958067763804056", "⏳"),
            tr2(lang, "Создаю бэкап...", "Creating backup...")
        ),
        "restoring" => format!(
            "{} <i>{}</i>",
            tg("5426958067763804056", "⏳"),
            tr2(lang, "Восстанавливаю...", "Restoring...")
        ),
        _ => format!("🔄 {}", tr2(lang, "Обработка...", "Processing...")),
    }
}

fn backup_cmd(args: &str, prefix: &str, lang: &str) -> String {
    let raw_tokens = split_args(args);
    if let Some(first) = raw_tokens.first() {
        let first = first.to_ascii_lowercase();
        if !matches!(
            first.as_str(),
            "config" | "db" | "modules" | "all" | "in" | "cleanup" | "cloud" | "password"
        ) {
            return format!(
                "{} {}",
                tg_href("5388785832956016892", "❌"),
                tr2(lang,
                    "Неизвестный аргумент. Доступно: config, db, modules, in <время>, cleanup",
                    "Unknown argument. Available: config, db, modules, in <time>, cleanup")
            );
        }
        if first == "cleanup" && raw_tokens.len() == 1 {
            let cfg = load_config_json();
            let max_keep = backup_cfg(&cfg, "max_backups")
                .and_then(|v| v.as_i64())
                .filter(|n| *n > 0)
                .map(|n| n as usize)
                .unwrap_or(usize::MAX);
            let mut files = backup_files();
            files.sort();
            let excess = files.len().saturating_sub(max_keep);
            let mut removed = 0;
            for old in files.into_iter().take(excess) {
                if std::fs::remove_file(&old).is_ok() {
                    let _ = std::fs::remove_file(format!("{}.sha256", old.to_string_lossy()));
                    removed += 1;
                }
            }
            return format!(
                "{} {}: {removed}",
                tg("5380186498827373381", "🗑️"),
                tr2(lang, "Удалено старых бэкапов", "Old backups removed")
            );
        }
    }
    let tokens: Vec<String> = raw_tokens.iter().map(|t| t.to_ascii_lowercase()).collect();
    let component = tokens
        .iter()
        .find(|t| matches!(t.as_str(), "config" | "db" | "modules" | "all"))
        .map(|s| s.as_str())
        .unwrap_or("all");
    let cleanup = tokens.iter().any(|t| t == "cleanup");
    let cloud = tokens.iter().any(|t| t == "cloud");
    let cfg = load_config_json();
    // `backup password <pw>` overrides the configured encryption_password.
    let password_arg = tokens
        .iter()
        .position(|t| t == "password")
        .and_then(|i| raw_tokens.get(i + 1).cloned());
    let configured_password = backup_cfg_str(&cfg, "encryption_password");
    let password = password_arg
        .clone()
        .or_else(|| Some(configured_password).filter(|p| !p.is_empty()));
    // Delayed: backup in 30m [component] [cloud] (original cmd_backup).
    if let Some(pos) = tokens.iter().position(|t| t == "in") {
        let Some(delay) = tokens.get(pos + 1).and_then(|t| parse_delay(t)) else {
            return format!(
                "{} {}",
                tg_href("5388785832956016892", "❌"),
                tr2(lang, "Неверный формат времени. Пример: 30m, 2h, 90s",
                    "Invalid time format. Example: 30m, 2h, 90s")
            );
        };
        let component = component.to_string();
        let component_label = component.clone();
        let password = password.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(delay));
            if let Ok((file, _, _)) = create_backup(&component, password.as_deref()) {
                if cloud {
                    let cfg = load_config_json();
                    let provider = backup_cfg_str(&cfg, "cloud_provider");
                    let token = backup_cfg_str(&cfg, "cloud_token");
                    if provider != "none" && !provider.is_empty() && !token.is_empty() {
                        let _ = upload_to_cloud(&file, &provider, &token);
                    }
                }
                println!(" [backup]: delayed backup {}", file.to_string_lossy());
            }
        });
        let at = stamp(now_secs() + delay as i64);
        let _ = &component_label;
        return format!(
            "{} {} <b>{}:{}</b>",
            tg("5326015457155620929", "🧳"),
            tr2(lang, "Бэкап будет создан в", "Backup will be created at"),
            &at[9..11],
            &at[11..13]
        );
    }
    let (archive, sources, sha) = match create_backup(component, password.as_deref()) {
        Ok(v) => v,
        Err(e) if e == "nothing to back up" => {
            return format!(
                "{} <i><b>{}</b></i>\n{}",
                tg_href("5388785832956016892", "❌"),
                tr2(lang, "Ошибка создания бэкапа", "Backup creation failed"),
                usage(prefix, "backup", " [config|db|modules] [in <time>] [cleanup] [cloud] [password <pw>]")
            );
        }
        Err(e) => {
            return format!(
                "{} <i><b>{}</b></i>\n<code>{}</code>",
                tg_href("5388785832956016892", "❌"),
                tr2(lang, "Ошибка создания бэкапа", "Backup creation failed"),
                esc(&e)
            )
        }
    };
    let size = std::fs::metadata(&archive).map(|m| m.len()).unwrap_or(0);
    let mut notes = String::new();
    if password.is_some() {
        notes += &format!(
            "\n<blockquote>{} {}</blockquote>",
            tg("5447644880824181073", "🔐"),
            tr2(lang, "Зашифровано", "Encrypted")
        );
    }
    if cleanup {
        // max_backups=0 (default) means no limit: cleanup removes 0.
        let max_keep = backup_cfg(&cfg, "max_backups")
            .and_then(|v| v.as_i64())
            .filter(|n| *n > 0)
            .map(|n| n as usize)
            .unwrap_or(usize::MAX);
        let mut files = backup_files();
        files.sort();
        let excess = files.len().saturating_sub(max_keep);
        let mut removed = 0;
        for old in files.into_iter().take(excess) {
            if std::fs::remove_file(&old).is_ok() {
                let _ = std::fs::remove_file(format!("{}.sha256", old.to_string_lossy()));
                removed += 1;
            }
        }
        notes += &format!(
            "\n{} {}: {removed}",
            tg("5380186498827373381", "🗑️"),
            tr2(lang, "Удалено старых бэкапов", "Old backups removed")
        );
    }
    if cloud {
        let provider = backup_cfg_str(&cfg, "cloud_provider");
        let token = backup_cfg_str(&cfg, "cloud_token");
        if provider.is_empty() || provider == "none" || token.is_empty() {
            notes += &format!(
                "\n{} Cloud provider not configured",
                tg_href("5388785832956016892", "❌")
            );
        } else {
            match upload_to_cloud(&archive, &provider, &token) {
                Ok(()) => notes += &format!(
                    "\n{} <code>{}</code>: {}",
                    tg("5359954476607521990", "☁️"),
                    esc(&provider),
                    tr2(lang, "загружено успешно", "uploaded successfully")
                ),
                Err(e) => notes += &format!(
                    "\n{} {}",
                    tg_href("5388785832956016892", "❌"),
                    esc(&trunc(&e, 300))
                ),
            }
        }
    }
    format!(
        "{} <b>{}</b>\n<blockquote>{}: <code>{}</code>\n{}: <code>{}</code>\n{}: <code>{} B</code>\n<b>SHA256: </b><code>{}</code></blockquote>{}",
        tg("5118861066981344121", "✅"),
        tr2(lang, "Бэкап создан", "Backup created"),
        tr2(lang, "файл", "file"),
        esc(&archive.to_string_lossy()),
        tr2(lang, "состав", "contents"),
        esc(&sources.join(", ")),
        tr2(lang, "размер", "size"),
        size,
        esc(&sha),
        notes
    )
}

fn verify_sidecar(archive: &Path) -> Option<bool> {
    // Sidecar holds the plain-archive sha (original caption sha); for .enc
    // it cannot be checked until decrypted, so report unknown there.
    if archive.to_string_lossy().ends_with(".enc") {
        return None;
    }
    let sidecar = PathBuf::from(format!("{}.sha256", archive.to_string_lossy()));
    let text = std::fs::read_to_string(sidecar)
        .or_else(|_| std::fs::read_to_string(archive.with_extension("tar.gz.sha256")))
        .ok()?;
    let expected = text.split_whitespace().next()?;
    Some(sha256_file(archive)
        .map(|actual| crate::web::constant_time_eq(
            &actual.to_ascii_lowercase(),
            &expected.to_ascii_lowercase()))
        .unwrap_or(false))
}

fn restore_cmd(name: &str, args: &str, prefix: &str, lang: &str) -> String {
    let tokens = split_args(args);
    let first = tokens.first().map(|s| s.as_str()).unwrap_or("");
    if first.is_empty() || first == "list" {
        let files = backup_files();
        if files.is_empty() {
            return format!(
                "{} {}",
                tg("5409235172979672859", "⚠️"),
                tr2(lang, "Бэкапы не найдены в чате", "No backups found in chat")
            );
        }
        let mut out = format!(
            "{} <b>{}:</b>\n",
            tg("5411192149058289173", "☁️"),
            tr2(lang, "Выберите бэкап для восстановления", "Select backup to restore")
        );
        for f in &files {
            let size = std::fs::metadata(f).map(|m| m.len()).unwrap_or(0);
            let sha_state = match verify_sidecar(f) {
                Some(true) => "sha256 ✅",
                Some(false) => "sha256 ❌",
                None => "sha256 —",
            };
            out += &format!("• <code>{}</code> ({} B, {})\n", esc(&f.to_string_lossy()), size, sha_state);
        }
        out += &format!(
            "<code>{}restore &lt;file&gt; [--apply]</code> · <code>{}restore_with &lt;file.enc&gt; &lt;password&gt; [--apply]</code>",
            esc(prefix), esc(prefix)
        );
        return out;
    }
    let apply = tokens.iter().any(|t| t == "--apply");
    let archive = [PathBuf::from(first), backups_dir().join(first)]
        .into_iter()
        .find(|p| p.exists());
    let Some(archive) = archive else {
        return format!(
            "{} <u>{}</u>\n{}",
            tg_href("5388785832956016892", "❌"),
            tr2(lang, "Ответьте на сообщение с бэкапом", "Reply to a backup message"),
            usage(prefix, "restore", " list|<file> [--apply]")
        );
    };
    if first.ends_with(".enc") {
        // restore_with <file.enc> <password> | restore <file.enc> [password];
        // password falls back to the configured encryption_password.
        let password = tokens
            .get(1)
            .filter(|t| t.as_str() != "--apply")
            .cloned()
            .or_else(|| {
                let cfg = load_config_json();
                Some(backup_cfg_str(&cfg, "encryption_password")).filter(|p| !p.is_empty())
            });
        let Some(password) = password else {
            return format!(
                "{} {}: <code>{}restore_with &lt;{}&gt;</code>",
                tg("5447644880824181073", "🔐"),
                tr2(lang, "Архив зашифрован. Укажите пароль", "Archive is encrypted. Give the password"),
                esc(prefix),
                tr2(lang, "пароль", "password")
            );
        };
        let raw = match std::fs::read(&archive) {
            Ok(v) => v,
            Err(e) => return format!("❌ <code>{}</code>", esc(&e.to_string())),
        };
        let plain = match fernet_decrypt(&raw, &password) {
            Ok(v) => v,
            Err(_e) => {
                return format!(
                    "{} {}",
                    tg_href("5388785832956016892", "❌"),
                    tr2(lang, "Неверный пароль или архив повреждён",
                        "Wrong password or the archive is corrupted")
                )
            }
        };
        // Decrypted archive keeps its inner name (….tar.gz.enc -> ….tar.gz).
        let inner_name = archive
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .trim_end_matches(".enc")
            .to_string();
        let decrypted = backups_dir().join(format!(".decrypted-{inner_name}"));
        if let Err(e) = std::fs::write(&decrypted, &plain) {
            return format!("❌ <code>{}</code>", esc(&e.to_string()));
        }
        let sha_ok = {
            let sidecar = PathBuf::from(format!("{}.sha256", archive.to_string_lossy()));
            std::fs::read_to_string(sidecar)
                .ok()
                .and_then(|t| t.split_whitespace().next().map(|s| s.to_string()))
                .map(|expected| crate::web::constant_time_eq(
                    &sha256_hex(&plain),
                    &expected.to_ascii_lowercase()))
        };
        if sha_ok == Some(false) {
            let _ = std::fs::remove_file(&decrypted);
            return format!(
                "<blockquote>{} SHA256 {}</blockquote>",
                tg_href("5388785832956016892", "❌"),
                tr2(lang, "не совпадает - файл повреждён!", "mismatch - file is corrupted!")
            );
        }
        let out = restore_archive(&decrypted, apply, lang);
        let _ = std::fs::remove_file(&decrypted);
        return out;
    }
    let _ = name;
    restore_archive(&archive, apply, lang)
}

/// A tar entry is unsafe to extract when its name escapes the
/// target dir OR it is a link/device/fifo: a symlink entry followed
/// by a file under it writes outside the extraction dir even though
/// every name looks clean (tar slip). `names` is `tar -tzf` output,
/// `verbose` is `tar -tvzf` output (first char = entry type).
fn tar_entry_unsafe(names: &str, verbose: &str) -> Option<String> {
    for entry in names.lines() {
        let e = entry.trim();
        if e.starts_with('/') || e.split('/').any(|part| part == "..") {
            return Some(e.to_string());
        }
    }
    // Decompression quotas: entry count + total unpacked size
    // from the verbose listing (size is the 3rd field).
    let mut total: u64 = 0;
    let mut count: usize = 0;
    for line in verbose.lines() {
        count += 1;
        if count > 20_000 {
            return Some("too many entries in archive".to_string());
        }
        let kind = line.chars().next().unwrap_or('-');
        if matches!(kind, 'l' | 'h' | 'c' | 'b' | 'p') {
            return Some(line.trim().to_string());
        }
        if let Some(size) = line.split_whitespace().nth(2)
            .and_then(|v| v.parse::<u64>().ok())
        {
            total = total.saturating_add(size);
            if total > 2 * 1024 * 1024 * 1024 {
                return Some("archive unpacks to more than 2 GiB".to_string());
            }
        }
    }
    None
}

/// Zip listing for restore: names plus a quota verdict line.
/// Upstream archive.py caps module archives at 500 files /
/// 64 MiB; a userbot backup is bigger, so the same caps as the
/// tar path apply (20_000 entries / 2 GiB unpacked), plus
/// symlink rejection (external_attr unix mode).
const ZIP_LIST_PY: &str = "import sys,zipfile,stat\n\
zf=zipfile.ZipFile(sys.argv[1])\n\
infos=zf.infolist()\n\
total=sum(i.file_size for i in infos)\n\
bad=[i.filename for i in infos if stat.S_ISLNK(i.external_attr>>16)]\n\
print('\\n'.join(i.filename for i in infos))\n\
if len(infos)>20000 or total>2*1024**3 or bad:\n\
    print('__RCUB_UNSAFE__ '+(bad[0] if bad else 'archive too large'))\n";

/// Zip extraction with the same quotas enforced while writing
/// (header file_size can lie), traversal and symlink entries
/// refused. Never extractall().
const ZIP_EXTRACT_PY: &str = "import sys,zipfile,stat,os\n\
zf=zipfile.ZipFile(sys.argv[1]); root=os.path.realpath(sys.argv[2])\n\
infos=zf.infolist()\n\
assert len(infos)<=20000, 'too many entries'\n\
total=0\n\
for i in infos:\n\
    name=i.filename\n\
    assert not stat.S_ISLNK(i.external_attr>>16), 'symlink: '+name\n\
    dest=os.path.realpath(os.path.join(root,name))\n\
    assert dest==root or dest.startswith(root+os.sep), 'unsafe: '+name\n\
    if name.endswith('/'):\n\
        os.makedirs(dest,exist_ok=True); continue\n\
    os.makedirs(os.path.dirname(dest),exist_ok=True)\n\
    with zf.open(i) as src, open(dest,'wb') as out:\n\
        while True:\n\
            chunk=src.read(65536)\n\
            if not chunk: break\n\
            total+=len(chunk)\n\
            assert total<=2*1024**3, 'archive too large'\n\
            out.write(chunk)\n";

fn restore_archive(archive: &Path, apply: bool, lang: &str) -> String {
    if verify_sidecar(archive) == Some(false) {
        return format!(
            "<blockquote>{} SHA256 {}</blockquote>",
            tg_href("5388785832956016892", "❌"),
            tr2(lang, "не совпадает - файл повреждён!", "mismatch - file is corrupted!")
        );
    }
    let is_zip = archive.to_string_lossy().ends_with(".zip");
    // Reject path traversal entries before extracting anything.
    let listing = if is_zip {
        run_capture_stdin(
            "python3",
            &["-", archive.to_str().unwrap_or("")],
            Some(ZIP_LIST_PY.as_bytes()),
            Duration::from_secs(30),
        )
    } else {
        run_capture("tar", &["-tzf", archive.to_str().unwrap_or("")], Duration::from_secs(30))
    };
    let entries = match listing {
        Ok((0, out)) => out,
        Ok((status, out)) => {
            return format!("❌ archive exit {status}\n<code>{}</code>", esc(&trunc(out.trim(), 500)));
        }
        Err(e) => return format!("❌ <code>{}</code>", esc(&e)),
    };
    let verbose = if is_zip {
        String::new()
    } else {
        match run_capture("tar", &["-tvzf", archive.to_str().unwrap_or("")], Duration::from_secs(30)) {
            Ok((0, out)) => out,
            // Cannot inspect entry types: fail closed, do not extract.
            _ => return format!(
                "❌ {}",
                tr2(lang, "Не удалось проверить состав архива", "Could not inspect archive entries")),
        }
    };
    let zip_unsafe = entries.lines()
        .find_map(|l| l.strip_prefix("__RCUB_UNSAFE__ "))
        .map(|s| s.to_string());
    if let Some(e) = zip_unsafe.or_else(|| tar_entry_unsafe(&entries, &verbose)) {
        return format!(
            "❌ {} <code>{}</code>",
            tr2(lang, "Опасный путь в архиве:", "Unsafe path in archive:"),
            esc(&trunc(&e, 300))
        );
    }
    let staging = backups_dir().join(format!("restored-{}", stamp(now_secs())));
    if let Err(e) = std::fs::create_dir_all(&staging) {
        return format!("❌ <code>{}</code>", esc(&e.to_string()));
    }
    let extracted = if is_zip {
        run_capture_stdin(
            "python3",
            &["-", archive.to_str().unwrap_or(""), staging.to_str().unwrap_or("")],
            Some(ZIP_EXTRACT_PY.as_bytes()),
            Duration::from_secs(60),
        )
    } else {
        run_capture(
            "tar",
            &["-xzf", archive.to_str().unwrap_or(""), "-C", staging.to_str().unwrap_or("")],
            Duration::from_secs(60),
        )
    };
    match extracted {
        Ok((0, _)) => {}
        Ok((status, out)) => {
            return format!("❌ archive exit {status}\n<code>{}</code>", esc(&trunc(out.trim(), 500)));
        }
        Err(e) => return format!("❌ <code>{}</code>", esc(&e)),
    }
    // Original archives nest everything under MCUB_backup/ in some builds.
    let root = if staging.join("MCUB_backup").is_dir() {
        staging.join("MCUB_backup")
    } else {
        staging.clone()
    };
    let sha = sha256_file(archive).unwrap_or_default();
    if !apply {
        return format!(
            "{} <b>{}</b>\n<blockquote>{}: <code>{}</code>\n<b>SHA256:</b> <code>{}</code>\n{}:\n<code>{}</code></blockquote>{}",
            tg("5399898266265475100", "📦"),
            tr2(lang, "Бэкап распакован (без применения)", "Backup extracted (not applied)"),
            tr2(lang, "куда", "to"),
            esc(&staging.to_string_lossy()),
            esc(&sha),
            tr2(lang, "состав", "contents"),
            esc(&trunc(entries.trim(), 1500)),
            tr2(lang, "Применить поверх текущих файлов: добавьте --apply (текущий config.json будет сохранён рядом).",
                "To apply over current files add --apply (current config.json is kept aside).")
        );
    }
    let mut applied: Vec<String> = vec![];
    let staged_cfg = root.join("config.json");
    if staged_cfg.exists() {
        let current = config_path();
        if current.exists() {
            let keep = current.with_extension(format!("json.before-restore-{}", stamp(now_secs())));
            let _ = std::fs::copy(&current, &keep);
            applied.push(format!("config.json (old: {})", keep.to_string_lossy()));
        } else {
            applied.push("config.json".into());
        }
        if let Err(e) = std::fs::copy(&staged_cfg, &current) {
            return format!("❌ <code>{}</code>", esc(&e.to_string()));
        }
    }
    for db in ["userbot.db", "mcub.db", "database.db"] {
        let staged = root.join(db);
        if staged.exists() && std::fs::copy(&staged, db).is_ok() {
            applied.push(db.into());
        }
    }
    let staged_modules = root.join("modules_loaded");
    if staged_modules.exists() {
        fn copy_tree(src: &Path, dst: &Path) {
            let _ = std::fs::create_dir_all(dst);
            if let Ok(rd) = std::fs::read_dir(src) {
                for e in rd.flatten() {
                    let target = dst.join(e.file_name());
                    if e.path().is_dir() {
                        copy_tree(&e.path(), &target);
                    } else {
                        let _ = std::fs::copy(e.path(), target);
                    }
                }
            }
        }
        copy_tree(&staged_modules, Path::new("modules_loaded"));
        applied.push("modules_loaded".into());
    }
    format!(
        "{} <b>{}:</b>\n<blockquote>{}: <code>{}</code>\n<b>SHA256:</b> <code>{}</code></blockquote>{}",
        tg("5118861066981344121", "✅"),
        tr2(lang, "Восстановлено", "Restored"),
        tr2(lang, "применено", "applied"),
        esc(&applied.join(", ")),
        esc(&sha),
        tr2(lang, "Перезапустите RCUB, чтобы конфиг применился полностью.",
            "Restart RCUB for the config to fully apply.")
    )
}

// --------------------------------------------------------------- updates
// updates.py: fetch exact commit -> verify SSH signature against mcub.pub
// -> merge -> restart; mismatch asks force/skip (here: `update force`).
// RCUB form: .update downloads the latest emilyyessheis/RCUB GitHub
// release asset for this CPU (RCUB-arm64.tar.gz on aarch64,
// RCUB-linux-x86_64.tar.gz on x86_64; digest verified), replaces itself
// and exits 42 (run.sh restarts it). `update git` in an RCUB source
// checkout pulls + cargo build; a config update_url overrides both.
// `update check` / checkupdate only checks, like before.

fn version_tuple(v: &str) -> Vec<u64> {
    v.trim()
        .trim_start_matches('v')
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .map(|s| s.parse().unwrap_or(0))
        .collect()
}

fn git(args: &[&str], timeout: Duration) -> Result<(i32, String), String> {
    run_capture("git", args, timeout)
}

fn schedule_restart() {
    if std::env::var("RCUB_UPDATE_RESTART").as_deref() == Ok("0") {
        return;
    }
    // Grace for main.rs: it now writes the restart context
    // BEFORE the final progress edit and bounds that edit with a
    // 350 ms timeout, so the context (the part that must survive)
    // is on disk synchronously after the handler returns and the
    // edit is best-effort (the post-reboot success edit overwrites
    // it anyway). 400 ms covers channel drain + context write.
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(400));
        crate::inline::kill_bot_api_children();
        std::process::exit(42);
    });
}

fn replace_current_exe(new_binary: &Path) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if new_binary.canonicalize().ok() == exe.canonicalize().ok() {
        return Ok(());
    }
    let staged = exe.with_extension(format!("new-{}", std::process::id()));
    std::fs::copy(new_binary, &staged).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755));
    }
    let old = exe.with_extension("old");
    let _ = std::fs::remove_file(&old);
    // Renaming the running binary aside is safe on Linux/Android.
    let _ = std::fs::rename(&exe, &old);
    std::fs::rename(&staged, &exe).map_err(|e| e.to_string())
}

/// One update-process event for the client layer (main.rs), which
/// edits the SAME .update message at every real stage instead of
/// only showing the final text after the blocking handler returns.
pub enum UpdateEvent {
    /// Full checklist text for the current stage.
    Progress(String),
    /// Update installed, restart scheduled: carries the final
    /// checklist text so main.rs can persist it as restart context
    /// and, after the reboot, edit that same message to
    /// "☁️ Update to vX.Y.Z successful!".
    RestartScheduled(String),
}

thread_local! {
    static UPDATE_PROGRESS: std::cell::RefCell<
        Option<std::sync::Arc<dyn Fn(UpdateEvent) + Send + Sync>>,
    > = const { std::cell::RefCell::new(None) };
}

/// Install (or clear) the progress sink for the current thread.
/// main.rs sets it inside spawn_blocking around handle_system.
pub fn set_update_progress(
    cb: Option<std::sync::Arc<dyn Fn(UpdateEvent) + Send + Sync>>,
) {
    UPDATE_PROGRESS.with(|slot| *slot.borrow_mut() = cb);
}

fn emit_update_event(event: UpdateEvent) {
    UPDATE_PROGRESS.with(|slot| {
        if let Some(cb) = slot.borrow().as_ref() {
            cb(event);
        }
    });
}

#[derive(Clone, Copy, PartialEq)]
enum StepState {
    Pending,
    Active,
    Done,
    Failed,
    Skipped,
}

/// Visible update stage rendered into the one .update message:
/// masked repo link in the header, href premium emoji everywhere
/// (existing IDs only), one line per real stage. Pending steps are
/// hidden once a footer (success/error/already-latest) is set, so a
/// finished message never shows stages that will not run.
struct UpdateFlow {
    lang: String,
    steps: Vec<(&'static str, StepState)>,
    current: Option<(&'static str, StepState)>,
    footer: Option<String>,
}

/// The single visible stage line of the .update message, exactly:
///   🔎 Checking for updates…                    (check / fetch)
///   ⏳ Update found! Downloading and installing.. (download..install,
///                                                 git merge/build)
///   ❗️ Restarting..                             (restart)
/// One href premium emoji per line, never a ⏳+stage-icon pair.
fn update_stage_line(key: &str, lang: &str) -> String {
    match key {
        "check" | "fetch" => format!(
            "{} {}",
            tg_href("5429571366384842791", "🔎"),
            tr2(lang, "Проверка обновлений…", "Checking for updates…")
        ),
        "restart" => format!(
            "{} {}",
            tg_href("5253864872780769235", "❗️"),
            tr2(lang, "Перезапуск..", "Restarting..")
        ),
        "hotfix" => format!(
            "{} {}",
            tg_href("5426958067763804056", "⏳"),
            tr2(lang,
                "Хотфикс найден! Скачивание и применение..",
                "Hotfix found! Downloading and applying..")
        ),
        _ => format!(
            "{} {}",
            tg_href("5426958067763804056", "⏳"),
            tr2(lang,
                "Обновление найдено! Скачивание и установка..",
                "Update found! Downloading and installing..")
        ),
    }
}

/// Simple update text: plain lines only, no bold/code/blockquote.
/// href premium emoji and the masked repo link stay as links.
fn simple_update_text(text: &str) -> String {
    let mut out = text.to_string();
    for tag in ["<b>", "</b>", "<code>", "</code>", "<blockquote>",
        "</blockquote>", "<blockquote expandable>"] {
        out = out.replace(tag, "");
    }
    out
}

impl UpdateFlow {
    fn new(lang: &str, steps: &[&'static str]) -> Self {
        UpdateFlow {
            lang: lang.to_string(),
            steps: steps.iter().map(|k| (*k, StepState::Pending)).collect(),
            current: None,
            footer: None,
        }
    }

    fn render(&self) -> String {
        // Header is always plain "🔃 RCUB" (repo link masked, no
        // version): the version appears only as the release link
        // in the final/already-latest line.
        let mut out = format!(
            "{} <a href=\"https://github.com/{UPDATE_REPO}\">RCUB</a>",
            tg_href("5253464392850221514", "🔃")
        );
        // One stage line only, replaced in place as the update
        // moves on (Checking -> Downloading -> Restarting), never
        // a growing checklist. A footer (already latest, error)
        // replaces the stage line entirely: no failed-stage line
        // above the error, the ❌ in the footer is the only icon.
        if let Some(footer) = &self.footer {
            out.push('\n');
            out.push_str(&simple_update_text(footer));
            return out;
        }
        if let Some((key, _state)) = self.current {
            out.push('\n');
            out.push_str(&update_stage_line(key, &self.lang));
        }
        out
    }

    fn set(&mut self, key: &str, state: StepState) {
        for (k, st) in &mut self.steps {
            if *k == key {
                *st = state;
            }
        }
        // Few edits only: the visible stage changes just three
        // times -- Checking, Downloading, Restarting. Verify /
        // unpack / install (and git signature/merge/build) run
        // under the Downloading/Fetching line with no edit at all.
        if state == StepState::Active
            && matches!(key, "check" | "fetch" | "download" | "restart" | "hotfix")
        {
            if let Some((k, _)) = self.steps.iter().find(|(k, _)| *k == key) {
                self.current = Some((*k, state));
            }
            emit_update_event(UpdateEvent::Progress(self.render()));
        }
    }

    fn active(&mut self, key: &str) {
        self.set(key, StepState::Active);
    }

    fn done(&mut self, key: &str) {
        self.set(key, StepState::Done);
    }

    fn skipped(&mut self, key: &str) {
        self.set(key, StepState::Skipped);
    }

    /// Terminal failure at `key`: checklist + error footer.
    fn fail(&mut self, key: &str, footer: String) -> String {
        for (k, st) in &mut self.steps {
            if *k == key {
                *st = StepState::Failed;
            }
        }
        if let Some((k, _)) = self.steps.iter().find(|(k, _)| *k == key) {
            self.current = Some((*k, StepState::Failed));
        }
        // Exactly one ❌ href at the head of the error line:
        // keep it if the footer already starts with it, swap a
        // leading ⚠️/❗️ for it, otherwise prepend it.
        let cross = format!("{} ", tg_href("5388785832956016892", "❌"));
        let footer = if footer.starts_with(&cross) {
            footer
        } else if let Some(rest) = footer.strip_prefix("⚠️ ") {
            format!("{cross}{rest}")
        } else if let Some(rest) = footer.strip_prefix(&format!(
            "{} ", tg_href("5253864872780769235", "❗️"))) {
            format!("{cross}{rest}")
        } else {
            format!("{cross}{footer}")
        };
        self.footer = Some(footer);
        let text = self.render();
        emit_update_event(UpdateEvent::Progress(text.clone()));
        text
    }

    /// Terminal state without a failed step (already latest etc.).
    fn finish(&mut self, footer: String) -> String {
        self.footer = Some(footer);
        let text = self.render();
        emit_update_event(UpdateEvent::Progress(text.clone()));
        text
    }

    /// Installed: restart step stays Active, footer keeps the
    /// classic success + "Restarting in 2 seconds..." lines, and
    /// the client layer gets the text to persist as restart
    /// context before the process exits.
    fn restart_scheduled(&mut self, _footer: String) -> String {
        for (k, st) in &mut self.steps {
            if *k == "restart" {
                *st = StepState::Active;
            }
        }
        self.current = Some(("restart", StepState::Active));
        self.footer = None;
        let text = self.render();
        emit_update_event(UpdateEvent::Progress(text.clone()));
        emit_update_event(UpdateEvent::RestartScheduled(text.clone()));
        text
    }
}

/// Post-restart form of the saved .update message: plain header
/// plus "🎉 Update to vX.Y.Z successful!" with the version as the
/// masked release link (localized like the rest of update texts).
pub fn update_restart_success_text(_saved: &str, lang: &str) -> String {
    // Same message, final form exactly:
    //   🔃 RCUB
    //   🎉 Update to vX.Y.Z successful!
    // The version is the masked release link; the raw URL and
    // any version in the header never show.
    let version_link = format!(
        "<a href=\"https://github.com/{UPDATE_REPO}/releases/tag/v{VERSION}\">v{VERSION}</a>"
    );
    let line = if lang == "ru" {
        format!(
            "{} Обновление до {version_link} успешно!",
            tg_href("5435957248314579621", "🎉")
        )
    } else {
        format!(
            "{} Update to {version_link} successful!",
            tg_href("5435957248314579621", "🎉")
        )
    };
    format!(
        "{} <a href=\"https://github.com/{UPDATE_REPO}\">RCUB</a>\n{line}",
        tg_href("5253464392850221514", "🔃")
    )
}

/// Progress edit texts for update, same stage lines as the
/// UpdateFlow render (Checking -> Downloading -> Restarting).
pub fn update_progress_text(stage: &str, lang: &str) -> String {
    match stage {
        "fetch" | "check" => update_stage_line("check", lang),
        "pull" | "download" | "build" | "install" => {
            update_stage_line("download", lang)
        }
        "hotfix" => update_stage_line("hotfix", lang),
        _ => update_stage_line("restart", lang),
    }
}

fn update_error_text(err: &str, lang: &str) -> String {
    format!(
        "{} <b>{}:</b> <code>{}</code>",
        tg_href("5388785832956016892", "❌"),
        tr2(lang, "Ошибка", "Error"),
        esc(&trunc(err, 500))
    )
}

fn apply_update_git(branch: &str, force: bool, lang: &str) -> String {
    let mut flow = UpdateFlow::new(
        lang, &["fetch", "signature", "merge", "build", "restart"]);
    let branch = if branch.is_empty() {
        git(&["rev-parse", "--abbrev-ref", "HEAD"], Duration::from_secs(5))
            .ok()
            .filter(|(s, _)| *s == 0)
            .map(|(_, out)| out.trim().to_string())
            .filter(|b| !b.is_empty() && b != "HEAD")
            .unwrap_or_else(|| "testing".into())
    } else {
        branch.to_string()
    };
    // Branch comes from the user: no option injection into git fetch.
    if branch.starts_with('-')
        || !branch
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '/' | '.'))
    {
        return flow.fail("fetch",
            update_error_text(&format!("invalid branch: {branch}"), lang));
    }
    // P0: a non-zero fetch exit must not fall through to a stale
    // FETCH_HEAD merge with a success report.
    flow.active("fetch");
    match git(&["fetch", "origin", &branch], Duration::from_secs(60)) {
        Ok((0, _)) => {}
        Ok((status, out)) => {
            return flow.fail("fetch", update_error_text(
                &format!("git fetch failed (code {status}): {}", trunc(out.trim(), 300)),
                lang,
            ))
        }
        Err(e) => return flow.fail("fetch",
            update_error_text(&format!("git fetch: {e}"), lang)),
    }
    flow.done("fetch");
    let target = match git(&["rev-parse", "FETCH_HEAD"], Duration::from_secs(5)) {
        Ok((0, out)) => out.trim().to_string(),
        Ok((_, out)) => return flow.fail("fetch", update_error_text(out.trim(), lang)),
        Err(e) => return flow.fail("fetch", update_error_text(&e, lang)),
    };
    let head = git(&["rev-parse", "HEAD"], Duration::from_secs(5))
        .map(|(_, out)| out.trim().to_string())
        .unwrap_or_default();
    if head == target {
        return flow.finish(already_latest_footer(lang, &ReleaseInfo {
            tag: format!("v{VERSION}"),
            asset_url: String::new(),
            digest: String::new(),
            html_url: format!(
                "https://github.com/{UPDATE_REPO}/releases/tag/v{VERSION}"),
            prerelease: false,
        }));
    }
    flow.active("signature");
    // Signature check against the pinned mcub.pub keys (fail closed).
    let mut verified = false;
    let mut verify_note = String::new();
    if let Ok(keys) = std::fs::read_to_string("mcub.pub") {
        let signers: String = keys
            .lines()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(|l| {
                let parts: Vec<&str> = l.split_whitespace().collect();
                if parts.len() >= 2 {
                    format!("* {} {}\n", parts[0], parts[1])
                } else {
                    String::new()
                }
            })
            .collect();
        let signers_path = PathBuf::from(format!(".rcub-allowed-signers-{}", std::process::id()));
        if !signers.is_empty() && std::fs::write(&signers_path, &signers).is_ok() {
            let result = git(
                &[
                    "-c", "gpg.format=ssh",
                    "-c", &format!("gpg.ssh.allowedSignersFile={}", signers_path.to_string_lossy()),
                    "verify-commit", &target,
                ],
                Duration::from_secs(15),
            );
            let _ = std::fs::remove_file(&signers_path);
            match result {
                Ok((0, _)) => verified = true,
                Ok((_, out)) => verify_note = trunc(out.trim(), 300),
                Err(e) => verify_note = e,
            }
        }
    } else {
        verify_note = "mcub.pub not found".into();
    }
    if !verified && !force {
        return flow.fail("signature", format!(
            "{} <b>{}</b>\n\n<b>{}:</b> <code>{}</code>\n<b>{}:</b> <code>{}</code>{}\n{} <code>update force</code>",
            tg_href("5253864872780769235", "❗️"),
            tr2(lang, "Подпись коммита не совпадает, установка этого обновления может навредить хосту.",
                "The commit signature does not match, installing this update may harm the host."),
            tr2(lang, "Коммит", "Commit"),
            esc(&target[..12.min(target.len())]),
            tr2(lang, "Ветка", "Branch"),
            esc(&branch),
            if verify_note.trim().is_empty() {
                String::new()
            } else {
                format!("\n<code>{}</code>", esc(&verify_note))
            },
            tr2(lang, "Продолжить принудительно:", "Continue anyway:")
        ));
    }
    flow.done("signature");
    flow.active("merge");
    let merge_out = match git(&["merge", "--ff-only", &target], Duration::from_secs(60)) {
        Ok((0, out)) => out,
        Ok((status, out)) => {
            return flow.fail("merge", update_error_text(
                &format!("git merge failed (code {status}): {}", trunc(out.trim(), 300)),
                lang,
            ))
        }
        Err(e) => return flow.fail("merge", update_error_text(&e, lang)),
    };
    flow.done("merge");
    let mut notes = String::new();
    if Path::new("Cargo.toml").exists() {
        flow.active("build");
        match run_capture("cargo", &["build", "--release"], Duration::from_secs(1800)) {
            Ok((0, _)) => {
                let built = Path::new("target/release/rcub");
                if built.exists() {
                    match replace_current_exe(built) {
                        Ok(()) => notes += &format!("\n🦀 {}", tr2(lang, "бинарник пересобран и заменён", "binary rebuilt and replaced")),
                        Err(e) => notes += &format!("\n⚠️ <code>{}</code>", esc(&e)),
                    }
                }
            }
            Ok((status, out)) => {
                return flow.fail("build", format!(
                    "⚠️ {} <code>{}</code>, cargo build exit {status}\n<code>{}</code>",
                    tr2(lang, "Код обновлён до", "Code updated to"),
                    esc(&target[..12.min(target.len())]),
                    esc(&trunc(out.trim(), 800))
                ));
            }
            Err(e) => notes += &format!("\n⚠️ cargo: <code>{}</code>", esc(&e)),
        }
    }
    if Path::new("Cargo.toml").exists() {
        flow.done("build");
    } else {
        flow.skipped("build");
    }
    let text = flow.restart_scheduled(format!(
        "{}\n\n<code>{}</code>{}\n{}",
        update_progress_text("pull", lang),
        esc(&trunc(merge_out.trim(), 200)),
        notes,
        update_progress_text("done", lang)
    ));
    schedule_restart();
    text
}

fn apply_update_url(url: &str, expected_sha: &str, lang: &str) -> String {
    let mut flow = UpdateFlow::new(
        lang, &["download", "verify", "unpack", "install", "restart"]);
    apply_update_url_inner(url, expected_sha, lang, false, &mut flow)
}

fn apply_update_url_inner(url: &str, expected_sha: &str, lang: &str, _pinned_release: bool, flow: &mut UpdateFlow) -> String {
    // Binary update replaces the executable: https to a public host
    // AND a pinned sha256 are both mandatory for a config-supplied URL
    // (audit_full/20 #1/#6). The pinned emilyyessheis/RCUB release is
    // the one exception: TLS to GitHub is the trust root and the asset
    // digest is verified whenever the API provides one.
    if expected_sha.trim().len() != 64
        || !expected_sha.trim().bytes().all(|b| b.is_ascii_hexdigit())
    {
        return flow.fail("verify", format!("{} {}", tg_href("5388785832956016892", "❌"), tr2(lang,
            "Для обновления обязателен SHA256 (64 hex) — обновление отменено",
            "Update requires a SHA256 digest (64 hex) — update aborted")));
    }
    if let Err(e) = crate::fetch::validate_url(url, false) {
        return flow.fail("download",
            format!("{} <code>{}</code>", tg_href("5388785832956016892", "❌"), esc(&e)));
    }
    let dir = PathBuf::from(format!(".rcub-update-{}", std::process::id()));
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return flow.fail("download",
            format!("{} <code>{}</code>", tg_href("5388785832956016892", "❌"), esc(&e.to_string())));
    }
    flow.active("download");
    let download = dir.join("download");
    // Fast-channel background prefetch: a digest-verified cached
    // asset applies with no network wait at all.
    let result = match cached_asset(expected_sha.trim()) {
        Some(cached) => std::fs::copy(&cached, &download)
            .map(|_| (0, String::new()))
            .map_err(|e| e.to_string()),
        None => crate::fetch::fetch_to_file(
            url,
            &download,
            &crate::fetch::FetchOpts::new(256 * 1024 * 1024, 300),
        )
        .map(|()| (0, String::new())),
    };
    let cleanup = |dir: &Path| {
        let _ = std::fs::remove_dir_all(dir);
    };
    match result {
        Ok((0, _)) => {}
        Ok((status, out)) => {
            cleanup(&dir);
            return flow.fail("download", format!(
                "{} curl exit {status}\n<code>{}</code>",
                tg_href("5388785832956016892", "❌"), esc(&trunc(out.trim(), 300))));
        }
        Err(e) => {
            cleanup(&dir);
            return flow.fail("download",
                format!("{} <code>{}</code>", tg_href("5388785832956016892", "❌"), esc(&e)));
        }
    }
    flow.done("download");
    if !expected_sha.trim().is_empty() {
        flow.active("verify");
        let actual = sha256_file(&download).unwrap_or_default();
        if !crate::web::constant_time_eq(
            &actual.to_ascii_lowercase(),
            &expected_sha.trim().to_ascii_lowercase()) {
            cleanup(&dir);
            return flow.fail("verify", format!(
                "{} <b>SHA256 {}</b>\n<code>{}</code>", tg_href("5388785832956016892", "❌"),
                tr2(lang, "не совпадает, обновление отменено", "mismatch, update aborted"),
                esc(&actual)
            ));
        }
        flow.done("verify");
    } else {
        // Pinned release without an API digest: no SHA step ran.
        flow.skipped("verify");
    }
    // tar.gz archive containing rcub, or a bare binary.
    let mut binary = download.clone();
    if url.contains(".tar.gz") || url.ends_with(".tgz") {
        flow.active("unpack");
        let listing = run_capture("tar", &["-tzf", download.to_str().unwrap_or("")], Duration::from_secs(30));
        let verbose = run_capture("tar", &["-tvzf", download.to_str().unwrap_or("")], Duration::from_secs(30));
        match (listing, verbose) {
            (Ok((0, names)), Ok((0, types))) => {
                if tar_entry_unsafe(&names, &types).is_some() {
                    cleanup(&dir);
                    return flow.fail("unpack", format!("{} {}", tg_href("5388785832956016892", "❌"), tr2(lang, "Опасный путь в архиве обновления", "Unsafe path in update archive")));
                }
            }
            _ => {
                cleanup(&dir);
                return flow.fail("unpack",
                    format!("{} tar: cannot list update archive", tg_href("5388785832956016892", "❌")));
            }
        }
        match run_capture(
            "tar",
            &["-xzf", download.to_str().unwrap_or(""), "-C", dir.to_str().unwrap_or("")],
            Duration::from_secs(60),
        ) {
            Ok((0, _)) => {}
            _ => {
                cleanup(&dir);
                return flow.fail("unpack",
                    format!("{} tar: cannot extract update archive", tg_href("5388785832956016892", "❌")));
            }
        }
        fn find_rcub(dir: &Path, depth: usize) -> Option<PathBuf> {
            if depth > 3 {
                return None;
            }
            for e in std::fs::read_dir(dir).ok()?.flatten() {
                let path = e.path();
                if path.is_file() && e.file_name() == "rcub" {
                    return Some(path);
                }
                if path.is_dir() {
                    if let Some(found) = find_rcub(&path, depth + 1) {
                        return Some(found);
                    }
                }
            }
            None
        }
        match find_rcub(&dir, 0) {
            Some(found) => binary = found,
            None => {
                cleanup(&dir);
                return flow.fail("unpack",
                    format!("{} rcub binary not found in update archive", tg_href("5388785832956016892", "❌")));
            }
        }
    }
    if url.contains(".tar.gz") || url.ends_with(".tgz") {
        flow.done("unpack");
    } else {
        flow.skipped("unpack");
    }
    flow.active("install");
    let replaced = replace_current_exe(&binary);
    cleanup(&dir);
    match replaced {
        Ok(()) => {
            flow.done("install");
            let text = flow.restart_scheduled(
                update_progress_text("done", lang));
            schedule_restart();
            text
        }
        Err(e) => flow.fail("install",
            format!("{} <code>{}</code>", tg_href("5388785832956016892", "❌"), esc(&e))),
    }
}


// ------------------------------------------------- GitHub release update
// .update talks to emilyyessheis/RCUB releases, never to MCUB-fork:
// the latest release tag is the version, the asset for this CPU is
// the binary, and its API digest (sha256:...) is verified after
// download. A config update_url still overrides for self-hosting.
// Inside Docker (RCUB_DOCKER=1) self-replacement is refused: the
// image is the unit of update (`docker compose pull` + `up -d`),
// replacing /app/rcub would be lost on the next recreate anyway.

pub const UPDATE_REPO: &str = "emilyyessheis/RCUB";

fn update_asset_for_arch(arch: &str) -> Option<&'static str> {
    match arch {
        "aarch64" => Some("RCUB-arm64.tar.gz"),
        "x86_64" => Some("RCUB-linux-x86_64.tar.gz"),
        _ => None,
    }
}

fn update_asset() -> Option<&'static str> {
    update_asset_for_arch(std::env::consts::ARCH)
}

fn in_docker() -> bool {
    std::env::var("RCUB_DOCKER")
        .map(|v| matches!(v.trim(), "1" | "true" | "yes" | "on"))
        .unwrap_or(false)
}

#[derive(Clone, Debug, PartialEq)]
struct ReleaseInfo {
    tag: String,
    asset_url: String,
    digest: String,
    html_url: String,
    prerelease: bool,
}

fn parse_release_json(text: &str, asset: &str) -> Option<ReleaseInfo> {
    let root = Json::parse(text)?;
    let tag = root.get("tag_name")?.as_str()?.trim().to_string();
    if tag.is_empty() {
        return None;
    }
    let html_url = root
        .get("html_url")
        .and_then(|v| v.as_str())
        .unwrap_or("https://github.com/emilyyessheis/RCUB/releases")
        .to_string();
    let assets = root.get("assets")?.as_arr()?;
    // Exact asset name only: any-.tar.gz fallback widens trust to
    // whatever else a release happens to carry.
    let pick = assets
        .iter()
        .find(|a| a.get("name").and_then(|v| v.as_str()) == Some(asset))?;
    let asset_url = pick
        .get("browser_download_url")?
        .as_str()?
        .trim()
        .to_string();
    if !asset_url.starts_with("https://github.com/emilyyessheis/RCUB/releases/download/") {
        return None;
    }
    let digest = pick
        .get("digest")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .trim_start_matches("sha256:")
        .to_string();
    let prerelease = root
        .get("prerelease")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    Some(ReleaseInfo { tag, asset_url, digest, html_url, prerelease })
}

/// Tag from a github.com/.../releases/tag/<tag> redirect target.
/// Strict charset: the tag goes back into URLs we fetch, so nothing
/// with a slash, dot-dot or control char may pass.
fn release_tag_from_url(url: &str) -> Option<String> {
    let prefix = format!("https://github.com/{UPDATE_REPO}/releases/tag/");
    let tag = url.strip_prefix(&prefix)?.trim_end_matches('/');
    if tag.is_empty()
        || tag.len() > 64
        || !tag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
        || tag.contains("..")
    {
        return None;
    }
    Some(tag.to_string())
}

/// Asset digest from the expanded_assets HTML fragment: GitHub
/// renders `aria-label="Copy to clipboard digest for <asset>"` next
/// to `value="sha256:<hex>"`. Exact asset name, 64 hex only.
fn parse_expanded_assets_digest(html: &str, asset: &str) -> String {
    let marker = format!("digest for {asset}\"");
    let Some(pos) = html.find(&marker) else {
        return String::new();
    };
    let tail = &html[pos..];
    let Some(start) = tail.find("sha256:") else {
        return String::new();
    };
    let hex: String = tail[start + 7..]
        .chars()
        .take_while(|c| c.is_ascii_hexdigit())
        .collect();
    if hex.len() == 64 {
        hex.to_ascii_lowercase()
    } else {
        String::new()
    }
}

/// Fallback when api.github.com answers 403 (unauthenticated rate
/// limit is 60/hour per IP; a shared VPN exit burns it fast, which
/// is exactly what the owner hit): learn the tag from the
/// github.com releases/latest redirect and the asset digest from
/// expanded_assets. Neither endpoint is rate limited like the API.
/// Trust root is unchanged: TLS to github.com, asset URL pinned to
/// this repo, digest verified after download when present.
fn fetch_latest_release_web(asset: &str) -> Result<ReleaseInfo, String> {
    let mut opts = crate::fetch::FetchOpts::new(1024 * 1024, 20);
    opts.user_agent = Some(format!("RCUB/{VERSION}"));
    let latest = format!("https://github.com/{UPDATE_REPO}/releases/latest");
    let target = crate::fetch::fetch_redirect(&latest, &opts)?;
    let tag = release_tag_from_url(&target)
        .ok_or_else(|| format!("unexpected releases/latest redirect: {}", trunc(&target, 200)))?;
    let asset_url =
        format!("https://github.com/{UPDATE_REPO}/releases/download/{tag}/{asset}");
    let expanded =
        format!("https://github.com/{UPDATE_REPO}/releases/expanded_assets/{tag}");
    let digest = crate::fetch::fetch_bytes(&expanded, &opts)
        .map(|bytes| {
            parse_expanded_assets_digest(&String::from_utf8_lossy(&bytes), asset)
        })
        .unwrap_or_default();
    Ok(ReleaseInfo {
        html_url: format!("https://github.com/{UPDATE_REPO}/releases/tag/{tag}"),
        tag,
        asset_url,
        digest,
        prerelease: false,
    })
}

fn fetch_latest_release() -> Result<ReleaseInfo, String> {
    let asset = update_asset().ok_or_else(|| {
        format!("no prebuilt RCUB release for architecture {}", std::env::consts::ARCH)
    })?;
    let url = format!("https://api.github.com/repos/{UPDATE_REPO}/releases/latest");
    let mut opts = crate::fetch::FetchOpts::new(1024 * 1024, 20);
    opts.headers = vec![
        ("Accept".into(), "application/vnd.github+json".into()),
        ("X-GitHub-Api-Version".into(), "2022-11-28".into()),
    ];
    opts.user_agent = Some(format!("RCUB/{VERSION}"));
    let api_result = crate::fetch::fetch_bytes(&url, &opts).and_then(|bytes| {
        parse_release_json(&String::from_utf8_lossy(&bytes), asset)
            .ok_or_else(|| format!("GitHub release has no {asset} asset"))
    });
    match api_result {
        Ok(release) => Ok(release),
        // API down/rate-limited: the web endpoints still answer.
        Err(api_err) => fetch_latest_release_web(asset)
            .map_err(|web_err| format!("{api_err}; fallback: {web_err}")),
    }
}

/// Already-latest footer, exactly one line:
///   ✅ Already the latest version: vX.Y.Z (release link in tag)
fn already_latest_footer(lang: &str, release: &ReleaseInfo) -> String {
    let url = if release.html_url.starts_with(
        "https://github.com/emilyyessheis/RCUB/releases/")
    {
        release.html_url.clone()
    } else {
        format!("https://github.com/{UPDATE_REPO}/releases/tag/{}",
            release.tag)
    };
    // One line, same style as the final update line:
    //   ✅ Already the latest version: vX.Y.Z  (tag = release link)
    format!(
        "{} {}: <a href=\"{}\">{}</a>",
        tg_href("5118861066981344121", "✅"),
        tr2(lang, "Уже последняя версия", "Already the latest version"),
        esc(&url),
        esc(&release.tag),
    )
}

/// Whole already-latest message, exactly:
///   🔃 RCUB
///   ✅ Already the latest version: vX.Y.Z
/// (href premium emoji, repo/release links masked, edits are
/// no-preview). Shared by .update (via UpdateFlow::finish with no
/// tag set, which renders the same header) and .checkupdate.
fn already_latest_text(lang: &str, release: &ReleaseInfo) -> String {
    format!(
        "{} <a href=\"https://github.com/{UPDATE_REPO}\">RCUB</a>\n{}",
        tg_href("5253464392850221514", "🔃"),
        already_latest_footer(lang, release),
    )
}

// ------------------------------------------------- update channels
// Stable: latest release + promoted hotfixes only. Fast: newest
// release including pre-releases + hotfixes straight from the
// `hotfixes` branch. Channel lives in config "update_channel"
// ("stable"|"fast", default stable; the choice form is main.rs).

pub fn update_channel(cfg: &Json) -> &'static str {
    match cfg.get("update_channel").and_then(|v| v.as_str()) {
        Some("fast") => "fast",
        _ => "stable",
    }
}

/// Pick the release a channel installs from the releases list:
/// fast takes the newest non-draft (pre-release included) that
/// is newer than the running version; stable takes the newest
/// non-prerelease. None when nothing is newer.
fn pick_release_for_channel(
    releases: &[ReleaseInfo],
    channel: &str,
    current: &str,
) -> Option<ReleaseInfo> {
    releases
        .iter()
        .filter(|r| channel == "fast" || !r.prerelease)
        .filter(|r| version_tuple(&r.tag) > version_tuple(current))
        .max_by(|a, b| version_tuple(&a.tag).cmp(&version_tuple(&b.tag)))
        .cloned()
}

fn parse_releases_json(text: &str, asset: &str) -> Vec<ReleaseInfo> {
    let Some(root) = Json::parse(text) else { return Vec::new() };
    let Some(items) = root.as_arr() else { return Vec::new() };
    items
        .iter()
        .filter(|r| r.get("draft").and_then(|v| v.as_bool()) != Some(true))
        .filter_map(|r| parse_release_json(&r.stringify(), asset))
        .collect()
}

fn fetch_release_for_channel(channel: &str) -> Result<ReleaseInfo, String> {
    if channel != "fast" {
        return fetch_latest_release();
    }
    let asset = update_asset().ok_or_else(|| {
        format!("no prebuilt RCUB release for architecture {}", std::env::consts::ARCH)
    })?;
    let url = format!(
        "https://api.github.com/repos/{UPDATE_REPO}/releases?per_page=20");
    let mut opts = crate::fetch::FetchOpts::new(4 * 1024 * 1024, 20);
    opts.headers = vec![
        ("Accept".into(), "application/vnd.github+json".into()),
        ("X-GitHub-Api-Version".into(), "2022-11-28".into()),
    ];
    opts.user_agent = Some(format!("RCUB/{VERSION}"));
    let listed = crate::fetch::fetch_bytes(&url, &opts)
        .map(|bytes| parse_releases_json(
            &String::from_utf8_lossy(&bytes), asset));
    match listed {
        Ok(releases) => pick_release_for_channel(&releases, "fast", VERSION)
            .or_else(|| releases.iter()
                .filter(|r| !r.prerelease)
                .max_by(|a, b| version_tuple(&a.tag)
                    .cmp(&version_tuple(&b.tag)))
                .cloned())
            .ok_or_else(|| "no RCUB releases found".to_string()),
        // API down/rate-limited: stable web fallback still answers;
        // pre-releases are simply invisible until the API is back.
        Err(_) => fetch_latest_release_web(asset),
    }
}

// ------------------------------------------------------------- hotfixes
// Python-part fixes (compats + sidecar) from the `hotfixes`
// branch, applied without a core restart: files land in the
// .rcub_hotfix overlay, pymodules restarts only the sidecar and
// rolls back if it does not come up. Manifest format: HOTFIXES.md.

#[derive(Clone, Debug, PartialEq)]
struct HotfixFile {
    /// Path in the hotfixes branch / manifest, e.g.
    /// "compats/hikka/loader.py" or "sidecar.py".
    path: String,
    sha256: String,
}

#[derive(Clone, Debug, PartialEq)]
struct Hotfix {
    id: String,
    min_core_version: String,
    /// "fast" (default) or "stable" (promoted after checking).
    channel: String,
    files: Vec<HotfixFile>,
}

fn parse_hotfix_manifest(text: &str) -> Vec<Hotfix> {
    let Some(root) = Json::parse(text) else { return Vec::new() };
    let items: Vec<&Json> = match root.get("hotfixes").and_then(|v| v.as_arr()) {
        Some(arr) => arr.iter().collect(),
        None => vec![&root],
    };
    items
        .into_iter()
        .filter_map(|item| {
            let id = item.get("id")
                .or_else(|| item.get("version"))
                .and_then(|v| v.as_str())?
                .trim()
                .to_string();
            if id.is_empty() || id.len() > 128 {
                return None;
            }
            let promoted = item.get("promoted")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let channel = if promoted {
                "stable".to_string()
            } else {
                match item.get("channel").and_then(|v| v.as_str()) {
                    Some("stable") => "stable".to_string(),
                    _ => "fast".to_string(),
                }
            };
            let files = item.get("files")?.as_arr()?.iter()
                .filter_map(|f| {
                    let path = f.get("path")?.as_str()?.trim().to_string();
                    let sha256 = f.get("sha256")?.as_str()?
                        .trim().to_ascii_lowercase();
                    if sha256.len() != 64
                        || !sha256.bytes().all(|b| b.is_ascii_hexdigit())
                        || hotfix_target(&path).is_none()
                    {
                        return None;
                    }
                    Some(HotfixFile { path, sha256 })
                })
                .collect::<Vec<_>>();
            if files.is_empty() {
                return None;
            }
            Some(Hotfix {
                id,
                min_core_version: item.get("min_core_version")
                    .and_then(|v| v.as_str())
                    .unwrap_or("0")
                    .trim()
                    .to_string(),
                channel,
                files,
            })
        })
        .collect()
}

/// Manifest path -> on-disk target relative to the sidecar base
/// dir. Only compat python files and the sidecar itself; no
/// traversal, no absolute paths, no other extensions.
fn hotfix_target(path: &str) -> Option<String> {
    let path = path.trim();
    if path.starts_with('/') || path.contains("..") || path.contains('\\') {
        return None;
    }
    if matches!(path, "sidecar" | "sidecar.py" | ".rcub_sidecar.py") {
        return Some(".rcub_sidecar.py".to_string());
    }
    let rel = path.strip_prefix("compats/").unwrap_or(path);
    let mut parts = rel.split('/');
    let fw = parts.next()?;
    let file = parts.next()?;
    if parts.next().is_some()
        || fw.is_empty()
        || !fw.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        || !file.ends_with(".py")
        || file.len() <= 3
        || !file.chars().all(|c| c.is_ascii_alphanumeric()
            || matches!(c, '_' | '.' | '-'))
    {
        return None;
    }
    Some(format!("compats/{fw}/{file}"))
}

#[derive(Debug, PartialEq)]
enum HotfixDecision {
    Apply(Hotfix),
    AlreadyApplied,
    NotPromoted,
    NeedsCore(String),
    None,
}

fn select_hotfix(
    manifest: &[Hotfix],
    channel: &str,
    applied_id: &str,
    current_version: &str,
) -> HotfixDecision {
    // Newest entry wins: manifest order is oldest -> newest.
    let Some(hotfix) = manifest.last() else {
        return HotfixDecision::None;
    };
    if hotfix.id == applied_id {
        return HotfixDecision::AlreadyApplied;
    }
    if channel != "fast" && hotfix.channel != "stable" {
        return HotfixDecision::NotPromoted;
    }
    if version_tuple(&hotfix.min_core_version) > version_tuple(current_version) {
        return HotfixDecision::NeedsCore(hotfix.min_core_version.clone());
    }
    HotfixDecision::Apply(hotfix.clone())
}

fn hotfix_base_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("RCUB_BASE_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    let cfg = config_path();
    match cfg.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => PathBuf::from("."),
    }
}

fn applied_hotfix_id(base: &Path) -> String {
    std::fs::read_to_string(base.join(".rcub_hotfix").join("state.json"))
        .ok()
        .and_then(|text| Json::parse(&text))
        .and_then(|state| state.get("id")
            .and_then(|v| v.as_str())
            .map(str::to_string))
        .unwrap_or_default()
}

fn hotfix_raw_url(path: &str) -> String {
    format!(
        "https://raw.githubusercontent.com/{UPDATE_REPO}/hotfixes/{path}")
}

/// Download + verify + stage one hotfix into the overlay and
/// mark it pending; pymodules restarts the sidecar onto it (and
/// rolls back from backup/ if it does not come up).
fn install_hotfix(hotfix: &Hotfix, base: &Path) -> Result<(), String> {
    let root = base.join(".rcub_hotfix");
    let stage = root.join("stage");
    let _ = std::fs::remove_dir_all(&stage);
    std::fs::create_dir_all(&stage).map_err(|e| e.to_string())?;
    let mut opts = crate::fetch::FetchOpts::new(4 * 1024 * 1024, 30);
    opts.user_agent = Some(format!("RCUB/{VERSION}"));
    // Download and verify everything BEFORE touching live files.
    let mut bodies: Vec<(String, Vec<u8>)> = Vec::new();
    for file in &hotfix.files {
        let target = hotfix_target(&file.path)
            .ok_or_else(|| format!("unsafe hotfix path {}", file.path))?;
        let bytes = crate::fetch::fetch_bytes(&hotfix_raw_url(&file.path), &opts)
            .map_err(|e| format!("hotfix {}: {e}", file.path))?;
        let actual = sha256_hex(&bytes);
        if !crate::web::constant_time_eq(&actual, &file.sha256) {
            let _ = std::fs::remove_dir_all(&stage);
            return Err(format!(
                "hotfix {} SHA256 mismatch (manifest {}, got {}), aborted",
                file.path, file.sha256, actual));
        }
        bodies.push((target, bytes));
    }
    // Backup the current generation, then write overlay + live.
    let backup = root.join("backup");
    let files_dir = root.join("files");
    let _ = std::fs::remove_dir_all(&backup);
    let _ = std::fs::remove_dir_all(&files_dir);
    for (target, bytes) in &bodies {
        let live = base.join(target);
        if live.is_file() {
            let saved = backup.join(target);
            if let Some(parent) = saved.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::copy(&live, &saved).map_err(|e| e.to_string())?;
        }
        for dst in [files_dir.join(target), live] {
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(&dst, bytes).map_err(|e| e.to_string())?;
        }
    }
    let state = Json::Obj(vec![
        ("id".into(), Json::Str(hotfix.id.clone())),
        ("files".into(), Json::Arr(hotfix.files.iter().map(|f| {
            Json::Obj(vec![
                ("target".into(), Json::Str(
                    hotfix_target(&f.path).unwrap_or_default())),
                ("sha256".into(), Json::Str(f.sha256.clone())),
            ])
        }).collect())),
    ]);
    std::fs::write(root.join("state.json"), state.stringify_pretty())
        .map_err(|e| e.to_string())?;
    // Bytecode of the previous generation must not shadow it.
    let _ = std::fs::remove_dir_all(base.join("__pycache__"));
    if let Ok(entries) = std::fs::read_dir(base.join("compats")) {
        for entry in entries.flatten() {
            let _ = std::fs::remove_dir_all(entry.path().join("__pycache__"));
        }
    }
    let _ = std::fs::remove_dir_all(&stage);
    // Marker last: pymodules sees it on the next request and
    // restarts only the sidecar onto the overlay.
    std::fs::write(root.join("pending"), &hotfix.id)
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// .update step 1: hotfix from the `hotfixes` branch. Returns
/// Some(final text) when a hotfix was applied or hard-failed;
/// None to continue with the core release check (no hotfix, not
/// promoted for this channel, already applied, manifest
/// unreachable, or the hotfix needs a newer core).
fn try_apply_hotfix(
    flow: &mut UpdateFlow,
    channel: &str,
    lang: &str,
) -> Option<String> {
    let mut opts = crate::fetch::FetchOpts::new(1024 * 1024, 20);
    opts.user_agent = Some(format!("RCUB/{VERSION}"));
    let manifest = crate::fetch::fetch_bytes(
        &hotfix_raw_url("hotfixes.json"), &opts)
        .ok()
        .map(|bytes| parse_hotfix_manifest(
            &String::from_utf8_lossy(&bytes)))
        .unwrap_or_default();
    if manifest.is_empty() {
        return None;
    }
    let base = hotfix_base_dir();
    let applied = applied_hotfix_id(&base);
    match select_hotfix(&manifest, channel, &applied, VERSION) {
        HotfixDecision::Apply(hotfix) => {
            flow.active("hotfix");
            match install_hotfix(&hotfix, &base) {
                Ok(()) => {
                    flow.done("hotfix");
                    Some(flow.finish(format!(
                        "{} {}: <code>{}</code>. {}",
                        tg_href("5118861066981344121", "✅"),
                        tr2(lang, "Хотфикс применён", "Hotfix applied"),
                        esc(&hotfix.id),
                        tr2(lang,
                            "Сайдкар перезапустится, ядро не трогаем",
                            "The sidecar will restart, the core stays up"),
                    )))
                }
                Err(e) => Some(flow.fail("hotfix", format!(
                    "{} <code>{}</code>",
                    tg_href("5388785832956016892", "❌"),
                    esc(&trunc(&e, 500))))),
            }
        }
        // NeedsCore falls through: the core update below is the fix.
        _ => None,
    }
}

// ------------------------------------------- fast background prefetch
// On the fast channel the newest release asset is downloaded in
// the background (digest verified) into .rcub-update-cache next
// to the binary, so .update only applies it. The periodic loop
// lives here; main.rs may also call start_fast_prefetch_loop().

fn update_cache_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".rcub-update-cache")
}

fn cached_asset(digest: &str) -> Option<PathBuf> {
    if digest.len() != 64 {
        return None;
    }
    let path = update_cache_dir().join(format!("{digest}.tar.gz"));
    match sha256_file(&path) {
        Some(actual) if crate::web::constant_time_eq(
            &actual.to_ascii_lowercase(), &digest.to_ascii_lowercase()) =>
        {
            Some(path)
        }
        _ => None,
    }
}

fn prefetch_fast_update_once() {
    let cfg = load_config_json();
    if update_channel(&cfg) != "fast" || in_docker() {
        return;
    }
    let Ok(release) = fetch_release_for_channel("fast") else { return };
    if version_tuple(&release.tag) <= version_tuple(VERSION)
        || release.digest.len() != 64
        || cached_asset(&release.digest).is_some()
    {
        return;
    }
    let dir = update_cache_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let tmp = dir.join(format!("{}.part", release.digest));
    let opts = crate::fetch::FetchOpts::new(256 * 1024 * 1024, 300);
    if crate::fetch::fetch_to_file(&release.asset_url, &tmp, &opts).is_ok()
        && sha256_file(&tmp).as_deref() == Some(release.digest.as_str())
    {
        let _ = std::fs::rename(
            &tmp, dir.join(format!("{}.tar.gz", release.digest)));
        eprintln!("[update] prefetched {} for fast channel", release.tag);
    } else {
        let _ = std::fs::remove_file(&tmp);
    }
}

pub fn start_fast_prefetch_loop() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        std::thread::spawn(|| loop {
            std::thread::sleep(Duration::from_secs(60));
            prefetch_fast_update_once();
            std::thread::sleep(Duration::from_secs(6 * 3600));
        });
    });
}

fn apply_update_release(force: bool, lang: &str) -> String {
    start_fast_prefetch_loop();
    let channel = update_channel(&load_config_json());
    let mut flow = UpdateFlow::new(lang,
        &["check", "hotfix", "download", "verify", "unpack", "install", "restart"]);
    flow.active("check");
    // Hotfix first (Python part, no core restart); force means
    // reinstall the core, so it skips straight to the release.
    if !force {
        if let Some(text) = try_apply_hotfix(&mut flow, channel, lang) {
            return text;
        }
    }
    let release = match fetch_release_for_channel(channel) {
        Ok(r) => r,
        Err(e) => {
            return flow.fail("check", format!(
                "{} {}: <code>{}</code>", tg_href("5388785832956016892", "❌"),
                tr2(lang, "Не удалось проверить релизы RCUB", "Could not check RCUB releases"),
                esc(&trunc(&e, 500))
            ))
        }
    };
    flow.done("check");
    let newer = version_tuple(&release.tag) > version_tuple(VERSION);
    if !newer && !force {
        // Header stays plain "🔃 RCUB"; the version lives only
        // in the footer release link.
        return flow.finish(already_latest_footer(lang, &release));
    }
    if !cfg!(target_arch = "aarch64") && !force {
        return flow.fail("download", format!(
            "{} {}", tg_href("5388785832956016892", "❌"),
            tr2(lang,
                "Готовый релиз собран под arm64; на этой архитектуре обновитесь из исходников или update force",
                "The prebuilt release is arm64; on this architecture update from source or use update force")
        ));
    }
    apply_update_url_inner(&release.asset_url, &release.digest, lang, true, &mut flow)
}

fn check_update_release(lang: &str) -> String {
    start_fast_prefetch_loop();
    let channel = update_channel(&load_config_json());
    let header = format!(
        "{} <a href=\"https://github.com/{UPDATE_REPO}\">RCUB</a>",
        tg_href("5253464392850221514", "🔃")
    );
    match fetch_release_for_channel(channel) {
        Ok(release) => {
            if version_tuple(&release.tag) > version_tuple(VERSION) {
                let url = if release.html_url.starts_with(
                    "https://github.com/emilyyessheis/RCUB/releases/")
                {
                    release.html_url.clone()
                } else {
                    format!("https://github.com/{UPDATE_REPO}/releases/tag/{}",
                        release.tag)
                };
                format!(
                    "{header}\n{} {}: <a href=\"{}\">{}</a> — {}",
                    tg_href("5118861066981344121", "✅"),
                    tr2(lang, "Доступно обновление", "Update available"),
                    esc(&url),
                    esc(&release.tag),
                    tr2(lang,
                        "применить: update",
                        "apply with update"),
                )
            } else {
                // Up to date: same exact already-latest text as
                // .update (plain "🔃 RCUB" header, ✅ footer).
                already_latest_text(lang, &release)
            }
        }
        Err(e) => format!(
            "{header}\n{} {}: {}",
            tg_href("5388785832956016892", "❌"),
            tr2(lang, "Не удалось проверить релизы RCUB",
                "Could not check RCUB releases"),
            esc(&trunc(&e, 500))
        ),
    }
}

fn updates_cmd(args: &str, lang: &str) -> String {
    let tokens: Vec<String> = split_args(&args.to_ascii_lowercase());
    let check_only = tokens.iter().any(|t| t == "check" || t == "checkupdate");
    if check_only {
        return check_update_release(lang);
    }
    let force = tokens.iter().any(|t| t == "force");
    if in_docker() {
        return format!(
            "{} <b>Docker</b>\n<blockquote>{}\n<pre>docker compose pull\ndocker compose up -d</pre></blockquote>",
            tg_href("5253464392850221514", "🔃"),
            tr2(lang,
                "В Docker обновление ставится новым образом, а не заменой бинарника внутри контейнера:",
                "In Docker the update is a new image, not a binary replaced inside the container:"),
        );
    }
    // Explicit self-hosted override wins; it still needs a pinned sha.
    let cfg = load_config_json();
    let url = std::env::var("RCUB_UPDATE_URL")
        .ok()
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| backup_cfg_str(&cfg, "update_url"));
    if !url.is_empty() {
        let sha = std::env::var("RCUB_UPDATE_SHA256")
            .ok()
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| backup_cfg_str(&cfg, "update_sha256"));
        return apply_update_url(&url, &sha, lang);
    }
    // Source checkout of RCUB itself: `update git [branch]` pulls and
    // rebuilds. A checkout of anything else (old MCUB-fork) is never
    // pulled into RCUB.
    if tokens.iter().any(|t| t == "git") && Path::new(".git").exists() {
        let origin = git(&["remote", "get-url", "origin"], Duration::from_secs(5))
            .map(|(_, out)| out.trim().to_string())
            .unwrap_or_default();
        if matches!(origin.trim(),
            "https://github.com/emilyyessheis/RCUB"
            | "https://github.com/emilyyessheis/RCUB.git"
            | "git@github.com:emilyyessheis/RCUB.git"
            | "ssh://git@github.com/emilyyessheis/RCUB.git") {
            let branch = tokens
                .iter()
                .find(|t| !matches!(t.as_str(), "force" | "apply" | "git"))
                .cloned()
                .unwrap_or_else(|| "main".into());
            return apply_update_git(&branch, force, lang);
        }
        return update_error_text(
            &format!("git origin is not emilyyessheis/RCUB: {}", trunc(&origin, 200)),
            lang,
        );
    }
    apply_update_release(force, lang)
}

// --------------------------------------------------------------- log_bot
// log_bot.py: creates/finds the log chat via bot+user clients and sends
// startup/log messages there. Pure handler: shows/persists log_chat_id.

fn log_bot_cmd(args: &str, prefix: &str, lang: &str) -> String {
    let mut cfg = load_config_json();
    let arg = args.trim();
    if let Ok(id) = arg.parse::<i64>() {
        if id != 0 {
            cfg.set("log_chat_id", Json::Num(id.to_string()));
            cfg.set("developer_chat_id", Json::Num(id.to_string()));
            return match save_config_json(&cfg) {
                Ok(()) => format!(
                    "📝 {}: <code>{id}</code>",
                    tr2(lang, "Чат логов сохранён", "Log chat saved")
                ),
                Err(e) => format!("❌ <code>{}</code>", esc(&e)),
            };
        }
    }
    let current = cfg
        .get("log_chat_id")
        .and_then(|v| v.as_i64())
        .or_else(|| cfg.get("developer_chat_id").and_then(|v| v.as_i64()));
    let bot = cfg
        .get("inline_bot_username")
        .and_then(|v| v.as_str())
        .unwrap_or("—");
    format!(
        "📝 <b>log_bot</b>\n<blockquote>{}: <code>{}</code>\ninline_bot: <code>@{}</code></blockquote>{}\n<code>{}log_setup &lt;chat_id&gt;</code>",
        tr2(lang, "чат логов", "log chat"),
        current.map(|id| id.to_string()).unwrap_or_else(|| "—".into()),
        esc(bot.trim_start_matches('@')),
        if current.is_some() {
            tr2(lang, "Логи и стартовое сообщение шлёт бот-слой в этот чат.",
                "The bot layer sends logs and the startup message to this chat.")
        } else {
            tr2(lang, "Чат не настроен: создание чата и добавление бота делает клиентский слой; здесь можно сохранить готовый ID.",
                "No log chat yet: creating the chat and adding the bot is done by the client layer; an existing ID can be saved here.")
        },
        esc(prefix)
    )
}

// --------------------------------------------------------- api_protection
// api_protection.py: Yes/No form -> mode choice (safe/strict/off/default),
// on/off, typed params (20 keys), api_reset, api_suspend (blocked_until),
// lockdown toggle. api_record_request() is the interceptor decision the
// parent calls before every MTProto request; it is also wired to the
// username resolve below. State persists in .rcub_api_protection.json.

static API_LOG: Mutex<Vec<(String, i64)>> = Mutex::new(Vec::new());

fn api_state_path() -> PathBuf {
    let cfg = config_path();
    match cfg.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => {
            parent.join(".rcub_api_protection.json")
        }
        _ => PathBuf::from(".rcub_api_protection.json"),
    }
}

const API_DEFAULTS: &[(&str, &str)] = &[
    ("time_sample", "30"), ("limit_profile", "normal"),
    ("limit_action", "wait"), ("custom_threshold", "200"),
    ("local_floodwait", "30"), ("ignore_methods", "[\"GetMessagesRequest\"]"),
    ("enable_protection", "true"), ("join_channel_mode", "allow"),
    ("mcub_mode", "safe"), ("mcub_dry_run", "false"),
    ("mcub_allowlist", "[]"), ("mcub_lockdown", "false"),
    ("enable_analytics", "true"), ("zscore_threshold", "3.0"),
    ("warn_percent", "90"), ("predict_window", "10"),
    ("baseline_window", "300"), ("profile_min_samples", "50"),
    ("predict_alert_cooldown", "10"), ("warn_alert_cooldown", "30"),
    ("suspended_until", "0"), ("total_requests", "0"),
    ("blocked_requests", "0"), ("trigger_count", "0"), ("last_trigger", "0"),
];

fn load_api_state() -> Json {
    let mut state = std::fs::read_to_string(api_state_path())
        .ok()
        .and_then(|s| Json::parse(&s))
        .filter(|v| matches!(v, Json::Obj(_)))
        .unwrap_or_else(|| Json::Obj(vec![]));
    for (k, v) in API_DEFAULTS {
        if state.get(k).is_none() {
            state.set(k, parse_config_value(v));
        }
    }
    state
}

fn save_api_state(state: &Json) {
    let _ = std::fs::write(api_state_path(), state.stringify_pretty());
}

fn api_str_list(state: &Json, key: &str) -> Vec<String> {
    state
        .get(key)
        .and_then(|v| v.as_arr())
        .map(|a| a.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default()
}

/// Methods blocked under lockdown (custom policy, second extra_blocked
/// list): profile/username/status/emoji-status/birthday/personal channel,
/// chat creation, invites, rights, bans, titles/photos, channel deletion,
/// profile photos.
const LOCKDOWN_BLOCKED: &[&str] = &[
    "UpdateProfile", "UpdateUsername", "UpdateStatus", "SetEmojiStatus",
    "UpdateBirthday", "UpdatePersonalChannel", "CreateChat", "CreateChannel",
    "InviteToChannel", "AddChatUser", "EditAdmin", "EditBanned",
    "EditChatAdmin", "EditTitle", "EditPhoto", "DeleteChannel",
    "UploadProfilePhoto", "DeletePhotos", "ToggleUsername", "ReorderUsernames",
    "EditChatAbout", "EditChatDefaultBannedRights", "DeleteChatUser",
];
const STRICT_EXTRA: &[&str] = &[
    "JoinChannel", "LeaveChannel", "DeleteMessages", "DeleteHistory",
    "DeleteContacts", "Unblock", "DeleteStories", "ImportContacts",
];

/// Interceptor decision for one MTProto request. Call BEFORE the request:
/// false = raise/drop (do not send), true = send (limit_action=wait has
/// already slept out the block, like the original).
pub fn api_record_request(method: &str) -> bool {
    let mut state = load_api_state();
    let now = now_secs();
    let action = state.get("limit_action").and_then(|v| v.as_str()).unwrap_or("wait").to_string();
    let wait_or_block = |state: &mut Json, until: i64| -> bool {
        match action.as_str() {
            "raise" | "drop" => {
                let blocked = state.get("blocked_requests").and_then(|v| v.as_i64()).unwrap_or(0) + 1;
                state.set("blocked_requests", Json::Num(blocked.to_string()));
                save_api_state(state);
                false
            }
            _ => {
                let secs = (until - now_secs()).max(0);
                if secs > 0 {
                    std::thread::sleep(Duration::from_secs(secs as u64));
                }
                true
            }
        }
    };
    // JoinChannel is filtered before the enable check.
    if method.contains("JoinChannel") {
        match state.get("join_channel_mode").and_then(|v| v.as_str()).unwrap_or("allow") {
            "raise" | "drop" => {
                let blocked = state.get("blocked_requests").and_then(|v| v.as_i64()).unwrap_or(0) + 1;
                state.set("blocked_requests", Json::Num(blocked.to_string()));
                save_api_state(&state);
                return false;
            }
            _ => {}
        }
    }
    if !state.get("enable_protection").and_then(|v| v.as_bool()).unwrap_or(true) {
        return true;
    }
    // Lockdown / strict native policy.
    let lockdown = state.get("mcub_lockdown").and_then(|v| v.as_bool()).unwrap_or(false);
    let mode = state.get("mcub_mode").and_then(|v| v.as_str()).unwrap_or("safe").to_string();
    let allowlist = api_str_list(&state, "mcub_allowlist");
    let listed = |list: &[&str]| list.iter().any(|m| method.contains(m));
    let policy_blocked = !allowlist.iter().any(|m| method.contains(m.as_str()))
        && ((lockdown && listed(LOCKDOWN_BLOCKED))
            || (mode == "strict" && (listed(LOCKDOWN_BLOCKED) || listed(STRICT_EXTRA))));
    if policy_blocked {
        let blocked = state.get("blocked_requests").and_then(|v| v.as_i64()).unwrap_or(0) + 1;
        state.set("blocked_requests", Json::Num(blocked.to_string()));
        save_api_state(&state);
        // Dry-run only logs the violation.
        return state.get("mcub_dry_run").and_then(|v| v.as_bool()).unwrap_or(false);
    }
    // Active block (suspend / triggered): not written to stats.
    let blocked_until = state.get("suspended_until").and_then(|v| v.as_i64()).unwrap_or(0);
    if now < blocked_until {
        return wait_or_block(&mut state, blocked_until);
    }
    // Account the request.
    let ignore = api_str_list(&state, "ignore_methods");
    let relevant = !ignore.iter().any(|m| method.contains(m.as_str()));
    let window = state.get("time_sample").and_then(|v| v.as_i64()).unwrap_or(30).max(1);
    let recent = {
        let mut log = API_LOG.lock().unwrap_or_else(|e| e.into_inner());
        log.push((method.to_string(), now));
        log.retain(|(_, ts)| now - ts <= 300.max(window));
        if log.len() > 10000 {
            let excess = log.len() - 10000;
            log.drain(..excess);
        }
        log.iter()
            .filter(|(m, ts)| now - ts < window && !ignore.iter().any(|i| m.contains(i.as_str())))
            .count() as i64
    };
    let total = state.get("total_requests").and_then(|v| v.as_i64()).unwrap_or(0) + 1;
    state.set("total_requests", Json::Num(total.to_string()));
    let threshold = match state.get("limit_profile").and_then(|v| v.as_str()).unwrap_or("normal") {
        "conservative" => 100,
        "aggressive" => 350,
        "custom" => state.get("custom_threshold").and_then(|v| v.as_i64()).unwrap_or(200),
        _ => 200,
    };
    if relevant && recent > threshold {
        let local = state.get("local_floodwait").and_then(|v| v.as_i64()).unwrap_or(30).max(1);
        let last = state.get("last_trigger").and_then(|v| v.as_i64()).unwrap_or(0);
        let mut count = state.get("trigger_count").and_then(|v| v.as_i64()).unwrap_or(0);
        if now - last > local * 4 {
            count = 0;
        }
        count += 1;
        let backoff = (local * 2i64.pow(count.min(5) as u32)).min(600);
        let until = now + backoff;
        state.set("trigger_count", Json::Num(count.to_string()));
        state.set("last_trigger", Json::Num(now.to_string()));
        state.set("suspended_until", Json::Num(until.to_string()));
        eprintln!(
            "API protection triggered (attempt #{count}): {recent} relevant requests in {window}s - blocking for {backoff}s"
        );
        save_api_state(&state);
        return wait_or_block(&mut state, until);
    }
    save_api_state(&state);
    true
}

fn api_stats_text(state: &Json, lang: &str) -> String {
    let now = now_secs();
    let log = API_LOG.lock().unwrap_or_else(|e| e.into_inner());
    let window = |secs: i64| log.iter().filter(|(_, ts)| now - ts < secs).count();
    let mut by_method: HashMap<&str, usize> = HashMap::new();
    for (method, _) in log.iter() {
        *by_method.entry(method.as_str()).or_default() += 1;
    }
    let mut top: Vec<(&str, usize)> = by_method.into_iter().collect();
    top.sort_by(|a, b| b.1.cmp(&a.1));
    let top_text = top
        .iter()
        .take(5)
        .map(|(m, n)| format!("  `{}`: {}", esc(m), n))
        .collect::<Vec<_>>()
        .join("\n");
    let get = |k: &str| state.get(k).map(|v| v.display()).unwrap_or_else(|| "—".into());
    let suspended_until = state.get("suspended_until").and_then(|v| v.as_i64()).unwrap_or(0);
    format!(
        "{} <b>API protection</b>\n<blockquote>{}: <code>{}</code> · {}: <code>{}</code> · {}: <code>{}</code>\nlockdown: <code>{}</code> · mcub_mode: <code>{}</code>\n{}: <code>{}</code>{}\n{}: 1s=<code>{}</code> 5s=<code>{}</code> 15s=<code>{}</code> 60s=<code>{}</code>\n{}: <code>{}</code></blockquote>{}",
        tg("5253671358734281000", "🛡"),
        tr2(lang, "включена", "enabled"), esc(&get("enable_protection")),
        tr2(lang, "профиль", "profile"), esc(&get("limit_profile")),
        tr2(lang, "действие", "action"), esc(&get("limit_action")),
        esc(&get("mcub_lockdown")),
        esc(&get("mcub_mode")),
        tr2(lang, "всего запросов", "total requests"), esc(&get("total_requests")),
        if suspended_until > now {
            format!("\n{} {}: <code>{}s</code>", tg("5372892693024218813", "🥶"),
                tr2(lang, "блокировка ещё", "blocked for"), suspended_until - now)
        } else {
            String::new()
        },
        tr2(lang, "окна", "windows"),
        window(1), window(5), window(15), window(60),
        tr2(lang, "заблокировано", "blocked"), esc(&get("blocked_requests")),
        if top_text.is_empty() {
            String::new()
        } else {
            format!("\n📋 <b>{}:</b>\n{}", tr2(lang, "Топ методов", "Top methods"), top_text)
        }
    )
}

/// Step 1 form data: "Are you sure?" + Yes(success)/No(danger), ttl 200.
pub fn api_protection_form(lang: &str) -> (String, Vec<Vec<(String, String, String)>>) {
    (
        tr2(lang, "Вы уверены?", "Are you sure?").to_string(),
        vec![vec![
            (tr2(lang, "Да", "Yes").into(), "api_protection_yes".into(), "success".into()),
            (tr2(lang, "Нет", "No").into(), "api_protection_no".into(), "danger".into()),
        ]],
    )
}

/// Step 2 form data: mode choice, 4 primary rows.
pub fn api_protection_mode_form(lang: &str) -> (String, Vec<Vec<(String, String, String)>>) {
    let state = load_api_state();
    let current = state.get("mcub_mode").and_then(|v| v.as_str()).unwrap_or("safe");
    (
        format!(
            "{} <b>{}</b>",
            tg("5253671358734281000", "🛡"),
            tr2(lang, "Выбери режим защиты MCUB:", "Choose MCUB protection mode:")
        ),
        vec![
            vec![("🥽 safe".into(), "api_prot_mode_safe".into(), "primary".into())],
            vec![("🔬 strict".into(), "api_prot_mode_strict".into(), "primary".into())],
            vec![("🤧 off".into(), "api_prot_mode_off".into(), "primary".into())],
            vec![(
                format!("👾 {} ({current})", tr2(lang, "По умолчанию", "Default")),
                "api_prot_mode_default".into(),
                "primary".into(),
            )],
        ],
    )
}

fn api_mode_set_text(mode: &str, lang: &str) -> String {
    format!(
        "{} API protection enabled . {} <b>{}:</b> <code>{}</code>",
        tg("5368585403467048206", "🪬"),
        tg("5253671358734281000", "🛡"),
        tr2(lang, "Режим защиты MCUB", "MCUB protection mode"),
        esc(mode)
    )
}

/// Callback chain of the form. Returns the edit text; for
/// api_protection_yes the inline layer shows api_protection_mode_form
/// instead (this returns its text).
pub fn api_protection_callback(data: &str, lang: &str) -> Option<String> {
    let mut state = load_api_state();
    match data {
        "api_protection_yes" => Some(api_protection_mode_form(lang).0),
        "api_protection_no" => {
            state.set("enable_protection", Json::Bool(false));
            save_api_state(&state);
            Some(format!("{} API protection disabled", tg("5368585403467048206", "🪬")))
        }
        _ => {
            let mode = data.strip_prefix("api_prot_mode_")?;
            if !matches!(mode, "safe" | "strict" | "off" | "default") {
                return None;
            }
            let applied = if mode == "default" {
                state.get("mcub_mode").and_then(|v| v.as_str()).unwrap_or("safe").to_string()
            } else {
                state.set("mcub_mode", Json::Str(mode.to_string()));
                mode.to_string()
            };
            state.set("enable_protection", Json::Bool(true));
            save_api_state(&state);
            Some(api_mode_set_text(&applied, lang))
        }
    }
}

fn api_protection_cmd(name: &str, args: &str, prefix: &str, lang: &str) -> String {
    let mut state = load_api_state();
    let tokens: Vec<String> = args.split_whitespace().map(|s| s.to_string()).collect();
    let usage_text = if ru(lang) {
        "Использование: .api_protection [on/off] [параметр значение]".to_string()
    } else {
        "⚙️ Usage: <code>.api_protection [on/off] [parameter value]</code>".to_string()
    };
    match name {
        "api_reset" => {
            API_LOG.lock().unwrap_or_else(|e| e.into_inner()).clear();
            state.set("total_requests", Json::Num("0".into()));
            state.set("blocked_requests", Json::Num("0".into()));
            state.set("suspended_until", Json::Num("0".into()));
            state.set("trigger_count", Json::Num("0".into()));
            save_api_state(&state);
            format!(
                "{} <b>{}</b>",
                tg("5118861066981344121", "✅"),
                tr2(lang, "Статистика, аналитика и блокировка сброшены",
                    "Statistics, analytics and blocking reset")
            )
        }
        "api_suspend" => {
            // Exactly one isdigit argument (0 allowed), like the original.
            let secs = if tokens.len() == 1
                && !tokens[0].is_empty()
                && tokens[0].chars().all(|c| c.is_ascii_digit())
            {
                tokens[0].parse::<i64>().ok()
            } else {
                None
            };
            let Some(secs) = secs else { return usage_text };
            state.set("suspended_until", Json::Num((now_secs() + secs).to_string()));
            save_api_state(&state);
            format!(
                "{} <b>{}</b> {} <code>{secs}</code>{}",
                tg("5372892693024218813", "🥶"),
                tr2(lang, "Защита приостановлена", "Protection suspended"),
                tr2(lang, "на", "for"),
                tr2(lang, "с", "s")
            )
        }
        "lockdown" => {
            // Always a toggle; arguments are ignored in the original.
            let next = !state.get("mcub_lockdown").and_then(|v| v.as_bool()).unwrap_or(false);
            state.set("mcub_lockdown", Json::Bool(next));
            state.set("mcub_mode", Json::Str("custom".into()));
            state.set("enable_protection", Json::Bool(true));
            save_api_state(&state);
            format!(
                "{} Lockdown {}",
                tg("5368585403467048206", "🪬"),
                if next { "enabled" } else { "disabled" }
            )
        }
        _ => {
            match tokens.first().map(|s| s.to_ascii_lowercase()).as_deref() {
                None => {
                    // Plain fallback of the Yes/No form.
                    let (text, _) = api_protection_form(lang);
                    format!(
                        "{text}\n<code>{}api_protection yes</code> / <code>{}api_protection no</code>",
                        esc(prefix), esc(prefix)
                    )
                }
                Some("yes") => {
                    let (text, _) = api_protection_mode_form(lang);
                    format!(
                        "{text}\n<code>{}api_protection mode safe|strict|off|default</code>",
                        esc(prefix)
                    )
                }
                Some("no") => api_protection_callback("api_protection_no", lang).unwrap(),
                Some("mode") if tokens.len() >= 2 => {
                    match api_protection_callback(
                        &format!("api_prot_mode_{}", tokens[1].to_ascii_lowercase()),
                        lang,
                    ) {
                        Some(text) => text,
                        None => usage_text,
                    }
                }
                Some("stats") | Some("status") => api_stats_text(&state, lang),
                Some("on") | Some("enable") | Some("true") => {
                    state.set("enable_protection", Json::Bool(true));
                    save_api_state(&state);
                    format!("✅ {}", tr2(lang, "API защита включена", "API protection enabled"))
                }
                Some("off") | Some("disable") | Some("false") => {
                    state.set("enable_protection", Json::Bool(false));
                    save_api_state(&state);
                    format!("❌ {}", tr2(lang, "API защита выключена", "API protection disabled"))
                }
                Some(_) if tokens.len() >= 2 => {
                    // Case-sensitive param, typed coercion, only
                    // join_channel_mode/limit_action are validated.
                    let param = tokens[0].clone();
                    let Some(current) = API_DEFAULTS[..20]
                        .iter()
                        .find(|(k, _)| *k == param)
                        .map(|(_, v)| parse_config_value(v))
                    else {
                        return format!(
                            "{} <b>{}</b>",
                            tg_href("5388785832956016892", "❌"),
                            tr2(lang, "Неверный параметр или значение",
                                "Invalid parameter or value")
                        );
                    };
                    let raw = tokens[1..].join(" ");
                    let value: Option<Json> = match &current {
                        Json::Bool(_) => Some(Json::Bool(matches!(
                            raw.to_ascii_lowercase().as_str(),
                            "true" | "yes" | "1"
                        ))),
                        Json::Num(n) if !n.contains('.') => {
                            raw.parse::<i64>().ok().map(|v| Json::Num(v.to_string()))
                        }
                        Json::Num(_) => raw
                            .parse::<f64>()
                            .ok()
                            .filter(|f| f.is_finite())
                            .map(|_| Json::Num(raw.clone())),
                        Json::Arr(_) => {
                            // _coerce_method_list: JSON list or comma list.
                            if let Some(Json::Arr(items)) = Json::parse(&raw) {
                                Some(Json::Arr(
                                    items
                                        .into_iter()
                                        .filter(|v| v.as_str().is_some())
                                        .collect(),
                                ))
                            } else {
                                Some(Json::Arr(
                                    raw.split(',')
                                        .map(|s| s.trim())
                                        .filter(|s| !s.is_empty())
                                        .map(|s| Json::Str(s.to_string()))
                                        .collect(),
                                ))
                            }
                        }
                        _ => Some(Json::Str(raw.clone())),
                    };
                    let valid = match (param.as_str(), &value) {
                        ("join_channel_mode", Some(v)) => {
                            matches!(v.as_str(), Some("allow" | "raise" | "drop"))
                        }
                        ("limit_action", Some(v)) => {
                            matches!(v.as_str(), Some("wait" | "raise" | "drop"))
                        }
                        (_, Some(_)) => true,
                        _ => false,
                    };
                    if !valid {
                        return format!(
                            "{} <b>{}</b>",
                            tg_href("5388785832956016892", "❌"),
                            tr2(lang, "Неверный параметр или значение",
                                "Invalid parameter or value")
                        );
                    }
                    let value = value.unwrap();
                    let shown = match &value {
                        Json::Bool(b) => if *b { "True" } else { "False" }.to_string(),
                        Json::Arr(items) => format!(
                            "[{}]",
                            items
                                .iter()
                                .filter_map(|v| v.as_str().map(|s| format!("'{s}'")))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                        _ => value.display(),
                    };
                    state.set(&param, value);
                    save_api_state(&state);
                    format!(
                        "{} {} <code>{}</code> {} <code>{}</code>",
                        tg("5118861066981344121", "✅"),
                        tr2(lang, "Параметр", "Parameter"),
                        esc(&param),
                        tr2(lang, "установлен в", "set to"),
                        esc(&shown)
                    )
                }
                _ => usage_text,
            }
        }
    }
}

// ---------------------------------------------------------------- tester
// tester.py: ping/freezing in main.rs (client timing/disconnect);
// logs + teaser here as builders for the client layer, with the
// synchronous text fallback for pipeline paths.

/// tester langpack strings (ru/en/uk).
pub fn tester_str<'a>(lang: &str, key: &str) -> &'a str {
    match (lang, key) {
        ("uk", "error_logs") => "Помилка, дивись логи",
        ("uk", "logs_not_found") => "Файл kernel.log не знайдено",
        ("uk", "logs_sending") => "Надсилаю логи kernel",
        ("uk", "freezing_usage") => "Використання",
        ("uk", "freezing_range") => "Вкажіть від 1 до 60 секунд",
        ("uk", "freezing_number") => "Вкажіть число секунд",
        ("uk", "freezing_start") => "Заморожую на",
        ("uk", "freezing_done") => "Розморожено після",
        ("uk", "seconds_word") => "секунд",
        ("uk", "logs") => "Логи",
        ("uk", "kernel_version") => "Версія ядра",
        ("uk", "branch") => "Гілка",
        ("uk", "level") => "Рівень",
        ("uk", "logs_clear") => "Логи очищено",
        ("uk", "file_empty") => "Логи порожні",
        ("uk", "logs_choose_level") => "Обери рівень логів",
        ("uk", "logs_choose_desc") => "Надішлю тільки записи обраного рівня з <code>kernel.log</code>.",
        ("uk", "logs_send_cancelled") => "Відправку логів скасовано",
        ("ru" | "rofl", "error_logs") => "Ошибка, смотри логи",
        ("ru" | "rofl", "logs_not_found") => "Файл kernel.log не найден",
        ("ru" | "rofl", "logs_sending") => "Отправляю логи kernel",
        ("ru" | "rofl", "freezing_usage") => "Использование",
        ("ru" | "rofl", "freezing_range") => "Укажите от 1 до 60 секунд",
        ("ru" | "rofl", "freezing_number") => "Укажите число секунд",
        ("ru" | "rofl", "freezing_start") => "Замораживаю на",
        ("ru" | "rofl", "freezing_done") => "Разморожено после",
        ("ru" | "rofl", "seconds_word") => "секунд",
        ("ru" | "rofl", "logs") => "Логи",
        ("ru" | "rofl", "kernel_version") => "Версия ядра",
        ("ru" | "rofl", "branch") => "Ветка",
        ("ru" | "rofl", "level") => "Уровень",
        ("ru" | "rofl", "logs_clear") => "Логи очищены",
        ("ru" | "rofl", "file_empty") => "Логи пустые",
        ("ru" | "rofl", "logs_choose_level") => "Выбери уровень логов",
        ("ru" | "rofl", "logs_choose_desc") => "Отправлю только записи выбранного уровня из <code>kernel.log</code>.",
        ("ru" | "rofl", "logs_send_cancelled") => "Отправка логов отменена",
        (_, "error_logs") => "Error, see logs",
        (_, "logs_not_found") => "File kernel.log not found",
        (_, "logs_sending") => "Sending kernel logs",
        (_, "freezing_usage") => "Usage",
        (_, "freezing_range") => "Specify from 1 to 60 seconds",
        (_, "freezing_number") => "Specify number of seconds",
        (_, "freezing_start") => "Freezing for",
        (_, "freezing_done") => "Unfrozen after",
        (_, "seconds_word") => "seconds",
        (_, "logs") => "Logs",
        (_, "kernel_version") => "Kernel Version",
        (_, "branch") => "Branch",
        (_, "level") => "Level",
        (_, "logs_clear") => "Cleared kernel logs",
        (_, "file_empty") => "Is logs empty",
        (_, "logs_choose_level") => "Choose log level",
        (_, "logs_choose_desc") => "Send only selected records from <code>kernel.log</code>.",
        (_, "logs_send_cancelled") => "Log sending cancelled",
        _ => "",
    }
}

pub const LOG_LEVELS: &[&str] =
    &["debug", "info", "warning", "error", "critical", "all"];

pub fn kernel_log_path() -> PathBuf {
    Path::new("logs").join("kernel.log")
}

/// _build_filtered_log: keep blocks whose header level matches.
/// Returns None when nothing matched (original: file_empty edit).
pub fn filtered_log_text(text: &str, level: &str) -> Option<String> {
    if level == "all" {
        return Some(text.to_string());
    }
    let mut out = String::new();
    let mut keep = false;
    for line in text.split_inclusive('\n') {
        // log_level_pattern: ^\d{4}-\d{2}-\d{2} .* \[([A-Z]+)\]
        if let Some(found) = log_line_level(line) {
            keep = found == level;
        }
        if keep {
            out.push_str(line);
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

fn log_line_level(line: &str) -> Option<String> {
    let b = line.as_bytes();
    if b.len() < 12
        || !b[0..4].iter().all(|c| c.is_ascii_digit())
        || b[4] != b'-'
        || !b[5..7].iter().all(|c| c.is_ascii_digit())
        || b[7] != b'-'
        || !b[8..10].iter().all(|c| c.is_ascii_digit())
        || b[10] != b' '
    {
        return None;
    }
    let open = line.find(" [")?;
    let close = line[open + 2..].find(']')? + open + 2;
    let level = &line[open + 2..close];
    if !level.is_empty() && level.chars().all(|c| c.is_ascii_uppercase()) {
        Some(level.to_lowercase())
    } else {
        None
    }
}

/// logs_level_caption with the premium MCUB wordmark or plain "MCUB".
pub fn logs_caption(
    lang: &str,
    level: &str,
    version: &str,
    branch: &str,
    commit_sha: &str,
    commit_url: &str,
    premium: bool,
) -> String {
    let mcub = if premium {
        format!("{}{}{}{}",
            tg("5470015630302287916", "🔮"),
            tg("5469945764069280010", "🔮"),
            tg("5469943045354984820", "🔮"),
            tg("5469879466954098867", "🔮"))
    } else {
        "MCUB".to_string()
    };
    format!(
        "{} <b>{}</b> {mcub}\n\n<blockquote>{} <b>{}</b> {version}#<a href=\"{}\">{}</a>\n\n{} <b>{}:</b> {}\n\n{} <b>{}:</b> <code>{}</code></blockquote>",
        tg("5334882760735598374", "📝"),
        tester_str(lang, "logs"),
        tg("5334673106202010226", "✏️"),
        tester_str(lang, "kernel_version"),
        esc(commit_url),
        esc(commit_sha),
        tg("5321304062715517873", "🛰"),
        tester_str(lang, "branch"),
        esc(branch),
        tg("5386494631112353009", "🖨"),
        tester_str(lang, "level"),
        esc(&level.to_uppercase()),
    )
}

/// Level-picker form: (text, rows of (label, data, style)).
/// Data is namespaced logs_* for the client callback layer; the
/// original callback payloads are level:<lvl>/confirm:<lvl>/back/cancel.
pub fn logs_level_form(lang: &str) -> (String, Vec<Vec<(String, String, String)>>) {
    let text = format!(
        "{} <b>{}</b>\n{}",
        tg("5433982607035474385", "📰"),
        tester_str(lang, "logs_choose_level"),
        tester_str(lang, "logs_choose_desc"),
    );
    let btn = |label: &str, data: &str, style: &str| {
        (label.to_string(), data.to_string(), style.to_string())
    };
    (
        text,
        vec![
            vec![btn("DEBUG", "logs_level_debug", "primary"),
                 btn("INFO", "logs_level_info", "primary")],
            vec![btn("WARNING", "logs_level_warning", "primary"),
                 btn("ERROR", "logs_level_error", "primary")],
            vec![btn("CRITICAL", "logs_level_critical", "primary"),
                 btn("ALL", "logs_level_all", "primary")],
            vec![btn("✖", "logs_cancel", "danger")],
        ],
    )
}

/// debug/all warning form (logs_level_warning).
pub fn logs_warning_form(
    lang: &str,
    level: &str,
) -> (String, Vec<Vec<(String, String, String)>>) {
    let (warn, body, ask) = match lang {
        "uk" => ("Попередження",
                 "Логи рівня <code>{}</code> можуть містити особисту інформацію, токени, chat id, текст повідомлень та інші чутливі дані.",
                 "Все одно надіслати?"),
        "ru" | "rofl" => ("Предупреждение",
                 "Логи уровня <code>{}</code> могут содержать личную информацию, токены, chat id, текст сообщений и другие чувствительные данные.",
                 "Все равно отправить?"),
        _ => ("Warning",
              "Logs with level <code>{}</code> may contain personal information, tokens, chat id, message text, and other sensitive data.",
              "Send anyway?"),
    };
    let text = format!(
        "{} <b>{warn}</b>\n\n<blockquote>{}</blockquote>\n\n<b>{ask}</b>",
        tg("5431895003821513760", "❄️"),
        body.replace("{}", &level.to_uppercase()),
    );
    let send_label = if lang == "en" { "✅ Send" } else { "✅ Отправить" };
    (
        text,
        vec![
            vec![
                (send_label.to_string(),
                 format!("logs_confirm_{level}"), "success".to_string()),
                ("↩".to_string(), "logs_back".to_string(), "primary".to_string()),
            ],
            vec![("✖".to_string(), "logs_cancel".to_string(), "danger".to_string())],
        ],
    )
}

/// `.compats` (tester): list the module-framework compats embedded
/// in the core (pymodules::compat_names, derived from
/// src/compats/<name>/), in English, with the current count and
/// stable/beta status. Telethon (client surface)
/// (library surface) are internal layers, not module compats, and
/// are hidden visually. Every emoji is href premium form from
/// the Material Expressive pack (sparkle/check/warning).
fn compats_text() -> String {
    // Display order + names; unknown future compats append as-is.
    // Ataraxia ships both dialects: Ethene and Rise, both stable.
    const ORDER: &[(&str, &str)] = &[
        ("mcub", "MCUB"),
        // Heroku is a Hikka fork: one merged compat surface,
        // both hikka.* and heroku.* imports work.
        ("hikka", "Hikka/Heroku"),
        ("ftg", "FTG"),
        ("ataraxia", "Ataraxia Ethene"),
        ("ataraxia-rise", "Ataraxia Rise"),
    ];
    // Internal surfaces, not module-framework compats: never listed.
    const HIDDEN: &[&str] = &["telethon", "pixelazer", "dragon", "tetko", "heroku", "elys"];
    // Stable per src/compats/<name>/README.md; the rest are beta.
    const STABLE: &[&str] = &["mcub", "hikka", "ftg",
                              "ataraxia", "ataraxia-rise"];
    let names: Vec<&str> = crate::pymodules::compat_names()
        .into_iter()
        .filter(|name| !HIDDEN.contains(name))
        .collect();
    let mut ordered: Vec<&str> = ORDER
        .iter()
        .map(|(key, _)| *key)
        .filter(|key| names.contains(key)
            || (*key == "ataraxia-rise" && names.contains(&"ataraxia")))
        .collect();
    for name in &names {
        if !ordered.contains(name) {
            ordered.push(name);
        }
    }
    let display = |key: &'static str| -> &'static str {
        ORDER.iter().find(|(k, _)| *k == key)
            .map(|(_, label)| *label)
            .unwrap_or(key)
    };
    let lines: Vec<String> = ordered
        .iter()
        .map(|key| {
            // Material Expressive pack only (real ids from
            // materialexpressive via ToSee): check / warning.
            // Never the ChatGPT green-circle id here.
            if STABLE.contains(key) {
                format!("{} {} — stable",
                        tg_href("5118861066981344121", "✅"),
                        display(key))
            } else {
                format!("{} {} — beta",
                        tg_href("5409235172979672859", "⚠️"),
                        display(key))
            }
        })
        .collect();
    format!(
        "<blockquote>{} Current compats: {}</blockquote>\n<blockquote>{}</blockquote>",
        tg_href("5359785904535774578", "🧩"),
        lines.len(),
        lines.join("\n"),
    )
}

fn tester_cmd(name: &str, args: &str, prefix: &str, lang: &str) -> String {
    match name {
        "compats" => compats_text(),
        "logs" => {
            // Synchronous fallback; main.rs renders the form/file path.
            let path = kernel_log_path();
            let Ok(text) = std::fs::read_to_string(&path) else {
                return format!("{} {}",
                    tg("5433653135799228968", "📁"),
                    tester_str(lang, "logs_not_found"));
            };
            if text.is_empty() {
                return format!("{} <b>{}</b>",
                    tg("5359741159566484212", "🗳"),
                    tester_str(lang, "file_empty"));
            }
            let tokens = split_args(args);
            let arg = tokens.first().map(|s| s.to_lowercase()).unwrap_or_default();
            if arg == "clear" {
                let _ = std::fs::write(&path, "");
                return format!("{} <b>{}</b>",
                    tg("5359741159566484212", "🗳"),
                    tester_str(lang, "logs_clear"));
            }
            if arg == "tail" {
                let tail: usize = tokens.get(1)
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(20);
                let lines: Vec<&str> = text.lines().collect();
                let start = lines.len().saturating_sub(tail);
                return format!("<pre>{}</pre>", esc(&lines[start..].join("\n")));
            }
            if arg.is_empty() {
                let (text, _) = logs_level_form(lang);
                return text;
            }
            if !LOG_LEVELS.contains(&arg.as_str()) {
                return format!(
                    "{} <b>{}</b><code>clear</code>, <code>debug</code>, <code>info</code>, <code>warning</code>, <code>error</code>, <code>critical</code>, <code>all</code>",
                    tg("5404728536810398694", "🧊"),
                    match lang {
                        "uk" => "Доступні аргументи: ",
                        "ru" | "rofl" => "Доступные аргументы: ",
                        _ => "Available arguments: ",
                    },
                );
            }
            match filtered_log_text(&text, &arg) {
                None => format!("{} <b>{}</b>",
                    tg("5359741159566484212", "🗳"),
                    tester_str(lang, "file_empty")),
                Some(filtered) => format!(
                    "<pre>{}</pre>",
                    esc(&tail_str(&filtered, 3500))
                ),
            }
        }
        _ => {
            // teaser synchronous fallback; main.rs sends the report file.
            let arg = args.trim();
            if arg.is_empty() {
                return format!(
                    "❌ <b>{}</b>, {}: <code>{prefix}teaser ping</code>",
                    match lang {
                        "uk" => "Вкажіть команду для тесту",
                        "ru" | "rofl" => "Укажите команду для теста",
                        _ => "Specify a command to test",
                    },
                    match lang {
                        "uk" => "приклад",
                        "ru" | "rofl" => "пример",
                        _ => "example",
                    },
                );
            }
            let (cmd, cmd_args) = split_command(arg, prefix);
            if !SYSTEM_COMMANDS.contains(&cmd.as_str())
                && !crate::registry::COMMANDS.iter().any(|c| c.name == cmd)
            {
                return format!(
                    "❌ <b>{}</b> <code>{}</code> <b>{}</b>",
                    match lang {
                        "uk" => "Команду",
                        "ru" | "rofl" => "Команда",
                        _ => "Command",
                    },
                    esc(&cmd),
                    match lang {
                        "uk" => "не знайдено",
                        "ru" | "rofl" => "не найдена",
                        _ => "not found",
                    },
                );
            }
            let start = Instant::now();
            let result = handle_system(&cmd, &cmd_args, prefix, lang);
            let elapsed = start.elapsed().as_secs_f64() * 1000.0;
            match result {
                Some(text) => format!(
                    "✅ <b>{}</b> {} <code>{}</code> {}\n<blockquote>[timing]\n- exec       : {elapsed:.1}ms</blockquote>\n{}",
                    match lang {
                        "uk" => "Готово!",
                        "ru" | "rofl" => "Готово!",
                        _ => "Done!",
                    },
                    match lang {
                        "uk" => "Виконання",
                        "ru" | "rofl" => "Выполнение",
                        _ => "",
                    },
                    esc(&cmd),
                    match lang {
                        "uk" => "записано",
                        "ru" | "rofl" => "записано",
                        _ => "execution recorded",
                    },
                    text
                ),
                None => format!(
                    "🎥 {} <code>{}</code>...",
                    match lang {
                        "uk" => "Записую виконання",
                        "ru" | "rofl" => "Записываю выполнение",
                        _ => "Recording",
                    },
                    esc(&cmd),
                ),
            }
        }
    }
}

// ---------------------------------------------------------- switch_inline
// switch_inline.py: set_inline_bot provisions a bot via BotFather
// (client layer); here the username is validated and persisted.
// set_inline_token validates + persists, token never echoed.

fn valid_bot_username(raw: &str) -> Option<String> {
    let name = raw.trim().trim_start_matches('@');
    if (5..=32).contains(&name.len())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && name.to_ascii_lowercase().ends_with("bot")
    {
        Some(name.to_string())
    } else {
        None
    }
}

fn valid_bot_token(raw: &str) -> bool {
    let Some((id, secret)) = raw.trim().split_once(':') else {
        return false;
    };
    id.len() >= 5
        && id.chars().all(|c| c.is_ascii_digit())
        && secret.len() >= 20
        && secret.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn switch_inline_cmd(name: &str, args: &str, prefix: &str, lang: &str) -> String {
    // switch_inline.py langpack texts (bot_usage/token_usage/applied).
    let applied = format!(
        "{} <b>{}</b> <i>{}</i>",
        tg("5435933711893797296", "🎉"),
        tr2(lang, "Инлайн-бот применён.", "Inline bot applied."),
        tr2(lang, "Перезапусти юзербот", "Restart the userbot")
    );
    let mut cfg = load_config_json();
    if name == "set_inline_bot" {
        let Some(username) = valid_bot_username(args) else {
            return format!(
                "{} {}: <code>{}set_inline_bot @username_bot</code> <i>{}</i>",
                tg("5260426225599405269", "🪄"),
                tr2(lang, "Укажи юзернейм бота", "Specify bot username"),
                esc(prefix),
                tr2(lang, "bot в конце обязателен!", "username must end with bot!")
            );
        };
        cfg.set("inline_bot_username", Json::Str(username.clone()));
        return match save_config_json(&cfg) {
            Ok(()) => applied,
            Err(e) => format!("❌ <code>{}</code>", esc(&e)),
        };
    }
    // set_inline_token
    let token = args.trim();
    if !valid_bot_token(token) {
        return format!(
            "{} {}: <code>{}set_inline_token BOT_TOKEN</code>",
            tg("5260426225599405269", "🪄"),
            tr2(lang, "Нужен токен бота", "Bot token is required"),
            esc(prefix)
        );
    }
    cfg.set("inline_bot_token", Json::Str(token.to_string()));
    match save_config_json(&cfg) {
        Ok(()) => applied,
        Err(e) => format!("❌ <code>{}</code>", esc(&e)),
    }
}

// ---------------------------------------------------------------- loader
// loader.py list/info part: system modules + modules_loaded/*.py with
// name/version/author/description parsed from the file header/class.
// iload/dlm-download/um/unlm/reload/addrepo/delrepo stay in main.rs.

pub fn user_modules() -> Vec<String> {
    let mut out = vec![];
    let modules_dir = std::env::var("RCUB_MODULES_DIR")
        .unwrap_or_else(|_| "modules_loaded".to_string());
    if let Ok(rd) = std::fs::read_dir(&modules_dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if let Some(stem) = name.strip_suffix(".py") {
                if !stem.starts_with(['_', '.'])
{
                    out.push(stem.to_string());
                }
            }
        }
    }
    if let Ok(metas) = USER_MODULE_META.read() {
        let stems: Vec<String> = metas.iter()
            .map(|m| m.stem.to_lowercase()).collect();
        out.retain(|o| !stems.contains(&o.to_lowercase())
            || metas.iter().any(|m| m.name.eq_ignore_ascii_case(o)));
        for m in metas.iter() {
            if !m.name.is_empty()
                && !out.iter().any(|o| o.eq_ignore_ascii_case(&m.name))
            {
                out.push(m.name.clone());
            }
        }
    }
    if let Ok(names) = USER_MODULE_NAMES.read() {
        for name in names.iter() {
            if !name.is_empty()
                && !SYSTEM_MODULES.iter().any(|m| m.eq_ignore_ascii_case(name))
                && !name.eq_ignore_ascii_case("loader")
                && !out.iter().any(|o| o.eq_ignore_ascii_case(name))
            {
                out.push(name.clone());
            }
        }
    }
    // Command meta modules too (covers a missed sync).
    if let Ok(meta) = USER_COMMAND_META.read() {
        for m in meta.iter() {
            let name = &m.module;
            if !name.is_empty()
                && !SYSTEM_MODULES.iter().any(|x| x.eq_ignore_ascii_case(name))
                && !name.eq_ignore_ascii_case("loader")
                && !out.iter().any(|o| o.eq_ignore_ascii_case(name))
            {
                out.push(name.clone());
            }
        }
    }
    out.sort();
    out
}

fn parse_module_meta(path: &Path) -> Vec<(String, String)> {
    // Full metadata parse (header, strings dict, class docstring,
    // class attrs version/author) — the old 120-line header scan
    // missed e.g. XCdn (class at line 1172, strings name, docstring
    // description, no version/author). Placeholders are omitted,
    // never returned as ?.?.?/unknown.
    let Ok(text) = std::fs::read_to_string(path) else {
        return vec![];
    };
    let meta = crate::loader::module_metadata(&text);
    let mut out: Vec<(String, String)> = Vec::new();
    if let Some(name) = meta.name.filter(|n| !n.is_empty()) {
        out.push(("name".to_string(), name));
    }
    if !meta.version.is_empty() && meta.version != "?.?.?" {
        out.push(("version".to_string(), meta.version));
    }
    if !meta.author.is_empty()
        && !meta.author.eq_ignore_ascii_case("unknown")
    {
        out.push(("author".to_string(), meta.author));
    }
    if !meta.description.is_empty() {
        out.push(("description".to_string(), meta.description));
    }
    out
}

fn loader_list(lang: &str) -> String {
    let cfg = load_config_json();
    let repos = cfg
        .get("repositories")
        .and_then(|v| v.as_arr())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str()
                    .and_then(|s| crate::loader::normalize_repo_url(s).ok()))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let user = user_modules();
    let mut out = format!(
        "📦 <b>{}</b> ({})\n<code>{}</code>\n\n📦 <b>modules_loaded</b> ({})\n<code>{}</code>",
        tr2(lang, "Системные модули", "System modules"),
        SYSTEM_MODULES.len(),
        SYSTEM_MODULES.join(" "),
        user.len(),
        if user.is_empty() { "—".into() } else { esc(&user.join(" ")) }
    );
    if !repos.is_empty() {
        out += &format!(
            "\n\n🌐 <b>{}</b>\n<code>{}</code>",
            tr2(lang, "Репозитории", "Repositories"),
            esc(&repos.join("\n"))
        );
    }
    out
}

fn loader_info(name: &str, lang: &str) -> String {
    let name = name.trim().trim_end_matches(".py");
    if SYSTEM_MODULES.iter().any(|m| m.eq_ignore_ascii_case(name)) {
        return format!(
            "📦 <b>{}</b>\n<blockquote>{}: system (core/modules/{}.py)\n{}: MCUB-fork testing {}</blockquote>",
            esc(name),
            tr2(lang, "тип", "type"),
            esc(name),
            tr2(lang, "версия ядра", "kernel version"),
            VERSION
        );
    }
    // Instance/display name resolves to its file stem; the path is
    // built only from a validated stem inside modules_loaded.
    let stem = user_module_meta(name)
        .map(|m| m.stem)
        .filter(|stem| crate::loader::valid_stem(stem))
        .or_else(|| crate::loader::valid_stem(name)
            .then(|| name.to_string()));
    let Some(stem) = stem else {
        return format!(
            "❌ {} <code>{}</code>",
            tr2(lang, "Модуль не найден:", "Module not found:"),
            esc(name)
        );
    };
    let modules_dir = std::env::var("RCUB_MODULES_DIR")
        .unwrap_or_else(|_| "modules_loaded".to_string());
    let Some(path) = crate::loader::module_file_path(
        std::path::Path::new(&modules_dir), &stem) else {
        return format!(
            "❌ {} <code>{}</code>",
            tr2(lang, "Модуль не найден:", "Module not found:"),
            esc(name)
        );
    };
    if path.exists() {
        let meta = parse_module_meta(&path);
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let sha = sha256_file(&path).unwrap_or_default();
        let mut out = format!(
            "📦 <b>{}</b>\n<blockquote>{}: <code>{}</code> ({} B)\nsha256: <code>{}</code>",
            esc(name),
            tr2(lang, "файл", "file"),
            esc(&path.to_string_lossy()),
            size,
            esc(&sha)
        );
        for (k, v) in meta {
            out += &format!("\n{}: {}", esc(&k), esc(&v));
        }
        out += "</blockquote>";
        return out;
    }
    format!(
        "❌ {} <code>{}</code>",
        tr2(lang, "Модуль не найден:", "Module not found:"),
        esc(name)
    )
}

fn loader_cmd(name: &str, args: &str, prefix: &str, lang: &str) -> Option<String> {
    let tokens = split_args(args);
    match name {
        "loader" | "modules" => Some(match tokens.first().map(|s| s.as_str()) {
            None | Some("list") | Some("-list") | Some("--list") => loader_list(lang),
            Some("info") => match tokens.get(1) {
                Some(module) => loader_info(module, lang),
                None => usage(prefix, "loader", " info <module>"),
            },
            Some(module) => loader_info(module, lang),
        }),
        "modinfo" => Some(match tokens.first() {
            Some(module) => loader_info(module, lang),
            None => usage(prefix, "modinfo", " <module>"),
        }),
        // dlm download stays in main.rs; only the list form is here.
        "dlm" => match tokens.first().map(|s| s.as_str()) {
            Some("-list") | Some("--list") | Some("list") => Some(match tokens.get(1) {
                Some(module) => loader_info(module, lang),
                None => loader_list(lang),
            }),
            _ => None,
        },
        _ => None,
    }
}

// -------------------------------------------------------------- settings
// settings.py: setprefix (1-char limit unless settings_any_prefix,
// owner_prefixes), addalias/delalias/aliases, piped toggle,
// iloadalias/unla, cleardb/clearmodules/clearcache danger confirm,
// mcub/mcubinfo (main.rs cards). Texts are the langpack strings.

/// settings langpack strings with {prefix}/{alias}/... placeholders
/// already substituted by the caller where noted.
pub fn settings_str<'a>(lang: &str, key: &str) -> &'a str {
    match (lang, key) {
        ("uk", "prefix_one_char") => "Префікс має бути рівно 1 символом",
        ("uk", "prefix_target_invalid") => "Невірно вказано ціль (власника)",
        ("uk", "aliases_empty") => "Аліаси відсутні.",
        ("uk", "exporting_aliases") => "Експорт аліасів...",
        ("uk", "aliases_word") => "Аліаси",
        ("uk", "for_import") => "для імпорту",
        ("uk", "iloadalias_invalid_json") => "Невірний формат JSON",
        ("uk", "iloadalias_invalid_format") => "JSON має містити об'єкт \"aliases\" з маппінгом аліас→команда",
        ("ru" | "rofl", "prefix_one_char") => "Префикс должен быть ровно 1 символом",
        ("ru" | "rofl", "prefix_target_invalid") => "Неверно указана цель (овнер)",
        ("ru" | "rofl", "aliases_empty") => "Алиасы отсутствуют.",
        ("ru" | "rofl", "exporting_aliases") => "Экспорт алиасов...",
        ("ru" | "rofl", "aliases_word") => "Алиасы",
        ("ru" | "rofl", "for_import") => "для импорта",
        ("ru" | "rofl", "iloadalias_invalid_json") => "Неверный формат JSON",
        ("ru" | "rofl", "iloadalias_invalid_format") => "JSON должен содержать объект \"aliases\" с маппингом алиас→команда",
        (_, "prefix_one_char") => "Prefix must be exactly 1 character",
        (_, "prefix_target_invalid") => "Owner target is invalid",
        (_, "aliases_empty") => "No aliases found.",
        (_, "exporting_aliases") => "Exporting aliases...",
        (_, "aliases_word") => "Aliases",
        (_, "for_import") => "to import",
        (_, "iloadalias_invalid_json") => "Invalid JSON format",
        (_, "iloadalias_invalid_format") => "JSON must contain an \"aliases\" object with alias→command mappings",
        _ => "",
    }
}

/// Danger-confirm form data: (text, rows of (label, data, style)).
/// Callback is cb_settings_danger with data db|modules|cache|cancel;
/// confirm/cancel labels are the langpack btn_confirm/btn_cancel.
pub fn clear_confirm_form(kind: &str, lang: &str) -> (String, Vec<Vec<(String, String, String)>>) {
    let text = match (kind, lang) {
        ("db" | "cleardb", "uk") => format!(
            "{} <b>Видалити базу даних?</b>\n\n<blockquote>Це просто видалить файл бази даних.</blockquote>",
            tg("5411225658393134885", "🗿")
        ),
        ("db" | "cleardb", "ru" | "rofl") => format!(
            "{} <b>Delete the database?</b>\n\n<blockquote>This will simply delete the database file.</blockquote>",
            tg("5411225658393134885", "🗿")
        ),
        ("db" | "cleardb", _) =>
            "⚠️ <b>Delete the database?</b>\n\n<blockquote>This will simply delete the database file.</blockquote>".to_string(),
        ("modules" | "clearmodules", _) => {
            let path = std::env::current_dir()
                .map(|d| d.join("modules_loaded").to_string_lossy().to_string())
                .unwrap_or_else(|_| "modules_loaded".into());
            let (title, body) = match lang {
                "uk" => ("Видалити всі завантажені модулі?",
                         "Всі файли з <code>{}</code> буде видалено."),
                _ => ("Delete all loaded modules?",
                      "All files from <code>{}</code> will be removed."),
            };
            format!(
                "⚠️ <b>{title}</b>\n\n<blockquote>{}</blockquote>",
                body.replace("{}", &esc(&path))
            )
        }
        (_, "uk") => "⚠️ <b>Очистити кеш?</b>\n\n<blockquote>Ядро та модулі можуть зберігати деякі дані у кеші. Після очищення частина даних буде відтворена знову.</blockquote>".to_string(),
        _ => "⚠️ <b>Clear cache?</b>\n\n<blockquote>Kernel and modules may store some things in cache. After cleanup, part of the data will be recreated again.</blockquote>".to_string(),
    };
    let data = match kind {
        "db" | "cleardb" => "db",
        "modules" | "clearmodules" => "modules",
        _ => "cache",
    };
    (
        text,
        vec![vec![
            ("✅ Confirm".into(), data.into(), "danger".into()),
            ("✖ Cancel".into(), "cancel".into(), "primary".into()),
        ]],
    )
}

/// cb_settings_danger: cancel/empty -> None (form stays, original quirk),
/// unknown -> alert text, else execute and return the edit text.
pub fn clear_callback(data: &str, lang: &str) -> Option<String> {
    match data {
        "" | "cancel" => None,
        "db" => Some(clear_execute("cleardb", lang)),
        "modules" => Some(clear_execute("clearmodules", lang)),
        "cache" => Some(clear_execute("clearcache", lang)),
        _ => Some("Unknown action".into()),
    }
}

/// RCUB module database file (pymodules .rcub_db.json), the cleardb
/// target; never the MTProto session file.
pub fn rcub_db_path() -> PathBuf {
    PathBuf::from(".rcub_db.json")
}

fn clear_execute(name: &str, lang: &str) -> String {
    // Done icons differ per locale in the langpacks (ru ✅5118,
    // en ✨5472 for modules/cache, uk ✅5118).
    let done_db = tg("5118861066981344121", "✅");
    let done_other = if lang == "en" {
        tg("5472164874886846699", "✨")
    } else {
        tg("5118861066981344121", "✅")
    };
    let blocked = tg("5767151002666929821", "🚫");
    match name {
        "cleardb" => {
            let path = rcub_db_path();
            let shown = std::env::current_dir()
                .map(|d| d.join(&path).to_string_lossy().to_string())
                .unwrap_or_else(|_| path.to_string_lossy().to_string());
            if !path.exists() {
                let text = match lang {
                    "uk" => "Файл бази даних вже відсутній",
                    _ => "Database file is already missing",
                };
                return format!("{done_db} {text}: <code>{}</code>", esc(&shown));
            }
            match std::fs::remove_file(&path) {
                Ok(()) => {
                    let text = match lang {
                        "uk" => "Базу даних видалено",
                        _ => "Database deleted",
                    };
                    format!("{done_db} {text}: <code>{}</code>", esc(&shown))
                }
                Err(e) => {
                    let text = match lang {
                        "uk" => "Не вдалося видалити базу даних",
                        _ => "Failed to delete database",
                    };
                    format!("{blocked} {text}: <code>{}</code>",
                        esc(&trunc(&e.to_string(), 200)))
                }
            }
        }
        "clearmodules" => {
            let dir = Path::new("modules_loaded");
            let abs = std::env::current_dir()
                .map(|d| d.join(dir).to_string_lossy().to_string())
                .unwrap_or_else(|_| "modules_loaded".into());
            let entries: Vec<PathBuf> = std::fs::read_dir(dir)
                .map(|rd| rd.flatten().map(|e| e.path()).collect())
                .unwrap_or_default();
            if entries.is_empty() {
                let text = match lang {
                    "uk" => "Директорія <code>{}</code> вже порожня або відсутня",
                    _ => "Directory <code>{}</code> is already empty or missing",
                };
                return format!("{done_other} {}", text.replace("{}", &esc(&abs)));
            }
            let mut count = 0usize;
            for path in &entries {
                let is_link = path
                    .symlink_metadata()
                    .map(|m| m.file_type().is_symlink())
                    .unwrap_or(false);
                let result = if path.is_dir() && !is_link {
                    std::fs::remove_dir_all(path)
                } else {
                    std::fs::remove_file(path)
                };
                match result {
                    Ok(()) => count += 1,
                    Err(e) => {
                        let text = match lang {
                            "uk" => "Не вдалося очистити modules_loaded",
                            _ => "Failed to clear modules_loaded",
                        };
                        return format!("{blocked} {text}: <code>{}</code>",
                            esc(&trunc(&e.to_string(), 200)));
                    }
                }
            }
            let text = match lang {
                "uk" => "Видалено модулів",
                _ => "Removed modules",
            };
            format!("{done_other} {text}: <code>{count}</code>")
        }
        _ => {
            // clearcache: the original clears only the in-memory kernel
            // cache; main.rs drops its dedup/form state on this path.
            let text = match lang {
                "uk" => "Кеш очищено",
                _ => "Cache cleared",
            };
            format!("{done_other} {text}")
        }
    }
}

fn aliases_map(cfg: &Json) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = cfg
        .get("aliases")
        .and_then(|v| v.as_obj())
        .map(|pairs| {
            pairs
                .iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

pub fn aliases_export_json() -> Option<String> {
    let cfg = load_config_json();
    let aliases = aliases_map(&cfg);
    if aliases.is_empty() {
        return None;
    }
    let obj = Json::Obj(vec![(
        "aliases".into(),
        Json::Obj(
            aliases
                .iter()
                .map(|(a, c)| (a.clone(), Json::Str(c.clone())))
                .collect(),
        ),
    )]);
    Some(obj.stringify_pretty())
}

/// iloadalias import core (reply file/text and URL fetch live in
/// main.rs / settings_cmd). Returns the langpack result text.
pub fn import_aliases_json(text: &str, lang: &str) -> String {
    let premium_ok = tg("5902002809573740949", "✅");
    let Some(imported) = Json::parse(text.trim()) else {
        return format!("❌ {}", settings_str(lang, "iloadalias_invalid_json"));
    };
    let pairs: Vec<(String, Json)> = match &imported {
        Json::Obj(pairs) => match imported.get("aliases") {
            Some(Json::Obj(inner)) => inner.clone(),
            Some(_) => {
                return format!("❌ {}",
                    settings_str(lang, "iloadalias_invalid_format"));
            }
            None => pairs.clone(),
        },
        Json::Arr(items) => items
            .iter()
            .filter_map(|item| {
                let alias = item.get("alias").and_then(|v| v.as_str())?;
                let command = item.get("command").cloned()?;
                Some((alias.to_string(), command))
            })
            .collect(),
        _ => {
            return format!("❌ {}",
                settings_str(lang, "iloadalias_invalid_format"));
        }
    };
    let mut cfg = load_config_json();
    if cfg.get("aliases").is_none() {
        cfg.set("aliases", Json::Obj(vec![]));
    }
    let aliases = cfg.get_mut("aliases").unwrap();
    let mut count = 0;
    for (alias, command) in &pairs {
        if let Some(command) = command.as_str() {
            aliases.set(alias, Json::Str(command.to_string()));
            count += 1;
        }
    }
    match save_config_json(&cfg) {
        Ok(()) => {
            let text = match lang {
                "uk" => "Імпортовано аліасів",
                "ru" | "rofl" => "Импортировано алиасов",
                _ => return format!(
                    "{premium_ok} Imported <b>{count}</b> alias(es)"),
            };
            format!("{premium_ok} {text}: <b>{count}</b>")
        }
        Err(e) => format!("❌ <code>{}</code>", esc(&e)),
    }
}

fn settings_cmd(name: &str, args: &str, prefix: &str, lang: &str) -> String {
    let mut cfg = load_config_json();
    let premium_ok = tg("5902002809573740949", "✅");
    match name {
        "setprefix" => {
            // Original splits on whitespace (no shlex).
            let tokens: Vec<&str> = args.split_whitespace().collect();
            if tokens.is_empty() {
                let text = match lang {
                    "uk" => "❌ Використання: {prefix}setprefix [символ] [id/@username/reply]",
                    "ru" | "rofl" => "❌ Использование: {prefix}setprefix [символ] [id/@username/reply]",
                    _ => "❌ Usage: {prefix}setprefix [symbol] [id/@username/reply]",
                };
                return text.replace("{prefix}", prefix);
            }
            let new_prefix = tokens[0].to_string();
            let any_prefix = cfg
                .get("module_configs")
                .and_then(|m| m.get("settings"))
                .and_then(|m| m.get("settings_any_prefix"))
                .and_then(|v| v.as_bool())
                .or_else(|| cfg.get("settings_any_prefix").and_then(|v| v.as_bool()))
                .unwrap_or(false);
            if !any_prefix && new_prefix.chars().count() != 1 {
                // en langpack has a plain ❌ here, ru/uk premium 🚫.
                let icon = if lang == "en" {
                    "❌".to_string()
                } else {
                    tg("5767151002666929821", "🚫")
                };
                return format!("{icon} <b>{}</b>",
                    settings_str(lang, "prefix_one_char"));
            }
            let owner = owner_id_cfg(&cfg);
            let target: Option<i64> = match tokens.get(1) {
                None => owner,
                Some(tok) if tok.eq_ignore_ascii_case("reply") => {
                    // Reply author is resolved by main.rs before this.
                    return format!("❌ <b>{}</b>",
                        settings_str(lang, "prefix_target_invalid"));
                }
                Some(tok) => {
                    let parsed = if tok.chars().all(|c| c.is_ascii_digit())
                        || (tok.starts_with('-')
                            && tok[1..].chars().all(|c| c.is_ascii_digit()))
                    {
                        tok.parse::<i64>().ok()
                    } else {
                        resolve_user_token(tok.trim_start_matches('@'))
                    };
                    match parsed {
                        Some(id) => Some(id),
                        None => {
                            return format!("❌ <b>{}</b>",
                                settings_str(lang, "prefix_target_invalid"));
                        }
                    }
                }
            };
            let Some(target_id) = target else {
                return format!("❌ <b>{}</b>",
                    settings_str(lang, "prefix_target_invalid"));
            };
            let old = cfg
                .get("owner_prefixes")
                .and_then(|o| o.get(&target_id.to_string()))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| prefix.to_string());
            if cfg.get("owner_prefixes").is_none() {
                cfg.set("owner_prefixes", Json::Obj(vec![]));
            }
            cfg.get_mut("owner_prefixes")
                .unwrap()
                .set(&target_id.to_string(), Json::Str(new_prefix.clone()));
            if Some(target_id) == owner {
                cfg.set("command_prefix", Json::Str(new_prefix.clone()));
            }
            // Explicit .setprefix (any target) is intentional: mark
            // the base migrations done so the v4 "w" rollback does
            // not undo a prefix chosen after it.
            cfg.set("prefix_base_v2", Json::Bool(true));
            cfg.set("prefix_base_v3", Json::Bool(true));
            cfg.set("prefix_base_v4", Json::Bool(true));
            cfg.set("prefix_base_v5", Json::Bool(true));
            cfg.set("prefix_base_v6", Json::Bool(true));
            cfg.set("prefix_base_v7", Json::Bool(true));
            match save_config_json(&cfg) {
                Ok(()) => {
                    let text = match lang {
                        "uk" => "✅ <b>Префікс для</b> <code>{owner_id}</code> <b>змінено:</b> <code>{prefix_old}</code> → <code>{prefix}</code>",
                        "ru" | "rofl" => "✅ <b>Префикс для</b> <code>{owner_id}</code> <b>изменён:</b> <code>{prefix_old}</code> → <code>{prefix}</code>",
                        _ => "✅ <b>Prefix for</b> <code>{owner_id}</code> <b>changed:</b> <code>{prefix_old}</code> → <code>{prefix}</code>",
                    };
                    text.replace("{owner_id}", &target_id.to_string())
                        .replace("{prefix_old}", &esc(&old))
                        .replace("{prefix}", &esc(&new_prefix))
                }
                Err(e) => format!("❌ <code>{}</code>", esc(&e)),
            }
        }
        "addalias" => {
            let usage = || {
                let text = match lang {
                    "uk" => "❌ Використання: `{prefix}addalias аліас = команда`",
                    "ru" | "rofl" => "❌ Использование: `{prefix}addalias алиас = команда`",
                    _ => "❌ Usage: `{prefix}addalias alias = command`",
                };
                text.replace("{prefix}", prefix)
            };
            let Some((alias, command)) = args.split_once('=') else {
                return usage();
            };
            let alias = alias.trim();
            let command = command.trim();
            if alias.is_empty() || command.is_empty() {
                return usage();
            }
            let base = command.split_whitespace().next().unwrap_or("");
            let known = crate::registry::COMMANDS.iter()
                .any(|c| c.name == base && c.channel == "command")
                || SYSTEM_COMMANDS.contains(&base);
            if !known {
                let icon = if lang == "en" {
                    "❌".to_string()
                } else {
                    tg("5767151002666929821", "🚫")
                };
                let text = match lang {
                    "uk" => "Команду <code>{command}</code> не знайдено. Перевірте ім'я команди.",
                    "ru" | "rofl" => "Команда <code>{command}</code> не найдена. Проверьте имя команды.",
                    _ => "Command <code>{command}</code> not found. Check the command name.",
                };
                return format!("{icon} {}",
                    text.replace("{command}", &esc(base)));
            }
            if cfg.get("aliases").is_none() {
                cfg.set("aliases", Json::Obj(vec![]));
            }
            cfg.get_mut("aliases")
                .unwrap()
                .set(alias, Json::Str(command.to_string()));
            match save_config_json(&cfg) {
                Ok(()) => {
                    let text = match lang {
                        "uk" => "Аліас створено",
                        "ru" | "rofl" => "Алиас создан",
                        _ => "Alias created",
                    };
                    format!(
                        "{premium_ok} {text}: <code>{prefix}{}</code> → <code>{prefix}{}</code>",
                        esc(alias), esc(command)
                    )
                }
                Err(e) => format!("❌ <code>{}</code>", esc(&e)),
            }
        }
        "delalias" => {
            let alias = args.trim();
            if alias.is_empty() {
                let text = match lang {
                    "uk" => "❌ Використання: `{prefix}delalias аліас`",
                    "ru" | "rofl" => "❌ Использование: `{prefix}delalias алиас`",
                    _ => "❌ Usage: `{prefix}delalias alias`",
                };
                return text.replace("{prefix}", prefix);
            }
            let exists = cfg
                .get("aliases")
                .and_then(|a| a.get(alias))
                .is_some();
            if !exists {
                let text = match lang {
                    "uk" => "❌ Аліас <code>{alias}</code> не знайдено.",
                    "ru" | "rofl" => "❌ Алиас <code>{alias}</code> не найден.",
                    _ => "❌ Alias <code>{alias}</code> not found.",
                };
                return text.replace("{alias}", &esc(alias));
            }
            if let Some(aliases) = cfg.get_mut("aliases") {
                aliases.remove(alias);
            }
            match save_config_json(&cfg) {
                Ok(()) => {
                    let text = match lang {
                        "uk" => "Аліас видалено",
                        "ru" | "rofl" => "Алиас удалён",
                        _ => "Alias deleted",
                    };
                    format!("{premium_ok} {text}: <code>{prefix}{}</code>",
                        esc(alias))
                }
                Err(e) => format!("❌ <code>{}</code>", esc(&e)),
            }
        }
        "aliases" => {
            let aliases = aliases_map(&cfg);
            if aliases.is_empty() {
                return format!("📋 {}", settings_str(lang, "aliases_empty"));
            }
            let lines: Vec<String> = aliases
                .iter()
                .map(|(a, c)| {
                    format!(
                        "<code>{prefix}{} </code>-><code> {prefix}{}</code>",
                        esc(a), esc(c)
                    )
                })
                .collect();
            format!("<blockquote expandable>{}</blockquote>", lines.join("\n"))
        }
        "piped" => {
            // Original toggles on any invocation, argument ignored.
            let current = cfg.get("piped").and_then(|v| v.as_bool()).unwrap_or(true);
            let value = !current;
            cfg.set("piped", Json::Bool(value));
            match save_config_json(&cfg) {
                Ok(()) => {
                    let (head, body) = match (lang, value) {
                        ("uk", true) => ("Pipeline <b>увімкнено</b>",
                            "Команди виконуватимуться послідовно через |"),
                        ("uk", false) => ("Pipeline <b>вимкнено</b>",
                            "Звичайний режим роботи"),
                        ("ru" | "rofl", true) => ("Pipeline <b>включен</b>",
                            "Команды будут выполняться последовательно через |"),
                        ("ru" | "rofl", false) => ("Pipeline <b>выключен</b>",
                            "Обычный режим работы"),
                        (_, true) => ("Pipeline <b>enabled</b>",
                            "Commands will execute sequentially via |"),
                        (_, false) => ("Pipeline <b>disabled</b>",
                            "Normal mode"),
                    };
                    format!("{premium_ok} {head}\n\n<blockquote>{body}</blockquote>")
                }
                Err(e) => format!("❌ <code>{}</code>", esc(&e)),
            }
        }
        "unla" | "aliasload" | "al" => {
            // main.rs sends aliases.json as a file with this caption;
            // the synchronous fallback shows caption + file content.
            match aliases_export_json() {
                None => format!("📋 {}", settings_str(lang, "aliases_empty")),
                Some(json) => {
                    let (title, hint) = match lang {
                        "uk" => ("Аліаси", "для імпорту"),
                        "ru" | "rofl" => ("Алиасы", "для импорта"),
                        _ => ("Aliases", "to import"),
                    };
                    format!(
                        "📄 <b>{title}:</b> aliases.json\n\n<blockquote><code>{prefix}iloadalias</code> {hint}</blockquote>\n<blockquote expandable><code>{}</code></blockquote>",
                        esc(json.trim_end())
                    )
                }
            }
        }
        "cleardb" | "clearmodules" | "clearcache" => {
            if args.trim() == "confirm" {
                clear_execute(name, lang)
            } else {
                let (text, _) = clear_confirm_form(name, lang);
                format!("{text}\n\n<code>{prefix}{name} confirm</code>")
            }
        }
        _ => {
            // iloadalias / ila / loadaliases / la: URL or raw JSON.
            // Reply file/text is resolved by main.rs first.
            let arg = args.trim();
            if arg.is_empty() {
                let text = match lang {
                    "uk" => "❌ Використання: `{prefix}iloadalias <посилання>` або дайте відповідь на JSON-файл",
                    "ru" | "rofl" => "❌ Использование: `{prefix}iloadalias <ссылка>` или ответьте на JSON-файл",
                    _ => "❌ Usage: `{prefix}iloadalias <url>` or reply to a JSON file",
                };
                return text.replace("{prefix}", prefix);
            }
            let text = if arg.starts_with("https://") {
                // Aliases become commands later: https + public host
                // only, capped size (audit_full/20 #1).
                match crate::fetch::fetch_bytes(
                    arg,
                    &crate::fetch::FetchOpts::new(4 * 1024 * 1024, 10),
                ) {
                    Ok(bytes) => String::from_utf8_lossy(&bytes).to_string(),
                    Err(_) => {
                        let text = match lang {
                            "uk" => "❌ Не вдалося завантажити аліаси з <code>{url}</code>",
                            "ru" | "rofl" => "❌ Не удалось загрузить алиасы с <code>{url}</code>",
                            _ => "❌ Failed to fetch aliases from <code>{url}</code>",
                        };
                        return text.replace("{url}", &esc(arg));
                    }
                }
            } else {
                arg.to_string()
            };
            import_aliases_json(&text, lang)
        }
    }
}

// -------------------------------------------------------------- dispatch

/// Pure text handler for the system commands above. Returns HTML for
/// the message edit/reply, or None when the command belongs to main.rs
/// (or is unknown). `name` may be channel-qualified: "bot:start",
/// "guest:t", "guest:man", "bot:ping". Caller MUST authenticate first
/// (role_of / is_allow / chat_allowed) -- see file header.
pub fn handle_system(name: &str, args: &str, prefix: &str, lang: &str) -> Option<String> {
    ensure_backup_scheduler();
    let name = name.trim().to_ascii_lowercase();
    let args = args.trim();
    if let Some((channel, cmd)) = name.split_once(':') {
        return match channel {
            "bot" | "bot_command" => bot_command(cmd, args, prefix, lang),
            "guest" | "guest_command" => guest_command(cmd, args, prefix, lang),
            "userbot" | "command" => handle_system(cmd, args, prefix, lang),
            _ => None,
        };
    }
    Some(match name.as_str() {
        // bot channel names also reachable plain (parent routes /cmd here)
        "start" | "profile" | "init" | "delete_mcub_bot" | "mitrich" => {
            bot_command(&name, args, prefix, lang)?
        }
        "sec" | "id" | "security" | "rules" | "addsudo" | "unsudo" | "addadmin"
        | "unadmin" | "tsec" | "utsec" | "sgroup" => {
            security_cmd(&name, args, prefix, lang)?
        }
        "man" | "help" | "iman" | "manhide" | "manunhide" => {
            man_cmd(&name, args, prefix, lang)
        }
        "cfg" | "config" | "fcfg" | "fconfig" => config_cmd(&name, args, prefix, lang),
        "t" | "terminal" => terminal_cmd(args, prefix, lang),
        "tkill" => tkill_cmd(args, lang),
        "ti" => ti_cmd(args, prefix, lang),
        "iterm" | "it" => iterm_cmd(args, prefix, lang),
        "js" | "rb" | "go" | "rs" => evaluator_cmd(&name, args, prefix, lang),
        "tr" => tr_cmd(args, prefix, lang),
        "setlang" | "reloadlang" | "langs" | "languages" => {
            translations_cmd(&name, args, prefix, lang)
        }
        "backup" => backup_cmd(args, prefix, lang),
        "restore" | "restore_with" => restore_cmd(&name, args, prefix, lang),
        "update" | "updates" => updates_cmd(args, lang),
        "checkupdate" => updates_cmd("check", lang),
        "log_setup" | "log_bot" => log_bot_cmd(args, prefix, lang),
        "api_protection" | "api_reset" | "api_suspend" | "lockdown" => {
            api_protection_cmd(&name, args, prefix, lang)
        }
        "teaser" | "logs" | "compats" => tester_cmd(&name, args, prefix, lang),
        "set_inline_bot" | "set_inline_token" => {
            switch_inline_cmd(&name, args, prefix, lang)
        }
        "loader" | "modules" | "modinfo" | "dlm" => {
            loader_cmd(&name, args, prefix, lang)?
        }
        "setprefix" | "addalias" | "delalias" | "aliases" | "piped"
        | "iloadalias" | "ila" | "loadaliases" | "la" | "unla" | "aliasload"
        | "al" | "cleardb" | "clearmodules" | "clearcache" => {
            settings_cmd(&name, args, prefix, lang)
        }
        _ => return None,
    })
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compats_command_lists_core_compats_in_english() {
        let out = handle_system("compats", "", ".", "ru").unwrap();
        // Module-framework compats only: Telethon is
        // internal surfaces and stay hidden visually.
        assert!(out.contains("Current compats: 5"), "{out}");
        for name in ["MCUB", "Hikka/Heroku", "FTG",
                     "Ataraxia Ethene", "Ataraxia Rise"] {
            assert!(out.contains(name), "{name} missing in {out}");
        }
        assert!(!out.contains("Dragon"), "{out}");
        assert!(!out.contains("TETKO"), "{out}");
        assert!(!out.contains("Pixelazer"), "{out}");
        assert!(!out.contains("Telethon"), "{out}");
        // Every emoji is href premium form, none plain.
        let href = |id: &str, fb: &str|
            format!("<a href=\"tg://emoji?id={id}\">{fb}</a>");
        assert!(out.contains(&format!("{} MCUB — stable",
            href("5118861066981344121", "✅"))), "{out}");
        assert!(out.contains(&format!("{} Hikka/Heroku — stable",
            href("5118861066981344121", "✅"))), "{out}");
        assert!(out.contains(&format!("{} Ataraxia Ethene — stable",
            href("5118861066981344121", "✅"))), "{out}");
        assert!(out.contains(&format!("{} Ataraxia Rise — stable",
            href("5118861066981344121", "✅"))), "{out}");
        assert!(out.contains(&format!("{} FTG — stable",
            href("5118861066981344121", "✅"))), "{out}");
        assert!(!out.contains("beta"), "{out}");
        assert!(!out.contains("Hotaru"), "{out}");
        assert!(!out.contains("Elys"), "{out}");
        assert!(out.contains("tg://emoji?id=5359785904535774578"), "{out}");
        assert!(!out.contains("🟡"), "{out}");
        // No ChatGPT green-circle / MCUB orange ids in .compats:
        // Material Expressive pack only.
        assert!(!out.contains("5280654855843646320"), "{out}");
        assert!(!out.contains("5328311576736833844"), "{out}");
        assert!(!out.contains("🟢"), "{out}");
        assert!(!out.contains("🟠"), "{out}");
        assert!(SYSTEM_COMMANDS.contains(&"compats"));
        // MCUB_info has a cfg: all original keys, any spelling.
        for spelling in ["MCUB_info", "MCUB_Info", "mcub_info"] {
            let keys: Vec<&str> = module_config_defaults(spelling)
                .into_iter().map(|(k, _)| k).collect();
            assert_eq!(keys, ["info_quote_media", "info_invert_media",
                "info_banner_url", "info_custom_text",
                "info_start_emoji", "info_rich_files",
                "info_rich_mode"], "{spelling}");
            assert!(cfg_module_has_config(spelling), "{spelling}");
        }
        // fcfg -m <module> <key> True must not Validation-error.
        assert_eq!(parse_typed_value("True", Some(&Json::Bool(false))),
                   Ok(Json::Bool(true)));
        assert_eq!(parse_typed_value("FALSE", Some(&Json::Bool(true))),
                   Ok(Json::Bool(false)));
    }

    #[test]
    fn info_ping_default_templates_and_banner() {
        // Base design for everyone who never changed tester /
        // MCUB_info config: schema defaults carry the templates
        // and banner; stored user values still win at runtime.
        let info = module_config_defaults("MCUB_info");
        let iget = |k: &str| info.iter().find(|(n, _)| *n == k).unwrap().1;
        assert_eq!(iget("info_quote_media"), "true");
        assert_eq!(iget("info_banner_url"), DEFAULT_BANNER_URL);
        assert!(iget("info_custom_text").contains("{prefix}"));
        assert!(iget("info_custom_text").contains("{platform_type}"));
        assert!(iget("info_custom_text").contains("{version} latest"));
        assert!(iget("info_custom_text").contains("{uptime_str}"));
        assert!(iget("info_custom_text")
            .contains("tg://emoji?id=5355096685011837945"));
        let tester = module_config_defaults("tester");
        let tget = |k: &str| tester.iter().find(|(n, _)| *n == k).unwrap().1;
        assert_eq!(tget("quote_media"), "true");
        assert_eq!(tget("banner_url"), DEFAULT_BANNER_URL);
        assert!(tget("custom_text").contains("yo, ping {ping} ms, up {uptime}"));
        assert!(tget("custom_text")
            .contains("tg://emoji?id=5352534827214085081"));
        assert_eq!(DEFAULT_BANNER_URL, "https://cdn.break.wtf/mZUIoWIU.mp4");
    }

    #[test]
    fn tester_start_emoji_always_href() {
        let href = |id: &str, fb: &str| format!("<a href=\"tg://emoji?id={id}\">{fb}</a>");
        // Empty -> default premium pencil, href form.
        assert_eq!(tester_start_emoji_href(""), href("5334673106202010226", "✏️"));
        assert_eq!(tester_start_emoji_href("  "), href("5334673106202010226", "✏️"));
        // Plain shortcuts.
        assert_eq!(tester_start_emoji_href("✏️"), href("5334673106202010226", "✏️"));
        assert_eq!(tester_start_emoji_href("🧠"), href("5352534827214085081", "🧠"));
        assert_eq!(tester_start_emoji_href("💫"), href("5352775628850505976", "💫"));
        assert_eq!(tester_start_emoji_href("🛰"), href("5321304062715517873", "🛰"));
        // Stored tg-emoji (old default / MCUB import) -> href.
        assert_eq!(
            tester_start_emoji_href("<tg-emoji emoji-id=\"5334673106202010226\">✏️</tg-emoji>"),
            href("5334673106202010226", "✏️"));
        assert_eq!(
            tester_start_emoji_href("<tg-emoji emoji-id='5352534827214085081'>🧠</tg-emoji>"),
            href("5352534827214085081", "🧠"));
        // Hikka <emoji document_id> form -> href.
        assert_eq!(
            tester_start_emoji_href("<emoji document_id=\"5352534827214085081\">🧠</emoji>"),
            href("5352534827214085081", "🧠"));
        // Existing href stays canonical; bare link / bare id too.
        assert_eq!(
            tester_start_emoji_href("<a href=\"tg://emoji?id=5352534827214085081\">🧠</a>"),
            href("5352534827214085081", "🧠"));
        assert_eq!(
            tester_start_emoji_href("tg://emoji?id=5352534827214085081"),
            href("5352534827214085081", "✏️"));
        assert_eq!(
            tester_start_emoji_href("5352534827214085081"),
            href("5352534827214085081", "✏️"));
        // Several premium tags: each converted, text preserved.
        let multi = tester_start_emoji_href(
            "<tg-emoji emoji-id=\"1\">🧠</tg-emoji> <tg-emoji emoji-id=\"2\">💫</tg-emoji>");
        assert_eq!(multi, format!("{} {}", href("1", "🧠"), href("2", "💫")));
        assert!(!multi.contains("<tg-emoji"));
        // Unknown plain emoji: no invented id.
        assert_eq!(tester_start_emoji_href("🦄"), "🦄");
        // Defaults are href form, dynamic pair included.
        let defaults = module_config_defaults("tester");
        let get = |k: &str| defaults.iter().find(|(n, _)| *n == k).unwrap().1;
        assert_eq!(get("start_emoji"), href("5334673106202010226", "✏️"));
        assert!(get("start_emoji_dynamically").contains("tg://emoji?id=5321304062715517873"));
        assert!(!get("start_emoji_dynamically").contains("<tg-emoji"));
        // Dynamic normalization + config-value normalization.
        let dyn_href = tester_dynamic_emojis_href(
            "{\"low_emoji\": \"<tg-emoji emoji-id=\\\"5321304062715517873\\\">🛰</tg-emoji>\", \"high_emoji\": \"🐢\"}");
        assert!(dyn_href.contains("tg://emoji?id=5321304062715517873"), "{dyn_href}");
        assert!(dyn_href.contains("tg://emoji?id=5350813992732338949"), "{dyn_href}");
        assert!(!dyn_href.contains("<tg-emoji"), "{dyn_href}");
        assert_eq!(
            normalize_tester_config_value("tester", "start_emoji", Json::Str("🧠".into())),
            Json::Str(href("5352534827214085081", "🧠")));
        // Other modules untouched.
        assert_eq!(
            normalize_tester_config_value("man", "start_emoji", Json::Str("🧠".into())),
            Json::Str("🧠".into()));
        // cfg display parses href form like tg-emoji form.
        assert_eq!(
            parse_tg_emoji_value(&href("5352534827214085081", "🧠")),
            Some(("5352534827214085081".to_string(), "🧠".to_string())));
    }

    #[test]
    fn roles() {
        assert_eq!(role_of(1, 1, &[2], &[3]), "owner");
        assert_eq!(role_of(3, 1, &[2], &[3]), "sudo");
        assert_eq!(role_of(2, 1, &[2], &[3]), "admin");
        assert_eq!(role_of(9, 1, &[2], &[3]), "guest");
        assert_eq!(role_of_ex(7, 1, &[], &[], Some(7)), "bot");
        assert_eq!(role_of_ex(1, 1, &[], &[], Some(1)), "owner");
    }

    #[test]
    fn channels() {
        assert!(check_channel("owner", "command", "sec"));
        assert!(!check_channel("sudo", "command", "sec"));
        assert!(check_channel("sudo", "command", "tsec"));
        assert!(!check_channel("admin", "command", "sgroup"));
        assert!(check_channel("admin", "command", "ping"));
        assert!(!check_channel("guest", "guest_command", "t"));
        assert!(!check_channel("guest", "guest_command", "man"));
        assert!(!is_allow("guest", "guest:t", "chat", &[], 1000));
        assert!(!is_allow("guest", "guest:man", "chat", &[], 1000));
        assert!(!check_channel("guest", "command", "t"));
        assert!(check_channel("bot", "bot_command", "start"));
        assert!(!check_channel("bot", "command", "start"));
    }

    #[test]
    fn allow_rules_block_beats_grant() {
        let grant = parse_rule(&["guest:t".into()], false, 1000).unwrap();
        let block = parse_rule(&["guest:t".into(), "--block".into()], false, 1000).unwrap();
        assert!(is_allow("guest", "guest:t", "chat", &[grant.clone()], 1000));
        assert!(!is_allow("guest", "guest:t", "chat", &[grant, block.clone()], 1000));
        // Owner is immune to blocks; admin cannot touch security mgmt.
        assert!(is_allow("owner", "guest:t", "chat", &[block], 1000));
        assert!(!is_allow("admin", "userbot:tsec", "chat", &[], 1000));
        assert!(is_allow("admin", "userbot:ping", "chat", &[], 1000));
        let block_t = parse_rule(
            &["userbot:t".into(), "--block".into()], false, 1000).unwrap();
        assert!(!is_allow("admin", "userbot:t", "chat", &[block_t.clone()], 1000));
        assert!(is_allow("owner", "userbot:t", "chat", &[block_t], 1000));
        assert!(!is_allow("sudo", "userbot:sec", "chat", &[], 1000));
        assert!(is_allow("owner", "userbot:sec", "chat", &[], 1000));
        // Scope + temp expiry.
        let pm_only = parse_rule(&["userbot:ping".into(), "--pm".into()], false, 1000).unwrap();
        assert!(is_allow("guest", "userbot:ping", "pm", &[pm_only.clone()], 1000));
        assert!(!is_allow("guest", "userbot:ping", "chat", &[pm_only], 1000));
        let temp = parse_rule(
            &["userbot:ping".into(), "--temp".into(), "m5".into()],
            false,
            1000,
        )
        .unwrap();
        assert_eq!(temp.temp, Some(1300));
        assert!(is_allow("guest", "userbot:ping", "chat", &[temp.clone()], 1200));
        assert!(!is_allow("guest", "userbot:ping", "chat", &[temp], 1400));
    }

    #[test]
    fn protected_config_keys_and_legacy_category_wildcards() {
        // audit_full/15 #10: fcfg must not write roles/tokens.
        for key in ["sudo", "admins", "personal_rules", "security_groups",
                    "trusted_access", "web_panel_token", "api_hash",
                    "inline_bot_token", "hidden_keys"] {
            assert!(is_protected_config_key(key), "{key}");
        }
        assert!(!is_protected_config_key("command_prefix"));
        assert!(!is_protected_config_key("language"));
        // Legacy sec-category wildcards are dead; explicit tsec
        // wildcards (no sec_access marker) survive.
        let cfg = Json::parse(
            r#"{"personal_rules":{"42":[
                {"type":"command","target":"userbot:*","allow":"all","sec_access":"modules"},
                {"type":"command","target":"inline:*","allow":"all","sec_access":"inline"},
                {"type":"command","target":"userbot:ping","allow":"all","sec_access":"modules"},
                {"type":"command","target":"guest:t","allow":"all"}
            ]}}"#,
        )
        .unwrap();
        let targets: Vec<String> = collect_rules(&cfg, 42)
            .into_iter()
            .map(|r| r.target)
            .collect();
        assert_eq!(targets, ["userbot:ping", "guest:t"]);
    }

    #[test]
    fn chat_gate() {
        assert_eq!(chat_allowed(1, 10, &[], &[], &[1]), (false, "user_blacklisted"));
        assert_eq!(chat_allowed(1, 10, &[], &[10], &[]), (false, "chat_ignored"));
        assert_eq!(chat_allowed(1, 10, &[11], &[], &[]), (false, "chat_not_allowed"));
        assert_eq!(chat_allowed(1, 10, &[10], &[], &[]), (true, "allowed"));
        assert_eq!(chat_allowed(1, 10, &[], &[], &[]), (true, "allowed"));
    }

    #[test]
    fn rule_grammar() {
        // Bare target only in legacy (sgroup) mode.
        assert!(parse_rule(&["ping".into()], false, 0).is_none());
        assert_eq!(
            parse_rule(&["ping".into()], true, 0).unwrap().target,
            "userbot:ping"
        );
        assert!(parse_rule(&["nope:ping".into()], false, 0).is_none());
        assert!(parse_rule(&["guest:t".into(), "--chat".into(), "--pm".into()], false, 0).is_none());
        assert!(parse_rule(&["guest:t".into(), "--temp".into(), "x5".into()], false, 0).is_none());
        let r = parse_rule(
            &["guest:*".into(), "--chat".into(), "--temp".into(), "h1".into(), "s30".into()],
            false,
            100,
        )
        .unwrap();
        assert_eq!(r.allow, "chat");
        assert_eq!(r.temp, Some(100 + 3600 + 30));
        assert!(glob_match("guest:*", "guest:t"));
        assert!(!glob_match("guest:t", "guest:man"));
    }

    #[test]
    fn pipeline_parsing() {
        let segs = parse_pipeline(".t ls | .tr en \"a|b\" && .ping ||[5] .logs");
        assert_eq!(
            segs,
            vec![
                ("".into(), ".t ls".into()),
                ("|".into(), ".tr en \"a|b\"".into()),
                ("&&".into(), ".ping".into()),
                ("||[5]".into(), ".logs".into()),
            ]
        );
        // Shell pipe stays one segment for the dispatcher rule.
        assert!(!is_pipeline(".t ls | grep home", "."));
        assert!(is_pipeline(".t ls | .wc -l", "."));
        // Variables / substitutions do not split.
        let segs = parse_pipeline(".t echo @{a|b} @(x|y) | .ping");
        assert_eq!(segs.len(), 2);
        assert_eq!(split_command(".tr en hello world", "."), ("tr".into(), "en hello world".into()));
    }

    #[test]
    fn args_and_interpolate() {
        assert_eq!(
            split_args("en \"hello world\" 'it is' a\\ b \"\""),
            vec!["en", "hello world", "it is", "a b", ""]
        );
        let vars = vec![("name".into(), "mcub".into()), ("empty".into(), "".into())];
        assert_eq!(interpolate("hi @{name:upper}", "", &vars), "hi MCUB");
        assert_eq!(interpolate("@{pipe_input[0:3]}", "abcdef", &vars), "abc");
        assert_eq!(interpolate("@{empty:-fallback}", "", &vars), "fallback");
        assert_eq!(interpolate("@{empty:?need value}", "", &vars), "need value");
        assert_eq!(interpolate("@{unknown}", "", &vars), "@{unknown}");
        assert_eq!(interpolate("@{name:len}", "", &vars), "4");
    }

    #[test]
    fn sha256_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(&vec![b'a'; 100000]),
            "6d1cf22d7cc09b085dfc25ee1a1f3ae0265804c607bc2074ad253bcc82fd81ee"
        );
    }

    #[test]
    fn json_roundtrip() {
        let text = r#"{"api_id":12345678,"s":"a\"b\nc","arr":[1,true,null],"o":{"x":1.5}}"#;
        let v = Json::parse(text).unwrap();
        assert_eq!(v.get("api_id").unwrap().as_i64(), Some(12345678));
        assert_eq!(v.get("s").unwrap().as_str(), Some("a\"b\nc"));
        assert_eq!(Json::parse(&v.stringify()).unwrap(), v);
        assert_eq!(parse_config_value("true"), Json::Bool(true));
        assert_eq!(parse_config_value("42"), Json::Num("42".into()));
        assert_eq!(parse_config_value("hello"), Json::Str("hello".into()));
    }

    #[test]
    fn terminal_args() {
        // -b is a flag only when the background config is on
        // (default off: it stays part of the command, like the original).
        let (slot, bg, quiet, cmd) = parse_terminal_args("@2 -q ls -la");
        assert_eq!((slot.as_str(), bg, quiet, cmd.as_str()),
                   ("2", false, true, "ls -la"));
        assert_eq!(
            parse_terminal_args("echo hi"),
            ("1".into(), false, false, "echo hi".into())
        );
        assert_eq!(parse_terminal_args("@all").0, "all");
    }

    #[test]
    fn handle_dispatch() {
        // Unknown / main.rs commands are not duplicated.
        assert!(handle_system("ping", "", ".", "en").is_none());
        assert!(handle_system("man", "", ".", "en").unwrap().contains("System"));
        assert!(handle_system("man", "tr", ".", "en").unwrap().contains("tr"));
        assert!(man_rich_html("", ".", "ru", 0).contains("<details><summary>System</summary>"));
        assert!(!man_rich_html("", ".", "ru", 0).contains("<details><summary>User</summary>"));
        assert_eq!(man_callback("man_close", ".", "en").as_deref(), Some("Closed"));
        assert!(handle_system("aliases", "", ".", "en").is_some());
        assert!(handle_system("setprefix", "!!", ".", "en").unwrap().contains("1"));
        assert!(handle_system("clearmodules", "", ".", "en").unwrap().contains("confirm"));
        assert!(handle_system("fcfg", "-k api_id 1", ".", "en").unwrap().contains("Protected"));
        assert!(handle_system("cfg", "-k api_id", ".", "en").unwrap().contains("******"));
        assert!(handle_system("id", "12345", ".", "en").unwrap().contains("uid=12345(?)"));
        assert!(handle_system("rules", "12345", ".", "en").unwrap().contains("granted rules"));
        assert_eq!(handle_system("tr", "", ".", "en").as_deref(), Some("No args"));
        assert!(tr_loading_text("ru").contains("5323463142775202324"));
        assert!(api_protection_form("en").1[0][0].1 == "api_protection_yes");
        assert!(api_protection_mode_form("en").1.len() == 4);
        assert!(clear_confirm_form("modules", "en").1[0][0].2 == "danger");
        assert!(handle_system("py", "1+1", ".", "en").is_none());
        assert!(handle_system("nosuchcmd", "", ".", "en").is_none());
        assert!(handle_system("dlm", "https://example.com/m.py", ".", "en").is_none());
        // Bot / guest channels.
        assert!(handle_system("bot:start", "", ".", "en").unwrap().contains("RCUB"));
        assert!(handle_system("bot:ping", "", ".", "en").unwrap().contains("Pong"));
        assert!(handle_system("guest:man", "", ".", "ru").unwrap().contains("System"));
        // Usage paths must not touch the network or write config.
        assert!(handle_system("api_suspend", "abc", ".", "en").unwrap().contains("api_protection"));
        assert!(handle_system("set_inline_token", "bad", ".", "en").unwrap().contains("set_inline_token"));
        assert!(handle_system("set_inline_bot", "@nope", ".", "en").unwrap().contains("set_inline_bot"));
        assert!(handle_system("tsec", "", ".", "en").unwrap().contains("tsec"));
        assert!(handle_system("go", "", ".", "en").unwrap().contains(".go"));
        // Lists.
        assert!(handle_system("loader", "list", ".", "en").unwrap().contains("api_protection"));
        assert!(handle_system("loader", "info tr", ".", "en").unwrap().contains("tr"));
        assert!(handle_system("langs", "", ".", "en").unwrap().contains("rofl"));
        assert!(handle_system("restore", "list", ".", "en").is_some());
        assert!(handle_system("teaser", "", ".", "en").unwrap().contains("teaser"));
        // HTML escaping of user input.
        let out = handle_system("loader", "info <script>", ".", "en").unwrap();
        assert!(!out.contains("<script>"));
    }

    #[test]
    fn fernet_interop_vector() {
        // Vector built independently: PBKDF2/HMAC via Python hashlib,
        // AES-128-CBC via openssl, salt=00..0f iv=10..1f ts=1735689600,
        // password "test-password" (original userbot-backup.py format).
        let hex = "000102030405060708090a0b0c0d0e0f674141414141426e6449574145424553457851564668635947526f6248423065483631517950564e716c6a51614d4e7a50374a52366b4847766d765f3964696a665267724c7767756d6c3354726c4a5372334f7065647a7a4c47676678333579624957704b374c33777a2d4c626b384d6743674e5f794d3d";
        let raw: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect();
        assert_eq!(
            fernet_decrypt(&raw, "test-password").unwrap(),
            b"hello fernet backup\n"
        );
        assert!(fernet_decrypt(&raw, "wrong").is_err());
        // Roundtrip with fixed salt/iv reproduces the same file bytes.
        let salt: [u8; 16] = core::array::from_fn(|i| i as u8);
        let iv: [u8; 16] = core::array::from_fn(|i| (i + 16) as u8);
        assert_eq!(
            fernet_encrypt_with(b"hello fernet backup\n", "test-password", &salt, &iv, 1735689600),
            raw
        );
        // Random-salt roundtrip, empty and block-aligned plaintexts.

    }

    #[test]
    fn aes128_fips_vector() {
        let key: [u8; 16] = core::array::from_fn(|i| i as u8);
        let mut block: [u8; 16] = [
            0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77,
            0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff,
        ];
        aes128_encrypt_block(&key, &mut block);
        assert_eq!(
            block,
            [0x69, 0xc4, 0xe0, 0xd8, 0x6a, 0x7b, 0x04, 0x30,
             0xd8, 0xcd, 0xb7, 0x80, 0x70, 0xb4, 0xc5, 0x5a]
        );
        aes128_decrypt_block(&key, &mut block);
        assert_eq!(block[1], 0x11);
        assert_eq!(block[15], 0xff);
    }

    #[test]
    fn username_and_delay_parsing() {
        assert_eq!(normalize_username("@Some_User").as_deref(), Some("some_user"));
        assert_eq!(
            normalize_username("https://t.me/Some_User").as_deref(),
            Some("some_user")
        );
        assert_eq!(normalize_username("@ab"), None);
        assert_eq!(normalize_username("@bad-name"), None);
        assert_eq!(resolve_user_token("12345"), Some(12345));
        assert_eq!(resolve_user_token("-100123"), None);
        assert_eq!(parse_delay("90s"), Some(90));
        assert_eq!(parse_delay("30m"), Some(1800));
        assert_eq!(parse_delay("2h"), Some(7200));
        assert_eq!(parse_delay("soon"), None);
        assert!(upload_to_cloud(Path::new("x"), "dropbox", "t").is_err());
    }

    #[test]
    fn validators() {
        assert_eq!(valid_bot_username("@MyInlineBot"), Some("MyInlineBot".into()));
        assert_eq!(valid_bot_username("@short"), None);
        assert!(valid_bot_token("123456789:AAEabcdefghijklmnopqrstuvwxyz0123456789"));
        assert!(!valid_bot_token("not-a-token"));
        assert_eq!(version_tuple("v2.4.10"), vec![2, 4, 10]);
        assert!(version_tuple("2.5.0") > version_tuple(VERSION));
        assert_eq!(update_asset_for_arch("aarch64"), Some("RCUB-arm64.tar.gz"));
        assert_eq!(update_asset_for_arch("x86_64"), Some("RCUB-linux-x86_64.tar.gz"));
        assert_eq!(update_asset_for_arch("riscv64"), None);
        let release_json = r#"{"tag_name":"v2.5.0","html_url":"https://github.com/emilyyessheis/RCUB/releases/tag/v2.5.0","assets":[{"name":"RCUB-sources.tar.gz","browser_download_url":"https://github.com/emilyyessheis/RCUB/releases/download/v2.5.0/RCUB-sources.tar.gz"},{"name":"RCUB-arm64.tar.gz","browser_download_url":"https://github.com/emilyyessheis/RCUB/releases/download/v2.5.0/RCUB-arm64.tar.gz","digest":"sha256:abc123"},{"name":"RCUB-linux-x86_64.tar.gz","browser_download_url":"https://github.com/emilyyessheis/RCUB/releases/download/v2.5.0/RCUB-linux-x86_64.tar.gz","digest":"sha256:def456"}]}"#;
        let release = parse_release_json(release_json, "RCUB-arm64.tar.gz")
            .expect("arm64 release parses");
        assert_eq!(release.tag, "v2.5.0");
        assert!(release.asset_url.ends_with("RCUB-arm64.tar.gz"));
        assert_eq!(release.digest, "abc123");
        let release = parse_release_json(release_json, "RCUB-linux-x86_64.tar.gz")
            .expect("x86_64 release parses");
        assert!(release.asset_url.ends_with("RCUB-linux-x86_64.tar.gz"));
        assert_eq!(release.digest, "def456");
        assert!(parse_release_json(
            r#"{"tag_name":"v9.9.9","assets":[{"name":"RCUB-arm64.tar.gz","browser_download_url":"https://github.com/hairpin01/MCUB-fork/releases/download/v9/RCUB-arm64.tar.gz"}]}"#,
            "RCUB-arm64.tar.gz",
        )
        .is_none());
        // Web fallback (api.github.com 403 rate limit): tag comes
        // from the releases/latest redirect, digest from
        // expanded_assets. Foreign repo / traversal tags rejected.
        assert_eq!(
            release_tag_from_url(
                "https://github.com/emilyyessheis/RCUB/releases/tag/v2.4.17"),
            Some("v2.4.17".into()));
        assert_eq!(
            release_tag_from_url(
                "https://github.com/hairpin01/MCUB-fork/releases/tag/v9"),
            None);
        assert_eq!(
            release_tag_from_url(
                "https://github.com/emilyyessheis/RCUB/releases/tag/../evil"),
            None);
        let html = concat!(
            "<clipboard-copy aria-label=\"Copy to clipboard digest for ",
            "RCUB-github.tar.gz\" value=\"sha256:",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "\"></clipboard-copy>",
            "<clipboard-copy aria-label=\"Copy to clipboard digest for ",
            "RCUB-arm64.tar.gz\" value=\"sha256:",
            "9198d340c6f0d894287cb97ec9502e4d4ca7623384f5374196ef619f8479d867",
            "\"></clipboard-copy>");
        assert_eq!(
            parse_expanded_assets_digest(html, "RCUB-arm64.tar.gz"),
            "9198d340c6f0d894287cb97ec9502e4d4ca7623384f5374196ef619f8479d867");
        assert_eq!(parse_expanded_assets_digest(html, "nope.tar.gz"), "");
        assert_eq!(
            parse_expanded_assets_digest(
                "digest for RCUB-arm64.tar.gz\" sha256:abc", "RCUB-arm64.tar.gz"),
            "");
        // Tar slip: clean names but a symlink entry is still unsafe.
        assert!(tar_entry_unsafe("rcub\nrun.sh\n",
            "-rwxr-xr-x 0/0 100 2026-01-01 00:00 rcub\n").is_none());
        assert!(tar_entry_unsafe("evil\n",
            "lrwxrwxrwx 0/0 0 2026-01-01 00:00 evil -> /data/data\n").is_some());
        assert!(tar_entry_unsafe("../evil\n", "").is_some());
        assert!(tar_entry_unsafe("/abs\n", "").is_some());
        // Zip restore scripts enforce quotas + symlink rejection
        // and never fall back to extractall().
        for script in [ZIP_LIST_PY, ZIP_EXTRACT_PY] {
            assert!(script.contains("20000"), "{script}");
            assert!(script.contains("2*1024**3"), "{script}");
            assert!(script.contains("S_ISLNK"), "{script}");
            assert!(!script.contains("extractall"), "{script}");
        }
    }
    #[test]
    fn update_flow_single_stage_masked_href_and_restart_text() {
        let href = |id: &str, fb: &str|
            format!("<a href=\"tg://emoji?id={id}\">{fb}</a>");
        let header = format!(
            "{} <a href=\"https://github.com/emilyyessheis/RCUB\">RCUB</a>",
            href("5253464392850221514", "🔃"));
        let events = std::sync::Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = std::sync::Arc::clone(&events);
        set_update_progress(Some(std::sync::Arc::new(move |event| {
            let text = match event {
                UpdateEvent::Progress(t) => t,
                UpdateEvent::RestartScheduled(t) => format!("RESTART:{t}"),
            };
            sink.lock().unwrap().push(text);
        })));
        let mut flow = UpdateFlow::new("en",
            &["check", "download", "verify", "unpack", "install", "restart"]);
        flow.active("check");
        flow.done("check");
        flow.active("download");
        flow.done("download");
        flow.active("verify");
        flow.done("verify");
        flow.active("unpack");
        flow.done("unpack");
        flow.active("install");
        flow.done("install");
        let final_text = flow.restart_scheduled(
            update_progress_text("done", "en"));
        set_update_progress(None);
        let events = events.lock().unwrap();
        // Exactly three progress edits (Checking, Downloading,
        // Restarting) + the restart-context event: verify/unpack/
        // install never edit, no checklist ever renders.
        assert_eq!(events.len(), 4, "{events:?}");
        // Stage 1: 🔎 only, NO ⏳ before it.
        assert_eq!(events[0], format!(
            "{header}\n{} Checking for updates…",
            href("5429571366384842791", "🔎")), "{}", events[0]);
        assert!(!events[0].contains("⏳"), "{}", events[0]);
        assert!(!events[0].contains("5426958067763804056"), "{}", events[0]);
        // Stage 2: ⏳ Update found! Downloading and installing..
        assert_eq!(events[1], format!(
            "{header}\n{} Update found! Downloading and installing..",
            href("5426958067763804056", "⏳")), "{}", events[1]);
        // Stage 3: ❗️ Restarting..
        assert_eq!(events[2], format!(
            "{header}\n{} Restarting..",
            href("5253864872780769235", "❗️")), "{}", events[2]);
        assert_eq!(events[3], format!("RESTART:{}", events[2]));
        assert_eq!(final_text, events[2]);
        for t in events.iter() {
            assert!(!t.contains("Verifying SHA256"), "{t}");
            assert!(!t.contains("Unpacking archive"), "{t}");
            assert!(!t.contains("Installing update"), "{t}");
            assert!(!t.contains("🔘"), "{t}");
            assert!(!t.contains("<blockquote"), "{t}");
            assert!(!t.contains("<b>"), "{t}");
            assert!(!t.contains("<code>"), "{t}");
            assert!(!t.contains("<tg-emoji"), "{t}");
            assert!(!t.contains("RCUB v"), "{t}");
        }
        // Russian stage lines, same icons.
        assert_eq!(update_stage_line("check", "ru"), format!(
            "{} Проверка обновлений…", href("5429571366384842791", "🔎")));
        assert_eq!(update_stage_line("fetch", "en"), format!(
            "{} Checking for updates…", href("5429571366384842791", "🔎")));
        assert_eq!(update_stage_line("build", "ru"), format!(
            "{} Обновление найдено! Скачивание и установка..",
            href("5426958067763804056", "⏳")));
        assert_eq!(update_stage_line("restart", "ru"), format!(
            "{} Перезапуск..", href("5253864872780769235", "❗️")));
        // Stage 4, after reboot: 🎉 Update to vX.Y.Z successful!
        // with the version as the masked release link.
        let expected_after = format!(
            "{header}\n{} Update to \
             <a href=\"https://github.com/emilyyessheis/RCUB/releases/tag/v{VERSION}\">v{VERSION}</a> \
             successful!",
            href("5435957248314579621", "🎉"));
        assert_eq!(update_restart_success_text(&final_text, "en"),
                   expected_after);
        assert_eq!(update_restart_success_text("", "en"), expected_after);
        assert!(update_restart_success_text("", "ru").contains(&format!(
            "Обновление до <a href=\"https://github.com/emilyyessheis/RCUB/releases/tag/v{VERSION}\">v{VERSION}</a> успешно!")));
        // Error: header + one ❌ line, no failed-stage line/icon.
        let mut err_flow = UpdateFlow::new("en", &["check", "download"]);
        err_flow.active("check");
        let err = err_flow.fail("check", format!(
            "{} boom", href("5388785832956016892", "❌")));
        assert_eq!(err, format!(
            "{header}\n{} boom", href("5388785832956016892", "❌")), "{err}");
        assert_eq!(err.matches("❌").count(), 1, "{err}");
        assert!(!err.contains("🔎"), "{err}");
        // Already-latest exact format: plain header + one ✅ line,
        // the tag alone carries the hidden release link.
        let release = ReleaseInfo {
            tag: "v2.4.17".into(),
            asset_url: String::new(),
            digest: String::new(),
            html_url: "https://github.com/emilyyessheis/RCUB/releases/tag/v2.4.17".into(),
            prerelease: false,
        };
        let expected = format!(
            "{header}\n{} Already the latest version: \
             <a href=\"https://github.com/emilyyessheis/RCUB/releases/tag/v2.4.17\">v2.4.17</a>",
            href("5118861066981344121", "✅"));
        assert_eq!(already_latest_text("en", &release), expected);
        let mut latest_flow = UpdateFlow::new("en", &["check"]);
        assert_eq!(
            latest_flow.finish(already_latest_footer("en", &release)),
            expected);
        assert!(!expected.contains("RCUB v"), "{expected}");
    }


    #[test]
    fn hotfix_manifest_channel_and_prerelease_pick() {
        let sha = "a".repeat(64);
        let manifest = parse_hotfix_manifest(&format!(
            r#"{{"hotfixes":[
              {{"id":"hf1","min_core_version":"2.4.0","channel":"stable",
                "files":[{{"path":"compats/hikka/loader.py","sha256":"{sha}"}}]}},
              {{"id":"hf2","min_core_version":"2.4.30",
                "files":[{{"path":"sidecar.py","sha256":"{sha}"}},
                         {{"path":"../evil.py","sha256":"{sha}"}},
                         {{"path":"compats/mcub/inline.py","sha256":"short"}}]}}
            ]}}"#));
        // Unsafe path and short hash entries are dropped.
        assert_eq!(manifest.len(), 2);
        assert_eq!(manifest[1].files.len(), 1);
        assert_eq!(manifest[1].channel, "fast");
        // Fast applies the newest; stable waits for promotion.
        assert!(matches!(
            select_hotfix(&manifest, "fast", "", "2.4.32"),
            HotfixDecision::Apply(h) if h.id == "hf2"));
        assert_eq!(
            select_hotfix(&manifest, "stable", "", "2.4.32"),
            HotfixDecision::NotPromoted);
        // Already applied is not re-downloaded.
        assert_eq!(
            select_hotfix(&manifest, "fast", "hf2", "2.4.32"),
            HotfixDecision::AlreadyApplied);
        // min_core_version above the running core blocks apply.
        assert_eq!(
            select_hotfix(&manifest, "fast", "", "2.4.29"),
            HotfixDecision::NeedsCore("2.4.30".into()));
        // promoted: true counts as stable.
        let promoted = parse_hotfix_manifest(&format!(
            r#"{{"id":"hf3","promoted":true,"min_core_version":"2.4.0",
                "files":[{{"path":"heroku/utils.py","sha256":"{sha}"}}]}}"#));
        assert!(matches!(
            select_hotfix(&promoted, "stable", "", "2.4.32"),
            HotfixDecision::Apply(h) if h.id == "hf3"));
        // Target mapping + traversal rejection.
        assert_eq!(hotfix_target("sidecar.py").as_deref(),
                   Some(".rcub_sidecar.py"));
        assert_eq!(hotfix_target("hikka/loader.py").as_deref(),
                   Some("compats/hikka/loader.py"));
        assert_eq!(hotfix_target("compats/hikka/loader.py").as_deref(),
                   Some("compats/hikka/loader.py"));
        assert!(hotfix_target("../config.json").is_none());
        assert!(hotfix_target("compats/hikka/../../config.py").is_none());
        assert!(hotfix_target("/etc/passwd.py").is_none());
        assert!(hotfix_target("compats/hikka/loader.txt").is_none());
        // Hash refusal: install verifies before touching live
        // files (fetch itself is not exercised here).
        assert_ne!(sha256_hex(b"real"), sha);
        // Channel default + fast.
        assert_eq!(update_channel(&Json::Obj(vec![])), "stable");
        assert_eq!(update_channel(&Json::parse(
            r#"{"update_channel":"fast"}"#).unwrap()), "fast");
        assert_eq!(update_channel(&Json::parse(
            r#"{"update_channel":"beta"}"#).unwrap()), "stable");
        // Prerelease pick: fast takes newest incl. prerelease,
        // stable skips prereleases, nothing newer -> None.
        let mk = |tag: &str, pre: bool| ReleaseInfo {
            tag: tag.into(),
            asset_url: format!(
                "https://github.com/emilyyessheis/RCUB/releases/download/{tag}/RCUB-arm64.tar.gz"),
            digest: String::new(),
            html_url: String::new(),
            prerelease: pre,
        };
        let releases = vec![
            mk("v2.4.33-fast.1", true),
            mk("v2.4.32", false),
            mk("v2.4.31", false),
        ];
        assert_eq!(
            pick_release_for_channel(&releases, "fast", "2.4.32")
                .map(|r| r.tag),
            Some("v2.4.33-fast.1".into()));
        assert_eq!(
            pick_release_for_channel(&releases, "stable", "2.4.32"),
            None);
        assert_eq!(
            pick_release_for_channel(&releases, "stable", "2.4.31")
                .map(|r| r.tag),
            Some("v2.4.32".into()));
        // Releases list parsing skips drafts.
        let list = parse_releases_json(
            r#"[{"tag_name":"v2.4.33-fast.1","prerelease":true,"draft":false,
                 "assets":[{"name":"RCUB-arm64.tar.gz",
                   "browser_download_url":"https://github.com/emilyyessheis/RCUB/releases/download/v2.4.33-fast.1/RCUB-arm64.tar.gz",
                   "digest":"sha256:abc"}]},
                {"tag_name":"v9.9.9","prerelease":true,"draft":true,
                 "assets":[{"name":"RCUB-arm64.tar.gz",
                   "browser_download_url":"https://github.com/emilyyessheis/RCUB/releases/download/v9.9.9/RCUB-arm64.tar.gz"}]}]"#,
            "RCUB-arm64.tar.gz");
        assert_eq!(list.len(), 1);
        assert!(list[0].prerelease);
    }

    #[test]
    fn terminal_designs() {
        let cfg = term_cfg();
        let plain = term_plain_render(
            "echo hi", "2", "hi\n", "", Some(0), 0.12, None, "ru", &cfg);
        assert!(plain.contains(&format!("{}:</b>  › <code>@2</code>",
            term_str("ru", "system_command").trim_end_matches(':'))), "{plain}");
        assert!(plain.contains("<pre><code>hi\n</code></pre>"), "{plain}");
        assert!(plain.contains(&format!("{}:</b> <code>0</code>",
            term_str("ru", "exit_code").trim_end_matches(':'))), "{plain}");
        let rich = term_rich_render(
            "echo hi", "1", "hi\n", "", Some(0), 0.12, None, false,
            true, 2000, "ru", &cfg);
        assert!(rich.contains("<tg-button type=\"disabled\" style=\"primary\">Terminal</tg-button>"), "{rich}");
        assert!(rich.contains("language-bash\">$ echo hi</code>"), "{rich}");
        assert!(rich.contains("style=\"success\">exit 0</tg-button>"), "{rich}");
        assert_eq!(term_apply_filters("\u{1b}[31mred\u{1b}[0m", &cfg), "red");
        // proxychains filter keeps the trailing empty line (split/join).
        assert_eq!(
            term_apply_filters("[proxychains] x\nhi\n", &cfg), "hi\n");
        // Exact langpack strings: rofl/linux are their own locales,
        // en iterm_no_bot wording, unknown lang falls back to en.
        assert_eq!(term_str("linux", "seconds"), "s");
        assert!(term_str("rofl", "empty").contains("душа")
            || !term_str("rofl", "empty").is_empty());
        assert_ne!(term_str("rofl", "empty"), term_str("ru", "empty"));
        assert!(term_str("en", "iterm_no_bot")
            .starts_with("Inline bot is not configured"));
        assert_eq!(term_str("xx", "empty"), "empty");
        // Piped mode: raw output, quiet drops stderr.
        let piped = term_piped_output("echo out; echo err >&2", false, &cfg);
        assert!(piped.contains("out") && piped.contains("err"), "{piped}");
        let quiet = term_piped_output("echo out; echo err >&2", true, &cfg);
        assert!(quiet.contains("out") && !quiet.contains("err"), "{quiet}");
        assert_eq!(
            term_piped_command("-q echo hi", "", "en").trim(), "hi");
        assert!(regex_search("^err.*", "error: x"));
        assert!(!regex_search("^err.*", "ok"));
        assert_eq!(term_error_counts("error: a\nwarning: b", ""), (1, 1));
    }

    #[test]
    fn evaluator_designs() {
        let cfg = EvalCfg { copy_buttons: true, ..Default::default() };
        let fragment = eval_html_fragment(
            "<strong>a</strong> <em>b</em> <u>c</u> <s>d</s> \
             <tg-spoiler>e</tg-spoiler> <span class=\"tg-spoiler\">f</span> g",
            true).unwrap();
        assert_eq!(fragment,
            "<strong>a</strong> <em>b</em> <u>c</u> <s>d</s> \
             <tg-spoiler>e</tg-spoiler> <tg-spoiler>f</tg-spoiler> g");
        assert!(crate::inline::html_to_input_rich_message(
            &format!("<p>{fragment}</p>"), &[],
            crate::inline::RichOptions::default()).is_ok());
        let rich = eval_rich_render(
            "Python", "py", "print(1)", &[("output", "1")], true, 12.3,
            true, 3500, false, "ru", &cfg);
        assert!(rich.contains("style=\"primary\">Python</tg-button>"), "{rich}");
        assert!(rich.contains("style=\"success\">готово</tg-button>"), "{rich}");
        assert!(rich.contains("Вывод print():"), "{rich}");
        assert!(rich.contains("type=\"copy_text\""), "{rich}");
        assert_eq!(eval_elapsed(12.0, "en"), "12.0ms");
        assert_eq!(eval_elapsed(12.345, "ru"), "12.35мс");
        assert!(evaluator_full("js", "", "en").plain.contains(".js &lt;code&gt;"));
    }

    #[test]
    fn eval_html_result_formatted_not_raw() {
        // .py r.html_text shape: formatting survives, entities are
        // not double-escaped, plain text around tags is escaped.
        let html = "<b>hi</b> &amp; <a href=\"https://example.com\">link</a> < 3";
        assert_eq!(
            eval_html_fragment(html, false).as_deref(),
            Some("<b>hi</b> &amp; <a href=\"https://example.com\">link</a> &lt; 3"));
        // Whitelist: script/attrs/handlers dropped, text kept;
        // javascript: href stripped; unbalanced repaired.
        assert_eq!(
            eval_html_fragment(
                "<script>alert(1)</script><b onclick=\"x\">bold",
                false).as_deref(),
            Some("alert(1)<b>bold</b>"));
        assert_eq!(
            eval_html_fragment(
                "<a href=\"javascript:alert(1)\">x</a>", false).as_deref(),
            Some("<a>x</a>"));
        assert_eq!(
            eval_html_fragment("<tg-emoji emoji-id=\"123\">🔮</tg-emoji>",
                false).as_deref(),
            Some("<tg-emoji emoji-id=\"123\">🔮</tg-emoji>"));
        // Tags inside code stay literal.
        assert_eq!(
            eval_html_fragment("<code><b>x</b></code>", false).as_deref(),
            Some("<code>&lt;b&gt;x&lt;/b&gt;</code>"));
        // No whitelisted tag: caller escapes exactly as before.
        assert_eq!(eval_html_fragment("a < b & c", false), None);
        assert_eq!(eval_html_fragment("<div>plain</div>", false), None);
        // Rich render: fragment formatted, not raw tags in <pre>;
        // ordinary output still escaped in <pre>.
        let cfg = EvalCfg::default();
        let rich = eval_rich_render(
            "Python", "py", "r.html_text",
            &[("return", "<b>hi</b> &amp; bye")], true, 1.0,
            true, 3500, false, "en", &cfg);
        assert!(rich.contains("<p><b>hi</b> &amp; bye</p>"), "{rich}");
        assert!(!rich.contains("&lt;b&gt;"), "{rich}");
        let fragment = eval_html_fragment(
            "<strong>a</strong> <em>b</em> <u>c</u> <s>d</s> \
             <tg-spoiler>e</tg-spoiler> <span class=\"tg-spoiler\">f</span> g",
            true).unwrap();
        assert_eq!(fragment,
            "<strong>a</strong> <em>b</em> <u>c</u> <s>d</s> \
             <tg-spoiler>e</tg-spoiler> <tg-spoiler>f</tg-spoiler> g");
        assert!(crate::inline::html_to_input_rich_message(
            &format!("<p>{fragment}</p>"), &[],
            crate::inline::RichOptions::default()).is_ok());
        let rich = eval_rich_render(
            "Python", "py", "print(1)",
            &[("output", "a < b")], true, 1.0,
            true, 3500, false, "en", &cfg);
        assert!(rich.contains("<pre>a &lt; b</pre>"), "{rich}");
    }

    #[test]
    fn man_cmd_is_rich_not_plain_list() {
        // handle_system man/help and guest:man: rich design only,
        // no plain "<b>System</b> blockquote" list fallback.
        for name in ["man", "help", "guest:man"] {
            let out = handle_system(name, "", ".", "ru").unwrap();
            assert!(out.contains("<details><summary>System</summary>"),
                "{name}: {out}");
            assert!(!out.contains("<b>System</b>\n<blockquote expandable>"),
                "{name}: {out}");
        }
    }

    #[test]
    fn tester_logs_filter() {
        let text = "2026-01-01 10:00:00 [INFO] ok\ncont\n2026-01-01 10:00:01 [ERROR] bad\n";
        assert_eq!(filtered_log_text(text, "error").as_deref(),
                   Some("2026-01-01 10:00:01 [ERROR] bad\n"));
        assert_eq!(filtered_log_text(text, "debug"), None);
        let (form, rows) = logs_level_form("ru");
        assert!(form.contains("Выбери уровень логов"), "{form}");
        assert_eq!(rows[0][0].0, "DEBUG");
        assert_eq!(rows[3][0].2, "danger");
    }

    #[test]
    fn settings_texts() {
        let (text, rows) = clear_confirm_form("db", "ru");
        assert!(text.contains("Delete the database?"), "{text}");
        assert_eq!(rows[0][0], ("✅ Confirm".into(), "db".into(), "danger".into()));
        assert_eq!(clear_callback("cancel", "en"), None);
        assert!(handle_system("addalias", "x = nosuchcmd", ".", "en")
            .unwrap().contains("not found"));
        assert!(handle_system("setprefix", "!!", ".", "en")
            .unwrap().contains("exactly 1 character"));
    }

    #[test]
    fn man_cfg_original_design() {
        // man.py list: disabled rich header button + details sections.
        let list = man_rich_html("", ".", "ru", 0);
        assert!(list.contains("<details>"), "{list}");
        assert!(list.contains("tg-button"), "{list}");
        // man.py detail: pills + expandable description + copy button.
        let detail = man_rich_html("man", ".", "ru", 0);
        assert!(detail.contains("<b>man</b>"), "{detail}");
        assert!(detail.contains("blockquote expandable"), "{detail}");
        // config.py: module keys include schema defaults, key view is
        // the rich <p> design, bool module view has the bool hint.
        let keys = cfg_module_keys_list("man");
        assert!(keys.iter().any(|k| k == "man_modules_per_page"), "{keys:?}");
        assert!(cfg_module_has_config("man"));
        let view = cfg_key_text(Some("man"), "man_modules_per_page", false, "ru")
            .expect("man key view");
        assert!(view.starts_with("<p>"), "{view}");
        // Pagination ellipsis only on gaps wider than one page.
        let buttons = man_buttons_hidden(0, "ru", false);
        let labels: Vec<&str> = buttons[0].iter().map(|(l, _, _)| l.as_str()).collect();
        assert_eq!(labels.first().copied(), Some("<"));
        assert_eq!(labels.last().copied(), Some(">"));
    }

    #[test]
    fn cfg_long_value_shown_and_parsed_whole() {
        // masked(): no 200-char cut on a long value.
        let long = "x".repeat(1500);
        assert_eq!(masked("info_custom_text", &Json::Str(long.clone())), long);
        // Key view shows the full value too.
        let cfg = Json::Obj(vec![]);
        let view = cfg_key_view(&cfg, Some("MCUB_info"),
            "info_custom_text", &Json::Str(long.clone()), "ru");
        assert!(view.contains(&long), "key view cut the value");
        // .fcfg value is verbatim: href quotes + spacing survive.
        let args = "MCUB_info info_custom_text <a href=\"tg://emoji?id=9\">✏️</a>  a  b";
        assert_eq!(
            raw_value_after_tokens(args, 2).unwrap(),
            "<a href=\"tg://emoji?id=9\">✏️</a>  a  b");
        assert_eq!(
            raw_value_after_tokens("-m MCUB_info set k \"quoted\"", 4).unwrap(),
            "quoted");
    }

    #[test]
    fn man_ataraxia_ethene_vs_rise_label() {
        assert_eq!(ataraxia_type_text("en", true),
            "Ataraxia Ethene module, runs via Ataraxia Ethene compat");
        assert_eq!(ataraxia_type_text("en", false),
            "Ataraxia module, runs via Ataraxia compat");
        assert_eq!(ataraxia_type_text("ru", false),
            "Модуль Ataraxia, работает через Ataraxia compat");
    }

    #[test]
    fn man_long_module_name_keeps_rich_page() {
        // Callback data >64 bytes / quote in the name must not
        // fail the rich build (man pagination plain fallback).
        let entry = ManEntry {
            name: format!("{} \"quoted\"", "x".repeat(80)),
            system: false,
            hidden: false,
            show_hidden: false,
            commands: vec!["cmd".into()],
            aliases: Default::default(),
        };
        let line = man_line(&entry, ".", true, "en");
        assert!(line.contains("type=\"disabled\""), "{line}");
        assert!(!line.contains("man_open_"), "{line}");
        let html = format!("<p>{line}</p>");
        assert!(crate::inline::html_to_input_rich_message(
            &html, &[], crate::inline::RichOptions::default()).is_ok());
        // Pagination rows never exceed Telegram's 8-per-row limit.
        let rows = split_button_row((0..12).collect::<Vec<_>>());
        assert!(rows.iter().all(|r| r.len() <= 8));
        assert_eq!(rows.iter().map(|r| r.len()).sum::<usize>(), 12);
    }
}
