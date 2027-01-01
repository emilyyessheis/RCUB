// Loader / repositories core (loader.py + repository.py port):
// langpack templates, Install Log, module metadata, SSRF-safe fetch,
// atomic install files, stem/identity helpers. UI glue stays in main.rs.
use std::collections::HashMap;
use std::io::Write as _;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};

pub const MAX_REPO_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_MODULE_BYTES: usize = 16 * 1024 * 1024;
pub const RANDOM_EMOJIS: &[&str] = &[
    "ಠ_ಠ", "( ཀ ʖ̯ ཀ)", "(◕‿◕✿)", "(つ･･)つ", "༼つ◕_◕༽つ",
    "(•_•)", "☜(ﾟヮﾟ☜)", "(☞ﾟヮﾟ)☞", "ʕ•ᴥ•ʔ", "(づ￣ ³￣)づ",
];

/// CUSTOM_EMOJI from loader.py: (key, id, fallback).
pub const CUSTOM_EMOJI: &[(&str, &str, &str)] = &[
    ("loading", "5893368370530621889", "🔜"),
    ("dependencies", "5328311576736833844", "🟠"),
    ("confused", "5249119354825487565", "🫨"),
    ("error", "5370843963559254781", "😖"),
    ("file", "5269353173390225894", "💾"),
    ("process", "5426958067763804056", "⏳"),
    ("blocked", "5431895003821513760", "🚫"),
    ("warning", "5409235172979672859", "⚠️"),
    ("stone", "4904687665158292410", "🗿"),
    ("idea", "5411134407517964108", "💡"),
    ("success", "5118861066981344121", "✅"),
    ("test", "5134183530313548836", "🧪"),
    ("crystal", "5368585403467048206", "🪬"),
    ("sparkle", "5426900601101374618", "🪩"),
    ("folder", "5217444336089714383", "📂"),
    ("upload", "5253526631221307799", "📤"),
    ("shield", "5253671358734281000", "🛡"),
    ("angel", "5404521025465518254", "😇"),
    ("nerd", "5465154440287757794", "🤓"),
    ("cloud", "5370947515220761242", "🌩"),
    ("reload", "5893368370530621889", "🔜"),
    ("convert", "5332600281970517875", "🔄"),
    ("download", "5469785308386041323", "⬇️"),
    ("no_cmd", "5429428837895141860", "🫨"),
    ("author", "5332630862137685609", "💖"),
    ("emoji_author", "5332630862137685609", "💖"),
    ("lib", "5359785904535774578", "💼"),
    ("bot", "5372981976804366741", "🤖"),
    ("wait", "5326015457155620929", "🧳"),
    ("link", "5411527152212411235", "🔗"),
];

pub fn tg(id: &str, fallback: &str) -> String {
    format!("<a href=\"tg://emoji?id={id}\">{fallback}</a>")
}
pub fn emoji(key: &str) -> String {
    CUSTOM_EMOJI.iter().find(|(k, _, _)| *k == key)
        .map(|(_, id, fb)| tg(id, fb)).unwrap_or_default()
}
pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}
pub fn random_kaomoji() -> &'static str {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as usize).unwrap_or(0);
    RANDOM_EMOJIS[n % RANDOM_EMOJIS.len()]
}

// ------------------------------------------------------------- langpacks
const PACK_EN: &str = include_str!("../core/langpacks/en.yaml");
const PACK_RU: &str = include_str!("../core/langpacks/ru.yaml");
const PACK_UK: &str = include_str!("../core/langpacks/uk.yaml");
const PACK_LINUX: &str = include_str!("../core/langpacks/linux.yaml");
const PACK_ROFL: &str = include_str!("../core/langpacks/rofl.yaml");

fn embedded_pack(lang: &str) -> Option<&'static str> {
    match lang {
        "en" => Some(PACK_EN), "ru" => Some(PACK_RU), "uk" => Some(PACK_UK),
        "linux" => Some(PACK_LINUX), "rofl" => Some(PACK_ROFL), _ => None,
    }
}
pub fn base_lang(lang: &str) -> &'static str {
    match lang { "rofl" | "uk" => "ru", "linux" => "en", _ => "" }
}

/// Parse one top-level YAML section (`loader:` / `type_module:`) of a
/// langpack: 2-space keys, single/double-quoted and plain scalars with
/// YAML line folding (single newline -> space, blank line -> newline).
pub fn parse_langpack_section(text: &str, section: &str) -> HashMap<String, String> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = HashMap::new();
    let Some(start) = lines.iter().position(|l| {
        l.trim_end() == format!("{section}:")
    }) else { return out };
    let mut i = start + 1;
    while i < lines.len() {
        let line = lines[i];
        if !line.is_empty() && !line.starts_with(char::is_whitespace) {
            break;
        }
        let Some(rest) = line.strip_prefix("  ") else { i += 1; continue };
        if rest.starts_with(char::is_whitespace) { i += 1; continue; }
        let Some((key, value)) = rest.split_once(':') else { i += 1; continue };
        let key = key.trim().trim_matches(['\'', '"']).to_string();
        let mut raw = value.trim_start().to_string();
        i += 1;
        // Quoted scalar not closed on this line: consume lines at
        // any indent (langpacks have column-0 continuations) until
        // the closing quote appears.
        for quote in ['\'', '"'] {
            if raw.starts_with(quote) {
                let closed = raw.len() > 1 && raw[1..].contains(quote);
                if !closed {
                    while i < lines.len() {
                        raw.push('\n');
                        raw.push_str(lines[i].trim());
                        let done = lines[i].contains(quote);
                        i += 1;
                        if done { break; }
                    }
                }
                break;
            }
        }
        // Continuation lines: blank or indented deeper than the key.
        let mut cont: Vec<String> = Vec::new();
        while i < lines.len() {
            let l = lines[i];
            if l.trim().is_empty() {
                // Blank line belongs to the scalar only if a deeper
                // indented line follows before the next key/section.
                let mut j = i + 1;
                while j < lines.len() && lines[j].trim().is_empty() { j += 1; }
                if j < lines.len() && lines[j].starts_with("    ") {
                    cont.push(String::new());
                    i += 1;
                    continue;
                }
                break;
            }
            if l.starts_with("    ") {
                cont.push(l.trim().to_string());
                i += 1;
                continue;
            }
            break;
        }
        if !cont.is_empty() {
            raw.push('\n');
            raw.push_str(&cont.join("\n"));
        }
        out.insert(key, yaml_scalar(&raw));
    }
    out
}

fn fold_lines(s: &str) -> String {
    // YAML folded scalar: single line breaks become spaces, each
    // additional blank line becomes one newline.
    let mut out = String::new();
    let mut blanks = 0usize;
    let mut first = true;
    for line in s.split('\n') {
        if line.trim().is_empty() {
            blanks += 1;
            continue;
        }
        if first {
            out.push_str(line.trim());
            first = false;
        } else if blanks == 0 {
            out.push(' ');
            out.push_str(line.trim());
        } else {
            for _ in 0..blanks { out.push('\n'); }
            out.push_str(line.trim());
        }
        blanks = 0;
    }
    out
}

fn yaml_scalar(raw: &str) -> String {
    let raw = raw.trim();
    if let Some(rest) = raw.strip_prefix('\'') {
        // Single-quoted: '' is an escaped quote; closing quote is the
        // last one (continuations were already joined). Strict YAML
        // keeps `\n` literal here, but the shipped packs write it
        // meaning a line break (update_channel_text, sig_skipped,
        // sig_mismatch) and it rendered as a literal `\n` in chat.
        // Expand after folding so the break survives fold_lines.
        let body = rest.strip_suffix('\'').unwrap_or(rest);
        return fold_lines(&body.replace("''", "'"))
            .replace("\\n", "\n");
    }
    if let Some(rest) = raw.strip_prefix('"') {
        let body = rest.strip_suffix('"').unwrap_or(rest);
        let mut out = String::new();
        let mut chars = body.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some(other) => { out.push('\\'); out.push(other); }
                    None => out.push('\\'),
                }
            } else {
                out.push(c);
            }
        }
        // Escaped \n already materialized; fold only raw line breaks
        // that were not escapes: approximate by folding segments.
        return out.split('\n').map(|seg| {
            if seg.contains('\u{1}') { seg.to_string() } else { fold_lines(seg) }
        }).collect::<Vec<_>>().join("\n");
    }
    // Plain scalar: strip trailing comment only when preceded by space
    // and the value is single-line (langpack loader values: none).
    fold_lines(raw)
}

fn pack_section(
    lang: &str, section: &str,
) -> std::sync::Arc<HashMap<String, String>> {
    // Cached: this used to re-read + re-parse the whole YAML section
    // on EVERY loader_str call (install logs, forms, boot texts).
    // Key carries a hash of the file content (already read below)
    // so a custom pack install takes effect without a restart,
    // even a same-size edit inside one mtime tick.
    use std::sync::{Arc, Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<String, Arc<HashMap<String, String>>>>> =
        OnceLock::new();
    // Runtime custom pack wins (translations install), then the
    // shipped file next to the binary/cwd, then the embedded copy.
    let mut source: Option<(String, String)> = None;
    for path in [
        format!("core/langpacks/custom/{lang}.yaml"),
        format!("core/langpacks/{lang}.yaml"),
    ] {
        if let Ok(text) = std::fs::read_to_string(&path) {
            use std::collections::hash_map::DefaultHasher;
            use std::hash::{Hash, Hasher};
            let mut hasher = DefaultHasher::new();
            text.hash(&mut hasher);
            source = Some((format!("{path}:{:x}", hasher.finish()), text));
            break;
        }
    }
    let (key, text) = match source {
        Some((key, text)) => (format!("{key}:{section}"), Some(text)),
        None => (format!("embedded:{lang}:{section}"),
                 embedded_pack(lang).map(|t| t.to_string())),
    };
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(hit) = cache.lock().unwrap().get(&key) {
        return Arc::clone(hit);
    }
    // Embedded copy is the base, the on-disk pack overlays it:
    // a stale pack file on the device (older than the binary)
    // must not hide keys added in newer versions -- the form
    // used to render raw keys like update_channel_title. File
    // values still win, so custom packs keep working.
    let file_map = text
        .map(|t| parse_langpack_section(&t, section))
        .unwrap_or_default();
    let map = Arc::new(if key.starts_with("embedded:") {
        file_map
    } else {
        merge_pack_section(
            embedded_pack(lang)
                .map(|t| parse_langpack_section(t, section))
                .unwrap_or_default(),
            file_map,
        )
    });
    cache.lock().unwrap().insert(key, Arc::clone(&map));
    map
}

/// Embedded langpack section as base, on-disk values on top.
fn merge_pack_section(
    mut base: HashMap<String, String>,
    overlay: HashMap<String, String>,
) -> HashMap<String, String> {
    base.extend(overlay);
    base
}

/// Langpack template with {placeholder} substitution. Missing key in
/// the language falls back to its base lang, then en (original
/// Strings fallback). CUSTOM_EMOJI placeholders fill automatically.
pub fn loader_str(lang: &str, key: &str, vars: &[(&str, &str)]) -> String {
    loader_section_str(lang, "loader", key, vars)
}
pub fn loader_section_str(
    lang: &str, section: &str, key: &str, vars: &[(&str, &str)],
) -> String {
    let lang = lang.to_lowercase();
    let mut template = pack_section(&lang, section).get(key).cloned();
    if template.is_none() && !base_lang(&lang).is_empty() {
        template = pack_section(base_lang(&lang), section).get(key).cloned();
    }
    if template.is_none() {
        template = pack_section("en", section).get(key).cloned();
    }
    let Some(mut text) = template else { return key.to_string() };
    for (k, v) in vars {
        text = text.replace(&format!("{{{k}}}"), v);
    }
    for (k, id, fb) in CUSTOM_EMOJI {
        let ph = format!("{{{k}}}");
        if text.contains(&ph) {
            text = text.replace(&ph, &tg(id, fb));
        }
    }
    text
}
pub fn has_loader_str(lang: &str, key: &str) -> bool {
    pack_section(&lang.to_lowercase(), "loader").contains_key(key)
        || pack_section("en", "loader").contains_key(key)
}

// ------------------------------------------------------------ InstallLog
pub struct InstallLog {
    pub lang: String,
    pub lines: Vec<String>,
}
impl InstallLog {
    pub fn new(lang: &str) -> Self {
        Self { lang: lang.to_string(), lines: Vec::new() }
    }
    fn stamp() -> String {
        // Local time HH:MM:SS without a chrono dependency: UTC offset
        // from TZ is not available portably; original used local time.
        // Use `date` env offset if set, else UTC (log-only cosmetic).
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64).unwrap_or(0);
        let offset: i64 = std::env::var("RCUB_TZ_OFFSET_SECS")
            .ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        let t = (secs + offset).rem_euclid(86400);
        format!("{:02}:{:02}:{:02}", t / 3600, (t / 60) % 60, t % 60)
    }
    pub fn add(&mut self, message: &str) {
        self.lines.push(format!("[{}] {}", Self::stamp(), message));
    }
    pub fn add_key(&mut self, key: &str, vars: &[(&str, &str)]) {
        let text = loader_str(&self.lang, key, vars);
        self.add(&text);
    }
    pub fn text(&self) -> String { self.lines.join("\n") }
    /// install_failed template, log html-escaped, truncated to fit a
    /// Telegram edit (4096) keeping the tail (error) visible.
    pub fn failed_text(&self) -> String {
        let log = truncate_log(&self.text(), 3200);
        loader_str(&self.lang, "install_failed", &[("log", &esc(&log))])
    }
    pub fn conflict_text(
        &self, system: bool, alt: bool, prefix: &str, command: &str,
        owner: &str,
    ) -> String {
        let log = esc(&truncate_log(&self.text(), 3000));
        let key = match (system, alt) {
            (true, true) => "conflict_system_alt",
            (false, true) => "conflict_user_alt",
            (true, false) => "conflict_system",
            (false, false) => "conflict_user",
        };
        loader_str(&self.lang, key, &[
            ("prefix", prefix), ("command", command),
            ("owner_module", owner), ("log", &log),
        ])
    }
}
pub fn truncate_log(log: &str, max_chars: usize) -> String {
    if log.chars().count() <= max_chars { return log.to_string(); }
    let tail: String = log.chars()
        .skip(log.chars().count() - max_chars).collect();
    format!("…\n{}", tail.splitn(2, '\n').nth(1).unwrap_or(&tail))
}
/// Truncate rendered HTML text for a Telegram edit. Never cuts
/// inside a tag or an entity, and closes tags left open by the cut
/// (a raw `<blockquo…` tail or unclosed `<a>` breaks the edit).
pub fn truncate_html(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars { return text.to_string(); }
    let budget = max_chars.saturating_sub(1);
    let mut out: String = text.chars().take(budget).collect();
    // Back out of a partial tag / entity at the cut point.
    if let Some(lt) = out.rfind('<') {
        if !out[lt..].contains('>') {
            out.truncate(lt);
        }
    }
    if let Some(amp) = out.rfind('&') {
        let tail = &out[amp..];
        if !tail.contains(';')
            && tail.chars().count() <= 10
            && tail[1..].chars().all(|c| c.is_ascii_alphanumeric() || c == '#')
        {
            out.truncate(amp);
        }
    }
    // Close tags still open at the cut, innermost first.
    let mut stack: Vec<String> = Vec::new();
    let mut rest = out.as_str();
    while let Some(lt) = rest.find('<') {
        let Some(gt) = rest[lt..].find('>') else { break };
        let inner = rest[lt + 1..lt + gt].trim();
        rest = &rest[lt + gt + 1..];
        if inner.starts_with('!') || inner.ends_with('/') {
            continue;
        }
        if let Some(name) = inner.strip_prefix('/') {
            let name = name.trim().to_ascii_lowercase();
            if let Some(pos) = stack.iter().rposition(|t| *t == name) {
                stack.truncate(pos);
            }
        } else {
            let name: String = inner
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
                .collect::<String>()
                .to_ascii_lowercase();
            if !name.is_empty() && !matches!(name.as_str(), "br" | "hr" | "img") {
                stack.push(name);
            }
        }
    }
    out.push('…');
    for name in stack.iter().rev() {
        out.push_str(&format!("</{name}>"));
    }
    out
}

// -------------------------------------------------------------- metadata
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModuleMeta {
    pub name: Option<String>,
    pub class_name: Option<String>,
    pub is_class_style: bool,
    pub version: String,
    pub author: String,
    pub description: String,
    pub description_i18n: Vec<(String, String)>,
    pub banner: Option<String>,
    /// @command decorator docs (cmd -> doc), metadata fallback.
    pub command_docs: Vec<(String, String)>,
}
impl ModuleMeta {
    pub fn description_for(&self, lang: &str) -> String {
        pick_localized(&self.description_i18n, lang, &self.description)
    }
    pub fn display_name<'a>(&'a self, fallback: &'a str) -> &'a str {
        self.name.as_deref().filter(|n| !n.is_empty()).unwrap_or(fallback)
    }
}
pub fn pick_localized(
    values: &[(String, String)], lang: &str, fallback: &str,
) -> String {
    if values.is_empty() { return fallback.to_string(); }
    let lang = lang.to_lowercase();
    let mut candidates = vec![lang.clone()];
    if let Some((head, _)) = lang.split_once('-') {
        candidates.push(head.to_string());
    }
    if !base_lang(&lang).is_empty() {
        candidates.push(base_lang(&lang).to_string());
    }
    candidates.push("ru".into());
    candidates.push("en".into());
    for cand in candidates {
        if let Some((_, v)) = values.iter()
            .find(|(k, v)| k.eq_ignore_ascii_case(&cand) && !v.trim().is_empty())
        {
            return v.clone();
        }
    }
    values.first().map(|(_, v)| v.clone())
        .unwrap_or_else(|| fallback.to_string())
}

fn header_value<'a>(source: &'a str, keys: &[&str]) -> Option<String> {
    // ^\s*#\s*(key|meta key)\s*:\s*(.+)$ first match, case-insensitive.
    for line in source.lines() {
        let line = line.trim_start();
        let Some(rest) = line.strip_prefix('#') else { continue };
        let rest = rest.trim_start();
        let lower = rest.to_lowercase();
        for key in keys {
            for form in [key.to_string(), format!("meta {key}")] {
                if lower.starts_with(&form) {
                    let after = rest[form.len()..].trim_start();
                    if let Some(value) = after.strip_prefix(':') {
                        let value = value.trim();
                        if !value.is_empty() {
                            return Some(value.to_string());
                        }
                    }
                }
            }
        }
    }
    None
}
fn parse_header_author(raw: &str) -> Option<String> {
    let mut value = raw.trim().to_string();
    if value.is_empty() { return None; }
    // "port: @X, author: @Y" -> "@Y"
    let lower = value.to_lowercase();
    for sep in ["; author:", ", author:", " author:"] {
        if let Some(pos) = lower.rfind(sep) {
            value = value[pos + sep.len()..].trim().to_string();
            break;
        }
    }
    if lower.starts_with("author:") {
        value = value["author:".len()..].trim().to_string();
    }
    for prefix in ["port:", "пopт:"] {
        if value.to_lowercase().starts_with(prefix) {
            value = value[prefix.len()..].trim().to_string();
        }
    }
    (!value.is_empty()).then_some(value)
}
fn parse_header_description(raw: &str) -> (String, Vec<(String, String)>) {
    let value = raw.trim();
    if value.is_empty() { return ("No description".into(), vec![]); }
    // ru: ... / en: ... | uk: ...
    let mut i18n: Vec<(String, String)> = Vec::new();
    let mut rest = value;
    loop {
        let trimmed = rest.trim_start_matches(['|', '/', ' ']);
        let lower = trimmed.to_lowercase();
        let Some(lang) = ["ru", "en", "uk"].iter()
            .find(|l| lower.starts_with(&format!("{l}:"))) else { break };
        let after = &trimmed[lang.len() + 1..];
        // Next segment starts at | or / followed by ru:/en:/uk:
        let mut end = after.len();
        let bytes = after.as_bytes();
        let mut idx = 0;
        while idx < bytes.len() {
            if bytes[idx] == b'|' || bytes[idx] == b'/' {
                let tail = after[idx + 1..].trim_start().to_lowercase();
                if ["ru:", "en:", "uk:"].iter().any(|p| tail.starts_with(p)) {
                    end = idx;
                    break;
                }
            }
            idx += 1;
        }
        let text = after[..end].trim().to_string();
        if !text.is_empty() && !i18n.iter().any(|(k, _)| k == lang) {
            i18n.push((lang.to_string(), text));
        }
        if end >= after.len() { break; }
        rest = &after[end..];
    }
    if i18n.is_empty() {
        (value.to_string(), vec![])
    } else {
        let selected = pick_localized(&i18n, "ru", value);
        (selected, i18n)
    }
}

/// Python string literal at the start of `s` (single/double/triple,
/// r/b prefixes ignored); returns (value, rest).
fn py_string(s: &str) -> Option<(String, &str)> {
    let s = s.trim_start();
    let s = s.strip_prefix(['r', 'b', 'R', 'B'])
        .filter(|rest| rest.starts_with(['\'', '"']))
        .unwrap_or(s);
    for quote in ["\"\"\"", "'''", "\"", "'"] {
        if let Some(rest) = s.strip_prefix(quote) {
            if quote.len() == 3 {
                let end = rest.find(quote)?;
                return Some((rest[..end].to_string(), &rest[end + 3..]));
            }
            let mut out = String::new();
            let mut chars = rest.char_indices();
            while let Some((i, c)) = chars.next() {
                match c {
                    '\\' => match chars.next() {
                        Some((_, 'n')) => out.push('\n'),
                        Some((_, 't')) => out.push('\t'),
                        Some((_, other)) => out.push(other),
                        None => return None,
                    },
                    c if c.to_string() == quote => {
                        return Some((out, &rest[i + c.len_utf8()..]));
                    }
                    c => out.push(c),
                }
            }
            return None;
        }
    }
    None
}
fn py_string_dict(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = s.trim_start();
    if !rest.starts_with('{') { return out; }
    rest = &rest[1..];
    loop {
        rest = rest.trim_start_matches([',', ' ', '\n', '\t']);
        if rest.starts_with('}') || rest.is_empty() { break; }
        let Some((key, after)) = py_string(rest) else { break };
        let after = after.trim_start();
        let Some(after) = after.strip_prefix(':') else { break };
        let Some((value, after)) = py_string(after) else { break };
        if !key.trim().is_empty() && !value.trim().is_empty() {
            out.push((key.trim().to_lowercase(), value.trim().to_string()));
        }
        rest = after;
    }
    out
}

/// get_module_metadata + _enrich_metadata port (header + class attrs).
pub fn module_metadata(source: &str) -> ModuleMeta {
    let mut meta = ModuleMeta {
        version: "?.?.?".into(), author: "unknown".into(),
        description: "No description".into(), ..Default::default()
    };
    if source.trim().is_empty() { return meta; }
    if let Some(v) = header_value(source, &["author", "developer"]) {
        if let Some(author) = parse_header_author(&v) {
            meta.author = author;
        }
    }
    if let Some(v) = header_value(source, &["version"]) {
        meta.version = v;
    }
    if let Some(v) = header_value(source, &["description"]) {
        let (desc, i18n) = parse_header_description(&v);
        meta.description = desc;
        meta.description_i18n = i18n;
    }
    if let Some(v) = header_value(source, &["banner_url", "banner", "pic"]) {
        meta.banner = Some(v);
    }
    if let Some(v) = header_value(source, &["name"]) {
        meta.name = Some(v.split_whitespace().next().unwrap_or("").to_string())
            .filter(|n| !n.is_empty());
    }
    // Module-level dunders / strings dict (complex modules often
    // declare metadata only there): __version__ = (1, 2, 0),
    // __author__ = "@x", strings = {"author": "@x", ...}.
    for line in source.lines() {
        let t = line.trim();
        if meta.version == "?.?.?" {
            if let Some(rest) = t.strip_prefix("__version__") {
                if let Some(v) = rest.trim_start().strip_prefix('=') {
                    let v = v.trim();
                    if let Some((v, _)) = py_string(v) {
                        if !v.trim().is_empty() {
                            meta.version = v.trim().to_string();
                        }
                    } else {
                        let nums: Vec<&str> = v
                            .trim_matches(['(', ')', '[', ']', ' '])
                            .split(',').map(|n| n.trim())
                            .filter(|n| !n.is_empty()
                                && n.chars().all(|c| c.is_ascii_digit()))
                            .collect();
                        if !nums.is_empty() {
                            meta.version = nums.join(".");
                        }
                    }
                }
            }
        }
        if meta.author == "unknown" {
            for key in ["__author__", "__developer__"] {
                if let Some(rest) = t.strip_prefix(key) {
                    if let Some(v) = rest.trim_start().strip_prefix('=') {
                        if let Some((v, _)) = py_string(v.trim()) {
                            if !v.trim().is_empty() {
                                meta.author = v.trim().to_string();
                            }
                        }
                    }
                }
            }
        }
    }
    if meta.author == "unknown" || meta.version == "?.?.?"
        || meta.description == "No description" {
        // strings = {...} anywhere (class or module level).
        if let Some(pos) = source.find("strings") {
            let tail = &source[pos..];
            if let Some(eq) = tail.find('=') {
                let dict = py_string_dict(tail[eq + 1..].trim_start());
                for (k, v) in dict {
                    if k == "author" && meta.author == "unknown" {
                        meta.author = v;
                    } else if k == "version" && meta.version == "?.?.?" {
                        meta.version = v;
                    } else if (k == "_cls_doc" || k == "description")
                        && meta.description == "No description"
                    {
                        meta.description = v;
                    } else if k == "name" && meta.name.is_none() {
                        meta.name = Some(v);
                    }
                }
            }
        }
    }
    // Class-style: first top-level class deriving from ModuleBase /
    // loader.Module / heroku|hikka Module.
    let lines: Vec<&str> = source.lines().collect();
    let mut class_idx: Option<usize> = None;
    let mut class_name = String::new();
    for (i, line) in lines.iter().enumerate() {
        if line.starts_with("class ") {
            let rest = &line[6..];
            let name: String = rest.chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            let bases = rest[name.len()..].trim_start();
            if bases.starts_with('(')
                && (bases.contains("ModuleBase")
                    || bases.contains("loader.Module")
                    || bases.contains(".Module")
                    || bases.starts_with("(Module")
                    || bases.contains("Library"))
            {
                class_idx = Some(i);
                class_name = name;
                break;
            }
        }
    }
    if let Some(start) = class_idx {
        meta.is_class_style = true;
        meta.class_name = Some(class_name);
        // Class body: indented lines until dedent to column 0.
        let mut body: Vec<&str> = Vec::new();
        for line in &lines[start + 1..] {
            if !line.trim().is_empty() && !line.starts_with(char::is_whitespace) {
                break;
            }
            body.push(line);
        }
        let attr = |name: &str| -> Option<String> {
            for (i, line) in body.iter().enumerate() {
                let t = line.trim();
                // Only direct class-level attrs (one indent level is
                // not distinguishable cheaply; def bodies are deeper
                // than the first attr indent in practice).
                let Some(rest) = t.strip_prefix(name) else { continue };
                let rest = rest.trim_start();
                let rest = if let Some(r) = rest.strip_prefix(':') {
                    // annotation: name: dict = {...}
                    match r.split_once('=') {
                        Some((_, v)) => v.trim_start(),
                        None => continue,
                    }
                } else if let Some(r) = rest.strip_prefix('=') {
                    r.trim_start()
                } else { continue };
                // Join continuation lines for dict/tuple values.
                let mut value = rest.to_string();
                let mut depth: i32 = value.chars().map(|c| match c {
                    '{' | '(' | '[' => 1, '}' | ')' | ']' => -1, _ => 0,
                }).sum();
                let mut j = i + 1;
                while depth > 0 && j < body.len() {
                    value.push('\n');
                    value.push_str(body[j].trim());
                    depth += body[j].chars().map(|c| match c {
                        '{' | '(' | '[' => 1, '}' | ')' | ']' => -1, _ => 0,
                    }).sum::<i32>();
                    j += 1;
                }
                return Some(value);
            }
            None
        };
        if let Some(v) = attr("name")
            .and_then(|v| py_string(&v).map(|(s, _)| s))
        {
            if !v.trim().is_empty() {
                meta.class_name = Some(v.trim().to_string());
                meta.name = Some(v.trim().to_string());
            }
        }
        if let Some(raw) = attr("version") {
            if let Some((v, _)) = py_string(&raw) {
                if !v.trim().is_empty() { meta.version = v.trim().to_string(); }
            } else {
                // version = (1, 2, 0)
                let nums: Vec<&str> = raw.trim_matches(['(', ')', '[', ']', ' '])
                    .split(',').map(|n| n.trim())
                    .filter(|n| !n.is_empty()
                        && n.chars().all(|c| c.is_ascii_digit()))
                    .collect();
                if !nums.is_empty() { meta.version = nums.join("."); }
            }
        }
        if let Some((v, _)) = attr("author").and_then(|v| py_string(&v).map(|(s, _)| (s, ()))) {
            if !v.trim().is_empty() { meta.author = v.trim().to_string(); }
        }
        for banner_attr in ["banner_url", "banner", "image", "photo"] {
            if let Some((v, _)) = attr(banner_attr).and_then(|v| py_string(&v).map(|(s, _)| (s, ()))) {
                if !v.trim().is_empty() {
                    meta.banner = Some(v.trim().to_string());
                    break;
                }
            }
        }
        let mut desc_done = false;
        if let Some(raw) = attr("description") {
            let dict = py_string_dict(&raw);
            if !dict.is_empty() {
                meta.description = pick_localized(&dict, "ru", &meta.description);
                meta.description_i18n = dict;
                desc_done = true;
            } else if let Some((v, _)) = py_string(&raw) {
                if !v.trim().is_empty() {
                    meta.description = v.trim().to_string();
                    meta.description_i18n = vec![];
                    desc_done = true;
                }
            }
        }
        if !desc_done {
            // Class docstring.
            for line in &body {
                let t = line.trim();
                if t.is_empty() { continue; }
                if let Some((v, _)) = py_string(t) {
                    if !v.trim().is_empty()
                        && meta.description == "No description"
                    {
                        meta.description = v.trim().to_string();
                    }
                }
                break;
            }
        }
    }
    // @command("x", doc_ru=..., doc_en=...) docs (metadata fallback).
    for chunk in source.split("@command(").skip(1)
        .chain(source.split("@loader.command(").skip(1))
    {
        let head = &chunk[..chunk.len().min(800)];
        let Some((name, _)) = py_string(head) else { continue };
        let grab = |key: &str| -> Option<String> {
            let pos = head.find(key)?;
            let rest = head[pos + key.len()..].trim_start()
                .strip_prefix('=')?;
            py_string(rest).map(|(v, _)| v)
        };
        let doc = grab("doc_ru").or_else(|| grab("doc_en"))
            .or_else(|| grab("doc"));
        if let Some(doc) = doc.filter(|d| !d.trim().is_empty()) {
            if !meta.command_docs.iter().any(|(n, _)| n == &name) {
                meta.command_docs.push((name, doc));
            }
        }
    }
    // _enrich_metadata: defaults already filled from headers above;
    // wrap plain description into i18n like the original.
    if meta.description_i18n.is_empty() && !meta.description.is_empty() {
        meta.description_i18n = ["ru", "en", "uk"].iter()
            .map(|l| (l.to_string(), meta.description.clone())).collect();
    }
    meta
}

/// Framework packages provided by the RCUB compat layer, never pip:
/// a `# requires: hikka speedtest-cli` header installs only
/// speedtest-cli. Mirrors `_FRAMEWORK_PACKAGES` in pymodules.rs.
pub fn is_framework_package(spec: &str) -> bool {
    let name: String = spec
        .chars()
        .take_while(|c| !matches!(c, '[' | '<' | '>' | '=' | '!' | '~' | ' ' | ';'))
        .collect();
    let norm = name.to_lowercase().replace(['_', '.'], "-");
    matches!(
        norm.as_str(),
        "hikka" | "hikkatl" | "heroku"
            | "herokutl" | "elys" | "elystl" | "ataraxia"
            | "ataraxiatl" | "ftg" | "friendly-telegram"
            | "friendly_telegram" | "mcub" | "core"
            | "core-inline" | "mcub-utils" | "rcub-modules"
            // Dragon/TETKO/Pixelazer compats removed, but keep
            // blocking: never let pip install the real Pyrogram
            // or a foreign tetko/pixelazer package silently.
            | "dragon" | "dragon-userbot" | "pyrogram" | "tetko"
            | "tetko-userbot" | "pixelazer" | "pixelazertl"
            | "pixelazer-tl" | "hotaru" | "hotaru-sdk"
    )
}

/// Import name written in a requires header -> the pip distribution
/// that provides it (`# requires: pytgcalls` must install
/// py-tgcalls, which also pulls ntgcalls; a bare `pytgcalls` pip
/// install finds nothing and poisons the negative cache). Mirrors
/// `_IMPORT_TO_PIP` canonicalization in pymodules.rs. `ntgcalls`
/// stays itself here: it is a real distribution and a version pin
/// on it is not a py-tgcalls pin.
pub fn canonical_pip_spec(spec: &str) -> String {
    let name_len = spec
        .find(|c| matches!(c, '[' | '<' | '>' | '=' | '!' | '~' | ' ' | ';'))
        .unwrap_or(spec.len());
    let (name, rest) = spec.split_at(name_len);
    let pip = match name.to_lowercase().as_str() {
        "pytgcalls" => "py-tgcalls",
        "pil" | "image" => "Pillow",
        "cv2" => "opencv-python",
        "sklearn" => "scikit-learn",
        "bs4" => "beautifulsoup4",
        "yaml" => "PyYAML",
        "dotenv" => "python-dotenv",
        "dateutil" => "python-dateutil",
        "crypto" => "pycryptodome",
        "speech_recognition" => "SpeechRecognition",
        "gi" => "PyGObject",
        "speedtest" => "speedtest-cli",
        "ffmpeg" => "ffmpeg-python",
        "git" => "GitPython",
        "magic" => "python-magic",
        "dns" => "dnspython",
        "jwt" => "PyJWT",
        "openssl" => "pyOpenSSL",
        "nacl" => "PyNaCl",
        "socks" => "PySocks",
        "yt_dlp" => "yt-dlp",
        "usb" => "pyusb",
        "wx" => "wxPython",
        "pkg_resources" => "setuptools",
        "google.generativeai" => "google-generativeai",
        _ => return spec.to_string(),
    };
    format!("{pip}{rest}")
}

/// parse_requires: `# requires:` / `# scope: pip` comments + class
/// `dependencies = [...]`. Display/install-list twin of the sidecar
/// parser (`_parse_requires_text`): case-insensitive, commas,
/// `name >= 1.0` / `name>=1.0, <2` glued into one spec, trailing
/// `# comment` cut, flags/URLs dropped, framework names excluded
/// (they are compat shims, not pip packages).
pub fn parse_requires(source: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push_line = |line: &str, out: &mut Vec<String>| {
        // Trailing comment / environment marker end the payload
        // (a `#` glued to a URL fragment is not a comment).
        let mut payload = line;
        for (i, c) in line.char_indices() {
            if c == ';' || (c == '#' && (i == 0 || line[..i].ends_with(char::is_whitespace))) {
                payload = &line[..i];
                break;
            }
        }
        // Commas inside extras (requests[security,socks]) stay.
        let mut protected = String::with_capacity(payload.len());
        let mut depth = 0usize;
        for c in payload.chars() {
            match c {
                '[' => depth += 1,
                ']' => depth = depth.saturating_sub(1),
                ',' if depth > 0 => {
                    protected.push('\u{1}');
                    continue;
                }
                _ => {}
            }
            protected.push(c);
        }
        for tok in protected.split([',', ' ', '\t']) {
            let tok = tok.trim().trim_matches(['"', '\'']).replace('\u{1}', ",");
            if tok.is_empty() {
                continue;
            }
            if tok.starts_with('-') || tok.contains("://")
                || ["git+", "hg+", "svn+", "bzr+"]
                    .iter().any(|p| tok.starts_with(p))
            {
                continue;
            }
            let is_op_fragment = tok.starts_with(['<', '>', '=', '!', '~']);
            let is_version = tok.chars().next()
                .map(|c| c.is_ascii_digit()).unwrap_or(false)
                && tok.chars().all(|c| c.is_ascii_alphanumeric()
                    || matches!(c, '.' | '!' | '+' | '*'));
            if is_op_fragment || is_version {
                if let Some(last) = out.last_mut() {
                    if is_op_fragment
                        && last.chars().any(|c| matches!(c, '<' | '>' | '=' | '!' | '~'))
                        && !last.ends_with(['<', '>', '=', '!', '~'])
                    {
                        last.push(',');
                    }
                    if is_version
                        && !last.ends_with(['<', '>', '=', '!', '~'])
                    {
                        continue;
                    }
                    last.push_str(&tok);
                }
                continue;
            }
            if !tok.chars().all(|c| c.is_ascii_alphanumeric()
                || matches!(c, '-' | '_' | '.' | '[' | ']' | ','
                    | '<' | '>' | '=' | '!' | '~' | '*' | '+'))
            {
                continue;
            }
            if is_framework_package(&tok) {
                continue;
            }
            let tok = canonical_pip_spec(&tok);
            if !out.iter().any(|d| d.eq_ignore_ascii_case(&tok)) {
                out.push(tok);
            }
        }
    };
    for line in source.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix('#') {
            let rest = rest.trim();
            let head = |n: usize| rest.get(..n).unwrap_or("");
            let deps = if head(8).eq_ignore_ascii_case("requires") {
                rest[8..].trim_start().strip_prefix(':')
            } else if head(6).eq_ignore_ascii_case("scope:") {
                let d = rest[6..].trim_start();
                if d.get(..3).unwrap_or("").eq_ignore_ascii_case("pip") {
                    Some(&d[3..])
                } else {
                    None
                }
            } else {
                None
            };
            if let Some(deps) = deps {
                push_line(deps, &mut out);
            }
        }
    }
    // Class dependencies, possibly annotated / multiline / tuple.
    let mut rest = source;
    while let Some(pos) = rest.find("dependencies") {
        let after = &rest[pos + "dependencies".len()..];
        rest = after;
        let after = after.trim_start();
        let after = if let Some(ann) = after.strip_prefix(':') {
            match ann.find('=') {
                Some(eq) if !ann[..eq].contains('\n') => &ann[eq..],
                _ => continue,
            }
        } else {
            after
        };
        let Some(list) = after.strip_prefix('=').map(str::trim_start) else {
            continue;
        };
        let Some(list) = list.strip_prefix(['[', '(']) else {
            continue;
        };
        let Some(end) = list.find([']', ')']) else {
            continue;
        };
        for item in list[..end].split(['"', '\'']).skip(1).step_by(2) {
            push_line(item, &mut out);
        }
        rest = &list[end..];
    }
    out
}

/// has_scop_flag: line-anchored `# scop: flag ...`.
pub fn has_scop_flag(source: &str, flag: &str) -> bool {
    source.lines().any(|line| {
        let t = line.trim();
        t.strip_prefix("# scop:")
            .map(|rest| rest.split_whitespace().any(|p| p == flag))
            .unwrap_or(false)
    })
}
/// Telethon username format: strip `@` / t.me link forms, then
/// `[a-zA-Z][a-zA-Z0-9_]{4,31}` (5-32 chars). None = not a username
/// at all: callers must not spend a contacts.resolveUsername RPC on
/// it (Telegram answers USERNAME_INVALID, Telethon raises ValueError
/// locally before any request).
pub fn valid_username(raw: &str) -> Option<String> {
    let mut name = raw.trim();
    for prefix in ["https://t.me/", "http://t.me/", "https://telegram.me/",
                   "http://telegram.me/", "t.me/", "telegram.me/"] {
        if let Some(rest) = name.strip_prefix(prefix) {
            name = rest;
            break;
        }
    }
    let name = name.trim_start_matches('@')
        .split(['/', '?', '#']).next().unwrap_or("");
    if (5..=32).contains(&name.len())
        && name.chars().next().map(|c| c.is_ascii_alphabetic()).unwrap_or(false)
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        Some(name.to_string())
    } else {
        None
    }
}

/// Clean Telethon-style entity error (never a raw RPC code in chat).
pub fn cannot_find_entity(raw: &str) -> String {
    format!("Cannot find any entity corresponding to \"{raw}\"")
}

/// A module that declares no version/author (XCdn) must not be
/// shown with invented `?.?.?` / `unknown`: strip those segments
/// from a rendered langpack template. The original MCUB does show
/// the placeholders; RCUB omits empty metadata on purpose.
pub fn strip_empty_meta(text: &str, version: &str, author: &str) -> String {
    let mut out = text.to_string();
    if version.is_empty() || version == "?.?.?" {
        for pat in ["(<code>?.?.?</code>) ", "(<code>?.?.?</code>)",
                    "<code>?.?.?</code>"] {
            out = out.replace(pat, "");
        }
        // "Version: <code></code>" style lines (module_info/caption).
        out = out.lines()
            .filter(|line| !line.contains("<code></code>")
                && !line.contains("<code>?.?.?</code>"))
            .collect::<Vec<_>>().join("\n");
    }
    if author.is_empty() || author.eq_ignore_ascii_case("unknown") {
        // Whole author blockquote / line, any langpack wording.
        let mut kept = String::new();
        let mut rest = out.as_str();
        loop {
            let Some(start) = rest.find("<blockquote") else {
                kept.push_str(rest);
                break;
            };
            let Some(end_rel) = rest[start..].find("</blockquote>") else {
                kept.push_str(rest);
                break;
            };
            let end = start + end_rel + "</blockquote>".len();
            let segment = &rest[start..end];
            kept.push_str(&rest[..start]);
            if !(segment.contains("unknown")
                || segment.contains("Unknown")
                || segment.trim_end_matches("</blockquote>")
                    .trim_end().ends_with(':'))
            {
                kept.push_str(segment);
            }
            rest = &rest[end..];
            if rest.starts_with('\n') {
                rest = &rest[1..];
                kept.push('\n');
            }
        }
        out = kept.lines()
            .filter(|line| {
                let l = line.trim();
                !(l.ends_with("unknown</i>") || l.ends_with(": unknown")
                    || l.ends_with(": </i>") || l.ends_with(":</i>"))
            })
            .collect::<Vec<_>>().join("\n");
    }
    out
}

/// Framework a module was written for, by imports/manifest:
/// ftg/ataraxia/elys/heroku/hikka, else mcub.
/// (Dragon/TETKO/Pixelazer compats were removed: their modules
/// detect as mcub/hikka and fail honestly on import.)
pub fn detect_framework(source: &str) -> &'static str {
    let mut end = source.len().min(65536);
    while end > 0 && !source.is_char_boundary(end) { end -= 1; }
    let head = &source[..end];
    if head.contains("heroku_min") { return "heroku"; }
    // Telethon-fork imports name the framework even when the module
    // itself uses the relative Hikka form (`from .. import loader`):
    // XCdn is Ataraxia because it imports ataraxiatl.*, not Hikka.
    // Word-boundary match, so `import ataraxiatlx` does not count.
    for (tl, fw) in [("ataraxiatl", "ataraxia"), ("elystl", "elys"),
                     ("hikkatl", "hikka"), ("herokutl", "heroku")] {
        for line in head.lines() {
            let l = line.trim_start();
            if (l.starts_with("from ") || l.starts_with("import "))
                && l.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .any(|w| w == tl)
            {
                return fw;
            }
        }
    }
    for fw in ["friendly_telegram", "ftg", "ataraxia", "elys",
               "heroku", "hikka"] {
        for line in head.lines() {
            let l = line.trim_start();
            if (l.starts_with("from ") || l.starts_with("import "))
                && l.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .any(|w| w == fw)
            {
                return match fw {
                    "friendly_telegram" | "ftg" => "ftg",
                    "ataraxia" => "ataraxia",
                    "elys" => "elys",
                    "heroku" => "heroku", _ => "hikka",
                };
            }
        }
    }
    // Canonical Hikka/Heroku form: from .. import loader, utils
    for line in head.lines() {
        let l = line.trim_start();
        if l.starts_with("from ..") && (l.contains("loader")
            || l.contains("utils")) {
            return "hikka";
        }
    }
    "mcub"
}
/// Ataraxia Ethene (api=1) vs old Rise: Ethene modules import
/// `ataraxia.api` (or `api` from `ataraxia`), and installed `.atx`
/// packages load through a generated shim that references the
/// `.ataraxia/<id>/` package dir and stamps `_ethene_meta`.
/// A plain Rise module (`from ataraxia import loader`,
/// `loader.Module`, ataraxiatl) is NOT Ethene.
pub fn is_ataraxia_ethene_source(source: &str) -> bool {
    let mut end = source.len().min(65536);
    while end > 0 && !source.is_char_boundary(end) { end -= 1; }
    for line in source[..end].lines() {
        let l = line.trim_start();
        if l.starts_with('#') { continue; }
        if (l.starts_with("from ") || l.starts_with("import "))
            && (l.contains("ataraxia.api")
                || (l.starts_with("from ataraxia import")
                    && l.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                        .any(|w| w == "api")))
        {
            return true;
        }
        // Generated .atx shim markers.
        if l.contains("_ethene_meta") || l.contains("ataraxia_pkg_")
            || (l.contains("'.ataraxia'") || l.contains("\".ataraxia\""))
        {
            return true;
        }
    }
    false
}
pub fn is_hikka_source(source: &str) -> bool {
    source.contains("from .. import loader")
        || source.contains("from .. import utils")
        || source.contains("import loader")
        || source.contains("loader.Module")
        || source.contains("heroku")
        || source.contains("hikka")
}

// ----------------------------------------------------------------- stems
const FORBIDDEN_STEMS: &[&str] = &[
    "core", "core_inline", "utils", "scripts", "lib", "modules",
    "modules_loaded", "os", "sys", "tests", "json", "re", "io",
    "asyncio", "typing", "pathlib", "subprocess", "socket", "ssl",
    "http", "urllib", "collections", "datetime", "random", "string",
    "textwrap", "traceback", "inspect", "importlib", "logging",
    "threading", "multiprocessing", "sqlite3", "hashlib", "base64",
    "functools", "itertools", "operator", "contextlib", "dataclasses",
    "enum", "abc", "copy", "time", "math", "glob", "shutil", "tempfile",
    "zipfile", "tarfile", "gzip", "ast", "dis", "gc", "weakref",
    "__init__",
];
/// Unified stem validation for every install entry point.
pub fn valid_stem(stem: &str) -> bool {
    !stem.is_empty() && stem.len() <= 128
        && stem.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        && !stem.starts_with(['_', '-', '.'])
        && !stem.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(true)
        && !FORBIDDEN_STEMS.iter().any(|f| f.eq_ignore_ascii_case(stem))
}
/// Make any file/module name installable: a name that is already a
/// valid stem is kept verbatim (hyphen stems included); anything
/// else — spaces, dots, parentheses, `+`, Cyrillic, a leading digit
/// or dash, a forbidden stdlib name — is folded to a valid stem
/// (`my module (1)` -> `my_module_1`, `123abc` -> `m_123abc`,
/// `os` -> `os_module`) instead of rejecting the install with
/// "Reply to a .py file". None only when nothing usable remains.
pub fn sanitize_stem(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if valid_stem(raw) {
        return Some(raw.to_string());
    }
    let mut out = String::new();
    let mut last_underscore = true; // trims leading separators
    for c in raw.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
            last_underscore = false;
        } else if !last_underscore {
            out.push('_');
            last_underscore = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    if out.is_empty() {
        return None;
    }
    if out.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false) {
        out = format!("m_{out}");
    }
    out.truncate(128);
    while out.ends_with('_') {
        out.pop();
    }
    if FORBIDDEN_STEMS.iter().any(|f| f.eq_ignore_ascii_case(&out)) {
        out = format!("{out}_module");
    }
    if valid_stem(&out) {
        Some(out)
    } else {
        None
    }
}

/// Stem from a URL/file name: strip query/fragment, one `.py` suffix
/// (case-insensitive), percent-decode the file name, then sanitize
/// so names with spaces/dashes/etc. install instead of failing.
pub fn stem_from_url(url: &str) -> String {
    let clean = url.split(['?', '#']).next().unwrap_or(url);
    let fname = clean.rsplit('/').next().unwrap_or("");
    let fname = percent_decode(fname);
    let lower = fname.to_lowercase();
    let stem = if lower.ends_with(".py") {
        fname[..fname.len() - 3].to_string()
    } else {
        fname
    };
    sanitize_stem(&stem).unwrap_or(stem)
}
/// Ataraxia Ethene package (.atx): file name or URL path ends
/// with .atx (query/fragment ignored for URLs). A bare ".atx"
/// with no stem is not a package name.
pub fn is_atx_name(name: &str) -> bool {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let lower = base.to_lowercase();
    lower.len() > 4 && lower.ends_with(".atx")
}

pub fn is_atx_url(url: &str) -> bool {
    let clean = url.split(['?', '#']).next().unwrap_or(url);
    is_atx_name(clean)
}

pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) = u8::from_str_radix(
                std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or(""), 16)
            {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// parse_repo_modules_list (repository.py), case-insensitive dedup,
/// entries that cannot be a module name are dropped (traversal etc).
pub fn parse_repo_list(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in text.lines() {
        let mut line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        for marker in [" #", " ;"] {
            if let Some(idx) = line.find(marker) {
                line = line[..idx].trim();
            }
        }
        let name = if line.to_lowercase().ends_with(".py") {
            &line[..line.len() - 3]
        } else { line };
        let name = name.trim().to_string();
        // Repo list entries are module names, not file names:
        // traversal junk (../evil) is dropped, never sanitized in.
        if valid_stem(&name)
            && !out.iter().any(|o: &String| o.eq_ignore_ascii_case(&name))
        {
            out.push(name);
        }
    }
    out
}

// ------------------------------------------------------------ SSRF fetch
#[derive(Debug, Clone, PartialEq)]
pub enum FetchError {
    Blocked(String),
    Http(u16),
    TooLarge,
    Transport(String),
}
impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FetchError::Blocked(e) => write!(f, "{e}"),
            FetchError::Http(s) => write!(f, "HTTP {s}"),
            FetchError::TooLarge => write!(f, "response too large"),
            FetchError::Transport(e) => write!(f, "{e}"),
        }
    }
}
#[derive(Debug, Clone)]
pub struct ParsedUrl {
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub path_query: String,
    pub raw: String,
}
pub fn parse_url(url: &str) -> Result<ParsedUrl, String> {
    let url = url.trim();
    if url.is_empty() || url.chars().any(|c| c.is_whitespace() || c.is_control())
        || url.contains('\\')
    {
        return Err("Invalid URL".into());
    }
    let Some((scheme, rest)) = url.split_once("://") else {
        return Err("Only https protocols allowed".into());
    };
    let scheme = scheme.to_lowercase();
    if scheme != "https" {
        return Err("Only https protocols allowed".into());
    }
    let (authority, path_query) = match rest.find(['/', '?', '#']) {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if authority.contains('@') {
        return Err("URL userinfo not allowed".into());
    }
    if authority.is_empty() {
        return Err("Invalid URL: no hostname".into());
    }
    let (host, port) = if let Some(stripped) = authority.strip_prefix('[') {
        let Some((host, tail)) = stripped.split_once(']') else {
            return Err("Invalid URL: bad IPv6 host".into());
        };
        let port = match tail.strip_prefix(':') {
            Some(p) => p.parse::<u16>().map_err(|_| "Invalid URL: bad port")?,
            None if tail.is_empty() => 443,
            None => return Err("Invalid URL: bad authority".into()),
        };
        (host.to_string(), port)
    } else {
        match authority.rsplit_once(':') {
            Some((host, p)) if !p.is_empty()
                && p.chars().all(|c| c.is_ascii_digit()) =>
            {
                (host.to_string(),
                 p.parse::<u16>().map_err(|_| "Invalid URL: bad port")?)
            }
            _ => (authority.to_string(), 443),
        }
    };
    let host = percent_decode(&host).trim_end_matches('.').to_lowercase();
    if host.is_empty() || host.contains(['/', '?', '#', '@', ' ', '%']) {
        return Err("Invalid URL: no hostname".into());
    }
    let path_query = path_query.split('#').next().unwrap_or("/").to_string();
    let path_query = if path_query.is_empty() { "/".into() } else { path_query };
    Ok(ParsedUrl { scheme, host, port, path_query, raw: url.to_string() })
}

/// inet_aton-style numeric IPv4: 2130706433, 0177.0.0.1, 0x7f.1, ...
fn parse_numeric_ipv4(host: &str) -> Option<Ipv4Addr> {
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() > 4 || parts.iter().any(|p| p.is_empty()) {
        return None;
    }
    let mut nums: Vec<u64> = Vec::new();
    for part in &parts {
        let (digits, radix) = if let Some(hex) = part.strip_prefix("0x")
            .or_else(|| part.strip_prefix("0X"))
        {
            (hex, 16)
        } else if part.len() > 1 && part.starts_with('0')
            && part.chars().all(|c| c.is_ascii_digit())
        {
            (&part[1..], 8)
        } else {
            (*part, 10)
        };
        if digits.is_empty() && radix == 8 {
            nums.push(0);
            continue;
        }
        nums.push(u64::from_str_radix(digits, radix).ok()?);
    }
    let value: u64 = match nums.len() {
        1 => nums[0],
        2 => {
            if nums[0] > 255 || nums[1] > 0xFF_FFFF { return None; }
            (nums[0] << 24) | nums[1]
        }
        3 => {
            if nums[0] > 255 || nums[1] > 255 || nums[2] > 0xFFFF {
                return None;
            }
            (nums[0] << 24) | (nums[1] << 16) | nums[2]
        }
        4 => {
            if nums.iter().any(|n| *n > 255) { return None; }
            (nums[0] << 24) | (nums[1] << 16) | (nums[2] << 8) | nums[3]
        }
        _ => return None,
    };
    if value > 0xFFFF_FFFF { return None; }
    Some(Ipv4Addr::from(value as u32))
}
fn ipv4_blocked(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_loopback() || ip.is_private() || ip.is_link_local()
        || ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast()
        || o[0] == 0
        || (o[0] == 100 && (64..128).contains(&o[1])) // CGNAT
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)
        || (o[0] == 192 && o[1] == 0 && o[2] == 2) // TEST-NET-1
        || (o[0] == 198 && (o[1] == 18 || o[1] == 19)) // benchmarking
        || (o[0] == 198 && o[1] == 51 && o[2] == 100)
        || (o[0] == 203 && o[1] == 0 && o[2] == 113)
        || o[0] >= 240
}
fn ipv6_blocked(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return ipv4_blocked(v4);
    }
    let seg = ip.segments();
    ip.is_loopback() || ip.is_unspecified() || ip.is_multicast()
        || (seg[0] & 0xfe00) == 0xfc00 // unique local
        || (seg[0] & 0xffc0) == 0xfe80 // link local
        || (seg[0] == 0x2001 && seg[1] == 0x0db8) // documentation
        || seg[0] == 0x0100 // discard-only 100::/64 approx
        || (seg[0] == 0x0064 && seg[1] == 0xff9b) // NAT64 well-known
        || (seg[0] == 0x2001 && seg[1] == 0x0000) // Teredo
        || (seg[0] == 0x2002) // 6to4 (embeds v4)
        || !(0x2000..0x4000).contains(&seg[0]) // not global unicast
}
pub fn ip_blocked(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => ipv4_blocked(v4),
        IpAddr::V6(v6) => ipv6_blocked(v6),
    }
}
fn literal_ip(host: &str) -> Option<IpAddr> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Some(ip);
    }
    parse_numeric_ipv4(host).map(IpAddr::V4)
}
/// Sync validation (syntax + literal IP + blocked names), no DNS.
/// Used for config-loaded repositories; fetch re-validates with DNS.
pub fn validate_url_syntax(url: &str) -> Result<ParsedUrl, String> {
    let parsed = parse_url(url)?;
    let host = parsed.host.as_str();
    if host == "localhost" || host.ends_with(".localhost")
        || host == "localhost.localdomain"
    {
        return Err("Internal hosts not allowed".into());
    }
    if let Some(ip) = literal_ip(host) {
        if ip_blocked(ip) {
            return Err("Private/reserved IP addresses not allowed".into());
        }
    } else if host.chars().all(|c| c.is_ascii_digit() || c == '.') {
        // Numeric-looking but unparsable: curl would interpret it.
        return Err("Invalid URL: bad host".into());
    }
    Ok(parsed)
}
/// Normalize a repository URL (trim slash, lower scheme/host, drop
/// default port); rejects query/fragment/userinfo.
pub fn normalize_repo_url(url: &str) -> Result<String, String> {
    let parsed = validate_url_syntax(url)?;
    if parsed.path_query.contains('?') {
        return Err("Repository URL must not contain a query".into());
    }
    let path = parsed.path_query.trim_end_matches('/');
    let host = if parsed.host.contains(':') {
        format!("[{}]", parsed.host)
    } else { parsed.host.clone() };
    let port = if parsed.port == 443 {
        String::new()
    } else { format!(":{}", parsed.port) };
    Ok(format!("https://{host}{port}{path}"))
}
/// Full validation via the shared SSRF fetch layer (crate::fetch):
/// DNS-resolve + public-address check, no request made.
pub async fn validate_remote_url(url: &str) -> Result<(), String> {
    let url = url.to_string();
    tokio::task::spawn_blocking(move || {
        crate::fetch::validate_url(&url, false).map(|_| ())
    }).await.map_err(|e| e.to_string())?
}

pub struct FetchResult {
    pub status: u16,
    pub body: Vec<u8>,
    pub final_url: String,
}
/// SSRF-safe GET through crate::fetch (validated, DNS-pinned,
/// manual redirects re-validated per hop, https only, size cap).
/// HTTP error status -> FetchError::Http (original url_download_error).
pub async fn fetch_https(
    url: &str, max_bytes: usize, timeout_secs: u64,
) -> Result<FetchResult, FetchError> {
    let body = crate::fetch::fetch_bytes_async(
        url.to_string(),
        crate::fetch::FetchOpts::new(max_bytes as u64, timeout_secs),
    ).await.map_err(|e| {
        if let Some(code) = e.split("HTTP ").nth(1)
            .and_then(|t| t.split_whitespace().next())
            .and_then(|c| c.parse::<u16>().ok())
        {
            FetchError::Http(code)
        } else if e.contains("larger than") {
            FetchError::TooLarge
        } else if e.contains("SSRF") || e.contains("not allowed")
            || e.contains("not public") || e.contains("credentials")
            || e.contains("https only") || e.contains("invalid")
            || e.contains("DNS lookup")
        {
            FetchError::Blocked(e)
        } else {
            FetchError::Transport(e)
        }
    })?;
    Ok(FetchResult { status: 200, body, final_url: url.to_string() })
}
/// Repository text fetch (modules.ini/full.txt/name.ini and
/// module source from a configured repo): redirects are refused
/// (upstream repository.py allow_redirects=False), so a repo
/// cannot bounce the fetch to a host the owner never configured.
pub async fn fetch_text(
    url: &str, max_bytes: usize, timeout_secs: u64,
) -> Result<String, FetchError> {
    let body = crate::fetch::fetch_bytes_async(
        url.to_string(),
        crate::fetch::FetchOpts::new(max_bytes as u64, timeout_secs)
            .no_redirects(),
    ).await.map_err(|e| {
        if e.contains("redirect") {
            FetchError::Blocked(e)
        } else if let Some(code) = e.split("HTTP ").nth(1)
            .and_then(|t| t.split_whitespace().next())
            .and_then(|c| c.parse::<u16>().ok())
        {
            FetchError::Http(code)
        } else if e.contains("larger than") {
            FetchError::TooLarge
        } else {
            FetchError::Transport(e)
        }
    })?;
    Ok(String::from_utf8_lossy(&body).to_string())
}

// ------------------------------------------------------- atomic installs
fn rand_suffix() -> String {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos()).unwrap_or(0);
    format!("{:x}{:x}", std::process::id(), n)
}
/// Write `bytes` to a temp file in `dir`, fsync, return its path.
/// The temp name starts with `_` so the sidecar never loads it.
pub fn write_temp_module(dir: &Path, stem: &str, bytes: &[u8])
    -> Result<PathBuf, String>
{
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("_{stem}.py.tmp.{}", rand_suffix()));
    let mut file = std::fs::File::create(&path).map_err(|e| e.to_string())?;
    file.write_all(bytes).map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())?;
    Ok(path)
}
/// Atomically replace dest with temp (same directory rename).
pub fn atomic_replace(temp: &Path, dest: &Path) -> Result<(), String> {
    std::fs::rename(temp, dest).map_err(|e| e.to_string())
}
/// Restore dest from backup bytes (or remove it), atomically.
pub fn restore_module_file(
    dir: &Path, stem: &str, dest: &Path, backup: Option<&[u8]>,
) {
    match backup {
        Some(bytes) => {
            if let Ok(temp) = write_temp_module(dir, stem, bytes) {
                let _ = atomic_replace(&temp, dest);
            }
        }
        None => {
            let _ = std::fs::remove_file(dest);
        }
    }
}
/// Case-duplicate file for stem (Foo.py vs foo.py), excluding exact.
pub fn case_duplicate(dir: &Path, stem: &str) -> Option<String> {
    let rd = std::fs::read_dir(dir).ok()?;
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if let Some(other) = name.strip_suffix(".py") {
            if other.eq_ignore_ascii_case(stem) && other != stem {
                return Some(other.to_string());
            }
        }
    }
    None
}
/// Path inside modules_dir for a stem, refusing traversal.
pub fn module_file_path(dir: &Path, stem: &str) -> Option<PathBuf> {
    if !valid_stem(stem) { return None; }
    Some(dir.join(format!("{stem}.py")))
}
/// Package dir belonging to a module: only a direct child of
/// modules_dir whose name is a valid stem (never `..` / absolute).
pub fn module_package_dir(dir: &Path, stem: &str) -> Option<PathBuf> {
    if !valid_stem(stem) { return None; }
    let path = dir.join(stem);
    let canon_dir = dir.canonicalize().ok()?;
    let canon = path.canonicalize().ok()?;
    (canon.parent() == Some(canon_dir.as_path()) && canon.is_dir())
        .then_some(path)
}

#[cfg(test)]
mod tests {
    #[test]
    fn pack_section_merge_embedded_base_file_overlay() {
        // Stale on-disk pack without the new key + embedded copy
        // that has it: the key must resolve, file values win.
        let embedded = parse_langpack_section(
            "kernel:\n  update_channel_title: Channel\n  old: embedded\n",
            "kernel");
        let file = parse_langpack_section(
            "kernel:\n  old: from file\n", "kernel");
        let merged = merge_pack_section(embedded, file);
        assert_eq!(merged.get("update_channel_title").map(|s| s.as_str()),
                   Some("Channel"));
        assert_eq!(merged.get("old").map(|s| s.as_str()),
                   Some("from file"));
    }

    use super::*;

    #[test]
    fn langpack_templates_exact() {
        let failed = loader_str("en", "install_failed", &[("log", "L")]);
        assert!(failed.contains("Looks like the installation failed"));
        assert!(failed.contains("Install Log:</b>\n<pre>L</pre>"));
        let loaded = loader_str("en", "module_loaded", &[
            ("module_name", "M"), ("version", "1"), ("emoji", "x"),
            ("description", "d"), ("commands_list", "c\n"),
            ("author", "a"), ("source_link", ""),
        ]);
        assert!(loaded.starts_with("<a href=\"tg://emoji?id=5118861066981344121\">✅</a> <b>Module</b> <code>M</code> <b>loaded!</b> (<code>1</code>) x\n<blockquote"));
        assert!(loaded.ends_with("<blockquote><a href=\"tg://emoji?id=5332630862137685609\">💖</a> Author: a</blockquote>\n"));
        // uk/linux/rofl are real packs, not en fallback.
        assert_ne!(loader_str("uk", "install_failed", &[("log", "L")]), failed);
        assert_ne!(loader_str("linux", "wait", &[]),
                   loader_str("en", "wait", &[]));
        assert!(loader_str("ru", "starting_install", &[("action", "A")])
            .contains("<b>мoдyль</b>") || loader_str("ru", "starting_install", &[("action", "A")]).contains("модуль"));
        // installing uses {test} placeholder filled with loading emoji
        // by the caller (original quirk); default fill is test emoji.
        assert!(loader_str("en", "installing", &[])
            .contains("5134183530313548836"));
    }

    #[test]
    fn install_log_lines() {
        let mut log = InstallLog::new("en");
        log.add_key("log_start", &[("action", "ycтaнoвкy"), ("module_name", "M")]);
        log.add_key("log_install_error", &[("error", "boom")]);
        let text = log.text();
        assert!(text.contains("=- Starting ycтaнoвкy module M"));
        assert!(text.contains("=X Module loading error: boom"));
        assert!(log.failed_text().contains("<pre>["));
    }

    #[test]
    fn metadata_header_and_class() {
        let src = "# author: port: @X, author: @Y\n# version: 1.2\n\
                   # description: ru: Привет / en: Hello\n# banner: https://e/x.jpg\n\
                   # name: Canon\nclass Foo:\n    pass\n";
        let m = module_metadata(src);
        assert_eq!(m.author, "@Y");
        assert_eq!(m.version, "1.2");
        assert_eq!(m.description_for("en"), "Hello");
        assert_eq!(m.description_for("uk"), "Привет");
        assert_eq!(m.banner.as_deref(), Some("https://e/x.jpg"));
        assert_eq!(m.name.as_deref(), Some("Canon"));

        let src = "from .. import loader\nclass M(loader.Module):\n    name = \"Slop\"\n    version = (1, 2, 0)\n    author = \"@a\"\n    description = {\"ru\": \"Р\", \"en\": \"E\"}\n";
        let m = module_metadata(&src);
        assert!(m.is_class_style);
        assert_eq!(m.name.as_deref(), Some("Slop"));
        assert_eq!(m.version, "1.2.0");
        assert_eq!(m.description_for("en"), "E");

        let m = module_metadata("x = 1\n");
        assert_eq!(m.version, "?.?.?");
        assert_eq!(m.author, "unknown");
        assert_eq!(m.description, "No description");

        let m = module_metadata(
            "# meta developer: @h\n# meta version: 3\n# meta description: d\n");
        assert_eq!(m.author, "@h");
        assert_eq!(m.version, "3");

        // Ataraxia Uploader header (examples/ataraxia-uploader).
        let m = module_metadata(
            "# meta developer: @tsiklan\n# requires: aiohttp\n\n\
             # name: Uploader\n# author: @tsiklan\n\
             # version: 1.0.2\n\
             # description: Загрузка любого сообщения на хост по реплаю #slop\n\
             from ataraxia import loader, utils\n\
             class Uploader(loader.Module):\n    pass\n");
        assert_eq!(m.author, "@tsiklan");
        assert_eq!(m.version, "1.0.2");
        assert_eq!(m.name.as_deref(), Some("Uploader"));
        assert!(m.description.contains("Загрузка любого сообщения"));

    }

    #[test]
    fn metadata_xcdn_shape() {
        // XCdn: no version/author anywhere; strings name + class
        // docstring are the metadata, placeholders stay placeholders
        // (display layers omit them, never invent values).
        let src = "from ataraxiatl.tl.types import Message\n\
                   from .. import loader, utils\n\n\
                   @loader.tds\nclass XCdnMod(loader.Module):\n    \
                   \"\"\"Upload files to CDN\"\"\"\n    \
                   strings = {\"name\": \"xcdn\", \"hi\": f\"x{1}\"}\n";
        let m = module_metadata(src);
        assert_eq!(m.name.as_deref(), Some("xcdn"));
        assert_eq!(m.description, "Upload files to CDN");
        assert_eq!(m.version, "?.?.?");
        assert_eq!(m.author, "unknown");
        // Class attrs appear later -> picked up.
        let src = format!("{src}    version = \"2.0\"\n    author = \"@me\"\n");
        let m = module_metadata(&src);
        assert_eq!(m.version, "2.0");
        assert_eq!(m.author, "@me");
    }

    #[test]
    fn strip_empty_meta_omits_placeholders() {
        let text = "<b>Module</b> <code>xcdn</code> <b>loaded!</b> \
                    (<code>?.?.?</code>) x\n\
                    <blockquote>desc</blockquote>\n\
                    <blockquote>Author: unknown</blockquote>\n";
        let out = strip_empty_meta(text, "?.?.?", "unknown");
        assert!(!out.contains("?.?.?"), "{out}");
        assert!(!out.contains("unknown"), "{out}");
        assert!(out.contains("desc"), "{out}");
        let kept = strip_empty_meta(
            "(<code>1.0</code>) <blockquote>Author: @me</blockquote>",
            "1.0", "@me");
        assert!(kept.contains("1.0") && kept.contains("@me"));
    }

    #[test]
    fn framework_detection() {
        assert_eq!(detect_framework("from friendly_telegram import loader\n"), "ftg");
        assert_eq!(detect_framework("from ftg import loader\n"), "ftg");
        // Hotaru compat removed: HOTARU modules detect as mcub
        // and fail honestly on import.
        assert_eq!(detect_framework("HOTARU = {}\n"), "mcub");
        assert_eq!(detect_framework("from ataraxia import loader\n"), "ataraxia");
        assert_eq!(detect_framework("from elys import loader\n"), "elys");
        assert_eq!(detect_framework("from pixelazer import loader\n"), "mcub");
        // TETKO compat removed: core.tetko modules detect as
        // mcub and fail honestly on import.
        assert_eq!(detect_framework("from core.tetko import Module, command\n"), "mcub");
        assert_eq!(detect_framework("from heroku import loader\n"), "heroku");
        assert_eq!(detect_framework("from hikka import loader\n"), "hikka");
        assert_eq!(detect_framework("x = 'hikka'\n"), "mcub");
        // Dragon compat removed: pyrogram modules are not a
        // framework anymore (relative loader still means hikka).
        assert_eq!(
            detect_framework(
                "from pyrogram import Client, filters\n\
                 from .. import loader, utils\n"),
            "hikka");
        assert_eq!(
            detect_framework("from utils.misc import modules_help, prefix\n"),
            "mcub");
        assert_eq!(detect_framework("import pyrogram.types\n"), "mcub");
        assert_eq!(detect_framework("x = 'pyrogram'\n"), "mcub");
        assert_eq!(detect_framework("import pyrogramx\n"), "mcub");
        assert_eq!(detect_framework("from .. import loader, utils\n"), "hikka");
        // XCdn shape: relative loader + ataraxiatl = Ataraxia.
        assert_eq!(
            detect_framework(
                "from ataraxiatl.errors import FloodWaitError\n\
                 from ataraxiatl.tl.types import Message\n\
                 from .. import loader, utils\n"),
            "ataraxia");
        for (tl, fw) in [("elystl", "elys"), ("hikkatl", "hikka"),
                         ("herokutl", "heroku"),
                         ] {
            assert_eq!(
                detect_framework(&format!(
                    "from {tl}.tl.types import Message\n\
                     from .. import loader, utils\n")),
                fw, "{tl}");
        }
        assert_eq!(detect_framework("import ataraxiatlx\n"), "mcub");
        assert_eq!(detect_framework("x = 'ataraxiatl'\n"), "mcub");
        // Username format (Telethon local validation).
        assert_eq!(valid_username("@durov").as_deref(), Some("durov"));
        assert_eq!(valid_username("https://t.me/durov/12").as_deref(),
                   Some("durov"));
        assert_eq!(valid_username("t.me/Durov").as_deref(), Some("Durov"));
        for bad in ["]\u{00f7},>#", "ab", "1abcde", "_abcde", "a b c d e",
                    "@", "", "abcd!", "a23456789012345678901234567890123"] {
            assert_eq!(valid_username(bad), None, "{bad:?}");
        }
        assert!(cannot_find_entity("x").contains("Cannot find"));
        assert_eq!(detect_framework("# scope: heroku_min 2.0.0\nfrom .. import loader\n"), "heroku");
        // Ethene vs Rise: only ataraxia.api / .atx shim is Ethene.
        assert!(is_ataraxia_ethene_source(
            "from ataraxia.api import Module, command\n"));
        assert!(is_ataraxia_ethene_source("import ataraxia.api\n"));
        assert!(is_ataraxia_ethene_source(
            "from ataraxia import api, loader\n"));
        assert!(is_ataraxia_ethene_source(
            concat!("_pkg_dir = join(dirname(abspath(__file__)), '.ataraxia', 'x')\n",
            "_obj._ethene_meta = _Meta()\n")));
        assert!(!is_ataraxia_ethene_source(
            concat!("from ataraxia import loader, utils\n",
            "class X(loader.Module): pass\n")));
        assert!(!is_ataraxia_ethene_source(
            concat!("from ataraxiatl.tl.types import Message\n",
            "from .. import loader, utils\n")));
        assert!(!is_ataraxia_ethene_source(
            concat!("# from ataraxia.api import Module\n",
            "from ataraxia import loader\n")));
    }

    #[test]
    fn ssrf_syntax_table() {
        for bad in [
            "http://example.com/x.py",
            "https://127.0.0.1/x.py", "https://[::1]/x.py",
            "https://0.0.0.0/x.py", "https://169.254.169.254/latest",
            "https://10.0.0.1/x", "https://192.168.1.1/x",
            "https://172.16.0.1/x", "https://2130706433/x",
            "https://0177.0.0.1/x", "https://0x7f000001/x",
            "https://example.com@127.0.0.1/x",
            "https://localhost/x", "https://foo.localhost/x",
            "https://localhost./x", "https://[::ffff:127.0.0.1]/x",
            "https://[fe80::1]/x", "https://100.64.0.1/x",
            "-K/etc/passwd", "https://exa mple.com/x",
        ] {
            assert!(validate_url_syntax(bad).is_err(), "must block {bad}");
        }
        for good in [
            "https://raw.githubusercontent.com/a/b/main",
            "HTTPS://Example.COM:443/x.py",
            "https://8.8.8.8/x",
        ] {
            assert!(validate_url_syntax(good).is_ok(), "must allow {good}");
        }
        assert_eq!(
            normalize_repo_url("HTTPS://Example.COM:443/repo/").unwrap(),
            "https://example.com/repo");
        assert!(normalize_repo_url("https://example.com/r?x=1").is_err());
    }

    #[test]
    fn stems_and_repo_list() {
        assert!(is_atx_name("reg_date.atx"));
        assert!(is_atx_name("REG_DATE.ATX"));
        assert!(is_atx_name("a/b/mod.atx"));
        assert!(!is_atx_name(".atx"));
        assert!(!is_atx_name("mod.py"));
        assert!(!is_atx_name("mod.atx.py"));
        assert!(is_atx_url("https://x.dev/m/reg_date.atx?dl=1"));
        assert!(is_atx_url("https://x.dev/reg_date.atx#frag"));
        assert!(!is_atx_url("https://x.dev/reg_date.py?f=.atx"));
        assert!(valid_stem("EmyShotGPT"));
        assert!(!valid_stem("_foo"));
        assert!(!valid_stem("123"));
        assert!(!valid_stem("-foo"));
        assert!(valid_stem("HotaruMCUB"));
        assert!(!valid_stem("os"));
        assert_eq!(stem_from_url("https://e.com/a/Foo.PY?x=1"), "Foo");
        // .im reply on files with -, spaces, dots, parens, Cyrillic:
        // sanitize instead of "Reply to a .py file".
        assert_eq!(sanitize_stem("my-module").as_deref(),
                   Some("my-module"));
        assert_eq!(sanitize_stem("my module").as_deref(),
                   Some("my_module"));
        assert_eq!(sanitize_stem("my-module v2 (1)").as_deref(),
                   Some("my_module_v2_1"));
        assert_eq!(sanitize_stem("-foo bar.py").as_deref(),
                   Some("foo_bar_py"));
        assert_eq!(sanitize_stem("123abc").as_deref(), Some("m_123abc"));
        assert_eq!(sanitize_stem("os").as_deref(), Some("os_module"));
        assert_eq!(sanitize_stem("модуль test").as_deref(), Some("test"));
        assert_eq!(sanitize_stem("..."), None);
        assert_eq!(stem_from_url("https://e.com/a/My%20Module.py"),
                   "My_Module");
        assert_eq!(parse_repo_list("# c\nFoo.py\nfoo\n../evil\nbar ; n\n"),
                   vec!["Foo", "bar"]);
        assert!(has_scop_flag("# scop: no_unlm x\n", "no_unlm"));
        assert!(!has_scop_flag("x = '# scop: no_unlm'\n", "no_unlm"));
        assert_eq!(parse_requires("# requires: a, b\n# requires: c\n"),
                   vec!["a", "b", "c"]);
        // Framework names are compat shims, never pip packages.
        assert_eq!(
            parse_requires(
                "# requires: pixelazer hikka heroku elys ataraxia \
                 ftg speedtest-cli\n"),
            vec!["speedtest-cli"]);
        assert_eq!(
            parse_requires("# Requires: Pixelazer, requests # note\n"),
            vec!["requests"]);
        assert_eq!(parse_requires("# scope: pip aiohttp>=3, <4\n"),
                   vec!["aiohttp>=3,<4"]);
        assert_eq!(parse_requires("# requires: pkg >= 1.0 other\n"),
                   vec!["pkg>=1.0", "other"]);
        assert_eq!(
            parse_requires(
                "# requires: --index-url http://evil requests\n"),
            vec!["requests"]);
        assert_eq!(
            parse_requires(
                "class M:\n    dependencies: list = [\"aiohttp\", \
                 'pixelazer']\n"),
            vec!["aiohttp"]);
        assert!(is_framework_package("Hotaru_SDK"));
        assert!(!is_framework_package("speedtest-cli"));
        // dragon/pyrogram stay pip-blocked even though the Dragon
        // compat is gone: pip must not silently install the real
        // Pyrogram for a module RCUB cannot run.
        assert_eq!(
            parse_requires("# requires: pyrogram dragon requests\n"),
            vec!["requests"]);
        assert!(is_framework_package("Pyrogram"));
        assert!(is_framework_package("dragon-userbot"));
        // Import name in the header -> providing distribution:
        // Vplay-style `# requires: pytgcalls` installs py-tgcalls
        // (which pulls ntgcalls), never a bare `pytgcalls` pip name.
        assert_eq!(
            parse_requires("# requires: pytgcalls py-tgcalls>=2\n"),
            vec!["py-tgcalls", "py-tgcalls>=2"]);
        assert_eq!(parse_requires("# requires: ntgcalls\n"),
                   vec!["ntgcalls"]);
        assert_eq!(canonical_pip_spec("PIL>=10"), "Pillow>=10");
    }

    #[test]
    fn atomic_install_rollback() {
        let dir = std::env::temp_dir()
            .join(format!("rcub_loader_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("M.py");
        std::fs::write(&dest, b"old").unwrap();
        let temp = write_temp_module(&dir, "M", b"new").unwrap();
        atomic_replace(&temp, &dest).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"new");
        restore_module_file(&dir, "M", &dest, Some(b"old"));
        assert_eq!(std::fs::read(&dest).unwrap(), b"old");
        restore_module_file(&dir, "M", &dest, None);
        assert!(!dest.exists());
        assert!(module_file_path(&dir, "../evil").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
